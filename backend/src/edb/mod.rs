//! The eDB (`exportLibrary.db`, SQLCipher SQLite): everything that knows
//! its schema. What goes on a stick is decided in `service` (export,
//! repair), which reads and writes through this module.
//!
//! - `open`: the keys, and opening a file read-only or read-write.
//! - `schema`: tables and columns, the `content` columns that vary by
//!   version, and the empty eDB rekordbox writes to a new stick.
//! - `read`: tracks, playlists and history as stored, and the eDB in the
//!   parsed PDB's shape.
//! - `fields`: a `content` row's values with the names its ids point at.
//! - `content`, `cues`: `content` and `cue` rows written, updated, deleted.
//! - `menu`: the player menu (`menuItem`, `category`).
//! - `property`: the `property` row's settings.
//! - `write`: playlist, folder and history rows, names (artists, albums,
//!   genres, labels, keys, images).
//! - `rows`: rows inserted (from a template row where there is one), the
//!   next free id, values as written.
//! - `types`, `error`: a track as a `content` row takes it, and this
//!   module's errors.
//!
//! It uses nothing from the rest of the app but `pdb`, so it can become its
//! own crate (`module_boundaries` checks).

use crate::pdb::text::sanitize_metadata;
use rusqlite::{OptionalExtension, params, types::Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod content;
mod cues;
pub mod error;
mod fields;
mod menu;
mod open;
mod property;
mod read;
mod rows;
mod schema;
mod types;
mod write;

pub use content::*;
pub use cues::*;
pub use error::{EdbError, EdbResult};
pub use fields::*;
pub use menu::*;
pub use open::*;
pub use property::*;
pub use read::*;
pub use rows::*;
pub use schema::*;
pub use types::*;
pub use write::*;

#[cfg(test)]
mod tests;
