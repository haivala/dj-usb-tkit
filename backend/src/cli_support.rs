//! Helpers the command-line tools in `src/bin/` share: exiting with an
//! error, the app's default data folder, and reading SQLite tables for dumps.

use std::path::{Path, PathBuf};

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

/// The app data folder an argument names: the folder itself, or the folder
/// of the app's database file (`backend.db`) given instead.
pub fn data_dir_arg(path: &Path) -> PathBuf {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
    {
        return path.to_path_buf();
    }
    path.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| fail("the database path must have a parent folder"))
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
