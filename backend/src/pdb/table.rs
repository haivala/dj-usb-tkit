//! The PDB's table types (`docs/PDB.md`, "Tables"): the number a page's
//! header and the file header's table pointers name a table by. Deep
//! Symmetry lists them in hex; these are decimal (`t17` is its `0x11`).

/// t00: tracks.
pub const TRACKS: u32 = 0;
/// t01: genre names.
pub const GENRES: u32 = 1;
/// t02: artist names.
pub const ARTISTS: u32 = 2;
/// t03: album names with their artist.
pub const ALBUMS: u32 = 3;
/// t04: label names.
pub const LABELS: u32 = 4;
/// t05: musical key names.
pub const KEYS: u32 = 5;
/// t06: the player's colour names.
pub const COLORS: u32 = 6;
/// t07: playlists and folders.
pub const PLAYLIST_TREE: u32 = 7;
/// t08: playlists' tracks, in order.
pub const PLAYLIST_ENTRIES: u32 = 8;
/// t11: the history sessions players record (`HISTORY NNN`).
pub const HISTORY_PLAYLISTS: u32 = 11;
/// t12: the tracks of the t11 sessions, in play order.
pub const HISTORY_ENTRIES: u32 = 12;
/// t13: artwork paths.
pub const ARTWORK: u32 = 13;
/// t16: the player's browse-category catalog.
pub const COLUMNS: u32 = 16;
/// t17: the Category menu on every stick checked (Deep Symmetry's
/// `history_playlists`). Its seed rows are read as the fallback history
/// family when t11/t12 are empty.
pub const CATEGORY_MENU: u32 = 17;
/// t18: the Sort menu on every stick checked (Deep Symmetry's
/// `history_entries`).
pub const SORT_MENU: u32 = 18;
/// t19: the device's property rows (date, version, device name, background
/// colour), kept in a ring.
pub const HISTORY: u32 = 19;

/// A table type's name, for dumps and messages.
pub fn name(table_type: u32) -> &'static str {
    match table_type {
        TRACKS => "tracks",
        GENRES => "genres",
        ARTISTS => "artists",
        ALBUMS => "albums",
        LABELS => "labels",
        KEYS => "keys",
        COLORS => "colors",
        PLAYLIST_TREE => "playlist_tree",
        PLAYLIST_ENTRIES => "playlist_entries",
        HISTORY_PLAYLISTS => "history_playlists",
        HISTORY_ENTRIES => "history_entries",
        ARTWORK => "artwork",
        COLUMNS => "columns",
        CATEGORY_MENU => "category_menu",
        SORT_MENU => "sort_menu",
        HISTORY => "history",
        _ => "other",
    }
}

/// How many tables the file header lists.
pub const COUNT: u32 = 20;
