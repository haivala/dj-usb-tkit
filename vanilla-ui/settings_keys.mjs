// Settings persistence keys and bindings.
// Shared between settings hydration, persist helpers, and init.

export const STORAGE_KEY_THEME = "djusbtkit.theme";
export const STORAGE_KEY_ACCENT_HUE = "djusbtkit.accentHue";
export const STORAGE_KEY_ACCENT_MONO = "djusbtkit.accentMono";
export const STORAGE_KEY_BACKGROUND_TINT = "djusbtkit.backgroundTint";
export const STORAGE_KEY_CORNERS = "djusbtkit.corners";
export const STORAGE_KEY_USB_ROOT = "djusbtkit.usbRoot";
export const STORAGE_KEY_EXPORT_PRUNE_STALE = "djusbtkit.exportPruneStale";
export const STORAGE_KEY_EXPORT_BACKUP = "djusbtkit.exportBackup";
export const STORAGE_KEY_BACKUP_RETENTION_COUNT = "djusbtkit.backupRetentionCount";
export const STORAGE_KEY_ANALYSIS_BPM_RANGE = "djusbtkit.analysisBpmRange";
export const STORAGE_KEY_BPM_ENGINE = "djusbtkit.bpmEngine";
export const STORAGE_KEY_KEY_ENGINE = "djusbtkit.keyEngine";
export const STORAGE_KEY_SIDEBAR_COLLAPSED = "djusbtkit.sidebarCollapsed";
export const STORAGE_KEY_SIDEBAR_WIDTH = "djusbtkit.sidebarWidth";
export const STORAGE_KEY_HELP_SEEN = "djusbtkit.helpSeen";
export const STORAGE_KEY_CUE_START_ON_FIRST_BEAT = "djusbtkit.cueStartOnFirstBeat";
export const STORAGE_KEY_CUE_BEATGRID_LEVEL = "djusbtkit.cueBeatgridLevel";
export const STORAGE_KEY_CUE_QUANTIZE = "djusbtkit.cueQuantize";
export const STORAGE_KEY_CUE_METRONOME_MIX = "djusbtkit.cueMetronomeMix";
export const STORAGE_KEY_CUE_FOLLOW_GRID = "djusbtkit.cueFollowGrid";
export const STORAGE_KEY_KEY_NOTATION = "djusbtkit.keyNotation";
export const STORAGE_KEY_UPDATE_DISMISSED = "djusbtkit.updateDismissedVersion";
// The last start's playlists, library sources and first library page
// (`startup_cache.mjs`). Not a user setting: never sent to the backend.
export const STORAGE_KEY_STARTUP_SNAPSHOT = "djusbtkit.startupSnapshot";

export const FRONTEND_DB_KEY_THEME = "ui_theme_v1";
export const FRONTEND_DB_KEY_ACCENT_HUE = "ui_accent_hue_v1";
export const FRONTEND_DB_KEY_ACCENT_MONO = "ui_accent_mono_v1";
export const FRONTEND_DB_KEY_BACKGROUND_TINT = "ui_background_tint_v1";
export const FRONTEND_DB_KEY_CORNERS = "ui_corners_v1";
const FRONTEND_DB_KEY_USB_ROOT = "ui_usb_root_v1";
const FRONTEND_DB_KEY_EXPORT_PRUNE_STALE = "ui_export_prune_stale_v1";
export const FRONTEND_DB_KEY_EXPORT_BACKUP = "ui_export_backup_v1";
export const FRONTEND_DB_KEY_BACKUP_RETENTION_COUNT = "ui_backup_retention_count_v1";
export const FRONTEND_DB_KEY_ANALYSIS_BPM_RANGE = "ui_analysis_bpm_range_v1";
export const FRONTEND_DB_KEY_BPM_ENGINE = "ui_bpm_engine_v1";
export const FRONTEND_DB_KEY_KEY_ENGINE = "ui_key_engine_v1";
export const FRONTEND_DB_KEY_SIDEBAR_COLLAPSED = "ui_sidebar_collapsed_v1";
export const FRONTEND_DB_KEY_SIDEBAR_WIDTH = "ui_sidebar_width_v1";
export const FRONTEND_DB_KEY_HELP_SEEN = "ui_help_seen_v1";
export const FRONTEND_DB_KEY_CUE_START_ON_FIRST_BEAT = "ui_cue_start_on_first_beat_v1";
export const FRONTEND_DB_KEY_CUE_BEATGRID_LEVEL = "ui_cue_beatgrid_level_v1";
export const FRONTEND_DB_KEY_CUE_QUANTIZE = "ui_cue_quantize_v1";
export const FRONTEND_DB_KEY_CUE_METRONOME_MIX = "ui_cue_metronome_mix_v1";
export const FRONTEND_DB_KEY_CUE_FOLLOW_GRID = "ui_cue_follow_grid_v1";
export const FRONTEND_DB_KEY_KEY_NOTATION = "ui_key_notation_v1";

export const FRONTEND_SETTING_BINDINGS = [
  { storageKey: STORAGE_KEY_THEME, dbKey: FRONTEND_DB_KEY_THEME },
  { storageKey: STORAGE_KEY_ACCENT_HUE, dbKey: FRONTEND_DB_KEY_ACCENT_HUE },
  { storageKey: STORAGE_KEY_ACCENT_MONO, dbKey: FRONTEND_DB_KEY_ACCENT_MONO },
  { storageKey: STORAGE_KEY_BACKGROUND_TINT, dbKey: FRONTEND_DB_KEY_BACKGROUND_TINT },
  { storageKey: STORAGE_KEY_CORNERS, dbKey: FRONTEND_DB_KEY_CORNERS },
  { storageKey: STORAGE_KEY_USB_ROOT, dbKey: FRONTEND_DB_KEY_USB_ROOT },
  { storageKey: STORAGE_KEY_EXPORT_PRUNE_STALE, dbKey: FRONTEND_DB_KEY_EXPORT_PRUNE_STALE },
  { storageKey: STORAGE_KEY_EXPORT_BACKUP, dbKey: FRONTEND_DB_KEY_EXPORT_BACKUP },
  { storageKey: STORAGE_KEY_BACKUP_RETENTION_COUNT, dbKey: FRONTEND_DB_KEY_BACKUP_RETENTION_COUNT },
  { storageKey: STORAGE_KEY_ANALYSIS_BPM_RANGE, dbKey: FRONTEND_DB_KEY_ANALYSIS_BPM_RANGE },
  { storageKey: STORAGE_KEY_BPM_ENGINE, dbKey: FRONTEND_DB_KEY_BPM_ENGINE },
  { storageKey: STORAGE_KEY_KEY_ENGINE, dbKey: FRONTEND_DB_KEY_KEY_ENGINE },
  { storageKey: STORAGE_KEY_SIDEBAR_COLLAPSED, dbKey: FRONTEND_DB_KEY_SIDEBAR_COLLAPSED },
  { storageKey: STORAGE_KEY_SIDEBAR_WIDTH, dbKey: FRONTEND_DB_KEY_SIDEBAR_WIDTH },
  { storageKey: STORAGE_KEY_HELP_SEEN, dbKey: FRONTEND_DB_KEY_HELP_SEEN },
  { storageKey: STORAGE_KEY_CUE_START_ON_FIRST_BEAT, dbKey: FRONTEND_DB_KEY_CUE_START_ON_FIRST_BEAT },
  { storageKey: STORAGE_KEY_CUE_BEATGRID_LEVEL, dbKey: FRONTEND_DB_KEY_CUE_BEATGRID_LEVEL },
  { storageKey: STORAGE_KEY_CUE_QUANTIZE, dbKey: FRONTEND_DB_KEY_CUE_QUANTIZE },
  { storageKey: STORAGE_KEY_CUE_METRONOME_MIX, dbKey: FRONTEND_DB_KEY_CUE_METRONOME_MIX },
  { storageKey: STORAGE_KEY_CUE_FOLLOW_GRID, dbKey: FRONTEND_DB_KEY_CUE_FOLLOW_GRID },
  { storageKey: STORAGE_KEY_KEY_NOTATION, dbKey: FRONTEND_DB_KEY_KEY_NOTATION }
];

export const DEFAULT_ANALYSIS_BPM_RANGE = "70-180";

// Format guard for the persisted analysis-BPM-range setting (a corrupt
// localStorage value shouldn't reach the dropdown). Analysis reads the saved
// setting and validates it backend-side
// (service::analysis::resolve_analysis_bpm_range); the dropdown's `<option>`
// list in index.html is the source of truth for the offered presets.
export function normalizeAnalysisBpmRange(range) {
  return /^\d{1,3}\s*-\s*\d{1,3}$/.test(String(range || "").trim())
    ? String(range).trim()
    : DEFAULT_ANALYSIS_BPM_RANGE;
}
