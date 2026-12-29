//! Track library: scanning, search, listing, browsing, track identity and paging.

use crate::utils::track_list_summary;
use std::collections::{HashMap, HashSet};

use super::track_copies;
use super::*;
use crate::i18n::{Text, tr};
use crate::scanner::{ListedAudioFile, ListingProgress, ListingStep, ScannedTrack};

pub(super) fn browse_path_key(path: &str) -> String {
    let key = path.trim().to_ascii_lowercase();
    if key.contains('\\') {
        key.replace('\\', "/")
    } else {
        key
    }
}

/// The file a stored `tracks.file_path` names on this machine. Used by
/// playback resolution to prefer a library row whose file is actually
/// present over a stale/duplicate row pointing at a moved-or-deleted file.
pub(super) fn stored_file_path(path: &str) -> &Path {
    Path::new(path.trim())
}

/// "Same file in multiple places": `duplicate` is a byte-identical copy of the
/// library's `kept`. `source` is the log source (the scan or an import).
pub(super) fn duplicate_file_warning(
    source: &str,
    duplicate_path: &str,
    kept_path: &str,
) -> WarningEntry {
    logging::log_text(
        Level::Warn,
        source,
        "scan.duplicate-file",
        &tr::library_warning_duplicate_file(kept_path, duplicate_path),
    )
}

/// The library's files by size: the candidates a newly found file is compared
/// against for a byte-identical copy, and the groups
/// [`merge_identical_library_tracks`] looks through.
///
/// A file's content hash is kept with its stamp (path -> (size, modified,
/// hash)): a file whose bytes are known -- a recorded copy, or a file that
/// matched another -- is compared by its hash, not read again. A file whose
/// bytes are not known yet is compared byte by byte, stopping at the first
/// difference, so a candidate that only shares the size costs a few chunks,
/// not a full read.
/// How a file matched another: the same bytes, with their content hash, or
/// two spellings of one file on disk (no bytes need be read or hashed).
pub(super) struct FileMatch {
    pub path: String,
    pub hash: Option<String>,
    pub same_file: bool,
}

#[derive(Default)]
pub(super) struct LibraryFilesBySize {
    by_size: HashMap<i64, Vec<String>>,
    hashes: HashMap<String, (i64, Option<i64>, String)>,
}

impl LibraryFilesBySize {
    /// Scanned files already in the library, with the scan's sizes.
    fn from_scan<'a>(
        scanned: impl IntoIterator<Item = (&'a str, Option<i64>)>,
        existing: &ExistingTracksByPath,
        known_copies: &track_copies::KnownCopies,
    ) -> Self {
        let mut files = Self::default();
        for (path, size) in scanned {
            if existing.contains_key(path) {
                files.add(path, size);
            }
            // A file whose bytes are already known (a recorded copy whose
            // stamp is unchanged) is compared without reading it again.
            if let Some(copy) = known_copies.get(path)
                && copy.unchanged(file_size(path), stamp_of(path))
            {
                files.remember_hash(path, &copy.content_hash);
            }
        }
        // The other recorded copies: copies whose file is unchanged, which a
        // later file of the same size compares against by hash without being
        // read (a path that is a track's own is not in by_size, so it is
        // only compared against, not merged as a second track).
        for (path, copy) in known_copies.iter() {
            if copy.unchanged(file_size(path), stamp_of(path)) {
                files.remember_hash(path, &copy.content_hash);
            }
        }
        files
    }

    /// Every library track's file, for an import: the stored size, else the
    /// file's own (imported tracks often have none stored). Files that are
    /// gone are left out.
    pub(super) fn from_tracks(conn: &rusqlite::Connection) -> BackendResult<Self> {
        let mut stmt = conn.prepare_cached("SELECT file_path, file_size_bytes FROM tracks")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut files = Self::default();
        for (path, size) in rows {
            let size = size.filter(|&size| size > 0).or_else(|| file_size(&path));
            files.add(&path, size);
        }
        Ok(files)
    }

    /// The library file `path` (of `size` bytes) is a byte-identical copy of,
    /// with the files' content hash.
    ///
    /// Two files whose hashes are already known (recorded copies, or hashes
    /// kept from an earlier comparison) compare by hash, without being read.
    /// Otherwise the two are compared byte by byte, stopping at the first
    /// difference: a candidate of the same size is usually not the same
    /// bytes, and reading a large file in full to hash it just to find that
    /// out is what made a scan of many same-sized files slow. A pair that is
    /// the same bytes is hashed once and both hashes kept for the rest of the
    /// scan.
    pub(super) fn identical_to(&mut self, path: &str, size: Option<i64>) -> Option<FileMatch> {
        let size = size?;
        let new_hash = self.known_hash(path);
        let candidates = self.by_size.get(&size)?.clone();
        for other in candidates {
            if other == path {
                continue;
            }
            if track_copies::same_file_on_disk(path, &other) {
                return Some(FileMatch {
                    path: other,
                    hash: None,
                    same_file: true,
                });
            }
            let same = match (&new_hash, &self.known_hash(&other)) {
                (Some(a), Some(b)) => a == b,
                _ => self.compare_pair(path, &other),
            };
            if same {
                let hash = new_hash.or_else(|| self.known_hash(path))?;
                return Some(FileMatch {
                    path: other,
                    hash: Some(hash),
                    same_file: false,
                });
            }
        }
        None
    }

    /// Whether `a` and `b` hold the same bytes: by hash when both are known,
    /// else compared byte by byte. A matching pair's hash is kept for the
    /// rest of the scan.
    fn compare_pair(&mut self, a: &str, b: &str) -> bool {
        if let (Some(a_hash), Some(b_hash)) = (self.known_hash(a), self.known_hash(b)) {
            return a_hash == b_hash;
        }
        // Only a matching pair is hashed: a non-match is cheap (the
        // comparison stops at the first differing chunk), while hashing every
        // same-sized file as it is compared made a library of many same-sized
        // files slow to scan.
        let same = track_matching::compare_file_bytes(Path::new(a), Path::new(b), |_| {});
        if !same {
            return false;
        }
        let Some(hash) = track_matching::file_content_hash(Path::new(a)) else {
            return false;
        };
        self.remember_hash(a, &hash);
        self.remember_hash(b, &hash);
        true
    }

    /// Whether `a` and `b` hold the same bytes, with their content hash: by
    /// hash when both are known, else compared byte by byte.
    fn same_bytes(&mut self, a: &str, b: &str) -> Option<FileMatch> {
        if track_copies::same_file_on_disk(a, b) {
            return Some(FileMatch {
                path: b.to_string(),
                hash: None,
                same_file: true,
            });
        }
        let hash = match (self.known_hash(a), self.known_hash(b)) {
            (Some(a_hash), Some(b_hash)) => (a_hash == b_hash).then_some(a_hash),
            _ => self
                .compare_pair(a, b)
                .then(|| self.known_hash(a))
                .flatten(),
        }?;
        Some(FileMatch {
            path: b.to_string(),
            hash: Some(hash),
            same_file: false,
        })
    }

    /// The file's hash when its stamp (size and modified time) is the one the
    /// hash was taken at.
    fn known_hash(&self, path: &str) -> Option<String> {
        let (size, modified, hash) = self.hashes.get(path)?;
        let stamp = track_copies::file_stamp(path)?;
        (stamp.0 == *size && stamp.1 == *modified).then(|| hash.clone())
    }

    /// Remembers a file's hash for the rest of the scan: `file_stamp` is the
    /// stamp it was taken at.
    pub(super) fn remember_hash(&mut self, path: &str, hash: &str) {
        if let Some((size, modified)) = track_copies::file_stamp(path) {
            self.hashes
                .insert(path.to_string(), (size, modified, hash.to_string()));
        }
    }

    pub(super) fn add(&mut self, path: &str, size: Option<i64>) {
        if let Some(size) = size.filter(|&size| size > 0) {
            self.by_size.entry(size).or_default().push(path.to_string());
        }
    }

    fn remove(&mut self, path: &str) {
        for paths in self.by_size.values_mut() {
            paths.retain(|other| other != path);
        }
        self.hashes.remove(path);
    }
}

/// A file's modification time as the scan stores it.
fn stamp_of(path: &str) -> Option<i64> {
    track_copies::file_stamp(path).and_then(|stamp| stamp.1)
}

/// A file's size on disk, `None` when it can't be read.
pub(super) fn file_size(path: &str) -> Option<i64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| i64::try_from(meta.len()).ok())
}

/// The tag fields a track's file name can reproduce. The name that reproduces
/// more of them is the one the track keeps; between names that reproduce as
/// many, a matching number ranks above a matching title above a matching
/// artist above a matching album. The number goes first: an untagged track
/// takes its title from the first file met, whose name then always matches
/// it. A name that reproduces nothing is lowest.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct NameEvidence {
    number: bool,
    title: bool,
    artist: bool,
    album: bool,
}

impl NameEvidence {
    fn rank(self) -> (usize, bool, bool, bool, bool) {
        let fields = [self.number, self.title, self.artist, self.album];
        let matches = fields.iter().filter(|&&field| field).count();
        (matches, self.number, self.title, self.artist, self.album)
    }
}

impl Ord for NameEvidence {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl PartialOrd for NameEvidence {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The tags a file name is measured against.
struct NameTags {
    title: String,
    artist: String,
    album: String,
    track_number: Option<u32>,
}

impl NameTags {
    fn load(conn: &rusqlite::Connection, track_id: &str) -> BackendResult<Self> {
        let (title, artist, album, track_number) = conn.query_row(
            "SELECT title, artist, album, track_number FROM tracks WHERE id = ?1",
            params![track_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )?;
        Ok(Self {
            title,
            artist,
            album,
            track_number: track_number.and_then(|number| u32::try_from(number).ok()),
        })
    }
}

/// Lowercased alphanumeric tokens, so matching ignores case, punctuation and
/// separators.
fn name_tokens(value: &str) -> Vec<String> {
    value
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether `haystack` contains `needle` as a whole run of tokens, so a short
/// title cannot match inside a longer word.
fn name_contains(haystack: &[String], needle: &[String]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Which of `tags` the file name of `path` reproduces. The file name is what
/// the export names the USB file after, so a name carrying more of the tags is
/// the one worth keeping.
fn name_evidence(path: &str, tags: &NameTags) -> NameEvidence {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let name = name_tokens(stem);
    let reproduces = |value: &str| name_contains(&name, &name_tokens(value));
    let number = crate::scanner::infer_track_number_from_name(stem);
    NameEvidence {
        album: reproduces(&tags.album),
        artist: reproduces(&tags.artist),
        // A leading number that disagrees with the track's own is a sign of a
        // different numbering; with no number to compare it is still the best
        // naming signal an untagged file has.
        number: match (number, tags.track_number) {
            (Some(found), Some(track)) => found == track,
            (Some(_), None) => true,
            (None, _) => false,
        },
        title: reproduces(&tags.title),
    }
}

/// A library track folded into a byte-identical copy's track.
pub(super) struct MergedDuplicateTrack {
    pub id: String,
    pub file_path: String,
    pub waveform_peaks_path: Option<String>,
    pub kept_id: String,
    pub kept_path: String,
    /// The kept track's path before it was respelled to the on-disk one.
    pub kept_previous_path: Option<String>,
    /// The folded track was another spelling of the kept track's file, not
    /// a byte-identical copy; no copy row or duplicate warning is made.
    pub same_file: bool,
}

/// Folds library tracks whose files (same-size groups of `files`) are
/// byte-identical into one track. The kept track is the one with cues, then
/// the one in more playlists, then the oldest. A folded track's file is
/// recorded as a copy of the kept track's (`track_copies`), and the kept
/// track takes its library flags. With `only`, just the groups holding one
/// of those files (an import's). Returns the removed tracks.
pub(super) fn merge_identical_library_tracks(
    tx: &rusqlite::Transaction<'_>,
    files: &mut LibraryFilesBySize,
    only: Option<&HashSet<String>>,
) -> BackendResult<Vec<MergedDuplicateTrack>> {
    struct Row {
        id: String,
        path: String,
        waveform_peaks_path: Option<String>,
        has_cues: bool,
        playlists: i64,
        created_at: String,
        origin: track_copies::CopyOrigin,
    }
    let mut stmt = tx.prepare(
        "SELECT t.id, t.waveform_peaks_path, t.created_at,
                EXISTS(SELECT 1 FROM track_cues c WHERE c.track_id = t.id),
                (SELECT COUNT(*) FROM playlist_tracks p WHERE p.track_id = t.id),
                t.rekordbox_db_source, t.mixxx_db_source, t.m3u_source
         FROM tracks t WHERE t.file_path = ?1",
    )?;

    let mut merged = Vec::new();
    let groups: Vec<Vec<String>> = files
        .by_size
        .values()
        .filter(|paths| {
            paths.len() > 1 && only.is_none_or(|only| paths.iter().any(|path| only.contains(path)))
        })
        .cloned()
        .collect();
    for paths in groups {
        let mut group = Vec::<Row>::new();
        for path in &paths {
            let row = stmt
                .query_row(params![path], |row| {
                    Ok(Row {
                        id: row.get(0)?,
                        path: path.clone(),
                        waveform_peaks_path: row.get(1)?,
                        created_at: row.get(2)?,
                        has_cues: row.get(3)?,
                        playlists: row.get(4)?,
                        origin: track_copies::CopyOrigin {
                            rekordbox: row.get(5)?,
                            mixxx: row.get(6)?,
                            m3u: row.get(7)?,
                        },
                    })
                })
                .optional()?;
            group.extend(row);
        }
        group.sort_by(|a, b| {
            b.has_cues
                .cmp(&a.has_cues)
                .then(b.playlists.cmp(&a.playlists))
                .then(a.created_at.cmp(&b.created_at))
                .then(a.path.cmp(&b.path))
        });
        // Each pass keeps the best remaining track and folds in its copies;
        // what's left are files that differ from it.
        while !group.is_empty() {
            let mut kept = group.remove(0);
            let mut copies = Vec::new();
            let mut rest = Vec::new();
            for row in group {
                match files.same_bytes(&kept.path, &row.path) {
                    Some(found) => copies.push((row, found)),
                    None => rest.push(row),
                }
            }
            for (copy, found) in copies {
                merge_track_into(tx, &copy.id, &kept.id)?;
                // The kept track is in the folded one's libraries too.
                tx.execute(
                    "UPDATE tracks SET rekordbox_db_source = MAX(rekordbox_db_source, ?2),
                            mixxx_db_source = MAX(mixxx_db_source, ?3),
                            m3u_source = MAX(m3u_source, ?4)
                     WHERE id = ?1",
                    params![
                        kept.id,
                        copy.origin.rekordbox,
                        copy.origin.mixxx,
                        copy.origin.m3u
                    ],
                )?;
                let mut kept_previous_path = None;
                if found.same_file {
                    let spelling = track_copies::on_disk_spelling(&kept.path);
                    if spelling != kept.path
                        && track_copies::update_track_path(tx, &kept.id, &spelling)?
                    {
                        let previous = std::mem::replace(&mut kept.path, spelling.clone());
                        files.remove(&previous);
                        files.add(&spelling, file_size(&spelling));
                        kept_previous_path = Some(previous);
                    }
                } else if let Some(hash) = found.hash {
                    track_copies::record_copy(tx, &copy.path, &kept.id, Some(hash), copy.origin)?;
                }
                merged.push(MergedDuplicateTrack {
                    id: copy.id,
                    file_path: copy.path,
                    waveform_peaks_path: copy.waveform_peaks_path,
                    kept_id: kept.id.clone(),
                    kept_path: kept.path.clone(),
                    kept_previous_path,
                    same_file: found.same_file,
                });
            }
            group = rest;
        }
    }
    Ok(merged)
}

/// A rekordbox / Mixxx import's handling of byte-identical copies, like the
/// folder scan's: a new file identical to a library track's isn't added (the
/// kept track stands in for it), and copies the library already holds as
/// separate tracks are merged ([`Self::merge`]).
pub(super) struct ImportedFileCopies {
    /// Log source of the warnings.
    source: &'static str,
    /// Which library's flag (`rekordbox_db_source` / `mixxx_db_source` /
    /// `m3u_source`) the kept track gets.
    source_flag_column: &'static str,
    /// Built on the first new file.
    files: Option<LibraryFilesBySize>,
    /// Every file this import met, new or already in the library.
    imported: HashSet<String>,
    /// The copies already named in the log: a playlist may list one twice.
    warned_copies: HashSet<String>,
    pub warnings: Vec<WarningEntry>,
    /// Extra copies found: new files not added plus tracks merged.
    pub found: usize,
}

impl ImportedFileCopies {
    pub(super) fn new(source: &'static str, source_flag_column: &'static str) -> Self {
        debug_assert!(matches!(
            source_flag_column,
            "rekordbox_db_source" | "mixxx_db_source" | "m3u_source"
        ));
        Self {
            source,
            source_flag_column,
            files: None,
            imported: HashSet::new(),
            warned_copies: HashSet::new(),
            warnings: Vec::new(),
            found: 0,
        }
    }

    /// A file already in the library that the import updated.
    pub(super) fn met(&mut self, path: &str) {
        self.imported.insert(path.to_string());
    }

    /// For a file new to the library: the library track whose file it is a
    /// byte-identical copy of, which then stands in for it (flagged as from
    /// this library; the path is recorded as the track's copy, listed by this
    /// library), with the warning logged. `None`: add it as a track, then call
    /// [`Self::added`].
    pub(super) fn kept_track_for(
        &mut self,
        tx: &rusqlite::Connection,
        path: &str,
    ) -> BackendResult<Option<String>> {
        let origin = track_copies::CopyOrigin::of_library(self.source_flag_column);
        let mut same_file = false;
        let (kept_id, kept_path) = match track_copies::copy_track_id(tx, path)? {
            Some(kept_id) => {
                let kept_path: String = tx.query_row(
                    "SELECT file_path FROM tracks WHERE id = ?1",
                    params![kept_id],
                    |row| row.get::<_, String>(0),
                )?;
                if track_copies::same_file_on_disk(path, &kept_path) {
                    same_file = true;
                } else {
                    track_copies::mark_copy_origin(tx, path, origin)?;
                }
                (kept_id, kept_path)
            }
            None => {
                if self.files.is_none() {
                    self.files = Some(LibraryFilesBySize::from_tracks(tx)?);
                }
                let found = {
                    let files = self.files.as_mut().expect("just built");
                    files.identical_to(path, file_size(path))
                };
                let Some(found) = found else {
                    return Ok(None);
                };
                let kept_path = found.path;
                let Some(kept_id) = tx
                    .query_row(
                        "SELECT id FROM tracks WHERE file_path = ?1",
                        params![kept_path],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                else {
                    return Ok(None);
                };
                if found.same_file {
                    same_file = true;
                    let spelling = track_copies::on_disk_spelling(&kept_path);
                    if spelling != kept_path
                        && track_copies::update_track_path(tx, &kept_id, &spelling)?
                    {
                        if let Some(files) = &mut self.files {
                            files.remove(&kept_path);
                            files.add(&spelling, file_size(&spelling));
                        }
                        if self.imported.remove(&kept_path) {
                            self.imported.insert(spelling.clone());
                        }
                        (kept_id, spelling)
                    } else {
                        (kept_id, kept_path)
                    }
                } else {
                    track_copies::record_copy(tx, path, &kept_id, found.hash, origin)?;
                    (kept_id, kept_path)
                }
            }
        };
        tx.execute(
            &format!(
                "UPDATE tracks SET {} = 1 WHERE id = ?1",
                self.source_flag_column
            ),
            params![kept_id],
        )?;
        if !same_file {
            if self.warned_copies.insert(path.to_string()) {
                self.warnings
                    .push(duplicate_file_warning(self.source, path, &kept_path));
            }
            self.found += 1;
        }
        self.imported.insert(kept_path);
        Ok(Some(kept_id))
    }

    /// A new file added as its own track.
    pub(super) fn added(&mut self, path: &str) {
        self.imported.insert(path.to_string());
        if let Some(files) = &mut self.files {
            files.add(path, file_size(path));
        }
    }

    /// Merge the library tracks whose files are byte-identical copies of a
    /// file this import met, as the folder scan does, logging each extra copy.
    /// Returns the merged tracks' ids mapped to the kept tracks'.
    pub(super) fn merge(
        &mut self,
        tx: &rusqlite::Transaction<'_>,
        data_dir: &Path,
    ) -> BackendResult<HashMap<String, String>> {
        if self.imported.is_empty() {
            return Ok(HashMap::new());
        }
        let mut files = LibraryFilesBySize::from_tracks(tx)?;
        let merged = merge_identical_library_tracks(tx, &mut files, Some(&self.imported))?;
        let mut kept_ids = HashMap::new();
        let mut removed = Vec::new();
        for duplicate in merged {
            if let Some(previous) = &duplicate.kept_previous_path
                && self.imported.remove(previous)
            {
                self.imported.insert(duplicate.kept_path.clone());
            }
            if !duplicate.same_file {
                self.warnings.push(duplicate_file_warning(
                    self.source,
                    &duplicate.file_path,
                    &duplicate.kept_path,
                ));
                self.found += 1;
            }
            kept_ids.insert(duplicate.id.clone(), duplicate.kept_id);
            removed.push((duplicate.id, duplicate.waveform_peaks_path));
        }
        forget_removed_tracks(tx, data_dir, &removed)?;
        Ok(kept_ids)
    }
}

/// An import's status line, with the extra copies it found when there were
/// any (the Event Log names each).
pub(super) fn import_status_with_copies(status: Text, copies: usize) -> String {
    match copies {
        0 => status.render(),
        count => format!(
            "{} | {}",
            status.render(),
            tr::library_import_duplicate_files(count).render()
        ),
    }
}

/// Clean up after tracks deleted from the library (`(id, waveform_peaks_path)`
/// of each): their local ANLZ cache unless a remaining track shares the bundle
/// (the cache name hashes the lower-cased source path, so case-variant paths
/// map to one bundle), their cover copies, and their transcodes.
pub(super) fn forget_removed_tracks(
    tx: &rusqlite::Transaction<'_>,
    data_dir: &Path,
    removed: &[(String, Option<String>)],
) -> BackendResult<()> {
    if removed.is_empty() {
        return Ok(());
    }
    let waveform_dir = crate::db::waveform_cache_dir(data_dir);
    for dat in removed.iter().filter_map(|(_, waveform)| {
        waveform
            .as_deref()
            .and_then(|p| local_cache_bundle_dat(&waveform_dir, Path::new(p.trim())))
    }) {
        remove_cache_bundle_if_unused(tx, &dat)?;
    }
    // A cover copy is `<id>.<ext>`: the scan writes .jpg, an import keeps the
    // image's own extension.
    let ids: HashSet<&str> = removed.iter().map(|(id, _)| id.as_str()).collect();
    if let Ok(entries) = std::fs::read_dir(crate::db::artwork_cache_dir(data_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| ids.contains(stem))
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    super::transcode::sweep_orphan_transcodes(tx)?;
    Ok(())
}

/// Moves `from_id`'s playlist entries, USB links and recorded file copies to
/// `into_id`, then deletes `from_id` (its cues go with it). Every playlist
/// occurrence is kept: entries already holding `into_id` stay beside the
/// retargeted `from_id` entries, with their ids and positions unchanged.
pub(crate) fn merge_track_into(
    tx: &rusqlite::Transaction<'_>,
    from_id: &str,
    into_id: &str,
) -> BackendResult<()> {
    tx.execute(
        "UPDATE playlist_tracks SET track_id = ?1 WHERE track_id = ?2",
        params![into_id, from_id],
    )?;
    // track_usb_links' UNIQUE(usb_device_id, usb_file_path) means a given
    // (device, path) pair can only ever belong to one row regardless of
    // track_id, so this reassignment can never collide with an existing link.
    tx.execute(
        "UPDATE track_usb_links SET track_id = ?1 WHERE track_id = ?2",
        params![into_id, from_id],
    )?;
    super::transcode::move_transcodes(tx, from_id, into_id)?;
    track_copies::move_copies(tx, from_id, into_id)?;
    tx.execute("DELETE FROM tracks WHERE id = ?1", params![from_id])?;
    Ok(())
}

pub(crate) fn browse_path_matches_root(file_path: &str, root: &str) -> bool {
    path_key_under_root(
        &browse_path_key(file_path),
        &normalize_source_root_for_matching(root),
    )
}

/// Whether a path's key (`browse_path_key`) is the root's
/// (`normalize_source_root_for_matching`) or lies under it.
pub(super) fn path_key_under_root(file_key: &str, root_key: &str) -> bool {
    !root_key.is_empty()
        && file_key
            .strip_prefix(root_key)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The library as built for a set of source folders and libraries, with each
/// track's search text (`TrackQuery::search_text`), kept between searches.
/// It also records where each row came from, so a change to library tracks
/// alone rebuilds it without going through the listed files again.
#[derive(Debug, Default)]
pub(crate) struct BuiltLibrary {
    pub(crate) tracks: Vec<Arc<Track>>,
    search_texts: Vec<Arc<str>>,
    /// Each row's library rowid; None for a listed file's row.
    rowids: Vec<Option<i64>>,
    /// The path a library row shows when it isn't the track's own: a copy of
    /// its file in what is shown (`track_copies`).
    shown_paths: Vec<Option<String>>,
    /// The listed files left out as identical copies of a library track's
    /// file, by path.
    pub(crate) copies: Vec<LibraryCopy>,
    /// The folder listings' version and the library rows shown
    /// (`LibraryRows::signature`) this was built from.
    listings_version: u64,
    rows_signature: u64,
}

/// A listed file the library list leaves out: an identical copy of the
/// file `kept_path`, the one the library uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LibraryCopy {
    pub path: String,
    pub kept_path: String,
    pub size_bytes: u64,
}

impl BuiltLibrary {
    /// "149 copies (5.2 GB)", for a list with copies left out.
    fn copies_text(&self) -> Option<String> {
        (!self.copies.is_empty()).then(|| {
            let size = self.copies.iter().map(|copy| copy.size_bytes).sum();
            tr::library_copies_summary(self.copies.len(), crate::utils::byte_size(size)).render()
        })
    }

    /// The tracks a search finds, in the list's order.
    pub(crate) fn matching<'a>(&'a self, query: &'a TrackQuery) -> impl Iterator<Item = &'a Track> {
        self.tracks
            .iter()
            .zip(&self.search_texts)
            .filter(move |(_, text)| query.is_empty() || query.matches_text(text))
            .map(|(track, _)| &**track)
    }

    fn push(
        &mut self,
        rowid: Option<i64>,
        track: Arc<Track>,
        search_text: Arc<str>,
        shown_path: Option<String>,
    ) {
        self.tracks.push(track);
        self.search_texts.push(search_text);
        self.rowids.push(rowid);
        self.shown_paths.push(shown_path);
    }

    /// The same list with its library rows read again (taken from `rows`,
    /// by rowid) and its listed files' rows as they were. None, taking
    /// nothing, when one of its rows is missing.
    fn with_library_rows(&self, rows: &mut HashMap<i64, Track>) -> Option<Self> {
        if !self
            .rowids
            .iter()
            .flatten()
            .all(|rowid| rows.contains_key(rowid))
        {
            return None;
        }
        let mut built = Self {
            copies: self.copies.clone(),
            listings_version: self.listings_version,
            rows_signature: self.rows_signature,
            ..Self::default()
        };
        for (((track, text), rowid), shown_path) in self
            .tracks
            .iter()
            .zip(&self.search_texts)
            .zip(&self.rowids)
            .zip(&self.shown_paths)
        {
            match rowid {
                Some(rowid) => {
                    let track = shown_at(rows.remove(rowid)?, shown_path.clone());
                    let text = TrackQuery::search_text(&track).into();
                    built.push(Some(*rowid), Arc::new(track), text, shown_path.clone());
                }
                None => built.push(None, Arc::clone(track), Arc::clone(text), None),
            }
        }
        Some(built)
    }
}

/// A library row showing the track at `shown_path`, a copy of its file in
/// what is shown, when that isn't its own path. Show in folder, playback and
/// the path column then name that file.
fn shown_at(mut track: Track, shown_path: Option<String>) -> Track {
    if let Some(path) = shown_path {
        track.file_path = path;
    }
    track
}

/// The library rows a list shows: their rowids and a signature of which rows
/// at which paths, unchanged while no row is added, removed or moved.
struct LibraryRows {
    rowids: Vec<i64>,
    signature: u64,
}

/// The library rows of `rowids`, by rowid.
fn read_library_rows(
    conn: &rusqlite::Connection,
    rowids: &[i64],
) -> BackendResult<HashMap<i64, Track>> {
    let mut rows = HashMap::with_capacity(rowids.len());
    for chunk in rowids.chunks(10_000) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {TRACK_COLS}, rowid FROM tracks WHERE rowid IN ({placeholders})"
        ))?;
        let found = stmt.query_map(params_from_iter(chunk), |row| {
            Ok((row.get::<_, i64>("rowid")?, row_to_track(row, false)?))
        })?;
        for row in found {
            let (rowid, track) = row?;
            rows.insert(rowid, track);
        }
    }
    Ok(rows)
}

/// A listed file's row: a file in a source folder that isn't in the library,
/// shown from its tags.
fn listed_file_track(scanned: ScannedTrack) -> Track {
    let now = now();
    let wav_extensible_kind = scanned
        .wav_extensible_kind
        .map(|kind| kind.as_db_str().to_string());
    let format_compat = format_compat::compute_format_compat(
        scanned.format_ext.as_deref(),
        scanned.sample_rate_hz,
        scanned.bit_depth,
        scanned.bitrate_kbps,
        wav_extensible_kind.as_deref(),
    );
    Track {
        id: scanned.path.clone(),
        entry_id: None,
        title: scanned.title,
        artist: scanned.artist,
        album: scanned.album,
        year: scanned.release_year,
        genre: scanned.genre,
        rating: 0,
        color_id: 0,
        track_number: scanned.track_number,
        bpm: None,
        bpm_min: None,
        bpm_max: None,
        bpm_analyzer: None,
        bpm_source_text: None,
        key_source_text: None,
        key: scanned.tonality,
        key_display: None,
        key_color: None,
        key_source: None,
        file_path: scanned.path,
        file_size_bytes: scanned.file_size_bytes,
        format_ext: scanned.format_ext,
        sample_rate_hz: scanned.sample_rate_hz,
        bit_depth: scanned.bit_depth,
        bitrate_kbps: scanned.bitrate_kbps,
        sample_rate_text: None,
        bit_depth_text: None,
        wav_extensible_kind,
        duration_ms: None,
        duration_text: None,
        artwork_path: None,
        artwork_data_url: None,
        waveform_peaks_path: None,
        waveform_preview: None,
        created_at: now.clone(),
        updated_at: now,
        rekordbox_db_source: false,
        mixxx_db_source: false,
        m3u_source: false,
        is_usb_path: false,
        // Freshly scanned, not yet indexed -- no analysis.
        analysis_ready: false,
        format_compat,
        transcodes: Vec::new(),
        export_file: None,
        file_source: None,
        loudness_lufs: None,
        peak_dbfs: None,
        cue_count: 0,
        grid_edited: false,
        edit_mark: None,
    }
}

/// A library row as the folder scan compares it with its file's tags.
struct ExistingTrack {
    id: String,
    file_size_bytes: Option<i64>,
    file_modified_at: Option<i64>,
    file_created_at: Option<i64>,
    title: String,
    artist: String,
    album: Option<String>,
    track_number: Option<u32>,
    tonality: Option<String>,
    format_ext: Option<String>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    disc_number: Option<u32>,
    subtitle: Option<String>,
    comment: Option<String>,
    isrc: Option<String>,
    release_year: Option<u32>,
    release_date: Option<String>,
    recorded_date: Option<String>,
    genre: Option<String>,
    wav_extensible_kind: Option<String>,
    /// `genre_source = 'user'`: a genre edited in the app wins over the tag.
    genre_edited: bool,
    /// `release_date_source = 'user'`: so does a release date (and its year).
    release_date_edited: bool,
}

/// The library's rows by file path, read once for a scan.
type ExistingTracksByPath = HashMap<String, ExistingTrack>;

impl ExistingTrack {
    fn load_all(conn: &rusqlite::Connection) -> BackendResult<ExistingTracksByPath> {
        let mut stmt = conn.prepare_cached(
            "SELECT file_path, id, file_modified_at, file_created_at, title, artist, album,
                    track_number, tonality, format_ext, sample_rate_hz, bit_depth, bitrate_kbps,
                    disc_number, subtitle, comment, isrc, release_year, release_date,
                    recorded_date, genre, wav_extensible_kind,
                    COALESCE(genre_source = 'user', 0), COALESCE(release_date_source = 'user', 0),
                    file_size_bytes
               FROM tracks",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Self {
                    id: row.get(1)?,
                    file_modified_at: row.get(2)?,
                    file_created_at: row.get(3)?,
                    title: row.get(4)?,
                    artist: row.get(5)?,
                    album: row.get(6)?,
                    track_number: row.get(7)?,
                    tonality: row.get(8)?,
                    format_ext: row.get(9)?,
                    sample_rate_hz: row.get(10)?,
                    bit_depth: row.get(11)?,
                    bitrate_kbps: row.get(12)?,
                    disc_number: row.get(13)?,
                    subtitle: row.get(14)?,
                    comment: row.get(15)?,
                    isrc: row.get(16)?,
                    release_year: row.get(17)?,
                    release_date: row.get(18)?,
                    recorded_date: row.get(19)?,
                    genre: row.get(20)?,
                    wav_extensible_kind: row.get(21)?,
                    genre_edited: row.get(22)?,
                    release_date_edited: row.get(23)?,
                    file_size_bytes: row.get(24)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether the file's tags say something the row doesn't hold. A key
    /// only counts when the file has one; a genre or release date edited in
    /// the app wins over the file's.
    fn tags_differ(&self, item: &ScannedTrack) -> bool {
        self.title != item.title
            || self.artist != item.artist
            || self.album != item.album
            || self.track_number != item.track_number
            || (item.tonality.is_some() && self.tonality != item.tonality)
            || self.format_ext != item.format_ext
            || self.sample_rate_hz != item.sample_rate_hz
            || self.bit_depth != item.bit_depth
            || self.bitrate_kbps != item.bitrate_kbps
            || self.disc_number != item.disc_number
            || self.subtitle != item.subtitle
            || self.comment != item.comment
            || self.isrc != item.isrc
            || (!self.release_date_edited
                && (self.release_year != item.release_year
                    || self.release_date != item.release_date))
            || self.recorded_date != item.recorded_date
            || (!self.genre_edited && self.genre != item.genre)
            || self.wav_extensible_kind.as_deref()
                != item.wav_extensible_kind.map(WavFormatIssue::as_db_str)
    }
}

/// A scanned file new to the library, as its own track. Returns its id.
fn insert_scanned_track(
    conn: &rusqlite::Connection,
    item: &ScannedTrack,
    now: &str,
) -> BackendResult<String> {
    let id = Uuid::now_v7().to_string();
    conn.execute(
        r#"
        INSERT INTO tracks (
          id, title, artist, album, track_number, bpm, tonality, file_path,
          file_size_bytes, file_modified_at, format_ext, sample_rate_hz, bit_depth, bitrate_kbps,
          disc_number, subtitle, comment, isrc, release_year, release_date, recorded_date,
          genre, duration_ms, artwork_path, waveform_peaks_path, match_fingerprint,
          created_at, updated_at, wav_extensible_kind, file_created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, NULL, NULL, NULL, ?22, ?23, ?23, ?24, ?25)
        "#,
        params![
            id,
            item.title,
            item.artist,
            item.album,
            item.track_number,
            item.tonality,
            item.path,
            item.file_size_bytes,
            item.file_modified_at,
            item.format_ext,
            item.sample_rate_hz,
            item.bit_depth,
            item.bitrate_kbps,
            item.disc_number,
            item.subtitle,
            item.comment,
            item.isrc,
            item.release_year,
            item.release_date,
            item.recorded_date,
            item.genre,
            build_track_match_fingerprint(&item.title, &item.artist, item.album.as_deref()),
            now,
            item.wav_extensible_kind.map(WavFormatIssue::as_db_str),
            item.file_created_at
        ],
    )?;
    Ok(id)
}

/// A library track's row with its rescanned file's tags and facts. A key
/// the file lacks, and a genre or release date edited in the app, stay.
fn update_scanned_track(
    conn: &rusqlite::Connection,
    id: &str,
    item: &ScannedTrack,
    now: &str,
) -> BackendResult<()> {
    conn.execute(
        r#"
        UPDATE tracks
        SET title = ?1,
            artist = ?2,
            album = ?3,
            track_number = ?4,
            tonality = COALESCE(?5, tonality),
            file_size_bytes = ?6,
            file_modified_at = ?7,
            format_ext = ?8,
            sample_rate_hz = ?9,
            bit_depth = ?10,
            bitrate_kbps = ?11,
            disc_number = ?12,
            subtitle = ?13,
            comment = ?14,
            isrc = ?15,
            release_year = CASE WHEN release_date_source = 'user' THEN release_year ELSE ?16 END,
            release_date = CASE WHEN release_date_source = 'user' THEN release_date ELSE ?17 END,
            recorded_date = ?18,
            genre = CASE WHEN genre_source = 'user' THEN genre ELSE ?19 END,
            match_fingerprint = ?20,
            updated_at = ?21,
            wav_extensible_kind = ?23,
            file_created_at = ?24
        WHERE id = ?22
        "#,
        params![
            item.title,
            item.artist,
            item.album,
            item.track_number,
            item.tonality,
            item.file_size_bytes,
            item.file_modified_at,
            item.format_ext,
            item.sample_rate_hz,
            item.bit_depth,
            item.bitrate_kbps,
            item.disc_number,
            item.subtitle,
            item.comment,
            item.isrc,
            item.release_year,
            item.release_date,
            item.recorded_date,
            item.genre,
            build_track_match_fingerprint(&item.title, &item.artist, item.album.as_deref()),
            now,
            id,
            item.wav_extensible_kind.map(WavFormatIssue::as_db_str),
            item.file_created_at
        ],
    )?;
    Ok(())
}

/// A library track stored at a source folder or under it.
pub(super) struct TrackUnderRoot {
    pub id: String,
    pub file_path: String,
    pub waveform_peaks_path: Option<String>,
    /// rekordbox or Mixxx holds it, or an imported M3U lists it.
    pub in_library: bool,
}

/// The library tracks whose `file_path` is `root` or lies under it, with
/// either path separator.
pub(super) fn tracks_under_root(
    conn: &rusqlite::Connection,
    root: &str,
) -> BackendResult<Vec<TrackUnderRoot>> {
    let escaped = root
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let slash_like = format!("{escaped}/%");
    let backslash_like = format!("{escaped}\\\\%");
    let mut stmt = conn.prepare_cached(
        "SELECT id, file_path, waveform_peaks_path,
                COALESCE(rekordbox_db_source, 0) OR COALESCE(mixxx_db_source, 0)
                    OR COALESCE(m3u_source, 0)
           FROM tracks
          WHERE file_path = ?1 OR file_path LIKE ?2 ESCAPE '\\' OR file_path LIKE ?3 ESCAPE '\\'",
    )?;
    let rows = stmt.query_map(params![root, slash_like, backslash_like], |row| {
        Ok(TrackUnderRoot {
            id: row.get(0)?,
            file_path: row.get(1)?,
            waveform_peaks_path: row.get(2)?,
            in_library: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Deletes the tracks under the scanned `roots` whose file the scan didn't
/// find, returning `(id, waveform_peaks_path)` of each. A copy of the file,
/// if one is still there, takes its place and the track stays; so does a
/// track rekordbox, Mixxx or an imported M3U holds, as an import keeps one
/// whose file it can't find (its next import updates it when the list points
/// at the file again). Copies whose file a folder no longer has are forgotten.
fn remove_gone_tracks(
    tx: &rusqlite::Transaction<'_>,
    roots: &[String],
    scanned_paths: &HashSet<&str>,
) -> BackendResult<Vec<(String, Option<String>)>> {
    for root in roots {
        track_copies::forget_copies_under(tx, root, |path| scanned_paths.contains(path))?;
    }
    let configured_roots = LibrarySources::load(tx)?.roots;
    let mut removed = Vec::new();
    for root in roots {
        for track in tracks_under_root(tx, root)? {
            if scanned_paths.contains(track.file_path.as_str())
                || track_copies::promote_copy(tx, &track.id, &configured_roots)?.is_some()
                || track.in_library
            {
                continue;
            }
            tx.execute("DELETE FROM tracks WHERE id = ?1", params![track.id])?;
            removed.push((track.id, track.waveform_peaks_path));
        }
    }
    Ok(removed)
}

/// Whether a library row's length counts toward a "Total time": an analyzed
/// track's, or a rekordbox library track's own.
pub(super) fn library_length_known(track: &Track) -> bool {
    has_core_analysis(track)
        || (track.rekordbox_db_source && track.duration_ms.is_some_and(|d| d > 0))
}

/// The files the library holds under `root`, as a listing knows them: its
/// tracks' files and their recorded copies, with the size and date stored at
/// their last scan. A folder's first listing starts from these.
fn library_files_under(
    conn: &rusqlite::Connection,
    root: &str,
) -> BackendResult<Vec<ListedAudioFile>> {
    let root = Path::new(root);
    let mut stmt = conn.prepare_cached(
        "SELECT file_path, file_size_bytes, file_modified_at FROM tracks
         UNION ALL
         SELECT file_path, file_size_bytes, file_modified_at FROM track_file_copies",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<i64>>(1)?,
            row.get::<_, Option<i64>>(2)?,
        ))
    })?;
    let mut files = Vec::new();
    for row in rows {
        let (path, size, modified) = row?;
        let path = PathBuf::from(path);
        if !path.starts_with(root) {
            continue;
        }
        files.push(ListedAudioFile {
            path,
            len: size.and_then(|size| u64::try_from(size).ok()).unwrap_or(0),
            modified: modified
                .and_then(|secs| u64::try_from(secs).ok())
                .map(|secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)),
            cloud_only: false,
        });
    }
    Ok(files)
}

/// A scanned file the scan didn't open: its library row holds its tags.
struct UnchangedFile {
    path: String,
    size: Option<i64>,
}

/// The scan's reading of `listed`: a file whose size and date match its
/// library row isn't opened (a tag edit changes the file's date), the rest
/// have their tags read. A file gone since the walk drops out. Sorted as
/// `listed` is, so the copy kept of two identical new files is always the
/// same one.
fn read_changed_files(
    conn: &rusqlite::Connection,
    listed: Vec<ListedAudioFile>,
) -> BackendResult<(Vec<ScannedTrack>, Vec<UnchangedFile>)> {
    let rows = ExistingTrack::load_all(conn)?;
    let mut scanned = Vec::new();
    let mut unchanged = Vec::new();
    for file in listed {
        let path = file.path.to_string_lossy().into_owned();
        let size = i64::try_from(file.len).ok();
        let modified = file
            .modified
            .and_then(|time| crate::scanner::file_time_secs(Ok(time)));
        if rows
            .get(&path)
            .is_some_and(|row| row.file_size_bytes == size && row.file_modified_at == modified)
        {
            unchanged.push(UnchangedFile { path, size });
            continue;
        }
        match crate::scanner::scan_audio_file(&file.path) {
            Ok(item) => scanned.push(item),
            Err(BackendError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok((scanned, unchanged))
}

impl BackendService {
    /// `roots` may have changed: the next library listing walks them again,
    /// and only them.
    pub(crate) fn forget_source_folder_listings(&self, roots: &[String]) {
        self.library_scan_cache.forget_listings(roots);
    }

    /// Looks for files added to the source folders or deleted from them
    /// since they were walked, in the background (the window regained focus): only the folders
    /// whose date changed, and those holding folders, are read.
    pub fn check_source_folders_for_changes(&self) {
        self.library_scan_cache.check_for_changes();
    }

    /// Where a change to the source folders' listings is told: a background
    /// walk or the focus check found files, or found some gone.
    pub fn set_listing_changed_sink(&self, sink: crate::scanner::ListingChangedSink) {
        self.library_scan_cache.set_listing_changed_sink(sink);
    }

    pub fn scan_library(&self, req: ScanLibraryRequest) -> BackendResult<ScanLibraryData> {
        let source_roots = self.roots_to_scan(req.source_roots)?;
        let mut existing_roots = Vec::<String>::new();
        let mut not_found = Vec::<String>::new();
        for root in source_roots {
            if source_root_is_usable(Path::new(&root)) {
                existing_roots.push(root);
            } else {
                not_found.push(root);
            }
        }
        let mut warnings = Vec::<WarningEntry>::new();
        if !not_found.is_empty() {
            warnings.push(logging::log_text(
                Level::Warn,
                "library-scan",
                "scan.source-folders-missing",
                &tr::library_warning_source_folders_missing(not_found.len(), not_found.join(", ")),
            ));
        }

        if existing_roots.is_empty() {
            return Ok(ScanLibraryData {
                job_id: Uuid::now_v7().to_string(),
                indexed: 0,
                updated: 0,
                removed: 0,
                warnings,
                status_text: self.folders_indexed_status(0)?,
                conflicts: None,
            });
        }

        // An incremental scan takes a folder walked this run as its listing
        // has it; any other folder is walked, and the walk is its listing
        // from now on. The others' listings stay as they are.
        let mut listed = Vec::new();
        let mut to_walk = Vec::new();
        for root in &existing_roots {
            match self
                .library_scan_cache
                .walked_files(root)
                .filter(|_| req.incremental)
            {
                Some(files) => listed.extend(files.iter().cloned()),
                None => to_walk.push(root.clone()),
            }
        }
        if !to_walk.is_empty() {
            listed.extend(
                self.library_scan_cache
                    .relist(&to_walk, &mut ListingProgress::silent())?,
            );
        }
        // A folder nested in another source folder is walked under both.
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        listed.dedup_by(|a, b| a.path == b.path);
        let (scanned, unchanged) = read_changed_files(&*self.db.connect()?, listed)?;
        let now = now();
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;

        // Tracks a removed folder took out, whose files are here again
        // unchanged: back as they were, before any file is met, so a copy of
        // one (`Track-1.mp3` sorts before `Track.mp3`) is taken as its copy.
        let brought_back = super::removed_tracks::bring_back_tracks(
            &tx,
            scanned.iter().map(|item| {
                (
                    item.path.as_str(),
                    item.file_size_bytes,
                    item.file_modified_at,
                )
            }),
            &now,
        )?;
        let mut existing_tracks = ExistingTrack::load_all(&tx)?;
        let mut indexed = brought_back;
        let mut updated = 0usize;
        // A track whose own file changed no longer has the bytes its copies
        // were compared with: they are compared again when met.
        for item in &scanned {
            if let Some(existing) = existing_tracks.get(&item.path)
                && existing.file_modified_at != item.file_modified_at
            {
                track_copies::forget_track_copies(&tx, &existing.id)?;
            }
        }
        // Copies recorded earlier are known without comparing their bytes
        // again, both when a file is met and when its bytes are compared.
        let known_copies = track_copies::KnownCopies::load(&tx)?;
        let mut library_files = LibraryFilesBySize::from_scan(
            scanned
                .iter()
                .map(|item| (item.path.as_str(), item.file_size_bytes))
                .chain(unchanged.iter().map(|file| (file.path.as_str(), file.size))),
            &existing_tracks,
            &known_copies,
        );
        // Identical files the library already holds as separate tracks (added
        // before the scan skipped copies) are folded into one; the scan then
        // meets their files as new copies and warns.
        let merged_duplicates = merge_identical_library_tracks(&tx, &mut library_files, None)?;
        for duplicate in &merged_duplicates {
            library_files.remove(&duplicate.file_path);
            existing_tracks.remove(&duplicate.file_path);
            if let Some(previous) = &duplicate.kept_previous_path {
                library_files.remove(previous);
                library_files.add(&duplicate.kept_path, file_size(&duplicate.kept_path));
                if let Some(track) = existing_tracks.remove(previous) {
                    existing_tracks.insert(duplicate.kept_path.clone(), track);
                }
            }
        }

        for item in &scanned {
            if let Some(existing) = existing_tracks.get(&item.path) {
                let file_changed = existing.file_modified_at != item.file_modified_at
                    || existing.tags_differ(item);
                // A creation time alone changing (first rescan after the
                // column was added) is stored but doesn't count as an update.
                if file_changed || existing.file_created_at != item.file_created_at {
                    update_scanned_track(&tx, &existing.id, item, &now)?;
                    if file_changed {
                        updated += 1;
                    }
                }
                continue;
            }
            if let Some(copy) = known_copies.get(&item.path) {
                if copy.unchanged(item.file_size_bytes, item.file_modified_at) {
                    // Its bytes are the copy's, known already: compared
                    // against, not read again.
                    library_files.remember_hash(&item.path, &copy.content_hash);
                    warnings.push(duplicate_file_warning(
                        "library-scan",
                        &item.path,
                        &copy.track_path,
                    ));
                    continue;
                }
                track_copies::forget_copy(&tx, &item.path)?;
            }
            if let Some(found) = library_files.identical_to(&item.path, item.file_size_bytes) {
                let mut kept = found.path;
                let kept_id = tx.query_row(
                    "SELECT id FROM tracks WHERE file_path = ?1",
                    params![kept],
                    |row| row.get::<_, String>(0),
                )?;
                if found.same_file {
                    // One file under two spellings: keep the track at the
                    // spelling the folder has, with no copy row or warning.
                    let spelling = track_copies::on_disk_spelling(&kept);
                    if spelling != kept
                        && !track_copies::path_owned_by_other_track(&tx, &spelling, &kept_id)?
                    {
                        let demoted = std::mem::replace(&mut kept, spelling);
                        tx.execute(
                            "UPDATE tracks SET file_path = ?2, file_size_bytes = ?3,
                                    file_modified_at = ?4, file_created_at = ?5, updated_at = ?6
                             WHERE id = ?1",
                            params![
                                kept_id,
                                kept,
                                item.file_size_bytes,
                                item.file_modified_at,
                                item.file_created_at,
                                &now
                            ],
                        )?;
                        library_files.remove(&demoted);
                        library_files.add(&kept, item.file_size_bytes);
                        existing_tracks.remove(&demoted);
                    }
                    continue;
                }
                let hash = found.hash.unwrap_or_default();
                // Two names for one file. The track keeps the name that
                // reproduces more of its tags: that name is what the export
                // writes on the stick, and the other path stays as a copy.
                let tags = NameTags::load(&tx, &kept_id)?;
                if name_evidence(&item.path, &tags) > name_evidence(&kept, &tags) {
                    let demoted = std::mem::take(&mut kept);
                    tx.execute(
                        "UPDATE tracks SET file_path = ?2, file_size_bytes = ?3,
                                file_modified_at = ?4, file_created_at = ?5, updated_at = ?6
                         WHERE id = ?1",
                        params![
                            kept_id,
                            item.path,
                            item.file_size_bytes,
                            item.file_modified_at,
                            item.file_created_at,
                            &now
                        ],
                    )?;
                    // Both maps still hold the demoted path: a later file of
                    // the same size must compare against the new path, and a
                    // later pass over the demoted path must not take it back.
                    library_files.remove(&demoted);
                    library_files.add(&item.path, item.file_size_bytes);
                    existing_tracks.remove(&demoted);
                    track_copies::record_copy(
                        &tx,
                        &demoted,
                        &kept_id,
                        Some(hash),
                        track_copies::CopyOrigin::default(),
                    )?;
                    warnings.push(duplicate_file_warning("library-scan", &demoted, &item.path));
                } else {
                    track_copies::record_copy(
                        &tx,
                        &item.path,
                        &kept_id,
                        Some(hash),
                        track_copies::CopyOrigin::default(),
                    )?;
                    warnings.push(duplicate_file_warning("library-scan", &item.path, &kept));
                }
                continue;
            }
            library_files.add(&item.path, item.file_size_bytes);
            insert_scanned_track(&tx, item, &now)?;
            indexed += 1;
        }

        let scanned_paths = scanned
            .iter()
            .map(|t| t.path.as_str())
            .chain(unchanged.iter().map(|file| file.path.as_str()))
            .collect::<HashSet<_>>();
        let mut removed_tracks = remove_gone_tracks(&tx, &existing_roots, &scanned_paths)?;
        removed_tracks.extend(
            merged_duplicates
                .into_iter()
                .map(|duplicate| (duplicate.id, duplicate.waveform_peaks_path)),
        );
        let removed = removed_tracks.len();
        forget_removed_tracks(&tx, &self.db.data_dir(), &removed_tracks)?;

        tx.commit()?;
        // The files are in the library now: their rows hold the tags, and
        // the tags saved for them as listed files are not needed.
        self.library_scan_cache.forget_reads(
            scanned
                .iter()
                .map(|item| Path::new(&item.path))
                .chain(unchanged.iter().map(|file| Path::new(&file.path))),
        );

        Ok(ScanLibraryData {
            job_id: Uuid::now_v7().to_string(),
            indexed,
            updated,
            removed,
            warnings,
            status_text: self.folders_indexed_status(indexed)?,
            conflicts: None,
        })
    }

    /// The folders a scan walks: the requested ones, else the library's
    /// switched-on folders (a missing one is reported by the scan). With
    /// only an imported library switched on there's no folder to check: the
    /// scan is a no-op and the analysis that follows takes the library's
    /// tracks.
    fn roots_to_scan(&self, requested: Vec<String>) -> BackendResult<Vec<String>> {
        let requested = sanitize_source_roots(requested);
        if !requested.is_empty() {
            return Ok(requested);
        }
        let sources = LibrarySources::load(&*self.db.connect()?)?;
        let library_on = sources.rekordbox_db || sources.mixxx_db;
        if sources.roots.is_empty() && !library_on {
            return Err(BackendError::Validation(
                tr::library_error_no_source_folder(),
            ));
        }
        let roots = sources
            .roots
            .iter()
            .filter(|root| sources.is_enabled(root))
            .cloned()
            .collect::<Vec<_>>();
        if roots.is_empty() && !library_on {
            return Err(BackendError::Validation(
                tr::library_error_no_source_enabled(),
            ));
        }
        Ok(roots)
    }

    /// A folder scan's status line: the library's folder count and the
    /// tracks the scan found new.
    fn folders_indexed_status(&self, indexed: usize) -> BackendResult<String> {
        let folders = LibrarySources::load(&*self.db.connect()?)?.roots.len();
        Ok(tr::library_folders_indexed(folders, indexed).render())
    }

    /// Builds the complete library track list for a set of source roots
    /// (plus optional master.db tracks) -- NOT filtered by search query.
    /// This is the expensive, I/O-bound part (filesystem scan + DB read),
    /// shared by `compute_visible_library_tracks` below, by
    /// `browse_source_files` directly (which needs the *unfiltered* set for
    /// its whole-list totals without scanning twice) and by the source
    /// chips' analyzed status (`library_sources_data`). Sanitizes/sorts/dedups
    /// `source_roots` itself, so callers may pass raw values.
    pub(super) fn compute_all_library_tracks(
        &self,
        conn: &rusqlite::Connection,
        source_roots: &[String],
        libraries: ExternalLibraries,
    ) -> BackendResult<Arc<BuiltLibrary>> {
        let mut source_roots = sanitize_source_roots(source_roots.to_vec());
        source_roots.sort();
        if source_roots.is_empty() && !libraries.any() {
            return Ok(Arc::default());
        }
        let key = (source_roots, libraries);
        // Kept from the last build while nothing it was built from changed:
        // a search or a sort filters it instead of building it again.
        let built_from = self.library_built_from(conn)?;
        if let Some(kept) = self
            .library_built
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|kept| kept.built_from == built_from)
        {
            return Ok(Arc::clone(&kept.built));
        }
        // The window's pages load at once, each wanting the whole list: they
        // share one build.
        self.library_builds.run(key.clone(), || {
            // Read before building: a change made meanwhile builds again.
            let built_from = self.library_built_from(conn)?;
            let previous = self
                .library_built
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
                .map(|kept| Arc::clone(&kept.built));
            let built =
                Arc::new(self.build_library_tracks(conn, &key.0, key.1, previous.as_deref())?);
            let mut kept = self.library_built.lock().unwrap_or_else(|e| e.into_inner());
            // At most the library view's list, the source chips' and one per
            // imported library (the chips' analyzed status).
            if kept.len() >= 4 && !kept.contains_key(&key) {
                kept.clear();
            }
            kept.insert(
                key.clone(),
                KeptLibrary {
                    built_from,
                    built: Arc::clone(&built),
                },
            );
            Ok(built)
        })
    }

    /// What a built library list comes from: the `tracks` table's revision
    /// and the folder listings' version.
    fn library_built_from(&self, conn: &rusqlite::Connection) -> BackendResult<(i64, u64)> {
        let revision =
            conn.query_row("SELECT revision FROM tracks_revision", [], |row| row.get(0))?;
        Ok((revision, self.library_scan_cache.listings_version()))
    }

    /// `compute_all_library_tracks`' build, for sorted, deduplicated roots.
    /// With the same listings and the same library rows shown as `previous`
    /// (as during an analysis, which changes only rows' contents), only the
    /// library rows are read again.
    fn build_library_tracks(
        &self,
        conn: &rusqlite::Connection,
        source_roots: &[String],
        libraries: ExternalLibraries,
        previous: Option<&BuiltLibrary>,
    ) -> BackendResult<BuiltLibrary> {
        // Reading new files' tags is the slow part: shown as a job when it
        // takes a while. The folders aren't walked here: a folder not listed
        // yet starts from the library's rows, and is walked in the background.
        let mut progress = self.library_scan_cache.progress();
        // Read before listing: a listing started now changes it, and the
        // next build then goes through the files again.
        let listings_version = self.library_scan_cache.listings_version();
        // The source folders may change while this runs (see the tag reads).
        let mut generation = self.library_scan_cache.listings_generation();
        let mut kept_roots: Option<Vec<String>> = None;
        let listed = if source_roots.is_empty() {
            Vec::new()
        } else {
            self.library_scan_cache
                .list_audio_files(source_roots, |root| library_files_under(conn, root))?
        };
        let listed = listed
            .into_iter()
            .map(|file| (browse_path_key(&file.path.to_string_lossy()), file))
            .collect::<Vec<_>>();

        let copies = track_copies::KnownCopies::load(conn)?;
        let shown = self.library_rows_shown(conn, &listed, libraries, &copies)?;
        let mut library_rows = read_library_rows(conn, &shown.rowids)?;
        if let Some(previous) = previous.filter(|previous| {
            previous.listings_version == listings_version
                && previous.rows_signature == shown.signature
        }) && let Some(built) = previous.with_library_rows(&mut library_rows)
        {
            return Ok(built);
        }
        let indexed_by_path = library_rows
            .iter()
            .map(|(rowid, track)| (browse_path_key(&track.file_path), *rowid))
            .collect::<HashMap<_, _>>();
        let track_id_by_path = library_rows
            .values()
            .map(|track| (browse_path_key(&track.file_path), track.id.clone()))
            .collect::<HashMap<_, _>>();
        // A listed file that is a recorded copy of a track's file shows that
        // track: a folder filter finds a track through any of its files.
        let copies_by_key = copies
            .iter()
            .map(|(path, copy)| (browse_path_key(path), (path, copy)))
            .collect::<HashMap<_, _>>();
        // Per track, the listed copy it shows at when its own file isn't
        // listed: the first by path.
        let mut listed_copies = HashMap::<i64, (&str, &String)>::new();
        // Every listed recorded copy, and the files found to be copies here:
        // all but the copies a track shows at are left out of the list.
        let mut recorded_copies = Vec::<(&str, LibraryCopy)>::new();
        let mut copies_left_out = Vec::<LibraryCopy>::new();

        // A file not in the library that is a copy of one that is stays
        // hidden, as the scan never adds it. A cloud-only file is never
        // compared: reading it would download it.
        let mut indexed_files_by_size = HashMap::<u64, Vec<&ListedAudioFile>>::new();
        for (key, file) in &listed {
            if file.len > 0 && !file.cloud_only && indexed_by_path.contains_key(key) {
                indexed_files_by_size
                    .entry(file.len)
                    .or_default()
                    .push(file);
            }
        }

        // Only files not in the library have their tags read: an indexed
        // file's row already holds them.
        let not_indexed = listed
            .iter()
            .map(|(key, _)| key)
            .filter(|key| !indexed_by_path.contains_key(*key))
            .collect::<HashSet<_>>()
            .len();
        let mut tags_read = 0;
        let mut seen_paths = HashSet::<&str>::new();
        // (path key, library rowid, row, search text, path shown when not
        // the track's own)
        let mut items =
            Vec::<(&str, Option<i64>, Arc<Track>, Arc<str>, Option<String>)>::with_capacity(
                listed.len(),
            );
        let library_row =
            |rows: &mut HashMap<i64, Track>, rowid: i64, shown_path: Option<&String>| {
                rows.remove(&rowid).map(|track| {
                    let track = shown_at(track, shown_path.cloned());
                    let text = TrackQuery::search_text(&track).into();
                    (Arc::new(track), text)
                })
            };
        for (scanned_key, file) in &listed {
            // A folder inside another switched-on one lists its files again.
            if !seen_paths.insert(scanned_key) {
                continue;
            }
            if let Some(rowid) = indexed_by_path.get(scanned_key) {
                if let Some((track, text)) = library_row(&mut library_rows, *rowid, None) {
                    items.push((scanned_key, Some(*rowid), track, text, None));
                }
                continue;
            }
            if let Some(&(path, copy)) = copies_by_key.get(scanned_key)
                && copy.unchanged(
                    i64::try_from(file.len).ok(),
                    file.modified
                        .and_then(|time| crate::scanner::file_time_secs(Ok(time))),
                )
            {
                listed_copies
                    .entry(copy.track_rowid)
                    .and_modify(|first| {
                        if scanned_key.as_str() < first.0 {
                            *first = (scanned_key, path);
                        }
                    })
                    .or_insert((scanned_key, path));
                recorded_copies.push((
                    scanned_key,
                    LibraryCopy {
                        path: path.clone(),
                        kept_path: copy.track_path.clone(),
                        size_bytes: file.len,
                    },
                ));
                continue;
            }
            // A folder removed while it was being listed: its files' tags
            // aren't read for a list nobody will see.
            let now_generation = self.library_scan_cache.listings_generation();
            if now_generation != generation {
                generation = now_generation;
                kept_roots = Some(LibrarySources::load(conn)?.roots);
            }
            if kept_roots.as_ref().is_some_and(|roots| {
                !roots
                    .iter()
                    .any(|root| browse_path_matches_root(scanned_key, root))
            }) {
                continue;
            }
            let done = tags_read;
            tags_read += 1;
            // Progress counts only files actually opened: a listing that
            // reads nothing new never shows a job, however long it takes.
            let mut compared = false;
            let copy_of = indexed_files_by_size
                .get(&file.len)
                .filter(|_| !file.cloud_only)
                .and_then(|kept| {
                    kept.iter().copied().find(|kept| {
                        kept.path != file.path
                            && self.library_scan_cache.same_bytes(file, kept, |a, b| {
                                compared = true;
                                track_matching::same_file_bytes(a, b)
                            })
                    })
                });
            let is_copy = copy_of.is_some();
            if compared {
                progress.step(ListingStep::Comparing {
                    done,
                    total: not_indexed,
                });
            } else if !(is_copy || self.library_scan_cache.is_scanned(file)) {
                progress.step(ListingStep::ReadingTags {
                    done,
                    total: not_indexed,
                });
            }
            if let Some(kept) = copy_of {
                copies_left_out.push(LibraryCopy {
                    path: file.path.to_string_lossy().into_owned(),
                    kept_path: kept.path.to_string_lossy().into_owned(),
                    size_bytes: file.len,
                });
                continue;
            }
            let track = listed_file_track(self.library_scan_cache.scan(file)?);
            let text = TrackQuery::search_text(&track).into();
            items.push((scanned_key, None, Arc::new(track), text, None));
        }

        // Tracks whose own file isn't listed, at their listed copy. A track
        // whose own file is listed was taken above and shows there.
        let mut listed_copies = listed_copies.into_iter().collect::<Vec<_>>();
        listed_copies.sort_unstable();
        let mut shown_copies = HashSet::<&str>::new();
        for (rowid, (key, path)) in listed_copies {
            if let Some((track, text)) = library_row(&mut library_rows, rowid, Some(path)) {
                items.push((key, Some(rowid), track, text, Some(path.clone())));
                shown_copies.insert(key);
            }
        }
        copies_left_out.extend(
            recorded_copies
                .into_iter()
                .filter(|(key, _)| !shown_copies.contains(key))
                .map(|(_, copy)| copy),
        );
        copies_left_out.sort_by(|a, b| a.path.cmp(&b.path));
        // The listing can be the first to see a copy (a file copied while the
        // app was closed, or between scans). Record it like the scan does, so
        // the track can still move to it when its own file goes.
        for copy in &copies_left_out {
            if copies.get(&copy.path).is_some() {
                continue;
            }
            let Some(track_id) = track_id_by_path.get(&browse_path_key(&copy.kept_path)) else {
                continue;
            };
            track_copies::record_copy(
                conn,
                &copy.path,
                track_id,
                None,
                track_copies::CopyOrigin::default(),
            )?;
        }

        // The enabled libraries' tracks outside the listed folders. A track
        // whose own file is a source folder's (one not shown) shows at the
        // path its library lists, a copy of that file.
        let configured_roots = LibrarySources::load(conn)?.roots;
        let mut library_copies = HashMap::<i64, &String>::new();
        for (path, copy) in copies.iter().filter(|(_, copy)| {
            (copy.origin.rekordbox && libraries.rekordbox_db)
                || (copy.origin.mixxx && libraries.mixxx_db)
        }) {
            library_copies
                .entry(copy.track_rowid)
                .and_modify(|first| *first = (*first).min(path))
                .or_insert(path);
        }
        let mut library_keys = Vec::new();
        for rowid in &shown.rowids {
            if let Some(track) = library_rows.get(rowid)
                && libraries.includes(track)
            {
                let shown_path = library_copies.get(rowid).copied().filter(|_| {
                    configured_roots
                        .iter()
                        .any(|root| browse_path_matches_root(&track.file_path, root))
                });
                let key = browse_path_key(shown_path.unwrap_or(&track.file_path));
                library_keys.push((key, *rowid, shown_path));
            }
        }
        for (key, rowid, shown_path) in &library_keys {
            if seen_paths.insert(key)
                && let Some((track, text)) = library_row(&mut library_rows, *rowid, *shown_path)
            {
                items.push((key, Some(*rowid), track, text, shown_path.cloned()));
            }
        }

        items.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.2.id.cmp(&b.2.id)));
        // The next run of the app opens only files new or changed by then.
        self.library_scan_cache.save_new_reads();

        let mut built = BuiltLibrary {
            copies: copies_left_out,
            listings_version,
            rows_signature: shown.signature,
            ..BuiltLibrary::default()
        };
        for (_, rowid, track, text, shown_path) in items {
            built.push(rowid, track, text, shown_path);
        }
        Ok(built)
    }

    /// The library rows a list of `listed` files shows -- those at a listed
    /// path or with a recorded copy at one, and the enabled libraries' --
    /// reading only the `file_path` index, and their signature: which rows,
    /// at which paths (copies included).
    fn library_rows_shown(
        &self,
        conn: &rusqlite::Connection,
        listed: &[(String, ListedAudioFile)],
        libraries: ExternalLibraries,
        copies: &track_copies::KnownCopies,
    ) -> BackendResult<LibraryRows> {
        use std::hash::{Hash, Hasher};
        let listed_keys = listed
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<HashSet<_>>();
        let mut shown = Vec::new();
        {
            let mut stmt = conn.prepare_cached("SELECT rowid, file_path FROM tracks")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if let Ok(path) = row.get_ref(1)?.as_str()
                    && listed_keys.contains(browse_path_key(path).as_str())
                {
                    shown.push((row.get::<_, i64>(0)?, path.to_string()));
                }
            }
        }
        for (path, copy) in copies.iter() {
            let listed_copy = listed_keys.contains(browse_path_key(path).as_str());
            let library_copy = (copy.origin.rekordbox && libraries.rekordbox_db)
                || (copy.origin.mixxx && libraries.mixxx_db);
            if listed_copy || library_copy {
                shown.push((copy.track_rowid, path.clone()));
            }
        }
        if libraries.any() {
            let mut stmt = conn.prepare_cached(
                "SELECT rowid, file_path FROM tracks \
                 WHERE (?1 AND COALESCE(rekordbox_db_source, 0) != 0) \
                    OR (?2 AND COALESCE(mixxx_db_source, 0) != 0)",
            )?;
            let rows = stmt
                .query_map(params![libraries.rekordbox_db, libraries.mixxx_db], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?;
            for row in rows {
                shown.push(row?);
            }
        }
        shown.sort_unstable();
        shown.dedup();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        shown.hash(&mut hasher);
        Ok(LibraryRows {
            rowids: shown.into_iter().map(|(rowid, _)| rowid).collect(),
            signature: hasher.finish(),
        })
    }

    /// The library as its sources are set (`LibrarySources`: the switched-on
    /// folders that are present, plus the switched-on imported libraries)
    /// matching a search query -- the list `browse_source_files` pages. Shared
    /// by every library listing (select all, add selection, selection time,
    /// the analysis scope and its live library total), so they all stay
    /// consistent by construction.
    pub(super) fn compute_visible_library_tracks(
        &self,
        conn: &rusqlite::Connection,
        query: &str,
    ) -> BackendResult<Vec<Track>> {
        let sources = LibrarySources::load(conn)?;
        let built =
            self.compute_all_library_tracks(conn, &sources.listed_roots(), sources.external())?;
        Ok(built.matching(&TrackQuery::new(query)).cloned().collect())
    }

    pub fn browse_source_files(
        &self,
        req: BrowseSourceFilesRequest,
    ) -> BackendResult<BrowseSourceFilesData> {
        let conn = self.db.connect()?;
        let sources = LibrarySources::load(&conn)?;
        let mut source_roots = sources.listed_roots();
        source_roots.sort();
        let libraries = sources.external();
        if source_roots.is_empty() && !libraries.any() {
            return Ok(BrowseSourceFilesData {
                total: 0,
                items: Vec::new(),
                total_duration_ms: 0,
                duration_unknown_count: 0,
                list_track_count: 0,
                list_size_bytes: 0,
                list_summary_text: track_list_summary(0, 0),
                list_copies_text: None,
                duration_text: crate::utils::track_list_total_time(
                    0,
                    0,
                    crate::utils::LeftOut::NotAnalyzed,
                ),
            });
        }

        let query = TrackQuery::new(&req.query);
        let sort =
            TrackSort::new(req.sort_by.as_deref(), req.sort_dir.as_deref()).keeping(&req.sorted_as);

        let built = self.compute_all_library_tracks(&conn, &source_roots, libraries)?;
        let (list_track_count, list_size_bytes) = list_totals(
            &built
                .tracks
                .iter()
                .map(|track| &**track)
                .collect::<Vec<_>>(),
        );

        let mut items = built.matching(&query).collect::<Vec<_>>();
        // Client-driven column sort, applied server-side so it spans the whole
        // library, not just the page already loaded. Stable, so equal keys keep
        // the natural file-path order from compute_all_library_tracks.
        sort.apply(&mut items);

        let (total_duration_ms, duration_unknown_count) =
            duration_totals_where(items.iter().copied(), library_length_known);

        let total = items.len();
        let range = super::track_list::page_range(total, req.offset, req.limit);
        let mut page_items = items
            .into_iter()
            .skip(range.start)
            .take(range.len())
            .cloned()
            .collect::<Vec<_>>();
        // Only the page's rows read their waveforms, as a USB page does.
        page_items.iter_mut().for_each(load_waveform_previews);
        apply_frontend_track_fields(&conn, &mut page_items)?;
        Ok(BrowseSourceFilesData {
            total,
            items: page_items,
            total_duration_ms,
            duration_unknown_count,
            list_track_count,
            list_size_bytes,
            list_summary_text: track_list_summary(list_track_count, list_size_bytes),
            list_copies_text: built.copies_text(),
            duration_text: crate::utils::track_list_total_time(
                total_duration_ms,
                duration_unknown_count,
                crate::utils::LeftOut::NotAnalyzed,
            ),
        })
    }

    /// Writes each identical copy the library list leaves out to the Event
    /// Log, with the file the library uses ("Same file in multiple places"), from
    /// the list as built: no file is read. Returns how many there were.
    pub fn log_library_copies(&self) -> BackendResult<usize> {
        let conn = self.db.connect()?;
        let sources = LibrarySources::load(&conn)?;
        let built =
            self.compute_all_library_tracks(&conn, &sources.listed_roots(), sources.external())?;
        for copy in &built.copies {
            duplicate_file_warning("library", &copy.path, &copy.kept_path);
        }
        Ok(built.copies.len())
    }

    pub fn resolve_track_identity(
        &self,
        req: ResolveTrackIdentityRequest,
    ) -> BackendResult<ResolveTrackIdentityData> {
        let file_path = req.file_path.as_deref().unwrap_or("").trim();
        let usb_root = req.usb_root.as_deref().unwrap_or("").trim();
        let usb_analysis_path = req.usb_analysis_path.as_deref().unwrap_or("").trim();
        let path_is_selected_usb = !file_path.is_empty()
            && !usb_root.is_empty()
            && browse_path_matches_root(file_path, usb_root);
        let path_has_usb_marker = !usb_analysis_path.is_empty() || path_is_selected_usb;

        let resolve_request = || ResolvePlaybackSourceRequest {
            title: req.title.clone(),
            artist: req.artist.clone(),
            album: req.album.clone(),
            bpm: req.bpm,
            file_path: req.file_path.clone(),
            file_size_bytes: req.file_size_bytes,
            track_id: req.track_id.clone(),
        };

        let resolved = self.resolve_playback_source(resolve_request())?;
        if resolved.matched_by == TrackMatch::SelfId {
            return Ok(ResolveTrackIdentityData {
                track_id: resolved.track_id,
                resolved_by: resolved.matched_by.into(),
                materialized: false,
                track: None,
            });
        }

        let conn = self.db.connect()?;
        if !file_path.is_empty()
            && !path_has_usb_marker
            && let Ok(track_id) = index_listed_file_at(&conn, file_path)
        {
            let track = track_rows(&conn, std::slice::from_ref(&track_id))?.pop();
            return Ok(ResolveTrackIdentityData {
                track_id: Some(track_id),
                resolved_by: ResolvedBy::Materialized,
                materialized: true,
                track,
            });
        }

        Ok(ResolveTrackIdentityData {
            track_id: resolved.track_id,
            resolved_by: resolved.matched_by.into(),
            materialized: false,
            track: None,
        })
    }

    /// The selected ids as `tracks` rows. A browse-only row (a file the
    /// scan lists but hasn't indexed, `id == file_path`) is indexed first
    /// ([`index_listed_file_at`]), as adding it to a playlist does, and
    /// listed in `replaced`. An id that
    /// is neither is left out. Used by Convert… and Reanalyze.
    pub(crate) fn index_listed_track_ids(
        &self,
        conn: &rusqlite::Connection,
        ids: &[String],
        replaced: &mut Vec<crate::models::ReplacedTrackRow>,
    ) -> BackendResult<Vec<String>> {
        let mut out = Vec::with_capacity(ids.len());
        let mut seen = HashSet::new();
        for id in ids.iter().filter_map(|id| crate::utils::non_blank(id)) {
            if !seen.insert(id.to_string()) {
                continue;
            }
            if super::playlists::track_id_exists(conn, id)? {
                out.push(id.to_string());
                continue;
            }
            if !stored_file_path(id).is_file() {
                continue;
            }
            let track_id = index_listed_file_at(conn, id)?;
            replaced.push(crate::models::ReplacedTrackRow {
                previous_id: id.to_string(),
                track_id: track_id.clone(),
            });
            out.push(track_id);
        }
        Ok(out)
    }
}

/// Stores `item` the way a folder scan stores it: the track already at that
/// path is updated from the file, the track whose recorded copy it is stands
/// in, else a new track is added. Shared by [`index_listed_file_at`] and the
/// M3U import, so an import stores exactly what a scan of the same file
/// stores.
pub(super) fn store_scanned_track(
    conn: &rusqlite::Connection,
    item: &ScannedTrack,
    now: &str,
) -> BackendResult<String> {
    let existing_id = conn
        .query_row(
            "SELECT id FROM tracks WHERE file_path = ?1 LIMIT 1",
            params![item.path],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if let Some(id) = existing_id {
        update_scanned_track(conn, &id, item, now)?;
        return Ok(id);
    }
    if let Some(track_id) = track_copies::copy_track_id(conn, &item.path)? {
        let track_path: String = conn.query_row(
            "SELECT file_path FROM tracks WHERE id = ?1",
            params![track_id],
            |row| row.get(0),
        )?;
        if track_copies::same_file_on_disk(&item.path, &track_path) {
            update_scanned_track(conn, &track_id, item, now)?;
        }
        return Ok(track_id);
    }
    insert_scanned_track(conn, item, now)
}

/// The library track of the audio file at `path`, read from the file and
/// stored as a folder scan stores it ([`store_scanned_track`]): the track
/// already at that path (its row read again from the file), the track whose
/// recorded copy it is, else a new track. For a file the library lists but
/// holds no track for yet (`id == file_path`), when it's added to a playlist,
/// analyzed or converted.
pub(crate) fn index_listed_file_at(
    conn: &rusqlite::Connection,
    path: &str,
) -> BackendResult<String> {
    let path = stored_file_path(path);
    if !path.is_file() {
        return Err(BackendError::NotFound(
            tr::library_error_source_file_missing(path.to_string_lossy()),
        ));
    }
    let item = crate::scanner::scan_audio_file(path)?;
    let now = now();
    store_scanned_track(conn, &item, &now)
}

/// The library rows of `ids` (unknown ids are left out), sorted by id, whole
/// and as the track tables show them: with the waveform preview and the
/// display fields. Every command that changes a track answers with these, and
/// the frontend swaps the row in as it is.
pub(crate) fn track_rows(conn: &rusqlite::Connection, ids: &[String]) -> BackendResult<Vec<Track>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; ids.len()].join(", ");
    let sql = format!("SELECT {TRACK_COLS} FROM tracks WHERE id IN ({placeholders})");
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(params_from_iter(ids.iter()), |row| row_to_track(row, true))?;
    let mut found = rows.collect::<Result<Vec<_>, _>>()?;
    found.sort_by(|a, b| a.id.cmp(&b.id));
    apply_frontend_track_fields(conn, &mut found)?;
    Ok(found)
}

/// Finds a single high-confidence local-track match for a USB-sourced
/// fingerprint. Duration must agree when available, and an exact file size
/// must be known on both sides. Missing sizes are read from file metadata
/// when possible; fingerprinting alone is text-only (title/artist/album).
/// Different known file formats are rejected even if the text and file facts
/// match: alternate file formats serve different players and remain separate.
/// Returns `None` (no match) whenever zero or more than one candidate
/// survives -- a spurious extra placeholder row is a strictly safer failure
/// mode than silently linking the wrong audio file. Candidates whose own
/// `file_path` falls under a known (untainted) USB root are skipped
/// entirely: a placeholder row matching another placeholder is never a
/// genuine match.
pub(crate) fn find_confident_fingerprint_match(
    conn: &rusqlite::Connection,
    fingerprint: &str,
    incoming_path: &str,
    incoming_duration_ms: Option<i64>,
    incoming_file_size_bytes: Option<i64>,
    usb_root_paths: &[String],
) -> BackendResult<Option<String>> {
    if fingerprint.trim().is_empty() {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT id, file_path, duration_ms, file_size_bytes FROM tracks WHERE match_fingerprint = ?1",
    )?;
    let rows: Vec<(String, String, Option<i64>, Option<i64>)> = stmt
        .query_map(params![fingerprint], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;

    let incoming_size =
        super::track_matching::file_size_for_match(incoming_path, incoming_file_size_bytes);
    let Some(incoming_size) = incoming_size else {
        return Ok(None);
    };
    // Tracks with a transcode of the incoming file's format and exact size:
    // the incoming file is that transcode (exported in its place).
    let transcode_ids = match crate::audio::format_ext_from_path(incoming_path) {
        Some(ext) => super::transcode_export::track_ids_with_transcode(
            conn,
            &ext,
            incoming_size,
            incoming_duration_ms,
        )?,
        None => Vec::new(),
    };
    let mut passing = Vec::new();
    for (id, path, cand_duration, cand_size) in rows {
        if usb_root_paths
            .iter()
            .any(|root| browse_path_matches_root(&path, root))
        {
            continue;
        }
        if transcode_ids.contains(&id)
            || library_metadata_candidate_compatible(
                incoming_path,
                &path,
                incoming_duration_ms,
                cand_duration,
                Some(incoming_size),
                cand_size,
            )
        {
            passing.push(id);
        }
    }

    if passing.len() == 1 {
        Ok(passing.into_iter().next())
    } else {
        Ok(None)
    }
}

pub(crate) fn row_to_track(
    row: &rusqlite::Row<'_>,
    include_previews: bool,
) -> rusqlite::Result<Track> {
    let file_path: String = row.get(7)?;
    let artwork_path: Option<String> = row.get(14)?;
    let waveform_peaks_path: Option<String> = row.get(15)?;
    let bpm_analyzer: Option<String> = row.get(16)?;
    // Skip artwork base64 data URL for local tracks - the frontend uses
    // artworkPath via Tauri's asset protocol (convertFileSrc) instead.
    // Embedding full images as data URLs in JSON causes IPC/memory crashes
    // when hydrating many tracks at once.
    let is_rekordbox_db = row.get::<_, i64>(19).unwrap_or(0) != 0;
    let artwork_data_url: Option<String> = None;

    let bpm: Option<f64> = row.get(5)?;
    let duration_ms: Option<u64> = row.get(13)?;
    // Pure DB-column math, correct for every caller (no separate pass).
    let analysis_ready = has_core_analysis_fields(waveform_peaks_path.as_deref(), bpm, duration_ms);

    let format_ext: Option<String> = row
        .get::<_, Option<String>>(9)?
        .or_else(|| crate::audio::format_ext_from_path(&file_path));
    let sample_rate_hz: Option<u32> = row.get(10)?;
    let bit_depth: Option<u8> = row.get(11)?;
    let bitrate_kbps: Option<u32> = row.get(12)?;
    let wav_extensible_kind: Option<String> = row.get("wav_extensible_kind").unwrap_or(None);
    let loudness_lufs: Option<f64> = row.get("loudness_lufs").unwrap_or(None);
    let peak_dbfs: Option<f64> = row.get("peak_dbfs").unwrap_or(None);
    let format_compat = format_compat::compute_track_format_compat(
        format_ext.as_deref(),
        sample_rate_hz,
        bit_depth,
        bitrate_kbps,
        wav_extensible_kind.as_deref(),
        loudness_lufs,
        peak_dbfs,
    );

    let mut track = Track {
        id: row.get(0)?,
        entry_id: None,
        title: row.get(1)?,
        artist: row.get(2)?,
        album: row.get(3)?,
        year: row
            .get::<_, Option<u32>>("release_year")
            .unwrap_or(None)
            .filter(|year| *year > 0),
        genre: row
            .get::<_, Option<String>>("genre")
            .unwrap_or(None)
            .map(|genre| genre.trim().to_string())
            .filter(|genre| !genre.is_empty()),
        rating: super::track_metadata::rating_byte(row.get("rating").unwrap_or(None)),
        color_id: super::track_metadata::color_byte(row.get("color_id").unwrap_or(None)),
        track_number: row.get(4)?,
        bpm,
        bpm_min: row.get("bpm_min").unwrap_or(None),
        bpm_max: row.get("bpm_max").unwrap_or(None),
        bpm_analyzer,
        bpm_source_text: None,
        key_source_text: None,
        key: row.get(6)?,
        key_source: row.get("tonality_source").unwrap_or(None),
        file_size_bytes: row.get(8)?,
        // Backend-owned: every track-returning command guarantees a format on
        // the wire. Fall back to the file-path extension for legacy NULL rows
        // and import paths that don't set the column (master.db, USB merge).
        format_ext,
        file_path,
        sample_rate_hz,
        bit_depth,
        bitrate_kbps,
        sample_rate_text: None,
        bit_depth_text: None,
        wav_extensible_kind,
        duration_ms,
        duration_text: None,
        artwork_path,
        artwork_data_url,
        waveform_peaks_path,
        waveform_preview: None,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
        rekordbox_db_source: is_rekordbox_db,
        mixxx_db_source: row.get::<_, i64>("mixxx_db_source").unwrap_or(0) != 0,
        m3u_source: row.get::<_, i64>("m3u_source").unwrap_or(0) != 0,
        // Filled in by callers that expose Track to the frontend (see
        // apply_frontend_track_fields); internal-only callers leave this false.
        is_usb_path: false,
        key_display: None,
        key_color: None,
        analysis_ready,
        format_compat,
        transcodes: Vec::new(),
        export_file: None,
        file_source: None,
        loudness_lufs,
        peak_dbfs,
        cue_count: row.get("cue_count").unwrap_or(0),
        grid_edited: row.get("grid_edited").unwrap_or(false),
        edit_mark: None,
    };
    if include_previews {
        load_waveform_previews(&mut track);
    }
    Ok(track)
}

/// The row's small waveform for the track tables, read from its analysis
/// bundle the same way whoever drew it (rekordbox or this app): see
/// `load_waveform_preview_from_analysis_path`.
pub(crate) fn load_waveform_previews(track: &mut Track) {
    let Some(path) = track.waveform_peaks_path.as_deref().map(Path::new) else {
        return;
    };
    track.waveform_preview = load_waveform_preview_from_analysis_path(path);
}

impl BackendService {
    pub(super) fn backfill_track_fingerprints(&self) -> BackendResult<()> {
        let conn = self.db.connect()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, title, artist, album FROM tracks WHERE match_fingerprint IS NULL OR match_fingerprint = ''",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        let pending = rows.collect::<Result<Vec<_>, _>>()?;
        for (id, title, artist, album) in pending {
            let fp = build_track_match_fingerprint(&title, &artist, album.as_deref());
            conn.execute(
                "UPDATE tracks SET match_fingerprint = ?1 WHERE id = ?2",
                params![fp, id],
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(title: &str, artist: &str, album: &str, track_number: Option<u32>) -> NameTags {
        NameTags {
            title: title.to_string(),
            artist: artist.to_string(),
            album: album.to_string(),
            track_number,
        }
    }

    #[cfg(unix)]
    #[test]
    fn store_scanned_track_heals_a_same_file_copy_row() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        let alias_dir = dir.path().join("alias");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::fs::create_dir_all(&alias_dir).unwrap();
        let real = real_dir.join("track.mp3");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/noart/track_no_art.mp3"),
            &real,
        )
        .unwrap();
        let alias = alias_dir.join("alias.mp3");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let svc = crate::service::BackendService::new(dir.path().join("data")).unwrap();
        let conn = svc.db.connect().unwrap();
        let real_item = crate::scanner::scan_audio_file(&real).unwrap();
        let id = store_scanned_track(&conn, &real_item, "now").unwrap();
        let alias_item = crate::scanner::scan_audio_file(&alias).unwrap();
        let (size, modified) = track_copies::file_stamp(&alias_item.path).unwrap();
        conn.execute(
            "INSERT INTO track_file_copies (file_path, track_id, file_size_bytes,
               file_modified_at, content_hash, found_at)
             VALUES (?1, ?2, ?3, ?4, 'h', 'now')",
            rusqlite::params![alias_item.path, id, size, modified],
        )
        .unwrap();

        let healed = store_scanned_track(&conn, &alias_item, "now").unwrap();

        assert_eq!(healed, id);
        let copies: i64 = conn
            .query_row("SELECT COUNT(*) FROM track_file_copies", [], |r| r.get(0))
            .unwrap();
        assert_eq!(copies, 0);
        let track_path: String = conn
            .query_row(
                "SELECT file_path FROM tracks WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(track_path, real_item.path);
    }

    #[test]
    fn a_leading_number_scores_when_it_is_the_tracks_number() {
        let tags = tags("Track", "Artist", "Album", Some(3));
        assert!(name_evidence("/x/03 - Track.mp3", &tags).number);
        assert!(!name_evidence("/x/04 - Track.mp3", &tags).number);
        assert!(!name_evidence("/x/copy of Track.mp3", &tags).number);
    }

    #[test]
    fn a_leading_number_still_scores_with_no_number_to_compare() {
        let tags = tags("copy of track", "", "", None);
        assert!(name_evidence("/x/03 - copy of track.mp3", &tags).number);
        assert!(!name_evidence("/x/copy of track.mp3", &tags).number);
    }

    #[test]
    fn the_title_must_appear_as_whole_words() {
        let tags = tags("Test Track 1", "", "", None);
        assert!(name_evidence("/x/01 - Test Track 1.mp3", &tags).title);
        assert!(!name_evidence("/x/01 - Test Track 10.mp3", &tags).title);
        assert!(!name_evidence("/x/01 - Tes Track 1.mp3", &tags).title);
    }

    #[test]
    fn a_name_with_more_of_the_tags_scores_higher() {
        let tags = tags("Track", "Artist", "Album", Some(1));
        let tagged = name_evidence("/x/Artist - Album - 01 - Track.mp3", &tags);
        let copy = name_evidence("/x/copy of track.mp3", &tags);
        assert!(tagged > copy);
        assert!(copy > NameEvidence::default());
    }

    // More matches win whatever they are: a name with the number and the
    // title beats one with only the album, and only then does the number
    // count first.
    #[test]
    fn the_name_with_more_matches_wins_before_which_ones() {
        let tags = tags("Track", "Artist", "Album", Some(1));
        let numbered = name_evidence("/x/01 - Track.mp3", &tags);
        let album_only = name_evidence("/x/Album.mp3", &tags);
        assert!(album_only.album && !album_only.title);
        assert!(numbered > album_only);
        let numbered_album = name_evidence("/x/01 - Album.mp3", &tags);
        let titled_album = name_evidence("/x/Track - Album.mp3", &tags);
        assert!(
            numbered_album > titled_album,
            "two each: the number ranks first"
        );
        let title_only = name_evidence("/x/copy of track.mp3", &tags);
        assert!(titled_album > title_only);
    }
}
