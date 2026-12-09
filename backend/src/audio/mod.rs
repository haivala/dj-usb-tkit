//! Audio files: what format a file is, decoding it (symphonia, with an
//! Opus decoder over libopus), encoding it (AIFF, WAV, MP3 320 through
//! LAME), and the WAV header fix some players need. Which formats the app
//! takes and players read are the app's rules (`track_formats`).
//!
//! - `format`: a file's format, by extension and, where that can't tell, by
//!   the codec inside.
//! - `decode`: opening and decoding files for playback, analysis and
//!   transcodes alike.
//! - `opus`: the Opus decoder symphonia lacks.
//! - `encode`: transcoding one file.
//! - `wav`: reading the `fmt ` chunk and rewriting an extensible header.
//! - `error`: this module's errors.
//!
//! It uses nothing from the rest of the app but `mp3_frame`, so it can
//! become its own crate (`module_boundaries` checks).

use std::path::Path;

mod decode;
mod encode;
pub mod error;
mod format;
mod opus;
mod wav;

pub use decode::*;
pub use encode::*;
pub use error::{AudioError, AudioResult};
pub use format::*;
pub use opus::*;
pub use wav::*;
