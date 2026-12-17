//! Stray tracks: rows a database lists that none of its own playlists and
//! none of its own play history sessions hold. Each database is checked on
//! its own. Rekordbox writes a track into a database with the playlist
//! that holds it, so a stray row is what an interrupted export, an older
//! writer or a playlist removed by hand left behind: the players browsing
//! that database list a track no playlist has, and when the other database
//! has no row for its file, the players reading that one don't list it at
//! all. The fix removes the rows; the files they name stay on the stick.

use super::*;

/// The stray rows of each database.
#[derive(Debug, Default, Clone)]
pub(super) struct StrayTracks {
    /// PDB track rows: (track id, audio path).
    pub(super) pdb: Vec<(u32, String)>,
    /// eDB `content` rows: (content id, audio path).
    pub(super) edb: Vec<(i64, String)>,
    /// How many of them name an audio file the other database has no row
    /// for: the tracks Check files counts as missing on some players.
    pub(super) one_database: usize,
}

impl StrayTracks {
    pub(super) fn is_empty(&self) -> bool {
        self.pdb.is_empty() && self.edb.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.pdb.len() + self.edb.len()
    }
}

/// Each database's rows that no playlist and no play history session of
/// the same database holds. Needs both databases (with one missing, strict
/// parity rebuilds it from the other).
pub(super) fn detect_stray_tracks(
    parsed: &ParsedPdb,
    conn: &rusqlite::Connection,
) -> BackendResult<StrayTracks> {
    let pdb_held: HashSet<u32> = parsed
        .playlist_entries
        .iter()
        .map(|e| e.track_id)
        .chain(crate::service::usb::history::pdb_history_track_ids(parsed))
        .collect();
    let mut edb_held: HashSet<i64> = crate::edb::edb_history_content_ids(conn)?;
    if table_exists(conn, "playlist_content") {
        edb_held.extend(
            crate::edb::read_playlist_content_pairs(conn)?
                .into_iter()
                .map(|(_, content_id)| content_id),
        );
    }
    let edb_files = crate::edb::read_content_files(conn)?;

    let edb_keys: HashSet<String> = edb_files
        .iter()
        .filter_map(|(_, path, _, _)| path.as_deref())
        .map(usb_path_key)
        .filter(|key| !key.is_empty())
        .collect();
    let pdb_keys: HashSet<String> = parsed
        .tracks
        .iter()
        .map(|t| usb_path_key(&t.track_file_path))
        .filter(|key| !key.is_empty())
        .collect();

    let mut found = StrayTracks::default();
    for track in parsed.tracks.iter().filter(|t| !pdb_held.contains(&t.id)) {
        let key = usb_path_key(&track.track_file_path);
        found.one_database += usize::from(!key.is_empty() && !edb_keys.contains(&key));
        found.pdb.push((track.id, track.track_file_path.clone()));
    }
    for (content_id, path, _, _) in &edb_files {
        if edb_held.contains(content_id) {
            continue;
        }
        let path = path.clone().unwrap_or_default();
        let key = usb_path_key(&path);
        found.one_database += usize::from(!key.is_empty() && !pdb_keys.contains(&key));
        found.edb.push((*content_id, path));
    }
    found.pdb.sort_by(|a, b| a.1.cmp(&b.1));
    found.edb.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(found)
}

/// Removes the rows [`detect_stray_tracks`] finds on the databases as the
/// earlier fixes in this pass left them (strict parity and the history sync
/// may have given a track a playlist or a history session): the eDB
/// `content` rows with `delete_edb_tracks`, then the PDB track rows and the
/// artwork rows only they used with `remove_tracks_from_pdb`. Files are
/// never deleted. Returns (PDB rows removed, eDB rows removed).
pub(super) fn apply_stray_tracks_repair(
    usb_root: &Path,
    edb_conn: Option<&mut rusqlite::Connection>,
) -> BackendResult<(usize, usize)> {
    let pdb_path = staging::required_pdb(usb_root)?;
    let parsed = parse_pdb(&pdb_path)?;
    let Some(mut handle) = EdbRw::shared_or_open(edb_conn, usb_root) else {
        return Err(BackendError::Internal(
            "the eDB could not be opened".to_string(),
        ));
    };
    let found = detect_stray_tracks(&parsed, handle.conn())?;
    if found.is_empty() {
        return Ok((0, 0));
    }

    let mut edb_removed = 0;
    if !found.edb.is_empty() {
        let ids: Vec<i64> = found.edb.iter().map(|(id, _)| *id).collect();
        let tx = handle.conn().transaction()?;
        edb_removed = delete_edb_tracks(&tx, &ids)?.1;
        tx.commit()?;
    }
    let mut pdb_removed = 0;
    if !found.pdb.is_empty() {
        let ids: HashSet<u32> = found.pdb.iter().map(|(id, _)| *id).collect();
        let t19 = crate::service::export_helpers::edb_t19_property(usb_root);
        pdb_removed = remove_tracks_from_pdb(usb_root, &ids, t19.as_ref())?.track_rows;
    }
    Ok((pdb_removed, edb_removed))
}
