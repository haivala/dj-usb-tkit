// The track lists' sort header: the clicked column cycles the sort, and the
// header shows it.

import { t } from "../../ui_texts.mjs";

// A header with alternative sorts (Track: by artist, then by title) names the one in use.
const SORT_LABELS = { artist: "ui-track-table-sort-artist", title: "ui-track-table-sort-title" };

// Back to the header's own label, from the catalog.
function resetSortLabel(header) {
  const labelEl = header.querySelector(".sort-label");
  if (labelEl?.dataset.text) labelEl.textContent = t(labelEl.dataset.text);
}

export function clearTrackSort(tableSortState, bodyId, grid) {
  delete tableSortState[bodyId];
  if (grid) renderTrackSortHeader(grid, null);
}

// Shows `sort` ({ key, dir }, or null for none) on the grid's headers: the
// arrow on the header that owns the key (by its own key or an alternative
// one, whose label it then shows) and the sort hint.
export function renderTrackSortHeader(grid, sort) {
  const headers = grid.querySelectorAll('.sortable[role="columnheader"]');
  headers.forEach((h) => {
    h.classList.remove("sort-asc", "sort-desc");
    resetSortLabel(h);
  });
  grid.querySelector(".sort-hint")?.classList.toggle("hidden", !sort);
  if (!sort) return;
  const owner = [...headers].find((h) => h.dataset.sortKey === sort.key
    || (h.dataset.sortAlt || "").split(",").includes(sort.key));
  if (!owner) return;
  owner.classList.add(sort.dir === "asc" ? "sort-asc" : "sort-desc");
  if (owner.dataset.sortAlt) {
    const labelEl = owner.querySelector(".sort-label");
    if (labelEl && SORT_LABELS[sort.key]) labelEl.textContent = t(SORT_LABELS[sort.key]);
  }
}

// The track-list controllers, keyed by the grid's `data-body-id`.
export function trackListControllerFor(ctx, bodyId) {
  return [ctx.libraryTracksCtl, ctx.playlistTracksCtl, ctx.usbPlaylistTracksCtl, ctx.usbHistoryTracksCtl]
    .find((ctl) => ctl?.bodyId === bodyId) || null;
}

export function handleSortHeaderClick(ctx, event) {
  const { tableSortState } = ctx;
  const th = event?.target?.closest?.('.sortable[data-sort-key][role="columnheader"]');
  if (!th) return;
  const grid = th.closest("[data-track-grid]");
  const bodyId = grid?.dataset?.bodyId;
  if (!bodyId) return;
  if (grid.dataset.sortLocked === "true") return;

  const key = th.dataset.sortKey;
  const altKeys = th.dataset.sortAlt ? th.dataset.sortAlt.split(",") : null;
  const current = tableSortState[bodyId];

  const cycle = [{ key, dir: "asc" }, { key, dir: "desc" }];
  if (altKeys) {
    for (const ak of altKeys) {
      cycle.push({ key: ak, dir: "asc" }, { key: ak, dir: "desc" });
    }
  }

  const allKeys = [key, ...(altKeys || [])];
  const isThisHeader = current && allKeys.includes(current.key);
  let nextState = null;
  if (isThisHeader) {
    const idx = cycle.findIndex((s) => s.key === current.key && s.dir === current.dir);
    if (idx >= 0 && idx < cycle.length - 1) {
      nextState = cycle[idx + 1];
    }
  } else {
    nextState = cycle[0];
  }

  if (!nextState) {
    clearTrackSort(tableSortState, bodyId, grid);
  } else {
    tableSortState[bodyId] = nextState;
    renderTrackSortHeader(grid, nextState);
  }

  // Re-query page 1 with the new sortBy, so the sort spans the whole list.
  trackListControllerFor(ctx, bodyId)?.applyHeaderSort();
}
