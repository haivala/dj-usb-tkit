use super::*;

pub(super) fn sanitized_metadata_text(value: &str) -> String {
    sanitize_metadata(value).into_owned()
}

pub(super) fn sanitized_optional_metadata_text(value: Option<&str>) -> Option<String> {
    value.map(sanitized_metadata_text)
}

pub(super) fn sanitized_optional_nonempty_metadata_text(value: Option<&str>) -> Option<String> {
    value
        .map(sanitized_metadata_text)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Where an exported playlist goes in the stick's playlist list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistPlacement {
    /// First, whether it is new or already on the stick (what an export does).
    MoveToFront,
    /// A playlist already on the stick keeps its place; a new one goes first.
    KeepExisting,
    /// Left where it is: an existing row keeps its place, a new one goes
    /// where its given sort order puts it (the repair, which rebuilds rows).
    AsGiven,
}

impl PlaylistPlacement {
    /// Whether the playlist is moved first, given whether it was on the stick.
    pub fn moves_to_front(self, existed: bool) -> bool {
        match self {
            Self::MoveToFront => true,
            Self::KeepExisting => !existed,
            Self::AsGiven => false,
        }
    }
}

/// The eDB playlist row `playlist` is exported into: the same-named one, or a
/// new one, placed by `placement`.
///
/// `folders` (outermost first) is the playlist's folder path in the library:
/// the folders are found by name, or created first in their parent, and the
/// playlist is matched by name in its folder only. Without it (a top-level
/// library playlist) it is matched by name in any folder, and a new one goes
/// to the top level.
pub fn upsert_export_playlist_row_placed(
    conn: &rusqlite::Connection,
    name: &str,
    placement: PlaylistPlacement,
    folders: Option<&[crate::pdb::reader::PdbPlaylistTreeRow]>,
) -> EdbResult<i64> {
    let columns = load_table_columns(conn, "playlist")?;
    let playlist_name = sanitized_metadata_text(name);
    let parent = match folders {
        Some(folders) => Some(ensure_edb_folder_path(conn, folders, placement)?),
        None => None,
    };
    if let Some(id) = preferred_export_playlist_row_id_in(conn, &playlist_name, parent)? {
        if placement.moves_to_front(true) {
            move_export_playlist_row_to_front(conn, id, &columns)?;
        }
        return Ok(id);
    }

    let next_id = next_numeric_id(conn, "playlist", "playlist_id")?;
    insert_playlist_row(
        conn,
        &columns,
        PlaylistRow {
            id: next_id,
            name: &playlist_name,
            is_folder: false,
            parent_id: parent.unwrap_or(0),
            sequence_no: 0,
        },
    )?;
    move_export_playlist_row_to_front(conn, next_id, &columns)?;
    Ok(next_id)
}

/// One `playlist` row to insert: a playlist or a folder.
pub(super) struct PlaylistRow<'a> {
    id: i64,
    name: &'a str,
    is_folder: bool,
    parent_id: i64,
    sequence_no: i64,
}

/// Inserts `row` into the eDB's `playlist` table (`columns`), on the shape of
/// a row already there when it has one.
pub(super) fn insert_playlist_row(
    conn: &rusqlite::Connection,
    columns: &[String],
    row: PlaylistRow<'_>,
) -> EdbResult<()> {
    let attribute = i64::from(row.is_folder);
    let set = [
        ("playlist_id", Value::Integer(row.id)),
        ("name", Value::Text(row.name.to_string())),
        ("attribute", Value::Integer(attribute)),
        ("playlist_id_parent", Value::Integer(row.parent_id)),
        ("sequenceNo", Value::Integer(row.sequence_no)),
        // rekordbox leaves a playlist's image NULL; the template's isn't ours.
        ("image_id", Value::Null),
    ];
    if insert_from_template(conn, "playlist", columns, &set)? {
        return Ok(());
    }
    if columns.iter().any(|c| c == "playlist_id_parent") {
        conn.execute(
            "INSERT INTO playlist (playlist_id, name, attribute, playlist_id_parent, sequenceNo) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![row.id, row.name, attribute, row.parent_id, row.sequence_no],
        )?;
    } else {
        conn.execute(
            "INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (?1, ?2, ?3, ?4)",
            params![row.id, row.name, attribute, row.sequence_no],
        )?;
    }
    Ok(())
}

/// Whether a `playlist` row (a playlist or a folder: they share ids) has `id`.
pub(super) fn playlist_id_taken(conn: &rusqlite::Connection, id: i64) -> EdbResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM playlist WHERE playlist_id = ?1)",
        params![id],
        |row| row.get(0),
    )?)
}

/// The folder named `name` (compared as playlist names are) in `parent` (0:
/// the top level), the first in its order.
pub(super) fn find_edb_child_folder(
    conn: &rusqlite::Connection,
    parent: i64,
    name: &str,
) -> EdbResult<Option<i64>> {
    let canonical = crate::pdb::text::canonicalize_playlist_name;
    let mut stmt = conn.prepare(
        "SELECT playlist_id, COALESCE(name, '') FROM playlist \
         WHERE attribute = 1 AND COALESCE(playlist_id_parent, 0) = ?1 \
         ORDER BY sequenceNo, playlist_id",
    )?;
    let rows = stmt
        .query_map(params![parent], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .find(|(_, existing)| canonical(existing) == canonical(name))
        .map(|(id, _)| id))
}

/// The eDB folder at `folders` (outermost first: the other database's tree
/// for the repair, the library's folder path for an export), created where
/// missing: each is found by name under its parent, else inserted with its
/// own id when that is free (the next free id otherwise, and always for an
/// id of 0) and its own sort order. Each folder is moved first in its parent
/// when `placement` moves a playlist there (new, or found), so a forced
/// export order holds for folders too. Returns the innermost folder's id, or
/// 0 (the top level) for none.
pub fn ensure_edb_folder_path(
    conn: &rusqlite::Connection,
    folders: &[crate::pdb::reader::PdbPlaylistTreeRow],
    placement: PlaylistPlacement,
) -> EdbResult<i64> {
    let columns = load_table_columns(conn, "playlist")?;
    if folders.is_empty() || !columns.iter().any(|c| c == "playlist_id_parent") {
        return Ok(0);
    }
    let mut parent = 0i64;
    for folder in folders {
        let name = sanitized_metadata_text(&folder.name);
        let existing = find_edb_child_folder(conn, parent, &name)?;
        parent = match existing {
            Some(id) => {
                if placement.moves_to_front(true) {
                    move_export_playlist_row_to_front(conn, id, &columns)?;
                }
                id
            }
            None => {
                let wanted = i64::from(folder.id);
                let id = if wanted == 0 || playlist_id_taken(conn, wanted)? {
                    next_numeric_id(conn, "playlist", "playlist_id")?
                } else {
                    wanted
                };
                insert_playlist_row(
                    conn,
                    &columns,
                    PlaylistRow {
                        id,
                        name: &name,
                        is_folder: true,
                        parent_id: parent,
                        sequence_no: i64::from(folder.sort_order),
                    },
                )?;
                if placement.moves_to_front(false) {
                    move_export_playlist_row_to_front(conn, id, &columns)?;
                }
                id
            }
        };
    }
    Ok(parent)
}

/// Removes the eDB playlist `playlist_id` and its entries (when there is a
/// `playlist_content` table); the playlist rows removed (0 or 1).
pub fn delete_edb_playlist(conn: &rusqlite::Connection, playlist_id: i64) -> EdbResult<usize> {
    if table_exists(conn, "playlist_content") {
        conn.execute(
            "DELETE FROM playlist_content WHERE playlist_id = ?1",
            params![playlist_id],
        )?;
    }
    Ok(conn.execute(
        "DELETE FROM playlist WHERE playlist_id = ?1",
        params![playlist_id],
    )?)
}

/// The name of the `playlist` row `playlist_id`; `None` without one, or a
/// row without a name.
pub fn playlist_name(conn: &rusqlite::Connection, playlist_id: i64) -> EdbResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT name FROM playlist WHERE playlist_id = ?1",
            params![playlist_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// How many entries the playlist `playlist_id` has.
pub fn playlist_entry_count(conn: &rusqlite::Connection, playlist_id: i64) -> EdbResult<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM playlist_content WHERE playlist_id = ?1",
        params![playlist_id],
        |row| row.get(0),
    )?)
}

/// Puts the `playlist` row `playlist_id` at `sequence_no` and, when given,
/// under `parent`, changing only what differs. Returns the changes made.
pub fn set_playlist_place(
    conn: &rusqlite::Connection,
    playlist_id: i64,
    sequence_no: i64,
    parent: Option<i64>,
) -> EdbResult<usize> {
    let mut updated = conn.execute(
        "UPDATE playlist SET sequenceNo = ?1 WHERE playlist_id = ?2 AND sequenceNo IS NOT ?1",
        params![sequence_no, playlist_id],
    )?;
    if let Some(parent) = parent {
        updated += conn.execute(
            "UPDATE playlist SET playlist_id_parent = ?1 WHERE playlist_id = ?2 \
             AND playlist_id_parent IS NOT ?1",
            params![parent, playlist_id],
        )?;
    }
    Ok(updated)
}

/// Numbers each folder's children, folders and playlists together, 0..n in
/// their current order (`sequenceNo`, then id), as rekordbox numbers them.
/// Returns the rows changed.
pub fn renumber_edb_playlist_siblings(conn: &rusqlite::Connection) -> EdbResult<usize> {
    let mut rows = read_edb_playlist_tree(conn)?;
    rows.sort_by_key(|row| (row.parent_id, row.sort_order, row.id));
    let mut changed = 0;
    let mut position = 0u32;
    let mut parent = None;
    for row in rows {
        if parent != Some(row.parent_id) {
            parent = Some(row.parent_id);
            position = 0;
        }
        if row.sort_order != position {
            changed += conn.execute(
                "UPDATE playlist SET sequenceNo = ?1 WHERE playlist_id = ?2",
                params![position, row.id],
            )?;
        }
        position += 1;
    }
    Ok(changed)
}

/// Writes `playlist`'s row with the id and `sequenceNo` the repair takes from
/// the PDB, in the eDB folder at `folders` (created where missing, see
/// [`ensure_edb_folder_path`]). The playlist's old rows, same name in that
/// folder, are replaced; same-named playlists in other folders are left
/// alone. Another row on the target id moves to a free id.
pub fn replace_export_playlist_row_with_identity(
    conn: &rusqlite::Connection,
    name: &str,
    playlist_id: i64,
    sequence_no: i64,
    folders: &[crate::pdb::reader::PdbPlaylistTreeRow],
) -> EdbResult<i64> {
    let columns = load_table_columns(conn, "playlist")?;
    let has_parent = columns.iter().any(|c| c == "playlist_id_parent");
    let playlist_name = sanitized_metadata_text(name);
    let mut parent = ensure_edb_folder_path(conn, folders, PlaylistPlacement::AsGiven)?;
    let same_playlist = if has_parent {
        "name = ?1 AND attribute = 0 AND COALESCE(playlist_id_parent, 0) = ?2"
    } else {
        "name = ?1 AND attribute = 0 AND ?2 = 0"
    };
    conn.execute(
        &format!(
            "DELETE FROM playlist_content WHERE playlist_id IN \
             (SELECT playlist_id FROM playlist WHERE {same_playlist})"
        ),
        params![playlist_name.as_str(), parent],
    )?;
    conn.execute(
        &format!("DELETE FROM playlist WHERE {same_playlist}"),
        params![playlist_name.as_str(), parent],
    )?;
    // A row still on the target id is another playlist or a folder (folders
    // share the id space): it moves to a free id, with its entries and, for
    // a folder, its children.
    if playlist_id_taken(conn, playlist_id)? {
        let new_id = next_numeric_id(conn, "playlist", "playlist_id")?;
        conn.execute(
            "UPDATE playlist_content SET playlist_id = ?1 WHERE playlist_id = ?2",
            params![new_id, playlist_id],
        )?;
        conn.execute(
            "UPDATE playlist SET playlist_id = ?1 WHERE playlist_id = ?2",
            params![new_id, playlist_id],
        )?;
        if has_parent {
            conn.execute(
                "UPDATE playlist SET playlist_id_parent = ?1 WHERE playlist_id_parent = ?2",
                params![new_id, playlist_id],
            )?;
        }
        if parent == playlist_id {
            parent = new_id;
        }
    }
    insert_playlist_row(
        conn,
        &columns,
        PlaylistRow {
            id: playlist_id,
            name: &playlist_name,
            is_folder: false,
            parent_id: parent,
            sequence_no,
        },
    )?;
    Ok(playlist_id)
}

/// A reference id the track really has: 0 means none, as in the PDB.
pub(crate) fn nonzero_id(id: Option<u32>) -> Option<i64> {
    id.filter(|&id| id != 0).map(i64::from)
}

/// Sets `column` of a `content` row being written, when the eDB's table has
/// it: `value` runs only then, so a lookup that inserts (an artist, a genre)
/// happens only for a column that is there.
pub(super) fn set_column(
    values: &mut HashMap<String, Value>,
    column: &str,
    value: impl FnOnce() -> EdbResult<Value>,
) -> EdbResult<()> {
    if let Some(slot) = values.get_mut(column) {
        *slot = value()?;
    }
    Ok(())
}

pub(super) fn integer_or_null(value: Option<i64>) -> Value {
    value.map_or(Value::Null, Value::Integer)
}

pub(super) fn text_or_null(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::Text)
}

pub fn duration_ms_to_seconds(duration_ms: u64) -> i64 {
    (duration_ms / 1000) as i64
}

pub fn content_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

pub fn normalize_export_date(value: Option<&str>) -> Option<String> {
    let trimmed = value.map(str::trim).filter(|v| !v.is_empty())?;
    let out = trimmed.chars().take(10).collect::<String>();
    if out.len() == 10 { Some(out) } else { None }
}

pub fn timestamp_date(secs: Option<i64>) -> Option<String> {
    let dt = chrono::Utc.timestamp_opt(secs?, 0).single()?;
    Some(dt.format("%Y-%m-%d").to_string())
}

/// The part of the release date the tags do pin down when there's no full
/// date: `YYYY-MM` or `YYYY` from a partial date, else `YYYY` from the year.
pub(super) fn partial_release_date(
    release_date: Option<&str>,
    release_year: Option<u32>,
) -> Option<String> {
    let tag = release_date.map(str::trim).unwrap_or("");
    fn digits(s: Option<&str>) -> Option<&str> {
        s.filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
    }
    if let (Some(year), Some("-"), Some(month)) =
        (digits(tag.get(..4)), tag.get(4..5), digits(tag.get(5..7)))
    {
        return Some(format!("{year}-{month}"));
    }
    if let Some(year) = digits(tag.get(..4)) {
        return Some(year.to_string());
    }
    release_year
        .filter(|year| (1..=9999).contains(year))
        .map(|year| format!("{year:04}"))
}

/// A partial date (`YYYY` or `YYYY-MM`) made a full one: `candidate` when it
/// falls inside it, else the start of that year or month.
pub fn complete_partial_date(partial: &str, candidate: Option<&str>) -> String {
    match candidate {
        Some(date) if date.len() == 10 && date.starts_with(partial) => date.to_string(),
        _ if partial.len() == 4 => format!("{partial}-01-01"),
        _ => format!("{partial}-01"),
    }
}

/// Release date written to both the PDB and the eDB: the full date, else the
/// file timestamp (Unix seconds). A file timestamp that contradicts a year
/// (or month) the date or the year do carry is replaced by the start of that
/// year (or month).
pub fn resolve_release_date(
    release_date: Option<&str>,
    release_year: Option<u32>,
    file_timestamp_at: Option<i64>,
) -> Option<String> {
    normalize_export_date(release_date).or_else(|| {
        let file_date = timestamp_date(file_timestamp_at);
        match partial_release_date(release_date, release_year) {
            Some(partial) => Some(complete_partial_date(&partial, file_date.as_deref())),
            None => file_date,
        }
    })
}

pub fn find_key_id_by_name(
    conn: &rusqlite::Connection,
    key_name: Option<&str>,
) -> EdbResult<Option<i64>> {
    if !table_exists(conn, "key") {
        return Ok(None);
    }
    let Some(key_name) = key_name.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if let Some(existing) = id_by_name(conn, "key", key_name)? {
        return Ok(Some(existing));
    }
    let next_id = next_numeric_id(conn, "key", "key_id")?;
    let columns = load_table_columns(conn, "key")?;
    let set = [
        ("key_id", Value::Integer(next_id)),
        ("name", Value::Text(key_name.to_string())),
    ];
    if !insert_from_template(conn, "key", &columns, &set)? {
        insert_name_row(conn, "key", next_id, key_name)?;
    }
    Ok(Some(next_id))
}

/// The id of the `table` row named `name`, compared without case: the
/// lookup of the eDB's name tables (keys, genres, labels, artists, albums).
pub(super) fn id_by_name(
    conn: &rusqlite::Connection,
    table: &str,
    name: &str,
) -> EdbResult<Option<i64>> {
    Ok(conn
        .query_row(
            &format!(r#"SELECT {table}_id FROM "{table}" WHERE lower(name) = lower(?1) LIMIT 1"#),
            params![name],
            |row| row.get::<_, i64>(0),
        )
        .optional()?)
}

/// Inserts a bare (`<table>_id`, `name`) row.
pub(super) fn insert_name_row(
    conn: &rusqlite::Connection,
    table: &str,
    id: i64,
    name: &str,
) -> EdbResult<()> {
    conn.execute(
        &format!(r#"INSERT INTO "{table}" ({table}_id, name) VALUES (?1, ?2)"#),
        params![id, name],
    )?;
    Ok(())
}

/// A genre, label or artist name as written: sanitized and trimmed; `None`
/// when nothing is left.
pub(super) fn dictionary_name(name: &str) -> Option<String> {
    let name = sanitize_metadata(name.trim());
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The genre or label (`table`) named `name`, inserted when missing.
pub(super) fn find_or_insert_plain_name(
    conn: &rusqlite::Connection,
    table: &str,
    name: &str,
) -> EdbResult<Option<i64>> {
    if !table_exists(conn, table) {
        return Ok(None);
    }
    let Some(name) = dictionary_name(name) else {
        return Ok(None);
    };
    if let Some(existing) = id_by_name(conn, table, &name)? {
        return Ok(Some(existing));
    }
    let next_id = next_numeric_id(conn, table, &format!("{table}_id"))?;
    insert_name_row(conn, table, next_id, &name)?;
    Ok(Some(next_id))
}

pub fn find_or_insert_genre(
    conn: &rusqlite::Connection,
    genre_name: &str,
) -> EdbResult<Option<i64>> {
    find_or_insert_plain_name(conn, "genre", genre_name)
}

pub fn find_or_insert_label(
    conn: &rusqlite::Connection,
    label_name: &str,
) -> EdbResult<Option<i64>> {
    find_or_insert_plain_name(conn, "label", label_name)
}

pub fn find_or_insert_artist(
    conn: &rusqlite::Connection,
    artist_name: &str,
) -> EdbResult<Option<i64>> {
    if !table_exists(conn, "artist") {
        return Ok(None);
    }
    let Some(artist_name) = dictionary_name(artist_name) else {
        return Ok(None);
    };
    if let Some(existing) = id_by_name(conn, "artist", &artist_name)? {
        return Ok(Some(existing));
    }
    let next_id = next_numeric_id(conn, "artist", "artist_id")?;
    let columns = load_table_columns(conn, "artist")?;
    let set = [
        ("artist_id", Value::Integer(next_id)),
        ("name", Value::Text(artist_name.clone())),
        // rekordbox leaves it NULL; the template row's value is not ours.
        ("nameForSearch", Value::Null),
    ];
    if !insert_from_template(conn, "artist", &columns, &set)? {
        insert_name_row(conn, "artist", next_id, &artist_name)?;
    }
    Ok(Some(next_id))
}

pub fn find_or_insert_album(
    conn: &rusqlite::Connection,
    album_name: Option<&str>,
    artist_name: Option<&str>,
) -> EdbResult<Option<i64>> {
    if !table_exists(conn, "album") {
        return Ok(None);
    }
    let Some(album_name) = album_name
        .map(sanitize_metadata)
        .map(|name| name.trim().to_string())
        .filter(|v| !v.is_empty())
    else {
        return Ok(None);
    };
    let columns = load_table_columns(conn, "album")?;
    if let Some(existing) = id_by_name(conn, "album", &album_name)? {
        if columns.iter().any(|c| c == "artist_id")
            && let Some(artist_name) = artist_name
            && let Some(artist_id) = find_or_insert_artist(conn, artist_name)?
        {
            let _ = conn.execute(
                "UPDATE album SET artist_id = COALESCE(artist_id, ?1) WHERE album_id = ?2",
                params![artist_id, existing],
            );
        }
        if columns.iter().any(|c| c == "isComplation") {
            let _ = conn.execute(
                "UPDATE album SET isComplation = COALESCE(isComplation, 0) WHERE album_id = ?1",
                params![existing],
            );
        }
        return Ok(Some(existing));
    }
    let next_id = next_numeric_id(conn, "album", "album_id")?;
    let artist_id = match artist_name {
        Some(name) if columns.iter().any(|c| c == "artist_id") => {
            find_or_insert_artist(conn, name)?
        }
        _ => None,
    };
    let set = [
        ("album_id", Value::Integer(next_id)),
        ("name", Value::Text(album_name.clone())),
        ("artist_id", artist_id.map_or(Value::Null, Value::Integer)),
        ("isComplation", Value::Integer(0)),
        // rekordbox leaves both NULL; the template row's values are not ours.
        ("nameForSearch", Value::Null),
        ("image_id", Value::Null),
    ];
    if insert_from_template(conn, "album", &columns, &set)? {
        return Ok(Some(next_id));
    }
    if let Some(artist_id) = artist_id {
        conn.execute(
            "INSERT INTO album (album_id, name, artist_id, isComplation) VALUES (?1, ?2, ?3, 0)",
            params![next_id, album_name, artist_id],
        )?;
    } else {
        conn.execute(
            "INSERT INTO album (album_id, name, isComplation) VALUES (?1, ?2, 0)",
            params![next_id, album_name],
        )?;
    }
    Ok(Some(next_id))
}

pub fn find_or_insert_image(conn: &rusqlite::Connection, path: &str) -> EdbResult<Option<i64>> {
    if !table_exists(conn, "image") {
        return Ok(None);
    }
    if let Some(id) = conn
        .query_row(
            "SELECT image_id FROM image WHERE path = ?1 LIMIT 1",
            params![path],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
    {
        return Ok(Some(id));
    }

    let next_id = next_numeric_id(conn, "image", "image_id")?;
    let columns = load_table_columns(conn, "image")?;
    let set = [
        ("image_id", Value::Integer(next_id)),
        ("path", Value::Text(path.to_string())),
    ];
    if !insert_from_template(conn, "image", &columns, &set)? {
        conn.execute(
            "INSERT INTO image (image_id, path) VALUES (?1, ?2)",
            params![next_id, path],
        )?;
    }
    Ok(Some(next_id))
}

pub fn link_playlist_content(
    conn: &rusqlite::Connection,
    playlist_id: i64,
    content_id: i64,
    sequence: i64,
) -> EdbResult<()> {
    let columns = load_table_columns(conn, "playlist_content")?;
    let set = [
        ("playlist_id", Value::Integer(playlist_id)),
        ("content_id", Value::Integer(content_id)),
        ("sequenceNo", Value::Integer(sequence)),
    ];
    if !insert_from_template(conn, "playlist_content", &columns, &set)? {
        conn.execute(
            "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (?1, ?2, ?3)",
            params![playlist_id, content_id, sequence],
        )?;
    }
    Ok(())
}

pub(super) fn dynamic_insert(
    conn: &rusqlite::Connection,
    table: &str,
    columns: &[String],
    values: &HashMap<String, Value>,
) -> EdbResult<()> {
    let placeholders = (0..columns.len())
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    let cols_sql = columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("INSERT INTO {table} ({cols_sql}) VALUES ({placeholders})");
    let ordered = map_values_for_insert(columns, values);
    let params = rusqlite::params_from_iter(ordered.iter());
    conn.execute(&sql, params)?;
    Ok(())
}

/// Sets the `sequenceNo` of the playlist entry `rowid`. Returns the rows
/// changed.
pub fn set_playlist_entry_sequence(
    conn: &rusqlite::Connection,
    rowid: i64,
    sequence_no: i64,
) -> EdbResult<usize> {
    Ok(conn.execute(
        "UPDATE playlist_content SET sequenceNo = ?1 WHERE rowid = ?2",
        params![sequence_no, rowid],
    )?)
}

/// Removes the top-level playlists named `name` and their entries. Returns
/// the playlists removed.
pub fn delete_top_level_playlists_named(
    conn: &rusqlite::Connection,
    name: &str,
) -> EdbResult<usize> {
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id IN (SELECT playlist_id FROM playlist \
         WHERE attribute = 0 AND COALESCE(playlist_id_parent, 0) = 0 AND name = ?1)",
        params![name],
    )?;
    Ok(conn.execute(
        "DELETE FROM playlist WHERE attribute = 0 AND COALESCE(playlist_id_parent, 0) = 0 \
         AND name = ?1",
        params![name],
    )?)
}

/// Points the playlist and history entries of the track `gone` at `kept`:
/// a playlist holding both keeps `kept`'s entry only. Returns the entries
/// dropped and moved.
pub fn move_content_entries(
    conn: &rusqlite::Connection,
    gone: i64,
    kept: i64,
) -> EdbResult<(usize, usize)> {
    let (mut dropped, mut moved) = (0, 0);
    if table_exists(conn, "playlist_content") {
        dropped += conn.execute(
            "DELETE FROM playlist_content WHERE content_id = ?1 AND playlist_id IN \
             (SELECT playlist_id FROM playlist_content WHERE content_id = ?2)",
            params![gone, kept],
        )?;
        moved += conn.execute(
            "UPDATE playlist_content SET content_id = ?2 WHERE content_id = ?1",
            params![gone, kept],
        )?;
    }
    if table_exists(conn, "history_content") {
        moved += conn.execute(
            "UPDATE history_content SET content_id = ?2 WHERE content_id = ?1",
            params![gone, kept],
        )?;
    }
    Ok((dropped, moved))
}

/// Removes every entry of the playlist `playlist_id`.
pub fn clear_playlist_entries(conn: &rusqlite::Connection, playlist_id: i64) -> EdbResult<usize> {
    Ok(conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1",
        params![playlist_id],
    )?)
}

/// Adds a `history` session `history_id` named `name`, at the top level.
pub fn insert_history_session(
    conn: &rusqlite::Connection,
    history_id: i64,
    name: &str,
) -> EdbResult<()> {
    conn.execute(
        "INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent) \
         VALUES (?1, 0, ?2, 0, 0)",
        params![history_id, name],
    )?;
    Ok(())
}

/// Replaces the entries of the history session `history_id` with
/// `entries`, each `(sequenceNo, content_id)`.
pub fn replace_history_entries(
    conn: &rusqlite::Connection,
    history_id: i64,
    entries: &[(i64, i64)],
) -> EdbResult<()> {
    conn.execute(
        "DELETE FROM history_content WHERE history_id = ?1",
        params![history_id],
    )?;
    for &(sequence_no, content_id) in entries {
        conn.execute(
            "INSERT INTO history_content(history_id, content_id, sequenceNo) VALUES (?1, ?2, ?3)",
            params![history_id, content_id, sequence_no],
        )?;
    }
    Ok(())
}
