//! File path utilities: sanitization, artwork/analysis export, pruning, manifest paths.

use super::super::SETTING_EXPORT_OWNED_FILES_PREFIX;
use super::super::usb::vendor_compat::{
    USB_ANALYSIS_PREFIX, USB_ARTWORK_DIR, USB_ARTWORK_PREFIX, USB_CONTENTS_PREFIX,
    USB_VENDOR_ROOT_DIR,
};
use super::deferred_close::FileCloser;
use super::{ExportManifest, ExportTrackData};
use crate::edb::table_exists;
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging::{self, Level};
use crate::metadata::{MAX_GRAPHEME_CLUSTER_CHARS, cap_grapheme_clusters, cap_script_diversity};
use crate::models::WarningEntry;
use crate::pdb_reader::parse_pdb;
use crate::service::usb::root::resolve_usb_side_path;
use crate::service::usb::staging::{UsbDatabases, UsbDatabasesExt};
use crate::service::usb::text::{canonicalize_playlist_name, sanitize_text};
use crate::utils::counted;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

pub fn sanitize_filename_component(value: &str) -> String {
    let normalized = sanitize_text(value)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let collapsed = normalized
        .split('_')
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("_");
    if collapsed.is_empty() {
        "untitled".to_string()
    } else {
        collapsed
    }
}

pub fn sanitize_contents_component(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "Unknown".to_string();
    }
    let replaced = trimmed
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect::<String>();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    // Bound stacked combining marks ("zalgo" text) and how many unrelated
    // scripts a single name can mix, so on-disk file/folder names — and the
    // ANLZ PPTH chunk built from them — stay within what CDJ text rendering
    // can handle without hanging.
    let depth_capped = cap_grapheme_clusters(&collapsed, MAX_GRAPHEME_CLUSTER_CHARS);
    let capped = cap_script_diversity(&depth_capped).into_owned();
    if capped.is_empty() {
        "Unknown".to_string()
    } else {
        capped
    }
}

/// `sanitize_contents_component` for a file name, with the extension kept out
/// of it: the script-diversity cap keeps the first scripts it meets, so a stem
/// mixing several non-Latin scripts would otherwise use up the budget and the
/// cap would drop the extension's Latin letters ("….mp3" -> "….3").
pub fn sanitize_contents_file_name(value: &str) -> String {
    let trimmed = value.trim();
    match trimmed.rsplit_once('.') {
        Some((stem, ext))
            if !stem.trim().is_empty()
                && !ext.is_empty()
                && ext.len() <= 5
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            format!("{}.{ext}", sanitize_contents_component(stem))
        }
        _ => sanitize_contents_component(trimmed),
    }
}

const CONTENT_COMPONENT_MAX_LEN: usize = 48;
pub const CONTENT_FILENAME_MAX_LEN: usize = 48;

pub fn truncate_component(value: &str, max_len: usize) -> String {
    let mut out = value.chars().take(max_len).collect::<String>();
    while out.ends_with(' ') || out.ends_with('.') {
        out.pop();
    }
    if out.is_empty() {
        "Unknown".to_string()
    } else {
        out
    }
}

/// Truncates a media file name to `max_len` chars, keeping its extension.
/// When `ordinal` is `Some(n)` (n >= 1) it reserves room for a `-{n}`
/// disambiguator and appends it before the extension, truncating the stem one
/// or more characters shorter to make room. Used when the plain-truncated name
/// collides with a *different* track's already-claimed target within the same
/// export run — matches the disambiguation convention observed in real
/// rekordbox exports for the same collision shape (`Some Long Name.wav`, then
/// `Some Long Nam-1.wav`, `Some Long Na-2.wav`, ...). `ordinal` is `None` for
/// the plain (first, non-colliding) case.
pub fn limit_contents_file_name_with_suffix(
    file_name: &str,
    max_len: usize,
    ordinal: Option<u32>,
) -> String {
    let Some(n) = ordinal else {
        return limit_contents_file_name_plain(file_name, max_len);
    };
    let suffix = format!("-{n}");
    let reduced_max = max_len.saturating_sub(suffix.chars().count()).max(1);
    let base = limit_contents_file_name_plain(file_name, reduced_max);
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (base.as_str(), None),
    };
    match ext {
        Some(e) => format!("{stem}{suffix}.{e}"),
        None => format!("{stem}{suffix}"),
    }
}

fn limit_contents_file_name_plain(file_name: &str, max_len: usize) -> String {
    if file_name.chars().count() <= max_len {
        return file_name.to_string();
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (file_name, None),
    };

    let ext_part = ext.map(|e| format!(".{e}")).unwrap_or_default();
    let ext_len = ext_part.chars().count();
    let reserve_ext = ext_len > 0 && ext_len + 1 < max_len;
    let reserved = if reserve_ext { ext_len } else { 0 };
    let keep = max_len.saturating_sub(reserved);
    let mut trimmed_stem = stem.chars().take(keep).collect::<String>();
    // A trailing space on the stem is not a trailing space on the final
    // filename once the extension is appended (e.g. "Title -" + ".mp3" =
    // "Title -.mp3", which is valid but silently drops a meaningful
    // character if the real file name is "Title - .mp3"). Only a trailing
    // dot is unsafe to leave in place, since it would visually run into the
    // extension's own dot.
    while trimmed_stem.ends_with('.') {
        trimmed_stem.pop();
    }
    if trimmed_stem.is_empty() {
        return file_name.chars().take(max_len).collect::<String>();
    }
    if reserve_ext {
        format!("{trimmed_stem}{ext_part}")
    } else {
        trimmed_stem
    }
}

/// Copies `source` to `target` unless a file of the same size is already
/// there, passing each copied chunk's size to `on_bytes` (the export's copy
/// speed).
pub fn copy_if_different(
    source: &Path,
    target: &Path,
    closer: &FileCloser,
    on_bytes: &mut dyn FnMut(u64),
) -> BackendResult<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let should_copy = match (std::fs::metadata(source), std::fs::metadata(target)) {
        (Ok(src), Ok(dst)) => src.len() != dst.len(),
        (Ok(_), Err(_)) => true,
        (Err(err), _) => return Err(BackendError::Io(err)),
    };
    if should_copy {
        let mut src = std::fs::File::open(source)?;
        let mut dst = std::fs::File::create(target)?;
        crate::progress::copy_counting(&mut src, &mut dst, on_bytes)?;
        closer.close(dst);
    }
    Ok(())
}

/// Copies a WAV file to `target`, normalizing a WAVE_FORMAT_EXTENSIBLE header
/// to standard PCM/IEEE-float first if needed - some Pioneer CDJs reject
/// WAVE_FORMAT_EXTENSIBLE WAVs outright. The rewrite only touches the `fmt `
/// chunk (see `wav_format::rewrite_extensible_to_pcm`), so sample data is
/// never re-encoded. Falls back to a plain `copy_if_different` for anything
/// that isn't a safely-convertible extensible WAV (unreadable header, or an
/// extensible subformat other than PCM/float, which stays a hard warning).
/// `on_bytes` as in `copy_if_different`.
pub fn copy_wav_normalized_if_needed(
    source: &Path,
    target: &Path,
    closer: &FileCloser,
    on_bytes: &mut dyn FnMut(u64),
) -> BackendResult<()> {
    let info = match crate::wav_format::parse_wav_fmt(source)? {
        Some(info) => info,
        None => return copy_if_different(source, target, closer, on_bytes),
    };
    if !crate::wav_format::classify(&info)
        .is_some_and(crate::wav_format::WavFormatIssue::is_export_autofixable)
    {
        return copy_if_different(source, target, closer, on_bytes);
    }

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // The rewrite shrinks the fmt chunk to a standard 16-byte body; use that
    // to compute the expected output size and skip re-writing an up-to-date
    // target, mirroring copy_if_different's skip-if-same-size check.
    let old_fmt_chunk_len = 8 + u64::from(info.fmt_chunk_size) + u64::from(info.fmt_chunk_size % 2);
    let new_fmt_chunk_len = 8 + 16u64;
    let delta = old_fmt_chunk_len.saturating_sub(new_fmt_chunk_len);
    let expected_len = std::fs::metadata(source)?.len().saturating_sub(delta);
    let should_write = match std::fs::metadata(target) {
        Ok(dst) => dst.len() != expected_len,
        Err(_) => true,
    };
    if should_write {
        closer.close(crate::wav_format::rewrite_extensible_to_pcm(
            source, target,
        )?);
        on_bytes(expected_len);
    }
    Ok(())
}

pub fn stable_u32_hash(input: &str) -> u32 {
    let mut hash: u32 = 0x811C9DC5;
    for byte in input.as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Player artwork sizes: 80x80 thumbnail + 240x240 medium, both square JPEG.
const PLAYER_ART_SMALL: u32 = 80;
const PLAYER_ART_MEDIUM: u32 = 240;

/// Returns (small_path, medium_path) for player artwork.
/// Small = `a{id}.jpg` (80x80), medium = `a{id}_m.jpg` (240x240).
pub fn canonical_artwork_target_paths(usb_root: &Path, track_id: &str) -> (PathBuf, PathBuf) {
    let numeric = track_id.trim().parse::<u32>().ok();
    let art_num = if let Some(n) = numeric {
        n
    } else {
        let hash = stable_u32_hash(track_id);
        hash % 100000
    };
    let bucket = "00001".to_string();
    let art_id = format!("b{art_num}");
    let dir = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_ARTWORK_DIR)
        .join(bucket);
    (
        dir.join(format!("{art_id}.jpg")),
        dir.join(format!("{art_id}_m.jpg")),
    )
}

/// Legacy single-path wrapper (used by tests and manifest path references).
#[cfg(test)]
pub fn canonical_artwork_target_path(
    usb_root: &Path,
    track_id: &str,
    _source_path: &str,
) -> PathBuf {
    canonical_artwork_target_paths(usb_root, track_id).0
}

/// Resize source artwork to player-compatible square JPEGs (80x80 and 240x240).
/// Center-crops to 1:1 aspect ratio before resizing.
/// Returns the small path on success.
pub fn export_artwork_for_player(
    source_path: &str,
    usb_root: &Path,
    track_id: &str,
    warnings: &mut Vec<WarningEntry>,
    closer: &FileCloser,
) -> BackendResult<Option<String>> {
    let source = PathBuf::from(source_path);
    if !source.is_file() {
        warnings.push(logging::log_text(
            Level::Warn,
            "export",
            "export.artwork-missing",
            &tr::export_warning_artwork_source_missing(source.display()),
        ));
        return Ok(None);
    }

    let img = match image::open(&source) {
        Ok(img) => img,
        Err(err) => {
            warnings.push(logging::log_text(
                Level::Error,
                "export",
                "export.artwork-decode-failed",
                &tr::export_warning_artwork_unreadable(source.display(), err),
            ));
            return Ok(None);
        }
    };

    let (paths_small, paths_medium) = canonical_artwork_target_paths(usb_root, track_id);
    if let Some(parent) = paths_small.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // Center-crop to square
    let (w, h) = (img.width(), img.height());
    let side = w.min(h);
    let x_offset = (w - side) / 2;
    let y_offset = (h - side) / 2;
    let cropped = img.crop_imm(x_offset, y_offset, side, side);

    // Resize to both player sizes and save as JPEG
    for (target_path, size) in [
        (&paths_small, PLAYER_ART_SMALL),
        (&paths_medium, PLAYER_ART_MEDIUM),
    ] {
        let resized = cropped.resize_exact(size, size, image::imageops::FilterType::Lanczos3);
        let rgb = resized.to_rgb8();
        let mut buf = Cursor::new(Vec::new());
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85);
        if let Err(err) = rgb.write_with_encoder(encoder) {
            warnings.push(logging::log_text(
                Level::Error,
                "export",
                "export.artwork-encode-failed",
                &tr::export_warning_artwork_write_failed(target_path.display(), err),
            ));
            continue;
        }
        write_file(target_path, &buf.into_inner(), closer)?;
    }

    // Return the small path (PDB/export DB references this one)
    Ok(Some(paths_small.to_string_lossy().to_string()))
}

/// The artwork [`export_artwork_for_player`] writes for `track_id`, without
/// writing it: its small size's path when the source image is there and
/// readable, else `None` with the same warning.
pub fn plan_artwork_for_player(
    source_path: &str,
    usb_root: &Path,
    track_id: &str,
    warnings: &mut Vec<WarningEntry>,
) -> Option<String> {
    let source = PathBuf::from(source_path);
    if !source.is_file() {
        warnings.push(logging::log_text(
            Level::Warn,
            "export",
            "export.artwork-missing",
            &tr::export_warning_artwork_source_missing(source.display()),
        ));
        return None;
    }
    let readable = image::ImageReader::open(&source)
        .map_err(image::ImageError::IoError)
        .and_then(|reader| {
            reader
                .with_guessed_format()
                .map_err(image::ImageError::IoError)
        })
        .and_then(|reader| reader.into_dimensions());
    if let Err(err) = readable {
        warnings.push(logging::log_text(
            Level::Error,
            "export",
            "export.artwork-decode-failed",
            &tr::export_warning_artwork_unreadable(source.display(), err),
        ));
        return None;
    }
    let (small, _) = canonical_artwork_target_paths(usb_root, track_id);
    Some(small.to_string_lossy().to_string())
}

// Re-export analysis helpers so they're available via export_helpers::*
use super::super::anlz::{
    AnlzAnalysisEdits, AnlzCue, apply_analysis_edits_to_anlz, ensure_ppth_chunk,
};
pub use super::super::anlz::{
    analysis_bundle_claimable, analysis_bundle_paths_for_track, canonical_analysis_bundle_paths,
    planned_analysis_bundle_paths_for_track,
};
use super::super::cues::anlz_cues_from_track_cues;

fn write_file(target: &Path, bytes: &[u8], closer: &FileCloser) -> BackendResult<()> {
    let mut file = std::fs::File::create(target)?;
    file.write_all(bytes)?;
    closer.close(file);
    Ok(())
}

fn write_bytes_if_different(target: &Path, bytes: &[u8], closer: &FileCloser) -> BackendResult<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let should_write = match std::fs::read(target) {
        Ok(existing) => existing != bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Err(err) => return Err(BackendError::Io(err)),
    };
    if should_write {
        write_file(target, bytes, closer)?;
    }
    Ok(())
}

/// Build the ANLZ reconciliation for an export track from the local master.
/// Both export paths (retain + fresh) apply this so the on-USB bundle always
/// ends up matching the local analysis: cues (an empty list clears them), user
/// first beat, analyzed tempo. Applying it on every track is free —
/// `apply_analysis_edits_to_anlz` plus `write_bytes_if_different` make an
/// already-correct bundle a no-op — and it removes the incidental `has_edits`
/// predicate a future change to the export gate could quietly break.
///
/// The one exception is a beat grid that is still rekordbox's own: rebuilding
/// it would flatten a variable-tempo grid into a constant one, so it is kept
/// as rekordbox wrote it (`bpm: None` leaves `PQTZ`/`PQT2` untouched).
fn anlz_edits_from_export_track<'a>(
    track: &'a ExportTrackData,
    cues: &'a [AnlzCue],
) -> AnlzAnalysisEdits<'a> {
    AnlzAnalysisEdits {
        bpm: track.bpm.filter(|_| !track.beatgrid_from_rekordbox),
        duration_ms: track.duration_ms,
        first_beat_ms: track.first_beat_ms,
        cues: Some(cues),
    }
}

fn write_anlz_with_export_path(
    source: &Path,
    target: &Path,
    track_path: &str,
    edits: Option<&AnlzAnalysisEdits<'_>>,
    closer: &FileCloser,
) -> BackendResult<()> {
    let source_bytes = std::fs::read(source)?;
    let mut bytes = ensure_ppth_chunk(&source_bytes, track_path);
    if let Some(edits) = edits {
        bytes = apply_analysis_edits_to_anlz(&bytes, edits);
    }
    write_bytes_if_different(target, &bytes, closer)
}

/// Ensure a reused on-USB analysis bundle has the exported track's PPTH, and
/// re-apply the current cue list + user first beat + analyzed tempo
/// (idempotent). The retain path reuses a bundle already on the stick, so
/// this is where locally-edited cues get onto it even when no fresh bundle
/// is generated -- and, just as importantly, where a beat grid baked with a
/// stale or default tempo (e.g. left behind by an earlier degenerate
/// analysis/repair pass) gets corrected once the track's real BPM is known,
/// even if the track has no cues and no explicit first-beat edit. See
/// `docs/DIAGNOSTICS_REPAIRS.md` for the failure mode this closes.
pub fn ensure_analysis_bundle_ppth(
    usb_root: &Path,
    analysis_path: &str,
    track_path: &str,
    track: &ExportTrackData,
    closer: &FileCloser,
) -> BackendResult<()> {
    let dat_path = resolve_usb_side_path(usb_root, analysis_path).ok_or_else(|| {
        BackendError::Internal(format!("invalid USB analysis path: {analysis_path}"))
    })?;
    let ext_path = dat_path.with_extension("EXT");
    let twoex_path = dat_path.with_extension("2EX");

    let cues = anlz_cues_from_track_cues(&track.cues);
    // Reconcile the on-USB bundle to the local master unconditionally (see
    // `anlz_edits_from_export_track`): a positive bpm alone rebuilds the beat
    // grid against whatever anchor is already embedded, an empty cue list
    // clears cues, and an already-correct bundle is a no-op via
    // `write_bytes_if_different`.
    let edits = anlz_edits_from_export_track(track, cues.as_slice());
    // The waveforms too: the library's bundle is what the stick shows, so a
    // waveform an earlier version drew wrong (stretched, coarse) is replaced
    // once the library has drawn it again. Only the waveform chunks change;
    // what players wrote stays.
    let library = track
        .waveform_peaks_path
        .as_deref()
        .map(|path| crate::service::anlz::BundleWaveforms::read(Path::new(path)));
    let with_library = |index: usize, bytes: Vec<u8>| match &library {
        Some(library) => library.apply(index, bytes),
        None => bytes,
    };

    for (index, path) in [(0, &dat_path), (1, &ext_path)] {
        let bytes = with_library(index, std::fs::read(path)?);
        let out = apply_analysis_edits_to_anlz(&ensure_ppth_chunk(&bytes, track_path), &edits);
        write_bytes_if_different(path, &out, closer)?;
    }
    // The `.2EX` is optional (see `bundle_usable`).
    if twoex_path.is_file() {
        let bytes = with_library(2, std::fs::read(&twoex_path)?);
        let with_ppth = ensure_ppth_chunk(&bytes, track_path);
        write_bytes_if_different(&twoex_path, &with_ppth, closer)?;
    }
    Ok(())
}

/// Copy a track's analysis bundle onto the USB. Returns the USB-relative
/// `.DAT` path and the number of bundle files written (2 or 3).
///
/// `waveform_peaks_path` may name any member of the bundle: the app's own
/// cache stores the `.DAT`, a rekordbox import stores the `.EXT` (for its
/// colour waveform). The `.DAT` is always resolved from it, so rekordbox's
/// beat grid (`PQTZ`) and seek index (`PVBR`) reach the stick. A missing
/// `.2EX` is skipped (the `.2EX` is optional, see `bundle_usable`).
///
/// The export itself plans its bundles ([`plan_analysis_bundle_for_track`])
/// and writes them later ([`write_analysis_bundle`]); this is both at once.
#[cfg(test)]
pub fn export_analysis_bundle_for_track(
    track: &ExportTrackData,
    usb_root: &Path,
    track_path: &str,
    warnings: &mut Vec<WarningEntry>,
    closer: &FileCloser,
) -> BackendResult<Option<(String, usize)>> {
    let Some(plan) =
        plan_analysis_bundle_for_track(track, usb_root, track_path, &mut HashMap::new(), warnings)
    else {
        return Ok(None);
    };
    write_analysis_bundle(&plan, track, track_path, closer)?;
    Ok(Some((plan.relative(usb_root), plan.files())))
}

/// Where a track's fresh analysis bundle goes on the stick and the local
/// files it is made from: everything [`write_analysis_bundle`] needs, picked
/// before anything is written.
#[derive(Debug, Clone)]
pub struct AnalysisBundlePlan {
    dat_path: PathBuf,
    ext_path: PathBuf,
    twoex_path: PathBuf,
    local_dat: PathBuf,
    local_ext: PathBuf,
    local_twoex: Option<PathBuf>,
}

impl AnalysisBundlePlan {
    /// The bundle's `.DAT`, as the databases name it.
    pub fn relative(&self, usb_root: &Path) -> String {
        usb_relative_path(usb_root, &self.dat_path)
            .unwrap_or_else(|| self.dat_path.to_string_lossy().to_string())
    }

    /// How many files the bundle writes.
    pub fn files(&self) -> usize {
        if self.local_twoex.is_some() { 3 } else { 2 }
    }
}

/// The bundle [`export_analysis_bundle_for_track`] writes, without writing
/// it; `None`, with a warning, when the track has no local analysis files.
/// `planned` holds the bundles picked so far and not yet written (see
/// `planned_analysis_bundle_paths_for_track`); this one joins them.
pub fn plan_analysis_bundle_for_track(
    track: &ExportTrackData,
    usb_root: &Path,
    track_path: &str,
    planned: &mut HashMap<PathBuf, String>,
    warnings: &mut Vec<WarningEntry>,
) -> Option<AnalysisBundlePlan> {
    let Some(local_bundle_str) = track.waveform_peaks_path.as_deref() else {
        warnings.push(logging::log_text(
            Level::Warn,
            "export",
            "export.analysis-bundle-missing",
            &tr::export_warning_analysis_not_made(&track.id),
        ));
        return None;
    };

    let local_bundle = Path::new(local_bundle_str);
    let local_dat = local_bundle.with_extension("DAT");
    let local_ext = local_bundle.with_extension("EXT");
    let local_twoex = local_bundle.with_extension("2EX");
    if !local_dat.is_file() || !local_ext.is_file() {
        warnings.push(logging::log_text(
            Level::Warn,
            "export",
            "export.analysis-bundle-missing",
            &tr::export_warning_analysis_files_missing(&track.id, local_dat.display()),
        ));
        return None;
    }
    // Never another track's bundle: on a hash-folder collision this is the
    // next free `ANLZnnnn`, as rekordbox does.
    let (dat_path, ext_path, twoex_path) =
        planned_analysis_bundle_paths_for_track(usb_root, track_path, planned);
    Some(AnalysisBundlePlan {
        dat_path,
        ext_path,
        twoex_path,
        local_dat,
        local_ext,
        local_twoex: local_twoex.is_file().then_some(local_twoex),
    })
}

/// Writes the bundle `plan` picked for `track` (exported at `track_path`).
pub fn write_analysis_bundle(
    plan: &AnalysisBundlePlan,
    track: &ExportTrackData,
    track_path: &str,
    closer: &FileCloser,
) -> BackendResult<()> {
    if let Some(parent) = plan.dat_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Reconcile to the local master unconditionally — same builder the retain
    // path uses, so both stay aligned and neither depends on an incidental
    // "bpm is always set at export" invariant.
    let cues = anlz_cues_from_track_cues(&track.cues);
    let edits = anlz_edits_from_export_track(track, cues.as_slice());
    write_anlz_with_export_path(
        &plan.local_dat,
        &plan.dat_path,
        track_path,
        Some(&edits),
        closer,
    )?;
    write_anlz_with_export_path(
        &plan.local_ext,
        &plan.ext_path,
        track_path,
        Some(&edits),
        closer,
    )?;
    if let Some(local_twoex) = &plan.local_twoex {
        write_anlz_with_export_path(local_twoex, &plan.twoex_path, track_path, None, closer)?;
    } else if plan.twoex_path.is_file() {
        // Left by an earlier export of a different bundle for this path.
        std::fs::remove_file(&plan.twoex_path)?;
    }
    Ok(())
}

pub fn exported_media_target_path(
    media_root: &Path,
    source: &Path,
    artist: &str,
    album: Option<&str>,
    title: &str,
    extension: &str,
) -> PathBuf {
    exported_media_target_path_with_ordinal(
        media_root, source, artist, album, title, extension, None,
    )
}

/// Like `exported_media_target_path`, but when `ordinal` is `Some(n)` (n >= 1)
/// disambiguates the file name the same way `limit_contents_file_name_with_suffix`
/// does. Callers use this to retry with an incrementing ordinal when the
/// plain (ordinal `None`) target collides with a *different* track already
/// claimed within the same export run — see `export.rs`'s copy loop.
pub fn exported_media_target_path_with_ordinal(
    media_root: &Path,
    source: &Path,
    artist: &str,
    album: Option<&str>,
    title: &str,
    extension: &str,
    ordinal: Option<u32>,
) -> PathBuf {
    let parts = source
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    if ordinal.is_none()
        && let Some(contents_index) = parts
            .iter()
            .position(|p| p.eq_ignore_ascii_case("Contents"))
    {
        let rel_parts = parts
            .into_iter()
            .skip(contents_index + 1)
            .collect::<Vec<_>>();
        if !rel_parts.is_empty() {
            return rel_parts
                .into_iter()
                .fold(media_root.to_path_buf(), |acc, part| acc.join(part));
        }
    }

    let raw_source_file_name = source
        .file_name()
        .and_then(|s| s.to_str())
        .map(|name| sanitize_contents_file_name(&crate::audio_format::export_file_name(name)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}.{}", sanitize_filename_component(title), extension));
    let artist_clean = sanitize_contents_component(artist);
    let album_clean = sanitize_contents_component(album.unwrap_or("UnknownAlbum"));
    let artist_dir = truncate_component(&artist_clean, CONTENT_COMPONENT_MAX_LEN);
    let album_dir = truncate_component(&album_clean, CONTENT_COMPONENT_MAX_LEN);
    let source_file_name = limit_contents_file_name_with_suffix(
        &raw_source_file_name,
        CONTENT_FILENAME_MAX_LEN,
        ordinal,
    );
    media_root
        .join(artist_dir)
        .join(album_dir)
        .join(source_file_name)
}

pub fn to_usb_relative_path(usb_root: &Path, absolute_or_raw: &str) -> Option<String> {
    usb_relative_path(usb_root, Path::new(absolute_or_raw))
}

/// [`to_usb_relative_path`] for a path on this machine: absolute, or relative
/// to `usb_root`.
pub fn usb_relative_path(usb_root: &Path, path: &Path) -> Option<String> {
    let joined;
    let abs = if path.is_absolute() {
        path
    } else {
        joined = usb_root.join(path);
        &joined
    };
    let rel = abs.strip_prefix(usb_root).ok()?;
    Some(format!("/{}", rel.to_string_lossy().replace('\\', "/")))
}

pub fn export_owned_files_setting_key(usb_root: &Path, playlist_id: &str) -> String {
    let root_key = canonicalize_playlist_name(&usb_root.to_string_lossy());
    format!("{SETTING_EXPORT_OWNED_FILES_PREFIX}:{root_key}:{playlist_id}")
}

fn insert_if_owned_path(owned: &mut HashSet<String>, usb_root: &Path, path: &str) {
    if let Some(normalized) = normalize_owned_export_path(usb_root, path) {
        owned.insert(normalized);
    }
}

fn insert_with_medium_variant(owned: &mut HashSet<String>, normalized: String) {
    owned.insert(normalized.clone());
    let medium = normalized
        .replace(".jpg", "_m.jpg")
        .replace(".png", "_m.png");
    if medium != normalized {
        owned.insert(medium);
    }
}

fn protect_if_stale(
    protected: &mut HashSet<String>,
    stale_normalized: &HashSet<String>,
    normalized: String,
) {
    if stale_normalized.contains(&normalized) {
        protected.insert(normalized);
    }
}

fn protect_artwork_variants_if_stale(
    protected: &mut HashSet<String>,
    stale_normalized: &HashSet<String>,
    normalized: String,
) {
    protect_if_stale(protected, stale_normalized, normalized.clone());
    let medium = normalized
        .replace(".jpg", "_m.jpg")
        .replace(".png", "_m.png");
    protect_if_stale(protected, stale_normalized, medium);
}

fn protect_analysis_variants_if_stale(
    protected: &mut HashSet<String>,
    stale_normalized: &HashSet<String>,
    usb_root: &Path,
    analysis_path: &str,
) {
    for variant in analysis_bundle_path_variants(analysis_path) {
        if let Some(normalized) = normalize_owned_export_path(usb_root, &variant) {
            protect_if_stale(protected, stale_normalized, normalized);
        }
    }
}

fn as_usb_relative_path(trimmed: &str) -> String {
    if trimmed.starts_with('/') {
        trimmed.replace('\\', "/")
    } else {
        format!("/{}", trimmed.replace('\\', "/"))
    }
}

pub fn collect_manifest_owned_paths(usb_root: &Path, manifest: &ExportManifest) -> HashSet<String> {
    collect_manifest_paths(usb_root, manifest, true)
}

/// Every export-owned path the manifest's tracks point at (media, artwork with
/// its `_m` variant, analysis bundle), whether this run wrote it or reused it.
/// A mirror export never prunes one of these.
pub fn collect_manifest_referenced_paths(
    usb_root: &Path,
    manifest: &ExportManifest,
) -> HashSet<String> {
    collect_manifest_paths(usb_root, manifest, false)
}

fn collect_manifest_paths(
    usb_root: &Path,
    manifest: &ExportManifest,
    owned_only: bool,
) -> HashSet<String> {
    let mut owned = HashSet::<String>::new();
    for track in &manifest.tracks {
        if track.owns_exported_media || !owned_only {
            insert_if_owned_path(&mut owned, usb_root, &track.exported_path);
        }
        if (track.owns_artwork || !owned_only)
            && let Some(path) = track.artwork_path.as_deref()
            && let Some(normalized) = normalize_owned_export_path(usb_root, path)
        {
            // Also claim the _m (medium) variant
            insert_with_medium_variant(&mut owned, normalized);
        }
        if (track.owns_waveform || !owned_only)
            && let Some(path) = track.waveform_path.as_deref()
        {
            for bundle_path in analysis_bundle_path_variants(path) {
                if let Some(normalized) = normalize_owned_export_path(usb_root, &bundle_path) {
                    owned.insert(normalized);
                }
            }
        }
    }
    owned
}

pub fn filter_prunable_stale_paths_for_playlist(
    usb_root: &Path,
    playlist_name: &str,
    stale_paths: &[String],
) -> BackendResult<Vec<String>> {
    let stale_normalized = stale_paths
        .iter()
        .filter_map(|path| normalize_owned_export_path(usb_root, path))
        .collect::<HashSet<_>>();
    if stale_normalized.is_empty() {
        return Ok(Vec::new());
    }

    let mut protected = HashSet::<String>::new();
    let wanted_name = canonicalize_playlist_name(playlist_name);

    let databases = UsbDatabases::present(usb_root)?;
    if let Some(conn) = databases.as_ref().and_then(UsbDatabases::open_edb_writable)
        && table_exists(&conn, "playlist")
        && table_exists(&conn, "playlist_content")
        && table_exists(&conn, "content")
    {
        let mut current_playlist_ids = HashSet::<i64>::new();
        let mut stmt = conn.prepare("SELECT playlist_id, name, attribute FROM playlist")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2).unwrap_or(0),
            ))
        })?;
        for row in rows {
            let (playlist_id, name, attribute) = row?;
            if attribute == 0 && canonicalize_playlist_name(&name) == wanted_name {
                current_playlist_ids.insert(playlist_id);
            }
        }

        let image = if table_exists(&conn, "image") {
            (
                "img.path",
                "LEFT JOIN image img ON img.image_id = c.image_id",
            )
        } else {
            ("NULL", "")
        };
        let mut sql = format!(
            "SELECT pc.playlist_id, c.path, c.analysisDataFilePath, {} \
             FROM playlist_content pc JOIN content c ON c.content_id = pc.content_id {}",
            image.0, image.1
        );
        // A track in the eDB's play history stays, like the PDB's below
        // (-1: in no playlist, so never the one being mirrored).
        if table_exists(&conn, "history_content") {
            sql.push_str(&format!(
                " UNION ALL SELECT -1, c.path, c.analysisDataFilePath, {} \
                 FROM history_content hc JOIN content c ON c.content_id = hc.content_id {}",
                image.0, image.1
            ));
        }
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        for row in rows {
            let (playlist_id, content_path, analysis_path, image_path) = row?;
            if current_playlist_ids.contains(&playlist_id) {
                continue;
            }
            if let Some(path) = content_path
                .as_deref()
                .and_then(|p| normalize_owned_export_path(usb_root, p))
            {
                protect_if_stale(&mut protected, &stale_normalized, path);
            }
            if let Some(path) = analysis_path.as_deref() {
                protect_analysis_variants_if_stale(
                    &mut protected,
                    &stale_normalized,
                    usb_root,
                    path,
                );
            }
            if let Some(path) = image_path
                .as_deref()
                .and_then(|p| normalize_owned_export_path(usb_root, p))
            {
                protect_artwork_variants_if_stale(&mut protected, &stale_normalized, path);
            }
        }
    }

    if let Some(pdb_path) = databases.pdb() {
        let parsed = parse_pdb(pdb_path)?;
        let current_playlist_ids = parsed
            .playlist_tree
            .iter()
            .filter(|row| !row.is_folder && canonicalize_playlist_name(&row.name) == wanted_name)
            .map(|row| row.id)
            .collect::<HashSet<_>>();
        let track_by_id = parsed
            .tracks
            .iter()
            .map(|track| (track.id, track))
            .collect::<HashMap<_, _>>();

        for entry in &parsed.playlist_entries {
            if current_playlist_ids.contains(&entry.playlist_id) {
                continue;
            }
            let Some(track) = track_by_id.get(&entry.track_id).copied() else {
                continue;
            };
            if let Some(path) = normalize_owned_export_path(usb_root, &track.track_file_path) {
                protect_if_stale(&mut protected, &stale_normalized, path);
            }
            protect_analysis_variants_if_stale(
                &mut protected,
                &stale_normalized,
                usb_root,
                &track.anlz_path,
            );
            if let Some(art_path) = parsed.artworks.get(&track.artwork_id)
                && let Some(normalized) = normalize_owned_export_path(usb_root, art_path)
            {
                protect_artwork_variants_if_stale(&mut protected, &stale_normalized, normalized);
            }
        }

        // A track with device play history is protected from pruning even when it
        // has no remaining playlist membership, matching remove_usb_playlist's
        // history guard (see remove_playlist_and_tracks_from_pdb).
        for he in &parsed.history_entries {
            let Some(track_id) = he.track_id else {
                continue;
            };
            let Some(track) = track_by_id.get(&track_id).copied() else {
                continue;
            };
            if let Some(path) = normalize_owned_export_path(usb_root, &track.track_file_path) {
                protect_if_stale(&mut protected, &stale_normalized, path);
            }
            protect_analysis_variants_if_stale(
                &mut protected,
                &stale_normalized,
                usb_root,
                &track.anlz_path,
            );
            if let Some(art_path) = parsed.artworks.get(&track.artwork_id)
                && let Some(normalized) = normalize_owned_export_path(usb_root, art_path)
            {
                protect_artwork_variants_if_stale(&mut protected, &stale_normalized, normalized);
            }
        }
    }

    let mut prunable = stale_paths
        .iter()
        .filter_map(|path| {
            let normalized = normalize_owned_export_path(usb_root, path)?;
            if protected.contains(&normalized) {
                None
            } else {
                Some(path.clone())
            }
        })
        .collect::<Vec<_>>();
    prunable.sort();
    prunable.dedup();

    if !protected.is_empty() {
        logging::debug(
            "export",
            format!(
                "prune stale protected {} still referenced by other USB playlists",
                counted(protected.len(), "shared file", "shared files")
            ),
        );
    }

    Ok(prunable)
}

#[derive(Debug, Clone, Copy)]
pub struct PruneResult {
    pub removed: usize,
    pub missing: usize,
    pub skipped: usize,
}

pub fn prune_stale_export_owned_files(
    usb_root: &Path,
    stale_paths: &[String],
) -> BackendResult<PruneResult> {
    let mut removed = 0usize;
    let mut missing = 0usize;
    let mut skipped = 0usize;
    let mut ordered = stale_paths.to_vec();
    ordered.sort();

    for stale in ordered {
        let Some(normalized) = normalize_owned_export_path(usb_root, &stale) else {
            skipped += 1;
            logging::debug(
                "export",
                format!("prune stale skipped invalid path: {stale}"),
            );
            continue;
        };
        if !is_safe_export_owned_path(&normalized) {
            skipped += 1;
            logging::debug(
                "export",
                format!("prune stale skipped unsafe path: {normalized}"),
            );
            continue;
        }
        let Some(abs_path) = resolve_usb_side_path(usb_root, &normalized) else {
            skipped += 1;
            logging::debug(
                "export",
                format!("prune stale skipped unresolved path: {normalized}"),
            );
            continue;
        };
        if !abs_path.starts_with(usb_root) {
            skipped += 1;
            logging::debug(
                "export",
                format!("prune stale skipped outside usb root: {normalized}"),
            );
            continue;
        }
        if !abs_path.exists() {
            missing += 1;
            continue;
        }
        if abs_path.is_file() {
            std::fs::remove_file(&abs_path)?;
            removed += 1;
            continue;
        }
        skipped += 1;
        logging::debug(
            "export",
            format!("prune stale skipped non-file path: {}", abs_path.display()),
        );
    }

    Ok(PruneResult {
        removed,
        missing,
        skipped,
    })
}

pub fn normalize_owned_export_path(usb_root: &Path, path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    if let Some(abs) = resolve_usb_side_path(usb_root, trimmed) {
        return usb_relative_path(usb_root, &abs).or_else(|| Some(as_usb_relative_path(trimmed)));
    }
    None
}

pub fn is_safe_export_owned_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    if Path::new(&normalized)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    normalized.starts_with(USB_CONTENTS_PREFIX)
        || normalized.starts_with(USB_ARTWORK_PREFIX)
        || normalized.starts_with(USB_ANALYSIS_PREFIX)
}

pub fn analysis_bundle_path_variants(path: &str) -> Vec<String> {
    let normalized = path.replace('\\', "/");
    let Some((stem, ext)) = normalized.rsplit_once('.') else {
        return vec![normalized];
    };
    let upper = ext.to_ascii_uppercase();
    if upper == "DAT" || upper == "EXT" || upper == "2EX" {
        return vec![
            format!("{stem}.DAT"),
            format!("{stem}.EXT"),
            format!("{stem}.2EX"),
        ];
    }
    vec![normalized]
}

#[cfg(test)]
mod tests {
    use super::normalize_owned_export_path;
    use tempfile::tempdir;

    #[test]
    fn normalize_owned_export_path_rejects_parent_traversal() {
        let temp = tempdir().expect("tempdir");
        assert_eq!(
            normalize_owned_export_path(temp.path(), "../secret.mp3"),
            None
        );
        assert_eq!(
            normalize_owned_export_path(temp.path(), "/Contents/Artist/../secret.mp3"),
            None
        );
    }

    #[test]
    fn normalize_owned_export_path_keeps_usb_relative_normalization_stable() {
        let temp = tempdir().expect("tempdir");
        let track_abs = temp.path().join("Contents/Artist/Album/track.mp3");
        std::fs::create_dir_all(track_abs.parent().expect("track parent")).expect("mkdirs");
        std::fs::write(&track_abs, b"audio").expect("write track");

        let from_relative =
            normalize_owned_export_path(temp.path(), "/Contents/Artist/Album/track.mp3")
                .expect("normalize relative");
        let from_absolute = normalize_owned_export_path(temp.path(), &track_abs.to_string_lossy())
            .expect("normalize absolute");

        assert_eq!(from_relative, "/Contents/Artist/Album/track.mp3");
        assert_eq!(from_absolute, from_relative);
    }
}
