//! Track analysis: BPM detection, key detection, waveform generation, cover art.

use super::export_helpers::{
    KeptAnalysis, LocalAnalysisResult, LocalTrackForAnalysis, stable_u32_hash,
};
use super::{
    BackendService, LibrarySources, SETTING_UI_BPM_ENGINE, SETTING_UI_KEY_ENGINE,
    has_core_analysis, has_core_analysis_fields,
};
use crate::analysis::{
    AnalysisEngine, AnalysisEngines, BEAT_PIECE_SECS, BpmKeyResult, DetectRequest, DetectionAudio,
    KEY_WINDOW_SECS, OnsetAccumulator, beat_pieces, detect_bpm_key_stratum, key_window,
    onset_envelope,
};
use crate::analysis::{Loudness, LoudnessMeter};
use crate::anlz::row_waveform_from_pwv4;
use crate::anlz::{
    AnlzBundlePaths, ThreeBandLevels, WaveformData, pwv4_payload, write_generated_anlz_bundle,
};
use crate::atomic_write::atomic_write_bytes;
use crate::error::{BackendError, BackendResult};
use crate::i18n::{Text, tr};
use crate::logging::{self, Level};
use crate::models::WarningEntry;
use crate::service::anlz_bundles::fill_seek_index;
use image::imageops::FilterType;
use lofty::file::TaggedFileExt;
use lofty::picture::PictureType;
use lofty::probe::read_from_path;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;
use symphonia::core::errors::Error as SymphoniaError;
use uuid::Uuid;

mod coordinator;
mod job_events;
pub(crate) use coordinator::{AnalysisCoordinatorHandle, FileAnalysis};
pub use coordinator::{AnalysisEvent, AnalysisJobSummary, AnalysisObserver};
pub use job_events::analysis_event_payload;

/// The most mono samples a decode keeps when the file's metadata gives no
/// length: about 9 minutes at 44.1 kHz. Without a length, the waveform can't
/// be drawn as the audio arrives, so it is drawn over what was kept, and the
/// key window and beat pieces are picked within it. With a length, analysis
/// streams a key window and rolling candidate (`decode_for_detection`).
pub(crate) const BPM_KEY_MAX_SAMPLES: usize = 24_000_000;
// Reserved for the OS, the Tauri/WebKit UI process, and other running apps.
const ANALYSIS_MEMORY_HEADROOM_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB
// Extra margin on top of the flat headroom, since per-worker budgets below are estimates.
const ANALYSIS_MEMORY_USABLE_FRACTION: f64 = 0.75;
// stratum-dsp's internal working set (STFT spectrogram, onset/tempogram/chroma
// buffers) dwarfs the ~96MB decode buffer. Each worker thread keeps the freed
// memory of its allocator arena for the whole job (see process_memory.rs), so
// what counts is its high point, not its average. Measured on a release build
// with the opt-in `analysis_memory_batch` test (eval/key_reference.rs):
// 3,783 library tracks, among them hour-long mixes, with 14 workers peaked at
// 18.8GB, ~1.34GB/worker, and held 16-17.7GB once every worker had met its
// larger tracks. That is with the BPM and key detected apart and the key from
// a 3-minute window; detecting both from all of the input took ~2.4GB/worker.
// The budget leaves ~15% over the peak.
const ANALYSIS_MEMORY_PER_WORKER_STRATUM_BYTES: u64 = 1536 * 1024 * 1024;
// Decode and waveform in this process (stratum-dsp doesn't run), plus a
// Node.js/WASM child process per worker. Measured on a release build with 12
// workers: ~0.2GB/worker in this process and up to ~0.8GB per Node worker.
const ANALYSIS_MEMORY_PER_WORKER_ESSENTIA_BYTES: u64 = 1280 * 1024 * 1024;
const ANLZ_DETAIL_BINS_PER_SECOND: f64 = 150.0;
const LIBRARY_ARTWORK_SIZE_PX: u32 = 80;
const DEFAULT_ANALYSIS_BPM_MIN: u32 = 70;
const DEFAULT_ANALYSIS_BPM_MAX: u32 = 180;
const TRACK_ANALYSIS_UPDATE_SQL: &str = r#"
                UPDATE tracks
                SET bpm = COALESCE(?1, bpm),
                    tonality = COALESCE(?2, tonality),
                    tonality_source = COALESCE(?10, tonality_source),
                    duration_ms = COALESCE(?3, duration_ms),
                    artwork_path = COALESCE(?4, artwork_path),
                    waveform_peaks_path = COALESCE(?5, waveform_peaks_path),
                    -- The pipeline that drew the bundle just written.
                    waveform_generation = CASE WHEN ?5 IS NOT NULL THEN ?13
                                               ELSE waveform_generation END,
                    bpm_analyzer = COALESCE(?8, bpm_analyzer),
                    -- A new BPM comes with a new, constant grid, so the tempo
                    -- range of the old one goes with it.
                    bpm_min = CASE WHEN ?1 IS NOT NULL THEN NULL ELSE bpm_min END,
                    bpm_max = CASE WHEN ?1 IS NOT NULL THEN NULL ELSE bpm_max END,
                    first_beat_ms = COALESCE(?9, first_beat_ms),
                    first_beat_ms_source = CASE
                        WHEN ?9 IS NOT NULL THEN 'estimated'
                        ELSE first_beat_ms_source END,
                    loudness_lufs = COALESCE(?11, loudness_lufs),
                    peak_dbfs = COALESCE(?12, peak_dbfs),
                    updated_at = ?6
                WHERE id = ?7
                "#;

/// A SQL boolean expression, true for a `tracks` row that lacks the core
/// analysis fields. This is the exact negation of `has_core_analysis_fields`
/// (waveform peaks path non-empty AND bpm > 0 AND duration_ms > 0), so the
/// "N need analysis" figures shown in the UI (`Track::analysis_ready`,
/// `GetPlaylistTracksData::unanalyzed_count`, the
/// source-folder "analyzed" dot) and the set actually picked for auto-analysis
/// always agree. A playlist's figures and analysis also count a track whose
/// local analysis files are gone (`load_playlist_tracks_ordered`). Key (`tonality`) and embedded artwork are deliberately NOT
/// gated here -- backfilling those is a hydration concern, not "needs analysis".
pub(crate) const MISSING_CORE_ANALYSIS_SQL: &str = "(COALESCE(TRIM(waveform_peaks_path), '') = '' \
     OR bpm IS NULL OR bpm <= 0 \
     OR duration_ms IS NULL OR duration_ms <= 0)";

/// The BPM and key engines: the requested ones, else the settings, else
/// stratum.
fn resolve_analysis_engines(
    conn: &rusqlite::Connection,
    requested_bpm: Option<&str>,
    requested_key: Option<&str>,
) -> AnalysisEngines {
    let resolve = |requested: Option<&str>, setting: &str| {
        let raw = requested
            .map(str::to_string)
            .or_else(|| crate::service::app_setting(conn, setting).ok().flatten());
        raw.map_or(AnalysisEngine::Stratum, |raw| {
            AnalysisEngine::from_setting(&raw)
        })
    };
    AnalysisEngines {
        bpm: resolve(requested_bpm, SETTING_UI_BPM_ENGINE),
        key: resolve(requested_key, SETTING_UI_KEY_ENGINE),
    }
}

/// Dispatch BPM/key detection: each engine detects what `engines` gives it
/// and `request` asks for. Essentia detects from all of `samples`.
fn detect_bpm_key(
    engines: AnalysisEngines,
    audio: &DetectionAudio,
    request: &DetectRequest,
) -> BackendResult<BpmKeyResult> {
    let mut detected = BpmKeyResult::default();
    for engine in [AnalysisEngine::Stratum, AnalysisEngine::Essentia] {
        let part = DetectRequest {
            detect_bpm: request.detect_bpm && engines.bpm == engine,
            detect_key: request.detect_key && engines.key == engine,
            ..*request
        };
        if !part.detect_bpm && !part.detect_key {
            continue;
        }
        let found = detect_bpm_key_with(engine, audio, &part)?;
        detected.bpm = detected.bpm.or(found.bpm);
        detected.first_beat_ms = detected.first_beat_ms.or(found.first_beat_ms);
        detected.key = detected.key.or(found.key);
    }
    Ok(detected)
}

fn detect_bpm_key_with(
    engine: AnalysisEngine,
    audio: &DetectionAudio,
    request: &DetectRequest,
) -> BackendResult<BpmKeyResult> {
    match engine {
        AnalysisEngine::Stratum => Ok(detect_bpm_key_stratum(audio, request)?),
        AnalysisEngine::Essentia => {
            let result =
                detect_bpm_key_with_essentia_js(&audio.window, audio.sample_rate, request)?;
            let Some(result) = result else {
                return Err(BackendError::Internal(
                    "Essentia analysis returned no result; no fallback engine applied".to_string(),
                ));
            };
            if !essentia_result_has_detected_values(&result) {
                return Err(BackendError::Internal(
                    "Essentia analysis returned empty BPM/key result; no fallback engine applied"
                        .to_string(),
                ));
            }
            // Essentia's beats count from the window's start; the first beat
            // is placed on the track's start as for stratum's BPM.
            let window_start_ms = audio.window_start as f64 * 1000.0 / f64::from(audio.sample_rate);
            let first_beat_ms = result
                .bpm
                .and_then(|bpm| audio.place_first_beat(bpm))
                .map(|secs| secs * 1000.0)
                .or_else(|| result.first_beat_ms.map(|ms| ms + window_start_ms))
                .map(|ms| ms.round() as u32);
            Ok(BpmKeyResult {
                bpm: result.bpm,
                key: result.key,
                first_beat_ms,
            })
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct EssentiaResult {
    ok: bool,
    #[serde(default)]
    bpm: Option<f64>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    first_beat_ms: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct AnalyzeTrackProgress {
    pub current: usize,
    pub total: usize,
    pub track_id: String,
    pub track_title: String,
    pub file_path: String,
    pub bpm: Option<f64>,
    pub bpm_analyzer: Option<String>,
    pub key: Option<String>,
    /// Where `key` came from (`Track::key_source`); none for a kept key.
    pub key_source: Option<String>,
    /// `key` in the user's display notation + colour group; filled once per
    /// event by the coordinator (see `key_notation`).
    pub key_display: Option<String>,
    pub key_color: Option<u8>,
    pub artwork_path: Option<String>,
    pub waveform_peaks_path: Option<String>,
    pub waveform_preview: Option<Vec<u8>>,
    pub duration_ms: Option<u64>,
    pub track_ready: bool,
    /// First event of a track: a worker just picked it up. Sent before the
    /// decode so the row shows "analyzing" for the whole time it is worked on,
    /// not only from its first finished piece.
    pub track_started: bool,
    /// On the `track_started` event: this run replaces the track's BPM / key,
    /// so the row clears them until the fresh values arrive.
    pub reanalysis: bool,
    pub failed: bool,
    /// Authoritative "this track now has its core analysis" -- same rule as
    /// `Track::analysis_ready`. The frontend patches rows from this and never
    /// recomputes readiness itself.
    pub analysis_ready: bool,
    pub error_message: Option<String>,
    pub library_total_duration_ms: Option<u64>,
    pub library_duration_unknown_count: Option<usize>,
    /// On the track-ready event: the track's library row as saved (or as it
    /// was, when the analysis failed), whole, for the frontend to show as is.
    pub track: Option<crate::models::Track>,
}

#[derive(Debug, Clone, Default)]
struct TrackPartialUpdate {
    bpm: Option<f64>,
    bpm_analyzer: Option<String>,
    key: Option<String>,
    key_source: Option<String>,
    artwork_path: Option<String>,
    waveform_preview: Option<Vec<u8>>,
    duration_ms: Option<u64>,
}

fn build_partial_progress(
    current: usize,
    total: usize,
    track_id: String,
    track_title: String,
    file_path: String,
    update: TrackPartialUpdate,
) -> AnalyzeTrackProgress {
    AnalyzeTrackProgress {
        current,
        total,
        track_id,
        track_title,
        file_path,
        bpm: update.bpm,
        bpm_analyzer: update.bpm_analyzer,
        key: update.key,
        key_source: update.key_source,
        key_display: None,
        key_color: None,
        artwork_path: update.artwork_path,
        waveform_peaks_path: None,
        waveform_preview: update.waveform_preview,
        duration_ms: update.duration_ms,
        track_ready: false,
        track_started: false,
        reanalysis: false,
        failed: false,
        analysis_ready: false,
        error_message: None,
        library_total_duration_ms: None,
        library_duration_unknown_count: None,
        track: None,
    }
}

fn build_started_progress(
    current: usize,
    total: usize,
    track: &LocalTrackForAnalysis,
) -> AnalyzeTrackProgress {
    AnalyzeTrackProgress {
        track_started: true,
        reanalysis: track.reanalysis,
        ..build_partial_progress(
            current,
            total,
            track.id.clone(),
            track.title.clone(),
            track.file_path.clone(),
            TrackPartialUpdate::default(),
        )
    }
}

fn build_done_progress_success(
    current: usize,
    total: usize,
    track: &LocalTrackForAnalysis,
    local: &LocalAnalysisResult,
) -> AnalyzeTrackProgress {
    AnalyzeTrackProgress {
        current,
        total,
        track_id: track.id.clone(),
        track_title: track.title.clone(),
        file_path: track.file_path.clone(),
        bpm: local.bpm,
        bpm_analyzer: local.bpm_analyzer.clone(),
        key: local.key.clone(),
        key_source: local.key_source.clone(),
        key_display: None,
        key_color: None,
        artwork_path: local.artwork_path.clone(),
        waveform_peaks_path: local.waveform_peaks_path.clone(),
        waveform_preview: local.waveform_preview.clone(),
        duration_ms: local.duration_ms,
        track_ready: true,
        track_started: false,
        reanalysis: false,
        failed: false,
        analysis_ready: has_core_analysis_fields(
            local.waveform_peaks_path.as_deref(),
            local.bpm,
            local.duration_ms,
        ),
        error_message: None,
        library_total_duration_ms: None,
        library_duration_unknown_count: None,
        track: None,
    }
}

fn build_done_progress_error(
    current: usize,
    total: usize,
    track: &LocalTrackForAnalysis,
    error_message: String,
) -> AnalyzeTrackProgress {
    AnalyzeTrackProgress {
        current,
        total,
        track_id: track.id.clone(),
        track_title: track.title.clone(),
        file_path: track.file_path.clone(),
        bpm: None,
        bpm_analyzer: None,
        key: None,
        key_source: None,
        key_display: None,
        key_color: None,
        artwork_path: None,
        waveform_peaks_path: None,
        waveform_preview: None,
        duration_ms: None,
        track_ready: true,
        track_started: false,
        reanalysis: false,
        failed: true,
        analysis_ready: false,
        error_message: Some(error_message),
        library_total_duration_ms: None,
        library_duration_unknown_count: None,
        track: None,
    }
}

fn normalize_essentia_result(mut r: EssentiaResult) -> EssentiaResult {
    // Mirror AppBpmFinder display behavior: integer BPM.
    if let Some(v) = r.bpm {
        r.bpm = Some(v.round());
    }
    r
}

fn essentia_result_has_detected_values(result: &EssentiaResult) -> bool {
    if result.bpm.is_some() {
        return true;
    }
    result
        .key
        .as_ref()
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EssentiaWorkerConfig {
    node_bin: PathBuf,
    runner_path: PathBuf,
}

/// AppImage's `AppRun` prepends the mounted AppDir's own `usr/lib` to
/// `LD_LIBRARY_PATH` so our bundled libs load correctly — but that env var is
/// inherited by every child process we spawn, including the system `node`
/// binary we shell out to for the essentia engine. The AppDir bundles its own
/// (older) `libcrypto.so.3` for backend Rust deps, which shadows the system's
/// newer OpenSSL and breaks system `node` (built against a newer OpenSSL ABI)
/// when it's launched with our environment. Strip AppDir-rooted entries so
/// external system binaries link against the system's own libraries.
fn strip_appimage_lib_path(cmd: &mut Command) {
    let Some(appdir) = std::env::var("APPDIR").ok().filter(|d| !d.is_empty()) else {
        return;
    };
    let Ok(ld_library_path) = std::env::var("LD_LIBRARY_PATH") else {
        return;
    };
    let filtered: Vec<&str> = ld_library_path
        .split(':')
        .filter(|entry| !entry.is_empty() && !entry.starts_with(&appdir))
        .collect();
    if filtered.is_empty() {
        cmd.env_remove("LD_LIBRARY_PATH");
    } else {
        cmd.env("LD_LIBRARY_PATH", filtered.join(":"));
    }
}

struct EssentiaNodeWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl EssentiaNodeWorker {
    fn spawn(config: &EssentiaWorkerConfig) -> BackendResult<Self> {
        let mut command = Command::new(&config.node_bin);
        command
            .arg(&config.runner_path)
            .arg("--worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        crate::essentia_runtime::apply_node_modules(&mut command);
        strip_appimage_lib_path(&mut command);
        crate::utils::suppress_console_window(&mut command);
        let mut child = command.spawn().map_err(|err| {
            BackendError::Internal(format!("Failed to launch BPM/key analysis worker: {err}"))
        })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            BackendError::Internal("BPM/key analysis worker missing stdin pipe".to_string())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            BackendError::Internal("BPM/key analysis worker missing stdout pipe".to_string())
        })?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    fn request(&mut self, args: &serde_json::Value) -> BackendResult<Vec<u8>> {
        self.stdin.write_all(args.to_string().as_bytes())?;
        self.stdin.write_all(b"\n")?;
        self.stdin.flush()?;

        let mut line = String::new();
        let read = self.stdout.read_line(&mut line)?;
        if read == 0 {
            return Err(BackendError::Internal(
                "BPM/key analysis worker closed stdout unexpectedly".to_string(),
            ));
        }
        Ok(line.into_bytes())
    }

    fn terminate(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for EssentiaNodeWorker {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[derive(Default)]
struct EssentiaWorkerPoolState {
    /// What the idle workers were started with.
    config: Option<EssentiaWorkerConfig>,
    idle: Vec<EssentiaNodeWorker>,
}

/// Node workers kept running between tracks, so each track doesn't pay for
/// starting Node and loading the WASM module. The pool has no size of its
/// own: a request takes an idle worker or starts one, so it holds as many as
/// were ever busy at once, which the analysis coordinator's worker budget
/// bounds.
#[derive(Default)]
struct EssentiaWorkerPool {
    state: Mutex<EssentiaWorkerPoolState>,
}

impl EssentiaWorkerPool {
    fn invoke(
        &self,
        config: &EssentiaWorkerConfig,
        args: &serde_json::Value,
    ) -> BackendResult<Vec<u8>> {
        let mut worker = match self.take_idle(config) {
            Some(worker) => worker,
            None => EssentiaNodeWorker::spawn(config)?,
        };
        let result = worker.request(args);
        // A worker that failed a request is dropped, which kills it.
        if result.is_ok() {
            self.put_idle(worker, config);
        }
        result
    }

    /// An idle worker started with `config`. Workers started with anything
    /// else (Essentia was reinstalled or moved) are dropped.
    fn take_idle(&self, config: &EssentiaWorkerConfig) -> Option<EssentiaNodeWorker> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.config.as_ref() != Some(config) {
            state.idle.clear();
            state.config = Some(config.clone());
        }
        state.idle.pop()
    }

    fn put_idle(&self, worker: EssentiaNodeWorker, config: &EssentiaWorkerConfig) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.config.as_ref() == Some(config) {
            state.idle.push(worker);
        }
    }

    fn reset(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.config = None;
        state.idle.clear();
    }
}

/// Stops the idle Node workers: called when an analysis job ends, so their
/// memory isn't held while nothing is analyzed.
pub(super) fn stop_essentia_workers() {
    essentia_worker_pool().reset();
}

fn essentia_worker_pool() -> &'static EssentiaWorkerPool {
    static POOL: OnceLock<EssentiaWorkerPool> = OnceLock::new();
    POOL.get_or_init(EssentiaWorkerPool::default)
}

/// `"70-180"` (or `" 70 - 180 "`) -> `(70, 180)`; `None` for anything else.
fn parse_bpm_range_str(range: &str) -> Option<(u32, u32)> {
    let (lo, hi) = range.split_once('-')?;
    Some((lo.trim().parse().ok()?, hi.trim().parse().ok()?))
}

/// The settings' BPM range, else 70-180.
fn resolve_analysis_bpm_range(bpm_range: Option<&str>) -> (u32, u32) {
    match bpm_range.and_then(parse_bpm_range_str) {
        Some((min, max)) if min != 0 && min < max => (min, max),
        _ => (DEFAULT_ANALYSIS_BPM_MIN, DEFAULT_ANALYSIS_BPM_MAX),
    }
}

/// The BPM range analysis detects in, from the settings.
pub(super) fn analysis_bpm_range(conn: &rusqlite::Connection) -> (u32, u32) {
    let range = crate::service::app_setting(conn, crate::service::SETTING_UI_ANALYSIS_BPM_RANGE)
        .ok()
        .flatten();
    resolve_analysis_bpm_range(range.as_deref())
}

fn elapsed_ms_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl BackendService {
    /// Live library-duration-total baseline: the library as filtered (its
    /// sources plus the frontend's search query), so `on_progress` can push an
    /// up-to-date total as each track finishes, instead of the frontend
    /// recomputing it locally from a possibly-partial (paginated) view. A
    /// library with no sources set opts this out at no extra cost -- the two
    /// progress fields just stay `None`.
    fn library_duration_context(
        &self,
        conn: &rusqlite::Connection,
        query: &str,
        in_job: &HashSet<&str>,
    ) -> BackendResult<Option<LibraryDurationContext>> {
        let sources = LibrarySources::load(conn)?;
        if sources.listed_roots().is_empty() && !sources.external().any() {
            return Ok(None);
        }
        let visible = self.compute_visible_library_tracks(conn, query)?;
        let visible_track_ids: std::collections::HashSet<String> =
            visible.iter().map(|t| t.id.clone()).collect();
        let mut total_ms: u64 = 0;
        let mut known_count: usize = 0;
        for track in &visible {
            if in_job.contains(track.id.as_str()) {
                continue;
            }
            let has_duration = track.duration_ms.map(|d| d > 0).unwrap_or(false);
            let countable = has_core_analysis(track) || (track.rekordbox_db_source && has_duration);
            if countable && let Some(d) = track.duration_ms {
                total_ms += d;
                known_count += 1;
            }
        }
        Ok(Some(LibraryDurationContext {
            visible_track_ids,
            total_ms,
            known_count,
        }))
    }

    /// The tracks a library-filter analysis (`scope_to_library_filter`) picks:
    /// the ones the library shows for `query` that still need core analysis.
    pub(super) fn library_filter_unanalyzed_track_ids(
        &self,
        conn: &rusqlite::Connection,
        query: &str,
    ) -> BackendResult<Vec<String>> {
        let visible = self.compute_visible_library_tracks(conn, query)?;
        Ok(visible
            .iter()
            // Any track missing core analysis gets it, an imported library's
            // too (what it brought along is kept). Not a file the scan
            // couldn't index (a browse-only row, `id == file_path`): there's
            // no track to analyze.
            .filter(|track| !has_core_analysis(*track) && track.id != track.file_path)
            .map(|track| track.id.clone())
            .collect())
    }
}

/// Tracks the live "library duration total" across an analysis job: the
/// set of track ids currently visible under the frontend's active library
/// filter (source roots / master.db / search query), and a running
/// total/known-count seeded from every *other* currently-countable visible
/// track (the job's own tracks are excluded from the seed so a
/// re-analyzed track isn't counted twice -- once from the seed, once from
/// its own "done" event below).
struct LibraryDurationContext {
    visible_track_ids: std::collections::HashSet<String>,
    total_ms: u64,
    known_count: usize,
}

fn incomplete_analysis_reason(local: &LocalAnalysisResult, render: fn(&Text) -> String) -> String {
    let mut missing = Vec::new();
    if !local.bpm.is_some_and(|bpm| bpm > 0.0) {
        missing.push(render(&tr::analysis_incomplete_no_bpm()));
    }
    if !local.duration_ms.is_some_and(|ms| ms > 0) {
        missing.push(render(&tr::analysis_incomplete_no_duration()));
    }
    if local
        .waveform_peaks_path
        .as_deref()
        .is_none_or(|p| p.trim().is_empty())
    {
        missing.push(render(&tr::analysis_incomplete_no_waveform()));
    }
    missing.join(", ")
}

/// The track tables' small waveform of `waveform`, once its bundle is
/// written: built from the `PWV4` the bundle writer writes for it, so the
/// row shows during analysis exactly what it shows once read back.
fn waveform_preview_if_persisted(
    waveform: &WaveformData,
    waveform_peaks_path: &Option<String>,
) -> Option<Vec<u8>> {
    waveform_peaks_path
        .as_ref()
        .map(|_| row_waveform_from_pwv4(&pwv4_payload(waveform)))
}

/// The fewest bins a waveform is drawn with, whatever the track's length: the
/// preview chunks (`PWAV`'s 400 entries, `PWV4`'s 1,200) are resampled from
/// them, so a short track still gets a bin per entry.
const MIN_WAVEFORM_BINS: usize = 2400;

pub(crate) fn waveform_detail_entries_for_duration(duration_ms: u64) -> usize {
    (((duration_ms as f64 / 1000.0) * ANLZ_DETAIL_BINS_PER_SECOND).ceil() as usize)
        .saturating_add(4)
        .max(400)
}

pub(crate) fn waveform_detail_bins_for_duration(duration_ms: u64) -> usize {
    waveform_detail_entries_for_duration(duration_ms).max(MIN_WAVEFORM_BINS)
}

fn resolve_persisted_artwork(path: &Path, artwork_dir: &Path, track_id: &str) -> Option<String> {
    extract_embedded_cover_art_bytes(path)
        .as_deref()
        .and_then(|bytes| {
            persist_library_artwork_thumbnail_from_bytes(bytes, artwork_dir, track_id)
        })
        .or_else(|| {
            discover_cover_art_path(path)
                .or_else(|| discover_cover_art_in_parent(path))
                .as_deref()
                .and_then(|found| persist_library_artwork_thumbnail(found, artwork_dir, track_id))
        })
}

/// Where a stored BPM / key came from, when it didn't come from this app's
/// analysis: the user's own edit, or an import.
const KEPT_VALUE_SOURCES: &[&str] = &["user", "mixxx", "rekordbox"];

/// The BPM / key an analysis run keeps instead of replacing. The first
/// analysis of a track (it has no waveform yet) keeps a value the user set or
/// an import brought in -- a DJ's corrected BPM or key from rekordbox / Mixxx
/// -- and only fills in what's missing. Analyzing a track that already has
/// its waveform is a reanalysis: it replaces them with the app's detection,
/// which is how a user resets them.
pub(crate) fn kept_analysis_values(
    has_waveform: bool,
    bpm: Option<f64>,
    bpm_source: Option<&str>,
    key: Option<&str>,
    key_source: Option<&str>,
) -> KeptAnalysis {
    if has_waveform {
        return KeptAnalysis::default();
    }
    let kept_source =
        |source: Option<&str>| source.is_some_and(|s| KEPT_VALUE_SOURCES.contains(&s));
    KeptAnalysis {
        bpm: bpm.filter(|b| *b > 0.0).filter(|_| kept_source(bpm_source)),
        key: key
            .and_then(crate::utils::non_blank)
            .filter(|_| kept_source(key_source))
            .map(str::to_string),
    }
}

const ANALYSIS_TRACK_COLS: &str = "id, title, file_path, bpm, bpm_analyzer, tonality, tonality_source, waveform_peaks_path, first_beat_ms, first_beat_ms_source";

fn row_to_track_for_analysis(row: &rusqlite::Row<'_>) -> rusqlite::Result<LocalTrackForAnalysis> {
    // A waveform whose files are gone or damaged counts as none: analyzing that track
    // restores them, a first analysis that keeps edited and imported values.
    let has_waveform = crate::service::usb::stick_files::usable_library_bundle(
        row.get::<_, Option<String>>(7)?.as_deref(),
    )
    .is_some();
    let existing_first_beat_ms = row
        .get::<_, Option<i64>>(8)?
        .and_then(|ms| u32::try_from(ms).ok());
    let bpm_source: Option<String> = row.get(4)?;
    let kept = kept_analysis_values(
        has_waveform,
        row.get(3)?,
        bpm_source.as_deref(),
        row.get::<_, Option<String>>(5)?.as_deref(),
        row.get::<_, Option<String>>(6)?.as_deref(),
    );
    // Like the BPM and key, a first beat set in the cue editor is kept by the
    // first analysis and replaced by a reanalysis. An imported one is kept
    // only with the BPM imported alongside it: it lines up with that BPM's
    // grid.
    let kept_first_beat_ms = match row.get::<_, Option<String>>(9)?.as_deref() {
        Some("user") if !has_waveform => existing_first_beat_ms,
        Some(source) if kept.bpm.is_some() && bpm_source.as_deref() == Some(source) => {
            existing_first_beat_ms
        }
        _ => None,
    };
    Ok(LocalTrackForAnalysis {
        id: row.get(0)?,
        title: row.get(1)?,
        file_path: row.get(2)?,
        kept,
        existing_first_beat_ms,
        kept_first_beat_ms,
        reanalysis: has_waveform,
    })
}

pub(crate) fn collect_tracks_for_analysis(
    conn: &rusqlite::Connection,
    requested_track_ids: &[String],
) -> BackendResult<Vec<LocalTrackForAnalysis>> {
    if requested_track_ids.is_empty() {
        let sql = format!(
            r#"
            SELECT {ANALYSIS_TRACK_COLS}
            FROM tracks
            WHERE {MISSING_CORE_ANALYSIS_SQL}
            ORDER BY updated_at ASC
            "#,
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_track_for_analysis)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        return Ok(out);
    }

    let mut ordered_ids = Vec::<String>::new();
    let mut seen = std::collections::HashSet::<String>::new();
    for raw in requested_track_ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if seen.insert(id.to_string()) {
            ordered_ids.push(id.to_string());
        }
    }
    if ordered_ids.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; ordered_ids.len()].join(", ");
    let sql = format!("SELECT {ANALYSIS_TRACK_COLS} FROM tracks WHERE id IN ({placeholders})");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        rusqlite::params_from_iter(ordered_ids.iter()),
        row_to_track_for_analysis,
    )?;

    let mut by_id = std::collections::HashMap::<String, LocalTrackForAnalysis>::new();
    for row in rows {
        let track = row?;
        by_id.insert(track.id.clone(), track);
    }

    let mut out = Vec::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        if let Some(track) = by_id.remove(&id) {
            out.push(track);
        }
    }
    Ok(out)
}

fn analyze_track_with_usb_fallback_with_updates<F>(
    track: &LocalTrackForAnalysis,
    waveform_dir: &Path,
    artwork_dir: &Path,
    bpm_params: BpmDetectionParams,
    mut on_update: F,
) -> BackendResult<LocalAnalysisResult>
where
    F: FnMut(TrackPartialUpdate),
{
    analyze_local_track_with_updates(track, waveform_dir, artwork_dir, bpm_params, &mut on_update)
}

pub(crate) fn resolve_analysis_parallelism_budget_with_cap(
    cpu_workers: usize,
    cap: Option<usize>,
) -> usize {
    let budget = cpu_workers.saturating_sub(2).max(1);
    match cap {
        Some(c) if c > 0 => budget.min(c),
        _ => budget,
    }
}

fn analysis_cancelled_warning(analyzed: usize, total: usize) -> WarningEntry {
    logging::log_text(
        Level::Info,
        "analysis",
        "analysis.cancelled",
        &tr::analysis_cancelled(analyzed, total),
    )
}

/// How many tracks may be analyzed at once.
fn analysis_capacity(engine: AnalysisEngines) -> usize {
    let cpu_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let cap = resolve_worker_cap_for_engine(engine);
    let budget = resolve_analysis_parallelism_budget_with_cap(cpu_workers, cap.combined);
    let line = format!(
        "worker budget: engine={engine:?} cpu_workers={cpu_workers} memory_cap={:?} env_cap={:?} budget={budget}",
        cap.memory_cap, cap.env_cap,
    );
    logging::debug("analysis", line);
    budget
}

fn analysis_worker_cap_from_env() -> Option<usize> {
    std::env::var("DJTKIT_ANALYSIS_MAX_WORKERS")
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
}

/// Bytes considered safe to hand to analysis workers: total available memory
/// minus a flat OS/UI headroom, then trimmed by a further safety margin since
/// the per-worker budgets below are estimates, not hard limits.
fn resolve_usable_analysis_bytes(available_bytes: u64) -> u64 {
    let after_headroom = available_bytes.saturating_sub(ANALYSIS_MEMORY_HEADROOM_BYTES);
    (after_headroom as f64 * ANALYSIS_MEMORY_USABLE_FRACTION) as u64
}

/// Pure, deterministic memory-based worker cap. Never returns 0 so a batch
/// can always make forward progress with at least one worker. `bytes_per_worker
/// == 0` is treated as "no cap" to avoid a division by zero.
pub(crate) fn resolve_memory_worker_cap(available_bytes: u64, bytes_per_worker: u64) -> usize {
    if bytes_per_worker == 0 {
        return usize::MAX;
    }
    (resolve_usable_analysis_bytes(available_bytes) / bytes_per_worker).max(1) as usize
}

/// The per-worker memory budget for the given engines, in bytes: stratum's
/// whenever it detects either one, since it holds the most.
fn analysis_bytes_per_worker(engines: AnalysisEngines) -> u64 {
    if engines.uses(AnalysisEngine::Stratum) {
        ANALYSIS_MEMORY_PER_WORKER_STRATUM_BYTES
    } else {
        ANALYSIS_MEMORY_PER_WORKER_ESSENTIA_BYTES
    }
}

/// Whether there's currently enough memory headroom to start one more
/// analysis job for the given engine. Unlike `resolve_memory_worker_cap`
/// (which always allows at least one worker so a batch never stalls), this
/// has no floor -- the coordinator uses it to hold the next track back while
/// others run, and starts it anyway when none do.
pub(crate) fn has_memory_headroom_for_engine(engine: AnalysisEngines) -> bool {
    match available_system_memory_bytes() {
        Some(available) => {
            resolve_usable_analysis_bytes(available) >= analysis_bytes_per_worker(engine)
        }
        None => true,
    }
}

/// Reads current available system memory in bytes. Supports a debug/test
/// override so behavior can be exercised without an actual low-RAM host.
fn available_system_memory_bytes() -> Option<u64> {
    if let Ok(raw) = std::env::var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES")
        && let Some(parsed) = raw.trim().parse::<u64>().ok().filter(|v| *v > 0)
    {
        return Some(parsed);
    }
    let mut sys = sysinfo::System::new().ok()?;
    sys.refresh_memory();
    let bytes = sys.available_memory();
    (bytes > 0).then_some(bytes)
}

/// Combine two optional worker caps by taking the tighter (smaller) bound.
fn combine_worker_caps(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

fn memory_worker_cap(bytes_per_worker: u64) -> Option<usize> {
    available_system_memory_bytes().map(|bytes| resolve_memory_worker_cap(bytes, bytes_per_worker))
}

/// The memory/env worker caps for a given engine, broken down for debug
/// logging as well as combined.
struct WorkerCapBreakdown {
    memory_cap: Option<usize>,
    env_cap: Option<usize>,
    combined: Option<usize>,
}

fn resolve_worker_cap_for_engine(engine: AnalysisEngines) -> WorkerCapBreakdown {
    let bytes_per_worker = analysis_bytes_per_worker(engine);
    let memory_cap = memory_worker_cap(bytes_per_worker);
    let env_cap = analysis_worker_cap_from_env();
    WorkerCapBreakdown {
        memory_cap,
        env_cap,
        combined: combine_worker_caps(env_cap, memory_cap),
    }
}

#[derive(Debug, Clone, Copy)]
struct BpmDetectionParams {
    bpm_min: u32,
    bpm_max: u32,
    engines: AnalysisEngines,
}

fn analyze_local_track_with_updates(
    track: &LocalTrackForAnalysis,
    waveform_dir: &Path,
    artwork_dir: &Path,
    bpm_params: BpmDetectionParams,
    on_update: &mut dyn FnMut(TrackPartialUpdate),
) -> BackendResult<LocalAnalysisResult> {
    let LocalTrackForAnalysis {
        id: track_id,
        file_path,
        kept,
        existing_first_beat_ms,
        kept_first_beat_ms,
        ..
    } = track;
    let BpmDetectionParams {
        bpm_min,
        bpm_max,
        engines,
    } = bpm_params;
    let mut timing = AnalysisStageTimer::new(track_id);
    let path = PathBuf::from(file_path);
    if !path.exists() {
        return Err(BackendError::NotFound(tr::error_audio_file_not_found(
            path.display(),
        )));
    }

    // Each piece is sent as soon as it is known, in the row's column order:
    // the cover, then the waveform and the length (from the decode), then BPM
    // / key after their detection, the slow part. The analysis bundle needs
    // the BPM and first beat, so it is written only after that.
    let mut persisted_artwork = None;
    let core = analyze_audio_core(
        &path,
        &CoreRequest {
            kept_bpm: kept.bpm,
            kept_first_beat_ms: *kept_first_beat_ms,
            existing_first_beat_ms: *existing_first_beat_ms,
            detect_key: kept.key.is_none(),
            detection_required: true,
            bpm_min,
            bpm_max,
            engines,
        },
        &mut |waveform, duration_ms| {
            timing.finish_stage("decode");
            persisted_artwork = resolve_persisted_artwork(&path, artwork_dir, track_id);
            if persisted_artwork.is_some() {
                on_update(TrackPartialUpdate {
                    artwork_path: persisted_artwork.clone(),
                    ..TrackPartialUpdate::default()
                });
            }
            if !waveform.peaks.is_empty() {
                on_update(TrackPartialUpdate {
                    waveform_preview: Some(row_waveform_from_pwv4(&pwv4_payload(waveform))),
                    ..TrackPartialUpdate::default()
                });
            }
            if duration_ms.is_some() {
                on_update(TrackPartialUpdate {
                    duration_ms,
                    ..TrackPartialUpdate::default()
                });
            }
            timing.finish_stage("artwork, duration, waveform and notifications");
        },
    )?;
    timing.finish_stage("BPM, key and first beat");
    let CoreAnalysis {
        waveform,
        duration_ms,
        bpm,
        key: detected_key,
        first_beat_ms,
        first_beat_estimated,
        loudness,
    } = core;
    // A kept BPM / key wins over the detection, in the DB and in the beat grid
    // written below. `bpm_analyzer` / `key_source` stay unset for a kept value
    // so the column keeps saying where it came from; a detected one replaces
    // the old source, or a later import would take the key for its own.
    let bpm_analyzer = bpm
        .filter(|_| kept.bpm.is_none())
        .map(|_| engines.bpm.bpm_analyzer().to_string());
    let key = kept.key.clone().or(detected_key);
    let key_source = key
        .as_ref()
        .filter(|_| kept.key.is_none())
        .map(|_| engines.key.bpm_analyzer().to_string());
    let bundle_paths = local_analysis_bundle_paths(waveform_dir, track_id, file_path);
    let waveform_peaks_path =
        if let Some(duration_ms) = duration_ms.filter(|_| !waveform.peaks.is_empty()) {
            // Cues (if the track was previously edited) are baked into the cache
            // by `save_track_analysis_edits`; a fresh analysis writes an empty cue
            // list and the next save/export re-applies them.
            write_track_bundle(
                &TrackBundle {
                    waveform: &waveform,
                    track_path: "",
                    bpm,
                    duration_ms,
                    first_beat_ms,
                    cues: &[],
                },
                &bundle_paths,
                &path,
            )?;
            Some(bundle_paths.dat_path.to_string_lossy().to_string())
        } else {
            None
        };
    let waveform_preview = waveform_preview_if_persisted(&waveform, &waveform_peaks_path);
    timing.finish_stage("analysis files and MP3 seek index");

    if bpm.is_some() || key.is_some() {
        on_update(TrackPartialUpdate {
            bpm,
            bpm_analyzer: bpm_analyzer.clone(),
            key: key.clone(),
            key_source: key_source.clone(),
            ..TrackPartialUpdate::default()
        });
    }
    timing.finish_stage("final notification");

    Ok(LocalAnalysisResult {
        bpm,
        bpm_analyzer,
        key,
        key_source,
        first_beat_ms,
        first_beat_estimated,
        duration_ms,
        artwork_path: persisted_artwork,
        waveform_peaks_path,
        waveform_preview,
        loudness,
    })
}

/// File-log diagnostics: identify slow stages without logging audio paths or
/// adding progress events to the UI. Each timestamp starts after log emission.
struct AnalysisStageTimer<'a> {
    track_id: &'a str,
    started: Instant,
}

impl<'a> AnalysisStageTimer<'a> {
    fn new(track_id: &'a str) -> Self {
        Self {
            track_id,
            started: Instant::now(),
        }
    }

    fn finish_stage(&mut self, stage: &str) {
        logging::debug(
            "analysis",
            format!(
                "track={} stage={stage} elapsed_ms={}",
                self.track_id,
                self.started.elapsed().as_millis()
            ),
        );
        self.started = Instant::now();
    }
}

/// The track's first beat after analysis, and whether this analysis placed
/// it (`false` for a kept one, or the existing one when the audio gives none).
fn first_beat_for_saved_bpm(
    audio: &DetectionAudio,
    kept_bpm: Option<f64>,
    detected_first_beat_ms: Option<u32>,
    existing_first_beat_ms: Option<u32>,
    kept_first_beat_ms: Option<u32>,
) -> (Option<u32>, bool) {
    if kept_first_beat_ms.is_some() {
        return (kept_first_beat_ms, false);
    }
    let placed = match kept_bpm {
        Some(bpm) => audio
            .place_first_beat(bpm)
            .map(|secs| (secs * 1000.0).round() as u32),
        None => detected_first_beat_ms,
    };
    match placed {
        Some(ms) => (Some(ms), true),
        None => (existing_first_beat_ms, false),
    }
}

/// What [`analyze_audio_core`] keeps instead of detecting, and how it detects
/// the rest.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CoreRequest {
    /// A BPM that wins over the detection. With it, only the key is
    /// detected; with it and no key wanted, nothing is detected: the audio is only
    /// decoded, and the first beat placed.
    pub(crate) kept_bpm: Option<f64>,
    /// A first beat that wins over placing one.
    pub(crate) kept_first_beat_ms: Option<u32>,
    /// The first beat to fall back on when the audio gives none.
    pub(crate) existing_first_beat_ms: Option<u32>,
    pub(crate) detect_key: bool,
    /// Whether a failed detection fails the analysis. Library analysis
    /// needs a BPM; a USB repair still draws the waveform of a file whose
    /// BPM can't be found (silence), with no beat grid.
    pub(crate) detection_required: bool,
    pub(crate) bpm_min: u32,
    pub(crate) bpm_max: u32,
    pub(crate) engines: AnalysisEngines,
}

/// One audio file's analysis, whatever it is for: a library track, or a file
/// on a USB.
#[derive(Debug, Clone)]
pub(crate) struct CoreAnalysis {
    /// Drawn over the whole track at detail resolution; empty with no known
    /// length.
    pub(crate) waveform: WaveformData,
    pub(crate) duration_ms: Option<u64>,
    /// The kept BPM, else the detected one.
    pub(crate) bpm: Option<f64>,
    /// Detected; `None` when not asked for.
    pub(crate) key: Option<String>,
    pub(crate) first_beat_ms: Option<u32>,
    /// Whether this analysis placed the first beat.
    pub(crate) first_beat_estimated: bool,
    /// The whole track's loudness; see `DecodedForDetection::loudness`.
    pub(crate) loudness: Option<Loudness>,
}

/// The analysis pipeline's core, which needs no library: decodes `path`
/// (`decode_for_detection`), draws its waveform from all of it, detects what
/// isn't kept and places the first beat. `on_decoded` gets the waveform and
/// length as soon as the decode is done, before the (slow) detection.
pub(crate) fn analyze_audio_core(
    path: &Path,
    request: &CoreRequest,
    on_decoded: &mut dyn FnMut(&WaveformData, Option<u64>),
) -> BackendResult<CoreAnalysis> {
    // A file with no decodable audio track fails here -- it must not be
    // "analyzed" into a waveform drawn from its raw bytes.
    let DecodedForDetection {
        audio,
        duration_ms,
        waveform,
        loudness,
    } = decode_for_detection(path, waveform_detail_bins_for_duration)?;
    // The waveform's detail entries are a time axis: with no known length
    // there is no waveform, rather than one stretched to a made-up length.
    let waveform = waveform.unwrap_or_else(WaveformData::empty);
    on_decoded(&waveform, duration_ms);

    let detected = if request.kept_bpm.is_some() && !request.detect_key {
        BpmKeyResult::default()
    } else {
        let detect_request = DetectRequest {
            bpm_min: request.bpm_min,
            bpm_max: request.bpm_max,
            detect_bpm: request.kept_bpm.is_none(),
            detect_key: request.detect_key,
        };
        match detect_bpm_key(request.engines, &audio, &detect_request) {
            Ok(detected) => detected,
            Err(err) if request.detection_required => return Err(err),
            Err(_) => BpmKeyResult::default(),
        }
    };
    let (first_beat_ms, first_beat_estimated) = first_beat_for_saved_bpm(
        &audio,
        request.kept_bpm,
        detected.first_beat_ms,
        request.existing_first_beat_ms,
        request.kept_first_beat_ms,
    );
    Ok(CoreAnalysis {
        waveform,
        duration_ms,
        bpm: request.kept_bpm.or(detected.bpm),
        key: detected.key.filter(|_| request.detect_key),
        first_beat_ms,
        first_beat_estimated,
        loudness,
    })
}

/// What goes into an analysis bundle, besides the seek index.
pub(crate) struct TrackBundle<'a> {
    pub(crate) waveform: &'a WaveformData,
    /// The `PPTH`; empty for the library's own bundles.
    pub(crate) track_path: &'a str,
    pub(crate) bpm: Option<f64>,
    pub(crate) duration_ms: u64,
    pub(crate) first_beat_ms: Option<u32>,
    pub(crate) cues: &'a [crate::anlz::AnlzCue],
}

/// The one writer of a new analysis bundle: waveforms, beat grid and cues,
/// and rekordbox's seek index built from `audio`: an MP3's `PVBR`, a FLAC's
/// `PVB2`. A file it can't be built for keeps none (logged by
/// `fill_seek_index`).
pub(crate) fn write_track_bundle(
    bundle: &TrackBundle<'_>,
    paths: &AnlzBundlePaths,
    audio: &Path,
) -> BackendResult<()> {
    write_generated_anlz_bundle(
        bundle.waveform,
        paths,
        bundle.track_path,
        bundle.bpm,
        bundle.duration_ms,
        bundle.first_beat_ms,
        bundle.cues,
    )?;
    let _ = fill_seek_index(&paths.dat_path, audio);
    Ok(())
}

/// The engines and BPM range library analysis uses, from the settings: what
/// analysis outside a library job (the USB repairs) detects with.
pub(crate) fn analysis_settings(conn: &rusqlite::Connection) -> (AnalysisEngines, u32, u32) {
    let (bpm_min, bpm_max) = analysis_bpm_range(conn);
    (resolve_analysis_engines(conn, None, None), bpm_min, bpm_max)
}

fn duration_ms_from_decoded(sample_count: usize, sample_rate: u32) -> Option<u64> {
    if sample_count == 0 || sample_rate == 0 {
        return None;
    }
    Some((sample_count as u64).saturating_mul(1000) / u64::from(sample_rate))
}

/// Writes an analysis bundle holding `audio`'s own waveforms and (for an
/// MP3) seek index, the way track analysis draws them; no beat grid or cues.
/// Used for a transcode, whose audio sits on its own timeline.
pub(crate) fn write_waveform_bundle_for_audio(
    audio: &Path,
    paths: &AnlzBundlePaths,
) -> BackendResult<()> {
    let decoded = first_pass(audio, &|_| 0, waveform_detail_bins_for_duration)?;
    let (Some(duration_ms), Some(waveform)) = (decoded.duration_ms, decoded.waveform) else {
        return Err(BackendError::Internal(format!(
            "no audio length for {}",
            audio.display()
        )));
    };
    if waveform.peaks.is_empty() {
        return Err(BackendError::Internal(format!(
            "no waveform drawn from {}",
            audio.display()
        )));
    }
    write_track_bundle(
        &TrackBundle {
            waveform: &waveform,
            track_path: "",
            bpm: None,
            duration_ms,
            first_beat_ms: None,
            cues: &[],
        },
        paths,
        audio,
    )
}

pub(crate) fn detect_track_duration_ms(path: &Path) -> Option<u64> {
    // Deterministic single-source duration resolution: Symphonia metadata only, on
    // rekordbox's timeline: an MP3's frame count includes the encoder delay and padding
    // (see `anlz::detail_entry_count`).
    let format = crate::audio::probe_format(path, None).ok()?;
    let (track, params) = crate::audio::audio_track(format.as_ref())?;
    let sr = u64::from(params.sample_rate?);
    let frames = crate::audio::timeline_frames(path, track, params)?;
    if sr == 0 || frames == 0 {
        return None;
    }
    Some(frames.saturating_mul(1000) / sr)
}

fn persist_library_artwork_thumbnail(
    source: &Path,
    artwork_dir: &Path,
    track_id: &str,
) -> Option<String> {
    let img = image::open(source).ok()?;
    persist_library_artwork_thumbnail_from_image(img, artwork_dir, track_id)
}

fn persist_library_artwork_thumbnail_from_bytes(
    bytes: &[u8],
    artwork_dir: &Path,
    track_id: &str,
) -> Option<String> {
    let img = image::load_from_memory(bytes).ok()?;
    persist_library_artwork_thumbnail_from_image(img, artwork_dir, track_id)
}

fn persist_library_artwork_thumbnail_from_image(
    img: image::DynamicImage,
    artwork_dir: &Path,
    track_id: &str,
) -> Option<String> {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let side = w.min(h);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = img.crop_imm(x, y, side, side);
    let resized = cropped.resize_exact(
        LIBRARY_ARTWORK_SIZE_PX,
        LIBRARY_ARTWORK_SIZE_PX,
        FilterType::Lanczos3,
    );

    let target = artwork_dir.join(format!("{track_id}.jpg"));
    let mut buf = Vec::<u8>::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
    encoder.encode_image(&resized).ok()?;
    atomic_write_bytes(&target, &buf).ok()?;
    Some(target.to_string_lossy().to_string())
}

pub(crate) fn extract_embedded_cover_art_bytes(path: &Path) -> Option<Vec<u8>> {
    let tagged = read_from_path(path).ok()?;
    let mut fallback = None::<Vec<u8>>;
    for tag in tagged.tags() {
        for picture in tag.pictures() {
            let data = picture.data();
            if data.is_empty() {
                continue;
            }
            if picture.pic_type() == PictureType::CoverFront {
                return Some(data.to_vec());
            }
            if fallback.is_none() {
                fallback = Some(data.to_vec());
            }
        }
    }
    fallback
}

fn detect_bpm_key_with_essentia_js(
    samples: &[f32],
    sample_rate: u32,
    request: &DetectRequest,
) -> BackendResult<Option<EssentiaResult>> {
    if samples.is_empty() || sample_rate == 0 {
        return Ok(None);
    }
    let config = resolve_essentia_worker_config()?;

    let tmp_path = std::env::temp_dir().join(format!("djtkit-essentia-{}.f32", Uuid::now_v7()));
    let mut tmp = File::create(&tmp_path)?;
    for &s in samples {
        tmp.write_all(&s.to_le_bytes())?;
    }
    tmp.flush()?;

    let args = serde_json::json!({
        "pcmPath": tmp_path.to_string_lossy().to_string(),
        "sampleRate": sample_rate,
        "bpmMin": request.bpm_min,
        "bpmMax": request.bpm_max,
        "detectBpm": request.detect_bpm,
        "detectKey": request.detect_key
    });

    let output = match essentia_worker_pool().invoke(&config, &args) {
        Ok(output) => output,
        Err(err) => {
            essentia_worker_pool().reset();
            run_essentia_request_once(&config, &args).map_err(|fallback_err| {
                BackendError::Internal(format!(
                    "Failed to launch BPM/key analysis runtime: worker={err}; fallback={fallback_err}", err = err.english(), fallback_err = fallback_err.english()
                ))
            })?
        }
    };
    let _ = std::fs::remove_file(&tmp_path);
    let parsed: EssentiaResult = match serde_json::from_slice(&output) {
        Ok(parsed) => parsed,
        Err(err) => {
            let stdout_text = String::from_utf8_lossy(&output).trim().to_string();
            let message = format!("BPM/key analysis runtime returned invalid JSON: {err}");
            let details = format!(
                "node={} runner={} stdout={}",
                config.node_bin.display(),
                config.runner_path.display(),
                stdout_text
            );
            return Err(BackendError::Internal(format!("{message} | {details}")));
        }
    };
    if !parsed.ok {
        let stdout_text = String::from_utf8_lossy(&output).trim().to_string();
        let message = "BPM/key analysis runtime reported failure".to_string();
        let details = format!(
            "node={} runner={} stdout={}",
            config.node_bin.display(),
            config.runner_path.display(),
            stdout_text
        );
        return Err(BackendError::Internal(format!("{message} | {details}")));
    }
    if !essentia_result_has_detected_values(&parsed) {
        let message = "BPM/key analysis runtime returned empty BPM/key result".to_string();
        let details = format!(
            "node={} runner={}",
            config.node_bin.display(),
            config.runner_path.display()
        );
        return Err(BackendError::Internal(format!("{message} | {details}")));
    }
    Ok(Some(normalize_essentia_result(parsed)))
}

fn resolve_essentia_worker_config() -> BackendResult<EssentiaWorkerConfig> {
    let node_bin = crate::essentia_runtime::node_bin();
    let runner_candidate = crate::essentia_runtime::runner()
        .unwrap_or_else(|| PathBuf::from("../desktop/scripts/essentia_runner.cjs"));
    let runner_path = if runner_candidate.is_absolute() {
        runner_candidate
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(runner_candidate)
    };

    // A bare name ("node") is looked up on PATH; anything with a directory
    // part is an explicit path that must exist.
    let node_is_explicit_path = node_bin.components().count() > 1;
    if node_is_explicit_path && !node_bin.exists() {
        let message = format!(
            "BPM/key analysis runtime missing: bundled node not found at {}",
            node_bin.display()
        );
        let details = format!("runner={}", runner_path.display());
        return Err(BackendError::Internal(format!("{message} | {details}")));
    }

    if !runner_path.exists() {
        let message = format!("BPM/key analysis runner missing: {}", runner_path.display());
        let details = format!("node={}", node_bin.display());
        return Err(BackendError::Internal(format!("{message} | {details}")));
    }

    Ok(EssentiaWorkerConfig {
        node_bin,
        runner_path,
    })
}

fn run_essentia_request_once(
    config: &EssentiaWorkerConfig,
    args: &serde_json::Value,
) -> BackendResult<Vec<u8>> {
    let mut command = Command::new(&config.node_bin);
    command.arg(&config.runner_path).arg(args.to_string());
    crate::essentia_runtime::apply_node_modules(&mut command);
    strip_appimage_lib_path(&mut command);
    crate::utils::suppress_console_window(&mut command);
    let output = command.output().map_err(|err| {
        let details = format!(
            "node={} runner={}",
            config.node_bin.display(),
            config.runner_path.display()
        );
        BackendError::Internal(format!(
            "Failed to launch BPM/key analysis runtime: {err} | {details}"
        ))
    })?;

    if !output.status.success() {
        let stderr_text = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let message = if stderr_text.is_empty() {
            format!(
                "BPM/key analysis runtime exited with non-zero status: {}",
                output.status
            )
        } else {
            format!(
                "BPM/key analysis runtime exited with non-zero status: {} ({})",
                output.status, stderr_text
            )
        };
        let details = format!(
            "node={} runner={}",
            config.node_bin.display(),
            config.runner_path.display()
        );
        return Err(BackendError::Internal(format!("{message} | {details}")));
    }

    Ok(output.stdout)
}

pub(crate) fn local_analysis_bundle_paths(
    waveform_dir: &Path,
    track_id: &str,
    source_path: &str,
) -> AnlzBundlePaths {
    let normalized = source_path.trim().replace('\\', "/").to_ascii_lowercase();
    let seed = if normalized.is_empty() {
        track_id.to_string()
    } else {
        format!("src:{normalized}")
    };
    let base = format!("{:08X}", stable_u32_hash(&seed));
    AnlzBundlePaths::from_dat(waveform_dir.join(format!("{base}.DAT")))
}

pub(crate) fn normalize_text(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect::<String>()
}

pub(crate) fn decode_audio_mono_samples(
    path: &Path,
    max_samples: usize,
) -> BackendResult<(Vec<f32>, u32)> {
    let mut mono = Vec::<f32>::with_capacity(max_samples);
    let sample_rate = decode_audio_mono_chunks(path, &mut |chunk, _rate| {
        let room = max_samples.saturating_sub(mono.len());
        mono.extend_from_slice(&chunk[..chunk.len().min(room)]);
        mono.len() < max_samples
    })?;
    Ok((mono, sample_rate))
}

/// Decodes `path` to mono, handing each piece to `on_chunk` with the sample
/// rate, until the audio ends or `on_chunk` returns false. Returns the sample rate.
pub(crate) fn decode_audio_mono_chunks(
    path: &Path,
    on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
) -> BackendResult<u32> {
    decode_audio_mono_chunks_metered(path, None, on_chunk)
}

/// `decode_audio_mono_chunks`, also handing every frame, all its channels,
/// to `meter` before the mix to mono.
pub(crate) fn decode_audio_mono_chunks_metered(
    path: &Path,
    meter: Option<&mut LoudnessMeter>,
    on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
) -> BackendResult<u32> {
    decode_audio_mono_chunks_symphonia(path, meter, on_chunk)
        .map_err(|err| BackendError::Internal(format!("decoder error: {err}")))
}

fn decode_audio_mono_chunks_symphonia(
    path: &Path,
    mut meter: Option<&mut LoudnessMeter>,
    on_chunk: &mut dyn FnMut(&[f32], u32) -> bool,
) -> Result<u32, String> {
    let mut format = crate::audio::probe_format(path, None).map_err(|err| err.to_string())?;
    let (track, params) =
        crate::audio::audio_track(format.as_ref()).ok_or_else(|| "no audio track".to_string())?;
    let track_id = track.id;
    let mut sample_rate = params.sample_rate.unwrap_or(44_100).max(1);
    let clamp = crate::audio::clamps_float_samples(params);
    let mut decoder = crate::audio::make_timeline_decoder(params).map_err(|err| err.to_string())?;
    let mut lead_in = crate::audio::timeline_lead_in_frames(path, params);

    let mut chunk = Vec::<f32>::new();
    let mut produced = false;
    let mut samples = Vec::<f32>::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                break;
            }
            Err(err) => return Err(err.to_string()),
        };
        if packet.track_id != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(err) => return Err(err.to_string()),
        };

        sample_rate = decoded.spec().rate().max(1);
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut samples);
        if clamp {
            samples.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
        }
        if lead_in > 0 {
            samples.splice(
                0..0,
                std::iter::repeat_n(0.0, std::mem::take(&mut lead_in) * channels),
            );
        }
        let inv_channels = 1.0f32 / channels as f32;
        if let Some(meter) = meter.as_deref_mut() {
            for frame in samples.chunks_exact(channels) {
                meter.push_frame(frame, sample_rate);
            }
        }

        chunk.clear();
        chunk.extend(
            samples
                .chunks(channels)
                .map(|frame| frame.iter().copied().sum::<f32>() * inv_channels),
        );
        if chunk.is_empty() {
            continue;
        }
        produced = true;
        if !on_chunk(&chunk, sample_rate) {
            break;
        }
    }

    if !produced {
        return Err("decoder produced no samples".to_string());
    }

    Ok(sample_rate)
}

pub(crate) fn discover_cover_art_path(audio_path: &Path) -> Option<PathBuf> {
    let parent = audio_path.parent()?;
    discover_cover_art_in_dir(parent)
}

pub(crate) fn discover_cover_art_in_parent(audio_path: &Path) -> Option<PathBuf> {
    let parent = audio_path.parent()?.parent()?;
    discover_cover_art_in_dir(parent)
}

fn discover_cover_art_in_dir(dir: &Path) -> Option<PathBuf> {
    let preferred = [
        "cover.jpg",
        "folder.jpg",
        "front.jpg",
        "cover.png",
        "folder.png",
    ];
    for name in preferred {
        let candidate = dir.join(name);
        if candidate.exists() && candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn build_waveform_preview_from_audio(
    path: &Path,
    bins: usize,
    max_samples: usize,
) -> BackendResult<WaveformData> {
    if bins == 0 {
        return Ok(WaveformData::empty());
    }
    let decoded = first_pass(path, &|_| max_samples, |_| bins)?;
    if decoded.head.is_empty() {
        return Err(BackendError::Internal(format!(
            "no audio samples decoded from {}",
            path.display()
        )));
    }
    Ok(decoded
        .waveform
        .unwrap_or_else(|| waveform_from_samples(&decoded.head, bins, decoded.sample_rate)))
}

/// A decode's first (often only) pass over a file.
pub(crate) struct FirstPass {
    /// The first mono samples: as many as asked for, or with no length in
    /// the metadata, at least `BPM_KEY_MAX_SAMPLES`.
    pub(crate) head: Vec<f32>,
    /// How many samples the file decoded to.
    pub(crate) total: usize,
    pub(crate) sample_rate: u32,
    /// From the file's metadata, else from the decoded samples.
    pub(crate) duration_ms: Option<u64>,
    /// `bins_for(duration_ms)` bins over the track's length; `None` with no
    /// known length.
    pub(crate) waveform: Option<WaveformData>,
    /// The onset envelope of all of it (`onset_envelope`).
    pub(crate) envelope: Vec<f32>,
}

/// Decodes all of `path` once, keeping its first `keep(sample rate)` mono
/// samples and drawing its waveform and onset envelope from all of its audio
/// as it goes, each waveform bin over its own stretch of the track's length.
/// With no length in the metadata, the decode stops at `BPM_KEY_MAX_SAMPLES`
/// (or `keep` at 48 kHz, if more) and the waveform is drawn over what it
/// kept.
pub(crate) fn first_pass(
    path: &Path,
    keep: &dyn Fn(u32) -> usize,
    bins_for: impl Fn(u64) -> usize,
) -> BackendResult<FirstPass> {
    let Some(duration_ms) = detect_track_duration_ms(path) else {
        let (head, sample_rate) =
            decode_audio_mono_samples(path, keep(48_000).max(BPM_KEY_MAX_SAMPLES))?;
        let duration_ms = duration_ms_from_decoded(head.len(), sample_rate);
        let waveform = duration_ms
            .map(|duration_ms| waveform_from_samples(&head, bins_for(duration_ms), sample_rate));
        return Ok(FirstPass {
            total: head.len(),
            envelope: onset_envelope(&head),
            head,
            sample_rate,
            duration_ms,
            waveform,
        });
    };
    let bins = bins_for(duration_ms);
    let mut head = Vec::<f32>::new();
    let mut total = 0usize;
    let mut onsets = OnsetAccumulator::default();
    let mut waveform: Option<WaveformAccumulator> = None;
    let sample_rate = decode_audio_mono_chunks(path, &mut |chunk, rate| {
        let room = keep(rate).saturating_sub(head.len());
        head.extend_from_slice(&chunk[..chunk.len().min(room)]);
        total += chunk.len();
        onsets.push(chunk);
        waveform
            .get_or_insert_with(|| {
                let total = duration_ms.saturating_mul(u64::from(rate)) / 1000;
                WaveformAccumulator::new(bins, total as usize, rate)
            })
            .push(chunk);
        true
    })?;
    Ok(FirstPass {
        head,
        total,
        sample_rate,
        duration_ms: Some(duration_ms),
        waveform: waveform.map(WaveformAccumulator::finish),
        envelope: onsets.finish(),
    })
}

/// A decode for analysis: the waveform and length, and what detection needs
/// (`DetectionAudio`).
pub(crate) struct DecodedForDetection {
    pub(crate) audio: DetectionAudio,
    /// From the file's metadata, else from the decoded samples.
    pub(crate) duration_ms: Option<u64>,
    /// `bins_for(duration_ms)` bins over the track's length; `None` with no
    /// known length.
    pub(crate) waveform: Option<WaveformData>,
    /// Measured over the whole track, all channels; `None` with no known
    /// length (only the start is decoded then) or for silence.
    pub(crate) loudness: Option<Loudness>,
}

/// A fixed-size ring of mono samples, returned in playback order.
struct SampleRing {
    samples: Vec<f32>,
    next: usize,
    len: usize,
}

impl SampleRing {
    fn new(capacity: usize) -> Self {
        Self {
            samples: vec![0.0; capacity],
            next: 0,
            len: 0,
        }
    }

    fn push(&mut self, sample: f32) {
        if self.samples.is_empty() {
            return;
        }
        self.samples[self.next] = sample;
        self.next += 1;
        if self.next == self.samples.len() {
            self.next = 0;
        }
        self.len = (self.len + 1).min(self.samples.len());
    }

    fn clear(&mut self) {
        self.next = 0;
        self.len = 0;
    }

    /// Replace `destination` with this ring in playback order. Both rings
    /// normally have the same capacity, so this reuses the retained window's
    /// allocation.
    fn copy_into(&self, destination: &mut Self) {
        destination.clear();
        self.copy_tail_into(self.len, destination);
    }

    /// Append this ring's newest `count` samples to `destination`, in
    /// playback order. Advancing a selected window by one waveform bin then
    /// copies only that bin's worth of new audio, not the whole window.
    fn copy_tail_into(&self, count: usize, destination: &mut Self) {
        let count = count.min(self.len);
        if count == 0 {
            return;
        }
        let start = (self.next + self.samples.len() - count) % self.samples.len();
        for offset in 0..count {
            destination.push(self.samples[(start + offset) % self.samples.len()]);
        }
    }

    fn copy(&self) -> Vec<f32> {
        if self.len < self.samples.len() {
            return self.samples[..self.len].to_vec();
        }
        self.samples[self.next..]
            .iter()
            .chain(&self.samples[..self.next])
            .copied()
            .collect()
    }
}

/// Tracks the strongest completed three-minute waveform window. The score is
/// raw mid-band RMS: the waveform's p95-normalized bytes are for display and
/// require the entire track before they exist.
struct WindowTracker {
    width: usize,
    bins: std::collections::VecDeque<f32>,
    sum: f64,
    best: f64,
    /// The best window so far. Once it is populated, each later best score
    /// advances it with only the newly decoded samples.
    snapshot: SampleRing,
    start: usize,
    last_snapshot: usize,
}

impl WindowTracker {
    fn new(total: usize, bins: usize, window: usize) -> Self {
        Self {
            width: (window * bins).div_ceil(total).clamp(1, bins),
            bins: std::collections::VecDeque::new(),
            sum: 0.0,
            best: f64::NEG_INFINITY,
            snapshot: SampleRing::new(window),
            start: 0,
            last_snapshot: 0,
        }
    }

    fn push(&mut self, score: f32, total_samples: usize, ring: &SampleRing) {
        self.bins.push_back(score);
        self.sum += f64::from(score);
        if self.bins.len() > self.width {
            self.sum -= f64::from(self.bins.pop_front().expect("nonempty"));
        }
        // A window is only eligible after it holds the requested audio. At a
        // bin boundary the waveform score represents this latest ring.
        if self.bins.len() == self.width && ring.len == ring.samples.len() && self.sum > self.best {
            self.best = self.sum;
            let advanced = total_samples.saturating_sub(self.last_snapshot);
            if self.snapshot.len == 0 || advanced > self.snapshot.samples.len() {
                ring.copy_into(&mut self.snapshot);
            } else {
                ring.copy_tail_into(advanced, &mut self.snapshot);
            }
            self.start = total_samples - self.snapshot.len;
            self.last_snapshot = total_samples;
        }
    }

    fn into_samples(self) -> Vec<f32> {
        self.snapshot.copy()
    }
}

/// Decodes `path` for analysis in one pass. With a known duration it draws
/// the waveform, builds the full onset envelope, and keeps only a rolling
/// three-minute audio window plus the best one found so far. A candidate is
/// copied when its just-finished waveform bins have the strongest raw
/// mid-band energy. No second decode is needed for a late harmonic section.
///
/// Files without duration metadata retain the capped fallback: no complete
/// time axis exists for streaming waveform windows, so the first capped audio
/// is treated as the track as before.
pub(crate) fn decode_for_detection(
    path: &Path,
    bins_for: impl Fn(u64) -> usize,
) -> BackendResult<DecodedForDetection> {
    let Some(duration_ms) = detect_track_duration_ms(path) else {
        let first = first_pass(path, &|rate| KEY_WINDOW_SECS * rate as usize, bins_for)?;
        let window = key_window(
            first
                .waveform
                .as_ref()
                .map(|w| w.mid_energy.as_slice())
                .unwrap_or(&[]),
            first.total,
            KEY_WINDOW_SECS * first.sample_rate as usize,
        );
        let beat_pieces = first
            .waveform
            .as_ref()
            .map(|w| beat_pieces(&w.low_energy, first.total, first.sample_rate))
            .unwrap_or([0..0, 0..0]);
        return Ok(DecodedForDetection {
            audio: DetectionAudio {
                sample_rate: first.sample_rate,
                window_start: window.start,
                window: first.head[window].to_vec(),
                bpm_window: None,
                envelope: first.envelope,
                beat_pieces,
            },
            duration_ms: first.duration_ms,
            waveform: first.waveform,
            loudness: None,
        });
    };

    let bins = bins_for(duration_ms);
    let mut total = 0usize;
    let mut onsets = OnsetAccumulator::default();
    let mut waveform: Option<WaveformAccumulator> = None;
    let mut ring: Option<SampleRing> = None;
    let mut tracker: Option<WindowTracker> = None;
    let mut beat_ring: Option<SampleRing> = None;
    let mut beat_tracker: Option<WindowTracker> = None;
    let mut previous_low = 0.0f32;
    let mut meter = LoudnessMeter::default();
    let sample_rate =
        decode_audio_mono_chunks_metered(path, Some(&mut meter), &mut |chunk, rate| {
            let expected = duration_ms.saturating_mul(u64::from(rate)) / 1000;
            let window = KEY_WINDOW_SECS * rate as usize;
            let ring = ring.get_or_insert_with(|| SampleRing::new(window));
            let tracker =
                tracker.get_or_insert_with(|| WindowTracker::new(expected as usize, bins, window));
            let beat_window = BEAT_PIECE_SECS * rate as usize;
            let beat_ring = beat_ring.get_or_insert_with(|| SampleRing::new(beat_window));
            let beat_tracker = beat_tracker
                .get_or_insert_with(|| WindowTracker::new(expected as usize, bins, beat_window));
            let waveform = waveform
                .get_or_insert_with(|| WaveformAccumulator::new(bins, expected as usize, rate));
            onsets.push(chunk);
            waveform.push_with(chunk, |sample, levels| {
                ring.push(sample);
                beat_ring.push(sample);
                total += 1;
                if let Some((raw_low, raw_mid)) = levels {
                    tracker.push(raw_mid, total, ring);
                    let rise = (raw_low - previous_low).max(0.0);
                    previous_low = raw_low;
                    if total <= expected as usize / 2 {
                        beat_tracker.push(rise, total, beat_ring);
                    }
                }
            });
            true
        })?;
    let ring = ring.unwrap_or_else(|| SampleRing::new(0));
    let tracker = tracker.unwrap_or_else(|| WindowTracker::new(1, 1, 1));
    let beat_tracker = beat_tracker.unwrap_or_else(|| WindowTracker::new(1, 1, 1));
    let (window, window_start) = if tracker.snapshot.len == 0 {
        (ring.copy(), 0)
    } else {
        let start = tracker.start;
        (tracker.into_samples(), start)
    };
    let bpm_window = (beat_tracker.snapshot.len > 0).then(|| beat_tracker.into_samples());
    let loudness = meter.finish();
    let waveform = waveform.map(WaveformAccumulator::finish);
    let beat_pieces = waveform
        .as_ref()
        .map(|w| beat_pieces(&w.low_energy, total, sample_rate))
        .unwrap_or([0..0, 0..0]);
    Ok(DecodedForDetection {
        audio: DetectionAudio {
            sample_rate,
            window,
            window_start,
            bpm_window,
            envelope: onsets.finish(),
            beat_pieces,
        },
        duration_ms: Some(duration_ms),
        waveform,
        loudness,
    })
}

#[cfg(test)]
pub(crate) fn build_waveform_preview_from_samples(samples: &[f32], bins: usize) -> Vec<u8> {
    if bins == 0 || samples.is_empty() {
        return Vec::new();
    }
    let n = samples.len();
    let mut levels = Vec::<f32>::with_capacity(bins);
    let mut max_val = 0.0f32;
    for i in 0..bins {
        let start = i * n / bins;
        let end = ((i + 1) * n / bins).max(start + 1).min(n);
        let mut local_peak = 0.0f32;
        let mut sum_sq = 0.0f32;
        let mut count = 0usize;
        for &v in &samples[start..end] {
            let a = v.abs();
            if a > local_peak {
                local_peak = a;
            }
            sum_sq += a * a;
            count += 1;
        }
        let rms = if count > 0 {
            (sum_sq / count as f32).sqrt()
        } else {
            0.0
        };
        let level = (local_peak * 0.35) + (rms * 0.65);
        if level > max_val {
            max_val = level;
        }
        levels.push(level);
    }

    if max_val <= f32::EPSILON {
        return vec![0; bins];
    }
    levels
        .into_iter()
        .map(|level| ((level / max_val) * 100.0).round().clamp(0.0, 100.0) as u8)
        .collect::<Vec<u8>>()
}

/// The waveform of `samples`, all of a track's audio: `bins` bins over their
/// whole length, with amplitude peaks (0-100), 3-band energies and a
/// frequency band (0-5) per bin.
///
/// Frequency band is determined by zero-crossing rate (ZCR) within each bin:
///   0 = sub-bass, 1 = bass, 2 = low-mid, 3 = mid, 4 = high-mid, 5 = treble
///
/// This matches the External library PWAV encoding where high 3 bits encode the dominant
/// frequency band and low 5 bits encode amplitude.
pub(crate) fn waveform_from_samples(
    samples: &[f32],
    bins: usize,
    sample_rate: u32,
) -> WaveformData {
    if bins == 0 || samples.is_empty() {
        return WaveformData::empty();
    }
    let mut waveform = WaveformAccumulator::new(bins, samples.len(), sample_rate);
    waveform.push(samples);
    waveform.finish()
}

/// A 2nd-order Butterworth section (biquad, direct form II transposed), fed a
/// sample at a time.
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new((b0, b1, b2, a1, a2): (f64, f64, f64, f64, f64)) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn step(&mut self, s: f32) -> f32 {
        let x = s as f64;
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y as f32
    }
}

/// A waveform built from audio fed in chunks, so a track is never held whole.
/// `total` is the audio's length in samples, known up front (from the track's
/// length), so each bin covers its own stretch of time: samples past it are
/// left out, bins the audio doesn't reach stay silent.
pub(crate) struct WaveformAccumulator {
    bins: usize,
    total: usize,
    pos: usize,
    bin_end: usize,
    low_filter: Biquad,
    high_filter: Biquad,
    peak: f32,
    sum_low: f32,
    sum_mid: f32,
    sum_high: f32,
    len: usize,
    crossings: u32,
    prev: Option<f32>,
    levels: BinLevels,
    three_band: ThreeBandAccumulator,
}

impl WaveformAccumulator {
    pub(crate) fn new(bins: usize, total: usize, sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(1));
        Self {
            bins,
            total,
            pos: 0,
            bin_end: Self::end_of(0, bins, total),
            low_filter: Biquad::new(biquad_lowpass_coeffs(sr, 350.0, BIN_LEVELS_Q)),
            high_filter: Biquad::new(biquad_highpass_coeffs(sr, 1000.0, BIN_LEVELS_Q)),
            peak: 0.0,
            sum_low: 0.0,
            sum_mid: 0.0,
            sum_high: 0.0,
            len: 0,
            crossings: 0,
            prev: None,
            levels: BinLevels {
                peak: Vec::with_capacity(bins),
                low: Vec::with_capacity(bins),
                mid: Vec::with_capacity(bins),
                high: Vec::with_capacity(bins),
                zcr: Vec::with_capacity(bins),
                max_peak: 0.0,
            },
            three_band: ThreeBandAccumulator::new(sample_rate),
        }
    }

    fn end_of(bin: usize, bins: usize, total: usize) -> usize {
        ((bin + 1) * total).checked_div(bins).unwrap_or(0)
    }

    pub(crate) fn push(&mut self, samples: &[f32]) {
        self.push_with(samples, |_, _| {});
    }

    /// As [`Self::push`], notifying callers while each sample is still at the
    /// end of the waveform and when a waveform bin closes. This lets analysis
    /// keep a short rolling audio window in step with the raw band levels,
    /// rather than decoding the file again after the waveform is complete.
    fn push_with(&mut self, samples: &[f32], mut on_sample: impl FnMut(f32, Option<(f32, f32)>)) {
        for &v in samples {
            if self.pos >= self.total || self.levels.peak.len() >= self.bins {
                return;
            }
            // 3 bands from 2nd-order filters over every sample:
            // low < 350 Hz, high > 1000 Hz, mid what is left. Tuned to match
            // reference-export energy distribution (see docs/WAVEFORMS.md).
            self.three_band.push(v);
            let low = self.low_filter.step(v);
            let high = self.high_filter.step(v);
            let mid = v - low - high;
            let a = v.abs();
            if a > self.peak {
                self.peak = a;
            }
            self.sum_low += low * low;
            self.sum_mid += mid * mid;
            self.sum_high += high * high;
            if let Some(prev) = self.prev
                && (prev >= 0.0) != (v >= 0.0)
            {
                self.crossings += 1;
            }
            self.prev = Some(v);
            self.len += 1;
            self.pos += 1;
            if self.pos >= self.bin_end {
                on_sample(v, Some(self.close_bin()));
            } else {
                on_sample(v, None);
            }
        }
    }

    /// Closes a bin and returns its unscaled low- and mid-band RMS. The displayed
    /// waveform scales these values later, after its whole-track percentile
    /// is known; analysis deliberately scores the raw values as it streams.
    fn close_bin(&mut self) -> (f32, f32) {
        let len = self.len.max(1) as f32;
        let levels = &mut self.levels;
        levels.peak.push(self.peak);
        levels.max_peak = levels.max_peak.max(self.peak);
        let low = (self.sum_low / len).sqrt();
        levels.low.push(low);
        let mid = (self.sum_mid / len).sqrt();
        levels.mid.push(mid);
        levels.high.push((self.sum_high / len).sqrt());
        levels.zcr.push(if self.len > 1 {
            self.crossings as f32 / (self.len - 1) as f32
        } else {
            0.0
        });
        self.peak = 0.0;
        (self.sum_low, self.sum_mid, self.sum_high) = (0.0, 0.0, 0.0);
        self.len = 0;
        self.crossings = 0;
        self.prev = None;
        self.bin_end = Self::end_of(levels.peak.len(), self.bins, self.total);
        (low, mid)
    }

    pub(crate) fn finish(mut self) -> WaveformData {
        if self.bins == 0 {
            return WaveformData::empty();
        }
        if self.len > 0 {
            self.close_bin();
        }
        let levels = &mut self.levels;
        for list in [
            &mut levels.peak,
            &mut levels.low,
            &mut levels.mid,
            &mut levels.high,
            &mut levels.zcr,
        ] {
            list.resize(self.bins, 0.0);
        }
        WaveformData {
            three_band: self.three_band.finish(),
            ..waveform_from_bin_levels(self.levels)
        }
    }
}

/// Measures [`ThreeBandLevels`] as audio streams through. It has its own
/// filters and entries of a fixed length from the start of the audio, like
/// rekordbox's: [`BinLevels`], which detection and the other waveforms use,
/// stretches its bins over the track.
struct ThreeBandAccumulator {
    sample_rate: u64,
    pos: u64,
    entry_end: u64,
    len: u32,
    /// Filter chains for low (< 300 Hz), mid (250-1300 Hz), high (> 2 kHz).
    filters: ([Biquad; 1], [Biquad; 2], [Biquad; 2]),
    peak: [f32; 3],
    full_peak: f32,
    sum: [f32; 3],
    levels: ThreeBandLevels,
}

impl ThreeBandAccumulator {
    fn new(sample_rate: u32) -> Self {
        const BUTTERWORTH_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;
        let sr = f64::from(sample_rate.max(1));
        let mut accumulator = Self {
            sample_rate: u64::from(sample_rate.max(1)),
            pos: 0,
            entry_end: 0,
            len: 0,
            filters: (
                [Biquad::new(biquad_lowpass_coeffs(sr, 300.0, BUTTERWORTH_Q))],
                [
                    Biquad::new(biquad_highpass_coeffs(sr, 250.0, BUTTERWORTH_Q)),
                    Biquad::new(biquad_lowpass_coeffs(sr, 1300.0, BUTTERWORTH_Q)),
                ],
                // A 4th-order Butterworth is two sections with these Qs.
                [0.541_196_1, 1.306_563]
                    .map(|q| Biquad::new(biquad_highpass_coeffs(sr, 2000.0, q))),
            ),
            peak: [0.0; 3],
            full_peak: 0.0,
            sum: [0.0; 3],
            levels: ThreeBandLevels::default(),
        };
        accumulator.entry_end = accumulator.end_of(0);
        accumulator
    }

    fn end_of(&self, entry: usize) -> u64 {
        ((entry as u64 + 1) * self.sample_rate / u64::from(crate::anlz::DETAIL_ENTRIES_PER_SECOND))
            .max(self.pos + 1)
    }

    /// `sample` is the channels' average. The curves are fitted to their sum at
    /// -3 dB, which is sqrt(2) times that for stereo.
    fn push(&mut self, sample: f32) {
        let sample = sample * std::f32::consts::SQRT_2;
        fn run(chain: &mut [Biquad], sample: f32) -> f32 {
            chain.iter_mut().fold(sample, |v, filter| filter.step(v))
        }
        let bands = [
            run(&mut self.filters.0, sample),
            run(&mut self.filters.1, sample),
            run(&mut self.filters.2, sample),
        ];
        self.full_peak = self.full_peak.max(sample.abs());
        for (band, v) in bands.into_iter().enumerate() {
            self.peak[band] = self.peak[band].max(v.abs());
            self.sum[band] += v * v;
        }
        self.len += 1;
        self.pos += 1;
        if self.pos >= self.entry_end {
            self.close_entry();
        }
    }

    fn close_entry(&mut self) {
        for band in 0..3 {
            self.levels.peak[band].push(self.peak[band]);
            self.levels.rms[band].push((self.sum[band] / self.len as f32).sqrt());
        }
        self.levels
            .full_peak
            .push(std::mem::take(&mut self.full_peak));
        (self.peak, self.sum, self.len) = ([0.0; 3], [0.0; 3], 0);
        self.entry_end = self.end_of(self.levels.peak[0].len());
    }

    fn finish(mut self) -> ThreeBandLevels {
        if self.len > 0 {
            self.close_entry();
        }
        self.levels
    }
}

/// Per-bin raw levels of a waveform, before they are scaled to bytes.
struct BinLevels {
    peak: Vec<f32>,
    low: Vec<f32>,
    mid: Vec<f32>,
    high: Vec<f32>,
    zcr: Vec<f32>,
    max_peak: f32,
}

/// Scales per-bin levels to the stored waveform: one shared scale per track,
/// so it needs every bin's levels first.
fn waveform_from_bin_levels(levels: BinLevels) -> WaveformData {
    let BinLevels {
        peak: raw_peak_levels,
        low: raw_low,
        mid: raw_mid,
        high: raw_high,
        zcr: zcr_values,
        max_peak: max_sample_peak,
    } = levels;
    let bins = raw_peak_levels.len();
    if max_sample_peak <= f32::EPSILON {
        return WaveformData {
            peaks: vec![0; bins],
            bands: vec![3; bins],
            low_energy: vec![0; bins],
            mid_energy: vec![0; bins],
            high_energy: vec![0; bins],
            low_energy_full: vec![0; bins],
            mid_energy_full: vec![0; bins],
            high_energy_full: vec![0; bins],
            peak_level: 0.0,
            three_band: ThreeBandLevels::default(),
        };
    }

    let peaks: Vec<u8> = raw_peak_levels
        .iter()
        .map(|level| {
            let normalized = (level / max_sample_peak).clamp(0.0, 1.0);
            (normalized * 100.0).round().clamp(0.0, 100.0) as u8
        })
        .collect();

    // Scale 3-band energies to bytes using one shared per-track p95 reference.
    // All bands share the same reference so relative balance is preserved.
    // Used by PWAV and by BPM/key detection.
    let low_ref = percentile(&raw_low, 0.95).max(1e-6);
    let mid_ref = percentile(&raw_mid, 0.95).max(1e-6);
    let high_ref = percentile(&raw_high, 0.95).max(1e-6);
    let common_ref = low_ref.max(mid_ref).max(high_ref);
    let low_energy: Vec<u8> = raw_low
        .iter()
        .map(|&v| ((v / common_ref) * 127.0).round().clamp(0.0, 127.0) as u8)
        .collect();
    let mid_energy: Vec<u8> = raw_mid
        .iter()
        .map(|&v| ((v / common_ref) * 127.0).round().clamp(0.0, 127.0) as u8)
        .collect();
    let high_energy: Vec<u8> = raw_high
        .iter()
        .map(|&v| ((v / common_ref) * 127.0).round().clamp(0.0, 127.0) as u8)
        .collect();

    // Per-band scaled to full 0-127 range using max normalization.
    // Max-based scaling preserves the natural energy distribution shape
    // while ensuring each band's peaks reach 127.
    // Used by PWV4 where each lane needs full dynamic range.
    let low_max = raw_low.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let mid_max = raw_mid.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let high_max = raw_high.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let low_energy_full: Vec<u8> = raw_low
        .iter()
        .map(|&v| ((v / low_max) * 127.0).round().clamp(0.0, 127.0) as u8)
        .collect();
    let mid_energy_full: Vec<u8> = raw_mid
        .iter()
        .map(|&v| ((v / mid_max) * 127.0).round().clamp(0.0, 127.0) as u8)
        .collect();
    let high_energy_full: Vec<u8> = raw_high
        .iter()
        .map(|&v| ((v / high_max) * 127.0).round().clamp(0.0, 127.0) as u8)
        .collect();

    // Map ZCR to frequency band 0-5.
    let bands: Vec<u8> = zcr_values
        .iter()
        .map(|&zcr| {
            if zcr < 0.01 {
                0 // sub-bass
            } else if zcr < 0.03 {
                1 // bass
            } else if zcr < 0.06 {
                2 // low-mid
            } else if zcr < 0.10 {
                3 // mid
            } else if zcr < 0.18 {
                4 // high-mid
            } else {
                5 // treble
            }
        })
        .collect();

    WaveformData {
        peaks,
        bands,
        low_energy,
        mid_energy,
        high_energy,
        low_energy_full,
        mid_energy_full,
        high_energy_full,
        peak_level: max_sample_peak,
        three_band: ThreeBandLevels::default(),
    }
}

fn percentile(values: &[f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let qq = q.clamp(0.0, 1.0);
    let idx = ((sorted.len().saturating_sub(1)) as f32 * qq).round() as usize;
    sorted[idx.min(sorted.len().saturating_sub(1))]
}

/// The Q of the filters behind [`BinLevels`]. It is twice a Butterworth
/// section's, so they peak slightly at the cutoff; detection and the blue and
/// RGB waveforms are tuned to that, so it stays.
const BIN_LEVELS_Q: f64 = std::f64::consts::SQRT_2;

/// Compute 2nd-order low-pass biquad coefficients.
fn biquad_lowpass_coeffs(sample_rate: f64, cutoff: f64, q: f64) -> (f64, f64, f64, f64, f64) {
    let omega = 2.0 * std::f64::consts::PI * cutoff / sample_rate;
    let cos_w = omega.cos();
    let sin_w = omega.sin();
    let alpha = sin_w / (2.0 * q);

    let a0 = 1.0 + alpha;
    let b0 = ((1.0 - cos_w) / 2.0) / a0;
    let b1 = (1.0 - cos_w) / a0;
    let b2 = b0;
    let a1 = (-2.0 * cos_w) / a0;
    let a2 = (1.0 - alpha) / a0;

    (b0, b1, b2, a1, a2)
}

/// Compute 2nd-order high-pass biquad coefficients.
fn biquad_highpass_coeffs(sample_rate: f64, cutoff: f64, q: f64) -> (f64, f64, f64, f64, f64) {
    let omega = 2.0 * std::f64::consts::PI * cutoff / sample_rate;
    let cos_w = omega.cos();
    let sin_w = omega.sin();
    let alpha = sin_w / (2.0 * q);

    let a0 = 1.0 + alpha;
    let b0 = ((1.0 + cos_w) / 2.0) / a0;
    let b1 = (-(1.0 + cos_w)) / a0;
    let b2 = b0;
    let a1 = (-2.0 * cos_w) / a0;
    let a2 = (1.0 - alpha) / a0;

    (b0, b1, b2, a1, a2)
}

#[cfg(test)]
mod tests {
    use super::{
        ANALYSIS_MEMORY_PER_WORKER_ESSENTIA_BYTES, ANALYSIS_MEMORY_PER_WORKER_STRATUM_BYTES,
        AnalysisEngine, AnalysisEngines, EssentiaResult, TRACK_ANALYSIS_UPDATE_SQL,
        analysis_bytes_per_worker, build_waveform_preview_from_audio,
        build_waveform_preview_from_samples, collect_tracks_for_analysis, combine_worker_caps,
        decode_audio_mono_samples, discover_cover_art_in_dir, discover_cover_art_in_parent,
        discover_cover_art_path, duration_ms_from_decoded, essentia_result_has_detected_values,
        first_beat_for_saved_bpm, has_memory_headroom_for_engine, kept_analysis_values,
        local_analysis_bundle_paths, normalize_essentia_result,
        persist_library_artwork_thumbnail_from_image, resolve_analysis_bpm_range,
        resolve_analysis_engines, resolve_analysis_parallelism_budget_with_cap,
        resolve_memory_worker_cap, resolve_worker_cap_for_engine, strip_appimage_lib_path,
        waveform_detail_bins_for_duration, waveform_detail_entries_for_duration,
        waveform_preview_if_persisted,
    };
    use crate::anlz::WaveformData;
    use crate::error::BackendError;
    use crate::service::export_helpers::{KeptAnalysis, stable_u32_hash};
    use rusqlite::Connection;
    use std::path::Path;
    use std::process::Command;
    use std::sync::{Mutex, OnceLock};
    use tempfile::tempdir;

    fn env_var_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    fn setup_tracks_table(conn: &Connection) {
        conn.execute_batch(
            r#"
            CREATE TABLE tracks (
              id TEXT PRIMARY KEY,
              title TEXT NOT NULL,
              file_path TEXT NOT NULL,
              bpm REAL,
              bpm_min REAL,
              bpm_max REAL,
              bpm_analyzer TEXT,
              tonality TEXT,
              tonality_source TEXT,
              duration_ms INTEGER,
              artwork_path TEXT,
              waveform_peaks_path TEXT,
              waveform_generation INTEGER,
              first_beat_ms INTEGER,
              first_beat_ms_source TEXT,
              loudness_lufs REAL,
              peak_dbfs REAL,
              updated_at TEXT NOT NULL
            );
            "#,
        )
        .expect("create tracks table");
    }

    #[test]
    fn first_analysis_keeps_user_and_imported_bpm_and_key() {
        for source in ["user", "mixxx", "rekordbox"] {
            assert_eq!(
                kept_analysis_values(false, Some(128.0), Some(source), Some("Am"), Some(source)),
                KeptAnalysis {
                    bpm: Some(128.0),
                    key: Some("Am".to_string())
                },
                "{source}"
            );
        }
        // Each value is judged on its own source.
        assert_eq!(
            kept_analysis_values(
                false,
                Some(128.0),
                Some("stratum"),
                Some("Am"),
                Some("mixxx")
            ),
            KeptAnalysis {
                bpm: None,
                key: Some("Am".to_string())
            }
        );
        // Values from an earlier analysis, unknown ones and empty ones are
        // replaced.
        assert_eq!(
            kept_analysis_values(false, Some(128.0), None, Some("  "), Some("user")),
            KeptAnalysis::default()
        );
        assert_eq!(
            kept_analysis_values(false, Some(0.0), Some("mixxx"), None, None),
            KeptAnalysis::default()
        );
    }

    #[test]
    fn reanalysis_replaces_user_and_imported_bpm_and_key() {
        // The track already has its waveform: analyzing it again is the reset.
        assert_eq!(
            kept_analysis_values(true, Some(128.0), Some("user"), Some("Am"), Some("mixxx")),
            KeptAnalysis::default()
        );
    }

    #[test]
    fn collect_tracks_for_analysis_reads_the_kept_values() {
        let conn = Connection::open_in_memory().expect("open db");
        setup_tracks_table(&conn);
        let anlz = tempdir().expect("anlz dir");
        for name in ["ANLZ0000", "ANLZ0001"] {
            for ext in ["DAT", "EXT"] {
                std::fs::write(
                    anlz.path().join(format!("{name}.{ext}")),
                    crate::anlz::build_anlz_file_header(),
                )
                .expect("bundle");
            }
        }
        let a = anlz.path().display();
        conn.execute_batch(&format!(
            r#"
            INSERT INTO tracks (id, title, file_path, bpm, bpm_analyzer, tonality, tonality_source, waveform_peaks_path, first_beat_ms, first_beat_ms_source, updated_at)
            VALUES
              ('fresh', 'Fresh', '/m/a.mp3', 140.0, 'mixxx', 'Dm', 'mixxx', NULL, 250, 'user', '1'),
              ('analyzed', 'Analyzed', '/m/b.mp3', 140.0, 'user', 'Dm', 'user', '{a}/ANLZ0000.DAT', 300, 'user', '2'),
              ('imported', 'Imported', '/m/c.mp3', 140.0, 'rekordbox', NULL, NULL, NULL, 120, 'rekordbox', '3'),
              ('edited-bpm', 'Edited BPM', '/m/d.mp3', 141.0, 'user', NULL, NULL, NULL, 120, 'rekordbox', '4'),
              ('reanalyzed', 'Reanalyzed', '/m/e.mp3', 140.0, 'rekordbox', NULL, NULL, '{a}/ANLZ0001.DAT', 120, 'rekordbox', '5'),
              ('files-gone', 'Files Gone', '/m/f.mp3', 141.0, 'user', 'Am', 'user', '{a}/ANLZ0002.DAT', 300, 'user', '6');
            "#,
        ))
        .expect("insert tracks");
        let ids = [
            "fresh",
            "analyzed",
            "imported",
            "edited-bpm",
            "reanalyzed",
            "files-gone",
        ];
        let tracks = collect_tracks_for_analysis(&conn, &ids.map(String::from)).expect("collect");
        assert_eq!(
            tracks[0].kept,
            KeptAnalysis {
                bpm: Some(140.0),
                key: Some("Dm".to_string())
            }
        );
        assert_eq!(tracks[1].kept, KeptAnalysis::default());
        assert_eq!(tracks[0].existing_first_beat_ms, Some(250));
        assert_eq!(tracks[1].existing_first_beat_ms, Some(300));
        assert_eq!(tracks[0].kept_first_beat_ms, Some(250));
        assert_eq!(tracks[1].kept_first_beat_ms, None);
        // An imported first beat stays only with the BPM imported with it.
        assert_eq!(tracks[2].kept_first_beat_ms, Some(120));
        assert_eq!(tracks[3].kept_first_beat_ms, None);
        assert_eq!(tracks[4].kept_first_beat_ms, None);
        // A waveform whose files are gone is analyzed as a first analysis:
        // the edited BPM, key and first beat stay.
        assert_eq!(
            tracks[5].kept,
            KeptAnalysis {
                bpm: Some(141.0),
                key: Some("Am".to_string())
            }
        );
        assert_eq!(tracks[5].kept_first_beat_ms, Some(300));
        assert!(!tracks[5].reanalysis);
        assert!(tracks[1].reanalysis);
    }

    #[test]
    fn retained_bpm_sets_its_own_first_beat_unless_one_is_kept() {
        let sample_rate = 44_100u32;
        let mut samples = vec![0.0; sample_rate as usize * 10];
        let period_samples = f64::from(sample_rate) * 60.0 / 120.0;
        for beat in 0..20 {
            let start = (0.2 * f64::from(sample_rate) + f64::from(beat) * period_samples) as usize;
            samples[start..start + 100].fill(1.0);
        }
        use crate::analysis::DetectionAudio;
        let audio = DetectionAudio::from_samples(&samples, sample_rate, &[], &[]);
        let silence = DetectionAudio::from_samples(&[0.0; 512], sample_rate, &[], &[]);
        let (first, placed) =
            first_beat_for_saved_bpm(&audio, Some(120.0), Some(100), Some(300), None);
        assert!(first.is_some_and(|ms| ms.abs_diff(200) <= 10), "{first:?}");
        assert!(placed);
        assert_eq!(
            first_beat_for_saved_bpm(&audio, Some(120.0), Some(100), Some(300), Some(250)),
            (Some(250), false)
        );
        assert_eq!(
            first_beat_for_saved_bpm(&audio, None, Some(100), Some(300), None),
            (Some(100), true)
        );
        assert_eq!(
            first_beat_for_saved_bpm(&silence, Some(120.0), Some(100), Some(300), None),
            (Some(300), false)
        );
    }

    #[test]
    fn analysis_update_marks_a_new_first_beat_as_estimated() {
        let conn = Connection::open_in_memory().expect("open db");
        setup_tracks_table(&conn);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, file_path, first_beat_ms, first_beat_ms_source, updated_at)
             VALUES ('user', 'User', '/m/u.mp3', 250, 'user', '1'),
                    ('same', 'Same', '/m/m.mp3', 250, 'user', '1'),
                    ('imported', 'Imported', '/m/i.mp3', 300, 'rekordbox', '1'),
                    ('kept', 'Kept', '/m/k.mp3', 300, 'rekordbox', '1');",
        )
        .expect("insert tracks");
        for (id, anchor) in [
            ("user", Some(200)),
            ("same", Some(250)),
            ("imported", Some(200)),
            ("kept", None),
        ] {
            conn.execute(
                TRACK_ANALYSIS_UPDATE_SQL,
                rusqlite::params![
                    120.0,
                    Option::<String>::None,
                    10_000,
                    Option::<String>::None,
                    Option::<String>::None,
                    "2",
                    id,
                    Option::<String>::None,
                    anchor,
                    Option::<String>::None,
                    Option::<f64>::None,
                    Option::<f64>::None,
                    crate::anlz::WAVEFORM_GENERATION,
                ],
            )
            .expect("persist analysis");
        }
        let beat = |id| {
            conn.query_row(
                "SELECT first_beat_ms, first_beat_ms_source FROM tracks WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?)),
            )
            .expect("read beat")
        };
        // A first beat the analysis placed is marked estimated, even when it
        // lands on the old value; with none placed, the old one and its
        // source stay.
        assert_eq!(beat("user"), (200, "estimated".to_string()));
        assert_eq!(beat("same"), (250, "estimated".to_string()));
        assert_eq!(beat("imported"), (200, "estimated".to_string()));
        assert_eq!(beat("kept"), (300, "rekordbox".to_string()));
    }

    #[test]
    fn analysis_records_the_waveform_generation_with_a_new_bundle() {
        let conn = Connection::open_in_memory().expect("open db");
        setup_tracks_table(&conn);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, file_path, waveform_peaks_path, waveform_generation, updated_at)
             VALUES ('drawn', 'Drawn', '/m/d.mp3', '/cache/old.DAT', 3, '1'),
                    ('key-only', 'Key only', '/m/k.mp3', '/cache/k.DAT', 3, '1');",
        )
        .expect("insert tracks");
        // A run that writes a bundle records the current pipeline; a run
        // that writes none leaves the old bundle's generation.
        for (id, bundle) in [("drawn", Some("/cache/new.DAT")), ("key-only", None)] {
            conn.execute(
                TRACK_ANALYSIS_UPDATE_SQL,
                rusqlite::params![
                    Option::<f64>::None,
                    "Am",
                    10_000,
                    Option::<String>::None,
                    bundle,
                    "2",
                    id,
                    Option::<String>::None,
                    Option::<u32>::None,
                    "stratum-v4",
                    Option::<f64>::None,
                    Option::<f64>::None,
                    crate::anlz::WAVEFORM_GENERATION,
                ],
            )
            .expect("persist analysis");
        }
        let generation = |id: &str| {
            conn.query_row(
                "SELECT waveform_generation FROM tracks WHERE id = ?1",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .expect("read generation")
        };
        assert_eq!(generation("drawn"), crate::anlz::WAVEFORM_GENERATION);
        assert_eq!(generation("key-only"), 3);
    }

    #[test]
    fn an_analyzed_bpm_drops_the_old_grids_tempo_range() {
        let conn = Connection::open_in_memory().expect("open db");
        setup_tracks_table(&conn);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, file_path, bpm, bpm_min, bpm_max, updated_at)
             VALUES ('reanalyzed', 'Reanalyzed', '/m/r.mp3', 129.5, 128, 131, '1'),
                    ('untouched', 'Untouched', '/m/u.mp3', 129.5, 128, 131, '1');",
        )
        .expect("insert tracks");
        // The detected BPM is written, and with it the constant grid the
        // analysis made: the old grid's range no longer applies. Without a
        // BPM (a key-only run) the range stays.
        conn.execute(
            TRACK_ANALYSIS_UPDATE_SQL,
            rusqlite::params![
                120.0,
                Option::<String>::None,
                10_000,
                Option::<String>::None,
                Option::<String>::None,
                "2",
                "reanalyzed",
                Option::<String>::None,
                Option::<u32>::None,
                Option::<String>::None,
                Option::<f64>::None,
                Option::<f64>::None,
                crate::anlz::WAVEFORM_GENERATION,
            ],
        )
        .expect("persist analysis");
        conn.execute(
            TRACK_ANALYSIS_UPDATE_SQL,
            rusqlite::params![
                Option::<f64>::None,
                Option::<String>::None,
                10_000,
                Option::<String>::None,
                Option::<String>::None,
                "2",
                "untouched",
                Option::<String>::None,
                Option::<u32>::None,
                Option::<String>::None,
                Option::<f64>::None,
                Option::<f64>::None,
                crate::anlz::WAVEFORM_GENERATION,
            ],
        )
        .expect("persist key-only analysis");
        let range = |id: &str| {
            conn.query_row(
                "SELECT bpm_min, bpm_max FROM tracks WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, Option<f64>>(0)?, row.get::<_, Option<f64>>(1)?)),
            )
            .expect("read range")
        };
        assert_eq!(range("reanalyzed"), (None, None));
        assert_eq!(range("untouched"), (Some(128.0), Some(131.0)));
    }

    #[test]
    fn analysis_update_replaces_the_source_of_a_detected_key() {
        let conn = Connection::open_in_memory().expect("open db");
        setup_tracks_table(&conn);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, file_path, tonality, tonality_source, updated_at)
             VALUES ('reanalyzed', 'Reanalyzed', '/m/r.mp3', 'Am', 'mixxx', '1'),
                    ('kept', 'Kept', '/m/k.mp3', 'Am', 'rekordbox', '1');",
        )
        .expect("insert tracks");
        // A detected key comes with its source; a kept one is written
        // without, as `run_local_analysis` does.
        for (id, key, source) in [
            ("reanalyzed", "C", Some("stratum-v4")),
            ("kept", "Am", None),
        ] {
            conn.execute(
                TRACK_ANALYSIS_UPDATE_SQL,
                rusqlite::params![
                    120.0,
                    key,
                    10_000,
                    Option::<String>::None,
                    Option::<String>::None,
                    "2",
                    id,
                    Option::<String>::None,
                    Option::<i64>::None,
                    source,
                    Option::<f64>::None,
                    Option::<f64>::None,
                    crate::anlz::WAVEFORM_GENERATION,
                ],
            )
            .expect("persist analysis");
        }
        let key = |id| {
            conn.query_row(
                "SELECT tonality, tonality_source FROM tracks WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .expect("read key")
        };
        assert_eq!(
            key("reanalyzed"),
            ("C".to_string(), "stratum-v4".to_string())
        );
        assert_eq!(key("kept"), ("Am".to_string(), "rekordbox".to_string()));
    }

    fn insert_track(conn: &Connection, id: &str, title: &str) {
        conn.execute(
            "INSERT INTO tracks (id, title, file_path, updated_at) VALUES (?1, ?2, ?3, '2026-04-01T00:00:00Z')",
            rusqlite::params![id, title, format!("/music/{id}.mp3")],
        )
        .expect("insert track");
    }

    #[test]
    fn resolve_analysis_parallelism_budget_reserves_two_cores_when_possible() {
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(24, None), 22);
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(8, None), 6);
    }

    #[test]
    fn resolve_analysis_parallelism_budget_never_drops_below_one() {
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(2, None), 1);
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(1, None), 1);
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(0, None), 1);
    }

    #[test]
    fn resolve_analysis_parallelism_budget_respects_explicit_cap() {
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(24, Some(5)), 5);
        assert_eq!(resolve_analysis_parallelism_budget_with_cap(4, Some(5)), 2);
    }

    #[test]
    fn resolve_memory_worker_cap_scales_with_available_memory() {
        // 16 GiB available, 256 MiB/worker budget: after 1 GiB headroom = 15
        // GiB; * 0.75 = 11.25 GiB; / 256MiB = 45.
        let cap = resolve_memory_worker_cap(17_179_869_184, 268_435_456);
        assert_eq!(cap, 45);
    }

    #[test]
    fn resolve_memory_worker_cap_binds_on_constrained_host() {
        // 4 GiB available (plausible "available" reading on a busy 16GB
        // desktop), 256 MiB/worker budget: after 1 GiB headroom = 3 GiB;
        // * 0.75 = 2.25 GiB; / 256MiB = 9.
        let cap = resolve_memory_worker_cap(4_294_967_296, 268_435_456);
        assert_eq!(cap, 9);
    }

    #[test]
    fn resolve_memory_worker_cap_never_returns_zero() {
        assert_eq!(resolve_memory_worker_cap(0, 268_435_456), 1);
        assert_eq!(resolve_memory_worker_cap(500_000_000, 268_435_456), 1);
    }

    #[test]
    fn resolve_memory_worker_cap_treats_zero_budget_as_unbounded() {
        assert_eq!(resolve_memory_worker_cap(1_000, 0), usize::MAX);
    }

    #[test]
    fn combine_worker_caps_takes_tighter_bound() {
        assert_eq!(combine_worker_caps(Some(12), Some(6)), Some(6));
        assert_eq!(combine_worker_caps(Some(6), Some(12)), Some(6));
        assert_eq!(combine_worker_caps(Some(6), None), Some(6));
        assert_eq!(combine_worker_caps(None, Some(6)), Some(6));
        assert_eq!(combine_worker_caps(None, None), None);
    }

    #[test]
    fn available_system_memory_bytes_respects_env_override() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "2000000000") };
        assert_eq!(super::available_system_memory_bytes(), Some(2_000_000_000));
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
    }

    #[test]
    fn available_system_memory_bytes_ignores_invalid_override() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "not-a-number") };
        let result = super::available_system_memory_bytes();
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        assert!(result.unwrap_or(0) > 0);
    }

    fn command_env_value(cmd: &Command, key: &str) -> Option<Option<String>> {
        cmd.get_envs().find_map(|(k, v)| {
            (k.to_string_lossy() == key).then(|| v.map(|v| v.to_string_lossy().to_string()))
        })
    }

    #[test]
    fn strip_appimage_lib_path_noop_without_appdir() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::remove_var("APPDIR") };
        unsafe { std::env::set_var("LD_LIBRARY_PATH", "/opt/custom/lib") };
        let mut cmd = Command::new("true");
        strip_appimage_lib_path(&mut cmd);
        unsafe { std::env::remove_var("LD_LIBRARY_PATH") };
        assert_eq!(command_env_value(&cmd, "LD_LIBRARY_PATH"), None);
    }

    #[test]
    fn strip_appimage_lib_path_noop_without_ld_library_path() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::set_var("APPDIR", "/tmp/.mount_abc/usr") };
        unsafe { std::env::remove_var("LD_LIBRARY_PATH") };
        let mut cmd = Command::new("true");
        strip_appimage_lib_path(&mut cmd);
        unsafe { std::env::remove_var("APPDIR") };
        assert_eq!(command_env_value(&cmd, "LD_LIBRARY_PATH"), None);
    }

    #[test]
    fn strip_appimage_lib_path_strips_appdir_entries_keeps_others() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::set_var("APPDIR", "/tmp/.mount_abc/usr") };
        unsafe {
            std::env::set_var(
                "LD_LIBRARY_PATH",
                "/tmp/.mount_abc/usr/lib:/opt/custom/lib:/tmp/.mount_abc/usr/lib64",
            )
        };
        let mut cmd = Command::new("true");
        strip_appimage_lib_path(&mut cmd);
        unsafe { std::env::remove_var("APPDIR") };
        unsafe { std::env::remove_var("LD_LIBRARY_PATH") };
        assert_eq!(
            command_env_value(&cmd, "LD_LIBRARY_PATH"),
            Some(Some("/opt/custom/lib".to_string()))
        );
    }

    #[test]
    fn strip_appimage_lib_path_removes_var_when_all_entries_stripped() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::set_var("APPDIR", "/tmp/.mount_abc/usr") };
        unsafe {
            std::env::set_var(
                "LD_LIBRARY_PATH",
                "/tmp/.mount_abc/usr/lib:/tmp/.mount_abc/usr/lib64",
            )
        };
        let mut cmd = Command::new("true");
        strip_appimage_lib_path(&mut cmd);
        unsafe { std::env::remove_var("APPDIR") };
        unsafe { std::env::remove_var("LD_LIBRARY_PATH") };
        assert_eq!(command_env_value(&cmd, "LD_LIBRARY_PATH"), Some(None));
    }

    #[test]
    fn resolve_worker_cap_for_engine_stratum_binds_under_memory_pressure() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_MAX_WORKERS") };
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "4294967296") };
        let cap = resolve_worker_cap_for_engine(AnalysisEngines::STRATUM);
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        // 4 GiB available, 2.5 GiB/worker budget: after 1 GiB headroom = 3
        // GiB; * 0.75 = 2.25 GiB; / 2.5 GiB = 0, floored to 1.
        assert_eq!(cap.memory_cap, Some(1));
        assert_eq!(cap.env_cap, None);
        assert_eq!(cap.combined, Some(1));
    }

    #[test]
    fn resolve_worker_cap_for_engine_essentia_uses_essentia_budget() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_MAX_WORKERS") };
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "17179869184") };
        let stratum_cap = resolve_worker_cap_for_engine(AnalysisEngines::STRATUM);
        let essentia_cap = resolve_worker_cap_for_engine(ESSENTIA_ONLY);
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        // Same available memory, different per-worker budgets (2.5 GiB vs
        // 1.25 GiB) must produce different caps -- proves the right per-engine
        // constant is actually selected, not just that some cap exists.
        assert_ne!(stratum_cap.memory_cap, essentia_cap.memory_cap);
        assert!(essentia_cap.memory_cap.unwrap() > stratum_cap.memory_cap.unwrap());
    }

    #[test]
    fn has_memory_headroom_for_engine_false_when_below_budget() {
        let _guard = env_var_lock().lock().unwrap();
        // 1 GiB available: entirely consumed by the flat headroom alone, so
        // there's zero usable budget left for even one stratum worker (2.5
        // GiB/worker) -- this must refuse, not silently proceed.
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "1073741824") };
        let allowed = has_memory_headroom_for_engine(AnalysisEngines::STRATUM);
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        assert!(!allowed);
    }

    #[test]
    fn has_memory_headroom_for_engine_true_when_ample() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "17179869184") };
        let allowed = has_memory_headroom_for_engine(AnalysisEngines::STRATUM);
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        assert!(allowed);
    }

    #[test]
    fn memory_cap_actually_reduces_worker_count_below_cpu_count() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_MAX_WORKERS") };
        // Simulate the reported 16GB/12-thread crash machine: ~13 GiB
        // available, far more CPU threads than the memory budget should allow.
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "13958643712") };
        let cap = resolve_worker_cap_for_engine(AnalysisEngines::STRATUM);
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        let cpu_workers = 12;
        let worker_count = resolve_analysis_parallelism_budget_with_cap(cpu_workers, cap.combined);
        // The concrete proof: a memory-scarce environment must reduce the
        // real worker count below what CPU count alone would allow.
        assert!(
            worker_count < resolve_analysis_parallelism_budget_with_cap(cpu_workers, None),
            "expected memory cap to bind below cpu_workers={cpu_workers}, got worker_count={worker_count}"
        );
    }

    #[test]
    fn batch_worker_count_reserves_headroom_on_high_core_ample_memory_host() {
        let _guard = env_var_lock().lock().unwrap();
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_MAX_WORKERS") };
        // Plenty of RAM, so the memory cap should never bind here -- this
        // isolates the headroom-reservation behavior on its own. Mirrors
        // `analysis_capacity`: resolve the engine cap, reserve ~2 cores.
        unsafe { std::env::set_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES", "137438953472") };
        let cap = resolve_worker_cap_for_engine(AnalysisEngines::STRATUM);
        unsafe { std::env::remove_var("DJTKIT_ANALYSIS_AVAILABLE_MEMORY_BYTES") };
        let cpu_workers = 24;
        let worker_count = resolve_analysis_parallelism_budget_with_cap(cpu_workers, cap.combined);
        // A high-core, high-RAM machine must never spin up one worker per
        // CPU -- that starves the OS/UI thread and makes the app
        // unresponsive even though every worker has enough memory.
        assert!(
            worker_count < cpu_workers,
            "expected ~2 cores of headroom on a {cpu_workers}-core host, got worker_count={worker_count}"
        );
        assert_eq!(worker_count, 22);
    }

    #[test]
    fn resolve_analysis_bpm_range_defaults_to_70_180() {
        assert_eq!(resolve_analysis_bpm_range(None), (70, 180));
        assert_eq!(resolve_analysis_bpm_range(Some("nonsense")), (70, 180));
    }

    #[test]
    fn resolve_analysis_bpm_range_parses_the_range_string() {
        assert_eq!(resolve_analysis_bpm_range(Some("88-175")), (88, 175));
        assert_eq!(resolve_analysis_bpm_range(Some(" 48 - 95 ")), (48, 95));
    }

    #[test]
    fn resolve_analysis_bpm_range_rejects_invalid_values() {
        assert_eq!(resolve_analysis_bpm_range(Some("9-9")), (70, 180));
        assert_eq!(resolve_analysis_bpm_range(Some("180-70")), (70, 180));
        assert_eq!(resolve_analysis_bpm_range(Some("0-180")), (70, 180));
    }

    #[test]
    fn essentia_result_requires_bpm_or_key() {
        assert!(!essentia_result_has_detected_values(&EssentiaResult {
            ok: true,
            bpm: None,
            key: None,
            first_beat_ms: None,
        }));
        assert!(!essentia_result_has_detected_values(&EssentiaResult {
            ok: true,
            bpm: None,
            key: Some("   ".to_string()),
            first_beat_ms: Some(0.0),
        }));
        assert!(essentia_result_has_detected_values(&EssentiaResult {
            ok: true,
            bpm: Some(128.0),
            key: None,
            first_beat_ms: None,
        }));
        assert!(essentia_result_has_detected_values(&EssentiaResult {
            ok: true,
            bpm: None,
            key: Some("Am".to_string()),
            first_beat_ms: None,
        }));
    }

    #[test]
    fn build_waveform_preview_reflects_dynamic_range() {
        // Simulate a track with quiet intro, loud middle, quiet outro
        let sample_rate = 44100;
        let duration_sec = 10;
        let n = sample_rate * duration_sec;
        let mut samples = vec![0.0f32; n];

        // Quiet intro (0-2s): amplitude 0.05
        for (i, sample) in samples.iter_mut().enumerate().take(2 * sample_rate) {
            let t = i as f32 / sample_rate as f32;
            *sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.05;
        }
        // Loud middle (2-8s): amplitude 0.8
        for (i, sample) in samples
            .iter_mut()
            .enumerate()
            .take(8 * sample_rate)
            .skip(2 * sample_rate)
        {
            let t = i as f32 / sample_rate as f32;
            *sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.8;
        }
        // Quiet outro (8-10s): amplitude 0.1
        for (i, sample) in samples
            .iter_mut()
            .enumerate()
            .take(10 * sample_rate)
            .skip(8 * sample_rate)
        {
            let t = i as f32 / sample_rate as f32;
            *sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.1;
        }

        let peaks = build_waveform_preview_from_samples(&samples, 100);
        assert_eq!(peaks.len(), 100);

        // Bins 0-19 = intro (quiet), bins 20-79 = middle (loud), bins 80-99 = outro (quiet)
        let intro_avg: f32 = peaks[0..20].iter().map(|&v| v as f32).sum::<f32>() / 20.0;
        let middle_avg: f32 = peaks[20..80].iter().map(|&v| v as f32).sum::<f32>() / 60.0;
        let outro_avg: f32 = peaks[80..100].iter().map(|&v| v as f32).sum::<f32>() / 20.0;

        assert!(
            middle_avg > intro_avg * 3.0,
            "middle ({middle_avg}) should be much louder than intro ({intro_avg})"
        );
        assert!(
            middle_avg > outro_avg * 3.0,
            "middle ({middle_avg}) should be much louder than outro ({outro_avg})"
        );
        assert!(
            peaks.iter().any(|&v| v > 80),
            "loudest section should have peaks near 100, got max={}",
            peaks.iter().max().unwrap()
        );
        assert!(
            intro_avg < 20.0,
            "quiet intro should have low peaks, got avg={intro_avg}"
        );
    }

    #[test]
    fn waveform_detail_entries_follow_cdj_detail_rate() {
        assert_eq!(waveform_detail_entries_for_duration(30_000), 4_504);
        assert_eq!(
            waveform_detail_bins_for_duration(8_000),
            super::MIN_WAVEFORM_BINS,
            "short tracks still keep enough bins for the preview chunks"
        );
        assert_eq!(waveform_detail_bins_for_duration(180_000), 27_004);
    }

    #[test]
    fn the_row_waveform_during_analysis_is_the_one_read_back_from_the_file() {
        let detail_bins = waveform_detail_bins_for_duration(180_000);
        let waveform =
            WaveformData::from_peaks((0..detail_bins).map(|i| ((i * 37) % 101) as u8).collect());

        let preview = waveform_preview_if_persisted(&waveform, &Some("/tmp/ANLZ0000.DAT".into()))
            .expect("preview");

        let ext = crate::anlz::build_anlz_ext_file(&waveform, "", None, 180_000, None, &[]);
        assert_eq!(
            Some(preview.clone()),
            crate::anlz::row_waveform_from_anlz_bytes(&ext)
        );
        assert_eq!(preview.len(), crate::anlz::ROW_WAVEFORM_ENTRIES * 4);
        assert_eq!(waveform_preview_if_persisted(&waveform, &None), None);
    }

    #[test]
    fn waveform_data_bass_section_gets_low_band_treble_gets_high_band() {
        let sample_rate = 44100;
        let bins = 20;
        // 2 seconds total: first half is 100Hz bass, second half is 8kHz treble
        let n = sample_rate * 2;
        let mut samples = vec![0.0f32; n];
        for (i, sample) in samples.iter_mut().enumerate().take(n / 2) {
            let t = i as f32 / sample_rate as f32;
            *sample = (t * 100.0 * std::f32::consts::TAU).sin() * 0.8;
        }
        for (i, sample) in samples.iter_mut().enumerate().skip(n / 2) {
            let t = i as f32 / sample_rate as f32;
            *sample = (t * 8000.0 * std::f32::consts::TAU).sin() * 0.8;
        }

        let data = super::waveform_from_samples(&samples, bins, 44_100);
        assert_eq!(data.peaks.len(), bins);
        assert_eq!(data.bands.len(), bins);

        // First half bins (0-9) should have low frequency bands (0-2)
        let bass_bands: Vec<u8> = data.bands[0..bins / 2].to_vec();
        let treble_bands: Vec<u8> = data.bands[bins / 2..bins].to_vec();

        let bass_avg = bass_bands.iter().map(|&b| b as f32).sum::<f32>() / bass_bands.len() as f32;
        let treble_avg =
            treble_bands.iter().map(|&b| b as f32).sum::<f32>() / treble_bands.len() as f32;

        assert!(
            bass_avg < 2.0,
            "bass section should have low band values (0-1), got avg={bass_avg}, bands={bass_bands:?}"
        );
        assert!(
            treble_avg > 3.0,
            "treble section should have high band values (4-5), got avg={treble_avg}, bands={treble_bands:?}"
        );
    }

    #[test]
    fn waveform_data_peaks_and_bands_have_same_length() {
        let samples: Vec<f32> = (0..44100)
            .map(|i| (i as f32 / 44100.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
            .collect();
        let data = super::waveform_from_samples(&samples, 150, 44_100);
        assert_eq!(data.peaks.len(), 150);
        assert_eq!(data.bands.len(), 150);
        // All bands must be in 0-5
        assert!(data.bands.iter().all(|&b| b <= 5));
    }

    #[test]
    fn waveform_data_empty_input_returns_empty() {
        let data = super::waveform_from_samples(&[], 100, 44_100);
        assert!(data.peaks.is_empty());
        assert!(data.bands.is_empty());

        let data = super::waveform_from_samples(&[0.5, 0.3], 0, 44_100);
        assert!(data.peaks.is_empty());
        assert!(data.bands.is_empty());
    }

    #[test]
    fn collect_tracks_for_analysis_preserves_requested_order_and_dedupes() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        setup_tracks_table(&conn);
        insert_track(&conn, "t1", "Track 1");
        insert_track(&conn, "t2", "Track 2");
        insert_track(&conn, "t3", "Track 3");

        let requested = vec![
            "t3".to_string(),
            "t2".to_string(),
            "t3".to_string(),
            "missing".to_string(),
            "t1".to_string(),
            " ".to_string(),
        ];
        let rows = collect_tracks_for_analysis(&conn, &requested).expect("collect tracks");
        let ids = rows.into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids, vec!["t3", "t2", "t1"]);
    }

    #[test]
    fn collect_tracks_for_analysis_returns_empty_for_blank_requests() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        setup_tracks_table(&conn);
        insert_track(&conn, "t1", "Track 1");

        let requested = vec!["".to_string(), "   ".to_string()];
        let rows = collect_tracks_for_analysis(&conn, &requested).expect("collect tracks");
        assert!(rows.is_empty());
    }

    /// Seeds a matrix that exercises the aligned "needs core analysis" predicate
    /// (`MISSING_CORE_ANALYSIS_SQL` == `!has_core_analysis_fields`): only
    /// waveform-path + positive bpm + positive duration matter; key/artwork
    /// don't, and zero / empty values re-qualify.
    fn seed_core_analysis_matrix(conn: &Connection) {
        let insert = |id: &str, bpm: &str, ton: &str, dur: &str, art: &str, wave: &str| {
            conn.execute(
                &format!(
                    "INSERT INTO tracks (id, title, file_path, bpm, tonality, duration_ms, artwork_path, waveform_peaks_path, updated_at)
                     VALUES ('{id}', '{id}', '/m/{id}.mp3', {bpm}, {ton}, {dur}, {art}, {wave}, '2026-04-02T00:00:00Z')"
                ),
                [],
            )
            .expect("seed row");
        };
        // Fully analyzed -- NOT selected.
        insert("ok", "120.0", "'8A'", "200000", "'/a.jpg'", "'/w.dat'");
        // Missing only key + artwork -- still NOT selected (hydration concern).
        insert("nokeyart", "120.0", "NULL", "200000", "NULL", "'/w.dat'");
        // bpm 0 (failed / bpm-only run) -- selected.
        insert("bpm0", "0", "'8A'", "200000", "'/a.jpg'", "'/w.dat'");
        // Empty waveform path -- selected.
        insert("nowave", "120.0", "'8A'", "200000", "'/a.jpg'", "''");
        // Duration 0 -- selected.
        insert("dur0", "120.0", "'8A'", "0", "'/a.jpg'", "'/w.dat'");
    }

    #[test]
    fn collect_tracks_for_analysis_auto_selects_tracks_missing_core_fields() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        setup_tracks_table(&conn);
        insert_track(&conn, "t1", "Track 1");
        seed_core_analysis_matrix(&conn);

        let mut ids = collect_tracks_for_analysis(&conn, &[])
            .expect("collect tracks")
            .into_iter()
            .map(|t| t.id)
            .collect::<Vec<_>>();
        ids.sort();
        assert_eq!(ids, vec!["bpm0", "dur0", "nowave", "t1"]);
    }

    // --- resolve_analysis_engines ---

    const ESSENTIA_ONLY: AnalysisEngines = AnalysisEngines {
        bpm: AnalysisEngine::Essentia,
        key: AnalysisEngine::Essentia,
    };

    #[test]
    fn resolve_analysis_engines_prefers_explicit_override() {
        let dir = tempdir().expect("tempdir");
        let db = crate::db::Db::new(dir.path()).expect("db init");
        let conn = db.connect().expect("connect");
        assert_eq!(
            resolve_analysis_engines(&conn, Some("essentia"), None),
            AnalysisEngines {
                bpm: AnalysisEngine::Essentia,
                key: AnalysisEngine::Stratum,
            }
        );
    }

    #[test]
    fn resolve_analysis_engines_reads_each_setting_when_no_override() {
        let dir = tempdir().expect("tempdir");
        let db = crate::db::Db::new(dir.path()).expect("db init");
        let conn = db.connect().expect("connect");
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, 'essentia', datetime('now'))",
            rusqlite::params![crate::service::SETTING_UI_KEY_ENGINE],
        )
        .expect("seed setting");

        assert_eq!(
            resolve_analysis_engines(&conn, None, None),
            AnalysisEngines {
                bpm: AnalysisEngine::Stratum,
                key: AnalysisEngine::Essentia,
            }
        );
    }

    #[test]
    fn resolve_analysis_engines_defaults_to_stratum_without_setting() {
        let dir = tempdir().expect("tempdir");
        let db = crate::db::Db::new(dir.path()).expect("db init");
        let conn = db.connect().expect("connect");
        assert_eq!(
            resolve_analysis_engines(&conn, None, None),
            AnalysisEngines::STRATUM
        );
    }

    #[test]
    fn mixed_engines_take_the_stratum_memory_budget() {
        let mixed = AnalysisEngines {
            bpm: AnalysisEngine::Stratum,
            key: AnalysisEngine::Essentia,
        };
        assert_eq!(
            analysis_bytes_per_worker(mixed),
            ANALYSIS_MEMORY_PER_WORKER_STRATUM_BYTES
        );
        assert_eq!(
            analysis_bytes_per_worker(ESSENTIA_ONLY),
            ANALYSIS_MEMORY_PER_WORKER_ESSENTIA_BYTES
        );
    }

    // --- normalize_essentia_result ---

    #[test]
    fn normalize_essentia_result_rounds_bpm_and_preserves_key() {
        let result = EssentiaResult {
            ok: true,
            bpm: Some(127.6),
            key: Some("8A".to_string()),
            first_beat_ms: None,
        };
        let normalized = normalize_essentia_result(result);
        assert_eq!(normalized.bpm, Some(128.0));
        assert_eq!(normalized.key.as_deref(), Some("8A"));
    }

    #[test]
    fn normalize_essentia_result_leaves_missing_bpm_alone() {
        let result = EssentiaResult {
            ok: true,
            bpm: None,
            key: Some("8A".to_string()),
            first_beat_ms: None,
        };
        assert_eq!(normalize_essentia_result(result).bpm, None);
    }

    // --- discover_cover_art_* ---

    #[test]
    fn discover_cover_art_in_dir_finds_preferred_names_in_priority_order() {
        let dir = tempdir().expect("tempdir");
        std::fs::write(dir.path().join("folder.jpg"), b"x").unwrap();
        std::fs::write(dir.path().join("cover.jpg"), b"x").unwrap();
        let found = discover_cover_art_in_dir(dir.path()).expect("cover found");
        assert_eq!(found.file_name().unwrap(), "cover.jpg");
    }

    #[test]
    fn discover_cover_art_in_dir_none_when_nothing_matches() {
        let dir = tempdir().expect("tempdir");
        assert!(discover_cover_art_in_dir(dir.path()).is_none());
    }

    #[test]
    fn discover_cover_art_path_and_in_parent_walk_directory_tree() {
        let dir = tempdir().expect("tempdir");
        let album_dir = dir.path().join("Artist/Album");
        std::fs::create_dir_all(&album_dir).expect("create album dir");
        std::fs::write(dir.path().join("Artist/cover.jpg"), b"x").expect("write cover");
        let audio_path = album_dir.join("track.mp3");
        std::fs::write(&audio_path, b"x").expect("write audio placeholder");

        assert!(
            discover_cover_art_path(&audio_path).is_none(),
            "no cover.jpg directly beside the track"
        );
        let found = discover_cover_art_in_parent(&audio_path).expect("cover found in parent dir");
        assert_eq!(found.file_name().unwrap(), "cover.jpg");
    }

    // --- build_waveform_preview_from_audio ---

    #[test]
    fn build_waveform_preview_from_audio_empty_for_zero_bins() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("f.mp3");
        std::fs::write(&path, b"not audio").unwrap();
        let result = build_waveform_preview_from_audio(&path, 0, 1000).expect("waveform");
        assert!(result.peaks.is_empty());
    }

    #[test]
    fn build_waveform_preview_from_audio_errors_when_decode_fails() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("not_audio.mp3");
        std::fs::write(&path, vec![7u8; 500]).unwrap();
        assert!(build_waveform_preview_from_audio(&path, 8, 1000).is_err());
    }

    // --- decode_audio_mono_samples ---

    #[test]
    fn decode_audio_mono_samples_errors_for_non_audio_file() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("not_audio.mp3");
        std::fs::write(&path, b"definitely not an audio file").unwrap();
        let err = decode_audio_mono_samples(&path, 1000).unwrap_err();
        match err {
            BackendError::Internal(msg) => assert!(msg.starts_with("decoder error: ")),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    // --- duration_ms_from_decoded ---

    #[test]
    fn duration_ms_from_decoded_computes_ms_and_rejects_zero_inputs() {
        assert_eq!(duration_ms_from_decoded(44_100, 44_100), Some(1000));
        assert_eq!(duration_ms_from_decoded(0, 44_100), None);
        assert_eq!(duration_ms_from_decoded(1000, 0), None);
    }

    // --- local_analysis_bundle_paths ---

    #[test]
    fn local_analysis_bundle_paths_uses_track_id_when_source_path_blank() {
        let dir = tempdir().expect("tempdir");
        let paths = local_analysis_bundle_paths(dir.path(), "track-123", "   ");
        let expected_base = format!("{:08X}", stable_u32_hash("track-123"));
        assert_eq!(
            paths.dat_path,
            dir.path().join(format!("{expected_base}.DAT"))
        );
    }

    #[test]
    fn local_analysis_bundle_paths_hashes_normalized_source_path() {
        let dir = tempdir().expect("tempdir");
        let a = local_analysis_bundle_paths(dir.path(), "track-123", "/Music/Song.mp3");
        let b = local_analysis_bundle_paths(dir.path(), "track-123", "/music/song.mp3");
        assert_eq!(
            a.dat_path, b.dat_path,
            "source path hashing is case-insensitive"
        );
    }

    // --- persist_library_artwork_thumbnail_from_image ---

    #[test]
    fn persist_library_artwork_thumbnail_from_image_writes_square_jpeg() {
        let dir = tempdir().expect("tempdir");
        let img = image::DynamicImage::new_rgb8(40, 20);
        let result = persist_library_artwork_thumbnail_from_image(img, dir.path(), "track-1")
            .expect("thumbnail written");
        assert!(Path::new(&result).is_file());
        assert!(result.ends_with("track-1.jpg"));
    }

    #[test]
    fn persist_library_artwork_thumbnail_from_image_none_for_zero_sized_image() {
        let dir = tempdir().expect("tempdir");
        let img = image::DynamicImage::new_rgb8(0, 10);
        assert!(persist_library_artwork_thumbnail_from_image(img, dir.path(), "track-1").is_none());
    }

    // --- waveforms of audio longer than the decode cap ---

    fn waveform_fields(w: &crate::anlz::WaveformData) -> Vec<Vec<u8>> {
        vec![
            w.peaks.clone(),
            w.bands.clone(),
            w.low_energy.clone(),
            w.mid_energy.clone(),
            w.high_energy.clone(),
            w.low_energy_full.clone(),
            w.mid_energy_full.clone(),
            w.high_energy_full.clone(),
        ]
    }

    #[test]
    fn three_band_levels_separate_bass_mid_and_treble() {
        for (band, frequency) in [60.0, 600.0, 8_000.0].into_iter().enumerate() {
            let samples: Vec<f32> = (0..44_100 * 2)
                .map(|i| (i as f32 / 44_100.0 * frequency * std::f32::consts::TAU).sin() * 0.5)
                .collect();
            let levels = super::waveform_from_samples(&samples, 2400, 44_100).three_band;
            // 150 entries a second, whatever the bin count.
            assert_eq!(levels.peak[0].len(), 300);
            let at = levels.peak.each_ref().map(|lane| lane[200]);
            assert!(at[band] > 0.35, "{frequency} Hz: {at:?}");
            for other in (0..3).filter(|&other| other != band) {
                assert!(at[other] < at[band] / 2.0, "{frequency} Hz: {at:?}");
            }
        }
    }

    #[test]
    fn waveform_in_chunks_matches_the_waveform_of_all_samples_at_once() {
        let n = 44_100 * 3 + 17;
        let samples: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / 44_100.0;
                (t * 55.0 * std::f32::consts::TAU).sin()
                    * if (i / 9000) % 2 == 0 { 0.9 } else { 0.1 }
                    + (t * 3_000.0 * std::f32::consts::TAU).sin() * 0.05
            })
            .collect();
        let bins = 450;
        let whole = super::waveform_from_samples(&samples, bins, 44_100);
        let mut acc = super::WaveformAccumulator::new(bins, n, 44_100);
        let mut rest = &samples[..];
        let mut size = 1;
        while !rest.is_empty() {
            let (head, tail) = rest.split_at(size.min(rest.len()));
            acc.push(head);
            rest = tail;
            size = size * 7 % 5_003 + 1;
        }
        let chunked = acc.finish();
        assert_eq!(waveform_fields(&chunked), waveform_fields(&whole));
        assert_eq!(chunked.peak_level, whole.peak_level);
        assert_eq!(chunked.three_band, whole.three_band);
    }

    /// A mono 16-bit WAV of `samples` at `rate`.
    fn write_mono_wav(path: &std::path::Path, rate: u32, samples: &[f32]) {
        let data: Vec<u8> = samples
            .iter()
            .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32_000.0) as i16).to_le_bytes())
            .collect();
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        std::fs::write(path, out).expect("write wav");
    }

    /// Keeps the strongest late window from the single decode, and nothing
    /// more when it finishes. The onset envelope still covers all of it.
    #[test]
    fn decode_for_detection_keeps_only_the_key_window() {
        use crate::analysis::{KEY_WINDOW_SECS, onset_envelope};
        use crate::service::analysis::decode_for_detection;
        let dir = tempdir().expect("tempdir");
        let rate = 8_000u32;
        let secs = |s: usize| s * rate as usize;
        // 6 minutes: quiet hiss, then a loud 600 Hz tone from 3:30 to 6:00.
        let mut seed = 7u32;
        let samples: Vec<f32> = (0..secs(360))
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.02;
                let tone = if i >= secs(210) {
                    (i as f32 / rate as f32 * 600.0 * std::f32::consts::TAU).sin() * 0.8
                } else {
                    0.0
                };
                hiss + tone
            })
            .collect();
        let path = dir.path().join("late.wav");
        write_mono_wav(&path, rate, &samples);
        let (whole, _) = decode_audio_mono_samples(&path, secs(400)).expect("decode");

        let decoded =
            decode_for_detection(&path, waveform_detail_bins_for_duration).expect("decode");
        let audio = &decoded.audio;
        assert_eq!(audio.window.len(), secs(KEY_WINDOW_SECS));
        assert!(audio.window_start >= secs(175), "{}", audio.window_start);
        assert_eq!(
            audio.window,
            whole[audio.window_start..audio.window_start + audio.window.len()]
        );
        assert_eq!(audio.envelope, onset_envelope(&whole));

        // A window at the start comes from the first pass alone.
        let early: Vec<f32> = samples.iter().rev().copied().collect();
        let path = dir.path().join("early.wav");
        write_mono_wav(&path, rate, &early);
        let (whole, _) = decode_audio_mono_samples(&path, secs(400)).expect("decode");
        let decoded =
            decode_for_detection(&path, waveform_detail_bins_for_duration).expect("decode");
        assert_eq!(decoded.audio.window_start, 0);
        assert_eq!(decoded.audio.window, whole[..secs(KEY_WINDOW_SECS)]);
    }

    // A track longer than the decode cap: silent for 3 s, then loud. Its
    // waveform keeps the loud part at 3 s instead of stretching the decoded
    // first second over the whole track (which drew no sound at all).
    #[test]
    fn a_track_longer_than_the_decode_cap_keeps_its_time_axis() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("long.wav");
        let rate = 8_000u32;
        let samples: Vec<f32> = (0..rate as usize * 4)
            .map(|i| {
                if i < rate as usize * 3 {
                    0.0
                } else {
                    (i as f32 / rate as f32 * 60.0 * std::f32::consts::TAU).sin() * 0.8
                }
            })
            .collect();
        write_mono_wav(&path, rate, &samples);

        let cap = rate as usize; // one second
        let waveform = build_waveform_preview_from_audio(&path, 40, cap).expect("waveform");
        assert_eq!(waveform.peaks.len(), 40);
        assert!(
            waveform.peaks[..30].iter().all(|&p| p == 0),
            "{:?}",
            waveform.peaks
        );
        assert!(
            waveform.peaks[30..].iter().all(|&p| p > 50),
            "{:?}",
            waveform.peaks
        );

        // What the cap leaves alone is built as before.
        let whole =
            build_waveform_preview_from_audio(&path, 40, rate as usize * 10).expect("waveform");
        assert_eq!(waveform_fields(&whole), waveform_fields(&waveform));
    }
}
