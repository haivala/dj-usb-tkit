import { createTrackListController } from "../shared/track_list_controller.mjs";
import { narrowTrackSelectionToLoaded } from "../shared/track_selection.mjs";
import { showTracks } from "../shared/transcodes.mjs";
import { renderEmptyState } from "../shell/actions.mjs";
import { cssEscape, cloneTemplate, errorText } from "../../ui_utils.mjs";
import { fillBpmCell, fillFormatCell, fillKeyCell, fillYearCell, coverElement, setCueButtonState, formatTrackDuration, trackHasWaveform } from "../../track_table.mjs";
import { applyAnalyzeButtonState } from "../../track_utils.mjs";
import { t } from "../../ui_texts.mjs";
import { drawWaveformCanvas, invalidateWaveformCache } from "../../waveform.mjs";

const LIBRARY_SEARCH_DEBOUNCE_MS = 180;

export function trackArtworkChecked(track) {
  return track?.artworkChecked === true;
}

// The backend sends every track fully typed (models.rs `Track` / `UsbTrack`):
// analysis readiness, format compatibility, key display, the 0-100 waveform
// preview, "Unknown Title" for a file with none. This adds only what the
// frontend owns: the cover's asset URL (Tauri's convertFileSrc) and the
// UI-side flags.
export function normalizeTrack(ctx, track) {
  const rawArtwork = track.artworkDataUrl || track.artworkUrl || track.artworkPath || "";
  return {
    ...track,
    // Revision-tagged so an updated cover isn't served from cache.
    artworkUrl: appendUrlRevision(ctx.toPlayableUrl(rawArtwork) || "", track.updatedAt || ""),
    artworkChecked: trackArtworkChecked(track),
    // USB rows: "an inspect_usb_track could still fill display data in"; cleared
    // by hydrateUsbTrackMetadata once it has inspected the row.
    needsHydration: track.needsHydration === true
  };
}

// The library's sources are the backend's (`get_library_sources`): the
// folders with their switch and missing / analyzed state, and the imported
// libraries' switches. Every change goes through a command that answers with
// the new sources; they're stored here and drawn as chips. The backend lets
// the folders into the asset scope (covers) itself.
export function applyLibrarySources(ctx, sources) {
  ctx.state.librarySources = sources;
  renderSourceChips(ctx);
}

export async function refreshLibrarySources(ctx) {
  try {
    applyLibrarySources(ctx, await ctx.command("get_library_sources"));
  } catch (err) {
    console.warn("Failed to load library sources:", err);
  }
}

// A command that changed a track answers with its whole row -- the library's
// `Track`, or a USB list's `UsbTrack` (which carries `usbMediaPath`) -- and
// the tables show it as it is: every loaded copy of that track takes the
// row's contents (kept as the same object, so the lists holding it stay put)
// and its drawn rows are redrawn. Nothing is merged from the old copy.
// `replaces`: the id the track's rows had before (a listed file, whose id
// was its path, just given its library row); those rows take the new one.
export function showTrackRow(ctx, rawTrack, { replaces = null } = {}) {
  if (!rawTrack) return;
  const track = normalizeTrack(ctx, rawTrack);
  const replace = (copy) => {
    for (const key of Object.keys(copy)) delete copy[key];
    Object.assign(copy, track);
  };
  if ("usbMediaPath" in rawTrack) {
    // The same file can sit in several USB playlists and the history.
    const path = String(track.usbMediaPath || "").trim();
    for (const ctl of [ctx.usbPlaylistTracksCtl, ctx.usbHistoryTracksCtl]) {
      const copies = (ctl?.items || []).filter((item) => item && String(item.usbMediaPath || "").trim() === path);
      copies.forEach(replace);
      for (const copy of copies) ctl.patchRow(copy, (body, t) => patchUsbRowsInContainer(ctx, body, t));
    }
    return;
  }
  const { state } = ctx;
  const id = String(track.id);
  const oldId = String(replaces || "").trim();
  const ids = new Set(oldId ? [id, oldId] : [id]);
  for (const copy of state.tracks) {
    if (copy && ids.has(String(copy.id))) replace(copy);
  }
  for (const playlist of state.playlists) {
    for (const copy of playlist.tracks || []) {
      if (!copy || !ids.has(String(copy.localTrackId || copy.id || "").trim())) continue;
      // Read for the selected USB with the playlist; a track update elsewhere
      // doesn't carry it.
      const { exportFile, fileSource } = copy;
      replace(copy);
      if (exportFile && !("exportFile" in rawTrack)) copy.exportFile = exportFile;
      if (fileSource && !("fileSource" in rawTrack)) copy.fileSource = fileSource;
    }
  }
  if (oldId && oldId !== id) renameTrackRows(ctx, oldId, id);
  patchLocalRowsByTrackId(ctx, id);
}

// An analysis job event. A track-ready event carries the track's saved row
// (`track`), shown whole; the pieces before it (`trackStarted`, then
// artwork, waveform, length and BPM / key as each is found) fill the row in
// column order while the track is analyzed.
export async function applyRealtimeAnalyzedTrackUpdate(ctx, payload) {
  const { state } = ctx;
  const trackId = String(payload?.trackId || "").trim();
  if (!trackId) return;
  if (payload.track) {
    showTrackRow(ctx, payload.track);
    return;
  }

  let libraryChanged = false;
  for (const track of state.tracks) {
    if (String(track?.id) !== trackId) continue;
    libraryChanged = patchTrackAnalysisFields(ctx, track, payload) || libraryChanged;
  }
  if (libraryChanged) {
    ctx.debugFrontendLog("row-update", {
      trackId,
      bpm: payload?.bpm ?? null,
      key: payload?.key ?? null
    });
  } else {
    // Expected, not a problem: the track isn't on a loaded library page, or
    // the BPM/key piece and the track-ready event carry the same values.
    ctx.debugFrontendLog("row-update-skipped", { trackId });
  }

  for (const playlist of state.playlists) {
    for (const track of playlist.tracks || []) {
      const localTrackId = String(track?.localTrackId || track?.id || "").trim();
      if (localTrackId !== trackId) continue;
      patchTrackAnalysisFields(ctx, track, payload);
    }
  }
  // The open app playlist shows the same library track: its row is redrawn
  // too, or it keeps the old BPM/key until the playlist is reloaded.
  patchLocalRowsByTrackId(ctx, trackId);
}

export async function relocateSourceRoot(ctx, oldRoot) {
  const { state, emitStatus } = ctx;
  const sourceRoot = String(oldRoot || "").trim();
  if (!sourceRoot) return;

  emitStatus(t("ui-library-relocate-starting", { path: sourceRoot }));
  const [newRoot] = await ctx.pickSourceFolders();
  if (!newRoot) return;

  const result = await ctx.command("relocate_source_root", {
    oldRoot: sourceRoot,
    newRoot
  });
  applyLibrarySources(ctx, result.sources);
  await resetAndLoadLibraryTracks(ctx, state.libraryQuery);
  await ctx.refreshCurrentPlaylistTracks();
  emitStatus(result.statusText);
}

// The DJ libraries the app imports from, by the backend's library name: their
// commands, where their detected database sits in state, their chip and texts.
export const EXTERNAL_LIBRARIES = {
  rekordbox: {
    label: "rekordbox",
    detectCommand: "detect_external_rekordbox_db",
    importCommand: "scan_rekordbox_db",
    listPlaylistsCommand: "list_rekordbox_playlists",
    pathKey: "externalRekordboxDbPath",
    importedKey: "rekordboxDbImported",
    enabledKey: "rekordboxDbEnabled",
    fullyAnalyzedKey: "rekordboxDbFullyAnalyzed",
    chipTemplate: "tplSourceChipRekordboxDb",
    notImportedTooltipKey: "ui-library-chip-not-imported-rekordbox-tooltip",
    emptyImportKey: "ui-library-empty-import-rekordbox",
    importStartingKey: "ui-library-import-rekordbox-starting",
    importFailedKey: "ui-library-import-rekordbox-failed",
  },
  mixxx: {
    label: "Mixxx",
    detectCommand: "detect_external_mixxx_db",
    importCommand: "scan_mixxx_db",
    listPlaylistsCommand: "list_mixxx_playlists",
    pathKey: "externalMixxxDbPath",
    importedKey: "mixxxDbImported",
    enabledKey: "mixxxDbEnabled",
    fullyAnalyzedKey: "mixxxDbFullyAnalyzed",
    chipTemplate: "tplSourceChipMixxxDb",
    notImportedTooltipKey: "ui-library-chip-not-imported-mixxx-tooltip",
    emptyImportKey: "ui-library-empty-import-mixxx",
    importStartingKey: "ui-library-import-mixxx-starting",
    importFailedKey: "ui-library-import-mixxx-failed",
  },
};

// The libraries whose database was detected.
export function detectedExternalLibraries(state) {
  return Object.entries(EXTERNAL_LIBRARIES)
    .filter(([, spec]) => state[spec.pathKey])
    .map(([library, spec]) => ({ library, ...spec, path: state[spec.pathKey] }));
}

// Ask the backend whether `library`'s database is on this computer and
// already imported, and redraw the chips.
export async function detectExternalLibrary(ctx, library) {
  const { state } = ctx;
  const spec = EXTERNAL_LIBRARIES[library];
  try {
    const data = await ctx.command(spec.detectCommand);
    const found = data.found && !!data.path;
    state[spec.pathKey] = found ? data.path : null;
    state[spec.importedKey] = found && data.imported;
  } catch (err) {
    state[spec.pathKey] = null;
    state[spec.importedKey] = false;
    ctx.warn(`${spec.label} library detection failed:`, err);
  }
  renderSourceChips(ctx);
}

// The detected DJ libraries' chips, in their own "Libraries" row. A library's
// checkbox (show / hide its tracks) only works once it has been imported --
// `imported` comes from the backend's detect call; the chip's ↻ imports it.
function renderLibraryChips(ctx) {
  const { state, el, document } = ctx;
  const libraries = detectedExternalLibraries(state).map((spec) => ({
    path: spec.path,
    imported: state[spec.importedKey],
    enabled: state.librarySources[spec.enabledKey],
    fullyAnalyzed: state.librarySources[spec.fullyAnalyzedKey],
    template: spec.chipTemplate,
    notImportedTooltip: t(spec.notImportedTooltipKey),
  }));
  el.libraryChipsContainer.replaceChildren();
  for (const library of libraries) {
    const chip = cloneTemplate(document, library.template);
    chip.classList.toggle("source-chip-analyzed", !!library.imported && !!library.fullyAnalyzed);
    const toggle = chip.querySelector(".source-chip-toggle");
    toggle.disabled = !library.imported;
    toggle.checked = !!library.imported && !!library.enabled;
    chip.querySelector(".source-chip-path").dataset.tooltip = library.imported
      ? library.path
      : library.notImportedTooltip;
    el.libraryChipsContainer.appendChild(chip);
  }
  el.libraryChipsRow.classList.toggle("hidden", !libraries.length);
}

export function renderSourceChips(ctx) {
  const { state, el, document } = ctx;
  el.sourceChipsContainer.replaceChildren();
  renderLibraryChips(ctx);

  // A folder with folders inside it heads a group holding their chips.
  const { folders } = state.librarySources;
  const parents = new Set(folders.map((folder) => folder.parent).filter(Boolean));
  const childrenOf = new Map();
  folders.forEach(({ path, label, parent, enabled, missing, fullyAnalyzed }, index) => {
    const chip = cloneTemplate(document, "tplSourceChip");
    chip.classList.toggle("source-chip-analyzed", fullyAnalyzed);
    chip.classList.toggle("source-chip-missing", missing);
    if (missing) {
      chip.dataset.sourceRelocateIndex = String(index);
      chip.dataset.tooltip = t("ui-library-folder-missing-tooltip");
    }
    const toggle = chip.querySelector(".source-chip-toggle");
    toggle.dataset.sourceToggleIndex = String(index);
    toggle.checked = !missing && enabled;
    toggle.disabled = missing;
    if (missing) toggle.setAttribute("aria-label", t("ui-library-folder-missing-aria-label"));
    const pathEl = chip.querySelector(".source-chip-path");
    const pathTitle = missing ? t("ui-library-folder-missing-path-tooltip", { path }) : path;
    pathEl.textContent = label;
    pathEl.dataset.tooltip = pathTitle;
    pathEl.setAttribute("aria-label", pathTitle);
    chip.querySelector(".source-chip-remove").dataset.sourceIndex = String(index);
    const container = childrenOf.get(parent) ?? el.sourceChipsContainer;
    if (parents.has(path)) {
      const group = cloneTemplate(document, "tplSourceChipGroup");
      group.prepend(chip);
      childrenOf.set(path, group.querySelector(".source-chip-children"));
      container.appendChild(group);
    } else {
      container.appendChild(chip);
    }
  });

  el.importPlaylistBtn.classList.toggle("hidden", !detectedExternalLibraries(state).length);
  ctx.updateAnalyzeLibraryButtonLabel();
  el.sourceFilterIndicator.classList.toggle("active", state.librarySources.filtering);
}

// The library footer's "Total time" line is the backend's (which knows the true
// filtered library, not just whatever page happens to be loaded client-side),
// shown here: once per fresh browse_source_files response (the library
// TrackListController), and live per track via job.progress events during an
// analysis batch (job_manager.mjs).
export function applyLibraryDurationSummary(ctx, durationText) {
  ctx.el.libraryTotalDuration.textContent = durationText;
}

// The library track table is fetched/paginated/searched/sorted by the shared
// TrackListController (createLibraryTracksController). This renders only the
// chrome the controller does not own: the "add a folder" empty state /
// onboarding mode, and re-applying the transient `is-analyzing` row class
// after a (re)render. The table itself is drawn by the controller.
export function renderLibraryChrome(ctx) {
  const { state, el } = ctx;
  const noSources = !state.librarySources.everConfigured;
  el.libraryEmptyState.replaceChildren();
  if (noSources) {
    const extraActions = detectedExternalLibraries(state).map((spec) => ({
      label: t(spec.emptyImportKey),
      onAction: () => importExternalLibrary(ctx, spec.library),
    }));
    renderEmptyState(el.libraryEmptyState, {
      icon: "♫",
      heading: t("ui-library-empty-heading"),
      actionLabel: t("ui-library-empty-add-folder"),
      onAction: () => el.addSourceBtn.click(),
      extraActions
    });
  }
  el.libraryContent.classList.toggle("hidden", noSources);
  ctx.syncLibraryOnboardingMode();

  for (const id of state.analyzingTrackIds) {
    const selector = `.track-grid-row[data-track-id="${cssEscape(id)}"][data-track-origin="local"]`;
    const row = el.libraryTableBody.querySelector(selector);
    if (row) row.classList.add("is-analyzing");
  }
}

// The library track table's data layer: server-paginated + searched + sorted
// via `browse_source_files`, rendered through the shared TrackListController.
// `ctl.items` is backed by `state.tracks` (read by playback resolution,
// analysis patching, and selection) so those stay consistent as pages load.
// Each page comes with its rows' waveforms, as a USB page does.
export function createLibraryTracksController(ctx) {
  return createTrackListController({
    bodyId: "libraryTableBody",
    getElements: () => ({
      body: ctx.el.libraryTableBody,
      wrap: ctx.el.libraryTableWrap,
      durationTarget: ctx.el.libraryTotalDuration,
    }),
    // The backend lists the library as its sources are set.
    fetchPage: ({ query, sortBy, sortDir, offset, limit }) => {
      ctx.state.libraryQuery = String(query || "").trim();
      return ctx.command("browse_source_files", {
        query: ctx.state.libraryQuery,
        sortBy: sortBy || null,
        sortDir: sortDir || null,
        offset,
        limit,
      });
    },
    normalize: (track) => normalizeTrack(ctx, track),
    getItems: () => ctx.state.tracks,
    setItems: (value) => { ctx.state.tracks = value; },
    rowOptions: () => ({
      selectedIds: ctx.state.selectedTrackIds,
      actionLabel: "+",
      actionType: "add-library",
      origin: "local",
      secondaryActionType: "play-library",
    }),
    buildRow: ctx.buildTrackTableRow,
    renderEmpty: ctx.renderEmptyTrackTable,
    finishRows: ctx.finishTrackRows,
    renderDurationSummary: (_target, durationText) => applyLibraryDurationSummary(ctx, durationText),
    getTableSortState: () => ctx.tableSortState,
    onError: (err) => {
      console.error(err);
      ctx.emitStatus(errorText(err));
    },
    onResponse: (data) => {
      // The enabled sources' tracks, ignoring the search.
      if (ctx.el.libraryCountsText) {
        ctx.el.libraryCountsText.textContent = data.listSummaryText;
      }
    },
    onPage: (_page, { first }) => {
      if (first) narrowTrackSelectionToLoaded(ctx, "library", ctx.state.tracks || []);
      renderLibraryChrome(ctx);
    },
  });
}

// Re-render the loaded library rows (no fetch) + chrome -- used after an
// in-place mutation of `state.tracks` (analysis patch) or a selection change.
export async function renderLibraryRows(ctx) {
  await ctx.libraryTracksCtl.rerender();
  renderLibraryChrome(ctx);
}

// Debounced library search: the controller's setSearch, a re-query of page 1.
export function scheduleLibrarySearch(ctx) {
  const { state } = ctx;
  clearTimeout(state.librarySearchDebounceTimer);
  state.librarySearchDebounceTimer = setTimeout(() => {
    state.librarySearchDebounceTimer = null;
    Promise.resolve(ctx.libraryTracksCtl.setSearch(ctx.el.librarySearch.value || ""))
      .then(() => renderLibraryChrome(ctx))
      .catch((err) => {
        console.error(err);
        ctx.emitStatus(errorText(err));
      });
  }, LIBRARY_SEARCH_DEBOUNCE_MS);
}

// Fetch the library from page 1 (source-filter / search / post-scan reload).
// `state.libraryQuery` is the persisted search text.
export async function resetAndLoadLibraryTracks(ctx, query = "") {
  const { state, libraryTracksCtl } = ctx;
  state.libraryQuery = String(query || "").trim();
  libraryTracksCtl.query = state.libraryQuery;
  await libraryTracksCtl.load();
}

// Key labels are rendered by the backend in the user's notation, so a notation
// change re-fetches every loaded list (page 1) instead of relabelling rows here.
export async function reloadTrackListsForKeyNotation(ctx) {
  const reloads = [];
  if (ctx.libraryTracksCtl.items.length) reloads.push(resetAndLoadLibraryTracks(ctx, ctx.state.libraryQuery));
  if (ctx.getCurrentPlaylist()) reloads.push(ctx.refreshCurrentPlaylistTracks());
  for (const ctl of [ctx.usbPlaylistTracksCtl, ctx.usbHistoryTracksCtl]) {
    if (ctl.scopeId) reloads.push(ctl.reload());
  }
  await Promise.all(reloads);
}

// Analyze Library: first checks the switched-on folders' files exist and spots
// changes (the backend picks the folders, and says when there are none), then
// analyzes what needs it. The analysis job's own message is the result.
export async function analyzeLibrary(ctx) {
  const { state, emitStatus } = ctx;
  emitStatus(state.librarySources.analyzeScanningStatus);
  await ctx.command("scan_library", { incremental: true });
  await refreshLibrarySources(ctx);
  // Its warnings (the same file in two folders, a folder gone) are already in
  // the Event Log: the backend logged them.
  await resetAndLoadLibraryTracks(ctx, "");
  await ctx.refreshCurrentPlaylistTracks();
  await analyzeTrackIds(ctx, [], { scopeToLibraryFilter: true });
}

// The selection bars' "Reanalyze": explicitly picked tracks are always
// analyzed afresh, replacing what they had (cues are kept). Filling in only
// what's missing is the header's job (Analyze Library / Analyze Missing Tracks).
export async function reanalyzeTracks(ctx, trackIds) {
  const ids = (trackIds || []).filter(Boolean);
  if (!ids.length) return;
  await analyzeTrackIds(ctx, ids, { reanalyze: true });
}

// An imported library's tracks join the library (its chip switched on).
export async function showExternalLibrary(ctx, library) {
  applyLibrarySources(
    ctx,
    await ctx.command("set_external_library_enabled", { library, enabled: true }),
  );
}

// Import `library` (rekordbox master.db or Mixxx): run the backend import,
// turn the library's source chip on, and report the outcome (the backend's
// `statusText`).
export async function importExternalLibrary(ctx, library) {
  const { emitStatus, state } = ctx;
  const spec = EXTERNAL_LIBRARIES[library];

  emitStatus(t(spec.importStartingKey));
  let result;
  try {
    result = await ctx.command(spec.importCommand, { path: state[spec.pathKey] || undefined });
  } catch (err) {
    emitStatus(t(spec.importFailedKey, { error: err?.message || err }));
    return;
  }

  // Show the library's tracks alongside the folder sources, and re-detect it:
  // the backend now reports it as imported, which unlocks its chip.
  await showExternalLibrary(ctx, library);
  await detectExternalLibrary(ctx, library);

  await resetAndLoadLibraryTracks(ctx, "");

  await ctx.refreshCurrentPlaylistTracks();

  // The files it couldn't find are in the Event Log already: the backend logged them.
  emitStatus(result.statusText);
  await resolveImportConflicts(ctx, result.conflicts ? [result.conflicts] : []);
}

// After a rekordbox / Mixxx import: for each library whose tracks differ in
// values the import kept, ask whether to take the library's instead (the
// backend's question and list), and do so on "Use …".
export async function resolveImportConflicts(ctx, conflictsList) {
  let applied = false;
  for (const conflicts of conflictsList || []) {
    if (!conflicts?.trackIds?.length) continue;
    if (!(await ctx.importConflictDialog.open(conflicts))) continue;
    try {
      const data = await ctx.command("apply_external_track_data", {
        library: conflicts.library,
        path: conflicts.path || undefined,
        trackIds: conflicts.trackIds
      });
      applied = true;
      ctx.emitStatus(data.statusText);
    } catch (err) {
      ctx.emitStatus(errorText(err));
    }
  }
  if (!applied) return;
  await resetAndLoadLibraryTracks(ctx, ctx.state.libraryQuery || "");
  await ctx.refreshCurrentPlaylistTracks();
}

// Adds to the backend's analysis job and returns at once: the job's events
// (job_manager.mjs) drive the rows, the progress bar and the final message.
export async function analyzeTrackIds(ctx, trackIds, options = {}) {
  const { state, emitStatus } = ctx;
  if (state.analysisEnginePersistPromise) {
    try {
      await state.analysisEnginePersistPromise;
    } catch {
      // If persistence fails, proceed with current backend setting.
    }
  }
  const ids = Array.isArray(trackIds) ? trackIds.filter(Boolean) : [];
  // With `playlistIds` / `scopeToLibraryFilter` the backend picks the tracks that
  // still need analysis (over the whole playlists / library filter, not just the
  // page the frontend has loaded), so an empty `ids` list is a valid request.
  const playlistIds = Array.isArray(options.playlistIds) ? options.playlistIds.filter(Boolean) : [];
  if (!ids.length && !playlistIds.length && !options.scopeToLibraryFilter) return;

  const submitted = await ctx.command("analyze_new_tracks", {
    trackIds: ids,
    playlistIds,
    scopeToLibraryFilter: !!options.scopeToLibraryFilter,
    // Backend parses + validates the range string (service::analysis).
    bpmRange: String(state.analysisBpmRange || ""),
    bpmEngine: state.bpmEngine,
    keyEngine: state.keyEngine,
    query: String(state.libraryQuery || "").trim(),
    reanalyze: !!options.reanalyze
  });
  // Picked files not in the library yet were added: their library rows
  // replace them, so the analysis's updates find them.
  showTracks(ctx, submitted.tracks, submitted.replaced);
  emitStatus(submitted.message);
}

export async function analyzeSingleTrack(ctx, track) {
  const { state, emitStatus } = ctx;
  const localId = await ctx.resolveLocalTrackIdAsync(track);
  if (!localId) {
    emitStatus(state.librarySources.trackNotInLibraryStatus);
    return;
  }
  await analyzeTrackIds(ctx, [localId]);
}


// Redraw the drawn local rows of `trackId`: its library row and its row in
// the open app playlist (rows are keyed by `localTrackId || id`, as
// `buildTrackTableRow` draws them).
function patchLocalRowsByTrackId(ctx, trackId) {
  const { state, el } = ctx;
  const id = String(trackId || "").trim();
  if (!id) return;
  const selector = `.track-grid-row[data-track-id="${cssEscape(id)}"][data-track-origin="local"]`;
  const views = [
    [el.libraryTableBody, () => state.tracks],
    [el.playlistTracksBody, () => ctx.getCurrentPlaylist()?.tracks || []],
  ];
  for (const [body, tracks] of views) {
    const row = body.querySelector(selector);
    if (!row) continue;
    const track = tracks().find((t) => String(t?.localTrackId || t?.id || "").trim() === id);
    if (!track) continue;
    patchLibraryRowCells(ctx, row, track);
    row.classList.toggle("is-analyzing", state.analyzingTrackIds.has(id));
    const analyzeBtn = row.querySelector("[data-action='analyze-track']");
    if (analyzeBtn) applyAnalyzeButtonState(state, analyzeBtn, id, track.analysisReady);
  }
}

// Patch every already-rendered USB row of `track` inside `container`.
export function patchUsbRowsInContainer(ctx, container, track) {
  const trackId = String(track?.id || "").trim();
  if (!trackId) return false;
  const selector = `.track-grid-row[data-track-origin="usb"][data-track-id="${cssEscape(trackId)}"]`;
  const rows = container?.querySelectorAll?.(selector) || [];
  let patched = false;
  rows.forEach((row) => {
    if (patchLibraryRowCells(ctx, row, track)) patched = true;
  });
  return patched;
}

export function setTrackAnalyzingState(ctx, trackId, active) {
  const { state } = ctx;
  const id = String(trackId || "").trim();
  if (!id) return;
  state.analysisWaitingTrackIds.delete(id);
  if (active) state.analyzingTrackIds.add(id);
  else state.analyzingTrackIds.delete(id);
  patchLocalRowsByTrackId(ctx, id);
}

// The backend's "these wait for their turn" / "no longer": their own button
// is disabled and its tooltip says why. The first event of a track ends it too
// (`setTrackAnalyzingState`).
export function setTracksWaitingState(ctx, trackIds, tooltip, waiting) {
  const { state } = ctx;
  if (waiting) state.analysisWaitingTooltip = tooltip;
  for (const id of trackIds) {
    if (waiting) state.analysisWaitingTrackIds.add(id);
    else state.analysisWaitingTrackIds.delete(id);
    patchLocalRowsByTrackId(ctx, id);
  }
}

// A track's id changed (see `showTrackRow`'s `replaces`): the selection and
// the drawn library row follow it.
function renameTrackRows(ctx, fromId, toId) {
  const { state, el } = ctx;
  if (state.selectedTrackIds.has(fromId)) {
    state.selectedTrackIds.delete(fromId);
    state.selectedTrackIds.add(toId);
  }
  const row = el.libraryTableBody.querySelector(
    `.track-grid-row[data-track-id="${cssEscape(fromId)}"][data-track-origin="local"]`
  );
  if (row) {
    row.dataset.trackId = toId;
    row.querySelectorAll("[data-id]").forEach((node) => {
      if (String(node.dataset.id || "") === fromId) {
        node.dataset.id = toId;
      }
    });
  }
}

// --- analysis_patch.mjs ---

// An analysis piece (job event) on a row while its track is analyzed: a
// field that is absent or null leaves the row's value alone.
export function patchTrackAnalysisFields(ctx, track, payload) {
  if (!track || !payload) return false;
  let changed = false;
  const put = (key, next) => {
    if (track[key] === next) return;
    track[key] = next;
    changed = true;
  };
  const setIfChanged = (key, next) => {
    if (next != null) put(key, next);
  };
  // A reanalysis replaces the BPM / key: clear them as the track starts so the
  // row visibly refills with the fresh values (the track-ready event's row
  // brings the stored ones back if the analysis fails).
  if (payload.trackStarted && payload.reanalysis) {
    put("bpm", null);
    put("bpmSourceText", null);
    put("key", null);
    put("keyDisplay", "");
    put("keyColor", null);
    put("keySourceText", null);
  }
  setIfChanged("bpm", payload.bpm);
  setIfChanged("bpmSourceText", payload.bpmSourceText);
  if (payload.key) {
    put("key", payload.key);
    put("keyDisplay", payload.keyDisplay ?? "");
    put("keyColor", payload.keyColor ?? null);
    setIfChanged("keySourceText", payload.keySourceText);
  }
  setIfChanged("filePath", payload.filePath);
  if (payload.artworkPath) {
    setIfChanged("artworkPath", payload.artworkPath);
    setIfChanged("artworkUrl", appendUrlRevision(ctx.toPlayableUrl(payload.artworkPath) || "", Date.now()));
    setIfChanged("artworkChecked", true);
  }
  setIfChanged("waveformPeaksPath", payload.waveformPeaksPath);
  setIfChanged("durationMs", payload.durationMs);
  const preview = payload.waveformPreview;
  if (preview?.length && String(track.waveformPreview) !== String(preview)) {
    track.waveformPreview = preview;
    changed = true;
  }
  return changed;
}

export function patchLibraryRowCells(ctx, row, track) {
  if (!row || !track) return false;

  const cells = row.querySelectorAll('[role="cell"]');
  if (cells.length < 3) return false;

  const durationTd = row.querySelector(".td-length");
  if (durationTd) {
    durationTd.textContent = formatTrackDuration(track);
  }

  const yearTd = row.querySelector(".td-year");
  if (yearTd) fillYearCell(yearTd, track);

  const bpmTd = row.querySelector(".td-bpm");
  if (bpmTd) fillBpmCell(bpmTd, track);

  const keyTd = row.querySelector(".td-key");
  if (keyTd) fillKeyCell(keyTd, track);

  fillFormatCell(row.querySelector(".td-format"), track);

  const coverTd = row.querySelector(".td-cover");
  if (coverTd) {
    const src = coverUrl(track);
    const img = coverTd.querySelector("img.cover-thumb");
    if (src && img) {
      if (img.getAttribute("src") !== src) img.src = src;
    } else if (src) {
      // Swap only the cover: the play button shares the cell (.cover-play).
      coverTd.querySelector(".cover-thumb")?.replaceWith(coverElement(row.ownerDocument, src));
      attachCoverFallbackHandlers(coverTd);
    } else {
      img?.replaceWith(coverElement(row.ownerDocument, ""));
    }
  }

  const waveformTd = row.querySelector(".td-waveform");
  if (waveformTd) {
    const waveformDiv = waveformTd.querySelector(".waveform");
    if (waveformDiv) {
      const hasRenderableWaveform = trackHasWaveform(track);
      if (hasRenderableWaveform) {
        invalidateWaveformCache(waveformDiv);
        waveformDiv.dataset.peaks = track.waveformPreview.join(",");
        if (!waveformDiv.classList.contains("waveform-canvas")) {
          waveformDiv.classList.add("waveform-canvas");
          waveformDiv.prepend(cloneTemplate(row.ownerDocument, "tplWaveformCanvas"));
        }
        drawWaveformCanvas(waveformDiv);
      } else {
        delete waveformDiv.dataset.peaks;
        invalidateWaveformCache(waveformDiv);
        waveformDiv.classList.remove("waveform-canvas");
        const canvas = waveformDiv.querySelector("canvas");
        if (canvas) canvas.remove();
      }
      const cueButton = waveformTd.querySelector(".waveform-detail-btn");
      if (cueButton) {
        const ready = row.dataset.trackOrigin === "local" ? !!track.analysisReady : undefined;
        setCueButtonState(cueButton, { ready, hasWaveform: hasRenderableWaveform });
      }
    }
  }

  const actionTd = row.querySelector(".td-action");
  if (actionTd) {
    const analyzeBtn = actionTd.querySelector("[data-action='analyze-track']");
    if (analyzeBtn && track.analysisReady) {
      analyzeBtn.textContent = t("ui-common-reanalyze");
      analyzeBtn.dataset.tooltip = t("ui-track-row-reanalyze-tooltip");
    }
  }

  return true;
}

// --- analysis_settings.mjs ---

export const DEFAULT_ANALYSIS_BPM_RANGE = "70-180";

// Format guard for the persisted analysis-BPM-range setting (a corrupt
// localStorage value shouldn't reach the dropdown). The range string is sent
// as-is to `analyze_new_tracks`, which parses and validates it backend-side
// (service::analysis::resolve_analysis_bpm_range); the dropdown's `<option>`
// list in index.html is the source of truth for the offered presets.
export function normalizeAnalysisBpmRange(range) {
  return /^\d{1,3}\s*-\s*\d{1,3}$/.test(String(range || "").trim())
    ? String(range).trim()
    : DEFAULT_ANALYSIS_BPM_RANGE;
}

// --- cover_url.mjs ---

export function appendUrlRevision(url, revision) {
  const normalized = String(url || "").trim();
  if (!normalized) return "";
  if (normalized.startsWith("data:")) return normalized;
  const rev = String(revision || "").trim();
  if (!rev) return normalized;
  const joiner = normalized.includes("?") ? "&" : "?";
  return `${normalized}${joiner}rev=${encodeURIComponent(rev)}`;
}

// A row's cover: the backend sends the image itself (`artworkDataUrl`, USB
// rows) or its file (`artworkPath`, an absolute path), and `normalizeTrack`
// makes that the row's one `artworkUrl`. Empty when the row has none.
export function coverUrl(track) {
  return String(track?.artworkUrl || "");
}

// --- cover_fallback.mjs ---

// A cover that fails to load shows the empty placeholder.
export function attachCoverFallbackHandlers(root) {
  root.querySelectorAll("img.cover-thumb").forEach((img) => {
    if (img.dataset.fallbackBound === "1") return;
    img.dataset.fallbackBound = "1";
    img.addEventListener("error", () => {
      img.replaceWith(coverElement(img.ownerDocument, ""));
    });
  });
}
