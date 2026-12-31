//! Check files and Repair USB: detect export-data issues on a stick and apply
//! every fix found. `run` drives one pass; `overview` words what it found;
//! the other submodules hold the detectors and apply functions it calls.

use super::analysis::detect_track_duration_ms;
use super::cues::collapse_anlz_cues;
use super::diagnostics::{
    AnalysisOwnership, BpmKeyMismatch, Findings, RepairReport, build_meta_key,
    collect_edb_audio_paths, detect_bpm_key_mismatches, edb_track_identity_key,
    pdb_track_identity_key, scan_analysis_ownership, scan_audio_presence, track_identity_key,
    usb_path_key, with_findings,
};
use super::export::APP_CONTENT_LINK_ID;
use super::export_helpers::{
    EdbPlaylistWrite, ExportManifest, ExportManifestTrack, ExportPlaylistData, PdbPlaylistWrite,
    PdbTrackRemoval, PlaylistPlacement, build_pdb_for_playlists_with_existing, load_table_columns,
    remove_tracks_from_pdb, t19_property_from_conn, table_exists, usb_relative_path,
    write_edb_playlists_in_tx,
};
use super::track_matching::{
    ContentFingerprint, content_fingerprint_key, matching_file_name, pdb_track_fingerprint,
    same_file_bytes,
};
use super::usb::display_files::SeekSkipMemory;
use super::usb::staging::{self, EdbRw};
#[cfg(test)]
use super::usb::vendor_compat::vendor_pdb_path;
use super::{BackendService, SETTING_EXPORT_MASTER_DB_ID};
use crate::anlz::SeekIndexSkip;
use crate::anlz::{
    AnlzBundlePaths, GridUpgrade, ensure_ppth_chunk, has_pvb2_chunk, pvbr_total_samples,
    read_anlz_chunks, read_beatgrid_tempo_from_anlz, read_first_beat_from_anlz,
    upgrade_bundle_beat_grid, with_seek_index,
};
use crate::atomic_write::atomic_write_bytes;
use crate::audio::same_format_extension;
use crate::edb::delete_edb_tracks;
use crate::edb::find_key_id_by_name;
use crate::error::{BackendError, BackendResult};
use crate::logging::{self, Level};
use crate::models::{
    CheckUsbFilesRequest, DiagCheck, DiagSection, DiagSectionGroup, DiagStatus,
    GetUsbPlayerMenuConfigData, GetUsbPlayerMenuConfigRequest, RepairFixProposal, RepairNameNeeded,
    RepairUnsupportedItem, RepairUsbDiagnosticsData, RepairUsbDiagnosticsRequest,
    RunUsbDiagnosticsData, RunUsbDiagnosticsRequest, UpdateUsbPlayerMenuConfigData,
    UpdateUsbPlayerMenuConfigRequest, UsbParityPlaylistDetail, UsbPlayerMenuEdit,
    UsbPlayerMenuItem, WarningEntry,
};
use crate::pdb;
use crate::pdb::encoding::{encode_album_row, encode_artist_row};
use crate::pdb::file::pdb_page_size;
use crate::pdb::reader::{ParsedPdb, parse_pdb, parse_pdb_bytes};
use crate::scanner::scan_audio_file;
use crate::service::anlz_bundles::analysis_bundle_paths_for_track;
use crate::service::anlz_bundles::seek_index_for_audio_reporting;
use crate::service::usb::edb_library::{EdbRead, ExportDbPlaylist, read_edb};
use crate::service::usb::root::{resolve_usb_root, resolve_usb_side_path};
use crate::service::usb::staging::{DbKind, open_edb_from_usb_root};
use crate::service::usb::stick_files::{sanitize_warning_path, scan_anlz};
use crate::service::usb::text::canonicalize_playlist_name;
use crate::utils::counted;
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod app_analysis;
mod audio_fixes;
mod background_color;
mod damaged_playlists;
mod damaged_tracks;
mod history;
mod overview;
mod pdb_fixes;
mod pdb_track_rows;
mod player_menu;
mod rebuild_tracks;
mod run;
mod stray_tracks;
mod strict_parity;
mod write_gate;
pub use write_gate::{pdb_shape_problems, pdb_write_problems};

/// The database the stick lacks while it has the other one, if any. The
/// repair rebuilds it from the one that is there.
pub(super) fn missing_database(usb_root: &Path) -> Option<DbKind> {
    strict_parity::missing_database(usb_root)
}
#[cfg(test)]
mod tests;

use app_analysis::*;
use audio_fixes::*;
use damaged_playlists::*;
use damaged_tracks::*;
use history::*;
use overview::*;
pub(super) use pdb_fixes::*;
use pdb_track_rows::*;
pub(crate) use player_menu::{shown_player_menu_kinds, write_player_menu_kinds_in};
use rebuild_tracks::*;
use stray_tracks::*;
pub(crate) use strict_parity::*;

const EMPTY_ANALYSIS_FILES_FIX_ID: &str = "fix_empty_analysis_files";
const REMOVE_MISSING_AUDIO_REFERENCES_FIX_ID: &str = "remove_missing_audio_references";
const STRAY_TRACKS_FIX_ID: &str = "remove_stray_tracks";
const BPM_KEY_MISMATCH_FIX_ID: &str = "fix_bpm_key_mismatch";
/// Updates the analysis bundles this app wrote: what the separate fixes
/// `separate_shared_analysis`, `add_analysis_track_path`,
/// `fix_beat_grid_header` and `add_missing_mp3_seek_data` did one by one,
/// plus the waveforms earlier versions drew coarse or stretched.
const UPDATE_APP_ANALYSIS_FIX_ID: &str = "update_app_analysis_files";
const MISSING_FLAC_SEEK_DATA_FIX_ID: &str = "add_missing_flac_seek_data";
const STRICT_PARITY_UPGRADE_FIX_ID: &str = "upgrade_export_data_to_strict_parity";
const SYNC_HISTORY_FIX_ID: &str = "sync_play_history";
const PDB_HEADER_COMPATIBILITY_FIX_ID: &str = "repair_pdb_header_compatibility_field";
const PDB_HEADER_COMPATIBILITY_FALLBACK_VALUE: u32 = 5;
const PDB_DAMAGED_PAGE_HEADERS_FIX_ID: &str = "repair_pdb_damaged_page_headers";
const PDB_STALE_SENTINEL_BTREE_FIX_ID: &str = "repair_pdb_stale_sentinel_btree";
const PDB_INCONSISTENT_FOOTERS_FIX_ID: &str = "repair_pdb_page_footer_transaction";
const PDB_EC_CONFLICT_FIX_ID: &str = "repair_pdb_ec_data_page_conflict";
const PDB_TORN_GROWTH_PAGES_FIX_ID: &str = "repair_pdb_torn_growth_pages";
const PDB_TRUNCATED_TABLE_CHAIN_FIX_ID: &str = "repair_pdb_truncated_table_chain";
const PDB_EMPTY_DUPLICATE_PLAYLISTS_FIX_ID: &str = "remove_pdb_empty_duplicate_playlists";
const PDB_TRACK_ROWS_FIX_ID: &str = "repair_pdb_track_rows";
const PDB_T19_TEMPLATE_STATE_FIX_ID: &str = "repair_pdb_t19_template_state";
const DAMAGED_TRACK_ROWS_FIX_ID: &str = "merge_damaged_track_rows";
const REBUILD_DAMAGED_TRACK_ROWS_FIX_ID: &str = "rebuild_damaged_track_rows";
const DAMAGED_PLAYLISTS_FIX_ID: &str = "repair_damaged_playlist_rows";

const PDB_STRING_ALIGNMENT_FIX_ID: &str = "repair_pdb_string_alignment";
const RELINK_MOVED_AUDIO_FIX_ID: &str = "relink_moved_audio";
const UNINDEXED_AUDIO_PLAYLIST_FIX_ID: &str = "add_unindexed_audio_playlist";
const DUPLICATE_AUDIO_COPIES_FIX_ID: &str = "remove_duplicate_audio_copies";
const PDB_ARTIST_NAME_LAYOUT_FIX_ID: &str = "repair_pdb_artist_name_layout";

/// Fixes that are rekordbox bookkeeping: they run with every repair, but
/// are never a finding and get no Technical details line. The FLAC seek
/// data is one too: rekordbox writes it, but no player is known to need it.
fn is_bookkeeping_fix(fix_id: &str) -> bool {
    matches!(
        fix_id,
        PDB_STALE_SENTINEL_BTREE_FIX_ID
            | PDB_HEADER_COMPATIBILITY_FIX_ID
            | MISSING_FLAC_SEEK_DATA_FIX_ID
    )
}
