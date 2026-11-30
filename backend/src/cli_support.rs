//! Helpers the command-line tools in `src/bin/` share: exiting with an
//! error, the app's default data folder, and reading SQLite tables for dumps.

use std::path::PathBuf;

use rusqlite::Connection;
use rusqlite::types::ValueRef;

const APP_IDENTIFIER: &str = "art.chiph.djusbtkit";

/// Prints `error: <message>` and exits with status 1.
pub fn fail(message: impl AsRef<str>) -> ! {
    eprintln!("error: {}", message.as_ref());
    std::process::exit(1);
}

/// The desktop app's data folder on this machine.
pub fn default_data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| fail("$HOME is not set"));
    #[cfg(target_os = "macos")]
    return PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(APP_IDENTIFIER);
    #[cfg(not(target_os = "macos"))]
    PathBuf::from(home)
        .join(".local")
        .join("share")
        .join(APP_IDENTIFIER)
}

/// A SQLite value as dump text: NULL is empty, a blob shows its size.
pub fn sqlite_value_text(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => String::new(),
        ValueRef::Integer(v) => v.to_string(),
        ValueRef::Real(v) => v.to_string(),
        ValueRef::Text(v) => String::from_utf8_lossy(v).into_owned(),
        ValueRef::Blob(v) => format!("<blob:{} bytes>", v.len()),
    }
}

/// The column names of `table`, in table order.
pub fn table_columns(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let ident = format!("\"{}\"", table.replace('"', "\"\""));
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({ident})"))?;
    stmt.query_map([], |row| row.get::<_, String>(1))?.collect()
}
