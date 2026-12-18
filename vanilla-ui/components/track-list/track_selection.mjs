// Track selection, shared by the four track-list views (library, app
// playlist, USB playlist, USB history): the row checkboxes, the select-all
// box in the header and the selection bar beside the search.
//
// The bar is always shown, so the table never moves when a selection starts
// or ends; until something is selected it shows only a hint (index.html,
// styled by `is-empty`) and its actions stay disabled. Each view
// has its own selection (`state.trackSelections[view]`: ticked ids, plus the
// rows by id for views whose actions need the row itself) and its own set of
// actions -- the bar's buttons in index.html say which.
//
// Beside the count, the ticked tracks' total time, summed by the backend
// (`get_selection_duration`) by the same rule as the list's "Total time".

import { t, tCount } from "../../ui_texts.mjs";
import { catchErr } from "../../ui_utils.mjs";

// A row's key in a selection: its playlist entry where it has one, else its
// track id. A track may sit in a playlist twice, so the copies are ticked,
// removed and ordered apart.
function rowIdOf(track) {
  return track?.entryId || track?.id;
}

function trackSelection(ctx, view) {
  return ctx.state.trackSelections[view];
}

function barOf(ctx, view) {
  return ctx.document.querySelector(`[data-selection-bar="${view}"]`);
}

function selectAllBoxOf(ctx, view) {
  return ctx.document.querySelector(`[data-select-all="${view}"]`);
}

// Count, button states and the header box, from the view's selection.
export function renderSelectionBar(ctx, view) {
  const bar = barOf(ctx, view);
  if (!bar) return;
  const { ids } = trackSelection(ctx, view);
  const count = ids.size;
  bar.classList.toggle("is-empty", count === 0);
  bar.querySelector(".selection-count").textContent = tCount("ui-selection-bar-count", count);
  renderSelectionTime(ctx, view, bar, ids);
  for (const button of bar.querySelectorAll("[data-selection-action]")) {
    button.disabled = count === 0;
  }
  // "+ Add to ‹active playlist›" names its target; with no active playlist
  // it's gone, and Add to… picks one.
  const add = bar.querySelector('[data-selection-action="add"]');
  if (add) {
    const playlist = ctx.getCurrentPlaylist();
    add.hidden = !playlist;
    add.querySelector(".selection-target").textContent = playlist?.name || "";
    add.dataset.tooltip = playlist ? t("ui-selection-bar-add-tooltip", { playlist: playlist.name }) : "";
  }
  const box = selectAllBoxOf(ctx, view);
  if (box) {
    const { total } = barCtl(ctx, view);
    box.checked = count > 0 && count >= total;
    box.indeterminate = count > 0 && count < total;
  }
}

// The list `get_selection_duration` sums in: the library as its sources are
// set (the backend's), else the shown playlist or history (`scopeId`); null
// while no list is shown.
function selectionList(ctx, view) {
  if (view === "library") return {};
  const id = barCtl(ctx, view).scopeId;
  return id == null ? null : { id, usbRoot: ctx.state.usbRoot || null };
}

// "· 52:14" once the backend has summed the selection; "+" and a tooltip when
// some ticked tracks have no length yet. Blank while asking, or when none of
// them has a length (a zero total). The request last sent rides on the element, so an
// unchanged selection isn't asked for again and a late answer is dropped.
function renderSelectionTime(ctx, view, bar, ids) {
  const target = bar.querySelector(".selection-time");
  if (!target) return;
  const list = ids.size ? selectionList(ctx, view) : null;
  // These are row keys: a playlist entry keeps its own occurrence id,
  // allowing two copies of one track to contribute independently.
  const trackIds = [...ids];
  const request = list && { view, ...list, trackIds };
  // A library source switched on or off changes the sum, not the request.
  const sources = view === "library" ? ctx.state.librarySources : null;
  const key = request ? JSON.stringify([request, sources]) : "";
  if (key === (target.dataset.request || "")) return;
  target.dataset.request = key;
  target.textContent = "";
  delete target.dataset.tooltip;
  if (!request) return;
  ctx
    .command("get_selection_duration", request)
    .then((data) => {
      if (target.dataset.request !== key || !data?.durationText) return;
      target.textContent = data.durationText;
      if (data.durationUnknownText) target.dataset.tooltip = data.durationUnknownText;
    })
    .catch(() => {});
}

export function renderAllSelectionBars(ctx) {
  for (const view of Object.keys(ctx.state.trackSelections)) renderSelectionBar(ctx, view);
}

function barCtl(ctx, view) {
  return {
    library: ctx.libraryTracksCtl,
    playlist: ctx.playlistTracksCtl,
    usbPlaylist: ctx.usbPlaylistTracksCtl,
    usbHistory: ctx.usbHistoryTracksCtl,
  }[view];
}

async function rerender(ctx, view) {
  await barCtl(ctx, view).rerender();
  renderSelectionBar(ctx, view);
}

export async function clearTrackSelection(ctx, view) {
  const selection = trackSelection(ctx, view);
  selection.ids = new Set();
  selection.rows = new Map();
  await rerender(ctx, view);
}

// A fresh first page (new list, search or sort) narrows the selection to the
// tracks it shows: changing the list is how the user scopes the selection.
// "Select all" only re-renders, so its larger-than-a-page selection stays
// until the list itself changes.
export function narrowTrackSelectionToLoaded(ctx, view, loaded) {
  const selection = trackSelection(ctx, view);
  if (!selection.ids.size) return;
  const loadedIds = new Set(loaded.filter(Boolean).map(rowIdOf));
  selection.ids = new Set([...selection.ids].filter((id) => loadedIds.has(id)));
  selection.rows = new Map([...selection.rows].filter(([id]) => loadedIds.has(id)));
  renderSelectionBar(ctx, view);
}

// Wire a view's checkboxes, header box and bar.
//   body:       the rows' container (row checkboxes carry `data-id`)
//   ctl:        the view's TrackListController (rows resolve against `view`)
//   selectAll:  async () => tracks (or ids) -- every track the list shows
//               under its current search, not just the loaded pages
//   actions:    { add, "add-to", remove, reanalyze, edit }
//               -- async (ids, rows) => void
export function bindTrackSelection(ctx, { view, body, ctl, selectAll, actions }) {
  const { emitStatus } = ctx;

  const rowIndexOf = (box) => Number(box.closest(".track-grid-row").dataset.trackIndex);
  const setTicked = (selection, id, track, ticked) => {
    if (ticked) {
      selection.ids.add(id);
      if (track) selection.rows.set(id, track);
    } else {
      selection.ids.delete(id);
      selection.rows.delete(id);
    }
  };

  body.addEventListener("change", (event) => {
    const box = event.target.closest(".td-select input[type='checkbox']");
    if (!box) return;
    const id = box.dataset.id;
    if (!id) return;
    setTicked(trackSelection(ctx, view), id, ctl.view[rowIndexOf(box)], box.checked);
    renderSelectionBar(ctx, view);
  });

  // Shift-click: every loaded row from the last box clicked to this one gets
  // this box's state. The anchor is kept by id, so a list that changed since
  // (search, sort, more pages) still finds it, or drops it.
  let anchorId = null;
  body.addEventListener("click", (event) => {
    const box = event.target.closest(".td-select input[type='checkbox']");
    if (!box) return;
    const id = box.dataset.id;
    if (!id) return;
    const index = rowIndexOf(box);
    const anchorIndex =
      event.shiftKey && anchorId && anchorId !== id
        ? ctl.view.findIndex((track) => rowIdOf(track) === anchorId)
        : -1;
    anchorId = id;
    if (anchorIndex < 0 || !Number.isInteger(index)) return;
    // Shift-click also extends the page's text selection; drop it.
    ctx.document.getSelection?.()?.removeAllRanges();
    const selection = trackSelection(ctx, view);
    const [from, to] = anchorIndex < index ? [anchorIndex, index] : [index, anchorIndex];
    for (let i = from; i <= to; i += 1) {
      const track = ctl.view[i];
      const rowId = rowIdOf(track);
      if (rowId) setTicked(selection, rowId, track, box.checked);
    }
    rerender(ctx, view).catch(catchErr(emitStatus));
  });

  const box = selectAllBoxOf(ctx, view);
  box?.addEventListener("change", () => {
    if (!box.checked) {
      clearTrackSelection(ctx, view).catch(catchErr(emitStatus));
      return;
    }
    (async () => {
      const texts = {
        working: t("ui-selection-bar-select-all-progress"),
        done: t("ui-selection-bar-select-all-progress-done"),
        failed: t("ui-selection-bar-select-all-progress-failed")
      };
      const all = await ctx.withProgress(texts, async (progress) => {
        progress(40, t("ui-selection-bar-enumerating"));
        return selectAll();
      });
      if (!box.checked) return;
      const selection = trackSelection(ctx, view);
      selection.ids = new Set();
      selection.rows = new Map();
      for (const item of all) {
        // An id (library) or a whole row (playlists).
        const id = typeof item === "object" ? rowIdOf(item) : item;
        if (!id) continue;
        selection.ids.add(id);
        if (typeof item === "object") selection.rows.set(id, item);
      }
      await rerender(ctx, view);
    })().catch(catchErr(emitStatus));
  });

  barOf(ctx, view)?.addEventListener("click", (event) => {
    const button = event.target.closest("[data-selection-action]");
    if (!button || button.disabled) return;
    const name = button.dataset.selectionAction;
    if (name === "clear") {
      clearTrackSelection(ctx, view).catch(catchErr(emitStatus));
      return;
    }
    const action = actions[name];
    if (!action) return;
    const selection = trackSelection(ctx, view);
    // In list order where the rows are loaded (an add keeps the list's
    // order), then the rest in the order they were ticked.
    const position = new Map();
    ctl.view.forEach((track, index) => {
      if (track) position.set(rowIdOf(track), index);
    });
    const ids = [...selection.ids].sort(
      (a, b) => (position.get(a) ?? Infinity) - (position.get(b) ?? Infinity),
    );
    const rows = ids.map((id) => selection.rows.get(id)).filter(Boolean);
    // `ids` are row keys (entries in a playlist); `trackIds` are the tracks
    // behind them, for the actions that work on tracks.
    const trackIds = rows.map((row) => row.id).filter(Boolean);
    Promise.resolve(action(ids, rows, trackIds)).catch(catchErr(emitStatus));
  });

  renderSelectionBar(ctx, view);
}
