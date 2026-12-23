// The Export playlists table's column layout: the shared column-layout engine
// applied to its sections (App playlist, rekordbox, Mixxx, USB), plus the
// lazy rekordbox/Mixxx playlist-count columns. Availability of the external
// columns comes from the startup detection snapshot in
// `state.exportPlaylistLibraries`, so a missing library has no toggle and no
// section, and its saved layout is kept for the next session. A library's
// mode (the page's source switch on rekordbox or Mixxx) has no app playlists
// to compare, so there every count column is unavailable the same way, and
// their saved layout is kept for App mode.

import { t } from "../../ui_texts.mjs";
import { formatDurationMs } from "../../track_utils.mjs";
import { cloneTemplate } from "../../ui_utils.mjs";
import {
  arrangeCells,
  bindColumnLayoutButton,
  createColumnLayoutDialog,
  setGridColumns
} from "../shared/column_layout.mjs";

const EXTERNAL_COLUMNS = {
  rekordboxTracks: { library: "rekordbox", kind: "count" },
  rekordboxLength: { library: "rekordbox", kind: "length" },
  mixxxTracks: { library: "mixxx", kind: "count" },
  mixxxLength: { library: "mixxx", kind: "length" }
};

const LIBRARY_LABELS = { rekordbox: "rekordbox", mixxx: "Mixxx" };

export const DEFAULT_EXPORT_PLAYLIST_LAYOUT = {
  order: [
    "tracks",
    "length",
    "size",
    "rekordboxTracks",
    "rekordboxLength",
    "mixxxTracks",
    "mixxxLength",
    "status",
    "last"
  ],
  hidden: ["rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength"]
};

function pageState(ctx) {
  return ctx.state.exportPlaylistsPage || null;
}

function libraryMode(ctx) {
  const source = pageState(ctx)?.source;
  return !!source && source !== "app";
}

function unavailableColumns(ctx) {
  const libraries = ctx.state.exportPlaylistLibraries || {};
  const unavailable = new Set();
  for (const [column, { library }] of Object.entries(EXTERNAL_COLUMNS)) {
    if (libraryMode(ctx) || libraries[library] !== true) unavailable.add(column);
  }
  return unavailable;
}

function filterLayout(layout, unavailable) {
  const source = layout || DEFAULT_EXPORT_PLAYLIST_LAYOUT;
  return {
    order: (source.order || []).filter((id) => !unavailable.has(id)),
    hidden: (source.hidden || []).filter((id) => !unavailable.has(id))
  };
}

// The layout in effect for this session: the saved one with the columns of
// libraries that were not detected at startup removed.
export function effectiveExportPlaylistLayout(ctx) {
  return filterLayout(ctx.state.exportPlaylistColumns, unavailableColumns(ctx));
}

export function visibleExportPlaylistColumnIds(ctx, layout = effectiveExportPlaylistLayout(ctx)) {
  const hidden = new Set(layout.hidden);
  const visible = new Set(["select", "name", "action"]);
  for (const id of layout.order) {
    if (!hidden.has(id)) visible.add(id);
  }
  return visible;
}

// Keeps the unavailable columns' saved order and visibility when the dialog
// saves the visible columns, so a missing library does not erase its layout.
function mergeLayout(saved, edited, unavailable) {
  const savedOrder = (saved || DEFAULT_EXPORT_PLAYLIST_LAYOUT).order || [];
  const savedHidden = (saved || DEFAULT_EXPORT_PLAYLIST_LAYOUT).hidden || [];
  const editedOrder = edited.order.filter((id) => !unavailable.has(id));
  const order = [];
  let index = 0;
  for (const id of savedOrder) {
    if (unavailable.has(id)) order.push(id);
    else if (index < editedOrder.length) order.push(editedOrder[index++]);
  }
  while (index < editedOrder.length) order.push(editedOrder[index++]);
  const hidden = new Set(edited.hidden.filter((id) => !unavailable.has(id)));
  for (const id of unavailable) {
    if (savedHidden.includes(id)) hidden.add(id);
  }
  return { order, hidden: [...hidden] };
}

function renderExternalCell(ctx, cell, column, playlistId, appTrackCount) {
  const { library, kind } = EXTERNAL_COLUMNS[column];
  const label = LIBRARY_LABELS[library];
  const available = ctx.state.exportPlaylistLibraries?.[library] === true;
  if (!available) {
    cell.textContent = "—";
    cell.dataset.tooltip = t("ui-export-playlists-count-unavailable-tooltip", { library: label });
    return;
  }
  const cache = pageState(ctx)?.libraryCounts?.[library];
  if (!cache) {
    cell.textContent = "…";
    delete cell.dataset.tooltip;
    return;
  }
  if (!cache.available) {
    cell.textContent = "—";
    cell.dataset.tooltip = t("ui-export-playlists-count-unavailable-tooltip", { library: label });
    return;
  }
  const entry = cache.byPlaylist.get(playlistId);
  if (!entry) {
    cell.textContent = "—";
    cell.dataset.tooltip = t("ui-export-playlists-count-none-tooltip", { library: label });
    return;
  }
  const value = ctx.document.createElement("span");
  value.className = "export-playlists-count-value";
  if (kind === "length") {
    const duration = formatDurationMs(entry.durationMs ?? 0);
    value.textContent = duration;
    cell.replaceChildren(value);
    cell.dataset.tooltip = t(
      entry.match === "importedSource"
        ? "ui-export-playlists-length-source-tooltip"
        : "ui-export-playlists-length-same-name-tooltip",
      { library: label, playlist: entry.playlistName, duration }
    );
    return;
  }
  value.textContent = String(entry.trackCount);
  const marker = ctx.document.createElement("span");
  marker.className = "export-playlists-count-marker";
  marker.dataset.match = entry.match;
  marker.textContent = entry.match === "importedSource" ? "↗" : "=";
  marker.setAttribute("aria-hidden", "true");
  const nodes = [value, marker];
  // The external playlist's count differing from the app playlist's is worth a
  // warning: the export would not copy what this table shows.
  if (appTrackCount !== null && entry.trackCount !== appTrackCount) {
    const warning = cloneTemplate(ctx.document, "tplExportPlaylistsStatusIconDiffers");
    warning.classList.add("export-playlists-count-warning");
    nodes.push(warning);
  }
  cell.replaceChildren(...nodes);
  cell.dataset.tooltip = t(
    entry.match === "importedSource"
      ? "ui-export-playlists-count-source-tooltip"
      : "ui-export-playlists-count-same-name-tooltip",
    { library: label, playlist: entry.playlistName, count: entry.trackCount }
  );
}

function updateLibraryCountCells(ctx) {
  const grid = ctx.document.querySelector(".export-playlists-grid");
  if (!grid || libraryMode(ctx)) return;
  for (const item of grid.querySelectorAll(".export-playlists-row")) {
    const playlistId = item.dataset.playlistId;
    if (!playlistId) continue;
    const tracksText = item.querySelector(':scope > [data-column-id="tracks"]')?.textContent.trim() ?? "";
    const appTrackCount = /^\d+$/.test(tracksText) ? Number(tracksText) : null;
    for (const column of Object.keys(EXTERNAL_COLUMNS)) {
      const cell = item.querySelector(`:scope > [data-column-id="${column}"]`);
      if (cell) renderExternalCell(ctx, cell, column, playlistId, appTrackCount);
    }
  }
}

export function exportPlaylistLibraryCount(ctx, playlistId, library) {
  const cache = pageState(ctx)?.libraryCounts?.[library];
  if (!cache || !cache.available) return null;
  const entry = cache.byPlaylist.get(playlistId);
  return entry ? entry.trackCount : null;
}

export function exportPlaylistLibraryDuration(ctx, playlistId, library) {
  const cache = pageState(ctx)?.libraryCounts?.[library];
  if (!cache || !cache.available) return null;
  const entry = cache.byPlaylist.get(playlistId);
  return entry ? (entry.durationMs ?? 0) : null;
}

function isExternalSortKey(key) {
  return Object.hasOwn(EXTERNAL_COLUMNS, key);
}

function refreshCountsAfterLoad(ctx) {
  const current = pageState(ctx);
  if (!current) return;
  updateLibraryCountCells(ctx);
  if (current.sort && isExternalSortKey(current.sort.key)) {
    ctx.renderExportPlaylistsPage?.(ctx);
  }
}

// Loads counts lazily, only for shown external columns of detected libraries,
// and only for libraries not already cached (or in flight) this session.
export function ensureLibraryCounts(ctx) {
  const current = pageState(ctx);
  if (!current || libraryMode(ctx)) return;
  current.libraryCounts ??= { rekordbox: null, mixxx: null };
  current.libraryCountsInFlight ??= new Set();
  const hidden = new Set(effectiveExportPlaylistLayout(ctx).hidden);
  const wanted = new Set();
  for (const [column, { library }] of Object.entries(EXTERNAL_COLUMNS)) {
    if (ctx.state.exportPlaylistLibraries?.[library] !== true) continue;
    if (hidden.has(column)) continue;
    if (!current.libraryCounts[library] && !current.libraryCountsInFlight.has(library)) {
      wanted.add(library);
    }
  }
  const libraries = [...wanted];
  if (libraries.length === 0) return;
  for (const library of libraries) current.libraryCountsInFlight.add(library);
  ctx.command("get_batch_export_library_counts", { libraries })
    .then((data) => {
      const rows = data?.rows || [];
      for (const library of libraries) {
        const byPlaylist = new Map();
        for (const row of rows) {
          if (row[library]) byPlaylist.set(row.playlistId, row[library]);
        }
        current.libraryCounts[library] = {
          available: !!data?.[`${library}Available`],
          byPlaylist
        };
        current.libraryCountsInFlight.delete(library);
      }
      refreshCountsAfterLoad(ctx);
    })
    .catch((err) => {
      for (const library of libraries) {
        current.libraryCountsInFlight.delete(library);
        current.libraryCounts[library] = { available: false, byPlaylist: new Map() };
      }
      ctx.warn?.("get_batch_export_library_counts failed:", err);
      refreshCountsAfterLoad(ctx);
    });
}

function renderSortHeader(grid, sort) {
  const headers = grid.querySelectorAll('.export-playlists-column-row .sortable[role="columnheader"]');
  for (const header of headers) {
    header.classList.remove("sort-asc", "sort-desc");
    if (sort && header.dataset.sortKey === sort.key) {
      header.classList.add(sort.dir === "asc" ? "sort-asc" : "sort-desc");
      header.setAttribute("aria-sort", sort.dir === "asc" ? "ascending" : "descending");
    } else {
      header.removeAttribute("aria-sort");
    }
  }
}

function updateSectionSpans(grid, columnRow) {
  const counts = new Map();
  for (const cell of columnRow.querySelectorAll(":scope > [data-column-group]")) {
    if (cell.hidden) continue;
    const group = cell.dataset.columnGroup;
    counts.set(group, (counts.get(group) || 0) + 1);
  }
  for (const section of grid.querySelectorAll(".export-playlists-section-row > [data-section-group]")) {
    const count = counts.get(section.dataset.sectionGroup) || 0;
    section.hidden = count === 0;
    if (count > 0) section.style.gridColumn = `span ${count}`;
    else section.style.removeProperty("grid-column");
  }
  return counts.get("app") || 1;
}

function hideUnavailableCells(scope, unavailable) {
  for (const id of unavailable) {
    const cell = scope.querySelector(`:scope > [data-column-id="${id}"]`);
    if (cell) cell.hidden = true;
  }
}

function applyRowCells(row, layout, hidden, isFolder, appSpan, unavailable) {
  arrangeCells(row, layout.order, hidden, {
    cellFor: (id) => row.querySelector(`:scope > [data-column-id="${id}"]`),
    anchor: ':scope > [data-column-id="action"]'
  });
  hideUnavailableCells(row, unavailable);
  const name = row.querySelector(':scope > [data-column-id="name"]');
  if (!isFolder) {
    if (name) name.style.removeProperty("grid-column");
    return;
  }
  // A folder's name spans the app section; its other app cells stay empty.
  for (const extra of row.querySelectorAll(":scope > .export-playlists-folder-extra")) {
    extra.hidden = true;
  }
  if (name) name.style.gridColumn = `span ${appSpan}`;
}

// Applies `layout` (the backend's full layout, including unavailable columns)
// to the page header, row templates and live rows, and keeps counts current.
export function applyExportPlaylistColumns(ctx, layout) {
  if (layout) ctx.state.exportPlaylistColumns = layout;
  const effective = effectiveExportPlaylistLayout(ctx);
  const hidden = new Set(effective.hidden);
  const unavailable = unavailableColumns(ctx);
  const grid = ctx.document.querySelector(".export-playlists-grid");
  let clearedSort = false;
  if (grid) {
    const columnRow = grid.querySelector(".export-playlists-column-row");
    let appSpan = 1;
    if (columnRow) {
      arrangeCells(columnRow, effective.order, hidden, {
        cellFor: (id) => columnRow.querySelector(`:scope > [data-column-id="${id}"]`),
        anchor: ':scope > [data-column-id="action"]'
      });
      hideUnavailableCells(columnRow, unavailable);
      setGridColumns(grid, columnRow);
      appSpan = updateSectionSpans(grid, columnRow);
    }
    for (const templateId of ["tplExportPlaylistsRow", "tplExportPlaylistsFolderRow"]) {
      const template = ctx.document.getElementById(templateId);
      const row = template?.content?.querySelector(".track-grid-row");
      if (row) applyRowCells(row, effective, hidden, templateId === "tplExportPlaylistsFolderRow", appSpan, unavailable);
    }
    for (const row of grid.querySelectorAll(".export-playlists-body .track-grid-row")) {
      applyRowCells(row, effective, hidden, row.classList.contains("export-playlists-folder"), appSpan, unavailable);
    }
    const current = pageState(ctx);
    if (current) {
      const visible = visibleExportPlaylistColumnIds(ctx, effective);
      if (current.sort && !visible.has(current.sort.key)) {
        current.sort = null;
        clearedSort = true;
      }
      renderSortHeader(grid, current.sort || null);
    } else {
      renderSortHeader(grid, null);
    }
  }
  ensureLibraryCounts(ctx);
  updateLibraryCountCells(ctx);
  const current = pageState(ctx);
  if (clearedSort && current && !current.rendering) {
    ctx.renderExportPlaylistsPage?.(ctx);
  }
}

export function createExportPlaylistColumnsDialog(ctx) {
  return createColumnLayoutDialog(ctx, {
    introKey: "ui-export-playlists-columns-intro",
    canOpen: () => ctx.state.activeTab === "export-playlists",
    getAppliedLayout: () => ctx.state.exportPlaylistColumns,
    getLayout: async () => {
      const data = await ctx.command("get_export_playlist_columns", {});
      const unavailable = unavailableColumns(ctx);
      const columns = data.columns.filter((column) => !unavailable.has(column.id));
      const groups = (data.groups || []).filter((group) =>
        columns.some((column) => column.group === group.id));
      return { columns, groups, layout: data.layout };
    },
    saveLayout: async (layout) => {
      const unavailable = unavailableColumns(ctx);
      let saved = ctx.state.exportPlaylistColumns;
      if (!saved) {
        try {
          saved = (await ctx.command("get_export_playlist_columns", {})).layout;
        } catch {
          saved = DEFAULT_EXPORT_PLAYLIST_LAYOUT;
        }
      }
      const merged = mergeLayout(saved, layout, unavailable);
      return ctx.command("set_export_playlist_columns", { layout: merged });
    },
    applyLayout: (layout) => applyExportPlaylistColumns(ctx, layout)
  });
}

function handleExportSortClick(ctx, event) {
  if (event.target?.closest?.("button")) return;
  const header = event.target?.closest?.('.export-playlists-column-row .sortable[data-sort-key]');
  if (!header) return;
  const current = pageState(ctx);
  if (!current) return;
  const key = header.dataset.sortKey;
  const sort = current.sort;
  if (sort && sort.key === key) {
    current.sort = sort.dir === "asc" ? { key, dir: "desc" } : null;
  } else {
    current.sort = { key, dir: "asc" };
  }
  ctx.renderExportPlaylistsPage?.(ctx);
}

export function bindExportPlaylistColumnsEvents(ctx) {
  bindColumnLayoutButton(ctx, () => ctx.exportPlaylistColumnsDialog, "[data-export-columns-button]");
  ctx.document.addEventListener("click", (event) => handleExportSortClick(ctx, event));
}
