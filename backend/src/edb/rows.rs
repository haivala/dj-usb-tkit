use super::*;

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

pub fn next_numeric_id(conn: &rusqlite::Connection, table: &str, column: &str) -> EdbResult<i64> {
    let sql = format!("SELECT COALESCE(MAX({column}), 0) + 1 FROM {table}");
    let next = conn.query_row(&sql, [], |row| row.get::<_, i64>(0))?;
    Ok(next.max(1))
}

pub(super) fn dynamic_insert(
    conn: &rusqlite::Connection,
    table: &str,
    columns: &[String],
    values: &HashMap<String, Value>,
) -> EdbResult<()> {
    // Each column's value, NULL for one `values` doesn't have.
    let fields: Vec<(&str, Value)> = columns
        .iter()
        .map(|c| (c.as_str(), values.get(c).cloned().unwrap_or(Value::Null)))
        .collect();
    insert_row(conn, table, &fields)
}

/// Inserts one row into `table` with `fields`' (column, value) pairs.
pub(super) fn insert_row(
    conn: &rusqlite::Connection,
    table: &str,
    fields: &[(&str, Value)],
) -> EdbResult<()> {
    let columns = fields
        .iter()
        .map(|(column, _)| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = vec!["?"; fields.len()].join(", ");
    conn.execute(
        &format!("INSERT INTO {table} ({columns}) VALUES ({placeholders})"),
        rusqlite::params_from_iter(fields.iter().map(|(_, value)| value)),
    )?;
    Ok(())
}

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

/// A reference id the track really has: 0 means none, as in the PDB.
pub(super) fn nonzero_id(id: Option<u32>) -> Option<i64> {
    id.filter(|&id| id != 0).map(i64::from)
}

pub(super) fn integer_or_null(value: Option<i64>) -> Value {
    value.map_or(Value::Null, Value::Integer)
}

pub(super) fn text_or_null(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::Text)
}
