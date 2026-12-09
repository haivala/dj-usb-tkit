// The selection bar's Add to…: a dialog listing every playlist with how much
// of the selection it already holds (backend-owned: get_playlist_membership),
// plus a field to create a new playlist. The ticked playlists all get the
// selection in one call, which resolves the tracks once.

import { t, tCount } from "../../ui_texts.mjs";
import { cloneTemplate, errorText } from "../../ui_utils.mjs";
import { createDialogLifecycle } from "./dialog_lifecycle.mjs";

const USB_VIEWS = new Set(["usbPlaylist", "usbHistory"]);

export async function addSelectionToPlaylists(ctx, view, ids, rows) {
  const { state, command, emitStatus } = ctx;
  const usb = USB_VIEWS.has(view);
  const count = usb ? rows.length : ids.length;
  // One entry per selected track: its local id. A USB row carries the one
  // the backend matched it to, or none before it was ever added.
  const membershipIds = usb ? rows.map((row) => row.localTrackId) : ids;
  const playlistIds = await ctx.addToDialog.open({
    count,
    load: () => command("get_playlist_membership", { trackIds: membershipIds }),
    create: async (name) => {
      try {
        const created = await command("create_playlist", { name });
        ctx.applyPlaylistsState(created);
        return created?.playlistId || null;
      } catch (err) {
        emitStatus(errorText(err));
        return null;
      }
    },
  });
  if (!playlistIds?.length) return;

  const result = await ctx.withProgress(addTracksProgressTexts(), async (progress) => {
    progress(30, t("ui-playlist-add-adding"));
    if (view === "library") {
      return command("add_library_selection_to_playlists", {
        playlistIds,
        query: state.libraryQuery,
        trackIds: ids,
      });
    }
    const add = await command("add_track_candidates_to_playlists", {
      playlistIds,
      // An app playlist's tracks are local already: their ids are enough.
      tracks: usb ? rows.map(toAddTrackCandidatePayload) : ids.map((trackId) => ({ trackId })),
      usbRoot: state.usbRoot || null,
      usbRootValid: !!state.usbRootValid,
    });
    if (usb) applyAddResolutions(ctx, rows, add.resolutions);
    return add;
  });

  if (!result.resolved) {
    emitStatus(t("ui-playlist-add-none-resolved"));
    return;
  }
  // The add cleared the playlists' "exported to USB" marks.
  ctx.applyPlaylistsState(result);
  if (playlistIds.includes(state.currentPlaylistId)) await ctx.refreshCurrentPlaylistTracks();
  // The backend logged the result in the Event Log.
  emitStatus(result.statusText);
}

// The Add to… dialog. `open({ count, load, create })` lists what `load()`
// returns (the membership data); `create(name)` makes a playlist and returns
// its id, which is then ticked. Resolves with the ticked playlist ids, or
// null on cancel. A playlist holding the whole selection can't be ticked;
// one holding part of it shows as partly ticked until it is.
export function createAddToDialogController(el, document) {
  let request = null;
  let checked = new Set();
  const dialog = createDialogLifecycle(el.addToOverlay, { onClose: () => { request = null; } });
  const { close } = dialog;

  // The boxes of a folder's playlists (its box's `playlistIds`, at any
  // depth) that can still take the selection.
  function folderBoxes(toggle) {
    const ids = new Set(JSON.parse(toggle.dataset.playlistIds || "[]"));
    return [...el.addToList.querySelectorAll("input[data-playlist]:not(:disabled)")].filter((box) => ids.has(box.value));
  }

  // A folder's box is ticked when all its playlists that can take the
  // selection are, half-ticked when some are.
  function sync() {
    for (const toggle of el.addToList.querySelectorAll("input[data-folder]")) {
      const boxes = folderBoxes(toggle);
      const ticked = boxes.filter((box) => box.checked).length;
      toggle.disabled = boxes.length === 0;
      toggle.checked = ticked > 0 && ticked === boxes.length;
      toggle.indeterminate = ticked > 0 && ticked < boxes.length;
    }
    el.addToApplyBtn.disabled = checked.size === 0;
    el.addToCreateBtn.disabled = !el.addToNewName.value.trim();
  }

  // The backend's tree (`tree`): each folder's row, then its playlists,
  // indented by depth as in the sidebar.
  function render(data) {
    const byId = new Map(data.items.map((item) => [item.playlistId, item]));
    const rows = [];
    for (const entry of data.tree) {
      if (entry.kind === "folder") {
        const folder = cloneTemplate(document, "tplAddToFolderItem");
        folder.querySelector(".add-to-item").style.setProperty("--list-depth", String(entry.depth));
        folder.querySelector(".add-to-name").textContent = entry.name;
        const toggle = folder.querySelector("input");
        toggle.dataset.folder = entry.id;
        toggle.dataset.playlistIds = JSON.stringify(entry.playlistIds);
        toggle.setAttribute("aria-label", t("ui-playlist-import-group-select-all", { group: entry.name }));
        rows.push(folder);
        continue;
      }
      const item = byId.get(entry.id);
      if (!item) continue;
      const row = cloneTemplate(document, "tplAddToItem");
      row.querySelector(".add-to-item").classList.add("list-tree-indent");
      row.querySelector(".add-to-item").style.setProperty("--list-depth", String(entry.depth));
      const box = row.querySelector("input");
      const all = item.state === "all";
      box.value = item.playlistId;
      box.dataset.playlist = "";
      box.checked = all || checked.has(item.playlistId);
      box.disabled = all;
      box.indeterminate = item.state === "some" && !checked.has(item.playlistId);
      row.querySelector(".add-to-name").textContent = item.name;
      row.querySelector(".add-to-note").textContent = item.noteText;
      rows.push(row);
    }
    if (!rows.length) {
      const empty = cloneTemplate(document, "tplMutedListItem");
      empty.textContent = t("ui-add-to-empty");
      rows.push(empty);
    }
    el.addToList.replaceChildren(...rows);
    sync();
  }

  async function createNew() {
    const name = el.addToNewName.value.trim();
    if (!name || !request) return;
    el.addToCreateBtn.disabled = true;
    const { load, create } = request;
    const id = await create(name);
    if (!id || !dialog.isOpen()) {
      sync();
      return;
    }
    el.addToNewName.value = "";
    checked.add(id);
    render(await load());
  }

  el.addToList.addEventListener("change", (event) => {
    const box = event.target.closest?.("input[type='checkbox']");
    if (!box) return;
    const boxes = box.dataset.folder !== undefined ? folderBoxes(box) : [box];
    for (const each of boxes) {
      each.checked = box.checked;
      each.indeterminate = false;
      if (box.checked) checked.add(each.value);
      else checked.delete(each.value);
    }
    sync();
  });
  el.addToNewName.addEventListener("input", sync);
  el.addToCreateBtn.addEventListener("click", () => createNew());
  // In list order.
  el.addToApplyBtn.addEventListener("click", () => close(
    [...el.addToList.querySelectorAll("input[data-playlist]:checked:not(:disabled)")].map((box) => box.value),
  ));
  el.addToCancelBtn.addEventListener("click", () => close(null));
  document.addEventListener("keydown", (event) => {
    if (!dialog.isOpen()) return;
    if (event.key === "Enter" && event.target === el.addToNewName) {
      event.preventDefault();
      createNew();
    }
  });

  return {
    isOpen: dialog.isOpen,
    close,
    async open({ count = 0, load, create }) {
      close();
      checked = new Set();
      el.addToNewName.value = "";
      el.addToTitle.textContent = tCount("ui-add-to-title-count", count);
      render(await load());
      request = { load, create };
      return dialog.open(el.addToList.querySelector("input:not(:disabled)") || el.addToNewName);
    },
  };
}

// Builds the wire payload for add_track_candidates_to_playlists from a UI track object,
// keeping only the fields AddTrackCandidate (backend/src/models/playlists.rs) declares, so the
// UI's own row fields never reach the backend's strict types.
export function toAddTrackCandidatePayload(track) {
  return {
    // Backend's AddTrackCandidate.track_id declares `id` as a serde alias of
    // `trackId` -- sending both keys at once (even one as null) makes serde
    // reject the request with "duplicate field trackId", so only one may go out.
    trackId: track?.trackId ?? track?.id ?? null,
    localTrackId: track?.localTrackId ?? null,
    title: track?.title ?? "",
    artist: track?.artist ?? "",
    album: track?.album ?? null,
    // `bpm`: Option<f64>. A 0 isn't a BPM: it would be stored as one.
    bpm: track?.bpm > 0 ? track.bpm : null,
    filePath: track?.filePath ?? null,
    fileSizeBytes: track?.fileSizeBytes ?? null,
    trackNumber: track?.trackNumber ?? null,
    key: track?.key ?? null,
    formatExt: track?.formatExt ?? null,
    sampleRateHz: track?.sampleRateHz ?? null,
    bitDepth: track?.bitDepth ?? null,
    bitrateKbps: track?.bitrateKbps ?? null,
    usbAnalysisPath: track?.usbAnalysisPath ?? null,
    usbRoot: track?.usbRoot ?? null,
    usbRootValid: !!track?.usbRootValid
  };
}

// An add's per-candidate resolutions, onto the rows it was sent from: each
// row learns its local track id, and a listed file given its library row
// shows that row in place of its own.
// The progress bar's texts for adding tracks to a playlist, shared by every add.
export function addTracksProgressTexts() {
  return {
    working: t("ui-playlist-add-adding"),
    done: t("ui-playlist-add-progress-done"),
    failed: t("ui-playlist-add-progress-failed")
  };
}

export function applyAddResolutions(ctx, tracks, resolutions) {
  (resolutions || []).forEach((resolution, i) => {
    const resolvedId = resolution?.trackId;
    if (!resolvedId) return;
    if (resolution.track) ctx.showTrackRow(resolution.track, { replaces: resolution.previousId });
    if (tracks?.[i]) tracks[i].localTrackId = resolvedId;
  });
}
