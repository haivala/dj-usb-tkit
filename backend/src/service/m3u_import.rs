//! Playlist import from M3U/M3U8 files.
//!
//! The user picks one or more `.m3u`/`.m3u8` files, or a folder to take them
//! from (recursively). Each file becomes a local playlist, and its entries
//! are indexed the way a folder scan indexes them — the same storage, the
//! same fields — so files that are missing or unsupported are skipped and
//! reported the same way.
//!
//! What is read: the entry lines (one path each, `#EXTINF` and the other `#`
//! lines are comments, a UTF-8 BOM is dropped, a file that is not valid UTF-8
//! is read as Windows-1252). What is not read: `#EXTINF`'s length, `#EXTGRP`,
//! `#PLAYLIST`, the `#EXTVLCOPT` family. URL entries are skipped.
//!
//! An entry that is a folder stands for every M3U in it, three levels deep.
//! Relative entries resolve against the M3U's own folder. A path listed twice
//! is placed twice: a playlist holds entries, not a set of tracks.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use rusqlite::OptionalExtension;

use super::library::{ImportedFileCopies, store_scanned_track};
use super::now;
use super::playlists::{
    external_playlist_key, no_importable_tracks_error, save_imported_playlist,
    without_tracks_never_on_usb,
};
use crate::error::{BackendError, BackendResult};
use crate::i18n::{Text, tr};
use crate::logging::{self, Level};
use crate::models::{
    ExternalPlaylistKind, ImportM3uPlaylistsData, ImportM3uPlaylistsRequest,
    ReloadPlaylistFromFileRequest, WarningEntry,
};
use crate::scanner::{ScannedTrack, file_time_secs, is_library_audio_file, scan_audio_file};
use crate::utils::non_blank;

/// The `playlists.import_source` library name of an import.
const M3U_LIBRARY: &str = "m3u";
/// The M3U's entries: one path each, `#` lines are comments.
const PLAYLIST_EXTENSIONS: [&str; 2] = ["m3u", "m3u8"];
/// The most playlist entries one M3U contributes, repeats included, matching
/// rekordbox; the rest are dropped with a warning.
const MAX_PLAYLIST_ENTRIES: usize = 9_999;
/// How many folder levels below a picked folder the M3Us are looked for.
const MAX_FOLDER_DEPTH: usize = 3;
/// The M3U import's name, for a file whose stem is blank.
const M3U_NAME: &str = "M3U";
/// The Event Log's source of the import's entries, and the prefix of their
/// codes.
const LOG_SOURCE: &str = "scan-m3u";
const CODE_PREFIX: &str = "scan.m3u";
/// The flag a stored track gets, so a folder scan that no longer sees the
/// file keeps it (`super::library::remove_gone_tracks`).
const SOURCE_FLAG: &str = "m3u_source";

/// An Event Log entry of the M3U import: `code` under the `scan.m3u` prefix.
fn m3u_log(level: Level, code: &str, text: &Text) -> WarningEntry {
    logging::log_text(
        level,
        LOG_SOURCE,
        &format!("{}.{}", CODE_PREFIX, code),
        text,
    )
}

/// Marks a stored track as from the M3U import. A track a byte-identical
/// copy stands in for is already flagged ([`ImportedFileCopies::kept_track_for`]).
fn mark_m3u_source(conn: &rusqlite::Connection, track_id: &str) -> BackendResult<()> {
    conn.execute(
        "UPDATE tracks SET m3u_source = 1 WHERE id = ?1",
        rusqlite::params![track_id],
    )?;
    Ok(())
}

/// The modified time of `path` in seconds since the epoch, or `None` when
/// the file can't be stat'd or its time read (a missing file, an
/// unreachable share).
fn file_mtime_secs(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| file_time_secs(Ok(t)))
}

/// Records the modified time of the M3U file an import just stored, so a
/// later read can tell whether the file changed since the import (issue 25).
/// A file that can't be stat'd leaves the column NULL; the lazy baseline
/// heals it.
fn record_m3u_mtime(
    conn: &rusqlite::Connection,
    path: &Path,
    playlist_id: &str,
) -> BackendResult<()> {
    if let Some(mtime) = file_mtime_secs(path) {
        conn.execute(
            "UPDATE playlists SET import_source_mtime = ?1 WHERE id = ?2",
            rusqlite::params![mtime, playlist_id],
        )?;
    }
    Ok(())
}

/// Lazily baselines the source file's modified time for a playlist whose
/// `import_source_mtime` is still unset — one the startup migration could
/// not do because the file was missing or the share was offline then. Once
/// the file exists, the first read records its current time, so the
/// update-from-file button (issue 25) has a baseline to compare against. A
/// playlist that isn't from a file, or whose file is still missing, is left
/// alone.
pub(super) fn baseline_m3u_mtime_if_unset(
    conn: &rusqlite::Connection,
    playlist_id: &str,
) -> BackendResult<()> {
    let Some((Some(import_source), None)) = conn
        .query_row(
            "SELECT import_source, import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(());
    };
    let Some((_, path)) =
        super::export_library_counts::parse_import_source(&import_source, M3U_LIBRARY)
    else {
        return Ok(());
    };
    let Some(mtime) = file_mtime_secs(Path::new(path)) else {
        return Ok(());
    };
    conn.execute(
        "UPDATE playlists SET import_source_mtime = ?1 WHERE id = ?2",
        rusqlite::params![mtime, playlist_id],
    )?;
    Ok(())
}

/// The Update playlist button's tooltip for the open playlist: whether its
/// source file changed since the import, still matches it, or is gone. The
/// stored time is already baselined — `get_playlist_tracks` calls
/// [`baseline_m3u_mtime_if_unset`] before reading tracks — so a playlist whose
/// file was missing at import and is present now reads as matching. A
/// playlist that isn't from an M3U file has no tooltip; the button is hidden
/// for it.
pub(crate) fn update_source_tooltip(
    conn: &rusqlite::Connection,
    playlist_id: &str,
) -> BackendResult<String> {
    let Some((Some(import_source), stored_mtime)) = conn
        .query_row(
            "SELECT import_source, import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(String::new());
    };
    let Some((_, path)) =
        super::export_library_counts::parse_import_source(&import_source, M3U_LIBRARY)
    else {
        return Ok(String::new());
    };
    Ok(match file_mtime_secs(Path::new(path)) {
        None => tr::playlist_update_tooltip_file_gone().render(),
        Some(current) if stored_mtime == Some(current) => {
            tr::playlist_update_tooltip_matches().render()
        }
        Some(_) => tr::playlist_update_tooltip_changed().render(),
    })
}

/// The `#EXTINF` title rule, applied to what the file's own scan says: a
/// real title tag wins; `#EXTINF` names a file the tags don't; a file with
/// neither keeps the name its path gives it.
fn apply_extinf_title(item: &mut ScannedTrack, extinf: Option<&str>) {
    let stem = non_blank(
        &Path::new(&item.path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy(),
    )
    .map(str::to_string)
    .unwrap_or_default();
    let tagged = non_blank(&item.title).map(str::to_string);
    item.title = match tagged {
        Some(title) if title != stem => title,
        _ => extinf.map(str::to_string).unwrap_or(stem),
    };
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
                    &tr::playlist_import_item_failed(M3U_NAME, &name, error.clone()),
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
                        &tr::playlist_import_item_failed(M3U_NAME, &name, error.clone()),
                    );
                    failed_names.push(name);
                    first_error.get_or_insert(error);
                }
            }
        }
        out.status_text = match first_error {
            Some(error) if out.imported == 0 => match picked {
                1 => tr::playlist_import_one_failed(M3U_NAME, error),
                _ => tr::playlist_import_many_failed(error),
            }
            .render(),
            _ => status_text(&out, picked, only_name.as_deref(), &failed_names),
        };
        Ok(out)
    }

    /// Updates one playlist from the M3U file it was imported from: the
    /// file's entries replace the playlist's tracks and order, and the
    /// playlist keeps its name and place. Only a playlist the import made
    /// from a file can be updated this way. A file that is gone, or nothing
    /// in it that can be imported, fails the update and leaves the playlist
    /// as it was, the way the import fails a file.
    pub fn reload_playlist_from_file(
        &self,
        req: ReloadPlaylistFromFileRequest,
    ) -> BackendResult<ImportM3uPlaylistsData> {
        let (name, import_source) = self
            .db
            .connect()?
            .query_row(
                "SELECT name, import_source FROM playlists WHERE id = ?1",
                rusqlite::params![req.playlist_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .ok_or_else(|| {
                BackendError::NotFound(tr::error_playlist_not_found(&req.playlist_id))
            })?;
        let Some((ExternalPlaylistKind::Playlist, path)) =
            import_source.as_deref().and_then(|source| {
                super::export_library_counts::parse_import_source(source, M3U_LIBRARY)
            })
        else {
            return Err(BackendError::Validation(tr::playlist_update_not_from_file()));
        };
        let mut seen = HashSet::new();
        let mut out = match self.import_one_m3u(Path::new(path), &name, &mut seen) {
            Ok(out) => out,
            Err(err) => {
                // The file is gone, or nothing in it can be imported: the
                // playlist stays as it was, and the status says why, the
                // way the import reports a failed file.
                return Ok(ImportM3uPlaylistsData {
                    failed: 1,
                    status_text: tr::playlist_update_file_failed(err.render()).render(),
                    ..Default::default()
                });
            }
        };
        // The playlist is already there: the status says it was updated, and
        // names the entries that dropped out.
        out.status_text = tr::playlist_import_one_updated(&name, out.added).render();
        if out.skipped > 0 {
            out.status_text.push_str(" | ");
            out.status_text
                .push_str(&tr::playlist_import_skipped(out.skipped).render());
        }
        Ok(out)
    }

    /// One M3U: its entries, indexed the way a folder scan indexes them and
    /// saved as a playlist. A folder entry stands for the playlist files it
    /// holds, each imported as its own playlist; `seen` keeps a file from
    /// being imported twice.
    fn import_one_m3u(
        &self,
        path: &Path,
        name: &str,
        seen: &mut HashSet<PathBuf>,
    ) -> BackendResult<ImportM3uPlaylistsData> {
        let (raw, skipped) = read_playlist(path)?;
        let entries = expand_entries(raw)?;
        let mut warnings = Vec::new();
        // The entries that name a readable audio file, in the file's order:
        // what the import stores, and what the playlist is saved from.
        let mut scanned: Vec<ScannedTrack> = Vec::new();
        // Entries whose file can't be read, reported one by one.
        let mut not_found: Vec<PathBuf> = Vec::new();
        // Entries that are not a library audio file at all.
        let mut unsupported = 0;
        // The entries that name a file, the playlist's own track count.
        let mut track_entries = 0;
        let mut nested = Vec::new();
        for entry in entries {
            let entry_path = PathBuf::from(&entry.path);
            if is_playlist_file(&entry_path) {
                if seen.insert(entry_path.clone()) {
                    nested.push(entry_path);
                }
                continue;
            }
            if track_entries >= MAX_PLAYLIST_ENTRIES {
                warnings.push(m3u_log(
                    Level::Warn,
                    "capped",
                    &tr::playlist_import_m3u_capped(MAX_PLAYLIST_ENTRIES),
                ));
                break;
            }
            track_entries += 1;
            // A file that can't be read is skipped and reported, as the
            // import reports any missing file.
            let Ok(mut item) = scan_audio_file(&entry_path) else {
                not_found.push(entry_path);
                continue;
            };
            if !is_library_audio_file(&entry_path) {
                unsupported += 1;
                continue;
            }
            apply_extinf_title(&mut item, entry.title.as_deref());
            scanned.push(item);
        }
        // A file that only names folders and playlists makes no playlist of
        // its own.
        let mut data = ImportM3uPlaylistsData::default();
        if track_entries > 0 {
            if scanned.is_empty() {
                // Every entry was skipped: the playlist is not created, and
                // the import fails the way it fails when none of the entries
                // is in the library.
                return Err(no_importable_tracks_error(name, track_entries));
            }
            let mut db_conn = self.db.connect()?;
            let tx = db_conn.transaction()?;
            // The tracks the library already holds, by path: a listed file
            // with a track of its own is updated from the file, not copied
            // around.
            let mut existing: HashMap<String, String> = HashMap::new();
            {
                let mut stmt = tx.prepare("SELECT file_path, id FROM tracks")?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (file_path, id) = row?;
                    existing.insert(file_path, id);
                }
            }
            // Byte-identical copies stand in for the track they match, so an
            // import never adds a duplicate.
            let mut copies = ImportedFileCopies::new(LOG_SOURCE, SOURCE_FLAG);
            let now = now();
            let mut local_ids: Vec<String> = Vec::new();
            for item in scanned {
                let known = existing.contains_key(&item.path);
                if !known && let Some(kept_id) = copies.kept_track_for(&tx, &item.path)? {
                    local_ids.push(kept_id);
                    continue;
                }
                // Stored the way a folder scan stores the same file: the
                // track already at that path, the track whose recorded copy
                // it is, else a new track.
                let track_id = store_scanned_track(&tx, &item, &now)?;
                if known {
                    copies.met(&item.path);
                } else {
                    copies.added(&item.path);
                    existing.insert(item.path.clone(), track_id.clone());
                }
                mark_m3u_source(&tx, &track_id)?;
                local_ids.push(track_id);
            }
            // A track merged into an identical copy's is placed as that
            // track; a track the playlist names twice stays placed twice.
            let merged = copies.merge(&tx, &self.db.data_dir())?;
            let local_ids: Vec<String> = local_ids
                .into_iter()
                .map(|id| merged.get(&id).cloned().unwrap_or(id))
                .collect();
            // Tracks a player can't play stay in the library; the playlist
            // doesn't take them.
            let (local_ids, never_on_usb) = without_tracks_never_on_usb(&tx, local_ids)?;
            if local_ids.is_empty() {
                // Dropping `tx` rolls the partial stores back too.
                return Err(no_importable_tracks_error(name, track_entries));
            }
            let key = external_playlist_key(
                M3U_LIBRARY,
                ExternalPlaylistKind::Playlist,
                &path.to_string_lossy(),
            );
            let (playlist, _updated) = save_imported_playlist(&tx, &key, name, &[], &local_ids)?;
            record_m3u_mtime(&tx, path, &playlist.id)?;
            tx.commit()?;
            data.imported = 1;
            data.added = local_ids.len();
            data.skipped = track_entries - local_ids.len();
            data.playlist_ids.push(playlist.id);
            for missing in not_found {
                warnings.push(m3u_log(
                    Level::Warn,
                    "file-not-found",
                    &tr::scan_warning_track_file_not_found(missing.to_string_lossy()),
                ));
            }
            if unsupported > 0 {
                warnings.push(m3u_log(
                    Level::Info,
                    "unsupported-skipped",
                    &tr::scan_note_unsupported_skipped(unsupported),
                ));
            }
            if never_on_usb > 0 {
                warnings.push(m3u_log(
                    Level::Warn,
                    "playlist-tracks-unplayable",
                    &tr::scan_warning_playlist_tracks_unplayable(never_on_usb, name),
                ));
            }
            warnings.append(&mut copies.warnings);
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
                        &tr::playlist_import_item_failed(M3U_NAME, &nested_name, error.clone()),
                    );
                    data.warnings.push(m3u_log(
                        Level::Warn,
                        "failed",
                        &tr::playlist_import_item_failed(M3U_NAME, &nested_name, error),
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
        .unwrap_or_else(|| M3U_NAME.to_string())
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
        assert_eq!(playlist_name(Path::new("/x/.m3u")), M3U_NAME);
    }

    #[test]
    fn recognizes_the_playlist_extensions_in_any_case() {
        assert!(is_playlist_file(Path::new("a.m3u")));
        assert!(is_playlist_file(Path::new("a.M3U8")));
        assert!(!is_playlist_file(Path::new("a.mp3")));
    }
}
