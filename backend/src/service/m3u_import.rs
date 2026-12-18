//! Playlist import from M3U/M3U8 files.
//!
//! The user picks one or more `.m3u`/`.m3u8` files, or a folder to take them
//! from (recursively). Each file becomes a local playlist through the same
//! import path a rekordbox or Mixxx playlist takes, so files that are missing
//! or unsupported are skipped and reported the same way.
//!
//! What is read: the entry lines (one path each, `#EXTINF` and the other `#`
//! lines are comments, a UTF-8 BOM is dropped, a file that is not valid UTF-8
//! is read as Windows-1252). What is not read: `#EXTINF`'s length, `#EXTGRP`,
//! `#PLAYLIST`, the `#EXTVLCOPT` family. URL entries are skipped.
//!
//! An entry that is a folder stands for every M3U in it, three levels deep.
//! Relative entries resolve against the M3U's own folder. A path listed twice
//! is placed twice: a playlist holds entries, not a set of tracks.

use std::collections::{HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use super::external_import::{ExternalSource, SourceArtwork, SourceExtras, SourceTrack};
use crate::error::{BackendError, BackendResult};
use crate::i18n::{Text, tr};
use crate::logging::{self, Level};
use crate::models::{
    ExternalLibrary, ExternalPlaylistKind, ImportExternalPlaylistRequest, ImportM3uPlaylistsData,
    ImportM3uPlaylistsRequest, WarningEntry,
};
use crate::scanner::scan_audio_file;
use crate::utils::non_blank;

/// The `playlists.import_source` / `bpm_analyzer` library name of an import.
const M3U_LIBRARY: &str = "m3u";
/// The M3U's entries: one path each, `#` lines are comments.
const PLAYLIST_EXTENSIONS: [&str; 2] = ["m3u", "m3u8"];
/// The most playlist entries one M3U contributes, repeats included, matching
/// rekordbox; the rest are dropped with a warning.
const MAX_PLAYLIST_ENTRIES: usize = 9_999;
/// How many folder levels below a picked folder the M3Us are looked for.
const MAX_FOLDER_DEPTH: usize = 3;

/// One entry of an M3U, with what the file itself says about the track.
pub(super) struct M3uTrack {
    path: PathBuf,
    title: String,
    artist: String,
    album: String,
    genre: Option<String>,
    key: Option<String>,
    sample_rate: Option<u32>,
}

/// The M3U import as a [`super::external_import::ExternalSource`]: its own
/// library name, no cues, grid, BPM or cover (the file only names paths).
pub(super) struct M3uSource;

impl ExternalSource for M3uSource {
    type Track = M3uTrack;
    type Id = PathBuf;
    const LIBRARY: &'static str = M3U_LIBRARY;
    const NAME: &'static str = "M3U";
    const KIND: ExternalLibrary = ExternalLibrary::M3u;
    const SOURCE_FLAG: &'static str = "m3u_source";
    const LOG_SOURCE: &'static str = "scan-m3u";
    const CODE_PREFIX: &'static str = "scan.m3u";

    fn id(t: &M3uTrack) -> PathBuf {
        t.path.clone()
    }

    fn track(t: &M3uTrack) -> SourceTrack<'_> {
        SourceTrack {
            file_path: &t.path,
            title: &t.title,
            artist: &t.artist,
            album: &t.album,
            genre: t.genre.as_deref(),
            bpm: None,
            key: t.key.as_deref(),
            duration_ms: None,
        }
    }

    fn extras(
        &mut self,
        t: &M3uTrack,
        _warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<SourceExtras> {
        Ok(SourceExtras {
            first_beat_ms: None,
            bpm_min: None,
            bpm_max: None,
            waveform_path: None,
            sample_rate: t.sample_rate,
            artwork: SourceArtwork::None,
            cues: Vec::new(),
        })
    }

    fn cues_imported_note(count: usize) -> Text {
        tr::scan_note_hot_cues_imported(count)
    }

    fn artwork_missing_note(count: usize) -> Text {
        tr::scan_warning_cover_missing(count)
    }

    fn done_status(indexed: usize, updated: usize, not_found: usize) -> Text {
        match not_found {
            0 => tr::library_import_done_m3u(indexed, updated),
            count => tr::library_import_done_m3u_not_found(indexed, updated, count),
        }
    }

    fn summary(&self, _artwork_ok: usize, _warnings: &mut Vec<WarningEntry>) {}
}

/// A playlist file's entries, before the paths are resolved.
struct RawEntry {
    /// The path as the file gives it, already made absolute.
    path: String,
    /// `#EXTINF`'s title, used only when the file has no title tag.
    title: Option<String>,
}

impl super::BackendService {
    /// Imports each picked M3U as a new local playlist, or updates the
    /// playlist an earlier import of the same file made. A picked folder
    /// stands for the M3Us it holds, three levels deep. A failed file
    /// doesn't stop the rest.
    pub fn import_m3u_playlists(
        &self,
        req: ImportM3uPlaylistsRequest,
    ) -> BackendResult<ImportM3uPlaylistsData> {
        let mut out = ImportM3uPlaylistsData::default();
        let mut failed_names = Vec::new();
        let mut first_error = None;
        let mut seen = HashSet::new();
        let mut files = Vec::with_capacity(req.files.len());
        for file in &req.files {
            let path = PathBuf::from(file);
            if !path.is_dir() {
                if seen.insert(path.clone()) {
                    files.push(path);
                }
                continue;
            }
            let found = playlist_files_in(&path)?;
            if found.is_empty() {
                // A folder without playlists is a failed pick, not a silent
                // "0 of 0".
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.clone());
                let error = tr::playlist_import_m3u_folder_empty(file.as_str()).render();
                logging::log_text(
                    Level::Error,
                    "playlist-import",
                    "playlist_import.m3u.failed",
                    &tr::playlist_import_item_failed(M3uSource::NAME, &name, error.clone()),
                );
                out.failed += 1;
                failed_names.push(name);
                first_error.get_or_insert(error);
            }
            files.extend(found.into_iter().filter(|found| seen.insert(found.clone())));
        }
        let picked = files.len() + failed_names.len();
        let only_name = files.first().map(|file| playlist_name(file));
        for path in files {
            let name = playlist_name(&path);
            let result = self.import_one_m3u(&path, &name, &mut seen);
            match result {
                Ok(playlist) => {
                    out.imported += playlist.imported;
                    out.failed += playlist.failed;
                    out.added += playlist.added;
                    out.skipped += playlist.skipped;
                    out.playlist_ids.extend(playlist.playlist_ids);
                    out.warnings.extend(playlist.warnings);
                }
                Err(err) => {
                    out.failed += 1;
                    let error = err.render();
                    logging::log_text(
                        Level::Error,
                        "playlist-import",
                        "playlist_import.m3u.failed",
                        &tr::playlist_import_item_failed(M3uSource::NAME, &name, error.clone()),
                    );
                    failed_names.push(name);
                    first_error.get_or_insert(error);
                }
            }
        }
        out.status_text = match first_error {
            Some(error) if out.imported == 0 => match picked {
                1 => tr::playlist_import_one_failed(M3uSource::NAME, error),
                _ => tr::playlist_import_many_failed(error),
            }
            .render(),
            _ => status_text(&out, picked, only_name.as_deref(), &failed_names),
        };
        Ok(out)
    }

    /// The conflict dialog's "Use M3U's": imports the entries of `req.path`
    /// again, taking the file's values over the tracks' own.
    pub(crate) fn apply_m3u_track_data(
        &self,
        req: &crate::models::ApplyExternalTrackDataRequest,
    ) -> BackendResult<crate::models::ApplyExternalTrackDataData> {
        let Some(path) = req.path.as_deref() else {
            return Err(BackendError::Internal(
                "M3U conflict apply without a file".into(),
            ));
        };
        let (raw, _skipped) = read_playlist(Path::new(path))?;
        let tracks: Vec<M3uTrack> = expand_entries(raw)?
            .into_iter()
            .filter(|entry| !is_playlist_file(Path::new(&entry.path)))
            .map(|entry| track_of(&entry))
            .collect();
        self.reimport_external_tracks(M3uSource, &tracks, req)
    }

    /// One M3U: its entries, imported through the shared playlist import. A
    /// folder entry stands for the playlist files it holds, each imported as
    /// its own playlist; `seen` keeps a file from being imported twice.
    fn import_one_m3u(
        &self,
        path: &Path,
        name: &str,
        seen: &mut HashSet<PathBuf>,
    ) -> BackendResult<ImportM3uPlaylistsData> {
        let (raw, skipped) = read_playlist(path)?;
        let entries = expand_entries(raw)?;
        let mut warnings = Vec::new();
        let mut tracks = Vec::with_capacity(entries.len());
        let mut entry_ids = Vec::with_capacity(entries.len());
        let mut nested = Vec::new();
        for entry in entries {
            let entry_path = PathBuf::from(&entry.path);
            if is_playlist_file(&entry_path) {
                if seen.insert(entry_path.clone()) {
                    nested.push(entry_path);
                }
                continue;
            }
            if tracks.len() >= MAX_PLAYLIST_ENTRIES {
                warnings.push(M3uSource::log(
                    Level::Warn,
                    "capped",
                    &tr::playlist_import_m3u_capped(MAX_PLAYLIST_ENTRIES),
                ));
                break;
            }
            entry_ids.push(entry_path);
            tracks.push(track_of(&entry));
        }
        // A file that only names folders and playlists makes no playlist of
        // its own.
        let mut data = ImportM3uPlaylistsData::default();
        if !entry_ids.is_empty() {
            let req = ImportExternalPlaylistRequest {
                path: Some(path.to_string_lossy().into_owned()),
                kind: ExternalPlaylistKind::Playlist,
                id: path.to_string_lossy().into_owned(),
            };
            let imported =
                self.import_external_playlist(M3uSource, &req, name, &[], &entry_ids, tracks)?;
            data.imported = 1;
            data.added = imported.added;
            data.skipped = imported.skipped;
            data.playlist_ids.push(imported.playlist_id);
            warnings.extend(imported.warnings);
        }
        data.skipped += skipped;
        data.warnings = warnings;

        // The playlists a folder entry stood for. One that fails is counted
        // and logged; the rest still import.
        for nested_path in nested {
            let nested_name = playlist_name(&nested_path);
            match self.import_one_m3u(&nested_path, &nested_name, seen) {
                Ok(mut child) => {
                    data.imported += child.imported;
                    data.playlist_ids.append(&mut child.playlist_ids);
                    data.added += child.added;
                    data.skipped += child.skipped;
                    data.failed += child.failed;
                    data.warnings.append(&mut child.warnings);
                }
                Err(err) => {
                    data.failed += 1;
                    let error = err.render();
                    logging::log_text(
                        Level::Error,
                        "playlist-import",
                        "playlist_import.m3u.failed",
                        &tr::playlist_import_item_failed(
                            M3uSource::NAME,
                            &nested_name,
                            error.clone(),
                        ),
                    );
                    data.warnings.push(M3uSource::log(
                        Level::Warn,
                        "failed",
                        &tr::playlist_import_item_failed(M3uSource::NAME, &nested_name, error),
                    ));
                }
            }
        }
        Ok(data)
    }
}

/// A picked file's playlist name: its file stem, "Mix 01" for "Mix 01.m3u".
fn playlist_name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    // ".m3u" is the whole name of a file called ".m3u".
    let stem = stem
        .strip_suffix(".m3u8")
        .or_else(|| stem.strip_suffix(".m3u"))
        .unwrap_or(&stem);
    non_blank(stem)
        .map(str::to_string)
        .unwrap_or_else(|| M3uSource::NAME.to_string())
}

/// The status line over the whole import: each file's outcome, the totals,
/// the skipped entries and the failed files.
fn status_text(
    out: &ImportM3uPlaylistsData,
    picked: usize,
    only_name: Option<&str>,
    failed_names: &[String],
) -> String {
    let mut text = match (picked, only_name) {
        (1, Some(name)) => tr::playlist_import_one_imported(name, out.added).render(),
        _ => tr::playlist_import_many(out.imported, picked, out.added).render(),
    };
    if out.skipped > 0 {
        text.push_str(" | ");
        text.push_str(&tr::playlist_import_skipped(out.skipped).render());
    }
    if !failed_names.is_empty() {
        text.push_str(" | ");
        text.push_str(
            &tr::playlist_import_failed_lists(failed_names.len(), failed_names.join(", ")).render(),
        );
    }
    text
}

/// The `#EXTINF` title of an entry, or the name the file path gives it.
fn track_of(entry: &RawEntry) -> M3uTrack {
    let path = PathBuf::from(&entry.path);
    // A file that can't be read is still listed: the importer reports it as
    // missing or unsupported rather than the entry vanishing silently.
    let scanned = scan_audio_file(&path).ok();
    let stem = || {
        non_blank(&path.file_stem().unwrap_or_default().to_string_lossy())
            .map(str::to_string)
            .unwrap_or_default()
    };
    let stem = stem();
    // The list's title beats the scanner's fallback from the file name; a
    // real title tag beats both.
    let tagged = scanned
        .as_ref()
        .and_then(|scanned| non_blank(&scanned.title).map(str::to_string));
    M3uTrack {
        title: match tagged {
            Some(title) if title != stem => title,
            _ => entry.title.clone().unwrap_or(stem),
        },
        artist: scanned
            .as_ref()
            .map(|s| s.artist.clone())
            .unwrap_or_default(),
        album: scanned
            .as_ref()
            .and_then(|s| s.album.clone())
            .unwrap_or_default(),
        genre: scanned.as_ref().and_then(|s| s.genre.clone()),
        key: scanned.as_ref().and_then(|s| s.tonality.clone()),
        sample_rate: scanned.as_ref().and_then(|s| s.sample_rate_hz),
        path,
    }
}

/// The entries of a picked file, with folder entries replaced by the M3Us
/// they hold.
fn expand_entries(raw: Vec<RawEntry>) -> BackendResult<Vec<RawEntry>> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let entry_path = PathBuf::from(&entry.path);
        if entry_path.is_dir() {
            for found in playlist_files_in(&entry_path)? {
                out.push(RawEntry {
                    path: found.to_string_lossy().into_owned(),
                    title: None,
                });
            }
        } else {
            out.push(entry);
        }
    }
    Ok(out)
}

/// The M3U files in `folder`, three levels deep, each once.
fn playlist_files_in(folder: &Path) -> BackendResult<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::from([(folder.to_path_buf(), 0)]);
    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < MAX_FOLDER_DEPTH {
                    queue.push_back((path, depth + 1));
                }
            } else if is_playlist_file(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn is_playlist_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PLAYLIST_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// An M3U's entry lines: `#` lines are comments, a blank line is skipped, a
/// UTF-8 BOM is dropped. A file that is not valid UTF-8 is Windows-1252.
fn read_playlist(path: &Path) -> BackendResult<(Vec<RawEntry>, usize)> {
    let bytes = std::fs::read(path)?;
    let text = decode(&bytes);
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let mut entries = Vec::new();
    let mut dropped = 0;
    let mut pending_title = None;
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            // "length,title": the title is after the first comma.
            pending_title = rest
                .split_once(',')
                .map(|(_, title)| title.trim())
                .filter(|title| !title.is_empty())
                .map(str::to_string);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        match resolve_entry(dir, line) {
            Some(resolved) => entries.push(RawEntry {
                path: resolved.to_string_lossy().into_owned(),
                title: pending_title.take(),
            }),
            // A URL or a path with no meaning here: reported as skipped.
            None => dropped += 1,
        }
        pending_title = None;
    }
    Ok((entries, dropped))
}

fn decode(bytes: &[u8]) -> String {
    // The BOM goes before decoding: as Windows-1252 it would read as "ï»¿".
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let (text, _, _) = encoding_rs::UTF_8.decode(bytes);
    if text.contains('\u{fffd}') {
        let (fallback, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
        return fallback.into_owned();
    }
    text.into_owned()
}

/// An entry path against the M3U's folder; `None` for an entry the library
/// can't place (a URL, a drive-less Windows path).
fn resolve_entry(dir: &Path, entry: &str) -> Option<PathBuf> {
    let entry = entry.trim().trim_matches('"');
    if entry.is_empty() || entry.contains("://") {
        return None;
    }
    let path = Path::new(entry);
    if path.is_absolute() {
        return Some(normalize(path));
    }
    // A Windows path on another drive ("D:\Music\a.mp3") has no meaning here.
    if path.components().next().is_some_and(|first| {
        matches!(first, Component::Prefix(_)) || matches!(first, Component::RootDir)
    }) {
        return Some(normalize(path));
    }
    Some(normalize(&dir.join(path)))
}

/// `dir/a/../b` as `dir/b`: the paths are shown to the user as they are.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component);
                }
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// A file with `text` as its bytes.
    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).expect("write file");
        path
    }

    fn read(path: &Path) -> (Vec<RawEntry>, usize) {
        read_playlist(path).expect("read playlist")
    }

    #[test]
    fn reads_entries_and_takes_the_extinf_title() {
        let dir = tempdir().expect("dir");
        let file = write(
            dir.path(),
            "a.m3u",
            b"#EXTM3U\n#EXTINF:123,Some Title\nx.mp3\n",
        );

        let (entries, dropped) = read(&file);

        assert_eq!(dropped, 0);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title.as_deref(), Some("Some Title"));
        assert_eq!(entries[0].path, dir.path().join("x.mp3").to_string_lossy());
    }

    #[test]
    fn skips_comment_and_blank_lines_and_counts_urls_as_dropped() {
        let dir = tempdir().expect("dir");
        let file = write(
            dir.path(),
            "a.m3u",
            b"#EXTM3U\n\n# a comment\n#EXTGRP:House\nhttp://example.com/a.mp3\nx.mp3\n",
        );

        let (entries, dropped) = read(&file);

        assert_eq!(dropped, 1);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, None);
    }

    #[test]
    fn a_title_does_not_carry_over_to_the_next_entry() {
        let dir = tempdir().expect("dir");
        let file = write(dir.path(), "a.m3u", b"#EXTINF:1,One\nx.mp3\ny.mp3\n");

        let (entries, _) = read(&file);

        assert_eq!(entries[0].title.as_deref(), Some("One"));
        assert_eq!(entries[1].title, None);
    }

    #[test]
    fn keeps_absolute_paths_and_resolves_relative_ones() {
        let dir = tempdir().expect("dir");
        let file = write(dir.path(), "a.m3u", b"/music/a.mp3\nsub/b.mp3\n");

        let (entries, _) = read(&file);

        assert_eq!(entries[0].path, "/music/a.mp3");
        assert_eq!(
            entries[1].path,
            dir.path().join("sub/b.mp3").to_string_lossy()
        );
    }

    #[test]
    fn reads_windows_1252_bytes_and_drops_a_utf8_bom() {
        let dir = tempdir().expect("dir");
        let mut bytes = b"\xef\xbb\xbf#EXTM3U\n#EXTINF:1,Caf\xe9\n".to_vec();
        bytes.extend_from_slice(b"x.mp3\n");
        let file = write(dir.path(), "a.m3u", &bytes);

        let (entries, _) = read(&file);

        assert_eq!(entries[0].title.as_deref(), Some("Café"));
    }

    #[test]
    fn normalize_shortens_dot_dot_segments() {
        let path = Path::new("/a/b/../c/./d.mp3");

        assert_eq!(normalize(path), PathBuf::from("/a/c/d.mp3"));
    }

    #[test]
    fn a_playlist_name_is_its_file_stem() {
        assert_eq!(playlist_name(Path::new("/x/My Set.m3u8")), "My Set");
        assert_eq!(playlist_name(Path::new("/x/.m3u")), "M3U");
    }

    #[test]
    fn recognizes_the_playlist_extensions_in_any_case() {
        assert!(is_playlist_file(Path::new("a.m3u")));
        assert!(is_playlist_file(Path::new("a.M3U8")));
        assert!(!is_playlist_file(Path::new("a.mp3")));
    }
}
