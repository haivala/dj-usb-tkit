//! Dev tools only: a play-history session written to a USB the way an older
//! player writes one: to the PDB only (`t11` session + `t12` entries), so the
//! eDB lacks it until the app's history sync runs. The docs' demo stick gets
//! its sessions this way (`doc_media_demo` bin).

use crate::error::{BackendError, BackendResult};
use crate::pdb::file::pdb_page_size;
use crate::pdb::reader::parse_pdb_bytes;
use std::path::Path;

/// Appends the next "HISTORY NNN" session, its entries the PDB's tracks
/// titled `titles`, in that order. Returns the session's name.
pub fn append_player_history_session(usb_root: &Path, titles: &[String]) -> BackendResult<String> {
    // The stick's own file, as a player writes it: never this computer's
    // staged copy (the app finds the change when it next reads the USB).
    let pdb_path = super::vendor_compat::vendor_pdb_path(usb_root);
    let mut bytes = std::fs::read(&pdb_path)?;
    let parsed = parse_pdb_bytes(&bytes)?;
    // Numbered among the played sessions: a fresh PDB's blank template rows
    // (`t17`) don't count.
    let session_id = parsed
        .history_playlists
        .iter()
        .filter(|row| super::history::is_named_history_playlist(&row.name))
        .map(|row| row.id)
        .max()
        .unwrap_or(0)
        + 1;
    let name = format!("HISTORY {session_id:03}");
    let entries = titles
        .iter()
        .enumerate()
        .map(|(i, title)| {
            let track = parsed
                .tracks
                .iter()
                .find(|track| &track.title == title)
                .ok_or_else(|| {
                    BackendError::Internal(format!("no track titled {title:?} on the USB"))
                })?;
            Ok((i as u32 + 1, track.id))
        })
        .collect::<BackendResult<Vec<_>>>()?;
    let page_size = pdb_page_size(&bytes)?;
    crate::pdb::writer::append_history_session_in_place(
        &mut bytes, session_id, &name, true, &entries, page_size,
    )?;
    std::fs::write(&pdb_path, &bytes)?;
    Ok(name)
}
