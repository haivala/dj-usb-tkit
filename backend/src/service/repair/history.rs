//! Play history in both databases: each session one database has, or has
//! differently, is written to the other, the way USB History merges them.

use super::*;
use crate::service::usb::history::{
    StoredHistorySession, history_session_source, select_history_rows, stored_history_sessions,
};
use std::collections::{BTreeMap, BTreeSet};

/// One session to write to a database: `entries` are (entry index, track ID)
/// in that database's own numbering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HistorySessionWrite {
    pub(super) id: u32,
    pub(super) name: String,
    /// The database has no row for the session yet.
    pub(super) new_session: bool,
    pub(super) entries: Vec<(u32, u32)>,
}

/// What the history sync writes, worked out from both databases as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct HistorySyncPlan {
    /// Sessions appended to the PDB (`t11`/`t12`).
    pub(super) pdb: Vec<HistorySessionWrite>,
    /// Sessions written to the eDB, replacing its entries for that session.
    pub(super) edb: Vec<HistorySessionWrite>,
}

/// The first track ID per audio path key, from (ID, path) pairs.
fn ids_by_path(rows: impl IntoIterator<Item = (u32, String)>) -> HashMap<String, u32> {
    let mut rows = rows.into_iter().collect::<Vec<_>>();
    rows.sort_by_key(|(id, _)| *id);
    let mut out = HashMap::new();
    for (id, path) in rows {
        out.entry(usb_path_key(&path)).or_insert(id);
    }
    out
}

/// Maps one database's track IDs to the other's by audio path: the two
/// number their tracks on their own (`docs/eDB.md`), so an ID never carries
/// over.
struct TrackIdMap {
    pdb_to_edb: HashMap<u32, u32>,
    edb_to_pdb: HashMap<u32, u32>,
}

impl TrackIdMap {
    fn new(parsed: &ParsedPdb, conn: &rusqlite::Connection) -> BackendResult<Self> {
        let pdb_paths = parsed
            .tracks
            .iter()
            .map(|t| (t.id, t.track_file_path.clone()))
            .collect::<Vec<_>>();
        let edb_paths = crate::edb::read_content_paths(conn)?
            .into_iter()
            .filter_map(|(id, path)| Some((u32::try_from(id).ok()?, path)))
            .collect::<Vec<_>>();
        let pdb_by_path = ids_by_path(pdb_paths.iter().cloned());
        let edb_by_path = ids_by_path(edb_paths.iter().cloned());
        let across = |paths: &[(u32, String)], other: &HashMap<String, u32>| {
            paths
                .iter()
                .filter_map(|(id, path)| Some((*id, *other.get(&usb_path_key(path))?)))
                .collect::<HashMap<_, _>>()
        };
        Ok(Self {
            pdb_to_edb: across(&pdb_paths, &edb_by_path),
            edb_to_pdb: across(&edb_paths, &pdb_by_path),
        })
    }
}

/// A session's entries in the other database's numbering; an entry whose
/// track that database doesn't have is left out.
fn map_entries(entries: &[(u32, u32)], ids: &HashMap<u32, u32>) -> Vec<(u32, u32)> {
    entries
        .iter()
        .filter_map(|&(index, track_id)| Some((index, *ids.get(&track_id)?)))
        .collect()
}

/// A session's entries whose track the other database has too.
fn known_entries(entries: &[(u32, u32)], ids: &HashMap<u32, u32>) -> Vec<(u32, u32)> {
    entries
        .iter()
        .copied()
        .filter(|(_, track_id)| ids.contains_key(track_id))
        .collect()
}

/// The history sync for a USB: both databases' sessions merged by session
/// number the way USB History merges them ([`history_session_source`]), the
/// winning copy written to the database whose copy differs. The PDB is only
/// ever added to: it wins every session it has tracks for. Without the eDB's
/// history tables nothing is planned.
pub(super) fn plan_history_sync(
    parsed: &ParsedPdb,
    conn: &rusqlite::Connection,
) -> BackendResult<HistorySyncPlan> {
    if !table_exists(conn, "history") || !table_exists(conn, "history_content") {
        return Ok(HistorySyncPlan::default());
    }
    let (pdb_playlists, pdb_entries) =
        select_history_rows(&parsed.history_playlists, &parsed.history_entries);
    let pdb_sessions = stored_history_sessions(&pdb_playlists, &pdb_entries);
    let (edb_playlists, edb_entries) = crate::edb::read_edb_history(conn)?;
    let edb_sessions = stored_history_sessions(&edb_playlists, &edb_entries);
    let ids = TrackIdMap::new(parsed, conn)?;
    Ok(plan_from_sessions(&pdb_sessions, &edb_sessions, &ids))
}

fn plan_from_sessions(
    pdb_sessions: &BTreeMap<u32, StoredHistorySession>,
    edb_sessions: &BTreeMap<u32, StoredHistorySession>,
    ids: &TrackIdMap,
) -> HistorySyncPlan {
    let mut plan = HistorySyncPlan::default();
    let numbers = pdb_sessions
        .keys()
        .chain(edb_sessions.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    for id in numbers {
        let (pdb, edb) = (pdb_sessions.get(&id), edb_sessions.get(&id));
        match history_session_source(pdb, edb, |s| !s.entries.is_empty()) {
            Some(staging::DbKind::Pdb) => {
                let Some(pdb) = pdb else { continue };
                let entries = map_entries(&pdb.entries, &ids.pdb_to_edb);
                match edb {
                    None if entries.is_empty() => {}
                    // The same on the tracks both databases have: an entry
                    // the PDB's copy couldn't hold stays in the eDB's.
                    Some(edb) if known_entries(&edb.entries, &ids.edb_to_pdb) == entries => {}
                    _ => {
                        plan.edb.push(HistorySessionWrite {
                            id,
                            name: pdb.name.clone(),
                            new_session: edb.is_none(),
                            entries,
                        });
                    }
                }
            }
            Some(staging::DbKind::Edb) => {
                let Some(edb) = edb else { continue };
                // The PDB has no entries for the session here (else it
                // would win), so only a session with tracks to add counts.
                let entries = map_entries(&edb.entries, &ids.edb_to_pdb);
                if !entries.is_empty() {
                    plan.pdb.push(HistorySessionWrite {
                        id,
                        name: edb.name.clone(),
                        new_session: pdb.is_none(),
                        entries,
                    });
                }
            }
            None => {}
        }
    }
    plan
}

/// Appends the plan's PDB sessions to the PDB in `bytes`.
pub(super) fn apply_pdb_history_sync(
    bytes: &mut Vec<u8>,
    sessions: &[HistorySessionWrite],
) -> BackendResult<()> {
    let page_size = crate::pdb::file::pdb_page_size(bytes)?;
    for session in sessions {
        crate::pdb::writer::append_history_session_in_place(
            bytes,
            session.id,
            &session.name,
            session.new_session,
            &session.entries,
            page_size,
        )?;
    }
    Ok(())
}

/// Writes the plan's eDB sessions: a new `history` row where the eDB has
/// none, and the session's `history_content` replaced.
pub(super) fn apply_edb_history_sync(
    conn: &mut rusqlite::Connection,
    sessions: &[HistorySessionWrite],
) -> BackendResult<()> {
    let tx = conn.transaction()?;
    for session in sessions {
        let id = i64::from(session.id);
        if session.new_session {
            crate::edb::insert_history_session(&tx, id, &session.name)?;
        }
        let entries = session
            .entries
            .iter()
            .map(|&(index, content_id)| (i64::from(index), i64::from(content_id)))
            .collect::<Vec<_>>();
        crate::edb::replace_history_entries(&tx, id, &entries)?;
    }
    tx.commit()?;
    Ok(())
}

/// `parsed` as the history sync leaves it: with the eDB rows `content_ids`
/// (played tracks only the eDB has) added as track rows, numbered after the
/// PDB's own. The preview's per-track detectors read this, so a track the
/// sync copies is checked in the same pass as the PDB's own.
pub(super) fn pdb_with_played_tracks_copied(
    parsed: &ParsedPdb,
    conn: &rusqlite::Connection,
    content_ids: &[i64],
) -> ParsedPdb {
    let mut after = parsed.clone();
    if content_ids.is_empty() {
        return after;
    }
    let Ok(edb) = crate::edb::edb_as_parsed_pdb(conn) else {
        return after;
    };
    let wanted = content_ids
        .iter()
        .filter_map(|id| u32::try_from(*id).ok())
        .collect::<HashSet<_>>();
    let mut next_id = parsed.tracks.iter().map(|t| t.id).max().unwrap_or(0);
    for mut track in edb.tracks.into_iter().filter(|t| wanted.contains(&t.id)) {
        next_id += 1;
        track.id = next_id;
        after.tracks.push(track);
    }
    after
}

/// What [`sync_play_history_in_session`] wrote.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct HistorySyncWritten {
    /// Played tracks copied to the database that lacked them.
    pub(super) tracks: usize,
    /// Sessions written to the other database.
    pub(super) sessions: usize,
}

/// The history sync, applied in `session`: the played tracks only one
/// database has are copied to the other first ([`copy_unshared_played_tracks`]),
/// then every session is planned on the databases as they are now and
/// written. The sync fix applies it, and the strict parity repair after
/// rebuilding a missing database (whose preview saw only one database).
pub(super) fn sync_play_history_in_session(
    usb_root: &std::path::Path,
    session: &mut staging::UsbWriteSession<'_>,
) -> BackendResult<HistorySyncWritten> {
    let tracks = copy_unshared_played_tracks(usb_root, session)?;
    let pdb_path = staging::required_pdb(usb_root)?;
    let mut bytes = std::fs::read(&pdb_path)?;
    let Some(conn) = session.edb()? else {
        return Ok(HistorySyncWritten {
            tracks,
            sessions: 0,
        });
    };
    let plan = plan_history_sync(&parse_pdb_bytes(&bytes)?, conn)?;
    if !plan.edb.is_empty() {
        apply_edb_history_sync(conn, &plan.edb)?;
    }
    if !plan.pdb.is_empty() {
        apply_pdb_history_sync(&mut bytes, &plan.pdb)?;
        std::fs::write(&pdb_path, &bytes)?;
    }
    Ok(HistorySyncWritten {
        tracks,
        sessions: plan.pdb.len() + plan.edb.len(),
    })
}

/// Copies the played tracks only one database has
/// ([`unshared_played_tracks`]) to the other, merged and written like a
/// playlist's tracks ([`played_tracks_to_copy`]) but in no playlist: a
/// history session is a playlist of its own, held in the history tables.
/// The eDB is written in one transaction and the PDB built in memory; the
/// staged PDB is written before the commit and put back if it fails.
/// Returns the tracks copied.
///
/// [`unshared_played_tracks`]: crate::service::usb::history::unshared_played_tracks
/// [`played_tracks_to_copy`]: super::strict_parity::played_tracks_to_copy
fn copy_unshared_played_tracks(
    usb_root: &std::path::Path,
    session: &mut staging::UsbWriteSession<'_>,
) -> BackendResult<usize> {
    use crate::service::export_helpers::{
        PdbPlaylistWrite, build_pdb_for_playlists, read_edb_content_fields, t19_property_from_conn,
        write_edb_tracks_in_tx,
    };
    let pdb_path = staging::required_pdb(usb_root)?;
    let parsed = parse_pdb(&pdb_path)?;
    let Some(conn) = session.edb()? else {
        return Ok(0);
    };
    let played = crate::service::usb::history::unshared_played_tracks(&parsed, conn)?;
    if played.is_empty() {
        return Ok(0);
    }
    let edb_rows = read_edb_content_fields(conn)?;
    let (to_edb, to_pdb) =
        super::strict_parity::played_tracks_to_copy(usb_root, &parsed, &edb_rows, &played);
    let manifest = |tracks: Vec<ExportManifestTrack>| ExportManifest {
        generated_at: crate::service::now(),
        playlist_id: "usb-history".to_string(),
        playlist_name: String::new(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: tracks.len(),
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks,
    };
    let (to_edb, to_pdb) = (manifest(to_edb), manifest(to_pdb));
    let history_playlist = ExportPlaylistData {
        id: "usb-history".to_string(),
        name: String::new(),
        tracks: Vec::new(),
    };

    let tx = conn.transaction()?;
    write_edb_tracks_in_tx(&tx, &to_edb)?;
    let build = if to_pdb.tracks.is_empty() {
        None
    } else {
        Some(build_pdb_for_playlists(
            usb_root,
            &[PdbPlaylistWrite {
                playlist: &history_playlist,
                manifest: &to_pdb,
                mirror_playlist_entries: false,
                row_id: None,
                playlist_id: None,
                sort_order: None,
                placement: crate::edb::PlaylistPlacement::AsGiven,
                folders: None,
                tracks_only: true,
            }],
            t19_property_from_conn(&tx),
            false,
            &[],
        )?)
    };
    if let Some(build) = &build {
        std::fs::write(&pdb_path, &build.bytes)?;
    }
    if let Err(err) = tx.commit() {
        if let Some(build) = &build {
            let _ = std::fs::write(&pdb_path, &build.before);
        }
        return Err(err.into());
    }
    Ok(played.len())
}

#[cfg(test)]
pub(super) fn test_plan_from_sessions(
    pdb_sessions: &BTreeMap<u32, StoredHistorySession>,
    edb_sessions: &BTreeMap<u32, StoredHistorySession>,
    pdb_to_edb: HashMap<u32, u32>,
) -> HistorySyncPlan {
    let edb_to_pdb = pdb_to_edb.iter().map(|(p, e)| (*e, *p)).collect();
    plan_from_sessions(
        pdb_sessions,
        edb_sessions,
        &TrackIdMap {
            pdb_to_edb,
            edb_to_pdb,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::reader::{ParsedPdb, PdbTrackRow};

    #[test]
    fn history_map_keeps_every_same_path_content_id() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute(
            "CREATE TABLE content (content_id INTEGER PRIMARY KEY, path TEXT)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO content VALUES (501, '/music/a.wav'), (502, '/music/a.wav')",
            [],
        )
        .unwrap();
        let parsed = ParsedPdb {
            tracks: vec![PdbTrackRow {
                id: 1,
                track_file_path: "/music/a.wav".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let ids = TrackIdMap::new(&parsed, &conn).unwrap();
        assert_eq!(ids.pdb_to_edb.get(&1), Some(&501));
        assert_eq!(ids.edb_to_pdb.get(&501), Some(&1));
        assert_eq!(ids.edb_to_pdb.get(&502), Some(&1));

        let edb = BTreeMap::from([(
            1,
            StoredHistorySession {
                name: "HISTORY 001".to_string(),
                entries: vec![(1, 501), (2, 502)],
            },
        )]);
        let plan = plan_from_sessions(&BTreeMap::new(), &edb, &ids);
        assert_eq!(
            plan.pdb,
            [HistorySessionWrite {
                id: 1,
                name: "HISTORY 001".to_string(),
                new_session: true,
                entries: vec![(1, 1), (2, 1)],
            }]
        );
    }
}
