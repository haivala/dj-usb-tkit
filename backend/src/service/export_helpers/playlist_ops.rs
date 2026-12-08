//! Playlist and track removal from eDB and PDB, content verification.

use super::edb_export::delete_edb_tracks;
use super::pdb_export::t19_property_from_conn;
use super::{
    ExportManifest, ExportPlaylistData, normalize_owned_export_path, track_row_files, usb_path_key,
};
use crate::edb::{open_edb_from_usb_root, preferred_export_playlist_row_id, table_exists};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging::{self, Level};
use crate::models::WarningEntry;
use crate::pdb;
use crate::pdb::reader::{ParsedPdb, PdbTrackRow, parse_pdb};
use crate::service::track_matching::pdb_track_fingerprint;
use crate::service::usb::staging::{UsbDatabases, UsbDatabasesExt, UsbWriteSession};
use crate::service::usb::text::canonicalize_playlist_name;
use crate::utils::counted;
use rusqlite::{OptionalExtension, params};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

fn parse_usb_playlist_numeric_id(raw: Option<&str>) -> Option<u32> {
    let id_part = raw?.trim().strip_prefix("usb-pl-")?;
    id_part.parse::<u32>().ok()
}

fn verify_optional_export_asset_exists(
    usb_root: &Path,
    path: Option<&str>,
    label: &str,
) -> BackendResult<()> {
    if let Some(path) = path.filter(|v| !v.trim().is_empty()) {
        let abs = usb_root.join(path.trim_start_matches('/'));
        if !abs.is_file() {
            return Err(BackendError::Internal(format!(
                "export verification failed: {label} file missing on disk: {}",
                abs.display()
            )));
        }
    }
    Ok(())
}

/// The eDB's playlists (not folders) named one of `name_candidates`.
pub(crate) fn edb_playlist_ids_named(
    conn: &rusqlite::Connection,
    name_candidates: &[String],
) -> BackendResult<Vec<i64>> {
    let wanted = name_candidates
        .iter()
        .map(|n| canonicalize_playlist_name(n))
        .collect::<HashSet<_>>();
    let mut ids = Vec::<i64>::new();
    let mut stmt = conn.prepare("SELECT playlist_id, name FROM playlist WHERE attribute = 0")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for (playlist_id, name) in rows.flatten() {
        if wanted.contains(&canonicalize_playlist_name(&name)) {
            ids.push(playlist_id);
        }
    }
    Ok(ids)
}

/// The PDB playlists (not folders) named any of `name_candidates`.
pub(crate) fn pdb_playlist_ids_named(
    parsed: &ParsedPdb,
    name_candidates: &[String],
) -> HashSet<u32> {
    let wanted = name_candidates
        .iter()
        .map(|n| canonicalize_playlist_name(n))
        .collect::<HashSet<_>>();
    parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder && wanted.contains(&canonicalize_playlist_name(&row.name)))
        .map(|row| row.id)
        .collect()
}

/// What still holds tracks once some playlists (the targets) are left out:
/// every other playlist and the play history. Each database answers by its
/// own ids (PDB track ids, eDB content ids), never the other's: the two meet
/// only at the files their held rows name, since rekordbox gives each row of
/// each database a file of its own (`Track.mp3`, `Track-1.mp3`). A row is
/// held when its own database holds it, or when a held row of either
/// database names its audio file. Playlist removal, the mirror prune and the
/// mirror's row cleanup all keep what this holds.
#[derive(Debug, Default)]
pub(crate) struct HeldElsewhere {
    pdb_track_ids: HashSet<u32>,
    edb_content_ids: HashSet<i64>,
    /// `usb_path_key` of every held row's audio file.
    audio_keys: HashSet<String>,
    /// `usb_path_key` of every file a held row names (audio, analysis
    /// bundle members, both artwork sizes), USB-relative first
    /// (`normalize_owned_export_path`).
    files: HashSet<String>,
}

impl HeldElsewhere {
    /// `pdb` and `edb`: each database the stick has, with its target
    /// playlist ids (empty: every playlist counts).
    pub(crate) fn read(
        usb_root: &Path,
        pdb: Option<(&ParsedPdb, &HashSet<u32>)>,
        edb: Option<(&rusqlite::Connection, &HashSet<i64>)>,
    ) -> BackendResult<Self> {
        let mut held = Self::default();
        if let Some((parsed, targets)) = pdb {
            held.pdb_track_ids = parsed
                .playlist_entries
                .iter()
                .filter(|e| !targets.contains(&e.playlist_id))
                .map(|e| e.track_id)
                .chain(crate::service::usb::history::pdb_history_track_ids(parsed))
                .collect();
            for track in &parsed.tracks {
                if held.pdb_track_ids.contains(&track.id) {
                    held.add_files(
                        usb_root,
                        Some(&track.track_file_path),
                        Some(&track.anlz_path),
                        parsed.artworks.get(&track.artwork_id).map(String::as_str),
                    );
                }
            }
        }
        if let Some((conn, targets)) = edb
            && table_exists(conn, "content")
        {
            if table_exists(conn, "playlist_content") {
                let mut stmt =
                    conn.prepare("SELECT playlist_id, content_id FROM playlist_content")?;
                let rows =
                    stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
                for (playlist_id, content_id) in rows.flatten() {
                    if !targets.contains(&playlist_id) {
                        held.edb_content_ids.insert(content_id);
                    }
                }
            }
            held.edb_content_ids
                .extend(crate::service::usb::history::edb_history_content_ids(conn)?);
            for (content_id, path, analysis, artwork) in edb_content_files(conn)? {
                if held.edb_content_ids.contains(&content_id) {
                    held.add_files(
                        usb_root,
                        path.as_deref(),
                        analysis.as_deref(),
                        artwork.as_deref(),
                    );
                }
            }
        }
        Ok(held)
    }

    fn add_files(
        &mut self,
        usb_root: &Path,
        audio: Option<&str>,
        analysis: Option<&str>,
        artwork: Option<&str>,
    ) {
        if let Some(audio) = audio.filter(|p| !p.trim().is_empty()) {
            self.audio_keys.insert(usb_path_key(audio));
        }
        for file in track_row_files(audio, analysis, artwork) {
            if let Some(normalized) = normalize_owned_export_path(usb_root, &file) {
                self.files.insert(usb_path_key(&normalized));
            }
        }
    }

    pub(crate) fn holds_pdb_track(&self, track: &PdbTrackRow) -> bool {
        self.pdb_track_ids.contains(&track.id)
            || self
                .audio_keys
                .contains(&usb_path_key(&track.track_file_path))
    }

    pub(crate) fn holds_edb_content(&self, content_id: i64, path: &str) -> bool {
        self.edb_content_ids.contains(&content_id)
            || (!path.trim().is_empty() && self.audio_keys.contains(&usb_path_key(path)))
    }

    /// `normalized` as `normalize_owned_export_path` gives it.
    pub(crate) fn holds_file(&self, normalized: &str) -> bool {
        self.files.contains(&usb_path_key(normalized))
    }

    /// The `files` (as the databases store them) no held row names, sorted,
    /// each once: what a removal may delete.
    fn unheld_files(
        &self,
        usb_root: &Path,
        files: impl IntoIterator<Item = String>,
    ) -> Vec<String> {
        let mut unheld = files
            .into_iter()
            .filter(|file| {
                normalize_owned_export_path(usb_root, file)
                    .is_some_and(|normalized| !self.holds_file(&normalized))
            })
            .collect::<Vec<_>>();
        unheld.sort();
        unheld.dedup();
        unheld
    }
}

/// The artwork ids only the `removed` tracks use: every other track row, held
/// or not, keeps its artwork.
fn artwork_only_of(parsed: &ParsedPdb, removed: &HashSet<u32>) -> HashSet<u32> {
    let artwork_of = |keep: bool| {
        parsed
            .tracks
            .iter()
            .filter(|t| removed.contains(&t.id) != keep && t.artwork_id != 0)
            .map(|t| t.artwork_id)
            .collect::<HashSet<u32>>()
    };
    artwork_of(false)
        .difference(&artwork_of(true))
        .copied()
        .collect()
}

/// An eDB `content` row's id, audio path, analysis path and artwork path.
type ContentFiles = (i64, Option<String>, Option<String>, Option<String>);

/// Every eDB `content` row's files, the artwork from `image` through
/// `imageFilePath_id`, else older eDBs' `image_id`.
pub(crate) fn edb_content_files(conn: &rusqlite::Connection) -> BackendResult<Vec<ContentFiles>> {
    if !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let path = crate::edb::content_column_or_null(conn, "path");
    let analysis = crate::edb::content_column_or_null(conn, "analysisDataFilePath");
    let (image, join) = match crate::edb::content_image_column(conn).as_str() {
        "NULL" => ("NULL".to_string(), String::new()),
        image_fk => (
            "img.path".to_string(),
            format!("LEFT JOIN image img ON img.image_id = {image_fk}"),
        ),
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT c.content_id, {path}, {analysis}, {image} FROM content c {join}"
    ))?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })?;
    Ok(rows.flatten().collect())
}

/// What removing playlists took with it.
#[derive(Debug, Clone, Default)]
pub struct PlaylistRemoval {
    pub pdb_playlists: usize,
    pub edb_playlists: usize,
    /// The removed tracks' audio paths, one per file, from either database.
    pub exclusive_track_paths: Vec<String>,
    /// The target playlists' tracks something else holds, one per file.
    pub shared_track_count: usize,
    /// The removed rows' files no held row names (`track_row_files`,
    /// artwork only no kept row uses): what the removal deletes once the
    /// databases are written.
    pub stale_files: Vec<String>,
}

/// Removes the playlists named `name_candidates` (in the PDB also the one
/// `playlist_id_hint` names) from each database the stick has, with the
/// tracks nothing else holds (`HeldElsewhere`). Each database decides by
/// its own ids which of its rows go; the two meet only at files.
pub fn remove_playlists_in(
    session: &mut UsbWriteSession<'_>,
    playlist_id_hint: Option<&str>,
    name_candidates: &[String],
    warnings: &mut Vec<WarningEntry>,
) -> BackendResult<PlaylistRemoval> {
    let mut result = PlaylistRemoval::default();
    let usb_root = session.usb_root().to_path_buf();
    let databases = session.databases()?;
    let pdb_path = databases
        .as_ref()
        .and_then(|d| d.pdb())
        .map(Path::to_path_buf);
    let has_edb = databases.as_ref().and_then(|d| d.edb()).is_some();
    let parsed = pdb_path.as_deref().map(parse_pdb).transpose()?;
    let pdb_targets = parsed
        .as_ref()
        .map(|parsed| {
            let hinted = parse_usb_playlist_numeric_id(playlist_id_hint);
            let mut ids = pdb_playlist_ids_named(parsed, name_candidates);
            ids.extend(
                parsed
                    .playlist_tree
                    .iter()
                    .filter(|row| !row.is_folder && Some(row.id) == hinted)
                    .map(|row| row.id),
            );
            ids
        })
        .unwrap_or_default();
    if has_edb && session.edb()?.is_none() {
        // How the open failed is in the log file.
        warnings.push(logging::log_text(
            Level::Warn,
            "usb-import",
            "usb.remove.edb-open-failed",
            &tr::usb_playlists_warning_edb_removal_skipped(),
        ));
    }
    let edb_targets = match session.edb()? {
        Some(conn) if table_exists(conn, "playlist") && table_exists(conn, "playlist_content") => {
            edb_playlist_ids_named(conn, name_candidates)?
                .into_iter()
                .collect::<HashSet<_>>()
        }
        _ => HashSet::new(),
    };
    let held = HeldElsewhere::read(
        &usb_root,
        parsed.as_ref().map(|parsed| (parsed, &pdb_targets)),
        session.edb()?.map(|conn| (&*conn, &edb_targets)),
    )?;

    let mut removed = BTreeMap::<String, String>::new();
    let mut shared = HashSet::<String>::new();
    let mut files = Vec::<String>::new();
    // The eDB first: the PDB's tt=19 follows its property row.
    if !edb_targets.is_empty()
        && let Some(conn) = session.edb()?
    {
        let mut target = HashSet::<i64>::new();
        {
            let mut stmt = conn.prepare("SELECT playlist_id, content_id FROM playlist_content")?;
            let rows =
                stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
            for (playlist_id, content_id) in rows.flatten() {
                if edb_targets.contains(&playlist_id) {
                    target.insert(content_id);
                }
            }
        }
        let mut removed_ids = Vec::<i64>::new();
        let mut kept_artwork = HashSet::<String>::new();
        let mut removed_artwork = HashSet::<String>::new();
        for (content_id, path, analysis, artwork) in edb_content_files(conn)? {
            let path = path.unwrap_or_default();
            let artwork = artwork.filter(|p| !p.trim().is_empty());
            let in_target = target.contains(&content_id);
            if !in_target || held.holds_edb_content(content_id, &path) {
                if in_target && !path.trim().is_empty() {
                    shared.insert(usb_path_key(&path));
                }
                kept_artwork.extend(artwork);
                continue;
            }
            removed_artwork.extend(artwork);
            files.extend(track_row_files(Some(&path), analysis.as_deref(), None));
            if !path.trim().is_empty() {
                removed.entry(usb_path_key(&path)).or_insert(path);
            }
            removed_ids.push(content_id);
        }
        files.extend(
            removed_artwork
                .difference(&kept_artwork)
                .flat_map(|artwork| track_row_files(None, None, Some(artwork))),
        );
        let tx = conn.transaction()?;
        for playlist_id in &edb_targets {
            crate::edb::delete_edb_playlist(&tx, *playlist_id)?;
        }
        delete_edb_tracks(&tx, &removed_ids)?;
        tx.commit()?;
        result.edb_playlists = edb_targets.len();
    }
    let t19 = session.edb()?.and_then(|conn| t19_property_from_conn(conn));
    if let (Some(parsed), Some(pdb_path)) = (&parsed, &pdb_path)
        && !pdb_targets.is_empty()
    {
        use crate::pdb::{sentinel::rebuild_sentinel_btrees_inplace, writer::remove_rows_inplace};
        let target: HashSet<u32> = parsed
            .playlist_entries
            .iter()
            .filter(|e| pdb_targets.contains(&e.playlist_id))
            .map(|e| e.track_id)
            .collect();
        let mut removed_ids = HashSet::<u32>::new();
        for track in parsed.tracks.iter().filter(|t| target.contains(&t.id)) {
            let key = usb_path_key(&track.track_file_path);
            if held.holds_pdb_track(track) {
                shared.insert(key);
                continue;
            }
            removed_ids.insert(track.id);
            files.extend(track_row_files(
                Some(&track.track_file_path),
                Some(&track.anlz_path),
                None,
            ));
            removed
                .entry(key)
                .or_insert_with(|| track.track_file_path.clone());
        }
        files.extend(
            artwork_only_of(parsed, &removed_ids)
                .iter()
                .filter_map(|id| parsed.artworks.get(id))
                .flat_map(|artwork| track_row_files(None, None, Some(artwork))),
        );
        let mut bytes = std::fs::read(pdb_path)?;
        remove_rows_inplace(
            &mut bytes,
            pdb::table::PLAYLIST_TREE,
            &pdb_targets,
            crate::pdb::row::playlist_tree_id,
        );
        remove_rows_inplace(
            &mut bytes,
            pdb::table::PLAYLIST_ENTRIES,
            &pdb_targets,
            crate::pdb::row::playlist_entry_playlist_id,
        );
        // Tombstoning sets the D flag (0x10) on the pages it changes; an
        // outdated sentinel B-tree makes DJ software reject the database.
        rebuild_sentinel_btrees_inplace(&mut bytes);
        remove_pdb_tracks_in(&mut bytes, &removed_ids, t19.as_ref())?;
        session.write_pdb(&bytes)?;
        result.pdb_playlists = pdb_targets.len();
    }
    result.shared_track_count = shared.len();
    result.exclusive_track_paths = removed.into_values().collect();
    result.stale_files = held.unheld_files(&usb_root, files);
    Ok(result)
}

/// [`remove_playlists_in`] in a write session of its own, written back to
/// the USB.
#[cfg(test)]
pub(crate) fn remove_playlist_and_tracks_from_pdb(
    usb_root: &Path,
    playlist_id_hint: Option<&str>,
    name_candidates: &[String],
    warnings: &mut Vec<WarningEntry>,
) -> BackendResult<PlaylistRemoval> {
    let mut session = UsbWriteSession::without_service(usb_root);
    let result = remove_playlists_in(&mut session, playlist_id_hint, name_candidates, warnings)?;
    session.commit()?;
    Ok(result)
}

/// What `remove_pdb_tracks_in` removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PdbTrackRemoval {
    pub playlist_entries: usize,
    pub track_rows: usize,
    pub artwork_rows: usize,
}

/// Removes `track_ids` from the PDB `bytes` in place: their playlist entries
/// (`tt=8`), their rows (`tt=0`) and the artwork rows (`tt=13`) no other
/// track uses. Row-presence bits are cleared, page layout and table chains
/// are untouched, the sentinel B-trees rebuilt. tt=19 then follows the new
/// track count and `t19` (the eDB's property row), as an export's write
/// does: a no-op on a page rekordbox or a player wrote. History entries are
/// not touched; callers keep history tracks out of `track_ids`.
pub(crate) fn remove_pdb_tracks_in(
    bytes: &mut [u8],
    track_ids: &HashSet<u32>,
    t19: Option<&crate::pdb::t19::T19Property>,
) -> BackendResult<PdbTrackRemoval> {
    use crate::pdb::{sentinel::rebuild_sentinel_btrees_inplace, writer::remove_rows_inplace};

    let mut result = PdbTrackRemoval::default();
    if track_ids.is_empty() {
        return Ok(result);
    }
    let artwork = artwork_only_of(&crate::pdb::reader::parse_pdb_bytes(bytes)?, track_ids);
    result.playlist_entries = remove_rows_inplace(
        bytes,
        pdb::table::PLAYLIST_ENTRIES,
        track_ids,
        crate::pdb::row::playlist_entry_track_id,
    );
    result.track_rows = remove_rows_inplace(
        bytes,
        pdb::table::TRACKS,
        track_ids,
        crate::pdb::row::track_id,
    );
    result.artwork_rows = remove_rows_inplace(
        bytes,
        pdb::table::ARTWORK,
        &artwork,
        crate::pdb::row::artwork_id,
    );
    if result.track_rows > 0 || result.artwork_rows > 0 {
        rebuild_sentinel_btrees_inplace(bytes);
    }
    if result.track_rows > 0 {
        crate::service::repair::apply_pdb_t19_template_state_repair(bytes, t19)?;
    }
    Ok(result)
}

/// [`remove_pdb_tracks_in`] on the staged PDB; the caller's write session
/// writes it back.
pub fn remove_tracks_from_pdb(
    usb_root: &Path,
    track_ids: &HashSet<u32>,
    t19: Option<&crate::pdb::t19::T19Property>,
) -> BackendResult<PdbTrackRemoval> {
    let Some(pdb_path) = UsbDatabases::present(usb_root)?
        .pdb()
        .map(Path::to_path_buf)
    else {
        return Ok(PdbTrackRemoval::default());
    };
    let mut bytes = std::fs::read(&pdb_path)?;
    let result = remove_pdb_tracks_in(&mut bytes, track_ids, t19)?;
    if result != PdbTrackRemoval::default() {
        std::fs::write(&pdb_path, &bytes)?;
    }
    Ok(result)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MirrorOrphanCleanup {
    pub removed_edb_content: usize,
    pub removed_pdb_tracks: usize,
    pub removed_pdb_artwork: usize,
}

/// Mirror export only. Removes each database's rows at the media files the
/// prune step deletes (`filter_prunable_stale_paths_for_playlist` cleared
/// them: no other playlist and no history holds them), and its rows with
/// the content fingerprint of the other database's, with
/// [`delete_edb_tracks`] and [`remove_pdb_tracks_in`]. Without this the rows
/// outlive their files, and strict parity then reports indexed audio files
/// missing from the USB.
pub fn remove_orphaned_dropped_tracks_from_dbs(
    session: &mut UsbWriteSession<'_>,
    prunable_media_paths: &[String],
) -> BackendResult<MirrorOrphanCleanup> {
    let usb_root = session.usb_root().to_path_buf();
    let usb_root = usb_root.as_path();
    let mut result = MirrorOrphanCleanup::default();

    let target_keys: HashSet<String> = prunable_media_paths
        .iter()
        .filter_map(|p| normalize_owned_export_path(usb_root, p))
        .filter(|p| p.starts_with("/Contents/"))
        .map(|p| usb_path_key(&p))
        .collect();
    if target_keys.is_empty() {
        return Ok(result);
    }
    let is_target = |path: &str| {
        normalize_owned_export_path(usb_root, path)
            .is_some_and(|norm| target_keys.contains(&usb_path_key(&norm)))
    };
    let pdb_path = session
        .databases()?
        .and_then(|d| d.pdb().map(Path::to_path_buf));
    let parsed = pdb_path.as_deref().map(parse_pdb).transpose()?;

    // Post-write "still held somewhere" guard. After the mirror write the
    // target playlist's entries are exactly the manifest, so a dropped track
    // that any playlist or the history still holds, in either database, is
    // left alone. Each database removes its own rows at the pruned files.
    let no_targets = (HashSet::new(), HashSet::new());
    let held = HeldElsewhere::read(
        usb_root,
        parsed.as_ref().map(|parsed| (parsed, &no_targets.0)),
        session.edb()?.map(|conn| (&*conn, &no_targets.1)),
    )?;

    // Each database's orphans: its unheld rows at the pruned files, first,
    // then its unheld rows with the content fingerprint (size, title,
    // artist) of the other database's, for a row whose path is written
    // differently.
    let edb_rows = match session.edb()? {
        Some(conn) => crate::service::usb::track_facts::read_edb_content_tracks(conn)?,
        None => Vec::new(),
    };
    let pdb_tracks = parsed
        .as_ref()
        .map(|parsed| {
            parsed
                .tracks
                .iter()
                .filter(|t| !held.holds_pdb_track(t))
                .map(|t| (t, pdb_track_fingerprint(parsed, t)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let edb_rows = edb_rows
        .iter()
        .filter_map(|row| Some((row.content_id?, row)))
        .filter(|(id, row)| !held.holds_edb_content(*id, &row.path))
        .collect::<Vec<_>>();
    let pdb_at_files = pdb_tracks
        .iter()
        .filter(|(t, _)| is_target(&t.track_file_path))
        .collect::<Vec<_>>();
    let edb_at_files = edb_rows
        .iter()
        .filter(|(_, row)| is_target(&row.path))
        .collect::<Vec<_>>();
    let pdb_fingerprints = pdb_at_files
        .iter()
        .filter_map(|(_, fp)| fp.clone())
        .collect::<HashSet<_>>();
    let edb_fingerprints = edb_at_files
        .iter()
        .filter_map(|(_, row)| row.fingerprint.clone())
        .collect::<HashSet<_>>();
    let edb_orphans = edb_rows
        .iter()
        .filter(|(_, row)| {
            is_target(&row.path)
                || row
                    .fingerprint
                    .as_ref()
                    .is_some_and(|fp| pdb_fingerprints.contains(fp))
        })
        .map(|(id, _)| *id)
        .collect::<Vec<_>>();
    let pdb_orphans = pdb_tracks
        .iter()
        .filter(|(t, fp)| {
            is_target(&t.track_file_path)
                || fp.as_ref().is_some_and(|fp| edb_fingerprints.contains(fp))
        })
        .map(|(t, _)| t.id)
        .collect::<HashSet<u32>>();

    if !edb_orphans.is_empty()
        && let Some(conn) = session.edb()?
    {
        let tx = conn.transaction()?;
        result.removed_edb_content = delete_edb_tracks(&tx, &edb_orphans)?.1;
        tx.commit()?;
    }
    let t19 = session.edb()?.and_then(|conn| t19_property_from_conn(conn));
    if let Some(pdb_path) = &pdb_path
        && !pdb_orphans.is_empty()
    {
        let mut bytes = std::fs::read(pdb_path)?;
        let removal = remove_pdb_tracks_in(&mut bytes, &pdb_orphans, t19.as_ref())?;
        result.removed_pdb_tracks = removal.track_rows;
        result.removed_pdb_artwork = removal.artwork_rows;
        if removal != PdbTrackRemoval::default() {
            session.write_pdb(&bytes)?;
        }
    }

    if result != MirrorOrphanCleanup::default() {
        logging::debug(
            "export",
            format!(
                "mirror export removed {} from eDB and {} ({}) from PDB — no other playlist or history references them",
                counted(
                    result.removed_edb_content,
                    "dropped-track content row",
                    "dropped-track content rows"
                ),
                counted(result.removed_pdb_tracks, "track row", "track rows"),
                counted(result.removed_pdb_artwork, "artwork row", "artwork rows")
            ),
        );
    }

    Ok(result)
}

pub fn verify_edb_content(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
) -> BackendResult<()> {
    let mut warnings = Vec::<WarningEntry>::new();
    let Some(conn) = open_edb_from_usb_root(usb_root, &mut warnings) else {
        return Err(BackendError::Internal(format!(
            "export verification failed: unable to read eDB ({})",
            warnings
                .iter()
                .map(|w| w.message.as_str())
                .collect::<Vec<_>>()
                .join(" | ")
        )));
    };
    verify_edb_content_with_conn(usb_root, &conn, playlist, None, manifest, true)
}

/// `playlist_id`: the eDB row the export wrote (same-named playlists in other
/// folders are other playlists); None looks it up by name.
/// With `check_assets`, also that the analysis and artwork files the export
/// wrote are on the stick; a purge export checks its database rows before it
/// copies them.
pub fn verify_edb_content_with_conn(
    usb_root: &Path,
    conn: &rusqlite::Connection,
    playlist: &ExportPlaylistData,
    playlist_id: Option<i64>,
    manifest: &ExportManifest,
    check_assets: bool,
) -> BackendResult<()> {
    let playlist_id: i64 = match playlist_id {
        Some(id) => Some(id),
        None => preferred_export_playlist_row_id(conn, &playlist.name)?,
    }
    .ok_or_else(|| {
        BackendError::Internal(format!(
            "export verification failed: playlist not found in eDB: {}",
            playlist.name
        ))
    })?;

    for track in &manifest.tracks {
        let row = conn
            .query_row(
                r#"
                SELECT c.content_id, c.analysisDataFilePath, img.path
                FROM content c
                LEFT JOIN image img ON img.image_id = c.image_id
                WHERE c.path = ?1
                LIMIT 1
                "#,
                params![track.exported_path],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;

        let Some((content_id, analysis_path, image_path)) = row else {
            return Err(BackendError::Internal(format!(
                "export verification failed: content row missing for exported path {}",
                track.exported_path
            )));
        };

        let linked: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2 LIMIT 1",
                params![playlist_id, content_id],
                |row| row.get(0),
            )
            .optional()?;
        if linked.is_none() {
            return Err(BackendError::Internal(format!(
                "export verification failed: playlist_content missing for content_id {content_id}"
            )));
        }

        if check_assets && track.owns_waveform {
            verify_optional_export_asset_exists(usb_root, analysis_path.as_deref(), "analysis")?;
        }
        if check_assets && track.owns_artwork {
            verify_optional_export_asset_exists(usb_root, image_path.as_deref(), "artwork")?;
        }
    }

    Ok(())
}

pub fn verify_pdb_content(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
) -> BackendResult<()> {
    let Some(pdb_path) = UsbDatabases::of(usb_root)?.pdb().map(Path::to_path_buf) else {
        return Err(BackendError::Internal(
            "export verification failed: the USB has no PDB".to_string(),
        ));
    };
    let parsed = parse_pdb(&pdb_path)?;

    let playlist_ids = parsed
        .playlist_tree
        .iter()
        .filter(|node| !node.is_folder && node.name == playlist.name)
        .map(|node| node.id)
        .collect::<Vec<_>>();
    if playlist_ids.is_empty() {
        return Err(BackendError::Internal(format!(
            "export verification failed: playlist not found in PDB: {}",
            playlist.name
        )));
    }

    let track_path_by_id = parsed
        .tracks
        .iter()
        .map(|t| (t.id, usb_path_key(&t.track_file_path)))
        .collect::<HashMap<_, _>>();
    let expected_paths = manifest
        .tracks
        .iter()
        .map(|t| usb_path_key(&t.exported_path))
        .collect::<HashSet<_>>();

    let mut matched = HashSet::<String>::new();
    for playlist_id in playlist_ids {
        for entry in parsed
            .playlist_entries
            .iter()
            .filter(|e| e.playlist_id == playlist_id)
        {
            if let Some(path) = track_path_by_id.get(&entry.track_id)
                && expected_paths.contains(path)
            {
                matched.insert(path.clone());
            }
        }
    }

    if matched.len() < expected_paths.len() {
        return Err(BackendError::Internal(format!(
            "export verification failed: PDB playlist entries matched {}/{} exported tracks",
            matched.len(),
            expected_paths.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_usb_playlist_numeric_id;

    #[test]
    fn parse_usb_playlist_numeric_id_valid() {
        assert_eq!(parse_usb_playlist_numeric_id(Some("usb-pl-42")), Some(42));
        assert_eq!(parse_usb_playlist_numeric_id(Some("usb-pl-0")), Some(0));
        assert_eq!(
            parse_usb_playlist_numeric_id(Some("usb-pl-4294967295")),
            Some(u32::MAX)
        );
    }

    #[test]
    fn parse_usb_playlist_numeric_id_trims_whitespace() {
        assert_eq!(parse_usb_playlist_numeric_id(Some("  usb-pl-7  ")), Some(7));
    }

    #[test]
    fn parse_usb_playlist_numeric_id_rejects_bad_input() {
        assert_eq!(parse_usb_playlist_numeric_id(None), None);
        assert_eq!(parse_usb_playlist_numeric_id(Some("")), None);
        assert_eq!(parse_usb_playlist_numeric_id(Some("42")), None);
        assert_eq!(parse_usb_playlist_numeric_id(Some("pl-42")), None);
        assert_eq!(parse_usb_playlist_numeric_id(Some("usb-pl-")), None);
        assert_eq!(parse_usb_playlist_numeric_id(Some("usb-pl-abc")), None);
    }
}
