import { settleUsbOrderEditBeforeLeaving } from "./components/usb/order_edit.mjs";
import { STATIC_TABS } from "./app_state.mjs";
import { loadUiTexts, t } from "./ui_texts.mjs";
import { createThemeManager, createAccentManager, createAppearanceManager } from "./components/settings/actions.mjs";
import { usesEssentia } from "./components/settings/events.mjs";
import { refreshUpdateCheck, UPDATE_RECHECK_INTERVAL_MS } from "./update_check.mjs";
import { applySidebarWidth, clampSidebarWidth } from "./components/shell/actions.mjs";
import { DEFAULT_ANALYSIS_BPM_RANGE, normalizeAnalysisBpmRange, STORAGE_KEY_ANALYSIS_BPM_RANGE, STORAGE_KEY_BACKUP_RETENTION_COUNT, STORAGE_KEY_BPM_ENGINE, STORAGE_KEY_CUE_BEATGRID_LEVEL, STORAGE_KEY_CUE_FOLLOW_GRID, STORAGE_KEY_CUE_METRONOME_MIX, STORAGE_KEY_CUE_QUANTIZE, STORAGE_KEY_CUE_START_ON_FIRST_BEAT, STORAGE_KEY_EXPORT_BACKUP, STORAGE_KEY_EXPORT_PRUNE_STALE, STORAGE_KEY_HELP_SEEN, STORAGE_KEY_KEY_ENGINE, STORAGE_KEY_KEY_NOTATION, STORAGE_KEY_SIDEBAR_COLLAPSED, STORAGE_KEY_SIDEBAR_WIDTH } from "./settings_keys.mjs";
import { errorText, setChoiceValue } from "./ui_utils.mjs";
import { reloadChangedListing } from "./components/playback/actions.mjs";
import { readStartupSnapshot, applyStartupSnapshot, createStartupSnapshotRecorder } from "./startup_cache.mjs";

async function hydrateAppVersionLabel(ctx) {
  const { el, tauriIsTauri, tauriGetVersion } = ctx;
  let version = t("ui-settings-version-not-set");
  if (tauriIsTauri()) {
    try {
      version = await tauriGetVersion();
    } catch (_) {
      // Keep fallback in browser/test mode.
    }
  }
  el.settingsVersionText.textContent = t("ui-settings-version", { version });
}

function checkForUpdate(ctx) {
  if (!ctx.isTauriRuntime()) return;
  refreshUpdateCheck(ctx);
  setInterval(() => refreshUpdateCheck(ctx), UPDATE_RECHECK_INTERVAL_MS);
}

function restoreStoredUiPrefs(ctx) {
  const { state, el, localStorage } = ctx;

  try {
    const stored = localStorage.getItem(STORAGE_KEY_EXPORT_PRUNE_STALE);
    state.exportPruneStale = stored === null ? true : stored === "1";
  } catch {
    state.exportPruneStale = true;
  }
  el.exportSyncModeMirror.checked = !!state.exportPruneStale;
  el.exportSyncModeAdditive.checked = !state.exportPruneStale;

  try {
    const stored = localStorage.getItem(STORAGE_KEY_EXPORT_BACKUP);
    state.exportBackup = stored === null ? true : stored === "1";
  } catch {
    state.exportBackup = true;
  }
  el.exportBackupCheckbox.checked = !!state.exportBackup;

  try {
    const stored = localStorage.getItem(STORAGE_KEY_BACKUP_RETENTION_COUNT);
    const parsed = stored === null ? NaN : Number.parseInt(stored, 10);
    state.backupRetentionCount = Number.isFinite(parsed) && parsed >= 1 ? parsed : 10;
  } catch {
    state.backupRetentionCount = 10;
  }
  el.backupRetentionCountInput.value = String(state.backupRetentionCount);

  try {
    const stored = localStorage.getItem(STORAGE_KEY_ANALYSIS_BPM_RANGE);
    state.analysisBpmRange = normalizeAnalysisBpmRange(stored || DEFAULT_ANALYSIS_BPM_RANGE);
  } catch {
    state.analysisBpmRange = DEFAULT_ANALYSIS_BPM_RANGE;
  }
  el.analysisBpmRangeSelect.value = state.analysisBpmRange;

  for (const [stateKey, storageKey, group] of [
    ["bpmEngine", STORAGE_KEY_BPM_ENGINE, el.bpmEngineChoice],
    ["keyEngine", STORAGE_KEY_KEY_ENGINE, el.keyEngineChoice]
  ]) {
    try {
      state[stateKey] = localStorage.getItem(storageKey) === "essentia" ? "essentia" : "stratum";
    } catch {
      state[stateKey] = "stratum";
    }
    setChoiceValue(group, state[stateKey]);
  }

  // Display only: the backend renders key labels in this notation.
  try {
    const storedNotation = localStorage.getItem(STORAGE_KEY_KEY_NOTATION);
    state.keyNotation = storedNotation === "camelot" ? "camelot" : "classic";
  } catch {
    state.keyNotation = "classic";
  }
  setChoiceValue(el.keyNotationChoice, state.keyNotation);
  el.essentiaInstallRow.classList.toggle("hidden", !usesEssentia(state));

  try {
    state.cueStartOnFirstBeat =
      localStorage.getItem(STORAGE_KEY_CUE_START_ON_FIRST_BEAT) === "1";
  } catch {
    state.cueStartOnFirstBeat = false;
  }

  try {
    state.cueQuantize =
      localStorage.getItem(STORAGE_KEY_CUE_QUANTIZE) !== "0";
  } catch {
    state.cueQuantize = true;
  }

  try {
    state.cueFollowGrid =
      localStorage.getItem(STORAGE_KEY_CUE_FOLLOW_GRID) === "1";
  } catch {
    state.cueFollowGrid = false;
  }

  state.cueBeatgridLevel = 35;
  try {
    const raw = localStorage.getItem(STORAGE_KEY_CUE_BEATGRID_LEVEL);
    const level = raw == null || raw === "" ? NaN : Number(raw);
    if (Number.isFinite(level)) state.cueBeatgridLevel = Math.max(0, Math.min(100, Math.round(level)));
  } catch {
    // keep the default
  }

  state.cueMetronomeMix = 50;
  try {
    const raw = localStorage.getItem(STORAGE_KEY_CUE_METRONOME_MIX);
    const mix = raw == null || raw === "" ? NaN : Number(raw);
    if (Number.isFinite(mix)) state.cueMetronomeMix = Math.max(0, Math.min(100, Math.round(mix)));
  } catch {
    // keep the default
  }

  try {
    state.sidebarCollapsed = localStorage.getItem(STORAGE_KEY_SIDEBAR_COLLAPSED) === "1";
  } catch {
    state.sidebarCollapsed = false;
  }

  try {
    state.sidebarWidth = clampSidebarWidth(localStorage.getItem(STORAGE_KEY_SIDEBAR_WIDTH));
  } catch {
    state.sidebarWidth = clampSidebarWidth(null);
  }
}

function applySidebarCollapsedUi(ctx) {
  const { state, el, document } = ctx;
  applySidebarWidth(document, state.sidebarWidth);
  if (state.sidebarCollapsed) {
    el.navSidebar.classList.add("collapsed");
    el.sidebarExpandBtn.classList.add("visible");
  }
  document.body.classList.toggle("sidebar-collapsed", !!state.sidebarCollapsed);
}

function showHelpOnFirstVisit(ctx) {
  const { el, localStorage } = ctx;
  try {
    if (!localStorage.getItem(STORAGE_KEY_HELP_SEEN)) {
      el.helpOverlay.classList.remove("hidden");
    }
  } catch {}
}

// One-time upgrades of data older versions wrote (backend `migrations.rs`).
// The backend runs them as a progress-bar job, or returns at once when
// nothing is pending; a failure only gets logged, and they run again next
// launch.
async function runDataMigrations(ctx) {
  try {
    return await ctx.command("run_data_migrations");
  } catch (error) {
    ctx.pushEventLog({
      level: "warn",
      source: "startup",
      message: errorText(error)
    });
    return null;
  }
}

// Sources starts folded (index.html) and opens once the start is done: the
// window shown and the library drawn. Opened earlier, in the hidden window,
// its row keeps a height that doesn't fit its chips.
function openSourceBar(ctx) {
  // This happens just after the native window becomes visible. Animating the
  // accordion's height at that point makes the search and selection toolbar
  // below it bounce while the first frame is being composited.
  const { sourceBar } = ctx.el;
  sourceBar.classList.add("skip-transition");
  ctx.requestAnimationFrameFn(() => {
    sourceBar.classList.remove("collapsed");
    ctx.requestAnimationFrameFn(() => sourceBar.classList.remove("skip-transition"));
  });
}

// The start is over: a listing change that arrived during it is read now.
function endStartupPhase(ctx) {
  const { state } = ctx;
  state.startupPhase = false;
  if (state.listingChangedDuringStartup) {
    state.listingChangedDuringStartup = false;
    reloadChangedListing(ctx);
  }
}

function runDeferredInitialLoad(ctx) {
  const { state } = ctx;
  (ctx.setTimeoutFn || setTimeout)(() => {
    const texts = {
      working: t("ui-startup-progress"),
      done: t("ui-startup-progress-done"),
      failed: t("ui-startup-progress-failed")
    };
    ctx.withProgress(texts, async (progress) => {
      // The last start's picture first: the sidebar and the library rows are
      // on screen at once. The reads below replace it with the backend's
      // answers; `state.startupPhase` holds a listing change until they're in.
      const snapshot = readStartupSnapshot(ctx);
      const warmed = snapshot && applyStartupSnapshot(ctx, snapshot);
      if (!warmed) ctx.libraryTracksCtl.showLoading();
      progress(10, t("ui-common-loading-playlists"));
      await ctx.loadPlaylists();
      // The playlists are in and the library's reads follow: the shell is
      // interactive here. The startup baseline (`tests/e2e/perf.spec.mjs`)
      // reads this mark.
      globalThis.__perfMark?.("shell");
      // The library's folders and their switches: they draw the chips and let
      // the folders into the asset scope. The folders start from the tracks
      // the library holds and are walked in the background (a `listing`
      // job); files not in the library yet have their tags read, which takes
      // a while on a slow disk.
      progress(35, t("ui-startup-progress"));
      await ctx.refreshLibrarySources();
      progress(70, t("ui-common-loading-tracks"));
      await ctx.resetAndLoadLibraryTracks("");
      ctx.startupSnapshotRecorder?.flushNow();

      if (state.playlists.length > 0) {
        const hasCurrent = state.playlists.some((playlist) => playlist.id === state.currentPlaylistId);
        if (!hasCurrent) {
          // Default the selection to the top sidebar playlist (matches the
          // post-delete fallback in components/playlist/actions.mjs).
          state.currentPlaylistId = state.playlists[0].id;
        }
      }
      ctx.updateModeText();
      ctx.updateSelectionCount();
      ctx.usbPlaylistTracksCtl.clear();
      ctx.renderWaveformsIn(ctx.document);
    }).then(() => {
      endStartupPhase(ctx);
      openSourceBar(ctx);
      return runDataMigrations(ctx);
    }).catch((error) => {
      endStartupPhase(ctx);
      openSourceBar(ctx);
      ctx.logError(error);
      ctx.emitStatus(t("ui-startup-init-failed", { error: error.message }));
    });
  }, 0);
}

export async function initApp(ctx) {
  const { state, invoke, pushEventLog } = ctx;

  // Before anything renders: the page's text is the backend's. The window stays hidden
  // (tauri.conf.json `visible: false`) until `show_window` below.
  if (!(await loadUiTexts(ctx))) return;
  ctx.logToFile({ source: "startup", message: "App init started" });
  await ctx.hydrateLocalStorageFromFrontendSettingsDb();
  const themeManager = createThemeManager(ctx);
  const accentManager = createAccentManager(ctx, themeManager);
  themeManager.setAccentManager(accentManager);
  themeManager.init();
  accentManager.init();
  createAppearanceManager(ctx, themeManager).init();
  checkForUpdate(ctx);
  await ctx.setupConsoleFileLogging();
  ctx.logInfo("Frontend console bridge initialized");
  ctx.setupRuntimeErrorLogging();
  ctx.logToFile({ source: "startup", message: "Console/event logging ready" });

  ctx.setProgress(false, 0, t("ui-common-idle"));
  // Independent of each other, so asked for together; each catches its own
  // failure. The library's sources come after the window shows
  // (runDeferredInitialLoad): reading the folders can take long.
  await Promise.all([
    hydrateAppVersionLabel(ctx),
    ctx.loadUsbDevices(),
    ctx.detectExternalLibrary("rekordbox"),
    ctx.detectExternalLibrary("mixxx"),
  ]);
  // Snapshot which external libraries were detected at startup; the Export
  // playlists page's count columns follow this for the whole session.
  state.exportPlaylistLibraries = {
    rekordbox: !!state.externalRekordboxDbPath,
    mixxx: !!state.externalMixxxDbPath,
  };
  ctx.applyExportPlaylistColumns(state.exportPlaylistColumns);
  ctx.loadUsbRootFromStorage();

  restoreStoredUiPrefs(ctx);
  applySidebarCollapsedUi(ctx);
  ctx.bindEvents();
  await ctx.switchView("library");
  ctx.logToFile({ source: "startup", message: "Initial view ready" });

  showHelpOnFirstVisit(ctx);
  invoke("show_window").catch(() => {});

  try {
    await ctx.registerBackendJobEvents();
    await ctx.registerUsbAutoconnectEvents();
    try {
      const startupLogs = await invoke("get_backend_log_buffer");
      for (const item of startupLogs) handleBackendLogEvent(ctx, item);
    } catch {}
    ctx.logToFile({ source: "startup", message: "Backend event listeners registered" });
  } catch (error) {
    ctx.logError("Backend event listener registration failed:", error);
    pushEventLog({
      level: "warn",
      source: "startup",
      message: `Backend event listeners unavailable: ${errorText(error)}`
    });
  }

  ctx.startupSnapshotRecorder = createStartupSnapshotRecorder(ctx);
  runDeferredInitialLoad(ctx);
}

// An analysis debug line for the log file: `message` and its `meta` object.
export function debugFrontendLog(ctx, message, meta) {
  ctx.logToFile({ source: "analysis-ui", message: `${message} ${JSON.stringify(meta)}` });
}

// The desktop app already wrote the entry to the session log file, in English.
export function handleBackendLogEvent(ctx, payload) {
  if (!payload || typeof payload !== "object") return;
  ctx.storeEventLogEntry({
    level: payload.level,
    source: payload.source || "backend",
    code: payload.code,
    message: payload.message,
    inLogFile: true
  });
}

export async function switchView(ctx, viewId) {
  const { state, el, document } = ctx;

  const viewChanged = viewId !== state.activeTab;
  // Leaving the USB Playlists page with an order edit on: it's saved,
  // discarded or kept (staying here).
  if (viewChanged && !(await settleUsbOrderEditBeforeLeaving(ctx))) return;
  if (viewChanged) {
    await ctx.stopPlaybackIfActive();
    try {
      await ctx.commitActivePlaylistSort(state.activeTab);
    } catch (err) {
      console.error(err);
      ctx.emitStatus(errorText(err));
    }
  }
  if (viewChanged && viewId === "event-log") state.eventLogReturnView = state.activeTab;
  state.activeTab = viewId;

  // Backups opens from the USB page, so the USB entry stays highlighted.
  const navViewId = viewId === "backups" ? "usb" : viewId;
  el.navSidebar.querySelectorAll(".nav-item[data-view]").forEach((btn) => {
    const active = btn.dataset.view === navViewId;
    btn.classList.toggle("active", active);
    if (active) btn.setAttribute("aria-current", "true");
    else btn.removeAttribute("aria-current");
  });

  el.eventLogBtn.classList.toggle("active", viewId === "event-log");
  ctx.renderEventLogBadge();

  state.selectedPlaylistFolderId = null;
  ctx.updateActivePlaylistIndicators();

  const isPlaylist = !STATIC_TABS.includes(viewId);
  const panelKey = isPlaylist ? "playlist" : viewId;

  Object.entries(el.panels).forEach(([name, panel]) => {
    const active = name === panelKey;
    panel.classList.toggle("active", active);
    panel.setAttribute("aria-hidden", String(!active));
  });
  ctx.syncLibraryOnboardingMode();

  if (isPlaylist) {
    const selectedPlaylist = state.playlists.find((p) => p.id === viewId);
    if (selectedPlaylist) {
      state.currentPlaylistId = selectedPlaylist.id;
      ctx.updateModeText();
      ctx.populatePlaylistPanel(selectedPlaylist);
      await ctx.refreshCurrentPlaylistTracks();
    }
  } else if (viewId === "event-log") {
    ctx.clearEventLogBadge();
    ctx.renderEventLog();
  } else if (viewId === "backups") {
    await ctx.renderBackups();
  } else if (viewId === "usb-playlists" || viewId === "usb-history") {
    ctx.ensureUsbListLoaded(viewId, { viewChanged });
  } else if (viewId === "export-playlists") {
    await ctx.openExportPlaylistsPage();
  } else if (viewId === "usb-player-menu") {
    ctx.renderUsbPlayerMenuEditor();
    ctx.renderUsbBackgroundColor();
    await ctx.loadUsbPlayerMenuConfig();
    await ctx.loadUsbBackgroundColor();
  }

  // refreshCurrentPlaylistTracks() already renders and draws waveforms for
  // the (already-visible) playlist panel, so redrawing here would just
  // repeat that work. Other views' content isn't necessarily re-rendered on
  // switch, so they still need this to redraw canvases that may have been
  // sized while hidden.
  if (!isPlaylist) {
    ctx.requestAnimationFrameFn(() => {
      const activePanel = document.querySelector(".panel.active");
      ctx.renderWaveformsIn(activePanel || document);
    });
  }
}
