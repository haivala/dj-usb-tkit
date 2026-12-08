//! Writing the export eDB: playlists, content rows and cues.

use super::*;
use crate::i18n::tr;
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
        let export_date_added = normalize_export_date(Some(&manifest.generated_at))
            .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
        let playlist_id = match identity {
            Some(identity) => replace_export_playlist_row_with_identity(
                tx,
                playlist,
                identity.playlist_id,
                identity.sequence_no,
                &identity.folders,
            )?,
            None => upsert_export_playlist_row_placed(tx, playlist, placement, folders)?,
        };
        let sort_order = tx
            .query_row(
                "SELECT COALESCE(sequenceNo, 0) FROM playlist WHERE playlist_id = ?1",
                params![playlist_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0);
        // Capture playlist-linked content rows by path before optional mirror-delete.
        // This avoids picking an arbitrary duplicate content row for a path.
        let mut prev_content_id_by_path = HashMap::<String, i64>::new();
        {
            let mut stmt = tx.prepare(
                r#"
                SELECT pc.content_id, c.path
                FROM playlist_content pc
                JOIN content c ON c.content_id = pc.content_id
                WHERE pc.playlist_id = ?1
                "#,
            )?;
            let rows = stmt.query_map(params![playlist_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            for row in rows {
                let (content_id, maybe_path) = row?;
                if let Some(path) = maybe_path {
                    let key = usb_path_key(&path);
                    if !key.is_empty() {
                        prev_content_id_by_path.entry(key).or_insert(content_id);
                    }
                }
            }
        }

        if mirror_playlist_entries {
            tx.execute(
                "DELETE FROM playlist_content WHERE playlist_id = ?1",
                params![playlist_id],
            )?;
        }

        let mut inserted_content = 0usize;
        let mut updated_content = 0usize;
        let mut linked_playlist_entries = 0usize;
        let playlist_content_columns = load_table_columns_tx(tx, "playlist_content")?;
        let mut seq = if mirror_playlist_entries {
            0i64
        } else if playlist_content_columns.contains("sequenceNo") {
            tx.query_row(
                "SELECT COALESCE(MAX(sequenceNo), 0) FROM playlist_content WHERE playlist_id = ?1",
                params![playlist_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
        } else {
            0i64
        };
        let content_columns = load_table_columns_tx(tx, "content")?;

        for track in &manifest.tracks {
            let track_path_key = usb_path_key(&track.exported_path);
            let (content_id, inserted, updated) = upsert_edb_content(
                tx,
                track,
                prev_content_id_by_path.get(&track_path_key).copied(),
                &content_columns,
                &export_date_added,
            )?;
            inserted_content += usize::from(inserted);
            updated_content += usize::from(updated);

            if !mirror_playlist_entries {
                let already_linked: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2 LIMIT 1",
                        params![playlist_id, content_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if already_linked.is_some() {
                    continue;
                }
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
        });
    }

    let Some(manifest) = writes.first().map(|w| w.manifest) else {
        return Ok(results);
    };
    sync_property_content_count(tx)?;
    if table_exists(tx, "property") {
        let property_columns = load_table_columns_tx(tx, "property")?;
        // rekordbox shows the drive under this name. Without a name of
        // this drive's own (none set, or one carried over from another
        // drive) whatever is there stays, e.g. a name set in rekordbox.
        let usb_root = Path::new(&manifest.usb_root);
        if property_columns.contains("deviceName")
            && !crate::service::usb::identity::has_name_conflict(usb_root)
            && let Some(name) = crate::service::usb::identity::read_drive_name(usb_root)
        {
            tx.execute("UPDATE property SET deviceName = ?1", params![name])?;
        }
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
    let export_date_added = normalize_export_date(Some(&manifest.generated_at))
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
    let content_columns = load_table_columns_tx(tx, "content")?;
    let (mut inserted, mut updated) = (0, 0);
    for track in &manifest.tracks {
        let (_, was_inserted, was_updated) =
            upsert_edb_content(tx, track, None, &content_columns, &export_date_added)?;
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
        Some(content_id) => tx
            .query_row(
                "SELECT content_id FROM content WHERE content_id = ?1",
                params![content_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?,
        None => None,
    };
    let resolved_existing = match hinted_existing.or(preferred) {
        Some(content_id) => Some(content_id),
        None => find_content_id_by_path(tx, &track.exported_path)?,
    };
    let mut inserted = false;
    let mut updated = false;
    let content_id = match resolved_existing {
        Some(existing) => {
            if update_existing_content_row(
                tx,
                existing,
                track,
                content_columns,
                Some(export_date_added),
            )? {
                updated = true;
            }
            // The update counters are the app's export bookkeeping; a
            // track the repair carries over from the USB keeps its own.
            if track.from_library {
                // As rekordbox: the first re-export of a row sets these
                // from NULL, and later re-exports leave them. It doesn't
                // matter where the track sits or whether it was already
                // in this playlist.
                for column in ["analysisDataUpdateCount", "informationUpdateCount"] {
                    if content_columns.contains(column) {
                        tx.execute(
                            &format!(
                                "UPDATE content SET {column} = 2 WHERE content_id = ?1 AND {column} IS NULL"
                            ),
                            params![existing],
                        )?;
                    }
                }
                // rekordbox's count is its tally of cue edits (each add or
                // removal is +1), which the app doesn't have. The nearest
                // match here: the track's cue count, as if each cue was added
                // once, a count already set staying, and empty until then.
                if content_columns.contains("cueUpdateCount") {
                    if track.cues.is_empty() {
                        tx.execute(
                            "UPDATE content SET cueUpdateCount = '' WHERE content_id = ?1 AND cueUpdateCount IS NULL",
                            params![existing],
                        )?;
                    } else {
                        tx.execute(
                            "UPDATE content SET cueUpdateCount = ?2 WHERE content_id = ?1 AND COALESCE(cueUpdateCount, '') = ''",
                            params![existing, track.cues.len() as i64],
                        )?;
                    }
                }
            }
            existing
        }
        None => {
            let id = insert_content_from_template(tx, track, Some(export_date_added))?;
            inserted = true;
            id
        }
    };

    // The app owns the cues of tracks it exports from its library; a
    // track carried over from the USB keeps the cue rows it has.
    if track.from_library {
        write_edb_cues_for_content(tx, content_id, &track.cues, content_columns)?;
    }
    Ok((content_id, inserted, updated))
}

/// Deletes the eDB tracks `content_ids`: their `content` rows, their
/// playlist entries and the `image` rows only they used; the `property`
/// row's track count follows. Returns the playlist entries and the rows
/// deleted.
pub(crate) fn delete_edb_tracks(
    conn: &rusqlite::Connection,
    content_ids: &[i64],
) -> BackendResult<(usize, usize)> {
    use rusqlite::OptionalExtension;
    let image = crate::edb::content_image_column(conn);
    let has_image = image != "NULL";
    let mut images = std::collections::BTreeSet::<i64>::new();
    if has_image {
        let mut stmt = conn.prepare(&format!(
            "SELECT {image} FROM content c WHERE c.content_id = ?1"
        ))?;
        for content_id in content_ids {
            if let Some(Some(image_id)) = stmt
                .query_row(params![content_id], |row| row.get::<_, Option<i64>>(0))
                .optional()?
                && image_id != 0
            {
                images.insert(image_id);
            }
        }
    }
    let (mut entries, mut rows) = (0, 0);
    for content_id in content_ids {
        let (e, r) = crate::edb::delete_edb_content(conn, *content_id)?;
        entries += e;
        rows += r;
    }
    if has_image {
        let mut used = conn.prepare(&format!(
            "SELECT 1 FROM content c WHERE {image} = ?1 LIMIT 1"
        ))?;
        for image_id in images {
            if used
                .query_row(params![image_id], |_| Ok(()))
                .optional()?
                .is_none()
            {
                conn.execute("DELETE FROM image WHERE image_id = ?1", params![image_id])?;
            }
        }
    }
    if rows > 0 {
        sync_property_content_count(conn)?;
    }
    Ok((entries, rows))
}

/// Sets the `property` row's `numberOfContents` to the eDB's `content` row
/// count, after any write that adds or removes tracks.
pub(crate) fn sync_property_content_count(conn: &rusqlite::Connection) -> BackendResult<()> {
    if table_exists(conn, "property")
        && load_table_columns(conn, "property")?
            .iter()
            .any(|c| c == "numberOfContents")
    {
        conn.execute(
            "UPDATE property SET numberOfContents = (SELECT COUNT(1) FROM content)",
            [],
        )?;
    }
    Ok(())
}

pub fn load_table_columns_tx(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
) -> BackendResult<HashSet<String>> {
    let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut out = HashSet::<String>::new();
    for row in rows {
        out.insert(row?);
    }
    Ok(out)
}

/// Rewrite the eDB `cue` rows for a `content_id` from the app's cue list.
///
/// The app owns cue rows for tracks it exports: existing rows for this content
/// are dropped and replaced. Hot cues carry `colorTableIndex`; a hot cue's
/// memory point and the playback-start cue use `-1`; a memory cue carries its
/// colour or `-1`, and its name like a hot cue. Precise decoder seek anchors (`inMpegFrameNumber`, block offsets,
/// …) are left at 0 — the CDJ recomputes them from `inUsec` + the analysis
/// file. `content.cueUpdateCount` is the caller's to set.
pub fn write_edb_cues_for_content(
    tx: &rusqlite::Transaction<'_>,
    content_id: i64,
    cues: &[TrackCue],
    content_columns: &HashSet<String>,
) -> BackendResult<()> {
    if !table_exists(tx, "cue") {
        return Ok(());
    }
    tx.execute("DELETE FROM cue WHERE content_id = ?1", params![content_id])?;
    if cues.is_empty() {
        return Ok(());
    }

    let cue_columns = load_table_columns_tx(tx, "cue")?;
    let mut cue_id = next_numeric_id(tx, "cue", "cue_id")?;

    let split = split_cues(cues);

    // Each hot cue is written twice: a memory point (kind 0) and, for the
    // first 8 by position, a hot-cue pad (kind 1) carrying the colour. Hot-slot
    // ordering is implicit in insert order. The playback-start cue is a lone
    // memory point, written first; each memory cue is a lone memory point
    // with its own colour, in position order among the hot cues.
    const MEMORY: (i64, i64) = (0, -1);
    let color_index = |cue: &TrackCue| cue.color_id.map_or(-1, i64::from);
    let mut points: Vec<(&TrackCue, Vec<(i64, i64)>)> = split
        .memory
        .into_iter()
        .map(|cue| (cue, vec![(0, color_index(cue))]))
        .chain(
            split
                .hot
                .into_iter()
                .map(|cue| (cue, vec![MEMORY, (1, i64::from(cue.color_id.unwrap_or(0)))])),
        )
        .collect();
    points.sort_by_key(|(cue, _)| cue.position_ms);
    let rows = split
        .start
        .map(|cue| (cue, vec![MEMORY]))
        .into_iter()
        .chain(points);
    for (cue, kinds) in rows {
        let in_usec = i64::from(cue.position_ms) * 1000;
        let in_frames_150 = ((f64::from(cue.position_ms) * 150.0) / 1000.0).round() as i64;
        let comment = cue.name.clone().unwrap_or_default();

        for (kind, color_table_index) in kinds {
            let mut fields: Vec<(&str, rusqlite::types::Value)> = vec![
                ("cue_id", cue_id.into()),
                ("content_id", content_id.into()),
                ("kind", kind.into()),
                ("colorTableIndex", color_table_index.into()),
                ("cueComment", comment.clone().into()),
                ("isActiveLoop", 0i64.into()),
                ("beatLoopNumerator", 0i64.into()),
                ("beatLoopDenominator", 0i64.into()),
                ("inUsec", in_usec.into()),
                ("outUsec", (-1i64).into()),
                ("in150FramePerSec", in_frames_150.into()),
                ("out150FramePerSec", (-1i64).into()),
            ];
            // Only keep columns that actually exist in this eDB's `cue` table.
            fields.retain(|(name, _)| cue_columns.contains(*name));

            let col_list = fields
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ");
            let placeholders = (1..=fields.len())
                .map(|n| format!("?{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let values: Vec<rusqlite::types::Value> = fields.into_iter().map(|(_, v)| v).collect();
            tx.execute(
                &format!("INSERT INTO cue ({col_list}) VALUES ({placeholders})"),
                rusqlite::params_from_iter(values.iter()),
            )?;
            cue_id += 1;
        }
    }

    if content_columns.contains("isHotCueAutoLoadOn") {
        tx.execute(
            "UPDATE content SET isHotCueAutoLoadOn = 1 WHERE content_id = ?1",
            params![content_id],
        )?;
    }
    Ok(())
}
/// Two SQL values equal for a content column: integers, reals and numeric
/// text compare by value (rekordbox stores some numbers as text).
fn content_values_equal(a: &rusqlite::types::Value, b: &rusqlite::types::Value) -> bool {
    use rusqlite::types::Value;
    let text = |v: &Value| match v {
        Value::Null => None,
        Value::Integer(i) => Some(i.to_string()),
        Value::Real(f) if f.fract() == 0.0 && f.abs() < 1e15 => Some((*f as i64).to_string()),
        Value::Real(f) => Some(f.to_string()),
        Value::Text(t) => Some(t.trim().to_string()),
        Value::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
    };
    text(a) == text(b)
}

/// Update an existing `content` row from `track`, writing only what changed:
/// each column the track gives a value for takes it when the row's differs.
/// A value the track doesn't carry leaves the row's own, never NULL or a
/// default over it. The app's own export touches (flags, `analysedBits`,
/// the export date as `dateAdded` on a row that has none, derived dates)
/// only apply to a track built from the library (`from_library`). Returns
/// whether the row changed.
pub fn update_existing_content_row(
    tx: &rusqlite::Transaction<'_>,
    content_id: i64,
    track: &ExportManifestTrack,
    content_columns: &HashSet<String>,
    export_date_added: Option<&str>,
) -> BackendResult<bool> {
    use rusqlite::types::Value;
    let text = |value: Option<&str>| {
        value
            .map(|v| sanitize_metadata(v).trim().to_string())
            .filter(|v| !v.is_empty())
            .map(Value::Text)
    };
    let int = |value: Option<i64>| value.map(Value::Integer);
    let from_library = track.from_library;

    // (column, value) the row should have; columns the track has no value
    // for are left out. `if_empty` columns are only filled, never replaced.
    let mut desired: Vec<(&'static str, Value)> = Vec::new();
    let mut if_empty: Vec<(&'static str, Value)> = Vec::new();
    let mut want = |column: &'static str, value: Option<Value>| {
        if let Some(value) = value
            && content_columns.contains(column)
        {
            desired.push((column, value));
        }
    };

    want("title", text(Some(&track.title)));
    want(
        "path",
        Some(track.exported_path.as_str())
            .filter(|p| !p.trim().is_empty())
            .map(|p| Value::Text(p.to_string())),
    );
    want(
        "fileName",
        Some(track.exported_path.as_str())
            .filter(|p| !p.trim().is_empty())
            .map(|p| Value::Text(content_file_name(p))),
    );
    want(
        "analysisDataFilePath",
        track
            .waveform_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(|p| Value::Text(p.to_string())),
    );
    want(
        "bpmx100",
        int(track.bpm.map(|bpm| (bpm * 100.0).round() as i64)),
    );
    want("length", int(track.duration_ms.map(duration_ms_to_seconds)));
    want(
        "artist_id_artist",
        match track.artist.trim() {
            "" => None,
            artist => int(find_or_insert_artist(tx, artist)?),
        },
    );
    want(
        "key_id",
        int(find_key_id_by_name(tx, track.key.as_deref())?),
    );
    if let Some(path) = track
        .artwork_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        && (content_columns.contains("image_id") || content_columns.contains("imageFilePath_id"))
    {
        let image_id = find_or_insert_image(tx, path)?;
        want("image_id", int(image_id));
        want("imageFilePath_id", int(image_id));
    }
    want("fileSize", int(track.file_size_bytes));
    want("fileType", int(track.file_type));
    want("trackNo", int(track.track_number.map(i64::from)));
    want("discNo", int(track.disc_number.map(i64::from)));
    want("bitrate", int(track.bitrate_kbps.map(i64::from)));
    want("samplingRate", int(track.sample_rate_hz.map(i64::from)));
    want("bitDepth", int(track.bit_depth.map(i64::from)));
    want("subtitle", text(track.subtitle.as_deref()));
    want("titleForSearch", text(track.title_for_search.as_deref()));
    want("isrc", text(track.isrc.as_deref()));
    want("djComment", text(track.comment.as_deref()));
    want(
        "kuvoDeliveryComment",
        text(track.kuvo_delivery_comment.as_deref()),
    );
    if from_library {
        want(
            "releaseYear",
            int(resolve_track_release_year_for_export(track).map(i64::from)),
        );
        want(
            "releaseDate",
            text(resolve_track_release_date_for_export(track).as_deref()),
        );
    } else {
        want("releaseYear", int(track.release_year.map(i64::from)));
        want("releaseDate", text(track.release_date.as_deref()));
    }
    want(
        "dateCreated",
        text(
            track
                .date_created
                .clone()
                .or_else(|| {
                    from_library
                        .then(|| resolve_track_created_date_for_export(track))
                        .flatten()
                })
                .as_deref(),
        ),
    );
    match normalize_export_date(track.date_added.as_deref()) {
        Some(date) => want("dateAdded", Some(Value::Text(date))),
        None if from_library && content_columns.contains("dateAdded") => {
            if let Some(date) = normalize_export_date(export_date_added) {
                if_empty.push(("dateAdded", Value::Text(date)));
            }
        }
        None => {}
    }
    want("contentLink", int(track.content_link));
    want("masterContentId", int(track.master_content_id));
    want("masterDbId", int(track.master_db_id));
    // Rating and colour only when the library has one: the app doesn't set
    // them, so a rekordbox row's own values stay (and match its PDB row).
    want("rating", int(track.rating.map(i64::from)));
    want("color_id", int(track.color_id.map(i64::from)));
    want("djPlayCount", int(track.dj_play_count.map(i64::from)));
    want(
        "artist_id_lyricist",
        int(track.artist_id_lyricist.map(i64::from)),
    );
    // A 0 id means none: rekordbox keeps such a reference NULL.
    let nonzero_id = crate::edb::nonzero_id;
    want(
        "artist_id_originalArtist",
        int(nonzero_id(track.artist_id_original_artist)),
    );
    let named_artist = |name: Option<&str>| -> BackendResult<Option<i64>> {
        match name.map(str::trim).filter(|v| !v.is_empty()) {
            Some(name) => find_or_insert_artist(tx, name),
            None => Ok(None),
        }
    };
    want(
        "artist_id_remixer",
        int(named_artist(track.remixer.as_deref())?.or(nonzero_id(track.artist_id_remixer))),
    );
    want(
        "artist_id_composer",
        int(named_artist(track.composer.as_deref())?.or(nonzero_id(track.artist_id_composer))),
    );
    // By name, as the PDB row is: the library's `genre_id` is never set, so
    // writing it would clear the genre the PDB keeps.
    want(
        "genre_id",
        match track.genre.as_deref().filter(|v| !v.trim().is_empty()) {
            Some(genre) => int(crate::edb::find_or_insert_genre(tx, genre)?),
            None => None,
        },
    );
    want(
        "label_id",
        match track.label.as_deref().filter(|v| !v.trim().is_empty()) {
            Some(label) => int(crate::edb::find_or_insert_label(tx, label)?),
            None => int(nonzero_id(track.label_id)),
        },
    );
    if from_library {
        // rekordbox writes 41 on a new row (see `insert_content_from_template`)
        // and 105 when it re-exports the row.
        want(
            "analysedBits",
            Some(Value::Integer(if track.waveform_path.is_some() {
                105
            } else {
                0
            })),
        );
        want("isHotCueAutoLoadOn", Some(Value::Integer(1)));
        // Always 0, though rekordbox writes 1: the app never publishes to KUVO.
        want("isKuvoDeliverStatusOn", Some(Value::Integer(0)));
        want("hasModified", Some(Value::Integer(0)));
    }
    // The album is only filled in: a row's own album stays.
    if content_columns.contains("album_id")
        && let Some(album) = track.album.as_deref().filter(|v| !v.trim().is_empty())
    {
        let existing_album_id: Option<i64> = tx
            .query_row(
                "SELECT album_id FROM content WHERE content_id = ?1",
                params![content_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if existing_album_id.is_none()
            && let Some(album_id) = find_or_insert_album(tx, Some(album), Some(&track.artist))?
        {
            if_empty.push(("album_id", Value::Integer(album_id)));
        }
    }

    let columns: Vec<&'static str> = desired
        .iter()
        .chain(&if_empty)
        .map(|(column, _)| *column)
        .collect();
    if columns.is_empty() {
        return Ok(false);
    }
    let current: Vec<Value> = tx.query_row(
        &format!(
            "SELECT {} FROM content WHERE content_id = ?1",
            columns
                .iter()
                .map(|c| format!("\"{c}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        params![content_id],
        |row| (0..columns.len()).map(|i| row.get::<_, Value>(i)).collect(),
    )?;
    let is_empty = |v: &Value| match v {
        Value::Null => true,
        Value::Text(t) => t.trim().is_empty() || super::field_table::is_placeholder_date(t),
        _ => false,
    };
    let changes: Vec<(&'static str, Value)> = desired
        .into_iter()
        .map(|change| (change, false))
        .chain(if_empty.into_iter().map(|change| (change, true)))
        .zip(&current)
        .filter(|(((_, value), only_if_empty), now)| {
            if *only_if_empty {
                is_empty(now)
            } else {
                !content_values_equal(value, now)
            }
        })
        .map(|((change, _), _)| change)
        .collect();
    if changes.is_empty() {
        return Ok(false);
    }
    let assignments = changes
        .iter()
        .enumerate()
        .map(|(i, (column, _))| format!("\"{column}\" = ?{}", i + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let mut values: Vec<Value> = vec![Value::Integer(content_id)];
    values.extend(changes.into_iter().map(|(_, value)| value));
    tx.execute(
        &format!("UPDATE content SET {assignments} WHERE content_id = ?1"),
        rusqlite::params_from_iter(values),
    )?;
    Ok(true)
}
