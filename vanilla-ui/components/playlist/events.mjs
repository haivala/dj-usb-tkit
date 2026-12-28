import { t } from "../../ui_texts.mjs";
import { handleTrackAction, rowActionAt } from "../track-list/track_actions.mjs";
import { bindTrackSelection, clearTrackSelection } from "../track-list/track_selection.mjs";
import { addSelectionToPlaylists } from "../shared/add_to_playlists.mjs";
import { editTrackSelection } from "../shared/track_metadata_edits.mjs";
import { convertTrackSelection } from "../shared/transcodes.mjs";
import { bindTrackDragReorder } from "../track-list/track_drag_reorder.mjs";
import { bindTreeDragMove } from "../shared/tree_drag_move.mjs";
import { errorText, catchErr } from "../../ui_utils.mjs";

export function bindPlaylistEvents(ctx) {
  const {
    state,
    el,
    switchView,
    deletePlaylist,
    startPlaylistRename,
    startPlaylistFolderRename,
    deletePlaylistFolder,
    togglePlaylistFolder,
    movePlaylistTreeItem,
    promptNewPlaylist,
    promptNewPlaylistFolder,
    importExternalPlaylist,
    playlistImportDialog,
    command,
    getCurrentPlaylist,
    updateModeText,
    exportPlaylistToUsb,
    analyzeTrackIds,
    reanalyzeTracks,
    refreshCurrentPlaylistTracks,
    playlistTracksCtl,
    commitActivePlaylistSort,
    isPlaylistSortActive
  } = ctx;
  const { emitStatus } = ctx;

  // Scroll-load more of the (now paginated) playlist track list.
  playlistTracksCtl.attachScroll();

  el.navPlaylistList.addEventListener("mousedown", (event) => {
    const iconBtn = event.target.closest(
      "[data-delete-playlist], [data-rename-playlist], [data-delete-folder], [data-rename-folder], [data-folder-add]"
    );
    if (!iconBtn) return;
    event.preventDefault();
    event.stopPropagation();
    event.stopImmediatePropagation();
  });

  el.navPlaylistList.addEventListener("click", (event) => {
    const deleteBtn = event.target.closest("[data-delete-playlist]");
    if (deleteBtn) {
      event.preventDefault();
      event.stopPropagation();
      event.stopImmediatePropagation();
      deletePlaylist(deleteBtn.dataset.deletePlaylist).catch(catchErr(emitStatus));
      return;
    }
    const renameBtn = event.target.closest("[data-rename-playlist]");
    if (renameBtn) {
      event.preventDefault();
      event.stopPropagation();
      startPlaylistRename(renameBtn.dataset.renamePlaylist);
      return;
    }
    // Clicks inside an open rename field (placing the caret) aren't selections.
    if (event.target.closest(".nav-rename-input")) return;
    const folderAction = event.target.closest("[data-delete-folder], [data-rename-folder], [data-folder-add]");
    if (folderAction) {
      event.preventDefault();
      event.stopPropagation();
      const { deleteFolder, renameFolder, folderAdd } = folderAction.dataset;
      if (deleteFolder) deletePlaylistFolder(deleteFolder).catch(catchErr(emitStatus));
      else if (renameFolder) startPlaylistFolderRename(renameFolder);
      else promptNewPlaylist(folderAdd);
      return;
    }
    // A folder row opens or closes.
    const folderItem = event.target.closest(".nav-folder-item");
    if (folderItem) {
      togglePlaylistFolder(folderItem.dataset.folderId).catch(catchErr(emitStatus));
      return;
    }
    const item = event.target.closest(".nav-playlist-item");
    if (!item) return;
    // A new playlist's name still being typed is saved first (leaving the
    // field submits it); the clicked playlist opens once that save is done.
    el.navPlaylistList.querySelector(".nav-new-input-wrap .nav-new-input")?.blur();
    const playlistId = item.dataset.playlistId;
    Promise.resolve(state.playlistCreating)
      .then(() => switchView(playlistId))
      .catch(catchErr(emitStatus));
  });

  el.navPlaylistList.addEventListener("dblclick", (event) => {
    if (event.target.closest(".nav-rename-input, [data-delete-playlist], [data-nav-playlist-drag-handle]")) return;
    // A folder's double-click is two clicks: it opens and closes.
    if (event.target.closest(".nav-folder-item")) return;
    const item = event.target.closest(".nav-playlist-item");
    if (!item) return;
    event.preventDefault();
    startPlaylistRename(item.dataset.playlistId);
  });

  bindTreeDragMove(el.navPlaylistList, {
    handleSelector: "[data-nav-playlist-drag-handle]",
    itemSelector: "li[data-nav-playlist-li]",
    onMove: (item, target, placement) => {
      movePlaylistTreeItem(item, target, placement).catch(catchErr(emitStatus));
    }
  });

  el.addPlaylistBtn.addEventListener("click", () => {
    promptNewPlaylist();
  });
  el.addPlaylistFolderBtn.addEventListener("click", () => {
    promptNewPlaylistFolder();
  });

  el.importPlaylistBtn.addEventListener("click", () => {
    importExternalPlaylist().catch(catchErr(emitStatus));
  });
  el.playlistImportList.addEventListener("change", (event) => playlistImportDialog.changed(event.target));
  el.playlistImportOkBtn.addEventListener("click", () => {
    playlistImportDialog.close(true);
  });
  // The dialog's M3U rows: each picks its own way and closes the dialog.
  el.playlistImportM3uFilesBtn.addEventListener("click", () => {
    playlistImportDialog.chooseM3u("pick_m3u_files");
  });
  el.playlistImportM3uFolderBtn.addEventListener("click", () => {
    playlistImportDialog.chooseM3u("pick_m3u_folder");
  });
  el.playlistImportCancelBtn.addEventListener("click", () => {
    playlistImportDialog.close(false);
  });
  el.importConflictUseBtn.addEventListener("click", () => ctx.importConflictDialog.close(true));
  el.importConflictKeepBtn.addEventListener("click", () => ctx.importConflictDialog.close(false));

  let playlistSearchTimer = null;
  el.playlistSearchInput.addEventListener("input", () => {
    state.playlistTrackSearch = el.playlistSearchInput.value;
    // Debounced backend re-query of the playlist (get_playlist_tracks query
    // param) -- same as the library search.
    if (playlistSearchTimer) clearTimeout(playlistSearchTimer);
    playlistSearchTimer = setTimeout(() => {
      playlistSearchTimer = null;
      Promise.resolve(playlistTracksCtl.setSearch(state.playlistTrackSearch)).catch(catchErr(emitStatus));
    }, 180);
  });

  // Remove entries from the open playlist (the row's "×" and the selection
  // bar's Remove); the tracks stay in the library and a track's other copies
  // stay in the playlist.
  const removeFromCurrentPlaylist = async (entryIds) => {
    const playlist = getCurrentPlaylist();
    if (!playlist || !entryIds.length) return;
    try {
      const res = await command("remove_tracks_from_playlist", {
        playlistId: playlist.id,
        entryIds
      });
      await clearTrackSelection(ctx, "playlist");
      ctx.applyPlaylistsState(res);
      state.currentPlaylistId = playlist.id;
      updateModeText();
      await switchView(playlist.id);
      emitStatus(res.statusText);
    } catch (err) {
      console.error(err);
      emitStatus(errorText(err));
    }
  };

  bindTrackSelection(ctx, {
    view: "playlist",
    body: el.playlistTracksBody,
    ctl: playlistTracksCtl,
    // `limit: 0` returns the whole playlist under the current search.
    selectAll: async () => {
      const playlist = getCurrentPlaylist();
      if (!playlist) return [];
      const data = await command("get_playlist_tracks", {
        playlistId: playlist.id,
        query: playlistTracksCtl.query,
        limit: 0,
      });
      return data.items;
    },
    // `ids` are the entries; the actions that work on tracks get `trackIds`.
    actions: {
      "add-to": (_ids, _rows, trackIds) => addSelectionToPlaylists(ctx, "playlist", trackIds, []),
      remove: (ids) => removeFromCurrentPlaylist(ids),
      reanalyze: (_ids, _rows, trackIds) => reanalyzeTracks(trackIds),
      convert: (_ids, _rows, trackIds) => convertTrackSelection(ctx, trackIds),
      edit: (_ids, rows, trackIds) => editTrackSelection(ctx, "playlist", trackIds, rows),
    },
  });

  el.panels.playlist.addEventListener("click", (event) => {
    const hit = rowActionAt(playlistTracksCtl.view, event);
    if (!hit.track) return;
    if (hit.action === "remove-playlist-track") {
      removeFromCurrentPlaylist([hit.track.entryId || hit.track.id]);
      return;
    }
    if (["play-library", "scrub-play", "edit-track-detail", "analyze-track", "rate-track", "color-track"].includes(hit.action)) {
      handleTrackAction({ ...hit, origin: "local", event, ctx });
    }
  });

  el.exportPlaylistBtn.addEventListener("click", () => {
    if (!state.usbRoot || !state.usbRootValid) {
      switchView("usb").catch((err) => console.error(err));
      return;
    }
    const playlist = getCurrentPlaylist();
    if (!playlist) return;
    exportPlaylistToUsb(playlist.id).catch((error) => {
      console.error(error);
      emitStatus(t("ui-playlist-export-failed", { error: error?.message || String(error || t("ui-playlist-export-failed-unknown")) }));
    });
  });

  el.analyzePlaylistMissingBtn.addEventListener("click", async () => {
    const playlist = getCurrentPlaylist();
    if (!playlist) return;
    // Backend-owned: `analyze_new_tracks` with `playlistIds` selects the tracks
    // in this playlist that still need analysis, over the whole playlist -- no
    // need to force-load every page here or resolve ids client-side.
    analyzeTrackIds([], { playlistIds: [playlist.id] })
      .catch(catchErr(emitStatus, (error) => t("ui-common-analyze-failed", { error })));
  });

  // The playlist header's Update playlist button: asks, then re-imports the
  // open playlist from its M3U file.
  el.updatePlaylistBtn.addEventListener("click", () => {
    const playlist = getCurrentPlaylist();
    if (!playlist) return;
    ctx.updatePlaylistFromFile(playlist.id).catch(catchErr(emitStatus));
  });

  bindTrackDragReorder(el.playlistTracksBody, playlistTracksCtl, {
    scrollContainer: el.playlistTableWrap,
    sortActive: () => !!getCurrentPlaylist() && isPlaylistSortActive(),
    // Clears the sort hint synchronously, then awaits the backend sort-commit.
    commitSort: () => commitActivePlaylistSort(getCurrentPlaylist().id),
    onMove: async ({ moveEntryId, beforeEntryId }) => {
      const playlist = getCurrentPlaylist();
      if (!playlist) return;
      // The reorder cleared the playlist's last export.
      ctx.applyPlaylistsState(await command("reorder_playlist_tracks", {
        playlistId: playlist.id,
        moveEntryId,
        beforeEntryId
      }));
    },
    onSettled: refreshCurrentPlaylistTracks,
    emitStatus,
  });
}
