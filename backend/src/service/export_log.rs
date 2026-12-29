use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{BackendError, BackendResult};
use crate::models::{UsbHistory, UsbTrack};

use super::diagnostics::{UNKNOWN_TRACK_KEY, track_identity_key};
use super::export_helpers::{ExportManifest, ExportPlaylistData};
use super::usb::backups::move_file;
use super::usb::identity::app_marker_dir;
use super::usb::vendor_compat::vendor_db_dir;
use crate::atomic_write::atomic_write_bytes;

const EXPORT_LOG_FILE_NAME: &str = "dj_usb_tkit_export_log.v1.json";
const EXPORT_LOG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsbExportLog {
    pub schema_version: u32,
    pub records: Vec<UsbExportLogRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsbExportLogRecord {
    pub playlist_id: String,
    pub playlist_name: String,
    pub exported_at: String,
    pub export_date: String,
    /// "additive" or "mirror" -- which sync mode produced this record (see
    /// `mirror_playlist_entries`/`options.prune_stale`). `#[serde(default)]`
    /// so logs written before this field existed still parse.
    #[serde(default = "default_export_mode")]
    pub mode: String,
    /// The app version that wrote this record. Records from versions before
    /// 0.3.7 have none (`#[serde(default)]` reads them as empty), which is
    /// how diagnostics tell tracks last exported by those versions apart.
    #[serde(default)]
    pub app_version: String,
    /// The export put the library's waveforms on its tracks' bundles, also on
    /// ones it reused from the stick (`ensure_analysis_bundle_ppth`), so they
    /// show what the library does. Exports before this have none: a waveform
    /// they left may be one an earlier analysis drew stretched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waveforms_synced: bool,
    /// Track identity fingerprints in actual playlist order (not sorted) --
    /// this is the manifest's own track sequence, i.e. what was actually
    /// written to the drive.
    pub track_fingerprints: Vec<String>,
}

fn default_export_mode() -> String {
    "unknown".to_string()
}

/// The `mode` of a record that isn't an export: the USB repair
/// (`update_app_analysis_files`) replaced the waveforms analysis up to
/// 0.6.6 drew stretched, for the tracks it lists. Every reader of exports
/// leaves these records out.
const WAVEFORM_REDRAWN_MODE: &str = "waveform-redrawn";

impl UsbExportLogRecord {
    fn is_export(&self) -> bool {
        self.mode != WAVEFORM_REDRAWN_MODE
    }

    /// What orders records in time: `exported_at`, else `export_date`.
    fn sort_key(&self) -> &str {
        if self.exported_at.trim().is_empty() {
            &self.export_date
        } else {
            &self.exported_at
        }
    }
}

/// The day of an RFC 3339 time, as `export_date` holds it.
fn date_of(exported_at: &str) -> String {
    exported_at
        .split('T')
        .next()
        .unwrap_or(exported_at)
        .to_string()
}

/// The tracks whose latest record (by [`UsbExportLogRecord::sort_key`]) gets
/// `true` from `flag`; a record it gives `None` is left out.
fn fingerprints_whose_latest_record(
    log: &UsbExportLog,
    flag: impl Fn(&UsbExportLogRecord) -> Option<bool>,
) -> std::collections::HashSet<String> {
    let mut latest = HashMap::<&str, (&str, bool)>::new();
    for record in &log.records {
        let Some(flagged) = flag(record) else {
            continue;
        };
        let sort_key = record.sort_key();
        for fingerprint in &record.track_fingerprints {
            let entry = latest
                .entry(fingerprint.as_str())
                .or_insert((sort_key, flagged));
            if sort_key >= entry.0 {
                *entry = (sort_key, flagged);
            }
        }
    }
    latest
        .into_iter()
        .filter(|(_, (_, flagged))| *flagged)
        .map(|(fingerprint, _)| fingerprint.to_string())
        .collect()
}

impl Default for UsbExportLog {
    fn default() -> Self {
        Self {
            schema_version: EXPORT_LOG_SCHEMA_VERSION,
            records: Vec::new(),
        }
    }
}

pub(crate) fn export_log_path(usb_root: &Path) -> PathBuf {
    app_marker_dir(usb_root).join(EXPORT_LOG_FILE_NAME)
}

/// Where the export log used to live, before it moved into the app's own
/// `.dj-usb-tkit/` marker dir -- it originally piggybacked on rekordbox's
/// vendor directory only because that was convenient, not because it
/// belongs there. Kept only so `load_export_log` can migrate old files
/// forward; nothing writes here anymore.
fn legacy_export_log_path(usb_root: &Path) -> PathBuf {
    vendor_db_dir(usb_root).join(EXPORT_LOG_FILE_NAME)
}

/// Appends this export's record to the drive's log and returns it.
/// `waveforms_synced`: the export put the library's waveforms on every one
/// of its tracks' bundles (`UsbExportLogRecord::waveforms_synced`).
pub(crate) fn append_export_log_record(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
    waveforms_synced: bool,
) -> BackendResult<UsbExportLogRecord> {
    let mut log = load_export_log(usb_root)?.unwrap_or_default();
    let record = UsbExportLogRecord {
        waveforms_synced,
        ..build_export_log_record(playlist, manifest)
    };
    log.records.push(record.clone());
    save_export_log(usb_root, &log)?;
    Ok(record)
}

/// What the drive's log says of one export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoggedExport {
    Logged,
    NotLogged,
    NoLog,
    /// The log can't be read, so it says nothing.
    Unreadable,
}

/// Whether the drive's log has the record with `exported_at`.
pub(crate) fn logged_export(usb_root: &Path, exported_at: &str) -> LoggedExport {
    match load_export_log(usb_root) {
        Ok(Some(log)) => {
            if log
                .records
                .iter()
                .any(|record| record.exported_at == exported_at)
            {
                LoggedExport::Logged
            } else {
                LoggedExport::NotLogged
            }
        }
        Ok(None) => LoggedExport::NoLog,
        Err(_) => LoggedExport::Unreadable,
    }
}

/// `exportedAt` of the drive's newest log record.
pub(crate) fn latest_export_log_record_at(usb_root: &Path) -> Option<String> {
    load_export_log(usb_root).ok().flatten().and_then(|log| {
        log.records
            .iter()
            .rev()
            .find(|record| record.is_export())
            .map(|record| record.exported_at.clone())
    })
}

pub(crate) fn load_export_log(usb_root: &Path) -> BackendResult<Option<UsbExportLog>> {
    let mut path = export_log_path(usb_root);
    if !path.is_file() {
        let legacy_path = legacy_export_log_path(usb_root);
        if !legacy_path.is_file() {
            return Ok(None);
        }
        // Migrate forward: a file at the old PIONEER/rekordbox location
        // means an older version of the app wrote it there. Move it into
        // place so it only lives in one spot from here on, and future
        // saves land at the new path. If the move itself fails (e.g. a
        // read-only drive), fall back to reading the legacy file in place
        // rather than losing the log entirely.
        if move_file(&legacy_path, &path).is_err() {
            path = legacy_path;
        }
    }
    let raw = std::fs::read_to_string(&path)?;
    let parsed = serde_json::from_str::<UsbExportLog>(&raw).map_err(|err| {
        BackendError::Internal(format!("parse USB export log {}: {err}", path.display()))
    })?;
    if parsed.schema_version != EXPORT_LOG_SCHEMA_VERSION {
        return Err(BackendError::Internal(format!(
            "unsupported USB export log schema {} at {}",
            parsed.schema_version,
            path.display()
        )));
    }
    Ok(Some(parsed))
}

pub(crate) fn apply_history_dates_from_export_log(
    histories: &mut [UsbHistory],
    log: Option<&UsbExportLog>,
) {
    let Some(log) = log else {
        return;
    };
    if histories.is_empty() || log.records.is_empty() {
        return;
    }

    let mut latest_by_fingerprint = HashMap::<Vec<String>, (String, String)>::new();
    for record in log.records.iter().filter(|record| record.is_export()) {
        if record.track_fingerprints.is_empty() || record.export_date.trim().is_empty() {
            continue;
        }
        let fingerprints = normalize_fingerprints(record.track_fingerprints.iter().cloned());
        let record_sort_key = record.sort_key().to_string();
        match latest_by_fingerprint.get_mut(&fingerprints) {
            Some((current_sort_key, current_export_date)) => {
                if record_sort_key > *current_sort_key {
                    *current_sort_key = record_sort_key;
                    *current_export_date = record.export_date.clone();
                }
            }
            None => {
                latest_by_fingerprint
                    .insert(fingerprints, (record_sort_key, record.export_date.clone()));
            }
        }
    }

    for history in histories.iter_mut() {
        if history
            .created_at
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            continue;
        }
        let fingerprints = history_track_fingerprints(&history.tracks);
        if fingerprints.is_empty() {
            continue;
        }
        if let Some((_, export_date)) = latest_by_fingerprint.get(&fingerprints) {
            history.created_at = Some(export_date.clone());
        }
    }
}

fn save_export_log(usb_root: &Path, log: &UsbExportLog) -> BackendResult<()> {
    let path = export_log_path(usb_root);
    let encoded = serde_json::to_string_pretty(log)
        .map_err(|err| BackendError::Internal(format!("serialize USB export log: {err}")))?;
    Ok(atomic_write_bytes(&path, encoded.as_bytes())?)
}

pub(crate) fn build_export_log_record(
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
) -> UsbExportLogRecord {
    // `manifest.generated_at` is UTC (see `now()` in service/mod.rs), which
    // is the right choice for the app's own internal bookkeeping timestamps.
    // But this log file lives on the USB next to the PDB/eDB backups, whose
    // filenames (`export_2025-04-23_14-32-01.pdb`) are stamped with local
    // time — so re-express the same instant in local time here to keep the
    // two USB-visible timestamps in the same time zone for a human reading
    // both.
    let exported_at = chrono::DateTime::parse_from_rfc3339(&manifest.generated_at)
        .map(|dt| dt.with_timezone(&chrono::Local).to_rfc3339())
        .unwrap_or_else(|_| manifest.generated_at.clone());
    let export_date = date_of(&exported_at);
    let track_fingerprints = fingerprints_in_order(manifest.tracks.iter().map(|track| {
        track_identity_key(
            &track.exported_path,
            &track.title,
            &track.artist,
            Some(&track.id),
        )
    }));
    let mode = if manifest.options.prune_stale {
        "mirror"
    } else {
        "additive"
    }
    .to_string();
    UsbExportLogRecord {
        playlist_id: playlist.id.clone(),
        playlist_name: playlist.name.clone(),
        exported_at,
        export_date,
        mode,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        waveforms_synced: false,
        track_fingerprints,
    }
}

/// Fingerprints of the tracks whose latest export on this stick was written
/// by an app version before 0.3.7 (a record without `app_version`). Their
/// analysis files may still be in a format those versions wrote.
pub(crate) fn fingerprints_last_exported_before_versioning(
    log: &UsbExportLog,
) -> std::collections::HashSet<String> {
    fingerprints_whose_latest_record(log, |record| {
        record
            .is_export()
            .then(|| record.app_version.trim().is_empty())
    })
}

/// Fingerprints of the tracks whose waveform on this stick analysis up to
/// 0.6.6 may have drawn stretched: the latest record listing the track is an
/// export that didn't put the library's waveforms on its bundles (no
/// `waveforms_synced`: every export by 0.6.6 or earlier, from whichever
/// machine). A later export that synced them, or a [`WAVEFORM_REDRAWN_MODE`]
/// record from the repair, clears it. Whether a track is long enough to have
/// been stretched is the caller's check.
pub(crate) fn waveforms_maybe_stretched(log: &UsbExportLog) -> std::collections::HashSet<String> {
    fingerprints_whose_latest_record(log, |record| {
        Some(record.is_export() && !record.waveforms_synced)
    })
}

/// Fingerprints of every track an export on this stick wrote, by any app
/// version on any machine: the tracks whose analysis files this app wrote.
/// A track that isn't here came from elsewhere (rekordbox).
pub(crate) fn fingerprints_ever_exported(log: &UsbExportLog) -> std::collections::HashSet<String> {
    log.records
        .iter()
        .filter(|record| record.is_export())
        .flat_map(|record| record.track_fingerprints.iter().cloned())
        .collect()
}

/// Records on the stick that the repair replaced the stretched waveforms of
/// `track_paths` (USB paths), so no machine offers to replace them again.
pub(crate) fn append_waveform_redrawn_record(
    usb_root: &Path,
    track_paths: &[String],
) -> BackendResult<()> {
    if track_paths.is_empty() {
        return Ok(());
    }
    let mut log = load_export_log(usb_root)?.unwrap_or_default();
    let exported_at = chrono::Local::now().to_rfc3339();
    let export_date = date_of(&exported_at);
    log.records.push(UsbExportLogRecord {
        playlist_id: String::new(),
        playlist_name: String::new(),
        exported_at,
        export_date,
        mode: WAVEFORM_REDRAWN_MODE.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        waveforms_synced: false,
        track_fingerprints: fingerprints_in_order(
            track_paths
                .iter()
                .map(|path| track_identity_key(path, "", "", None)),
        ),
    });
    save_export_log(usb_root, &log)
}

fn history_track_fingerprints(tracks: &[UsbTrack]) -> Vec<String> {
    normalize_fingerprints(tracks.iter().map(|track| {
        track_identity_key(
            track.identity_path(),
            &track.title,
            &track.artist,
            Some(&track.id),
        )
    }))
}

fn normalize_fingerprints<I>(fingerprints: I) -> Vec<String>
where
    I: IntoIterator<Item = String>,
{
    let mut out = fingerprints_in_order(fingerprints);
    out.sort();
    out
}

/// Same cleanup as `normalize_fingerprints` (trim, drop empty and
/// [`UNKNOWN_TRACK_KEY`] values) but preserves the caller's order -- used
/// when *writing* a record so the log reflects actual playlist order.
/// Matching a history to a record (`apply_history_dates_from_export_log`)
/// ignores order: both sides go through `normalize_fingerprints`.
fn fingerprints_in_order<I>(fingerprints: I) -> Vec<String>
where
    I: IntoIterator<Item = String>,
{
    fingerprints
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value != UNKNOWN_TRACK_KEY)
        .collect::<Vec<_>>()
}

#[cfg(test)]
mod tests {
    use super::{
        UsbExportLog, UsbExportLogRecord, WAVEFORM_REDRAWN_MODE, append_export_log_record,
        apply_history_dates_from_export_log, build_export_log_record, export_log_path,
        fingerprints_last_exported_before_versioning, legacy_export_log_path, load_export_log,
        waveforms_maybe_stretched,
    };
    use crate::models::{UsbHistory, UsbTrack};
    use crate::service::export_helpers::{ExportManifest, ExportManifestTrack, ExportPlaylistData};
    use tempfile::tempdir;

    fn manifest_track(
        id: &str,
        title: &str,
        artist: &str,
        exported_path: &str,
    ) -> ExportManifestTrack {
        ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: id.to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: None,
            title: title.to_string(),
            artist: artist.to_string(),
            album: None,
            bpm: None,
            key: None,
            source_path: format!("/src/{id}.mp3"),
            exported_path: exported_path.to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: false,
            owns_waveform: false,
            artwork_path: None,
            waveform_path: None,
            duration_ms: None,
        }
    }

    fn manifest(generated_at: &str, tracks: Vec<ExportManifestTrack>) -> ExportManifest {
        ExportManifest {
            generated_at: generated_at.to_string(),
            playlist_id: "pl-1".to_string(),
            playlist_name: "Warmup".to_string(),
            usb_root: "/usb".to_string(),
            options: crate::models::ExportToUsbOptions {
                include_artwork: true,
                include_analysis: true,
                prune_stale: true,
                ..Default::default()
            },
            exported_tracks: tracks.len(),
            skipped_tracks: 0,
            warnings: Vec::new(),
            tracks,
        }
    }

    fn history_track(id: &str, title: &str, artist: &str, usb_media_path: &str) -> UsbTrack {
        UsbTrack {
            id: id.to_string(),
            entry_id: None,
            local_track_id: None,
            title: title.to_string(),
            artist: artist.to_string(),
            album: None,
            year: None,
            genre: None,
            rating: 0,
            color_id: 0,
            track_number: None,
            bpm: None,
            key: None,
            key_display: None,
            key_color: None,
            file_path: usb_media_path.to_string(),
            format_ext: crate::audio::format_ext_from_path(usb_media_path),
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            sample_rate_text: None,
            bit_depth_text: None,
            needs_hydration: false,
            edit_mark: None,
            format_compat: Default::default(),
            usb_media_path: Some(usb_media_path.to_string()),
            artwork_path: None,
            artwork_data_url: None,
            waveform_peaks_path: None,
            usb_analysis_path: None,
            usb_analysis_path_raw: None,
            waveform_preview: None,
            duration_ms: None,
            duration_text: None,
            file_size_bytes: None,
        }
    }

    /// Expected local calendar date for a UTC RFC3339 instant, computed the
    /// same way `build_export_log_record` does — kept independent of the
    /// machine's time zone so the test isn't flaky on CI/other machines.
    fn expected_local_date(utc_rfc3339: &str) -> String {
        chrono::DateTime::parse_from_rfc3339(utc_rfc3339)
            .expect("valid rfc3339")
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string()
    }

    #[test]
    fn append_export_log_record_keeps_existing_records() {
        let temp = tempdir().expect("tempdir");
        let playlist = ExportPlaylistData {
            id: "pl-1".to_string(),
            name: "Warmup".to_string(),
            tracks: Vec::new(),
        };

        append_export_log_record(
            temp.path(),
            &playlist,
            &manifest(
                "2026-04-03T10:00:00Z",
                vec![manifest_track(
                    "1",
                    "Track One",
                    "Artist",
                    "/Contents/Artist/Album/one.mp3",
                )],
            ),
            false,
        )
        .expect("append first record");
        append_export_log_record(
            temp.path(),
            &playlist,
            &manifest(
                "2026-04-04T10:00:00Z",
                vec![manifest_track(
                    "2",
                    "Track Two",
                    "Artist",
                    "/Contents/Artist/Album/two.mp3",
                )],
            ),
            false,
        )
        .expect("append second record");

        let loaded = load_export_log(temp.path())
            .expect("load log")
            .expect("log present");
        assert_eq!(loaded.records.len(), 2);
        assert_eq!(
            loaded.records[0].export_date,
            expected_local_date("2026-04-03T10:00:00Z")
        );
        assert_eq!(
            loaded.records[1].export_date,
            expected_local_date("2026-04-04T10:00:00Z")
        );
        assert!(export_log_path(temp.path()).is_file());
    }

    #[test]
    fn build_export_log_record_uses_local_offset_not_utc() {
        // The export log lives on the USB next to the PDB/eDB backup files,
        // whose filenames are stamped with `chrono::Local::now()`. The log's
        // `exported_at` must carry that same local UTC offset instead of the
        // "Z" (UTC) suffix `manifest.generated_at` is stored with, so both
        // USB-visible timestamps read in the same time zone.
        let playlist = ExportPlaylistData {
            id: "pl-1".to_string(),
            name: "Warmup".to_string(),
            tracks: Vec::new(),
        };
        let record = build_export_log_record(&playlist, &manifest("2026-04-03T10:00:00Z", vec![]));

        // The offset in effect at the export's instant, not today's: they differ across a
        // daylight-saving change.
        let exported = chrono::DateTime::parse_from_rfc3339("2026-04-03T10:00:00Z")
            .expect("valid rfc3339")
            .with_timezone(&chrono::Local);
        let expected_offset = exported.offset().to_string();
        assert!(
            record.exported_at.ends_with(&expected_offset),
            "exported_at {:?} should carry the local UTC offset {expected_offset:?}, not the \
             source UTC (Z) offset",
            record.exported_at
        );
        assert_eq!(record.exported_at, exported.to_rfc3339());
        assert_eq!(
            record.export_date,
            expected_local_date("2026-04-03T10:00:00Z")
        );
    }

    #[test]
    fn build_export_log_record_falls_back_to_raw_value_on_unparseable_generated_at() {
        let playlist = ExportPlaylistData {
            id: "pl-1".to_string(),
            name: "Warmup".to_string(),
            tracks: Vec::new(),
        };
        let record = build_export_log_record(&playlist, &manifest("not-a-timestamp", vec![]));
        assert_eq!(record.exported_at, "not-a-timestamp");
        assert_eq!(record.export_date, "not-a-timestamp");
    }

    fn manifest_with_prune_stale(
        generated_at: &str,
        tracks: Vec<ExportManifestTrack>,
        prune_stale: bool,
    ) -> ExportManifest {
        ExportManifest {
            generated_at: generated_at.to_string(),
            playlist_id: "pl-1".to_string(),
            playlist_name: "Warmup".to_string(),
            usb_root: "/usb".to_string(),
            options: crate::models::ExportToUsbOptions {
                include_artwork: true,
                include_analysis: true,
                prune_stale,
                ..Default::default()
            },
            exported_tracks: tracks.len(),
            skipped_tracks: 0,
            warnings: Vec::new(),
            tracks,
        }
    }

    #[test]
    fn build_export_log_record_preserves_playlist_order_not_alphabetical() {
        let playlist = ExportPlaylistData {
            id: "pl-1".to_string(),
            name: "Warmup".to_string(),
            tracks: Vec::new(),
        };
        let record = build_export_log_record(
            &playlist,
            &manifest(
                "2026-04-03T10:00:00Z",
                vec![
                    manifest_track("1", "Zebra", "Artist", "/Contents/Artist/Album/zebra.mp3"),
                    manifest_track("2", "Apple", "Artist", "/Contents/Artist/Album/apple.mp3"),
                    manifest_track("3", "Mango", "Artist", "/Contents/Artist/Album/mango.mp3"),
                ],
            ),
        );
        assert_eq!(record.track_fingerprints.len(), 3);
        assert!(
            record.track_fingerprints[0].contains("zebra"),
            "expected playlist order (Zebra, Apple, Mango), not alphabetical: {:?}",
            record.track_fingerprints
        );
        assert!(record.track_fingerprints[1].contains("apple"));
        assert!(record.track_fingerprints[2].contains("mango"));
    }

    #[test]
    fn build_export_log_record_reports_additive_or_mirror_mode() {
        let playlist = ExportPlaylistData {
            id: "pl-1".to_string(),
            name: "Warmup".to_string(),
            tracks: Vec::new(),
        };
        let additive = build_export_log_record(
            &playlist,
            &manifest_with_prune_stale("2026-04-03T10:00:00Z", vec![], false),
        );
        assert_eq!(additive.mode, "additive");

        let mirror = build_export_log_record(
            &playlist,
            &manifest_with_prune_stale("2026-04-03T10:00:00Z", vec![], true),
        );
        assert_eq!(mirror.mode, "mirror");
    }

    #[test]
    fn usb_export_log_record_defaults_mode_when_reading_a_pre_mode_log() {
        // Logs written before `mode` existed have no such key at all --
        // confirm deserialization still succeeds and falls back rather than
        // failing to parse (which `load_export_log` would otherwise treat
        // as an unreadable log).
        let legacy_json = r#"{
            "playlistId": "pl-1",
            "playlistName": "Warmup",
            "exportedAt": "2026-04-03T10:00:00+00:00",
            "exportDate": "2026-04-03",
            "trackFingerprints": ["fp-1"]
        }"#;
        let record: UsbExportLogRecord =
            serde_json::from_str(legacy_json).expect("legacy record without mode must parse");
        assert_eq!(record.mode, "unknown");
        assert_eq!(record.track_fingerprints, vec!["fp-1".to_string()]);
    }

    #[test]
    fn apply_history_dates_from_export_log_prefers_latest_exact_match() {
        let mut histories = vec![UsbHistory {
            id: "usb-h-1".to_string(),
            name: "History 1".to_string(),
            created_at: None,
            can_export_tracklist: true,
            track_count: 2,
            tracks: vec![
                history_track("1", "Track One", "Artist", "/Contents/Artist/Album/one.mp3"),
                history_track("2", "Track Two", "Artist", "/Contents/Artist/Album/two.mp3"),
            ],
            total_duration_ms: 0,
            duration_unknown_count: 0,
            source: "PDB".to_string(),
            in_both: false,
            heading_text: String::new(),
        }];
        let log = UsbExportLog {
            schema_version: 1,
            records: vec![
                UsbExportLogRecord {
                    playlist_id: "old".to_string(),
                    playlist_name: "Older".to_string(),
                    exported_at: "2026-04-03T09:00:00Z".to_string(),
                    export_date: "2026-04-03".to_string(),
                    mode: "additive".to_string(),
                    app_version: String::new(),
                    waveforms_synced: false,
                    track_fingerprints: build_export_log_record(
                        &ExportPlaylistData {
                            id: "pl".to_string(),
                            name: "Warmup".to_string(),
                            tracks: Vec::new(),
                        },
                        &manifest(
                            "2026-04-03T09:00:00Z",
                            vec![
                                manifest_track(
                                    "1",
                                    "Track One",
                                    "Artist",
                                    "/Contents/Artist/Album/one.mp3",
                                ),
                                manifest_track(
                                    "2",
                                    "Track Two",
                                    "Artist",
                                    "/Contents/Artist/Album/two.mp3",
                                ),
                            ],
                        ),
                    )
                    .track_fingerprints,
                },
                UsbExportLogRecord {
                    playlist_id: "new".to_string(),
                    playlist_name: "Newer".to_string(),
                    exported_at: "2026-04-04T11:00:00Z".to_string(),
                    export_date: "2026-04-04".to_string(),
                    mode: "additive".to_string(),
                    app_version: String::new(),
                    waveforms_synced: false,
                    track_fingerprints: build_export_log_record(
                        &ExportPlaylistData {
                            id: "pl".to_string(),
                            name: "Warmup".to_string(),
                            tracks: Vec::new(),
                        },
                        &manifest(
                            "2026-04-04T11:00:00Z",
                            vec![
                                manifest_track(
                                    "1",
                                    "Track One",
                                    "Artist",
                                    "/Contents/Artist/Album/one.mp3",
                                ),
                                manifest_track(
                                    "2",
                                    "Track Two",
                                    "Artist",
                                    "/Contents/Artist/Album/two.mp3",
                                ),
                            ],
                        ),
                    )
                    .track_fingerprints,
                },
            ],
        };

        apply_history_dates_from_export_log(&mut histories, Some(&log));
        assert_eq!(histories[0].created_at.as_deref(), Some("2026-04-04"));
    }

    #[test]
    fn new_records_carry_the_app_version_and_old_ones_parse_without_it() {
        let record = build_export_log_record(
            &ExportPlaylistData {
                id: "pl".to_string(),
                name: "Warmup".to_string(),
                tracks: Vec::new(),
            },
            &manifest("2026-10-08T09:00:00Z", Vec::new()),
        );
        assert_eq!(record.app_version, env!("CARGO_PKG_VERSION"));

        let old = r#"{"schemaVersion":1,"records":[{"playlistId":"p","playlistName":"P",
            "exportedAt":"2026-04-03T10:00:00+00:00","exportDate":"2026-04-03",
            "mode":"additive","trackFingerprints":["fp"]}]}"#;
        let parsed: UsbExportLog = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.records[0].app_version, "");
    }

    #[test]
    fn a_waveform_is_suspect_until_an_export_syncs_it_or_the_repair_redraws_it() {
        let record =
            |at: &str, mode: &str, synced: bool, fingerprints: &[&str]| UsbExportLogRecord {
                playlist_id: "p".to_string(),
                playlist_name: "P".to_string(),
                exported_at: format!("2026-11-01T10:{at}:00+02:00"),
                export_date: "2026-11-01".to_string(),
                mode: mode.to_string(),
                app_version: String::new(),
                waveforms_synced: synced,
                track_fingerprints: fingerprints.iter().map(|f| f.to_string()).collect(),
            };
        let log = UsbExportLog {
            schema_version: 1,
            records: vec![
                // Exports that didn't sync waveforms (0.6.6 and earlier).
                record("00", "additive", false, &["path:/a", "path:/b", "path:/c"]),
                // A later export synced /b's waveform.
                record("01", "additive", true, &["path:/b"]),
                // The repair redrew /c's.
                record("02", WAVEFORM_REDRAWN_MODE, false, &["path:/c"]),
                // A synced export, then an old app's export reusing the files.
                record("03", "additive", true, &["path:/d"]),
                record("04", "additive", false, &["path:/d"]),
                // Only ever synced.
                record("05", "mirror", true, &["path:/e"]),
            ],
        };
        let mut found = waveforms_maybe_stretched(&log)
            .into_iter()
            .collect::<Vec<_>>();
        found.sort();
        assert_eq!(found, vec!["path:/a", "path:/d"]);
    }

    #[test]
    fn tracks_whose_latest_export_is_unversioned_are_found() {
        let record = |at: &str, version: &str, fingerprints: &[&str]| UsbExportLogRecord {
            playlist_id: "p".to_string(),
            playlist_name: "P".to_string(),
            exported_at: at.to_string(),
            export_date: at[..10].to_string(),
            mode: "additive".to_string(),
            app_version: version.to_string(),
            waveforms_synced: false,
            track_fingerprints: fingerprints.iter().map(|f| f.to_string()).collect(),
        };
        let log = UsbExportLog {
            schema_version: 1,
            records: vec![
                record("2026-09-01T10:00:00+03:00", "", &["a", "b", "c"]),
                // "b" was re-exported by 0.3.7, after the old export.
                record("2026-10-09T10:00:00+03:00", "0.3.7", &["b", "d"]),
            ],
        };
        let mut found: Vec<_> = fingerprints_last_exported_before_versioning(&log)
            .into_iter()
            .collect();
        found.sort();
        assert_eq!(found, ["a", "c"]);
    }

    #[test]
    fn load_export_log_migrates_legacy_path_forward() {
        let temp = tempdir().expect("tempdir");
        let legacy_path = legacy_export_log_path(temp.path());
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        let log = UsbExportLog {
            schema_version: 1,
            records: vec![UsbExportLogRecord {
                playlist_id: "pl-1".to_string(),
                playlist_name: "Warmup".to_string(),
                exported_at: "2026-04-03T10:00:00+00:00".to_string(),
                export_date: "2026-04-03".to_string(),
                mode: "additive".to_string(),
                app_version: String::new(),
                waveforms_synced: false,
                track_fingerprints: vec!["fp-1".to_string()],
            }],
        };
        std::fs::write(&legacy_path, serde_json::to_string_pretty(&log).unwrap()).unwrap();

        let loaded = load_export_log(temp.path())
            .expect("load")
            .expect("log present via legacy fallback");
        assert_eq!(loaded.records.len(), 1);
        assert!(
            export_log_path(temp.path()).is_file(),
            "reading a legacy log must relocate it to the new .dj-usb-tkit/ path"
        );
        assert!(
            !legacy_path.is_file(),
            "old PIONEER/rekordbox file must not be left behind after migration"
        );

        // A subsequent append must write only to the new path, never
        // recreating the legacy one.
        let playlist = ExportPlaylistData {
            id: "pl-2".to_string(),
            name: "Another".to_string(),
            tracks: Vec::new(),
        };
        append_export_log_record(
            temp.path(),
            &playlist,
            &manifest("2026-04-05T10:00:00Z", vec![]),
            false,
        )
        .expect("append after migration");
        assert!(!legacy_path.is_file());
    }
}
