import { openExternalUrl, cloneTemplate, errorText, setChoiceValue } from "../../ui_utils.mjs";
import { refreshUpdateCheck } from "../../update_check.mjs";
import { t, uiLanguage, uiLanguageChoice, uiLanguages } from "../../ui_texts.mjs";
import { FRONTEND_DB_KEY_ANALYSIS_BPM_RANGE, FRONTEND_DB_KEY_BACKUP_RETENTION_COUNT, FRONTEND_DB_KEY_BPM_ENGINE, FRONTEND_DB_KEY_EXPORT_BACKUP, FRONTEND_DB_KEY_HELP_SEEN, FRONTEND_DB_KEY_KEY_ENGINE, FRONTEND_DB_KEY_KEY_NOTATION, normalizeAnalysisBpmRange, STORAGE_KEY_ANALYSIS_BPM_RANGE, STORAGE_KEY_BACKUP_RETENTION_COUNT, STORAGE_KEY_BPM_ENGINE, STORAGE_KEY_EXPORT_BACKUP, STORAGE_KEY_EXPORT_PRUNE_STALE, STORAGE_KEY_HELP_SEEN, STORAGE_KEY_KEY_ENGINE, STORAGE_KEY_KEY_NOTATION } from "../../settings_keys.mjs";

const NODE_JS_URL = "https://nodejs.org/";
const WEBSITE_URL = "https://chiph.art/en/projects/dj-usb-tkit?utm_source=djtkit&utm_medium=app&utm_campaign=sidebar";
const SUPPORT_URL = "https://chiph.art/en/dj-usb-tkit/support?utm_source=djtkit&utm_medium=app&utm_campaign=support";

// The BPM and key engine choices: which state key each sets, where it's saved
// and what it says when changed.
const ENGINE_SETTINGS = [
  { group: "bpmEngineChoice", stateKey: "bpmEngine", storageKey: STORAGE_KEY_BPM_ENGINE, dbKey: FRONTEND_DB_KEY_BPM_ENGINE, saved: "ui-settings-bpm-engine-saved", changed: "ui-settings-bpm-engine-changed" },
  { group: "keyEngineChoice", stateKey: "keyEngine", storageKey: STORAGE_KEY_KEY_ENGINE, dbKey: FRONTEND_DB_KEY_KEY_ENGINE, saved: "ui-settings-key-engine-saved", changed: "ui-settings-key-engine-changed" }
];

/// Whether either the BPM or the key is detected with Essentia.
export function usesEssentia(state) {
  return state.bpmEngine === "essentia" || state.keyEngine === "essentia";
}

function renderEssentiaInstallRow(ctx) {
  const { state, el } = ctx;

  const show = usesEssentia(state);
  el.essentiaInstallRow.classList.toggle("hidden", !show);
  if (!show) return;

  const { nodeAvailable, essentiaInstalled, essentiaDownloading, essentiaDownloadError } = state;

  // Node status line
  if (!nodeAvailable) {
    const missing = cloneTemplate(el.essentiaNodeStatus.ownerDocument, "tplEssentiaNodeMissing");
    missing.querySelector(".essentia-node-link")
      .addEventListener("click", (e) => { e.preventDefault(); openExternalUrl(ctx.window, NODE_JS_URL); });
    el.essentiaNodeStatus.replaceChildren(...missing.childNodes);
  } else if (essentiaInstalled) {
    el.essentiaNodeStatus.textContent = t("ui-settings-essentia-ready");
    el.essentiaNodeStatus.classList.add("essentia-ready");
    el.essentiaNodeStatus.classList.remove("essentia-warn");
  } else if (essentiaDownloading) {
    el.essentiaNodeStatus.textContent = t("ui-settings-essentia-downloading");
    el.essentiaNodeStatus.classList.remove("essentia-ready", "essentia-warn");
  } else if (essentiaDownloadError) {
    el.essentiaNodeStatus.textContent = t("ui-settings-essentia-download-failed", { error: essentiaDownloadError });
    el.essentiaNodeStatus.classList.add("essentia-warn");
    el.essentiaNodeStatus.classList.remove("essentia-ready");
  } else {
    el.essentiaNodeStatus.textContent = t("ui-settings-essentia-not-installed");
    el.essentiaNodeStatus.classList.remove("essentia-ready", "essentia-warn");
  }

  // Button visibility
  el.essentiaDownloadBtn.classList.toggle("hidden", essentiaDownloading || essentiaInstalled);
  el.essentiaCancelBtn.classList.toggle("hidden", !essentiaDownloading);
  el.essentiaRemoveBtn.classList.toggle("hidden", !essentiaInstalled);
}

export function bindSettingsEvents(ctx) {
  const {
    state,
    el,
    document,
    window,
    persistSetting,
    emitStatus,
    setProgress,
    progressBarBusy,
    command,
    getTauriEventListen,
    pushEventLog,
    closeSettingsDrawer,
    updatePlaylistExportButtons,
    getCurrentPlaylist,
    renderCurrentPlaylistTracksFromState,
    reloadTrackListsForKeyNotation
  } = ctx;

  // Analysis reads its engines and BPM range from the saved settings, so an
  // analysis started right after a change waits for the change to be saved
  // (`analyzeTrackIds`).
  function persistAnalysisSetting(storageKey, dbKey, value) {
    const saved = Promise.resolve(persistSetting(storageKey, dbKey, value)).catch(() => {});
    const pending = Promise.all([state.analysisSettingsPersistPromise, saved]);
    state.analysisSettingsPersistPromise = pending;
    pending.finally(() => {
      if (state.analysisSettingsPersistPromise === pending) {
        state.analysisSettingsPersistPromise = null;
      }
    });
  }
  el.settingsBtn.addEventListener("click", () => {
    el.settingsDrawer.classList.remove("hidden");
    el.settingsBackdrop.classList.remove("hidden");
    loadTranscodeFolder(ctx).catch(catchTranscodeFolderError);
  });
  const catchTranscodeFolderError = (err) => ctx.emitStatus(errorText(err));
  el.transcodeFolderChangeBtn.addEventListener("click", () => {
    (async () => {
      const picked = await ctx.invoke("pick_transcode_folder");
      if (!picked) return;
      renderTranscodeFolder(el, await ctx.command("set_transcode_folder", { path: picked }));
    })().catch(catchTranscodeFolderError);
  });
  el.transcodeFolderResetBtn.addEventListener("click", () => {
    ctx.command("set_transcode_folder", { path: null })
      .then((folder) => renderTranscodeFolder(el, folder))
      .catch(catchTranscodeFolderError);
  });
  el.settingsCloseBtn.addEventListener("click", closeSettingsDrawer);
  el.settingsUpdateCheckBtn.addEventListener("click", () => {
    refreshUpdateCheck(ctx, { manual: true });
  });
  el.settingsBackdrop.addEventListener("click", closeSettingsDrawer);

  el.helpBtn.addEventListener("click", () => {
    el.helpOverlay.classList.remove("hidden");
  });
  el.helpCloseBtn.addEventListener("click", () => {
    el.helpOverlay.classList.add("hidden");
    persistSetting(STORAGE_KEY_HELP_SEEN, FRONTEND_DB_KEY_HELP_SEEN, "1");
  });
  el.helpOverlay.addEventListener("click", (event) => {
    if (event.target === el.helpOverlay) {
      el.helpOverlay.classList.add("hidden");
      persistSetting(STORAGE_KEY_HELP_SEEN, FRONTEND_DB_KEY_HELP_SEEN, "1");
    }
  });

  document.getElementById("websiteBtn")?.addEventListener("click", () => {
    openExternalUrl(window, WEBSITE_URL);
  });

  document.getElementById("donateBtn")?.addEventListener("click", () => {
    openExternalUrl(window, SUPPORT_URL);
  });

  document.querySelectorAll(".help-donate-link").forEach((link) => {
    link.addEventListener("click", (e) => {
      e.preventDefault();
      openExternalUrl(window, e.currentTarget.dataset.externalUrl);
    });
  });

  el.exportSyncModeGroup.addEventListener("change", async (event) => {
    const mode = String(event?.target?.value || "").toLowerCase();
    const pruneStale = mode !== "additive";
    const openPlaylist = getCurrentPlaylist();
    // The open playlist's column sort: the backend saves it as its order first
    // when the new mode would lock that order.
    const sort = openPlaylist ? ctx.tableSortState.playlistTracksBody : null;

    let data;
    try {
      data = await command("set_export_sync_mode", {
        pruneStale,
        playlistId: openPlaylist?.id || null,
        sort: sort?.key ? { sortBy: sort.key, sortDir: sort.dir || "asc" } : null
      });
    } catch (err) {
      // Not saved: the choice shows the mode still in use.
      const kept = state.exportPruneStale ? "mirror" : "additive";
      const input = el.exportSyncModeGroup.querySelector(`input[value="${kept}"]`);
      if (input) input.checked = true;
      emitStatus(errorText(err));
      return;
    }

    state.exportPruneStale = data.pruneStale;
    try {
      ctx.localStorage.setItem(STORAGE_KEY_EXPORT_PRUNE_STALE, data.pruneStale ? "1" : "0");
    } catch {}
    // A locked order takes no sort any more: it was saved first, or the
    // status line says it couldn't be.
    if (data.locked) ctx.clearPlaylistTrackSort();
    ctx.applyPlaylistsState(data);
    if (openPlaylist) {
      try {
        await renderCurrentPlaylistTracksFromState();
      } catch (err) {
        console.error(err);
      }
    }
    updatePlaylistExportButtons();
    emitStatus(data.statusText);
  });

  el.exportBackupCheckbox.addEventListener("change", (event) => {
    state.exportBackup = !!event?.target?.checked;
    persistSetting(
      STORAGE_KEY_EXPORT_BACKUP,
      FRONTEND_DB_KEY_EXPORT_BACKUP,
      state.exportBackup ? "1" : "0"
    );
    emitStatus(t(state.exportBackup ? "ui-settings-export-backup-enabled" : "ui-settings-export-backup-disabled"));
  });

  el.backupRetentionCountInput.addEventListener("change", (event) => {
    const parsed = Number.parseInt(event?.target?.value, 10);
    const count = Number.isFinite(parsed) && parsed >= 1 ? Math.min(parsed, 999) : 10;
    state.backupRetentionCount = count;
    if (el.backupRetentionCountInput.value !== String(count)) {
      el.backupRetentionCountInput.value = String(count);
    }
    persistSetting(STORAGE_KEY_BACKUP_RETENTION_COUNT, FRONTEND_DB_KEY_BACKUP_RETENTION_COUNT, String(count));
    emitStatus(t("ui-settings-backup-retention-saved", { value: count }));
  });

  el.analysisBpmRangeSelect.addEventListener("change", (event) => {
    const selected = normalizeAnalysisBpmRange(event?.target?.value);
    state.analysisBpmRange = selected;
    if (el.analysisBpmRangeSelect.value !== selected) {
      el.analysisBpmRangeSelect.value = selected;
    }
    persistAnalysisSetting(STORAGE_KEY_ANALYSIS_BPM_RANGE, FRONTEND_DB_KEY_ANALYSIS_BPM_RANGE, selected);
    emitStatus(t("ui-settings-bpm-range-saved", { range: selected }));
  });

  // A language list, in Settings and in Quick Start (which a first run opens): the language
  // every text is in, shown only when there's one to choose. A change reloads the window, so
  // everything is read again in it; the backend refuses it while any job runs, which a
  // reload would lose.
  function bindLanguageSelect(row, select) {
    row.hidden = !uiLanguageChoice();
    select.replaceChildren(...uiLanguages().map(({ code, name }) => {
      const option = cloneTemplate(ctx.document, "tplLanguageOption");
      option.value = code;
      option.textContent = name;
      return option;
    }));
    select.value = uiLanguage();
    select.addEventListener("change", async () => {
      const current = uiLanguage();
      if (select.value === current) return;
      try {
        await ctx.command("set_language", { language: select.value });
      } catch (err) {
        select.value = current;
        emitStatus(errorText(err));
        return;
      }
      // The player is the backend's: it would play on with no control on screen.
      await ctx.stopPlaybackIfActive().catch(() => {});
      ctx.window.location.reload();
    });
  }
  bindLanguageSelect(el.settingsLanguageRow, el.languageSelect);
  bindLanguageSelect(el.helpLanguageRow, el.helpLanguageSelect);

  // Display only -- the backend renders every key label in this notation, so
  // save it first, then re-fetch the loaded track lists.
  el.keyNotationChoice.addEventListener("change", async (event) => {
    const notation = event?.target?.value === "camelot" ? "camelot" : "classic";
    state.keyNotation = notation;
    try {
      await persistSetting(STORAGE_KEY_KEY_NOTATION, FRONTEND_DB_KEY_KEY_NOTATION, notation);
    } catch {
      emitStatus(t("ui-settings-key-notation-failed"));
      return;
    }
    try {
      await reloadTrackListsForKeyNotation();
    } catch (err) {
      console.error(err);
    }
    emitStatus(t("ui-settings-key-notation-saved", { notation: t(notation === "camelot" ? "ui-settings-key-notation-camelot" : "ui-settings-key-notation-classic") }));
  });

  // A running job owns the bar: the download then only reports in its row.
  const showProgress = () => !progressBarBusy();

  for (const setting of ENGINE_SETTINGS) {
    const group = el[setting.group];
    group.addEventListener("change", (event) => {
      const selected = String(event?.target?.value || "stratum").toLowerCase();
      const engine = selected === "essentia" ? "essentia" : "stratum";
      state[setting.stateKey] = engine;
      setChoiceValue(group, engine);
      if (!usesEssentia(state) && state.essentiaDownloading) {
        command("cancel_essentia_download").catch(() => {});
        state.essentiaDownloading = false;
        if (showProgress()) setProgress(false, 0, t("ui-common-idle"));
      }
      persistAnalysisSetting(setting.storageKey, setting.dbKey, engine);
      renderEssentiaInstallRow(ctx);
      const engineLabel = engine === "stratum" ? t("ui-settings-analysis-engine-stratum") : "Essentia";
      emitStatus(t(setting.saved, { engine: engineLabel }));
      if (pushEventLog) {
        pushEventLog({ level: "info", source: "settings", message: t(setting.changed, { engine: engineLabel }) });
      }
    });
  }

  el.essentiaDownloadBtn.addEventListener("click", async () => {
    if (state.essentiaDownloading) return;
    state.essentiaDownloading = true;
    state.essentiaDownloadError = null;
    renderEssentiaInstallRow(ctx);
    setProgress(true, 0, t("ui-settings-essentia-downloading-progress"));
    try {
      await command("download_essentia");
    } catch (err) {
      state.essentiaDownloading = false;
      state.essentiaDownloadError = errorText(err);
      if (showProgress()) setProgress(false, 0, t("ui-common-idle"));
      renderEssentiaInstallRow(ctx);
    }
  });

  el.essentiaCancelBtn.addEventListener("click", () => {
    command("cancel_essentia_download").catch(() => {});
  });

  el.essentiaRemoveBtn.addEventListener("click", async () => {
    try {
      await command("remove_essentia");
      state.essentiaInstalled = false;
      for (const setting of ENGINE_SETTINGS) {
        state[setting.stateKey] = "stratum";
        setChoiceValue(el[setting.group], "stratum");
        persistAnalysisSetting(setting.storageKey, setting.dbKey, "stratum");
      }
      renderEssentiaInstallRow(ctx);
      emitStatus(t("ui-settings-essentia-removed"));
    } catch (err) {
      emitStatus(errorText(err));
    }
  });

  // Listen for download progress events from backend
  if (getTauriEventListen) {
    getTauriEventListen().then((listen) => {
      if (!listen) return;
      listen("essentia_download_progress", (event) => {
        // `EssentiaDownloadProgress`: always a `percent`; `done` or `error` ends it.
        const { payload } = event;
        if (payload.done) {
          state.essentiaInstalled = true;
          state.essentiaDownloading = false;
          state.essentiaDownloadError = null;
          if (showProgress()) setProgress(false, 0, t("ui-common-idle"));
          renderEssentiaInstallRow(ctx);
          emitStatus(t("ui-settings-essentia-installed"));
        } else if (payload.error) {
          state.essentiaDownloading = false;
          state.essentiaDownloadError = payload.error;
          if (showProgress()) setProgress(false, 0, t("ui-common-idle"));
          renderEssentiaInstallRow(ctx);
        } else {
          if (showProgress()) setProgress(true, payload.percent, t("ui-settings-essentia-downloading-progress"));
        }
      }).catch(() => {});
    }).catch(() => {});
  }

  renderEssentiaInstallRow(ctx);
}

// Settings → Transcodes: the backend's folder (the chosen one, or its
// default inside the app data).
async function loadTranscodeFolder(ctx) {
  renderTranscodeFolder(ctx.el, await ctx.command("get_transcode_folder"));
}

function renderTranscodeFolder(el, folder) {
  el.transcodeFolderText.textContent = folder.path;
  el.transcodeFolderDefaultTag.hidden = !folder.isDefault;
  el.transcodeFolderResetBtn.hidden = folder.isDefault;
}
