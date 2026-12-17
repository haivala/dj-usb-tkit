// UI coordination helpers extracted from main.js.
import { bindLibraryEvents } from "./components/library/events.mjs";
import { bindPlaylistEvents } from "./components/playlist/events.mjs";
import { bindUsbEvents } from "./components/usb/events.mjs";
import { bindSettingsEvents } from "./components/settings/events.mjs";
import { bindEventLogEvents } from "./components/event-log/events.mjs";
import { bindBackupsEvents } from "./components/backups/events.mjs";
import { bindShellEvents } from "./components/shell/events.mjs";
import { bindTrackDetailEvents } from "./components/track-detail/events.mjs";
import { initTooltips } from "./tooltip.mjs";
import { cloneTemplate, renderEmptyState } from "./ui_utils.mjs";
import { t, tCount } from "./ui_texts.mjs";
import { setAddButtonState } from "./components/track-list/track_table.mjs";
import { renderAllSelectionBars, renderSelectionBar } from "./components/track-list/track_selection.mjs";
import { clearManualUpdateCheck } from "./update_check.mjs";
import { createDialogLifecycle } from "./components/shared/dialog_lifecycle.mjs";
import { bindTrackColumnsEvents } from "./components/track-list/track_columns.mjs";
import { bindExportPlaylistColumnsEvents } from "./components/usb/export_playlist_columns.mjs";

// The sidebar's marks for the open view, the selected folder and the active
// playlist, set on the rows as they are: opening a playlist doesn't rebuild
// the list.
export function updateActivePlaylistIndicators(ctx) {
  const { state, el } = ctx;
  el.navPlaylistList.querySelectorAll(".nav-playlist-item[data-playlist-id]").forEach((item) => {
    const id = item.dataset.playlistId;
    item.classList.toggle("active", state.activeTab === id);
    const activeMode = state.currentPlaylistId === id;
    item.classList.toggle("playlist-active-mode", activeMode);
    if (activeMode) item.dataset.tooltip = t("ui-playlist-active-tooltip");
    else delete item.dataset.tooltip;
  });
  el.navPlaylistList.querySelectorAll(".nav-folder-item[data-folder-id]").forEach((item) => {
    item.classList.toggle("active", state.selectedPlaylistFolderId === item.dataset.folderId);
  });
}

export function updateAddToPlaylistButtons(ctx) {
  const { document } = ctx;
  const playlist = ctx.getCurrentPlaylist();
  document.querySelectorAll('[data-action="add-library"], [data-action="add-usb"], [data-action="add-history"]').forEach((btn) => {
    setAddButtonState(btn, playlist);
  });
  // The selection bars' "+ Playlist" needs an active playlist too.
  renderAllSelectionBars(ctx);
}

export function updateModeText(ctx) {
  const { el } = ctx;
  const current = ctx.getCurrentPlaylist();
  el.playlistBadge.className = current ? "playlist-badge active" : "playlist-badge inactive";
  el.badgeLabel.textContent = current ? current.name : t("ui-header-badge-none");
  updateAddToPlaylistButtons(ctx);
  updateActivePlaylistIndicators(ctx);
}

export function updateUsbNameBadge(ctx) {
  const { state, el } = ctx;
  const name = state.usbDeviceName;
  const connected = !!state.usbRoot && !!state.usbRootValid;
  el.usbNameBadgeLabel.textContent =
    name || t(connected ? "ui-header-usb-name-badge-unnamed" : "ui-header-usb-name-badge-not-connected");
  // Clicking the badge names or renames the connected drive.
  const badge = el.usbNameBadge;
  badge.classList.toggle("is-renamable", connected);
  badge.tabIndex = connected ? 0 : -1;
  badge.setAttribute("aria-disabled", connected ? "false" : "true");
  if (connected) {
    badge.dataset.tooltip = t(name ? "ui-header-usb-name-badge-rename-tooltip" : "ui-header-usb-name-badge-name-tooltip");
  } else {
    delete badge.dataset.tooltip;
  }
  // The USB Browser heading shows the same name.
  if (state.usbRoot && state.usbRootValid) ctx.updateUsbRootText(state.usbRoot, true);
}

export function updateSelectionCount(ctx) {
  renderSelectionBar(ctx, "library");
}

export function updateUsbSubNavDisabledState(ctx) {
  const { state, el } = ctx;
  const hasRoot = !!state.usbRoot && !!state.usbRootValid;
  el.navSidebar.querySelectorAll('.nav-sub-item[data-view^="usb-"]').forEach((btn) => {
    btn.classList.toggle("revealed", hasRoot);
  });
  el.backupsRefreshBtn.disabled = !hasRoot;
  el.usbBackupsBtn.disabled = !hasRoot;
}

export function updateUsbEmptyState(ctx) {
  const { state, document } = ctx;
  const container = document.getElementById("usbEmptyState");
  if (!container) return;
  const hasValidRoot = !!state.usbRoot && !!state.usbRootValid;
  const hasRecents = state.usbDevices.length > 0;
  container.replaceChildren();
  if (!hasValidRoot && !hasRecents) {
    renderEmptyState(container, {
      icon: "\u2B58",
      heading: t("ui-usb-empty-heading"),
      actionLabel: t("ui-usb-select-usb-folder"),
      onAction: () => document.getElementById("selectUsbFolderBtn")?.click()
    });
  }
}

export function updateAnalyzeLibraryButtonLabel(ctx) {
  const { state, el } = ctx;
  // Empty until the backend's sources arrive: the page's own label stays.
  const label = state.librarySources.analyzeButtonLabel;
  if (label) el.analyzeLibraryBtn.textContent = label;
}

export function closeSettingsDrawer(ctx) {
  ctx.el.settingsDrawer.classList.add("hidden");
  ctx.el.settingsBackdrop.classList.add("hidden");
  clearManualUpdateCheck(ctx);
}

// `text`: the diagnostics' `healthText`; none before a run.
export function updateUsbHealthDot(ctx, status, text = "") {
  const { el } = ctx;
  const dots = [el.usbHealthDot, el.usbHeaderHealthDot].filter(Boolean);
  if (!dots.length) return;
  const className =
    status === "PASS" ? "health-pass" :
    status === "WARN" ? "health-warn" :
    status === "FAIL" ? "health-fail" :
    null;
  const tooltip = text || t("ui-usb-health-unknown");
  dots.forEach((dot) => {
    dot.classList.remove("health-pass", "health-warn", "health-fail");
    if (className) dot.classList.add(className);
    dot.dataset.tooltip = tooltip;
    dot.setAttribute("aria-label", tooltip);
  });
}

export function syncLibraryOnboardingMode(ctx) {
  const { state, document } = ctx;
  document.body.classList.toggle(
    "library-onboarding",
    state.activeTab === "library" && !state.librarySources.folders.length
  );
}

// The confirm dialog. `open` asks yes/no and resolves a boolean. `openChoice`
// adds a third button and resolves which of the three was picked: "confirm",
// "alt" or "cancel" (Escape and a backdrop click are "cancel" in both).
export function createConfirmDialogController(el) {
  const dialog = createDialogLifecycle(el.confirmOverlay, { cancelValue: "cancel" });

  // `danger`: the confirm button deletes what can't be got back, and looks it.
  function show({ title, message, confirmLabel, altLabel = null, cancelLabel = null, danger = false }) {
    el.confirmTitle.textContent = title || t("ui-common-confirm");
    el.confirmMessage.textContent = message || "";
    el.confirmOkBtn.textContent = confirmLabel || t("ui-common-confirm");
    el.confirmOkBtn.toggleAttribute("data-danger", danger);
    el.confirmAltBtn.hidden = !altLabel;
    el.confirmAltBtn.textContent = altLabel || "";
    el.confirmCancelBtn.textContent = cancelLabel || t("ui-common-cancel");
    return dialog.open(el.confirmOkBtn);
  }

  return {
    isOpen: dialog.isOpen,
    // "confirm", "alt" or "cancel": the button that was clicked.
    choose: (choice) => dialog.close(choice),
    async open(options) {
      return (await show({ ...options, altLabel: null, cancelLabel: null })) === "confirm";
    },
    openChoice(options) {
      return show(options);
    }
  };
}

// The Import Playlists dialog: every importable list, a column per library
// grouped by kind, to tick any number of; each group's heading ticks the whole
// group. Resolves with the ticked items in list order, or null on cancel.
// After a rekordbox / Mixxx import: the backend's question about the tracks
// whose values differ from the library's. Resolves true for "Use …", false
// for Keep (also Escape and the backdrop).
export function createImportConflictDialogController(el, document) {
  const dialog = createDialogLifecycle(el.importConflictOverlay, { cancelValue: false });
  return {
    isOpen: dialog.isOpen,
    close: (useLibrary) => dialog.close(!!useLibrary),
    open(conflicts) {
      el.importConflictTitle.textContent = conflicts.titleText;
      el.importConflictMessage.textContent = conflicts.messageText;
      el.importConflictUseBtn.textContent = conflicts.useLabel;
      el.importConflictList.replaceChildren(...conflicts.rows.map((row) => {
        const item = cloneTemplate(document, "tplImportConflictRow");
        item.querySelector(".add-to-name").textContent = row.nameText;
        item.querySelector(".add-to-note").textContent = row.differsText;
        return item;
      }));
      return dialog.open(el.importConflictKeepBtn);
    }
  };
}

export function createPlaylistImportDialogController(el, document) {
  const dialog = createDialogLifecycle(el.playlistImportOverlay);
  let items = [];

  function populate(columns) {
    items = [];
    let groupCount = 0;
    const sections = [];
    for (const { label, groups } of columns) {
      const rows = [];
      for (const { label: groupLabel, items: groupItems, tree } of groups) {
        if (!groupItems?.length) continue;
        const group = String(groupCount++);
        const heading = cloneTemplate(document, "tplCheckListGroup");
        heading.querySelector(".check-list-group-name").textContent = groupLabel;
        const toggle = heading.querySelector("input");
        toggle.dataset.groupToggle = group;
        toggle.setAttribute("aria-label", t("ui-playlist-import-group-select-all", { group: groupLabel }));
        rows.push(heading);
        const itemRow = (item, depth) => {
          const row = cloneTemplate(document, "tplAddToItem");
          if (depth != null) {
            row.querySelector(".add-to-item").classList.add("list-tree-indent");
            row.querySelector(".add-to-item").style.setProperty("--list-depth", String(depth));
          }
          const box = row.querySelector("input");
          box.value = String(items.length);
          box.dataset.group = group;
          box.dataset.itemId = item.id;
          row.querySelector(".add-to-name").textContent = item.name;
          row.querySelector(".add-to-note").textContent = item.note || "";
          items.push(item);
          return row;
        };
        if (!tree) {
          for (const item of groupItems) rows.push(itemRow(item, null));
          continue;
        }
        // The library's folders: a folder's box ticks its playlists at any depth.
        const byId = new Map(groupItems.map((item) => [item.id, item]));
        for (const entry of tree) {
          if (entry.kind === "folder") {
            const folder = cloneTemplate(document, "tplAddToFolderItem");
            folder.querySelector(".add-to-item").style.setProperty("--list-depth", String(entry.depth));
            folder.querySelector(".add-to-name").textContent = entry.name;
            const box = folder.querySelector("input");
            box.dataset.folderGroup = group;
            box.dataset.playlistIds = JSON.stringify(entry.playlistIds);
            box.setAttribute("aria-label", t("ui-playlist-import-group-select-all", { group: entry.name }));
            rows.push(folder);
            continue;
          }
          const item = byId.get(entry.id);
          if (item) rows.push(itemRow(item, entry.depth));
        }
      }
      if (!rows.length) continue;
      const section = cloneTemplate(document, "tplPlaylistImportColumn");
      section.querySelector(".playlist-import-column-title").textContent = label;
      const list = section.querySelector(".add-to-list");
      list.setAttribute("aria-label", t("ui-playlist-import-column-aria-label", { library: label }));
      list.replaceChildren(...rows);
      sections.push(section);
    }
    el.playlistImportList.replaceChildren(...sections);
    sync();
  }

  function checkedItems() {
    return [...el.playlistImportList.querySelectorAll("input[data-group]:checked")]
      .map((box) => items[Number(box.value)])
      .filter(Boolean);
  }

  function groupBoxes(group) {
    return [...el.playlistImportList.querySelectorAll(`input[data-group="${group}"]`)];
  }

  // The boxes of a folder's playlists (its box's `playlistIds`, at any depth).
  function folderBoxes(toggle) {
    const ids = new Set(JSON.parse(toggle.dataset.playlistIds || "[]"));
    return groupBoxes(toggle.dataset.folderGroup).filter((box) => ids.has(box.dataset.itemId));
  }

  /// Each group heading's and folder's box is ticked when all its lists are,
  /// half-ticked when some are. The Import button counts the ticked lists.
  function sync() {
    const toggles = [
      ...[...el.playlistImportList.querySelectorAll("input[data-group-toggle]")]
        .map((toggle) => [toggle, groupBoxes(toggle.dataset.groupToggle)]),
      ...[...el.playlistImportList.querySelectorAll("input[data-folder-group]")]
        .map((toggle) => [toggle, folderBoxes(toggle)])
    ];
    for (const [toggle, boxes] of toggles) {
      const ticked = boxes.filter((box) => box.checked).length;
      toggle.checked = ticked > 0 && ticked === boxes.length;
      toggle.indeterminate = ticked > 0 && ticked < boxes.length;
    }
    const chosen = checkedItems();
    el.playlistImportOkBtn.disabled = chosen.length === 0;
    el.playlistImportOkBtn.textContent = chosen.length > 1
      ? tCount("ui-playlist-import-ok-count", chosen.length)
      : t("ui-common-import");
  }

  return {
    // A ticked or unticked box: a group heading's sets every list in its
    // group, a folder's every playlist in it.
    changed(target) {
      const group = target?.dataset?.groupToggle;
      const boxes = group != null
        ? groupBoxes(group)
        : target?.dataset?.folderGroup != null ? folderBoxes(target) : [];
      for (const box of boxes) box.checked = target.checked;
      sync();
    },
    isOpen: dialog.isOpen,
    close(confirmed) {
      if (!dialog.isOpen()) return;
      const chosen = confirmed ? checkedItems() : [];
      dialog.close(chosen.length ? chosen : null);
    },
    /// One of the dialog's M3U rows: the pick command name it resolves with.
    chooseM3u(pick) {
      if (!dialog.isOpen()) return;
      dialog.close({ m3u: pick });
    },
    open({ columns = [] } = {}) {
      dialog.close();
      populate(columns);
      // A library without lists leaves the columns empty: focus falls to the
      // M3U rows.
      return dialog.open(
        el.playlistImportList.querySelector("input") || el.playlistImportM3uFilesBtn
      );
    }
  };
}

export function createTracklistExportDialogController(el) {
  const dialog = createDialogLifecycle(el.tracklistExportOverlay);

  function syncPlacementVisibility() {
    const enabled = !!el.tracklistExportTimesToggle.checked;
    el.tracklistExportPlacementRow.classList.toggle("hidden", !enabled);
  }

  function populateStartTrackOptions(startTracks) {
    const select = el.tracklistExportStartTrack;
    select.textContent = "";
    startTracks.forEach((label, index) => {
      select.add(new select.ownerDocument.defaultView.Option(label, String(index)));
    });
    select.value = "0";
  }

  return {
    isOpen: dialog.isOpen,
    close: (result) => dialog.close(result || null),
    open({ startTracks = [], defaultTimesEnabled = true, defaultPlacement = "before" } = {}) {
      dialog.close();
      populateStartTrackOptions(startTracks);
      el.tracklistExportTimesToggle.checked = defaultTimesEnabled;
      el.tracklistExportPlacement.value = defaultPlacement;
      syncPlacementVisibility();
      return dialog.open(el.tracklistExportOkBtn);
    },
    syncPlacementVisibility
  };
}

export function bindEvents(ctx) {
  const { el } = ctx;

  el.progressDismiss.addEventListener("click", ctx.dismissProgress);
  el.progressPauseBtn.addEventListener("click", ctx.toggleAnalysisPause);
  el.progressCancelAnalysisBtn.addEventListener("click", ctx.cancelAnalysis);
  el.progressCancelTranscodeBtn.addEventListener("click", ctx.cancelTranscode);

  ctx.initActionBlocks();
  initTooltips(ctx);
  bindShellEvents(ctx);
  bindSettingsEvents(ctx);
  bindEventLogEvents(ctx);
  bindBackupsEvents(ctx);
  bindLibraryEvents(ctx);
  bindUsbEvents(ctx);
  bindPlaylistEvents(ctx);
  bindTrackDetailEvents(ctx);
  bindTrackColumnsEvents(ctx);
  bindExportPlaylistColumnsEvents(ctx);
}
