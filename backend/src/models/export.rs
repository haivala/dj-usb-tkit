//! Export requests, results and the batch export overview.

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportToUsbOptions {
    pub include_artwork: bool,
    pub include_analysis: bool,
    pub prune_stale: bool,
    pub backup_before_export: bool,
}

impl Default for ExportToUsbOptions {
    fn default() -> Self {
        Self {
            include_artwork: true,
            include_analysis: true,
            prune_stale: true,
            backup_before_export: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportToUsbRequest {
    #[serde(default)]
    pub usb_root: Option<String>,
    pub playlist_id: String,
    #[serde(default)]
    pub options: Option<ExportToUsbOptions>,
    /// The playlist's column sort, saved as its track order before the export, unless the
    /// export can't change the order on the USB (`reorder_playlist_tracks`'s lock).
    #[serde(default)]
    pub sort: Option<PlaylistTrackSort>,
}

/// A column sort of a playlist's tracks, as `get_playlist_tracks` sorts them.
/// The export sync mode Settings saves: mirror (`prune_stale`) or additive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetExportSyncModeRequest {
    pub prune_stale: bool,
    /// The open playlist, whose order the new mode may lock.
    #[serde(default)]
    pub playlist_id: Option<String>,
    /// Its active column sort, saved as its order before the mode locks it.
    #[serde(default)]
    pub sort: Option<PlaylistTrackSort>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetExportSyncModeData {
    pub prune_stale: bool,
    /// The open playlist's order is locked in the new mode: its column sort
    /// can't be saved any more (it was saved first, or `status_text` says it
    /// couldn't be).
    pub locked: bool,
    pub status_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistTrackSort {
    pub sort_by: String,
    #[serde(default)]
    pub sort_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportToUsbData {
    pub playlist_id: String,
    pub playlist_name: String,
    pub usb_root: String,
    pub exported_tracks: usize,
    pub skipped_tracks: usize,
    pub exported_artworks: usize,
    pub exported_analysis_files: usize,
    /// The status line after the export.
    #[serde(default)]
    pub status_text: String,
    pub warnings: Vec<WarningEntry>,
    /// The status line's link to the Event Log ("(2 warnings)"), shown after `status_text`;
    /// empty without warnings (`utils::warning_text`).
    #[serde(default)]
    pub warning_text: String,
}

/// Export several playlists to the USB as one job (the Export playlists page).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlaylistsToUsbRequest {
    #[serde(default)]
    pub usb_root: Option<String>,
    /// Where `playlist_ids` come from: the app's playlists, or a library's
    /// lists (their `BatchExportRow::playlist_id`).
    #[serde(default)]
    pub source: ExportSource,
    /// The chosen playlists; exported in the app's order whatever order they come in.
    pub playlist_ids: Vec<String>,
    /// The chosen playlists go on top of the stick's list in the app's order. Only with
    /// every exportable playlist chosen.
    #[serde(default)]
    pub force_playlist_order: bool,
    /// The playlists' entries on the stick become the app's tracks in the app's order,
    /// even in additive mode.
    #[serde(default)]
    pub force_track_order: bool,
    /// After the export the stick holds only these playlists: the other playlists, the
    /// play history (the Engine DJ one too) and every track and file nothing chosen uses
    /// are deleted. Tracks already on the stick are kept, not copied again.
    #[serde(default)]
    pub purge: bool,
    #[serde(default)]
    pub options: Option<ExportToUsbOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlaylistsToUsbData {
    pub usb_root: String,
    pub exported_playlists: usize,
    pub exported_tracks: usize,
    pub skipped_tracks: usize,
    /// The status line after the export.
    pub status_text: String,
    pub warnings: Vec<WarningEntry>,
    /// The status line's link to the Event Log; empty without warnings.
    #[serde(default)]
    pub warning_text: String,
}

/// Where the Export playlists page takes its lists from: the app's own
/// playlists, or a library's own lists, exported without importing them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportSource {
    #[default]
    App,
    Rekordbox,
    Mixxx,
}

impl ExportSource {
    /// The stored setting's value, as serde writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Rekordbox => "rekordbox",
            Self::Mixxx => "mixxx",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "app" => Some(Self::App),
            "rekordbox" => Some(Self::Rekordbox),
            "mixxx" => Some(Self::Mixxx),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetBatchExportOverviewRequest {
    /// The source to list; the remembered one when not given. A library
    /// that wasn't detected falls back to the app.
    #[serde(default)]
    pub source: Option<ExportSource>,
}

/// One choice of the Export playlists page's source switch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportSourceOption {
    pub source: ExportSource,
    pub label: String,
}

/// Whether the connected USB has the playlist, by its content (tracks and
/// their order); independent of when it was last exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchExportStatus {
    /// Not on the stick.
    New,
    /// On the stick with the same tracks in the same order.
    OnStick,
    /// On the stick, but its tracks or their order differ.
    OnStickChanged,
}

/// A folder's status on the Export playlists page, from its playlists'
/// (`BatchExportStatus`), at any depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchExportFolderStatus {
    /// None of its playlists is on the stick.
    New,
    /// All of them are, with identical content.
    OnStick,
    /// All of them are, some with different content.
    OnStickChanged,
    /// Some of them are.
    Partly,
}

/// A folder row's status cell on the Export playlists page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportFolderRow {
    pub folder_id: String,
    pub status: BatchExportFolderStatus,
    /// The full status text, for the cell's tooltip.
    pub status_text: String,
    /// The compressed status shown in the cell.
    pub status_label: String,
}

/// One playlist of the Export playlists page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportRow {
    /// Analysis is the only export blocker; the row can be selected for analysis.
    #[serde(default)]
    pub needs_analysis: bool,
    pub playlist_id: String,
    pub name: String,
    pub track_count: usize,
    /// Its tracks' total length ("1:02:03"); empty when none has one.
    pub duration_text: String,
    /// Raw total duration in milliseconds, for sorting; 0 when unknown.
    #[serde(default)]
    pub duration_ms: u64,
    /// Its tracks' audio size.
    pub size_text: String,
    /// Raw total audio size in bytes, for sorting; 0 when unknown.
    #[serde(default)]
    pub size_bytes: u64,
    /// When and to which USB it was last exported ("2026-04-07 13:00 · MY USB"), or "Never".
    pub last_exported_text: String,
    /// The last export's date/time, for the clock icon's tooltip; empty when never exported.
    pub last_exported_time_text: String,
    /// The USB drive name from the last export, shown beside the clock icon; empty when unknown.
    pub last_exported_drive_text: String,
    /// Raw last-export timestamp, for sorting; empty when never exported.
    #[serde(default)]
    pub last_exported_at: String,
    pub status: BatchExportStatus,
    /// The full status text, for the cell's tooltip.
    pub status_text: String,
    /// The compressed status shown in the cell.
    pub status_label: String,
    /// Why it can't be exported now; `None` when it can.
    #[serde(default)]
    pub disabled_reason: Option<String>,
    /// A library list's tracks the export analyzes first (Mixxx); 0 for
    /// the app's playlists and rekordbox's lists.
    #[serde(default)]
    pub analyze_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportOverviewData {
    /// The source these rows come from.
    #[serde(default)]
    pub source: ExportSource,
    /// The source switch's choices: the app, then each library detected at
    /// startup. A single choice hides the switch.
    #[serde(default)]
    pub sources: Vec<BatchExportSourceOption>,
    /// The first section header's label: "App playlist", "rekordbox" or "Mixxx".
    #[serde(default)]
    pub source_label: String,
    pub rows: Vec<BatchExportRow>,
    /// The page's rows: `rows` by playlist id, under their folders.
    pub tree: Vec<crate::models::PlaylistListRow>,
    /// Each folder row of `tree`'s status, by folder id.
    pub folders: Vec<BatchExportFolderRow>,
    /// The USB's name, for the page heading.
    pub usb_name: String,
    /// Forcing the track order means something only in additive mode (mirror rewrites it
    /// anyway).
    pub force_track_order_available: bool,
    pub force_track_order_tooltip: String,
    /// Tracks in any of the playlists that still need analysis (each counted
    /// once), for the page's Analyze Missing Tracks button; 0 hides it.
    pub unanalyzed_count: usize,
    pub analyze_missing_label: String,
    pub analyze_missing_tooltip: String,
}

/// `get_batch_export_library_counts`: the external libraries to count playlists in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetBatchExportLibraryCountsRequest {
    #[serde(default)]
    pub libraries: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportLibraryCountsData {
    pub rekordbox_available: bool,
    pub mixxx_available: bool,
    pub rows: Vec<BatchExportLibraryCountRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportLibraryCountRow {
    pub playlist_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekordbox: Option<BatchExportLibraryPlaylistCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixxx: Option<BatchExportLibraryPlaylistCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportLibraryPlaylistCount {
    pub playlist_name: String,
    pub track_count: usize,
    /// Total length of its tracks in milliseconds (0 when unknown).
    #[serde(default)]
    pub duration_ms: u64,
    /// `importedSource` or `sameName`.
    #[serde(rename = "match")]
    pub match_kind: String,
}
