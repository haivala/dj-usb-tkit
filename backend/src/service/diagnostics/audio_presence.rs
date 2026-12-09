//! Which audio files the databases index and which are on the USB. The parity
//! report's "Indexed audio file presence" check, the diagnostics' PDB/eDB
//! contents comparison and the audio repairs (relink, add unindexed, remove
//! duplicate copies, remove missing references) all use this one rule, so a
//! file the report lists always has a matching repair and a repair leaves
//! nothing the report still lists.

use std::collections::BTreeMap;
use std::path::Path;

use super::*;

/// The match key of a path on the stick, as a database, a manifest or a
/// folder walk gives it: mojibake repaired, `/` separators, cut to its
/// `/Contents/…` part, the trailing-space alias of the file name trimmed
/// (see `normalize_path_for_strict_presence_match`), rooted at `/` and
/// lowercased, because FAT32/exFAT resolve paths case-insensitively.
/// Distinct files whose names differ only by a `-1`/`-2` suffix keep
/// distinct keys: rekordbox writes a second copy of a track under such a
/// name.
///
/// The one key every comparison of stick paths uses: the PDB and eDB meet
/// at files through it (play history, `HeldElsewhere`, the repairs,
/// parity, indexed-vs-on-USB audio), and so do the export, the purge and
/// the mirror prune. String work only, no file is read; to reach the file,
/// resolve the path (`resolve_usb_side_path`). Never shown: display keeps
/// the path as stored.
pub(crate) fn usb_path_key(path: &str) -> String {
    let normalized = normalize_path_for_strict_presence_match(path);
    if normalized.is_empty() || normalized.starts_with('/') {
        normalized.to_ascii_lowercase()
    } else {
        format!("/{normalized}").to_ascii_lowercase()
    }
}

/// Indexed vs on-USB audio, from `scan_audio_presence`.
#[derive(Debug, Default, Clone)]
pub(crate) struct AudioPresence {
    /// Files under `Contents/` (USB-relative, as on disk) an indexed path
    /// points at, sorted.
    pub(crate) indexed_on_usb: Vec<String>,
    /// Files under `Contents/` no indexed path points at, sorted.
    pub(crate) unindexed: Vec<String>,
    /// Indexed paths (normalized, one per key) with no file on the USB, sorted.
    pub(crate) missing: Vec<String>,
}

impl AudioPresence {
    /// `usb_path_key` of every missing path.
    pub(crate) fn missing_keys(&self) -> HashSet<String> {
        self.missing.iter().map(|p| usb_path_key(p)).collect()
    }
}

/// Compares the paths the PDB track rows and the eDB content rows
/// (`edb_paths`, from `collect_edb_audio_paths`) point at with the audio files
/// under `Contents/`. A path either database holds counts as indexed, so a
/// track whose PDB row and eDB row name different copies keeps both files.
pub(crate) fn scan_audio_presence(
    usb_root: &Path,
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_paths: &[String],
) -> AudioPresence {
    let mut indexed = BTreeMap::<String, String>::new();
    for path in parsed
        .tracks
        .iter()
        .map(|t| t.track_file_path.as_str())
        .chain(edb_paths.iter().map(String::as_str))
    {
        let normalized = normalize_path_for_strict_presence_match(path);
        if !normalized.is_empty() {
            indexed.entry(usb_path_key(path)).or_insert(normalized);
        }
    }
    let mut on_usb_keys = HashSet::<String>::new();
    let mut out = AudioPresence {
        ..AudioPresence::default()
    };
    for file in collect_contents_files(usb_root) {
        let key = usb_path_key(&file);
        if key.is_empty() {
            continue;
        }
        if indexed.contains_key(&key) {
            // Found whatever its format: the databases point at it.
            out.indexed_on_usb.push(file);
            on_usb_keys.insert(key);
        } else if crate::track_formats::is_player_audio(Path::new(&file)) {
            // Only what players would play is offered for indexing -- not an
            // `.ogg`, an AppleDouble `._` sidecar, or a stray `.DS_Store`.
            out.unindexed.push(file);
        }
    }
    out.indexed_on_usb.sort();
    out.unindexed.sort();
    out.missing = indexed
        .into_iter()
        .filter(|(key, _)| !on_usb_keys.contains(key))
        .map(|(_, path)| path)
        .collect();
    out.missing.sort();
    out
}
