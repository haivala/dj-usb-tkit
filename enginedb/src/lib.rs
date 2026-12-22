//! The Engine DJ library (`Engine Library/Database2/*.db`, plain SQLite),
//! read and written.
//!
//! Engine OS players (Denon Prime, Numark Mixstream) read this library
//! instead of a rekordbox export. Two schema versions are written, each as
//! the players write it (`schema/<version>/*.sql` is a device's
//! `sqlite_master` DDL, verbatim): see [`SchemaVersion`]. The crate only
//! knows the format; what goes into a library is the caller's.
//!
//! - the input, [`EngineLibrary`] with its tracks, playlists and album art,
//!   and what a rebuild keeps, [`PreviousLibrary`] ([`read_previous_library`],
//!   [`read_pdb_import_counter`], [`read_schema_version`]);
//! - [`engine_key_from_camelot`], the key numbering;
//! - the files: [`engine_db_dir`] and [`engine_m_db_path`] on a drive,
//!   [`write_engine_m_db`], [`ensure_aux_dbs`], [`remove_library_and_history`];
//! - [`EngineError`].
//!
//! - `schema`: the versions and their DDL.
//! - `types`: the library as the writer takes it.
//! - `blobs`: the compressed blobs in `Track` and `PerformanceData`.
//! - `library`: the database files.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use rusqlite::{Connection, OptionalExtension, params};

mod blobs;
pub mod error;
mod library;
mod schema;
mod types;

pub use blobs::engine_key_from_camelot;
pub use error::{EngineError, EngineResult};
pub use library::*;
pub use schema::SchemaVersion;
pub use types::*;

#[cfg(test)]
mod tests;

/// The library's folder at the root of a drive.
pub const ENGINE_LIBRARY_DIR: &str = "Engine Library";
/// The databases' folder in [`ENGINE_LIBRARY_DIR`].
pub const ENGINE_DB_DIR: &str = "Database2";
/// The per-database overview folders' parent in [`ENGINE_DB_DIR`].
pub const ENGINE_OVERVIEW_DIR: &str = "OverviewData";

/// Entries in a track's overview waveform.
pub const OVERVIEW_ENTRIES: usize = 1024;
/// Hot cue pads per track.
pub const HOT_CUE_SLOTS: usize = 8;
const LOOP_SLOTS: usize = 8;
