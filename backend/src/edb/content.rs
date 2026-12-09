use super::*;

/// Deletes the eDB tracks `content_ids`: their `content` rows, their
/// playlist entries and the `image` rows only they used; the `property`
/// row's track count follows. Returns the playlist entries and the rows
/// deleted.
pub(crate) fn delete_edb_tracks(
    conn: &rusqlite::Connection,
    content_ids: &[i64],
) -> EdbResult<(usize, usize)> {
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
pub(crate) fn sync_property_content_count(conn: &rusqlite::Connection) -> EdbResult<()> {
    if table_exists(conn, "property")
        && load_table_column_set(conn, "property")?.contains("numberOfContents")
    {
        conn.execute(
            "UPDATE property SET numberOfContents = (SELECT COUNT(1) FROM content)",
            [],
        )?;
    }
    Ok(())
}

/// Two SQL values equal for a content column: integers, reals and numeric
/// text compare by value (rekordbox stores some numbers as text).
pub(super) fn content_values_equal(a: &rusqlite::types::Value, b: &rusqlite::types::Value) -> bool {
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
    track: &EdbTrack,
    content_columns: &HashSet<String>,
    export_date_added: Option<&str>,
) -> EdbResult<bool> {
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
    want("releaseYear", int(track.release_year.map(i64::from)));
    want("releaseDate", text(track.release_date.as_deref()));
    want("dateCreated", text(track.date_created.as_deref()));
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
    let named_artist = |name: Option<&str>| -> EdbResult<Option<i64>> {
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
        Value::Text(t) => t.trim().is_empty() || is_placeholder_date(t),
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

pub fn find_content_id_by_path(conn: &rusqlite::Connection, path: &str) -> EdbResult<Option<i64>> {
    conn.query_row(
        "SELECT content_id FROM content WHERE path = ?1 LIMIT 1",
        params![path],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_err(EdbError::from)
}

pub fn insert_content_from_template(
    conn: &rusqlite::Connection,
    track: &EdbTrack,
    export_date_added: Option<&str>,
) -> EdbResult<i64> {
    let columns = load_table_columns(conn, "content")?;
    let next_id = next_numeric_id(conn, "content", "content_id")?;
    // On the shape of a row already there, else every column NULL.
    let mut values = load_table_row_template(conn, "content", &columns).unwrap_or_else(|_| {
        columns
            .iter()
            .map(|c| (c.clone(), Value::Null))
            .collect::<HashMap<_, _>>()
    });
    values.insert("content_id".to_string(), Value::Integer(next_id));
    populate_content_values_map(conn, &mut values, track, export_date_added)?;
    dynamic_insert(conn, "content", &columns, &values)?;
    Ok(next_id)
}

pub(super) fn populate_content_values_map(
    conn: &rusqlite::Connection,
    values: &mut HashMap<String, Value>,
    track: &EdbTrack,
    export_date_added: Option<&str>,
) -> EdbResult<()> {
    let text = |value: Option<&str>| {
        Ok(Value::Text(
            sanitized_optional_metadata_text(value).unwrap_or_default(),
        ))
    };
    set_column(values, "title", || {
        Ok(Value::Text(sanitized_metadata_text(&track.title)))
    })?;
    set_column(values, "path", || {
        Ok(Value::Text(track.exported_path.clone()))
    })?;
    set_column(values, "analysisDataFilePath", || {
        Ok(text_or_null(track.waveform_path.clone()))
    })?;
    set_column(values, "bpmx100", || {
        Ok(Value::Integer(
            track.bpm.map(|v| (v * 100.0).round() as i64).unwrap_or(0),
        ))
    })?;
    set_column(values, "length", || {
        Ok(Value::Integer(
            track.duration_ms.map(duration_ms_to_seconds).unwrap_or(0),
        ))
    })?;
    set_column(values, "artist_id_artist", || {
        Ok(integer_or_null(find_or_insert_artist(conn, &track.artist)?))
    })?;
    set_column(values, "album_id", || {
        Ok(integer_or_null(find_or_insert_album(
            conn,
            track.album.as_deref(),
            Some(&track.artist),
        )?))
    })?;
    if values.contains_key("image_id") || values.contains_key("imageFilePath_id") {
        // One lookup for both columns.
        let image_value = match track.artwork_path.as_deref() {
            Some(artwork_path) if !artwork_path.trim().is_empty() => {
                integer_or_null(find_or_insert_image(conn, artwork_path)?)
            }
            _ => Value::Null,
        };
        set_column(values, "image_id", || Ok(image_value.clone()))?;
        set_column(values, "imageFilePath_id", || Ok(image_value))?;
    }
    set_column(values, "key_id", || {
        Ok(integer_or_null(find_key_id_by_name(
            conn,
            track.key.as_deref(),
        )?))
    })?;
    set_column(values, "fileName", || {
        Ok(Value::Text(content_file_name(&track.exported_path)))
    })?;
    set_column(values, "fileSize", || {
        Ok(integer_or_null(track.file_size_bytes))
    })?;
    set_column(values, "fileType", || Ok(integer_or_null(track.file_type)))?;
    set_column(values, "trackNo", || {
        Ok(integer_or_null(track.track_number.map(i64::from)))
    })?;
    set_column(values, "discNo", || {
        Ok(Value::Integer(i64::from(track.disc_number.unwrap_or(0))))
    })?;
    set_column(values, "bitrate", || {
        Ok(integer_or_null(track.bitrate_kbps.map(i64::from)))
    })?;
    set_column(values, "samplingRate", || {
        Ok(integer_or_null(track.sample_rate_hz.map(i64::from)))
    })?;
    set_column(values, "bitDepth", || {
        Ok(Value::Integer(i64::from(track.bit_depth.unwrap_or(16))))
    })?;
    set_column(values, "subtitle", || text(track.subtitle.as_deref()))?;
    // rekordbox (6.8.6 and 7) leaves it NULL when there is none.
    set_column(values, "titleForSearch", || {
        Ok(text_or_null(sanitized_optional_nonempty_metadata_text(
            track.title_for_search.as_deref(),
        )))
    })?;
    set_column(values, "isrc", || {
        Ok(Value::Text(track.isrc.clone().unwrap_or_default()))
    })?;
    set_column(values, "djComment", || text(track.comment.as_deref()))?;
    let (release_year, release_date, date_created) = (
        track.release_year.map(i64::from),
        track.release_date.clone(),
        track.date_created.clone(),
    );
    set_column(values, "releaseYear", || {
        Ok(Value::Integer(release_year.unwrap_or(0)))
    })?;
    set_column(values, "releaseDate", || {
        Ok(Value::Text(release_date.unwrap_or_default()))
    })?;
    set_column(values, "dateAdded", || {
        Ok(text_or_null(
            normalize_export_date(track.date_added.as_deref())
                .or_else(|| normalize_export_date(export_date_added)),
        ))
    })?;
    set_column(values, "dateCreated", || Ok(text_or_null(date_created)))?;
    set_column(values, "artist_id_lyricist", || {
        Ok(Value::Integer(i64::from(
            track.artist_id_lyricist.unwrap_or(0),
        )))
    })?;
    // rekordbox leaves a reference the track doesn't have NULL, never 0; only
    // `artist_id_lyricist` is 0 (above).
    set_column(values, "artist_id_originalArtist", || {
        Ok(integer_or_null(nonzero_id(track.artist_id_original_artist)))
    })?;
    let named_artist = |name: Option<&str>| -> EdbResult<Option<i64>> {
        match name.map(str::trim).filter(|v| !v.is_empty()) {
            Some(name) => find_or_insert_artist(conn, name),
            None => Ok(None),
        }
    };
    set_column(values, "artist_id_remixer", || {
        Ok(integer_or_null(
            named_artist(track.remixer.as_deref())?.or(nonzero_id(track.artist_id_remixer)),
        ))
    })?;
    set_column(values, "artist_id_composer", || {
        Ok(integer_or_null(
            named_artist(track.composer.as_deref())?.or(nonzero_id(track.artist_id_composer)),
        ))
    })?;
    // By name only, as the PDB row is: the library never sets `genre_id`, and
    // an id would be the PDB's, not this eDB's.
    set_column(values, "genre_id", || {
        Ok(integer_or_null(match track.genre.as_deref() {
            Some(genre_name) => find_or_insert_genre(conn, genre_name)?,
            None => None,
        }))
    })?;
    set_column(values, "label_id", || {
        let named = match track.label.as_deref().filter(|v| !v.trim().is_empty()) {
            Some(label) => find_or_insert_label(conn, label)?,
            None => None,
        };
        Ok(integer_or_null(named.or(nonzero_id(track.label_id))))
    })?;
    set_column(values, "analysedBits", || {
        Ok(Value::Integer(if track.waveform_path.is_some() {
            41
        } else {
            0
        }))
    })?;
    // Only a value the track has replaces the column's.
    for (column, value) in [
        ("contentLink", track.content_link),
        ("masterContentId", track.master_content_id),
        ("masterDbId", track.master_db_id),
    ] {
        if let Some(value) = value {
            set_column(values, column, || Ok(Value::Integer(value)))?;
        }
    }
    set_column(values, "isHotCueAutoLoadOn", || Ok(Value::Integer(1)))?;
    set_column(values, "isKuvoDeliverStatusOn", || Ok(Value::Integer(0)))?;
    set_column(values, "hasModified", || Ok(Value::Integer(0)))?;
    for column in [
        "cueUpdateCount",
        "analysisDataUpdateCount",
        "informationUpdateCount",
    ] {
        set_column(values, column, || Ok(Value::Null))?;
    }
    set_column(values, "rating", || {
        Ok(Value::Integer(i64::from(track.rating.unwrap_or(0))))
    })?;
    set_column(values, "djPlayCount", || {
        Ok(Value::Integer(i64::from(track.dj_play_count.unwrap_or(0))))
    })?;
    set_column(values, "color_id", || {
        Ok(Value::Integer(i64::from(track.color_id.unwrap_or(0))))
    })?;
    set_column(values, "kuvoDeliveryComment", || {
        text(track.kuvo_delivery_comment.as_deref())
    })?;
    Ok(())
}

/// Deletes an eDB `content` row and its playlist entries. Returns (playlist
/// entries, content rows) deleted.
pub fn delete_edb_content(
    conn: &rusqlite::Connection,
    content_id: i64,
) -> EdbResult<(usize, usize)> {
    let entries = if table_exists(conn, "playlist_content") {
        conn.execute(
            "DELETE FROM playlist_content WHERE content_id = ?1",
            rusqlite::params![content_id],
        )?
    } else {
        0
    };
    let rows = conn.execute(
        "DELETE FROM content WHERE content_id = ?1",
        rusqlite::params![content_id],
    )?;
    Ok((entries, rows))
}

/// Whether a date added/created is the 1970-01-01 placeholder the strict
/// parity repair wrote to the eDB before it used the export writers, for
/// tracks it had no date for (and later merges copied into the PDB).
/// rekordbox never writes it, so it means "no date" on either side: the
/// other database's or the export's date replaces it.
pub(crate) fn is_placeholder_date(date: &str) -> bool {
    date.trim().starts_with("1970-01-01")
}

/// Sets a `content` row's analysis file path.
pub fn set_content_analysis_path(
    conn: &rusqlite::Connection,
    content_id: i64,
    path: &str,
) -> EdbResult<()> {
    conn.execute(
        "UPDATE content SET analysisDataFilePath = ?1 WHERE content_id = ?2",
        params![path, content_id],
    )?;
    Ok(())
}

/// Adds one to a `content` row's `cueUpdateCount`, rekordbox's tally of cue
/// edits; nothing without the column.
pub fn bump_cue_update_count(
    conn: &rusqlite::Connection,
    content_id: i64,
    content_columns: &HashSet<String>,
) -> EdbResult<()> {
    if content_columns.contains("cueUpdateCount") {
        conn.execute(
            "UPDATE content SET cueUpdateCount = (COALESCE(CAST(cueUpdateCount AS INTEGER), 0) + 1) \
             WHERE content_id = ?1",
            params![content_id],
        )?;
    }
    Ok(())
}

/// Sets a `content` row's tempo; nothing without the column.
pub fn set_content_bpm(
    conn: &rusqlite::Connection,
    content_id: i64,
    bpm: f64,
    content_columns: &HashSet<String>,
) -> EdbResult<()> {
    if content_columns.contains("bpmx100") {
        conn.execute(
            "UPDATE content SET bpmx100 = ?1 WHERE content_id = ?2",
            params![(bpm * 100.0).round() as i64, content_id],
        )?;
    }
    Ok(())
}

/// Sets a `content` row's key by name (see [`find_key_id_by_name`]);
/// nothing without the column.
pub fn set_content_key(
    conn: &rusqlite::Connection,
    content_id: i64,
    key: &str,
    content_columns: &HashSet<String>,
) -> EdbResult<()> {
    if content_columns.contains("key_id") {
        let key_id = find_key_id_by_name(conn, Some(key))?;
        conn.execute(
            "UPDATE content SET key_id = ?1 WHERE content_id = ?2",
            params![key_id, content_id],
        )?;
    }
    Ok(())
}

/// Sets `content` columns of the row `content_id` to the given values, in
/// one statement. Returns the rows changed (0 with no values).
pub fn update_content_values(
    conn: &rusqlite::Connection,
    content_id: i64,
    values: &[(&str, Value)],
) -> EdbResult<usize> {
    if values.is_empty() {
        return Ok(0);
    }
    let set = values
        .iter()
        .enumerate()
        .map(|(i, (column, _))| format!("\"{column}\" = ?{}", i + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let params = std::iter::once(Value::Integer(content_id))
        .chain(values.iter().map(|(_, value)| value.clone()));
    Ok(conn.execute(
        &format!("UPDATE content SET {set} WHERE content_id = ?1"),
        rusqlite::params_from_iter(params),
    )?)
}

/// Whether there is a `content` row `content_id`.
pub fn content_exists(conn: &rusqlite::Connection, content_id: i64) -> EdbResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM content WHERE content_id = ?1",
            params![content_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

/// rekordbox's update counters for a re-exported track: the first re-export
/// of a row sets `analysisDataUpdateCount` and `informationUpdateCount` from
/// NULL to 2, later ones leave them. `cueUpdateCount`, rekordbox's tally of
/// cue edits (the app has none), becomes the track's cue count as if each
/// was added once, empty without cues; a count already set stays. Columns
/// the schema lacks are left out.
pub fn set_reexport_update_counts(
    conn: &rusqlite::Connection,
    content_id: i64,
    cue_count: usize,
    content_columns: &HashSet<String>,
) -> EdbResult<()> {
    for column in ["analysisDataUpdateCount", "informationUpdateCount"] {
        if content_columns.contains(column) {
            conn.execute(
                &format!(
                    "UPDATE content SET {column} = 2 WHERE content_id = ?1 AND {column} IS NULL"
                ),
                params![content_id],
            )?;
        }
    }
    if content_columns.contains("cueUpdateCount") {
        if cue_count == 0 {
            conn.execute(
                "UPDATE content SET cueUpdateCount = '' WHERE content_id = ?1 \
                 AND cueUpdateCount IS NULL",
                params![content_id],
            )?;
        } else {
            conn.execute(
                "UPDATE content SET cueUpdateCount = ?2 WHERE content_id = ?1 \
                 AND COALESCE(cueUpdateCount, '') = ''",
                params![content_id, cue_count as i64],
            )?;
        }
    }
    Ok(())
}

/// A `content` row's genre name, rating and release, as stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EdbGenreRatingRelease {
    pub genre: Option<String>,
    pub rating: Option<i64>,
    pub release_date: Option<String>,
    pub release_year: Option<i64>,
}

/// The row `content_id`'s [`EdbGenreRatingRelease`]; none for what the
/// schema lacks.
pub fn read_content_genre_rating_release(
    conn: &rusqlite::Connection,
    content_id: i64,
) -> EdbResult<EdbGenreRatingRelease> {
    let genre = if table_exists(conn, "genre") {
        format!(
            "(SELECT g.name FROM genre g WHERE g.genre_id = {})",
            content_column_or_null(conn, "genre_id")
        )
    } else {
        "NULL".to_string()
    };
    let sql = format!(
        "SELECT {genre}, {rating}, {date}, {year} FROM content c WHERE c.content_id = ?1",
        rating = content_column_or_null(conn, "rating"),
        date = content_column_or_null(conn, "releaseDate"),
        year = content_column_or_null(conn, "releaseYear"),
    );
    Ok(conn.query_row(&sql, params![content_id], |row| {
        Ok(EdbGenreRatingRelease {
            genre: row.get(0)?,
            rating: row.get(1)?,
            release_date: row.get(2)?,
            release_year: row.get(3)?,
        })
    })?)
}

/// A `content` row's `releaseDate`; `None` without the column.
pub fn content_release_date(
    conn: &rusqlite::Connection,
    content_id: i64,
    content_columns: &HashSet<String>,
) -> EdbResult<Option<String>> {
    if !content_columns.contains("releaseDate") {
        return Ok(None);
    }
    Ok(conn.query_row(
        "SELECT releaseDate FROM content WHERE content_id = ?1",
        params![content_id],
        |row| row.get(0),
    )?)
}

/// A `content` row's id, size, length and some of its text columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbContentText {
    pub content_id: i64,
    pub file_size: Option<i64>,
    pub length: Option<i64>,
    /// The asked-for columns' values, in their order.
    pub values: Vec<Option<String>>,
}

/// Every `content` row's id, `fileSize`, `length` and the text `columns`
/// in their order. A query that can't run (a column the schema lacks)
/// gives none.
pub fn read_content_text_columns(
    conn: &rusqlite::Connection,
    columns: &[&str],
) -> Vec<EdbContentText> {
    if !table_exists(conn, "content") {
        return Vec::new();
    }
    let sql = format!(
        "SELECT content_id, fileSize, length{} FROM content",
        columns
            .iter()
            .map(|column| format!(", {column}"))
            .collect::<String>()
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let rows = stmt.query_map([], |row| {
        let mut strings = Vec::with_capacity(columns.len());
        for i in 0..columns.len() {
            strings.push(row.get::<_, Option<String>>(3 + i)?);
        }
        Ok(EdbContentText {
            content_id: row.get(0)?,
            file_size: row.get(1)?,
            length: row.get(2)?,
            values: strings,
        })
    });
    rows.map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}
