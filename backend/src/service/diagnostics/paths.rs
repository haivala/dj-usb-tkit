//! Track identity keys and path normalization shared by the checks.

use super::*;

/// `track_identity_key` of a track with no path, title, artist or id.
pub(crate) const UNKNOWN_TRACK_KEY: &str = "unknown";

pub fn track_identity_key(
    file_path: &str,
    title: &str,
    artist: &str,
    id_fallback: Option<&str>,
) -> String {
    let path = usb_path_key(file_path);
    if !path.is_empty() {
        return format!("path:{path}");
    }

    let meta = build_meta_key(title, artist);
    if meta != EMPTY_META_KEY {
        return meta;
    }

    if let Some(id) = id_fallback.and_then(crate::utils::non_blank) {
        return format!("id:{id}");
    }

    UNKNOWN_TRACK_KEY.to_string()
}

/// A PDB track row's identity key; its id is the last fallback.
pub(crate) fn pdb_track_identity_key(
    parsed: &crate::pdb::reader::ParsedPdb,
    track: &crate::pdb::reader::PdbTrackRow,
) -> String {
    let artist = parsed
        .artists
        .get(&track.artist_id)
        .map(String::as_str)
        .unwrap_or("");
    track_identity_key(
        &track.track_file_path,
        &track.title,
        artist,
        Some(&track.id.to_string()),
    )
}

/// An eDB track's identity key; its id is the last fallback.
pub(crate) fn edb_track_identity_key(track: &crate::models::UsbTrack) -> String {
    track_identity_key(
        track.identity_path(),
        &track.title,
        &track.artist,
        Some(&track.id),
    )
}

/// Build a meta-key string from title and artist (same format as track_identity_key fallback).
/// [`build_meta_key`] of a track with neither title nor artist: no key, as
/// every such track has it.
pub(crate) const EMPTY_META_KEY: &str = "meta:|";

pub(crate) fn build_meta_key(title: &str, artist: &str) -> String {
    format!(
        "meta:{}|{}",
        canonicalize_playlist_name(title),
        canonicalize_playlist_name(artist)
    )
}

pub(super) fn table_type_label(table_type: u32) -> &'static str {
    match table_type {
        crate::pdb::table::TRACKS => "track",
        crate::pdb::table::ARTISTS => "artist",
        crate::pdb::table::ALBUMS => "album",
        _ => "row",
    }
}

/// `value` with mojibake repaired, `/` separators and cut to its
/// `/Contents/…` part, case kept. Under `usb_path_key`; strict parity also
/// matches a track path by it exactly before falling back to the key:
/// rekordbox can list two files whose paths differ only in case
/// (`Song (Mix).mp3`, `Song (MIX).mp3`), each with its own rows and
/// analysis file.
pub(crate) fn normalize_contents_path(value: &str) -> String {
    let normalized = repair_utf8_mojibake(value.trim()).replace('\\', "/");
    if normalized.is_empty() {
        return String::new();
    }
    let lowered = normalized.to_ascii_lowercase();

    if let Some(idx) = lowered.rfind("/contents/") {
        normalized[idx..].to_string()
    } else if lowered.starts_with("contents/") {
        format!("/{normalized}")
    } else {
        normalized
    }
}

pub(super) fn unique_preserve_order<T: PartialEq + Eq + std::hash::Hash + Clone>(
    input: &[T],
) -> Vec<T> {
    let mut seen = HashSet::<T>::new();
    let mut out = Vec::<T>::new();
    for item in input {
        if seen.insert(item.clone()) {
            out.push(item.clone());
        }
    }
    out
}

/// Trim only the "trailing space before the extension" filename alias (e.g.
/// "Track .mp3" vs "Track.mp3"). A trailing `-<digits>` stem suffix is kept:
/// files whose names differ only by it are distinct files (rekordbox writes a
/// second copy of a track as `Track-1.mp3`; release years, version numbers and
/// catalog codes end that way too). Match through `usb_path_key`.
pub(crate) fn normalize_path_for_strict_presence_match(value: &str) -> String {
    let normalized = normalize_contents_path(value);
    if normalized.is_empty() {
        return normalized;
    }
    let path = std::path::Path::new(&normalized);
    let parent = path
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let file = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let alias_stripped = if let Some((stem, ext)) = file.rsplit_once('.') {
        format!("{}.{ext}", stem.trim_end())
    } else {
        file.to_string()
    };
    if parent.is_empty() {
        alias_stripped
    } else {
        format!("{}/{}", parent.trim_end_matches('/'), alias_stripped)
    }
}
