//! One-time data migrations: work that upgrades data an older app version
//! wrote, run once per install and recorded in the `data_migrations` table.
//! See docs/APP_DATA_MODEL.md ("Data migrations").
//!
//! Adding one is a single entry in [`MIGRATIONS`]. Rules:
//! - the id is a stable name, never renamed or reused;
//! - a migration is safe to re-run: it touches only data still in the old
//!   state, with atomic file writes, so a crash before it is recorded just
//!   repeats harmless work;
//! - `Startup` migrations are quick and run before the UI reads anything;
//!   `Background` ones run as a progress-bar job and report progress.

use crate::utils::counted;
use std::sync::atomic::Ordering;

use rusqlite::{OptionalExtension, params};

use crate::error::{BackendError, BackendResult};
use crate::i18n::{Text, tr};
use crate::models::RunDataMigrationsData;

use super::BackendService;
use crate::anlz::{GridUpgrade, SeekFill, upgrade_bundle_beat_grid};
use crate::audio::AudioFormat;
use crate::service::anlz_bundles::fill_seek_index;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Run synchronously at the end of `BackendService::new`.
    Startup,
    /// Run by the `run_data_migrations` command, as a progress-bar job.
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done,
    /// Something couldn't be done now (e.g. a file couldn't be read); the
    /// migration is not recorded and runs again on the next launch.
    RetryLater,
}

impl Outcome {
    /// `RetryLater` when something couldn't be done now, else `Done`.
    fn retry_if(retry: bool) -> Self {
        if retry { Self::RetryLater } else { Self::Done }
    }
}

pub(crate) struct Migration {
    pub id: &'static str,
    pub phase: Phase,
    /// Progress-bar text.
    pub label: fn() -> Text,
    pub run: fn(&BackendService, &mut dyn crate::progress::ProgressFn) -> BackendResult<Outcome>,
}

pub(crate) const MIGRATIONS: &[Migration] = &[
    Migration {
        id: "0.2-usb-devices-from-legacy-settings",
        phase: Phase::Startup,
        label: tr::migration_usb_devices,
        run: |svc, _| {
            svc.backfill_usb_devices_from_legacy_settings()
                .map(|()| Outcome::Done)
        },
    },
    Migration {
        id: "0.2-track-match-fingerprints",
        phase: Phase::Startup,
        label: tr::migration_fingerprints,
        run: |svc, _| svc.backfill_track_fingerprints().map(|()| Outcome::Done),
    },
    Migration {
        id: "0.2-merge-usb-placeholder-tracks",
        phase: Phase::Startup,
        label: tr::migration_merge_usb_tracks,
        run: |svc, _| {
            svc.merge_orphaned_usb_placeholder_tracks()
                .map(|_| Outcome::Done)
        },
    },
    Migration {
        id: "0.3.7-cache-beat-grids",
        phase: Phase::Background,
        label: tr::migration_beat_grids,
        run: upgrade_cached_beat_grids,
    },
    Migration {
        id: "0.3.7-cache-mp3-seek-index",
        phase: Phase::Background,
        label: tr::migration_mp3_seek,
        run: |svc, progress| fill_cached_seek_indexes(svc, progress, AudioFormat::Mp3),
    },
    Migration {
        id: "0.7.3-cache-flac-seek-index",
        phase: Phase::Background,
        label: tr::migration_flac_seek,
        run: |svc, progress| fill_cached_seek_indexes(svc, progress, AudioFormat::Flac),
    },
    Migration {
        id: "0.6.7-long-track-waveforms",
        phase: Phase::Startup,
        label: tr::migration_long_track_waveforms,
        run: drop_long_track_waveforms,
    },
    Migration {
        id: "0.6.7-stratum-v1-analysis",
        phase: Phase::Startup,
        label: tr::migration_stratum_v1_analysis,
        run: drop_stratum_v1_analysis,
    },
    Migration {
        id: "0.6.7-forget-removed-usb-drives",
        phase: Phase::Startup,
        label: tr::migration_forget_removed_usb_drives,
        run: forget_removed_usb_drives,
    },
    Migration {
        id: "0.6.7-split-analysis-engine",
        phase: Phase::Startup,
        label: tr::migration_split_analysis_engine,
        run: split_analysis_engine_setting,
    },
    Migration {
        id: "0.8.0-file-modified-at-integer",
        phase: Phase::Startup,
        label: tr::migration_file_modified_at,
        run: |svc, _| {
            let conn = svc.db.connect()?;
            crate::db::store_file_modified_at_as_integer(&conn)?;
            Ok(Outcome::Done)
        },
    },
    Migration {
        id: "0.8.0-key-usb-devices-by-name",
        phase: Phase::Startup,
        label: tr::migration_usb_drive_names,
        run: |svc, _| {
            let conn = svc.db.connect()?;
            crate::db::key_usb_devices_by_drive_name(&conn)?;
            // Only meaningful once `name_slug` exists, which the call above
            // makes sure of.
            conn.execute_batch(
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_usb_devices_unnamed_path
                   ON usb_devices (root_path_key) WHERE name_slug IS NULL;",
            )?;
            Ok(Outcome::Done)
        },
    },
    Migration {
        id: "0.8.0-bpm-ranges",
        phase: Phase::Startup,
        label: tr::migration_bpm_ranges,
        run: fill_bpm_ranges,
    },
    Migration {
        id: "0.8.x-forget-export-owned-files",
        phase: Phase::Startup,
        label: tr::migration_forget_export_owned_files,
        run: |svc, _| {
            // A mirror export reads what a playlist dropped from the stick
            // now; the per-playlist record of the files it wrote is unused.
            svc.db.connect()?.execute(
                "DELETE FROM app_settings WHERE substr(key, 1, length(?1)) = ?1",
                [format!("{}:", super::SETTING_EXPORT_OWNED_FILES_PREFIX)],
            )?;
            Ok(Outcome::Done)
        },
    },
    Migration {
        id: "0.9.2-mp3-timeline",
        phase: Phase::Background,
        label: tr::migration_mp3_timeline,
        run: super::mp3_timeline::move_to_player_timeline,
    },
    Migration {
        id: "0.9.3-m3u-import-source-mtime",
        phase: Phase::Startup,
        label: tr::migration_m3u_import_source_mtime,
        run: baseline_m3u_import_source_mtime,
    },
    Migration {
        id: "0.9.3-same-file-case-copies",
        phase: Phase::Startup,
        label: tr::migration_same_file_copies,
        run: remove_same_file_case_copies,
    },
];

impl BackendService {
    /// Ids of the `Background` migrations still to run (one cheap query).
    pub fn pending_data_migrations(&self) -> BackendResult<Vec<String>> {
        Ok(pending(self, MIGRATIONS, Phase::Background)?
            .into_iter()
            .map(|m| m.id.to_string())
            .collect())
    }

    /// Run the pending `Background` migrations, reporting progress. Analysis
    /// and analysis edits are refused meanwhile (see
    /// [`BackendService::ensure_no_data_migration`]).
    pub fn run_data_migrations<F>(&self, mut on_progress: F) -> BackendResult<RunDataMigrationsData>
    where
        F: crate::progress::ProgressFn,
    {
        run_registry(self, MIGRATIONS, Phase::Background, &mut on_progress)
    }

    /// The `Startup` migrations, from `new()`. A failure is logged and the
    /// migration retried on the next launch; it never stops the app starting.
    pub(crate) fn run_startup_data_migrations(&self) {
        if let Err(err) = run_registry(self, MIGRATIONS, Phase::Startup, &mut |_, _, _| {}) {
            crate::logging::log_text(
                crate::logging::Level::Warn,
                "migrations",
                "migrations.startup-failed",
                &tr::migration_warning_startup_failed(&err),
            );
        }
    }

    /// Commands that write the local analysis cache call this first, so a
    /// running migration can't overwrite their fresh files with ones rebuilt
    /// from stale data.
    pub(crate) fn ensure_no_data_migration(&self) -> BackendResult<()> {
        if self.data_migration_running.load(Ordering::SeqCst) {
            return Err(BackendError::Validation(tr::error_data_upgrade_running()));
        }
        Ok(())
    }
}

fn pending<'a>(
    svc: &BackendService,
    registry: &'a [Migration],
    phase: Phase,
) -> BackendResult<Vec<&'a Migration>> {
    let conn = svc.db.connect()?;
    let mut stmt = conn.prepare("SELECT 1 FROM data_migrations WHERE id = ?1")?;
    let mut out = Vec::new();
    for migration in registry.iter().filter(|m| m.phase == phase) {
        if !stmt.exists(params![migration.id])? {
            out.push(migration);
        }
    }
    Ok(out)
}

/// Clears the guard flag when a background run ends, however it ends.
struct RunningGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn run_registry(
    svc: &BackendService,
    registry: &[Migration],
    phase: Phase,
    on_progress: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<RunDataMigrationsData> {
    let pending = pending(svc, registry, phase)?;
    let mut summary = RunDataMigrationsData::default();
    if pending.is_empty() {
        return Ok(summary);
    }
    let _guard = (phase == Phase::Background).then(|| {
        svc.data_migration_running.store(true, Ordering::SeqCst);
        RunningGuard(&svc.data_migration_running)
    });
    for migration in pending {
        let mut progress = |current: usize, total: usize, _: &str| {
            on_progress(
                current,
                total,
                &crate::progress::count((migration.label)().render(), current, total),
            );
        };
        match (migration.run)(svc, &mut progress) {
            Ok(Outcome::Done) => {
                svc.db.connect()?.execute(
                    "INSERT OR IGNORE INTO data_migrations (id, applied_at) VALUES (?1, ?2)",
                    params![migration.id, super::now()],
                )?;
                crate::logging::debug(
                    "migrations",
                    format!("data migration done: {}", migration.id),
                );
                summary.ran.push(migration.id.to_string());
            }
            Ok(Outcome::RetryLater) => {
                crate::logging::debug(
                    "migrations",
                    format!(
                        "data migration {} incomplete; it runs again next launch",
                        migration.id
                    ),
                );
                summary.retry_later.push(migration.id.to_string());
            }
            Err(err) => {
                crate::logging::debug(
                    "migrations",
                    format!("data migration {} failed", migration.id),
                );
                crate::logging::log_text(
                    crate::logging::Level::Warn,
                    "migrations",
                    "migrations.failed",
                    &tr::migration_warning_failed((migration.label)(), &err),
                );
                summary.retry_later.push(migration.id.to_string());
            }
        }
    }
    Ok(summary)
}

/// `0.3.7-cache-beat-grids`: rewrite the app's cached bundles whose beat
/// grid is in the pre-0.3.7 format (docs/WAVEFORMS.md "Beat-grid layout").
/// Only the app's own `analysis/waveforms` dir is walked; rekordbox-imported
/// bundles live elsewhere.
fn upgrade_cached_beat_grids(
    svc: &BackendService,
    progress: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let dir = crate::db::waveform_cache_dir(&svc.db.data_dir());
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(Outcome::Done);
    };
    let mut dats: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("DAT"))
        })
        .collect();
    dats.sort();

    let total = dats.len();
    let mut rewritten = 0usize;
    let mut retry = false;
    for (i, dat) in dats.iter().enumerate() {
        match upgrade_bundle_beat_grid(dat) {
            Ok(GridUpgrade::Rewritten) => rewritten += 1,
            Ok(GridUpgrade::AlreadyCurrent) => {}
            Ok(GridUpgrade::NotRebuildable) => crate::logging::debug(
                "migrations",
                format!(
                    "cached beat grid left as it is (not a constant-tempo grid): {}",
                    dat.display()
                ),
            ),
            Err(err) => {
                retry = true;
                crate::logging::debug(
                    "migrations",
                    format!("cached beat grid not upgraded ({err}): {}", dat.display()),
                );
            }
        }
        progress(i + 1, total, "");
    }
    crate::logging::debug(
        "migrations",
        format!(
            "rewrote {} in the 0.3.7 format",
            counted(rewritten, "cached beat grid", "cached beat grids")
        ),
    );
    Ok(Outcome::retry_if(retry))
}

/// A library track whose analysis bundle is in the app's cache
/// ([`super::local_cache_bundle_dat`]), with what the migrations pick by.
struct CachedBundle {
    track_id: String,
    audio: PathBuf,
    /// The bundle's `.DAT`.
    dat: PathBuf,
    duration_ms: i64,
    sample_rate_hz: Option<i64>,
    bpm_analyzer: Option<String>,
}

/// The library's tracks with a bundle in the app's cache. Bundles from
/// rekordbox or a USB are not the app's: no migration touches them.
fn cached_bundles(
    svc: &BackendService,
    conn: &rusqlite::Connection,
) -> BackendResult<Vec<CachedBundle>> {
    let waveform_dir = crate::db::waveform_cache_dir(&svc.db.data_dir());
    let mut stmt = conn.prepare(
        "SELECT id, file_path, waveform_peaks_path, IFNULL(duration_ms, 0), sample_rate_hz,
                bpm_analyzer
         FROM tracks WHERE waveform_peaks_path IS NOT NULL AND waveform_peaks_path != ''",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    })?;
    Ok(rows
        .filter_map(Result::ok)
        .filter_map(
            |(track_id, audio, dat, duration_ms, sample_rate_hz, bpm_analyzer)| {
                Some(CachedBundle {
                    track_id,
                    audio: PathBuf::from(audio.trim()),
                    dat: super::local_cache_bundle_dat(&waveform_dir, Path::new(dat.trim()))?,
                    duration_ms,
                    sample_rate_hz,
                    bpm_analyzer,
                })
            },
        )
        .collect())
}

/// Marks the track for analysis by clearing its `waveform_peaks_path`, and
/// deletes its cached bundle once no track uses it.
fn drop_cached_bundle(conn: &rusqlite::Connection, bundle: &CachedBundle) -> BackendResult<()> {
    conn.execute(
        "UPDATE tracks SET waveform_peaks_path = NULL, waveform_generation = NULL WHERE id = ?1",
        params![bundle.track_id],
    )?;
    super::remove_cache_bundle_if_unused(conn, &bundle.dat)
}

/// Gives cached bundles of `format` tracks the seek index rekordbox writes
/// (docs/WAVEFORMS.md "Seek-index chunks"), which needs each source file.
/// - `0.3.7-cache-mp3-seek-index`: MP3's `PVBR`, which analysis writes from
///   0.3.7 on. When a file is missing, the cached bundle is deleted and the
///   track marked for analysis (as a stale cache is in `scan_library`), so it
///   is rebuilt, seek data included, once the file is back.
/// - `0.7.3-cache-flac-seek-index`: FLAC's `PVB2`, which analysis writes from
///   0.7.3 on (before, only the USB repair added it on the stick, and every
///   export dropped it again). A track whose file isn't there is left as it
///   is: its bundle works without `PVB2`, and the repair still adds it on the
///   stick.
fn fill_cached_seek_indexes(
    svc: &BackendService,
    progress: &mut dyn crate::progress::ProgressFn,
    format: AudioFormat,
) -> BackendResult<Outcome> {
    let conn = svc.db.connect()?;
    let bundles: Vec<CachedBundle> = cached_bundles(svc, &conn)?
        .into_iter()
        .filter(|b| AudioFormat::of_path(&b.audio) == Some(format))
        .collect();
    let total = bundles.len();
    let (mut filled, mut missing) = (0usize, 0usize);
    let mut retry = false;
    for (i, bundle) in bundles.iter().enumerate() {
        if !bundle.audio.is_file() {
            if format == AudioFormat::Mp3 {
                drop_cached_bundle(&conn, bundle)?;
                missing += 1;
            }
        } else if bundle.dat.is_file() {
            match fill_seek_index(&bundle.dat, &bundle.audio) {
                Ok(SeekFill::Filled) => filled += 1,
                Ok(_) => {}
                Err(_) => retry = true,
            }
        }
        progress(i + 1, total, "");
    }
    crate::logging::debug(
        "migrations",
        format!(
            "added the {} seek index to {}; marked {} for analysis (file not found)",
            format.canonical_extension().to_ascii_uppercase(),
            counted(filled, "cached bundle", "cached bundles"),
            counted(missing, "track", "tracks")
        ),
    );
    Ok(Outcome::retry_if(retry))
}

/// The mono samples analysis decoded up to 0.6.6, waveform included. Fixed
/// here: it says which waveforms that version cut, whatever the analysis cap
/// (`BPM_KEY_MAX_SAMPLES`) becomes.
const DECODE_CAP_UP_TO_0_6_6: i64 = 24_000_000;

/// Whether analysis up to 0.6.6 decoded only part of audio this long:
/// `duration_ms` at `sample_rate_hz` (48 kHz when unknown, the lower length)
/// reaches the decode cap, about 9 minutes at 44.1 kHz.
pub(crate) fn reached_decode_cap(duration_ms: i64, sample_rate_hz: Option<i64>) -> bool {
    let rate = sample_rate_hz.filter(|rate| *rate > 0).unwrap_or(48_000);
    duration_ms > 0 && duration_ms.saturating_mul(rate) / 1000 >= DECODE_CAP_UP_TO_0_6_6
}

/// `0.6.7-long-track-waveforms`: analysis up to 0.6.6 drew a track longer
/// than its decode cap as the first part of its audio stretched over its
/// whole length (docs/WAVEFORMS.md "Decode Bounds"). Such a track's cached
/// bundle is deleted and the track marked for analysis, which draws it again
/// whole; its BPM, key, cues and edits stay. A transcode that long loses its
/// waveform bundle, which export draws again when it needs it. Bundles from
/// rekordbox or a USB are not the app's and stay.
fn drop_long_track_waveforms(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let data_dir = svc.db.data_dir();
    let conn = svc.db.connect()?;
    let mut tracks = 0usize;
    for bundle in cached_bundles(svc, &conn)? {
        if reached_decode_cap(bundle.duration_ms, bundle.sample_rate_hz) {
            drop_cached_bundle(&conn, &bundle)?;
            tracks += 1;
        }
    }

    let transcodes: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT file_path, duration_ms, sample_rate_hz FROM track_transcodes
             WHERE duration_ms > 0",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })?;
        rows.filter_map(Result::ok)
            .filter(|(_, duration_ms, rate)| reached_decode_cap(*duration_ms, *rate))
            .map(|(path, _, _)| path)
            .collect()
    };
    for path in &transcodes {
        let dir = super::transcode::transcode_bundle_dir(&data_dir, Path::new(path));
        super::transcode::transcode_waveform_bundle(&dir).remove();
    }

    crate::logging::debug(
        "migrations",
        format!(
            "marked {} longer than the decode cap for analysis; dropped the waveforms of {}",
            counted(tracks, "track", "tracks"),
            counted(transcodes.len(), "transcode", "transcodes")
        ),
    );
    Ok(Outcome::Done)
}

/// `0.6.7-stratum-v1-analysis`: a track whose BPM is still stratum's raw
/// estimate (`bpm_analyzer = "stratum"`, analysis before `refine_bpm`, up to
/// 0.3.3) loses its cached bundle and is marked for analysis, like a long
/// track in `drop_long_track_waveforms`. The new analysis replaces that BPM,
/// its beat grid and first beat (a `"stratum"` BPM is not one analysis keeps),
/// so the library's bundles are all from the current analysis. Cues and edits
/// stay. Bundles from rekordbox or a USB are not the app's and stay.
fn drop_stratum_v1_analysis(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let conn = svc.db.connect()?;
    let mut tracks = 0usize;
    for bundle in cached_bundles(svc, &conn)? {
        if bundle.bpm_analyzer.as_deref() == Some("stratum") {
            drop_cached_bundle(&conn, &bundle)?;
            tracks += 1;
        }
    }
    crate::logging::debug(
        "migrations",
        format!(
            "marked {} with stratum's raw BPM for analysis",
            counted(tracks, "track", "tracks")
        ),
    );
    Ok(Outcome::Done)
}

/// `0.6.7-split-analysis-engine`: up to 0.6.6 one setting chose the engine
/// for both BPM and key. Its choice becomes both new settings, unless one is
/// already set, and the old setting goes. Analysis up to 0.6.6 also didn't
/// record where a key it found came from, now shown in the key pill's
/// tooltip: a key with an empty source, on a track whose BPM this app's
/// analysis found, came from the same run and engine, so it takes the BPM's
/// analyzer. A key from anywhere else (a file tag, an import) has a BPM
/// source of its own, or none, and stays as it is.
fn split_analysis_engine_setting(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    use super::{SETTING_UI_ANALYSIS_ENGINE, SETTING_UI_BPM_ENGINE, SETTING_UI_KEY_ENGINE};
    let mut conn = svc.db.connect()?;
    let tx = conn.transaction()?;
    for key in [SETTING_UI_BPM_ENGINE, SETTING_UI_KEY_ENGINE] {
        tx.execute(
            "INSERT OR IGNORE INTO app_settings (key, value, updated_at)
             SELECT ?1, value, datetime('now') FROM app_settings WHERE key = ?2",
            params![key, SETTING_UI_ANALYSIS_ENGINE],
        )?;
    }
    crate::service::delete_app_setting(&tx, SETTING_UI_ANALYSIS_ENGINE)?;
    tx.execute(
        "UPDATE tracks SET tonality_source = bpm_analyzer
         WHERE TRIM(COALESCE(tonality_source, '')) = ''
           AND TRIM(COALESCE(tonality, '')) <> ''
           AND (bpm_analyzer LIKE 'stratum%' OR bpm_analyzer = 'essentia')",
        [],
    )?;
    tx.commit()?;
    Ok(Outcome::Done)
}

/// `0.8.0-bpm-ranges`: before the columns existed, a grid that changes tempo
/// within the track kept only its average BPM. A track that came from
/// rekordbox and still has its bundle gets the grid's lowest and highest
/// tempo back from the bundle's `PQTZ`; a grid that can't be read (the bundle
/// is gone) is left out, and a track analyzed here since keeps `NULL`.
fn fill_bpm_ranges(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let conn = svc.db.connect()?;
    let mut stmt = conn.prepare(
        "SELECT id, waveform_peaks_path FROM tracks
         WHERE rekordbox_db_source = 1 AND waveform_peaks_path IS NOT NULL",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    drop(stmt);
    let mut filled = 0usize;
    for (id, path) in rows {
        let Some((min, max)) = bpm_range_at(Path::new(&path)) else {
            continue;
        };
        conn.execute(
            "UPDATE tracks SET bpm_min = ?1, bpm_max = ?2 WHERE id = ?3",
            params![min, max, id],
        )?;
        filled += 1;
    }
    crate::logging::debug(
        "migrations",
        format!(
            "filled a tempo range for {}",
            counted(filled, "track", "tracks")
        ),
    );
    Ok(Outcome::Done)
}

/// The tempo range of the grid at `path`: its `.DAT` (the grid lives there),
/// else the path itself when that already is one.
fn bpm_range_at(path: &Path) -> Option<(f64, f64)> {
    [path.with_extension("DAT"), path.to_path_buf()]
        .iter()
        .find_map(|p| crate::anlz::bpm_range_from_anlz(&std::fs::read(p).ok()?))
}

/// `0.6.7-forget-removed-usb-drives`: up to 0.6.6, removing a drive from the
/// list only hid it, keeping its USB links and the track rows made for the
/// stick's tracks, which piled up behind every library listing. Those links
/// and export records go now, as removing a drive does
/// (`usb::identity::forget_usb_device`), but not the drive's cache: the
/// removal didn't say it would go. Then the tracks from sticks that nothing
/// keeps go (`delete_unreferenced_tracks`), also ones older bugs left.
fn forget_removed_usb_drives(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let mut conn = svc.db.connect()?;
    let tx = conn.transaction()?;
    let links = tx.execute(
        "DELETE FROM track_usb_links
         WHERE usb_device_id IN (SELECT id FROM usb_devices WHERE deleted_at IS NOT NULL)",
        [],
    )?;
    tx.execute(
        "DELETE FROM usb_device_exports
         WHERE usb_device_id IN (SELECT id FROM usb_devices WHERE deleted_at IS NOT NULL)",
        [],
    )?;
    let track_ids: Vec<String> = tx
        .prepare("SELECT id FROM tracks")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let tracks = super::delete_unreferenced_tracks(&tx, &track_ids)?;
    tx.commit()?;
    crate::logging::debug(
        "migrations",
        format!(
            "forgot {} of removed USB devices and {} nothing kept",
            counted(links, "link", "links"),
            counted(tracks, "track", "tracks")
        ),
    );
    Ok(Outcome::Done)
}

/// `0.9.3-m3u-import-source-mtime`: the M3U import records the source file's
/// modified time from 0.9.3 on, so a read can tell whether the file changed
/// since the import (issue 25). Playlists an earlier version imported have no
/// recorded time; here their file's current time is baselined, giving the
/// "Update playlist" button something to compare against. A playlist whose
/// file is gone keeps no time — the lazy baseline heals it when the file is
/// back — and a file that can't be stat'd at all leaves the migration to run
/// again. Only rows with no time are touched, so re-running is safe.
fn baseline_m3u_import_source_mtime(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let conn = svc.db.connect()?;
    let rows: Vec<(String, String)> = conn
        .prepare(
            "SELECT id, import_source FROM playlists
             WHERE import_source LIKE 'm3u:playlist:%' AND import_source_mtime IS NULL",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut baselined = 0usize;
    let mut missing = 0usize;
    let mut retry = false;
    for (id, import_source) in rows {
        let Some((_, path)) =
            super::export_library_counts::parse_import_source(&import_source, "m3u")
        else {
            continue;
        };
        match std::fs::metadata(Path::new(path)) {
            Ok(metadata) => match metadata.modified() {
                Ok(time) => {
                    if let Some(mtime) = crate::scanner::file_time_secs(Ok(time)) {
                        conn.execute(
                            "UPDATE playlists SET import_source_mtime = ?1 WHERE id = ?2",
                            params![mtime, id],
                        )?;
                        baselined += 1;
                    }
                }
                Err(_) => retry = true,
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => missing += 1,
            Err(_) => retry = true,
        }
    }
    crate::logging::debug(
        "migrations",
        format!(
            "baselined the modified time of {} imported playlists; {} of their files are gone",
            counted(baselined, "playlist", "playlists"),
            counted(missing, "playlist", "playlists")
        ),
    );
    Ok(Outcome::retry_if(retry))
}

/// `0.9.3-same-file-case-copies`: an older scan or import could record a
/// copy row for the same file under another spelling (Windows, macOS, a
/// symlink) and log it as a copy. Delete those rows and respell the track to
/// the on-disk spelling; a missing file is left for the next scan to heal.
fn remove_same_file_case_copies(
    svc: &BackendService,
    _: &mut dyn crate::progress::ProgressFn,
) -> BackendResult<Outcome> {
    let conn = svc.db.connect()?;
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT file_path, track_id FROM track_file_copies")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut removed = 0usize;
    let mut retry = false;
    for (copy_path, track_id) in rows {
        let track_path: Option<String> = conn
            .query_row(
                "SELECT file_path FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(track_path) = track_path else {
            continue;
        };
        match (
            std::fs::canonicalize(&copy_path),
            std::fs::canonicalize(&track_path),
        ) {
            (Ok(copy), Ok(track)) if copy == track => {
                conn.execute(
                    "DELETE FROM track_file_copies WHERE file_path = ?1",
                    params![copy_path],
                )?;
                removed += 1;
                let spelling = super::track_copies::on_disk_spelling(&track_path);
                if spelling != track_path {
                    super::track_copies::update_track_path(&conn, &track_id, &spelling)?;
                }
            }
            (Err(err), _) | (_, Err(err)) if err.kind() != std::io::ErrorKind::NotFound => {
                retry = true;
            }
            _ => {}
        }
    }
    crate::logging::debug(
        "migrations",
        format!("removed same-file copy {}", counted(removed, "row", "rows")),
    );
    Ok(Outcome::retry_if(retry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anlz::AnlzBundlePaths;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    static CALLS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    static FAILS_LEFT: AtomicUsize = AtomicUsize::new(0);
    static SAW_GUARD: AtomicUsize = AtomicUsize::new(0);

    fn service() -> (tempfile::TempDir, BackendService) {
        let dir = tempfile::tempdir().unwrap();
        let svc = BackendService::new(dir.path()).unwrap();
        (dir, svc)
    }

    fn record(id: &'static str) {
        CALLS.lock().unwrap().push(id);
    }

    const REGISTRY: &[Migration] = &[
        Migration {
            id: "a",
            phase: Phase::Background,
            label: tr::migration_beat_grids,
            run: |svc, progress| {
                record("a");
                if svc.data_migration_running.load(Ordering::SeqCst) {
                    SAW_GUARD.fetch_add(1, Ordering::SeqCst);
                }
                progress(1, 2, "");
                progress(2, 2, "");
                Ok(Outcome::Done)
            },
        },
        Migration {
            id: "b",
            phase: Phase::Background,
            label: tr::migration_mp3_seek,
            run: |_, _| {
                record("b");
                if FAILS_LEFT.load(Ordering::SeqCst) > 0 {
                    FAILS_LEFT.fetch_sub(1, Ordering::SeqCst);
                    return Err(BackendError::Internal("boom".to_string()));
                }
                Ok(Outcome::RetryLater)
            },
        },
        Migration {
            id: "s",
            phase: Phase::Startup,
            label: tr::migration_usb_devices,
            run: |_, _| {
                record("s");
                Ok(Outcome::Done)
            },
        },
    ];

    // One test, so the shared statics aren't raced by parallel tests.
    #[test]
    fn registry_runs_each_migration_once_and_retries_unfinished_ones() {
        let (_dir, svc) = service();
        CALLS.lock().unwrap().clear();
        FAILS_LEFT.store(1, Ordering::SeqCst);

        let mut messages = Vec::new();
        let first = run_registry(&svc, REGISTRY, Phase::Background, &mut |c, t, m| {
            messages.push((c, t, m.to_string()))
        })
        .unwrap();
        // "b" failed with an error: not recorded, not an error for the caller.
        assert_eq!(first.ran, ["a"]);
        assert_eq!(first.retry_later, ["b"]);
        assert_eq!(
            messages,
            [
                (
                    1,
                    2,
                    crate::progress::with_detail("Upgrading cached beat grids", "1/2")
                ),
                (
                    2,
                    2,
                    crate::progress::with_detail("Upgrading cached beat grids", "2/2")
                )
            ]
        );
        assert_eq!(
            SAW_GUARD.load(Ordering::SeqCst),
            1,
            "guard set while running"
        );
        assert!(
            !svc.data_migration_running.load(Ordering::SeqCst),
            "guard cleared"
        );

        // "a" is recorded and skipped; "b" (RetryLater now) runs again.
        let second = run_registry(&svc, REGISTRY, Phase::Background, &mut |_, _, _| {}).unwrap();
        assert!(second.ran.is_empty());
        assert_eq!(second.retry_later, ["b"]);
        assert_eq!(*CALLS.lock().unwrap(), ["a", "b", "b"]);

        // Phases are separate; startup ones are recorded too.
        let startup = run_registry(&svc, REGISTRY, Phase::Startup, &mut |_, _, _| {}).unwrap();
        assert_eq!(startup.ran, ["s"]);
        assert!(pending(&svc, REGISTRY, Phase::Startup).unwrap().is_empty());
        assert_eq!(
            pending(&svc, REGISTRY, Phase::Background)
                .unwrap()
                .iter()
                .map(|m| m.id)
                .collect::<Vec<_>>(),
            ["b"]
        );
    }

    #[test]
    fn guard_refuses_cache_writes_while_a_migration_runs() {
        let (_dir, svc) = service();
        assert!(svc.ensure_no_data_migration().is_ok());
        svc.data_migration_running.store(true, Ordering::SeqCst);
        assert!(matches!(
            svc.ensure_no_data_migration(),
            Err(BackendError::Validation(_))
        ));
        // The commands that write the analysis cache.
        let analysis = svc.analyze_new_tracks(crate::models::AnalyzeNewTracksRequest::default());
        assert!(
            matches!(&analysis, Err(BackendError::Validation(m)) if m.render_english().contains("data upgrade")),
            "{analysis:?}"
        );
        let edits: crate::models::SaveTrackAnalysisEditsRequest =
            serde_json::from_value(serde_json::json!({ "trackId": "t1" })).unwrap();
        let saved = svc.save_track_analysis_edits(edits);
        assert!(
            matches!(&saved, Err(BackendError::Validation(m)) if m.render_english().contains("data upgrade")),
            "{saved:?}"
        );
    }

    #[test]
    fn real_registry_ids_are_unique() {
        let mut ids: Vec<_> = MIGRATIONS.iter().map(|m| m.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), MIGRATIONS.len());
    }

    // Up to 0.6.6, analysis drew a track longer than its decode cap as its
    // first part stretched: those cached bundles go and the tracks need
    // analysis again; shorter tracks, other apps' bundles and tracks with no
    // known length stay. Long transcodes lose their waveform bundle.
    #[test]
    fn long_track_waveforms_are_dropped_and_their_tracks_need_analysis() {
        let (dir, svc) = service();
        let cache = crate::db::waveform_cache_dir(dir.path());
        std::fs::create_dir_all(&cache).unwrap();
        let foreign = dir.path().join("rekordbox");
        std::fs::create_dir_all(&foreign).unwrap();
        let bundle = |dir: &std::path::Path, stem: &str| {
            let dat = dir.join(format!("{stem}.DAT"));
            for file in AnlzBundlePaths::from_dat(dat.clone()).files() {
                std::fs::write(file, b"x").unwrap();
            }
            dat
        };
        // (id, bundle, duration_ms, sample rate, dropped)
        let cases = [
            (
                "long44",
                bundle(&cache, "LONG44"),
                Some(545_000),
                Some(44_100),
                true,
            ),
            (
                "short44",
                bundle(&cache, "SHORT44"),
                Some(540_000),
                Some(44_100),
                false,
            ),
            (
                "long48",
                bundle(&cache, "LONG48"),
                Some(510_000),
                Some(48_000),
                true,
            ),
            (
                "unknown_rate",
                bundle(&cache, "NORATE"),
                Some(505_000),
                None,
                true,
            ),
            (
                "foreign",
                bundle(&foreign, "FOREIGN"),
                Some(900_000),
                Some(44_100),
                false,
            ),
            (
                "no_length",
                bundle(&cache, "NOLEN"),
                None,
                Some(44_100),
                false,
            ),
        ];
        let conn = svc.db.connect().unwrap();
        for (id, dat, duration_ms, rate, _) in &cases {
            conn.execute(
                "INSERT INTO tracks (id, title, artist, file_path, bpm, duration_ms,
                   sample_rate_hz, waveform_peaks_path, created_at, updated_at)
                 VALUES (?1, ?1, 'A', ?2, 120.0, ?3, ?4, ?5, '1', '1')",
                params![
                    id,
                    format!("/music/{id}.flac"),
                    duration_ms,
                    rate,
                    dat.to_string_lossy()
                ],
            )
            .unwrap();
        }
        let transcode_bundle = |path: &str, duration_ms: i64| {
            conn.execute(
                "INSERT INTO track_transcodes (track_id, format, file_path, file_size_bytes,
                   sample_rate_hz, duration_ms, created_at)
                 VALUES ('long44', ?1, ?1, 1, 44100, ?2, '1')",
                params![path, duration_ms],
            )
            .unwrap();
            let dir = super::super::transcode::transcode_bundle_dir(
                dir.path(),
                std::path::Path::new(path),
            );
            std::fs::create_dir_all(&dir).unwrap();
            super::super::transcode::transcode_waveform_bundle(&dir)
        };
        let long_transcode = transcode_bundle("/t/long.aiff", 600_000);
        let short_transcode = transcode_bundle("/t/short.aiff", 300_000);
        for b in [&long_transcode, &short_transcode] {
            std::fs::write(&b.dat_path, b"x").unwrap();
            std::fs::write(&b.ext_path, b"x").unwrap();
        }

        assert_eq!(
            drop_long_track_waveforms(&svc, &mut |_, _, _| {}).unwrap(),
            Outcome::Done
        );

        for (id, dat, _, _, dropped) in &cases {
            let path: Option<String> = conn
                .query_row(
                    "SELECT waveform_peaks_path FROM tracks WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(path.is_none(), *dropped, "{id}");
            for file in AnlzBundlePaths::from_dat(dat.clone()).files() {
                assert_eq!(!file.exists(), *dropped, "{id} {}", file.display());
            }
        }
        assert!(!long_transcode.dat_path.exists() && !long_transcode.ext_path.exists());
        assert!(short_transcode.dat_path.exists() && short_transcode.ext_path.exists());
    }

    // A track with stratum's raw BPM loses its cached bundle and needs
    // analysis again; later analyzers, imports, user edits and bundles that
    // aren't the app's stay.
    #[test]
    fn stratum_v1_analysis_is_dropped_and_its_tracks_need_analysis() {
        let (dir, svc) = service();
        let cache = crate::db::waveform_cache_dir(dir.path());
        std::fs::create_dir_all(&cache).unwrap();
        let foreign = dir.path().join("usb");
        std::fs::create_dir_all(&foreign).unwrap();
        let bundle = |dir: &std::path::Path, stem: &str| {
            let dat = dir.join(format!("{stem}.DAT"));
            for file in AnlzBundlePaths::from_dat(dat.clone()).files() {
                std::fs::write(file, b"x").unwrap();
            }
            dat
        };
        // (id, bundle, bpm_analyzer, dropped)
        let cases = [
            ("v1", bundle(&cache, "V1"), Some("stratum"), true),
            ("v2", bundle(&cache, "V2"), Some("stratum-v2"), false),
            ("essentia", bundle(&cache, "ESS"), Some("essentia"), false),
            ("user", bundle(&cache, "USER"), Some("user"), false),
            ("rekordbox", bundle(&cache, "RB"), Some("rekordbox"), false),
            ("unmarked", bundle(&cache, "NONE"), None, false),
            (
                "foreign",
                bundle(&foreign, "FOREIGN"),
                Some("stratum"),
                false,
            ),
        ];
        let conn = svc.db.connect().unwrap();
        for (id, dat, analyzer, _) in &cases {
            conn.execute(
                "INSERT INTO tracks (id, title, artist, file_path, bpm, bpm_analyzer,
                   duration_ms, waveform_peaks_path, created_at, updated_at)
                 VALUES (?1, ?1, 'A', ?2, 120.0, ?3, 300000, ?4, '1', '1')",
                params![
                    id,
                    format!("/music/{id}.flac"),
                    analyzer,
                    dat.to_string_lossy()
                ],
            )
            .unwrap();
        }

        assert_eq!(
            drop_stratum_v1_analysis(&svc, &mut |_, _, _| {}).unwrap(),
            Outcome::Done
        );

        for (id, dat, _, dropped) in &cases {
            let (path, bpm): (Option<String>, f64) = conn
                .query_row(
                    "SELECT waveform_peaks_path, bpm FROM tracks WHERE id = ?1",
                    params![id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(path.is_none(), *dropped, "{id}");
            assert_eq!(bpm, 120.0, "{id}: the BPM stays until the analysis");
            for file in AnlzBundlePaths::from_dat(dat.clone()).files() {
                assert_eq!(!file.exists(), *dropped, "{id} {}", file.display());
            }
        }
    }

    #[test]
    fn splits_the_analysis_engine_setting_into_bpm_and_key() {
        use crate::service::{
            SETTING_UI_ANALYSIS_ENGINE, SETTING_UI_BPM_ENGINE, SETTING_UI_KEY_ENGINE,
        };
        let (_dir, svc) = service();
        let conn = svc.db.connect().unwrap();
        let setting = |key: &str| crate::service::app_setting(&conn, key).unwrap();
        let set =
            |key: &str, value: &str| crate::service::save_app_setting(&conn, key, value).unwrap();
        // Already split for the key: that choice stays.
        set(SETTING_UI_ANALYSIS_ENGINE, "essentia");
        set(SETTING_UI_KEY_ENGINE, "stratum");

        assert_eq!(
            split_analysis_engine_setting(&svc, &mut |_, _, _| {}).unwrap(),
            Outcome::Done
        );
        assert_eq!(setting(SETTING_UI_BPM_ENGINE).as_deref(), Some("essentia"));
        assert_eq!(setting(SETTING_UI_KEY_ENGINE).as_deref(), Some("stratum"));
        assert_eq!(setting(SETTING_UI_ANALYSIS_ENGINE), None);

        // Re-run, and a fresh install with no setting at all: nothing changes.
        split_analysis_engine_setting(&svc, &mut |_, _, _| {}).unwrap();
        assert_eq!(setting(SETTING_UI_BPM_ENGINE).as_deref(), Some("essentia"));
        assert_eq!(setting(SETTING_UI_KEY_ENGINE).as_deref(), Some("stratum"));
    }

    #[test]
    fn split_analysis_engine_gives_analyzed_keys_their_bpm_analyzer() {
        let (_dir, svc) = service();
        let conn = svc.db.connect().unwrap();
        // (id, key, key source, BPM analyzer)
        let rows = [
            ("analyzed", Some("Am"), None, Some("stratum-v2")),
            ("blank-source", Some("C"), Some(" "), Some("essentia")),
            ("own-source", Some("F"), Some("mixxx"), Some("stratum-v2")),
            ("no-key", None, None, Some("stratum-v2")),
            ("edited-bpm", Some("G"), None, Some("user")),
            ("imported-bpm", Some("D"), None, Some("rekordbox")),
            ("not-analyzed", Some("E"), None, None),
        ];
        for (id, key, key_source, analyzer) in rows {
            conn.execute(
                "INSERT INTO tracks (id, title, artist, file_path, tonality, tonality_source,
                                     bpm_analyzer, created_at, updated_at)
                 VALUES (?1, 'T', 'A', ?1, ?2, ?3, ?4, 'now', 'now')",
                params![id, key, key_source, analyzer],
            )
            .unwrap();
        }

        split_analysis_engine_setting(&svc, &mut |_, _, _| {}).unwrap();

        let source = |id: &str| -> Option<String> {
            conn.query_row(
                "SELECT tonality_source FROM tracks WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(source("analyzed").as_deref(), Some("stratum-v2"));
        assert_eq!(source("blank-source").as_deref(), Some("essentia"));
        assert_eq!(source("own-source").as_deref(), Some("mixxx"));
        assert_eq!(source("no-key"), None);
        assert_eq!(source("edited-bpm"), None);
        assert_eq!(source("imported-bpm"), None);
        assert_eq!(source("not-analyzed"), None);
    }

    #[test]
    fn forgets_removed_usb_drives_and_the_stick_tracks_nothing_keeps() {
        let (_dir, svc) = service();
        let conn = svc.db.connect().unwrap();
        conn.execute_batch(
            r#"
            INSERT INTO usb_devices (id, root_path, root_path_key, first_seen_at, last_seen_at,
                                     deleted_at, created_at, updated_at)
              VALUES ('gone', '/media/gone', '/media/gone', 'now', 'now', 'then', 'now', 'now'),
                     ('kept', '/media/kept', '/media/kept', 'now', 'now', NULL, 'now', 'now');
            INSERT INTO tracks (id, title, artist, file_path, created_at, updated_at)
              VALUES ('t-gone', 'T', 'A', '/media/gone/a.mp3', 'now', 'now'),
                     ('t-gone-playlist', 'T', 'A', '/media/gone/b.mp3', 'now', 'now'),
                     ('t-unlinked', 'T', 'A', '/media/kept/c.mp3', 'now', 'now'),
                     ('t-kept', 'T', 'A', '/media/kept/d.mp3', 'now', 'now'),
                     ('t-library', 'T', 'A', '/music/e.mp3', 'now', 'now');
            INSERT INTO playlists (id, name, source, created_at, updated_at)
              VALUES ('p1', 'Set', 'app', 'now', 'now');
            INSERT INTO playlist_tracks (id, playlist_id, track_id, position, added_at)
              VALUES ('pt1', 'p1', 't-gone-playlist', 0, 'now');
            INSERT INTO track_usb_links (id, track_id, usb_device_id, usb_file_path,
                                         first_seen_at, last_seen_at)
              VALUES ('l1', 't-gone', 'gone', '/a.mp3', 'now', 'now'),
                     ('l2', 't-gone-playlist', 'gone', '/b.mp3', 'now', 'now'),
                     ('l3', 't-kept', 'kept', '/d.mp3', 'now', 'now');
            INSERT INTO usb_device_exports (id, usb_device_id, playlist_name, exported_at,
                                            track_count, track_fingerprints, created_at)
              VALUES ('e1', 'gone', 'Set', 'now', 1, '[]', 'now');
            "#,
        )
        .unwrap();

        assert_eq!(
            forget_removed_usb_drives(&svc, &mut |_, _, _| {}).unwrap(),
            Outcome::Done
        );

        let ids = |sql: &str| -> Vec<String> {
            conn.prepare(sql)
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        // A library track stays even with no source folder set: only tracks
        // from a stick are looked at.
        assert_eq!(
            ids("SELECT id FROM tracks ORDER BY id"),
            vec!["t-gone-playlist", "t-kept", "t-library"]
        );
        assert_eq!(ids("SELECT id FROM track_usb_links"), vec!["l3"]);
        assert!(ids("SELECT id FROM usb_device_exports").is_empty());
        assert_eq!(
            ids("SELECT id FROM usb_devices ORDER BY id"),
            vec!["gone", "kept"],
            "a removed drive's path stays known"
        );
    }
    /// A `.DAT` whose grid's tempo changes halfway, at `dir/track.ANLZ.DAT`.
    fn write_variable_grid_dat(dir: &std::path::Path) -> std::path::PathBuf {
        use crate::anlz::{WaveformData, anlz_chunks, build_anlz_dat_file};
        let waveform = WaveformData::from_peaks(vec![128; 400]);
        let mut dat = build_anlz_dat_file(&waveform, "", Some(128.0), 200_000, Some(125), &[]);
        let range = anlz_chunks(&dat)
            .find(|chunk| &chunk.tag == b"PQTZ")
            .expect("PQTZ")
            .range;
        let header_len =
            u32::from_be_bytes(dat[range.start + 4..range.start + 8].try_into().unwrap()) as usize;
        let body = range.start + header_len;
        for beat in (range.end - body) / 8 / 2..(range.end - body) / 8 {
            dat[body + beat * 8 + 2..body + beat * 8 + 4].copy_from_slice(&13_000u16.to_be_bytes());
        }
        let path = dir.join("track.ANLZ.DAT");
        std::fs::write(&path, &dat).unwrap();
        path
    }

    fn stored_range(conn: &rusqlite::Connection, id: &str) -> (Option<f64>, Option<f64>) {
        conn.query_row(
            "SELECT bpm_min, bpm_max FROM tracks WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    fn playlist_mtime(conn: &rusqlite::Connection, id: &str) -> Option<i64> {
        conn.query_row(
            "SELECT import_source_mtime FROM playlists WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn the_bpm_range_migration_fills_rekordbox_tracks_once() {
        let (dir, svc) = service();
        let dat = write_variable_grid_dat(dir.path());
        // An `.EXT` path, as the import stores: the grid is read from its
        // `.DAT` sibling.
        let ext = dat.with_extension("EXT");
        let conn = svc.db.connect().unwrap();
        // As before the columns existed: the marker is gone.
        conn.execute(
            "DELETE FROM data_migrations WHERE id = '0.8.0-bpm-ranges'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, waveform_peaks_path,
                                 rekordbox_db_source, created_at, updated_at)
             VALUES ('rb', 'Song', 'Artist', '/music/a.mp3', ?1, 1, 'now', 'now')",
            [ext.to_string_lossy()],
        )
        .unwrap();
        // A track the migration has nothing to do with.
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, waveform_peaks_path,
                                 rekordbox_db_source, created_at, updated_at)
             VALUES ('local', 'Song', 'Artist', '/music/b.mp3', NULL, 0, 'now', 'now')",
            [],
        )
        .unwrap();
        drop(conn);

        let ran = run_registry(&svc, MIGRATIONS, Phase::Startup, &mut |_, _, _| {}).unwrap();
        assert!(ran.ran.iter().any(|id| id == "0.8.0-bpm-ranges"));
        let conn = svc.db.connect().unwrap();
        assert_eq!(stored_range(&conn, "rb"), (Some(128.0), Some(130.0)));
        assert_eq!(stored_range(&conn, "local"), (None, None));

        // Once: with the marker recorded, a second run doesn't read the files
        // again.
        conn.execute("UPDATE tracks SET bpm_min = NULL, bpm_max = NULL", [])
            .unwrap();
        drop(conn);
        std::fs::remove_file(&dat).unwrap();
        let ran = run_registry(&svc, MIGRATIONS, Phase::Startup, &mut |_, _, _| {}).unwrap();
        assert!(!ran.ran.iter().any(|id| id == "0.8.0-bpm-ranges"));
        let conn = svc.db.connect().unwrap();
        assert_eq!(stored_range(&conn, "rb"), (None, None));
    }

    #[test]
    fn the_m3u_import_source_mtime_migration_baselines_once() {
        let (dir, svc) = service();
        // An M3U playlist whose source file is present, one whose file is
        // gone, and a local playlist the migration ignores. All carry a source
        // but no recorded modified time, as installs from before the column
        // existed do.
        let present = dir.path().join("set.m3u");
        std::fs::write(&present, "#EXTM3U\n").unwrap();
        let gone = dir.path().join("gone.m3u");
        let conn = svc.db.connect().unwrap();
        conn.execute(
            "INSERT INTO playlists (id, name, source, import_source, created_at, updated_at)
             VALUES ('present', 'Present', 'local', ?1, 'now', 'now')",
            [format!("m3u:playlist:{}", present.display())],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlists (id, name, source, import_source, created_at, updated_at)
             VALUES ('gone', 'Gone', 'local', ?1, 'now', 'now')",
            [format!("m3u:playlist:{}", gone.display())],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlists (id, name, source, created_at, updated_at)
             VALUES ('local', 'Local', 'local', 'now', 'now')",
            [],
        )
        .unwrap();
        // As before the migration ran: the marker is gone.
        conn.execute(
            "DELETE FROM data_migrations WHERE id = '0.9.3-m3u-import-source-mtime'",
            [],
        )
        .unwrap();
        drop(conn);

        let ran = run_registry(&svc, MIGRATIONS, Phase::Startup, &mut |_, _, _| {}).unwrap();
        assert!(
            ran.ran
                .iter()
                .any(|id| id == "0.9.3-m3u-import-source-mtime")
        );
        let conn = svc.db.connect().unwrap();
        // The present file's playlist is baselined to the file's modified time.
        let expected =
            crate::scanner::file_time_secs(std::fs::metadata(&present).unwrap().modified())
                .unwrap();
        assert_eq!(playlist_mtime(&conn, "present"), Some(expected));
        // The gone file's playlist stays NULL and the local playlist is
        // untouched; neither fails the migration.
        assert_eq!(playlist_mtime(&conn, "gone"), None);
        assert_eq!(playlist_mtime(&conn, "local"), None);

        // Re-running is safe: a row that already carries a modified time is
        // left alone even though its file is still there. A sentinel stands in
        // for the recorded time, so an unintended re-baseline would show.
        conn.execute(
            "UPDATE playlists SET import_source_mtime = 12345 WHERE id = 'present'",
            [],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM data_migrations WHERE id = '0.9.3-m3u-import-source-mtime'",
            [],
        )
        .unwrap();
        drop(conn);
        let ran = run_registry(&svc, MIGRATIONS, Phase::Startup, &mut |_, _, _| {}).unwrap();
        assert!(
            ran.ran
                .iter()
                .any(|id| id == "0.9.3-m3u-import-source-mtime")
        );
        let conn = svc.db.connect().unwrap();
        assert_eq!(playlist_mtime(&conn, "present"), Some(12345));
        assert_eq!(playlist_mtime(&conn, "gone"), None);
    }
}
