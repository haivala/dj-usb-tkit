//! The player menu: `menuItem` (what a menu entry is) and `category` (where
//! it sits and whether it shows).

use super::*;

/// Whether the eDB has both menu tables.
pub fn has_menu_tables(conn: &rusqlite::Connection) -> bool {
    table_exists(conn, "menuItem") && table_exists(conn, "category")
}

/// A menu entry with a place in the menu, as stored (`kind` 0, `name` empty
/// and not visible for none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbMenuEntry {
    pub menu_item_id: i64,
    pub kind: i64,
    pub name: String,
    pub sequence_no: i64,
    pub visible: bool,
}

/// The menu entries that have a `sequenceNo`, in menu order.
pub fn read_menu_entries(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbMenuEntry>> {
    let mut stmt = conn.prepare(
        "SELECT m.menuItem_id, COALESCE(m.kind, 0), COALESCE(m.name, ''), c.sequenceNo, \
         COALESCE(c.isVisible, 0) FROM menuItem m \
         JOIN category c ON c.menuItem_id = m.menuItem_id \
         WHERE c.sequenceNo IS NOT NULL ORDER BY c.sequenceNo, m.menuItem_id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbMenuEntry {
            menu_item_id: row.get(0)?,
            kind: row.get(1)?,
            name: row.get(2)?,
            sequence_no: row.get(3)?,
            visible: row.get::<_, i64>(4).unwrap_or(0) == 1,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// A `category` row with its menu entry's kind, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbCategory {
    pub category_id: i64,
    pub menu_item_id: i64,
    pub sequence_no: i64,
    pub visible: bool,
    pub kind: i64,
}

/// Every `category` row with a menu entry, by `category_id`.
pub fn read_categories(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbCategory>> {
    let mut stmt = conn.prepare(
        "SELECT c.category_id, c.menuItem_id, c.sequenceNo, c.isVisible, m.kind \
         FROM category c JOIN menuItem m ON m.menuItem_id = c.menuItem_id \
         ORDER BY c.category_id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbCategory {
            category_id: row.get(0)?,
            menu_item_id: row.get(1)?,
            sequence_no: row.get(2)?,
            visible: row.get::<_, i64>(3)? != 0,
            kind: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Every `menuItem` row as `(menuItem_id, kind)`; a row that can't be read
/// is skipped.
pub fn read_menu_item_kinds(conn: &rusqlite::Connection) -> EdbResult<Vec<(i64, i64)>> {
    let mut stmt = conn.prepare("SELECT menuItem_id, kind FROM menuItem")?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.flatten().collect())
}

/// Every `category` row as `(category_id, menuItem_id)`.
pub fn read_category_menu_items(conn: &rusqlite::Connection) -> EdbResult<Vec<(i64, i64)>> {
    let mut stmt = conn.prepare("SELECT category_id, menuItem_id FROM category")?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The place of the menu entry `menu_item_id` when it shows; `None` when it
/// doesn't, or has no place.
pub fn visible_menu_item_sequence(conn: &rusqlite::Connection, menu_item_id: i64) -> Option<i64> {
    conn.query_row(
        "SELECT sequenceNo FROM category WHERE menuItem_id = ?1 AND isVisible = 1",
        params![menu_item_id],
        |row| row.get(0),
    )
    .ok()
}

/// Shows the `category` row `category_id` at `sequence_no`.
pub fn show_category(
    conn: &rusqlite::Connection,
    category_id: i64,
    sequence_no: i64,
) -> EdbResult<()> {
    conn.execute(
        "UPDATE category SET isVisible = 1, sequenceNo = ?2 WHERE category_id = ?1",
        params![category_id, sequence_no],
    )?;
    Ok(())
}

/// Adds a shown `category` row `category_id` for the menu entry
/// `menu_item_id` at `sequence_no`.
pub fn insert_category(
    conn: &rusqlite::Connection,
    category_id: i64,
    menu_item_id: i64,
    sequence_no: i64,
) -> EdbResult<()> {
    conn.execute(
        "INSERT INTO category (category_id, menuItem_id, sequenceNo, isVisible) \
         VALUES (?1, ?2, ?3, 1)",
        params![category_id, menu_item_id, sequence_no],
    )?;
    Ok(())
}

/// Hides the `category` row `category_id`, taking its place away.
pub fn hide_category(conn: &rusqlite::Connection, category_id: i64) -> EdbResult<()> {
    conn.execute(
        "UPDATE category SET isVisible = 0, sequenceNo = 0 WHERE category_id = ?1",
        params![category_id],
    )?;
    Ok(())
}
