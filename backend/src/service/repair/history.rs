//! Play history in both databases: each session one database has, or has
//! differently, is written to the other, the way USB History merges them.

use super::*;
use crate::service::usb::history::{
    HistoryDb, StoredHistorySession, history_session_source, select_history_rows,
    stored_history_sessions,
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
        out.entry(audio_path_key(&path)).or_insert(id);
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
        let mut stmt =
            conn.prepare("SELECT content_id, path FROM content WHERE path IS NOT NULL")?;
        let edb_paths = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .filter_map(|row| row.ok())
            .filter_map(|(id, path)| Some((u32::try_from(id).ok()?, path)))
            .collect::<Vec<_>>();
        let pdb_by_path = ids_by_path(pdb_paths.iter().cloned());
        let edb_by_path = ids_by_path(edb_paths.iter().cloned());
        let across = |paths: &[(u32, String)], other: &HashMap<String, u32>| {
            paths
                .iter()
                .filter_map(|(id, path)| Some((*id, *other.get(&audio_path_key(path))?)))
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
            Some(HistoryDb::Pdb) => {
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
            Some(HistoryDb::Edb) => {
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
    let page_size = crate::pdb_reader::pdb_page_size(bytes)?;
    for session in sessions {
        crate::pdb_writer::append_history_session_in_place(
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
        if session.new_session {
            tx.execute(
                "INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent) \
                 VALUES (?1, 0, ?2, 0, 0)",
                params![session.id, session.name],
            )?;
        }
        tx.execute(
            "DELETE FROM history_content WHERE history_id = ?1",
            params![session.id],
        )?;
        for &(index, content_id) in &session.entries {
            tx.execute(
                "INSERT INTO history_content(history_id, content_id, sequenceNo) \
                 VALUES (?1, ?2, ?3)",
                params![session.id, content_id, index],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// The history sync for a database the strict parity repair has just
/// rebuilt from the other, in `session`: the rebuild writes playlists only,
/// and the sync fix is offered only when the preview saw both databases, so
/// the rebuilt database gets the other's sessions here, in the same pass.
/// Returns the sessions written.
pub(super) fn sync_history_into_rebuilt_database(
    usb_root: &std::path::Path,
    session: &mut staging::UsbWriteSession<'_>,
) -> BackendResult<usize> {
    let pdb_path = staging::required_pdb(usb_root)?;
    let mut bytes = std::fs::read(&pdb_path)?;
    let Some(conn) = session.edb()? else {
        return Ok(0);
    };
    let plan = plan_history_sync(&parse_pdb_bytes(&bytes)?, conn)?;
    if !plan.edb.is_empty() {
        apply_edb_history_sync(conn, &plan.edb)?;
    }
    if !plan.pdb.is_empty() {
        apply_pdb_history_sync(&mut bytes, &plan.pdb)?;
        std::fs::write(&pdb_path, &bytes)?;
    }
    Ok(plan.pdb.len() + plan.edb.len())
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
