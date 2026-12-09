//! Track analysis from decoded audio: tempo, key and first beat
//! (`bpm_key`, the stratum-dsp engine and the choice between it and
//! essentia.js), and integrated loudness and peak (`loudness`). Decoding the
//! file and storing the results are the app's (`service::analysis`).
//!
//! It uses nothing from the rest of the app, so it can become its own crate
//! (`module_boundaries` checks).

mod bpm_key;
pub mod error;
mod loudness;

pub use bpm_key::*;
pub use error::{AnalysisError, AnalysisResult};
pub use loudness::*;
