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

/// How the app draws waveforms, stored with every waveform it draws for the
/// library (`tracks.waveform_generation`) or a transcode
/// (`track_transcodes.waveform_generation`): 3 is the whole-track waveforms
/// of stratum-v3, 4 the 3-band waveforms in rekordbox's band order and the
/// RGB colours of 0.8.7, 5 has an MP3's played header frame in it and every
/// entry at its own 1/150 s (`shift_detail_waveforms` turns 4 into 5). Raise it with every change to how waveforms are
/// drawn, so bundles drawn before it can be told apart. BPM and key engines
/// don't change it.
pub const WAVEFORM_GENERATION: i64 = 5;

#[cfg(test)]
pub(crate) mod tests;
