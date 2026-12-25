// Wide visibility must be real: an item `pub` but unreachable from the crate root reads as API.
#![warn(unreachable_pub)]

pub mod analysis;
pub mod anlz;
pub mod atomic_write;
pub mod audio;
pub mod cli_support;
pub mod commands;
pub mod db;
pub mod edb;
pub mod error;
pub mod essentia_runtime;
#[cfg(test)]
mod eval;
pub mod i18n;
pub mod job_conflicts;
pub mod logging;
pub mod metronome;
pub mod models;
#[cfg(test)]
mod module_boundaries;
mod mp3_frame;
pub mod pdb;
pub mod player;
pub mod process_memory;
pub mod progress;
pub mod scanner;
pub mod service;
pub mod shape_compare;
#[cfg(test)]
mod timeline_tests;
pub mod track_formats;
pub mod usb_playlist_path;
pub mod utils;
#[cfg(feature = "dev-tools")]
pub mod waveform_tools;

#[cfg(feature = "tauri")]
pub mod tauri_commands;
