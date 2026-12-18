//! Writing the export eDB: playlists, content rows and cues.

use super::*;
use crate::edb::{
    delete_edb_tracks, find_content_id_by_path, insert_content_from_template, move_content_entries,
    read_content_files, sync_property_content_count, update_existing_content_row,
};
use crate::i18n::tr;
use crate::service::cues::write_edb_cues_for_content;
use crate::service::usb::staging::{UsbDatabasesExt, UsbWriteSession};

/// Writes every one of `writes` into the session's staged eDB, in one
/// transaction and in their order.
pub fn write_edb_playlists_in(
    session: &mut UsbWriteSession<'_>,
    writes: &[EdbPlaylistWrite<'_>],
) -> BackendResult<Vec<WriteExportLibraryDbResult>> {
    if session.databases()?.edb().is_none() {
        return Err(BackendError::NotFound(tr::export_error_edb_missing(
            crate::service::usb::vendor_compat::vendor_edb_path(session.usb_root()).display(),
        )));
    }
    let Some(conn) = session.edb()? else {
        return Err(BackendError::Internal(
            "unable to open eDB in read-write mode".to_string(),
        ));
    };
    let tx = conn.transaction()?;
    let results = write_edb_playlists_in_tx(&tx, writes)?;
    tx.commit()?;
    // Keep WAL mode after writes.
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    let _ = conn.execute_batch("PRAGMA journal_mode=WAL;");
    Ok(results)
}

/// One playlist for [`write_edb_playlists_in_tx`].
pub struct EdbPlaylistWrite<'a> {
    pub playlist: &'a ExportPlaylistData,
    pub manifest: &'a ExportManifest,
    /// The playlist's members become exactly the manifest's tracks, in its
    /// order; otherwise new tracks are appended.
    pub mirror_playlist_entries: bool,
    /// The playlist row the repair writes. Without one the row is found by
    /// name and moved first, as an export does.
    pub identity: Option<&'a EdbPlaylistIdentity>,
    /// Where a row found by name goes in the playlist list.
    pub placement: PlaylistPlacement,
    /// For a row found by name: the playlist's library folder path,
    /// outermost first, as folder rows with id 0 (see
    /// [`upsert_export_playlist_row_placed`]). None: a top-level library
    /// playlist, matched by name in any folder.
    pub folders: Option<&'a [crate::pdb::reader::PdbPlaylistTreeRow]>,
}

/// A playlist row's place as the repair takes it from the other database:
/// its id, its `sequenceNo` and the folders above it, outermost first.
pub struct EdbPlaylistIdentity {
    pub playlist_id: i64,
    pub sequence_no: i64,
    pub folders: Vec<crate::pdb::reader::PdbPlaylistTreeRow>,
}

/// Write every one of `writes` into the eDB inside `tx`: playlist rows,
/// content rows (inserted, or updated where they changed), membership and
/// `property`. Nothing is committed; the caller commits or rolls back, so
/// several playlists (and the PDB written beside them) succeed or fail
/// together.
pub fn write_edb_playlists_in_tx(
    tx: &rusqlite::Transaction<'_>,
    writes: &[EdbPlaylistWrite<'_>],
) -> BackendResult<Vec<WriteExportLibraryDbResult>> {
    if !table_exists(tx, "playlist")
        || !table_exists(tx, "content")
        || !table_exists(tx, "playlist_content")
    {
        return Err(BackendError::Internal(
            "eDB is missing required playlist/content tables".to_string(),
        ));
    }
    let mut results = Vec::with_capacity(writes.len());
    for write in writes {
        let EdbPlaylistWrite {
            playlist,
            manifest,
            mirror_playlist_entries,
            identity,
            placement,
            folders,
        } = *write;
        let export_date_added = manifest.export_date();
        let playlist_id = match identity {
            Some(identity) => replace_export_playlist_row_with_identity(
                tx,
                &playlist.name,
                identity.playlist_id,
                identity.sequence_no,
                &identity.folders,
            )?,
            None => upsert_export_playlist_row_placed(tx, &playlist.name, placement, folders)?,
        };
        let sort_order = crate::edb::playlist_sequence_no(tx, playlist_id);
        // Capture playlist-linked content rows by path before optional mirror-delete.
        // This avoids picking an arbitrary duplicate content row for a path.
        let mut prev_content_id_by_path = HashMap::<String, i64>::new();
        let mut existing_content_counts = HashMap::<i64, usize>::new();
        for (content_id, path) in crate::edb::read_playlist_content_paths(tx, playlist_id)? {
            *existing_content_counts.entry(content_id).or_default() += 1;
            if let Some(path) = path {
                let key = usb_path_key(&path);
                if !key.is_empty() {
                    prev_content_id_by_path.entry(key).or_insert(content_id);
                }
            }
        }

        let pre_write_content_sequence = crate::edb::read_playlist_content_ids(tx, playlist_id)?;
        if mirror_playlist_entries {
            crate::edb::clear_playlist_entries(tx, playlist_id)?;
        }

        let mut inserted_content = 0usize;
        let mut updated_content = 0usize;
        let mut linked_playlist_entries = 0usize;
        let playlist_content_columns = load_table_column_set(tx, "playlist_content")?;
        let mut seq = if mirror_playlist_entries {
            0i64
        } else if playlist_content_columns.contains("sequenceNo") {
            crate::edb::max_playlist_entry_sequence(tx, playlist_id)
        } else {
            0i64
        };
        let content_columns = load_table_column_set(tx, "content")?;
        let mut resolved_content_by_path = HashMap::<String, i64>::new();

        for track in &manifest.tracks {
            let track_path_key = usb_path_key(&track.exported_path);
            let content_id =
                if let Some(&content_id) = resolved_content_by_path.get(&track_path_key) {
                    content_id
                } else {
                    let (content_id, inserted, updated) = upsert_edb_content(
                        tx,
                        track,
                        prev_content_id_by_path.get(&track_path_key).copied(),
                        &content_columns,
                        &export_date_added,
                    )?;
                    inserted_content += usize::from(inserted);
                    updated_content += usize::from(updated);
                    resolved_content_by_path.insert(track_path_key.clone(), content_id);
                    content_id
                };

            if !mirror_playlist_entries
                && let Some(count) = existing_content_counts.get_mut(&content_id)
                && *count > 0
            {
                *count -= 1;
                continue;
            }

            seq += 1;
            link_playlist_content(tx, playlist_id, content_id, seq)?;
            linked_playlist_entries += 1;
        }
        results.push(WriteExportLibraryDbResult {
            inserted_content,
            updated_content,
            linked_playlist_entries,
            playlist_id,
            sort_order,
            written: WrittenEdbPlaylist {
                playlist_id,
                mirror_playlist_entries,
                pre_write_content_sequence,
                content_id_by_exported_path: resolved_content_by_path,
            },
        });
    }

    let Some(manifest) = writes.first().map(|w| w.manifest) else {
        return Ok(results);
    };
    sync_property_content_count(tx)?;
    // rekordbox shows the drive under this name. Without a name of this
    // drive's own (none set, or one carried over from another drive)
    // whatever is there stays, e.g. a name set in rekordbox.
    let usb_root = Path::new(&manifest.usb_root);
    if !crate::service::usb::identity::has_name_conflict(usb_root)
        && let Some(name) = crate::service::usb::identity::read_drive_name(usb_root)
    {
        crate::edb::set_device_name(tx, &name)?;
    }

    Ok(results)
}

/// Writes `manifest`'s tracks into the eDB inside `tx` as `content` rows
/// only, in no playlist: the played tracks of a history session the eDB
/// lacks (a history session is a playlist of its own). Returns the rows
/// inserted and updated.
pub(crate) fn write_edb_tracks_in_tx(
    tx: &rusqlite::Transaction<'_>,
    manifest: &ExportManifest,
) -> BackendResult<(usize, usize)> {
    if manifest.tracks.is_empty() {
        return Ok((0, 0));
    }
    let export_date_added = manifest.export_date();
    let content_columns = load_table_column_set(tx, "content")?;
    let (mut inserted, mut updated) = (0, 0);
    let mut resolved_content_by_path = HashMap::<String, i64>::new();
    for track in &manifest.tracks {
        let path_key = usb_path_key(&track.exported_path);
        if resolved_content_by_path.contains_key(&path_key) {
            continue;
        }
        let (content_id, was_inserted, was_updated) =
            upsert_edb_content(tx, track, None, &content_columns, &export_date_added)?;
        resolved_content_by_path.insert(path_key, content_id);
        inserted += usize::from(was_inserted);
        updated += usize::from(was_updated);
    }
    sync_property_content_count(tx)?;
    Ok((inserted, updated))
}

/// Writes one manifest track's `content` row in `tx`: its existing row (the
/// track's `edb_content_id`, else `preferred`, the playlist's own row of
/// its path, else any row of the path) updated where it changed, else a new
/// row, and its cues for a library track. Returns the row's id and whether
/// it was inserted or updated.
fn upsert_edb_content(
    tx: &rusqlite::Transaction<'_>,
    track: &ExportManifestTrack,
    preferred: Option<i64>,
    content_columns: &HashSet<String>,
    export_date_added: &str,
) -> BackendResult<(i64, bool, bool)> {
    let hinted_existing = match track.edb_content_id {
        Some(content_id) if crate::edb::content_exists(tx, content_id)? => Some(content_id),
        _ => None,
    };
    let preferred_existing = match preferred {
        Some(content_id) if crate::edb::content_exists(tx, content_id)? => Some(content_id),
        _ => None,
    };
    let resolved_existing = match hinted_existing.or(preferred_existing) {
        Some(content_id) => Some(content_id),
        None => find_content_id_by_path(tx, &track.exported_path)?,
    };
    let edb_track = track.edb_track();
    let mut inserted = false;
    let mut updated = false;
    let content_id = match resolved_existing {
        Some(existing) => {
            if update_existing_content_row(
                tx,
                existing,
                &edb_track,
                content_columns,
                Some(export_date_added),
            )? {
                updated = true;
            }
            // The update counters are the app's export bookkeeping; a
            // track the repair carries over from the USB keeps its own. It
            // doesn't matter where the track sits or whether it was already
            // in this playlist.
            if track.from_library {
                crate::edb::set_reexport_update_counts(
                    tx,
                    existing,
                    track.cues.len(),
                    content_columns,
                )?;
            }
            existing
        }
        None => {
            let id = insert_content_from_template(tx, &edb_track, Some(export_date_added))?;
            inserted = true;
            id
        }
    };

    // Keep one content row per exported path: merge any older duplicate
    // rows (including case-only path variants) into the row we kept.
    merge_duplicate_content_rows(tx, content_id, &track.exported_path)?;

    // The app owns the cues of tracks it exports from its library; a
    // track carried over from the USB keeps the cue rows it has.
    if track.from_library {
        write_edb_cues_for_content(tx, content_id, &track.cues, content_columns)?;
    }
    Ok((content_id, inserted, updated))
}

/// Merges every other `content` row whose path has the same USB path key as
/// `path` into `kept`, preserving playlist/history occurrences and other
/// content references before deleting the duplicate rows.
fn merge_duplicate_content_rows(
    tx: &rusqlite::Transaction<'_>,
    kept: i64,
    path: &str,
) -> BackendResult<usize> {
    let path_key = usb_path_key(path);
    let gone = read_content_files(tx)?
        .into_iter()
        .filter_map(|(content_id, path, _, _)| {
            let row_path = path?;
            (content_id != kept && usb_path_key(&row_path) == path_key).then_some(content_id)
        })
        .collect::<Vec<_>>();
    for content_id in &gone {
        move_content_entries(tx, *content_id, kept)?;
        delete_edb_tracks(tx, &[*content_id])?;
    }
    Ok(gone.len())
}
