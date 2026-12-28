//! Export to USB implementation.

use super::export_helpers::{
    AnalysisBundlePlan, EdbPlaylistWrite, ExportManifest, ExportManifestTrack, ExportPlaylistData,
    ExportTrackData, FileCloser, PdbPlaylistWrite, PlaylistPlacement, WriteExportPdbResult,
    WrittenEdbPlaylist, WrittenPdbPlaylist, analysis_bundle_claimable, build_pdb_for_playlists,
    canonical_artwork_target_paths, collect_manifest_referenced_paths, copy_if_different,
    copy_wav_normalized_if_needed, ensure_analysis_bundle_ppth, estimated_artwork_bytes,
    export_artwork_for_player, exported_media_target_path, exported_media_target_path_with_ordinal,
    is_safe_export_owned_path, normalize_owned_export_path, plan_analysis_bundle_for_track,
    plan_analysis_bundle_onto, plan_artwork_for_player, prune_stale_export_owned_files,
    remove_orphaned_dropped_tracks_from_dbs, stable_u32_hash, to_usb_relative_path,
    track_row_files, usb_path_key, usb_relative_path, verify_edb_content,
    verify_edb_content_with_conn, verify_pdb_content, write_analysis_bundle,
    write_edb_playlists_in, write_pdb_playlists_in,
};
use super::export_log::{UsbExportLogRecord, append_export_log_record, build_export_log_record};
use super::track_matching::{ContentFingerprint, content_fingerprint_key};
use super::transcode_export::{
    ExportFile, SourceFacts, estimated_transcode_bytes, goes_as_transcode_only, plan_export_files,
    prepare_transcode_bundle, use_transcode,
};
use super::usb::cache::PlaylistTrackKey;
use super::usb::export_stamps::{
    ExportedPlaylistStamp, own_master_db_id, with_exports_from_other_computers,
};
use super::usb::staging;
use super::usb::track_facts::{UsbTrackFact, UsbTrackFacts, UsbTrackIdentity};
use super::usb::vendor_compat::{USB_CONTENTS_DIR, USB_CONTENTS_PREFIX, VendorDir};
use super::{
    BackendService, SETTING_EXPORT_MASTER_DB_ID, export_prune_stale_setting, has_core_analysis, now,
};
use crate::audio::{AudioFormat, same_format_extension};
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
use crate::service::usb::staging::open_edb_from_usb_root;
use crate::service::usb::stick_files::{
    analysis_bundle_usable, load_existing_analysis_paths_by_content_path,
    load_existing_analysis_paths_by_content_path_with_conn,
    load_existing_analysis_paths_by_pdb_track_path,
};
use crate::track_formats::{export_extension, is_player_extension};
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
            .get(&usb_path_key(&candidate.to_string_lossy()))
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

    if !is_safe_export_owned_path(usb_root, &normalized) || !normalized.starts_with(expected_prefix)
    {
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
                &VendorDir::of(usb_root).artwork_prefix(),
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
                &VendorDir::of(usb_root).analysis_prefix(),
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

/// Extra bytes kept free beyond the estimate, for what it leaves out or gets
/// slightly wrong: "Space estimate" in `docs/USB_EXPORT.md` has every part,
/// its formula and how it measures against real exports.
const EXPORT_FREE_SPACE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;

/// What one new track adds to the eDB, all its rows and index entries
/// together, and to the PDB: upper bounds, checked by a test against real
/// exports. A comment comes on top ([`new_track_rows_bytes`]).
const EDB_NEW_TRACK_BYTES: u64 = 1024;
const PDB_NEW_TRACK_BYTES: u64 = 1024;
/// What one new playlist entry adds to the eDB with its index entries (the
/// PDB's 12-byte row is within it).
const NEW_ENTRY_BYTES: u64 = 96;
/// Both databases grow in pages of this size.
const DATABASE_PAGE_BYTES: u64 = crate::pdb::convention::PAGE_SIZE as u64;

/// One or more files an export writes together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpaceWrite {
    bytes: u64,
    /// How many files `bytes` is spread over; each takes whole clusters.
    files: u64,
    /// The size of the file on the stick this one is written over.
    replaces: u64,
}

impl SpaceWrite {
    fn new_files(bytes: u64, files: u64) -> Self {
        Self {
            bytes,
            files,
            replaces: 0,
        }
    }

    /// `source` copied over `target`.
    fn copy(source: &Path, target: &Path) -> Self {
        let len = |path: &Path| std::fs::metadata(path).map_or(0, |meta| meta.len());
        Self {
            bytes: len(source),
            files: 1,
            replaces: len(target),
        }
    }

    /// The space it takes on a filesystem with clusters of `cluster` bytes.
    fn space(&self, cluster: u64) -> u64 {
        let round = |bytes| super::export_purge::cluster_round_up(bytes, cluster);
        (round(self.bytes) + self.files.saturating_sub(1) * cluster)
            .saturating_sub(round(self.replaces))
    }
}

/// What an export writes and frees, for [`estimate_export_space`]: the export
/// page fills it from the databases ([`page_track_writes`]), the export from
/// its plan (`BackendService::ensure_export_space`).
struct ExportSpaceRequest<'a> {
    usb_root: &'a Path,
    writes: &'a [SpaceWrite],
    /// What the new rows add to the two databases.
    database_growth: u64,
    /// What the purge or the mirror deletes before the copy.
    freed: u64,
}

/// What an export needs and frees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExportSpace {
    /// Audio, analysis and artwork, in whole clusters.
    bytes_to_copy: u64,
    /// The databases' growth, and the copy of one of them its write-back
    /// keeps beside the old file.
    database_bytes: u64,
    freed: u64,
}

impl ExportSpace {
    /// `(required, available)` when the export does not fit with the
    /// free-space headroom; `None` when it fits or the free space is unknown.
    fn shortfall(&self, free_bytes: Option<u64>) -> Option<(u64, u64)> {
        export_space_shortfall(
            self.bytes_to_copy.saturating_add(self.database_bytes),
            free_bytes?.saturating_add(self.freed),
        )
    }
}

/// The one space calculation: the export page's rows, the playlist heading
/// and the export's own check all use it.
fn estimate_export_space(request: &ExportSpaceRequest<'_>) -> ExportSpace {
    let cluster = super::usb::root::cluster_size(request.usb_root);
    ExportSpace {
        bytes_to_copy: request
            .writes
            .iter()
            .map(|write| write.space(cluster))
            .sum(),
        database_bytes: request.database_growth.div_ceil(DATABASE_PAGE_BYTES) * DATABASE_PAGE_BYTES
            + largest_database_file_size(request.usb_root),
        freed: request.freed,
    }
}

/// The larger of the stick's two database files: the write-back copies each
/// beside the old one before it replaces it, one at a time.
fn largest_database_file_size(usb_root: &Path) -> u64 {
    [staging::DbKind::Pdb, staging::DbKind::Edb]
        .into_iter()
        .filter_map(|kind| std::fs::metadata(staging::vendor_path(usb_root, kind)).ok())
        .map(|meta| meta.len())
        .max()
        .unwrap_or(0)
}

/// `fixed` bytes of a new track's rows, and its comment, the one text without
/// a usual length (two bytes a character in the PDB).
fn new_track_rows_bytes(fixed: u64, comment: Option<&str>) -> u64 {
    fixed + comment.map_or(0, |text| text.len() as u64 * 2)
}

/// What the export page counts for a list.
#[derive(Debug, Default)]
struct PageWrites {
    writes: Vec<SpaceWrite>,
    /// How many tracks' audio is copied.
    tracks: usize,
    database_growth: u64,
}

/// What an export of `tracks` (after [`apply_export_plan`]) writes, from
/// recorded data only: no file is touched, so neither the music disk nor the
/// stick is woken. A track listed more than once is copied once
/// (`export_identity_key`); one without a recorded size adds nothing.
fn page_track_writes(
    usb_root: &Path,
    tracks: &[ExportTrackData],
    facts: &UsbTrackFacts,
    options: &ExportToUsbOptions,
) -> PageWrites {
    let media_root = usb_root.join(USB_CONTENTS_DIR);
    let mut page = PageWrites::default();
    let mut seen = HashSet::new();
    for track in tracks {
        let Some(size) = track
            .file_size_bytes
            .and_then(|size| u64::try_from(size).ok())
            .filter(|&size| size > 0)
        else {
            continue;
        };
        if !seen.insert(export_identity_key(track)) {
            continue;
        }
        let source = Path::new(&track.file_path);
        let own_file = usb_relative_path(usb_root, source)
            .filter(|path| path.starts_with(USB_CONTENTS_PREFIX));
        let plays_from_stick = own_file.is_some();
        let target = own_file.or_else(|| {
            let target = exported_media_target_path(
                &media_root,
                source,
                &track.artist,
                track.album.as_deref(),
                &track.title,
                &crate::track_formats::export_extension(source),
            );
            usb_relative_path(usb_root, &target)
        });
        let fingerprint =
            content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist);
        let on_stick = facts.find(fingerprint.as_ref(), size, target.as_deref());
        if on_stick.is_none() {
            page.database_growth += new_track_rows_bytes(
                EDB_NEW_TRACK_BYTES + PDB_NEW_TRACK_BYTES,
                track.comment.as_deref(),
            ) + NEW_ENTRY_BYTES;
            if !plays_from_stick {
                page.tracks += 1;
                page.writes.push(SpaceWrite::new_files(size, 1));
            }
        }
        // A track the stick has as several rows isn't matched to one: its
        // files are taken to be there.
        let lacks = |file: fn(&super::usb::track_facts::UsbRowFiles) -> Option<&str>| {
            on_stick.is_none_or(|fact| {
                fact.is_some_and(|fact| file(&fact.files).is_none_or(|path| path.trim().is_empty()))
            })
        };
        if options.include_analysis && lacks(|files| files.analysis.as_deref()) {
            page.writes.push(SpaceWrite::new_files(
                crate::anlz::estimated_anlz_bundle_bytes(track.duration_ms.unwrap_or(0), track.bpm),
                crate::anlz::BUNDLE_FILES,
            ));
        }
        if options.include_artwork
            && track.artwork_path.is_some()
            && lacks(|files| files.artwork.as_deref())
        {
            page.writes
                .extend(estimated_artwork_bytes().map(|bytes| SpaceWrite::new_files(bytes, 1)));
        }
    }
    page
}

/// What the export page's exports write: analysis and artwork both on.
fn page_export_options() -> ExportToUsbOptions {
    ExportToUsbOptions {
        include_artwork: true,
        include_analysis: true,
        ..ExportToUsbOptions::default()
    }
}

/// The connected drive's staging identity: its name, or the unnamed-root key.
fn usb_identity_for_root(usb_root: &Path) -> String {
    staging::resolve_cache_key(usb_root)
}

/// The ordered track keys of the app playlist as the export would write it.
fn app_playlist_content_keys(
    tracks: &[ExportTrackData],
    plan: &[ExportFile],
    usb_root: &Path,
) -> Vec<PlaylistTrackKey> {
    let media_root = usb_root.join(USB_CONTENTS_DIR);
    tracks
        .iter()
        .enumerate()
        .map(|(index, track)| match plan.get(index) {
            Some(ExportFile::Transcode(file)) => {
                let mut transcoded = track.clone();
                use_transcode(&mut transcoded, file);
                app_track_content_key(&transcoded, usb_root, &media_root)
            }
            Some(ExportFile::Make(_)) => PlaylistTrackKey::NewFile,
            Some(ExportFile::Source) | Some(ExportFile::Refused(_)) | None => {
                app_track_content_key(track, usb_root, &media_root)
            }
        })
        .collect()
}

/// How many entries of the USB playlist a mirror export would remove: USB
/// track keys not matched by the app playlist, counting duplicates.
fn usb_tracks_removed_on_mirror_export(
    app_keys: &[PlaylistTrackKey],
    usb_keys: &[PlaylistTrackKey],
) -> usize {
    let mut remaining = HashMap::<&PlaylistTrackKey, usize>::new();
    for key in app_keys {
        *remaining.entry(key).or_default() += 1;
    }
    usb_keys
        .iter()
        .filter(|key| match remaining.get_mut(*key) {
            Some(count) if *count > 0 => {
                *count -= 1;
                false
            }
            _ => true,
        })
        .count()
}

fn app_track_content_key(
    track: &ExportTrackData,
    usb_root: &Path,
    media_root: &Path,
) -> PlaylistTrackKey {
    if let Some(fingerprint) =
        content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist)
    {
        return PlaylistTrackKey::Fingerprint(fingerprint);
    }
    let source = Path::new(&track.file_path);
    let extension = export_extension(source);
    let target = exported_media_target_path(
        media_root,
        source,
        &track.artist,
        track.album.as_deref(),
        &track.title,
        &extension,
    );
    let rel = target.strip_prefix(usb_root).unwrap_or(&target);
    PlaylistTrackKey::Path(usb_path_key(&rel.to_string_lossy()))
}

/// Applies the export plan to `tracks` once: a stored transcode swaps in its
/// file, a transcode still to make takes its estimated size. The row and the
/// heading then measure the same sizes.
fn apply_export_plan(tracks: &mut [ExportTrackData], plan: &[ExportFile]) {
    for (track, file) in tracks.iter_mut().zip(plan) {
        match file {
            ExportFile::Transcode(file) => use_transcode(track, file),
            ExportFile::Make(format) => {
                track.file_size_bytes =
                    i64::try_from(estimated_transcode_bytes(track, *format)).ok();
            }
            ExportFile::Source | ExportFile::Refused(_) => {}
        }
    }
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

/// `Some((required, available))` when the export cannot fit, `None` when it
/// fits. Split out from `estimate_export_space` so the arithmetic is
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
    #[cfg(test)]
    if let Some(free) = FREE_BYTES_FOR_TEST.get() {
        return Some(free);
    }
    fs4::available_space(usb_root).ok()
}

#[cfg(test)]
thread_local! {
    /// The free space this thread's test pretends the stick has.
    static FREE_BYTES_FOR_TEST: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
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

/// A write to the stick an export plans while it builds its manifest and
/// does afterwards (see [`write_planned_tracks`]).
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
        /// Set for an app export (`BackendService::pull_player_cues_for_export`);
        /// without it the bundle's cues are replaced.
        cues: Option<super::cue_sync::CueWrite>,
    },
}

/// One exported track's planned writes: `runs[run].playlist.tracks[track]`,
/// `runs[run].manifest_tracks[manifest]`, exported at `exported_path`;
/// `step` is its progress step.
struct PlannedTrackWrites {
    run: usize,
    track: usize,
    manifest: usize,
    step: usize,
    exported_path: String,
    writes: Vec<StickWrite>,
}

/// One track's plan: its manifest entry and what goes on the stick for it.
struct TrackPlan {
    manifest: ExportManifestTrack,
    writes: Vec<StickWrite>,
    /// A new artwork file is among `writes`.
    new_artwork: bool,
    /// Analysis files among `writes`.
    analysis_files: usize,
}

/// One of a track's assets (artwork, analysis) as an export plans it.
#[derive(Default)]
struct AssetPlan {
    /// Its USB path, for the databases; `None` when the track goes without.
    relative: Option<String>,
    /// "This playlist keeps this asset alive on the USB": true for a freshly
    /// generated asset AND for one this app placed on a prior export and is
    /// now reusing. Without it, a reused asset is absent from
    /// `current_owned` and prune_stale reaps it on the next mirror export
    /// even though the track is still exported.
    retain: bool,
    /// Made by this export. For analysis this drives app-owned identity
    /// assignment in `resolve_manifest_identity`, so it stays apart from
    /// `retain`.
    generated: bool,
    /// Analysis files among `write`.
    files: usize,
    write: Option<StickWrite>,
}

impl AssetPlan {
    /// An asset already on the stick, with the write that brings it up to date.
    fn reused(relative: String, write: Option<StickWrite>) -> Self {
        Self {
            relative: Some(relative),
            retain: true,
            generated: false,
            files: 0,
            write,
        }
    }
}

/// What planning the tracks' writes reads once per export: the stick's
/// tracks and analysis files, and the targets the export has claimed so far.
struct TrackPlanner<'a> {
    local_conn: &'a rusqlite::Connection,
    usb_root: &'a Path,
    media_root: &'a Path,
    options: &'a ExportToUsbOptions,
    app_master_db_id: i64,
    /// What both USB databases say about the tracks already on it (see
    /// `UsbTrackFacts`): the names they hold, each row's identity, and a
    /// coarse content-fingerprint lookup (file size + normalized
    /// title/artist) used as a fallback when a track's source file isn't
    /// itself already inside this USB's Contents tree, but the same content
    /// already is -- under a path this app didn't write.
    usb_tracks: UsbTrackFacts,
    existing_analysis_by_path: HashMap<String, String>,
    /// The on-disk target path each track in *this run* resolves to, so
    /// distinct tracks whose (artist, album)-truncated file name collides
    /// (e.g. several tracks from the same artist/release, where the
    /// differentiating title falls past CONTENT_FILENAME_MAX_LEN) get
    /// disambiguated instead of silently overwriting each other's audio and
    /// merging into one eDB/PDB row. Keyed by the *claimed* target path,
    /// valued by the claiming track's content fingerprint so a later
    /// collision against the *same* track (not just the same path) can reuse
    /// it rather than minting a new suffix.
    claimed_media_targets: HashMap<PathBuf, Option<ContentFingerprint>>,
    planned_bundles: HashMap<PathBuf, String>,
    /// The first planned occurrence of each canonical exported track, so
    /// repeated playlist links share one USB track, artwork and cue set
    /// instead of planning/writing them again.
    planned_occurrences: HashMap<String, ExportManifestTrack>,
}

impl<'a> TrackPlanner<'a> {
    fn new(
        local_conn: &'a rusqlite::Connection,
        usb_root: &'a Path,
        media_root: &'a Path,
        options: &'a ExportToUsbOptions,
        warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<Self> {
        let app_master_db_id = BackendService::ensure_local_u32_setting(
            local_conn,
            SETTING_EXPORT_MASTER_DB_ID,
            "master-db-id",
        )?;
        // One eDB connection for both reads (SQLCipher key negotiation is
        // the expensive part).
        let edb_read_conn = open_edb_from_usb_root(usb_root, warnings);
        let mut existing_analysis_by_path =
            load_existing_analysis_paths_by_pdb_track_path(usb_root);
        let existing_analysis_by_content_path = match edb_read_conn.as_ref() {
            Some(conn) => load_existing_analysis_paths_by_content_path_with_conn(conn),
            None => load_existing_analysis_paths_by_content_path(usb_root, warnings),
        };
        for (path_key, analysis_path) in existing_analysis_by_content_path {
            existing_analysis_by_path
                .entry(path_key)
                .or_insert(analysis_path);
        }
        let usb_tracks = UsbTrackFacts::read(
            crate::service::usb::cache::parse_staged_pdb(usb_root)
                .ok()
                .as_ref(),
            edb_read_conn.as_ref(),
        );
        Ok(Self {
            local_conn,
            usb_root,
            media_root,
            options,
            app_master_db_id,
            usb_tracks,
            existing_analysis_by_path,
            claimed_media_targets: HashMap::new(),
            planned_bundles: HashMap::new(),
            planned_occurrences: HashMap::new(),
        })
    }

    /// Plans every track of `runs`, filling each run's manifest tracks and
    /// counts. Every write to the stick is planned first and done after the
    /// manifest is built (see `write_planned_tracks`): before the database
    /// write, or for a purge or a mirror once its delete has made room.
    fn plan_runs(
        &mut self,
        runs: &mut [PlaylistRun],
        warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<Vec<PlannedTrackWrites>> {
        let mut planned = Vec::<PlannedTrackWrites>::new();
        let mut done = 0usize;
        for (run_idx, run) in runs.iter_mut().enumerate() {
            for (idx, track) in run.playlist.tracks.iter().enumerate() {
                done += 1;
                let identity_key = export_identity_key(track).into_owned();
                if let Some(cached) = self.planned_occurrences.get(&identity_key) {
                    let mut manifest = cached.clone();
                    manifest.position = track.position + 1;
                    manifest.cues = track.cues.clone();
                    run.exported_tracks += 1;
                    run.manifest_tracks.push(manifest);
                    continue;
                }
                let Some(plan) = self.plan_track(track, warnings)? else {
                    run.skipped_tracks += 1;
                    continue;
                };
                run.exported_tracks += 1;
                run.exported_artworks += usize::from(plan.new_artwork);
                run.exported_analysis_files += plan.analysis_files;
                if !plan.writes.is_empty() {
                    planned.push(PlannedTrackWrites {
                        run: run_idx,
                        track: idx,
                        manifest: run.manifest_tracks.len(),
                        step: done,
                        exported_path: plan.manifest.exported_path.clone(),
                        writes: plan.writes,
                    });
                }
                self.planned_occurrences
                    .insert(identity_key, plan.manifest.clone());
                run.manifest_tracks.push(plan.manifest);
            }
        }
        Ok(planned)
    }
}

impl TrackPlanner<'_> {
    /// `track`'s writes and manifest entry; `None` when its file is missing
    /// (logged).
    fn plan_track(
        &mut self,
        track: &ExportTrackData,
        warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<Option<TrackPlan>> {
        let mut writes = Vec::<StickWrite>::new();

        let source = PathBuf::from(&track.file_path);
        if !source.is_file() {
            warnings.push(logging::log_text(
                Level::Warn,
                "export",
                "export.missing-source-file",
                &tr::export_warning_source_missing(source.display()),
            ));
            return Ok(None);
        }

        let extension = crate::track_formats::export_extension(&source);
        let this_fingerprint =
            content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist);
        let target = resolve_collision_free_media_target(
            &mut self.claimed_media_targets,
            &self.usb_tracks.by_path,
            self.media_root,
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
        let computed_target_relative = usb_relative_path(self.usb_root, &target);
        let existing_exported_path = existing_usb_relative_file(self.usb_root, &source)
            .filter(|rel| rel.starts_with(USB_CONTENTS_PREFIX))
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
                let fingerprint =
                    content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist)?;
                let candidate = self.usb_tracks.path_for_fingerprint(&fingerprint)?;
                if !same_format_extension(&source.to_string_lossy(), candidate) {
                    return None;
                }
                if computed_target_relative.as_deref().map(usb_path_key)
                    == Some(usb_path_key(candidate))
                {
                    return None;
                }
                existing_usb_relative_if_present(self.usb_root, candidate)
            });
        let owns_exported_media = existing_exported_path.is_none();
        let wav = AudioFormat::from_extension(&extension) == Some(AudioFormat::Wav);
        if owns_exported_media {
            writes.push(StickWrite::Audio {
                source: source.clone(),
                target: target.clone(),
                wav,
            });
        }

        let exported_path = existing_exported_path.unwrap_or_else(|| {
            usb_relative_path(self.usb_root, &target)
                .unwrap_or_else(|| target.to_string_lossy().to_string())
        });
        // The USB row this track was exported as before: the one with its
        // content fingerprint, else the one at its exported path.
        let existing_identity = this_fingerprint
            .as_ref()
            .and_then(|fingerprint| self.usb_tracks.path_for_fingerprint(fingerprint))
            .and_then(|path| self.usb_tracks.identity_at(path))
            .or_else(|| self.usb_tracks.identity_at(&exported_path))
            .cloned();
        // A masterContentId of this app's that another row carries too is
        // another track's: this one gets its own, and no artwork from that row.
        let existing_identity = match existing_identity {
            Some((Some(mdb), Some(mci), cl, _))
                if track.library_identity.is_none()
                    && i64::from(mdb) == self.app_master_db_id
                    && self.usb_tracks.shared_master_content_ids.contains(&mci) =>
            {
                let own = BackendService::ensure_track_master_content_id(
                    self.local_conn,
                    &export_identity_key(track),
                )?;
                Some((Some(mdb), u32::try_from(own).ok(), cl, None))
            }
            other => other,
        };
        let artwork = if self.options.include_artwork {
            let indexed = match &existing_identity {
                Some((_, _, _, art_path)) => art_path.as_deref(),
                None => None,
            };
            self.plan_artwork(track, indexed, warnings)
        } else {
            AssetPlan::default()
        };
        let analysis = if self.options.include_analysis {
            self.plan_analysis(track, &exported_path, warnings)
        } else {
            AssetPlan::default()
        };
        let new_artwork = artwork.write.is_some();
        let analysis_files = analysis.files;
        let owns_waveform = analysis.generated;
        writes.extend(artwork.write);
        writes.extend(analysis.write);

        // Preserve the track's prior USB identity to keep eDB/PDB track
        // identity stable across additive exports. A track straight from
        // rekordbox gets rekordbox's own ids, as rekordbox's export writes.
        let (mdb, mci, cl) = match track.library_identity {
            Some(identity) => (
                Some(identity.master_db_id),
                Some(identity.master_content_id),
                existing_identity
                    .as_ref()
                    .and_then(|(_, _, cl, _)| cl.map(i64::from))
                    .or(Some(APP_CONTENT_LINK_ID)),
            ),
            None => BackendService::resolve_manifest_identity(
                self.local_conn,
                &export_identity_key(track),
                existing_identity.as_ref(),
                owns_waveform,
                self.app_master_db_id,
                APP_CONTENT_LINK_ID,
            )?,
        };
        let manifest = ExportManifestTrack {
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
            owns_artwork: artwork.retain,
            owns_waveform: analysis.retain,
            artwork_path: artwork.relative,
            waveform_path: analysis.relative,
            duration_ms: track.duration_ms,
            first_beat_ms: track.first_beat_ms,
            cues: track.cues.clone(),
        };
        Ok(Some(TrackPlan {
            manifest,
            writes,
            new_artwork,
            analysis_files,
        }))
    }

    /// Where `track`'s artwork comes from: the stick's copy of its own
    /// artwork, else the artwork the stick's row for it already names
    /// (`indexed`, e.g. a fingerprint-matched track under a foreign naming
    /// scheme), else a new file made from its artwork.
    fn plan_artwork(
        &self,
        track: &ExportTrackData,
        indexed: Option<&str>,
        warnings: &mut Vec<WarningEntry>,
    ) -> AssetPlan {
        if let Some(existing) =
            existing_usb_relative_if_file(self.usb_root, track.artwork_path.as_deref())
        {
            return AssetPlan::reused(existing, None);
        }
        if let Some(art_path) = indexed {
            return AssetPlan::reused(art_path.to_string(), None);
        }
        if let Some(path) = track.artwork_path.as_deref()
            && let Some(asset_path) =
                plan_artwork_for_player(path, self.usb_root, &track.id, warnings)
        {
            // The player's artwork files this track's id names: an earlier
            // export already wrote them and they're still there, so don't
            // re-encode the image on every export. `write_artwork_for_player`
            // would write the same bytes anyway.
            let existing = existing_usb_relative_if_file(self.usb_root, Some(&asset_path));
            let write = existing.is_none().then(|| StickWrite::Artwork {
                source: path.to_string(),
            });
            let relative = existing
                .or_else(|| to_usb_relative_path(self.usb_root, &asset_path).or(Some(asset_path)));
            return AssetPlan {
                relative,
                retain: true,
                generated: true,
                files: 0,
                write,
            };
        }
        AssetPlan::default()
    }

    /// Where `track`'s analysis bundle comes from: a bundle already on the
    /// stick (its own, or the one the stick's databases name for
    /// `exported_path`), else a fresh one from the library's analysis so
    /// waveform and beat-grid fixes apply. A bundle whose PPTH names another
    /// track is that track's (hash-folder collision): not reused, a fresh one
    /// is written.
    fn plan_analysis(
        &mut self,
        track: &ExportTrackData,
        exported_path: &str,
        warnings: &mut Vec<WarningEntry>,
    ) -> AssetPlan {
        let usb_root = self.usb_root;
        let claimable = |p: &String| {
            analysis_bundle_usable(usb_root, p)
                && resolve_usb_side_path(usb_root, p)
                    .is_some_and(|dat| analysis_bundle_claimable(&dat, exported_path))
        };
        let reused = existing_usb_relative_if_file(usb_root, track.waveform_peaks_path.as_deref())
            .filter(claimable)
            .or_else(|| {
                self.existing_analysis_by_path
                    .get(&usb_path_key(exported_path))
                    .cloned()
                    .filter(claimable)
            });
        if let Some(existing) = reused {
            // A bundle that goes as it is replaces the stick's when they
            // differ (rekordbox's over one an app export wrote); the app's
            // is brought up to date in place.
            let write = if track.analysis_as_is {
                plan_analysis_bundle_onto(track, usb_root, &existing, warnings)
                    .map(StickWrite::AnalysisBundle)
            } else {
                Some(StickWrite::AnalysisPpth {
                    analysis: existing.clone(),
                    cues: None,
                })
            };
            return AssetPlan::reused(existing, write);
        }
        if track.waveform_peaks_path.is_some()
            && let Some(plan) = plan_analysis_bundle_for_track(
                track,
                usb_root,
                exported_path,
                &mut self.planned_bundles,
                warnings,
            )
        {
            return AssetPlan {
                relative: Some(plan.relative(usb_root)),
                retain: true,
                generated: true,
                files: plan.files(),
                write: Some(StickWrite::AnalysisBundle(plan)),
            };
        }
        AssetPlan::default()
    }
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

/// The cues each exported path's analysis files had and got.
type WrittenCues = HashMap<String, super::cue_sync::BundleCues>;

fn note_written_cues(written: &mut WrittenCues, path: &str, cues: super::cue_sync::BundleCues) {
    match written.entry(path.to_string()) {
        std::collections::hash_map::Entry::Occupied(mut earlier) => earlier.get_mut().then(cues),
        std::collections::hash_map::Entry::Vacant(first) => {
            first.insert(cues);
        }
    }
}

/// Counts the export's cue changes in the eDB (`cueUpdateCount`), once the
/// files are written.
fn count_cue_updates(
    session: &mut staging::UsbWriteSession<'_>,
    written: &WrittenCues,
) -> BackendResult<()> {
    if written.is_empty() {
        return Ok(());
    }
    let Some(edb) = session.edb()? else {
        return Ok(());
    };
    let tx = edb.transaction()?;
    let columns = crate::edb::load_table_column_set(&tx, "content")?;
    for (path, cues) in written {
        let update = cues.update();
        if update.before + update.edits > 0
            && let Some(id) = crate::edb::find_content_id_by_path(&tx, path)?
        {
            crate::edb::add_cue_updates(&tx, id, update.before, update.edits, &columns)?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Does the writes the export planned, track by track: before the database
/// write, or for a purge or a mirror once its delete has made room. Returns the
/// tracks (`(run, manifest)`) whose planned artwork could not be written
/// after all, with a warning each.
fn write_planned_tracks<F: crate::progress::ProgressFn>(
    planned: &[PlannedTrackWrites],
    runs: &[PlaylistRun],
    usb_root: &Path,
    total_steps: usize,
    on_progress: &mut F,
    warnings: &mut Vec<WarningEntry>,
    written_cues: &mut WrittenCues,
) -> BackendResult<Vec<(usize, usize)>> {
    // Written files close off-thread; see `deferred_close`.
    let closer = FileCloser::new();
    let mut copy_speed = crate::progress::SpeedMeter::new();
    let mut artwork_failed = Vec::new();
    for item in planned {
        let run = &runs[item.run];
        let track = &run.playlist.tracks[item.track];
        let message = |mb_per_s: Option<f64>| {
            copy_progress_message(
                &track.file_name,
                &run.playlist.name,
                (item.track + 1, run.playlist.tracks.len()),
                (item.run + 1, runs.len()),
                mb_per_s,
            )
        };
        on_progress(item.step, total_steps, &message(copy_speed.mb_per_s()));
        for write in &item.writes {
            match write {
                StickWrite::Audio {
                    source,
                    target,
                    wav,
                } => {
                    let mut on_bytes = |bytes| {
                        if copy_speed.bytes(bytes) {
                            on_progress(item.step, total_steps, &message(copy_speed.mb_per_s()));
                        }
                    };
                    if *wav {
                        copy_wav_normalized_if_needed(source, target, &closer, &mut on_bytes)?;
                    } else {
                        copy_if_different(source, target, &closer, &mut on_bytes)?;
                    }
                }
                StickWrite::Artwork { source } => {
                    if export_artwork_for_player(source, usb_root, &track.id, warnings, &closer)?
                        .is_none()
                    {
                        artwork_failed.push((item.run, item.manifest));
                    }
                }
                StickWrite::AnalysisBundle(plan) => {
                    if let Some(cues) =
                        write_analysis_bundle(plan, track, &item.exported_path, &closer)?
                    {
                        note_written_cues(written_cues, &item.exported_path, cues);
                    }
                }
                StickWrite::AnalysisPpth { analysis, cues } => {
                    let written = ensure_analysis_bundle_ppth(
                        usb_root,
                        analysis,
                        &item.exported_path,
                        track,
                        cues.as_ref(),
                        &closer,
                    )?;
                    if let Some(cues) = written {
                        note_written_cues(written_cues, &item.exported_path, cues);
                    }
                }
            }
        }
    }
    if closer.has_pending() {
        on_progress(
            total_steps.saturating_sub(1),
            total_steps,
            &tr::export_progress_waiting_for_writes().render(),
        );
    }
    closer.finish();
    Ok(artwork_failed)
}

/// The eDB part of `verify_export_outputs`: through the export's open
/// connection (with the playlist's id) or a fresh one, and with `assets`,
/// that the analysis and artwork files the export wrote are on the stick.
struct EdbCheck<'a> {
    conn: Option<(&'a rusqlite::Connection, &'a WrittenEdbPlaylist)>,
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

/// One playlist of an export run, from its load to its record.
struct PlaylistRun {
    playlist: ExportPlaylistData,
    /// Its library folders, outermost first (see
    /// `playlist_tree::playlist_folder_rows`); empty at the top level.
    folders: Vec<crate::pdb::reader::PdbPlaylistTreeRow>,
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
    /// A mirror export's files of tracks that left the playlist, deleted
    /// before the copy (see `settle_mirror_drops`).
    prunable: Vec<String>,
    /// A library list's key (`external_playlist_key`); `None` for an app
    /// playlist.
    library_key: Option<String>,
    /// What loading it has to say in the export's log.
    notes: Vec<WarningEntry>,
}

impl PlaylistRun {
    fn new(
        playlist: ExportPlaylistData,
        folders: Vec<crate::pdb::reader::PdbPlaylistTreeRow>,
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
            prunable: Vec::new(),
            library_key: None,
            notes: Vec::new(),
        }
    }

    /// Its library folders' path, `None` at the top.
    fn folder_path(&self) -> Option<String> {
        (!self.folders.is_empty()).then(|| {
            self.folders
                .iter()
                .map(|folder| folder.name.as_str())
                .collect::<Vec<_>>()
                .join(crate::usb_playlist_path::PATH_SEPARATOR)
        })
    }
}

/// An eDB `content` row's audio, analysis and artwork paths.
type ContentFiles = (Option<String>, Option<String>, Option<String>);

/// The entries a playlist's target on the stick had before the export wrote
/// it, in each database by its own ids.
struct PreWriteEntries {
    edb_content_ids: Vec<i64>,
    pdb_track_ids: Vec<u32>,
}

/// The track rows of the stick's two databases, by the files they name.
struct StickRowFiles {
    /// By `content_id`.
    edb: HashMap<i64, ContentFiles>,
    /// By PDB track id: the audio path, and every file of the row.
    pdb: HashMap<u32, (String, Vec<String>)>,
}

impl StickRowFiles {
    fn read(
        parsed: Option<&crate::pdb::reader::ParsedPdb>,
        edb: Option<&rusqlite::Connection>,
    ) -> BackendResult<Self> {
        let edb = match edb {
            Some(conn) => crate::edb::read_content_files(conn)?
                .into_iter()
                .map(|(id, path, analysis, artwork)| (id, (path, analysis, artwork)))
                .collect(),
            None => HashMap::new(),
        };
        let pdb = parsed
            .iter()
            .flat_map(|parsed| parsed.tracks.iter().map(move |track| (parsed, track)))
            .map(|(parsed, track)| {
                let files = track_row_files(
                    Some(&track.track_file_path),
                    Some(&track.anlz_path),
                    parsed.artworks.get(&track.artwork_id).map(String::as_str),
                );
                (track.id, (track.track_file_path.clone(), files))
            })
            .collect();
        Ok(Self { edb, pdb })
    }

    /// The files of the tracks in `before` that may go: not one the export
    /// itself uses (`referenced`, `usb_path_key`s) or `held` holds.
    fn dropped(
        &self,
        usb_root: &Path,
        before: &PreWriteEntries,
        referenced: &HashSet<String>,
        held: &crate::service::export_helpers::HeldElsewhere,
    ) -> Vec<String> {
        let edb = before.edb_content_ids.iter().flat_map(|id| {
            self.edb
                .get(id)
                .map_or_else(Vec::new, |(path, analysis, artwork)| {
                    track_row_files(path.as_deref(), analysis.as_deref(), artwork.as_deref())
                })
        });
        let pdb = before
            .pdb_track_ids
            .iter()
            .filter_map(|id| self.pdb.get(id))
            .flat_map(|(_, files)| files.iter().cloned());
        let mut seen = HashSet::new();
        edb.chain(pdb)
            .filter(|path| {
                normalize_owned_export_path(usb_root, path).is_some_and(|normalized| {
                    let key = usb_path_key(&normalized);
                    !referenced.contains(&key) && !held.holds_file(&normalized) && seen.insert(key)
                })
            })
            .collect()
    }

    /// Every file the rows name, as `usb_path_key`s, without the rows whose
    /// audio is among `gone`.
    fn named(&self, usb_root: &Path, gone: &HashSet<String>) -> HashSet<String> {
        let key_of = |path: &str| super::export_purge::file_key(usb_root, path);
        let stays = |audio: Option<&str>| {
            !audio
                .and_then(key_of)
                .is_some_and(|key| gone.contains(&key))
        };
        let edb = self
            .edb
            .values()
            .filter(|(path, _, _)| stays(path.as_deref()))
            .flat_map(|(path, analysis, artwork)| {
                track_row_files(path.as_deref(), analysis.as_deref(), artwork.as_deref())
            });
        let pdb = self
            .pdb
            .values()
            .filter(|(path, _)| stays(Some(path)))
            .flat_map(|(_, files)| files.iter().cloned());
        edb.chain(pdb).filter_map(|file| key_of(&file)).collect()
    }
}

/// The files `manifests` point at, as `usb_path_key`s.
fn manifest_file_keys<'a>(
    usb_root: &Path,
    manifests: impl IntoIterator<Item = &'a ExportManifest>,
) -> HashSet<String> {
    manifests
        .into_iter()
        .flat_map(|manifest| collect_manifest_referenced_paths(usb_root, manifest))
        .map(|path| usb_path_key(&path))
        .collect()
}

/// The files a mirror export of `lists` (each one's name and folder path)
/// will delete before it copies, read before anything is written: what
/// [`settle_mirror_drops`] finds once the databases are. `referenced` are the
/// files the export keeps, as `usb_path_key`s.
fn mirror_removed_files(
    usb_root: &Path,
    lists: &[(String, Option<String>)],
    referenced: &HashSet<String>,
) -> BackendResult<Vec<String>> {
    let databases = staging::UsbDatabases::present(usb_root)?;
    let parsed = databases
        .as_ref()
        .and_then(|databases| databases.pdb())
        .map(crate::pdb::reader::parse_pdb)
        .transpose()?;
    let edb = databases
        .as_ref()
        .and_then(|databases| databases.open_edb(&mut Vec::new()));
    let edb_tree = match &edb {
        Some(conn) => crate::edb::read_edb_playlist_tree(conn)?,
        None => Vec::new(),
    };
    let edb_entries = match &edb {
        Some(conn) if crate::edb::table_exists(conn, "playlist_content") => {
            crate::edb::read_playlist_content_pairs(conn)?
        }
        _ => Vec::new(),
    };
    let edb_entries_of = |id: u32| {
        edb_entries
            .iter()
            .filter(move |(playlist, _)| *playlist == i64::from(id))
            .map(|(_, content)| *content)
    };
    // The row each write picks: the PDB's first in the list, the eDB's with
    // the most entries.
    let mut pdb_targets = HashSet::<u32>::new();
    let mut edb_targets = HashSet::<i64>::new();
    let mut before = PreWriteEntries {
        edb_content_ids: Vec::new(),
        pdb_track_ids: Vec::new(),
    };
    for (name, folder_path) in lists {
        if let Some(parsed) = &parsed
            && let Some(row) =
                playlist_rows_named(&parsed.playlist_tree, name, folder_path.as_deref())
                    .into_iter()
                    .min_by_key(|row| row.sort_order)
        {
            pdb_targets.insert(row.id);
            before.pdb_track_ids.extend(
                parsed
                    .playlist_entries
                    .iter()
                    .filter(|entry| entry.playlist_id == row.id)
                    .map(|entry| entry.track_id),
            );
        }
        if let Some(row) = playlist_rows_named(&edb_tree, name, folder_path.as_deref())
            .into_iter()
            .min_by_key(|row| (std::cmp::Reverse(edb_entries_of(row.id).count()), row.id))
        {
            edb_targets.insert(i64::from(row.id));
            before.edb_content_ids.extend(edb_entries_of(row.id));
        }
    }
    let held = crate::service::export_helpers::HeldElsewhere::read(
        usb_root,
        parsed.as_ref().map(|parsed| (parsed, &pdb_targets)),
        edb.as_ref().map(|conn| (conn, &edb_targets)),
    )?;
    let rows = StickRowFiles::read(parsed.as_ref(), edb.as_ref())?;
    let mut files = rows.dropped(usb_root, &before, referenced, &held);
    let gone = files
        .iter()
        .filter_map(|path| super::export_purge::file_key(usb_root, path))
        .collect();
    let named = rows.named(usb_root, &gone);
    files.retain(|path| {
        super::export_purge::file_key(usb_root, path).is_some_and(|key| !named.contains(&key))
    });
    Ok(files)
}

/// The playlists of `tree` an export of `name` can write into: in its folders
/// (`folder_path`), or in any folder for a top-level library playlist.
fn playlist_rows_named<'a>(
    tree: &'a [crate::pdb::reader::PdbPlaylistTreeRow],
    name: &str,
    folder_path: Option<&str>,
) -> Vec<&'a crate::pdb::reader::PdbPlaylistTreeRow> {
    let paths = crate::usb_playlist_path::PlaylistTree::new(tree);
    let folder_path = folder_path
        .filter(|path| !path.is_empty())
        .map(normalize_playlist_name_for_compare);
    tree.iter()
        .filter(|row| {
            !row.is_folder
                && row.name == name
                && folder_path.as_ref().is_none_or(|wanted| {
                    let folders = paths
                        .path(row)
                        .folders
                        .join(crate::usb_playlist_path::PATH_SEPARATOR);
                    normalize_playlist_name_for_compare(&folders) == *wanted
                })
        })
        .collect()
}

/// Mirror export only: the files of the tracks each target USB playlist
/// held before the write and the new list dropped, read from the stick
/// itself, whichever source or playlist wrote them. A dropped track any
/// other USB playlist or the play history holds stays (`HeldElsewhere`),
/// and so does a file any track left on the stick still names (shared
/// artwork, a bundle shared after a path-hash collision). The others' rows
/// go from `session` now (`remove_orphaned_dropped_tracks_from_dbs`); their
/// files (each run's `prunable`) are deleted before the copy.
fn settle_mirror_drops(
    session: &mut staging::UsbWriteSession<'_>,
    usb_root: &Path,
    runs: &mut [PlaylistRun],
    before: &[PreWriteEntries],
) -> BackendResult<()> {
    // What any playlist of this export points at is never dropped by
    // another one of them.
    let referenced_by_export = manifest_file_keys(usb_root, runs.iter().map(|run| &run.manifest));
    let parsed = parse_session_pdb(session)?;
    let rows = StickRowFiles::read(parsed.as_ref(), session.edb()?.map(|conn| &*conn))?;
    // Held now that the write is done: the targets hold just the new
    // lists, whose files the export references anyway.
    let held = {
        let none = (HashSet::new(), HashSet::new());
        crate::service::export_helpers::HeldElsewhere::read(
            usb_root,
            parsed.as_ref().map(|parsed| (parsed, &none.0)),
            session.edb()?.map(|conn| (&*conn, &none.1)),
        )?
    };
    for (run, before) in runs.iter_mut().zip(before) {
        run.prunable = rows.dropped(usb_root, before, &referenced_by_export, &held);
    }
    let media = runs
        .iter()
        .flat_map(|run| run.prunable.iter().cloned())
        .collect::<Vec<_>>();
    // Before deleting the files, drop the rows of the tracks that left: else
    // the rows outlive the files and the USB check reports them missing.
    remove_orphaned_dropped_tracks_from_dbs(session, &media)?;
    // A file a track left on the stick still names stays.
    let parsed = parse_session_pdb(session)?;
    let named = StickRowFiles::read(parsed.as_ref(), session.edb()?.map(|conn| &*conn))?
        .named(usb_root, &HashSet::new());
    for run in runs.iter_mut() {
        run.prunable.retain(|path| {
            super::export_purge::file_key(usb_root, path).is_some_and(|key| !named.contains(&key))
        });
    }
    Ok(())
}

fn parse_session_pdb(
    session: &mut staging::UsbWriteSession<'_>,
) -> BackendResult<Option<crate::pdb::reader::ParsedPdb>> {
    let pdb_path = session
        .databases()?
        .and_then(|databases| databases.pdb().map(Path::to_path_buf));
    Ok(pdb_path
        .as_deref()
        .map(crate::pdb::reader::parse_pdb)
        .transpose()?)
}

/// One playlist's export as it was recorded, and whether the stick's log has
/// it.
struct RecordedExport {
    record: UsbExportLogRecord,
    logged: bool,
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

/// The files the export's plan writes, by their sizes now.
fn planned_space_writes(
    usb_root: &Path,
    planned: &[PlannedTrackWrites],
    runs: &[PlaylistRun],
) -> Vec<SpaceWrite> {
    let mut writes = Vec::new();
    for item in planned {
        let track_id = &runs[item.run].playlist.tracks[item.track].id;
        for write in &item.writes {
            match write {
                StickWrite::Audio { source, target, .. } => {
                    writes.push(SpaceWrite::copy(source, target));
                }
                StickWrite::Artwork { .. } => {
                    let (small, medium) = canonical_artwork_target_paths(usb_root, track_id);
                    writes.extend(
                        estimated_artwork_bytes()
                            .into_iter()
                            .zip([small, medium])
                            .map(|(bytes, target)| SpaceWrite {
                                bytes,
                                ..SpaceWrite::copy(&target, &target)
                            }),
                    );
                }
                StickWrite::AnalysisBundle(plan) => {
                    writes.extend(
                        plan.writes()
                            .map(|(source, target)| SpaceWrite::copy(source, target)),
                    );
                }
                // Rewritten in place, at the size it has.
                StickWrite::AnalysisPpth { .. } => {}
            }
        }
    }
    writes
}

/// Each run's manifest as its tracks are planned, before the export makes
/// the one it writes.
fn planned_manifests(usb_root: &Path, runs: &[PlaylistRun]) -> Vec<ExportManifest> {
    runs.iter()
        .map(|run| ExportManifest {
            generated_at: now(),
            usb_root: usb_root.to_string_lossy().to_string(),
            tracks: run.manifest_tracks.clone(),
            ..ExportManifest::default()
        })
        .collect()
}

/// What writing `runs` (with these manifests) adds to the two databases. The
/// PDB is built in memory by the export's own writer, so its growth is exact;
/// the eDB's is the new rows' upper bound. A purge writes into empty
/// databases, which never end up larger than the stick's own grown by this.
fn planned_database_growth(
    usb_root: &Path,
    runs: &[PlaylistRun],
    manifests: &[ExportManifest],
    mirror_playlist_entries: bool,
) -> BackendResult<u64> {
    let databases = staging::UsbDatabases::present(usb_root)?;
    let edb_paths = databases
        .as_ref()
        .and_then(|databases| databases.open_edb(&mut Vec::new()))
        .map(|conn| super::usb::track_facts::read_edb_content_tracks(&conn))
        .transpose()?
        .unwrap_or_default()
        .iter()
        .map(|row| usb_path_key(&row.path))
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    let mut edb = 0u64;
    let mut pdb_bound = 0u64;
    for track in manifests.iter().flat_map(|manifest| &manifest.tracks) {
        edb += NEW_ENTRY_BYTES;
        let key = usb_path_key(&track.exported_path);
        if seen.insert(key.clone()) {
            pdb_bound += new_track_rows_bytes(PDB_NEW_TRACK_BYTES, track.comment.as_deref());
            if !edb_paths.contains(&key) {
                edb += new_track_rows_bytes(EDB_NEW_TRACK_BYTES, track.comment.as_deref());
            }
        }
    }
    let writes = runs
        .iter()
        .zip(manifests)
        .map(|(run, manifest)| PdbPlaylistWrite {
            playlist: &run.playlist,
            manifest,
            mirror_playlist_entries,
            row_id: None,
            playlist_id: None,
            sort_order: None,
            placement: PlaylistPlacement::KeepExisting,
            folders: (!run.folders.is_empty()).then_some(run.folders.as_slice()),
            tracks_only: false,
        })
        .collect::<Vec<_>>();
    // A stick without a PDB gets one first; a PDB that can't be written is
    // the write's to report.
    let pdb = match build_pdb_for_playlists(usb_root, &writes, None, false, &[]) {
        Ok(build) => (build.bytes.len() as u64).saturating_sub(build.before.len() as u64),
        Err(_) => pdb_bound,
    };
    Ok(edb + pdb)
}

impl BackendService {
    /// The export's own space check, after its plan and before its first
    /// write to the stick: refuses when the planned files and database rows
    /// don't fit in the free space, what the purge or the mirror deletes
    /// first counting as free. Skipped when the free space can't be read.
    fn ensure_export_space(
        &self,
        usb_root: &Path,
        local_conn: &rusqlite::Connection,
        runs: &[PlaylistRun],
        planned: &[PlannedTrackWrites],
        options: &ExportToUsbOptions,
        layout: ExportLayout,
    ) -> BackendResult<()> {
        let Some(free_bytes) = usb_mount_available_bytes(usb_root) else {
            return Ok(());
        };
        let manifests = planned_manifests(usb_root, runs);
        let freed = if layout.purge {
            let chosen = merged_export_playlist(runs.iter().map(|run| &run.playlist));
            let facts = self.usb_track_facts(usb_root)?;
            let sources = super::export_purge::SourceFoldersOnStick::read(local_conn, usb_root)?;
            super::export_purge::tracks_purged(usb_root, &facts, &chosen.tracks, &sources).1
        } else if options.prune_stale {
            let lists = runs
                .iter()
                .map(|run| (run.playlist.name.clone(), run.folder_path()))
                .collect::<Vec<_>>();
            super::export_purge::files_size_on_stick(
                usb_root,
                &mirror_removed_files(usb_root, &lists, &manifest_file_keys(usb_root, &manifests))?,
            )
        } else {
            0
        };
        let space = estimate_export_space(&ExportSpaceRequest {
            usb_root,
            writes: &planned_space_writes(usb_root, planned, runs),
            database_growth: planned_database_growth(
                usb_root,
                runs,
                &manifests,
                options.prune_stale || layout.force_track_order,
            )?,
            freed,
        });
        match space.shortfall(Some(free_bytes)) {
            None => Ok(()),
            Some((required, available)) => Err(insufficient_space_error(
                usb_root,
                space.bytes_to_copy,
                required,
                available,
            )),
        }
    }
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
        .is_some_and(|path| analysis_bundle_usable(usb_root, path))
}

pub(crate) fn has_required_analysis(usb_root: &Path, track: &ExportTrackData) -> bool {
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

/// contentLink low 16 bits encode a format/version identifier that the DJ software
/// checks when deciding whether analysis is "new generation".
/// Reference fixtures use 0x000C0700 as baseline for newly exported
/// content, then bump by +0x10000 on re-export (handled elsewhere).
pub(crate) const APP_CONTENT_LINK_ID: i64 = 0x000C_0700;

/// A playlist name as the export status compares it (trim + lowercase): kept
/// distinct from `crate::service::usb::text::canonicalize_playlist_name`
/// (alnum-only, used for matching a local playlist to its possibly-mangled eDB
/// row), since that's a stricter match than "is this the playlist a user would
/// call the same name".
pub(crate) fn normalize_playlist_name_for_compare(value: &str) -> String {
    value.trim().to_lowercase()
}

/// Whether reordering a local playlist's tracks would have no visible effect
/// on the next export: true when the export won't be a full mirror (i.e.
/// `prune_stale` is false, see `mirror_playlist_entries` below, which is the
/// same flag) *and* a same-named playlist already exists on the USB, since an
/// additive export never rewrites the order of entries already on the
/// device. Kept as one function -- alongside `mirror_playlist_entries` --
/// so the two can't silently drift apart. The frontend only renders the
/// result (`PlaylistUsbExportStatus::locks_reorder`).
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
                    "{path}{}{name}",
                    crate::usb_playlist_path::PATH_SEPARATOR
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
                .map(|name| crate::usb_playlist_path::PlaylistPath::top_level(name.to_string())),
        )
    }
}

/// [`UsbPlaylistNames`] from the PDB's playlist tree and the eDB's playlists
/// (`edb_playlist_paths`). Single source for `fetch_usb_playlists` and
/// `run_usb_diagnostics`.
pub(crate) fn usb_playlist_names_for_export_compare(
    parsed: Option<&crate::pdb::reader::ParsedPdb>,
    edb_playlist_paths: impl IntoIterator<Item = crate::usb_playlist_path::PlaylistPath>,
) -> UsbPlaylistNames {
    let mut found = UsbPlaylistNames::default();
    let mut add = |path: crate::usb_playlist_path::PlaylistPath| {
        found
            .names
            .insert(normalize_playlist_name_for_compare(&path.name));
        found
            .paths
            .insert(normalize_playlist_name_for_compare(&path.display()));
    };
    if let Some(parsed) = parsed {
        let tree = crate::usb_playlist_path::PlaylistTree::new(&parsed.playlist_tree);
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

/// The Export playlists page's full word for a playlist's status, shown as
/// the cell's tooltip.
fn batch_export_status_text(status: BatchExportStatus) -> Text {
    match status {
        BatchExportStatus::New => tr::batch_export_status_new(),
        BatchExportStatus::OnStick => tr::batch_export_status_on_stick(),
        BatchExportStatus::OnStickChanged => tr::batch_export_status_changed(),
    }
}

/// The Export playlists page's compressed word for a playlist's status.
fn batch_export_status_label(status: BatchExportStatus) -> Text {
    match status {
        BatchExportStatus::New => tr::batch_export_status_new_short(),
        BatchExportStatus::OnStick => tr::batch_export_status_on_stick_short(),
        BatchExportStatus::OnStickChanged => tr::batch_export_status_changed_short(),
    }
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

/// The Export playlists page's last-export details: the full line for
/// tooltips, the date/time for the clock icon, and the drive name shown
/// beside it (its name then, else its folder's).
struct BatchExportLastExport {
    text: String,
    time_text: String,
    drive_text: String,
}

/// When and to which drive a list was last exported, as recorded: its
/// time, the drive's name then and its folder.
#[derive(Debug, Clone, Default)]
struct LastExportFacts {
    at: Option<String>,
    usb_name: Option<String>,
    usb_root: Option<String>,
}

impl LastExportFacts {
    fn of_playlist(playlist: &Playlist) -> Self {
        Self {
            at: playlist.last_exported_at.clone(),
            usb_name: playlist.last_exported_usb_name.clone(),
            usb_root: playlist.last_exported_usb_root.clone(),
        }
    }

    /// The recorded time, when there is one.
    fn at(&self) -> Option<&str> {
        self.at.as_deref().filter(|at| !at.trim().is_empty())
    }
}

fn batch_export_last_export(facts: &LastExportFacts) -> BatchExportLastExport {
    let Some(at) = facts.at() else {
        return BatchExportLastExport {
            text: tr::batch_export_never().render(),
            time_text: String::new(),
            drive_text: String::new(),
        };
    };
    let date = crate::utils::local_date_time(at);
    let drive = facts
        .usb_name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| facts.usb_root.as_deref().and_then(usb_drive_label));
    let (text, drive_text) = match drive {
        Some(drive) => (
            tr::batch_export_last_exported(date.clone(), drive.clone()).render(),
            drive,
        ),
        None => (
            tr::batch_export_last_exported_no_drive(date.clone()).render(),
            String::new(),
        ),
    };
    BatchExportLastExport {
        text,
        time_text: date,
        drive_text,
    }
}

/// One list of the Export playlists page, before its row is built: an app
/// playlist or a library list, read the way its export reads it.
struct OverviewList {
    id: String,
    name: String,
    /// Its folders, as the USB playlist it matches is found by.
    folder_path: Option<String>,
    data: ExportPlaylistData,
    last: LastExportFacts,
    /// A library list's tracks its export analyzes first (Mixxx).
    analyze_count: usize,
    /// Whether missing analysis blocks it: an app playlist's. A rekordbox
    /// list is exported as rekordbox has it, a Mixxx list's export analyzes.
    check_analysis: bool,
}

/// The page's lists of one source, and their tree.
struct OverviewLists {
    lists: Vec<OverviewList>,
    tree: Vec<crate::models::PlaylistListRow>,
}

/// What every row of the page is compared against: the stick's playlists,
/// its formats and the tracks it holds.
struct OverviewStick {
    contents: std::sync::Arc<super::usb::cache::UsbPlaylistContents>,
    facts: std::sync::Arc<UsbTrackFacts>,
    formats: super::usb::identity::UsbAudioFormats,
}

/// The setting that remembers the Export playlists page's source.
const SETTING_EXPORT_PLAYLISTS_SOURCE: &str = "export_playlists_source";

/// The libraries the page can export from: the app, then each library
/// whose database is on this computer.
fn available_export_sources() -> Vec<crate::models::ExportSource> {
    use crate::models::ExportSource;
    let mut sources = vec![ExportSource::App];
    if super::external_import::external_db_path(
        None,
        super::rekordbox_import::external_rekordbox_db_candidates,
    )
    .is_ok()
    {
        sources.push(ExportSource::Rekordbox);
    }
    if super::external_import::external_db_path(
        None,
        super::mixxx_import::external_mixxx_db_candidates,
    )
    .is_ok()
    {
        sources.push(ExportSource::Mixxx);
    }
    sources
}

/// A source's name on the switch and in the first section's header.
fn export_source_label(source: crate::models::ExportSource) -> (String, String) {
    use crate::models::ExportSource;
    match source {
        ExportSource::App => (
            tr::batch_export_source_app().render(),
            tr::ui_export_playlists_section_app().render(),
        ),
        ExportSource::Rekordbox => {
            let label = tr::ui_export_playlists_section_rekordbox().render();
            (label.clone(), label)
        }
        ExportSource::Mixxx => {
            let label = tr::ui_export_playlists_section_mixxx().render();
            (label.clone(), label)
        }
    }
}

/// Each library list's last export, by its key (`usb_device_exports`).
fn library_last_exports(
    conn: &rusqlite::Connection,
) -> BackendResult<HashMap<String, LastExportFacts>> {
    let mut stmt = conn.prepare(
        "SELECT e.external_playlist_key, e.exported_at, d.label, d.root_path
         FROM usb_device_exports e LEFT JOIN usb_devices d ON d.id = e.usb_device_id
         WHERE e.external_playlist_key IS NOT NULL
         ORDER BY e.exported_at, e.created_at",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            LastExportFacts {
                at: row.get(1)?,
                usb_name: row.get(2)?,
                usb_root: row.get(3)?,
            },
        ))
    })?;
    let mut latest = HashMap::new();
    for row in rows {
        let (key, facts) = row?;
        latest.insert(key, facts);
    }
    Ok(latest)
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
            let (status_text, status_label) = match status {
                BatchExportFolderStatus::New => (
                    batch_export_status_text(BatchExportStatus::New),
                    batch_export_status_label(BatchExportStatus::New),
                ),
                BatchExportFolderStatus::OnStick => (
                    batch_export_status_text(BatchExportStatus::OnStick),
                    batch_export_status_label(BatchExportStatus::OnStick),
                ),
                BatchExportFolderStatus::OnStickChanged => (
                    batch_export_status_text(BatchExportStatus::OnStickChanged),
                    batch_export_status_label(BatchExportStatus::OnStickChanged),
                ),
                BatchExportFolderStatus::Partly => {
                    let text = tr::batch_export_folder_status_partly(
                        statuses
                            .iter()
                            .filter(|status| **status != BatchExportStatus::New)
                            .count(),
                        statuses.len(),
                    );
                    (text.clone(), text)
                }
            };
            BatchExportFolderRow {
                folder_id: folder.id.clone(),
                status,
                status_text: status_text.render(),
                status_label: status_label.render(),
            }
        })
        .collect()
}

/// The `tracks` columns (alias `t`) an exported track is read from, in
/// [`export_track_from_row`]'s order.
const EXPORT_TRACK_COLUMNS: &str = "t.id, t.title, t.artist, t.album, t.track_number, t.bpm, t.tonality, t.file_path,
       MIN(COALESCE(t.file_created_at, t.file_modified_at),
           COALESCE(t.file_modified_at, t.file_created_at)),
       t.file_size_bytes, t.sample_rate_hz, t.bit_depth, t.bitrate_kbps,
       t.disc_number, t.subtitle, t.comment, t.title_for_search, t.kuvo_delivery_comment,
       t.dj_play_count, t.rating, t.color_id, t.artist_id_lyricist, t.artist_id_original_artist,
       t.artist_id_remixer, t.artist_id_composer, t.genre_id, t.genre, t.label_id, t.isrc, t.release_year, t.release_date,
       t.recorded_date, t.artwork_path, t.waveform_peaks_path, t.duration_ms,
       t.format_ext, t.first_beat_ms,
       (t.rekordbox_db_source = 1
        AND COALESCE(t.bpm_analyzer, 'rekordbox') = 'rekordbox'
        AND COALESCE(t.first_beat_ms_source, 'rekordbox') = 'rekordbox')";

/// How many columns [`EXPORT_TRACK_COLUMNS`] has: a query's next column is
/// at this index.
const EXPORT_TRACK_COLUMN_COUNT: usize = 38;

/// An app track as the export reads it ([`EXPORT_TRACK_COLUMNS`]), at
/// position 0 and without its cues.
fn export_track_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExportTrackData> {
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
        position: 0,
        transcode_format: None,
        library_identity: None,
        analysis_as_is: false,
        file_type: row
            .get::<_, Option<String>>(35)?
            .as_deref()
            .map(|ext| crate::track_formats::track_rekordbox_file_type(ext, bit_depth)),
        first_beat_ms: row.get::<_, Option<i64>>(36)?.map(|v| v as u32),
        beatgrid_from_rekordbox: row.get(37)?,
        cues: Vec::new(),
    })
}

/// Fills each of `tracks`' cues from the library.
fn with_track_cues(
    conn: &rusqlite::Connection,
    tracks: &mut [ExportTrackData],
) -> BackendResult<()> {
    let mut track_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
    track_ids.sort();
    track_ids.dedup();
    let cues_by_track = crate::service::cues::load_track_cues_bulk(conn, &track_ids)?;
    for track in tracks {
        if let Some(cues) = cues_by_track.get(&track.id) {
            track.cues = cues.clone();
        }
    }
    Ok(())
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
                    crate::models::ExportSource::App,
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
            .then(|| {
                self.playlists_export_space(
                    req.source,
                    &req.playlist_ids,
                    Path::new(usb_root),
                    req.purge,
                )
            })
            .and_then(Result::ok);
        Ok(GetPlaylistExportSpaceData { export_space })
    }

    /// The Export playlists page: every list of the chosen source in its
    /// order (the app's playlists, or a library's own lists), with whether
    /// the stick has it and why it can't be exported, if it can't.
    pub fn get_batch_export_overview(
        &self,
        req: crate::models::GetBatchExportOverviewRequest,
    ) -> BackendResult<BatchExportOverviewData> {
        let usb_root = self
            .selected_usb_root()
            .ok_or_else(|| BackendError::Validation(tr::error_usb_root_none()))?;
        let conn = self.db.connect()?;
        let sources = available_export_sources();
        let source = self.batch_export_source(&conn, req.source, &sources)?;
        let usb_identity = usb_identity_for_root(&usb_root);
        let OverviewLists { lists, tree } = self.batch_export_lists(&usb_root, source)?;
        let rows = self.batch_export_rows(&usb_root, &usb_identity, lists)?;
        let prune_stale = export_prune_stale_setting(&conn)?;
        let unanalyzed_count = if source == crate::models::ExportSource::App {
            let playlist_ids: Vec<&str> = rows.iter().map(|row| row.playlist_id.as_str()).collect();
            self.collect_playlists_unanalyzed_track_ids(&conn, &playlist_ids, "")?
                .len()
        } else {
            0
        };
        let folders = batch_export_folder_rows(&tree, &rows);
        Ok(BatchExportOverviewData {
            source,
            sources: sources
                .iter()
                .map(|source| crate::models::BatchExportSourceOption {
                    source: *source,
                    label: export_source_label(*source).0,
                })
                .collect(),
            source_label: export_source_label(source).1,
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

    /// The page's source: the one asked for (then remembered), else the
    /// remembered one; the app when that library isn't on this computer.
    fn batch_export_source(
        &self,
        conn: &rusqlite::Connection,
        asked: Option<crate::models::ExportSource>,
        available: &[crate::models::ExportSource],
    ) -> BackendResult<crate::models::ExportSource> {
        let wanted = match asked {
            Some(source) => {
                crate::service::save_app_setting(
                    conn,
                    SETTING_EXPORT_PLAYLISTS_SOURCE,
                    source.as_str().to_string(),
                )?;
                source
            }
            None => crate::service::app_setting(conn, SETTING_EXPORT_PLAYLISTS_SOURCE)?
                .as_deref()
                .and_then(crate::models::ExportSource::parse)
                .unwrap_or_default(),
        };
        Ok(if available.contains(&wanted) {
            wanted
        } else {
            crate::models::ExportSource::App
        })
    }

    /// Every list of `source` as the page shows it, read the way its export
    /// reads it, and their tree.
    fn batch_export_lists(
        &self,
        usb_root: &Path,
        source: crate::models::ExportSource,
    ) -> BackendResult<OverviewLists> {
        let conn = self.db.connect()?;
        let Some(library) = super::export_library::OpenLibrary::open(source)? else {
            let playlists = with_exports_from_other_computers(
                &self.list_playlists()?.items,
                usb_root,
                &self.usb_playlist_names(usb_root),
                own_master_db_id(&conn)?,
            );
            let mut lists = Vec::with_capacity(playlists.len());
            for playlist in &playlists {
                lists.push(OverviewList {
                    id: playlist.id.clone(),
                    name: playlist.name.clone(),
                    folder_path: playlist.folder_path.clone(),
                    data: self.load_playlist_for_export(&playlist.id)?,
                    last: LastExportFacts::of_playlist(playlist),
                    analyze_count: 0,
                    check_analysis: true,
                });
            }
            let ids: Vec<&str> = lists.iter().map(|list| list.id.as_str()).collect();
            let tree = super::playlist_tree::playlist_list_rows(&conn, &ids)?;
            return Ok(OverviewLists { lists, tree });
        };
        let found = library.lists(self, usb_root)?;
        let mut last = library_last_exports(&conn)?;
        let lists = found
            .lists
            .into_iter()
            .map(|list| OverviewList {
                id: list.playlist.id.clone(),
                last: last.remove(&list.playlist.id).unwrap_or_default(),
                name: list.name,
                folder_path: (!list.folders.is_empty())
                    .then(|| list.folders.join(crate::usb_playlist_path::PATH_SEPARATOR)),
                data: list.playlist,
                analyze_count: list.to_analyze,
                check_analysis: false,
            })
            .collect();
        Ok(OverviewLists {
            lists,
            tree: found.tree,
        })
    }

    /// One row per list, compared with the stick.
    fn batch_export_rows(
        &self,
        usb_root: &Path,
        usb_identity: &str,
        lists: Vec<OverviewList>,
    ) -> BackendResult<Vec<BatchExportRow>> {
        let conn = self.db.connect()?;
        let stick = OverviewStick {
            contents: self.usb_playlist_contents(usb_root, usb_identity),
            // A USB without a PDB yet holds no tracks.
            facts: self.usb_track_facts(usb_root).unwrap_or_default(),
            formats: super::usb::identity::read_usb_audio_formats(usb_root),
        };
        lists
            .into_iter()
            .map(|list| Self::batch_export_row(&conn, usb_root, &stick, list))
            .collect()
    }

    /// A list's row: its counts and size, its state on the stick, what
    /// exporting it would copy and remove, and why it can't be exported, if
    /// it can't. App playlists and library lists both come through here.
    fn batch_export_row(
        conn: &rusqlite::Connection,
        usb_root: &Path,
        stick: &OverviewStick,
        list: OverviewList,
    ) -> BackendResult<BatchExportRow> {
        let OverviewList {
            id,
            name,
            folder_path,
            mut data,
            last,
            analyze_count,
            check_analysis,
        } = list;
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
        let last_export = batch_export_last_export(&last);
        let (disabled_reason, needs_analysis, plan) = Self::batch_export_disabled_reason(
            conn,
            usb_root,
            &mut data,
            &stick.formats,
            check_analysis,
        )?;
        let app_keys = app_playlist_content_keys(&data.tracks, &plan, usb_root);
        let usb_keys = stick.contents.get(&name, folder_path.as_deref());
        let status = match usb_keys {
            None => BatchExportStatus::New,
            Some(usb_keys) if usb_keys == app_keys.as_slice() => BatchExportStatus::OnStick,
            Some(_) => BatchExportStatus::OnStickChanged,
        };
        let removed = match usb_keys {
            Some(usb_keys) if status == BatchExportStatus::OnStickChanged => {
                usb_tracks_removed_on_mirror_export(&app_keys, usb_keys)
            }
            _ => 0,
        };
        // What exporting it alone would copy: its playable tracks the
        // stick lacks.
        apply_export_plan(&mut data.tracks, &plan);
        let copy = page_track_writes(usb_root, &data.tracks, &stick.facts, &page_export_options());
        let copy_text = (copy.tracks > 0).then(|| {
            let space = estimate_export_space(&ExportSpaceRequest {
                usb_root,
                writes: &copy.writes,
                database_growth: copy.database_growth,
                freed: 0,
            });
            tr::batch_export_copy(copy.tracks, byte_size(space.bytes_to_copy)).render()
        });
        let with_copy = |mut text: String| {
            if status != BatchExportStatus::OnStick
                && let Some(copy_text) = &copy_text
            {
                text.push_str(" · ");
                text.push_str(copy_text);
            }
            text
        };
        let mut status_text = with_copy(batch_export_status_text(status).render());
        let mut status_label = with_copy(batch_export_status_label(status).render());
        if removed > 0 {
            status_text.push_str(" · ");
            status_text.push_str(&tr::batch_export_removed_on_mirror(removed).render());
            status_label.push_str(" · ");
            status_label.push_str(&tr::batch_export_removed_short(removed).render());
        }
        if analyze_count > 0 && disabled_reason.is_none() {
            status_text.push_str(" · ");
            status_text.push_str(&tr::batch_export_analyzes(analyze_count).render());
            status_label.push_str(" · ");
            status_label.push_str(&tr::batch_export_analyzes_short(analyze_count).render());
        }
        Ok(BatchExportRow {
            needs_analysis,
            playlist_id: id,
            name,
            track_count,
            duration_text: if duration_ms > 0 {
                crate::utils::duration_text(duration_ms)
            } else {
                String::new()
            },
            duration_ms,
            size_text: byte_size(size_bytes).render(),
            size_bytes,
            last_exported_text: last_export.text,
            last_exported_time_text: last_export.time_text,
            last_exported_drive_text: last_export.drive_text,
            last_exported_at: last.at().unwrap_or("").to_string(),
            status,
            status_text,
            status_label,
            disabled_reason,
            analyze_count,
        })
    }

    /// Why the Export playlists page can't export `data` (`None` when it
    /// can), and whether the reason is missing analysis. Takes the tracks
    /// players don't play out of `data`, as the export would.
    fn batch_export_disabled_reason(
        conn: &rusqlite::Connection,
        usb_root: &Path,
        data: &mut ExportPlaylistData,
        formats: &super::usb::identity::UsbAudioFormats,
        check_analysis: bool,
    ) -> BackendResult<(Option<String>, bool, Vec<ExportFile>)> {
        let reason =
            |text: Text, needs_analysis, plan| Ok((Some(text.render()), needs_analysis, plan));
        if data.tracks.is_empty() {
            return reason(tr::batch_export_reason_empty(), false, Vec::new());
        }
        split_off_unplayable_tracks(data, formats);
        if data.tracks.is_empty() {
            return reason(tr::batch_export_reason_none_playable(), false, Vec::new());
        }
        let paths = data.tracks.iter().map(|track| track.file_path.as_str());
        let missing_sources = !super::export_blocking_missing_source_roots(conn, paths)?.is_empty();
        let needs_analysis =
            check_analysis && ensure_playlist_tracks_analysis_ready(usb_root, data).is_err();
        let plan = plan_export_files(conn, &data.tracks, formats, SourceFacts::Recorded)?;
        if missing_sources {
            return reason(tr::batch_export_reason_source_missing(), false, plan);
        }
        if needs_analysis {
            return reason(tr::batch_export_reason_not_analyzed(), true, plan);
        }
        if plan
            .iter()
            .any(|file| matches!(file, ExportFile::Refused(_)))
        {
            return reason(tr::batch_export_reason_formats(), false, plan);
        }
        Ok((None, false, plan))
    }

    /// The playlist heading's export estimate (see `estimate_export_space`)
    /// against the USB's free space, and its tracks in formats the USB's
    /// USB audio formats don't allow. With `purge`, what the purge deletes
    /// counts as free space, and the answer carries its confirmation.
    pub(crate) fn playlists_export_space(
        &self,
        source: crate::models::ExportSource,
        playlist_ids: &[String],
        usb_root: &Path,
        purge: bool,
    ) -> BackendResult<PlaylistExportSpace> {
        // Each chosen list with its name and folders, as the purge's
        // summary counts the stick's playlists.
        let (loaded, chosen): (Vec<ExportPlaylistData>, Vec<(String, Option<String>)>) =
            match super::export_library::OpenLibrary::open(source)? {
                None => {
                    let playlists = self.list_playlists()?.items;
                    let chosen = playlists
                        .iter()
                        .filter(|item| playlist_ids.contains(&item.id))
                        .map(|item| (item.name.clone(), item.folder_path.clone()))
                        .collect();
                    let loaded = playlist_ids
                        .iter()
                        .map(|id| self.load_playlist_for_export(id))
                        .collect::<BackendResult<Vec<_>>>()?;
                    (loaded, chosen)
                }
                Some(library) => {
                    let refs = super::export_library::library_list_refs(source, playlist_ids)?;
                    let mut loaded = Vec::with_capacity(refs.len());
                    let mut chosen = Vec::with_capacity(refs.len());
                    for list in &refs {
                        let list = library.page_list(self, list, usb_root)?;
                        chosen.push((
                            list.name.clone(),
                            (!list.folders.is_empty()).then(|| {
                                list.folders.join(crate::usb_playlist_path::PATH_SEPARATOR)
                            }),
                        ));
                        loaded.push(list.playlist);
                    }
                    (loaded, chosen)
                }
            };
        let mut playlist = merged_export_playlist(&loaded);
        let list_track_count = playlist.tracks.len();
        let conn = self.db.connect()?;
        let formats = super::usb::identity::read_usb_audio_formats(usb_root);
        split_off_unplayable_tracks(&mut playlist, &formats);
        let plan = plan_export_files(&conn, &playlist.tracks, &formats, SourceFacts::Recorded)?;
        // Sized as the files export will copy: a transcode by its own size,
        // one still to make by an estimate.
        apply_export_plan(&mut playlist.tracks, &plan);
        let mut convert = Vec::new();
        let mut refused = Vec::new();
        for file in &plan {
            match file {
                ExportFile::Source | ExportFile::Transcode(_) => {}
                ExportFile::Make(format) => convert.push(format.label().to_string()),
                ExportFile::Refused(format) => refused.push(format.label().to_string()),
            }
        }
        let purge = if purge {
            let summary = self.purge_summary(usb_root, &chosen, &playlist.tracks)?;
            Some((chosen.len(), summary))
        } else {
            None
        };
        let facts = self.usb_track_facts(usb_root)?;
        // What the export deletes before it copies is room too.
        let freed = match &purge {
            Some((_, summary)) => summary.bytes,
            None if export_prune_stale_setting(&conn)? => {
                let kept = super::export_purge::KeptTracks::of(usb_root, &playlist.tracks)
                    .files(usb_root, &facts);
                super::export_purge::files_size_on_stick(
                    usb_root,
                    &mirror_removed_files(usb_root, &chosen, &kept)?,
                )
            }
            None => 0,
        };
        let copy = page_track_writes(usb_root, &playlist.tracks, &facts, &page_export_options());
        let space = estimate_export_space(&ExportSpaceRequest {
            usb_root,
            writes: &copy.writes,
            database_growth: copy.database_growth,
            freed,
        });
        let available_bytes = usb_mount_available_bytes(usb_root);
        let fits = space.shortfall(available_bytes).is_none();
        let (format_notice, format_notice_blocks) = format_notice(&convert, &refused);
        let mut summary_text = export_space_text(
            copy.tracks,
            list_track_count,
            space.bytes_to_copy,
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
            bytes_to_copy: space.bytes_to_copy,
            tracks_to_copy: copy.tracks,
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
        let shown = match usb_root.as_deref() {
            Some(root) => with_exports_from_other_computers(
                &playlists,
                root,
                &usb_playlist_names,
                own_master_db_id(&conn)?,
            ),
            None => playlists.clone(),
        };
        let playlist_usb_export_status = compute_playlist_usb_export_status(
            &shown,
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
                sort_by: Some(sort.sort_by),
                sort_dir: sort.sort_dir,
                move_entry_id: None,
                before_entry_id: None,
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
            None,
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
        let usb_identity = usb_identity_for_root(&usb_root);
        let lists = self.batch_export_lists(&usb_root, req.source)?.lists;
        let rows = self.batch_export_rows(&usb_root, &usb_identity, lists)?;
        // In the source's order, whatever order they were asked in.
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
        // A library list's tracks are made ready first (Mixxx: imported and
        // analyzed), under the write lock and before the backup: the stick
        // isn't touched until the databases are written.
        let library = super::export_library::OpenLibrary::open(req.source)?;
        let mut library_warnings = Vec::new();
        if let Some(library) = &library {
            let refs = super::export_library::library_list_refs(req.source, &ids)?;
            library.prepare(
                self,
                &usb_root,
                &refs,
                &mut library_warnings,
                &mut |done, total, text| on_progress(done, total, text),
            )?;
        }
        let mut run = self.run_export(
            &usb_write_guard,
            &usb_root,
            &ids,
            &options,
            layout,
            library.as_ref(),
            &mut on_progress,
        )?;
        library_warnings.append(&mut run.warnings);
        run.warnings = library_warnings;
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
    /// held USB write lock, in three phases:
    ///
    /// 1. Plan: load and check every playlist, make transcodes, plan each
    ///    track's writes, and check they fit. Nothing on the stick changes.
    /// 2. Additive export: copy the files (a purge and a mirror copy after
    ///    their delete) and write both databases once, for all the playlists,
    ///    in their staged copies.
    /// 3. Mirror-only removal: drop the rows and the files of tracks that left
    ///    a mirrored playlist; a purge deletes everything nothing uses
    ///    instead. Then their copy.
    ///
    /// The databases go to the stick last, once every file they name is there.
    #[allow(clippy::too_many_arguments)]
    fn run_export<F>(
        &self,
        usb_write_guard: &staging::UsbWriteGuard<'_>,
        usb_root: &Path,
        playlist_ids: &[String],
        options: &ExportToUsbOptions,
        layout: ExportLayout,
        library: Option<&super::export_library::OpenLibrary>,
        on_progress: &mut F,
    ) -> BackendResult<ExportRun>
    where
        F: crate::progress::ProgressFn,
    {
        // 1. Plan.
        let mut runs = self.load_export_runs(usb_root, playlist_ids, library)?;
        let media_root = usb_root.join(USB_CONTENTS_DIR);
        let total_steps = runs
            .iter()
            .map(|run| run.playlist.tracks.len())
            .sum::<usize>()
            + 1;
        on_progress(0, total_steps, &tr::export_progress_preparing().render());
        let mut warnings = Vec::<WarningEntry>::new();
        self.prepare_export_tracks(usb_root, &mut runs, &mut warnings, on_progress)?;
        let local_conn = self.db.connect()?;
        let mut planned = {
            let mut planner =
                TrackPlanner::new(&local_conn, usb_root, &media_root, options, &mut warnings)?;
            planner.plan_runs(&mut runs, &mut warnings)?
        };
        if library.is_none() {
            self.pull_player_cues_for_export(&local_conn, usb_root, &mut runs, &mut planned)?;
        }
        // The exact space check: after the plan (which knows the files, the
        // targets and the rows) and before the first USB write.
        self.ensure_export_space(usb_root, &local_conn, &runs, &planned, options, layout)?;
        std::fs::create_dir_all(&media_root)?;

        // 2. Additive export.
        // A purge and a mirror export copy after their delete, so their
        // progress counts the copy after this step.
        let mut written_cues = WrittenCues::new();
        self.note_cues_to_write(
            &local_conn,
            usb_root,
            planned
                .iter()
                .filter(|item| {
                    item.writes.iter().any(|write| {
                        matches!(
                            write,
                            StickWrite::AnalysisBundle(_) | StickWrite::AnalysisPpth { .. }
                        )
                    })
                })
                .map(|item| {
                    let track = &runs[item.run].playlist.tracks[item.track];
                    (item.exported_path.as_str(), track.cues.as_slice())
                }),
        )?;
        let copy_after_removal = layout.purge || options.prune_stale;
        let database_step = if copy_after_removal {
            0
        } else {
            let artwork_failed = write_planned_tracks(
                &planned,
                &runs,
                usb_root,
                total_steps,
                on_progress,
                &mut warnings,
                &mut written_cues,
            )?;
            // Not on the stick after all: the databases don't name it.
            // The same exported track can appear in several manifest entries,
            // so clear every link's copy and count the unique write once.
            let mut failed_paths = HashSet::<String>::new();
            for (run, manifest) in artwork_failed {
                let path = runs[run].manifest_tracks[manifest].exported_path.clone();
                if !failed_paths.insert(path.clone()) {
                    continue;
                }
                for run in &mut runs {
                    for track in &mut run.manifest_tracks {
                        if track.exported_path == path && track.owns_artwork {
                            track.artwork_path = None;
                            track.owns_artwork = false;
                        }
                    }
                }
                runs[run].exported_artworks = runs[run].exported_artworks.saturating_sub(1);
            }
            total_steps
        };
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
        for run in &runs {
            // A purge and a mirror export copy after their databases are
            // staged; the files are checked after the copy.
            validate_export_manifest_before_db_write(usb_root, &run.manifest, !copy_after_removal)?;
        }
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
        // The write to the stick's databases, from the eDB write to the
        // prune's row removal, committed once.
        let mut session = self.usb_write_session(usb_write_guard, usb_root, backup, &mut warnings);
        let before = self.write_export_databases(
            &mut session,
            usb_root,
            &runs,
            options,
            layout,
            copy_after_removal,
            &mut warnings,
        )?;

        // 3. Mirror-only removal (or the purge).
        if copy_after_removal && !layout.purge {
            settle_mirror_drops(&mut session, usb_root, &mut runs, &before)?;
        }
        if copy_after_removal {
            // Refused here, the export has deleted nothing.
            session.check_commit()?;
            for run in &runs {
                let prune_result = prune_stale_export_owned_files(usb_root, &run.prunable)?;
                logging::debug(
                    "export",
                    format!(
                        "prune stale enabled: removed {}, missing {}, skipped {}",
                        prune_result.removed, prune_result.missing, prune_result.skipped
                    ),
                );
            }
        }
        if layout.purge {
            on_progress(
                database_step,
                total_steps,
                &tr::export_progress_purging().render(),
            );
            let manifests = runs.iter().map(|run| &run.manifest).collect::<Vec<_>>();
            let sources = super::export_purge::SourceFoldersOnStick::read(&local_conn, usb_root)?;
            super::export_purge::delete_unused_files(usb_root, &manifests, &sources)?;
            super::export_purge::forget_engine_history(usb_root)?;
        }
        // A purge and a mirror export copy after their files are removed, so
        // the freed space is room. An artwork that fails now stays named in
        // the databases; `verify_exported_files` warns about it.
        if copy_after_removal {
            write_planned_tracks(
                &planned,
                &runs,
                usb_root,
                total_steps,
                on_progress,
                &mut warnings,
                &mut written_cues,
            )?;
            for run in &runs {
                // Bookend to the pre-DB-write manifest check: prove the
                // removal didn't delete a reused file the playlists still
                // reference, and the copy made the rest.
                validate_export_manifest_after_prune(usb_root, &run.manifest)?;
                // The checks the database write left out: the files are here now.
                warnings.extend(verify_exported_files(usb_root, &run.manifest)?);
            }
            on_progress(
                total_steps,
                total_steps,
                &tr::export_progress_finalizing_export_metadata().render(),
            );
        }
        count_cue_updates(&mut session, &written_cues)?;
        // Last, so an export that stops earlier leaves the stick's databases
        // as they were, and the next one finishes the job.
        session.commit()?;

        // After the prune, which can still drop PDB rows.
        if super::usb::identity::read_usb_engine_library(usb_root) {
            on_progress(
                total_steps,
                total_steps,
                &tr::export_progress_writing_engine_dj_library().render(),
            );
        }
        warnings.extend(self.refresh_engine_library(usb_root));
        let mut recorded = Vec::with_capacity(runs.len());
        for run in &runs {
            recorded.push(self.record_playlist_export(&local_conn, usb_root, run)?);
        }
        self.record_export_on_stick(&local_conn, usb_root, &runs, &recorded)?;
        self.remember_exported_cues(
            &local_conn,
            usb_root,
            &runs,
            &written_cues,
            library.is_none(),
        )?;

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

    /// Takes the cues set on a player into the library, for the tracks of an
    /// app export whose analysis is already on the stick, and gives the
    /// export the merged list (see `service::cue_sync`).
    fn pull_player_cues_for_export(
        &self,
        local_conn: &rusqlite::Connection,
        usb_root: &Path,
        runs: &mut [PlaylistRun],
        planned: &mut [PlannedTrackWrites],
    ) -> BackendResult<()> {
        let updated_at = |playlist_id: &str| -> BackendResult<Option<String>> {
            Ok(local_conn
                .query_row(
                    "SELECT updated_at FROM playlists WHERE id = ?1",
                    params![playlist_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
        };
        // A playlist nobody edited since it was read.
        let mut unedited = Vec::with_capacity(runs.len());
        for run in runs.iter() {
            unedited.push(updated_at(&run.playlist.id)? == run.updated_at);
        }
        let stamp = now();
        let mut merged = HashMap::<String, Vec<crate::models::TrackCue>>::new();
        for item in planned {
            let track = &runs[item.run].playlist.tracks[item.track];
            for write in &mut item.writes {
                let StickWrite::AnalysisPpth { analysis, cues } = write else {
                    continue;
                };
                let Some(dat) = resolve_usb_side_path(usb_root, analysis) else {
                    continue;
                };
                let copy = super::cue_sync::UsbCopy {
                    track_id: &track.id,
                    media: Path::new(&track.file_path),
                    usb_path: &item.exported_path,
                    dat: &dat,
                };
                let (list, write) =
                    self.pull_cues_for_export(local_conn, usb_root, &copy, &stamp)?;
                merged.insert(item.exported_path.clone(), list);
                *cues = Some(write);
            }
            // The write below reads the playlist's track, the eDB its manifest.
            if let Some(list) = merged.get(&item.exported_path) {
                runs[item.run].playlist.tracks[item.track]
                    .cues
                    .clone_from(list);
            }
        }
        for track in runs.iter_mut().flat_map(|run| &mut run.manifest_tracks) {
            if let Some(list) = merged.get(&track.exported_path) {
                track.cues.clone_from(list);
            }
        }
        // The cues just taken in are part of this export.
        for (run, unedited) in runs.iter_mut().zip(unedited) {
            let now_at = updated_at(&run.playlist.id)?;
            if unedited && now_at.as_deref() == Some(stamp.as_str()) {
                run.updated_at = now_at;
            }
        }
        Ok(())
    }

    /// Remembers the cues the exported tracks now have on the stick, so the
    /// next change there is known for a player's.
    fn remember_exported_cues(
        &self,
        local_conn: &rusqlite::Connection,
        usb_root: &Path,
        runs: &[PlaylistRun],
        written: &WrittenCues,
        from_app: bool,
    ) -> BackendResult<()> {
        let mut seen = HashSet::new();
        for track in runs.iter().flat_map(|run| &run.manifest.tracks) {
            if let Some(cues) = written.get(&track.exported_path)
                && seen.insert(track.exported_path.as_str())
            {
                self.remember_usb_cues(
                    local_conn,
                    usb_root,
                    &track.exported_path,
                    &cues.now,
                    from_app.then_some(track.cues.as_slice()),
                )?;
            }
        }
        Ok(())
    }

    /// Each of `playlist_ids` with its playable tracks and library folders,
    /// refused when one has none or a track's source folder is missing.
    fn load_export_runs(
        &self,
        usb_root: &Path,
        playlist_ids: &[String],
        library: Option<&super::export_library::OpenLibrary>,
    ) -> BackendResult<Vec<PlaylistRun>> {
        let mut runs = Vec::<PlaylistRun>::with_capacity(playlist_ids.len());
        let formats = super::usb::identity::read_usb_audio_formats(usb_root);
        if let Some(library) = library {
            for playlist_id in playlist_ids {
                let list =
                    super::export_library::LibraryListRef::parse(playlist_id).ok_or_else(|| {
                        BackendError::NotFound(tr::error_playlist_not_found(playlist_id))
                    })?;
                let found = library.list(self, &list, usb_root)?;
                let mut playlist = found.playlist;
                if playlist.tracks.is_empty() {
                    return Err(BackendError::Validation(tr::export_error_no_tracks()));
                }
                let unplayable_tracks = split_off_unplayable_tracks(&mut playlist, &formats);
                if playlist.tracks.is_empty() {
                    return Err(BackendError::Validation(tr::export_error_none_playable()));
                }
                let folders = found
                    .folders
                    .iter()
                    .map(|name| crate::pdb::reader::PdbPlaylistTreeRow {
                        id: 0,
                        parent_id: 0,
                        sort_order: 0,
                        is_folder: true,
                        name: name.clone(),
                    })
                    .collect();
                let mut run = PlaylistRun::new(playlist, folders, None, unplayable_tracks);
                run.library_key = Some(list.key());
                if found.deleted > 0 {
                    let library_name = match list.source {
                        crate::models::ExportSource::Mixxx => "Mixxx",
                        _ => "rekordbox",
                    };
                    run.notes.push(logging::log_text(
                        Level::Warn,
                        "export",
                        "export.library-tracks-deleted",
                        &tr::scan_warning_playlist_tracks_deleted(
                            found.deleted,
                            &found.name,
                            library_name,
                        ),
                    ));
                }
                runs.push(run);
            }
            return self.refuse_missing_source_roots(runs);
        }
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
        self.refuse_missing_source_roots(runs)
    }

    /// `runs`, refused when a track's source folder is missing.
    fn refuse_missing_source_roots(
        &self,
        runs: Vec<PlaylistRun>,
    ) -> BackendResult<Vec<PlaylistRun>> {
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
        Ok(runs)
    }

    /// Checks the planned tracks before anything is copied, and makes them
    /// ready: their analysis and their transcodes.
    fn prepare_export_tracks<F>(
        &self,
        usb_root: &Path,
        runs: &mut [PlaylistRun],
        warnings: &mut Vec<WarningEntry>,
        on_progress: &mut F,
    ) -> BackendResult<()>
    where
        F: crate::progress::ProgressFn,
    {
        for run in runs.iter_mut() {
            warnings.append(&mut run.notes);
        }
        for run in runs.iter() {
            for track in &run.unplayable_tracks {
                warnings.push(logging::log_text(
                    Level::Warn,
                    "export",
                    "export.unplayable-format",
                    &tr::export_warning_unplayable_format(&track.file_path),
                ));
            }
            // A rekordbox list goes as rekordbox has it: its analysis is
            // rekordbox's, never checked here.
            if !run.playlist.tracks.iter().all(|track| track.analysis_as_is) {
                ensure_playlist_tracks_analysis_ready(usb_root, &run.playlist)?;
            }
        }
        for run in runs.iter_mut() {
            // A track whose transcode couldn't be made is left off, like one
            // whose file is missing.
            let (skipped, unplayable) =
                self.use_transcodes_for_export(usb_root, &mut run.playlist, warnings, on_progress)?;
            run.skipped_tracks = skipped;
            run.unplayable_tracks.extend(unplayable);
            if run.playlist.tracks.is_empty() {
                return Err(BackendError::Validation(tr::export_error_none_convertible()));
            }
        }
        Ok(())
    }

    /// Writes the export's playlists into both databases in `session`: the
    /// eDB first, then the PDB with the eDB's playlist ids and folders, each
    /// checked after its write.
    #[allow(clippy::too_many_arguments)]
    fn write_export_databases(
        &self,
        session: &mut staging::UsbWriteSession<'_>,
        usb_root: &Path,
        runs: &[PlaylistRun],
        options: &ExportToUsbOptions,
        layout: ExportLayout,
        copy_after_removal: bool,
        warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<Vec<PreWriteEntries>> {
        // Same flag `playlist_locks_reorder_on_export` (above) keys off of --
        // see that function's doc comment. Forcing the app's track order
        // rewrites the playlists' entries the same way, without the prune.
        let mirror_playlist_entries = options.prune_stale || layout.force_track_order;
        // A purge writes into empty databases; a stick with only one
        // database gets the other first, so the export lands in both.
        if layout.purge {
            super::export_purge::start_from_empty_databases(session, warnings)?;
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
        let pdb_folders: Vec<Option<Vec<crate::pdb::reader::PdbPlaylistTreeRow>>> = {
            let tree_rows = match session.edb()? {
                Some(conn) => crate::edb::read_edb_playlist_tree(conn)?,
                None => Vec::new(),
            };
            let tree = crate::usb_playlist_path::PlaylistTree::new(&tree_rows);
            runs.iter()
                .zip(&edb_results)
                .map(|(run, written)| {
                    (!run.folders.is_empty()).then(|| {
                        tree_rows
                            .iter()
                            .find(|row| i64::from(row.id) == written.playlist_id)
                            .map(|row| tree.folder_rows(row.parent_id))
                            .unwrap_or_else(|| run.folders.clone())
                    })
                })
                .collect()
        };
        for (run, written) in runs.iter().zip(&edb_results) {
            // Always keep exportExt.pdb byte-stable in normal export.
            // Strict integrity checks can fail when exportExt header/count
            // bytes are rewritten from eDB-derived values.
            // A purge and a mirror export check their files once they have
            // copied them.
            if !copy_after_removal {
                warnings.extend(verify_exported_files(usb_root, &run.manifest)?);
            }
            self.verify_export_outputs(
                usb_root,
                &run.playlist,
                &run.manifest,
                Some(EdbCheck {
                    conn: session.edb()?.map(|conn| (&*conn, &written.written)),
                    assets: !copy_after_removal,
                }),
                None,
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
            playlists: pdb_written,
        } = write_pdb_playlists_in(session, &pdb_writes)?;
        for (run, written) in runs.iter().zip(&pdb_written) {
            if !copy_after_removal {
                warnings.extend(verify_exported_files(usb_root, &run.manifest)?);
            }
            self.verify_export_outputs(
                usb_root,
                &run.playlist,
                &run.manifest,
                None,
                Some(written),
            )?;
        }
        logging::debug(
            "export",
            format!("PDB written (tracks: {inserted_tracks}, playlists: {inserted_playlists})"),
        );
        Ok(edb_results
            .iter()
            .zip(&pdb_written)
            .map(|(edb, pdb)| PreWriteEntries {
                edb_content_ids: edb.written.pre_write_content_sequence.clone(),
                pdb_track_ids: pdb.pre_write_track_sequence.clone(),
            })
            .collect())
    }

    /// Stamps the export on the stick (`usb::export_stamps`), then remembers
    /// it as this drive's last one: the next connect checks that the drive
    /// holding this name has it, which a copy made before now doesn't. Only an
    /// export the stick itself shows is remembered, by its stamp or its log.
    fn record_export_on_stick(
        &self,
        local_conn: &rusqlite::Connection,
        usb_root: &Path,
        runs: &[PlaylistRun],
        recorded: &[RecordedExport],
    ) -> BackendResult<()> {
        let Some(last) = recorded.last() else {
            return Ok(());
        };
        let stamps = runs
            .iter()
            .zip(recorded)
            .map(|(run, export)| ExportedPlaylistStamp {
                folders: run.folders.iter().map(|row| row.name.clone()).collect(),
                name: run.playlist.name.clone(),
                exported_at: export.record.exported_at.clone(),
                tracks: run.manifest.tracks.len(),
            })
            .collect::<Vec<_>>();
        let master_db_id = Self::ensure_local_u32_setting(
            local_conn,
            SETTING_EXPORT_MASTER_DB_ID,
            "master-db-id",
        )?;
        let stamped = self.stamp_exported_playlists(
            usb_root,
            master_db_id,
            &stamps,
            Some(&last.record.exported_at),
        );
        let on_stick = if stamped.is_ok() {
            Some(last)
        } else {
            recorded.iter().rev().find(|export| export.logged)
        };
        super::usb::export_stamps::log_failure(stamped);
        if let Some(export) = on_stick
            && let Some(name) = super::usb::identity::drive_name(usb_root)
        {
            super::usb::identity::record_drive_export(
                local_conn,
                &name,
                &export.record.exported_at,
            )?;
        }
        Ok(())
    }

    /// The app's record of one exported playlist: the files it owns on the
    /// stick, its "last exported" line, and the export logs.
    fn record_playlist_export(
        &self,
        local_conn: &rusqlite::Connection,
        usb_root: &Path,
        run: &PlaylistRun,
    ) -> BackendResult<RecordedExport> {
        let playlist = &run.playlist;
        let manifest = &run.manifest;
        // The drive's name is kept as it is now: the mount path can later
        // belong to another stick, so looking the name up by path when
        // the line is shown could name a drive that never got this export.
        // A playlist edited since the export read it keeps its previous
        // mark: the stick doesn't have that edit. A library list has no app
        // playlist: its "last exported" is its `usb_device_exports` row.
        if run.library_key.is_none() {
            local_conn.execute(
            "UPDATE playlists SET last_exported_at = ?1, last_exported_usb_root = ?2, last_exported_track_count = ?3, last_exported_usb_name = ?4 WHERE id = ?5 AND updated_at IS ?6",
            params![
                now(),
                usb_root.to_string_lossy().to_string(),
                manifest.tracks.len() as i64,
                super::usb::identity::usb_drive_name(local_conn, usb_root),
                playlist.id,
                run.updated_at
            ],
            )?;
        }
        // With analysis files, every track's bundle got the library's
        // waveforms (fresh, or synced onto a reused one).
        let logged = append_export_log_record(
            usb_root,
            playlist,
            manifest,
            manifest.options.include_analysis,
        );
        if let Err(err) = &logged {
            logging::debug(
                "export",
                format!("USB export log append skipped: {err}", err = err.english()),
            );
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
            "INSERT INTO usb_device_exports (id, usb_device_id, playlist_id, playlist_name, exported_at, track_count, track_fingerprints, created_at, external_playlist_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                Uuid::now_v7().to_string(),
                usb_device_id,
                run.library_key.is_none().then_some(&playlist.id),
                export_record.playlist_name,
                export_record.exported_at,
                manifest.tracks.len() as i64,
                track_fingerprints_json,
                now(),
                run.library_key,
            ],
        )?;
        Ok(RecordedExport {
            record: export_record,
            logged: logged.is_ok(),
        })
    }

    fn verify_export_outputs(
        &self,
        usb_root: &Path,
        playlist: &ExportPlaylistData,
        manifest: &ExportManifest,
        edb: Option<EdbCheck<'_>>,
        pdb: Option<&WrittenPdbPlaylist>,
    ) -> BackendResult<()> {
        if let Some(edb) = &edb {
            match edb.conn {
                Some((conn, written)) => verify_edb_content_with_conn(
                    usb_root, conn, playlist, written, manifest, edb.assets,
                )?,
                None => verify_edb_content(usb_root, playlist, manifest)?,
            }
        }
        if let Some(written) = pdb {
            verify_pdb_content(usb_root, playlist, manifest, written)?;
        }

        logging::debug(
            "export",
            format!(
                "export verification passed (db: {}, pdb: {}, tracks: {})",
                if edb.is_some() { "checked" } else { "skipped" },
                if pdb.is_some() { "checked" } else { "skipped" },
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
            // Only an app track has transcodes; a rekordbox track in a
            // format the stick doesn't take is left off, with a warning.
            if let ExportFile::Make(format) = file
                && track.library_identity.is_none()
                && !track.analysis_as_is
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
        let conn = self.db.connect()?;
        let mut kept = Vec::with_capacity(playlist.tracks.len());
        let mut dropped = 0usize;
        let mut unplayable = Vec::new();
        for (mut track, file) in std::mem::take(&mut playlist.tracks).into_iter().zip(plan) {
            match file {
                ExportFile::Source => kept.push(track),
                ExportFile::Transcode(file) => {
                    let bundle = track.waveform_peaks_path.as_deref().and_then(|bundle| {
                        prepare_transcode_bundle(&conn, &data_dir, bundle, &file)
                    });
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

        let mut stmt = conn.prepare(&format!(
            "SELECT {EXPORT_TRACK_COLUMNS}, pt.position
             FROM playlist_tracks pt
             JOIN tracks t ON t.id = pt.track_id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position ASC"
        ))?;
        let rows = stmt.query_map(params![playlist_id], |row| {
            let mut track = export_track_from_row(row)?;
            track.position = row.get::<_, i64>(EXPORT_TRACK_COLUMN_COUNT)? as usize;
            Ok(track)
        })?;
        playlist.tracks = rows.collect::<Result<Vec<_>, _>>()?;
        with_track_cues(&conn, &mut playlist.tracks)?;
        Ok(playlist)
    }

    /// The export's data for each of the app tracks `ids`, by id, with
    /// their cues; an id the library doesn't have is left out.
    pub(crate) fn load_export_tracks_by_id(
        conn: &rusqlite::Connection,
        ids: &[String],
    ) -> BackendResult<HashMap<String, ExportTrackData>> {
        let mut tracks = Vec::new();
        let mut unique = ids.to_vec();
        unique.sort();
        unique.dedup();
        for chunk in unique.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let mut stmt = conn.prepare(&format!(
                "SELECT {EXPORT_TRACK_COLUMNS} FROM tracks t WHERE t.id IN ({placeholders})"
            ))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                export_track_from_row(row)
            })?;
            for row in rows {
                tracks.push(row?);
            }
        }
        with_track_cues(conn, &mut tracks)?;
        Ok(tracks
            .into_iter()
            .map(|track| (track.id.clone(), track))
            .collect())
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

    pub(crate) fn ensure_local_u32_setting(
        conn: &rusqlite::Connection,
        key: &str,
        seed_suffix: &str,
    ) -> BackendResult<i64> {
        let existing = crate::service::app_setting(conn, key)?;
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
        crate::service::save_app_setting(conn, key, value.to_string())?;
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
}

#[cfg(test)]
mod tests {
    use super::{
        BackendService, ContentFingerprint, EXPORT_FREE_SPACE_HEADROOM_BYTES, ExportFile,
        ExportSpace, FREE_BYTES_FOR_TEST, PageWrites, SpaceWrite, TrackPlanner, UsbPlaylistNames,
        UsbTrackFacts, compute_playlist_usb_export_status, content_fingerprint_key,
        ensure_playlist_tracks_analysis_ready, existing_usb_relative_if_file,
        existing_usb_relative_if_present, export_space_shortfall, format_notice, has_core_analysis,
        has_required_analysis, insufficient_space_error, normalize_playlist_name_for_compare,
        playlist_locks_reorder_on_export, refused_formats_error,
        resolve_collision_free_media_target, usb_drive_label,
        usb_playlist_names_for_export_compare, usb_root_last_segment,
        usb_tracks_removed_on_mirror_export, validate_export_manifest_after_prune,
        validate_export_manifest_before_db_write, verify_exported_files,
    };
    use crate::error::BackendError;
    use crate::models::{CreatePlaylistRequest, ExportToUsbOptions, ExportToUsbRequest, Playlist};
    use crate::pdb::reader::{ParsedPdb, PdbPlaylistTreeRow};
    use crate::service::export_helpers::{
        ExportManifest, ExportManifestTrack, ExportPlaylistData, ExportTrackData,
    };
    use crate::service::usb::cache::PlaylistTrackKey;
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
            library_identity: None,
            analysis_as_is: false,
        }
    }

    fn write_test_analysis_bundle(dir: &Path, stem: &str) -> String {
        let dat = dir.join(format!("{stem}.DAT"));
        let ext = dir.join(format!("{stem}.EXT"));
        let twoex = dir.join(format!("{stem}.2EX"));
        let empty = crate::anlz::build_anlz_file_header();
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
        let empty = crate::anlz::build_anlz_file_header();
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
            let bundle = crate::anlz::AnlzBundlePaths {
                dat_path: _data.path().join("failure.DAT"),
                ext_path: _data.path().join("failure.EXT"),
                twoex_path: _data.path().join("failure.2EX"),
            };
            crate::service::analysis::write_waveform_bundle_for_audio(&source, &bundle).unwrap();
            conn.execute("UPDATE tracks SET bpm=128, duration_ms=1000, waveform_peaks_path=?1 WHERE id='failure-track'", params![bundle.dat_path.to_string_lossy()]).unwrap();
            crate::service::usb::identity::write_usb_engine_library(
                usb.path(),
                true,
                crate::models::EngineFirmware::Auto,
            )
            .unwrap();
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
                .export_to_usb_with_progress(request(), |_, _, _| {})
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
            service
                .export_to_usb_with_progress(request(), |_, _, _| {})
                .expect("retry export");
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
            .export_to_usb_with_progress(
                ExportToUsbRequest {
                    usb_root: None,
                    playlist_id: "p1".to_string(),
                    options: None,
                    sort: None,
                },
                |_, _, _| {},
            )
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

        let resolved =
            BackendService::resolve_manifest_identity(&conn, "track-a", None, false, 999, 888)
                .expect("resolve identity");
        assert_eq!(resolved, (None, None, None));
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
                crate::anlz::build_anlz_file_header(),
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

    /// The stick's tracks as `(title, path, size, analysis, artwork)`.
    fn stick_facts(rows: &[(&str, &str, u32, &str, &str)]) -> UsbTrackFacts {
        let mut parsed = ParsedPdb::default();
        parsed.artists.insert(1, "Artist".to_string());
        for (index, (title, path, size, analysis, artwork)) in rows.iter().enumerate() {
            let id = index as u32 + 1;
            if !artwork.is_empty() {
                parsed.artworks.insert(id, artwork.to_string());
            }
            parsed.tracks.push(crate::pdb::reader::PdbTrackRow {
                id,
                artist_id: 1,
                artwork_id: if artwork.is_empty() { 0 } else { id },
                title: title.to_string(),
                track_file_path: path.to_string(),
                file_size_bytes: Some(*size),
                anlz_path: analysis.to_string(),
                ..Default::default()
            });
        }
        UsbTrackFacts::read(Some(&parsed), None)
    }

    /// A track in no file: the page's estimate runs on recorded data alone.
    fn sized_track(title: &str, size: i64) -> ExportTrackData {
        ExportTrackData {
            id: title.to_string(),
            title: title.to_string(),
            file_path: format!("/music/Artist - Album - {title}.mp3"),
            file_size_bytes: Some(size),
            ..make_track()
        }
    }

    fn page_writes(
        facts: &UsbTrackFacts,
        tracks: &[ExportTrackData],
        analysis: bool,
        artwork: bool,
    ) -> PageWrites {
        let options = ExportToUsbOptions {
            include_analysis: analysis,
            include_artwork: artwork,
            ..Default::default()
        };
        super::page_track_writes(Path::new("/stick"), tracks, facts, &options)
    }

    #[test]
    fn page_estimate_uses_recorded_sizes_and_skips_tracks_on_the_stick() {
        let facts = stick_facts(&[("On Drive", "/Contents/on.mp3", 3_000, "/a.DAT", "")]);
        let mut unknown = sized_track("Unknown", 1);
        unknown.file_size_bytes = None;
        let on_drive = sized_track("On Drive", 3_000);

        let page = page_writes(&facts, &[on_drive.clone(), unknown], true, true);
        assert_eq!((page.tracks, page.database_growth), (0, 0));
        assert_eq!(page.writes, []);

        let page = page_writes(&facts, &[on_drive, sized_track("New", 4_000)], false, false);
        assert_eq!(page.tracks, 1);
        assert_eq!(page.writes, [SpaceWrite::new_files(4_000, 1)]);
        assert!(page.database_growth > 0);
    }

    #[test]
    fn page_estimate_matches_by_track_data_not_file_name() {
        let facts = stick_facts(&[
            // Exported earlier under a `-1` name the plain target doesn't predict.
            ("Live Vol. 1", "/Contents/Live Vol-1.mp3", 5_000, "", ""),
            ("Live Vol-1", "/Contents/Live Vol-2.mp3", 6_000, "", ""),
            ("Changed", "/Contents/Changed.mp3", 6_500, "", ""),
        ]);
        let tracks = [
            sized_track("Live Vol. 1", 5_000),
            sized_track("Live Vol-1", 6_000),
            // Its source file changed since it was exported.
            sized_track("Changed", 7_000),
        ];
        let page = page_writes(&facts, &tracks, false, false);
        assert_eq!(page.tracks, 1, "only the changed track is copied");
        assert_eq!(page.writes, [SpaceWrite::new_files(7_000, 1)]);
    }

    #[test]
    fn page_estimate_falls_back_to_the_target_path_without_a_fingerprint() {
        // A blank title gives no fingerprint.
        let untitled = sized_track("  ", 2_000);
        let target = crate::service::export_helpers::exported_media_target_path(
            Path::new("/stick/Contents"),
            Path::new(&untitled.file_path),
            &untitled.artist,
            untitled.album.as_deref(),
            &untitled.title,
            "mp3",
        );
        let target = target.to_string_lossy().replace("/stick/", "/");
        let tracks = [untitled];
        let page = page_writes(
            &stick_facts(&[("  ", &target, 2_000, "", "")]),
            &tracks,
            false,
            false,
        );
        assert_eq!(page.tracks, 0);
        let page = page_writes(
            &stick_facts(&[("  ", &target, 1_999, "", "")]),
            &tracks,
            false,
            false,
        );
        assert_eq!(page.tracks, 1, "another size is another file");
    }

    #[test]
    fn page_estimate_counts_analysis_and_artwork_only_when_enabled_and_missing() {
        let mut track = sized_track("Song", 1_000);
        track.artwork_path = Some("/art/song.jpg".to_string());
        let tracks = [track];
        let none = UsbTrackFacts::default();
        let audio = SpaceWrite::new_files(1_000, 1);
        let analysis = SpaceWrite::new_files(
            crate::anlz::estimated_anlz_bundle_bytes(120_000, Some(128.0)),
            3,
        );
        let artwork = crate::service::export_helpers::estimated_artwork_bytes()
            .map(|bytes| SpaceWrite::new_files(bytes, 1));

        assert_eq!(page_writes(&none, &tracks, false, false).writes, [audio]);
        assert_eq!(
            page_writes(&none, &tracks, true, true).writes,
            [audio, analysis, artwork[0], artwork[1]]
        );
        // On the stick without them: only they are written.
        let bare = stick_facts(&[("Song", "/Contents/s.mp3", 1_000, "", "")]);
        let page = page_writes(&bare, &tracks, true, true);
        assert_eq!(page.tracks, 0);
        assert_eq!(page.writes, [analysis, artwork[0], artwork[1]]);
        let whole = stick_facts(&[("Song", "/Contents/s.mp3", 1_000, "/a.DAT", "/a1.jpg")]);
        assert_eq!(page_writes(&whole, &tracks, true, true).writes, []);
    }

    #[test]
    fn page_estimate_counts_a_repeated_track_once_and_its_transcode_apart() {
        let track = sized_track("Same", 1_000);
        let mut transcode = track.clone();
        transcode.transcode_format = Some("mp3");
        transcode.file_size_bytes = Some(400);
        let page = page_writes(
            &UsbTrackFacts::default(),
            &[track.clone(), track, transcode],
            false,
            false,
        );
        assert_eq!(page.tracks, 2);
        assert_eq!(
            page.writes,
            [
                SpaceWrite::new_files(1_000, 1),
                SpaceWrite::new_files(400, 1)
            ]
        );
    }

    #[test]
    fn a_write_takes_whole_clusters_less_the_file_it_replaces() {
        let cluster = 32 * 1024;
        assert_eq!(SpaceWrite::new_files(1, 1).space(cluster), cluster);
        assert_eq!(SpaceWrite::new_files(cluster, 1).space(cluster), cluster);
        assert_eq!(
            SpaceWrite::new_files(cluster + 1, 3).space(cluster),
            4 * cluster,
            "a bundle's files each end in a cluster of their own"
        );
        let over = |bytes, replaces| SpaceWrite {
            bytes,
            files: 1,
            replaces,
        };
        assert_eq!(over(cluster * 3, cluster).space(cluster), 2 * cluster);
        assert_eq!(over(cluster, cluster * 3).space(cluster), 0);
        assert_eq!(over(10, 0).space(0), 10, "an unknown cluster size");
    }

    #[test]
    fn export_space_shortfall_adds_freed_bytes_and_headroom() {
        let space = ExportSpace {
            bytes_to_copy: 100,
            database_bytes: 50,
            freed: 20,
        };
        let enough = 130 + EXPORT_FREE_SPACE_HEADROOM_BYTES;
        assert_eq!(space.shortfall(Some(enough)), None);
        assert_eq!(
            space.shortfall(Some(enough - 1)),
            Some((enough + 20, enough + 19))
        );
        assert_eq!(
            space.shortfall(None),
            None,
            "unknown free space never refuses"
        );
    }

    /// A stick, and an app whose playlists hold analyzed tracks with artwork
    /// (`T0`, `T1`, …; each its own file).
    struct SpaceFixture {
        _staging: crate::service::usb::staging::CacheRootOverrideGuard,
        _dirs: [tempfile::TempDir; 3],
        service: BackendService,
        usb: PathBuf,
    }

    impl Drop for SpaceFixture {
        fn drop(&mut self) {
            FREE_BYTES_FOR_TEST.set(None);
        }
    }

    impl SpaceFixture {
        fn new(tracks: usize) -> Self {
            let cache = tempdir().unwrap();
            let staging = crate::service::usb::staging::set_cache_root_for_test(Some(
                cache.path().to_path_buf(),
            ));
            let (data, service) = test_service();
            let usb = tempdir().unwrap();
            crate::service::initialize_usb(usb.path()).unwrap();
            let audio = std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/audio/noart/track_no_art.mp3"),
            )
            .unwrap();
            let source = data.path().join("source.mp3");
            std::fs::write(&source, &audio).unwrap();
            let bundle = crate::anlz::AnlzBundlePaths {
                dat_path: data.path().join("bundle.DAT"),
                ext_path: data.path().join("bundle.EXT"),
                twoex_path: data.path().join("bundle.2EX"),
            };
            crate::service::analysis::write_waveform_bundle_for_audio(&source, &bundle).unwrap();
            let art = data.path().join("art.png");
            image::RgbImage::from_fn(300, 300, |x, y| image::Rgb([x as u8, y as u8, 90]))
                .save(&art)
                .unwrap();
            let mut conn = service.db.connect().unwrap();
            let tx = conn.transaction().unwrap();
            for index in 0..tracks {
                let file = data
                    .path()
                    .join(format!("Some Artist {index} - T{index}.mp3"));
                let mut bytes = audio.clone();
                bytes.resize(audio.len() + index, 0);
                std::fs::write(&file, &bytes).unwrap();
                tx.execute(
                    "INSERT INTO tracks (id, title, artist, album, file_path, format_ext, file_size_bytes, bpm,
                         duration_ms, waveform_peaks_path, artwork_path, created_at, updated_at)
                     VALUES (?1, ?1, ?2, ?3, ?4, 'mp3', ?5, 128, 12000, ?6, ?7, datetime('now'), datetime('now'))",
                    rusqlite::params![
                        format!("T{index}"),
                        format!("Some Artist {index}"),
                        format!("Some Longer Album Name {index}"),
                        file.to_string_lossy(),
                        bytes.len() as i64,
                        bundle.dat_path.to_string_lossy(),
                        art.to_string_lossy(),
                    ],
                )
                .unwrap();
            }
            tx.commit().unwrap();
            drop(conn);
            let root = usb.path().to_path_buf();
            Self {
                _staging: staging,
                _dirs: [cache, data, usb],
                service,
                usb: root,
            }
        }

        fn playlist(&self, name: &str, tracks: impl IntoIterator<Item = usize>) -> String {
            let id = self
                .service
                .create_playlist(CreatePlaylistRequest {
                    name: name.into(),
                    folder_id: None,
                })
                .unwrap()
                .playlist_id;
            self.service
                .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                    playlist_id: id.clone(),
                    track_ids: tracks
                        .into_iter()
                        .map(|index| format!("T{index}"))
                        .collect(),
                })
                .unwrap();
            id
        }

        fn remove(&self, playlist: &str, track: usize) {
            self.service
                .db
                .connect()
                .unwrap()
                .execute(
                    "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND track_id = ?2",
                    rusqlite::params![playlist, format!("T{track}")],
                )
                .unwrap();
        }

        fn options(mirror: bool) -> ExportToUsbOptions {
            ExportToUsbOptions {
                include_artwork: true,
                include_analysis: true,
                prune_stale: mirror,
                ..Default::default()
            }
        }

        /// Exports `playlist`, returning the progress lines.
        fn export(&self, playlist: &str, mirror: bool) -> Result<Vec<String>, BackendError> {
            let mut messages = Vec::new();
            self.service.export_to_usb_with_progress(
                ExportToUsbRequest {
                    usb_root: Some(self.usb.to_string_lossy().into_owned()),
                    playlist_id: playlist.to_string(),
                    options: Some(Self::options(mirror)),
                    sort: None,
                },
                |_, _, message: &str| messages.push(message.to_string()),
            )?;
            Ok(messages)
        }

        /// The export of `playlists` planned, nothing written.
        fn plan(
            &self,
            playlists: &[&str],
            mirror: bool,
        ) -> (Vec<super::PlaylistRun>, Vec<super::PlannedTrackWrites>) {
            let ids = playlists
                .iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>();
            let mut runs = self
                .service
                .load_export_runs(&self.usb, &ids, None)
                .unwrap();
            let conn = self.service.db.connect().unwrap();
            let media_root = self.usb.join("Contents");
            let options = Self::options(mirror);
            let mut warnings = Vec::new();
            let planned = TrackPlanner::new(&conn, &self.usb, &media_root, &options, &mut warnings)
                .unwrap()
                .plan_runs(&mut runs, &mut warnings)
                .unwrap();
            (runs, planned)
        }

        fn copy_bytes(&self, playlists: &[&str]) -> u64 {
            let (runs, planned) = self.plan(playlists, false);
            super::estimate_export_space(&super::ExportSpaceRequest {
                usb_root: &self.usb,
                writes: &super::planned_space_writes(&self.usb, &planned, &runs),
                database_growth: 0,
                freed: 0,
            })
            .bytes_to_copy
        }

        fn database_sizes(&self) -> [u64; 2] {
            use crate::service::usb::staging::{DbKind, vendor_path};
            [DbKind::Pdb, DbKind::Edb].map(|kind| {
                std::fs::metadata(vendor_path(&self.usb, kind))
                    .unwrap()
                    .len()
            })
        }

        /// Every music, analysis and artwork file on the stick, USB-relative.
        fn files(&self) -> std::collections::BTreeSet<String> {
            walkdir::WalkDir::new(&self.usb)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_file())
                .filter_map(|entry| {
                    crate::service::export_helpers::usb_relative_path(&self.usb, entry.path())
                })
                .filter(|path| super::is_safe_export_owned_path(&self.usb, path))
                .collect()
        }
    }

    /// The database growth `runs` are predicted to have, and the part of it
    /// the in-memory PDB build gives.
    fn predicted_growth(fixture: &SpaceFixture, playlists: &[&str]) -> u64 {
        let (runs, _) = fixture.plan(playlists, false);
        let manifests = super::planned_manifests(&fixture.usb, &runs);
        super::planned_database_growth(&fixture.usb, &runs, &manifests, false).unwrap()
    }

    #[test]
    fn predicted_database_growth_bounds_a_real_export() {
        let fixture = SpaceFixture::new(100);
        let list = fixture.playlist("Many", 0..100);
        for (round, slack) in [(0, 3.0), (1, 0.0)] {
            let before = fixture.database_sizes();
            let predicted = predicted_growth(&fixture, &[&list]);
            let page = fixture
                .service
                .playlists_export_space(
                    crate::models::ExportSource::App,
                    std::slice::from_ref(&list),
                    &fixture.usb,
                    false,
                )
                .unwrap();
            assert_eq!(page.tracks_to_copy, if round == 0 { 100 } else { 0 });
            fixture.export(&list, false).unwrap();
            let after = fixture.database_sizes();
            let pdb = after[0] - before[0];
            let edb = after[1].saturating_sub(before[1]);
            eprintln!("round {round}: pdb {pdb} edb {edb} predicted {predicted}");
            assert!(predicted >= pdb + edb, "{predicted} < {pdb} + {edb}");
            if round == 0 {
                assert!(
                    predicted as f64 <= (pdb + edb) as f64 * slack,
                    "{predicted} is far over {pdb} + {edb}"
                );
                assert!(
                    super::PDB_NEW_TRACK_BYTES * 100 >= pdb,
                    "the page's bound covers the PDB's growth ({pdb})"
                );
            }
        }
    }

    #[test]
    fn page_and_check_agree_on_the_audio_and_the_stick_takes_no_more() {
        let fixture = SpaceFixture::new(3);
        // T1 is in both lists, and twice in one.
        let a = fixture.playlist("A", [0, 1, 1]);
        let b = fixture.playlist("B", [1, 2]);
        let ids = [a.clone(), b.clone()];
        let page = fixture
            .service
            .playlists_export_space(crate::models::ExportSource::App, &ids, &fixture.usb, false)
            .unwrap();
        assert_eq!(page.tracks_to_copy, 3);
        let checked = fixture.copy_bytes(&[&a, &b]);
        assert!(
            page.bytes_to_copy >= checked,
            "{} < {checked}",
            page.bytes_to_copy
        );
        let audio: u64 = fixture
            .plan(&[&a, &b], false)
            .1
            .iter()
            .flat_map(|item| &item.writes)
            .filter_map(|write| match write {
                super::StickWrite::Audio { source, .. } => {
                    Some(std::fs::metadata(source).unwrap().len())
                }
                _ => None,
            })
            .sum();
        fixture.export(&a, false).unwrap();
        fixture.export(&b, false).unwrap();
        let written: u64 = fixture
            .files()
            .iter()
            .map(|path| {
                std::fs::metadata(fixture.usb.join(&path[1..]))
                    .unwrap()
                    .len()
            })
            .sum();
        assert!(
            audio < written && written <= checked,
            "{audio} {written} {checked}"
        );
        // Every file is there: exporting again copies nothing.
        assert_eq!(fixture.copy_bytes(&[&a, &b]), 0);
    }

    #[test]
    fn an_export_that_does_not_fit_is_refused_before_anything_is_written() {
        let fixture = SpaceFixture::new(2);
        let list = fixture.playlist("Full", [0, 1]);
        let sizes = fixture.database_sizes();
        let needed = fixture.copy_bytes(&[&list])
            + predicted_growth(&fixture, &[&list]).div_ceil(4096) * 4096
            + sizes[0].max(sizes[1])
            + EXPORT_FREE_SPACE_HEADROOM_BYTES;
        FREE_BYTES_FOR_TEST.set(Some(needed - 1));
        let contents = fixture.usb.join("Contents");
        let had_contents = contents.exists();
        let before = fixture.files();
        let error = fixture.export(&list, false).expect_err("one byte short");
        assert!(
            matches!(
                &error,
                BackendError::ValidationWithDetails(..) | BackendError::Validation(_)
            ),
            "{error:?}"
        );
        assert_eq!(fixture.files(), before);
        assert_eq!(fixture.database_sizes(), sizes);
        assert_eq!(contents.exists(), had_contents);

        FREE_BYTES_FOR_TEST.set(Some(needed));
        fixture.export(&list, false).expect("it just fits");
    }

    #[test]
    fn mirror_prediction_is_what_the_mirror_deletes() {
        let fixture = SpaceFixture::new(5);
        let list = fixture.playlist("Mirror", [0, 1, 2, 3]);
        let other = fixture.playlist("Other", [1]);
        fixture.export(&list, false).unwrap();
        fixture.export(&other, false).unwrap();
        // T0 and T1 leave; Other still holds T1. T4 is new.
        fixture.remove(&list, 0);
        fixture.remove(&list, 1);
        fixture
            .service
            .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                playlist_id: list.clone(),
                track_ids: vec!["T4".into()],
            })
            .unwrap();

        let (runs, _) = fixture.plan(&[&list], true);
        let manifests = super::planned_manifests(&fixture.usb, &runs);
        let lists = [("Mirror".to_string(), None)];
        let predict = |referenced: &std::collections::HashSet<String>| {
            super::mirror_removed_files(&fixture.usb, &lists, referenced)
                .unwrap()
                .into_iter()
                .filter(|path| fixture.usb.join(path.trim_start_matches('/')).is_file())
                .map(|path| format!("/{}", path.trim_start_matches('/')))
                .collect::<std::collections::BTreeSet<_>>()
        };
        let predicted = predict(&super::manifest_file_keys(&fixture.usb, &manifests));
        // What the page predicts without a plan is the same.
        let facts = fixture.service.usb_track_facts(&fixture.usb).unwrap();
        let kept =
            crate::service::export_purge::KeptTracks::of(&fixture.usb, &runs[0].playlist.tracks)
                .files(&fixture.usb, &facts);
        assert_eq!(predict(&kept), predicted);

        let before = fixture.files();
        let messages = fixture.export(&list, true).unwrap();
        let after = fixture.files();
        let deleted = before.difference(&after).cloned().collect();
        assert_eq!(predicted, deleted);
        assert_eq!(
            predicted.len(),
            6,
            "audio, 3 analysis, 2 artwork: {predicted:?}"
        );
        // The databases (and the delete) come before the copy.
        let position = |text: &str| {
            messages
                .iter()
                .position(|message| message.contains(text))
                .unwrap_or_else(|| panic!("{text}: {messages:?}"))
        };
        assert!(position("inalizing") < position("Copying"), "{messages:?}");
    }

    #[test]
    fn a_mirror_export_fits_in_the_space_it_frees() {
        let fixture = SpaceFixture::new(2);
        let list = fixture.playlist("Swap", [0]);
        fixture.export(&list, false).unwrap();
        fixture.remove(&list, 0);
        fixture
            .service
            .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                playlist_id: list.clone(),
                track_ids: vec!["T1".into()],
            })
            .unwrap();
        let sizes = fixture.database_sizes();
        let without_freed = fixture.copy_bytes(&[&list])
            + sizes[0].max(sizes[1])
            + EXPORT_FREE_SPACE_HEADROOM_BYTES;
        FREE_BYTES_FOR_TEST.set(Some(without_freed - 1));
        fixture
            .export(&list, false)
            .expect_err("additive frees nothing");
        fixture
            .export(&list, true)
            .expect("the mirror frees T0's files first");
    }

    /// Exports `Swap` holding T0, swaps T0 for T1 and T2, and stops the next
    /// export as it copies T2. The stick's databases are still the old ones;
    /// the export after that finishes the job.
    fn stopped_copy_leaves_the_databases_and_the_next_export_finishes(purge: bool) {
        let fixture = SpaceFixture::new(3);
        let list = fixture.playlist("Swap", [0]);
        fixture.export(&list, false).unwrap();
        fixture.remove(&list, 0);
        fixture
            .service
            .add_tracks_to_playlist(crate::models::AddTracksToPlaylistRequest {
                playlist_id: list.clone(),
                track_ids: vec!["T1".into(), "T2".into()],
            })
            .unwrap();
        let source: String = fixture
            .service
            .db
            .connect()
            .unwrap()
            .query_row("SELECT file_path FROM tracks WHERE id = 'T2'", [], |row| {
                row.get(0)
            })
            .unwrap();
        let pdb = crate::service::usb::vendor_compat::vendor_pdb_path(&fixture.usb);
        let edb = crate::service::usb::vendor_compat::vendor_edb_path(&fixture.usb);
        let databases = || (std::fs::read(&pdb).unwrap(), std::fs::read(&edb).unwrap());
        let before = databases();
        let media = || {
            walkdir::WalkDir::new(fixture.usb.join("Contents"))
                .into_iter()
                .map(Result::unwrap)
                .filter(|entry| entry.file_type().is_file())
                .count()
        };
        let export = |on_progress: &mut dyn FnMut(&str)| {
            fixture.service.export_playlists_to_usb_with_progress(
                crate::models::ExportPlaylistsToUsbRequest {
                    source: Default::default(),
                    usb_root: Some(fixture.usb.to_string_lossy().into_owned()),
                    playlist_ids: vec![list.clone()],
                    force_playlist_order: false,
                    force_track_order: false,
                    purge,
                    options: Some(SpaceFixture::options(!purge)),
                },
                |_, _, message: &str| on_progress(message),
            )
        };

        // T2's file goes away once the copy has started.
        let mut copying = false;
        let hidden = format!("{source}.gone");
        export(&mut |message| {
            if message.contains("Copying") && !copying {
                copying = true;
                assert_eq!(media(), 0, "T0's file made room first");
                std::fs::rename(&source, &hidden).unwrap();
            }
        })
        .expect_err("the copy stops");
        assert!(copying);
        assert_eq!(media(), 1, "T1 was copied");
        assert!(databases() == before, "the databases were not written");

        std::fs::rename(&hidden, &source).unwrap();
        export(&mut |_| {}).expect("the next export finishes");
        assert_eq!(media(), 2);
        let parsed = crate::pdb::reader::parse_pdb(&pdb).unwrap();
        let mut titles = Vec::new();
        for track in &parsed.tracks {
            titles.push(track.title.clone());
            for path in [&track.track_file_path, &track.anlz_path] {
                let file = fixture.usb.join(path.trim_start_matches('/'));
                assert!(file.is_file(), "{path}");
            }
        }
        titles.sort();
        assert_eq!(titles, ["T1", "T2"]);
        assert!(databases().1 != before.1, "the eDB is written too");
    }

    #[test]
    fn a_mirror_export_stopped_in_its_copy_is_finished_by_the_next() {
        stopped_copy_leaves_the_databases_and_the_next_export_finishes(false);
    }

    #[test]
    fn a_purge_export_stopped_in_its_copy_is_finished_by_the_next() {
        stopped_copy_leaves_the_databases_and_the_next_export_finishes(true);
    }

    #[test]
    fn purge_freed_bytes_leave_out_files_kept_tracks_share() {
        let usb = tempdir().unwrap();
        let cluster = crate::service::usb::root::cluster_size(usb.path()).max(1);
        let put = |path: &str, clusters: u64| {
            let file = usb.path().join(path.trim_start_matches('/'));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::File::create(file)
                .unwrap()
                .set_len(clusters * cluster)
                .unwrap();
        };
        put("/Contents/keep.mp3", 100);
        put("/Contents/drop.mp3", 10);
        for extension in ["DAT", "EXT", "2EX"] {
            put(
                &format!("/PIONEER/USBANLZ/P001/00000001/ANLZ0000.{extension}"),
                1,
            );
        }
        put("/PIONEER/Artwork/00001/a1.jpg", 50);
        let dat = "/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT";
        let art = "/PIONEER/Artwork/00001/a1.jpg";
        let facts = stick_facts(&[
            ("Keep", "/Contents/keep.mp3", 1_000, "", art),
            ("Drop", "/Contents/drop.mp3", 2_000, dat, art),
        ]);
        let (_data, service) = test_service();
        let sources = crate::service::export_purge::SourceFoldersOnStick::read(
            &service.db.connect().unwrap(),
            usb.path(),
        )
        .unwrap();
        let purged = |tracks: &[ExportTrackData]| {
            crate::service::export_purge::tracks_purged(usb.path(), &facts, tracks, &sources)
        };
        assert_eq!(purged(&[sized_track("Keep", 1_000)]), (1, 13 * cluster));
        assert_eq!(purged(&[]), (2, 163 * cluster), "shared artwork goes once");
    }

    #[test]
    fn apply_export_plan_sets_the_make_size_from_the_estimate() {
        let mut track = make_track();
        track.file_size_bytes = Some(100);
        track.duration_ms = Some(60_000);
        let mut tracks = [track];
        super::apply_export_plan(
            &mut tracks,
            &[ExportFile::Make(crate::audio::TranscodeFormat::Mp3)],
        );
        assert_eq!(
            tracks[0].file_size_bytes,
            Some(60 * 40_000),
            "60 s of MP3 320 kbps"
        );
    }

    // --- export_to_usb validation paths ---

    #[test]
    fn export_to_usb_rejects_empty_playlist_id() {
        let (_dir, service) = test_service();
        let err = service
            .export_to_usb_with_progress(
                ExportToUsbRequest {
                    usb_root: None,
                    playlist_id: "   ".to_string(),
                    options: None,
                    sort: None,
                },
                |_, _, _| {},
            )
            .unwrap_err();
        assert!(matches!(err, BackendError::Internal(_)));
    }

    #[test]
    fn export_to_usb_rejects_usb_root_that_is_a_file_not_a_directory() {
        let (_dir, service) = test_service();
        let file = tempfile::NamedTempFile::new().expect("tempfile");
        let err = service
            .export_to_usb_with_progress(
                ExportToUsbRequest {
                    usb_root: Some(file.path().to_string_lossy().to_string()),
                    playlist_id: "pl1".to_string(),
                    options: None,
                    sort: None,
                },
                |_, _, _| {},
            )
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
            .export_to_usb_with_progress(
                ExportToUsbRequest {
                    usb_root: Some(usb_dir.path().to_string_lossy().to_string()),
                    playlist_id: playlist.playlist_id,
                    options: None,
                    sort: None,
                },
                |_, _, _| {},
            )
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
            .export_to_usb_with_progress(
                ExportToUsbRequest {
                    usb_root: Some(usb_dir.path().to_string_lossy().to_string()),
                    playlist_id: playlist.playlist_id,
                    options: None,
                    sort: None,
                },
                |_, _, _| {},
            )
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

        let result = service.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb_dir.path().to_string_lossy().to_string()),
                playlist_id: "any".to_string(),
                options: None,
                sort: None,
            },
            |_, _, _| {},
        );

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
    fn mirror_export_removed_count_matches_entries_not_in_app_playlist() {
        let key =
            |n: u32| PlaylistTrackKey::Fingerprint((n, format!("title {n}"), "artist".to_string()));
        assert_eq!(
            usb_tracks_removed_on_mirror_export(&[key(1), key(2)], &[key(1), key(2)]),
            0
        );
        assert_eq!(
            usb_tracks_removed_on_mirror_export(&[key(2)], &[key(1), key(2)]),
            1
        );
        assert_eq!(
            usb_tracks_removed_on_mirror_export(&[], &[key(1), key(2)]),
            2
        );
        // Duplicates count per entry.
        assert_eq!(
            usb_tracks_removed_on_mirror_export(&[key(1)], &[key(1), key(1)]),
            1
        );
        assert_eq!(
            usb_tracks_removed_on_mirror_export(&[key(1), key(1)], &[key(1)]),
            0
        );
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
        let edb_path = |folders: &[&str], name: &str| crate::usb_playlist_path::PlaylistPath {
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
            can_update_from_file: false,
            update_confirm_text: String::new(),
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

#[cfg(test)]
mod artwork_reuse_tests {
    use crate::models::{
        AddTracksToPlaylistRequest, CreatePlaylistRequest, ExportToUsbOptions, ExportToUsbRequest,
    };
    use crate::service::BackendService;
    use crate::service::export_helpers::canonical_artwork_target_paths;
    use tempfile::tempdir;

    /// An exported playlist whose artwork already sits on the stick is not
    /// re-encoded: the second export writes no artwork bytes.
    #[test]
    fn second_export_reuses_artwork_already_on_the_stick() {
        let cache = tempdir().expect("cache dir");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));
        let data = tempdir().expect("data dir");
        let service = BackendService::new(data.path()).expect("service");
        let usb = tempdir().expect("usb dir");
        crate::service::initialize_usb(usb.path()).unwrap();
        let audio = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/noart/track_no_art.mp3"),
        )
        .unwrap();
        let source = data.path().join("source.mp3");
        std::fs::write(&source, &audio).unwrap();
        let bundle = crate::anlz::AnlzBundlePaths {
            dat_path: data.path().join("bundle.DAT"),
            ext_path: data.path().join("bundle.EXT"),
            twoex_path: data.path().join("bundle.2EX"),
        };
        crate::service::analysis::write_waveform_bundle_for_audio(&source, &bundle).unwrap();
        let art = data.path().join("art.png");
        image::RgbImage::from_fn(300, 300, |x, y| image::Rgb([x as u8, y as u8, 90]))
            .save(&art)
            .unwrap();
        let file = data.path().join("Artist - T0.mp3");
        std::fs::write(&file, &audio).unwrap();
        {
            let conn = service.db.connect().unwrap();
            conn.execute(
                "INSERT INTO tracks (id, title, artist, album, file_path, format_ext, file_size_bytes, bpm,
                     duration_ms, waveform_peaks_path, artwork_path, created_at, updated_at)
                 VALUES ('T0', 'T0', 'Artist', 'Album', ?1, 'mp3', ?2, 128, 12000, ?3, ?4, datetime('now'), datetime('now'))",
                rusqlite::params![
                    file.to_string_lossy(),
                    audio.len() as i64,
                    bundle.dat_path.to_string_lossy(),
                    art.to_string_lossy(),
                ],
            )
            .unwrap();
        }
        let id = service
            .create_playlist(CreatePlaylistRequest {
                name: "Art".into(),
                folder_id: None,
            })
            .unwrap()
            .playlist_id;
        service
            .add_tracks_to_playlist(AddTracksToPlaylistRequest {
                playlist_id: id.clone(),
                track_ids: vec!["T0".into()],
            })
            .unwrap();
        let export = || {
            service
                .export_to_usb_with_progress(
                    ExportToUsbRequest {
                        usb_root: Some(usb.path().to_string_lossy().into_owned()),
                        playlist_id: id.clone(),
                        options: Some(ExportToUsbOptions {
                            include_artwork: true,
                            include_analysis: true,
                            prune_stale: false,
                            ..Default::default()
                        }),
                        sort: None,
                    },
                    |_, _, _| {},
                )
                .unwrap()
        };
        export();
        let (small, medium) = canonical_artwork_target_paths(usb.path(), "T0");
        assert!(small.is_file(), "first export writes the artwork");
        assert!(medium.is_file());
        let small_bytes = std::fs::read(&small).unwrap();

        // Remove the source image: a second export can only keep the artwork
        // if it plans no write for it.
        std::fs::remove_file(&art).unwrap();
        let result = export();
        assert!(
            result
                .warnings
                .iter()
                .all(|w| !w.message.contains("artwork")),
            "no artwork warning when the stick's copy is reused: {:?}",
            result.warnings
        );
        assert_eq!(std::fs::read(&small).unwrap(), small_bytes);
    }
}
