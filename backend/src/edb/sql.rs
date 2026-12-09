use super::*;

/// One eDB track's star rating and colour, as the PDB track row carries them
/// (bytes 89 and 88): rating 0–5, colour 0 (none) or a `color` row id 1–8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdbRatingColour {
    pub rating: u8,
    pub color_id: u8,
}

/// `content.path` → rating and colour for every eDB track with a path. A
/// schema without either column reads as 0 for it.
pub fn read_rating_colour_by_path(conn: &rusqlite::Connection) -> HashMap<String, EdbRatingColour> {
    if !table_exists(conn, "content") {
        return HashMap::new();
    }
    let columns = load_table_columns(conn, "content").unwrap_or_default();
    let column_or_zero = |name: &str| {
        if columns.iter().any(|c| c == name) {
            format!("COALESCE({name}, 0)")
        } else {
            "0".to_string()
        }
    };
    let sql = format!(
        "SELECT path, {}, {} FROM content WHERE path IS NOT NULL AND trim(path) <> ''",
        column_or_zero("rating"),
        column_or_zero("color_id"),
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return HashMap::new();
    };
    let byte = |v: i64| u8::try_from(v).unwrap_or(0);
    stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            EdbRatingColour {
                rating: byte(row.get::<_, i64>(1)?),
                color_id: byte(row.get::<_, i64>(2)?),
            },
        ))
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

pub(super) fn load_table_row_template(
    conn: &rusqlite::Connection,
    table: &str,
    columns: &[String],
) -> EdbResult<HashMap<String, Value>> {
    let select_cols = columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("SELECT {select_cols} FROM {table} LIMIT 1");
    let mut stmt = conn.prepare(&sql)?;
    let template = stmt
        .query_row([], |row| {
            let mut values = HashMap::<String, Value>::new();
            for (idx, column) in columns.iter().enumerate() {
                let value = row.get::<usize, Value>(idx)?;
                values.insert(column.clone(), value);
            }
            Ok(values)
        })
        .optional()?;
    template.ok_or_else(|| {
        EdbError::Invalid(format!(
            "cannot export to table '{table}' because it has no template rows"
        ))
    })
}

/// Inserts one row into `table` (`columns`) on the shape of a row already
/// there, so the columns this app doesn't write keep what rekordbox writes
/// in them, with `set` applied to the columns the table has. `false`, and
/// nothing inserted, when the table has no row to copy.
pub(super) fn insert_from_template(
    conn: &rusqlite::Connection,
    table: &str,
    columns: &[String],
    set: &[(&str, Value)],
) -> EdbResult<bool> {
    let Ok(mut values) = load_table_row_template(conn, table, columns) else {
        return Ok(false);
    };
    for (column, value) in set {
        if let Some(slot) = values.get_mut(*column) {
            *slot = value.clone();
        }
    }
    dynamic_insert(conn, table, columns, &values)?;
    Ok(true)
}

pub(super) fn map_values_for_insert(
    columns: &[String],
    values: &HashMap<String, Value>,
) -> Vec<Value> {
    columns
        .iter()
        .map(|c| values.get(c).cloned().unwrap_or(Value::Null))
        .collect::<Vec<_>>()
}

pub fn next_numeric_id(conn: &rusqlite::Connection, table: &str, column: &str) -> EdbResult<i64> {
    let sql = format!("SELECT COALESCE(MAX({column}), 0) + 1 FROM {table}");
    let next = conn.query_row(&sql, [], |row| row.get::<_, i64>(0))?;
    Ok(next.max(1))
}

pub fn preferred_export_playlist_row_id(
    conn: &rusqlite::Connection,
    playlist_name: &str,
) -> EdbResult<Option<i64>> {
    preferred_export_playlist_row_id_in(conn, playlist_name, None)
}

/// [`preferred_export_playlist_row_id`], in the folder `parent` (0: the top
/// level) when given, else in any folder.
pub(super) fn preferred_export_playlist_row_id_in(
    conn: &rusqlite::Connection,
    playlist_name: &str,
    parent: Option<i64>,
) -> EdbResult<Option<i64>> {
    let playlist_name = sanitize_metadata(playlist_name);
    let in_parent = if parent.is_some() {
        "AND COALESCE(p.playlist_id_parent, 0) = ?2"
    } else {
        "AND ?2 IS NULL"
    };
    conn.query_row(
        &format!(
            r#"
        SELECT p.playlist_id
        FROM playlist p
        LEFT JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
        WHERE p.name = ?1 AND COALESCE(p.attribute, 0) = 0 {in_parent}
        GROUP BY p.playlist_id
        ORDER BY COUNT(pc.content_id) DESC, p.playlist_id ASC
        LIMIT 1
        "#
        ),
        params![playlist_name.as_ref(), parent],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_err(EdbError::from)
}

pub(super) fn move_export_playlist_row_to_front(
    conn: &rusqlite::Connection,
    playlist_id: i64,
    columns: &[String],
) -> EdbResult<()> {
    if !columns.iter().any(|c| c == "sequenceNo") {
        return Ok(());
    }

    let has_parent_col = columns.iter().any(|c| c == "playlist_id_parent");

    // Renumber siblings to a fresh contiguous sequence (target = 0, the rest
    // keep their existing relative order at 1..N) instead of incrementing
    // every other sibling's sequenceNo unconditionally. An unconditional +1
    // diverges from the PDB side (`move_playlist_tree_row_to_front`, which
    // always recomputes a tight contiguous sort_order) after the very first
    // run whenever a sibling already sorts after the target, and the two
    // surfaces drift further apart on every additional additive export.
    let mut sibling_ids: Vec<i64> = if has_parent_col {
        let parent_id = conn
            .query_row(
                "SELECT COALESCE(playlist_id_parent, 0) FROM playlist WHERE playlist_id = ?1",
                params![playlist_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0);
        // Folders and playlists share one sequence per parent, as rekordbox
        // numbers them and as the PDB side renumbers its siblings.
        let mut stmt = conn.prepare(
            "SELECT playlist_id FROM playlist
             WHERE COALESCE(playlist_id_parent, 0) = ?1
               AND playlist_id <> ?2
             ORDER BY COALESCE(sequenceNo, 0) ASC, playlist_id ASC",
        )?;
        let rows = stmt.query_map(params![parent_id, playlist_id], |row| row.get::<_, i64>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    } else {
        let mut stmt = conn.prepare(
            "SELECT playlist_id FROM playlist
             WHERE attribute = 0 AND playlist_id <> ?1
             ORDER BY COALESCE(sequenceNo, 0) ASC, playlist_id ASC",
        )?;
        let rows = stmt.query_map(params![playlist_id], |row| row.get::<_, i64>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    conn.execute(
        "UPDATE playlist SET sequenceNo = 0 WHERE playlist_id = ?1",
        params![playlist_id],
    )?;
    for (idx, sibling_id) in sibling_ids.drain(..).enumerate() {
        conn.execute(
            "UPDATE playlist SET sequenceNo = ?1 WHERE playlist_id = ?2",
            params![(idx as i64) + 1, sibling_id],
        )?;
    }
    Ok(())
}
