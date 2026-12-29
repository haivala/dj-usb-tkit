//! The other places a track's file is found. A track is its audio, not one
//! path: `tracks.file_path` is where the library keeps it, and each
//! byte-identical copy the folder scan or a library import met elsewhere is a
//! row of `track_file_copies` pointing at the same track. The copies share the
//! track's analysis, cues, edits and playlist places.
//!
//! When the track's own file goes (its source folder removed, the file
//! deleted or moved), a copy takes its place ([`promote_copy`]): the track
//! keeps its id and everything on it, only its path changes. A copy is only
//! trusted while its bytes are the ones compared: its size and modification
//! time tell a scan it is unchanged without reading it, and its content hash
//! is checked again before it takes the track's place.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use super::library::browse_path_matches_root;
use super::source_roots::{relative_path_under_source_root, relocated_source_path};
use super::track_matching::file_content_hash;
use crate::error::BackendResult;

/// Which imported libraries list a copy's path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct CopyOrigin {
    pub rekordbox: bool,
    pub mixxx: bool,
    pub m3u: bool,
}

impl CopyOrigin {
    /// The origin of a path a library import met: `source_flag` is the
    /// library's `tracks` flag column, which the copies table shares.
    pub(super) fn of_library(source_flag: &str) -> Self {
        Self {
            rekordbox: source_flag == "rekordbox_db_source",
            mixxx: source_flag == "mixxx_db_source",
            m3u: source_flag == "m3u_source",
        }
    }

    fn any(self) -> bool {
        self.rekordbox || self.mixxx || self.m3u
    }
}

/// A file's size and modification time, as the scan stores them.
pub(super) fn file_stamp(path: &str) -> Option<(i64, Option<i64>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((
        i64::try_from(meta.len()).ok()?,
        crate::scanner::file_time_secs(meta.modified()),
    ))
}

/// Whether `a` and `b` name the same file on disk, whatever their spelling.
///
/// On a case-insensitive filesystem (Windows, macOS) or through a symlink,
/// two paths can name one file while comparing unequal as strings. A missing
/// or unreadable path is not the same file.
pub(super) fn same_file_on_disk(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) else {
        return false;
    };
    a == b
}

/// `path` with its file name spelled as the directory entry is, keeping the
/// parent path as given. On a case-insensitive filesystem this turns a path
/// from an M3U or library into the spelling the folder holds. A path whose
/// parent cannot be listed, or whose name has no case-insensitive entry, is
/// returned unchanged.
pub(super) fn on_disk_spelling(path: &str) -> String {
    let target = Path::new(path);
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return path.to_string();
    };
    if parent.as_os_str().is_empty() {
        return path.to_string();
    }
    let Ok(target_canon) = std::fs::canonicalize(target) else {
        return path.to_string();
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return path.to_string();
    };
    let name = name.to_string_lossy();
    let wanted = name.to_lowercase();
    for entry in entries.flatten() {
        let entry_name = entry.file_name();
        let entry_str = entry_name.to_string_lossy();
        if entry_str == name {
            return path.to_string();
        }
        if entry_str.to_lowercase() != wanted {
            continue;
        }
        if std::fs::canonicalize(entry.path()).is_ok_and(|canon| canon == target_canon) {
            return parent.join(entry_name).to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

/// Whether another track already owns `path` as its own file.
pub(super) fn path_owned_by_other_track(
    conn: &Connection,
    path: &str,
    track_id: &str,
) -> BackendResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tracks WHERE file_path = ?1 AND id <> ?2)",
        params![path, track_id],
        |row| row.get(0),
    )?)
}

/// Moves a track's own path to `new_path` (its file stamp with it), unless
/// another track already owns that spelling. Returns whether it moved.
pub(super) fn update_track_path(
    conn: &Connection,
    track_id: &str,
    new_path: &str,
) -> BackendResult<bool> {
    let current: Option<String> = conn
        .query_row(
            "SELECT file_path FROM tracks WHERE id = ?1",
            params![track_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        return Ok(false);
    };
    if current == new_path || path_owned_by_other_track(conn, new_path, track_id)? {
        return Ok(false);
    }
    let (size, modified) = file_stamp(new_path).unzip();
    conn.execute(
        "UPDATE tracks SET file_path = ?2, file_size_bytes = ?3,
                file_modified_at = ?4, updated_at = ?5
         WHERE id = ?1",
        params![track_id, new_path, size, modified, super::now()],
    )?;
    Ok(true)
}

/// Records `path` as a copy of `track_id`'s file. `hash` is the content hash
/// taken while comparing (read now when `None`). A path a library lists keeps
/// that library's flag. Returns false, recording nothing, when the file
/// can't be read or the path is a track's own.
pub(super) fn record_copy(
    conn: &Connection,
    path: &str,
    track_id: &str,
    hash: Option<String>,
    origin: CopyOrigin,
) -> BackendResult<bool> {
    let Some((size, modified)) = file_stamp(path) else {
        return Ok(false);
    };
    let is_track_path: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tracks WHERE file_path = ?1)",
        params![path],
        |row| row.get(0),
    )?;
    if is_track_path {
        return Ok(false);
    }
    let track_path: Option<String> = conn
        .query_row(
            "SELECT file_path FROM tracks WHERE id = ?1",
            params![track_id],
            |row| row.get(0),
        )
        .optional()?;
    if track_path.is_some_and(|track_path| same_file_on_disk(path, &track_path)) {
        return Ok(false);
    }
    let Some(hash) = hash.or_else(|| file_content_hash(Path::new(path))) else {
        return Ok(false);
    };
    conn.execute(
        "INSERT INTO track_file_copies (
           file_path, track_id, file_size_bytes, file_modified_at, content_hash,
           rekordbox_db_source, mixxx_db_source, m3u_source, found_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(file_path) DO UPDATE SET
           track_id = excluded.track_id,
           file_size_bytes = excluded.file_size_bytes,
           file_modified_at = excluded.file_modified_at,
           content_hash = excluded.content_hash,
           rekordbox_db_source = MAX(rekordbox_db_source, excluded.rekordbox_db_source),
           mixxx_db_source = MAX(mixxx_db_source, excluded.mixxx_db_source),
           m3u_source = MAX(m3u_source, excluded.m3u_source)",
        params![
            path,
            track_id,
            size,
            modified,
            hash,
            origin.rekordbox,
            origin.mixxx,
            origin.m3u,
            super::now()
        ],
    )?;
    Ok(true)
}

/// Marks a recorded copy as listed by a library.
pub(super) fn mark_copy_origin(
    conn: &Connection,
    path: &str,
    origin: CopyOrigin,
) -> BackendResult<()> {
    if origin.any() {
        conn.execute(
            "UPDATE track_file_copies
             SET rekordbox_db_source = MAX(rekordbox_db_source, ?2),
                 mixxx_db_source = MAX(mixxx_db_source, ?3),
                 m3u_source = MAX(m3u_source, ?4)
             WHERE file_path = ?1",
            params![path, origin.rekordbox, origin.mixxx, origin.m3u],
        )?;
    }
    Ok(())
}

/// A recorded copy, as a scan or a listing checks it.
#[derive(Debug, Clone)]
pub(super) struct KnownCopy {
    /// The track's own path.
    pub track_path: String,
    pub track_rowid: i64,
    size: i64,
    modified: Option<i64>,
    /// The hash of the bytes compared: a scan that knows it need not read
    /// the file again while its stamp is unchanged.
    pub content_hash: String,
    pub origin: CopyOrigin,
}

impl KnownCopy {
    /// Whether the file still has the size and modification time it was
    /// compared at.
    pub(super) fn unchanged(&self, size: Option<i64>, modified: Option<i64>) -> bool {
        size == Some(self.size) && modified == self.modified
    }
}

/// Every recorded copy, by its path.
#[derive(Debug, Default)]
pub(super) struct KnownCopies(HashMap<String, KnownCopy>);

impl KnownCopies {
    pub(super) fn load(conn: &Connection) -> BackendResult<Self> {
        let mut stmt = conn.prepare(
            "SELECT c.file_path, t.file_path, t.rowid, c.file_size_bytes,
                    c.file_modified_at, c.content_hash,
                    c.rekordbox_db_source, c.mixxx_db_source, c.m3u_source
             FROM track_file_copies c JOIN tracks t ON t.id = c.track_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                KnownCopy {
                    track_path: row.get(1)?,
                    track_rowid: row.get(2)?,
                    size: row.get(3)?,
                    modified: row.get(4)?,
                    content_hash: row.get(5)?,
                    origin: CopyOrigin {
                        rekordbox: row.get(6)?,
                        mixxx: row.get(7)?,
                        m3u: row.get(8)?,
                    },
                },
            ))
        })?;
        Ok(Self(rows.collect::<Result<_, _>>()?))
    }

    pub(super) fn get(&self, path: &str) -> Option<&KnownCopy> {
        self.0.get(path)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&String, &KnownCopy)> {
        self.0.iter()
    }
}

/// The track a recorded copy at `path` belongs to, when the file there is
/// unchanged since it was compared; a changed or missing file's row is
/// dropped (the file is then handled as a new one).
pub(super) fn copy_track_id(conn: &Connection, path: &str) -> BackendResult<Option<String>> {
    let row = conn
        .query_row(
            "SELECT track_id, file_size_bytes, file_modified_at
             FROM track_file_copies WHERE file_path = ?1",
            params![path],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((track_id, size, modified)) = row else {
        return Ok(None);
    };
    if file_stamp(path) == Some((size, modified)) {
        let track_path: Option<String> = conn
            .query_row(
                "SELECT file_path FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(track_path) = track_path
            && same_file_on_disk(path, &track_path)
        {
            forget_copy(conn, path)?;
            let spelling = on_disk_spelling(&track_path);
            if spelling != track_path {
                update_track_path(conn, &track_id, &spelling)?;
            }
            return Ok(Some(track_id));
        }
        return Ok(Some(track_id));
    }
    forget_copy(conn, path)?;
    Ok(None)
}

/// The track a path belongs to: the track whose file it is, else the one it
/// is an unchanged copy of.
pub(super) fn track_for_path(conn: &Connection, path: &str) -> BackendResult<Option<String>> {
    let own = conn
        .query_row(
            "SELECT id FROM tracks WHERE file_path = ?1",
            params![path],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    match own {
        Some(id) => Ok(Some(id)),
        None => copy_track_id(conn, path),
    }
}

/// The recorded copies' paths of `track_id`.
pub(super) fn copy_paths(conn: &Connection, track_id: &str) -> BackendResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT file_path FROM track_file_copies WHERE track_id = ?1")?;
    let paths = stmt
        .query_map(params![track_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(paths)
}

/// Whether `path` is a recorded copy of `track_id`'s file.
pub(super) fn is_copy_of(conn: &Connection, path: &str, track_id: &str) -> BackendResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM track_file_copies WHERE file_path = ?1 AND track_id = ?2)",
        params![path, track_id],
        |row| row.get(0),
    )?)
}

pub(super) fn forget_copy(conn: &Connection, path: &str) -> BackendResult<()> {
    conn.execute(
        "DELETE FROM track_file_copies WHERE file_path = ?1",
        params![path],
    )?;
    Ok(())
}

/// Forgets the copies of a track whose own file changed: they are no longer
/// known to be the same bytes, and are compared again when next met.
pub(super) fn forget_track_copies(conn: &Connection, track_id: &str) -> BackendResult<()> {
    conn.execute(
        "DELETE FROM track_file_copies WHERE track_id = ?1",
        params![track_id],
    )?;
    Ok(())
}

/// A track folded into another (`merge_track_into`): its copies become the
/// other's.
pub(super) fn move_copies(conn: &Connection, from_id: &str, into_id: &str) -> BackendResult<()> {
    conn.execute(
        "UPDATE track_file_copies SET track_id = ?2 WHERE track_id = ?1",
        params![from_id, into_id],
    )?;
    Ok(())
}

/// Forgets the copies under `root` that `keep` doesn't keep: a source folder
/// removed, or files a scan of the folder no longer found.
pub(super) fn forget_copies_under(
    conn: &Connection,
    root: &str,
    keep: impl Fn(&str) -> bool,
) -> BackendResult<()> {
    let paths = all_copy_paths(conn)?;
    for path in paths
        .iter()
        .filter(|path| browse_path_matches_root(path, root) && !keep(path))
    {
        forget_copy(conn, path)?;
    }
    Ok(())
}

/// The copies under `old_root`, spelled under `new_root` (one folder reached
/// two ways, see `respell_source_tracks`). A copy whose new spelling is
/// already a track's file or another copy is dropped.
pub(super) fn respell_copies(
    conn: &Connection,
    old_root: &str,
    new_root: &str,
) -> BackendResult<()> {
    for path in all_copy_paths(conn)? {
        let Some(relative) = relative_path_under_source_root(&path, old_root) else {
            continue;
        };
        let new_path = relocated_source_path(Path::new(new_root), &relative)
            .to_string_lossy()
            .to_string();
        if new_path == path {
            continue;
        }
        let taken: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE file_path = ?1)
                 OR EXISTS(SELECT 1 FROM track_file_copies WHERE file_path = ?1)",
            params![new_path],
            |row| row.get(0),
        )?;
        if taken {
            forget_copy(conn, &path)?;
        } else {
            conn.execute(
                "UPDATE track_file_copies SET file_path = ?2 WHERE file_path = ?1",
                params![path, new_path],
            )?;
        }
    }
    Ok(())
}

fn all_copy_paths(conn: &Connection) -> BackendResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT file_path FROM track_file_copies")?;
    let paths = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(paths)
}

/// Before `track_id` is deleted because its own file is gone from the
/// library: a copy takes its place, if one is there. The copies are tried in
/// a fixed order: under one of `source_roots` first, then one an imported
/// library lists, then by path. A copy that isn't on disk (its drive may be
/// unplugged) is passed over; one whose bytes changed since it was compared
/// is forgotten. Returns the new path, `None` when no copy could take over
/// (the caller deletes the track as before).
pub(super) fn promote_copy(
    conn: &Connection,
    track_id: &str,
    source_roots: &[String],
) -> BackendResult<Option<String>> {
    let mut stmt = conn.prepare(
        "SELECT file_path, content_hash, rekordbox_db_source, mixxx_db_source, m3u_source
         FROM track_file_copies WHERE track_id = ?1",
    )?;
    let mut copies = stmt
        .query_map(params![track_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                CopyOrigin {
                    rekordbox: row.get(2)?,
                    mixxx: row.get(3)?,
                    m3u: row.get(4)?,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    copies.sort_by_cached_key(|(path, _, origin)| {
        let in_folder = source_roots
            .iter()
            .any(|root| browse_path_matches_root(path, root));
        (!in_folder, !origin.any(), path.clone())
    });
    for (path, hash, _) in copies {
        if !Path::new(&path).is_file() {
            continue;
        }
        if file_content_hash(Path::new(&path)).as_deref() != Some(hash.as_str()) {
            forget_copy(conn, &path)?;
            continue;
        }
        let (size, modified) = file_stamp(&path).unzip();
        forget_copy(conn, &path)?;
        conn.execute(
            "UPDATE tracks SET file_path = ?2, file_size_bytes = ?3,
                    file_modified_at = ?4, updated_at = ?5
             WHERE id = ?1",
            params![track_id, path, size, modified.flatten(), super::now()],
        )?;
        return Ok(Some(path));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn same_file_on_disk_sees_aliases_but_not_two_copies() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.mp3");
        let copy = dir.path().join("copy.mp3");
        let alias_dir = dir.path().join("alias");
        std::fs::create_dir_all(&alias_dir).unwrap();
        std::fs::write(&real, b"audio").unwrap();
        std::fs::write(&copy, b"audio").unwrap();
        let alias = alias_dir.join("alias.mp3");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let real = real.to_string_lossy().into_owned();
        let copy = copy.to_string_lossy().into_owned();
        let alias = alias.to_string_lossy().into_owned();
        let dotted = format!("{}/./real.mp3", dir.path().display());

        assert!(same_file_on_disk(&real, &alias));
        assert!(same_file_on_disk(&real, &dotted));
        assert!(!same_file_on_disk(&real, &copy));
        assert!(!same_file_on_disk(&real, &format!("{real}.missing")));
    }

    #[test]
    fn on_disk_spelling_keeps_the_parent_spelling_and_falls_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.mp3");
        std::fs::write(&real, b"audio").unwrap();
        let dotted = format!("{}/./real.mp3", dir.path().display());
        assert_eq!(on_disk_spelling(&dotted), dotted);
        let missing = dir
            .path()
            .join("missing.mp3")
            .to_string_lossy()
            .into_owned();
        assert_eq!(on_disk_spelling(&missing), missing);
    }
}
