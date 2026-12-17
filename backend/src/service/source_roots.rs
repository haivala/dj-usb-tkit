//! Source roots: the library's source folders and its filter, analysis
//! status, relocation and removal.

use super::*;
use crate::i18n::tr;

pub(super) fn sanitize_source_roots(source_roots: Vec<String>) -> Vec<String> {
    let mut roots = Vec::<String>::new();
    for root in source_roots {
        let trimmed = root.trim().to_string();
        if trimmed.is_empty() || roots.iter().any(|existing| existing == &trimmed) {
            continue;
        }
        roots.push(trimmed);
    }
    roots
}

pub(super) fn source_root_is_usable(root: &Path) -> bool {
    root.is_dir()
}

/// Where `root` really is, following symlinks; a missing folder is taken as
/// written. With `Data` linking to `/mnt/raid`, a source `/mnt/raid/music/a`
/// lies inside a source `/home/me/Data/music`.
fn resolved_source_root(root: &str) -> String {
    std::fs::canonicalize(root)
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|_| root.trim().to_string())
}

/// The spelling `roots[index]` takes when it lies inside another root (or is
/// the same folder as an earlier one) reached through a different path, a
/// symlink: that root's spelling plus the path inside it. With `Data` linking
/// to `/mnt/raid`, a source `/mnt/raid/music/a` next to a source
/// `/home/me/Data/music` is `/home/me/Data/music/a`. `None` when it already
/// has its spelling (or lies inside no other root).
fn respelled_source_root(index: usize, roots: &[String]) -> Option<String> {
    let root = &roots[index];
    let resolved = resolved_source_root(root);
    roots
        .iter()
        .enumerate()
        .filter_map(|(other, container)| {
            let resolved_container = resolved_source_root(container);
            let relative = relative_path_under_source_root(&resolved, &resolved_container)?;
            // Two roots naming one folder: the first one keeps its spelling.
            let same_folder = relative.is_empty();
            (other != index && (!same_folder || other < index)).then_some((
                container,
                resolved_container.len(),
                relative,
            ))
        })
        .max_by_key(|(_, depth, _)| *depth)
        .map(|(container, _, relative)| {
            relocated_source_path(Path::new(container), &relative)
                .to_string_lossy()
                .to_string()
        })
        .filter(|respelled| respelled != root)
}

/// Moves the tracks under `old_root` to the same files spelled under
/// `new_root` (one folder reached two ways). A file the library holds under
/// both spellings keeps one track: the analyzed one, else the one already
/// under `new_root`. Returns the dropped tracks as `(id, waveform_peaks_path)`
/// for `forget_removed_tracks`.
fn respell_source_tracks(
    tx: &rusqlite::Transaction<'_>,
    old_root: &str,
    new_root: &str,
) -> BackendResult<Vec<(String, Option<String>)>> {
    type Row = (String, Option<String>, Option<f64>, Option<i64>);
    let analyzed = |(_, waveform, bpm, duration): &Row| {
        has_core_analysis_fields(
            waveform.as_deref(),
            *bpm,
            duration.and_then(|ms| u64::try_from(ms).ok()),
        )
    };
    let tracks = tx
        .prepare("SELECT id, waveform_peaks_path, bpm, duration_ms, file_path FROM tracks")?
        .query_map([], |row| {
            Ok((
                (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?),
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<(Row, String)>, _>>()?;
    let timestamp = now();
    let mut removed = Vec::new();
    super::track_copies::respell_copies(tx, old_root, new_root)?;
    for (track, file_path) in tracks {
        let Some(relative) = relative_path_under_source_root(&file_path, old_root) else {
            continue;
        };
        let new_path = relocated_source_path(Path::new(new_root), &relative)
            .to_string_lossy()
            .to_string();
        if new_path == file_path {
            continue;
        }
        let twin = tx
            .query_row(
                "SELECT id, waveform_peaks_path, bpm, duration_ms FROM tracks WHERE file_path = ?1",
                params![&new_path],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        if let Some(twin) = twin {
            if !analyzed(&track) || analyzed(&twin) {
                merge_track_into(tx, &track.0, &twin.0)?;
                removed.push((track.0, track.1));
                continue;
            }
            merge_track_into(tx, &twin.0, &track.0)?;
            removed.push((twin.0, twin.1));
        }
        super::track_copies::forget_copy(tx, &new_path)?;
        tx.execute(
            "UPDATE tracks SET file_path = ?1, updated_at = ?2 WHERE id = ?3",
            params![&new_path, &timestamp, &track.0],
        )?;
    }
    Ok(removed)
}

/// For each of `roots`, the index of the nearest other root it lies inside
/// (resolved through symlinks), if any. Two roots naming the same folder
/// don't nest: the first one keeps it, the later one is inside it.
fn source_root_parents(roots: &[String]) -> Vec<Option<usize>> {
    let resolved: Vec<String> = roots
        .iter()
        .map(|root| resolved_source_root(root))
        .collect();
    resolved
        .iter()
        .enumerate()
        .map(|(index, child)| {
            resolved
                .iter()
                .enumerate()
                .filter(|&(other, parent)| {
                    other != index
                        && browse_path_matches_root(child, parent)
                        && (browse_path_key(child) != browse_path_key(parent) || other < index)
                })
                .max_by_key(|(_, parent)| parent.len())
                .map(|(other, _)| other)
        })
        .collect()
}

/// The indexes of `parents` depth first: each top-level folder in the order
/// added, followed by the folders inside it, in the order added.
fn source_tree_order(parents: &[Option<usize>]) -> Vec<usize> {
    fn visit(index: usize, parents: &[Option<usize>], order: &mut Vec<usize>) {
        order.push(index);
        for child in (0..parents.len()).filter(|&child| parents[child] == Some(index)) {
            visit(child, parents, order);
        }
    }
    let mut order = Vec::with_capacity(parents.len());
    for root in (0..parents.len()).filter(|&index| parents[index].is_none()) {
        visit(root, parents, &mut order);
    }
    order
}

/// A nested folder's chip text: its path inside `parent`, ending in `/`.
fn nested_source_label(root: &str, parent: &str) -> String {
    let child = resolved_source_root(root);
    let parent = resolved_source_root(parent);
    match relative_path_under_source_root(&child, &parent) {
        Some(relative) if !relative.is_empty() => format!("{}/", relative.trim_end_matches('/')),
        _ => root.to_string(),
    }
}

/// A source folder's key: how a folder is matched with another, and with
/// the paths inside it (`path_key_under_root`).
pub(crate) fn normalize_source_root_for_matching(value: &str) -> String {
    value
        .trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// `file_path` inside `source_root`, `/`-separated and spelled as the path
/// has it (empty for the root itself); `None` outside it. Matched as
/// [`browse_path_matches_root`] matches.
pub(super) fn relative_path_under_source_root(
    file_path: &str,
    source_root: &str,
) -> Option<String> {
    let root_key = normalize_source_root_for_matching(source_root);
    if !path_key_under_root(&browse_path_key(file_path), &root_key) {
        return None;
    }
    // The key has the path's bytes: ASCII lowercase, `\\` as `/`.
    let path = file_path.trim().replace('\\', "/");
    Some(path[root_key.len()..].trim_start_matches('/').to_string())
}

/// Configured source folders that are currently missing (unplugged drive,
/// moved directory) *and* actually hold at least one of `track_file_paths`.
/// Empty when every source folder a playlist track lives under is present.
///
/// The frontend used to run this prefix match itself (`trackPathMatchesAnyRoot`
/// / `playlistTracksAffectedByMissingRoots`) over only the loaded page of a
/// playlist; hoisting it into the export path checks the whole playlist and
/// keeps the rule in one place.
pub(crate) fn export_blocking_missing_source_roots<I, S>(
    conn: &rusqlite::Connection,
    track_file_paths: I,
) -> BackendResult<Vec<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let missing: Vec<String> = configured_source_roots(conn)?
        .into_iter()
        .filter(|root| !source_root_is_usable(Path::new(root)))
        .collect();
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    let paths: Vec<String> = track_file_paths
        .into_iter()
        .map(|path| path.as_ref().to_string())
        .collect();
    Ok(missing
        .into_iter()
        .filter(|root| {
            paths
                .iter()
                .any(|path| relative_path_under_source_root(path, root).is_some())
        })
        .collect())
}

pub(super) fn relocated_source_path(new_root: &Path, relative_path: &str) -> PathBuf {
    let trimmed = relative_path.trim_matches('/');
    if trimmed.is_empty() {
        return new_root.to_path_buf();
    }
    let mut out = new_root.to_path_buf();
    for segment in trimmed.split('/') {
        if !segment.is_empty() {
            out.push(segment);
        }
    }
    out
}

/// The single source of truth for "this track has its core analysis": a
/// non-empty waveform-peaks path, a positive BPM, and a positive duration.
/// DB fields only -- deliberately no filesystem check (the export gate's
/// DAT/EXT/2EX bundle verification is separate, see
/// `service::export::has_required_analysis`). Every wrapper below and the
/// `Track::analysis_ready` flag route through this.
pub(crate) fn has_core_analysis_fields(
    waveform_peaks_path: Option<&str>,
    bpm: Option<f64>,
    duration_ms: Option<u64>,
) -> bool {
    let has_waveform_path = waveform_peaks_path
        .map(|path| !path.trim().is_empty())
        .unwrap_or(false);
    let has_bpm = bpm.map(|bpm| bpm > 0.0).unwrap_or(false);
    let has_duration = duration_ms.map(|duration| duration > 0).unwrap_or(false);
    has_waveform_path && has_bpm && has_duration
}

/// A track row that carries the core analysis fields: the library's own and
/// export's.
pub(crate) trait CoreAnalysisFields {
    fn waveform_peaks_path(&self) -> Option<&str>;
    fn bpm(&self) -> Option<f64>;
    fn duration_ms(&self) -> Option<u64>;
}

impl CoreAnalysisFields for Track {
    fn waveform_peaks_path(&self) -> Option<&str> {
        self.waveform_peaks_path.as_deref()
    }
    fn bpm(&self) -> Option<f64> {
        self.bpm
    }
    fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }
}

impl CoreAnalysisFields for crate::service::export_helpers::ExportTrackData {
    fn waveform_peaks_path(&self) -> Option<&str> {
        self.waveform_peaks_path.as_deref()
    }
    fn bpm(&self) -> Option<f64> {
        self.bpm
    }
    fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }
}

/// [`has_core_analysis_fields`] for a track row.
pub(crate) fn has_core_analysis(track: &impl CoreAnalysisFields) -> bool {
    has_core_analysis_fields(
        track.waveform_peaks_path(),
        track.bpm(),
        track.duration_ms(),
    )
}

impl BackendService {
    /// The library's source folders as saved, without reading any of them:
    /// what the app needs before its window shows.
    pub fn source_folder_paths(&self) -> BackendResult<Vec<String>> {
        Ok(LibrarySources::load(&*self.db.connect()?)?.roots)
    }

    pub fn get_library_sources(&self) -> BackendResult<LibrarySourcesData> {
        let conn = self.db.connect()?;
        let mut sources = LibrarySources::load(&conn)?;
        // A library whose database is gone has no chip to switch it off
        // with: its imported tracks leave the library until it's found and
        // switched on again.
        let rekordbox_gone = sources.rekordbox_db && !rekordbox_db_found();
        let mixxx_gone = sources.mixxx_db && !mixxx_db_found();
        if rekordbox_gone || mixxx_gone {
            sources.rekordbox_db &= !rekordbox_gone;
            sources.mixxx_db &= !mixxx_gone;
            sources.save(&conn)?;
        }
        // Folders added through a symlink before roots were respelled.
        self.respell_source_roots(&mut sources)?;
        self.library_sources_data(&conn, &sources)
    }

    /// Gives every source folder that lies inside another one through a
    /// different path (a symlink) that folder's spelling, and its tracks
    /// with it, so one file never has two tracks. Saves `sources` when
    /// anything changed.
    fn respell_source_roots(&self, sources: &mut LibrarySources) -> BackendResult<()> {
        let respell = |roots: &[String]| {
            (0..roots.len()).find_map(|index| Some((index, respelled_source_root(index, roots)?)))
        };
        if respell(&sources.roots).is_none() {
            return Ok(());
        }
        let roots_before = sources.roots.clone();
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        let mut removed = Vec::new();
        while let Some((index, respelled)) = respell(&sources.roots) {
            let old_root = sources.roots[index].clone();
            removed.extend(respell_source_tracks(&tx, &old_root, &respelled)?);
            let enabled = sources.is_enabled(&old_root);
            if sources.roots.contains(&respelled) {
                sources.roots.remove(index);
            } else {
                sources.roots[index] = respelled.clone();
                sources.enabled.entry(respelled).or_insert(enabled);
            }
        }
        sources.save(&tx)?;
        forget_removed_tracks(&tx, &self.db.data_dir(), &removed)?;
        tx.commit()?;
        self.forget_changed_source_folder_listings(&roots_before, &sources.roots);
        Ok(())
    }

    /// Forgets the listings of the folders that are in only one of `before`
    /// and `after`: a removed or renamed folder's. A folder in both keeps
    /// its listing.
    fn forget_changed_source_folder_listings(&self, before: &[String], after: &[String]) {
        let changed = before
            .iter()
            .filter(|root| !after.contains(root))
            .chain(after.iter().filter(|root| !before.contains(root)))
            .cloned()
            .collect::<Vec<_>>();
        self.forget_source_folder_listings(&changed);
    }

    /// The source chips' view of `sources`. Each folder's analyzed status is
    /// its own (every track in it, switched on or not); same scan and count
    /// as `browse_source_files`, without the search, sort and paging.
    pub(super) fn library_sources_data(
        &self,
        conn: &rusqlite::Connection,
        sources: &LibrarySources,
    ) -> BackendResult<LibrarySourcesData> {
        let present: Vec<String> = sources
            .roots
            .iter()
            .filter(|root| source_root_is_usable(Path::new(root)))
            .cloned()
            .collect();
        let built = if present.is_empty() {
            Default::default()
        } else {
            self.compute_all_library_tracks(conn, &present, ExternalLibraries::default())?
        };
        let analyzed =
            folders_fully_analyzed(&sources.roots, built.tracks.iter().map(|track| &**track));
        let parents = source_root_parents(&sources.roots);
        let folders = source_tree_order(&parents)
            .into_iter()
            .map(|index| {
                let root = &sources.roots[index];
                let parent = parents[index].map(|parent| sources.roots[parent].clone());
                let missing = !present.contains(root);
                SourceFolder {
                    path: root.clone(),
                    label: parent
                        .as_deref()
                        .map_or_else(|| root.clone(), |parent| nested_source_label(root, parent)),
                    parent,
                    enabled: sources.is_enabled(root),
                    missing,
                    fully_analyzed: !missing && analyzed[index],
                }
            })
            .collect::<Vec<SourceFolder>>();
        // The imported libraries whose chip can be switched: still found, and
        // imported. Each is (switchable, switched on).
        let rekordbox_switchable =
            rekordbox_db_found() && has_tracks_flagged(conn, "rekordbox_db_source")?;
        let mixxx_switchable = mixxx_db_found() && has_tracks_flagged(conn, "mixxx_db_source")?;
        // A library chip's analyzed status, like a folder's: every track it
        // imported has its core analysis, switched on or not.
        let library_fully_analyzed = |libraries: ExternalLibraries| -> BackendResult<bool> {
            let built = self.compute_all_library_tracks(conn, &[], libraries)?;
            Ok(!built.tracks.is_empty()
                && built.tracks.iter().all(|track| has_core_analysis(&**track)))
        };
        let rekordbox_db_fully_analyzed = rekordbox_switchable
            && library_fully_analyzed(ExternalLibraries::from_flags(true, false))?;
        let mixxx_db_fully_analyzed =
            mixxx_switchable && library_fully_analyzed(ExternalLibraries::from_flags(false, true))?;
        let libraries = [
            (rekordbox_switchable, sources.rekordbox_db),
            (mixxx_switchable, sources.mixxx_db),
        ];
        let libraries = libraries.iter().filter(|(switchable, _)| *switchable);
        let enabled = folders
            .iter()
            .filter(|folder| folder.enabled && !folder.missing)
            .count()
            + libraries.clone().filter(|(_, on)| *on).count();
        let total = folders.len() + libraries.count();
        let analyze_button_label = if folders.len() > 1 {
            tr::library_analyze_button_many()
        } else {
            tr::ui_library_analyze_library()
        };
        Ok(LibrarySourcesData {
            folders,
            analyze_button_label: analyze_button_label.render(),
            analyze_scanning_status: tr::library_analyze_scanning().render(),
            track_not_in_library_status: tr::library_track_not_indexed().render(),
            filter_status_text: tr::library_sources_filter_status(enabled, total).render(),
            filtering: enabled < total,
            rekordbox_db_enabled: sources.rekordbox_db,
            mixxx_db_enabled: sources.mixxx_db,
            rekordbox_db_fully_analyzed,
            mixxx_db_fully_analyzed,
            ever_configured: sources.ever_configured(),
        })
    }

    /// Adds the folders not configured yet, switched on, and indexes them
    /// (indexing only: analysis stays a job the user starts).
    pub fn add_source_folders(
        &self,
        req: AddSourceFoldersRequest,
    ) -> BackendResult<AddSourceFoldersData> {
        self.add_source_folders_with_progress(req, || {})
    }

    /// `add_source_folders`, calling `on_indexing` once the folders are saved
    /// and the scan of the added ones starts.
    pub fn add_source_folders_with_progress(
        &self,
        req: AddSourceFoldersRequest,
        on_indexing: impl FnOnce(),
    ) -> BackendResult<AddSourceFoldersData> {
        let conn = self.db.connect()?;
        let mut sources = LibrarySources::load(&conn)?;
        let before = sources.roots.clone();
        for path in sanitize_source_roots(req.paths) {
            if !sources.roots.contains(&path) {
                sources.roots.push(path);
            }
        }
        // A folder reached through a symlink takes the spelling of the source
        // folder it's in (one already there, the same folder again, adds
        // nothing), and one holding existing folders gives them its spelling.
        self.respell_source_roots(&mut sources)?;
        let added: Vec<String> = sources
            .roots
            .iter()
            .filter(|root| !before.contains(root))
            .cloned()
            .collect();
        if !added.is_empty() {
            sources.ever_configured = true;
            sources.save(&conn)?;
        }
        if added.is_empty() {
            return Ok(AddSourceFoldersData {
                sources: self.library_sources_data(&conn, &sources)?,
                added,
                scan: None,
                status_text: tr::library_folders_unchanged(sources.roots.len()).render(),
            });
        }
        drop(conn);
        let (scan, status_text) = match self.index_new_source_folders(added.clone(), on_indexing) {
            Ok(scan) => {
                let status_text = scan.status_text.clone();
                (Some(scan), status_text)
            }
            Err(reason) => {
                let entry = logging::log_text(
                    Level::Warn,
                    "library-scan",
                    "scan.added-folders-failed",
                    &tr::library_folders_added_index_failed(added.len(), reason),
                );
                (None, entry.message)
            }
        };
        // After the scan: a chip's analyzed mark counts the tracks it indexed.
        let conn = self.db.connect()?;
        Ok(AddSourceFoldersData {
            sources: self.library_sources_data(&conn, &sources)?,
            added,
            scan,
            status_text,
        })
    }

    /// Indexes folders the user just added or moved to (indexing only:
    /// analysis stays a job the user starts). `on_indexing` runs as the scan
    /// starts. A failed scan answers its reason: the folders stay, and the
    /// next scan indexes them.
    fn index_new_source_folders(
        &self,
        roots: Vec<String>,
        on_indexing: impl FnOnce(),
    ) -> Result<ScanLibraryData, String> {
        on_indexing();
        // Not listed yet: walked whole.
        self.scan_library(ScanLibraryRequest {
            source_roots: roots,
            incremental: false,
        })
        .map_err(|error| error.render())
    }

    pub fn set_source_folder_enabled(
        &self,
        req: SetSourceFolderEnabledRequest,
    ) -> BackendResult<LibrarySourcesData> {
        let conn = self.db.connect()?;
        let mut sources = LibrarySources::load(&conn)?;
        if !sources.roots.contains(&req.path) {
            return Err(BackendError::NotFound(
                tr::library_error_folder_not_configured(&req.path),
            ));
        }
        sources.enabled.insert(req.path, req.enabled);
        sources.save(&conn)?;
        self.library_sources_data(&conn, &sources)
    }

    /// Shows or hides an imported library's tracks. Switching one on counts
    /// as setting up a source (an import does it).
    pub fn set_external_library_enabled(
        &self,
        req: SetExternalLibraryEnabledRequest,
    ) -> BackendResult<LibrarySourcesData> {
        let conn = self.db.connect()?;
        let mut sources = LibrarySources::load(&conn)?;
        match req.library {
            ExternalLibrary::Rekordbox => sources.rekordbox_db = req.enabled,
            ExternalLibrary::Mixxx => sources.mixxx_db = req.enabled,
            // An M3U import isn't a library source: nothing to toggle.
            ExternalLibrary::M3u => {}
        }
        sources.ever_configured |= req.enabled;
        sources.save(&conn)?;
        self.library_sources_data(&conn, &sources)
    }

    /// Points the old folder's tracks at the same files under the new folder,
    /// then indexes the new folder, so files only it has join the library.
    /// `on_indexing` runs as that scan starts.
    pub fn relocate_source_root_with_progress(
        &self,
        req: RelocateSourceRootRequest,
        on_indexing: impl FnOnce(),
    ) -> BackendResult<RelocateSourceRootData> {
        let old_root = req.old_root.trim().to_string();
        let new_root = req.new_root.trim().to_string();
        if old_root.is_empty() || new_root.is_empty() {
            return Err(BackendError::Internal(
                "oldRoot and newRoot must not be empty".to_string(),
            ));
        }
        // Compared as paths (component-wise, so a trailing separator doesn't
        // count) and case-sensitively: on Linux `music` and `Music` are
        // different folders, and a root renamed to a new case is a real move.
        if Path::new(&old_root) == Path::new(&new_root) {
            return Err(BackendError::Validation(tr::library_error_relocate_same()));
        }
        let new_root_path = PathBuf::from(&new_root);
        if !new_root_path.is_dir() {
            return Err(BackendError::Validation(
                tr::library_error_relocate_missing(&new_root),
            ));
        }

        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        let tracks = {
            let mut stmt = tx.prepare("SELECT id, file_path FROM tracks")?;
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };

        let mut matched = 0usize;
        let mut updated = 0usize;
        let mut unchanged = 0usize;
        let mut missing_at_new_root = 0usize;
        let mut conflicts = 0usize;
        let timestamp = now();

        for (track_id, old_file_path) in tracks {
            let Some(relative_path) = relative_path_under_source_root(&old_file_path, &old_root)
            else {
                continue;
            };
            matched += 1;

            let new_file_path = relocated_source_path(&new_root_path, &relative_path);
            let new_file_path_string = new_file_path.to_string_lossy().to_string();
            if new_file_path_string == old_file_path {
                unchanged += 1;
                continue;
            }
            if !new_file_path.is_file() {
                missing_at_new_root += 1;
                continue;
            }

            let existing_id = tx
                .query_row(
                    "SELECT id FROM tracks WHERE file_path = ?1 LIMIT 1",
                    params![&new_file_path_string],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            if existing_id
                .as_deref()
                .is_some_and(|existing| existing != track_id)
            {
                conflicts += 1;
                continue;
            }

            super::track_copies::forget_copy(&tx, &new_file_path_string)?;
            tx.execute(
                "UPDATE tracks SET file_path = ?1, updated_at = ?2 WHERE id = ?3",
                params![&new_file_path_string, &timestamp, &track_id],
            )?;
            updated += 1;
        }
        // The folder's copies of tracks' files move with it; one not found
        // there is forgotten by the indexing below.
        super::track_copies::respell_copies(&tx, &old_root, &new_root)?;

        let mut sources = LibrarySources::load(&tx)?;
        let roots_before = sources.roots.clone();
        sources.relocate(&old_root, &new_root, missing_at_new_root + conflicts == 0);
        sources.save(&tx)?;
        tx.commit()?;
        // The new folder's listing goes with the indexing below.
        self.forget_changed_source_folder_listings(&roots_before, &sources.roots);

        let unresolved = missing_at_new_root + conflicts;
        let relocated = if unresolved > 0 {
            tr::library_relocated_unresolved(updated, unresolved)
        } else {
            tr::library_relocated(updated)
        }
        .render();
        let (scan, status_text) =
            match self.index_new_source_folders(vec![new_root.clone()], on_indexing) {
                Ok(scan) if scan.indexed > 0 => {
                    let status_text =
                        tr::library_relocated_and_indexed(&relocated, scan.indexed).render();
                    (Some(scan), status_text)
                }
                Ok(scan) => (Some(scan), relocated),
                Err(reason) => {
                    let entry = logging::log_text(
                        Level::Warn,
                        "library-scan",
                        "scan.relocated-folder-failed",
                        &tr::library_relocated_index_failed(&relocated, reason),
                    );
                    (None, entry.message)
                }
            };
        Ok(RelocateSourceRootData {
            scan,
            old_root,
            new_root,
            matched,
            updated,
            unchanged,
            missing_at_new_root,
            conflicts,
            unresolved,
            sources: self.library_sources_data(&conn, &sources)?,
            status_text,
        })
    }

    /// Removes the folder from the library's sources and its tracks from the
    /// library. A track another source folder still covers (a parent of the
    /// removed one, or a subfolder of it) stays.
    pub fn remove_source_folder(
        &self,
        req: RemoveSourceFolderRequest,
    ) -> BackendResult<RemoveSourceFolderData> {
        self.remove_source_folder_with_progress(req, |_, _| {})
    }

    /// Removes a source folder: its tracks leave the library unless another
    /// folder, a copy elsewhere or rekordbox / Mixxx still holds them.
    /// `progress(done, total)` after each of the folder's tracks.
    pub fn remove_source_folder_with_progress(
        &self,
        req: RemoveSourceFolderRequest,
        mut progress: impl FnMut(usize, usize),
    ) -> BackendResult<RemoveSourceFolderData> {
        let root = req.path.trim().to_string();
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        let mut sources = LibrarySources::load(&tx)?;
        let Some(index) = sources.roots.iter().position(|existing| existing == &root) else {
            return Err(BackendError::NotFound(
                tr::library_error_folder_not_configured(&root),
            ));
        };
        let removed_root = sources.roots.remove(index);
        sources.save(&tx)?;

        let tracks = super::library::tracks_under_root(&tx, &root)?;
        let in_remaining = |path: &str| {
            sources
                .roots
                .iter()
                .any(|remaining| browse_path_matches_root(path, remaining))
        };
        // The folder's copies of other tracks' files go with it.
        super::track_copies::forget_copies_under(&tx, &root, in_remaining)?;
        let mut removed = 0usize;
        let now = now();
        let total = tracks.len();
        for (done, track) in tracks.into_iter().enumerate() {
            progress(done, total);
            if in_remaining(&track.file_path) {
                continue;
            }
            // A copy of the file elsewhere in the library takes its place:
            // the track keeps its cues, analysis and playlist places.
            if super::track_copies::promote_copy(&tx, &track.id, &sources.roots)?.is_some() {
                continue;
            }
            // rekordbox, Mixxx or an imported M3U lists the file itself: the
            // track is still found there (and keeps its playlist places), as
            // `delete_unreferenced_tracks` never removes a library track
            // either.
            if track.in_library {
                continue;
            }
            // Kept a month: adding the folder again brings it back as it was.
            super::removed_tracks::keep_removed_track(&tx, &track.id, &now)?;
            removed += 1;
        }
        super::transcode::sweep_orphan_transcodes(&tx)?;
        tx.commit()?;
        self.forget_source_folder_listings(&[removed_root]);
        Ok(RemoveSourceFolderData {
            sources: self.library_sources_data(&conn, &sources)?,
            removed,
            status_text: tr::library_folder_removed(sources.roots.len(), removed).render(),
        })
    }
}

/// Deletes those of `track_ids` that were made for a stick's tracks and that
/// nothing keeps any more: the file on a known USB drive's path, outside
/// every source folder, not from the rekordbox or Mixxx library, in no
/// playlist and linked to no USB drive. Such rows only slow down every
/// library listing. A library track never goes, whatever the source-folder
/// setting says. Returns how many went.
pub(crate) fn delete_unreferenced_tracks(
    conn: &rusqlite::Connection,
    track_ids: &[String],
) -> BackendResult<usize> {
    let sources = LibrarySources::load(conn)?;
    let usb_roots = super::usb::identity::all_usb_device_root_paths(conn)?;
    let mut unreferenced = conn.prepare(
        "SELECT file_path FROM tracks t
         WHERE id = ?1 AND rekordbox_db_source = 0 AND mixxx_db_source = 0
           AND NOT EXISTS (SELECT 1 FROM playlist_tracks WHERE track_id = t.id)
           AND NOT EXISTS (SELECT 1 FROM track_usb_links WHERE track_id = t.id)",
    )?;
    let mut removed = 0usize;
    for id in track_ids {
        let Some(file_path) = unreferenced
            .query_row(params![id], |row| row.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        let on_a_stick = usb_roots
            .iter()
            .any(|root| browse_path_matches_root(&file_path, root));
        let in_library = sources
            .roots
            .iter()
            .any(|root| browse_path_matches_root(&file_path, root));
        if !on_a_stick || in_library {
            continue;
        }
        removed += conn.execute("DELETE FROM tracks WHERE id = ?1", params![id])?;
    }
    if removed > 0 {
        super::transcode::sweep_orphan_transcodes(conn)?;
    }
    Ok(removed)
}

/// Whether each of `roots` is fully analyzed: it shows tracks and every one
/// has its core analysis. One pass over the tracks, each path's key made
/// once, as a library holds tens of thousands of tracks and many folders.
pub(super) fn folders_fully_analyzed<'a>(
    roots: &[String],
    tracks: impl IntoIterator<Item = &'a Track>,
) -> Vec<bool> {
    let root_keys = roots
        .iter()
        .map(|root| normalize_source_root_for_matching(root))
        .collect::<Vec<_>>();
    // Per root: (shows a track, every track shown is analyzed).
    let mut status = vec![(false, true); roots.len()];
    for track in tracks {
        let key = browse_path_key(&track.file_path);
        let analyzed = has_core_analysis(track);
        for (root_key, (shown, all_analyzed)) in root_keys.iter().zip(status.iter_mut()) {
            if path_key_under_root(&key, root_key) {
                *shown = true;
                *all_analyzed &= analyzed;
            }
        }
    }
    status
        .into_iter()
        .map(|(shown, all_analyzed)| shown && all_analyzed)
        .collect()
}

pub(super) fn source_root_keys_equal(left: &str, right: &str) -> bool {
    normalize_source_root_for_matching(left) == normalize_source_root_for_matching(right)
}

/// The library's sources as stored in `app_settings` (under the `ui_` keys
/// the frontend once wrote itself): the folders in the order added, their
/// switches (a folder without one is on), the imported libraries' switches,
/// and whether a source was ever set up.
#[derive(Debug, Clone, Default)]
pub(crate) struct LibrarySources {
    pub(crate) roots: Vec<String>,
    pub(crate) enabled: std::collections::BTreeMap<String, bool>,
    pub(crate) rekordbox_db: bool,
    pub(crate) mixxx_db: bool,
    pub(crate) ever_configured: bool,
}

impl LibrarySources {
    /// Tolerates missing keys (fresh install) and malformed values.
    pub(crate) fn load(conn: &rusqlite::Connection) -> BackendResult<Self> {
        let read = |key: &str| crate::service::app_setting(conn, key);
        let roots = read(SETTING_UI_SOURCE_ROOTS)?
            .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
            .map(sanitize_source_roots)
            .unwrap_or_default();
        let enabled = read(SETTING_UI_SOURCE_ROOT_ENABLED)?
            .and_then(|value| {
                serde_json::from_str::<std::collections::BTreeMap<String, bool>>(&value).ok()
            })
            .unwrap_or_default();
        let flag = |value: Option<String>| value.as_deref() == Some("1");
        Ok(Self {
            roots,
            enabled,
            rekordbox_db: flag(read(SETTING_UI_REKORDBOX_DB_ENABLED)?),
            mixxx_db: flag(read(SETTING_UI_MIXXX_DB_ENABLED)?),
            ever_configured: flag(read(SETTING_UI_SOURCES_EVER_CONFIGURED)?),
        })
    }

    /// Writes every key; the switches only for the configured folders.
    pub(crate) fn save(&self, conn: &rusqlite::Connection) -> BackendResult<()> {
        let enabled: std::collections::BTreeMap<&str, bool> = self
            .roots
            .iter()
            .map(|root| (root.as_str(), self.is_enabled(root)))
            .collect();
        let encode = |value: Result<String, serde_json::Error>| {
            value.map_err(|err| {
                BackendError::Internal(format!("failed to encode library sources: {err}"))
            })
        };
        let flag = |on: bool| if on { "1" } else { "0" }.to_string();
        for (key, value) in [
            (
                SETTING_UI_SOURCE_ROOTS,
                encode(serde_json::to_string(&self.roots))?,
            ),
            (
                SETTING_UI_SOURCE_ROOT_ENABLED,
                encode(serde_json::to_string(&enabled))?,
            ),
            (SETTING_UI_REKORDBOX_DB_ENABLED, flag(self.rekordbox_db)),
            (SETTING_UI_MIXXX_DB_ENABLED, flag(self.mixxx_db)),
            (
                SETTING_UI_SOURCES_EVER_CONFIGURED,
                flag(self.ever_configured()),
            ),
        ] {
            crate::service::save_app_setting(conn, key, value)?;
        }
        Ok(())
    }

    pub(crate) fn is_enabled(&self, root: &str) -> bool {
        self.enabled.get(root).copied().unwrap_or(true)
    }

    pub(crate) fn ever_configured(&self) -> bool {
        self.ever_configured || !self.roots.is_empty() || self.rekordbox_db || self.mixxx_db
    }

    /// The folders the library lists: switched on and present on disk.
    pub(crate) fn listed_roots(&self) -> Vec<String> {
        self.roots
            .iter()
            .filter(|root| self.is_enabled(root) && source_root_is_usable(Path::new(root)))
            .cloned()
            .collect()
    }

    pub(crate) fn external(&self) -> ExternalLibraries {
        ExternalLibraries::from_flags(self.rekordbox_db, self.mixxx_db)
    }

    /// `old_root` moved to `new_root`. Once all its tracks moved
    /// (`fully_moved`) the new folder takes the old one's place (or the old
    /// one just goes, when the new one is configured already); otherwise the
    /// old folder stays, for the tracks left behind, and the new one is
    /// added. The new folder takes the old one's switch.
    pub(crate) fn relocate(&mut self, old_root: &str, new_root: &str, fully_moved: bool) {
        let old_index = self
            .roots
            .iter()
            .position(|root| source_root_keys_equal(root, old_root));
        // Not the old root itself: the keys ignore case, and a case-only
        // rename (`music` → `Music`) is a real move on Linux.
        let has_new_root = self.roots.iter().enumerate().any(|(index, root)| {
            Some(index) != old_index && source_root_keys_equal(root, new_root)
        });
        let old_enabled = old_index.is_none_or(|index| self.is_enabled(&self.roots[index]));
        match old_index {
            Some(index) if fully_moved => {
                if has_new_root {
                    self.roots.remove(index);
                } else {
                    self.roots[index] = new_root.to_string();
                }
            }
            _ if !has_new_root => self.roots.push(new_root.to_string()),
            _ => {}
        }
        self.enabled
            .entry(new_root.to_string())
            .or_insert(old_enabled);
    }
}

/// rekordbox's library is where the detect command finds it.
fn rekordbox_db_found() -> bool {
    super::external_import::external_db_path(
        None,
        super::rekordbox_import::external_rekordbox_db_candidates,
    )
    .is_ok()
}

/// Mixxx's library is where the detect command finds it.
fn mixxx_db_found() -> bool {
    super::external_import::external_db_path(
        None,
        super::mixxx_import::external_mixxx_db_candidates,
    )
    .is_ok()
}
