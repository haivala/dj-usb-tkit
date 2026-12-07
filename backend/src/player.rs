use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::metronome::{MetronomeSettings, MetronomeSource};
use crate::models::PlaybackStatusData;

const PLAYBACK_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// Play specifically involves opening/probing/decoding the first packet of a file that may
/// live on slow removable media (USB), so it gets a much more generous ceiling than the other
/// commands. This is a dead-thread safety net, not a responsiveness bound: the worker thread
/// itself is never blocked on this I/O (see `begin_play_in_worker`), so a slow open no longer
/// delays Stop/Status or a newer Play the way it used to.
const PLAYBACK_PLAY_TIMEOUT: Duration = Duration::from_secs(25);
const NATURAL_STOP_CHECK_INTERVAL: Duration = Duration::from_millis(250);

/// A natural end-of-track notification: the loaded sink emptied on its own, without an
/// explicit `Stop` command. Detected by the same serialized worker thread that processes
/// explicit Play/Stop commands (see `check_natural_stop`), so it can never race a stop/play
/// the way a separate polling thread could.
#[derive(Debug, Clone)]
pub struct PlaybackTransition {
    pub path: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct PlaybackController {
    tx: mpsc::Sender<PlaybackCommand>,
    /// Read by every track's audio source; set directly (no worker round trip),
    /// so the metronome toggles and follows grid edits while a track plays.
    metronome: Arc<MetronomeSettings>,
}

impl PlaybackController {
    pub fn new() -> (Self, mpsc::Receiver<PlaybackTransition>) {
        let (tx, rx) = mpsc::channel::<PlaybackCommand>();
        let (transition_tx, transition_rx) = mpsc::channel::<PlaybackTransition>();
        let worker_tx = tx.clone();
        let metronome = Arc::new(MetronomeSettings::default());
        let worker_metronome = metronome.clone();
        thread::spawn(move || playback_worker(rx, worker_tx, transition_tx, worker_metronome));
        (Self { tx, metronome }, transition_rx)
    }

    /// Clicks on the beat grid (`first_beat_ms`, `bpm`) mixed into whatever is
    /// playing. Returns whether it is on (never without a usable BPM).
    pub fn set_metronome(&self, enabled: bool, first_beat_ms: f64, bpm: f64, mix: f64) -> bool {
        self.metronome.set(enabled, first_beat_ms, bpm, mix)
    }

    /// `start_paused`: load (or seek) the track and hold it there, paused,
    /// instead of starting the audio -- the cue editor parking its playhead.
    pub fn play_path(
        &self,
        path: &str,
        start_offset_ms: Option<u64>,
        start_ratio: Option<f64>,
        start_paused: bool,
    ) -> BackendResult<PlaybackStatusData> {
        self.send_command(
            |reply_tx| PlaybackCommand::Play {
                path: path.to_string(),
                start_offset_ms,
                start_ratio,
                start_paused,
                reply_tx,
            },
            "starting playback",
            PLAYBACK_PLAY_TIMEOUT,
        )
    }

    pub fn stop(&self) -> BackendResult<PlaybackStatusData> {
        self.send_command(
            |reply_tx| PlaybackCommand::Stop { reply_tx },
            "stopping playback",
            PLAYBACK_COMMAND_TIMEOUT,
        )
    }

    pub fn pause(&self) -> BackendResult<PlaybackStatusData> {
        self.send_command(
            |reply_tx| PlaybackCommand::Pause { reply_tx },
            "pausing playback",
            PLAYBACK_COMMAND_TIMEOUT,
        )
    }

    pub fn resume(&self) -> BackendResult<PlaybackStatusData> {
        self.send_command(
            |reply_tx| PlaybackCommand::Resume { reply_tx },
            "resuming playback",
            PLAYBACK_COMMAND_TIMEOUT,
        )
    }

    pub fn status(&self) -> BackendResult<PlaybackStatusData> {
        self.send_command(
            |reply_tx| PlaybackCommand::Status { reply_tx },
            "reading playback status",
            PLAYBACK_COMMAND_TIMEOUT,
        )
    }

    fn send_command(
        &self,
        build: impl FnOnce(mpsc::Sender<BackendResult<PlaybackStatusData>>) -> PlaybackCommand,
        action: &str,
        timeout: Duration,
    ) -> BackendResult<PlaybackStatusData> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(build(reply_tx))
            .map_err(|err| BackendError::Internal(format!("playback worker unavailable: {err}")))?;
        reply_rx.recv_timeout(timeout).map_err(|err| {
            BackendError::Internal(format!(
                "playback worker timed out after {}s while {action}: {err}",
                timeout.as_secs()
            ))
        })?
    }
}

enum PlaybackCommand {
    Play {
        path: String,
        start_offset_ms: Option<u64>,
        start_ratio: Option<f64>,
        start_paused: bool,
        reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
    },
    Stop {
        reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
    },
    /// Holds the loaded track at its current position (the sink stays loaded).
    Pause {
        reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
    },
    /// Continues a paused track from where it was paused.
    Resume {
        reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
    },
    Status {
        reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
    },
    /// Sent by the detached thread spawned in `begin_play_in_worker` once the slow
    /// open/probe/first-decode of a file has finished (or failed). Routed back through the
    /// same command channel so applying it to `WorkerState` stays serialized with every other
    /// command, without the worker thread ever blocking on the disk I/O itself.
    DecoderReady {
        generation: u64,
        normalized_path: PathBuf,
        start_offset_ms: Option<u64>,
        start_ratio: Option<f64>,
        start_paused: bool,
        result: Result<
            crate::symphonia_decoder::SeekableSymphoniaSource,
            crate::symphonia_decoder::DecoderError,
        >,
    },
}

/// A `Play` whose fast checks passed and whose slow decoder-open has been handed off to its
/// own thread. Kept in `WorkerState` so a later `DecoderReady`/`Stop`/newer `Play` can find it.
struct PendingPlay {
    generation: u64,
    reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
}

#[derive(Default)]
struct WorkerState {
    stream: Option<MixerDeviceSink>,
    sink: Option<Player>,
    path: Option<PathBuf>,
    /// Track time at the sink's position zero. A decoder is seeked before it goes into a
    /// new sink, so the sink counts from there; after a seek through the sink its position
    /// is already the track time, and this is 0.
    position_base_ms: u64,
    duration_ms: Option<u64>,
    next_play_generation: u64,
    pending_play: Option<PendingPlay>,
    metronome: Arc<MetronomeSettings>,
}

fn playback_worker(
    rx: mpsc::Receiver<PlaybackCommand>,
    tx: mpsc::Sender<PlaybackCommand>,
    transitions: mpsc::Sender<PlaybackTransition>,
    metronome: Arc<MetronomeSettings>,
) {
    let mut state = WorkerState {
        metronome,
        ..WorkerState::default()
    };

    loop {
        let command = if state.sink.is_some() {
            match rx.recv_timeout(NATURAL_STOP_CHECK_INTERVAL) {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    check_natural_stop(&mut state, &transitions);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(command) => command,
                Err(_) => break,
            }
        };

        match command {
            PlaybackCommand::Play {
                path,
                start_offset_ms,
                start_ratio,
                start_paused,
                reply_tx,
            } => {
                begin_play_in_worker(
                    &mut state,
                    &tx,
                    path,
                    start_offset_ms,
                    start_ratio,
                    start_paused,
                    reply_tx,
                );
            }
            PlaybackCommand::Stop { reply_tx } => {
                supersede_pending_play(&mut state);
                stop_in_worker(&mut state);
                let _ = reply_tx.send(Ok(snapshot(&mut state)));
            }
            PlaybackCommand::Pause { reply_tx } => {
                pause_in_worker(&mut state);
                let _ = reply_tx.send(Ok(snapshot(&mut state)));
            }
            PlaybackCommand::Resume { reply_tx } => {
                resume_in_worker(&mut state);
                let _ = reply_tx.send(Ok(snapshot(&mut state)));
            }
            PlaybackCommand::Status { reply_tx } => {
                let _ = reply_tx.send(Ok(snapshot(&mut state)));
            }
            PlaybackCommand::DecoderReady {
                generation,
                normalized_path,
                start_offset_ms,
                start_ratio,
                start_paused,
                result,
            } => {
                finish_play_in_worker(
                    &mut state,
                    generation,
                    normalized_path,
                    start_offset_ms,
                    start_ratio,
                    start_paused,
                    result,
                );
            }
        }
    }
}

/// Replies to a still-in-flight `Play` (if any) with a "superseded" error so its caller
/// unblocks immediately instead of waiting out `PLAYBACK_PLAY_TIMEOUT`, and marks it so the
/// eventual `DecoderReady` for it is dropped instead of hijacking playback state.
fn supersede_pending_play(state: &mut WorkerState) {
    if let Some(pending) = state.pending_play.take() {
        let _ = pending.reply_tx.send(Err(BackendError::Internal(
            "playback request superseded by a newer play/stop request".to_string(),
        )));
    }
}

/// Checks whether the loaded sink emptied on its own (natural end of track) and, if so,
/// tears it down (mirroring an explicit stop) and notifies the transition channel once.
fn check_natural_stop(state: &mut WorkerState, transitions: &mpsc::Sender<PlaybackTransition>) {
    let sink_emptied = state.sink.as_ref().is_some_and(|sink| sink.empty());
    if !sink_emptied {
        return;
    }
    let path = path_text(state.path.as_deref());
    let duration_ms = state.duration_ms;
    stop_in_worker(state);
    let _ = transitions.send(PlaybackTransition { path, duration_ms });
}

/// Fast phase of `Play`: validation, the same-track-seek fast path, and ensuring the audio
/// output device is open all stay synchronous on the worker thread since they're cheap/local.
/// The one genuinely slow, variable-latency step — opening/probing/decoding the first packet
/// of the target file, which may sit on slow removable media — is handed off to its own
/// thread (see `DecoderReady`) so the worker thread is never blocked by it and can keep
/// servicing Stop/Status/a newer Play in the meantime.
fn begin_play_in_worker(
    state: &mut WorkerState,
    tx: &mpsc::Sender<PlaybackCommand>,
    path: String,
    start_offset_ms: Option<u64>,
    start_ratio: Option<f64>,
    start_paused: bool,
    reply_tx: mpsc::Sender<BackendResult<PlaybackStatusData>>,
) {
    let normalized = match normalize_and_validate_path(&path) {
        Ok(normalized) => normalized,
        Err(err) => {
            let _ = reply_tx.send(Err(err));
            return;
        }
    };

    // A newer Play always supersedes an older one still waiting on its decoder to open,
    // regardless of how this new one ends up resolving below.
    supersede_pending_play(state);

    let same_track_loaded = state.path.as_deref() == Some(normalized.as_path());
    if same_track_loaded
        && let Some(sink) = state.sink.as_ref()
        && !sink.empty()
    {
        let offset_ms = compute_target_offset_ms(start_offset_ms, start_ratio, state.duration_ms);
        // A paused sink is still pulled (it plays silence), so the seek lands
        // either way.
        if sink.try_seek(Duration::from_millis(offset_ms)).is_ok() {
            if start_paused {
                sink.pause();
            } else {
                sink.play();
            }
            state.position_base_ms = 0;
            let _ = reply_tx.send(Ok(snapshot(state)));
            return;
        }
    }

    if state.stream.is_none() {
        match open_output_stream() {
            Ok(stream) => {
                state.stream = Some(stream);
            }
            Err(err) => {
                let _ = reply_tx.send(Err(err));
                return;
            }
        }
    }

    let generation = state.next_play_generation;
    state.next_play_generation += 1;
    state.pending_play = Some(PendingPlay {
        generation,
        reply_tx,
    });

    let decode_tx = tx.clone();
    thread::spawn(move || {
        let result = crate::symphonia_decoder::SeekableSymphoniaSource::open(&normalized);
        let _ = decode_tx.send(PlaybackCommand::DecoderReady {
            generation,
            normalized_path: normalized,
            start_offset_ms,
            start_ratio,
            start_paused,
            result,
        });
    });
}

/// Slow phase of `Play`: applies a completed (or failed) decoder open to `WorkerState`, but
/// only if it's still the current request — a stale `generation` means a newer `Play` (or a
/// `Stop`) has already superseded it, so it's dropped without touching playback state.
fn finish_play_in_worker(
    state: &mut WorkerState,
    generation: u64,
    normalized_path: PathBuf,
    start_offset_ms: Option<u64>,
    start_ratio: Option<f64>,
    start_paused: bool,
    result: Result<
        crate::symphonia_decoder::SeekableSymphoniaSource,
        crate::symphonia_decoder::DecoderError,
    >,
) {
    let is_current = state
        .pending_play
        .as_ref()
        .is_some_and(|pending| pending.generation == generation);
    if !is_current {
        return;
    }
    let pending = state.pending_play.take().expect("checked above");

    let mut decoder = match result {
        Ok(decoder) => decoder,
        Err(err) => {
            let _ = pending
                .reply_tx
                .send(Err(BackendError::Internal(format!("decoder error: {err}"))));
            return;
        }
    };

    let Some(stream) = state.stream.as_ref() else {
        let _ = pending.reply_tx.send(Err(BackendError::Internal(
            "audio output handle unavailable after initialization".to_string(),
        )));
        return;
    };
    let sink = Player::connect_new(stream.mixer());

    let duration_ms = decoder
        .total_duration()
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64);
    let offset_ms = compute_target_offset_ms(start_offset_ms, start_ratio, duration_ms);
    let metronome = state.metronome.clone();
    // Paused before the source goes in: the sink applies it from the first sample.
    if start_paused {
        sink.pause();
    }
    if offset_ms > 0 && decoder.try_seek(Duration::from_millis(offset_ms)).is_err() {
        // Falls back only for a source whose format genuinely has no seek table.
        let skipped = decoder.skip_duration(Duration::from_millis(offset_ms));
        sink.append(MetronomeSource::new(skipped, metronome, offset_ms));
    } else {
        sink.append(MetronomeSource::new(decoder, metronome, offset_ms));
    }
    if !start_paused {
        sink.play();
    }
    let status = load_playback_state(state, sink, normalized_path, offset_ms, duration_ms);
    let _ = pending.reply_tx.send(Ok(status));
}

fn load_playback_state(
    state: &mut WorkerState,
    sink: Player,
    normalized_path: PathBuf,
    offset_ms: u64,
    duration_ms: Option<u64>,
) -> PlaybackStatusData {
    stop_in_worker(state);
    state.sink = Some(sink);
    state.path = Some(normalized_path);
    state.position_base_ms = offset_ms;
    state.duration_ms = duration_ms;
    snapshot(state)
}

fn compute_target_offset_ms(
    start_offset_ms: Option<u64>,
    start_ratio: Option<f64>,
    duration_ms: Option<u64>,
) -> u64 {
    let ratio = start_ratio.unwrap_or(0.0).clamp(0.0, 1.0);
    let mut offset_ms = start_offset_ms.unwrap_or(0);
    if offset_ms == 0
        && let Some(total_ms) = duration_ms
    {
        offset_ms = ((total_ms as f64) * ratio).round() as u64;
    }
    if let Some(total_ms) = duration_ms {
        offset_ms = offset_ms.min(total_ms);
    }
    offset_ms
}

fn open_output_stream() -> BackendResult<MixerDeviceSink> {
    let _alsa_error_silencer = AlsaErrorSilencer::new();
    let _stderr_probe_silencer = StderrProbeSilencer::new();
    let mut stream = DeviceSinkBuilder::open_default_sink().map_err(|err| {
        BackendError::Internal(format!(
            "audio output unavailable via system default device: {err}"
        ))
    })?;
    // rodio otherwise prints a "Dropping DeviceSink" notice to stderr when the stream goes.
    stream.log_on_drop(false);
    Ok(stream)
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
struct StderrProbeSilencer {
    old_stderr_fd: std::os::raw::c_int,
    _devnull: Option<File>,
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
impl StderrProbeSilencer {
    fn new() -> Self {
        use std::os::fd::AsRawFd;

        let Ok(devnull) = File::options().read(true).write(true).open("/dev/null") else {
            return Self {
                old_stderr_fd: -1,
                _devnull: None,
            };
        };

        // SAFETY: libc fd operations are used with valid fds; failures are handled.
        let old_stderr_fd = unsafe { libc::dup(libc::STDERR_FILENO) };
        if old_stderr_fd >= 0 {
            // SAFETY: dup2 redirects STDERR to /dev/null for probe lifetime.
            let _ = unsafe { libc::dup2(devnull.as_raw_fd(), libc::STDERR_FILENO) };
        }

        Self {
            old_stderr_fd,
            _devnull: Some(devnull),
        }
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
impl Drop for StderrProbeSilencer {
    fn drop(&mut self) {
        if self.old_stderr_fd >= 0 {
            // SAFETY: restore previously dup'd stderr fd, then close duplicate.
            unsafe {
                let _ = libc::dup2(self.old_stderr_fd, libc::STDERR_FILENO);
                let _ = libc::close(self.old_stderr_fd);
            }
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
)))]
struct StderrProbeSilencer;

#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
)))]
impl StderrProbeSilencer {
    fn new() -> Self {
        Self
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
struct AlsaErrorSilencer {
    previous: alsa_sys::snd_local_error_handler_t,
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
impl AlsaErrorSilencer {
    fn new() -> Self {
        // Silence ALSA plugin probe noise (jack/oss/dmix fallbacks) for this thread.
        let previous = unsafe { alsa_sys::snd_lib_error_set_local(Some(alsa_noop_error_handler)) };
        Self { previous }
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
impl Drop for AlsaErrorSilencer {
    fn drop(&mut self) {
        unsafe {
            alsa_sys::snd_lib_error_set_local(self.previous);
        }
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
))]
unsafe extern "C" fn alsa_noop_error_handler(
    _file: *const std::os::raw::c_char,
    _line: std::os::raw::c_int,
    _func: *const std::os::raw::c_char,
    _err: std::os::raw::c_int,
    _fmt: *const std::os::raw::c_char,
    _arg: *mut alsa_sys::__va_list_tag,
) {
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
)))]
struct AlsaErrorSilencer;

#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd"
)))]
impl AlsaErrorSilencer {
    fn new() -> Self {
        Self
    }
}

fn stop_in_worker(state: &mut WorkerState) {
    if let Some(sink) = state.sink.take() {
        sink.stop();
    }
    state.position_base_ms = 0;
    state.duration_ms = None;
}

/// The sink's own paused flag (`Player::is_paused`) is the single record of "paused";
/// a paused sink stops counting its position. A no-op unless a track is loaded and
/// actually playing.
fn pause_in_worker(state: &mut WorkerState) {
    let Some(sink) = state.sink.as_ref() else {
        return;
    };
    if sink.empty() || sink.is_paused() {
        return;
    }
    sink.pause();
}

/// A no-op unless paused.
fn resume_in_worker(state: &mut WorkerState) {
    let Some(sink) = state.sink.as_ref() else {
        return;
    };
    if sink.empty() || !sink.is_paused() {
        return;
    }
    sink.play();
}

/// The playhead: the audio the sink has actually played, not wall-clock time, so it
/// stays with the audio through pauses, seeks and output stalls.
fn position_ms(state: &WorkerState) -> u64 {
    let played_ms = state.sink.as_ref().map_or(0, |sink| {
        sink.get_pos().as_millis().min(u128::from(u64::MAX)) as u64
    });
    let position_ms = state.position_base_ms.saturating_add(played_ms);
    match state.duration_ms {
        Some(total) => position_ms.min(total),
        None => position_ms,
    }
}

fn snapshot(state: &mut WorkerState) -> PlaybackStatusData {
    let loaded = state.sink.as_ref().is_some_and(|sink| !sink.empty());
    let paused = loaded && state.sink.as_ref().is_some_and(Player::is_paused);
    let playing = loaded && !paused;

    PlaybackStatusData {
        path: path_text(state.path.as_deref()),
        playing,
        paused,
        position_ms: position_ms(state),
        duration_ms: state.duration_ms,
    }
}

/// The loaded track's path as API text. It was API text to begin with (see
/// `normalize_and_validate_path`), so nothing is lost.
fn path_text(path: Option<&Path>) -> Option<String> {
    path.map(|path| path.to_string_lossy().into_owned())
}

fn normalize_and_validate_path(path: &str) -> BackendResult<PathBuf> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(BackendError::Internal(
            "path must be a non-empty filesystem path".to_string(),
        ));
    }

    let as_path = Path::new(trimmed);
    if !as_path.exists() {
        return Err(BackendError::NotFound(tr::error_audio_file_not_found(
            trimmed,
        )));
    }
    if !as_path.is_file() {
        return Err(BackendError::Validation(tr::error_audio_path_not_file(
            trimmed,
        )));
    }

    Ok(as_path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::math::nz;

    fn flac_fixture_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/formats/track_format_flac.flac")
    }

    fn mp3_fixture_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio/noart/track_no_art.mp3")
    }

    #[test]
    fn seekable_symphonia_source_decodes_flac_fixture_and_supports_real_seek() {
        // This is the actual point of bypassing rodio::Decoder: its private ReadSeekSource
        // always reports byte_len() == None, and FLAC's demuxer unconditionally needs a real
        // byte length to seek at all (regardless of SeekMode) — so through rodio's own
        // decoder, FLAC seeking always fails with SeekError::Unseekable. Our own
        // FileMediaSource reports a real length, so this now genuinely works.
        let mut decoder =
            crate::symphonia_decoder::SeekableSymphoniaSource::open(&flac_fixture_path())
                .expect("should decode flac fixture");
        let duration = decoder
            .total_duration()
            .expect("flac fixture should report a duration");
        assert!(duration.as_millis() > 0, "duration should be positive");

        decoder
            .try_seek(duration / 2)
            .expect("flac fixture should support real seeking with a known byte length");
    }

    #[test]
    fn seekable_symphonia_source_decodes_mp3_fixture_and_supports_real_seek() {
        let mut decoder =
            crate::symphonia_decoder::SeekableSymphoniaSource::open(&mp3_fixture_path())
                .expect("should decode mp3 fixture");
        let duration = decoder
            .total_duration()
            .expect("mp3 fixture should report a duration");
        assert!(
            duration.as_millis() > 1000,
            "fixture should be more than a second long"
        );

        decoder
            .try_seek(duration / 2)
            .expect("mp3 fixture should support seeking");
    }

    #[test]
    fn natural_stop_detected_when_sink_has_no_queued_audio() {
        let (sink, _unused_output) = Player::new();
        // sink.empty() == true immediately — nothing was ever appended.
        let mut state = WorkerState {
            sink: Some(sink),
            path: Some(PathBuf::from("fake/track.mp3")),
            duration_ms: Some(1234),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();

        check_natural_stop(&mut state, &tx);

        let transition = rx.try_recv().expect("expected a natural-stop transition");
        assert_eq!(transition.path.as_deref(), Some("fake/track.mp3"));
        assert_eq!(transition.duration_ms, Some(1234));
        assert!(
            state.sink.is_none(),
            "sink should be torn down, mirroring an explicit stop"
        );
    }

    #[test]
    fn natural_stop_not_detected_while_sink_still_has_queued_audio() {
        let (sink, _unused_output) = Player::new();
        // Bumps len() > 0; the infinite Zero source is never polled/drained in this test.
        sink.append(rodio::source::Zero::new(nz!(1), nz!(44_100)));
        let mut state = WorkerState {
            sink: Some(sink),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();

        check_natural_stop(&mut state, &tx);

        assert!(
            rx.try_recv().is_err(),
            "no transition should fire while audio is still queued"
        );
        assert!(state.sink.is_some(), "sink should be left untouched");
    }

    #[test]
    fn compute_target_offset_ms_prefers_explicit_offset_over_ratio() {
        assert_eq!(
            compute_target_offset_ms(Some(5_000), Some(0.5), Some(10_000)),
            5_000
        );
    }

    #[test]
    fn compute_target_offset_ms_falls_back_to_ratio_when_offset_is_zero() {
        assert_eq!(
            compute_target_offset_ms(None, Some(0.25), Some(8_000)),
            2_000
        );
    }

    #[test]
    fn compute_target_offset_ms_clamps_ratio_outside_unit_range() {
        assert_eq!(
            compute_target_offset_ms(None, Some(1.5), Some(4_000)),
            4_000
        );
    }

    #[test]
    fn compute_target_offset_ms_clamps_explicit_offset_to_duration() {
        assert_eq!(
            compute_target_offset_ms(Some(9_000), None, Some(4_000)),
            4_000
        );
    }

    #[test]
    fn compute_target_offset_ms_defaults_to_zero_without_duration_or_offset() {
        assert_eq!(compute_target_offset_ms(None, None, None), 0);
    }

    #[test]
    fn normalize_and_validate_path_rejects_empty_path() {
        let err = normalize_and_validate_path("   ").unwrap_err();
        assert!(matches!(err, BackendError::Internal(_)));
    }

    #[test]
    fn normalize_and_validate_path_rejects_missing_file() {
        let err = normalize_and_validate_path("/nonexistent/path/to/track.mp3").unwrap_err();
        assert!(matches!(err, BackendError::NotFound(_)));
    }

    #[test]
    fn normalize_and_validate_path_rejects_directory() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio");
        let err = normalize_and_validate_path(dir.to_str().unwrap()).unwrap_err();
        assert!(matches!(err, BackendError::Validation(_)));
    }

    #[test]
    fn normalize_and_validate_path_accepts_existing_file() {
        let normalized = normalize_and_validate_path(mp3_fixture_path().to_str().unwrap())
            .expect("existing file should normalize successfully");
        assert!(normalized.ends_with("track_no_art.mp3"));
    }

    #[test]
    fn snapshot_reports_idle_state_when_no_sink_loaded() {
        let mut state = WorkerState::default();
        let status = snapshot(&mut state);
        assert!(!status.playing);
        assert_eq!(status.position_ms, 0);
        assert_eq!(status.path, None);
        assert_eq!(status.duration_ms, None);
    }

    const TEST_RATE: rodio::SampleRate = nz!(44_100);

    /// A sink with endless mono silence queued, and the queue's output, which a test
    /// pulls in place of the audio device.
    fn loaded_sink() -> (Player, rodio::queue::SourcesQueueOutput) {
        let (sink, output) = Player::new();
        sink.append(rodio::source::Zero::new(nz!(1), TEST_RATE));
        (sink, output)
    }

    /// Lets the "device" play `ms` of audio.
    fn play_audio(output: &mut rodio::queue::SourcesQueueOutput, ms: u64) {
        let samples = (u64::from(TEST_RATE.get()) * ms / 1000) as usize;
        assert_eq!(output.by_ref().take(samples).count(), samples);
    }

    /// The sink reports its position every 5 ms of audio.
    fn assert_near(position_ms: u64, expected_ms: u64) {
        assert!(
            position_ms.abs_diff(expected_ms) <= 10,
            "expected ~{expected_ms} ms, got {position_ms}"
        );
    }

    #[test]
    fn snapshot_clamps_position_to_duration_and_reports_playing() {
        let (sink, mut output) = loaded_sink();
        let mut state = WorkerState {
            sink: Some(sink),
            path: Some(PathBuf::from("fake/track.mp3")),
            duration_ms: Some(10),
            ..Default::default()
        };
        play_audio(&mut output, 500);

        let status = snapshot(&mut state);

        assert!(status.playing);
        assert_eq!(
            status.position_ms, 10,
            "position should clamp to duration_ms"
        );
    }

    #[test]
    fn position_follows_the_played_audio_not_the_clock() {
        let (sink, mut output) = loaded_sink();
        let mut state = WorkerState {
            sink: Some(sink),
            path: Some(PathBuf::from("fake/track.mp3")),
            duration_ms: Some(10_000),
            position_base_ms: 2_000,
            ..Default::default()
        };
        // Time passes but the device plays nothing (a stall): the playhead stays put.
        thread::sleep(Duration::from_millis(50));
        assert_eq!(snapshot(&mut state).position_ms, 2_000);

        play_audio(&mut output, 1_000);
        assert_near(snapshot(&mut state).position_ms, 3_000);
    }

    /// "Playing" a 10 s track that was opened at 2 s, with 1 s of it played.
    fn loaded_state_playing_at_3s() -> (WorkerState, rodio::queue::SourcesQueueOutput) {
        let (sink, mut output) = loaded_sink();
        play_audio(&mut output, 1_000);
        let state = WorkerState {
            sink: Some(sink),
            path: Some(PathBuf::from("fake/track.mp3")),
            duration_ms: Some(10_000),
            position_base_ms: 2_000,
            ..Default::default()
        };
        (state, output)
    }

    #[test]
    fn pause_freezes_position_and_reports_paused() {
        let (mut state, mut output) = loaded_state_playing_at_3s();

        pause_in_worker(&mut state);
        // The sink takes the pause at its next 5 ms report.
        play_audio(&mut output, 10);
        let status = snapshot(&mut state);

        assert!(status.paused);
        assert!(!status.playing);
        assert_near(status.position_ms, 3_000);
        play_audio(&mut output, 500);
        assert_eq!(
            snapshot(&mut state).position_ms,
            status.position_ms,
            "position must not advance while paused"
        );
    }

    #[test]
    fn resume_continues_from_the_paused_position() {
        let (mut state, mut output) = loaded_state_playing_at_3s();
        pause_in_worker(&mut state);
        play_audio(&mut output, 500);
        let paused_at = snapshot(&mut state).position_ms;

        resume_in_worker(&mut state);
        play_audio(&mut output, 250);
        let status = snapshot(&mut state);

        assert!(status.playing);
        assert!(!status.paused);
        assert_near(status.position_ms, paused_at + 250);
    }

    #[test]
    fn pause_and_resume_are_no_ops_when_not_applicable() {
        // Nothing loaded.
        let mut idle = WorkerState::default();
        pause_in_worker(&mut idle);
        resume_in_worker(&mut idle);
        let status = snapshot(&mut idle);
        assert!(!status.playing && !status.paused);

        // Resume while already playing keeps playing.
        let (mut state, _output) = loaded_state_playing_at_3s();
        resume_in_worker(&mut state);
        assert!(snapshot(&mut state).playing);

        // A second pause leaves it paused.
        pause_in_worker(&mut state);
        pause_in_worker(&mut state);
        assert!(snapshot(&mut state).paused);
    }

    #[test]
    fn natural_stop_not_detected_while_paused() {
        let (mut state, _output) = loaded_state_playing_at_3s();
        pause_in_worker(&mut state);
        let (tx, rx) = mpsc::channel();

        check_natural_stop(&mut state, &tx);

        assert!(rx.try_recv().is_err(), "a paused track has not ended");
        assert!(state.sink.is_some(), "paused sink stays loaded");
    }

    #[test]
    fn seeking_the_loaded_track_reports_the_seek_target() {
        let path = mp3_fixture_path();
        let (sink, mut output) = loaded_sink();
        let mut state = WorkerState {
            sink: Some(sink),
            path: Some(normalize_and_validate_path(path.to_str().unwrap()).unwrap()),
            duration_ms: Some(10_000),
            // Opened at 2 s: after the seek the sink's position is the track time itself.
            position_base_ms: 2_000,
            ..Default::default()
        };
        // The seek is carried out by the audio thread: a "device" plays in real time.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let device = {
            let done = done.clone();
            thread::spawn(move || {
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    play_audio(&mut output, 5);
                    thread::sleep(Duration::from_millis(5));
                }
            })
        };
        let (tx, _rx) = mpsc::channel();
        let (reply_tx, reply_rx) = mpsc::channel();

        begin_play_in_worker(
            &mut state,
            &tx,
            path.to_string_lossy().into_owned(),
            Some(5_000),
            None,
            false,
            reply_tx,
        );
        let status = reply_rx.recv().unwrap().expect("seek succeeds");
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        device.join().unwrap();

        assert!(status.playing);
        assert!(
            (5_000..5_500).contains(&status.position_ms),
            "expected ~5000 ms, got {}",
            status.position_ms
        );
    }

    #[test]
    #[cfg_attr(
        coverage,
        ignore = "hardware-facing playback probe can hang under coverage instrumentation"
    )]
    fn open_output_stream_does_not_panic_regardless_of_hardware_availability() {
        // No audio device is guaranteed in CI/sandboxed environments; this only
        // asserts that the ALSA/stderr noise-silencing wrappers unwind cleanly
        // either way (Ok or Err).
        let _ = open_output_stream();
    }

    #[test]
    fn playback_controller_status_reports_idle_before_any_play() {
        let (controller, _transitions) = PlaybackController::new();
        let status = controller.status().expect("status should succeed");
        assert!(!status.playing);
        assert_eq!(status.path, None);
        assert_eq!(status.position_ms, 0);
    }

    #[test]
    fn playback_controller_stop_is_a_no_op_when_nothing_is_loaded() {
        let (controller, _transitions) = PlaybackController::new();
        let status = controller
            .stop()
            .expect("stop should succeed even when idle");
        assert!(!status.playing);
    }

    #[test]
    fn playback_controller_play_path_rejects_missing_file() {
        let (controller, _transitions) = PlaybackController::new();
        let err = controller
            .play_path("/nonexistent/path/to/track.mp3", None, None, false)
            .expect_err("missing file should be rejected before touching audio hardware");
        assert!(matches!(err, BackendError::NotFound(_)));
    }

    #[test]
    fn send_command_reports_worker_unavailable_when_command_channel_is_closed() {
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let controller = PlaybackController {
            tx,
            metronome: Arc::default(),
        };

        let err = controller
            .send_command(
                |reply_tx| PlaybackCommand::Status { reply_tx },
                "testing closed worker",
                Duration::from_millis(1),
            )
            .expect_err("closed command receiver should be reported");

        assert!(matches!(err, BackendError::Internal(msg) if msg.contains("worker unavailable")));
    }

    #[test]
    fn send_command_reports_timeout_when_worker_does_not_reply() {
        let (tx, _rx) = mpsc::channel();
        let controller = PlaybackController {
            tx,
            metronome: Arc::default(),
        };

        let err = controller
            .send_command(
                |reply_tx| PlaybackCommand::Status { reply_tx },
                "testing timeout",
                Duration::from_millis(1),
            )
            .expect_err("unanswered command should time out");

        assert!(
            matches!(err, BackendError::Internal(msg) if msg.contains("timed out") && msg.contains("testing timeout"))
        );
    }

    #[test]
    fn supersede_pending_play_replies_with_error_and_clears_state() {
        let mut state = WorkerState::default();
        let (reply_tx, reply_rx) = mpsc::channel();
        state.pending_play = Some(PendingPlay {
            generation: 1,
            reply_tx,
        });

        supersede_pending_play(&mut state);

        assert!(state.pending_play.is_none());
        let err = reply_rx
            .try_recv()
            .expect("superseded request should get an immediate reply")
            .expect_err("superseded request should be an error, not a playback status");
        assert!(matches!(err, BackendError::Internal(msg) if msg.contains("superseded")));
    }

    #[test]
    fn finish_play_in_worker_drops_a_stale_generation_without_touching_pending_state() {
        let mut state = WorkerState::default();
        let (reply_tx, reply_rx) = mpsc::channel();
        state.pending_play = Some(PendingPlay {
            generation: 5,
            reply_tx,
        });

        // A late DecoderReady for an older, already-superseded generation (e.g. the user
        // skipped tracks while this one's disk open was still in flight).
        finish_play_in_worker(
            &mut state,
            3,
            PathBuf::from("fake/stale.mp3"),
            None,
            None,
            false,
            Err(crate::symphonia_decoder::DecoderError(
                "should never be applied".to_string(),
            )),
        );

        assert!(
            reply_rx.try_recv().is_err(),
            "the still-pending (newer) request should not have been replied to"
        );
        assert!(
            state.pending_play.is_some_and(|p| p.generation == 5),
            "the current pending play should be left untouched"
        );
    }

    #[test]
    fn finish_play_in_worker_reports_decoder_error_for_the_current_generation() {
        let mut state = WorkerState::default();
        let (reply_tx, reply_rx) = mpsc::channel();
        state.pending_play = Some(PendingPlay {
            generation: 7,
            reply_tx,
        });

        finish_play_in_worker(
            &mut state,
            7,
            PathBuf::from("fake/track.mp3"),
            None,
            None,
            false,
            Err(crate::symphonia_decoder::DecoderError("boom".to_string())),
        );

        assert!(
            state.pending_play.is_none(),
            "pending play should be cleared once resolved"
        );
        let err = reply_rx
            .try_recv()
            .expect("the current request should get a reply")
            .expect_err("a decoder error should surface as an error, not a status");
        assert!(
            matches!(err, BackendError::Internal(msg) if msg.contains("decoder error") && msg.contains("boom"))
        );
    }
}
