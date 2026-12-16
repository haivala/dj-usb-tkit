//! Caches of the selected USB's parsed databases: the staged PDB and eDB
//! parses, the resolved playlists and histories, file sizes and beat grids,
//! each keyed by the staged files' signatures so a changed stick re-reads.

use super::staging::{UsbDatabases, UsbDatabasesExt};
use crate::error::{BackendError, BackendResult};
use crate::models::{
    FetchUsbHistoriesRequest, FetchUsbPlaylistsRequest, PlaylistTreeKind, UsbPlaylist, UsbTrack,
    WarningEntry,
};
use crate::pdb::reader::{ParsedPdb, parse_pdb};
use crate::service::BackendService;
use crate::service::diagnostics::{OutdatedBeatGrid, detect_outdated_beat_grids, usb_path_key};
use crate::service::export::normalize_playlist_name_for_compare;
use crate::service::track_matching::{ContentFingerprint, content_fingerprint_key};
use crate::service::usb::playlist_tree::UsbTreeNode;
use crate::service::usb::staging::{open_edb, resolve_cache_key};
use crate::usb_playlist_path::{PATH_SEPARATOR, PlaylistPath};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// Size + mtime of a file, a cheap change signal for the locally-staged
/// `export.pdb` / `exportLibrary.db` copies. `stage_pdb` / `stage_edb`
/// re-sync those from the device whenever the USB-side file changed, so a
/// matching staged signature means a cached parse is still current.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StagedFileSig {
    size: u64,
    mtime_ns: i128,
}

impl StagedFileSig {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let dur = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Some(Self {
            size: meta.len(),
            mtime_ns: dur.as_nanos() as i128,
        })
    }
}

/// A cache of one value and the key it was made for: a lookup with another
/// key misses, and a new value replaces the old. Shared across
/// `BackendService` clones behind an `Arc`.
#[derive(Debug)]
pub(crate) struct OneEntryCache<K, V>(std::sync::Mutex<Option<(K, Arc<V>)>>);

impl<K, V> Default for OneEntryCache<K, V> {
    fn default() -> Self {
        Self(std::sync::Mutex::new(None))
    }
}

impl<K: PartialEq, V> OneEntryCache<K, V> {
    /// The value made for `key`, if it is the one kept.
    pub(crate) fn get(&self, key: &K) -> Option<Arc<V>> {
        let guard = self.0.lock().ok()?;
        guard
            .as_ref()
            .filter(|(cached, _)| cached == key)
            .map(|(_, value)| Arc::clone(value))
    }

    /// Keeps `value` for `key`, in place of what was kept.
    pub(crate) fn put(&self, key: K, value: &Arc<V>) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = Some((key, Arc::clone(value)));
        }
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = None;
        }
    }

    /// The value kept, whatever its key.
    #[cfg(test)]
    pub(crate) fn last(&self) -> Option<Arc<V>> {
        let guard = self.0.lock().ok()?;
        guard.as_ref().map(|(_, value)| Arc::clone(value))
    }
}

/// A staged file and its signature: the key of a cache of what was read
/// from it.
type StagedFileKey = (std::path::PathBuf, StagedFileSig);

/// Cache key for one parsed + resolved USB stick, identified by the drive's
/// identity (its name, or the unnamed-root key) rather than its mount path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsbParseCacheKey {
    usb_identity: String,
    pdb: Option<StagedFileSig>,
    edb: Option<StagedFileSig>,
}

/// One track of a USB playlist, as the export status compares it: the
/// content fingerprint when the database records a size and title, else the
/// normalized USB path the track's file sits at. `NewFile` is an app track
/// the export would write as a new file (a conversion), so it never matches
/// a track already on the stick.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum PlaylistTrackKey {
    Fingerprint(ContentFingerprint),
    Path(String),
    NewFile,
}

/// The connected USB's playlists with their ordered track keys, for the
/// export status comparison. Matches library playlists the same way the
/// export does: a top-level playlist by bare name in any USB folder, a
/// foldered one by its whole folder path.
#[derive(Debug, Default)]
pub(crate) struct UsbPlaylistContents {
    by_name: HashMap<String, Vec<PlaylistTrackKey>>,
    by_path: HashMap<String, Vec<PlaylistTrackKey>>,
}

impl UsbPlaylistContents {
    /// The ordered track keys of the USB playlist matching the library
    /// playlist `name` in `folder_path`; `None` when the stick lacks it.
    pub(crate) fn get(&self, name: &str, folder_path: Option<&str>) -> Option<&[PlaylistTrackKey]> {
        match folder_path.filter(|path| !path.is_empty()) {
            None => self
                .by_name
                .get(&normalize_playlist_name_for_compare(name))
                .map(Vec::as_slice),
            Some(path) => self
                .by_path
                .get(&normalize_playlist_name_for_compare(&format!(
                    "{path}{PATH_SEPARATOR}{name}"
                )))
                .map(Vec::as_slice),
        }
    }

    fn from_cached(cached: &CachedUsbPlaylists) -> Self {
        let mut contents = Self::default();
        for item in &cached.items {
            let Some(path) = cached
                .tree
                .iter()
                .find(|node| node.kind == PlaylistTreeKind::Playlist && node.id == item.id)
                .map(|node| playlist_path_from_node(&cached.tree, node))
                .or_else(|| playlist_path_from_display(&item.name))
            else {
                continue;
            };
            let keys: Vec<PlaylistTrackKey> =
                item.tracks.iter().map(usb_track_content_key).collect();
            contents
                .by_name
                .entry(normalize_playlist_name_for_compare(&path.name))
                .or_insert_with(|| keys.clone());
            contents
                .by_path
                .entry(normalize_playlist_name_for_compare(&path.display()))
                .or_insert(keys);
        }
        contents
    }
}

fn playlist_path_from_node(tree: &[UsbTreeNode], node: &UsbTreeNode) -> PlaylistPath {
    let mut folders = Vec::new();
    let mut parent = node.parent.as_str();
    while !parent.is_empty() {
        let Some(folder) = tree
            .iter()
            .find(|candidate| candidate.kind == PlaylistTreeKind::Folder && candidate.id == parent)
        else {
            break;
        };
        folders.push(folder.name.clone());
        parent = folder.parent.as_str();
    }
    folders.reverse();
    PlaylistPath {
        folders,
        name: node.name.clone(),
    }
}

fn playlist_path_from_display(display: &str) -> Option<PlaylistPath> {
    let mut parts: Vec<&str> = display.split(PATH_SEPARATOR).collect();
    let name = parts.pop()?.trim();
    if name.is_empty() {
        return None;
    }
    Some(PlaylistPath {
        folders: parts
            .into_iter()
            .map(|part| part.trim().to_string())
            .collect(),
        name: name.to_string(),
    })
}

fn usb_track_content_key(track: &UsbTrack) -> PlaylistTrackKey {
    match content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist) {
        Some(fingerprint) => PlaylistTrackKey::Fingerprint(fingerprint),
        None => PlaylistTrackKey::Path(usb_path_key(track.identity_path())),
    }
}

/// The resolved-but-not-yet-materialized output of a USB playlist import:
/// everything that is a pure function of the staged PDB + eDB. The paginated
/// `fetch_usb_playlist_tracks` reuses this instead of re-parsing the whole
/// stick on every page / search / sort / scroll.
#[derive(Debug, Clone)]
pub(crate) struct CachedUsbPlaylists {
    pub(in crate::service) items: Vec<UsbPlaylist>,
    /// The stick's folders and playlists (`items` by id).
    pub(in crate::service) tree: Vec<super::playlist_tree::UsbTreeNode>,
    pub(super) warnings: Vec<WarningEntry>,
}

/// The resolved playlists of the last stick.
pub(crate) type UsbPlaylistsCache = OneEntryCache<UsbParseCacheKey, CachedUsbPlaylists>;

/// A staged eDB's full read (`EdbRead::ALL`), keyed by its path and signature.
pub(crate) type EdbLibraryCache =
    OneEntryCache<StagedFileKey, crate::service::usb::edb_library::EdbLibrary>;

/// A staged PDB parsed, with the page statistics the diagnostics report.
#[derive(Debug)]
pub(crate) struct StagedPdbParse {
    pub(crate) parsed: Arc<crate::pdb::reader::ParsedPdb>,
    pub(crate) diagnostics: crate::pdb::reader::PdbDiagnostics,
}

impl StagedPdbParse {
    pub(crate) fn read(pdb_path: &Path) -> BackendResult<Self> {
        let (parsed, diagnostics) = crate::pdb::reader::parse_pdb_with_diagnostics(pdb_path)?;
        Ok(Self {
            parsed: Arc::new(parsed),
            diagnostics,
        })
    }
}

/// A staged PDB's parse, keyed by its path and signature.
pub(crate) type ParsedPdbCache = OneEntryCache<StagedFileKey, StagedPdbParse>;

/// The resolved histories of the last stick.
pub(crate) type UsbHistoriesCache =
    OneEntryCache<UsbParseCacheKey, crate::models::FetchUsbHistoriesData>;

/// Every track either staged database lists (`UsbTrackFacts`).
#[derive(Debug, Default)]
pub(crate) struct UsbTrackSizes {
    /// By `content_fingerprint_key` (recorded size, title, artist), so a local
    /// track is found by its data wherever its file landed.
    pub by_fingerprint: HashSet<ContentFingerprint>,
    /// Recorded size by `usb_path_key` of the track file.
    pub by_path: HashMap<String, u64>,
}

impl UsbTrackSizes {
    /// Whether a local track of `size` bytes is already on the USB: by its
    /// fingerprint, or, for a track without one (no size or a blank title),
    /// by the USB-relative path it would be exported to.
    pub(crate) fn holds(
        &self,
        fingerprint: Option<&ContentFingerprint>,
        size: u64,
        target_relative: impl FnOnce() -> Option<String>,
    ) -> bool {
        match fingerprint {
            Some(fingerprint) => self.by_fingerprint.contains(fingerprint),
            None => {
                target_relative().and_then(|rel| {
                    self.by_path
                        .get(&crate::service::diagnostics::usb_path_key(&rel))
                        .copied()
                }) == Some(size)
            }
        }
    }
}

/// `UsbTrackSizes`, keyed by the stick and both staged databases'
/// signatures, so the playlist heading's export estimate doesn't re-read
/// them on every page load.
pub(crate) type UsbTrackSizesCache =
    OneEntryCache<(String, Option<StagedFileSig>, Option<StagedFileSig>), UsbTrackSizes>;

/// The connected USB's playlist contents, keyed by the drive's identity and
/// both staged databases' signatures.
pub(crate) type UsbPlaylistContentsCache =
    OneEntryCache<(String, Option<StagedFileSig>, Option<StagedFileSig>), UsbPlaylistContents>;

/// `detect_outdated_beat_grids`, keyed by the staged
/// PDB's path and signature and the export log's signature (which tracks are
/// candidates), so selecting a stick again doesn't re-read its analysis files.
/// A change to the files themselves comes with a write this app makes (which
/// clears it) or a rewritten PDB.
pub(crate) type BeatGridCache = OneEntryCache<
    (std::path::PathBuf, StagedFileSig, Option<StagedFileSig>),
    Option<Vec<OutdatedBeatGrid>>,
>;

impl BackendService {
    /// Staged-file signature key for the parse cache. Also forces the local
    /// staging copies to be in sync, so the subsequent `stage_pdb` /
    /// `open_edb_from_usb_root` calls in the resolve are no-ops.
    pub(crate) fn usb_parse_cache_key(&self, usb_root: &Path) -> UsbParseCacheKey {
        usb_parse_cache_key_for_root(usb_root)
    }

    /// Drop the cached USB parse. Called by every command that writes back to
    /// the stick; the staged-signature key catches most changes on its own,
    /// this is the belt-and-suspenders.
    pub(crate) fn invalidate_usb_parse_cache(&self) {
        self.beat_grid_cache.clear();
        self.usb_playlists_cache.clear();
        self.usb_playlist_contents_cache.clear();
        self.usb_histories_cache.clear();
        self.usb_track_sizes_cache.clear();
        self.edb_library_cache.clear();
        self.parsed_pdb_cache.clear();
    }

    /// The parse of the staged PDB at `pdb_path`, from the cache while the file is unchanged
    /// (same size and modification time); else parsed and kept. Every reader of a staged PDB
    /// that doesn't change it goes through here, so one stick is parsed once.
    pub(crate) fn parsed_staged_pdb(&self, pdb_path: &Path) -> BackendResult<Arc<StagedPdbParse>> {
        let key = StagedFileSig::of(pdb_path).map(|sig| (pdb_path.to_path_buf(), sig));
        if let Some(parsed) = key.as_ref().and_then(|key| self.parsed_pdb_cache.get(key)) {
            return Ok(parsed);
        }
        let parsed = Arc::new(StagedPdbParse::read(pdb_path)?);
        if let Some(key) = key {
            self.parsed_pdb_cache.put(key, &parsed);
        }
        Ok(parsed)
    }

    /// The names of the playlists on `usb_root`, for the export status. From the parse
    /// caches while the staged databases are unchanged, so a playlist change doesn't read
    /// the USB again; else a names-only read of the staged PDB and eDB.
    pub(crate) fn usb_playlist_names(
        &self,
        usb_root: &Path,
    ) -> Arc<crate::service::export::UsbPlaylistNames> {
        let parsed = UsbDatabases::present(usb_root)
            .ok()
            .flatten()
            .pdb()
            .and_then(|path| self.parsed_staged_pdb(path).ok());
        let edb = self.staged_edb(usb_root, None, &mut Vec::new());
        Arc::new(
            crate::service::export::usb_playlist_names_for_export_compare(
                parsed.as_deref().map(|staged| &*staged.parsed),
                edb.iter().flat_map(|library| {
                    library
                        .playlists
                        .values()
                        .map(|playlist| playlist.path.clone())
                }),
            ),
        )
    }

    /// The paths of the playlists on `usb_root`, from both databases (one in
    /// both is listed twice), from the parse caches. `None` when a database
    /// the stick has can't be read, so its playlists aren't known.
    pub(crate) fn usb_playlist_paths(
        &self,
        usb_root: &Path,
    ) -> Option<Vec<crate::usb_playlist_path::PlaylistPath>> {
        let databases = UsbDatabases::present(usb_root).ok()??;
        let mut paths = Vec::new();
        if let Some(path) = databases.pdb() {
            let staged = self.parsed_staged_pdb(path).ok()?;
            let rows = &staged.parsed.playlist_tree;
            let tree = crate::usb_playlist_path::PlaylistTree::new(rows);
            paths.extend(
                rows.iter()
                    .filter(|row| !row.is_folder)
                    .map(|row| tree.path(row)),
            );
        }
        if databases.edb().is_some() {
            let library = self.staged_edb(usb_root, None, &mut Vec::new())?;
            paths.extend(library.playlists.values().map(|p| p.path.clone()));
        }
        Some(paths)
    }

    /// The connected USB's playlist contents, from the staged databases only
    /// (a USB that can't be read yields no playlists, so statuses stay `New`).
    pub(crate) fn usb_playlist_contents(
        &self,
        usb_root: &Path,
        usb_identity: &str,
    ) -> Arc<UsbPlaylistContents> {
        let databases = UsbDatabases::present(usb_root).ok().flatten();
        let key = (
            usb_identity.to_string(),
            databases.pdb().and_then(StagedFileSig::of),
            databases.edb().and_then(StagedFileSig::of),
        );
        if let Some(contents) = self.usb_playlist_contents_cache.get(&key) {
            return contents;
        }
        let contents = match self.usb_playlists_resolved(usb_root) {
            Ok(resolved) => Arc::new(UsbPlaylistContents::from_cached(&resolved)),
            Err(_) => return Arc::new(UsbPlaylistContents::default()),
        };
        self.usb_playlist_contents_cache.put(key, &contents);
        contents
    }

    /// The staged eDB's tracks and playlists (`EdbRead::ALL`, paths as stored), from the
    /// cache while the file is unchanged; else read, through `conn` when the caller has it
    /// open (opening it adds its warnings to `warnings`). `None` without a readable eDB.
    /// Every reader of the staged eDB's tracks or playlists that doesn't change it goes
    /// through here, so one stick is read once.
    pub(crate) fn staged_edb(
        &self,
        usb_root: &Path,
        conn: Option<&rusqlite::Connection>,
        warnings: &mut Vec<WarningEntry>,
    ) -> Option<Arc<crate::service::usb::edb_library::EdbLibrary>> {
        let edb_path = UsbDatabases::present(usb_root)
            .ok()
            .flatten()
            .edb()?
            .to_path_buf();
        let sig = StagedFileSig::of(&edb_path)?;
        let key = (edb_path.clone(), sig);
        if let Some(library) = self.edb_library_cache.get(&key) {
            return Some(library);
        }
        let owned_conn;
        let conn = match conn {
            Some(conn) => conn,
            None => {
                owned_conn = open_edb(&edb_path, warnings)?;
                &owned_conn
            }
        };
        let library = Arc::new(crate::service::usb::edb_library::read_edb(
            conn,
            usb_root,
            crate::service::usb::edb_library::EdbRead::ALL,
        )?);
        self.edb_library_cache.put(key, &library);
        Some(library)
    }

    /// [`detect_outdated_beat_grids`] for the stick whose staged PDB is
    /// `pdb_path`, from the cache while that PDB and the export log are
    /// unchanged.
    pub(crate) fn outdated_beat_grids(
        &self,
        usb_root: &Path,
        pdb_path: &Path,
        parsed: &ParsedPdb,
    ) -> Arc<Option<Vec<OutdatedBeatGrid>>> {
        let key = StagedFileSig::of(pdb_path).map(|pdb| {
            (
                pdb_path.to_path_buf(),
                pdb,
                StagedFileSig::of(&crate::service::export_log::export_log_path(usb_root)),
            )
        });
        if let Some(found) = key.as_ref().and_then(|key| self.beat_grid_cache.get(key)) {
            return found;
        }
        let found = Arc::new(detect_outdated_beat_grids(usb_root, parsed));
        if let Some(key) = key {
            self.beat_grid_cache.put(key, &found);
        }
        found
    }

    /// The staged databases' track files and sizes (see `UsbTrackSizes`).
    /// Reads only the local staged copies; staging touches the drive only
    /// when this stick's databases haven't been staged and verified yet.
    pub(crate) fn usb_track_sizes(&self, usb_root: &Path) -> BackendResult<Arc<UsbTrackSizes>> {
        let databases = UsbDatabases::of(usb_root)?;
        let key = (
            resolve_cache_key(usb_root),
            databases.pdb().and_then(StagedFileSig::of),
            databases.edb().and_then(StagedFileSig::of),
        );
        if let Some(sizes) = self.usb_track_sizes_cache.get(&key) {
            return Ok(sizes);
        }
        let staged = databases
            .pdb()
            .map(|path| self.parsed_staged_pdb(path))
            .transpose()?;
        // Its open warnings are the USB view's to report, not the estimate's.
        let edb = databases.open_edb(&mut Vec::new());
        let facts = crate::service::usb::track_facts::UsbTrackFacts::read(
            staged.as_deref().map(|staged| &*staged.parsed),
            edb.as_ref(),
        );
        let mut sizes = UsbTrackSizes::default();
        for fact in facts.by_path.into_values() {
            let Some(size) = fact.size else {
                continue;
            };
            if let Some(fingerprint) = fact.fingerprint {
                sizes.by_fingerprint.insert(fingerprint);
            }
            sizes.by_path.insert(
                crate::service::diagnostics::usb_path_key(&fact.path),
                u64::from(size),
            );
        }
        let sizes = Arc::new(sizes);
        self.usb_track_sizes_cache.put(key, &sizes);
        Ok(sizes)
    }

    /// The resolved USB histories for a stick, from cache or a fresh parse.
    pub(in crate::service) fn usb_histories_resolved(
        &self,
        usb_root: &Path,
    ) -> BackendResult<Arc<crate::models::FetchUsbHistoriesData>> {
        let key = self.usb_parse_cache_key(usb_root);
        if let Some(hit) = self.usb_histories_cache.get(&key) {
            return Ok(hit);
        }
        // The no-PDB branch returns without caching, so fall back to the
        // fresh result when the read-back misses.
        let fresh = self.fetch_usb_histories_with_progress(
            FetchUsbHistoriesRequest {
                usb_root: Some(usb_root.to_string_lossy().into_owned()),
            },
            |_, _, _| {},
        )?;
        Ok(self
            .usb_histories_cache
            .get(&key)
            .unwrap_or_else(|| Arc::new(fresh)))
    }

    /// The resolved (pre-materialization) playlists for a stick, from cache or
    /// a fresh parse. Used by `fetch_usb_playlist_tracks` to avoid re-parsing
    /// the whole stick per page.
    pub(in crate::service) fn usb_playlists_resolved(
        &self,
        usb_root: &Path,
    ) -> BackendResult<Arc<CachedUsbPlaylists>> {
        let key = self.usb_parse_cache_key(usb_root);
        if let Some(hit) = self.usb_playlists_cache.get(&key) {
            return Ok(hit);
        }
        // Populate the cache via the full resolve, then read it back. This
        // path always stores to the cache, so a miss here means the staged
        // signature shifted mid-call -- rare; a retry succeeds.
        self.fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb_root.to_string_lossy().into_owned()),
            },
            |_, _, _| {},
        )?;
        self.usb_playlists_cache.get(&key).ok_or_else(|| {
            BackendError::Internal("USB playlist parse cache was not populated".to_string())
        })
    }
}

fn usb_parse_cache_key_for_root(usb_root: &Path) -> UsbParseCacheKey {
    let databases = UsbDatabases::present(usb_root).ok().flatten();
    let pdb = databases.pdb().and_then(StagedFileSig::of);
    let edb = databases.edb().and_then(StagedFileSig::of);
    UsbParseCacheKey {
        usb_identity: resolve_cache_key(usb_root),
        pdb,
        edb,
    }
}

/// Parse `export.pdb` through the local HDD staging layer instead of
/// reading it fresh off the USB mount every call. Falls back to reading the
/// USB path directly when staging hasn't been initialized (CLI tools,
/// tests that don't construct a `BackendService`).
pub(crate) fn parse_staged_pdb(usb_root: &Path) -> BackendResult<crate::pdb::reader::ParsedPdb> {
    Ok(parse_pdb(
        crate::service::usb::staging::UsbDatabases::of(usb_root)?.require_pdb()?,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parse_cache_key_uses_drive_identity_not_mount_path() {
        let first = tempdir().unwrap();
        let second = tempdir().unwrap();
        crate::service::usb::identity::write_drive_name(first.path(), "Club Stick").unwrap();
        crate::service::usb::identity::write_drive_name(second.path(), "Club Stick").unwrap();
        let first_key = usb_parse_cache_key_for_root(first.path());
        let second_key = usb_parse_cache_key_for_root(second.path());
        assert_eq!(first_key, second_key);
        crate::service::usb::identity::write_drive_name(second.path(), "Other Stick").unwrap();
        crate::service::usb::staging::forget_cache_key_for_root(second.path());
        let other_key = usb_parse_cache_key_for_root(second.path());
        assert_ne!(first_key, other_key);
    }
}
