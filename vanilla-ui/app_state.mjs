// App state and static UI state defaults.

import { createEventLogStore } from "./event_log.mjs";
import { DEFAULT_ANALYSIS_BPM_RANGE } from "./settings_keys.mjs";

export const STATIC_TABS = ["library", "usb", "usb-playlists", "usb-history", "usb-player-menu", "export-playlists", "event-log", "backups"];
const EVENT_LOG_MAX = 500;

export function createInitialState() {
  const state = {
    // The backend's `get_library_sources`: the source folders
    // ({ path, label, parent, enabled, missing, fullyAnalyzed }, in tree
    // order: a folder after the one it lies inside) and the imported
    // libraries' switches.
    librarySources: { folders: [], rekordboxDbEnabled: false, mixxxDbEnabled: false, rekordboxDbFullyAnalyzed: false, mixxxDbFullyAnalyzed: false, everConfigured: false, analyzeButtonLabel: "", analyzeScanningStatus: "", trackNotInLibraryStatus: "", filtering: false },
    usbRoot: null,
    // Known drives (`list_usb_devices`) and their root paths, for the recent list.
    usbDevices: [],
    // Combined known + transient mounted drives from the backend autoconnect state.
    usbDrives: [],
    usbRootValid: false,
    // Whether the backend reports the selected USB currently mounted/connected.
    usbRootConnected: false,
    usbDeviceName: null,
    // The name a connected drive carries that belongs to another drive.
    usbNameTakenBy: null,
    // select_usb's audio formats for the connected USB (USB audio formats), or null.
    usbAudioFormats: null,
    usbEngineLibrary: null,
    exportPruneStale: true,
    exportBackup: true,
    // Rebuild the Engine DJ library whenever the app changes a USB. Off until
    // turned on in Settings or by the diagnostics fix.
    // Cue editor: start playback on the first beat (memory-only start cue)
    // rather than on the first cue point. Applied when a track gets its first cue.
    cueStartOnFirstBeat: false,
    // Cue editor: how strongly the beat grid shows over the waveform (0-100).
    cueBeatgridLevel: 35,
    // Cue editor: snap new and dragged cues to the beat grid (Shift inverts).
    cueQuantize: true,
    cueFollowGrid: false,
    // Cue editor: metronome music/click balance (0 music only, 50 both full, 100 clicks only).
    cueMetronomeMix: 50,
    analysisBpmRange: DEFAULT_ANALYSIS_BPM_RANGE,
    bpmEngine: "stratum",
    keyEngine: "stratum",
    analysisSettingsPersistPromise: null,
    nodeAvailable: false,
    essentiaInstalled: false,
    essentiaDownloading: false,
    updateCheck: null,
    updateChecking: false,
    // The last check was the user's (re-check button): show "Up to date".
    updateCheckManual: false,
    updateInstalling: false,
    updateInstallFailed: false,
    // Pending progress-footer hide (job_manager.mjs scheduleProgressIdle).
    progressIdleTimer: null,
    // What the running jobs block, `{ group: reason }` (action_blocks.mjs), and
    // the resolvers waiting for a group to be unblocked.
    blockedActions: {},
    // Bumped by every `jobs:blocked`, so `loadBlockedActions` can tell its answer is older.
    blockedActionsSeq: 0,
    actionBlockWaiters: new Map(),
    // The loaded library page(s); owned by the library TrackListController
    // (main.js) via getItems/setItems, but read directly by playback
    // resolution, analysis patching, and selection.
    tracks: [],
    libraryQuery: "",
    // Each track list's selection (components/track-list/track_selection.mjs):
    // the ticked track ids, plus -- for the views whose bar actions need the
    // row itself (USB playlist / history) -- the rows by id. The library's
    // ids are also `selectedTrackIds`.
    trackSelections: {
      library: { ids: new Set(), rows: new Map() },
      playlist: { ids: new Set(), rows: new Map() },
      usbPlaylist: { ids: new Set(), rows: new Map() },
      usbHistory: { ids: new Set(), rows: new Map() },
    },
    playlists: [],
    // The library's playlist folders and the sidebar rows (PlaylistsState).
    playlistFolders: [],
    playlistSidebar: [],
    // The sidebar folder last clicked: new playlists and folders go inside it.
    // Opening a view clears it.
    selectedPlaylistFolderId: null,
    currentPlaylistId: null,
    // A new playlist's create_playlist still running (promptNewPlaylist).
    playlistCreating: null,
    playlistTrackSearch: "",
    usbPlaylists: [],
    // The USB view's list rows (fetch_usb_playlists' `tree`): folders and playlists.
    usbPlaylistTree: [],
    // The backend's `UsbOrderEditState` (Edit order on the USB Playlists page),
    // why Edit order can't start on this stick (read-only), and the column sort
    // the pending order last took (see components/usb/order_edit.mjs).
    // The backend's `UsbOrderEditState`.
    usbOrderEdit: { active: false, changed: false, editedPlaylistIds: [], editingText: "" },
    usbOrderEditBlockedText: null,
    usbOrderSortChoice: null,
    // Keyed by local playlist id -- { sameNameExistsOnUsb, locksReorder },
    // computed server-side (see backend's PlaylistUsbExportStatus) whenever a
    // command scans the connected USB's playlist names, so the frontend never
    // re-derives the "does this collide with an existing USB playlist, and
    // would an additive export leave its order untouched" rule itself.
    playlistUsbExportStatusById: new Map(),
    // The USB playlist/history track tables' fetch/pagination/search/sort state
    // lives in their TrackListControllers (main.js), not here.
    histories: [],
    // The running read of each USB list, by page id (see startUsbListRead).
    usbListReads: { "usb-playlists": null, "usb-history": null },
    usbPlayerMenuCurrent: [],
    usbPlayerMenuAvailable: [],
    usbPlayerMenuCurrentSelectedKind: null,
    usbPlayerMenuAvailableSelectedKind: null,
    // `get_usb_background_color`'s answer for the selected USB.
    usbBackgroundColor: null,
    activeTab: "library",
    // Errors logged since the Event Log was last open (header badge).
    eventLogUnseenErrors: 0,
    // A USB report pointed at Event Log details not yet looked at (header dot).
    eventLogHasLinkedDetails: false,
    // The page the Event Log was opened from: its header button goes back there.
    eventLogReturnView: null,
    sidebarCollapsed: false,
    sidebarWidth: 220,
    externalRekordboxDbPath: null,
    rekordboxDbImported: false,
    externalMixxxDbPath: null,
    mixxxDbImported: false,
    // External libraries detected at startup, snapshotted for the session:
    // the Export playlists page offers its count columns only for these.
    exportPlaylistLibraries: { rekordbox: false, mixxx: false },
    exportPlaylistColumns: null,
    // The job whose progress the footer bar shows: the oldest running one.
    activeJobId: null,
    activeJobType: null,
    // Every running backend job, in start order: jobId -> { jobType,
    // startedAtMs, percent, message }.
    runningJobs: new Map(),
    analysisPaused: false,
    unlistenJobEvent: null,
    unlistenJobsBlocked: null,
    unlistenPlaybackEvent: null,
    unlistenBackendLogEvent: null,
    unlistenListingChanged: null,
    unlistenUsbTrackChanged: null,
    unlistenUsbDrivesChanged: null,
    // Last applied backend autoconnect generation (stale payloads are ignored).
    usbAutoconnectGeneration: -1,
  usbSelectionEpoch: 0,
    activeWaveform: null,
    playbackRowKey: null,
    // The row the cue editor was last opened from: marked in the lists so
    // the track is easy to find again after the editor closes.
    lastEditedRowKey: null,
    playbackTrackId: null,
    playbackPath: null,
    playbackActive: false,
    playbackPaused: false,
    playbackStartPromise: null,
    playbackStopPromise: null,
    playbackGeneration: 0,
    playbackPendingKind: null,
    playbackPendingRowKey: null,
    playbackPendingTrackId: null,
    playbackBackendQueue: null,
    playheadAnimationHandle: null,
    // The running playhead interpolation (see startPlayheadInterpolation).
    playheadRun: null,
    progressBaseText: "",
    progressHeartbeatTimer: null,
    progressStartedAtMs: 0,
    progressPausedAtMs: null,
    librarySearchDebounceTimer: null,
    analyzingTrackIds: new Set(),
    // Queued by the backend's analysis job, not started yet.
    analysisWaitingTrackIds: new Set(),
    analysisWaitingTooltip: "",
    deletingPlaylistId: null,
    // The playlist whose Update playlist command is running (updatePlaylistFromFile).
    updatingPlaylistId: null,
    startupPhase: true,
    // A source folder listing changed while the start was running: the
    // library is read again once it ends.
    listingChangedDuringStartup: false
  };
  Object.defineProperty(state, "selectedTrackIds", {
    get: () => state.trackSelections.library.ids,
    set: (ids) => { state.trackSelections.library.ids = ids; },
    enumerable: true,
  });
  return state;
}

export function createTableSortState() {
  return {};
}

export function createEventLogState() {
  return createEventLogStore({ maxEntries: EVENT_LOG_MAX });
}

export function isUsbOrderEditing(state) {
  return state.usbOrderEdit.active;
}
