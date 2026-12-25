//! `0.9.2-mp3-timeline`: puts what the app saved up to 0.9.1 where rekordbox
//! and the players have the audio (docs/WAVEFORMS.md "MP3 timeline").
//!
//! Up to 0.9.1 analysis left out the header frame most MP3s start with, which
//! the players play as 26 ms of silence, so the waveform, beat grid and cues
//! of such a track were that much early. The app's own playback trimmed 25 ms
//! more, so a grid set by ear with the metronome is 51 ms early. The app
//! didn't record which way a grid was set: one set by hand moves with
//! everything else and then snaps to the beat in the audio when that is near.
//!
//! The waveforms in the app's cache are moved, not drawn again, so nothing
//! needs analysis. What came from rekordbox or a player is right already.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, params};

use super::BackendService;
use super::analysis::decode_for_detection;
use super::cues::mark_track_edited_tx;
use super::migrations::Outcome;
use super::rekordbox_resources::local_cache_bundle_dat;
use crate::anlz::{
    AnlzBundlePaths, DETAIL_ENTRIES_PER_SECOND, WAVEFORM_GENERATION, anlz_chunk_payload,
    shift_detail_waveforms,
};
use crate::audio::{AudioFormat, mp3_shift_from_mixxx_ms, mp3_shift_since_0_9_1_ms};
use crate::error::BackendResult;
use crate::logging;
use crate::utils::counted;

/// The generation of the waveforms this makes. Fixed here, whatever
/// `WAVEFORM_GENERATION` becomes.
const MOVED_GENERATION: i64 = 5;
const _: () = assert!(WAVEFORM_GENERATION >= MOVED_GENERATION);
/// Recorded with the values of tracks without a cached bundle, which nothing
/// else tells apart from ones already moved.
const UNBUNDLED_DONE: &str = "0.9.2-mp3-timeline-unbundled";
/// How far from the beat in the audio a grid set by hand still counts as set
/// on it. By ear it is 25 ms off once moved.
const SNAP_MS: f64 = 40.0;

struct SavedTrack {
    id: String,
    audio: PathBuf,
    /// `waveform_peaks_path` as stored, if any.
    waveform_path: Option<String>,
    /// The bundle's `.DAT` when it is one the app drew before this.
    old_bundle: Option<PathBuf>,
    duration_ms: Option<u64>,
    sample_rate: Option<u32>,
    bpm: Option<f64>,
    first_beat_ms: Option<u32>,
    first_beat_source: Option<String>,
    cue_source: Option<String>,
    from_rekordbox: bool,
}

/// How many ms later a track's audio is than what was saved with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Shift {
    /// Than in the app's analysis.
    app: u32,
    /// Than in Mixxx.
    mixxx: u32,
}

/// How far a track's saved values move, in ms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Moves {
    length: i64,
    first_beat: i64,
    cues: i64,
}

impl Moves {
    fn none(self) -> bool {
        self == Self::default()
    }
}

pub(super) fn move_to_player_timeline(
    svc: &BackendService,
    progress: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let mut conn = svc.db.connect()?;
    let tracks = load_tracks(svc, &conn)?;
    move_unbundled(&mut conn, &tracks)?;

    // Case variants of one file's path share a bundle.
    let mut bundles = BTreeMap::<&Path, Vec<&SavedTrack>>::new();
    for track in &tracks {
        if let Some(dat) = &track.old_bundle {
            bundles.entry(dat).or_default().push(track);
        }
    }
    let total = bundles.len();
    let (mut moved, mut failed) = (0usize, 0usize);
    for (i, (dat, tracks)) in bundles.into_iter().enumerate() {
        match move_bundle(svc, &mut conn, dat, &tracks) {
            Ok(shifted) => moved += usize::from(shifted),
            Err(err) => {
                failed += 1;
                logging::debug(
                    "migrations",
                    format!(
                        "{} not moved, its track needs analysis: {err}",
                        dat.display(),
                        err = err.english()
                    ),
                );
            }
        }
        progress(i + 1, total, "");
    }
    logging::debug(
        "migrations",
        format!(
            "moved {} to the players' timeline; {} of {total} not moved",
            counted(moved, "waveform", "waveforms"),
            failed
        ),
    );
    Ok(Outcome::Done)
}

fn load_tracks(svc: &BackendService, conn: &Connection) -> BackendResult<Vec<SavedTrack>> {
    let waveform_dir = crate::db::waveform_cache_dir(&svc.db.data_dir());
    let mut stmt = conn.prepare(
        "SELECT id, file_path, NULLIF(TRIM(COALESCE(waveform_peaks_path, '')), ''),
                COALESCE(waveform_generation, 0), duration_ms, sample_rate_hz, bpm,
                first_beat_ms, first_beat_ms_source, cue_source,
                COALESCE(rekordbox_db_source, 0)
         FROM tracks",
    )?;
    let rows = stmt.query_map([], |row| {
        let waveform_path: Option<String> = row.get(2)?;
        let old = row.get::<_, i64>(3)? < MOVED_GENERATION;
        let unsigned = |value: Option<i64>| value.and_then(|v| u32::try_from(v).ok());
        Ok(SavedTrack {
            id: row.get(0)?,
            audio: PathBuf::from(row.get::<_, String>(1)?.trim()),
            old_bundle: waveform_path
                .as_deref()
                .filter(|_| old)
                .and_then(|path| local_cache_bundle_dat(&waveform_dir, Path::new(path)))
                .filter(|dat| dat.is_file()),
            waveform_path,
            duration_ms: unsigned(row.get(4)?).map(u64::from).filter(|ms| *ms > 0),
            sample_rate: unsigned(row.get(5)?).filter(|rate| *rate > 0),
            bpm: row.get::<_, Option<f64>>(6)?.filter(|bpm| *bpm > 0.0),
            first_beat_ms: unsigned(row.get(7)?),
            first_beat_source: row.get(8)?,
            cue_source: row.get(9)?,
            from_rekordbox: row.get(10)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Moves the values of tracks whose waveform isn't the app's: a Mixxx import
/// not analyzed yet, and what was set by hand on a track without a waveform.
/// All at once, and only once.
fn move_unbundled(conn: &mut Connection, tracks: &[SavedTrack]) -> BackendResult<()> {
    let done = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM data_migrations WHERE id = ?1)",
        [UNBUNDLED_DONE],
        |row| row.get::<_, bool>(0),
    )?;
    if done {
        return Ok(());
    }
    let moves: Vec<(&SavedTrack, Shift, Moves)> = tracks
        .iter()
        .filter(|track| track.old_bundle.is_none() && is_mp3(track))
        .map(|track| {
            // With a waveform of rekordbox's or a USB's, or one already on
            // the new timeline, what was set by hand is right.
            let own_time = track.waveform_path.is_none() && !track.from_rekordbox;
            let shift = shift_of_file(&track.audio);
            let app = if own_time { shift.app } else { 0 };
            let shift = Shift { app, ..shift };
            (track, shift, track.moves(shift, None))
        })
        .collect();
    let tx = conn.transaction()?;
    for (track, shift, moves) in moves {
        apply_moves(&tx, track, shift, moves)?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO data_migrations (id, applied_at) VALUES (?1, ?2)",
        params![UNBUNDLED_DONE, super::now()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Moves the bundle at `dat` and the values of its `tracks`. True when its
/// audio was early. The tracks have no waveform while the files are written:
/// stopped there, they need analysis, and nothing moves twice.
fn move_bundle(
    svc: &BackendService,
    conn: &mut Connection,
    dat: &Path,
    tracks: &[&SavedTrack],
) -> BackendResult<bool> {
    let paths = AnlzBundlePaths::from_dat(dat.to_path_buf());
    let mut files = Vec::new();
    for path in paths.files() {
        if path.is_file() {
            files.push((path, std::fs::read(path)?));
        }
    }
    let Some(first) = tracks.first() else {
        return Ok(false);
    };
    let shift = if !is_mp3(first) {
        Shift::default()
    } else if first.audio.is_file() {
        shift_of_file(&first.audio)
    } else {
        // The drive isn't plugged in: the bundle tells.
        let app = shift_of_bundle(&files, first);
        Shift { app, mixxx: app }
    };
    let moves: Vec<Moves> = tracks
        .iter()
        .map(|track| {
            let snapped = (shift.app > 0)
                .then(|| track.first_beat_in_audio(shift.app))
                .flatten();
            track.moves(shift, snapped)
        })
        .collect();

    let tx = conn.transaction()?;
    for (track, moves) in tracks.iter().zip(&moves) {
        apply_moves(&tx, track, shift, *moves)?;
        tx.execute(
            "UPDATE tracks SET waveform_peaks_path = NULL, waveform_generation = NULL
             WHERE id = ?1",
            params![track.id],
        )?;
    }
    tx.commit()?;

    if let Some(duration_ms) = first.duration_ms {
        for (path, bytes) in &files {
            let bytes = shift_detail_waveforms(bytes, duration_ms, shift.app);
            crate::atomic_write::atomic_write_bytes(path, &bytes)?;
        }
    }

    let tx = conn.transaction()?;
    for track in tracks {
        tx.execute(
            "UPDATE tracks SET waveform_peaks_path = ?1, waveform_generation = ?2 WHERE id = ?3",
            params![track.waveform_path, MOVED_GENERATION, track.id],
        )?;
    }
    tx.commit()?;
    for (track, moves) in tracks.iter().zip(&moves) {
        if !moves.none() {
            svc.regenerate_cached_anlz_or_log(&track.id);
        }
    }
    Ok(shift.app > 0)
}

fn is_mp3(track: &SavedTrack) -> bool {
    AudioFormat::of_path(&track.audio) == Some(AudioFormat::Mp3)
}

fn shift_of_file(audio: &Path) -> Shift {
    Shift {
        app: mp3_shift_since_0_9_1_ms(audio).unwrap_or(0),
        mixxx: mp3_shift_from_mixxx_ms(audio),
    }
}

/// [`Shift::app`] without the audio file: the bundle's seek index counts the
/// header frame the players play, the saved length doesn't.
fn shift_of_bundle(files: &[(&Path, Vec<u8>)], track: &SavedTrack) -> u32 {
    let samples = files
        .iter()
        .find_map(|(_, bytes)| anlz_chunk_payload(bytes, b"PVBR"))
        .and_then(|body| body.last_chunk::<4>())
        .map(|total| f64::from(u32::from_be_bytes(*total)));
    let (Some(samples), Some(duration_ms)) = (samples, track.duration_ms) else {
        return 0;
    };
    let rate = f64::from(track.sample_rate.unwrap_or(44_100));
    let frame_ms = 1152.0 * 1000.0 / rate;
    let missing_ms = samples * 1000.0 / rate - duration_ms as f64;
    // The saved length is rounded down.
    if (missing_ms - frame_ms).abs() <= 2.0 {
        frame_ms.round() as u32
    } else {
        0
    }
}

impl SavedTrack {
    /// How far each value moves, by where it came from. `snapped` is where a
    /// first beat set by hand goes instead.
    fn moves(&self, shift: Shift, snapped: Option<u32>) -> Moves {
        let app = i64::from(shift.app);
        // What was set by hand moves together, so a cue stays on its beat.
        let by_hand = match (self.first_beat_source.as_deref(), self.first_beat_ms) {
            (Some("user"), Some(old)) => snapped.map_or(app, |new| i64::from(new) - i64::from(old)),
            _ => app,
        };
        let of_source = |source: Option<&str>| match source {
            Some("rekordbox" | "usb") => 0,
            Some("mixxx") => i64::from(shift.mixxx),
            Some("user") => by_hand,
            _ => app,
        };
        Moves {
            length: if self.old_bundle.is_some() { app } else { 0 },
            first_beat: match self.first_beat_ms {
                Some(_) => of_source(self.first_beat_source.as_deref()),
                None => 0,
            },
            cues: of_source(self.cue_source.as_deref()),
        }
    }

    /// Where a first beat set by hand goes when a beat of the audio, at the
    /// track's BPM, is within [`SNAP_MS`] of it once it is moved by `shift_ms`.
    fn first_beat_in_audio(&self, shift_ms: u32) -> Option<u32> {
        let old = self
            .first_beat_ms
            .filter(|_| self.first_beat_source.as_deref() == Some("user"))?;
        let bpm = self.bpm?;
        // Only the beats are wanted, no waveform.
        let bins = |duration_ms: u64| {
            (duration_ms * u64::from(DETAIL_ENTRIES_PER_SECOND) / 1000).max(400) as usize
        };
        let audio = decode_for_detection(&self.audio, bins).ok()?.audio;
        let beat = audio.place_first_beat(bpm)? * 1000.0;
        Some(snap(f64::from(old + shift_ms), beat, 60_000.0 / bpm))
    }
}

/// `at`, or the beat nearest to it when that is within [`SNAP_MS`]. Beats are
/// `interval` apart, one of them at `beat`; all in ms.
fn snap(at: f64, beat: f64, interval: f64) -> u32 {
    let nearest = beat + ((at - beat) / interval).round() * interval;
    let near = (nearest - at).abs() <= SNAP_MS;
    (if near { nearest } else { at }).round().max(0.0) as u32
}

fn apply_moves(
    tx: &Transaction<'_>,
    track: &SavedTrack,
    shift: Shift,
    moves: Moves,
) -> BackendResult<()> {
    if shift.app > 0 {
        // Made from the audio without the header frame: made again when needed.
        tx.execute(
            "UPDATE track_transcodes SET source_modified_at = NULL WHERE track_id = ?1",
            params![track.id],
        )?;
    }
    if moves.none() {
        return Ok(());
    }
    tx.execute(
        "UPDATE tracks SET duration_ms = duration_ms + ?1,
                           first_beat_ms = MAX(first_beat_ms + ?2, 0)
         WHERE id = ?3",
        params![moves.length, moves.first_beat, track.id],
    )?;
    let cues = tx.execute(
        "UPDATE track_cues SET position_ms = MAX(position_ms + ?1, 0) WHERE track_id = ?2",
        params![moves.cues, track.id],
    )?;
    if moves.length != 0 || moves.first_beat != 0 || (cues > 0 && moves.cues != 0) {
        mark_track_edited_tx(tx, &track.id, &super::now())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::analysis::waveform_detail_bins_for_duration;
    use crate::timeline_tests::write_lame_click_mp3;

    /// The first click of the test MP3 is 200 ms into the source.
    const CLICK_MS: i64 = 200 + 25 + 26;

    struct Fixture {
        _dir: tempfile::TempDir,
        svc: BackendService,
        mp3: PathBuf,
        dat: PathBuf,
        /// The bundle as this version draws it.
        fresh: Vec<Vec<u8>>,
    }

    /// A LAME click MP3 with a cached bundle as 0.9.1 drew it.
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let svc = BackendService::new(dir.path().join("data")).unwrap();
        let mp3 = dir.path().join("click.mp3");
        write_lame_click_mp3(&mp3, 20, 200);
        let decoded = decode_for_detection(&mp3, waveform_detail_bins_for_duration).unwrap();
        let waveform = decoded.waveform.unwrap();
        let duration_ms = decoded.duration_ms.unwrap();
        let fresh = vec![
            crate::anlz::build_anlz_dat_file(
                &waveform,
                "",
                Some(120.0),
                duration_ms,
                Some(251),
                &[],
            ),
            crate::anlz::build_anlz_ext_file(
                &waveform,
                "",
                Some(120.0),
                duration_ms,
                Some(251),
                &[],
            ),
            crate::anlz::build_anlz_2ex_file(&waveform, "", duration_ms),
        ];
        let waveforms = crate::db::waveform_cache_dir(&svc.db.data_dir());
        std::fs::create_dir_all(&waveforms).unwrap();
        let dat = waveforms.join("OLD.DAT");
        for (path, bytes) in AnlzBundlePaths::from_dat(dat.clone())
            .files()
            .iter()
            .zip(&fresh)
        {
            std::fs::write(path, as_0_9_1_drew_it(bytes)).unwrap();
        }
        let mut dat_bytes = std::fs::read(&dat).unwrap();
        // The seek index analysis fills in.
        let frames = (duration_ms as f64 * 44.1 / 1152.0).round() as u32;
        let pvbr = dat_bytes.windows(4).position(|w| w == b"PVBR").unwrap();
        dat_bytes[pvbr + 1616..pvbr + 1620].copy_from_slice(&(frames * 1152).to_be_bytes());
        std::fs::write(&dat, dat_bytes).unwrap();
        Fixture {
            _dir: dir,
            svc,
            mp3,
            dat,
            fresh,
        }
    }

    /// `bytes` with 4 entries less in front and 4 empty ones at the end.
    fn as_0_9_1_drew_it(bytes: &[u8]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        for (tag, len) in [(b"PWV3", 1usize), (b"PWV5", 2), (b"PWV7", 3)] {
            let Some(chunk) = crate::anlz::anlz_chunks(bytes).find(|chunk| &chunk.tag == tag)
            else {
                continue;
            };
            let body = &mut out[chunk.body];
            let end = body.len();
            body.copy_within(4 * len.., 0);
            body[end - 4 * len..].fill(0);
        }
        out
    }

    struct Row {
        first_beat: (i64, &'static str),
        cues: (i64, &'static str),
        bundled: bool,
    }

    impl Fixture {
        fn duration_0_9_1(&self) -> i64 {
            crate::service::analysis::detect_track_duration_ms(&self.mp3).unwrap() as i64 - 26
        }

        fn add(&self, id: &str, audio: &Path, row: &Row) {
            let conn = self.svc.db.connect().unwrap();
            conn.execute(
                "INSERT INTO tracks (id, title, artist, file_path, waveform_peaks_path,
                    waveform_generation, duration_ms, sample_rate_hz, bpm, first_beat_ms,
                    first_beat_ms_source, cue_source, created_at, updated_at)
                 VALUES (?1, ?1, 'A', ?2, ?3, 4, ?4, 44100, 120.0, ?5, ?6, ?7, '1', '1')",
                params![
                    id,
                    audio.to_string_lossy(),
                    row.bundled.then(|| self.dat.to_string_lossy().to_string()),
                    self.duration_0_9_1(),
                    row.first_beat.0,
                    row.first_beat.1,
                    row.cues.1
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO track_cues (id, track_id, position_ms, sort_order, created_at, updated_at)
                 VALUES (?1, ?1, ?2, 0, '1', '1')",
                params![id, row.cues.0],
            )
            .unwrap();
        }

        fn run(&self) {
            move_to_player_timeline(&self.svc, &mut |_, _, _| {}).unwrap();
        }

        /// First beat, cue, length and generation.
        fn values(&self, id: &str) -> (i64, i64, i64, Option<i64>) {
            self.svc
                .db
                .connect()
                .unwrap()
                .query_row(
                    "SELECT first_beat_ms, position_ms, duration_ms, waveform_generation
                     FROM tracks JOIN track_cues ON track_id = tracks.id WHERE tracks.id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap()
        }

        /// The entry of the second click in each detail waveform.
        fn click_entries(files: &[Vec<u8>]) -> Vec<usize> {
            let mut out = Vec::new();
            for (tag, len, height) in [
                (b"PWV3", 1usize, (|e: &[u8]| e[0] & 0x1f) as fn(&[u8]) -> u8),
                (b"PWV5", 2, |e| (e[1] >> 2) & 0x1f),
                (b"PWV7", 3, |e| e[0]),
            ] {
                let body = files
                    .iter()
                    .find_map(|file| anlz_chunk_payload(file, tag))
                    .unwrap();
                let heights: Vec<u8> = body.chunks(len).map(height).collect();
                let near = &heights[80..140];
                let top = near.iter().max().unwrap();
                out.push(heights.len());
                out.push(80 + near.iter().position(|h| h == top).unwrap());
            }
            out
        }
    }

    #[test]
    fn each_value_moves_by_where_it_came_from_and_only_once() {
        let f = fixture();
        let at = CLICK_MS - 26;
        let row = |first_beat, cues, bundled| Row {
            first_beat,
            cues,
            bundled,
        };
        let gone = f.mp3.with_file_name("unplugged.mp3");
        let cases: Vec<(&str, &Path, Row, (i64, i64))> = vec![
            (
                "ours",
                &f.mp3,
                row((at, "estimated"), (at, "user"), true),
                (at + 26, at + 26),
            ),
            // Set by eye: on the old waveform's click. By ear: on the app's
            // old playback, 25 ms earlier. Cues stay on their beat.
            (
                "by-eye",
                &f.mp3,
                row((at, "user"), (at + 500, "user"), true),
                (CLICK_MS, CLICK_MS + 500),
            ),
            (
                "by-ear",
                &f.mp3,
                row((at - 25, "user"), (at + 475, "user"), true),
                (CLICK_MS, CLICK_MS + 500),
            ),
            // Put somewhere else on purpose.
            (
                "elsewhere",
                &f.mp3,
                row((at + 100, "user"), (at + 100, "user"), true),
                (at + 126, at + 126),
            ),
            (
                "rekordbox",
                &f.mp3,
                row((CLICK_MS, "rekordbox"), (CLICK_MS, "rekordbox"), true),
                (CLICK_MS, CLICK_MS),
            ),
            (
                "player",
                &f.mp3,
                row((at, "estimated"), (CLICK_MS, "usb"), true),
                (at + 26, CLICK_MS),
            ),
            (
                "mixxx",
                &f.mp3,
                row((at, "mixxx"), (at, "mixxx"), false),
                (at + 26, at + 26),
            ),
        ];
        for (id, audio, row, _) in &cases {
            // Each track is a file of its own.
            let own = audio.with_file_name(format!("{id}.mp3"));
            std::fs::copy(audio, &own).unwrap();
            f.add(id, &own, row);
        }
        for _ in 0..2 {
            f.run();
            for (id, _, row, (first_beat, cue)) in &cases {
                let (beat, position, duration, generation) = f.values(id);
                // Our detection is a few ms off the click's centre.
                let off = if ["by-eye", "by-ear"].contains(id) {
                    12
                } else {
                    0
                };
                assert!((beat - first_beat).abs() <= off, "{id}: first beat {beat}");
                assert!((position - cue).abs() <= off, "{id}: cue {position}");
                let longer = if row.bundled { 26 } else { 0 };
                assert_eq!(duration, f.duration_0_9_1() + longer, "{id}");
                assert_eq!(generation, Some(if row.bundled { 5 } else { 4 }), "{id}");
            }
        }
        let (eye, ear) = (f.values("by-eye"), f.values("by-ear"));
        assert_eq!(eye, ear, "both ways of setting a grid end up the same");
        assert_eq!(eye.1 - eye.0, 500);

        // The waveforms are where a new analysis draws them.
        let moved: Vec<Vec<u8>> = AnlzBundlePaths::from_dat(f.dat.clone())
            .files()
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        let (moved, fresh) = (
            Fixture::click_entries(&moved),
            Fixture::click_entries(&f.fresh),
        );
        for (moved, fresh) in moved.iter().zip(&fresh) {
            assert!(moved.abs_diff(*fresh) <= 1, "{moved} {fresh}");
        }

        // Not plugged in: the bundle tells.
        let f = fixture();
        f.add("gone", &gone, &row((at, "estimated"), (at, "user"), true));
        f.run();
        let (beat, cue, ..) = f.values("gone");
        assert_eq!((beat, cue), (at + 26, at + 26));
    }

    #[test]
    fn a_first_beat_snaps_only_to_a_near_beat() {
        assert_eq!(snap(225.0, 250.0, 500.0), 250);
        assert_eq!(snap(1_239.0, 250.0, 500.0), 1_250);
        assert_eq!(snap(350.0, 250.0, 500.0), 350);
        assert_eq!(snap(5.0, 490.0, 500.0), 0);
    }
}
