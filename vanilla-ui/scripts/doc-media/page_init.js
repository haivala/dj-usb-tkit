// Page init script for record.mjs: stands in for the Tauri backend with the
// payloads the real backend produced (window.__DOC_GIF_FIXTURE__) plus
// made-up playlists and a connected USB, and draws a cursor and a Shift
// keycap, which a headless screencast doesn't show. Playlists can be created
// and added to from the Library. Each library named in
// `opts.externalLibraries` (`rekordbox`, `mixxx`) is "detected" as imported,
// and its made-up playlists can be imported.
//
// The USB views answer with what the real backend returned for the demo
// library exported to a USB (`fixture.usb`); `opts.brokenUsb` swaps in the
// damaged copy's diagnostics. History sessions, which only a player writes,
// are made from those USB tracks (`fixture.usbHistory`). Edit order on the
// USB Playlists page keeps a pending tree (playlists and folders moved, also
// into other folders) and track order that Save order makes the USB's
// (both answered here, as the backend would), and so does the column editor's
// layout. Exporting replays
// the real export's progress messages as job events; `opts.unexported`
// playlists show as not exported until then. `opts.tauriRuntime` makes the
// page pass for the Tauri runtime (as tests/e2e/smoke.spec.mjs does), which
// the app needs to follow job events. The Settings drawer's version label is
// hidden, so the media doesn't go stale with every release. `opts.settings` are
// the saved settings the backend returns (key -> value), and
// `opts.essentiaInstalled` has Node.js and Essentia's files there.
//
// The USB's Audio formats are as the backend returned them: every one ticked,
// or with `opts.audioFormats` only the ones the transcode shot leaves ticked;
// then an app playlist read for the USB carries what the backend said export
// puts there (`tracksForUsb`), and its estimate is the backend's. Convert…'s
// folder and choices are the backend's too (`fixture.transcodes`).
(() => {
  const {
    tracks, detail, sourceFolders, playlists, playlistFolders, usb, usbHistory, transcodes, uiTexts, trackColumns,
  } = window.__DOC_GIF_FIXTURE__;
  const opts = window.__DOC_GIF_OPTS__ || {};
  const USB_ROOT = "/run/media/dj/Chiphead";
  // Never shown (the label is hidden); the update check just needs a value.
  const DOC_APP_VERSION = "0.0.0";
  const ls = window.localStorage;
  // The column layout: the backend's default, then what the column editor saves. The editor
  // sends whole layouts, already clean; an empty one (Reset) is the default, as the backend has it.
  const defaultColumns = trackColumns.data.layout;
  let columnLayout = defaultColumns;
  // The backend's library sources: the folders (some switched off, some
  // inside another). An imported library shows in the Libraries row switched
  // off: switched on but not fully analyzed, the footer would count its
  // tracks without length.
  const librarySources = {
    folders: sourceFolders.map((folder) => ({ ...folder, missing: false, fullyAnalyzed: true })),
    rekordboxDbEnabled: false,
    mixxxDbEnabled: false,
    everConfigured: true,
    analyzeButtonLabel: sourceFolders.length > 1 ? "Analyze Libraries" : "Analyze Library",
    analyzeScanningStatus: "Scanning library files...",
    trackNotInLibraryStatus: "Track is not in the local library yet. Run Analyze Library first.",
  };
  const shownRoots = sourceFolders.filter((folder) => folder.enabled).map((folder) => folder.path);
  ls.setItem("djusbtkit.helpSeen", "1");
  ls.setItem("djusbtkit.theme", opts.theme || "dark");
  ls.setItem("djusbtkit.accentHue", "270");
  ls.setItem("djusbtkit.cueStartOnFirstBeat", "0");
  ls.setItem("djusbtkit.cueQuantize", "1");

  const durationMs = detail.track.durationMs;
  const clock = { offsetMs: 0, startedAt: null, loaded: false };
  const positionMs = () =>
    Math.min(durationMs, clock.offsetMs + (clock.startedAt == null ? 0 : Date.now() - clock.startedAt));
  const status = () => ({
    path: detail.track.filePath,
    playing: clock.loaded && clock.startedAt != null,
    paused: clock.loaded && clock.startedAt == null,
    positionMs: positionMs(),
    durationMs,
  });
  const ok = (data) => ({ ok: true, data });
  const sumMs = (items) => items.reduce((ms, t) => ms + (Number(t.durationMs) || 0), 0);
  // Lengths and times as the backend words them: "3:45" / "1:02:03", "2026-09-26 21:00".
  const pad = (n) => String(n).padStart(2, "0");
  const durationClock = (ms) => {
    const s = Math.floor(ms / 1000);
    const h = Math.floor(s / 3600);
    return h ? `${h}:${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}` : `${Math.floor(s / 60)}:${pad(s % 60)}`;
  };
  const totalTime = (items) => ({ durationText: `Total time: ${durationClock(sumMs(items))}` });
  const localStamp = (iso) => {
    const d = new Date(iso);
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  };
  // A list's heading totals, as the backend's `track_list::list_totals`
  // counts them: every track, and the sizes that are known.
  // What the backend sends about a list's size.
  const byteSize = (bytes) => (bytes >= 1024 ** 3 ? `${(bytes / 1024 ** 3).toFixed(1)} GB` : `${Math.round(bytes / 1024 ** 2)} MB`);
  const listTotals = (items) => {
    const listSizeBytes = items.reduce((n, t) => n + Math.max(0, Number(t.fileSizeBytes) || 0), 0);
    const tracks = `${items.length} ${items.length === 1 ? "track" : "tracks"}`;
    return {
      listTrackCount: items.length,
      listSizeBytes,
      listSummaryText: listSizeBytes ? `${tracks} · ${byteSize(listSizeBytes)}` : tracks,
    };
  };
  // Free space on the made-up 32 GB stick.
  const USB_FREE_BYTES = Math.round(27.4 * 1024 ** 3);
  const exportedAt = "2026-09-26T18:00:00Z";
  const external = opts.externalLibraries || null;
  const byTitles = (titles) => titles.map((title) => tracks.find((t) => t.title === title)).filter(Boolean);
  // Imported playlists join the sidebar like any local playlist.
  const importPlaylist = (source, r) => {
    const item = external[source].find((p) => p.id === r.id && p.kind === r.kind);
    const id = `pl-import-${source}-${item.id}`;
    const items = byTitles(item.titles);
    playlists.push({ id, name: item.name, tracks: items, imported: true });
    // Into the library's folder, made as the backend makes it when missing.
    if (item.folder) {
      let folder = folders.find((f) => f.name === item.folder);
      if (!folder) {
        // The backend's texts, as it words them for the fixture's own folder.
        const [model] = folders;
        folder = {
          ...model,
          id: `folder-import-${item.folder}`,
          name: item.folder,
          deleteConfirmText: model.deleteConfirmText.replace(model.name, item.folder),
          playlistIds: [],
        };
        folders.push(folder);
      }
      folder.playlistIds.push(id);
    }
    return { playlistId: id, name: item.name, added: items.length, indexed: 0, notFound: [], warnings: [] };
  };
  // The backend's question after an import, for each imported-from library
  // named in `opts.importConflicts` ({ library: [{ title, differs }] }): its
  // tracks whose cues, BPM, key or grid differ from the library's.
  const LIBRARY_LABELS = { rekordbox: "rekordbox", mixxx: "Mixxx" };
  const LIBRARY_PATHS = {
    rekordbox: "C:/Users/dj/AppData/Roaming/Pioneer/rekordbox/master.db",
    mixxx: "/home/dj/.mixxx/mixxxdb.sqlite",
  };
  const importConflicts = (libraries) => Object.entries(opts.importConflicts || {})
    .filter(([library]) => libraries.has(library))
    .map(([library, differing]) => {
      const label = LIBRARY_LABELS[library];
      const rows = differing.map(({ title, differs }) => {
        const track = tracks.find((t) => t.title === title);
        return { trackId: track.id, nameText: `${track.artist} – ${track.title}`, differsText: differs };
      });
      return {
        library,
        path: LIBRARY_PATHS[library],
        trackIds: rows.map((row) => row.trackId),
        titleText: `Different track data in ${label}`,
        messageText: `${label} has different cues, BPM, key or beat grid for ${rows.length} tracks than your library.`,
        useLabel: `Use ${label}'s`,
        rows,
      };
    });
  // USB track rows by title, from every exported playlist.
  const usbTracksByTitle = new Map(
    Object.values(usb?.playlistTracks || {}).flatMap((resp) => resp.data.items.map((t) => [t.title, t]))
  );
  const usbTracksPage = (items) => ok({
    ...Object.values(usb.playlistTracks)[0].data,
    items,
    total: items.length,
    hasMore: false,
    nextCursor: null,
    totalDurationMs: sumMs(items),
    durationUnknownCount: 0,
    ...listTotals(items),
    ...totalTime(items),
  });
  // Edit order on the USB Playlists page: the pending order, as the backend
  // holds it (null: no edit), with the backend's texts. Save order makes it the
  // USB's order.
  let orderEdit = null;
  const orderEditState = () => {
    if (!orderEdit) return { active: false, changed: false, editedPlaylistIds: [], editingText: "" };
    const editedPlaylistIds = Object.keys(orderEdit.tracks).sort();
    const n = editedPlaylistIds.length;
    const count = `${n} playlist${n === 1 ? "" : "s"} changed`;
    const editingText = orderEdit.tree
      ? (n ? `Editing order: playlist order and ${count}` : "Editing order: playlist order changed")
      : (n ? `Editing order: ${count}` : "Editing order: nothing changed yet");
    return { active: true, changed: !!orderEdit.tree || n > 0, editedPlaylistIds, editingText };
  };
  // The USB's tree (`fetch_usb_playlists`' rows), pending or as saved.
  const usbTree = () => orderEdit?.tree || usb.playlists.data.tree;
  const orderEditAnswer = (statusText = "", extra = {}) =>
    ok({ orderEdit: orderEditState(), statusText, warnings: [], warningText: "", ...extra });
  // The USB's playlists in the tree's order, each named by its folders and
  // own name, as the backend names them.
  const usbPlaylistItems = () => {
    const tree = usbTree();
    const byId = new Map(usb.playlists.data.items.map((item) => [item.id, item]));
    const pathOf = (row) => {
      const parent = tree.find((other) => other.id === row.parentId);
      return parent ? `${pathOf(parent)} / ${row.name}` : row.name;
    };
    return tree.filter((row) => row.kind === "playlist" && byId.has(row.id))
      .map((row) => ({ ...byId.get(row.id), name: pathOf(row) }));
  };
  // `rows` with the item `id` (a folder with what it holds) moved as
  // `move_usb_playlist` asks: before or after another row, in that row's
  // folder, or at the end of a folder (`intoFolderId`, else its own).
  const moveInTree = (rows, id, { beforePlaylistId, afterPlaylistId, intoFolderId }) => {
    const blockEnd = (list, at) => {
      let end = at + 1;
      while (end < list.length && list[end].depth > list[at].depth) end += 1;
      return end;
    };
    const start = rows.findIndex((row) => row.id === id);
    const block = rows.slice(start, blockEnd(rows, start));
    const rest = [...rows.slice(0, start), ...rows.slice(start + block.length)];
    const index = (other) => rest.findIndex((row) => row.id === other);
    const intoFolder = intoFolderId ?? (beforePlaylistId || afterPlaylistId ? null : block[0].parentId || null);
    let at;
    let parent;
    if (intoFolder) {
      const folder = index(intoFolder);
      [at, parent] = [blockEnd(rest, folder), rest[folder]];
    } else if (beforePlaylistId || afterPlaylistId) {
      const target = index(beforePlaylistId || afterPlaylistId);
      at = beforePlaylistId ? target : blockEnd(rest, target);
      parent = rest.find((row) => row.id === rest[target].parentId);
    } else {
      [at, parent] = [rest.length, null];
    }
    const shift = (parent ? parent.depth + 1 : 0) - block[0].depth;
    const moved = block.map((row, i) => ({ ...row, depth: row.depth + shift, ...(i === 0 ? { parentId: parent?.id || "" } : {}) }));
    rest.splice(at, 0, ...moved);
    return rest;
  };
  const usbPlaylistTrackItems = (id) => {
    const items = usb.playlistTracks[id].data.items;
    const ids = orderEdit?.tracks[id];
    if (!ids) return items;
    const byId = new Map(items.map((track) => [track.id, track]));
    return ids.map((trackId) => byId.get(trackId));
  };
  const moveBefore = (ids, id, beforeId) => {
    const rest = ids.filter((item) => item !== id);
    rest.splice(beforeId == null ? rest.length : rest.indexOf(beforeId), 0, id);
    return rest;
  };
  const setPendingTracks = (id, ids) => {
    if (ids.join() === usb.playlistTracks[id].data.items.map((t) => t.id).join()) delete orderEdit.tracks[id];
    else orderEdit.tracks[id] = ids;
  };
  const sortKey = (track, by) => (by === "artist" || by === "title" ? String(track[by] || "").toLowerCase() : Number(track[by]) || 0);
  const historySessions = (usbHistory || []).map(({ id, name, createdAt, titles }) => {
    const items = titles.map((title) => usbTracksByTitle.get(title)).filter(Boolean);
    return { id, name, createdAt, items };
  });
  const listeners = new Map();
  const emitEvent = (name, payload) => {
    for (const cb of listeners.get(name) || []) cb({ event: name, payload });
  };
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  // With `opts.audioFormats` (or `opts.batchExport`), the status the backend
  // gave once that shot's playlists existed (or changed): the one dumped
  // beside the diagnostics predates them.
  const exportStatusList = () =>
    opts.batchExport
      ? usb.batchExport.exportStatus.data.playlistUsbExportStatus
      : opts.audioFormats
        ? usb.audioFormats.exportStatus.data.playlistUsbExportStatus
        : usb?.exportStatus?.data?.playlistUsbExportStatus;
  const exportedNow = new Set();
  // Playlists added to since: their "exported to USB" marks are cleared.
  const changedNow = new Set();
  const isExported = (id, items, imported) =>
    exportedNow.has(id)
    || (!!items.length && !imported && !changedNow.has(id) && !(opts.unexported || []).includes(id)
      && !playlists.find((p) => p.id === id)?.unexported);
  // Library tracks into a playlist, each once.
  const addToPlaylist = (playlistId, trackIds) => {
    const playlist = playlists.find((p) => p.id === playlistId);
    const fresh = tracks.filter((t) => trackIds.includes(t.id) && !playlist.tracks.includes(t));
    playlist.tracks.push(...fresh);
    if (fresh.length) changedNow.add(playlistId);
    return { playlistId, added: fresh.length, skipped: trackIds.length - fresh.length };
  };
  // The Export playlists shot: the tracks the backend added to an exported
  // playlist before reading the page's overview, so the sidebar agrees.
  if (opts.batchExport) {
    const { name, titles } = usb.batchExport.change;
    addToPlaylist(playlists.find((p) => p.name === name).id, byTitles(titles).map((t) => t.id));
  }
  // Replays the recorded export of playlist `name` as the backend's job
  // events, over about `opts.exportMs`.
  const replayExport = async (playlistId) => {
    const name = playlists.find((p) => p.id === playlistId)?.name;
    const run = usb.exports[name];
    const job = { jobId: "job-doc-export", jobType: "export", stage: "export_to_usb" };
    const emit = (event, current, total, message, detail) => emitEvent("job:event", {
      event, ...job, current, total, percent: Math.min(100, Math.floor((current * 100) / Math.max(1, total))),
      message, ...(detail ? { detail } : {}), timestamp: new Date().toISOString(),
    });
    emit("job.started", 0, 1, "USB: Exporting playlist");
    const stepMs = (opts.exportMs || 3000) / Math.max(1, run.progress.length);
    for (const [current, total, message, detail] of run.progress) {
      await sleep(stepMs);
      emit("job.progress", current, Math.max(1, total), message || "USB: Exporting playlist", detail);
    }
    exportedNow.add(playlistId);
    emit("job.completed", 1, 1, "USB: Export complete");
    return run.response;
  };

  // What exporting `items` would copy: the tracks no exported playlist has
  // put on the USB yet.
  const exportSpace = (items) => {
    const onUsb = new Set(
      playlists.filter((p) => isExported(p.id, p.tracks, p.imported)).flatMap((p) => p.tracks.map((t) => t.id))
    );
    const toCopy = items.filter((t) => !onUsb.has(t.id));
    const bytesToCopy = listTotals(toCopy).listSizeBytes;
    const free = `${byteSize(USB_FREE_BYTES)} free on USB`;
    const count = `${items.length} ${items.length === 1 ? "track" : "tracks"}`;
    return {
      bytesToCopy,
      tracksToCopy: toCopy.length,
      availableBytes: USB_FREE_BYTES,
      fits: true,
      summaryText: toCopy.length ? `${toCopy.length} of ${count} to copy · ${byteSize(bytesToCopy)} · ${free}` : `All tracks on USB · ${free}`,
    };
  };

  // The backend's selected USB: the root select_usb found valid.
  let usbSelected = false;
  // The playlists and their export status against the selected USB, as
  // list_playlists and every playlist change answer with them.
  const playlistsState = () => ({
    playlists: playlistRows(),
    folders: folders.map(({ playlistIds, ...folder }) => folder),
    sidebar: treeRows(),
    playlistUsbExportStatus: usbSelected
      ? exportStatusList() || []
      : playlists.map((playlist) => ({
        playlistId: playlist.id,
        usbSelected: false,
        markLabel: isExported(playlist.id, playlist.tracks, playlist.imported) ? "Exported to USB" : null,
        exportButtonText: "Select USB first",
        exportButtonTitle: "Select a valid USB folder first",
      })),
  });
  const withPlaylists = (response) =>
    response?.ok ? { ...response, data: { ...response.data, ...playlistsState() } } : response;

  // A library's lists, and the dialog's tree of its playlists: a list's
  // `folder` (one level, rekordbox's) is a folder row ticking its playlists.
  const listExternal = (source) => {
    const items = external[source];
    const tree = [];
    for (const item of items.filter((p) => p.kind === "playlist")) {
      if (item.folder && !tree.some((row) => row.kind === "folder" && row.name === item.folder)) {
        const held = items.filter((p) => p.kind === "playlist" && p.folder === item.folder).map((p) => p.id);
        tree.push({ kind: "folder", id: `rb-folder-${item.folder}`, depth: 0, name: item.folder, playlistIds: held });
        for (const id of held) tree.push({ kind: "playlist", id, depth: 1, name: "", playlistIds: [] });
      } else if (!item.folder) {
        tree.push({ kind: "playlist", id: item.id, depth: 0, name: "", playlistIds: [] });
      }
    }
    return ok({
      items: items.map(({ id, name, kind, titles }) => ({ id, name, kind, trackCount: titles.length })),
      tree,
    });
  };

  // The library's folders (the backend's, each with its playlists' page ids
  // in its order) and the sidebar's tree: the top level newest first, a
  // folder where its newest playlist would be, its playlists in its order.
  const folders = playlistFolders || [];
  const folderOf = (id) => folders.find((folder) => folder.playlistIds.includes(id));
  const treeRows = () => {
    const rows = [];
    const placed = new Set();
    for (const { id } of [...playlists].reverse()) {
      const folder = folderOf(id);
      if (!folder) {
        rows.push({ kind: "playlist", id, depth: 0 });
      } else if (!placed.has(folder.id)) {
        placed.add(folder.id);
        rows.push({ kind: "folder", id: folder.id, depth: 0 });
        for (const member of folder.playlistIds) rows.push({ kind: "playlist", id: member, depth: 1 });
      }
    }
    return rows;
  };
  // The tree with every folder open, as the Add to… dialog and the Export
  // playlists page list it: of the playlists `ids` (all by default), a
  // folder ticking its own and left out when it holds none.
  const listTree = (ids = playlists.map((p) => p.id)) => treeRows().flatMap((row) => {
    if (row.kind === "playlist") return ids.includes(row.id) ? [{ ...row, name: "", playlistIds: [] }] : [];
    const folder = folders.find((f) => f.id === row.id);
    const held = folder.playlistIds.filter((id) => ids.includes(id));
    return held.length ? [{ ...row, name: folder.name, playlistIds: held }] : [];
  });
  // The playlists in tree order.
  const playlistRows = () => treeRows().filter((row) => row.kind === "playlist").map((row) => {
    const { id, name, tracks: items, imported } = playlists.find((p) => p.id === row.id);
    return playlistRow(id, name, items, imported);
  });
  const playlistRow = (id, name, items, imported) => ({
    id,
    name,
    folderId: folderOf(id)?.id ?? null,
    source: "app",
    lastExportedAt: isExported(id, items, imported) ? exportedAt : null,
    lastExportedUsbRoot: isExported(id, items, imported) ? USB_ROOT : null,
    lastExportedTrackCount: isExported(id, items, imported) ? items.length : null,
    trackCount: items.length,
    totalDurationMs: sumMs(items),
    // The line under the title, as the backend words it.
    exportStatusText: isExported(id, items, imported)
      ? `Last exported ${localStamp(exportedAt)} to ${USB_ROOT} (${items.length} ${items.length === 1 ? "track" : "tracks"}).`
      : "Not exported yet.",
    createdAt: exportedAt,
    updatedAt: exportedAt,
  });

  document.addEventListener("DOMContentLoaded", () => {
    const style = document.createElement("style");
    style.textContent = "#settingsVersionText { visibility: hidden; }";
    document.head.append(style);
  });

  if (opts.tauriRuntime) {
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = {
      invoke: async (cmd, args) =>
        cmd === "plugin:app|version" ? DOC_APP_VERSION : window.__TAURI__.core.invoke(cmd, args),
      convertFileSrc: (path) => path,
    };
  }

  window.__TAURI__ = {
    core: {
      invoke: async (command, payload = {}) => {
        const r = payload?.request || {};
        switch (command) {
          case "clear_frontend_log":
            return "";
          case "append_frontend_log":
          case "show_window":
            return null;
          case "get_backend_log_buffer":
            return [];
          case "set_frontend_setting":
            return ok(null);
          case "run_data_migrations":
            return ok({ ran: [], retryLater: [] });
          case "detect_external_rekordbox_db":
            return ok(external?.rekordbox
              ? { found: true, path: LIBRARY_PATHS.rekordbox, imported: true }
              : { found: false, path: null, imported: false });
          case "detect_external_mixxx_db":
            return ok(external?.mixxx
              ? { found: true, path: LIBRARY_PATHS.mixxx, imported: true }
              : { found: false, path: null, imported: false });
          case "list_rekordbox_playlists":
            return listExternal("rekordbox");
          case "list_mixxx_playlists":
            return listExternal("mixxx");
          case "import_external_playlists": {
            // Every ticked list in one call, as the backend imports them.
            const results = r.items.map((item) => ({ playlist: importPlaylist(item.library, item) }));
            return withPlaylists(ok({
              results,
              imported: results.length,
              failed: 0,
              added: results.reduce((n, { playlist }) => n + playlist.added, 0),
              skipped: 0,
              conflicts: importConflicts(new Set(r.items.map((item) => item.library))),
            }));
          }
          case "apply_external_track_data": {
            const n = r.trackIds.length;
            return ok({
              updated: n,
              statusText: `Took the cues, BPM, key and beat grid of ${n} tracks from ${LIBRARY_LABELS[r.library]}`,
            });
          }
          case "list_playlists":
            return ok(playlistsState());
          case "create_playlist": {
            const id = `pl-new-${playlists.length}`;
            playlists.push({ id, name: r.name, tracks: [] });
            return withPlaylists(ok({ playlistId: id, name: r.name }));
          }
          case "add_library_selection_to_playlist":
            return withPlaylists(ok(addToPlaylist(r.playlistId, r.trackIds || [])));
          case "add_library_selection_to_playlists": {
            const ids = r.trackIds || [];
            const items = r.playlistIds.map((id) => addToPlaylist(id, ids));
            const sum = (key) => items.reduce((total, item) => total + item[key], 0);
            const names = r.playlistIds.map((id) => playlists.find((p) => p.id === id)?.name).join(", ");
            return withPlaylists(ok({
              requested: ids.length, resolved: ids.length, unresolved: 0,
              added: sum("added"), skipped: sum("skipped"), items, resolutions: [],
              statusText: `Added ${sum("added")} tracks (skipped ${sum("skipped")}) to ${names}`,
            }));
          }
          case "get_playlist_membership": {
            const ids = r.trackIds || [];
            const items = playlistRows().map(({ id, name }) => {
              const held = playlists.find((p) => p.id === id).tracks.map((t) => t.id);
              const contained = ids.filter((trackId) => held.includes(trackId)).length;
              const state = contained === 0 ? "none" : contained >= ids.length ? "all" : "some";
              const noteText = { none: "", all: "Already in", some: `${contained} of ${ids.length} in` }[state];
              return { playlistId: id, name, contained, state, noteText };
            });
            return ok({ selected: ids.length, items, tree: listTree() });
          }
          case "get_playlist_tracks": {
            const playlist = playlists.find((p) => p.id === r.playlistId);
            const forUsb = opts.audioFormats && r.usbRoot ? playlist?.tracksForUsb : null;
            // The backend's source icon: the demo library's tracks are local.
            const items = (forUsb || playlist?.tracks || []).map((track) => ({
              ...track,
              fileSource: { kind: "local", missing: false, tooltip: `In local library: ${track.filePath}` },
            }));
            return ok({
              playlistId: r.playlistId,
              items,
              total: items.length,
              hasMore: false,
              totalDurationMs: sumMs(items),
              durationUnknownCount: 0,
              ...listTotals(items),
              ...totalTime(items),
            });
          }
          case "get_playlist_export_space": {
            const formats = usb?.audioFormats;
            if (opts.audioFormats && r.playlistId === formats?.playlistId) {
              // The backend's estimate, against the made-up stick's free space.
              const { exportSpace: space } = formats.exportSpace.data;
              return ok({ exportSpace: { ...space, availableBytes: USB_FREE_BYTES } });
            }
            const items = playlists.find((p) => p.id === r.playlistId)?.tracks || [];
            return ok({ exportSpace: exportSpace(items) });
          }
          case "get_batch_export_overview": {
            // In the sidebar's (made-up) order, as the backend lists them in its own.
            const order = playlistRows().map((p) => p.id);
            const { overview } = usb.batchExport;
            const rows = [...overview.data.rows].sort((a, b) => order.indexOf(a.playlistId) - order.indexOf(b.playlistId));
            return { ...overview, data: { ...overview.data, rows, tree: listTree(rows.map((row) => row.playlistId)) } };
          }
          case "get_playlists_export_space": {
            const chosen = playlists.filter((p) => r.playlistIds.includes(p.id));
            const items = [...new Set(chosen.flatMap((p) => p.tracks))];
            return ok({ exportSpace: exportSpace(items) });
          }
          case "set_usb_audio_formats":
            return opts.audioFormats ? usb.audioFormats.unticked : usb.audioFormats.allTicked;
          case "get_transcode_folder":
            return transcodes.folder;
          case "get_transcode_formats":
            return transcodes.formats;
          case "check_for_update":
            return ok({
              updateAvailable: false, severity: "none", currentVersion: DOC_APP_VERSION, latestVersion: DOC_APP_VERSION,
              releaseUrl: "", installKind: "appimage", downloadUrl: null, canSelfUpdate: false, action: "none",
              checkFailed: false, statusText: "Up to date.", bannerText: "",
            });
          case "get_ui_texts":
            return uiTexts;
          case "get_frontend_settings":
            return ok({
              values: opts.settings || {}, trackColumns: columnLayout,
              nodeAvailable: !!opts.essentiaInstalled, essentiaInstalled: !!opts.essentiaInstalled,
            });
          case "get_track_columns":
            return ok({ columns: trackColumns.data.columns, layout: columnLayout });
          case "set_track_columns":
            columnLayout = r.layout?.order?.length ? r.layout : defaultColumns;
            return ok({ layout: columnLayout });
          case "get_library_sources":
            return ok(librarySources);
          case "set_external_library_enabled":
            librarySources[`${r.library}DbEnabled`] = !!r.enabled;
            return ok(librarySources);
          case "set_theme_background":
            return null;
          case "list_usb_backups":
            return ok({ items: opts.backups || [], summaryText: `${(opts.backups || []).length} backups`, emptyText: "No backups yet." });
          case "list_usb_devices":
            return ok({ items: [{ id: "usb-chiphead", rootPath: USB_ROOT }] });
          case "select_usb":
            if (!r.path) {
              usbSelected = false;
              return ok({
                valid: false, statusText: "USB root cleared", initHintText: "", normalizedRoot: null, warnings: [],
                audioFormats: null, deviceName: null, devices: [], ...playlistsState(),
              });
            }
            usbSelected = true;
            return ok({
              valid: true,
              statusText: `USB root selected: ${USB_ROOT}. Running diagnostics...`,
              initHintText: "",
              normalizedRoot: USB_ROOT,
              warnings: [],
              audioFormats: usb ? (opts.audioFormats ? usb.audioFormats.unticked : usb.audioFormats.allTicked).data : null,
              engineLibrary: usb?.selected.data.engineLibrary ?? null,
              deviceName: { name: "Chiphead" },
              devices: [{ id: "usb-chiphead", rootPath: USB_ROOT }],
              ...playlistsState(),
            });
          case "run_usb_diagnostics":
            if (!usb) return ok({ overallStatus: "PASS", durationMs: 842, warnings: [], checks: [], ...playlistsState() });
            return ok({ ...(opts.brokenUsb ? usb.brokenDiagnostics : usb.diagnostics).data, ...playlistsState() });
          case "check_usb_files":
            return ok(usb.filesCheck.data);
          case "fetch_usb_playlists":
            if (!usb) return ok({ items: [], warnings: [], ...playlistsState() });
            return ok({
              ...usb.playlists.data,
              items: usbPlaylistItems().map((item) => ({ ...item, orderEdited: !!orderEdit?.tracks[item.id] })),
              tree: usbTree(),
              orderEdit: orderEditState(),
              orderEditBlockedText: null,
              ...playlistsState(),
            });
          case "fetch_usb_playlist_tracks":
            return ok({ ...usb.playlistTracks[r.id].data, items: usbPlaylistTrackItems(r.id) });
          case "begin_usb_order_edit":
            orderEdit = { tree: null, tracks: {} };
            return orderEditAnswer("Editing the order: drag playlists and tracks, or sort a playlist by a column. Nothing is written until Save order.");
          case "move_usb_playlist": {
            const tree = moveInTree(usbTree(), r.playlistId, r);
            orderEdit.tree = JSON.stringify(tree) === JSON.stringify(usb.playlists.data.tree) ? null : tree;
            return orderEditAnswer("", { tree });
          }
          case "move_usb_playlist_track":
            setPendingTracks(r.playlistId, moveBefore(usbPlaylistTrackItems(r.playlistId).map((t) => t.id), r.moveTrackId, r.beforeTrackId));
            return orderEditAnswer();
          case "sort_usb_playlist_tracks": {
            const dir = r.sortDir === "desc" ? -1 : 1;
            const sorted = usbPlaylistTrackItems(r.playlistId).slice().sort((a, b) => {
              const [x, y] = [sortKey(a, r.sortBy), sortKey(b, r.sortBy)];
              return (x < y ? -1 : x > y ? 1 : 0) * dir;
            });
            setPendingTracks(r.playlistId, sorted.map((t) => t.id));
            return orderEditAnswer();
          }
          case "cancel_usb_order_edit":
            orderEdit = null;
            return orderEditAnswer("Order changes discarded");
          case "commit_usb_order_edit": {
            await sleep(900);
            usb.playlists.data.items = usbPlaylistItems();
            usb.playlists.data.tree = usbTree();
            for (const id of Object.keys(orderEdit.tracks)) usb.playlistTracks[id].data.items = usbPlaylistTrackItems(id);
            orderEdit = null;
            return orderEditAnswer("Order saved to the USB");
          }
          case "fetch_usb_histories":
            if (!usb) return ok({ items: [], warnings: [] });
            return ok({
              ...usb.histories.data,
              summaryText: `${historySessions.length} sessions, ${historySessions.reduce((n, h) => n + h.items.length, 0)} tracks`,
              statusText: `USB histories loaded: ${historySessions.length}`,
              items: historySessions.map(({ id, name, createdAt, items }) => ({
                id, name, headingText: name, createdAt, canExportTracklist: items.length > 0, trackCount: items.length, totalDurationMs: sumMs(items), durationUnknownCount: 0,
              })),
              counts: {
                ...usb.histories.data.counts,
                importedPlaylists: historySessions.length,
                importedTracks: historySessions.reduce((n, h) => n + h.items.length, 0),
              },
            });
          case "fetch_usb_history_tracks":
            return usbTracksPage(historySessions.find((h) => h.id === r.id)?.items || []);
          case "get_usb_player_menu_config":
            return usb.playerMenu;
          case "get_usb_background_color":
            return usb.backgroundColor;
          case "export_to_usb":
            return withPlaylists(await replayExport(r.playlistId));
          case "browse_source_files": {
            // Only the switched-on folders' tracks, as the backend lists them.
            const items = tracks.filter((t) => shownRoots.some((root) => t.filePath.startsWith(`${root}/`)));
            return ok({
              total: items.length,
              items,
              nextCursor: null,
              hasMore: false,
              totalDurationMs: sumMs(items),
              durationUnknownCount: 0,
              ...listTotals(items),
              ...totalTime(items),
            });
          }
          case "get_selection_duration": {
            // The ticked tracks' total time, as the backend sums it.
            const picked = tracks.filter((t) => (r.trackIds || []).includes(t.id));
            return ok({
              totalDurationMs: sumMs(picked),
              durationUnknownCount: picked.filter((t) => !(Number(t.durationMs) > 0)).length,
              trackCount: picked.length,
              durationText: sumMs(picked) ? `· ${durationClock(sumMs(picked))}` : "",
            });
          }
          case "resolve_track_identity":
            return ok({ trackId: r.trackId || detail.track.id, resolvedBy: "self", materialized: false });
          case "get_track_detail":
            return ok({
              ...detail,
              cues: opts.cues ?? detail.cues,
              firstBeatMs: opts.firstBeatMs ?? detail.firstBeatMs,
              track: { ...detail.track, bpm: opts.bpm ?? detail.track.bpm },
            });
          case "play_resolved_track": {
            const paused = !!r.startPaused;
            clock.offsetMs = Math.round((r.startRatio || 0) * durationMs);
            clock.startedAt = paused ? null : Date.now();
            clock.loaded = true;
            return ok({ playing: !paused, paused, positionMs: clock.offsetMs, durationMs });
          }
          case "pause_playback_native":
            if (clock.loaded && clock.startedAt != null) {
              clock.offsetMs = positionMs();
              clock.startedAt = null;
            }
            return ok(status());
          case "resume_playback_native":
            if (clock.loaded && clock.startedAt == null) clock.startedAt = Date.now();
            return ok(status());
          case "stop_playback_native":
            clock.loaded = false;
            clock.startedAt = null;
            return ok({ stopped: true, previousPath: null });
          case "get_playback_status_native":
            return ok(status());
          case "set_playback_metronome":
            return ok({ enabled: !!r.enabled && r.bpm > 0 });
          default:
            console.warn(`doc-media: not stubbed: ${command}`);
            return { ok: false, error: { code: "UNKNOWN", message: `Not stubbed: ${command}` } };
        }
      },
    },
    event: {
      listen: async (name, cb) => {
        listeners.set(name, [...(listeners.get(name) || []), cb]);
        return () => listeners.set(name, (listeners.get(name) || []).filter((fn) => fn !== cb));
      },
    },
  };

  const installOverlay = () => {
    const style = document.createElement("style");
    style.textContent = `
#docGifCursor{position:fixed;left:-50px;top:-50px;width:22px;height:22px;pointer-events:none;z-index:2147483647;transform:translate(-3px,-2px)}
#docGifCursor svg{filter:drop-shadow(0 1px 2px rgba(0,0,0,.6))}
#docGifCursor.down::after{content:"";position:absolute;left:-7px;top:-7px;width:18px;height:18px;border-radius:50%;background:rgba(255,255,255,.35)}
#docGifKey{position:fixed;z-index:2147483647;pointer-events:none;transform:translateX(-50%);font:600 15px system-ui,sans-serif;color:#fff;background:rgba(20,20,30,.85);border:1px solid rgba(255,255,255,.35);border-bottom-width:3px;border-radius:8px;padding:6px 12px;display:none}
#docGifKey.on{display:block}`;
    document.head.appendChild(style);
    const cursor = document.createElement("div");
    cursor.id = "docGifCursor";
    cursor.innerHTML =
      '<svg width="22" height="22" viewBox="0 0 22 22"><path d="M3 2 L3 18 L7.5 14 L10.5 20.5 L13 19.3 L10 13 L16 13 Z" fill="#fff" stroke="#000" stroke-width="1.2" stroke-linejoin="round"/></svg>';
    const key = document.createElement("div");
    key.id = "docGifKey";
    document.body.append(cursor, key);
    const follow = (e) => {
      cursor.style.left = `${e.clientX}px`;
      cursor.style.top = `${e.clientY}px`;
    };
    addEventListener("mousemove", follow, true);
    addEventListener("pointermove", follow, true);
    // A drag (reordering rows) sends drag events instead of mouse moves.
    addEventListener("dragover", follow, true);
    addEventListener("dragend", () => cursor.classList.remove("down"), true);
    addEventListener("mousedown", () => cursor.classList.add("down"), true);
    addEventListener("mouseup", () => cursor.classList.remove("down"), true);
    // Shows `label` centred at (x, y), or hides it.
    window.__docGifKey = (label, x, y) => {
      key.textContent = label || "";
      key.style.left = `${x}px`;
      key.style.top = `${y}px`;
      key.classList.toggle("on", !!label);
    };
  };
  if (document.readyState === "loading") addEventListener("DOMContentLoaded", installOverlay);
  else installOverlay();
})();
