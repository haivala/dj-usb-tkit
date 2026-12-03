//! Export to USB implementation.

use super::export_helpers::{
    AnalysisBundlePlan, EdbPlaylistWrite, ExportManifest, ExportManifestTrack, ExportPlaylistData, ExportTrackData,
    FileCloser, PdbPlaylistWrite, PlaylistPlacement, WriteExportPdbResult,
    analysis_bundle_claimable, canonicalize_track_path_identity, collect_manifest_owned_paths,
    collect_manifest_referenced_paths, copy_if_different, copy_wav_normalized_if_needed,
    ensure_analysis_bundle_ppth, export_analysis_bundle_for_track, export_artwork_for_player,
    export_owned_files_setting_key, exported_media_target_path,
    exported_media_target_path_with_ordinal, filter_prunable_stale_paths_for_playlist,
    is_safe_export_owned_path, normalize_owned_export_path, plan_analysis_bundle_for_track,
    plan_artwork_for_player, preview_pdb, prune_stale_export_owned_files, remove_orphaned_dropped_tracks_from_dbs, stable_u32_hash,
    to_usb_relative_path, usb_relative_path, verify_edb_content, verify_edb_content_with_conn,
    verify_pdb_content, write_analysis_bundle, write_edb_playlists_in, write_pdb_playlists_in,
};
use super::export_log::{append_export_log_record, build_export_log_record};
use super::track_matching::{ContentFingerprint, content_fingerprint_key};
use super::transcode_export::{
    ExportFile, SourceFacts, estimated_transcode_bytes, goes_as_transcode_only, plan_export_files,
    prepare_transcode_bundle, use_transcode,
};
use super::usb::cache::UsbTrackSizes;
use super::usb::staging;
use super::usb::track_facts::{UsbTrackFact, UsbTrackFacts, UsbTrackIdentity};
use super::usb::vendor_compat::{USB_ANALYSIS_PREFIX, USB_ARTWORK_PREFIX, USB_CONTENTS_PREFIX};
use super::{
    BackendService, SETTING_EXPORT_MASTER_DB_ID, export_prune_stale_setting, has_core_analysis, now,
};
use crate::audio_format::{
    AudioFormat, export_extension, is_player_extension, same_format_extension,
};
use crate::edb::open_edb_from_usb_root;
use crate::error::{BackendError, BackendResult};
use crate::i18n::{Text, tr};
use crate::logging::{self, Level};
use crate::models::{
    BatchExportFolderRow, BatchExportFolderStatus, BatchExportOverviewData, BatchExportRow,
    BatchExportStatus, ExportPlaylistsToUsbData, ExportPlaylistsToUsbRequest, ExportToUsbData,
    ExportToUsbOptions, ExportToUsbRequest, GetPlaylistExportSpaceData,
    GetPlaylistExportSpaceRequest, GetPlaylistsExportSpaceRequest, Playlist, PlaylistExportSpace,
    PlaylistUsbExportStatus, WarningEntry,
};
use crate::service::usb::root::{can_write_file_at, resolve_usb_root, resolve_usb_side_path};
use crate::service::usb::stick_files::{
    analysis_bundle_usable, load_existing_analysis_paths_by_content_path,
    load_existing_analysis_paths_by_content_path_with_conn,
    load_existing_analysis_paths_by_pdb_track_path,
};
use crate::utils::{byte_size, byte_size_precise, counted, warning_text};
use rusqlite::{OptionalExtension, params};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

fn existing_usb_relative_if_file(usb_root: &Path, path: Option<&str>) -> Option<String> {
    let candidate = path?.trim();
    if candidate.is_empty() {
        return None;
    }
    existing_usb_relative_file(usb_root, Path::new(candidate))
}

/// [`existing_usb_relative_if_file`] for a path on this machine.
fn existing_usb_relative_file(usb_root: &Path, path: &Path) -> Option<String> {
    let rel = usb_relative_path(usb_root, path)?;
    let abs = resolve_usb_side_path(usb_root, &rel)?;
    if abs.is_file() { Some(rel) } else { None }
}

/// Resolves the on-disk media target path for one track, disambiguating it
/// from any *different* track that holds the same truncated name (see
/// `CONTENT_FILENAME_MAX_LEN` / `limit_contents_file_name_with_suffix` — the
/// 48-char CDJ limit truncates the raw filename with no collision awareness,
/// so tracks sharing a long prefix can truncate identically and silently
/// overwrite each other). A name is held by:
/// - `claimed`: a track earlier in this run, keyed by path and valued by its
///   content fingerprint (`None` when one couldn't be computed -- tracked
///   regardless, so collision *detection* never depends on it). This call
///   inserts its own result before returning.
/// - `occupied`: a track already on the USB in either database, from an
///   earlier export or another playlist (`UsbTrackFacts::by_path`). It is
///   this same track when
///   its file size or fingerprint matches -- the size alone carries a title
///   edited since, the fingerprint a file re-tagged since -- and then the
///   name is reused and the file updated in place.
///
/// A collision against the *same* track reuses the path rather than minting a
/// new suffix. Anything else -- a genuinely different track, or either side's
/// identity being unknown -- takes the next free `-N` slot, matching the
/// disambiguation convention observed in real rekordbox exports hitting the
/// same collision shape (`Name.wav`, `Nam-1.wav`, `Na-2.wav`, ...). A row with
/// neither size nor fingerprint is decided by the file at that path: none, or
/// one of this track's size, is free to use; any other is another track's.
#[allow(clippy::too_many_arguments)]
fn resolve_collision_free_media_target(
    claimed: &mut HashMap<PathBuf, Option<ContentFingerprint>>,
    occupied: &HashMap<String, UsbTrackFact>,
    media_root: &Path,
    source: &Path,
    artist: &str,
    album: Option<&str>,
    title: &str,
    extension: &str,
    size: Option<u32>,
    fingerprint: Option<ContentFingerprint>,
) -> PathBuf {
    let same_fingerprint = |other: &Option<ContentFingerprint>| -> bool {
        matches!((other, &fingerprint), (Some(a), Some(b)) if a == b)
    };
    let taken = |candidate: &Path| -> bool {
        if claimed
            .get(candidate)
            .is_some_and(|claimant| !same_fingerprint(claimant))
        {
            return true;
        }
        occupied
            .get(&canonicalize_track_path_identity(
                &candidate.to_string_lossy(),
            ))
            .is_some_and(|occupant| {
                let (occupant_size, occupant_fingerprint) = (&occupant.size, &occupant.fingerprint);
                if occupant_size.is_none() && occupant_fingerprint.is_none() {
                    // The row doesn't say whose it is: the file decides. No
                    // file means no audio to lose; one of this track's size is
                    // this track's.
                    return std::fs::metadata(candidate)
                        .is_ok_and(|file| size.is_none_or(|size| file.len() != u64::from(size)));
                }
                let same_size = matches!((occupant_size, size), (Some(a), Some(b)) if *a == b);
                !same_size && !same_fingerprint(occupant_fingerprint)
            })
    };
    let mut target =
        exported_media_target_path(media_root, source, artist, album, title, extension);
    let mut ordinal = 1u32;
    while taken(&target) {
        target = exported_media_target_path_with_ordinal(
            media_root,
            source,
            artist,
            album,
            title,
            extension,
            Some(ordinal),
        );
        ordinal += 1;
    }
    claimed.insert(target.clone(), fingerprint);
    target
}

/// Verify a USB-PDB-relative path (e.g. `/Contents/Artist/Album/Song.mp3`)
/// still points at a real file on this USB. Unlike `existing_usb_relative_if_file`,
/// `relative` is already in PDB-relative form, so it must resolve via
/// `resolve_usb_side_path` directly rather than `to_usb_relative_path` first:
/// on Unix, `to_usb_relative_path` treats a leading `/` as filesystem-absolute
/// and would try to strip `usb_root`'s own prefix from it, which fails for an
/// already-relative `/Contents/...` string.
fn existing_usb_relative_if_present(usb_root: &Path, relative: &str) -> Option<String> {
    let trimmed = relative.trim();
    if trimmed.is_empty() {
        return None;
    }
    let abs = resolve_usb_side_path(usb_root, trimmed)?;
    if abs.is_file() {
        usb_relative_path(usb_root, &abs)
    } else {
        None
    }
}

struct ManifestValidationIssues {
    samples: Vec<String>,
    total: usize,
}

impl ManifestValidationIssues {
    fn new() -> Self {
        Self {
            samples: Vec::new(),
            total: 0,
        }
    }

    fn record(&mut self, issue: String) {
        self.total += 1;
        if self.samples.len() < 20 {
            self.samples.push(issue);
        }
    }

    fn is_empty(&self) -> bool {
        self.total == 0
    }
}

fn validate_manifest_path(
    usb_root: &Path,
    raw_path: &str,
    label: &str,
    track_id: &str,
    expected_prefix: &str,
    require_file: bool,
    issues: &mut ManifestValidationIssues,
) -> Option<String> {
    let Some(normalized) = normalize_owned_export_path(usb_root, raw_path) else {
        issues.record(format!(
            "{label} path for track '{track_id}' is invalid: {raw_path}"
        ));
        return None;
    };

    if !is_safe_export_owned_path(&normalized) || !normalized.starts_with(expected_prefix) {
        issues.record(format!(
            "{label} path for track '{track_id}' is outside {expected_prefix}: {normalized}"
        ));
        return Some(normalized);
    }

    if require_file {
        let Some(abs) = resolve_usb_side_path(usb_root, &normalized) else {
            issues.record(format!(
                "{label} path for track '{track_id}' does not resolve: {normalized}"
            ));
            return Some(normalized);
        };
        if !abs.is_file() {
            issues.record(format!(
                "{label} file for track '{track_id}' is missing: {normalized}"
            ));
        }
    }

    Some(normalized)
}

/// Which side of the destructive steps a manifest invariant check runs on.
/// Both run the same per-track path checks; the phase only changes the error
/// wording and the `validationType`, so a failure
/// that happens *after* the DB write and stale-file prune (drive already
/// modified, restore from backup) is distinguishable from one caught before
/// anything was touched.
#[derive(Clone, Copy)]
enum ManifestCheckPhase {
    BeforeDbWrite,
    AfterPrune,
}

impl ManifestCheckPhase {
    fn validation_type(self) -> &'static str {
        match self {
            Self::BeforeDbWrite => "export_manifest_invariant",
            Self::AfterPrune => "export_manifest_post_prune",
        }
    }

    /// The error's message, which is also the status line.
    fn error_message(self) -> Text {
        match self {
            Self::BeforeDbWrite => tr::export_refused_manifest(),
            Self::AfterPrune => tr::export_refused_manifest_after_prune(),
        }
    }
}

/// Pre-database-write manifest check: unsafe/duplicate/missing targets and
/// unsafe mirror pruning. Nothing on the drive has been touched yet, so a
/// failure here is a clean abort.
fn validate_export_manifest_before_db_write(
    usb_root: &Path,
    manifest: &ExportManifest,
    require_files: bool,
) -> BackendResult<()> {
    run_manifest_invariant_check(
        usb_root,
        manifest,
        require_files,
        ManifestCheckPhase::BeforeDbWrite,
    )
}

/// Post-prune bookend to `validate_export_manifest_before_db_write`: re-checks
/// that every file the freshly-exported playlist references still exists after
/// the mirror-mode stale-file prune ran. A path the manifest references stays
/// in the playlist's owned set, so it is never stale, and
/// `filter_prunable_stale_paths_for_playlist` keeps other playlists' paths; a
/// hit here means the prune deleted something it shouldn't have and the drive
/// needs the backup.
fn validate_export_manifest_after_prune(
    usb_root: &Path,
    manifest: &ExportManifest,
) -> BackendResult<()> {
    run_manifest_invariant_check(usb_root, manifest, true, ManifestCheckPhase::AfterPrune)
}

fn run_manifest_invariant_check(
    usb_root: &Path,
    manifest: &ExportManifest,
    require_files: bool,
    phase: ManifestCheckPhase,
) -> BackendResult<()> {
    let mut issues = ManifestValidationIssues::new();

    if manifest.exported_tracks != manifest.tracks.len() {
        issues.record(format!(
            "manifest exported_tracks mismatch: counted {}, tracks array has {}",
            manifest.exported_tracks,
            manifest.tracks.len()
        ));
    }

    if manifest.tracks.is_empty() {
        issues.record("export has no exportable tracks after source-file checks".to_string());
    }

    if manifest.options.prune_stale && manifest.skipped_tracks > 0 {
        issues.record(format!(
            "mirror export cannot safely prune with {} skipped",
            counted(manifest.skipped_tracks, "playlist track", "playlist tracks")
        ));
    }

    let mut owner_by_media_path = HashMap::<String, String>::new();
    for track in &manifest.tracks {
        let media_path = validate_manifest_path(
            usb_root,
            &track.exported_path,
            "media",
            &track.id,
            USB_CONTENTS_PREFIX,
            require_files,
            &mut issues,
        );
        if let Some(media_path) = media_path {
            let key = media_path.to_ascii_lowercase();
            if let Some(previous_track_id) = owner_by_media_path.get(&key) {
                if previous_track_id != &track.id {
                    issues.record(format!(
                        "media path collision: tracks '{}' and '{}' both target {}",
                        previous_track_id, track.id, media_path
                    ));
                }
            } else {
                owner_by_media_path.insert(key, track.id.clone());
            }
        }

        if let Some(path) = track
            .artwork_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
        {
            validate_manifest_path(
                usb_root,
                path,
                "artwork",
                &track.id,
                USB_ARTWORK_PREFIX,
                require_files && track.owns_artwork,
                &mut issues,
            );
        }

        if let Some(path) = track
            .waveform_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
        {
            let analysis_path = validate_manifest_path(
                usb_root,
                path,
                "analysis",
                &track.id,
                USB_ANALYSIS_PREFIX,
                false,
                &mut issues,
            );
            if require_files
                && track.owns_waveform
                && let Some(analysis_path) = analysis_path
                && !analysis_bundle_usable(usb_root, &analysis_path)
            {
                issues.record(format!(
                    "analysis bundle for track '{}' is missing or damaged: {analysis_path}",
                    track.id
                ));
            }
        }
    }

    if issues.is_empty() {
        return Ok(());
    }

    // For the log file: only an exporter bug trips these (a missing source file is skipped
    // before the manifest is made).
    for issue in &issues.samples {
        logging::debug("export", format!("manifest check: {issue}"));
    }
    if issues.total > issues.samples.len() {
        logging::debug(
            "export",
            format!(
                "manifest check: {} more issues not listed",
                issues.total - issues.samples.len()
            ),
        );
    }

    Err(BackendError::ValidationWithDetails(
        phase.error_message(),
        json!({
            "validationType": phase.validation_type(),
            "statusText": phase.error_message().render(),
            "issueCount": issues.total,
            "issues": issues.samples,
        }),
    ))
}

/// Extra bytes kept free beyond the estimated media copy. Covers eDB/PDB
/// growth, PDB page-allocation slack, filesystem cluster rounding across
/// hundreds of small files, and the analysis/artwork bytes not counted for
/// tracks whose audio is already on the drive (their bundles are reused, so
/// the estimate skips them entirely).
const EXPORT_FREE_SPACE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;

/// Estimate the bytes an export will newly write into `Contents` (plus the
/// optional artwork/analysis assets), skipping tracks already on the USB
/// (`track_on_usb`, against the staged PDB's track list `on_usb`) — their
/// audio isn't copied again and their assets are reused, not rewritten.
fn estimate_export_new_bytes(
    usb_root: &Path,
    media_root: &Path,
    playlist: &ExportPlaylistData,
    options: &ExportToUsbOptions,
    on_usb: &UsbTrackSizes,
) -> u64 {
    let mut total: u64 = 0;
    for track in &playlist.tracks {
        let source = PathBuf::from(&track.file_path);
        let Ok(meta) = std::fs::metadata(&source) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let source_len = meta.len();
        if track_on_usb(usb_root, media_root, track, source_len, on_usb) {
            continue;
        }
        total = total.saturating_add(source_len);

        if options.include_analysis
            && let Some(bundle) = track.waveform_peaks_path.as_deref()
        {
            let bundle = Path::new(bundle);
            for variant in [
                bundle.with_extension("DAT"),
                bundle.with_extension("EXT"),
                bundle.with_extension("2EX"),
            ] {
                if let Ok(m) = std::fs::metadata(&variant) {
                    total = total.saturating_add(m.len());
                }
            }
        }

        if options.include_artwork
            && let Some(art) = track.artwork_path.as_deref()
            && let Ok(m) = std::fs::metadata(art)
        {
            total = total.saturating_add(m.len());
        }
    }
    total
}

/// What the playlist heading's estimate found: the audio bytes an export
/// would still copy and how many of the playlist's tracks they belong to.
struct PlaylistCopyEstimate {
    bytes: u64,
    tracks: usize,
}

/// Whether `track` (`size` bytes as recorded) is already on the USB, from the
/// staged PDB's track list: by its content fingerprint wherever its file
/// landed, or, without one, by the plain target path an export would pick.
fn track_on_usb(
    usb_root: &Path,
    media_root: &Path,
    track: &ExportTrackData,
    size: u64,
    on_usb: &UsbTrackSizes,
) -> bool {
    let fingerprint = content_fingerprint_key(Some(size as i64), &track.title, &track.artist);
    on_usb.holds(fingerprint.as_ref(), size, || {
        let source = Path::new(&track.file_path);
        let extension = crate::audio_format::export_extension(source);
        let target = exported_media_target_path(
            media_root,
            source,
            &track.artist,
            track.album.as_deref(),
            &track.title,
            &extension,
        );
        target
            .strip_prefix(usb_root)
            .ok()
            .map(|rel| rel.to_string_lossy().into_owned())
    })
}

/// Takes the tracks players don't play (`.m4p`, and `.ogg`/`.opus` when the
/// USB takes no format the app converts to) out of `playlist` and returns
/// them: export leaves them off the USB rather than put a track in the
/// databases that won't play. Unlike a missing source file this skip is
/// deliberate, so it doesn't hold back a mirror export's prune.
fn split_off_unplayable_tracks(
    playlist: &mut ExportPlaylistData,
    formats: &super::usb::identity::UsbAudioFormats,
) -> Vec<ExportTrackData> {
    let (playable, unplayable) =
        std::mem::take(&mut playlist.tracks)
            .into_iter()
            .partition(|track| {
                let path = Path::new(&track.file_path);
                is_player_extension(&export_extension(path))
                    || goes_as_transcode_only(path, formats)
            });
    playlist.tracks = playable;
    unplayable
}

/// The playlist heading's export estimate, from recorded data only: each
/// track's audio size as the DB recorded it at scan time, and whether it is
/// already on the drive (`track_on_usb`). Touches no file, so neither the
/// music disk nor the USB is woken. Tracks without a recorded size add
/// nothing; analysis and artwork sizes aren't recorded, so they are left to
/// the free-space headroom.
fn estimate_playlist_copy(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    on_usb: &UsbTrackSizes,
) -> PlaylistCopyEstimate {
    let media_root = usb_root.join("Contents");
    let mut estimate = PlaylistCopyEstimate {
        bytes: 0,
        tracks: 0,
    };
    for track in &playlist.tracks {
        let Some(source_len) = track
            .file_size_bytes
            .filter(|&size| size > 0)
            .map(|size| size as u64)
        else {
            continue;
        };
        if track_on_usb(usb_root, &media_root, track, source_len, on_usb) {
            continue;
        }
        estimate.tracks += 1;
        estimate.bytes = estimate.bytes.saturating_add(source_len);
    }
    estimate
}

/// `Some((required, available))` when the export cannot fit, `None` when it
/// fits. Split out from `ensure_usb_has_space_for_export` so the arithmetic is
/// unit-testable without a real filesystem of a known size.
fn export_space_shortfall(estimate: u64, available: u64) -> Option<(u64, u64)> {
    let required = estimate.saturating_add(EXPORT_FREE_SPACE_HEADROOM_BYTES);
    (required > available).then_some((required, available))
}

/// Free bytes on the filesystem backing `usb_root`: one free-space query on
/// that path (`statvfs` / `GetDiskFreeSpaceExW`), which the OS answers from
/// its in-memory filesystem state without reading the drive. `None` when the
/// query fails — callers treat that as "can't tell, don't block".
fn usb_mount_available_bytes(usb_root: &Path) -> Option<u64> {
    fs4::available_space(usb_root).ok()
}

/// The playlist heading's line about what an export would copy.
fn export_space_text(
    tracks_to_copy: usize,
    list_track_count: usize,
    bytes_to_copy: u64,
    available_bytes: Option<u64>,
    fits: bool,
) -> String {
    let mut parts = if tracks_to_copy > 0 {
        vec![
            tr::export_space_to_copy(tracks_to_copy, list_track_count).render(),
            byte_size(bytes_to_copy).render(),
        ]
    } else {
        vec![tr::export_space_all_on_usb().render()]
    };
    if let Some(available) = available_bytes {
        parts.push(tr::export_space_free(byte_size(available)).render());
    }
    let line = parts.join(" · ");
    if fits {
        line
    } else {
        tr::export_space_does_not_fit(line).render()
    }
}

#[cfg(test)]
mod export_space_text_tests {
    use super::export_space_text;

    const GB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn export_space_text_says_what_copies_and_what_is_free() {
        assert_eq!(
            export_space_text(2, 3, GB + GB / 5, Some(27 * GB), true),
            "2 of 3 tracks to copy · 1.2 GB · 27.0 GB free on USB"
        );
        assert_eq!(
            export_space_text(1, 1, 412 * 1024 * 1024, None, true),
            "1 of 1 track to copy · 412 MB"
        );
    }

    #[test]
    fn export_space_text_says_when_it_does_not_fit() {
        assert_eq!(
            export_space_text(3, 3, 31 * GB, Some(27 * GB), false),
            "Doesn't fit: 3 of 3 tracks to copy · 31.0 GB · 27.0 GB free on USB"
        );
    }

    #[test]
    fn export_space_text_with_nothing_to_copy() {
        assert_eq!(
            export_space_text(0, 3, 0, Some(27 * GB), true),
            "All tracks on USB · 27.0 GB free on USB"
        );
    }
}

/// The playlist heading's line about the USB audio formats, from the
/// labels of the formats the export converts tracks to (`convert`) and of
/// the tracks it refuses (`refused`), one per track; and whether it blocks.
fn format_notice(convert: &[String], refused: &[String]) -> (Option<String>, bool) {
    let shared = |labels: &[String]| {
        labels
            .first()
            .filter(|first| labels.iter().all(|label| label == *first))
            .cloned()
    };
    let mut parts = Vec::new();
    if !convert.is_empty() {
        parts.push(match shared(convert) {
            Some(label) => tr::export_format_convert_to(convert.len(), label),
            None => tr::export_format_convert(convert.len()),
        });
    }
    if !refused.is_empty() {
        parts.push(match shared(refused) {
            Some(label) => tr::export_format_refused_kind(refused.len(), label),
            None => tr::export_format_refused(refused.len()),
        });
    }
    let parts: Vec<String> = parts.iter().map(|part| part.render()).collect();
    (
        (!parts.is_empty()).then(|| parts.join(" · ")),
        !refused.is_empty(),
    )
}

/// Best-effort free-space preflight. The copy loop writes each track's audio
/// (and optional artwork/analysis) straight onto the USB filesystem before any
/// database is written, so a drive that fills mid-loop leaves orphaned partial
/// media and no updated library. Estimate the new bytes up front and refuse
/// the export when the drive can't hold them plus headroom. Silently skipped
/// when the mount's free space can't be read.
/// How an export places its playlists on the stick.
#[derive(Debug, Clone, Copy)]
struct ExportLayout {
    placement: PlaylistPlacement,
    /// The playlists' entries become the app's tracks in the app's order,
    /// even in additive mode.
    force_track_order: bool,
    /// Afterwards the stick holds only these playlists (see `export_purge`).
    purge: bool,
}

impl ExportLayout {
    /// One playlist exported from its page: first on the stick.
    const SINGLE: Self = Self {
        placement: PlaylistPlacement::MoveToFront,
        force_track_order: false,
        purge: false,
    };
}

/// One playlist of an export run, from its load to its record.
/// A write to the stick a purge export puts off until its databases are
/// committed and the files nothing uses are gone (see [`PendingTrackWrites`]).
enum StickWrite {
    Audio {
        source: PathBuf,
        target: PathBuf,
        wav: bool,
    },
    Artwork {
        source: String,
    },
    AnalysisBundle(AnalysisBundlePlan),
    /// A reused bundle's PPTH and edits, as `ensure_analysis_bundle_ppth`.
    AnalysisPpth {
        analysis: String,
    },
}

/// One exported track's put-off writes: `runs[run].playlist.tracks[track]`,
/// exported at `exported_path`. A purge export plans every track first, so
/// the copy only starts once the purge has made room for it.
struct PendingTrackWrites {
    run: usize,
    track: usize,
    exported_path: String,
    writes: Vec<StickWrite>,
}

/// The progress line while a track's audio is copied.
fn copy_progress_message(
    file_name: &str,
    playlist_name: &str,
    (current, tracks): (usize, usize),
    (playlist, playlists): (usize, usize),
    mb_per_s: Option<f64>,
) -> String {
    let copying = tr::export_progress_copying(file_name);
    if playlists > 1 {
        crate::progress::count_playlist_speed(
            tr::export_progress_batch_playlist(copying, playlist_name).render(),
            (current, tracks),
            (playlist, playlists),
            mb_per_s,
        )
    } else {
        crate::progress::count_speed(copying.render(), current, tracks, mb_per_s)
    }
}

/// The track's artwork on the stick: written now, or with `deferred`
/// planned and put off.
fn export_or_plan_artwork(
    source: &str,
    usb_root: &Path,
    track_id: &str,
    warnings: &mut Vec<WarningEntry>,
    closer: &FileCloser,
    deferred: Option<&mut Vec<StickWrite>>,
) -> BackendResult<Option<String>> {
    let Some(deferred) = deferred else {
        return export_artwork_for_player(source, usb_root, track_id, warnings, closer);
    };
    let planned = plan_artwork_for_player(source, usb_root, track_id, warnings);
    if planned.is_some() {
        deferred.push(StickWrite::Artwork {
            source: source.to_string(),
        });
    }
    Ok(planned)
}

/// The track's fresh analysis bundle and how many files it has: written
/// now, or with `deferred` planned and put off. `planned` holds the bundles
/// put off so far (see `plan_analysis_bundle_for_track`).
fn export_or_plan_analysis_bundle(
    track: &ExportTrackData,
    usb_root: &Path,
    track_path: &str,
    warnings: &mut Vec<WarningEntry>,
    closer: &FileCloser,
    deferred: Option<&mut Vec<StickWrite>>,
    planned: &mut HashMap<PathBuf, String>,
) -> BackendResult<Option<(String, usize)>> {
    let Some(deferred) = deferred else {
        return export_analysis_bundle_for_track(track, usb_root, track_path, warnings, closer);
    };
    let Some(plan) = plan_analysis_bundle_for_track(track, usb_root, track_path, planned, warnings)
    else {
        return Ok(None);
    };
    let planned = (plan.relative(usb_root), plan.files());
    deferred.push(StickWrite::AnalysisBundle(plan));
    Ok(Some(planned))
}

/// The eDB part of `verify_export_outputs`: through the export's open
/// connection (with the playlist's id) or a fresh one, and with `assets`,
/// that the analysis and artwork files the export wrote are on the stick.
struct EdbCheck<'a> {
    conn: Option<(&'a rusqlite::Connection, i64)>,
    assets: bool,
}

/// That every track of `manifest` has its audio on the stick (an error
/// otherwise), with warnings for missing artwork and analysis files.
fn verify_exported_files(
    usb_root: &Path,
    manifest: &ExportManifest,
) -> BackendResult<Vec<WarningEntry>> {
    let mut warnings = Vec::<WarningEntry>::new();
    for track in &manifest.tracks {
        let media_path = resolve_usb_side_path(usb_root, &track.exported_path)
            .unwrap_or_else(|| PathBuf::from(&track.exported_path));
        if !media_path.is_file() {
            return Err(BackendError::Internal(format!(
                "export verification failed: media file missing for track '{}': {}",
                track.id,
                media_path.display()
            )));
        }

        if let Some(art) = track.artwork_path.as_deref() {
            let art_abs =
                resolve_usb_side_path(usb_root, art).unwrap_or_else(|| PathBuf::from(art));
            if !art_abs.is_file() {
                warnings.push(logging::log_text(
                    Level::Warn,
                    "export",
                    "export.verify-artwork-missing",
                    &tr::export_warning_artwork_missing_after(&track.id, art_abs.display()),
                ));
            }
        }

        if let Some(anlz) = track.waveform_path.as_deref() {
            let anlz_abs =
                resolve_usb_side_path(usb_root, anlz).unwrap_or_else(|| PathBuf::from(anlz));
            if !analysis_bundle_usable(usb_root, anlz) {
                warnings.push(logging::log_text(
                    Level::Warn,
                    "export",
                    "export.verify-analysis-missing",
                    &tr::export_warning_analysis_missing_after(&track.id, anlz_abs.display()),
                ));
            }
        }
    }
    Ok(warnings)
}

struct PlaylistRun {
    playlist: ExportPlaylistData,
    /// Its library folders, outermost first (see
    /// `playlist_tree::playlist_folder_rows`); empty at the top level.
    folders: Vec<crate::pdb_reader::PdbPlaylistTreeRow>,
    /// The playlist's `updated_at` before its tracks were read: an edit
    /// during the export changes it, and then the playlist isn't marked
    /// exported.
    updated_at: Option<String>,
    unplayable_tracks: Vec<ExportTrackData>,
    exported_tracks: usize,
    skipped_tracks: usize,
    exported_artworks: usize,
    exported_analysis_files: usize,
    manifest_tracks: Vec<ExportManifestTrack>,
    manifest: ExportManifest,
    owned_setting_key: String,
    current_owned: HashSet<String>,
    prunable: Vec<String>,
}

impl PlaylistRun {
    fn new(
        playlist: ExportPlaylistData,
        folders: Vec<crate::pdb_reader::PdbPlaylistTreeRow>,
        updated_at: Option<String>,
        unplayable_tracks: Vec<ExportTrackData>,
    ) -> Self {
        Self {
            playlist,
            folders,
            updated_at,
            unplayable_tracks,
            exported_tracks: 0,
            skipped_tracks: 0,
            exported_artworks: 0,
            exported_analysis_files: 0,
            manifest_tracks: Vec::new(),
            manifest: ExportManifest::default(),
            owned_setting_key: String::new(),
            current_owned: HashSet::new(),
            prunable: Vec::new(),
        }
    }
}

/// What one playlist's export did.
struct ExportedPlaylist {
    playlist_id: String,
    playlist_name: String,
    exported_tracks: usize,
    skipped_tracks: usize,
    exported_artworks: usize,
    exported_analysis_files: usize,
}

/// An export run's result: its playlists, in the order they were asked for.
struct ExportRun {
    playlists: Vec<ExportedPlaylist>,
    warnings: Vec<WarningEntry>,
}

/// The USB folder an export writes to, refused when it's missing or read-only.
fn export_target_usb_root(raw: Option<&str>) -> BackendResult<PathBuf> {
    let usb_root = resolve_usb_root(raw)?;
    if !usb_root.exists() || !usb_root.is_dir() {
        return Err(BackendError::NotFound(tr::export_error_usb_missing(
            usb_root.display(),
        )));
    }
    if !can_write_file_at(&usb_root) {
        // The status line's own text says it all.
        return Err(BackendError::ValidationWithDetails(
            tr::export_refused_read_only(),
            json!({
                "validationType": "usb_read_only",
                "statusText": tr::export_refused_read_only().render(),
            }),
        ));
    }
    Ok(usb_root)
}

fn export_sync_mode_text(options: &ExportToUsbOptions) -> Text {
    if options.prune_stale {
        tr::export_sync_mirror()
    } else {
        tr::export_sync_additive()
    }
}

/// Every track of `playlists` once: the first playlist whole, then each
/// next one's tracks no playlist before it has. What the space checks count.
fn merged_export_playlist<'a>(
    playlists: impl IntoIterator<Item = &'a ExportPlaylistData>,
) -> ExportPlaylistData {
    let mut merged: Option<ExportPlaylistData> = None;
    let mut seen = HashSet::<String>::new();
    for playlist in playlists {
        match merged.as_mut() {
            None => {
                seen.extend(playlist.tracks.iter().map(|t| t.file_path.clone()));
                merged = Some(playlist.clone());
            }
            Some(merged) => {
                let new_tracks = playlist
                    .tracks
                    .iter()
                    .filter(|track| !seen.contains(&track.file_path))
                    .cloned()
                    .collect::<Vec<_>>();
                seen.extend(playlist.tracks.iter().map(|t| t.file_path.clone()));
                merged.tracks.extend(new_tracks);
            }
        }
    }
    merged.unwrap_or_else(|| ExportPlaylistData {
        id: String::new(),
        name: String::new(),
        tracks: Vec::new(),
    })
}

fn ensure_usb_has_space_for_export(
    usb_root: &Path,
    media_root: &Path,
    playlist: &ExportPlaylistData,
    options: &ExportToUsbOptions,
    on_usb: &UsbTrackSizes,
    freed: u64,
) -> BackendResult<()> {
    let Some(available) =
        usb_mount_available_bytes(usb_root).map(|free| free.saturating_add(freed))
    else {
        return Ok(());
    };
    let estimate = estimate_export_new_bytes(usb_root, media_root, playlist, options, on_usb);
    let Some((required, available)) = export_space_shortfall(estimate, available) else {
        return Ok(());
    };
    Err(insufficient_space_error(
        usb_root, estimate, required, available,
    ))
}

fn insufficient_space_error(
    usb_root: &Path,
    estimate: u64,
    required: u64,
    available: u64,
) -> BackendError {
    let message =
        tr::export_refused_no_space(byte_size_precise(required), byte_size_precise(available));
    let status_text = message.render();
    BackendError::ValidationWithDetails(
        message,
        json!({
            "validationType": "insufficient_usb_space",
            "statusText": status_text,
            "estimatedCopyBytes": estimate,
            "headroomBytes": EXPORT_FREE_SPACE_HEADROOM_BYTES,
            "requiredBytes": required,
            "availableBytes": available,
            "usbRoot": usb_root.to_string_lossy(),
        }),
    )
}

/// The Event Log gets every refused track from the error's message; the status
/// line only has room for how many.
fn refused_formats_error(refused: Vec<String>) -> BackendError {
    BackendError::ValidationWithDetails(
        tr::export_error_formats(refused.len(), refused.join(", ")),
        json!({
            "validationType": "usb_audio_format_refused",
            "statusText": tr::export_refused_formats(refused.len()).render(),
            "tracks": refused,
        }),
    )
}

/// The key of `track`'s masterContentId (`track_export_identity`): its id
/// for its own file, `<id>:<format>` for a transcode. A track can be on a
/// stick both ways (its FLAC from an earlier export, its MP3 now), and each
/// is a USB track of its own.
fn export_identity_key(track: &ExportTrackData) -> std::borrow::Cow<'_, str> {
    match track.transcode_format {
        Some(format) => format!("{}:{format}", track.id).into(),
        None => track.id.as_str().into(),
    }
}

fn has_analysis_bundle(usb_root: &Path, track: &ExportTrackData) -> bool {
    track
        .waveform_peaks_path
        .as_deref()
        .map(|path| analysis_bundle_usable(usb_root, path))
        .unwrap_or(false)
}

fn has_required_analysis(usb_root: &Path, track: &ExportTrackData) -> bool {
    has_core_analysis(track) && has_analysis_bundle(usb_root, track)
}

fn ensure_playlist_tracks_analysis_ready(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
) -> BackendResult<()> {
    let total = playlist.tracks.len();
    let mut missing = 0usize;
    let mut missing_analysis_bundle = 0usize;
    for track in &playlist.tracks {
        if has_required_analysis(usb_root, track) {
            continue;
        }
        missing += 1;
        if has_core_analysis(track) && !has_analysis_bundle(usb_root, track) {
            missing_analysis_bundle += 1;
        }
    }
    if missing == 0 {
        return Ok(());
    }
    // Analyzed tracks whose analysis files aren't there (e.g. a USB-side path
    // the target stick doesn't hold): Analyze Missing Tracks skips them,
    // Reanalyze writes new files.
    let status_text = if missing_analysis_bundle == missing {
        tr::export_refused_analysis_files(missing, total)
    } else {
        tr::export_refused_not_analyzed(missing, total)
    }
    .render();
    Err(BackendError::ValidationWithDetails(
        tr::export_error_not_analyzed(missing, total),
        json!({
            "validationType": "missing_analysis",
            "statusText": status_text,
            "requiredFields": ["waveform", "bpm", "duration"],
            "requiredFiles": ["DAT", "EXT"],
            "missingTrackCount": missing,
            "missingAnalysisBundleCount": missing_analysis_bundle,
            "totalTrackCount": total,
        }),
    ))
}

/// Same normalization the frontend used to do client-side (trim + lowercase)
/// before this comparison moved to the backend -- kept distinct from
/// `crate::service::usb::text::canonicalize_playlist_name` (alnum-only, used for matching a
/// local playlist to its possibly-mangled eDB row), since that's a stricter
/// match than "is this the playlist a user would call the same name".
/// contentLink low 16 bits encode a format/version identifier that the DJ software
/// checks when deciding whether analysis is "new generation".
/// Reference fixtures use 0x000C0700 as baseline for newly exported
/// content, then bump by +0x10000 on re-export (handled elsewhere).
pub(crate) const APP_CONTENT_LINK_ID: i64 = 0x000C_0700;

pub(crate) fn normalize_playlist_name_for_compare(value: &str) -> String {
    value.trim().to_lowercase()
}

/// Whether reordering a local playlist's tracks would have no visible effect
/// on the next export: true when the export won't be a full mirror (i.e.
/// `prune_stale` is false, see `mirror_playlist_entries` below, which is the
/// same flag) *and* a same-named playlist already exists on the USB, since an
/// additive export never rewrites the order of entries already on the
/// device. Kept as one function -- alongside `mirror_playlist_entries` --
/// so the two can't silently drift apart.
///
/// The frontend mirrors this expression in
/// `vanilla-ui/components/shared/export_reorder_lock.mjs`
/// (`playlistLocksReorderOnExport`) so it can re-derive the lock immediately
/// when the user toggles the export mode, without a USB rescan. That copy is
/// optimistic between scans; this backend result is authoritative -- recomputed
/// on every `fetch_usb_playlists` / `run_usb_diagnostics`, and the export itself
/// enforces the same `prune_stale` flag via `mirror_playlist_entries` below.
pub(crate) fn playlist_locks_reorder_on_export(
    prune_stale: bool,
    same_name_exists_on_usb: bool,
) -> bool {
    !prune_stale && same_name_exists_on_usb
}

/// The playlists on the connected USB, for the export status: what the
/// export would write into. A top-level library playlist is matched by its
/// bare name in any folder (as export matches it), one in library folders by
/// its whole folder path. Both normalized via
/// `normalize_playlist_name_for_compare`.
#[derive(Debug, Default)]
pub(crate) struct UsbPlaylistNames {
    names: HashSet<String>,
    paths: HashSet<String>,
}

impl UsbPlaylistNames {
    /// Whether the library playlist `name` in `folder_path` ("Sets / Friday",
    /// none at the top level) is on the USB.
    pub(crate) fn contains(&self, name: &str, folder_path: Option<&str>) -> bool {
        match folder_path.filter(|path| !path.is_empty()) {
            None => self
                .names
                .contains(&normalize_playlist_name_for_compare(name)),
            Some(path) => self
                .paths
                .contains(&normalize_playlist_name_for_compare(&format!(
                    "{path} / {name}"
                ))),
        }
    }

    /// How many playlists the USB holds, one per folder path.
    pub(crate) fn len(&self) -> usize {
        self.paths.len()
    }
}

#[cfg(test)]
impl UsbPlaylistNames {
    /// A USB holding top-level playlists named `names`.
    fn top_level(names: &[&str]) -> Self {
        usb_playlist_names_for_export_compare(
            None,
            names
                .iter()
                .map(|name| crate::pdb_reader::PlaylistPath::top_level(name.to_string())),
        )
    }
}

/// [`UsbPlaylistNames`] from the PDB's playlist tree and the eDB's playlists
/// (`edb_playlist_paths`). Single source for `fetch_usb_playlists` and
/// `run_usb_diagnostics`.
pub(crate) fn usb_playlist_names_for_export_compare(
    parsed: Option<&crate::pdb_reader::ParsedPdb>,
    edb_playlist_paths: impl IntoIterator<Item = crate::pdb_reader::PlaylistPath>,
) -> UsbPlaylistNames {
    let mut found = UsbPlaylistNames::default();
    let mut add = |path: crate::pdb_reader::PlaylistPath| {
        found
            .names
            .insert(normalize_playlist_name_for_compare(&path.name));
        found
            .paths
            .insert(normalize_playlist_name_for_compare(&path.display()));
    };
    if let Some(parsed) = parsed {
        let tree = crate::pdb_reader::PlaylistTree::new(&parsed.playlist_tree);
        for node in parsed.playlist_tree.iter().filter(|node| !node.is_folder) {
            add(tree.path(node));
        }
    }
    for path in edb_playlist_paths {
        add(path);
    }
    found
}

/// The trailing directory name of a USB root path (the "USB_TRY" in
/// `/media/user/USB_TRY`), for the export button label. Handles both `/` and
/// `\` separators and trailing slashes; `None` for an empty path or a bare
/// root like `/`. Replaces the frontend's own `usbRoot.split(...).pop()`.
pub(crate) fn usb_root_last_segment(usb_root: &str) -> Option<String> {
    let trimmed = usb_root.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
}

/// How the export button names the connected drive: its name (the on-drive
/// marker the app writes when a drive is named), else the root's trailing
/// directory name.
pub(crate) fn usb_drive_label(usb_root: &str) -> Option<String> {
    super::usb::identity::drive_name(std::path::Path::new(usb_root.trim()))
        .or_else(|| usb_root_last_segment(usb_root))
}

/// The export button's label for one playlist when a valid USB is selected.
/// `locks_reorder` true means the next export is an additive append onto a
/// same-named USB playlist rather than a fresh write.
fn export_button_text(locks_reorder: bool, playlist_name: &str, usb_dir: Option<&str>) -> String {
    match (locks_reorder, usb_dir) {
        (true, Some(dir)) => tr::export_button_append(playlist_name, dir),
        (true, None) => tr::export_button_append_no_dir(playlist_name),
        (false, Some(dir)) => tr::export_button(dir),
        (false, None) => tr::ui_playlist_export(),
    }
    .render()
}

/// Tooltip paired with `export_button_text`.
fn export_button_title(locks_reorder: bool, playlist_name: &str) -> String {
    if locks_reorder {
        tr::export_button_append_tooltip(playlist_name)
    } else {
        tr::export_button_tooltip()
    }
    .render()
}

/// Join every local playlist against the set of playlist names already known
/// to exist on the connected USB (already normalized via
/// `normalize_playlist_name_for_compare`), computed once server-side so the
/// frontend never re-derives this from raw state. `usb_root` is the connected
/// drive's path (if any), used only to name the drive in the export button
/// label (see `usb_drive_label`).
pub(crate) fn compute_playlist_usb_export_status(
    local_playlists: &[Playlist],
    usb_playlist_names: &UsbPlaylistNames,
    prune_stale: bool,
    usb_root: Option<&str>,
) -> Vec<PlaylistUsbExportStatus> {
    let usb_dir = usb_root.and_then(usb_drive_label);
    local_playlists
        .iter()
        .map(|playlist| {
            let same_name_exists_on_usb =
                usb_playlist_names.contains(&playlist.name, playlist.folder_path.as_deref());
            let locks_reorder =
                playlist_locks_reorder_on_export(prune_stale, same_name_exists_on_usb);
            let (export_button_text, export_button_title) = if usb_root.is_some() {
                (
                    export_button_text(locks_reorder, &playlist.name, usb_dir.as_deref()),
                    export_button_title(locks_reorder, &playlist.name),
                )
            } else {
                (
                    tr::export_button_no_usb().render(),
                    tr::export_button_no_usb_tooltip().render(),
                )
            };
            let marked = if usb_root.is_some() {
                same_name_exists_on_usb.then(tr::export_mark_on_usb)
            } else {
                playlist
                    .last_exported_at
                    .is_some()
                    .then(tr::export_mark_exported)
            };
            let export_status_text = if usb_root.is_some() {
                let on_usb = if same_name_exists_on_usb {
                    tr::playlist_export_on_usb()
                } else {
                    tr::playlist_export_not_on_usb()
                };
                match super::playlists::last_export_text(playlist) {
                    Some(last) => tr::playlist_export_usb_and_last(on_usb, last).render(),
                    None => on_usb.render(),
                }
            } else {
                super::playlists::export_status_text(playlist)
            };
            PlaylistUsbExportStatus {
                playlist_id: playlist.id.clone(),
                playlist_name: playlist.name.clone(),
                usb_selected: usb_root.is_some(),
                same_name_exists_on_usb,
                locks_reorder,
                mark_label: marked.map(|text| text.render()),
                export_button_text,
                export_button_title,
                reorder_lock_tooltip: locks_reorder
                    .then(|| tr::playlist_reorder_lock_tooltip(&playlist.name).render()),
                export_status_text,
            }
        })
        .collect()
}

/// A folder's status from its playlists' (at any depth): none on the stick,
/// all of them (up to date or some changed), or some.
fn batch_export_folder_status(
    statuses: impl IntoIterator<Item = BatchExportStatus>,
) -> BatchExportFolderStatus {
    let (mut on_stick, mut changed, mut new) = (false, false, false);
    for status in statuses {
        match status {
            BatchExportStatus::New => new = true,
            BatchExportStatus::OnStick => on_stick = true,
            BatchExportStatus::OnStickChanged => changed = true,
        }
    }
    match (new, on_stick || changed) {
        (true, true) => BatchExportFolderStatus::Partly,
        (true, false) | (false, false) => BatchExportFolderStatus::New,
        (false, true) if changed => BatchExportFolderStatus::OnStickChanged,
        (false, true) => BatchExportFolderStatus::OnStick,
    }
}

/// The status of each folder row of the Export playlists page's `tree`.
fn batch_export_folder_rows(
    tree: &[crate::models::PlaylistListRow],
    rows: &[BatchExportRow],
) -> Vec<BatchExportFolderRow> {
    let by_id: HashMap<&str, BatchExportStatus> = rows
        .iter()
        .map(|row| (row.playlist_id.as_str(), row.status))
        .collect();
    tree.iter()
        .filter(|entry| entry.kind == crate::models::PlaylistTreeKind::Folder)
        .map(|folder| {
            let statuses: Vec<BatchExportStatus> = folder
                .playlist_ids
                .iter()
                .filter_map(|id| by_id.get(id.as_str()).copied())
                .collect();
            let status = batch_export_folder_status(statuses.iter().copied());
            let status_text = match status {
                BatchExportFolderStatus::New => tr::batch_export_status_new(),
                BatchExportFolderStatus::OnStick => tr::batch_export_status_on_stick(),
                BatchExportFolderStatus::OnStickChanged => tr::batch_export_status_changed(),
                BatchExportFolderStatus::Partly => tr::batch_export_folder_status_partly(
                    statuses
                        .iter()
                        .filter(|status| **status != BatchExportStatus::New)
                        .count(),
                    statuses.len(),
                ),
            }
            .render();
            BatchExportFolderRow {
                folder_id: folder.id.clone(),
                status,
                status_text,
            }
        })
        .collect()
}

impl BackendService {
    /// The playlist heading's export estimate, asked for on its own after the
    /// track list is shown so it never holds the list up. Best effort: an
    /// estimate that can't be made (no staged PDB yet, unknown playlist) is
    /// `None`, not an error.
    pub fn get_playlist_export_space(
        &self,
        req: GetPlaylistExportSpaceRequest,
    ) -> BackendResult<GetPlaylistExportSpaceData> {
        let usb_root = req.usb_root.trim();
        let export_space = (!usb_root.is_empty())
            .then(|| {
                self.playlists_export_space(
                    std::slice::from_ref(&req.playlist_id),
                    Path::new(usb_root),
                    false,
                )
            })
            .and_then(Result::ok);
        Ok(GetPlaylistExportSpaceData { export_space })
    }

    /// [`Self::get_playlist_export_space`] for the playlists chosen on the
    /// Export playlists page, a track in several of them counted once.
    pub fn get_playlists_export_space(
        &self,
        req: GetPlaylistsExportSpaceRequest,
    ) -> BackendResult<GetPlaylistExportSpaceData> {
        let usb_root = req.usb_root.trim();
        let export_space = (!usb_root.is_empty() && !req.playlist_ids.is_empty())
            .then(|| self.playlists_export_space(&req.playlist_ids, Path::new(usb_root), req.purge))
            .and_then(Result::ok);
        Ok(GetPlaylistExportSpaceData { export_space })
    }

    /// The Export playlists page: every playlist in the app's order, with
    /// whether the stick has it and why it can't be exported, if it can't.
    pub fn get_batch_export_overview(
        &self,
        req: crate::models::GetBatchExportOverviewRequest,
    ) -> BackendResult<BatchExportOverviewData> {
        let usb_root = export_target_usb_root(req.usb_root.as_deref())?;
        let rows = self.batch_export_rows(&usb_root)?;
        let conn = self.db.connect()?;
        let prune_stale = export_prune_stale_setting(&conn)?;
        let playlist_ids: Vec<&str> = rows.iter().map(|row| row.playlist_id.as_str()).collect();
        let unanalyzed_count = self
            .collect_playlists_unanalyzed_track_ids(&conn, &playlist_ids, "")?
            .len();
        let tree = super::playlist_tree::playlist_list_rows(&conn, &playlist_ids)?;
        let folders = batch_export_folder_rows(&tree, &rows);
        Ok(BatchExportOverviewData {
            tree,
            folders,
            unanalyzed_count,
            analyze_missing_label: tr::playlist_analyze_missing(unanalyzed_count).render(),
            analyze_missing_tooltip: tr::batch_export_analyze_missing_tooltip().render(),
            rows,
            usb_name: usb_drive_label(&usb_root.to_string_lossy()).unwrap_or_default(),
            force_track_order_available: !prune_stale,
            force_track_order_tooltip: if prune_stale {
                tr::batch_export_force_track_order_mirror_tooltip()
            } else {
                tr::batch_export_force_track_order_tooltip()
            }
            .render(),
        })
    }

    pub(crate) fn batch_export_rows(&self, usb_root: &Path) -> BackendResult<Vec<BatchExportRow>> {
        let playlists = self.list_playlists()?.items;
        let usb_playlist_names = self.usb_playlist_names(usb_root);
        let usb_root_text = usb_root.to_string_lossy().to_string();
        let formats = super::usb::identity::read_usb_audio_formats(usb_root);
        // A USB without a PDB yet holds no tracks.
        let on_usb = self.usb_track_sizes(usb_root).unwrap_or_default();
        let conn = self.db.connect()?;
        let mut rows = Vec::with_capacity(playlists.len());
        for playlist in &playlists {
            let mut data = self.load_playlist_for_export(&playlist.id)?;
            let track_count = data.tracks.len();
            let duration_ms = data
                .tracks
                .iter()
                .filter_map(|t| t.duration_ms)
                .sum::<u64>();
            let size_bytes = data
                .tracks
                .iter()
                .filter_map(|t| t.file_size_bytes)
                .map(|bytes| u64::try_from(bytes).unwrap_or(0))
                .sum::<u64>();
            // When, and to which drive: its name then, else its folder's.
            let last_exported_text = match playlist
                .last_exported_at
                .as_deref()
                .filter(|at| !at.trim().is_empty())
            {
                None => tr::batch_export_never(),
                Some(at) => {
                    let date = crate::utils::local_date_time(at);
                    let drive = playlist
                        .last_exported_usb_name
                        .clone()
                        .filter(|name| !name.trim().is_empty())
                        .or_else(|| {
                            playlist
                                .last_exported_usb_root
                                .as_deref()
                                .and_then(usb_drive_label)
                        });
                    match drive {
                        Some(drive) => tr::batch_export_last_exported(date, drive),
                        None => tr::batch_export_last_exported_no_drive(date),
                    }
                }
            }
            .render();
            let on_stick =
                usb_playlist_names.contains(&playlist.name, playlist.folder_path.as_deref());
            let status = if !on_stick {
                BatchExportStatus::New
            } else if playlist.last_exported_at.is_some()
                && playlist.last_exported_usb_root.as_deref() == Some(usb_root_text.as_str())
            {
                BatchExportStatus::OnStick
            } else {
                BatchExportStatus::OnStickChanged
            };
            let status_text = match status {
                BatchExportStatus::New => tr::batch_export_status_new(),
                BatchExportStatus::OnStick => tr::batch_export_status_on_stick(),
                BatchExportStatus::OnStickChanged => tr::batch_export_status_changed(),
            }
            .render();
            let mut needs_analysis = false;
            let disabled_reason = if data.tracks.is_empty() {
                Some(tr::batch_export_reason_empty())
            } else {
                split_off_unplayable_tracks(&mut data, &formats);
                if data.tracks.is_empty() {
                    Some(tr::batch_export_reason_none_playable())
                } else if !super::export_blocking_missing_source_roots(
                    &conn,
                    data.tracks.iter().map(|track| track.file_path.as_str()),
                )?
                .is_empty()
                {
                    Some(tr::batch_export_reason_source_missing())
                } else if ensure_playlist_tracks_analysis_ready(usb_root, &data).is_err() {
                    needs_analysis = true;
                    Some(tr::batch_export_reason_not_analyzed())
                } else if plan_export_files(&conn, &data.tracks, &formats, SourceFacts::Recorded)?
                    .iter()
                    .any(|file| matches!(file, ExportFile::Refused(_)))
                {
                    Some(tr::batch_export_reason_formats())
                } else {
                    None
                }
            }
            .map(|text| text.render());
            // What exporting it alone would copy: its playable tracks the
            // stick lacks.
            let copy = estimate_playlist_copy(usb_root, &data, &on_usb);
            let copy_text = if copy.tracks == 0 {
                tr::batch_export_copy_none()
            } else {
                tr::batch_export_copy(copy.tracks, byte_size(copy.bytes))
            }
            .render();
            rows.push(BatchExportRow {
                needs_analysis,
                playlist_id: playlist.id.clone(),
                name: playlist.name.clone(),
                track_count,
                duration_text: if duration_ms > 0 {
                    crate::utils::duration_text(duration_ms)
                } else {
                    String::new()
                },
                size_text: byte_size(size_bytes).render(),
                copy_text,
                last_exported_text,
                status,
                status_text,
                disabled_reason,
            });
        }
        Ok(rows)
    }

    /// The playlist heading's export estimate (see `estimate_playlist_copy`)
    /// against the USB's free space, and its tracks in formats the USB's
    /// USB audio formats don't allow. With `purge`, what the purge deletes
    /// counts as free space, and the answer carries its confirmation.
    pub(crate) fn playlists_export_space(
        &self,
        playlist_ids: &[String],
        usb_root: &Path,
        purge: bool,
    ) -> BackendResult<PlaylistExportSpace> {
        let loaded = playlist_ids
            .iter()
            .map(|id| self.load_playlist_for_export(id))
            .collect::<BackendResult<Vec<_>>>()?;
        let mut playlist = merged_export_playlist(&loaded);
        let list_track_count = playlist.tracks.len();
        let conn = self.db.connect()?;
        let formats = super::usb::identity::read_usb_audio_formats(usb_root);
        split_off_unplayable_tracks(&mut playlist, &formats);
        let plan = plan_export_files(&conn, &playlist.tracks, &formats, SourceFacts::Recorded)?;
        // Sized as the files export will copy: a transcode by its own size,
        // one still to make by an estimate.
        let mut convert = Vec::new();
        let mut refused = Vec::new();
        for (track, file) in playlist.tracks.iter_mut().zip(&plan) {
            match file {
                ExportFile::Source => {}
                ExportFile::Transcode(file) => use_transcode(track, file),
                ExportFile::Make(format) => {
                    track.file_size_bytes =
                        i64::try_from(estimated_transcode_bytes(track, *format)).ok();
                    convert.push(format.label().to_string());
                }
                ExportFile::Refused(format) => refused.push(format.label().to_string()),
            }
        }
        let on_usb = self.usb_track_sizes(usb_root)?;
        let estimate = estimate_playlist_copy(usb_root, &playlist, &on_usb);
        let purge = if purge {
            let playlists = self.list_playlists()?.items;
            let chosen = playlists
                .iter()
                .filter(|item| playlist_ids.contains(&item.id))
                .collect::<Vec<_>>();
            let summary = self.purge_summary(usb_root, &chosen, &playlist.tracks)?;
            Some((chosen.len(), summary))
        } else {
            None
        };
        let available_bytes = usb_mount_available_bytes(usb_root);
        let freed = purge.as_ref().map_or(0, |(_, summary)| summary.bytes);
        let fits = available_bytes.is_none_or(|available| {
            export_space_shortfall(estimate.bytes, available.saturating_add(freed)).is_none()
        });
        let (format_notice, format_notice_blocks) = format_notice(&convert, &refused);
        let mut summary_text = export_space_text(
            estimate.tracks,
            list_track_count,
            estimate.bytes,
            available_bytes,
            fits,
        );
        // Counted against the database the stick has; the export rebuilds
        // the other one first.
        if let Some(missing) = staging::UsbDatabases::present(usb_root)
            .ok()
            .flatten()
            .and_then(|databases| databases.missing())
        {
            summary_text.push_str(" · ");
            summary_text.push_str(&tr::export_space_creates_database(missing.label()).render());
        }
        Ok(PlaylistExportSpace {
            bytes_to_copy: estimate.bytes,
            tracks_to_copy: estimate.tracks,
            available_bytes,
            fits,
            summary_text,
            format_notice,
            format_notice_blocks,
            purge_confirm_text: purge.map(|(chosen, summary)| {
                super::export_purge::purge_confirm_text(
                    usb_root,
                    &usb_drive_label(&usb_root.to_string_lossy()).unwrap_or_default(),
                    chosen,
                    &summary,
                )
            }),
        })
    }

    pub fn export_to_usb(&self, req: ExportToUsbRequest) -> BackendResult<ExportToUsbData> {
        self.export_to_usb_with_progress(req, |_, _, _| {})
    }

    /// The playlists as they are, with their export status against the selected USB: what
    /// `list_playlists` answers, and every command that changes the playlists.
    pub fn playlists_state(&self) -> BackendResult<crate::models::PlaylistsState> {
        let usb_root = self.selected_usb_root();
        let listed = self.list_playlists()?;
        let playlists = listed.items;
        let conn = self.db.connect()?;
        let prune_stale = export_prune_stale_setting(&conn)?;
        let usb_playlist_names = usb_root
            .as_deref()
            .map(|root| self.usb_playlist_names(root))
            .unwrap_or_default();
        let playlist_usb_export_status = compute_playlist_usb_export_status(
            &playlists,
            &usb_playlist_names,
            prune_stale,
            usb_root
                .as_deref()
                .map(|root| root.to_string_lossy())
                .as_deref(),
        );
        Ok(crate::models::PlaylistsState {
            playlists,
            folders: listed.folders,
            sidebar: listed.sidebar,
            playlist_usb_export_status,
        })
    }

    pub fn export_to_usb_with_progress<F>(
        &self,
        req: ExportToUsbRequest,
        mut on_progress: F,
    ) -> BackendResult<ExportToUsbData>
    where
        F: crate::progress::ProgressFn,
    {
        let playlist_id = req.playlist_id.trim().to_string();
        if playlist_id.is_empty() {
            return Err(BackendError::Internal(
                "playlistId must not be empty".to_string(),
            ));
        }
        // One export at a time, and none while a USB track save is running:
        // each read-modify-writes the same staged PDB/eDB. Refused rather
        // than queued, so a second click never starts a surprise export later.
        let usb_write_guard = self
            .try_lock_usb_writes()
            .ok_or_else(|| BackendError::Validation(tr::export_error_busy()))?;
        let usb_root = export_target_usb_root(req.usb_root.as_deref())?;
        let options = req.options.unwrap_or_default();
        if let Some(sort) = req.sort
            && !self.playlist_sort_locked(&playlist_id, Some(&usb_root), options.prune_stale)?
        {
            self.save_playlist_track_order(crate::models::ReorderPlaylistTracksRequest {
                playlist_id: playlist_id.clone(),
                ordered_track_ids: Vec::new(),
                sort_by: Some(sort.sort_by),
                sort_dir: sort.sort_dir,
                move_track_id: None,
                before_track_id: None,
            })?;
        }
        let mut run = self.run_export(
            &usb_write_guard,
            &usb_root,
            &[playlist_id],
            &options,
            ExportLayout::SINGLE,
            &mut on_progress,
        )?;
        let exported = run
            .playlists
            .pop()
            .ok_or_else(|| BackendError::Internal("export produced no result".to_string()))?;
        let warning_count = logging::count_warnings(&run.warnings);
        let status_text = tr::export_complete(
            &exported.playlist_name,
            exported.exported_tracks,
            exported.skipped_tracks,
            export_sync_mode_text(&options),
        )
        .render();
        Ok(ExportToUsbData {
            job_id: String::new(),
            playlist_id: exported.playlist_id,
            playlist_name: exported.playlist_name,
            usb_root: usb_root.to_string_lossy().to_string(),
            exported_tracks: exported.exported_tracks,
            skipped_tracks: exported.skipped_tracks,
            exported_artworks: exported.exported_artworks,
            exported_analysis_files: exported.exported_analysis_files,
            status_text,
            warning_text: warning_text(warning_count),
            warnings: run.warnings,
        })
    }

    /// Exports the chosen playlists as one job: one backup, one write of each
    /// stick database, one Engine DJ rebuild. The databases change for all of
    /// them or for none.
    pub fn export_playlists_to_usb_with_progress<F>(
        &self,
        req: ExportPlaylistsToUsbRequest,
        mut on_progress: F,
    ) -> BackendResult<ExportPlaylistsToUsbData>
    where
        F: crate::progress::ProgressFn,
    {
        let usb_write_guard = self
            .try_lock_usb_writes()
            .ok_or_else(|| BackendError::Validation(tr::export_error_busy()))?;
        let usb_root = export_target_usb_root(req.usb_root.as_deref())?;
        let options = req.options.unwrap_or_default();
        let wanted = req
            .playlist_ids
            .iter()
            .map(|id| id.trim())
            .collect::<HashSet<_>>();
        let rows = self.batch_export_rows(&usb_root)?;
        // In the app's order, whatever order they were asked in.
        let selected = rows
            .iter()
            .filter(|row| wanted.contains(row.playlist_id.as_str()))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Err(BackendError::Validation(
                tr::batch_export_error_none_selected(),
            ));
        }
        if let Some(row) = selected.iter().find(|row| row.disabled_reason.is_some()) {
            return Err(BackendError::Validation(
                tr::batch_export_error_not_exportable(
                    &row.name,
                    row.disabled_reason.clone().unwrap_or_default(),
                ),
            ));
        }
        if req.force_playlist_order
            && rows.iter().any(|row| {
                row.disabled_reason.is_none() && !wanted.contains(row.playlist_id.as_str())
            })
        {
            return Err(BackendError::Validation(
                tr::batch_export_error_order_needs_all(),
            ));
        }
        // Written last one first: a playlist that goes first goes on top of
        // the ones written before it, so the first one ends up on top.
        let ids = selected
            .iter()
            .rev()
            .map(|row| row.playlist_id.clone())
            .collect::<Vec<_>>();
        let layout = ExportLayout {
            placement: if req.force_playlist_order {
                PlaylistPlacement::MoveToFront
            } else {
                PlaylistPlacement::KeepExisting
            },
            force_track_order: req.force_track_order,
            purge: req.purge,
        };
        let run = self.run_export(
            &usb_write_guard,
            &usb_root,
            &ids,
            &options,
            layout,
            &mut on_progress,
        )?;
        let exported_tracks = run.playlists.iter().map(|p| p.exported_tracks).sum();
        let skipped_tracks = run.playlists.iter().map(|p| p.skipped_tracks).sum();
        let warning_count = logging::count_warnings(&run.warnings);
        let status_text = tr::batch_export_complete(
            run.playlists.len(),
            exported_tracks,
            skipped_tracks,
            if req.purge {
                tr::export_sync_purge()
            } else {
                export_sync_mode_text(&options)
            },
        )
        .render();
        Ok(ExportPlaylistsToUsbData {
            usb_root: usb_root.to_string_lossy().to_string(),
            exported_playlists: run.playlists.len(),
            exported_tracks,
            skipped_tracks,
            status_text,
            warning_text: warning_text(warning_count),
            warnings: run.warnings,
        })
    }

    /// The export of `playlist_ids` to `usb_root`, in that order, under the
    /// held USB write lock. Every playlist is checked before anything is
    /// copied; the stick's databases are written once, for all of them.
    fn run_export<F>(
        &self,
        usb_write_guard: &staging::UsbWriteGuard<'_>,
        usb_root: &Path,
        playlist_ids: &[String],
        options: &ExportToUsbOptions,
        layout: ExportLayout,
        on_progress: &mut F,
    ) -> BackendResult<ExportRun>
    where
        F: crate::progress::ProgressFn,
    {
        let usb_root = usb_root.to_path_buf();
        let options = options.clone();
        let export_dry_run = std::env::var("USB_EXPORT_DRY_RUN")
            .ok()
            .map(|v| {
                let n = v.trim().to_ascii_lowercase();
                n == "1" || n == "true" || n == "yes" || n == "on"
            })
            .unwrap_or(false);
        let mut runs = Vec::<PlaylistRun>::with_capacity(playlist_ids.len());
        let formats = super::usb::identity::read_usb_audio_formats(&usb_root);
        for playlist_id in playlist_ids {
            // Read before the tracks, so an edit in between counts as one.
            let updated_at = self
                .db
                .connect()?
                .query_row(
                    "SELECT updated_at FROM playlists WHERE id = ?1",
                    params![playlist_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten();
            let mut playlist = self.load_playlist_for_export(playlist_id)?;
            if playlist.tracks.is_empty() {
                return Err(BackendError::Validation(tr::export_error_no_tracks()));
            }
            let unplayable_tracks = split_off_unplayable_tracks(&mut playlist, &formats);
            if playlist.tracks.is_empty() {
                return Err(BackendError::Validation(tr::export_error_none_playable()));
            }
            let folders =
                super::playlist_tree::playlist_folder_rows(&*self.db.connect()?, playlist_id)?;
            runs.push(PlaylistRun::new(
                playlist,
                folders,
                updated_at,
                unplayable_tracks,
            ));
        }

        let blocking_missing_roots = {
            let conn = self.db.connect()?;
            super::export_blocking_missing_source_roots(
                &conn,
                runs.iter()
                    .flat_map(|run| run.playlist.tracks.iter())
                    .map(|track| track.file_path.as_str()),
            )?
        };
        if let Some(missing_root) = blocking_missing_roots.first() {
            return Err(BackendError::ValidationWithDetails(
                tr::export_error_source_missing(missing_root),
                json!({
                    "validationType": "source_root_missing",
                    "statusText": tr::export_error_source_missing(missing_root).render(),
                    "missingRoots": blocking_missing_roots,
                }),
            ));
        }

        let media_root = usb_root.join("Contents");
        std::fs::create_dir_all(&media_root)?;

        let total_steps = runs
            .iter()
            .map(|run| run.playlist.tracks.len())
            .sum::<usize>()
            + 1;
        on_progress(0, total_steps, &tr::export_progress_preparing().render());

        let mut warnings = Vec::<WarningEntry>::new();
        for run in &runs {
            for track in &run.unplayable_tracks {
                warnings.push(logging::log_text(
                    Level::Warn,
                    "export",
                    "export.unplayable-format",
                    &tr::export_warning_unplayable_format(&track.file_path),
                ));
            }
            ensure_playlist_tracks_analysis_ready(&usb_root, &run.playlist)?;
        }
        for run in &mut runs {
            // A track whose transcode couldn't be made is left off, like one
            // whose file is missing.
            let (skipped, unplayable) = self.use_transcodes_for_export(
                &usb_root,
                &mut run.playlist,
                &mut warnings,
                on_progress,
            )?;
            run.skipped_tracks = skipped;
            run.unplayable_tracks.extend(unplayable);
            if run.playlist.tracks.is_empty() {
                return Err(BackendError::Validation(tr::export_error_none_convertible()));
            }
        }
        if !export_dry_run {
            // A USB without a PDB yet holds no tracks.
            let on_usb = self.usb_track_sizes(&usb_root).unwrap_or_default();
            let all_tracks = merged_export_playlist(runs.iter().map(|run| &run.playlist));
            // What a purge deletes is room for the export.
            let freed = if layout.purge {
                let facts = UsbTrackFacts::read(
                    crate::service::usb::cache::parse_staged_pdb(&usb_root)
                        .ok()
                        .as_ref(),
                    open_edb_from_usb_root(&usb_root, &mut Vec::new()).as_ref(),
                );
                let sources = super::export_purge::SourceFoldersOnStick::read(
                    &*self.db.connect()?,
                    &usb_root,
                )?;
                super::export_purge::tracks_purged(&usb_root, &facts, &all_tracks.tracks, &sources)
                    .1
            } else {
                0
            };
            ensure_usb_has_space_for_export(
                &usb_root,
                &media_root,
                &all_tracks,
                &options,
                &on_usb,
                freed,
            )?;
        }
        let local_conn = self.db.connect()?;
        Self::ensure_track_export_identity_schema(&local_conn)?;
        let app_master_db_id = Self::ensure_local_u32_setting(
            &local_conn,
            SETTING_EXPORT_MASTER_DB_ID,
            "master-db-id",
        )?;
        let app_content_link_id = APP_CONTENT_LINK_ID;

        // Open the eDB once here and reuse it below for the write + verify
        // steps too, instead of each independently re-staging/re-opening it
        // (SQLCipher key negotiation is the expensive part).
        let edb_read_conn = open_edb_from_usb_root(&usb_root, &mut warnings);
        let mut existing_analysis_by_path =
            load_existing_analysis_paths_by_pdb_track_path(&usb_root);
        let existing_analysis_by_content_path = match edb_read_conn.as_ref() {
            Some(conn) => load_existing_analysis_paths_by_content_path_with_conn(conn),
            None => load_existing_analysis_paths_by_content_path(&usb_root, &mut warnings),
        };
        for (path_key, analysis_path) in existing_analysis_by_content_path {
            existing_analysis_by_path
                .entry(path_key)
                .or_insert(analysis_path);
        }
        // What both USB databases say about the tracks already on it (see
        // `UsbTrackFacts`): the names they hold, each row's identity, and a
        // coarse content-fingerprint lookup (file size + normalized
        // title/artist) used as a fallback when a track's source file isn't
        // itself already inside this USB's Contents tree, but the same content
        // already is -- under a path this app didn't write.
        let usb_tracks = UsbTrackFacts::read(
            crate::service::usb::cache::parse_staged_pdb(&usb_root)
                .ok()
                .as_ref(),
            edb_read_conn.as_ref(),
        );

        // Tracks the on-disk target path each track in *this run* resolves
        // to, so distinct tracks whose (artist, album)-truncated file name
        // collides (e.g. several tracks from the same artist/release, where
        // the differentiating title falls past CONTENT_FILENAME_MAX_LEN) get
        // disambiguated instead of silently overwriting each other's audio
        // and merging into one eDB/PDB row. Keyed by the *claimed* target
        // path, valued by the claiming track's content fingerprint so a
        // later collision against the *same* track (not just the same path)
        // can reuse it rather than minting a new suffix.
        let mut claimed_media_targets = HashMap::<PathBuf, Option<ContentFingerprint>>::new();
        // Written files close off-thread; see `deferred_close`.
        let closer = FileCloser::new();
        let playlist_count = runs.len();
        // A purge writes nothing to the stick until its databases are
        // committed and the files they don't use are deleted, so the copy
        // has the room the purge frees.
        let defer_writes = layout.purge && !export_dry_run;
        let mut pending = Vec::<PendingTrackWrites>::new();
        let mut planned_bundles = HashMap::<PathBuf, String>::new();
        let mut done = 0usize;
        // Audio copied to the stick, across every playlist of the run.
        let mut copy_speed = crate::progress::SpeedMeter::new();

        for (run_idx, run) in runs.iter_mut().enumerate() {
            let mut exported_tracks = 0usize;
            let mut skipped_tracks = run.skipped_tracks;
            let mut exported_artworks = 0usize;
            let mut exported_analysis_files = 0usize;
            let mut manifest_tracks = Vec::<ExportManifestTrack>::new();
            for (idx, track) in run.playlist.tracks.iter().enumerate() {
                done += 1;
                let message = |mb_per_s: Option<f64>| {
                    copy_progress_message(
                        &track.file_name,
                        &run.playlist.name,
                        (idx + 1, run.playlist.tracks.len()),
                        (run_idx + 1, playlist_count),
                        mb_per_s,
                    )
                };
                if !defer_writes {
                    on_progress(done, total_steps, &message(copy_speed.mb_per_s()));
                }
                let mut writes = Vec::<StickWrite>::new();

                let source = PathBuf::from(&track.file_path);
                if !source.is_file() {
                    skipped_tracks += 1;
                    warnings.push(logging::log_text(
                        Level::Warn,
                        "export",
                        "export.missing-source-file",
                        &tr::export_warning_source_missing(source.display()),
                    ));
                    continue;
                }

                let extension = crate::audio_format::export_extension(&source);
                let this_fingerprint =
                    content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist);
                let target = resolve_collision_free_media_target(
                    &mut claimed_media_targets,
                    &usb_tracks.by_path,
                    &media_root,
                    &source,
                    &track.artist,
                    track.album.as_deref(),
                    &track.title,
                    &extension,
                    track
                        .file_size_bytes
                        .and_then(|size| u32::try_from(size).ok()),
                    this_fingerprint.clone(),
                );
                let computed_target_relative = usb_relative_path(&usb_root, &target);
                let existing_exported_path = existing_usb_relative_file(&usb_root, &source)
                    .filter(|rel| rel.starts_with("/Contents/"))
                    .or_else(|| {
                        // The source file itself isn't inside this USB's Contents tree, but
                        // the same track may already be physically present under a path we
                        // didn't write. Match on content fingerprint so re-exporting it reuses
                        // the existing row/media/artwork instead of minting a duplicate. Skip
                        // this when the candidate is the same path this run would compute
                        // anyway (e.g. a stable re-export of a track this app itself placed
                        // there before) — that's not a foreign path, and treating it as one
                        // would wrongly mark the file as not-owned and make it look stale to
                        // prune_stale on the next export.
                        let fingerprint = content_fingerprint_key(
                            track.file_size_bytes,
                            &track.title,
                            &track.artist,
                        )?;
                        let candidate = usb_tracks.path_for_fingerprint(&fingerprint)?;
                        if !same_format_extension(&source.to_string_lossy(), candidate) {
                            return None;
                        }
                        if computed_target_relative
                            .as_deref()
                            .map(canonicalize_track_path_identity)
                            == Some(canonicalize_track_path_identity(candidate))
                        {
                            return None;
                        }
                        existing_usb_relative_if_present(&usb_root, candidate)
                    });
                let owns_exported_media = existing_exported_path.is_none();
                let wav = AudioFormat::from_extension(&extension) == Some(AudioFormat::Wav);
                if defer_writes && owns_exported_media {
                    writes.push(StickWrite::Audio {
                        source: source.clone(),
                        target: target.clone(),
                        wav,
                    });
                } else if !export_dry_run && owns_exported_media {
                    let mut on_bytes = |bytes| {
                        if copy_speed.bytes(bytes) {
                            on_progress(done, total_steps, &message(copy_speed.mb_per_s()));
                        }
                    };
                    if wav {
                        copy_wav_normalized_if_needed(&source, &target, &closer, &mut on_bytes)?;
                    } else {
                        copy_if_different(&source, &target, &closer, &mut on_bytes)?;
                    }
                }
                exported_tracks += 1;

                let exported_path = existing_exported_path.unwrap_or_else(|| {
                    usb_relative_path(&usb_root, &target)
                        .unwrap_or_else(|| target.to_string_lossy().to_string())
                });
                // The USB row this track was exported as before: the one with its
                // content fingerprint, else the one at its exported path.
                let existing_identity = this_fingerprint
                    .as_ref()
                    .and_then(|fingerprint| usb_tracks.path_for_fingerprint(fingerprint))
                    .and_then(|path| usb_tracks.identity_at(path))
                    .or_else(|| usb_tracks.identity_at(&exported_path))
                    .cloned();
                // A masterContentId of this app's that another row carries too is
                // another track's: this one gets its own, and no artwork from that row.
                let existing_identity = match existing_identity {
                    Some((Some(mdb), Some(mci), cl, _))
                        if i64::from(mdb) == app_master_db_id
                            && usb_tracks.shared_master_content_ids.contains(&mci) =>
                    {
                        let own = Self::ensure_track_master_content_id(
                            &local_conn,
                            &export_identity_key(track),
                        )?;
                        Some((Some(mdb), u32::try_from(own).ok(), cl, None))
                    }
                    other => other,
                };
                let mut artwork_relative = None;
                // "This playlist keeps this asset alive on the USB" -- true for a
                // freshly generated asset AND for one this app placed on a prior
                // export and is now reusing. For analysis this is kept distinct
                // from `owns_waveform`, which stays "generated on *this* run"
                // because it drives app-owned identity assignment in
                // `resolve_manifest_identity` and must not change here. Without
                // `retain_*`, a reused asset is absent from `current_owned` and
                // prune_stale reaps it on the next mirror export even though the
                // track is still exported.
                let mut retain_artwork = false;
                if options.include_artwork {
                    if let Some(existing_artwork) =
                        existing_usb_relative_if_file(&usb_root, track.artwork_path.as_deref())
                    {
                        artwork_relative = Some(existing_artwork);
                        retain_artwork = true;
                    } else if let Some((_, _, _, Some(art_path))) = &existing_identity {
                        // Fallback: pick up artwork already indexed on the USB PDB for this
                        // track's row (e.g. a fingerprint-matched track already on this
                        // USB under a foreign naming scheme) before minting a new asset.
                        artwork_relative = Some(art_path.clone());
                        retain_artwork = true;
                    } else if !export_dry_run
                        && let Some(path) = track.artwork_path.as_deref()
                        && let Some(asset_path) = export_or_plan_artwork(
                            path,
                            &usb_root,
                            &track.id,
                            &mut warnings,
                            &closer,
                            defer_writes.then_some(&mut writes),
                        )?
                    {
                        artwork_relative =
                            to_usb_relative_path(&usb_root, &asset_path).or(Some(asset_path));
                        exported_artworks += 1;
                        retain_artwork = true;
                    }
                }

                let mut analysis_relative = None;
                let mut owns_waveform = false;
                // See `retain_artwork` above: a reused bundle for a still-exported
                // track must not be pruned even though it wasn't generated now.
                let mut retain_waveform = false;
                if options.include_analysis {
                    // Reuse an existing USB-side analysis bundle when the source track
                    // already lives on this stick. Otherwise generate a fresh bundle
                    // from local analysis inputs so waveform/beatgrid fixes apply.
                    // A bundle whose PPTH names another track is that track's
                    // (hash-folder collision): not reused, a fresh one is written.
                    let claimable = |p: &String| {
                        analysis_bundle_usable(usb_root.as_path(), p)
                            && resolve_usb_side_path(&usb_root, p)
                                .is_some_and(|dat| analysis_bundle_claimable(&dat, &exported_path))
                    };
                    if let Some(existing_analysis) = existing_usb_relative_if_file(
                        &usb_root,
                        track.waveform_peaks_path.as_deref(),
                    )
                    .filter(claimable)
                    {
                        if defer_writes {
                            writes.push(StickWrite::AnalysisPpth {
                                analysis: existing_analysis.clone(),
                            });
                        } else if !export_dry_run {
                            ensure_analysis_bundle_ppth(
                                &usb_root,
                                &existing_analysis,
                                &exported_path,
                                track,
                                &closer,
                            )?;
                        }
                        analysis_relative = Some(existing_analysis);
                        retain_waveform = true;
                    } else {
                        let exported_key = canonicalize_track_path_identity(&exported_path);
                        if let Some(existing_analysis) = existing_analysis_by_path
                            .get(&exported_key)
                            .cloned()
                            .filter(claimable)
                        {
                            if defer_writes {
                                writes.push(StickWrite::AnalysisPpth {
                                    analysis: existing_analysis.clone(),
                                });
                            } else if !export_dry_run {
                                ensure_analysis_bundle_ppth(
                                    &usb_root,
                                    &existing_analysis,
                                    &exported_path,
                                    track,
                                    &closer,
                                )?;
                            }
                            analysis_relative = Some(existing_analysis);
                            retain_waveform = true;
                        } else if !export_dry_run
                            && track.waveform_peaks_path.is_some()
                            && let Some((relative, files_written)) =
                                export_or_plan_analysis_bundle(
                                    track,
                                    &usb_root,
                                    &exported_path,
                                    &mut warnings,
                                    &closer,
                                    defer_writes.then_some(&mut writes),
                                    &mut planned_bundles,
                                )?
                        {
                            analysis_relative = Some(relative);
                            exported_analysis_files += files_written;
                            owns_waveform = true;
                            retain_waveform = true;
                        }
                    }
                }

                if defer_writes {
                    pending.push(PendingTrackWrites {
                        run: run_idx,
                        track: idx,
                        exported_path: exported_path.clone(),
                        writes: std::mem::take(&mut writes),
                    });
                }

                // Preserve the track's prior USB identity to keep eDB/PDB track
                // identity stable across additive exports.
                let (mdb, mci, cl) = Self::resolve_manifest_identity(
                    &local_conn,
                    &export_identity_key(track),
                    existing_identity.as_ref(),
                    owns_waveform,
                    app_master_db_id,
                    app_content_link_id,
                )?;
                manifest_tracks.push(ExportManifestTrack {
                    date_added: None,
                    date_created: None,
                    label: None,
                    remixer: None,
                    composer: None,
                    from_library: true,
                    pdb_track_id: None,
                    edb_content_id: None,
                    id: track.id.clone(),
                    master_db_id: mdb,
                    master_content_id: mci,
                    content_link: cl,
                    position: track.position + 1,
                    track_number: track.track_number,
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    album: track.album.clone(),
                    bpm: track.bpm,
                    key: track.key.clone(),
                    source_path: source.to_string_lossy().to_string(),
                    exported_path,
                    file_timestamp_at: track.file_timestamp_at,
                    file_size_bytes: track.file_size_bytes,
                    sample_rate_hz: track.sample_rate_hz,
                    bit_depth: track.bit_depth,
                    bitrate_kbps: track.bitrate_kbps,
                    disc_number: track.disc_number,
                    subtitle: track.subtitle.clone(),
                    comment: track.comment.clone(),
                    title_for_search: track.title_for_search.clone(),
                    kuvo_delivery_comment: track.kuvo_delivery_comment.clone(),
                    dj_play_count: track.dj_play_count,
                    rating: track.rating,
                    color_id: track.color_id,
                    artist_id_lyricist: track.artist_id_lyricist,
                    artist_id_original_artist: track.artist_id_original_artist,
                    artist_id_remixer: track.artist_id_remixer,
                    artist_id_composer: track.artist_id_composer,
                    genre_id: track.genre_id,
                    genre: track.genre.clone(),
                    label_id: track.label_id,
                    isrc: track.isrc.clone(),
                    release_year: track.release_year,
                    release_date: track.release_date.clone(),
                    recorded_date: track.recorded_date.clone(),
                    file_type: track.file_type,
                    owns_exported_media,
                    owns_artwork: retain_artwork,
                    owns_waveform: owns_waveform || retain_waveform,
                    artwork_path: artwork_relative,
                    waveform_path: analysis_relative,
                    duration_ms: track.duration_ms,
                    first_beat_ms: track.first_beat_ms,
                    cues: track.cues.clone(),
                });
            }
            run.exported_tracks = exported_tracks;
            run.skipped_tracks = skipped_tracks;
            run.exported_artworks = exported_artworks;
            run.exported_analysis_files = exported_analysis_files;
            run.manifest_tracks = manifest_tracks;
        }

        if closer.has_pending() {
            on_progress(
                done,
                total_steps,
                &tr::export_progress_waiting_for_writes().render(),
            );
        }
        closer.finish();
        // A purge copies after the databases are written: its progress
        // counts the copy, so this step comes first.
        let database_step = if defer_writes { 0 } else { total_steps };
        on_progress(
            database_step,
            total_steps,
            &tr::export_progress_finalizing_export_metadata().render(),
        );
        for run in &mut runs {
            run.manifest = ExportManifest {
                generated_at: now(),
                playlist_id: run.playlist.id.clone(),
                playlist_name: run.playlist.name.clone(),
                usb_root: usb_root.to_string_lossy().to_string(),
                options: options.clone(),
                exported_tracks: run.exported_tracks,
                skipped_tracks: run.skipped_tracks,
                warnings: warnings.clone(),
                tracks: std::mem::take(&mut run.manifest_tracks),
            };
        }
        // Same flag `playlist_locks_reorder_on_export` (above) keys off of --
        // see that function's doc comment. Forcing the app's track order
        // rewrites the playlists' entries the same way, without the prune.
        let mirror_playlist_entries = options.prune_stale || layout.force_track_order;
        for run in &runs {
            validate_export_manifest_before_db_write(
                &usb_root,
                &run.manifest,
                !export_dry_run && !defer_writes,
            )?;
        }
        // The write to the stick's databases, from the eDB write to the
        // prune's row removal; dry runs write nothing.
        let mut write_session: Option<staging::UsbWriteSession<'_>> = None;
        let skip_pdb_write = std::env::var("PDB_WRITE_MODE")
            .ok()
            .map(|v| v.eq_ignore_ascii_case("skip"))
            .unwrap_or(false);

        if export_dry_run {
            logging::debug(
                "export",
                "dry-run enabled: media/artwork/analysis/database writes skipped",
            );
            if let Some(missing) = staging::UsbDatabases::present(&usb_root)
                .ok()
                .flatten()
                .and_then(|databases| databases.missing())
            {
                logging::debug(
                    "export",
                    format!(
                        "dry-run: the USB has no {}; a real export creates it first",
                        missing.label()
                    ),
                );
            }
            for run in &runs {
                match preview_pdb(
                    &usb_root,
                    &run.playlist,
                    &run.manifest,
                    mirror_playlist_entries,
                    None,
                    None,
                ) {
                    Ok(WriteExportPdbResult {
                        inserted_tracks,
                        inserted_playlists,
                        topology_issues,
                        writer_warnings,
                    }) => {
                        for message in &writer_warnings {
                            logging::debug("export", message);
                        }
                        logging::debug(
                            "export",
                            format!(
                                "PDB preview (tracks: {inserted_tracks}, playlists: {inserted_playlists})"
                            ),
                        );
                        if topology_issues.is_empty() {
                            logging::debug(
                                "export",
                                "PDB preview topology: no critical table-chain delta detected",
                            );
                        } else {
                            logging::debug(
                                "export",
                                format!(
                                    "PDB preview topology risk: {}",
                                    counted(topology_issues.len(), "issue", "issues")
                                ),
                            );
                            for issue in &topology_issues {
                                logging::debug("export", format!("PDB preview topology: {issue}"));
                            }
                        }
                    }
                    Err(err) => {
                        logging::debug(
                            "export",
                            format!("PDB preview failed: {err}", err = err.english()),
                        );
                    }
                }
            }
        } else {
            // Export can add/replace a playlist, so the count is worth a
            // fresh (best-effort) parse rather than carrying forward
            // whatever the last backup recorded.
            let backup = match (options.backup_before_export, options.prune_stale) {
                (false, _) => staging::SessionBackup::None,
                (true, _) if layout.purge => staging::SessionBackup::CountingPlaylists {
                    reason: "Before export (purge)",
                },
                (true, true) => staging::SessionBackup::CountingPlaylists {
                    reason: "Before export (mirror)",
                },
                (true, false) => staging::SessionBackup::CountingPlaylists {
                    reason: "Before export (additive)",
                },
            };
            let session = write_session.insert(self.usb_write_session(
                usb_write_guard,
                &usb_root,
                backup,
                &mut warnings,
            ));
            // A purge writes into empty databases; a stick with only one
            // database gets the other first, so the export lands in both.
            if layout.purge {
                super::export_purge::start_from_empty_databases(session, &mut warnings)?;
            }
            if let Some(rebuilt) = super::repair::rebuild_missing_database(session)? {
                logging::debug(
                    "export",
                    format!("rebuilt the missing {} before export", rebuilt.label()),
                );
            }
            // Write eDB first (master), then sync PDB to match eDB playlist IDs.
            // The session's one RW connection is reused for the immediate
            // post-write verification read below, instead of reopening.
            let edb_writes = runs
                .iter()
                .map(|run| EdbPlaylistWrite {
                    playlist: &run.playlist,
                    manifest: &run.manifest,
                    mirror_playlist_entries,
                    identity: None,
                    placement: layout.placement,
                    // A top-level library playlist keeps matching by name in any folder.
                    folders: (!run.folders.is_empty()).then_some(run.folders.as_slice()),
                })
                .collect::<Vec<_>>();
            let edb_results = write_edb_playlists_in(session, &edb_writes)?;
            // The PDB puts each playlist in the folders the eDB has now, with
            // their ids, so both databases number them alike.
            let pdb_folders: Vec<Option<Vec<crate::pdb_reader::PdbPlaylistTreeRow>>> = {
                let tree_rows = match session.edb()? {
                    Some(conn) => crate::edb::read_edb_playlist_tree(conn)?,
                    None => Vec::new(),
                };
                let tree = crate::pdb_reader::PlaylistTree::new(&tree_rows);
                runs.iter()
                    .zip(&edb_results)
                    .map(|(run, written)| {
                        (!run.folders.is_empty()).then(|| {
                            tree_rows
                                .iter()
                                .find(|row| i64::from(row.id) == written.playlist_id)
                                .map(|row| {
                                    tree.folders(row.parent_id).into_iter().cloned().collect()
                                })
                                .unwrap_or_else(|| run.folders.clone())
                        })
                    })
                    .collect()
            };
            for (run, written) in runs.iter().zip(&edb_results) {
                // Always keep exportExt.pdb byte-stable in normal export.
                // Strict integrity checks can fail when exportExt header/count
                // bytes are rewritten from eDB-derived values.
                // A purge checks its files once it has copied them.
                if !defer_writes {
                    warnings.extend(verify_exported_files(&usb_root, &run.manifest)?);
                }
                self.verify_export_outputs(
                    &usb_root,
                    &run.playlist,
                    &run.manifest,
                    Some(EdbCheck {
                        conn: session.edb()?.map(|conn| (&*conn, written.playlist_id)),
                        assets: !defer_writes,
                    }),
                    false,
                )?;
                logging::debug(
                    "export",
                    format!(
                        "eDB updated (content rows: {}, playlist entries: {})",
                        written.inserted_content, written.linked_playlist_entries
                    ),
                );
            }

            let pdb_writes = runs
                .iter()
                .zip(&edb_results)
                .zip(&pdb_folders)
                .map(|((run, written), folders)| PdbPlaylistWrite {
                    playlist: &run.playlist,
                    manifest: &run.manifest,
                    mirror_playlist_entries,
                    row_id: None,
                    playlist_id: u32::try_from(written.playlist_id).ok(),
                    sort_order: u32::try_from(written.sort_order).ok(),
                    placement: layout.placement,
                    folders: folders.as_deref(),
                    tracks_only: false,
                })
                .collect::<Vec<_>>();
            let WriteExportPdbResult {
                inserted_tracks,
                inserted_playlists,
                topology_issues: _,
                writer_warnings,
            } = write_pdb_playlists_in(session, &pdb_writes)?;
            for run in &runs {
                if !defer_writes {
                    warnings.extend(verify_exported_files(&usb_root, &run.manifest)?);
                }
                self.verify_export_outputs(
                    &usb_root,
                    &run.playlist,
                    &run.manifest,
                    None,
                    !skip_pdb_write,
                )?;
            }
            for message in &writer_warnings {
                logging::debug("export", message);
            }
            logging::debug(
                "export",
                format!("PDB written (tracks: {inserted_tracks}, playlists: {inserted_playlists})"),
            );
        }

        if !export_dry_run {
            // What any playlist of this export still points at is never
            // stale for another one of them.
            let referenced_by_export = runs
                .iter()
                .flat_map(|run| collect_manifest_referenced_paths(&usb_root, &run.manifest))
                .collect::<HashSet<_>>();
            for run in &mut runs {
                let owned_setting_key = export_owned_files_setting_key(&usb_root, &run.playlist.id);
                let previous_owned = self.load_export_owned_files(&owned_setting_key)?;
                // A file this playlist owned and still points at stays owned even
                // when this run reused it instead of writing it (a track matched
                // to its file under another name, e.g. after two same-named
                // tracks swapped places), so it is never stale while referenced
                // and is still pruned once the track leaves the playlist.
                let referenced = collect_manifest_referenced_paths(&usb_root, &run.manifest);
                let current_owned = collect_manifest_owned_paths(&usb_root, &run.manifest)
                    .into_iter()
                    .chain(previous_owned.intersection(&referenced).cloned())
                    .collect::<HashSet<_>>();
                // A purge deletes every file nothing uses after the commit.
                if options.prune_stale && !layout.purge {
                    let stale = previous_owned
                        .difference(&current_owned)
                        .filter(|path| !referenced_by_export.contains(*path))
                        .cloned()
                        .collect::<Vec<_>>();
                    run.prunable = filter_prunable_stale_paths_for_playlist(
                        &usb_root,
                        &run.playlist.name,
                        &stale,
                    )?;
                    // Before deleting the files, drop the eDB/PDB rows for tracks
                    // that fell out of this playlist and are referenced nowhere
                    // else -- otherwise the rows outlive the files and strict
                    // parity reports them as "missing from USB".
                    if let Some(session) = write_session.as_mut() {
                        remove_orphaned_dropped_tracks_from_dbs(session, &run.prunable)?;
                    }
                }
                run.owned_setting_key = owned_setting_key;
                run.current_owned = current_owned;
            }
            // Commit both databases before removing files or recording a
            // successful export. Failed writes leave the old files available.
            if let Some(session) = write_session.take() {
                session.commit()?;
            }
            if options.prune_stale {
                for run in &runs {
                    let prune_result = prune_stale_export_owned_files(&usb_root, &run.prunable)?;
                    logging::debug(
                        "export",
                        format!(
                            "prune stale enabled: removed {}, missing {}, skipped {}",
                            prune_result.removed, prune_result.missing, prune_result.skipped
                        ),
                    );
                }
                // Bookend to the pre-DB-write manifest check: prove the prune
                // didn't delete a file the freshly-exported playlists still
                // reference. Runs before save_export_owned_files so the owned
                // set isn't advanced on a run that ended up inconsistent.
                for run in &runs {
                    validate_export_manifest_after_prune(&usb_root, &run.manifest)?;
                }
            }
            if layout.purge {
                on_progress(
                    database_step,
                    total_steps,
                    &tr::export_progress_purging().render(),
                );
                let manifests = runs.iter().map(|run| &run.manifest).collect::<Vec<_>>();
                let sources =
                    super::export_purge::SourceFoldersOnStick::read(&local_conn, &usb_root)?;
                super::export_purge::delete_unused_files(&usb_root, &manifests, &sources)?;
                // Now the files the purge deleted have made room for the new ones.
                let closer = FileCloser::new();
                for (step, item) in pending.iter().enumerate() {
                    let run = &runs[item.run];
                    let track = &run.playlist.tracks[item.track];
                    let message = |mb_per_s: Option<f64>| {
                        copy_progress_message(
                            &track.file_name,
                            &run.playlist.name,
                            (item.track + 1, run.playlist.tracks.len()),
                            (item.run + 1, playlist_count),
                            mb_per_s,
                        )
                    };
                    on_progress(step + 1, total_steps, &message(copy_speed.mb_per_s()));
                    for write in &item.writes {
                        match write {
                            StickWrite::Audio {
                                source,
                                target,
                                wav,
                            } => {
                                let mut on_bytes = |bytes| {
                                    if copy_speed.bytes(bytes) {
                                        on_progress(
                                            step + 1,
                                            total_steps,
                                            &message(copy_speed.mb_per_s()),
                                        );
                                    }
                                };
                                if *wav {
                                    copy_wav_normalized_if_needed(
                                        source,
                                        target,
                                        &closer,
                                        &mut on_bytes,
                                    )?;
                                } else {
                                    copy_if_different(source, target, &closer, &mut on_bytes)?;
                                }
                            }
                            StickWrite::Artwork { source } => {
                                export_artwork_for_player(
                                    source,
                                    &usb_root,
                                    &track.id,
                                    &mut warnings,
                                    &closer,
                                )?;
                            }
                            StickWrite::AnalysisBundle(plan) => {
                                write_analysis_bundle(plan, track, &item.exported_path, &closer)?;
                            }
                            StickWrite::AnalysisPpth { analysis } => {
                                ensure_analysis_bundle_ppth(
                                    &usb_root,
                                    analysis,
                                    &item.exported_path,
                                    track,
                                    &closer,
                                )?;
                            }
                        }
                    }
                }
                if closer.has_pending() {
                    on_progress(
                        total_steps,
                        total_steps,
                        &tr::export_progress_waiting_for_writes().render(),
                    );
                }
                closer.finish();
                for run in &runs {
                    validate_export_manifest_after_prune(&usb_root, &run.manifest)?;
                    // The checks the database write left out: the files are here now.
                    warnings.extend(verify_exported_files(&usb_root, &run.manifest)?);
                }
                super::export_purge::forget_engine_history(&usb_root)?;
            }
            // After the prune, which can still drop PDB rows.
            if super::usb::identity::read_usb_engine_library(&usb_root) {
                on_progress(
                    total_steps,
                    total_steps,
                    &tr::export_progress_writing_engine_dj_library().render(),
                );
            }
            warnings.extend(self.refresh_engine_library(&usb_root));
            {
                let profile = crate::service::export_helpers::PdbLayoutProfile::from_env();
                let profile_key = format!("pdb_profile:{}", usb_root.to_string_lossy());
                local_conn.execute(
                    "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![profile_key, profile.as_str(), now()],
                )?;
            }
            for run in &runs {
                self.record_playlist_export(&local_conn, &usb_root, run)?;
            }
            if layout.purge {
                self.forget_purged_owned_files(&usb_root, playlist_ids)?;
            }
        }

        let playlists = runs
            .into_iter()
            .rev()
            .map(|run| ExportedPlaylist {
                playlist_id: run.playlist.id,
                playlist_name: run.playlist.name,
                exported_tracks: run.exported_tracks,
                skipped_tracks: run.skipped_tracks + run.unplayable_tracks.len(),
                exported_artworks: run.exported_artworks,
                exported_analysis_files: run.exported_analysis_files,
            })
            .collect();
        Ok(ExportRun {
            playlists,
            warnings,
        })
    }

    /// The app's record of one exported playlist: the files it owns on the
    /// stick, its "last exported" line, and the export logs.
    fn record_playlist_export(
        &self,
        local_conn: &rusqlite::Connection,
        usb_root: &Path,
        run: &PlaylistRun,
    ) -> BackendResult<()> {
        let playlist = &run.playlist;
        let manifest = &run.manifest;
        self.save_export_owned_files(&run.owned_setting_key, &run.current_owned)?;
        // The drive's name is kept as it is now: the mount path can later
        // belong to another stick, so looking the name up by path when
        // the line is shown could name a drive that never got this export.
        // A playlist edited since the export read it keeps the cleared mark:
        // the stick doesn't have that edit.
        local_conn.execute(
            "UPDATE playlists SET last_exported_at = ?1, last_exported_usb_root = ?2, last_exported_track_count = ?3, last_exported_usb_name = ?4 WHERE id = ?5 AND updated_at IS ?6",
            params![
                now(),
                usb_root.to_string_lossy().to_string(),
                manifest.tracks.len() as i64,
                super::usb_drive_name(local_conn, usb_root),
                playlist.id,
                run.updated_at
            ],
        )?;
        // With analysis files, every track's bundle got the library's
        // waveforms (fresh, or synced onto a reused one).
        match append_export_log_record(
            usb_root,
            playlist,
            manifest,
            manifest.options.include_analysis,
        ) {
            // The next connect checks the drive holding this name has
            // this record, which a copy made before now doesn't.
            Ok(record) => {
                if let Some(name) = super::usb::identity::drive_name(usb_root) {
                    crate::service::usb::identity::record_drive_export(
                        local_conn,
                        &name,
                        &record.exported_at,
                    )?;
                }
            }
            Err(err) => {
                logging::debug(
                    "export",
                    format!("USB export log append skipped: {err}", err = err.english()),
                );
            }
        }
        // Additive, always-queryable counterpart to the on-drive JSON
        // log above -- that log stays the source of truth for
        // portability (another machine reading this drive still needs
        // it); this table is what lets the app answer "what have I
        // exported to USB devices, and when" without the drive mounted.
        // mark_mounted=false: an export happening implies the device
        // was already validated/mounted earlier in the flow, this call
        // only resolves/bumps the usb_devices row.
        let usb_device_id =
            crate::service::usb::identity::upsert_usb_device(local_conn, usb_root, false, &now())?;
        let export_record = build_export_log_record(playlist, manifest);
        let track_fingerprints_json = serde_json::to_string(&export_record.track_fingerprints)
            .map_err(|err| {
                BackendError::Internal(format!("failed to encode track fingerprints: {err}"))
            })?;
        local_conn.execute(
            "INSERT INTO usb_device_exports (id, usb_device_id, playlist_id, playlist_name, exported_at, track_count, track_fingerprints, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                Uuid::now_v7().to_string(),
                usb_device_id,
                playlist.id,
                export_record.playlist_name,
                export_record.exported_at,
                manifest.tracks.len() as i64,
                track_fingerprints_json,
                now(),
            ],
        )?;
        Ok(())
    }

    fn verify_export_outputs(
        &self,
        usb_root: &Path,
        playlist: &ExportPlaylistData,
        manifest: &ExportManifest,
        edb: Option<EdbCheck<'_>>,
        verify_pdb: bool,
    ) -> BackendResult<()> {
        if let Some(edb) = &edb {
            match edb.conn {
                Some((conn, playlist_id)) => verify_edb_content_with_conn(
                    usb_root,
                    conn,
                    playlist,
                    Some(playlist_id),
                    manifest,
                    edb.assets,
                )?,
                None => verify_edb_content(usb_root, playlist, manifest)?,
            }
        }
        if verify_pdb {
            verify_pdb_content(usb_root, playlist, manifest)?;
        }

        logging::debug(
            "export",
            format!(
                "export verification passed (db: {}, pdb: {}, tracks: {})",
                if edb.is_some() { "checked" } else { "skipped" },
                if verify_pdb { "checked" } else { "skipped" },
                manifest.tracks.len()
            ),
        );
        Ok(())
    }

    /// Swaps each of `playlist`'s tracks for the file the USB's Player
    /// formats pick (`transcode_export`): refuses the export, before anything
    /// is written, when a track can't go on the stick in any ticked format;
    /// makes the transcodes that are missing or out of date; then points each
    /// track that goes as a transcode at it and at its analysis bundle. A
    /// track whose transcode fails is taken out with a warning. Returns how
    /// many were, and apart from those the tracks players don't play anyway
    /// (an OGG that can't be converted): leaving those off is no failure, so
    /// they don't hold back a mirror export's prune.
    fn use_transcodes_for_export<F>(
        &self,
        usb_root: &Path,
        playlist: &mut ExportPlaylistData,
        warnings: &mut Vec<WarningEntry>,
        on_progress: &mut F,
    ) -> BackendResult<(usize, Vec<ExportTrackData>)>
    where
        F: crate::progress::ProgressFn,
    {
        let formats = super::usb::identity::read_usb_audio_formats(usb_root);
        let plan = |tracks: &[ExportTrackData]| {
            plan_export_files(&*self.db.connect()?, tracks, &formats, SourceFacts::OnDisk)
        };
        let first = plan(&playlist.tracks)?;
        let refused: Vec<String> = playlist
            .tracks
            .iter()
            .zip(&first)
            .filter_map(|(track, file)| match file {
                ExportFile::Refused(format) => {
                    Some(format!("{} ({})", track.file_name, format.label()))
                }
                _ => None,
            })
            .collect();
        if !refused.is_empty() {
            return Err(refused_formats_error(refused));
        }

        // A track in the playlist twice is converted once.
        let mut seen = HashSet::new();
        let mut wanted = Vec::new();
        for (track, file) in playlist.tracks.iter().zip(&first) {
            if let ExportFile::Make(format) = file
                && seen.insert(track.id.as_str())
            {
                wanted.push((track.id.clone(), *format));
            }
        }
        let failures = if wanted.is_empty() {
            Vec::new()
        } else {
            self.make_transcodes_for_export(&wanted, |done, total, name| {
                on_progress(
                    done,
                    total,
                    &crate::progress::count(
                        tr::export_progress_converting(name).render(),
                        done,
                        total,
                    ),
                );
            })?
        };
        let plan = if wanted.is_empty() {
            first
        } else {
            plan(&playlist.tracks)?
        };

        let data_dir = self.db.data_dir();
        let mut kept = Vec::with_capacity(playlist.tracks.len());
        let mut dropped = 0usize;
        let mut unplayable = Vec::new();
        for (mut track, file) in std::mem::take(&mut playlist.tracks).into_iter().zip(plan) {
            match file {
                ExportFile::Source => kept.push(track),
                ExportFile::Transcode(file) => {
                    let bundle = track
                        .waveform_peaks_path
                        .as_deref()
                        .and_then(|bundle| prepare_transcode_bundle(&data_dir, bundle, &file));
                    if bundle.is_none() {
                        warnings.push(logging::log_text(
                            Level::Warn,
                            "export",
                            "export.transcode-analysis-missing",
                            &tr::export_warning_transcode_no_analysis(&track.file_path),
                        ));
                    }
                    use_transcode(&mut track, &file);
                    track.waveform_peaks_path = bundle;
                    kept.push(track);
                }
                ExportFile::Make(_) | ExportFile::Refused(_) => {
                    let failed = match failures.iter().find(|(id, _)| id == &track.id) {
                        Some((_, reason)) => {
                            tr::export_warning_transcode_failed(&track.file_path, reason)
                        }
                        None => tr::export_warning_transcode_failed_unknown(&track.file_path),
                    };
                    warnings.push(logging::log_text(
                        Level::Warn,
                        "export",
                        "export.transcode-failed",
                        &failed,
                    ));
                    if goes_as_transcode_only(Path::new(&track.file_path), &formats) {
                        unplayable.push(track);
                    } else {
                        dropped += 1;
                    }
                }
            }
        }
        playlist.tracks = kept;
        Ok((dropped, unplayable))
    }

    /// The playlist's tracks in position order, every format included; export
    /// and its space estimate then leave out what players don't play
    /// (`split_off_unplayable_tracks`).
    fn load_playlist_for_export(&self, playlist_id: &str) -> BackendResult<ExportPlaylistData> {
        let conn = self.db.connect()?;
        let playlist = conn
            .query_row(
                "SELECT id, name FROM playlists WHERE id = ?1",
                params![playlist_id],
                |row| {
                    Ok(ExportPlaylistData {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        tracks: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut playlist) = playlist else {
            return Err(BackendError::NotFound(tr::error_playlist_not_found(
                playlist_id,
            )));
        };

        let mut stmt = conn.prepare(
            r#"
            SELECT t.id, t.title, t.artist, t.album, t.track_number, t.bpm, t.tonality, t.file_path,
                   MIN(COALESCE(t.file_created_at, t.file_modified_at),
                       COALESCE(t.file_modified_at, t.file_created_at)),
                   t.file_size_bytes, t.sample_rate_hz, t.bit_depth, t.bitrate_kbps,
                   t.disc_number, t.subtitle, t.comment, t.title_for_search, t.kuvo_delivery_comment,
                   t.dj_play_count, t.rating, t.color_id, t.artist_id_lyricist, t.artist_id_original_artist,
                   t.artist_id_remixer, t.artist_id_composer, t.genre_id, t.genre, t.label_id, t.isrc, t.release_year, t.release_date,
                   t.recorded_date, t.artwork_path, t.waveform_peaks_path, t.duration_ms, pt.position,
                   t.format_ext, t.first_beat_ms,
                   (t.rekordbox_db_source = 1
                    AND COALESCE(t.bpm_analyzer, 'rekordbox') = 'rekordbox'
                    AND COALESCE(t.first_beat_ms_source, 'rekordbox') = 'rekordbox')
            FROM playlist_tracks pt
            JOIN tracks t ON t.id = pt.track_id
            WHERE pt.playlist_id = ?1
            ORDER BY pt.position ASC
            "#,
        )?;
        let rows = stmt.query_map(params![playlist_id], |row| {
            let file_path = row.get::<_, String>(7)?;
            let bit_depth = row.get::<_, Option<u8>>(11)?;
            let file_name = Path::new(&file_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("track")
                .to_string();
            Ok(ExportTrackData {
                id: row.get(0)?,
                title: row.get(1)?,
                artist: row.get(2)?,
                album: row.get(3)?,
                track_number: row.get(4)?,
                bpm: row.get(5)?,
                key: row.get(6)?,
                file_path,
                file_name,
                file_timestamp_at: row.get(8)?,
                file_size_bytes: row.get(9)?,
                sample_rate_hz: row.get(10)?,
                bit_depth,
                bitrate_kbps: row.get(12)?,
                disc_number: row.get(13)?,
                subtitle: row.get(14)?,
                comment: row.get(15)?,
                title_for_search: row.get(16)?,
                kuvo_delivery_comment: row.get(17)?,
                dj_play_count: row.get(18)?,
                rating: row.get(19)?,
                color_id: row.get(20)?,
                artist_id_lyricist: row.get(21)?,
                artist_id_original_artist: row.get(22)?,
                artist_id_remixer: row.get(23)?,
                artist_id_composer: row.get(24)?,
                genre_id: row.get(25)?,
                genre: row.get(26)?,
                label_id: row.get(27)?,
                isrc: row.get(28)?,
                release_year: row.get(29)?,
                release_date: row.get(30)?,
                recorded_date: row.get(31)?,
                artwork_path: row.get(32)?,
                waveform_peaks_path: row.get(33)?,
                duration_ms: row.get(34)?,
                position: row.get::<_, i64>(35)? as usize,
                transcode_format: None,
                file_type: row
                    .get::<_, Option<String>>(36)?
                    .as_deref()
                    .map(|ext| crate::audio_format::track_rekordbox_file_type(ext, bit_depth)),
                first_beat_ms: row.get::<_, Option<i64>>(37)?.map(|v| v as u32),
                beatgrid_from_rekordbox: row.get(38)?,
                cues: Vec::new(),
            })
        })?;
        playlist.tracks = rows.collect::<Result<Vec<_>, _>>()?;

        let track_ids: Vec<String> = playlist.tracks.iter().map(|t| t.id.clone()).collect();
        let mut cues_by_track = crate::service::cues::load_track_cues_bulk(&conn, &track_ids)?;
        for track in &mut playlist.tracks {
            if let Some(cues) = cues_by_track.remove(&track.id) {
                track.cues = cues;
            }
        }

        Ok(playlist)
    }

    pub(crate) fn resolve_manifest_identity(
        conn: &rusqlite::Connection,
        track_id: &str,
        existing_identity: Option<&UsbTrackIdentity>,
        owns_waveform: bool,
        app_master_db_id: i64,
        app_content_link_id: i64,
    ) -> BackendResult<(Option<i64>, Option<i64>, Option<i64>)> {
        if let Some((existing_mdb, existing_mci, existing_cl, _)) = existing_identity
            && (existing_mdb.is_some() || existing_mci.is_some() || existing_cl.is_some())
        {
            return Ok((
                existing_mdb.map(i64::from),
                existing_mci.map(i64::from),
                existing_cl.map(i64::from),
            ));
        }

        if owns_waveform {
            return Ok((
                Some(app_master_db_id),
                Some(Self::ensure_track_master_content_id(conn, track_id)?),
                Some(app_content_link_id),
            ));
        }

        Ok((None, None, None))
    }

    pub(crate) fn ensure_track_export_identity_schema(
        conn: &rusqlite::Connection,
    ) -> BackendResult<()> {
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS track_export_identity (
          track_id TEXT PRIMARY KEY,
          master_content_id INTEGER NOT NULL UNIQUE,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        );
        "#,
        )?;
        Ok(())
    }

    pub(crate) fn ensure_local_u32_setting(
        conn: &rusqlite::Connection,
        key: &str,
        seed_suffix: &str,
    ) -> BackendResult<i64> {
        let existing = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if let Some(existing) = existing
            && let Ok(parsed) = existing.parse::<i64>()
            && parsed > 0
        {
            return Ok(parsed);
        }

        let seed = format!(
            "{}:{}:{}",
            key,
            seed_suffix,
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let mut value = i64::from(stable_u32_hash(&seed));
        if value <= 0 {
            value = 1;
        }
        let now_ts = now();
        conn.execute(
            r#"
        INSERT INTO app_settings (key, value, updated_at)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at
        "#,
            params![key, value.to_string(), now_ts],
        )?;
        Ok(value)
    }

    fn ensure_track_master_content_id(
        conn: &rusqlite::Connection,
        track_id: &str,
    ) -> BackendResult<i64> {
        if let Some(existing) = conn
            .query_row(
                "SELECT master_content_id FROM track_export_identity WHERE track_id = ?1",
                params![track_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            && existing > 0
        {
            return Ok(existing);
        }

        let mut candidate = i64::from(stable_u32_hash(&format!("master-content:{track_id}")));
        if candidate <= 0 {
            candidate = 1;
        }
        while conn
            .query_row(
                "SELECT track_id FROM track_export_identity WHERE master_content_id = ?1 LIMIT 1",
                params![candidate],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .is_some()
        {
            candidate += 1;
            if candidate <= 0 {
                candidate = 1;
            }
        }

        let now_ts = now();
        conn.execute(
            r#"
        INSERT INTO track_export_identity (track_id, master_content_id, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?3)
        ON CONFLICT(track_id) DO UPDATE SET
            master_content_id = excluded.master_content_id,
            updated_at = excluded.updated_at
        "#,
            params![track_id, candidate, now_ts],
        )?;
        Ok(candidate)
    }

    fn load_export_owned_files(&self, key: &str) -> BackendResult<HashSet<String>> {
        let conn = self.db.connect()?;
        let raw = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(raw) = raw else {
            return Ok(HashSet::new());
        };
        let parsed = serde_json::from_str::<Vec<String>>(&raw)
            .unwrap_or_default()
            .into_iter()
            .collect::<HashSet<_>>();
        Ok(parsed)
    }

    fn save_export_owned_files(&self, key: &str, paths: &HashSet<String>) -> BackendResult<()> {
        let conn = self.db.connect()?;
        let mut ordered = paths.iter().cloned().collect::<Vec<_>>();
        ordered.sort();
        let encoded = serde_json::to_string(&ordered).map_err(|err| {
            BackendError::Internal(format!("serialize export-owned files: {err}"))
        })?;
        let now = now();
        conn.execute(
            r#"
            INSERT INTO app_settings (key, value, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at
            "#,
            params![key, encoded, now],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BackendService, ContentFingerprint, UsbPlaylistNames, UsbTrackSizes,
        compute_playlist_usb_export_status, content_fingerprint_key,
        ensure_playlist_tracks_analysis_ready, estimate_export_new_bytes, estimate_playlist_copy,
        existing_usb_relative_if_file, verify_exported_files, existing_usb_relative_if_present, export_space_shortfall,
        format_notice, has_core_analysis, has_required_analysis, insufficient_space_error,
        normalize_playlist_name_for_compare, playlist_locks_reorder_on_export,
        refused_formats_error, resolve_collision_free_media_target, usb_drive_label,
        usb_playlist_names_for_export_compare, usb_root_last_segment,
        validate_export_manifest_after_prune, validate_export_manifest_before_db_write,
    };
    use crate::error::BackendError;
    use crate::models::{CreatePlaylistRequest, ExportToUsbOptions, ExportToUsbRequest, Playlist};
    use crate::pdb_reader::{ParsedPdb, PdbPlaylistTreeRow};
    use crate::service::export_helpers::{
        ExportManifest, ExportManifestTrack, ExportPlaylistData, ExportTrackData,
        exported_media_target_path,
    };
    use crate::service::usb::cache::usb_track_size_key;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use tempfile::tempdir;

    fn make_track() -> ExportTrackData {
        ExportTrackData {
            cues: Vec::new(),
            id: "t1".to_string(),
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            track_number: Some(1),
            bpm: Some(128.0),
            key: Some("Am".to_string()),
            file_path: "/tmp/track.mp3".to_string(),
            file_name: "track.mp3".to_string(),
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
            artwork_path: None,
            waveform_peaks_path: Some("/tmp/waveform.dat".to_string()),
            duration_ms: Some(120_000),
            first_beat_ms: None,
            beatgrid_from_rekordbox: false,
            position: 0,
            transcode_format: None,
        }
    }

    fn write_test_analysis_bundle(dir: &Path, stem: &str) -> String {
        let dat = dir.join(format!("{stem}.DAT"));
        let ext = dir.join(format!("{stem}.EXT"));
        let twoex = dir.join(format!("{stem}.2EX"));
        let empty = crate::service::anlz_read::empty_anlz_file();
        std::fs::write(&dat, &empty).expect("write DAT");
        std::fs::write(&ext, &empty).expect("write EXT");
        std::fs::write(&twoex, &empty).expect("write 2EX");
        dat.to_string_lossy().to_string()
    }

    #[test]
    fn required_analysis_allows_missing_key() {
        let mut track = make_track();
        track.key = None;
        let dir = tempdir().expect("tempdir");
        track.waveform_peaks_path = Some(write_test_analysis_bundle(dir.path(), "waveform"));
        assert!(has_required_analysis(dir.path(), &track));
    }

    #[test]
    fn required_analysis_still_requires_waveform_bpm_and_duration() {
        let mut track = make_track();
        track.waveform_peaks_path = None;
        assert!(!has_core_analysis(&track));

        let mut track = make_track();
        track.bpm = None;
        assert!(!has_core_analysis(&track));

        let mut track = make_track();
        track.duration_ms = None;
        assert!(!has_core_analysis(&track));
    }

    #[test]
    fn required_analysis_requires_an_undamaged_anlz_bundle_but_not_its_content() {
        let dir = tempdir().expect("tempdir");
        let mut track = make_track();
        track.waveform_peaks_path = Some(write_test_analysis_bundle(dir.path(), "empty"));

        assert!(
            has_required_analysis(dir.path(), &track),
            "export readiness should require undamaged files, not judge their content"
        );

        let mut damaged = make_track();
        let damaged_path = write_test_analysis_bundle(dir.path(), "damaged");
        std::fs::write(Path::new(&damaged_path).with_extension("EXT"), b"bad-ext")
            .expect("write EXT");
        damaged.waveform_peaks_path = Some(damaged_path);
        assert!(!has_required_analysis(dir.path(), &damaged));

        // Export copies a `.2EX` that is there, so it must be undamaged too.
        let mut damaged_2ex = make_track();
        let damaged_2ex_path = write_test_analysis_bundle(dir.path(), "damaged-2ex");
        std::fs::write(
            Path::new(&damaged_2ex_path).with_extension("2EX"),
            b"bad-2ex",
        )
        .expect("write 2EX");
        damaged_2ex.waveform_peaks_path = Some(damaged_2ex_path);
        assert!(!has_required_analysis(dir.path(), &damaged_2ex));

        let mut missing_bundle = make_track();
        missing_bundle.waveform_peaks_path =
            Some(dir.path().join("missing.DAT").to_string_lossy().to_string());
        assert!(!has_required_analysis(dir.path(), &missing_bundle));
    }

    #[test]
    fn required_analysis_accepts_rekordbox_bundle_without_2ex() {
        // rekordbox imports store the `.EXT`; the `.2EX` is optional (see `bundle_usable`).
        let dir = tempdir().expect("tempdir");
        let empty = crate::service::anlz_read::empty_anlz_file();
        std::fs::write(dir.path().join("ANLZ0000.DAT"), &empty).expect("write DAT");
        std::fs::write(dir.path().join("ANLZ0000.EXT"), &empty).expect("write EXT");
        let mut track = make_track();
        track.waveform_peaks_path = Some(
            dir.path()
                .join("ANLZ0000.EXT")
                .to_string_lossy()
                .to_string(),
        );
        assert!(has_required_analysis(dir.path(), &track));
    }

    #[test]
    fn playlist_guard_message_mentions_current_required_fields() {
        let mut track = make_track();
        track.key = None;
        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![track],
        };
        let dir = tempdir().expect("tempdir");
        let mut playlist = playlist;
        playlist.tracks[0].waveform_peaks_path =
            Some(write_test_analysis_bundle(dir.path(), "ready"));
        assert!(ensure_playlist_tracks_analysis_ready(dir.path(), &playlist).is_ok());

        let mut missing_waveform = make_track();
        missing_waveform.waveform_peaks_path = None;
        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![missing_waveform],
        };
        let err = ensure_playlist_tracks_analysis_ready(dir.path(), &playlist).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(msg, details) => {
                assert!(msg.render_english().contains("missing required analysis"));
                assert_eq!(details["validationType"], "missing_analysis");
                assert_eq!(
                    details["requiredFields"],
                    serde_json::json!(["waveform", "bpm", "duration"])
                );
                assert_eq!(details["missingTrackCount"], 1);
                assert_eq!(details["missingAnalysisBundleCount"], 0);
                assert_eq!(details["totalTrackCount"], 1);
                assert_eq!(
                    details["statusText"],
                    "Export blocked: 1 of 1 track not analyzed yet. Use Analyze Missing Tracks."
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn playlist_guard_reports_missing_analysis_bundle() {
        let dir = tempdir().expect("tempdir");
        let mut track = make_track();
        track.waveform_peaks_path =
            Some(dir.path().join("missing.DAT").to_string_lossy().to_string());
        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![track],
        };

        let err = ensure_playlist_tracks_analysis_ready(dir.path(), &playlist).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(msg, details) => {
                assert!(msg.render_english().contains("missing required analysis"));
                assert_eq!(details["validationType"], "missing_analysis");
                assert_eq!(details["missingTrackCount"], 1);
                assert_eq!(details["missingAnalysisBundleCount"], 1);
                assert_eq!(details["totalTrackCount"], 1);
                assert_eq!(
                    details["statusText"],
                    "Export blocked: the analysis files of 1 of 1 track are missing or damaged. Select them and use Reanalyze."
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn playlist_guard_points_to_analyze_when_some_tracks_were_never_analyzed() {
        let dir = tempdir().expect("tempdir");
        let mut files_gone = make_track();
        files_gone.waveform_peaks_path =
            Some(dir.path().join("missing.DAT").to_string_lossy().to_string());
        let mut never_analyzed = make_track();
        never_analyzed.waveform_peaks_path = None;
        let mut ready = make_track();
        ready.waveform_peaks_path = Some(write_test_analysis_bundle(dir.path(), "ready"));
        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![files_gone, never_analyzed, ready],
        };

        let err = ensure_playlist_tracks_analysis_ready(dir.path(), &playlist).unwrap_err();
        let BackendError::ValidationWithDetails(_, details) = err else {
            panic!("unexpected error variant: {err:?}");
        };
        assert_eq!(
            details["statusText"],
            "Export blocked: 2 of 3 tracks not analyzed yet. Use Analyze Missing Tracks."
        );
    }

    #[test]
    fn insufficient_space_says_how_much_is_needed_and_free() {
        let err = insufficient_space_error(Path::new("/usb"), 900, 2_000_000_000, 1_000_000_000);
        let BackendError::ValidationWithDetails(_, details) = err else {
            panic!("unexpected error variant: {err:?}");
        };
        assert_eq!(details["validationType"], "insufficient_usb_space");
        assert_eq!(
            details["statusText"],
            format!(
                "Export blocked: not enough free space on the USB drive — need about {}, {} free.",
                "1.9 GB", "953.7 MB",
            )
        );
    }

    #[test]
    fn refused_formats_name_the_tracks_only_in_the_log_message() {
        let err = refused_formats_error(vec!["a.ogg (OGG)".to_string(), "b.wma (WMA)".to_string()]);
        let BackendError::ValidationWithDetails(message, details) = err else {
            panic!("unexpected error variant: {err:?}");
        };
        let message = message.render_english();
        assert!(message.ends_with(": a.ogg (OGG), b.wma (WMA)"), "{message}");
        assert_eq!(details["validationType"], "usb_audio_format_refused");
        assert_eq!(
            details["statusText"],
            "Export blocked: 2 tracks in a format this USB's formats don't allow, and only lossless, OGG and Opus files can be converted. See Event Log for details."
        );
    }

    // --- existing_usb_relative_if_file ---

    #[test]
    fn existing_usb_relative_if_file_none_for_blank_path() {
        let dir = tempdir().expect("tempdir");
        assert!(existing_usb_relative_if_file(dir.path(), None).is_none());
        assert!(existing_usb_relative_if_file(dir.path(), Some("   ")).is_none());
    }

    #[test]
    fn existing_usb_relative_if_file_none_when_file_missing() {
        let dir = tempdir().expect("tempdir");
        assert!(existing_usb_relative_if_file(dir.path(), Some("/Contents/missing.mp3")).is_none());
    }

    #[test]
    fn existing_usb_relative_if_file_some_when_file_exists() {
        let dir = tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("Contents")).expect("create contents dir");
        let song_path = dir.path().join("Contents/song.mp3");
        std::fs::write(&song_path, b"data").expect("write file");
        let result = existing_usb_relative_if_file(dir.path(), Some(&song_path.to_string_lossy()));
        assert_eq!(result.as_deref(), Some("/Contents/song.mp3"));
    }

    // --- content_fingerprint_key ---

    #[test]
    fn content_fingerprint_key_requires_positive_size_and_nonblank_title() {
        assert!(content_fingerprint_key(None, "Title", "Artist").is_none());
        assert!(content_fingerprint_key(Some(0), "Title", "Artist").is_none());
        assert!(content_fingerprint_key(Some(-5), "Title", "Artist").is_none());
        assert!(content_fingerprint_key(Some(1234), "   ", "Artist").is_none());
    }

    #[test]
    fn content_fingerprint_key_normalizes_case_and_punctuation() {
        let a = content_fingerprint_key(Some(1234), "Steadfast", "TESTO 試").unwrap();
        let b = content_fingerprint_key(Some(1234), " steadfast ", "testo 試").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn content_fingerprint_key_differs_on_size_title_or_artist() {
        let base = content_fingerprint_key(Some(1234), "Title", "Artist").unwrap();
        assert_ne!(
            base,
            content_fingerprint_key(Some(9999), "Title", "Artist").unwrap()
        );
        assert_ne!(
            base,
            content_fingerprint_key(Some(1234), "Other", "Artist").unwrap()
        );
        assert_ne!(
            base,
            content_fingerprint_key(Some(1234), "Title", "Other").unwrap()
        );
    }

    // --- resolve_collision_free_media_target ---

    #[test]
    fn resolve_collision_free_media_target_disambiguates_same_artist_long_prefix_group() {
        // Reproduces a real-stick defect: 7 tracks from the same
        // artist share a long common "Artist - Album - " prefix that, once
        // truncated to CONTENT_FILENAME_MAX_LEN (48), all collapse to the
        // identical on-disk filename. Each must resolve to a distinct path.
        let media_root = PathBuf::from("/usb/Contents");
        let mut claimed = HashMap::new();
        let artist = "Jane Placeholder";
        let album = "Long Synthetic House Album Title";
        let titles = [
            "01 Demo Part A",
            "02 Demo Part B",
            "03 Demo Part C",
            "04 Demo Part D",
            "05 Demo Part E",
            "06 Demo Part F",
            "07 Demo Part G",
        ];
        let mut targets = Vec::new();
        for title in titles {
            let source = PathBuf::from(format!("/music/{artist} - {album} - {title}.wav"));
            let fingerprint = content_fingerprint_key(Some(1_000_000), title, artist);
            let target = resolve_collision_free_media_target(
                &mut claimed,
                &HashMap::new(),
                &media_root,
                &source,
                artist,
                Some(album),
                title,
                "wav",
                None,
                fingerprint,
            );
            targets.push(target);
        }
        let unique: std::collections::HashSet<_> = targets.iter().collect();
        assert_eq!(
            unique.len(),
            titles.len(),
            "all 7 same-artist tracks must resolve to distinct paths, got: {targets:?}"
        );
    }

    #[test]
    fn resolve_collision_free_media_target_reuses_path_for_same_track() {
        // Re-processing the *same* track (matching content fingerprint)
        // within one run must reuse its already-claimed path, not mint a
        // spurious `-1` suffix.
        let media_root = PathBuf::from("/usb/Contents");
        let mut claimed = HashMap::new();
        let source = PathBuf::from("/music/Some Artist - Some Very Long Album Title - Track.wav");
        let fingerprint = content_fingerprint_key(Some(1_000_000), "Track", "Some Artist");
        let first = resolve_collision_free_media_target(
            &mut claimed,
            &HashMap::new(),
            &media_root,
            &source,
            "Some Artist",
            Some("Some Very Long Album Title"),
            "Track",
            "wav",
            None,
            fingerprint.clone(),
        );
        let second = resolve_collision_free_media_target(
            &mut claimed,
            &HashMap::new(),
            &media_root,
            &source,
            "Some Artist",
            Some("Some Very Long Album Title"),
            "Track",
            "wav",
            None,
            fingerprint,
        );
        assert_eq!(first, second, "same track must reuse its claimed path");
    }

    #[test]
    fn resolve_collision_free_media_target_leaves_non_colliding_tracks_untouched() {
        // Two tracks with short, distinct names never approach the 48-char
        // limit and must not be touched by the collision machinery at all.
        let media_root = PathBuf::from("/usb/Contents");
        let mut claimed = HashMap::new();
        let a = resolve_collision_free_media_target(
            &mut claimed,
            &HashMap::new(),
            &media_root,
            &PathBuf::from("/music/a.mp3"),
            "Artist A",
            Some("Album A"),
            "Song A",
            "mp3",
            None,
            content_fingerprint_key(Some(1_000), "Song A", "Artist A"),
        );
        let b = resolve_collision_free_media_target(
            &mut claimed,
            &HashMap::new(),
            &media_root,
            &PathBuf::from("/music/b.mp3"),
            "Artist B",
            Some("Album B"),
            "Song B",
            "mp3",
            None,
            content_fingerprint_key(Some(1_000), "Song B", "Artist B"),
        );
        assert_ne!(a, b);
        assert!(
            a.to_string_lossy().ends_with("a.mp3") && !a.to_string_lossy().contains('-'),
            "non-colliding track must not get a disambiguating suffix: {a:?}"
        );
        assert!(
            b.to_string_lossy().ends_with("b.mp3") && !b.to_string_lossy().contains('-'),
            "non-colliding track must not get a disambiguating suffix: {b:?}"
        );
    }

    #[test]
    fn resolve_collision_free_media_target_respects_names_already_on_the_usb() {
        // A name a USB row already uses is another track's unless its size or
        // fingerprint matches: then it's this track (title edited since), and
        // the name is kept. A row that doesn't say whose it is is decided by
        // the file there: a different-sized one is never overwritten.
        let usb = tempfile::tempdir().expect("tempdir");
        let media_root = usb.path().join("Contents");
        let source = PathBuf::from("/music/Song.mp3");
        let key = "/contents/artist/album/song.mp3".to_string();
        let resolve =
            |(size_on_usb, fingerprint_on_usb): (Option<u32>, Option<ContentFingerprint>),
             size: Option<u32>,
             title: &str| {
                let occupant = super::UsbTrackFact {
                    size: size_on_usb,
                    fingerprint: fingerprint_on_usb,
                    ..Default::default()
                };
                let occupied = HashMap::from([(key.clone(), occupant)]);
                resolve_collision_free_media_target(
                    &mut HashMap::new(),
                    &occupied,
                    &media_root,
                    &source,
                    "Artist",
                    Some("Album"),
                    title,
                    "mp3",
                    size,
                    content_fingerprint_key(size.map(i64::from), title, "Artist"),
                )
            };
        let own = media_root.join("Artist/Album/Song.mp3");
        let next = media_root.join("Artist/Album/Song-1.mp3");

        let other = (
            Some(500),
            content_fingerprint_key(Some(500), "Other", "Artist"),
        );
        assert_eq!(resolve(other, Some(900), "Song"), next);

        let before_title_edit = (
            Some(900),
            content_fingerprint_key(Some(900), "Old", "Artist"),
        );
        assert_eq!(resolve(before_title_edit, Some(900), "Song"), own);

        let retagged_file = (
            Some(800),
            content_fingerprint_key(Some(800), "Song", "Artist"),
        );
        assert_eq!(
            resolve(retagged_file, Some(800), "Song"),
            own,
            "same fingerprint"
        );

        assert_eq!(
            resolve((None, None), Some(900), "Song"),
            own,
            "no file: nothing to lose"
        );
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, vec![0u8; 900]).unwrap();
        assert_eq!(
            resolve((None, None), Some(900), "Song"),
            own,
            "this track's file"
        );
        std::fs::write(&own, vec![0u8; 500]).unwrap();
        assert_eq!(
            resolve((None, None), Some(900), "Song"),
            next,
            "another file"
        );
    }

    // --- existing_usb_relative_if_present ---

    #[test]
    fn existing_usb_relative_if_present_matches_existing_foreign_scheme_path() {
        let dir = tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("Contents/Foreign Scheme"))
            .expect("create contents dir");
        std::fs::write(
            dir.path().join("Contents/Foreign Scheme/Steadfast-1.mp3"),
            b"data",
        )
        .expect("write file");

        let result = existing_usb_relative_if_present(
            dir.path(),
            "/Contents/Foreign Scheme/Steadfast-1.mp3",
        );
        assert_eq!(
            result.as_deref(),
            Some("/Contents/Foreign Scheme/Steadfast-1.mp3")
        );
    }

    #[test]
    fn existing_usb_relative_if_present_none_when_file_missing_or_blank() {
        let dir = tempdir().expect("tempdir");
        assert!(existing_usb_relative_if_present(dir.path(), "/Contents/gone.mp3").is_none());
        assert!(existing_usb_relative_if_present(dir.path(), "   ").is_none());
    }

    #[test]
    fn existing_usb_relative_if_present_none_for_absolute_file_outside_usb_root() {
        let usb_dir = tempdir().expect("usb dir");
        let outside_dir = tempdir().expect("outside dir");
        let outside_file = outside_dir.path().join("outside.mp3");
        std::fs::write(&outside_file, b"data").expect("write outside file");

        let result = existing_usb_relative_if_present(
            usb_dir.path(),
            outside_file.to_string_lossy().as_ref(),
        );
        assert_eq!(result, None);
    }

    #[test]
    fn existing_usb_relative_if_present_normalizes_pdb_relative_without_leading_slash() {
        let dir = tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("Contents")).expect("create contents dir");
        std::fs::write(dir.path().join("Contents/track.mp3"), b"data").expect("write file");

        let result = existing_usb_relative_if_present(dir.path(), "Contents/track.mp3");
        assert_eq!(result.as_deref(), Some("/Contents/track.mp3"));
    }

    // --- ensure_local_u32_setting / ensure_track_master_content_id / resolve_manifest_identity ---

    #[test]
    fn failed_export_keeps_databases_and_does_not_record_success() {
        use crate::service::usb::staging;
        use rusqlite::params;

        for blocked in [staging::DbKind::Pdb, staging::DbKind::Edb] {
            let cache = tempdir().unwrap();
            let _staging = staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));
            let (_data, service) = test_service();
            let usb = tempdir().unwrap();
            crate::service::initialize_usb(usb.path()).unwrap();
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/noart/track_no_art.mp3");
            let conn = service.db.connect().unwrap();
            conn.execute(
                "INSERT INTO tracks (id, title, artist, file_path, format_ext, created_at, updated_at)
                 VALUES ('failure-track', 'Failure Test', 'Artist', ?1, 'mp3', datetime('now'), datetime('now'))",
                params![source.to_string_lossy()],
            ).unwrap();
            let playlist = service
                .create_playlist(CreatePlaylistRequest {
                    name: "Failure Test".into(),
                    folder_id: None,
                })
                .unwrap();
            service
                .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                    playlist_id: playlist.playlist_id.clone(),
                    track_ids: vec!["failure-track".into()],
                })
                .unwrap();
            let bundle = crate::service::anlz::AnlzBundlePaths {
                dat_path: _data.path().join("failure.DAT"),
                ext_path: _data.path().join("failure.EXT"),
                twoex_path: _data.path().join("failure.2EX"),
            };
            crate::service::analysis::write_waveform_bundle_for_audio(&source, &bundle).unwrap();
            conn.execute("UPDATE tracks SET bpm=128, duration_ms=1000, waveform_peaks_path=?1 WHERE id='failure-track'", params![bundle.dat_path.to_string_lossy()]).unwrap();
            crate::service::usb::identity::write_usb_engine_library(usb.path(), true).unwrap();
            let pdb = crate::service::usb::vendor_compat::vendor_pdb_path(usb.path());
            let edb = crate::service::usb::vendor_compat::vendor_edb_path(usb.path());
            let before = (std::fs::read(&pdb).unwrap(), std::fs::read(&edb).unwrap());
            let blocker = staging::write_back_temp_path_for_test(usb.path(), blocked);
            std::fs::create_dir_all(&blocker).unwrap();
            let request = || ExportToUsbRequest {
                usb_root: Some(usb.path().to_string_lossy().into_owned()),
                playlist_id: playlist.playlist_id.clone(),
                options: None,
                sort: None,
            };
            let error = service
                .export_to_usb(request())
                .expect_err("write-back must fail");
            assert!(matches!(error, BackendError::Io(_)), "{error:?}");
            assert_eq!(
                (std::fs::read(&pdb).unwrap(), std::fs::read(&edb).unwrap()),
                before
            );
            let exported: Option<String> = conn
                .query_row(
                    "SELECT last_exported_at FROM playlists WHERE id=?1",
                    params![playlist.playlist_id],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exported.is_none());
            let exports: i64 = conn
                .query_row("SELECT COUNT(*) FROM usb_device_exports", [], |r| r.get(0))
                .unwrap();
            assert_eq!(exports, 0);
            assert!(!usb.path().join("Engine Library/Database2/m.db").exists());
            std::fs::remove_dir(blocker).unwrap();
            service.export_to_usb(request()).expect("retry export");
            let exports: i64 = conn
                .query_row("SELECT COUNT(*) FROM usb_device_exports", [], |r| r.get(0))
                .unwrap();
            assert_eq!(exports, 1);
        }
    }

    #[test]
    fn export_is_refused_while_another_usb_write_runs() {
        let (_dir, service) = test_service();
        let _running = service.lock_usb_writes();

        let err = service
            .export_to_usb(ExportToUsbRequest {
                usb_root: None,
                playlist_id: "p1".to_string(),
                options: None,
                sort: None,
            })
            .expect_err("a second write must not start");

        assert!(
            matches!(&err, BackendError::Validation(message) if message.render_english().contains("still running")),
            "{err:?}"
        );
    }

    fn test_service() -> (tempfile::TempDir, BackendService) {
        let dir = tempdir().expect("service data dir");
        let service = BackendService::new(dir.path()).expect("backend service");
        (dir, service)
    }

    #[test]
    fn ensure_local_u32_setting_seeds_then_reuses_value() {
        let (_dir, service) = test_service();
        let conn = service.db.connect().expect("connect");
        let first = BackendService::ensure_local_u32_setting(&conn, "test_setting_key", "seed")
            .expect("seed setting");
        assert!(first > 0);

        let second = BackendService::ensure_local_u32_setting(&conn, "test_setting_key", "seed")
            .expect("reuse setting");
        assert_eq!(first, second);

        conn.execute(
            "UPDATE app_settings SET value = '-5' WHERE key = 'test_setting_key'",
            [],
        )
        .expect("corrupt setting");
        let reseeded = BackendService::ensure_local_u32_setting(&conn, "test_setting_key", "seed")
            .expect("reseed after invalid value");
        assert!(reseeded > 0);
    }

    #[test]
    fn ensure_track_master_content_id_is_stable_and_unique_per_track() {
        let (_dir, service) = test_service();
        let conn = service.db.connect().expect("connect");
        BackendService::ensure_track_export_identity_schema(&conn).expect("create schema");

        let id_a1 =
            BackendService::ensure_track_master_content_id(&conn, "track-a").expect("assign id a");
        let id_a2 =
            BackendService::ensure_track_master_content_id(&conn, "track-a").expect("reuse id a");
        assert_eq!(id_a1, id_a2);

        let id_b =
            BackendService::ensure_track_master_content_id(&conn, "track-b").expect("assign id b");
        assert_ne!(id_a1, id_b);
    }

    #[test]
    fn resolve_manifest_identity_reuses_existing_identity_verbatim() {
        let (_dir, service) = test_service();
        let conn = service.db.connect().expect("connect");
        BackendService::ensure_track_export_identity_schema(&conn).expect("create schema");

        let existing: super::UsbTrackIdentity =
            (Some(11), Some(22), Some(33), Some("/art.jpg".to_string()));
        let resolved = BackendService::resolve_manifest_identity(
            &conn,
            "track-a",
            Some(&existing),
            true,
            999,
            888,
        )
        .expect("resolve identity");
        assert_eq!(resolved, (Some(11), Some(22), Some(33)));
    }

    #[test]
    fn resolve_manifest_identity_assigns_new_identity_when_owns_waveform() {
        let (_dir, service) = test_service();
        let conn = service.db.connect().expect("connect");
        BackendService::ensure_track_export_identity_schema(&conn).expect("create schema");

        let resolved =
            BackendService::resolve_manifest_identity(&conn, "track-a", None, true, 999, 888)
                .expect("resolve identity");
        assert_eq!(resolved.0, Some(999));
        assert!(resolved.1.unwrap() > 0);
        assert_eq!(resolved.2, Some(888));
    }

    #[test]
    fn resolve_manifest_identity_none_when_not_owning_waveform_and_no_existing() {
        let (_dir, service) = test_service();
        let conn = service.db.connect().expect("connect");
        BackendService::ensure_track_export_identity_schema(&conn).expect("create schema");

        let resolved =
            BackendService::resolve_manifest_identity(&conn, "track-a", None, false, 999, 888)
                .expect("resolve identity");
        assert_eq!(resolved, (None, None, None));
    }

    // --- load_export_owned_files / save_export_owned_files ---

    #[test]
    fn export_owned_files_roundtrip_and_missing_key_returns_empty() {
        let (_dir, service) = test_service();
        let empty = service
            .load_export_owned_files("owned_files_missing_key")
            .expect("load missing key");
        assert!(empty.is_empty());

        let paths: std::collections::HashSet<String> =
            ["/Contents/a.mp3".to_string(), "/Contents/b.mp3".to_string()]
                .into_iter()
                .collect();
        service
            .save_export_owned_files("owned_files_key", &paths)
            .expect("save owned files");
        let loaded = service
            .load_export_owned_files("owned_files_key")
            .expect("load owned files");
        assert_eq!(loaded, paths);
    }

    // --- load_playlist_for_export ---

    #[test]
    fn load_playlist_for_export_returns_not_found_for_unknown_playlist() {
        let (_dir, service) = test_service();
        let err = service
            .load_playlist_for_export("does-not-exist")
            .unwrap_err();
        assert!(matches!(err, BackendError::NotFound(_)));
    }

    #[test]
    fn load_playlist_for_export_returns_tracks_in_position_order() {
        let (_dir, service) = test_service();
        let conn = service.db.connect().expect("connect");
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, format_ext, created_at, updated_at)
             VALUES ('t1', 'Song A', 'Artist', '/music/a.mp3', 'mp3', datetime('now'), datetime('now'))",
            [],
        )
        .expect("insert track a");
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, format_ext, created_at, updated_at)
             VALUES ('t2', 'Song B', 'Artist', '/music/b.flac', 'flac', datetime('now'), datetime('now'))",
            [],
        )
        .expect("insert track b");
        // `.m4a`: ALAC (a bit depth) and AAC.
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, format_ext, bit_depth, created_at, updated_at)
             VALUES ('t3', 'Song C', 'Artist', '/music/c.m4a', 'm4a', 24, datetime('now'), datetime('now')),
                    ('t4', 'Song D', 'Artist', '/music/d.m4a', 'm4a', NULL, datetime('now'), datetime('now'))",
            [],
        )
        .expect("insert m4a tracks");
        drop(conn);

        let playlist = service
            .create_playlist(CreatePlaylistRequest {
                name: "Export Me".to_string(),
                folder_id: None,
            })
            .expect("create playlist");
        service
            .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                playlist_id: playlist.playlist_id.clone(),
                track_ids: vec![
                    "t2".to_string(),
                    "t1".to_string(),
                    "t3".to_string(),
                    "t4".to_string(),
                ],
            })
            .expect("add tracks");

        let loaded = service
            .load_playlist_for_export(&playlist.playlist_id)
            .expect("load playlist for export");
        assert_eq!(loaded.name, "Export Me");
        assert_eq!(
            loaded
                .tracks
                .iter()
                .map(|t| t.id.clone())
                .collect::<Vec<_>>(),
            vec!["t2", "t1", "t3", "t4"]
        );
        assert_eq!(loaded.tracks[0].file_name, "b.flac");
        let file_types: Vec<_> = loaded.tracks.iter().map(|t| t.file_type).collect();
        assert_eq!(file_types, vec![Some(5), Some(1), Some(6), Some(4)]);
    }

    // --- verify_exported_files ---

    fn minimal_manifest(usb_root: &Path, track: ExportManifestTrack) -> ExportManifest {
        ExportManifest {
            generated_at: "2024-01-01".to_string(),
            playlist_id: "pl1".to_string(),
            playlist_name: "Playlist".to_string(),
            usb_root: usb_root.to_string_lossy().to_string(),
            options: ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            },
            exported_tracks: 1,
            skipped_tracks: 0,
            warnings: Vec::new(),
            tracks: vec![track],
        }
    }

    fn manifest_track(exported_path: &str) -> ExportManifestTrack {
        ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            id: "t1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: None,
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: None,
            bpm: None,
            key: None,
            source_path: "/source/track.mp3".to_string(),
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
            first_beat_ms: None,
            cues: Vec::new(),
        }
    }

    #[test]
    fn verify_exported_files_errors_when_media_file_missing() {
        let usb_dir = tempdir().expect("usb dir");
        let track = manifest_track("/Contents/missing.mp3");
        let manifest = minimal_manifest(usb_dir.path(), track);
        let err = verify_exported_files(usb_dir.path(), &manifest).unwrap_err();
        assert!(matches!(err, BackendError::Internal(_)));
    }

    #[test]
    fn verify_exported_files_warns_on_missing_artwork_and_analysis_but_passes() {
        let usb_dir = tempdir().expect("usb dir");
        std::fs::create_dir_all(usb_dir.path().join("Contents")).expect("create contents dir");
        std::fs::write(usb_dir.path().join("Contents/track.mp3"), b"data").expect("write media");

        let mut track = manifest_track("/Contents/track.mp3");
        track.artwork_path = Some("/PIONEER/Artwork/missing.jpg".to_string());
        track.waveform_path = Some("/PIONEER/USBANLZ/missing/ANLZ0000.DAT".to_string());
        let manifest = minimal_manifest(usb_dir.path(), track);
        let warnings = verify_exported_files(usb_dir.path(), &manifest).expect("verify outputs");
        assert!(
            warnings
                .iter()
                .any(|w| w.code == "export.verify-artwork-missing")
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.code == "export.verify-analysis-missing")
        );
    }

    #[test]
    fn manifest_validation_accepts_valid_usb_relative_assets() {
        let usb_dir = tempdir().expect("usb dir");
        std::fs::create_dir_all(usb_dir.path().join("Contents")).expect("create contents dir");
        std::fs::write(usb_dir.path().join("Contents/track.mp3"), b"data").expect("write media");
        std::fs::create_dir_all(usb_dir.path().join("PIONEER/Artwork/00001"))
            .expect("create artwork dir");
        std::fs::write(usb_dir.path().join("PIONEER/Artwork/00001/a1.jpg"), b"jpg")
            .expect("write artwork");
        std::fs::create_dir_all(usb_dir.path().join("PIONEER/USBANLZ/P001/00000001"))
            .expect("create analysis dir");
        for ext in ["DAT", "EXT", "2EX"] {
            std::fs::write(
                usb_dir
                    .path()
                    .join(format!("PIONEER/USBANLZ/P001/00000001/ANLZ0000.{ext}")),
                crate::service::anlz_read::empty_anlz_file(),
            )
            .expect("write analysis");
        }

        let mut track = manifest_track("/Contents/track.mp3");
        track.owns_artwork = true;
        track.artwork_path = Some("/PIONEER/Artwork/00001/a1.jpg".to_string());
        track.owns_waveform = true;
        track.waveform_path = Some("/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT".to_string());
        let manifest = minimal_manifest(usb_dir.path(), track);

        validate_export_manifest_before_db_write(usb_dir.path(), &manifest, true)
            .expect("valid manifest should pass");
    }

    #[test]
    fn manifest_validation_rejects_unsafe_media_path_before_db_write() {
        let usb_dir = tempdir().expect("usb dir");
        let track = manifest_track("../outside.mp3");
        let manifest = minimal_manifest(usb_dir.path(), track);

        let err =
            validate_export_manifest_before_db_write(usb_dir.path(), &manifest, false).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(msg, details) => {
                assert!(msg.render_english().contains("manifest invariant"));
                assert_eq!(details["validationType"], "export_manifest_invariant");
                assert_eq!(
                    details["statusText"],
                    "Export blocked: manifest invariant check failed."
                );
                assert!(
                    details["issues"]
                        .as_array()
                        .expect("issues array")
                        .iter()
                        .any(|issue| issue.as_str().unwrap_or_default().contains("media path"))
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn manifest_validation_rejects_missing_media_when_files_are_required() {
        let usb_dir = tempdir().expect("usb dir");
        let track = manifest_track("/Contents/missing.mp3");
        let manifest = minimal_manifest(usb_dir.path(), track);

        let err =
            validate_export_manifest_before_db_write(usb_dir.path(), &manifest, true).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(_, details) => {
                assert!(
                    details["issues"]
                        .as_array()
                        .expect("issues array")
                        .iter()
                        .any(|issue| issue.as_str().unwrap_or_default().contains("media file"))
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn manifest_validation_rejects_media_path_collisions_for_distinct_tracks() {
        let usb_dir = tempdir().expect("usb dir");
        let first = manifest_track("/Contents/Artist/track.mp3");
        let mut second = manifest_track("/Contents/Artist/track.mp3");
        second.id = "t2".to_string();
        let mut manifest = minimal_manifest(usb_dir.path(), first);
        manifest.exported_tracks = 2;
        manifest.tracks.push(second);

        let err =
            validate_export_manifest_before_db_write(usb_dir.path(), &manifest, false).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(_, details) => {
                assert!(
                    details["issues"]
                        .as_array()
                        .expect("issues array")
                        .iter()
                        .any(|issue| issue
                            .as_str()
                            .unwrap_or_default()
                            .contains("media path collision"))
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn manifest_validation_allows_same_track_repeated_in_playlist() {
        let usb_dir = tempdir().expect("usb dir");
        let first = manifest_track("/Contents/Artist/track.mp3");
        let second = manifest_track("/Contents/Artist/track.mp3");
        let mut manifest = minimal_manifest(usb_dir.path(), first);
        manifest.exported_tracks = 2;
        manifest.tracks.push(second);

        validate_export_manifest_before_db_write(usb_dir.path(), &manifest, false)
            .expect("same track repeated at the same path should remain exportable");
    }

    #[test]
    fn manifest_validation_blocks_mirror_prune_when_tracks_were_skipped() {
        let usb_dir = tempdir().expect("usb dir");
        let track = manifest_track("/Contents/track.mp3");
        let mut manifest = minimal_manifest(usb_dir.path(), track);
        manifest.options.prune_stale = true;
        manifest.skipped_tracks = 1;

        let err =
            validate_export_manifest_before_db_write(usb_dir.path(), &manifest, false).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(_, details) => {
                assert!(
                    details["issues"]
                        .as_array()
                        .expect("issues array")
                        .iter()
                        .any(|issue| issue
                            .as_str()
                            .unwrap_or_default()
                            .contains("mirror export cannot safely prune"))
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn manifest_validation_rejects_empty_manifest_after_all_tracks_skipped() {
        let usb_dir = tempdir().expect("usb dir");
        let mut manifest = minimal_manifest(usb_dir.path(), manifest_track("/Contents/track.mp3"));
        manifest.exported_tracks = 0;
        manifest.skipped_tracks = 1;
        manifest.tracks.clear();

        let err =
            validate_export_manifest_before_db_write(usb_dir.path(), &manifest, false).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(_, details) => {
                assert!(
                    details["issues"]
                        .as_array()
                        .expect("issues array")
                        .iter()
                        .any(|issue| issue
                            .as_str()
                            .unwrap_or_default()
                            .contains("no exportable tracks"))
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    // --- post-prune manifest re-validation (#7) ---

    #[test]
    fn manifest_validation_after_prune_passes_when_every_referenced_file_survived() {
        let usb_dir = tempdir().expect("usb dir");
        std::fs::create_dir_all(usb_dir.path().join("Contents")).expect("contents dir");
        std::fs::write(usb_dir.path().join("Contents/track.mp3"), b"audio").expect("media");
        let manifest = minimal_manifest(usb_dir.path(), manifest_track("/Contents/track.mp3"));

        validate_export_manifest_after_prune(usb_dir.path(), &manifest)
            .expect("intact export must pass the post-prune check");
    }

    #[test]
    fn manifest_validation_after_prune_flags_a_media_file_the_prune_removed() {
        let usb_dir = tempdir().expect("usb dir");
        // Manifest references /Contents/track.mp3 but it is not on disk -- as if
        // the mirror-mode stale-file prune wrongly deleted it.
        let manifest = minimal_manifest(usb_dir.path(), manifest_track("/Contents/track.mp3"));

        let err = validate_export_manifest_after_prune(usb_dir.path(), &manifest).unwrap_err();
        match err {
            BackendError::ValidationWithDetails(msg, details) => {
                assert!(
                    msg.render_english()
                        .contains("stale-file prune removed a file")
                );
                assert_eq!(details["validationType"], "export_manifest_post_prune");
                assert_eq!(
                    details["statusText"],
                    "Export finished with errors: the stale-file prune removed a file the exported playlist still references — the USB databases were written; restore from the pre-export backup."
                );
                assert!(
                    details["issues"]
                        .as_array()
                        .expect("issues array")
                        .iter()
                        .any(|issue| issue.as_str().unwrap_or_default().contains("media file"))
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    // --- free-space preflight (#3) ---

    #[test]
    fn export_space_shortfall_trips_only_when_estimate_plus_headroom_exceeds_free() {
        assert_eq!(export_space_shortfall(0, u64::MAX), None);
        // Estimate alone would fit, but the fixed headroom pushes it over.
        assert!(export_space_shortfall(10, 20).is_some());
        let (required, available) = export_space_shortfall(5_000_000_000, 1_000_000_000)
            .expect("a 5 GB estimate cannot fit in 1 GB free");
        assert!(required > available);
        assert_eq!(available, 1_000_000_000);
    }

    #[test]
    fn the_format_notice_says_what_export_converts_and_refuses() {
        let labels = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(format_notice(&[], &[]), (None, false));
        assert_eq!(
            format_notice(&labels(&["MP3 320", "MP3 320"]), &[]),
            (
                Some("2 tracks will be converted to MP3 320 on export".to_string()),
                false
            )
        );
        assert_eq!(
            format_notice(&labels(&["MP3 320"]), &labels(&["AAC", "AAC", "AAC"])),
            (
                Some(
                    "1 track will be converted to MP3 320 on export · 3 AAC tracks can't go on \
                     this USB; export is blocked"
                        .to_string()
                ),
                true
            )
        );
        assert_eq!(
            format_notice(&labels(&["AIFF", "WAV"]), &labels(&["AAC", "MP3"])),
            (
                Some(
                    "2 tracks will be converted on export · 2 tracks can't go on this USB; \
                     export is blocked"
                        .to_string()
                ),
                true
            )
        );
    }

    #[test]
    fn estimate_export_new_bytes_counts_new_audio_and_skips_files_already_on_usb() {
        let root = tempdir().expect("root");
        let media_src = root.path().join("src");
        let media_root = root.path().join("usb/Contents");
        std::fs::create_dir_all(&media_src).expect("src dir");
        std::fs::create_dir_all(&media_root).expect("contents dir");

        // Already on the USB by the staged PDB's track list, under whatever
        // file name the earlier export gave it.
        let present_src = media_src.join("present.mp3");
        std::fs::write(&present_src, vec![0u8; 4096]).expect("present src");
        let on_usb = UsbTrackSizes {
            by_fingerprint: content_fingerprint_key(Some(4096), "Present", "Artist")
                .into_iter()
                .collect(),
            ..Default::default()
        };

        let new_src = media_src.join("new.mp3");
        std::fs::write(&new_src, vec![0u8; 10_000]).expect("new src");

        let mut present = make_track();
        present.id = "present".to_string();
        present.title = "Present".to_string();
        present.file_path = present_src.to_string_lossy().to_string();
        present.waveform_peaks_path = None;
        present.artwork_path = None;

        let mut new_track = make_track();
        new_track.id = "new".to_string();
        new_track.title = "New".to_string();
        new_track.file_path = new_src.to_string_lossy().to_string();
        new_track.waveform_peaks_path = None;
        new_track.artwork_path = None;

        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![present, new_track],
        };
        let options = ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        };

        assert_eq!(
            estimate_export_new_bytes(
                &root.path().join("usb"),
                &media_root,
                &playlist,
                &options,
                &on_usb
            ),
            10_000
        );
    }

    #[test]
    fn estimate_export_new_bytes_adds_analysis_bundle_bytes_only_when_requested() {
        let root = tempdir().expect("root");
        let media_src = root.path().join("src");
        let media_root = root.path().join("usb/Contents");
        std::fs::create_dir_all(&media_src).expect("src dir");
        std::fs::create_dir_all(&media_root).expect("contents dir");

        let src = media_src.join("song.mp3");
        std::fs::write(&src, vec![0u8; 1000]).expect("src");
        let dat = media_src.join("song.DAT");
        std::fs::write(&dat, vec![0u8; 200]).expect("dat");
        std::fs::write(media_src.join("song.EXT"), vec![0u8; 50]).expect("ext");
        std::fs::write(media_src.join("song.2EX"), vec![0u8; 25]).expect("2ex");

        let mut track = make_track();
        track.file_path = src.to_string_lossy().to_string();
        track.waveform_peaks_path = Some(dat.to_string_lossy().to_string());
        track.artwork_path = None;

        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![track],
        };

        let without = ExportToUsbOptions {
            include_analysis: false,
            include_artwork: false,
            ..Default::default()
        };
        assert_eq!(
            estimate_export_new_bytes(
                &root.path().join("usb"),
                &media_root,
                &playlist,
                &without,
                &UsbTrackSizes::default()
            ),
            1000
        );

        let with = ExportToUsbOptions {
            include_analysis: true,
            include_artwork: false,
            ..Default::default()
        };
        assert_eq!(
            estimate_export_new_bytes(
                &root.path().join("usb"),
                &media_root,
                &playlist,
                &with,
                &UsbTrackSizes::default()
            ),
            1000 + 200 + 50 + 25
        );
    }

    #[test]
    fn estimate_playlist_copy_uses_recorded_sizes_and_the_staged_track_list() {
        let root = tempdir().expect("root");
        let usb_root = root.path().join("usb");

        // No file exists anywhere: the estimate runs on recorded data alone.
        let mut on_drive = make_track();
        on_drive.title = "On Drive".to_string();
        on_drive.file_path = "/music/on_drive.mp3".to_string();
        on_drive.file_size_bytes = Some(3_000);
        let mut new_track = make_track();
        new_track.title = "New".to_string();
        new_track.file_path = "/music/new.mp3".to_string();
        new_track.file_size_bytes = Some(4_000);
        let mut unknown = make_track();
        unknown.title = "Unknown".to_string();
        unknown.file_path = "/music/unknown.mp3".to_string();
        unknown.file_size_bytes = None;

        let on_usb = UsbTrackSizes {
            by_fingerprint: content_fingerprint_key(Some(3_000), "On Drive", "Artist")
                .into_iter()
                .collect(),
            ..Default::default()
        };

        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![on_drive, new_track, unknown],
        };
        let estimate = estimate_playlist_copy(&usb_root, &playlist, &on_usb);
        assert_eq!(estimate.bytes, 4_000);
        assert_eq!(
            estimate.tracks, 1,
            "listed and size-less tracks add nothing"
        );
    }

    #[test]
    fn estimate_playlist_copy_matches_by_track_data_not_file_name() {
        let root = tempdir().expect("root");
        let usb_root = root.path().join("usb");

        // Exported earlier under a `-1` name the plain target doesn't predict.
        let mut suffixed = make_track();
        suffixed.title = "Live Vol. 1".to_string();
        suffixed.file_path = "/music/Artist - Album - Live Vol. 1.mp3".to_string();
        suffixed.file_size_bytes = Some(5_000);
        // A different track whose file name differs only by punctuation.
        let mut similar = make_track();
        similar.title = "Live Vol-1".to_string();
        similar.file_path = "/music/Artist - Album - Live Vol-1.mp3".to_string();
        similar.file_size_bytes = Some(6_000);
        // Exported earlier, but the source file has changed since.
        let mut changed = make_track();
        changed.title = "Changed".to_string();
        changed.file_path = "/music/Artist - Album - Changed.mp3".to_string();
        changed.file_size_bytes = Some(7_000);

        let on_usb = UsbTrackSizes {
            by_fingerprint: [
                content_fingerprint_key(Some(5_000), "Live Vol. 1", "Artist"),
                content_fingerprint_key(Some(6_000), "Live Vol-1", "Artist"),
                content_fingerprint_key(Some(6_500), "Changed", "Artist"),
            ]
            .into_iter()
            .flatten()
            .collect(),
            ..Default::default()
        };

        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![suffixed, similar, changed],
        };
        let estimate = estimate_playlist_copy(&usb_root, &playlist, &on_usb);
        assert_eq!(estimate.tracks, 1, "only the changed track is copied");
        assert_eq!(estimate.bytes, 7_000);
    }

    #[test]
    fn estimate_playlist_copy_falls_back_to_the_target_path_without_a_fingerprint() {
        let root = tempdir().expect("root");
        let usb_root = root.path().join("usb");

        // A blank title gives no fingerprint.
        let mut untitled = make_track();
        untitled.title = "  ".to_string();
        untitled.file_path = "/music/untitled.mp3".to_string();
        untitled.file_size_bytes = Some(2_000);
        let target = exported_media_target_path(
            &usb_root.join("Contents"),
            Path::new(&untitled.file_path),
            &untitled.artist,
            untitled.album.as_deref(),
            &untitled.title,
            "mp3",
        );
        let rel = target.strip_prefix(&usb_root).expect("under usb root");
        let on_usb = UsbTrackSizes {
            by_path: [(usb_track_size_key(&rel.to_string_lossy()), 2_000)]
                .into_iter()
                .collect(),
            ..Default::default()
        };

        let playlist = ExportPlaylistData {
            id: "pl1".to_string(),
            name: "Playlist".to_string(),
            tracks: vec![untitled],
        };
        assert_eq!(
            estimate_playlist_copy(&usb_root, &playlist, &on_usb).tracks,
            0
        );
    }

    // --- export_to_usb validation paths ---

    #[test]
    fn export_to_usb_rejects_empty_playlist_id() {
        let (_dir, service) = test_service();
        let err = service
            .export_to_usb(ExportToUsbRequest {
                usb_root: None,
                playlist_id: "   ".to_string(),
                options: None,
                sort: None,
            })
            .unwrap_err();
        assert!(matches!(err, BackendError::Internal(_)));
    }

    #[test]
    fn export_to_usb_rejects_usb_root_that_is_a_file_not_a_directory() {
        let (_dir, service) = test_service();
        let file = tempfile::NamedTempFile::new().expect("tempfile");
        let err = service
            .export_to_usb(ExportToUsbRequest {
                usb_root: Some(file.path().to_string_lossy().to_string()),
                playlist_id: "pl1".to_string(),
                options: None,
                sort: None,
            })
            .unwrap_err();
        assert!(matches!(err, BackendError::NotFound(_)));
    }

    #[test]
    fn export_to_usb_rejects_playlist_with_no_tracks() {
        let (_dir, service) = test_service();
        let usb_dir = tempdir().expect("usb dir");
        let playlist = service
            .create_playlist(CreatePlaylistRequest {
                name: "Empty".to_string(),
                folder_id: None,
            })
            .expect("create playlist");
        let err = service
            .export_to_usb(ExportToUsbRequest {
                usb_root: Some(usb_dir.path().to_string_lossy().to_string()),
                playlist_id: playlist.playlist_id,
                options: None,
                sort: None,
            })
            .unwrap_err();
        assert!(matches!(err, BackendError::Validation(_)));
    }

    #[test]
    fn export_to_usb_blocks_when_a_playlist_track_lives_under_a_missing_source_root() {
        let (_dir, service) = test_service();
        let usb_dir = tempdir().expect("usb dir");
        let missing_root = "/definitely/gone/library";

        let conn = service.db.connect().expect("connect");
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, format_ext, created_at, updated_at)
             VALUES ('t1', 'Song', 'Artist', ?1, 'mp3', datetime('now'), datetime('now'))",
            [format!("{missing_root}/set/track.mp3")],
        )
        .expect("insert track");
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, datetime('now'))",
            rusqlite::params![
                crate::service::SETTING_UI_SOURCE_ROOTS,
                format!("[\"{missing_root}\"]")
            ],
        )
        .expect("seed source root");
        drop(conn);

        let playlist = service
            .create_playlist(CreatePlaylistRequest {
                name: "Set".to_string(),
                folder_id: None,
            })
            .expect("create playlist");
        service
            .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                playlist_id: playlist.playlist_id.clone(),
                track_ids: vec!["t1".to_string()],
            })
            .expect("add track");

        let err = service
            .export_to_usb(ExportToUsbRequest {
                usb_root: Some(usb_dir.path().to_string_lossy().to_string()),
                playlist_id: playlist.playlist_id,
                options: None,
                sort: None,
            })
            .unwrap_err();
        match err {
            BackendError::ValidationWithDetails(_, details) => {
                assert_eq!(details["validationType"], "source_root_missing");
                assert_eq!(details["missingRoots"][0], missing_root);
                assert_eq!(
                    details["statusText"],
                    format!(
                        "Export blocked: source folder is missing: {missing_root}. Relocate or remove it first."
                    )
                );
            }
            other => panic!("expected source_root_missing validation, got {other:?}"),
        }
    }

    #[test]
    fn export_to_usb_refuses_a_read_only_usb() {
        let (_dir, service) = test_service();
        let usb_dir = tempdir().expect("usb tempdir");
        let mut read_only = std::fs::metadata(usb_dir.path())
            .expect("metadata")
            .permissions();
        read_only.set_readonly(true);
        std::fs::set_permissions(usb_dir.path(), read_only.clone()).expect("set read-only");
        // Root writes anyway, so there's nothing to refuse.
        let root_writes = super::can_write_file_at(usb_dir.path());

        let result = service.export_to_usb(ExportToUsbRequest {
            usb_root: Some(usb_dir.path().to_string_lossy().to_string()),
            playlist_id: "any".to_string(),
            options: None,
            sort: None,
        });

        #[allow(clippy::permissions_set_readonly_false)]
        read_only.set_readonly(false);
        std::fs::set_permissions(usb_dir.path(), read_only).expect("restore permissions");
        if root_writes {
            return;
        }
        match result.unwrap_err() {
            BackendError::ValidationWithDetails(_, details) => {
                assert_eq!(details["validationType"], "usb_read_only");
                assert_eq!(
                    details["statusText"],
                    "USB is read-only. Remount as read-write before export."
                );
            }
            other => panic!("expected usb_read_only validation, got {other:?}"),
        }
    }

    #[test]
    fn playlists_state_without_a_selected_usb_reports_every_playlist_unlocked() {
        let (_dir, service) = test_service();
        service
            .create_playlist(CreatePlaylistRequest {
                name: "Set A".to_string(),
                folder_id: None,
            })
            .expect("create playlist");

        let state = service.playlists_state().expect("playlists state");

        assert_eq!(state.playlist_usb_export_status.len(), 1);
        let status = &state.playlist_usb_export_status[0];
        assert!(!status.same_name_exists_on_usb);
        assert!(!status.locks_reorder);
    }

    #[test]
    fn normalize_playlist_name_for_compare_trims_and_lowercases() {
        assert_eq!(
            normalize_playlist_name_for_compare("  My Playlist  "),
            "my playlist"
        );
        assert_eq!(
            normalize_playlist_name_for_compare("ALREADY LOWER"),
            "already lower"
        );
    }

    #[test]
    fn playlist_locks_reorder_on_export_only_when_additive_and_same_name_exists() {
        assert!(!playlist_locks_reorder_on_export(true, true));
        assert!(!playlist_locks_reorder_on_export(true, false));
        assert!(!playlist_locks_reorder_on_export(false, false));
        assert!(playlist_locks_reorder_on_export(false, true));
    }

    fn tree_row(id: u32, parent_id: u32, is_folder: bool, name: &str) -> PdbPlaylistTreeRow {
        PdbPlaylistTreeRow {
            id,
            parent_id,
            sort_order: 0,
            is_folder,
            name: name.to_string(),
        }
    }

    #[test]
    fn batch_export_folder_status_follows_its_playlists() {
        use crate::models::BatchExportFolderStatus as Folder;
        use crate::models::BatchExportStatus::{New, OnStick, OnStickChanged};
        use crate::service::export::batch_export_folder_status;
        assert_eq!(batch_export_folder_status([New, New]), Folder::New);
        assert_eq!(
            batch_export_folder_status([OnStick, OnStick]),
            Folder::OnStick
        );
        assert_eq!(
            batch_export_folder_status([OnStick, OnStickChanged]),
            Folder::OnStickChanged
        );
        assert_eq!(
            batch_export_folder_status([OnStickChanged, New]),
            Folder::Partly
        );
        assert_eq!(batch_export_folder_status([OnStick, New]), Folder::Partly);
    }

    #[test]
    fn usb_playlist_names_match_top_level_by_name_anywhere_and_folders_by_path() {
        let parsed = ParsedPdb {
            playlist_tree: vec![
                tree_row(1, 0, true, "My Folder"),
                tree_row(2, 1, false, "Nested Set"),
                tree_row(3, 0, false, "Top Level"),
            ],
            ..Default::default()
        };
        let edb_path = |folders: &[&str], name: &str| crate::pdb_reader::PlaylistPath {
            folders: folders.iter().map(|f| f.to_string()).collect(),
            name: name.to_string(),
        };
        let names = usb_playlist_names_for_export_compare(
            Some(&parsed),
            [edb_path(&["Sets"], "Only In eDB")],
        );

        // A top-level library playlist matches by name in any folder.
        assert!(names.contains("  nested SET ", None));
        assert!(names.contains("Top Level", None));
        assert!(names.contains("Only In eDB", None));
        assert!(!names.contains("My Folder", None));
        // One in library folders matches its whole path only.
        assert!(names.contains("Nested Set", Some("My Folder")));
        assert!(!names.contains("Nested Set", Some("Other")));
        assert!(!names.contains("Top Level", Some("My Folder")));
        assert!(names.contains("Only In eDB", Some("sets")));
    }

    fn make_playlist(id: &str, name: &str) -> Playlist {
        Playlist {
            id: id.to_string(),
            name: name.to_string(),
            source: "app".to_string(),
            last_exported_at: None,
            last_exported_usb_root: None,
            last_exported_track_count: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            imported_from: None,
            last_exported_usb_name: None,
            delete_confirm_text: String::new(),
            export_status_text: String::new(),
            export_status_tooltip: None,
            folder_id: None,
            folder_path: None,
        }
    }

    #[test]
    fn export_button_names_a_named_drive_and_falls_back_to_its_folder() {
        let named = tempfile::tempdir().expect("named drive");
        crate::service::usb::identity::write_drive_name(named.path(), "CLUB_STICK")
            .expect("name drive");
        let root = named.path().to_string_lossy().to_string();
        assert_eq!(usb_drive_label(&root).as_deref(), Some("CLUB_STICK"));
        let status = compute_playlist_usb_export_status(
            &[make_playlist("p1", "Set")],
            &UsbPlaylistNames::default(),
            true,
            Some(&root),
        );
        assert_eq!(status[0].export_button_text, "Export to USB: CLUB_STICK");

        // No name on the drive: its folder name, as before.
        assert_eq!(
            usb_drive_label("/media/user/USB_STICK_2").as_deref(),
            Some("USB_STICK_2")
        );
    }

    #[test]
    fn compute_playlist_usb_export_status_without_a_usb_asks_for_one() {
        let local_playlists = vec![make_playlist("p1", "My Set")];
        let status = compute_playlist_usb_export_status(
            &local_playlists,
            &UsbPlaylistNames::default(),
            false,
            None,
        );
        assert!(!status[0].usb_selected);
        assert_eq!(status[0].export_button_text, "Select USB first");
        assert_eq!(
            status[0].export_button_title,
            "Select a valid USB folder first"
        );
    }

    #[test]
    fn the_sidebar_mark_means_on_this_usb_or_exported_before() {
        let exported = Playlist {
            last_exported_at: Some("2026-04-07T10:00:00Z".to_string()),
            ..make_playlist("p1", "My Set")
        };
        let playlists = vec![exported, make_playlist("p2", "Brand New")];
        let mark = |usb_names: &[&str], usb_root: Option<&str>| -> Vec<Option<String>> {
            let names = UsbPlaylistNames::top_level(usb_names);
            compute_playlist_usb_export_status(&playlists, &names, true, usb_root)
                .into_iter()
                .map(|status| status.mark_label)
                .collect()
        };
        // No USB: exported before.
        assert_eq!(mark(&[], None), [Some("Exported to USB".to_string()), None]);
        // A USB: only what's on it, whether or not it was exported before.
        assert_eq!(
            mark(&["Brand New"], Some("/media/user/USB")),
            [None, Some("On this USB".to_string())]
        );
    }

    #[test]
    fn the_export_status_line_says_where_and_when_the_playlist_was_exported() {
        use crate::service::playlists::{export_status_text, export_status_tooltip};
        let exported_at = "2026-04-07T10:00:00Z";
        let when = crate::utils::local_date_time(exported_at);
        let exported = Playlist {
            last_exported_at: Some(exported_at.to_string()),
            last_exported_usb_root: Some("/OTHER_USB".to_string()),
            last_exported_track_count: Some(2),
            ..make_playlist("p1", "My Set")
        };
        let named = Playlist {
            last_exported_usb_name: Some("GIG STICK".to_string()),
            last_exported_track_count: Some(1),
            ..exported.clone()
        };
        let unknown = Playlist {
            last_exported_usb_root: None,
            last_exported_track_count: None,
            ..exported.clone()
        };
        let fresh = make_playlist("p2", "Brand New");

        assert_eq!(
            export_status_text(&exported),
            format!("Last exported {when} to /OTHER_USB (2 tracks).")
        );
        assert_eq!(
            export_status_text(&named),
            format!("Last exported {when} to GIG STICK (1 track).")
        );
        assert_eq!(
            export_status_text(&unknown),
            format!("Last exported {when} (unknown track count).")
        );
        assert_eq!(export_status_text(&fresh), "Not exported yet.");
        // The folder is the tooltip only when the line names the USB.
        assert_eq!(export_status_tooltip(&exported), None);
        assert_eq!(export_status_tooltip(&named).as_deref(), Some("/OTHER_USB"));

        let playlists = vec![exported, fresh];
        let lines = |usb_root: Option<&str>| -> Vec<String> {
            let names = UsbPlaylistNames::top_level(&["Brand New"]);
            compute_playlist_usb_export_status(&playlists, &names, true, usb_root)
                .into_iter()
                .map(|status| status.export_status_text)
                .collect()
        };
        assert_eq!(
            lines(None),
            [
                format!("Last exported {when} to /OTHER_USB (2 tracks)."),
                "Not exported yet.".to_string()
            ]
        );
        assert_eq!(
            lines(Some("/media/user/USB")),
            [
                format!("Not on this USB. Last exported {when} to /OTHER_USB (2 tracks)."),
                "On this USB.".to_string()
            ]
        );
    }

    #[test]
    fn compute_playlist_usb_export_status_flags_reorder_lock_only_for_additive_collision() {
        let local_playlists = vec![
            make_playlist("p1", "My Set"),
            make_playlist("p2", "Brand New"),
        ];
        let usb_names = UsbPlaylistNames::top_level(&["My Set"]);

        let additive = compute_playlist_usb_export_status(
            &local_playlists,
            &usb_names,
            false,
            Some("/media/user/USB_TRY"),
        );
        let p1 = additive.iter().find(|s| s.playlist_id == "p1").unwrap();
        let p2 = additive.iter().find(|s| s.playlist_id == "p2").unwrap();
        assert!(p1.same_name_exists_on_usb);
        assert!(p1.locks_reorder);
        assert_eq!(
            p1.reorder_lock_tooltip.as_deref(),
            Some(
                "Won't reorder on USB — \"My Set\" already exists there, and additive export keeps \
                 its existing track order unchanged. New tracks are still added in your chosen order."
            )
        );
        assert_eq!(
            p1.export_button_text,
            "Append to (My Set) on USB: (USB_TRY)"
        );
        assert_eq!(
            p1.export_button_title,
            "Append current playlist tracks to existing USB playlist \"My Set\""
        );
        assert!(!p2.same_name_exists_on_usb);
        assert!(!p2.locks_reorder);
        assert_eq!(p2.reorder_lock_tooltip, None);
        assert_eq!(p2.export_button_text, "Export to USB: USB_TRY");
        assert_eq!(
            p2.export_button_title,
            "Export current playlist to selected USB"
        );

        let mirror = compute_playlist_usb_export_status(
            &local_playlists,
            &usb_names,
            true,
            Some("/media/user/USB_TRY"),
        );
        let p1_mirror = mirror.iter().find(|s| s.playlist_id == "p1").unwrap();
        assert!(p1_mirror.same_name_exists_on_usb);
        assert!(!p1_mirror.locks_reorder);
        assert_eq!(p1_mirror.export_button_text, "Export to USB: USB_TRY");
    }

    #[test]
    fn usb_root_last_segment_takes_trailing_dir_across_separators() {
        assert_eq!(
            usb_root_last_segment("/media/user/USB_TRY"),
            Some("USB_TRY".to_string())
        );
        assert_eq!(
            usb_root_last_segment("/media/user/USB_TRY/"),
            Some("USB_TRY".to_string())
        );
        assert_eq!(
            usb_root_last_segment("E:\\DJ SETS\\"),
            Some("DJ SETS".to_string())
        );
        assert_eq!(usb_root_last_segment("/"), None);
        assert_eq!(usb_root_last_segment("   "), None);
    }
}
