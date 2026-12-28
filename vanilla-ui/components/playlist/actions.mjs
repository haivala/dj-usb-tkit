import { createAppTrackListController } from "../track-list/track_list_controller.mjs";
import { applyPlaylistReorderLockToGrid } from "../shared/export_reorder_lock.mjs";
import { catchErr, cloneTemplate, cssEscape, errorText, renderEmptyState } from "../../ui_utils.mjs";
import { t, tCount } from "../../ui_texts.mjs";
import { clearTrackSort } from "../track-list/track_sort.mjs";
import { addTracksProgressTexts, applyAddResolutions, toAddTrackCandidatePayload } from "../shared/add_to_playlists.mjs";

const PLAYLIST_LOAD_LIMIT_DEFAULT = 60;

export function renderPlaylistList(ctx) {
  const { state, el, document } = ctx;
  // A rebuild would drop an open rename field (a double-click's first click
  // switches view, which re-renders); the rename re-renders when it closes.
  if (el.navPlaylistList.querySelector(".nav-rename-input")) return;
  el.navPlaylistList.querySelectorAll(".nav-playlist-item").forEach((item) => item.closest("li")?.remove());
  // A closing name field keeps its row until the click that closed it is done.
  el.navPlaylistList.querySelectorAll(".nav-new-input-wrap:not(.closing)").forEach((wrap) => wrap.remove());

  // The backend's rows: the tree top first, a collapsed folder's children left out.
  const playlists = new Map(state.playlists.map((playlist) => [playlist.id, playlist]));
  const folders = new Map(state.playlistFolders.map((folder) => [folder.id, folder]));
  for (const row of state.playlistSidebar) {
    const isFolder = row.kind === "folder";
    const entry = isFolder ? folders.get(row.id) : playlists.get(row.id);
    if (!entry) continue;
    const li = cloneTemplate(document, isFolder ? "tplNavFolderItem" : "tplNavPlaylistItem");
    li.dataset.treeKind = row.kind;
    li.dataset.treeId = row.id;
    li.dataset.depth = String(row.depth);
    li.style.setProperty("--nav-depth", String(row.depth));
    const btn = li.firstElementChild;
    if (isFolder) {
      fillPlaylistFolderSidebarItem(btn, entry);
    } else {
      btn.dataset.playlistId = entry.id;
      fillPlaylistSidebarItem(btn, entry, state.playlistUsbExportStatusById?.get(entry.id));
    }
    el.navPlaylistList.appendChild(li);
  }
  ctx.updateActivePlaylistIndicators();
}

function fillPlaylistFolderSidebarItem(item, folder) {
  item.dataset.folderId = folder.id;
  item.classList.toggle("expanded", !folder.collapsed);
  item.setAttribute("aria-expanded", String(!folder.collapsed));
  item.dataset.tooltip = folder.toggleTooltip;
  item.querySelector(".nav-playlist-name").textContent = folder.name;
  item.querySelector(".nav-folder-add").dataset.folderAdd = folder.id;
  item.querySelector(".nav-playlist-rename").dataset.renameFolder = folder.id;
  item.querySelector(".nav-playlist-delete").dataset.deleteFolder = folder.id;
}

// The inline name field (`template`) for a new playlist or folder, first in
// `folderId` (none: the top of the list). `create(name)` saves it.
function promptNewSidebarItem(ctx, { template, folderId, create }) {
  const { el, document, requestAnimationFrameFn } = ctx;
  const existing = el.navPlaylistList.querySelector(".nav-new-input-wrap:not(.closing)");
  if (existing) {
    existing.querySelector(".nav-new-input")?.focus();
    return;
  }

  const wrap = cloneTemplate(document, template);
  const input = wrap.querySelector(".nav-new-input");
  const cancel = wrap.querySelector(".nav-new-cancel");
  const folderLi = folderId
    ? el.navPlaylistList.querySelector(`li[data-tree-kind="folder"][data-tree-id="${cssEscape(folderId)}"]`)
    : null;
  if (folderLi) {
    wrap.style.setProperty("--nav-depth", String(Number(folderLi.dataset.depth || 0) + 1));
    folderLi.after(wrap);
  } else {
    el.navPlaylistList.prepend(wrap);
  }

  // A press on another row closes the field (its blur). Its row stays, empty,
  // until that click is done: removing it at once would move the rows up
  // under the pointer, and the click would land on the next one.
  let pressInList = false;
  const notePress = (event) => {
    pressInList = !wrap.contains(event.target);
  };
  el.navPlaylistList.addEventListener("pointerdown", notePress, true);

  let closed = false;
  const cleanup = () => {
    closed = true;
    el.navPlaylistList.removeEventListener("pointerdown", notePress, true);
    if (!pressInList) {
      wrap.remove();
      return;
    }
    wrap.classList.add("closing");
    const remove = () => wrap.remove();
    document.defaultView.addEventListener("click", remove, { once: true });
    document.defaultView.setTimeout(remove, 1000);
  };

  const submit = createSingleSubmit(() => {
    const name = input.value.trim();
    cleanup();
    if (name) create(name);
  });

  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") { event.preventDefault(); submit(); }
    if (event.key === "Escape") { event.preventDefault(); cleanup(); }
  });
  // Leaving the field submits -- except towards ×, which cancels. Clicking ×
  // must not take focus (WebKit doesn't focus buttons on click), so its
  // mousedown is suppressed and the input never blurs.
  input.addEventListener("blur", (event) => {
    if (!closed && event.relatedTarget !== cancel) submit();
  });
  cancel.addEventListener("mousedown", (event) => event.preventDefault());
  cancel.addEventListener("click", (event) => {
    event.preventDefault();
    cleanup();
  });

  requestAnimationFrameFn(() => input.focus());
}

// The playlist header's Update playlist button: only a playlist imported from
// an M3U file has one (the backend's `canUpdateFromFile`), and its tooltip is
// the backend's `updateTooltip` (the file changed since import, still matches,
// or is gone), which `get_playlist_tracks` computes for the open playlist.
function renderUpdatePlaylistButton(ctx, playlist) {
  const { el } = ctx;
  const show = !!playlist?.canUpdateFromFile;
  el.updatePlaylistBtn.hidden = !show;
  el.updatePlaylistBtn.disabled = !show;
  if (show && playlist.updateTooltip) {
    el.updatePlaylistBtn.dataset.tooltip = playlist.updateTooltip;
  } else {
    delete el.updatePlaylistBtn.dataset.tooltip;
  }
}

// Asks first: an update replaces the playlist's tracks and order with its
// file's (the backend's `updateConfirmText` says so), then reloads the
// playlist from the file and refreshes the list and the open playlist.
export async function updatePlaylistFromFile(ctx, playlistId) {
  const { state, withProgress, command, emitStatus } = ctx;
  if (!playlistId || state.updatingPlaylistId === playlistId) return;
  const playlist = state.playlists.find((p) => p.id === playlistId);
  if (!playlist?.canUpdateFromFile) return;

  const confirmed = await ctx.openConfirmDialog({
    title: t("ui-playlist-update-title"),
    message: playlist.updateConfirmText,
    confirmLabel: t("ui-playlist-update-confirm-label")
  });
  if (!confirmed) return;

  state.updatingPlaylistId = playlistId;
  try {
    const data = await withProgress(
      {
        working: t("ui-playlist-update-progress"),
        done: t("ui-playlist-update-progress-done"),
        failed: t("ui-playlist-update-progress-failed")
      },
      async (progress) => {
        progress(5, t("ui-playlist-update-starting"));
        const result = await command("reload_playlist_from_file", { playlistId });
        applyPlaylistsState(ctx, result);
        if (state.currentPlaylistId === playlistId) {
          progress(80, t("ui-playlist-update-progress-done"));
          await refreshCurrentPlaylistTracks(ctx);
        }
        return result;
      }
    );
    emitStatus(data.statusText, data.failed > 0 ? { level: "error" } : undefined);
  } catch (err) {
    console.error(err);
    emitStatus(errorText(err), { level: "error" });
  } finally {
    state.updatingPlaylistId = null;
  }
}

// The selected sidebar folder, while it still exists; else null.
function selectedPlaylistFolderId(ctx) {
  const { state } = ctx;
  return state.playlistFolders.some((f) => f.id === state.selectedPlaylistFolderId)
    ? state.selectedPlaylistFolderId
    : null;
}

// A new playlist, first in `folderId` (a folder's +), else in the selected
// folder, else at the top.
export function promptNewPlaylist(ctx, folderId = selectedPlaylistFolderId(ctx)) {
  promptNewSidebarItem(ctx, {
    template: "tplNavNewPlaylist",
    folderId,
    create: (name) => {
      // Kept while saving, so a click on another playlist opens it only after.
      const creating = createPlaylist(ctx, name, folderId)
        .catch(catchErr(ctx.emitStatus))
        .finally(() => {
          if (ctx.state.playlistCreating === creating) ctx.state.playlistCreating = null;
        });
      ctx.state.playlistCreating = creating;
    }
  });
}

// A new folder, first in the selected folder, else at the top.
export function promptNewPlaylistFolder(ctx) {
  const parentId = selectedPlaylistFolderId(ctx);
  promptNewSidebarItem(ctx, {
    template: "tplNavNewFolder",
    folderId: parentId,
    create: (name) => {
      ctx.command("create_playlist_folder", parentId ? { name, parentId } : { name })
        .then((data) => {
          applyPlaylistsState(ctx, data);
          ctx.emitStatus(data.statusText);
        })
        .catch(catchErr(ctx.emitStatus));
    }
  });
}

// Swaps the sidebar row `item` for a name field; `save(newName)` runs when
// the name changed, then the list redraws and `after()` runs.
function startSidebarRename(ctx, item, originalName, save, after = () => {}) {
  const { document, requestAnimationFrameFn, emitStatus } = ctx;
  const input = cloneTemplate(document, "tplNavRenameInput");
  input.value = originalName;
  const itemContent = [...item.childNodes];
  item.replaceChildren(input);

  let finished = false;
  const finish = async (keep) => {
    if (finished) return;
    finished = true;
    const newName = input.value.trim();
    if (keep && newName && newName !== originalName) {
      try {
        await save(newName);
      } catch (err) {
        console.error("rename failed:", err);
        emitStatus(errorText(err));
      }
    }
    item.replaceChildren(...itemContent);
    renderPlaylistList(ctx);
    after();
  };

  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") { event.preventDefault(); finish(true); }
    if (event.key === "Escape") { event.preventDefault(); finish(false); }
  });
  input.addEventListener("blur", () => finish(true));

  requestAnimationFrameFn(() => {
    input.focus();
    input.select();
  });
}

export function startPlaylistRename(ctx, playlistId) {
  const { state, el, command } = ctx;
  const playlist = state.playlists.find((item) => item.id === playlistId);
  if (!playlist) return;
  const item = el.navPlaylistList.querySelector(`.nav-playlist-item[data-playlist-id="${cssEscape(playlistId)}"]`);
  if (!item) return;

  startSidebarRename(
    ctx,
    item,
    playlist.name,
    async (name) => applyPlaylistsState(ctx, await command("rename_playlist", { playlistId, name })),
    () => {
      const current = state.playlists.find((entry) => entry.id === playlistId) || playlist;
      if (state.activeTab === playlistId) {
        el.playlistPanelTitle.textContent = current.name;
        renderPlaylistExportStatus(ctx, current);
      }
      // The badge and the selection bars' "+ Add to ‹name›".
      if (getCurrentPlaylist(ctx)?.id === playlistId) ctx.updateModeText();
    }
  );
}

export function startPlaylistFolderRename(ctx, folderId) {
  const { state, el, command } = ctx;
  const folder = state.playlistFolders.find((entry) => entry.id === folderId);
  const item = el.navPlaylistList.querySelector(`.nav-folder-item[data-folder-id="${cssEscape(folderId)}"]`);
  if (!folder || !item) return;
  startSidebarRename(ctx, item, folder.name, async (name) =>
    applyPlaylistsState(ctx, await command("rename_playlist_folder", { folderId, name }))
  );
}

// Deletes the folder only: what it holds moves up one level (the backend's).
export async function deletePlaylistFolder(ctx, folderId) {
  const { state, openConfirmDialog, command, emitStatus } = ctx;
  const folder = state.playlistFolders.find((entry) => entry.id === folderId);
  if (!folder) return;
  const confirmed = await openConfirmDialog({
    title: t("ui-sidebar-folder-delete-title"),
    message: folder.deleteConfirmText,
    confirmLabel: t("ui-common-delete")
  });
  if (!confirmed) return;
  const data = await command("delete_playlist_folder", { folderId });
  applyPlaylistsState(ctx, data);
  emitStatus(data.statusText);
}

// A folder click: selects it (New folder goes inside it) and opens or closes it.
export async function togglePlaylistFolder(ctx, folderId) {
  const folder = ctx.state.playlistFolders.find((entry) => entry.id === folderId);
  if (!folder) return;
  ctx.state.selectedPlaylistFolderId = folderId;
  applyPlaylistsState(ctx, await ctx.command("set_playlist_folder_collapsed", {
    folderId,
    collapsed: !folder.collapsed
  }));
}

// Sidebar drag: `item` goes before or after `target`, or inside the folder
// `target`. The tree is the library's own; it never changes the USB.
export async function movePlaylistTreeItem(ctx, item, target, placement) {
  try {
    applyPlaylistsState(ctx, await ctx.command("move_playlist_tree_item", { item, target, placement }));
  } catch (err) {
    ctx.emitStatus(errorText(err));
    await loadPlaylists(ctx);
  }
}

// The export status line, the backend's: the playlist's PlaylistUsbExportStatus
// line while it has one (it says whether the playlist is on the selected USB),
// else the playlist's own. Its tooltip is the drive's mount path when the line
// names the drive instead.
function renderPlaylistExportStatus(ctx, playlist) {
  const status = ctx.el.playlistExportStatus;
  const usbStatus = ctx.state.playlistUsbExportStatusById?.get(playlist?.id);
  status.textContent = usbStatus?.exportStatusText || playlist?.exportStatusText || "";
  if (playlist?.exportStatusTooltip) {
    status.dataset.tooltip = playlist.exportStatusTooltip;
  } else {
    delete status.dataset.tooltip;
  }
}

// Re-render the open playlist's export status line, e.g. after a USB scan
// changed whether it is on the connected stick.
export function renderOpenPlaylistExportStatus(ctx) {
  const { state } = ctx;
  const playlist = state.playlists.find((item) => item.id === state.activeTab);
  if (playlist) renderPlaylistExportStatus(ctx, playlist);
}

// The backend's rows replace every stored field (an unset one comes as null);
// what a playlist's track list loaded onto it (its tracks, totals) is kept, so
// a re-read after a change doesn't empty the open playlist.
export async function loadPlaylists(ctx) {
  const data = await ctx.command("list_playlists");
  applyPlaylistsState(ctx, data);
  ctx.startupSnapshotRecorder?.recordPlaylists(data);
}

// The playlists as the backend has them, with their export status against the
// selected USB: what list_playlists answers, and every command that changes the
// playlists answers with them too.
export function applyPlaylistsState(ctx, data) {
  const loaded = new Map(ctx.state.playlists.map((playlist) => [playlist.id, playlist]));
  ctx.state.playlists = data.playlists.map((playlist) => ({
    tracks: [],
    ...loaded.get(playlist.id),
    ...playlist,
  }));
  ctx.state.playlistFolders = data.folders;
  ctx.state.playlistSidebar = data.sidebar;
  // Draws the sidebar, the export button and the open playlist's status line.
  ctx.applyPlaylistUsbExportStatus(data.playlistUsbExportStatus);
  // The active playlist's name is known now (or changed): the header and the
  // rows' "+" say it.
  ctx.updateModeText();
}

// Column-sort on the app playlist tracklist is a free, reversible view-only
// action while browsing (it never touches the backend on its own) -- the
// currently active sort only becomes the playlist's real (and thus exported)
// order at two points: navigating away from the playlist, and exporting it.
// Both call this with the playlist the sort belongs to.
export async function commitActivePlaylistSort(ctx, playlistId) {
  const { state, command } = ctx;
  // Read the active sort *before* clearing -- clearPlaylistTrackSort deletes
  // the same state.
  const sort = ctx.tableSortState.playlistTracksBody || null;
  clearPlaylistTrackSort(ctx);
  const playlist = state.playlists.find((p) => p.id === playlistId);
  if (!playlistId || !playlist || !sort?.key) return;
  // Sort-commit mode: the backend reorders the whole playlist by these keys
  // (same comparator get_playlist_tracks uses) and persists it as the new
  // position order -- no need for the client to hold every track. It leaves
  // the order alone while the playlist's export can't change it on the USB.
  // The reorder cleared the playlist's last export.
  applyPlaylistsState(ctx, await command("reorder_playlist_tracks", {
    playlistId,
    sortBy: sort.key,
    sortDir: sort.dir || "asc",
  }));
}

export function updatePlaylistExportButtons(ctx) {
  const { state, el } = ctx;
  const current = getCurrentPlaylist(ctx);
  const status = state.playlistUsbExportStatusById.get(current?.id);

  if (status) {
    el.exportPlaylistBtn.textContent = status.exportButtonText;
    el.exportPlaylistBtn.dataset.tooltip = status.exportButtonTitle;
  }

  // Offer analysis for any playlist track the backend flags as not yet
  // analysis-ready, regardless of where the file lives (a library track
  // imported from a folder on a USB stick is `isUsbPath` but still analyzable).
  // The backend export gate (ensure_playlist_tracks_analysis_ready) is the
  // hard safety net.
  // Count of not-yet-analysis-ready tracks over the WHOLE playlist, computed
  // server-side (get_playlist_tracks -> unanalyzedCount, with the button's
  // label and tooltip) -- the client only holds a page, so it can't count them
  // itself.
  const unanalyzedCount = current?.unanalyzedCount || 0;
  const showAnalyzeMissing = unanalyzedCount > 0;
  el.analyzePlaylistMissingBtn.disabled = !showAnalyzeMissing;
  el.analyzePlaylistMissingBtn.hidden = !showAnalyzeMissing;
  el.analyzePlaylistMissingBtn.textContent = current?.analyzeMissingLabel || "";
  el.analyzePlaylistMissingBtn.dataset.tooltip = current?.analyzeMissingTooltip || "";
  el.exportPlaylistBtn.hidden = showAnalyzeMissing;
  renderUpdatePlaylistButton(ctx, current);

  // The Export playlists page: offered while a USB is connected.
  el.exportPlaylistsItem.classList.toggle("hidden", !state.usbRoot || !state.usbRootValid);
  if (state.activeTab === "export-playlists") ctx.renderExportPlaylistsControls();
}

export async function createPlaylist(ctx, name, folderId = null) {
  const { state, withProgress, command, updateModeText, switchView, emitStatus } = ctx;
  if (!name) {
    emitStatus(t("ui-playlist-name-required"));
    return;
  }

  const texts = {
    working: t("ui-playlist-create-progress"),
    done: t("ui-playlist-create-progress-done"),
    failed: t("ui-playlist-create-progress-failed")
  };
  const created = await withProgress(texts, async (progress) => {
    progress(35, t("ui-playlist-create-saving"));
    const playlist = await command("create_playlist", folderId ? { name, folderId } : { name });
    applyPlaylistsState(ctx, playlist);
    // The new playlist becomes the active one.
    state.currentPlaylistId = playlist.playlistId;
    updateModeText();
    await switchView(playlist.playlistId);
    return playlist;
  });

  emitStatus(created.statusText);
}

// [kind, group label key]
const PLAYLIST_IMPORT_KINDS = [
  ["playlist", "ui-playlist-import-group-playlists"],
  ["crate", "ui-playlist-import-group-crates"],
  ["history", "ui-playlist-import-group-history"]
];

// Pick any number of playlists / crates / history sessions from a detected
// rekordbox or Mixxx library and import each as a local playlist (the backend
// imports their tracks too, one list after another, and totals the outcome),
// then open the first one imported.
export async function importExternalPlaylist(ctx) {
  const { state, withProgress, command, updateModeText, switchView, emitStatus } = ctx;

  // Each detected library is offered; importing turns its source chip on.
  const sources = ctx.detectedExternalLibraries();
  const listed = await Promise.all(sources.map(async (source) => {
    const { path } = source;
    try {
      const data = await command(source.listPlaylistsCommand, { path });
      return { items: data.items.map((item) => ({ ...item, source, path })), tree: data.tree };
    } catch (err) {
      emitStatus(errorText(err));
      return null;
    }
  }));
  // A column per library, its lists grouped by kind; its playlists in the
  // library's folders, as the backend's `tree` lays them out.
  const columns = sources.map((source, index) => ({
    label: source.label,
    groups: PLAYLIST_IMPORT_KINDS.map(([kind, kindLabelKey]) => ({
      label: t(kindLabelKey),
      tree: kind === "playlist" ? listed[index]?.tree : null,
      items: (listed[index]?.items || [])
        .filter((item) => item.kind === kind)
        // The backend's note: the track count, and the playlist an earlier
        // import made, which importing the list again updates.
        .map((item) => ({ ...item, sourceLabel: source.label, note: item.noteText }))
    }))
  }));
  if (!columns.some((column) => column.groups.some((group) => group.items.length))
    && listed.includes(null)) {
    // Keep a listing error on the status line rather than hiding it. Without
    // one the dialog still opens: its M3U rows need no library.
    emitStatus(t("ui-playlist-import-none-found"));
  }

  const choice = await ctx.playlistImportDialog.open({ columns });
  if (!choice) return;
  if (choice.m3u) return importM3uPlaylists(ctx, choice.m3u);
  const chosen = choice;

  // `results` follows `chosen`: each list's playlist, or why it failed (the
  // backend logged each failure).
  let data = null;
  const done = [];
  try {
    const library = chosen.length === 1 ? chosen[0].source.label : null;
    const texts = library != null
      ? {
          working: t("ui-playlist-import-one-progress", { library }),
          done: t("ui-playlist-import-one-progress-done", { library }),
          failed: t("ui-playlist-import-one-progress-failed", { library })
        }
      : {
          working: tCount("ui-playlist-import-many-progress", chosen.length),
          done: tCount("ui-playlist-import-many-progress-done", chosen.length),
          failed: tCount("ui-playlist-import-many-progress-failed", chosen.length)
        };
    await withProgress(
      texts,
      async (progress) => {
        progress(5, chosen.length === 1
          ? t("ui-playlist-import-one-starting", { name: chosen[0].name })
          : t("ui-playlist-import-many-starting"));
        data = await command("import_external_playlists", {
          items: chosen.map((item) => ({
            library: item.source.library,
            name: item.name,
            path: item.path,
            kind: item.kind,
            id: item.id
          }))
        });
        for (const [index, outcome] of data.results.entries()) {
          if (outcome.playlist) done.push({ item: chosen[index], result: outcome.playlist });
        }
        // None imported: the status line says why.
        if (!done.length) throw new Error(data.statusText);
        applyPlaylistsState(ctx, data);
        // The imported tracks belong to those libraries: show them in the library too.
        const imported = [...new Set(done.map(({ item }) => item.source))];
        for (const source of imported) await ctx.showExternalLibrary(source.library);
        // Re-detect: each library now counts as imported, unlocking its chip.
        for (const source of imported) await ctx.detectExternalLibrary(source.library);
        await ctx.resetAndLoadLibraryTracks(state.libraryQuery);
        state.currentPlaylistId = done[0].result.playlistId;
        updateModeText();
        await switchView(done[0].result.playlistId);
      }
    );
  } catch (err) {
    emitStatus(errorText(err));
    return;
  }

  // The files it couldn't find and the lists that failed are in the Event Log
  // already: the backend logged them.
  emitStatus(data.statusText);
  await ctx.resolveImportConflicts(data.conflicts);
}

/// The dialog's M3U rows: `pick` is the pick command ("pick_m3u_files" or
/// "pick_m3u_folder"). The paths go to the backend unchanged.
export async function importM3uPlaylists(ctx, pick) {
  const { command, withProgress, emitStatus, updateModeText, switchView, state } = ctx;

  let files;
  try {
    // The pickers answer a bare path (list), as the USB folder picker does.
    if (pick === "pick_m3u_folder") {
      const folder = await ctx.invoke(pick);
      if (!folder) return;
      files = [String(folder)];
    } else {
      files = (await ctx.invoke(pick)) || [];
      if (!files.length) return;
    }
  } catch (err) {
    // The picker failing is worth the Event Log: the dialog is already gone.
    console.error(err);
    emitStatus(errorText(err), { level: "error" });
    return;
  }

  let data = null;
  try {
    await withProgress(
      {
        working: t("ui-playlist-import-m3u-progress"),
        done: t("ui-playlist-import-m3u-progress-done"),
        failed: t("ui-playlist-import-m3u-progress-failed")
      },
      async (progress) => {
        progress(5, t("ui-playlist-import-m3u-starting"));
        data = await command("import_m3u_playlists", { files });
        // None imported: the status line says why.
        if (!data.playlistIds.length) throw new Error(data.statusText);
        applyPlaylistsState(ctx, data);
        await ctx.resetAndLoadLibraryTracks(state.libraryQuery);
        state.currentPlaylistId = data.playlistIds[0];
        updateModeText();
        await switchView(data.playlistIds[0]);
      }
    );
  } catch (err) {
    console.error(err);
    emitStatus(errorText(err), { level: "error" });
    return;
  }

  emitStatus(data.statusText);
}

export async function deletePlaylist(ctx, playlistId) {
  const { state, openConfirmDialog, command, updateModeText, switchView, emitStatus } = ctx;

  if (!playlistId || state.deletingPlaylistId === playlistId) return;
  const playlist = state.playlists.find((p) => p.id === playlistId);
  if (!playlist) return;

  const confirmed = await openConfirmDialog({
    title: t("ui-playlist-delete-title"),
    message: playlist.deleteConfirmText,
    confirmLabel: t("ui-common-delete")
  });
  if (!confirmed) return;

  state.deletingPlaylistId = playlistId;
  try {
    const data = await command("delete_playlist", { playlistId });
    if (!data.deleted) {
      emitStatus(data.statusText);
      return;
    }
    applyPlaylistsState(ctx, data);
    if (state.currentPlaylistId === playlistId) {
      state.currentPlaylistId = state.playlists[0]?.id || null;
    }
    updateModeText();
    await switchView(state.currentPlaylistId || "library");
    emitStatus(data.statusText);
  } finally {
    state.deletingPlaylistId = null;
  }
}

export async function addTracksToCurrentPlaylist(ctx, tracks) {
  const { state, withProgress, command, emitStatus } = ctx;

  const playlist = requireCurrentPlaylist(ctx);
  if (!playlist) return;
  if (!tracks.length) {
    emitStatus(t("ui-playlist-add-none-resolved"));
    return;
  }

  const result = await withProgress(addTracksProgressTexts(), async (progress) => {
    progress(25, t("ui-playlist-add-resolving"));
    const add = await command("add_track_candidates_to_playlists", {
      playlistIds: [playlist.id],
      tracks: tracks.map(toAddTrackCandidatePayload),
      usbRoot: state.usbRoot || null,
      usbRootValid: !!state.usbRootValid
    });
    applyAddResolutions(ctx, tracks, add.resolutions);
    if (!add.resolved) {
      return add;
    }
    // The add cleared the playlist's last export.
    applyPlaylistsState(ctx, add);
    progress(80, t("ui-playlist-add-refreshing"));
    await refreshCurrentPlaylistTracks(ctx);
    return add;
  });
  if (!result.resolved) {
    emitStatus(t("ui-playlist-add-none-resolved"));
    return;
  }
  emitStatus(result.statusText);
}

// Library "Add selected" / "Add all matching": the backend enumerates the
// selection against the current library filter (so a selection spanning pages
// the user scrolled past is not lost), materializes any browse-only rows, and
// appends -- the frontend just forwards the ids / `allMatching` flag.
export async function addLibrarySelectionToCurrentPlaylist(ctx, { trackIds = [], allMatching = false } = {}) {
  const { state, withProgress, command, emitStatus } = ctx;

  const playlist = requireCurrentPlaylist(ctx);
  if (!playlist) return;
  if (!allMatching && !trackIds.length) {
    emitStatus(t("ui-playlist-add-select-first"));
    return;
  }

  const add = await withProgress(addTracksProgressTexts(), async (progress) => {
    progress(30, t("ui-playlist-add-adding"));
    return command("add_library_selection_to_playlists", {
      playlistIds: [playlist.id],
      query: state.libraryQuery,
      trackIds: allMatching ? [] : trackIds,
      allMatching
    });
  });

  if (!add.resolved) {
    emitStatus(t("ui-playlist-add-none-resolved"));
    return;
  }
  // The add cleared the playlist's last export.
  applyPlaylistsState(ctx, add);
  await refreshCurrentPlaylistTracks(ctx);
  emitStatus(add.statusText);
}

function createSingleSubmit(handler) {
  let submitted = false;
  return () => {
    if (submitted) return false;
    submitted = true;
    handler();
    return true;
  };
}

// Name, "exported to USB" mark and delete button of a sidebar playlist item.
// `usbStatus` is the playlist's backend PlaylistUsbExportStatus, whose
// `markLabel` says whether there is a mark and what it means.
function fillPlaylistSidebarItem(item, playlist, usbStatus) {
  item.querySelector(".nav-playlist-name").textContent = playlist.name;
  const status = item.querySelector(".nav-playlist-status");
  const label = usbStatus?.markLabel;
  status.classList.toggle("exported", !!label);
  status.textContent = label ? "✓" : "";
  // No tooltip: hovering the row swaps the mark for the rename/delete buttons.
  if (label) {
    status.setAttribute("aria-label", label);
  } else {
    status.removeAttribute("aria-label");
  }
  item.querySelector(".nav-playlist-rename").dataset.renamePlaylist = playlist.id;
  item.querySelector(".nav-playlist-delete").dataset.deletePlaylist = playlist.id;
}

// The playlist's track count and size come from the backend, over the whole
// playlist and ignoring the search (what an export copies), with its first page
// (`listSummaryText`). The total time is under the table, not repeated here.
function updatePlaylistPanelTitle(ctx, playlist) {
  const { el } = ctx;
  if (!playlist) return;
  const parts = [playlist.name];
  if (playlist.listSummaryText && playlist.listTrackCount > 0) parts.push(`· ${playlist.listSummaryText}`);
  // Backend-derived from where the playlist was imported (see list_playlists).
  if (playlist.importedFrom) parts.push(t("ui-playlist-imported-from", { library: playlist.importedFrom }));
  el.playlistPanelTitle.textContent = parts.join(" ");
  renderPlaylistExportSpace(ctx, playlist);
}

// Ask for the export estimate once the track list is shown, without awaiting
// it, so it never holds the list up. Only the newest answer lands (a per-
// playlist request count), and it is kept with the USB it was made for, so a
// switched stick never shows another stick's numbers. A failed or missing
// estimate just leaves the line hidden.
// What export puts on the selected USB changed (another USB, its Player
// formats, a track's transcodes): the open playlist is read again, so its
// FMT column and export line follow.
export function reloadPlaylistForUsb(ctx) {
  const playlist = getCurrentPlaylist(ctx);
  if (playlist && ctx.playlistTracksCtl.scopeId === playlist.id) ctx.playlistTracksCtl.reload();
}

export function refreshPlaylistExportSpace(ctx) {
  const { state } = ctx;
  const playlist = getCurrentPlaylist(ctx);
  if (!playlist || !state.usbRoot || !state.usbRootValid) return;
  const seq = (playlist.exportSpaceSeq = (playlist.exportSpaceSeq || 0) + 1);
  const usbRoot = state.usbRoot;
  Promise.resolve()
    .then(() => ctx.command("get_playlist_export_space", { playlistId: playlist.id, usbRoot }))
    .then((data) => {
      if (seq !== playlist.exportSpaceSeq) return;
      // A playlist list reload may have swapped the object; land on the open one.
      const current = getCurrentPlaylist(ctx);
      if (current?.id !== playlist.id) return;
      current.exportSpace = data?.exportSpace ? { ...data.exportSpace, usbRoot } : null;
      renderPlaylistExportSpace(ctx, current);
    })
    .catch((err) => console.warn("get_playlist_export_space failed:", err));
}

// What exporting the playlist to the connected USB would copy, against its
// free space -- `exportSpace` from get_playlist_export_space (the backend
// decides whether it fits and counts the tracks the USB audio formats
// don't allow). Hidden without a USB or an estimate.
function renderPlaylistExportSpace(ctx, playlist) {
  const { state, el } = ctx;
  const space = state.usbRoot && state.usbRootValid && playlist.listTrackCount > 0
    && playlist.exportSpace?.usbRoot === state.usbRoot
    ? playlist.exportSpace
    : null;
  el.playlistExportSpace.classList.toggle("hidden", !space);
  renderPlaylistFormatWarning(ctx, space);
  if (!space) return;
  el.playlistExportSpace.textContent = space.summaryText;
  el.playlistExportSpace.classList.toggle("is-warning", !space.fits);
}

// What the USB audio formats mean for this playlist's export: the
// backend's `formatNotice` ("2 tracks will be converted to MP3 320 on
// export"), a warning when it blocks the export.
function renderPlaylistFormatWarning(ctx, space) {
  const { el } = ctx;
  const notice = space?.formatNotice || "";
  el.playlistFormatWarning.classList.toggle("hidden", !notice);
  el.playlistFormatWarning.classList.toggle("is-warning", !!space?.formatNoticeBlocks);
  el.playlistFormatWarning.textContent = notice;
}

export function populatePlaylistPanel(ctx, playlist) {
  const { state, el } = ctx;
  if (!playlist) return;
  updatePlaylistPanelTitle(ctx, playlist);
  renderPlaylistExportStatus(ctx, playlist);
  updatePlaylistExportButtons(ctx);
  el.playlistSearchInput.value = state.playlistTrackSearch;
}

export function getCurrentPlaylist(ctx) {
  const { state } = ctx;
  return state.playlists.find((p) => p.id === state.currentPlaylistId) || null;
}

function requireCurrentPlaylist(ctx) {
  const p = getCurrentPlaylist(ctx);
  if (p) return p;
  ctx.emitStatus(t("ui-playlist-none-active"));
  return null;
}

export function clearPlaylistTrackSort(ctx) {
  clearTrackSort(
    ctx.tableSortState,
    "playlistTracksBody",
    ctx.el.playlistTracksBody.closest("[data-track-grid]")
  );
}

export function isPlaylistSortActive(ctx) {
  return !!ctx.tableSortState.playlistTracksBody;
}

// The app-playlist track table's data layer -- server-paginated + searched +
// sorted via `get_playlist_tracks`, same as the other three views. `ctl.items`
// is backed by `getCurrentPlaylist().tracks` (the loaded page(s)). A column
// sort is still a *reversible view op* while browsing -- it re-queries page 1
// sorted, and only becomes the playlist's persisted order when
// `commitActivePlaylistSort` fires on navigate-away/export (which sends the
// sort params to the backend, so it reorders the whole playlist, not just what
// was loaded). Drag-reorder sends a single-move to the backend for the same
// reason.
export function createPlaylistTracksController(ctx) {
  const ctl = createAppTrackListController(ctx, {
    bodyId: "playlistTracksBody",
    selectionView: "playlist",
    pageSize: PLAYLIST_LOAD_LIMIT_DEFAULT,
    getElements: () => ({
      body: ctx.el.playlistTracksBody,
      wrap: ctx.el.playlistTableWrap,
      durationTarget: ctx.el.playlistTotalDuration,
    }),
    fetchPage: ({ scopeId, query, sortBy, sortDir, sortedAs, offset, limit }) =>
      ctx.command("get_playlist_tracks", {
        playlistId: scopeId,
        query,
        sortBy,
        sortDir,
        sortedAs,
        offset,
        limit,
        // Each track then says what export puts on this USB (FMT column).
        usbRoot: ctx.state.usbRootValid ? ctx.state.usbRoot : null,
      }),
    getItems: () => getCurrentPlaylist(ctx)?.tracks || [],
    setItems: (value) => {
      const p = getCurrentPlaylist(ctx);
      if (p) p.tracks = value;
    },
    rowOptions: () => {
      const playlist = getCurrentPlaylist(ctx);
      const lock = playlist
        ? applyPlaylistReorderLockToGrid(
          ctx.el,
          playlist.id,
          { searchActive: !!ctl.query },
          ctx.state.playlistUsbExportStatusById,
        )
        : {};
      return {
        selectedIds: ctx.state.trackSelections.playlist.ids,
        origin: "local",
        secondaryActionType: "play-library",
        actionLabel: "×",
        actionType: "remove-playlist-track",
        reservesDragColumn: true,
        enableDragReorder: lock.enableDragReorder,
        dragDisabledTooltip: lock.dragDisabledTooltip,
      };
    },
    onResponse: (data) => {
      const p = getCurrentPlaylist(ctx);
      if (p) {
        p.totalDurationMs = data.totalDurationMs;
        p.durationUnknownCount = data.durationUnknownCount;
        p.unanalyzedCount = data.unanalyzedCount;
        p.analyzeMissingLabel = data.analyzeMissingLabel;
        p.analyzeMissingTooltip = data.analyzeMissingTooltip;
        // The Update playlist button's tooltip: the file changed, matches, or is gone.
        p.updateTooltip = data.updateTooltip;
        // Whole-playlist count from the backend, not just the loaded page(s).
        p.trackCount = data.total;
        p.listTrackCount = data.listTrackCount;
        p.listSummaryText = data.listSummaryText;
      }
      // Reveal the table wrap *before* the rows are built: a
      // waveform canvas measured while an ancestor is `display:none` (the
      // empty-state chrome still applied from a previously-selected empty
      // playlist) sizes to 1x1 and is never repainted when the wrap is later
      // shown, leaving every waveform blank. renderPlaylistPanelChrome() in
      // onPage still owns the authoritative empty/non-empty state afterwards.
      const hasTracks = data.listTrackCount > 0 || data.total > 0
        || data.items.length > 0;
      ctx.el.playlistTableWrap.classList.toggle("hidden", !hasTracks);
      ctx.el.playlistTotalDuration.classList.toggle("hidden", !hasTracks);
    },
    onPage: (_page, { first }) => {
      renderPlaylistPanelChrome(ctx);
      if (first) refreshPlaylistExportSpace(ctx);
    },
  });
  return ctl;
}

// The "add tracks" screen of an empty playlist, or the table and the
// controls that go with it. Empty only once this playlist's tracks have
// loaded and it has none at all: while they load the table shows "Loading
// tracks…", and a search that matches nothing still leaves tracks to search.
function renderPlaylistEmptyState(ctx, playlist) {
  const { state, el, playlistTracksCtl } = ctx;
  const loaded = playlistTracksCtl.scopeId === playlist.id && !playlistTracksCtl.loading;
  const empty = loaded && playlistTracksCtl.total === 0 && !(playlist.listTrackCount > 0);
  el.playlistEmptyState.replaceChildren();
  if (empty) {
    // With a USB selected, its playlists are the tracks to add; without
    // one, the USB view is where to select it.
    const hasUsb = !!state.usbRoot && !!state.usbRootValid;
    renderEmptyState(el.playlistEmptyState, {
      icon: "♫",
      heading: t("ui-playlist-empty-heading"),
      actionLabel: t("ui-common-media-library"),
      onAction: () => ctx.switchView("library").catch((err) => console.error(err)),
      extraActions: [{
        label: t(hasUsb ? "ui-common-usb-playlists" : "ui-common-usb"),
        onAction: () => ctx.switchView(hasUsb ? "usb-playlists" : "usb").catch((err) => console.error(err)),
      }],
    });
  }
  el.playlistTableWrap.classList.toggle("hidden", empty);
  el.playlistTotalDuration.classList.toggle("hidden", empty);
  // Export status says nothing useful about a playlist with no tracks.
  el.playlistExportStatus.classList.toggle("hidden", empty);
  el.playlistSearchInput.closest(".track-toolbar")?.classList.toggle("hidden", empty);
  el.exportPlaylistBtn.closest(".panel-actions")?.classList.toggle("hidden", empty);
}

// Panel glue around the playlist track table that the controller does not own:
// empty state, section visibility, search-input restore, is-analyzing pulse,
// title, export buttons. Run after every (re)render of the list. The sidebar
// isn't rebuilt here: a rebuild on every page load sent the scrolled list back
// to the top while an analysis ran (switchView and updateModeText set its
// marks, and the playlists' own changes rebuild it).
function renderPlaylistPanelChrome(ctx) {
  const { state, el } = ctx;
  const playlist = getCurrentPlaylist(ctx);
  if (!playlist) return;
  renderPlaylistEmptyState(ctx, playlist);
  if (el.playlistSearchInput.value !== state.playlistTrackSearch) {
    el.playlistSearchInput.value = state.playlistTrackSearch;
  }
  for (const id of state.analyzingTrackIds) {
    const row = el.playlistTracksBody.querySelector(
      `.track-grid-row[data-track-id="${cssEscape(id)}"][data-track-origin="local"]`,
    );
    if (row) row.classList.add("is-analyzing");
  }
  updatePlaylistPanelTitle(ctx, playlist);
  updatePlaylistExportButtons(ctx);
  renderUpdatePlaylistButton(ctx, playlist);
}

// Re-render the open playlist's track table from the already-loaded
// `playlist.tracks` (no fetch) -- used when only the view changed: a
// reorder-lock flip after a USB scan, a cross-view analysis patch.
export async function renderCurrentPlaylistTracksFromState(ctx) {
  if (!getCurrentPlaylist(ctx)) return;
  await ctx.playlistTracksCtl.rerender();
  renderPlaylistPanelChrome(ctx);
}

// Fetch the open playlist's tracks from the backend and render. `ctl.load`
// replaces `getCurrentPlaylist().tracks` via setItems.
export async function refreshCurrentPlaylistTracks(ctx) {
  const { state, playlistTracksCtl } = ctx;
  const playlist = getCurrentPlaylist(ctx);
  if (!playlist) return;
  playlistTracksCtl.query = state.playlistTrackSearch;
  // Keep the controller's sort in lockstep with the header UI state -- a drag
  // clears the sort (deletes tableSortState) but leaves ctl.sortBy stale.
  const st = ctx.tableSortState.playlistTracksBody || null;
  playlistTracksCtl.sortBy = st?.key || null;
  playlistTracksCtl.sortDir = st?.dir || null;
  // `load` marks the list loading before its first await, so a previous
  // empty playlist's screen gives way to the loading table at once.
  const loading = playlistTracksCtl.load({ scopeId: playlist.id });
  renderPlaylistEmptyState(ctx, playlist);
  await loading;
  renderPlaylistPanelChrome(ctx);
}
