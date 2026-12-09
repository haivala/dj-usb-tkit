//! The USB check. `run` holds the entry point, `summary` turns findings into
//! the health card; the other submodules hold the checks and the display
//! layout they feed.

use super::BackendService;
use super::usb::vendor_compat::vendor_edb_path;
use crate::error::BackendResult;
use crate::logging::{self, Level};
use crate::models::{
    DiagCheck, DiagCountsSummary, DiagOverviewAction, DiagSection, DiagSectionGroup, DiagStatus,
    DiagSummaryRow, PlayerCounterSnapshot, PlayerPageSignal, PlayerTableSignal,
    RunUsbDiagnosticsData, RunUsbDiagnosticsRequest, UsbParityPlaylistDetail, UsbTrack,
    WarningEntry,
};
use crate::pdb::file::{collect_chain_lenient as collect_chain, table_ptr_fields};
use crate::service::usb::edb_library::ExportDbPlaylist;
use crate::service::usb::history::is_named_history_playlist;
use crate::service::usb::root::resolve_usb_root;
use crate::service::usb::staging::open_edb_from_usb_root;
use crate::service::usb::stick_files::collect_contents_files;
use crate::service::usb::text::{canonicalize_playlist_name, repair_utf8_mojibake};
use crate::utils::counted;
use std::collections::{HashMap, HashSet};

mod analysis_ownership;
mod audio_presence;
mod content_checks;
mod drive_layout;
mod edb_checks;
mod overview;
mod parity;
mod paths;
mod pdb_integrity;
mod player_counters;
mod run;
mod summary;
#[cfg(test)]
mod tests;

pub(crate) use analysis_ownership::*;
pub(crate) use audio_presence::*;
pub(crate) use content_checks::*;
use drive_layout::*;
pub(crate) use edb_checks::*;
use overview::*;
pub(crate) use parity::*;
pub use paths::track_identity_key;
pub(crate) use paths::*;
pub(crate) use pdb_integrity::*;
use player_counters::*;
pub(crate) use run::CHECK_STEPS;
pub(crate) use summary::*;
