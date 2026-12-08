//! Track library: scanning, search, listing, browsing, track identity and paging.

use crate::utils::track_list_summary;
use std::collections::{HashMap, HashSet};

use super::track_copies;
use super::*;
use crate::i18n::{Text, tr};
use crate::scanner::{ListedAudioFile, ListingStep, ScannedTrack};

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

/// "Same file in two places": `duplicate` is a byte-identical copy of the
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
        &tr::library_warning_duplicate_file(duplicate_path, kept_path),
    )
}

/// The library's files by size: the candidates a newly found file is compared
/// against for a byte-identical copy, and the groups
/// [`merge_identical_library_tracks`] looks through.
#[derive(Default)]
pub(super) struct LibraryFilesBySize(HashMap<i64, Vec<String>>);

impl LibraryFilesBySize {
    /// Scanned files already in the library, with the scan's sizes.
    fn from_scan(scanned: &[ScannedTrack], existing: &ExistingTracksByPath) -> Self {
        let mut files = Self::default();
        for item in scanned {
            if existing.contains_key(&item.path) {
                files.add(&item.path, item.file_size_bytes);
            }
        }
        files
    }

    /// Every library track's file, for an import: the stored size, else the
    /// file's own (imported tracks often have none stored). Files that are
    /// gone are left out.
    pub(super) fn from_tracks(conn: &rusqlite::Connection) -> BackendResult<Self> {
        let mut stmt = conn.prepare("SELECT file_path, file_size_bytes FROM tracks")?;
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
    pub(super) fn identical_to(&self, path: &str, size: Option<i64>) -> Option<(String, String)> {
        self.0.get(&size?)?.iter().find_map(|other| {
            (other.as_str() != path)
                .then(|| {
                    track_matching::same_file_bytes_hash(Path::new(path), Path::new(other.as_str()))
                })
                .flatten()
                .map(|hash| (other.clone(), hash))
        })
    }

    pub(super) fn add(&mut self, path: &str, size: Option<i64>) {
        if let Some(size) = size.filter(|&size| size > 0) {
            self.0.entry(size).or_default().push(path.to_string());
        }
    }

    fn remove(&mut self, path: &str) {
        for paths in self.0.values_mut() {
            paths.retain(|other| other != path);
        }
    }
}

/// A file's size on disk, `None` when it can't be read.
pub(super) fn file_size(path: &str) -> Option<i64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| i64::try_from(meta.len()).ok())
}

/// A library track folded into a byte-identical copy's track.
pub(super) struct MergedDuplicateTrack {
    pub id: String,
    pub file_path: String,
    pub waveform_peaks_path: Option<String>,
    pub kept_id: String,
    pub kept_path: String,
}

/// Folds library tracks whose files (same-size groups of `files`) are
/// byte-identical into one track. The kept track is the one with cues, then
/// the one in more playlists, then the oldest. A folded track's file is
/// recorded as a copy of the kept track's (`track_copies`), and the kept
/// track takes its library flags. With `only`, just the groups holding one
/// of those files (an import's). Returns the removed tracks.
pub(super) fn merge_identical_library_tracks(
    tx: &rusqlite::Transaction<'_>,
    files: &LibraryFilesBySize,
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
                t.rekordbox_db_source, t.mixxx_db_source
         FROM tracks t WHERE t.file_path = ?1",
    )?;

    let mut merged = Vec::new();
    let groups = files.0.values().filter(|paths| {
        paths.len() > 1 && only.is_none_or(|only| paths.iter().any(|path| only.contains(path)))
    });
    for paths in groups {
        let mut group = Vec::<Row>::new();
        for path in paths {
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
            let kept = group.remove(0);
            let mut copies = Vec::new();
            let mut rest = Vec::new();
            for row in group {
                match track_matching::same_file_bytes_hash(
                    Path::new(&kept.path),
                    Path::new(&row.path),
                ) {
                    Some(hash) => copies.push((row, hash)),
                    None => rest.push(row),
                }
            }
            for (copy, hash) in copies {
                merge_track_into(tx, &copy.id, &kept.id)?;
                // The kept track is in the folded one's libraries too.
                tx.execute(
                    "UPDATE tracks SET rekordbox_db_source = MAX(rekordbox_db_source, ?2),
                            mixxx_db_source = MAX(mixxx_db_source, ?3)
                     WHERE id = ?1",
                    params![kept.id, copy.origin.rekordbox, copy.origin.mixxx],
                )?;
                track_copies::record_copy(tx, &copy.path, &kept.id, Some(hash), copy.origin)?;
                merged.push(MergedDuplicateTrack {
                    id: copy.id,
                    file_path: copy.path,
                    waveform_peaks_path: copy.waveform_peaks_path,
                    kept_id: kept.id.clone(),
                    kept_path: kept.path.clone(),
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
    /// Which library's flag (`rekordbox_db_source` / `mixxx_db_source`) the
    /// kept track gets.
    source_flag_column: &'static str,
    /// Built on the first new file.
    files: Option<LibraryFilesBySize>,
    /// Every file this import met, new or already in the library.
    imported: HashSet<String>,
    pub warnings: Vec<WarningEntry>,
    /// Extra copies found: new files not added plus tracks merged.
    pub found: usize,
}

impl ImportedFileCopies {
    pub(super) fn new(source: &'static str, source_flag_column: &'static str) -> Self {
        debug_assert!(matches!(
            source_flag_column,
            "rekordbox_db_source" | "mixxx_db_source"
        ));
        Self {
            source,
            source_flag_column,
            files: None,
            imported: HashSet::new(),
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
        let (kept_id, kept_path) = match track_copies::copy_track_id(tx, path)? {
            Some(kept_id) => {
                track_copies::mark_copy_origin(tx, path, origin)?;
                let kept_path = tx.query_row(
                    "SELECT file_path FROM tracks WHERE id = ?1",
                    params![kept_id],
                    |row| row.get::<_, String>(0),
                )?;
                (kept_id, kept_path)
            }
            None => {
                if self.files.is_none() {
                    self.files = Some(LibraryFilesBySize::from_tracks(tx)?);
                }
                let files = self.files.as_ref().expect("just built");
                let Some((kept_path, hash)) = files.identical_to(path, file_size(path)) else {
                    return Ok(None);
                };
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
                track_copies::record_copy(tx, path, &kept_id, Some(hash), origin)?;
                (kept_id, kept_path)
            }
        };
        tx.execute(
            &format!(
                "UPDATE tracks SET {} = 1 WHERE id = ?1",
                self.source_flag_column
            ),
            params![kept_id],
        )?;
        self.warnings
            .push(duplicate_file_warning(self.source, path, &kept_path));
        self.found += 1;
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
        let files = LibraryFilesBySize::from_tracks(tx)?;
        let merged = merge_identical_library_tracks(tx, &files, Some(&self.imported))?;
        let mut kept_ids = HashMap::new();
        let mut removed = Vec::new();
        for duplicate in merged {
            self.warnings.push(duplicate_file_warning(
                self.source,
                &duplicate.file_path,
                &duplicate.kept_path,
            ));
            self.found += 1;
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
    let analysis_dir = data_dir.join("analysis");
    let waveform_dir = analysis_dir.join("waveforms");
    for dat in removed.iter().filter_map(|(_, waveform)| {
        waveform
            .as_deref()
            .and_then(|p| local_cache_bundle_dat(&waveform_dir, Path::new(p.trim())))
    }) {
        let still_referenced: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE waveform_peaks_path = ?1)",
            params![dat.to_string_lossy()],
            |row| row.get(0),
        )?;
        if !still_referenced {
            remove_bundle_files(&dat);
        }
    }
    // A cover copy is `<id>.<ext>`: the scan writes .jpg, an import keeps the
    // image's own extension.
    let ids: HashSet<&str> = removed.iter().map(|(id, _)| id.as_str()).collect();
    if let Ok(entries) = std::fs::read_dir(analysis_dir.join("artwork")) {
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
/// `into_id`, then deletes `from_id` (its cues go with it). A playlist already holding
/// `into_id` keeps a single entry.
pub(crate) fn merge_track_into(
    tx: &rusqlite::Transaction<'_>,
    from_id: &str,
    into_id: &str,
) -> BackendResult<()> {
    tx.execute(
        "DELETE FROM playlist_tracks
         WHERE track_id = ?1
           AND playlist_id IN (SELECT playlist_id FROM playlist_tracks WHERE track_id = ?2)",
        params![from_id, into_id],
    )?;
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
    path_key_under_root(&browse_path_key(file_path), &browse_root_key(root))
}

/// A source folder's key for `path_key_under_root`.
pub(super) fn browse_root_key(root: &str) -> String {
    browse_path_key(root).trim_end_matches('/').to_string()
}

/// Whether a path's key (`browse_path_key`) is the root's or lies under it.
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
            .filter(move |(_, text)| query.as_str().is_empty() || query.matches_text(text))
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
        let mut stmt = conn.prepare(&format!(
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
        title: scanned.title,
        artist: scanned.artist,
        album: scanned.album,
        year: scanned.release_year,
        genre: scanned.genre,
        track_number: scanned.track_number,
        bpm: None,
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
        is_usb_path: false,
        // Freshly scanned, not yet indexed -- no analysis.
        analysis_ready: false,
        format_compat,
        transcodes: Vec::new(),
        export_file: None,
        file_source: None,
    }
}

/// Whether a library row's length counts toward a "Total time": an analyzed
/// track's, or a rekordbox library track's own.
pub(super) fn library_length_known(track: &Track) -> bool {
    has_core_analysis(track)
        || (track.rekordbox_db_source && track.duration_ms.is_some_and(|d| d > 0))
}

impl BackendService {
    /// `roots` may have changed: the next library listing walks them again,
    /// and only them.
    pub(crate) fn forget_source_folder_listings(&self, roots: &[String]) {
        self.library_scan_cache.forget_listings(roots);
    }

    /// Walks the source folders again in the background, the library pages
    /// keeping the old listings meanwhile; `on_changed` when a folder's
    /// files changed.
    pub fn refresh_source_folder_listings(&self, on_changed: impl Fn() + Send + 'static) {
        self.library_scan_cache
            .refresh_listings_in_background(on_changed);
    }

    pub fn scan_library(&self, req: ScanLibraryRequest) -> BackendResult<ScanLibraryData> {
        let mut source_roots = sanitize_source_roots(req.source_roots);
        if source_roots.is_empty() {
            // The library's switched-on folders; a missing one is reported in
            // `not_found` below.
            // With only an imported library switched on there's no folder to
            // check: the scan is a no-op and the analysis that follows takes
            // the library's tracks.
            let sources = LibrarySources::load(&*self.db.connect()?)?;
            let library_on = sources.rekordbox_db || sources.mixxx_db;
            if sources.roots.is_empty() && !library_on {
                return Err(BackendError::Validation(
                    tr::library_error_no_source_folder(),
                ));
            }
            source_roots = sources
                .roots
                .iter()
                .filter(|root| sources.is_enabled(root))
                .cloned()
                .collect();
            if source_roots.is_empty() && !library_on {
                return Err(BackendError::Validation(
                    tr::library_error_no_source_enabled(),
                ));
            }
        }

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

        // Only the scanned folders: the others' listings stay as they are.
        self.library_scan_cache.forget_listings(&existing_roots);
        let mut scanned = scan_audio_files(&existing_roots)?;
        // Sorted so the copy kept of two identical new files is always the same one.
        scanned.sort_by(|a, b| a.path.cmp(&b.path));
        // A folder nested in another source folder is walked under both.
        scanned.dedup_by(|a, b| a.path == b.path);
        let now = now();
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;

        // Pre-load all existing tracks into a HashMap to avoid N+1 queries
        let mut existing_tracks = ExistingTracksByPath::new();
        {
            let mut stmt = tx.prepare(
                "SELECT id, file_modified_at, title, artist, album, track_number, tonality, format_ext, sample_rate_hz, bit_depth, bitrate_kbps, disc_number, subtitle, comment, isrc, release_year, release_date, recorded_date, genre, file_path, wav_extensible_kind, COALESCE(genre_source = 'user', 0), file_created_at, COALESCE(release_date_source = 'user', 0) FROM tracks",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(19)?, // file_path as key
                    (
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<u32>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<u32>>(8)?,
                        row.get::<_, Option<u8>>(9)?,
                        row.get::<_, Option<u32>>(10)?,
                        row.get::<_, Option<u32>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, Option<String>>(13)?,
                        row.get::<_, Option<String>>(14)?,
                        row.get::<_, Option<u32>>(15)?,
                        row.get::<_, Option<String>>(16)?,
                        row.get::<_, Option<String>>(17)?,
                        row.get::<_, Option<String>>(18)?, // genre
                        row.get::<_, Option<String>>(20)?, // wav_extensible_kind
                        row.get::<_, bool>(21)?,           // genre edited in the app
                        row.get::<_, Option<i64>>(22)?,    // file_created_at
                        row.get::<_, bool>(23)?,           // release date edited in the app
                    ),
                ))
            })?;
            for row in rows {
                let (path, data) = row?;
                existing_tracks.insert(path, data);
            }
        }

        let mut indexed = 0usize;
        let mut updated = 0usize;
        // A track whose own file changed no longer has the bytes its copies
        // were compared with: they are compared again when met.
        for item in &scanned {
            if let Some(existing) = existing_tracks.get(&item.path)
                && existing.1 != item.file_modified_at
            {
                track_copies::forget_track_copies(&tx, &existing.0)?;
            }
        }
        let mut library_files = LibraryFilesBySize::from_scan(&scanned, &existing_tracks);
        // Identical files the library already holds as separate tracks (added
        // before the scan skipped copies) are folded into one; the scan then
        // meets their files as new copies and warns.
        let merged_duplicates = merge_identical_library_tracks(&tx, &library_files, None)?;
        for duplicate in &merged_duplicates {
            library_files.remove(&duplicate.file_path);
            existing_tracks.remove(&duplicate.file_path);
        }
        // Copies recorded earlier (and just now, by the merge) are known
        // without comparing their bytes again.
        let known_copies = track_copies::KnownCopies::load(&tx)?;

        for item in &scanned {
            let existing = existing_tracks.get(&item.path).cloned();

            match existing {
                None => {
                    if let Some(copy) = known_copies.get(&item.path) {
                        if copy.unchanged(item.file_size_bytes, item.file_modified_at) {
                            warnings.push(duplicate_file_warning(
                                "library-scan",
                                &item.path,
                                &copy.track_path,
                            ));
                            continue;
                        }
                        track_copies::forget_copy(&tx, &item.path)?;
                    }
                    if let Some((kept, hash)) =
                        library_files.identical_to(&item.path, item.file_size_bytes)
                    {
                        let kept_id = tx.query_row(
                            "SELECT id FROM tracks WHERE file_path = ?1",
                            params![kept],
                            |row| row.get::<_, String>(0),
                        )?;
                        track_copies::record_copy(
                            &tx,
                            &item.path,
                            &kept_id,
                            Some(hash),
                            track_copies::CopyOrigin::default(),
                        )?;
                        warnings.push(duplicate_file_warning("library-scan", &item.path, &kept));
                        continue;
                    }
                    library_files.add(&item.path, item.file_size_bytes);
                    let id = Uuid::now_v7().to_string();
                    let fingerprint = build_track_match_fingerprint(
                        &item.title,
                        &item.artist,
                        item.album.as_deref(),
                    );
                    let wav_extensible_kind =
                        item.wav_extensible_kind.map(WavFormatIssue::as_db_str);
                    tx.execute(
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
                            fingerprint,
                            now,
                            wav_extensible_kind,
                            item.file_created_at
                        ],
                    )?;
                    indexed += 1;
                }
                Some((
                    id,
                    old_modified,
                    old_title,
                    old_artist,
                    old_album,
                    old_track_number,
                    old_tonality,
                    old_format_ext,
                    old_sample_rate_hz,
                    old_bit_depth,
                    old_bitrate_kbps,
                    old_disc_number,
                    old_subtitle,
                    old_comment,
                    old_isrc,
                    old_release_year,
                    old_release_date,
                    old_recorded_date,
                    old_genre,
                    old_wav_extensible_kind,
                    genre_edited,
                    old_created,
                    date_edited,
                )) => {
                    let wav_extensible_kind =
                        item.wav_extensible_kind.map(WavFormatIssue::as_db_str);
                    let tonality_changed = item.tonality.is_some() && old_tonality != item.tonality;
                    let metadata_changed = old_title != item.title
                        || old_artist != item.artist
                        || old_album != item.album
                        || old_track_number != item.track_number
                        || tonality_changed
                        || old_format_ext != item.format_ext
                        || old_sample_rate_hz != item.sample_rate_hz
                        || old_bit_depth != item.bit_depth
                        || old_bitrate_kbps != item.bitrate_kbps
                        || old_disc_number != item.disc_number
                        || old_subtitle != item.subtitle
                        || old_comment != item.comment
                        || old_isrc != item.isrc
                        // So does a release date (and its year) edited in the app.
                        || (!date_edited
                            && (old_release_year != item.release_year
                                || old_release_date != item.release_date))
                        || old_recorded_date != item.recorded_date
                        // A genre edited in the app wins over the file's tag.
                        || (!genre_edited && old_genre != item.genre)
                        || old_wav_extensible_kind.as_deref() != wav_extensible_kind;
                    let file_changed = old_modified != item.file_modified_at || metadata_changed;
                    // A creation time alone changing (first rescan after the
                    // column was added) is stored but doesn't count as an update.
                    if file_changed || old_created != item.file_created_at {
                        let fingerprint = build_track_match_fingerprint(
                            &item.title,
                            &item.artist,
                            item.album.as_deref(),
                        );
                        tx.execute(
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
                                fingerprint,
                                now,
                                id,
                                wav_extensible_kind,
                                item.file_created_at
                            ],
                        )?;
                        if file_changed {
                            updated += 1;
                        }
                    }
                }
            }
        }

        let scanned_paths = scanned
            .iter()
            .map(|t| t.path.as_str())
            .collect::<HashSet<_>>();
        let mut removed_tracks = Vec::<(String, Option<String>)>::new();
        let configured_roots = LibrarySources::load(&tx)?.roots;
        for root in &existing_roots {
            // Copies whose file the folder no longer has are forgotten.
            track_copies::forget_copies_under(&tx, root, |path| scanned_paths.contains(path))?;
        }
        for root in &existing_roots {
            let escaped_root = root
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let slash_like = format!("{escaped_root}/%");
            let backslash_like = format!("{escaped_root}\\\\%");
            let mut stmt = tx.prepare(
                "SELECT id, file_path, waveform_peaks_path, rekordbox_db_source OR mixxx_db_source FROM tracks WHERE file_path = ?1 OR file_path LIKE ?2 ESCAPE '\\' OR file_path LIKE ?3 ESCAPE '\\'",
            )?;
            let rows = stmt
                .query_map(params![root, slash_like, backslash_like], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            for (id, path, waveform_peaks_path, in_library) in rows {
                if scanned_paths.contains(path.as_str()) {
                    continue;
                }
                // The file is gone; a copy of it, if one is still there,
                // takes its place and the track stays.
                if track_copies::promote_copy(&tx, &id, &configured_roots)?.is_some() {
                    continue;
                }
                // A track rekordbox or Mixxx holds stays, as an import keeps
                // one whose file it can't find: its next import updates it
                // when the library points at the file again.
                if in_library {
                    continue;
                }
                tx.execute("DELETE FROM tracks WHERE id = ?1", params![id])?;
                removed_tracks.push((id, waveform_peaks_path));
            }
        }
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
        self.library_scan_cache
            .forget_reads(scanned.iter().map(|item| Path::new(&item.path)));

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
        let mut source_roots = source_roots
            .iter()
            .map(|root| root.trim().to_string())
            .filter(|root| !root.is_empty())
            .collect::<Vec<_>>();
        source_roots.sort();
        source_roots.dedup();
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
        // Walking the folders and reading new files' tags is the slow part:
        // shown as a job when it takes a while.
        let mut progress = self.library_scan_cache.progress();
        // Read before listing: a listing walked now changes it, and the next
        // build then goes through the files again.
        let listings_version = self.library_scan_cache.listings_version();
        // The source folders may change while this runs (see the tag reads).
        let mut generation = self.library_scan_cache.listings_generation();
        let mut kept_roots: Option<Vec<String>> = None;
        let listed = if source_roots.is_empty() {
            Vec::new()
        } else {
            self.library_scan_cache
                .list_audio_files(source_roots, &mut progress)?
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
            let mut stmt = conn.prepare("SELECT rowid, file_path FROM tracks")?;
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
            let mut stmt = conn.prepare(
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
                next_cursor: None,
                has_more: false,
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

        let limit = req.limit.clamp(1, 5000);
        let query = TrackQuery::new(&req.query);
        let sort = TrackSort::new(req.sort_by.as_deref(), req.sort_dir.as_deref());
        let roots_signature = source_roots.join("\u{1F}");
        let signature = build_track_cursor_signature(&[
            TRACK_CURSOR_VERSION,
            "browse_source_files",
            query.as_str(),
            &roots_signature,
            if libraries.rekordbox_db {
                "rekordbox_db"
            } else {
                "no_rekordbox_db"
            },
            if libraries.mixxx_db {
                "mixxx_db"
            } else {
                "no_mixxx_db"
            },
            sort.by,
            sort.dir,
        ]);
        let cursor = decode_track_page_cursor(req.cursor.as_deref(), &signature)?;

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
        let start_idx = if let Some(offset) = req.offset {
            offset.min(total)
        } else if let Some(cursor) = cursor.as_ref() {
            items
                .iter()
                .position(|track| {
                    browse_path_key(&track.file_path) == browse_path_key(&cursor.file_path)
                        && track.id == cursor.id
                })
                .map(|idx| idx + 1)
                .unwrap_or(0)
        } else {
            0
        };
        let mut page_items = items
            .into_iter()
            .skip(start_idx)
            .take(limit + 1)
            .cloned()
            .collect::<Vec<_>>();
        let (has_more, next_cursor) = paginate_tracks(&mut page_items, limit, &signature);
        // Only the page's rows read their waveforms, as a USB page does.
        page_items.iter_mut().for_each(load_waveform_previews);
        apply_frontend_track_fields(&conn, &mut page_items)?;
        Ok(BrowseSourceFilesData {
            total,
            items: page_items,
            next_cursor,
            has_more,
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
    /// Log, with the file the library uses ("Same file in two places"), from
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

    pub(crate) fn materialize_source_track(
        &self,
        req: MaterializeSourceTrackRequest,
    ) -> BackendResult<MaterializeSourceTrackData> {
        let file_path = req.file_path.trim();
        if file_path.is_empty() {
            return Err(BackendError::Internal(
                "filePath must not be empty".to_string(),
            ));
        }
        let path = std::path::Path::new(file_path);
        if !path.is_file() {
            return Err(BackendError::NotFound(
                tr::library_error_source_file_missing(file_path),
            ));
        }

        let metadata = std::fs::metadata(path)?;
        let file_modified_at = crate::scanner::file_time_secs(metadata.modified());
        let file_created_at = crate::scanner::file_time_secs(metadata.created());
        let title = req.title.trim();
        let artist = req.artist.trim();
        let album = req.album.and_then(|value| {
            let trimmed = value.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        let format_ext = req
            .format_ext
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .or_else(|| crate::audio_format::format_ext_from_path(file_path));
        let key = req.key.and_then(|value| {
            let trimmed = value.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        let fingerprint = build_track_match_fingerprint(title, artist, album.as_deref());
        let file_size_bytes = req
            .file_size_bytes
            .or_else(|| i64::try_from(metadata.len()).ok());
        let now = now();

        let conn = self.db.connect()?;
        let mut stmt = conn.prepare("SELECT id FROM tracks WHERE file_path = ?1 LIMIT 1")?;
        let existing_id = stmt
            .query_row(params![file_path], |row| row.get::<_, String>(0))
            .optional()?;
        // A copy of a track's file is that track, never a second one.
        if existing_id.is_none()
            && let Some(track_id) = track_copies::copy_track_id(&conn, file_path)?
        {
            return Ok(MaterializeSourceTrackData { track_id });
        }

        let track_id = if let Some(id) = existing_id {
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
                    match_fingerprint = ?12,
                    updated_at = ?13,
                    file_created_at = ?15
                WHERE id = ?14
                "#,
                params![
                    title,
                    artist,
                    album,
                    req.track_number,
                    key,
                    file_size_bytes,
                    file_modified_at,
                    format_ext,
                    req.sample_rate_hz,
                    req.bit_depth,
                    req.bitrate_kbps,
                    fingerprint,
                    now,
                    id,
                    file_created_at
                ],
            )?;
            id
        } else {
            let id = Uuid::now_v7().to_string();
            conn.execute(
                r#"
                INSERT INTO tracks (
                  id, title, artist, album, track_number, bpm, tonality, file_path,
                  file_size_bytes, file_modified_at, format_ext, sample_rate_hz, bit_depth, bitrate_kbps,
                  disc_number, subtitle, comment, isrc, release_year, release_date, recorded_date,
                  duration_ms, artwork_path, waveform_peaks_path, match_fingerprint,
                  created_at, updated_at, file_created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, ?14, ?15, ?15, ?16)
                "#,
                params![
                    id,
                    title,
                    artist,
                    album,
                    req.track_number,
                    key,
                    file_path,
                    file_size_bytes,
                    file_modified_at,
                    format_ext,
                    req.sample_rate_hz,
                    req.bit_depth,
                    req.bitrate_kbps,
                    fingerprint,
                    now,
                    file_created_at
                ],
            )?;
            id
        };

        Ok(MaterializeSourceTrackData { track_id })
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

        if !file_path.is_empty()
            && !path_has_usb_marker
            && let Ok(data) = self.materialize_source_track(MaterializeSourceTrackRequest {
                file_path: file_path.to_string(),
                title: req.title.clone(),
                artist: req.artist.clone(),
                album: req.album.clone(),
                track_number: req.track_number,
                key: req.key.clone(),
                file_size_bytes: req.file_size_bytes,
                format_ext: req.format_ext.clone(),
                sample_rate_hz: req.sample_rate_hz,
                bit_depth: req.bit_depth,
                bitrate_kbps: req.bitrate_kbps,
            })
        {
            let track =
                track_rows(&*self.db.connect()?, std::slice::from_ref(&data.track_id))?.pop();
            return Ok(ResolveTrackIdentityData {
                track_id: Some(data.track_id),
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
    /// scan lists but hasn't indexed, `id == file_path`) is indexed first,
    /// as adding it to a playlist does, and listed in `replaced`. An id that
    /// is neither is left out. Used by Convert… and Reanalyze.
    pub(crate) fn index_listed_track_ids(
        &self,
        conn: &rusqlite::Connection,
        ids: &[String],
        replaced: &mut Vec<crate::models::ReplacedTrackRow>,
    ) -> BackendResult<Vec<String>> {
        let mut out = Vec::with_capacity(ids.len());
        let mut seen = HashSet::new();
        for id in ids.iter().map(|id| id.trim()).filter(|id| !id.is_empty()) {
            if !seen.insert(id.to_string()) {
                continue;
            }
            if super::playlists::track_id_exists(conn, id)? {
                out.push(id.to_string());
                continue;
            }
            let path = stored_file_path(id);
            if !path.is_file() {
                continue;
            }
            let scanned = crate::scanner::scan_audio_file(path)?;
            let materialized = self.materialize_source_track(MaterializeSourceTrackRequest {
                file_path: id.to_string(),
                title: scanned.title,
                artist: scanned.artist,
                album: scanned.album,
                track_number: scanned.track_number,
                key: scanned.tonality,
                file_size_bytes: scanned.file_size_bytes,
                format_ext: scanned.format_ext,
                sample_rate_hz: scanned.sample_rate_hz,
                bit_depth: scanned.bit_depth,
                bitrate_kbps: scanned.bitrate_kbps,
            })?;
            replaced.push(crate::models::ReplacedTrackRow {
                previous_id: id.to_string(),
                track_id: materialized.track_id.clone(),
            });
            out.push(materialized.track_id);
        }
        Ok(out)
    }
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
    let mut stmt = conn.prepare(&sql)?;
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
    let mut stmt = conn.prepare(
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
    let transcode_ids = match crate::audio_format::format_ext_from_path(incoming_path) {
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
        .or_else(|| crate::audio_format::format_ext_from_path(&file_path));
    let sample_rate_hz: Option<u32> = row.get(10)?;
    let bit_depth: Option<u8> = row.get(11)?;
    let bitrate_kbps: Option<u32> = row.get(12)?;
    let wav_extensible_kind: Option<String> = row.get("wav_extensible_kind").unwrap_or(None);
    let format_compat = format_compat::compute_track_format_compat(
        format_ext.as_deref(),
        sample_rate_hz,
        bit_depth,
        bitrate_kbps,
        wav_extensible_kind.as_deref(),
        row.get("loudness_lufs").unwrap_or(None),
        row.get("peak_dbfs").unwrap_or(None),
    );

    let mut track = Track {
        id: row.get(0)?,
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
        track_number: row.get(4)?,
        bpm,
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
    };
    if include_previews {
        load_waveform_previews(&mut track);
    }
    Ok(track)
}

/// The row's waveform for the track tables, read from its analysis file:
/// Every track's small waveform, read from its bundle the same way whoever
/// drew it (rekordbox or this app): see `load_waveform_preview_from_analysis_path`.
pub(crate) fn load_waveform_previews(track: &mut Track) {
    let Some(path) = track.waveform_peaks_path.as_deref().map(Path::new) else {
        return;
    };
    track.waveform_preview = load_waveform_preview_from_analysis_path(path);
}

/// Resolve a decoded page cursor to the index the next page starts at, over an
/// already-sorted+filtered `items` slice. `id` is unique, so it alone
/// identifies the boundary row regardless of the active sort.
pub(super) fn cursor_start_index(items: &[Track], cursor: Option<&TrackPageCursor>) -> usize {
    match cursor {
        Some(cursor) => items
            .iter()
            .position(|track| track.id == cursor.id)
            .map(|idx| idx + 1)
            .unwrap_or(0),
        None => 0,
    }
}

pub(super) fn paginate_tracks(
    items: &mut Vec<Track>,
    limit: usize,
    signature: &str,
) -> (bool, Option<String>) {
    let has_more = items.len() > limit;
    if has_more {
        items.truncate(limit);
    }
    let next_cursor = items
        .last()
        .and_then(|last| encode_track_page_cursor(signature, &last.file_path, &last.id));
    (has_more, next_cursor)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TrackPageCursor {
    pub(super) version: String,
    pub(super) signature: String,
    pub(super) file_path: String,
    pub(super) id: String,
}

pub(crate) fn build_track_cursor_signature(parts: &[&str]) -> String {
    let joined = parts.join("|");
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    joined.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Offset-based page cursor for the fully-in-memory list producers (the USB
/// per-list track commands): the source list is rebuilt deterministically per
/// request, so a plain offset is a stable boundary. Bound to its query/sort by
/// `signature` -- a stale cursor is rejected, and the frontend restarts from
/// page 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct OffsetPageCursor {
    pub(super) version: String,
    pub(super) signature: String,
    pub(super) offset: usize,
}

pub(crate) fn encode_offset_cursor(signature: &str, offset: usize) -> String {
    let payload = OffsetPageCursor {
        version: TRACK_CURSOR_VERSION.to_string(),
        signature: signature.to_string(),
        offset,
    };
    let json = serde_json::to_vec(&payload).unwrap_or_default();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json)
}

pub(crate) fn decode_offset_cursor(
    raw_cursor: Option<&str>,
    expected_signature: &str,
) -> BackendResult<Option<usize>> {
    let cursor = decode_cursor(raw_cursor, expected_signature, |c: &OffsetPageCursor| {
        (&c.version, &c.signature)
    })?;
    Ok(cursor.map(|c| c.offset))
}

pub(super) fn encode_track_page_cursor(
    signature: &str,
    file_path: &str,
    id: &str,
) -> Option<String> {
    if file_path.trim().is_empty() || id.trim().is_empty() {
        return None;
    }
    let payload = TrackPageCursor {
        version: TRACK_CURSOR_VERSION.to_string(),
        signature: signature.to_string(),
        file_path: file_path.to_string(),
        id: id.to_string(),
    };
    let json = serde_json::to_vec(&payload).ok()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json))
}

pub(super) fn decode_track_page_cursor(
    raw_cursor: Option<&str>,
    expected_signature: &str,
) -> BackendResult<Option<TrackPageCursor>> {
    let cursor = decode_cursor(raw_cursor, expected_signature, |c: &TrackPageCursor| {
        (&c.version, &c.signature)
    })?;
    if let Some(cursor) = &cursor
        && (cursor.file_path.trim().is_empty() || cursor.id.trim().is_empty())
    {
        return Err(BackendError::Internal("invalid cursor payload".to_string()));
    }
    Ok(cursor)
}

/// Decodes a base64 JSON page cursor and checks its version and query
/// signature; `header` returns the cursor's `(version, signature)`.
fn decode_cursor<T: serde::de::DeserializeOwned>(
    raw_cursor: Option<&str>,
    expected_signature: &str,
    header: impl Fn(&T) -> (&String, &String),
) -> BackendResult<Option<T>> {
    let raw = match raw_cursor {
        Some(value) if !value.trim().is_empty() => value.trim(),
        _ => return Ok(None),
    };
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| BackendError::Internal("invalid cursor token".to_string()))?;
    let cursor: T = serde_json::from_slice(&decoded)
        .map_err(|_| BackendError::Internal("invalid cursor payload".to_string()))?;
    let (version, signature) = header(&cursor);
    if version != TRACK_CURSOR_VERSION {
        return Err(BackendError::Internal(
            "unsupported cursor version".to_string(),
        ));
    }
    if signature != expected_signature {
        return Err(BackendError::Internal(
            "cursor does not match current query".to_string(),
        ));
    }
    Ok(Some(cursor))
}

impl BackendService {
    pub(super) fn backfill_track_fingerprints(&self) -> BackendResult<()> {
        let conn = self.db.connect()?;
        let mut stmt = conn.prepare(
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
        if pending.is_empty() {
            return Ok(());
        }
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
