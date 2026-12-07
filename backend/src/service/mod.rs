//! Backend service. This file holds the `BackendService` struct, its
//! constructor and the shared constants; each area of the service lives in
//! its own submodule.

pub(crate) mod analysis;
pub use analysis::{AnalysisEvent, AnalysisJobSummary, AnalysisObserver, analysis_event_payload};
pub mod anlz;
pub(crate) mod anlz_read;
mod anlz_seek;
pub(crate) mod bpm_key;
#[cfg(test)]
mod bpm_reference_eval;
pub mod cues;
mod diagnostics;
mod engine_export;
mod export;
pub mod export_helpers;
mod export_log;
mod export_purge;
mod external_import;
pub(crate) mod format_compat;
mod import_conflicts;
pub(crate) mod key_notation;
#[cfg(test)]
mod key_reference_eval;
mod migrations;
mod mixxx_import;
mod rekordbox_import;
mod repair;
pub mod update_check;
pub mod usb;
mod wine_paths;

mod library;
mod playback;
mod playlist_tree;
mod playlists;
mod rekordbox_resources;
#[cfg(test)]
mod anomaly_stick_tests;
mod settings;
mod shared_builds;
mod source_roots;
#[cfg(test)]
mod tests;
mod track_columns;
mod track_copies;
mod track_list;
mod track_matching;
mod track_metadata;
pub(crate) mod transcode;
pub(crate) mod transcode_export;

use crate::audio_format::same_format_extension;
pub(crate) use library::*;
#[cfg(test)]
use playback::*;
pub(crate) use playlists::*;
use rekordbox_resources::*;
pub use settings::*;
pub(crate) use source_roots::*;
use track_list::{
    TrackQuery, TrackSort, duration_totals, duration_totals_where, list_totals, selection_duration,
};
pub use track_matching::build_track_match_fingerprint;
use track_matching::{
    library_metadata_candidate_compatible, matching_file_name, matching_file_stem,
    normalize_hash_part,
};

// Re-export functions used by commands.rs via crate::service::*
use anlz_read::load_waveform_preview_from_analysis_path;
pub use engine_export::{EngineLibrarySummary, rebuild_engine_library};
pub use rekordbox_import::detect_external_rekordbox_db;
use rekordbox_import::detect_external_rekordbox_db as detect_external_rekordbox_db_util;
pub use repair::{pdb_shape_problems, pdb_write_problems};
#[cfg(test)]
pub(crate) use usb::initialize::initialize_usb;

use crate::db::Db;
use crate::error::{BackendError, BackendResult};
use crate::logging::{self, Level};
use crate::models::{
    AddLibrarySelectionToPlaylistRequest, AddLibrarySelectionToPlaylistsRequest,
    AddSourceFoldersData, AddSourceFoldersRequest, AddTrackCandidate, AddTrackCandidateResolution,
    AddTrackCandidatesToPlaylistData, AddTrackCandidatesToPlaylistRequest,
    AddTrackCandidatesToPlaylistsRequest, AddTracksToPlaylistData, AddTracksToPlaylistRequest,
    AddTracksToPlaylistsData, BrowseSourceFilesData, BrowseSourceFilesRequest, CreatePlaylistData,
    CreatePlaylistRequest, DeletePlaylistData, DeletePlaylistRequest,
    DetectExternalRekordboxDbData, ExternalLibrary, ExternalPlaylistKind, ExternalPlaylistSummary,
    GetFrontendSettingsData, GetPlaylistMembershipData, GetPlaylistMembershipRequest,
    GetPlaylistTracksData, GetPlaylistTracksRequest, GetSelectionDurationData,
    GetSelectionDurationRequest, ImportExternalPlaylistOutcome, ImportExternalPlaylistsData,
    ImportExternalPlaylistsRequest, ImportedPlaylistRef, InitializeUsbData, InitializeUsbRequest,
    LibrarySourcesData, ListMatchingTrackIdsData, ListMatchingTrackIdsRequest, ListPlaylistsData,
    MaterializeSourceTrackData, MaterializeSourceTrackRequest, PlayResolvedTrackData,
    PlayResolvedTrackRequest, PlaybackMetronomeData, PlaybackSource, PlaybackStatusData, Playlist,
    PlaylistMembership, PlaylistMembershipState, RelocateSourceRootData, RelocateSourceRootRequest,
    RemoveSourceFolderData, RemoveSourceFolderRequest, RemoveTracksFromPlaylistData,
    RemoveTracksFromPlaylistRequest, RenamePlaylistData, RenamePlaylistRequest,
    ReorderPlaylistTracksData, ReorderPlaylistTracksRequest, ResolvePlaybackSourceData,
    ResolvePlaybackSourceRequest, ResolveTrackIdentityData, ResolveTrackIdentityRequest,
    ResolvedBy, ScanLibraryData, ScanLibraryRequest, SetExternalLibraryEnabledRequest,
    SetFrontendSettingData, SetFrontendSettingRequest, SetPlaybackMetronomeRequest,
    SetSourceFolderEnabledRequest, SourceFolder, StopPlaybackData, Track, TrackFileSource,
    TrackMatch, WarningEntry,
};
use crate::player::PlaybackController;
use crate::scanner::{ScanCache, scan_audio_files, unique_paths};
use crate::wav_format::WavFormatIssue;
use base64::Engine;
use chrono::Utc;
use rusqlite::{OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use uuid::Uuid;

const TRACK_QUERY_LIMIT_MAX: usize = 5000;
const SETTING_EXPORT_OWNED_FILES_PREFIX: &str = "export_owned_files_v1";
pub(crate) const SETTING_EXPORT_MASTER_DB_ID: &str = "export_master_db_id_v1";

pub(crate) const SETTING_UI_THEME: &str = "ui_theme_v1";
pub(crate) const SETTING_UI_ACCENT_HUE: &str = "ui_accent_hue_v1";
pub(crate) const SETTING_UI_ACCENT_MONO: &str = "ui_accent_mono_v1";
pub(crate) const SETTING_UI_BACKGROUND_TINT: &str = "ui_background_tint_v1";
pub(crate) const SETTING_UI_CORNERS: &str = "ui_corners_v1";
pub(crate) const SETTING_UI_SOURCE_ROOTS: &str = "ui_source_roots_v1";
pub(crate) const SETTING_UI_SOURCE_ROOT_ENABLED: &str = "ui_source_root_enabled_v1";
pub(crate) const SETTING_UI_USB_ROOT: &str = "ui_usb_root_v1";
/// The track table's column layout (`track_columns`), written only by `set_track_columns`.
pub(crate) const SETTING_UI_TRACK_COLUMNS: &str = "ui_track_columns_v1";
pub(crate) const SETTING_UI_EXPORT_PRUNE_STALE: &str = "ui_export_prune_stale_v1";
pub(crate) const SETTING_UI_EXPORT_BACKUP: &str = "ui_export_backup_v1";
pub(crate) const SETTING_UI_BACKUP_RETENTION_COUNT: &str = "ui_backup_retention_count_v1";
pub(crate) const DEFAULT_BACKUP_RETENTION_COUNT: u32 = 10;
pub(crate) const SETTING_UI_ANALYSIS_BPM_RANGE: &str = "ui_analysis_bpm_range_v1";
/// The one engine setting up to 0.6.6, split into the two below by the
/// `0.6.7-split-analysis-engine` migration.
pub(crate) const SETTING_UI_ANALYSIS_ENGINE: &str = "ui_analysis_engine_v1";
/// The engine that detects the BPM (`AnalysisEngine::from_setting`).
pub(crate) const SETTING_UI_BPM_ENGINE: &str = "ui_bpm_engine_v1";
/// The engine that detects the key.
pub(crate) const SETTING_UI_KEY_ENGINE: &str = "ui_key_engine_v1";
pub(crate) const SETTING_UI_SIDEBAR_COLLAPSED: &str = "ui_sidebar_collapsed_v1";
pub(crate) const SETTING_UI_SIDEBAR_WIDTH: &str = "ui_sidebar_width_v1";
pub(crate) const SETTING_UI_HELP_SEEN: &str = "ui_help_seen_v1";
pub(crate) const SETTING_UI_KEY_NOTATION: &str = "ui_key_notation_v1";
/// The app's language (`i18n::languages()`); English when unset.
pub(crate) const SETTING_UI_LANGUAGE: &str = "ui_language_v1";
pub(crate) const SETTING_UI_REKORDBOX_DB_ENABLED: &str = "ui_rekordbox_db_enabled_v1";
pub(crate) const SETTING_UI_MIXXX_DB_ENABLED: &str = "ui_mixxx_db_enabled_v1";
pub(crate) const SETTING_UI_SOURCES_EVER_CONFIGURED: &str = "ui_sources_ever_configured_v1";
pub(crate) const SETTING_UI_CUE_START_ON_FIRST_BEAT: &str = "ui_cue_start_on_first_beat_v1";
pub(crate) const SETTING_UI_CUE_BEATGRID_LEVEL: &str = "ui_cue_beatgrid_level_v1";
pub(crate) const SETTING_UI_CUE_QUANTIZE: &str = "ui_cue_quantize_v1";
pub(crate) const SETTING_UI_CUE_METRONOME_MIX: &str = "ui_cue_metronome_mix_v1";
pub(crate) const SETTING_UI_CUE_FOLLOW_GRID: &str = "ui_cue_follow_grid_v1";

const TRACK_CURSOR_VERSION: &str = "track_cursor_v1";

pub(crate) const TRACK_COLS: &str = "id, title, artist, album, track_number, bpm, tonality, file_path, \
    file_size_bytes, format_ext, sample_rate_hz, bit_depth, bitrate_kbps, duration_ms, \
    artwork_path, waveform_peaks_path, bpm_analyzer, created_at, updated_at, \
    COALESCE(rekordbox_db_source, 0) AS rekordbox_db_source, wav_extensible_kind, tonality_source, \
    COALESCE(mixxx_db_source, 0) AS mixxx_db_source, release_year, genre, loudness_lufs, peak_dbfs";

type ExistingTrackSnapshot = (
    String,
    Option<i64>, // file_modified_at, Unix seconds
    String,
    String,
    Option<String>,
    Option<u32>,
    Option<String>,
    Option<String>,
    Option<u32>,
    Option<u8>,
    Option<u32>,
    Option<u32>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<u32>,
    Option<String>,
    Option<String>,
    Option<String>, // genre
    Option<String>, // wav_extensible_kind
    bool,           // genre edited in the app (`genre_source = 'user'`)
    Option<i64>,    // file_created_at, Unix seconds
    bool,           // release date edited in the app (`release_date_source = 'user'`)
);
type ExistingTracksByPath = std::collections::HashMap<String, ExistingTrackSnapshot>;

fn trimmed_string(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Which imported desktop libraries the library view includes alongside its
/// source folders (the rekordbox `master.db` and Mixxx chips).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct ExternalLibraries {
    pub rekordbox_db: bool,
    pub mixxx_db: bool,
}

impl ExternalLibraries {
    pub(crate) fn from_flags(rekordbox_db: bool, mixxx_db: bool) -> Self {
        Self {
            rekordbox_db,
            mixxx_db,
        }
    }

    pub(crate) fn any(self) -> bool {
        self.rekordbox_db || self.mixxx_db
    }

    /// True when `track` was imported from one of the enabled libraries.
    pub(crate) fn includes(self, track: &Track) -> bool {
        (self.rekordbox_db && track.rekordbox_db_source) || (self.mixxx_db && track.mixxx_db_source)
    }
}

/// The name of the drive at `usb_root`: the on-drive marker when it's plugged
/// in, else the name cached for it in `usb_devices`. None for a drive whose
/// marker names another drive -- the cached name may well be that drive's.
pub(crate) fn usb_drive_name(conn: &rusqlite::Connection, usb_root: &Path) -> Option<String> {
    if usb::identity::has_name_conflict(usb_root) {
        return None;
    }
    if let Some(name) = usb::identity::read_drive_name(usb_root) {
        return Some(name);
    }
    // The drive last seen there with a name: other sticks may have used the path.
    conn.query_row(
        "SELECT label FROM usb_devices WHERE root_path_key = ?1 AND name_slug IS NOT NULL
         ORDER BY last_seen_at DESC LIMIT 1",
        params![normalize_source_root_for_matching(
            &usb_root.to_string_lossy()
        )],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
    .filter(|name| !name.trim().is_empty())
}

/// Whether any track carries the import flag `column` (`rekordbox_db_source` /
/// `mixxx_db_source`), i.e. that library has been imported.
pub(crate) fn has_tracks_flagged(conn: &rusqlite::Connection, column: &str) -> BackendResult<bool> {
    debug_assert!(matches!(column, "rekordbox_db_source" | "mixxx_db_source"));
    Ok(conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM tracks WHERE {column} = 1)"),
        [],
        |row| row.get(0),
    )?)
}

#[derive(Debug, Clone)]
pub struct BackendService {
    pub db: Db,
    /// The route to the one thread that runs analysis (`analysis::coordinator`).
    pub(crate) analysis_coordinator: Arc<analysis::AnalysisCoordinatorHandle>,
    /// Set by `cancel_transcode`; reset when a transcode job starts.
    pub(crate) transcode_cancelled: Arc<AtomicBool>,
    /// One-entry cache of the last USB stick's resolved playlists / histories,
    /// keyed by the staged PDB + eDB signatures. Lets the paginated
    /// `fetch_usb_playlist_tracks` / `fetch_usb_history_tracks` skip a full
    /// re-parse on every page. Shared across `.clone()`s of the service.
    pub(crate) usb_playlists_cache: Arc<usb::cache::UsbPlaylistsCache>,
    pub(crate) usb_histories_cache: Arc<usb::cache::UsbHistoriesCache>,
    /// The staged PDB's track files and sizes, for the playlist heading's
    /// export estimate. Shared across `.clone()`s of the service.
    pub(crate) usb_track_sizes_cache: Arc<usb::cache::UsbTrackSizesCache>,
    /// The last stick's outdated beat grids (`outdated_beat_grids`), shared
    /// like the caches above.
    pub(crate) beat_grid_cache: Arc<usb::cache::BeatGridCache>,
    /// The last staged eDB's tracks and playlists (`staged_edb`), shared like
    /// `parsed_pdb_cache`.
    pub(crate) edb_library_cache: Arc<usb::cache::EdbLibraryCache>,
    /// The last staged PDB's parse (`parsed_staged_pdb`), shared by the commands that read
    /// it, so selecting a USB, its diagnostics and its playlists parse it once.
    pub(crate) parsed_pdb_cache: Arc<usb::cache::ParsedPdbCache>,
    /// The USB the window has selected: the root `select_usb` last found valid,
    /// or none. The playlists' export status is against it.
    pub(crate) selected_usb_root: Arc<std::sync::Mutex<Option<std::path::PathBuf>>>,
    /// Serializes all USB database writes and reconnect staging:
    /// each one read-modify-writes the same staged `export.pdb` / eDB.
    /// Shared across `.clone()`s (the Tauri state and the job threads).
    pub(crate) usb_write_lock: Arc<std::sync::Mutex<()>>,
    /// The USB view's order edit (`usb::order_edit`): the pending order of one
    /// USB's playlists and tracks, until it's saved or cancelled. Shared
    /// across `.clone()`s.
    pub(crate) usb_order_edit: Arc<usb::order_edit::UsbOrderEditSlot>,
    /// The last USB check's verdict for Edit order (`usb::order_edit`):
    /// the USB it checked and whether it needs the parity repair. None
    /// until a check of the selected USB has finished.
    pub(crate) usb_order_edit_gate: Arc<std::sync::Mutex<Option<usb::order_edit::OrderEditGate>>>,
    /// Bumped by every `fetch_usb_playlist_tracks` / `fetch_usb_history_tracks`
    /// call, so a page load can tell a newer one started and stop reading
    /// files for a page the frontend will discard.
    pub(crate) usb_playlist_page_generation: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) usb_history_page_generation: Arc<std::sync::atomic::AtomicU64>,
    /// Set while background data migrations run (see `migrations.rs`), so
    /// commands that write the analysis cache wait for them.
    pub(crate) data_migration_running: Arc<AtomicBool>,
    /// The source folders' file listings and tag reads, reused by
    /// `browse_source_files` (which lists the folders on every page),
    /// select-all and analysis. Shared across `.clone()`s of the service.
    pub(crate) library_scan_cache: Arc<ScanCache>,
    /// The library lists being built, by source folders and libraries: the
    /// pages, sources and selections that ask at the same time share one
    /// build (see `compute_all_library_tracks`).
    pub(crate) library_builds: Arc<LibraryBuilds>,
    /// The last library lists built, reused while neither the `tracks`
    /// table nor the folder listings changed (`compute_all_library_tracks`).
    pub(crate) library_built:
        Arc<std::sync::Mutex<std::collections::HashMap<LibraryKey, KeptLibrary>>>,
}

/// A built library list's key: its sorted source folders and libraries.
pub(crate) type LibraryKey = (Vec<String>, ExternalLibraries);
pub(crate) type LibraryBuilds = shared_builds::SharedBuilds<LibraryKey, Arc<library::BuiltLibrary>>;

/// A built library list and what it was built from: the `tracks` table's
/// revision and the folder listings' version.
#[derive(Debug)]
pub(crate) struct KeptLibrary {
    pub(crate) built_from: (i64, u64),
    pub(crate) built: Arc<library::BuiltLibrary>,
}

impl BackendService {
    pub fn new(data_dir: impl AsRef<std::path::Path>) -> BackendResult<Self> {
        let data_dir = data_dir.as_ref();
        let svc = Self {
            db: Db::new(data_dir)?,
            analysis_coordinator: Arc::default(),
            transcode_cancelled: Arc::new(AtomicBool::new(false)),
            usb_playlists_cache: Arc::new(std::sync::Mutex::new(None)),
            usb_histories_cache: Arc::new(std::sync::Mutex::new(None)),
            usb_track_sizes_cache: Arc::new(std::sync::Mutex::new(None)),
            beat_grid_cache: Arc::new(std::sync::Mutex::new(None)),
            edb_library_cache: Arc::new(std::sync::Mutex::new(None)),
            parsed_pdb_cache: Arc::new(std::sync::Mutex::new(None)),
            selected_usb_root: Arc::new(std::sync::Mutex::new(None)),
            usb_write_lock: Arc::new(std::sync::Mutex::new(())),
            usb_order_edit: Arc::new(std::sync::Mutex::new(None)),
            usb_order_edit_gate: Arc::new(std::sync::Mutex::new(None)),
            usb_playlist_page_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            usb_history_page_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            data_migration_running: Arc::new(AtomicBool::new(false)),
            library_scan_cache: Arc::new(ScanCache::with_saved_reads(data_dir)),
            library_builds: Arc::default(),
            library_built: Arc::default(),
        };
        // Deliberately NOT called here (see `usb::staging::init_cache_root`'s
        // doc comment): `BackendService::new`/`BackendCommands::new` are the
        // same constructor `cargo test --lib`'s unit tests, `backend/tests/*`
        // integration tests, AND the real desktop app all call, and `CACHE_ROOT`
        // is a process-wide static. `#[cfg(test)]` can't distinguish these
        // cases -- it's false once `backend` is compiled as a normal library
        // dependency for an external integration-test binary, not just for
        // the real app -- so gating on it here previously left staging
        // silently enabled (and racing across concurrently-constructed
        // instances) in `backend/tests/*.rs`. Only the real desktop app,
        // which is the sole context where exactly one `BackendService`
        // lives for the whole process, calls `usb::staging::init_cache_root`
        // -- from `desktop/src-tauri/src/main.rs`, right after constructing
        // its one `BackendCommands`.
        svc.reset_mounted_usb_devices()?;
        // One-time upgrades of data older versions wrote; see `migrations.rs`.
        svc.run_startup_data_migrations();
        // Whatever the USB cache holds is in the recent list, to forget.
        svc.sync_recent_usbs_at_start();
        Ok(svc)
    }

    /// Mount state from a previous OS/app session can't be trusted (crash,
    /// drive physically removed while the app was closed) -- reset it
    /// unconditionally on every launch, before anything else touches
    /// `usb_devices`.
    fn reset_mounted_usb_devices(&self) -> BackendResult<()> {
        let conn = self.db.connect()?;
        conn.execute(
            "UPDATE usb_devices SET mounted = 0, updated_at = ?1 WHERE mounted != 0",
            params![now()],
        )?;
        Ok(())
    }

    /// One-time migration (`migrations.rs`): seed `usb_devices` from the legacy
    /// `ui_usb_root_v1`/`ui_usb_recent_roots_v1` app_settings entries so
    /// pre-existing databases get retroactive USB-vs-local protection with
    /// no per-track migration needed. `ui_usb_recent_roots_v1` is deleted
    /// afterward since its data now lives in `usb_devices` -- on the next
    /// launch this becomes an immediate no-op. `ui_usb_root_v1` is left in
    /// place; it serves an unrelated purpose (pre-filling the USB picker
    /// with the last-chosen root), not device-list bookkeeping.
    fn backfill_usb_devices_from_legacy_settings(&self) -> BackendResult<()> {
        let conn = self.db.connect()?;
        let now_ts = now();

        let mut seen = std::collections::HashSet::<String>::new();
        let mut roots = Vec::<String>::new();
        let push_root =
            |raw: &str, roots: &mut Vec<String>, seen: &mut std::collections::HashSet<String>| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return;
                }
                let key = normalize_source_root_for_matching(trimmed);
                if seen.insert(key) {
                    roots.push(trimmed.to_string());
                }
            };

        if let Some(root_value) = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![SETTING_UI_USB_ROOT],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            push_root(&root_value, &mut roots, &mut seen);
        }

        // "ui_usb_recent_roots_v1": the legacy recent-roots list. Read here by
        // its literal key (not a shared constant) because this one-time
        // migration is now the only remaining reader anywhere in the
        // codebase -- the setting is no longer part of
        // frontend_ui_setting_keys(), so nothing else needs its name.
        if let Some(recent_value) = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params!["ui_usb_recent_roots_v1"],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            // Malformed JSON is tolerated -- skip this contribution, don't fail startup.
            if let Ok(entries) = serde_json::from_str::<Vec<String>>(&recent_value) {
                for entry in entries {
                    push_root(&entry, &mut roots, &mut seen);
                }
            }

            conn.execute(
                "DELETE FROM app_settings WHERE key = ?1",
                params!["ui_usb_recent_roots_v1"],
            )?;
        }

        for root in roots {
            crate::service::usb::identity::upsert_usb_device(
                &conn,
                Path::new(&root),
                false,
                &now_ts,
            )?;
        }

        Ok(())
    }

    /// One-line CPU/RAM summary for the startup Event Log, so support
    /// requests about crashes/throttling on a given machine don't require
    /// asking the user for their specs separately.
    pub fn system_resource_summary() -> crate::i18n::Text {
        let cpu_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        let Ok(mut sys) = sysinfo::System::new() else {
            return crate::i18n::tr::system_resources_ram_unknown(cpu_threads);
        };
        sys.refresh_memory();
        crate::i18n::tr::system_resources(
            cpu_threads,
            crate::utils::byte_size(sys.total_memory()),
            crate::utils::byte_size(sys.available_memory()),
        )
    }

    pub fn detect_external_rekordbox_db(&self) -> BackendResult<DetectExternalRekordboxDbData> {
        let conn = self.db.connect()?;
        Ok(DetectExternalRekordboxDbData {
            imported: has_tracks_flagged(&conn, "rekordbox_db_source")?,
            ..detect_external_rekordbox_db_util()
        })
    }

    pub fn initialize_usb(&self, req: InitializeUsbRequest) -> BackendResult<InitializeUsbData> {
        crate::service::usb::initialize::initialize_usb_for(Some(self), Path::new(&req.usb_root))
    }
}

pub(crate) fn now() -> String {
    Utc::now().to_rfc3339()
}
