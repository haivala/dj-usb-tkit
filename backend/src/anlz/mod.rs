//! rekordbox's analysis files (ANLZ): the `.DAT`, `.EXT` and `.2EX` of a
//! track's bundle, read and written. Where a bundle goes on a stick and
//! which track owns it are decided in `service` (`anlz_bundles`).
//!
//! - `build`: the file header, chunk envelope and `PPTH`, whole `.DAT`,
//!   `.EXT` and `.2EX` files, and edits to existing ones.
//! - `grid`, `cues`, `waveform`: the beat grid, cue and waveform chunks.
//! - `three_band`: the 3-band waveforms (`PWV6`, `PWV7`).
//! - `read`: chunks, and the small waveform the track tables draw.
//! - `seek`: the `PVBR` (MP3) and `PVB2` (FLAC) seek indexes from audio,
//!   filled into a bundle.
//! - `bundle`: a bundle's files, its folder name, its track path, writing it.
//! - `error`: this module's errors.
//!
//! It uses nothing from the rest of the app but `mp3_frame` and
//! `atomic_write`, so it can
//! become its own crate (`module_boundaries` checks).

use crate::atomic_write::atomic_write_bytes;
use std::path::{Path, PathBuf};

mod build;
mod bundle;
mod cues;
pub mod error;
mod grid;
mod read;
mod seek;
mod three_band;
mod waveform;

pub use build::*;
pub use bundle::*;
pub use cues::*;
pub use error::{AnlzError, AnlzResult};
pub use grid::*;
pub use read::*;
pub use seek::*;
pub use three_band::{DETAIL_ENTRIES_PER_SECOND, ThreeBandLevels};
pub use waveform::*;

#[cfg(test)]
pub(crate) mod tests;
