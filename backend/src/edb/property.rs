use super::*;

/// The `property` row's background colour (`backGroundColorType`, 0 for
/// none); `None` without a `property` row.
pub fn read_background_color(conn: &rusqlite::Connection) -> Option<u8> {
    conn.query_row(
        "SELECT COALESCE(backGroundColorType, 0) FROM property LIMIT 1",
        [],
        |row| row.get::<_, i64>(0),
    )
    .ok()
    .map(|color| u8::try_from(color).unwrap_or(0))
}

/// Sets the `property` row's background colour.
pub fn set_background_color(conn: &rusqlite::Connection, color: u8) -> EdbResult<()> {
    conn.execute(
        "UPDATE property SET backGroundColorType = ?1",
        params![color],
    )?;
    Ok(())
}

/// The `property` row's name, creation day and background colour, as
/// stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EdbProperty {
    pub device_name: Option<String>,
    pub created_date: Option<String>,
    pub background_color: Option<i64>,
}

/// The `property` row; `None` without one.
pub fn read_property(conn: &rusqlite::Connection) -> Option<EdbProperty> {
    conn.query_row(
        "SELECT deviceName, createdDate, backGroundColorType FROM property LIMIT 1",
        [],
        |row| {
            Ok(EdbProperty {
                device_name: row.get(0)?,
                created_date: row.get(1)?,
                background_color: row.get(2)?,
            })
        },
    )
    .ok()
}

/// Sets the `property` row's name, the one rekordbox shows the drive under;
/// nothing without the column.
pub fn set_device_name(conn: &rusqlite::Connection, name: &str) -> EdbResult<()> {
    if table_exists(conn, "property")
        && load_table_column_set(conn, "property")?.contains("deviceName")
    {
        conn.execute("UPDATE property SET deviceName = ?1", params![name])?;
    }
    Ok(())
}
