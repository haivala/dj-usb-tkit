//! Engine DJ library (`Engine Library/Database2/*.db`, plain SQLite),
//! read and written.
//!
//! Engine OS players (Denon Prime, Numark Mixstream) read this library
//! instead of `export.pdb`. The schema is 3.0.2 exactly as a Mixstream Pro
//! writes it (`schema/*.sql` is its `sqlite_master` DDL, verbatim). This
//! module only knows the format; `service::engine_export` gathers the data
//! from a USB. Format notes: `docs/ENGINE_DJ.md`.
//!
//! It uses nothing from the rest of the app (`module_boundaries` checks),
//! and what the app uses is all public here, so another Engine DJ library
//! crate can take its place, or this one can be published, behind the same
//! calls:
//!
//! - the input, [`EngineLibrary`] with its tracks, playlists and album art,
//!   and what a rebuild keeps, [`PreviousLibrary`] ([`read_previous_library`],
//!   [`read_pdb_import_counter`]);
//! - the blobs a track carries ([`encode_track_data`], [`encode_beat_data`],
//!   [`encode_overview`], [`encode_quick_cues`], [`engine_key_from_camelot`]);
//! - the files: [`engine_db_dir`] and [`engine_m_db_path`] on a drive,
//!   [`write_engine_m_db`], [`ensure_aux_dbs`], [`remove_library_and_history`];
//! - [`EngineError`].
//!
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
mod types;

pub use blobs::*;
pub use error::{EngineError, EngineResult};
pub use library::*;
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
