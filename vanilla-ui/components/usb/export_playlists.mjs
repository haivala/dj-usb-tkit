// The Export playlists page: every app playlist, in the app's order,
// to export to the connected USB as one job, in a table like the track
// lists' (a row per playlist, the select-all box in the header). The backend
// says what each playlist holds, what it is on the stick (and each folder,
// from its playlists) and whether it can be exported (`get_batch_export_overview`); the page keeps only the selection.
// A purge export asks first, with the backend's text of what it deletes
// (`get_playlists_export_space` with `purge`).
// The source switch picks where the rows come from: the app's playlists, or
// a detected library's lists (rekordbox, Mixxx), exported without importing
// them. The backend remembers the choice; a row's id is opaque here.
import { t, tCount } from "../../ui_texts.mjs";
import { cloneTemplate, errorText } from "../../ui_utils.mjs";
import { exportPlaylistsToUsb } from "./actions.mjs";
import {
  applyExportPlaylistColumns,
  effectiveExportPlaylistLayout,
  exportPlaylistLibraryCount,
  exportPlaylistLibraryDuration,
  visibleExportPlaylistColumnIds
} from "./export_playlist_columns.mjs";

function page(ctx) {
  ctx.state.exportPlaylistsPage ??= {
    overview: null, selected: new Set(), spaceSeq: 0, space: null, spaceTimer: null, loading: false, loadSeq: 0,
    sort: null, libraryCounts: { rekordbox: null, mixxx: null }, libraryCountsInFlight: new Set(),
    source: null
  };
  return ctx.state.exportPlaylistsPage;
}

function hasUsb(state) {
  return !!state.usbRoot && !!state.usbRootValid;
}

function selectableRows(overview) {
  return (overview?.rows || []).filter((row) => !row.disabledReason || row.needsAnalysis);
}

function allSelected(ctx) {
  const { overview, selected } = page(ctx);
  const rows = selectableRows(overview);
  return rows.length > 0 && rows.every((row) => selected.has(row.playlistId));
}

// Open the page before waiting for its overview. Refreshes after analysis keep
// the selection; a newly opened page starts with every eligible playlist.
export async function openExportPlaylistsPage(ctx) {
  await loadExportPlaylistsPage(ctx, false);
}

// The source the page shows: the switch's choice, else the backend's
// remembered one (`null` asks for that).
export function exportPlaylistsSource(ctx) {
  return page(ctx).source;
}

// The switch: another source's rows, its selection starting over.
export async function setExportPlaylistsSource(ctx, source) {
  const current = page(ctx);
  if (current.source === source) return;
  current.source = source;
  current.sort = null;
  await loadExportPlaylistsPage(ctx, false);
}

export async function refreshExportPlaylistsPage(ctx) {
  if (!hasUsb(ctx.state) || !page(ctx).overview) return;
  await loadExportPlaylistsPage(ctx, true);
}

async function loadExportPlaylistsPage(ctx, preserveSelection) {
  const { state } = ctx;
  const current = page(ctx);
  const seq = ++current.loadSeq;
  const usbRoot = state.usbRoot;
  const wasSelectable = new Set(selectableRows(current.overview).map((row) => row.playlistId));
  const selected = new Set(current.selected);
  current.overview = null;
  current.selected = new Set();
  current.loading = hasUsb(state);
  clearTimeout(current.spaceTimer);
  ++current.spaceSeq;
  current.space = null;
  renderExportPlaylistsPage(ctx);
  if (!current.loading) return;

  const isCurrent = () => seq === current.loadSeq && usbRoot === state.usbRoot && hasUsb(state);
  try {
    const overview = await ctx.command("get_batch_export_overview", current.source ? { source: current.source } : {});
    if (!isCurrent()) return;
    current.overview = overview;
    current.source = overview?.source || "app";
    current.selected = new Set(selectableRows(overview)
      .map((row) => row.playlistId)
      .filter((id) => !preserveSelection || selected.has(id) || !wasSelectable.has(id)));
  } catch (err) {
    if (isCurrent()) ctx.emitStatus(t("ui-export-playlists-load-failed", { error: errorText(err) }));
  } finally {
    if (seq === current.loadSeq) {
      current.loading = false;
      renderExportPlaylistsPage(ctx);
      if (isCurrent()) refreshExportPlaylistsSpace(ctx);
    }
  }
}

// Analyze Missing Tracks: the backend picks the tracks of the page's
// selected playlists that still need analysis.
export async function analyzeExportPlaylistsMissing(ctx) {
  const { overview, selected } = page(ctx);
  const playlistIds = (overview?.rows || []).filter((row) => selected.has(row.playlistId)).map((row) => row.playlistId);
  if (playlistIds.length === 0) return;
  await ctx.analyzeTrackIds([], { playlistIds });
}

function statusIcon(document, status, blocked = false) {
  const template = blocked
    ? "tplExportPlaylistsStatusIconBlocked"
    : status === "onStick"
      ? "tplExportPlaylistsStatusIconSame"
      : status === "onStickChanged" || status === "partly"
        ? "tplExportPlaylistsStatusIconDiffers"
        : "tplExportPlaylistsStatusIconNew";
  return cloneTemplate(document, template);
}

function renderLastExportCell(document, cell, row) {
  const text = document.createElement("span");
  text.className = "export-playlists-last-drive";
  if (!row.lastExportedTimeText) {
    text.textContent = row.lastExportedText;
    cell.replaceChildren(text);
    return;
  }
  const icon = cloneTemplate(document, "tplExportPlaylistsLastIcon");
  icon.dataset.tooltip = row.lastExportedTimeText;
  icon.setAttribute("aria-label", row.lastExportedText);
  text.textContent = row.lastExportedDriveText || row.lastExportedTimeText;
  if (row.lastExportedDriveText) text.dataset.tooltip = row.lastExportedDriveText;
  cell.replaceChildren(icon, text);
}

function renderStatusCell(document, cell, status, label, tooltip, blocked = false) {
  cell.replaceChildren(statusIcon(document, status, blocked));
  const text = document.createElement("span");
  text.className = "export-playlists-status-label";
  text.textContent = label;
  cell.append(text);
  if (tooltip) cell.dataset.tooltip = tooltip;
  else delete cell.dataset.tooltip;
}

const STATUS_RANK = { new: 0, onStickChanged: 1, onStick: 2 };

function sortMissing(ctx, row, key) {
  if (key === "rekordboxTracks") return exportPlaylistLibraryCount(ctx, row.playlistId, "rekordbox") == null;
  if (key === "rekordboxLength") return exportPlaylistLibraryDuration(ctx, row.playlistId, "rekordbox") == null;
  if (key === "mixxxTracks") return exportPlaylistLibraryCount(ctx, row.playlistId, "mixxx") == null;
  if (key === "mixxxLength") return exportPlaylistLibraryDuration(ctx, row.playlistId, "mixxx") == null;
  if (key === "last") return !row.lastExportedAt;
  return false;
}

function comparePresent(ctx, a, b, key) {
  switch (key) {
    case "name":
      return String(a.name).localeCompare(String(b.name), undefined, { sensitivity: "base" });
    case "tracks":
      return a.trackCount - b.trackCount;
    case "length":
      return (a.durationMs || 0) - (b.durationMs || 0);
    case "size":
      return (a.sizeBytes || 0) - (b.sizeBytes || 0);
    case "rekordboxTracks":
      return exportPlaylistLibraryCount(ctx, a.playlistId, "rekordbox")
        - exportPlaylistLibraryCount(ctx, b.playlistId, "rekordbox");
    case "rekordboxLength":
      return exportPlaylistLibraryDuration(ctx, a.playlistId, "rekordbox")
        - exportPlaylistLibraryDuration(ctx, b.playlistId, "rekordbox");
    case "mixxxTracks":
      return exportPlaylistLibraryCount(ctx, a.playlistId, "mixxx")
        - exportPlaylistLibraryCount(ctx, b.playlistId, "mixxx");
    case "mixxxLength":
      return exportPlaylistLibraryDuration(ctx, a.playlistId, "mixxx")
        - exportPlaylistLibraryDuration(ctx, b.playlistId, "mixxx");
    case "status":
      return (STATUS_RANK[a.status] ?? 99) - (STATUS_RANK[b.status] ?? 99);
    case "last": {
      const ta = Date.parse(a.lastExportedAt);
      const tb = Date.parse(b.lastExportedAt);
      if (Number.isFinite(ta) && Number.isFinite(tb)) return ta - tb;
      return String(a.lastExportedAt).localeCompare(String(b.lastExportedAt));
    }
    default:
      return 0;
  }
}

function compareExportRows(ctx, a, b, sort) {
  const missingA = sortMissing(ctx, a, sort.key);
  const missingB = sortMissing(ctx, b, sort.key);
  if (missingA !== missingB) return missingA ? 1 : -1;
  if (missingA) return 0;
  const cmp = comparePresent(ctx, a, b, sort.key);
  return sort.dir === "desc" ? -cmp : cmp;
}

function sortedExportRows(ctx, rows, sort) {
  return rows
    .map((row, index) => ({ row, index }))
    .sort((a, b) => {
      const cmp = compareExportRows(ctx, a.row, b.row, sort);
      return cmp !== 0 ? cmp : a.index - b.index;
    })
    .map(({ row }) => row);
}

const SECTION_TEXT = {
  app: "ui-export-playlists-section-app",
  rekordbox: "ui-export-playlists-section-rekordbox",
  mixxx: "ui-export-playlists-section-mixxx"
};

const SOURCE_TOOLTIP = {
  app: "ui-export-playlists-source-app-tooltip",
  rekordbox: "ui-export-playlists-source-rekordbox-tooltip",
  mixxx: "ui-export-playlists-source-mixxx-tooltip"
};

// The App | rekordbox | Mixxx switch, from the sources the overview reports;
// hidden with nothing but the app to choose.
function renderSourceSwitch(ctx) {
  const { el, document } = ctx;
  const { overview, source } = page(ctx);
  const sources = overview?.sources || [];
  if (!overview) return;
  el.exportPlaylistsSourceField.hidden = sources.length < 2;
  // A library's lists show the App layout's own columns: nothing to choose
  // there, and a change would carry over to App mode.
  const columnsButton = el.exportPlaylistsTitle.closest(".panel-header")?.querySelector("[data-export-columns-button]");
  if (columnsButton) columnsButton.hidden = (source || overview.source) !== "app";
  el.exportPlaylistsSource.replaceChildren(...sources.map((option) => {
    const label = cloneTemplate(document, "tplExportPlaylistsSourceOption");
    const input = label.querySelector("input");
    input.value = option.source;
    input.checked = option.source === (source || overview.source);
    label.querySelector("span").textContent = option.label;
    if (SOURCE_TOOLTIP[option.source]) label.dataset.tooltip = t(SOURCE_TOOLTIP[option.source]);
    return label;
  }));
  // The first section names where the rows come from (its text key, so a
  // language change keeps it).
  const section = document.querySelector('.export-playlists-section-row > [data-section-group="app"]');
  if (section) {
    section.dataset.text = SECTION_TEXT[overview.source] || SECTION_TEXT.app;
    section.textContent = t(section.dataset.text);
  }
}

function folderPathsByPlaylist(overview) {
  const paths = new Map();
  const folders = [];
  for (const entry of overview?.tree || []) {
    if (entry.kind === "folder") {
      folders[entry.depth] = entry.name;
      folders.length = entry.depth + 1;
      continue;
    }
    const path = folders.slice(0, entry.depth).filter(Boolean).join(" / ");
    if (path) paths.set(entry.id, path);
  }
  return paths;
}

export function renderExportPlaylistsPage(ctx) {
  const { el, document } = ctx;
  const current = page(ctx);
  const { overview, selected, loading } = current;
  const rows = overview?.rows || [];
  const layout = effectiveExportPlaylistLayout(ctx);
  const visibleIds = visibleExportPlaylistColumnIds(ctx, layout);
  if (current.sort && !visibleIds.has(current.sort.key)) current.sort = null;
  const sort = current.sort;
  renderSourceSwitch(ctx);
  el.exportPlaylistsTitle.textContent = overview?.usbName
    ? t("ui-export-playlists-title-usb", { name: overview.usbName })
    : t("ui-export-playlists-title");
  el.exportPlaylistsEmpty.classList.toggle("hidden", loading || !overview || rows.length > 0);
  if (loading) {
    el.exportPlaylistsList.dataset.loading = "page";
    el.exportPlaylistsList.setAttribute("aria-busy", "true");
  } else {
    delete el.exportPlaylistsList.dataset.loading;
    el.exportPlaylistsList.removeAttribute("aria-busy");
  }
  const items = [];
  let index = 0;
  const appendPlaylistRow = (row, depth, folderPath = "") => {
    const item = cloneTemplate(document, "tplExportPlaylistsRow");
    item.style.setProperty("--list-depth", String(depth));
    item.dataset.playlistId = row.playlistId;
    item.dataset.status = row.status;
    item.classList.toggle("is-alt", index++ % 2 === 1);
    item.classList.toggle("is-disabled", !!row.disabledReason && !row.needsAnalysis);
    const check = item.querySelector(".export-playlists-check");
    check.value = row.playlistId;
    check.checked = selected.has(row.playlistId);
    check.disabled = !!row.disabledReason && !row.needsAnalysis;
    const nameCell = item.querySelector(".export-playlists-name");
    if (folderPath) {
      const path = document.createElement("span");
      path.className = "export-playlists-folder-path";
      path.textContent = `${folderPath} / `;
      const nameText = document.createElement("span");
      nameText.className = "export-playlists-name-label";
      nameText.textContent = row.name;
      nameCell.replaceChildren(path, nameText);
    } else {
      nameCell.textContent = row.name;
    }
    const cells = {
      ".export-playlists-tracks": String(row.trackCount),
      ".export-playlists-length": row.durationText,
      ".export-playlists-size": row.sizeText,
    };
    for (const [selector, text] of Object.entries(cells)) item.querySelector(selector).textContent = text;
    renderLastExportCell(document, item.querySelector(".export-playlists-last"), row);
    renderStatusCell(
      document,
      item.querySelector(".export-playlists-status"),
      row.status,
      row.disabledReason || row.statusLabel || row.statusText,
      row.disabledReason || row.statusText,
      !!row.disabledReason && !row.needsAnalysis
    );
    nameCell.dataset.tooltip = row.name;
    if (row.disabledReason) item.dataset.tooltip = row.disabledReason;
    items.push(item);
  };
  if (sort) {
    // Sorted view: flat playlist rows in the sort order, with the folder path
    // inlined with the playlist name so the tree's folders do not vanish.
    const paths = folderPathsByPlaylist(overview);
    for (const row of sortedExportRows(ctx, rows, sort)) {
      appendPlaylistRow(row, 0, paths.get(row.playlistId) || "");
    }
  } else {
    // The backend's tree (`tree`): each folder's row, then its playlists,
    // indented by depth as in the sidebar; a folder's box ticks its playlists.
    const byId = new Map(rows.map((row) => [row.playlistId, row]));
    const folderById = new Map((overview?.folders || []).map((folder) => [folder.folderId, folder]));
    for (const entry of overview?.tree || []) {
      if (entry.kind === "folder") {
        const heading = cloneTemplate(document, "tplExportPlaylistsFolderRow");
        heading.style.setProperty("--list-depth", String(entry.depth));
        heading.querySelector(".export-playlists-folder-label").textContent = entry.name;
        // Whether the stick has its playlists: all, some or none (the backend's `folders`).
        const folder = folderById.get(entry.id);
        if (folder) {
          heading.dataset.status = folder.status;
          renderStatusCell(
            document,
            heading.querySelector(".export-playlists-status"),
            folder.status,
            folder.statusLabel || folder.statusText || "",
            folder.statusText || ""
          );
        } else {
          heading.querySelector(".export-playlists-status").textContent = "";
        }
        const toggle = heading.querySelector(".export-playlists-folder-check");
        toggle.dataset.playlistIds = JSON.stringify(entry.playlistIds);
        toggle.setAttribute("aria-label", t("ui-playlist-import-group-select-all", { group: entry.name }));
        items.push(heading);
        continue;
      }
      const row = byId.get(entry.id);
      if (!row) continue;
      appendPlaylistRow(row, entry.depth);
    }
  }
  el.exportPlaylistsList.replaceChildren(...items);
  el.exportPlaylistsForceTrackOrder.checked = false;
  el.exportPlaylistsForceOrder.checked = false;
  el.exportPlaylistsPurge.checked = false;
  applyExportPlaylistColumns(ctx, ctx.state.exportPlaylistColumns);
  renderExportPlaylistsControls(ctx);
}

// Everything the selection drives: the count, the ticks, the size line and
// the export button.
export function renderExportPlaylistsControls(ctx) {
  const { el, state } = ctx;
  const { overview, selected, space } = page(ctx);
  const needsAnalysis = (overview?.rows || []).some((row) => selected.has(row.playlistId) && row.needsAnalysis);
  el.exportPlaylistsAnalyzeBtn.hidden = !needsAnalysis;
  el.exportPlaylistsRunBtn.hidden = needsAnalysis;
  el.exportPlaylistsAnalyzeBtn.textContent = t("ui-playlist-analyze-missing");
  el.exportPlaylistsAnalyzeBtn.dataset.tooltip = overview?.analyzeMissingTooltip || "";
  const total = selectableRows(overview).length;
  const count = selected.size;
  const everything = allSelected(ctx);
  el.exportPlaylistsCount.textContent = overview ? t("ui-export-playlists-count", { count, total }) : "";
  // The header box, as in the track lists: ticked with everything chosen,
  // half-ticked with some.
  el.exportPlaylistsSelectAll.checked = everything;
  el.exportPlaylistsSelectAll.indeterminate = count > 0 && !everything;
  el.exportPlaylistsSelectAll.disabled = total === 0;
  // Each folder row's box: ticked with all its playlists, half-ticked with some.
  for (const toggle of el.exportPlaylistsList.querySelectorAll(".export-playlists-folder-check")) {
    const boxes = folderChecks(ctx, toggle);
    const ticked = boxes.filter((box) => selected.has(box.value)).length;
    toggle.disabled = boxes.length === 0;
    toggle.checked = ticked > 0 && ticked === boxes.length;
    toggle.indeterminate = ticked > 0 && ticked < boxes.length;
  }
  el.exportPlaylistsSelectChangedBtn.disabled = total === 0;

  el.exportPlaylistsForceOrder.disabled = !everything;
  if (!everything) el.exportPlaylistsForceOrder.checked = false;
  el.exportPlaylistsForceOrderHint.textContent = everything
    ? t("ui-export-playlists-force-order-hint")
    : t("ui-export-playlists-force-order-needs-all");

  const trackOrderAvailable = !!overview?.forceTrackOrderAvailable;
  el.exportPlaylistsForceTrackOrder.disabled = !trackOrderAvailable;
  if (!trackOrderAvailable) el.exportPlaylistsForceTrackOrder.checked = false;
  if (overview?.forceTrackOrderTooltip) {
    el.exportPlaylistsForceTrackOrderRow.dataset.tooltip = overview.forceTrackOrderTooltip;
  } else {
    delete el.exportPlaylistsForceTrackOrderRow.dataset.tooltip;
  }

  el.exportPlaylistsSpace.classList.toggle("hidden", !space);
  el.exportPlaylistsSpace.textContent = space?.summaryText || "";
  el.exportPlaylistsSpace.classList.toggle("is-warning", !!space && !space.fits);

  // A purge deletes from the USB: the button says so, in the danger colour.
  const purge = el.exportPlaylistsPurge.checked;
  el.exportPlaylistsRunBtn.textContent = overview?.usbName
    ? tCount(purge ? "ui-export-playlists-run-purge-usb" : "ui-export-playlists-run-usb", count, { name: overview.usbName })
    : tCount(purge ? "ui-export-playlists-run-purge" : "ui-export-playlists-run", count);
  el.exportPlaylistsRunBtn.toggleAttribute("data-danger", purge);
  el.exportPlaylistsRunBtn.disabled = count === 0 || !hasUsb(state) || (!!space && !space.fits);
}

// The size line for the chosen playlists, asked for once the choice settles;
// an answer overtaken by a newer choice is dropped.
export function refreshExportPlaylistsSpace(ctx) {
  const { state } = ctx;
  const current = page(ctx);
  clearTimeout(current.spaceTimer);
  const seq = ++current.spaceSeq;
  current.space = null;
  renderExportPlaylistsControls(ctx);
  if (!hasUsb(state) || current.selected.size === 0) return;
  current.spaceTimer = setTimeout(() => {
    fetchExportPlaylistsSpace(ctx)
      .then((space) => {
        if (seq !== current.spaceSeq) return;
        current.space = space;
        renderExportPlaylistsControls(ctx);
      })
      .catch((err) => console.warn("get_playlists_export_space failed:", err));
  }, 250);
}

// The size line's data for the chosen playlists; with Purge ticked, also
// what the purge deletes (`purgeConfirmText`).
async function fetchExportPlaylistsSpace(ctx) {
  const data = await ctx.command("get_playlists_export_space", {
    source: page(ctx).source || "app",
    playlistIds: [...page(ctx).selected],
    usbRoot: ctx.state.usbRoot,
    purge: ctx.el.exportPlaylistsPurge.checked
  });
  return data?.exportSpace || null;
}

// The boxes of a folder's playlists (its box's `playlistIds`, at any depth)
// that can be ticked.
function folderChecks(ctx, toggle) {
  const ids = new Set(JSON.parse(toggle.dataset.playlistIds || "[]"));
  return [...ctx.el.exportPlaylistsList.querySelectorAll(".export-playlists-check:not(:disabled)")]
    .filter((box) => ids.has(box.value));
}

function setSelection(ctx, playlistIds) {
  const current = page(ctx);
  current.selected = new Set(playlistIds);
  ctx.el.exportPlaylistsList.querySelectorAll(".export-playlists-check").forEach((check) => {
    check.checked = current.selected.has(check.value);
  });
  refreshExportPlaylistsSpace(ctx);
}

// The header box: everything, or (with everything already chosen) nothing.
// "changed": the playlists the stick doesn't have matching.
export function selectExportPlaylists(ctx, which) {
  const rows = selectableRows(page(ctx).overview);
  if (which === "all") setSelection(ctx, allSelected(ctx) ? [] : rows.map((row) => row.playlistId));
  else setSelection(ctx, rows.filter((row) => row.status !== "onStick").map((row) => row.playlistId));
}

// A playlist's box, or a folder row's (all the folder's playlists).
export function toggleExportPlaylist(ctx, check) {
  const current = page(ctx);
  const checks = check.classList.contains("export-playlists-folder-check") ? folderChecks(ctx, check) : [check];
  for (const each of checks) {
    each.checked = check.checked;
    if (check.checked) current.selected.add(each.value);
    else current.selected.delete(each.value);
  }
  refreshExportPlaylistsSpace(ctx);
}

// A click anywhere on a row ticks or unticks it, like its box.
export function clickExportPlaylistRow(ctx, target) {
  if (target.closest("input")) return;
  const check = target.closest(".export-playlists-row, .export-playlists-folder")?.querySelector("input[type='checkbox']");
  if (!check || check.disabled) return;
  check.checked = !check.checked;
  toggleExportPlaylist(ctx, check);
}

export async function runExportPlaylists(ctx) {
  const { el } = ctx;
  const { overview, selected } = page(ctx);
  // In the app's order; the backend keeps that order whatever it's sent.
  const playlistIds = (overview?.rows || []).map((row) => row.playlistId).filter((id) => selected.has(id));
  if (playlistIds.length === 0) return;
  const purge = el.exportPlaylistsPurge.checked;
  if (purge) {
    // Asked for now: the stick may have changed since the size line.
    const space = await fetchExportPlaylistsSpace(ctx);
    const confirmed = await ctx.openConfirmDialog({
      title: t("ui-export-playlists-purge-confirm-title"),
      message: space?.purgeConfirmText || t("ui-export-playlists-purge-hint"),
      confirmLabel: t("ui-export-playlists-purge-confirm"),
      danger: true
    });
    if (!confirmed) return;
  }
  const exported = await exportPlaylistsToUsb(ctx, {
    source: page(ctx).source || "app",
    playlistIds,
    forcePlaylistOrder: el.exportPlaylistsForceOrder.checked && allSelected(ctx),
    forceTrackOrder: el.exportPlaylistsForceTrackOrder.checked,
    purge
  });
  // What's on the stick changed: the statuses follow, the choice starts over.
  if (exported && ctx.state.activeTab === "export-playlists") await openExportPlaylistsPage(ctx);
  else renderExportPlaylistsControls(ctx);
}
