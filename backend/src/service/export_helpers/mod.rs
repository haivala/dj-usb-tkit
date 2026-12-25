//! Export helpers: the shared export types plus submodules for PDB writing,
//! eDB writing, PDB row encoding, player menu tables, paths and playlist ops.

pub mod deferred_close;
pub mod export_paths;
pub mod pdb_menu;
pub mod playlist_ops;

mod edb_export;
pub(crate) mod field_table;
mod manifest;
mod pdb_export;
#[cfg(test)]
mod tests;

pub(crate) use crate::edb::is_placeholder_date;
pub(crate) use crate::edb::{EdbContentFields, read_edb_content_fields};
pub use deferred_close::FileCloser;
pub use edb_export::*;
pub use manifest::*;
pub(crate) use pdb_export::*;

// Re-export submodule items at this level for backward compatibility.
pub use crate::edb::{
    PlaylistPlacement, content_file_name, duration_ms_to_seconds, find_content_id_by_path,
    find_key_id_by_name, find_or_insert_album, find_or_insert_artist, find_or_insert_image,
    insert_content_from_template, link_playlist_content, load_table_column_set, load_table_columns,
    next_numeric_id, normalize_export_date, preferred_export_playlist_row_id,
    replace_export_playlist_row_with_identity, table_exists, upsert_export_playlist_row_placed,
};
#[cfg(test)]
use crate::service::usb::staging::open_edb_rw;
#[cfg(test)]
pub use export_paths::export_analysis_bundle_for_track;
pub use export_paths::{
    AnalysisBundlePlan, CONTENT_FILENAME_MAX_LEN, PruneResult, analysis_bundle_claimable,
    analysis_bundle_path_variants, analysis_bundle_paths_for_track, artwork_size_variants,
    canonical_analysis_bundle_paths, canonical_artwork_target_paths, collect_manifest_owned_paths,
    collect_manifest_referenced_paths, copy_if_different, copy_wav_normalized_if_needed,
    estimated_artwork_bytes, export_artwork_for_player, exported_media_target_path,
    exported_media_target_path_with_ordinal, filter_prunable_stale_paths_for_playlist,
    is_safe_export_owned_path, limit_contents_file_name_with_suffix, normalize_owned_export_path,
    plan_analysis_bundle_for_track, plan_analysis_bundle_onto, plan_artwork_for_player,
    prune_stale_export_owned_files, sanitize_contents_component, sanitize_contents_file_name,
    sanitize_filename_component, stable_u32_hash, to_usb_relative_path, track_row_files,
    truncate_component, usb_relative_path,
};
pub(crate) use export_paths::{ensure_analysis_bundle_ppth, write_analysis_bundle};
#[cfg(test)]
pub(crate) use pdb_menu::inspect_pdb_columns_playlist_order;
pub use pdb_menu::{
    PdbT16Row, load_pdb_t16_decoded, load_pdb_t16_raw, load_pdb_t16_rows_from_bytes,
    load_pdb_t17_live_rows, patch_pdb_t17_category_snapshot,
};
pub(crate) use playlist_ops::HeldElsewhere;
#[cfg(test)]
pub(crate) use playlist_ops::remove_playlist_and_tracks_from_pdb;
pub use playlist_ops::{
    MirrorOrphanCleanup, PdbTrackRemoval, PlaylistRemoval, remove_orphaned_dropped_tracks_from_dbs,
    remove_playlists_in, remove_tracks_from_pdb, verify_edb_content, verify_edb_content_with_conn,
    verify_pdb_content,
};

use crate::error::{BackendError, BackendResult};
use crate::models::{ExportToUsbOptions, WarningEntry};
use crate::pdb::file::{collect_chain as collect_chain_pages, table_ptr_fields};
use crate::pdb::reader::parse_pdb;
#[cfg(test)]
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[cfg(test)]
use super::usb::vendor_compat::{USB_VENDOR_DB_DIR, USB_VENDOR_ROOT_DIR};
pub(crate) use crate::service::diagnostics::usb_path_key;
use crate::service::usb::text::{
    canonicalize_playlist_name, dictionary_name_key, repair_utf8_mojibake,
};

#[derive(Debug, Clone, Default)]
pub struct ExportManifest {
    pub generated_at: String,
    pub playlist_id: String,
    pub playlist_name: String,
    pub usb_root: String,
    pub options: ExportToUsbOptions,
    pub exported_tracks: usize,
    pub skipped_tracks: usize,
    pub warnings: Vec<WarningEntry>,
    pub tracks: Vec<ExportManifestTrack>,
}

impl ExportManifest {
    /// The export's local day (`YYYY-MM-DD`): a new track's added date in
    /// both databases. `generated_at` as it is when it's a bare date; today
    /// when it's neither.
    pub fn export_date(&self) -> String {
        crate::utils::local_day(&self.generated_at)
            .or_else(|| normalize_export_date(Some(&self.generated_at)))
            .unwrap_or_else(crate::utils::local_today)
    }
}

#[derive(Debug, Clone)]
pub struct LocalTrackForAnalysis {
    pub id: String,
    pub title: String,
    pub file_path: String,
    /// Values the analysis keeps instead of replacing them with its own
    /// detection (see `analysis::kept_analysis_values`).
    pub kept: KeptAnalysis,
    /// Existing anchor used when audio cannot establish a new one.
    pub existing_first_beat_ms: Option<u32>,
    /// A first beat the first analysis keeps: one set in the cue editor, or
    /// one imported with the kept BPM. A reanalysis keeps none (see
    /// `analysis::row_to_track_for_analysis`).
    pub kept_first_beat_ms: Option<u32>,
    /// The track already has its waveform, so this run is a reanalysis that
    /// replaces its BPM / key (see `analysis::kept_analysis_values`).
    pub reanalysis: bool,
}

impl LocalTrackForAnalysis {
    /// Analyze afresh even if this is the track's first analysis: keep no
    /// BPM, key or first beat (`AnalyzeNewTracksRequest::reanalyze`).
    pub fn force_reanalysis(&mut self) {
        self.kept = KeptAnalysis::default();
        self.kept_first_beat_ms = None;
        self.reanalysis = true;
    }
}

/// A BPM / key that an analysis run keeps: set by the user or imported from
/// rekordbox / Mixxx, on a track being analyzed for the first time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeptAnalysis {
    pub bpm: Option<f64>,
    pub key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LocalAnalysisResult {
    pub bpm: Option<f64>,
    pub bpm_analyzer: Option<String>,
    pub key: Option<String>,
    /// `tonality_source` for a key this analysis detected; `None` for a kept
    /// key, which keeps its source.
    pub key_source: Option<String>,
    pub first_beat_ms: Option<u32>,
    /// Whether this analysis placed `first_beat_ms`, rather than keeping one.
    pub first_beat_estimated: bool,
    pub duration_ms: Option<u64>,
    pub artwork_path: Option<String>,
    pub waveform_peaks_path: Option<String>,
    pub waveform_preview: Option<Vec<u8>>,
    /// Integrated loudness (LUFS) and sample peak (dBFS) of the whole track.
    pub(crate) loudness: Option<crate::analysis::Loudness>,
}

// Re-export from anlz module
pub use crate::anlz::WaveformData;

/// What an eDB playlist write actually resolved and linked, for verification.
#[derive(Debug, Clone)]
pub struct WrittenEdbPlaylist {
    pub playlist_id: i64,
    pub mirror_playlist_entries: bool,
    /// The target playlist's entries before the write, in stored order.
    pub pre_write_content_sequence: Vec<i64>,
    /// Each exported path key to the content row the write used for it.
    pub content_id_by_exported_path: std::collections::HashMap<String, i64>,
}

/// What a PDB playlist write actually resolved and linked, for verification.
#[derive(Debug, Clone)]
pub struct WrittenPdbPlaylist {
    pub playlist_id: u32,
    pub mirror_playlist_entries: bool,
    /// The target playlist's entries before the write, in stored order.
    pub pre_write_track_sequence: Vec<u32>,
    /// Each exported path key to the track row the write used for it.
    pub track_id_by_exported_path: std::collections::HashMap<String, u32>,
}

#[derive(Debug, Clone)]
pub struct WriteExportLibraryDbResult {
    pub inserted_content: usize,
    /// Existing content rows the write changed.
    pub updated_content: usize,
    pub linked_playlist_entries: usize,
    pub playlist_id: i64,
    pub sort_order: i64,
    pub written: WrittenEdbPlaylist,
}

#[derive(Debug, Clone)]
pub struct WriteExportPdbResult {
    pub inserted_tracks: usize,
    pub inserted_playlists: usize,
    pub playlists: Vec<WrittenPdbPlaylist>,
}
