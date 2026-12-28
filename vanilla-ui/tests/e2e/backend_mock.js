// The one stubbed backend every e2e page starts with (installed by
// coverage-fixture.mjs before the spec's own init scripts). Answers are shaped
// like the backend's structs (backend/src/models/): the frontend reads them
// without re-checking their shape.
//
// A spec seeds the library and playlists (`seed`) and installs its own
// handler for the commands it cares about (`install`); every other command
// gets the default answer (`answer`), which reads and changes what was seeded
// as the backend does. A spec's own answer only
// needs the fields it tests: every successful answer to a command in `SHAPES`
// is filled out to the struct's full shape (see `shapeAnswers`).
(() => {
  const ok = (data) => ({ ok: true, data });
  // The backend owns the UI's text: its tests check the wording. A default here is
  // only a placeholder, and a spec that checks text sends that text itself.

  // `SourceFolder` rows for `LibrarySourcesData`.
  const sourceFolders = (paths) =>
    paths.map((path) => ({ path, label: path, parent: null, enabled: true, missing: false, fullyAnalyzed: false }));

  const AUDIO_FORMATS = ["flac", "alac", "aiff", "wav", "mp3", "aac"];

  // Every page starts past the first-visit help.
  window.localStorage.setItem("djusbtkit.helpSeen", "1");

  // The backend's events: `emit` plays one at the app's `listen` callbacks.
  const listeners = new Map();
  const listen = async (eventName, callback) => {
    listeners.set(eventName, [...(listeners.get(eventName) || []), callback]);
    return () => listeners.set(eventName, (listeners.get(eventName) || []).filter((fn) => fn !== callback));
  };
  const emit = (eventName, payload) => {
    for (const callback of (listeners.get(eventName) || []).slice()) callback({ event: eventName, payload });
  };
  window.__emit = emit;
  window.__emitJobEvent = (payload) => emit("job:event", payload);
  // What the running jobs block, as the backend's `jobs:blocked` (`{ group: reason }`).
  window.__emitBlockedActions = (blockedActions) => emit("jobs:blocked", { blockedActions });
  // What the backend's `logging::log` sends for each warning it makes.
  window.__emitBackendLog = (payload) => emit("backend:log", payload);
  window.__hasJobListener = () => (listeners.get("job:event") || []).length > 0;
  window.__hasListener = (eventName) => (listeners.get(eventName) || []).length > 0;

  // The footer's "Total time" line, as the backend words it.
  // The footer's "Total time". `leftOut` says why the tracks it leaves out
  // are: a playlist or USB list has no length for them, while the library
  // counts only analyzed tracks.
  const totalTimeText = (totalMs, unknown, leftOut = "without length") => {
    const seconds = Math.floor(totalMs / 1000);
    const time = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
    return `Total time: ${time}${unknown ? ` (${unknown} ${leftOut})` : ""}`;
  };
  const hasLength = (track) => track.durationMs > 0;

  // The backend's TrackSort: numbers by value, "artist" ties broken by title,
  // and the tracks of `sortedAs` by the values given there.
  const sortRows = (rows, sortBy, sortDir, sortedAs = []) => {
    const was = new Map(sortedAs.map((row) => [row.id, row]));
    if (!sortBy) return rows.slice();
    const m = sortDir === "desc" ? -1 : 1;
    const placed = (t) => ({ ...t, ...was.get(t.id) });
    const value = (t) => (sortBy === "artist" ? `${t.artist}\0${t.title}` : t[sortBy === "color" ? "colorId" : sortBy]);
    return rows.slice().sort((a, b) => {
      const av = value(placed(a));
      const bv = value(placed(b));
      if (typeof av === "number" || typeof bv === "number") return m * ((Number(av) || 0) - (Number(bv) || 0));
      const as = String(av ?? "");
      const bs = String(bv ?? "");
      return as < bs ? -m : as > bs ? m : 0;
    });
  };

  // The rows matching a search (title, artist, album), as the backend's queries do.
  const searchRows = (rows, query) => {
    const q = String(query || "").trim().toLowerCase();
    return q ? rows.filter((t) => `${t.title} ${t.artist} ${t.album || ""}`.toLowerCase().includes(q)) : rows.slice();
  };

  // One page of a track list (browse_source_files, get_playlist_tracks,
  // fetch_usb_*_tracks): searched, sorted and paged by the request, with the
  // footer's totals. `countable` decides which tracks count toward the total
  // time and `leftOut` says why the others don't (see totalTimeText); `map`
  // shapes each row on the page.
  function listPage(all, request = {}, { pageSize, countable = hasLength, leftOut, map = (t) => t } = {}) {
    const rows = sortRows(searchRows(all || [], request.query), request.sortBy, request.sortDir, request.sortedAs);
    const offset = Number(request.offset || 0) || 0;
    const limit = pageSize || Number(request.limit || 0) || rows.length;
    // A list command always serializes whole Track/UsbTrack rows. Keep the
    // shared stub honest even when a spec's map only changes a few fields.
    const items = rows.slice(offset, offset + limit).map((track) => backend.track(map(track)));
    const counted = rows.filter(countable);
    const totalDurationMs = counted.reduce((sum, t) => sum + t.durationMs, 0);
    return {
      total: rows.length,
      items,
      totalDurationMs,
      durationUnknownCount: rows.length - counted.length,
      durationText: totalTimeText(totalDurationMs, rows.length - counted.length, leftOut)
    };
  }

  // A playlist row's entry id: a track may sit in a playlist more than once,
  // so rows are addressed by entry (`entryId`, the row id) and only the older
  // whole-track form falls back to the track id.
  const entryIdOf = (row) => String(row.entryId || row.id);

  // A playlist's track order after `reorder_playlist_tracks`: a sort, or one
  // entry moved before another.
  function applyReorder(list, request) {
    const byId = new Map(list.map((t) => [entryIdOf(t), t]));
    let ids = list.map(entryIdOf);
    if (request.sortBy) ids = sortRows(list, request.sortBy, request.sortDir).map(entryIdOf);
    else if (request.moveEntryId || request.moveTrackId) {
      const moving = String(request.moveEntryId || request.moveTrackId);
      const before = request.beforeEntryId || request.beforeTrackId;
      ids = ids.filter((id) => id !== moving);
      const at = before ? ids.indexOf(String(before)) : -1;
      ids.splice(at < 0 ? ids.length : at, 0, moving);
    }
    return ids.map((id) => byId.get(id)).filter(Boolean);
  }

  // The library and the app's playlists, as `seed` sets them; the default
  // answers below read and change them as the backend does.
  // `trackColumns`: the column layout (set_track_columns keeps what it gets; an empty one is the default).
  const TRACK_COLUMNS = ["album", "genre", "year", "bpm", "key", "rating", "color", "length", "format"];
  const defaultTrackColumns = () => ({ order: TRACK_COLUMNS.slice(), hidden: ["genre", "rating", "color"] });
  const EXPORT_PLAYLIST_COLUMNS = [
    "tracks", "length", "size", "rekordboxTracks", "rekordboxLength",
    "mixxxTracks", "mixxxLength", "status", "last"
  ];
  const defaultExportPlaylistColumns = () => ({
    order: EXPORT_PLAYLIST_COLUMNS.slice(),
    hidden: ["rekordboxTracks", "rekordboxLength", "mixxxTracks", "mixxxLength"]
  });
  const store = {
    tracks: [], playlists: [], folders: [], playlistTracks: new Map(), created: 0, entrySeq: 0,
    trackColumns: defaultTrackColumns(),
    exportPlaylistColumns: defaultExportPlaylistColumns(),
    libraryCounts: {
      rekordbox: { available: true, byPlaylist: {} },
      mixxx: { available: true, byPlaylist: {} }
    }
  };
  const exportPlaylistColumnCatalog = () => [
    { id: "select", labelKey: null, group: "app", sortable: false, locked: true },
    { id: "name", labelKey: null, group: "app", sortable: true, locked: true },
    { id: "tracks", labelKey: "ui-export-playlists-col-tracks", group: "app", sortable: true, locked: false },
    { id: "length", labelKey: "ui-track-table-length", group: "app", sortable: true, locked: false },
    { id: "size", labelKey: "ui-export-playlists-col-size", group: "app", sortable: true, locked: false },
    { id: "rekordboxTracks", labelKey: "ui-export-playlists-col-tracks", group: "rekordbox", sortable: true, locked: false },
    { id: "rekordboxLength", labelKey: "ui-track-table-length", group: "rekordbox", sortable: true, locked: false },
    { id: "mixxxTracks", labelKey: "ui-export-playlists-col-tracks", group: "mixxx", sortable: true, locked: false },
    { id: "mixxxLength", labelKey: "ui-track-table-length", group: "mixxx", sortable: true, locked: false },
    { id: "status", labelKey: "ui-export-playlists-col-state", group: "usb", sortable: true, locked: false },
    { id: "last", labelKey: "ui-export-playlists-col-last-exported", group: "usb", sortable: true, locked: false },
    { id: "action", labelKey: null, group: null, sortable: false, locked: true }
  ];
  const exportPlaylistColumnGroups = () => [
    { id: "app", labelKey: "ui-export-playlists-section-app" },
    { id: "rekordbox", labelKey: "ui-export-playlists-group-compare-rekordbox" },
    { id: "mixxx", labelKey: "ui-export-playlists-group-compare-mixxx" },
    { id: "usb", labelKey: "ui-common-usb" }
  ];
  const trackColumnCatalog = () => [
    ...["drag", "select", "cover", "waveform"].map((id) => ({ id, labelKey: null, sortable: false, locked: true })),
    { id: "track", labelKey: "ui-track-table-track", sortable: true, locked: true },
    ...TRACK_COLUMNS.map((id) => ({
      id, labelKey: `ui-track-table-${id === "format" ? "fmt" : id}`, sortable: true, locked: false
    })),
    { id: "action", labelKey: null, sortable: false, locked: true },
  ];
  const playlistRow = (playlist) => ({
    source: "local", lastExportedAt: null, lastExportedUsbRoot: null, lastExportedTrackCount: null, ...playlist
  });
  const playlistName = (id) => store.playlists.find((p) => p.id === id)?.name;

  // The sidebar tree as the backend keeps it (service/playlist_tree.rs): folders
  // (`parentId`) and playlists (`folderId`) share one order per parent
  // (`rank`; none: after the ranked ones, in store order).
  const treeNodes = () => [
    ...store.folders.map((f) => ({ kind: "folder", id: f.id, parent: f.parentId || null, row: f })),
    ...store.playlists.map((p) => ({ kind: "playlist", id: p.id, parent: p.folderId || null, row: p }))
  ];
  const treeChildren = (parent) => treeNodes()
    .map((node, index) => ({ node, index }))
    .filter(({ node }) => node.parent === parent)
    .sort((a, b) => (a.node.row.rank ?? Infinity) - (b.node.row.rank ?? Infinity) || a.index - b.index)
    .map(({ node }) => node);
  const treeWalk = (parent, depth, descend, out = []) => {
    for (const node of treeChildren(parent)) {
      out.push({ node, depth });
      if (node.kind === "folder" && descend(node.row)) treeWalk(node.id, depth + 1, descend, out);
    }
    return out;
  };
  const firstRank = (parent) => Math.min(0, ...treeChildren(parent).map((n) => n.row.rank ?? 0)) - 1;
  const setChildren = (parent, nodes) => nodes.forEach((node, index) => {
    node.row.rank = index;
    if (node.kind === "folder") node.row.parentId = parent;
    else node.row.folderId = parent;
  });
  const folderPath = (folderId) => {
    const names = [];
    for (let id = folderId; id; id = store.folders.find((f) => f.id === id)?.parentId) {
      names.unshift(store.folders.find((f) => f.id === id)?.name);
    }
    return names.length ? names.join(" / ") : null;
  };
  const playlistsState = () => {
    const ordered = treeWalk(null, 0, () => true).filter(({ node }) => node.kind === "playlist");
    return {
      playlists: ordered.map(({ node }) => playlistRow({
        ...node.row, folderId: node.row.folderId || null, folderPath: folderPath(node.row.folderId)
      })),
      folders: store.folders.map((f) => ({
        id: f.id, name: f.name, parentId: f.parentId || null, collapsed: !!f.collapsed,
        deleteConfirmText: `Delete the folder "${f.name}"?`,
        toggleTooltip: f.collapsed ? "Expand" : "Collapse"
      })),
      sidebar: treeWalk(null, 0, (f) => !f.collapsed).map(({ node, depth }) => ({ kind: node.kind, id: node.id, depth })),
      playlistUsbExportStatus: []
    };
  };
  // The Add to dialog's and the Export page's rows (playlist_list_rows): the
  // tree with every folder open, a folder listing its playlists at any depth,
  // folders holding none left out.
  const listTree = () => {
    const rows = treeWalk(null, 0, () => true).map(({ node, depth }) => ({
      kind: node.kind, id: node.id, depth, name: node.kind === "folder" ? node.row.name : "", playlistIds: []
    }));
    rows.forEach((row, index) => {
      if (row.kind !== "folder") return;
      for (const next of rows.slice(index + 1)) {
        if (next.depth <= row.depth) break;
        if (next.kind === "playlist") row.playlistIds.push(next.id);
      }
    });
    return rows.filter((row) => row.kind === "playlist" || row.playlistIds.length > 0);
  };
  const tracksText = (n) => `${n} ${n === 1 ? "track" : "tracks"}`;
  // Appends every requested track occurrence (even one already linked) as a
  // fresh playlist entry; the underlying library track stays a single object.
  const addToPlaylist = (playlistId, ids) => {
    const current = store.playlistTracks.get(playlistId) || [];
    const fresh = ids.map((id) => {
      const track = store.tracks.find((t) => String(t.id) === String(id));
      return { ...(track || { id }), entryId: `entry-${++store.entrySeq}` };
    });
    store.playlistTracks.set(playlistId, [...current, ...fresh]);
    return { playlistId, added: fresh.length, skipped: 0 };
  };
  const addedText = (added, skipped, names) => `Added ${tracksText(added)} (skipped ${skipped}) to ${names}`;
  const candidateIds = (tracks) => (tracks || [])
    .map((t) => String(t?.localTrackId || t?.trackId || "").trim()).filter(Boolean);

  // The default answers that read the store (undefined: not one of them).
  function storeAnswer(command, r = {}) {
    switch (command) {
      case "browse_source_files": return ok(listPage(store.tracks, r, { leftOut: "not analyzed" }));
      case "list_matching_track_ids": {
        const trackIds = searchRows(store.tracks, r.query).map((t) => t.id);
        return ok({ trackIds, total: trackIds.length });
      }
      case "get_frontend_settings":
        return ok({
          values: {},
          trackColumns: store.trackColumns,
          exportPlaylistColumns: store.exportPlaylistColumns,
          nodeAvailable: true,
          essentiaInstalled: true
        });
      case "get_track_columns": return ok({ columns: trackColumnCatalog(), layout: store.trackColumns });
      case "set_track_columns": {
        const layout = r.layout || {};
        store.trackColumns = layout.order?.length
          ? { order: layout.order.slice(), hidden: (layout.hidden || []).slice() }
          : defaultTrackColumns();
        return ok({ layout: store.trackColumns });
      }
      case "get_export_playlist_columns":
        return ok({
          columns: exportPlaylistColumnCatalog(),
          groups: exportPlaylistColumnGroups(),
          layout: store.exportPlaylistColumns
        });
      case "set_export_playlist_columns": {
        const layout = r.layout || {};
        store.exportPlaylistColumns = layout.order?.length
          ? { order: layout.order.slice(), hidden: (layout.hidden || []).slice() }
          : defaultExportPlaylistColumns();
        return ok({ layout: store.exportPlaylistColumns });
      }
      case "get_batch_export_library_counts": {
        const requested = new Set(r.libraries || []);
        const data = { rekordboxAvailable: false, mixxxAvailable: false, rows: [] };
        for (const library of ["rekordbox", "mixxx"]) {
          if (requested.has(library)) data[`${library}Available`] = store.libraryCounts[library]?.available ?? false;
        }
        for (const playlist of store.playlists) {
          const row = { playlistId: playlist.id };
          for (const library of ["rekordbox", "mixxx"]) {
            if (!requested.has(library)) continue;
            const entry = store.libraryCounts[library]?.byPlaylist?.[playlist.id];
            if (entry) row[library] = entry;
          }
          if (row.rekordbox || row.mixxx) data.rows.push(row);
        }
        return ok(data);
      }
      case "list_playlists":
        return ok(playlistsState());
      case "get_playlist_tracks": {
        const all = store.playlistTracks.get(r.playlistId) || [];
        const unanalyzed = searchRows(all, r.query).filter((t) => !t.analysisReady).length;
        return ok({
          playlistId: r.playlistId,
          ...listPage(all, r),
          unanalyzedCount: unanalyzed,
          analyzeMissingLabel: `Analyze Missing Tracks (${unanalyzed})`,
          updateTooltip: store.playlists.find((p) => p.id === r.playlistId)?.updateTooltip || "",
          // The heading's totals cover the whole playlist, ignoring the search.
          listTrackCount: all.length,
          listSummaryText: tracksText(all.length),
          listSizeBytes: all.reduce((sum, t) => sum + (t.fileSizeBytes > 0 ? t.fileSizeBytes : 0), 0)
        });
      }
      case "create_playlist": {
        const name = String(r.name || "Untitled");
        store.created += 1;
        const playlistId = `pl-${store.created}`;
        // New playlists go to the top of their folder.
        const folderId = r.folderId || null;
        store.playlists.unshift({ id: playlistId, name, folderId, rank: firstRank(folderId) });
        store.playlistTracks.set(playlistId, []);
        return ok({ playlistId, name, statusText: `Playlist created: ${name}` });
      }
      case "rename_playlist": {
        const row = store.playlists.find((p) => p.id === r.playlistId);
        const name = String(r.name || "").trim();
        if (!row || !name) return { ok: false, error: { code: "VALIDATION", message: "rename failed" } };
        row.name = name;
        return ok({ playlistId: r.playlistId, name });
      }
      case "delete_playlist": {
        const name = playlistName(r.playlistId);
        store.playlists = store.playlists.filter((p) => p.id !== r.playlistId);
        return ok({ playlistId: r.playlistId, deleted: name !== undefined, statusText: `Playlist deleted: ${name}` });
      }
      case "create_playlist_folder": {
        const name = String(r.name || "").trim();
        store.created += 1;
        const folderId = `pf-${store.created}`;
        const parentId = r.parentId || null;
        store.folders.push({ id: folderId, name, parentId, collapsed: false, rank: firstRank(parentId) });
        return ok({ folderId, name, statusText: `Folder created: ${name}` });
      }
      case "rename_playlist_folder": {
        const folder = store.folders.find((f) => f.id === r.folderId);
        if (folder) folder.name = String(r.name || "").trim();
        return ok({ folderId: r.folderId, name: folder?.name });
      }
      case "set_playlist_folder_collapsed": {
        const folder = store.folders.find((f) => f.id === r.folderId);
        if (folder) folder.collapsed = !!r.collapsed;
        return ok({ folderId: r.folderId, collapsed: !!r.collapsed });
      }
      case "delete_playlist_folder": {
        const folder = store.folders.find((f) => f.id === r.folderId);
        if (!folder) return { ok: false, error: { code: "NOT_FOUND", message: "folder not found" } };
        const parent = folder.parentId || null;
        const siblings = treeChildren(parent).flatMap((node) => (node.id === folder.id ? treeChildren(folder.id) : [node]));
        setChildren(parent, siblings);
        store.folders = store.folders.filter((f) => f.id !== folder.id);
        return ok({ folderId: folder.id, deleted: true, statusText: `Folder deleted: ${folder.name}` });
      }
      case "move_playlist_tree_item": {
        const same = (a, b) => a.kind === b.kind && a.id === b.id;
        const node = treeNodes().find((n) => same(n, r.item));
        const target = treeNodes().find((n) => same(n, r.target));
        if (!node || !target) return { ok: false, error: { code: "NOT_FOUND", message: "not found" } };
        const parent = r.placement === "inside" ? target.id : target.parent;
        const siblings = treeChildren(parent).filter((n) => !same(n, node));
        const at = r.placement === "inside"
          ? siblings.length
          : siblings.findIndex((n) => same(n, target)) + (r.placement === "after" ? 1 : 0);
        siblings.splice(at, 0, node);
        setChildren(parent, siblings);
        if (r.placement === "inside") target.row.collapsed = false;
        return ok({ item: r.item });
      }
      case "reorder_playlist_tracks": {
        const reordered = applyReorder(store.playlistTracks.get(r.playlistId) || [], r);
        store.playlistTracks.set(r.playlistId, reordered);
        return ok({ playlistId: r.playlistId, reordered: reordered.length });
      }
      case "remove_tracks_from_playlist": {
        // Entries: one copy of a repeated track goes, not every copy.
        const gone = new Set((r.entryIds || r.trackIds || []).map(String));
        const current = store.playlistTracks.get(r.playlistId) || [];
        const kept = current.filter((t) => !gone.has(entryIdOf(t)));
        store.playlistTracks.set(r.playlistId, kept);
        const removed = current.length - kept.length;
        return ok({ playlistId: r.playlistId, removed, statusText: `Removed ${tracksText(removed)} from ${playlistName(r.playlistId)}` });
      }
      case "get_playlist_membership": {
        const ids = r.trackIds || [];
        const requested = new Map();
        for (const id of ids) {
          if (id === null || id === undefined || String(id).trim() === "") continue;
          const key = String(id);
          requested.set(key, (requested.get(key) || 0) + 1);
        }
        // In sidebar order, with each one's folder path.
        const items = playlistsState().playlists.map((p) => {
          const held = new Map();
          for (const track of store.playlistTracks.get(p.id) || []) {
            const key = String(track.id);
            held.set(key, (held.get(key) || 0) + 1);
          }
          let contained = 0;
          for (const [id, count] of requested) contained += Math.min(count, held.get(id) || 0);
          const state = contained === 0 ? "none" : contained >= ids.length ? "all" : "some";
          const noteText = { none: "", all: "Already in", some: `${contained} of ${ids.length} in` }[state];
          return { playlistId: p.id, name: p.name, contained, state, noteText };
        });
        return ok({ items, tree: listTree() });
      }
      case "add_library_selection_to_playlists":
      case "add_track_candidates_to_playlists": {
        const library = command === "add_library_selection_to_playlists";
        // `allMatching`: every track the library search matches.
        const ids = !library ? candidateIds(r.tracks)
          : r.allMatching ? searchRows(store.tracks, r.query).map((t) => t.id)
          : (r.trackIds || []).map(String);
        const requested = library ? ids.length : (r.tracks || []).length;
        const items = (r.playlistIds || []).map((id) => addToPlaylist(id, ids));
        const sum = (key) => items.reduce((total, item) => total + item[key], 0);
        // The playlists' names in request order.
        const names = (r.playlistIds || []).map(playlistName).join(", ");
        return ok({
          requested, resolved: ids.length, unresolved: requested - ids.length,
          added: sum("added"), skipped: sum("skipped"), items,
          resolutions: library ? [] : (r.tracks || []).map((t) => {
            const trackId = candidateIds([t])[0] || null;
            return { previousId: t?.trackId || null, trackId, resolvedBy: trackId ? "self" : "none", materialized: false };
          }),
          statusText: ids.length ? addedText(sum("added"), sum("skipped"), names) : ""
        });
      }
      default: return undefined;
    }
  }

  const backend = {
    ok,
    // An error answer, as the backend's `AppError` arrives.
    fail: (message, code = "INTERNAL") => ({ ok: false, error: { code, message } }),
    emit,
    listPage,
    applyReorder,
    totalTimeText,
    store,

    // `Track` / `UsbTrack` rows sent by the backend. Specs can override only
    // the fields their scenario needs, but every list/event result still has
    // the backend contract that the UI reads directly.
    track(overrides = {}) {
      const { formatCompat, transcodes, ...rest } = overrides;
      const isUsbTrack = "usbMediaPath" in overrides || "usbAnalysisPath" in overrides || "usbAnalysisPathRaw" in overrides;
      return {
        id: "track-1",
        title: "Track",
        artist: "Artist",
        album: null,
        year: null,
        genre: null,
        trackNumber: null,
        bpm: null,
        bpmMin: null,
        bpmMax: null,
        bpmAnalyzer: null,
        bpmSourceText: null,
        key: null,
        keySource: null,
        keySourceText: null,
        keyDisplay: null,
        keyColor: null,
        filePath: "/music/track.mp3",
        fileSizeBytes: null,
        formatExt: "mp3",
        sampleRateHz: null,
        bitDepth: null,
        bitrateKbps: null,
        wavExtensibleKind: null,
        durationMs: null,
        durationText: "-",
        artworkPath: null,
        artworkDataUrl: null,
        waveformPeaksPath: null,
        waveformPreview: null,
        createdAt: "2026-01-01T00:00:00Z",
        updatedAt: "2026-01-01T00:00:00Z",
        rekordboxDbSource: false,
        mixxxDbSource: false,
        isUsbPath: false,
        analysisReady: false,
        formatCompat: { severity: "ok", badge: "MP3", warning: null, tooltip: null, addBlocked: false, ...formatCompat },
        transcodes: transcodes ?? [],
        ...(isUsbTrack ? { usbMediaPath: null, usbAnalysisPath: null, usbAnalysisPathRaw: null, needsHydration: false } : {}),
        ...rest
      };
    },

    // Sets the library's tracks, the app's playlists and the column layout
    // the default answers use. A playlist's `tracks` are its rows, in order.
    seed({ tracks, playlists, trackColumns, exportPlaylistColumns, libraryCounts } = {}) {
      if (tracks) store.tracks = tracks;
      if (trackColumns) store.trackColumns = trackColumns;
      if (exportPlaylistColumns) store.exportPlaylistColumns = exportPlaylistColumns;
      if (libraryCounts) {
        store.libraryCounts = {
          rekordbox: { available: true, byPlaylist: {}, ...(libraryCounts.rekordbox || {}) },
          mixxx: { available: true, byPlaylist: {}, ...(libraryCounts.mixxx || {}) }
        };
      }
      if (playlists) {
        store.playlists = playlists.map(({ tracks: rows, ...playlist }) => playlist);
        store.playlistTracks = new Map(playlists.map((p) => [p.id, p.tracks || []]));
      }
    },

    // The real Tauri runtime: the app then subscribes to the backend's events,
    // and the bundled @tauri-apps/api invokes through `__TAURI_INTERNALS__`.
    useTauriRuntime() {
      window.isTauri = true;
      window.__TAURI_INTERNALS__ = {
        invoke: (cmd, args) => window.__TAURI__.core.invoke(cmd, args),
        transformCallback: (callback) => callback,
        convertFileSrc: (filePath) => filePath
      };
    },

    // Installs the stubbed backend. `handle(command, request, payload)`
    // answers the commands a spec cares about; whatever it leaves undefined
    // gets the default answer. Every call lands in `window.__calls`.
    install(handle, { tauriRuntime = false } = {}) {
      window.__calls = [];
      if (tauriRuntime) backend.useTauriRuntime();
      window.__TAURI__ = {
        core: {
          invoke: async (command, payload = {}) => {
            const request = payload?.request ?? payload ?? {};
            window.__calls.push({ command, payload, request: payload?.request ?? null });
            const answer = handle ? await handle(command, request, payload) : undefined;
            return answer === undefined ? backend.answer(command, payload) : answer;
          },
          convertFileSrc: (path) => path
        },
        event: { listen }
      };
    },

    // Answers some commands differently from the backend installed before:
    // `handle(command, request, payload, next)` returns an answer, or
    // undefined to pass the command on (`next()` asks the one before).
    override(handle) {
      const inner = window.__TAURI__.core.invoke;
      window.__TAURI__.core.invoke = async (command, payload = {}) => {
        const next = () => inner(command, payload);
        const answer = await handle(command, payload?.request ?? payload ?? {}, payload, next);
        const result = answer === undefined ? await next() : answer;
        recordSelectResult(command, result);
        return result;
      };
    },

    // `LibrarySourcesData` (get_library_sources). Defaults to the folders a
    // spec put in `window.__e2eSourceFolders`.
    librarySources(paths = window.__e2eSourceFolders || [], overrides = {}) {
      return {
        folders: sourceFolders(paths),
        rekordboxDbEnabled: false,
        mixxxDbEnabled: false,
        everConfigured: paths.length > 0,
        analyzeButtonLabel: paths.length > 1 ? "Analyze Libraries" : "Analyze Library",
        analyzeScanningStatus: "Scanning library files...",
        trackNotInLibraryStatus: "Track is not in the local library yet. Run Analyze Library first.",
        filtering: false,
        ...overrides
      };
    },

    // `FetchUsbPlaylistsData` (fetch_usb_playlists).
    usbPlaylists(overrides = {}) {
      const items = (overrides.items || []).map((item) => ({ selectedText: "mock selected", removeConfirmText: "mock remove confirm", ...item }));
      return {
        items: [],
        summaryText: "mock playlists summary",
        statusText: "mock playlists status",
        doneText: "mock done",
        warnings: [],
        warningText: "",
        playlistUsbExportStatus: [],
        orderEdit: backend.orderEditState(),
        orderEditBlockedText: null,
        // A spec's own playlists without the tree: each at the top level, in its order.
        tree: items.map((item) => ({ kind: "playlist", id: item.id, parentId: "", depth: 0, name: item.name })),
        ...overrides,
        items
      };
    },

    // `UsbOrderEditState`: Edit order on the USB Playlists page (off by default).
    orderEditState(overrides = {}) {
      return { active: false, changed: false, editedPlaylistIds: [], editingText: "", ...overrides };
    },

    // `UsbOrderEditData` (begin/move/sort/cancel/commit of a USB order edit).
    orderEdit(overrides = {}) {
      const { orderEdit, ...rest } = overrides;
      return {
        statusText: "",
        warnings: [],
        warningText: "",
        ...rest,
        orderEdit: backend.orderEditState(orderEdit)
      };
    },

    // `FetchUsbHistoriesData` (fetch_usb_histories).
    usbHistories(overrides = {}) {
      const items = (overrides.items || []).map((item) => ({ canExportTracklist: !!item.tracks?.length, headingText: item.name, ...item }));
      return {
        items: [],
        summaryText: "mock histories summary",
        statusText: "mock histories status",
        warnings: [],
        warningText: "",
        ...overrides,
        items
      };
    },

    // `SelectUsbData` (select_usb): an initialized, writable stick with every
    // audio format allowed, its name unread (no naming prompt) and no known
    // drives. Without a valid USB, no audio formats.
    selectUsb(overrides = {}) {
      const valid = overrides.valid ?? true;
      return {
        valid,
        normalizedRoot: "/Volumes/USB-TEST",
        canInitialize: false,
        statusText: "mock selection status",
        initHintText: "",
        warnings: [],
        audioFormats: valid ? backend.usbAudioFormats() : null,
        deviceName: null,
        devices: [],
        drives: [],
        ...overrides
      };
    },

    // `UsbDrivesChangedPayload` (usb_autoconnect_snapshot / refresh_usb_drives):
    // a saved selection is kept disconnected until a drive is selected.
    usbAutoconnectSnapshot(overrides = {}) {
      let rootPath = null;
      try {
        rootPath = window.localStorage.getItem("djusbtkit.usbRoot");
      } catch {}
      const connected = !!rootPath && window.__e2eLastSelectValid === true;
      return {
        generation: 0,
        added: [],
        removed: [],
        mounted: [],
        drives: window.__e2eLastSelectDevices || window.__e2eLastListDevices || [],
        selection: { rootPath, name: null, connected, valid: connected },
        statusNote: null,
        selectionData: null,
        ...overrides
      };
    },

    // `UsbHealthSummary`: the health card's lines and buttons.
    healthSummary(overrides = {}) {
      return {
        verdict: "READY",
        headline: "Ready to play",
        consequence: null,
        symptoms: [],
        attention: [],
        notes: [],
        repaired: [],
        repairFailed: [],
        showRepair: false,
        repairHint: null,
        filesChecked: false,
        uncheckedText: null,
        uncheckedItems: [],
        ...overrides
      };
    },

    // `RunUsbDiagnosticsData` (run_usb_diagnostics, check_usb_files).
    usbDiagnostics(overrides = {}) {
      return {
        overallStatus: "PASS",
        sectionGroups: [],
        playlistDetails: [],
        warnings: [],
        durationMs: 1,
        statusText: "mock diagnostics status",
        durationText: "mock duration",
        statusLabel: "PASS", healthText: "USB health: good",
        orderEditBlockedText: null,
        playlistUsbExportStatus: [],
        ...overrides,
        summary: backend.healthSummary(overrides.summary)
      };
    },

    // `RepairUsbDiagnosticsData` (repair_usb_diagnostics): what it did, or
    // `nameNeeded` when it asks for the unlisted-audio playlist's name first.
    repair(overrides = {}) {
      return {
        statusText: "mock repair status",
        nameNeeded: null,
        warnings: [],
        durationMs: 1,
        playlistUsbExportStatus: [],
        usbContentChanged: false,
        engineLibraryEnabled: false,
        ...overrides
      };
    },

    // `UsbPlayerMenuItem`: one player-menu category.
    playerMenuItem(kind, overrides = {}) {
      return {
        menuItemId: kind,
        kind,
        name: `Menu ${kind}`,
        label: overrides.name ?? `Menu ${kind}`,
        isVisible: true,
        sequenceNo: null,
        removable: true,
        canMoveUp: false,
        canMoveDown: false,
        ...overrides
      };
    },

    // `UpdateUsbPlayerMenuConfigData` (get/update/sync player-menu config).
    playerMenuConfig(overrides = {}) {
      return {
        updated: false,
        currentItems: [],
        availableItems: [],
        warnings: [],
        ...overrides
      };
    },

    // `UsbBackgroundColorData` (get/set_usb_background_color).
    usbBackgroundColor(overrides = {}) {
      const pdbColor = overrides.pdbColor ?? 0;
      const edbColor = overrides.edbColor ?? 0;
      const chips = Array.from({ length: 9 }, (_, color) => ({
        color,
        label: `c${color}`,
        selected: pdbColor === edbColor && pdbColor === color
      }));
      return { chips, noteText: "", statusText: "mock colour status", pdbColor: 0, edbColor: 0, writable: true, reason: null, updated: false, warnings: [], ...overrides };
    },

    // `UsbAudioFormatsData` (select_usb's audioFormats, set_usb_audio_formats): every format allowed.
    usbAudioFormats(overrides = {}) {
      return {
        formats: AUDIO_FORMATS.map((format) => ({
          format, label: format.toUpperCase(), allowed: true, locked: false, tooltip: null
        })),
        writable: true,
        hint: "",
        ...overrides
      };
    },

    // `ExportToUsbData` (export_to_usb).
    exportToUsb(overrides = {}) {
      return {
        statusText: "mock export status",
        jobId: "job-export-1",
        playlistId: "",
        playlistName: "",
        usbRoot: "/Volumes/USB-TEST",
        exportedTracks: 0,
        skippedTracks: 0,
        exportedArtworks: 0,
        exportedAnalysisFiles: 0,
        warnings: [],
        warningText: "",
        ...overrides
      };
    },

    // What every page needs answered, and an error for anything else.
    answer(command, payload = {}) {
      const request = payload?.request ?? {};
      const stored = storeAnswer(command, request);
      if (stored !== undefined) return stored;
      switch (command) {
        case "clear_frontend_log": return "";
        case "append_frontend_log":
        case "show_window":
          return null;
        case "get_backend_log_buffer": return [];
        // Startup's one-time data upgrades: nothing pending.
        case "run_data_migrations": return ok({ ran: [], retryLater: [] });
        // The real English texts (ui_texts.en.json, via coverage-fixture.mjs): specs check labels.
        case "get_ui_texts": return ok(window.__e2eUiTexts);
        case "detect_external_rekordbox_db":
        case "detect_external_mixxx_db":
          return ok({ found: false, path: null, imported: false });
        case "get_library_sources": return ok(backend.librarySources());
        case "set_frontend_setting": return ok({ saved: true });
        case "list_usb_devices": return ok({ items: [] });
        case "usb_autoconnect_snapshot":
        case "refresh_usb_drives":
          return ok(backend.usbAutoconnectSnapshot());
        case "get_blocked_actions": return ok({ blockedActions: {} });
        case "fetch_usb_playlists": return ok(backend.usbPlaylists());
        case "fetch_usb_histories": return ok(backend.usbHistories());
        case "fetch_usb_playlist_tracks":
        case "fetch_usb_history_tracks":
          return ok({ items: [], total: 0 });
        case "get_usb_player_menu_config": return ok(backend.playerMenuConfig());
        case "get_usb_background_color": return ok(backend.usbBackgroundColor());
        case "pick_usb_folder": return "/Volumes/USB-TEST";
        // The M3U pickers answer a bare path (list), like `pick_usb_folder`.
        case "pick_m3u_files": return ["/music/M3U/a.mp3", "/music/M3U/b.mp3"];
        case "pick_m3u_folder": return "/music/M3U";
        // One imported playlist per call, named after the first picked path.
        case "import_m3u_playlists": {
          const files = (request.files || []).map(String);
          if (!files.length) return ok({ imported: 0, failed: 0, added: 0, skipped: 0, playlistIds: [], warnings: [], statusText: "No playlists imported." });
          const name = String(files[0]).split("/").pop().replace(/\.m3u8?$/i, "") || "M3U";
          const playlistId = `pl-m3u-${store.playlists.length + 1}`;
          store.playlists.unshift({ id: playlistId, name, folderId: null, rank: 0 });
          store.playlistTracks.set(playlistId, []);
          return ok({
            imported: 1, failed: 0, added: 2, skipped: 0, playlistIds: [playlistId], warnings: [],
            statusText: `Imported 1 playlist with 2 tracks: ${name}.`
          });
        }
        // The playlist's Update playlist button: re-reads the M3U file the
        // playlist was imported from. A playlist that wasn't imported from a
        // file is refused, as the backend refuses it.
        case "reload_playlist_from_file": {
          const row = store.playlists.find((p) => p.id === request.playlistId);
          if (!row) return { ok: false, error: { code: "NOT_FOUND", message: `Playlist not found: ${request.playlistId}` } };
          if (!row.canUpdateFromFile) return { ok: false, error: { code: "VALIDATION", message: "Only playlists imported from a file can be updated from a file" } };
          row.updateTooltip = "The playlist matches its file.";
          return ok({
            imported: 1, failed: 0, added: (store.playlistTracks.get(request.playlistId) || []).length,
            skipped: 0, playlistIds: [request.playlistId], warnings: [],
            statusText: `Updated playlist ${row.name}: ${(store.playlistTracks.get(request.playlistId) || []).length} tracks`
          });
        }
        // The picked folder is an initialized stick; no folder, no USB.
        case "select_usb": {
          const path = String(request.path || "");
          return ok(path ? backend.selectUsb({ normalizedRoot: path }) : backend.selectUsb({ valid: false, normalizedRoot: null }));
        }
        case "run_usb_diagnostics": return ok(backend.usbDiagnostics());
        case "play_resolved_track": return ok({ playing: true, paused: false, positionMs: 0, durationMs: 0 });
        case "stop_playback_native":
        case "get_playback_status_native":
          return ok({});
        default:
          return { ok: false, error: { code: "UNKNOWN", message: `Unhandled: ${command}` } };
      }
    }
  };

  const withListSummary = (data) => ({ listSummaryText: "mock list summary", ...data });

  // A small PWV5 detail waveform (2 bytes per entry), base64.
  const pwv5 = new Uint8Array(4000);
  for (let i = 0; i < pwv5.length; i += 2) {
    const v = (2 << 13) | (3 << 10) | (5 << 7) | ((8 + (i % 20)) << 2);
    pwv5[i] = (v >> 8) & 0xff;
    pwv5[i + 1] = v & 0xff;
  }
  const detailWaveform = btoa(String.fromCharCode.apply(null, pwv5));
  const MAJORS = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
  // `TrackDetailData` (get_track_detail, get_usb_track_detail). `keyLabel`
  // renders a key in the notation the spec's settings pick.
  backend.trackDetail = (data, keyLabel = (k) => k) => ({
    firstBeatMs: null,
    cues: [],
    detailWaveform,
    keyOptions: [MAJORS, MAJORS.map((k) => `${k}m`)].map((keys, i) => ({
      label: i ? "Minor" : "Major", keys: keys.map((k) => ({ value: k, label: keyLabel(k) }))
    })),
    maxHotCues: 8,
    genre: null,
    rating: 0,
    colorId: 0,
    releaseDate: null,
    genreOptions: [],
    ...data,
    track: backend.track(data.track),
    // Each cue a whole `TrackCue`: a spec lists only the fields it cares about.
    cues: (data.cues || []).map((cue, i) => ({
      id: `cue-${i + 1}`, colorId: null, name: null, playbackStart: false, memory: false, ...cue
    }))
  });

  // The builders that fill out a spec's own answer to each command.
  const noBackups = { summaryText: "", emptyText: "", items: [] };
  const SHAPES = {
    list_playlists: (data) => withSidebar(data),
    get_batch_export_overview: (data) => withListTree(data && { folders: [], ...data }, data?.rows, "playlistId"),
    get_playlist_membership: (data) => withListTree(data, data.items, "playlistId"),
    get_library_sources: (data) => backend.librarySources([], data),
    fetch_usb_playlists: backend.usbPlaylists,
    fetch_usb_histories: backend.usbHistories,
    select_usb: backend.selectUsb,
    run_usb_diagnostics: backend.usbDiagnostics,
    check_usb_files: backend.usbDiagnostics,
    repair_usb_diagnostics: (data) => backend.repair(
      data.diagnostics ? { ...data, diagnostics: backend.usbDiagnostics(data.diagnostics) } : data
    ),
    get_usb_player_menu_config: backend.playerMenuConfig,
    update_usb_player_menu_config: backend.playerMenuConfig,
    get_usb_background_color: backend.usbBackgroundColor,
    set_usb_background_color: backend.usbBackgroundColor,
    set_usb_audio_formats: backend.usbAudioFormats,
    export_to_usb: backend.exportToUsb,
    fetch_usb_playlist_tracks: withListSummary,
    fetch_usb_history_tracks: withListSummary,
    browse_source_files: withListSummary,
    get_track_detail: (data) => backend.trackDetail(data),
    get_usb_track_detail: (data) => backend.trackDetail(data),
    get_playlist_tracks: withListSummary,
    begin_usb_order_edit: backend.orderEdit,
    move_usb_playlist: backend.orderEdit,
    move_usb_playlist_track: backend.orderEdit,
    sort_usb_playlist_tracks: backend.orderEdit,
    cancel_usb_order_edit: backend.orderEdit,
    commit_usb_order_edit: backend.orderEdit,
    remove_usb_playlist: (data) => ({ statusText: "mock remove status", warningText: "", ...data }),
    set_usb_device_name: (data) => ({ statusText: "mock rename status", updated: true, ...data }),
    restore_usb_backup: (data) => ({ statusText: "mock restore status", backups: noBackups, ...data }),
    delete_usb_backup: (data) => ({ statusText: "mock delete status", backups: noBackups, ...data }),
    prune_usb_device: (data) => ({ pruned: true, devices: [], ...data })
  };

  // A spec's own playlists without the tree: each at the top level, in its order.
  function withSidebar(data) {
    if (!data || typeof data !== "object" || !Array.isArray(data.playlists) || data.sidebar) return data;
    return {
      folders: [],
      sidebar: data.playlists.map((p) => ({ kind: "playlist", id: p.id, depth: 0 })),
      ...data
    };
  }

  // A spec's own rows without `tree`: each at the top level, in its order.
  function withListTree(data, rows, key) {
    if (!data || typeof data !== "object" || data.tree || !Array.isArray(rows)) return data;
    return { tree: rows.map((row) => ({ kind: "playlist", id: row[key], depth: 0, name: "", playlistIds: [] })), ...data };
  }

  // Every string the backend answered with: data and response text, which the test-language
  // check (`uiTextCheck` in coverage-fixture.mjs) doesn't count as the UI's own text.
  const answerStrings = new Set();
  window.__e2eAnswerStrings = answerStrings;
  function recordStrings(value, depth = 0) {
    if (typeof value === "string") answerStrings.add(value);
    else if (value && typeof value === "object" && depth < 12) {
      for (const item of Object.values(value)) recordStrings(item, depth + 1);
    }
  }

  // The commands that change the playlists: the backend answers each with the
  // playlists as they now are (`WithPlaylists`), i.e. what list_playlists
  // answers. A spec's answer that leaves them out gets its own list_playlists'.
  const PLAYLIST_CHANGES = new Set([
    "create_playlist", "rename_playlist", "delete_playlist", "remove_tracks_from_playlist",
    "create_playlist_folder", "rename_playlist_folder", "delete_playlist_folder",
    "set_playlist_folder_collapsed", "move_playlist_tree_item",
    "reorder_playlist_tracks", "add_track_candidates_to_playlists", "add_library_selection_to_playlists",
    "import_external_playlists", "import_m3u_playlists", "reload_playlist_from_file", "export_to_usb", "export_playlists_to_usb", "set_usb_device_name", "select_usb",
    "restore_usb_backup", "set_export_sync_mode",
    "fetch_usb_playlists", "run_usb_diagnostics", "repair_usb_diagnostics"
  ]);

  // Answers given their playlists here, not by a spec, carry this mark (kept
  // through a spec's spread): a spec's invoke that passes the command on to the
  // one it replaced got them from that one's list_playlists, so they're taken
  // again from the spec's own.
  const FILLED = "__mockFilledPlaylists";

  async function withPlaylists(invoke, command, raw) {
    if (!PLAYLIST_CHANGES.has(command) || !raw?.ok || !raw.data || typeof raw.data !== "object") return raw;
    if ("playlists" in raw.data && !raw.data[FILLED]) return { ...raw, data: withSidebar(raw.data) };
    const listed = await invoke("list_playlists", {});
    if (!listed?.ok) return raw;
    listed.data = withSidebar(listed.data);
    // A spec's own export status (its answer without playlists) stays: it is
    // what that spec tests. A re-fill takes the outer spec's list as a whole.
    const data = raw.data[FILLED]
      ? { ...raw.data, ...listed.data }
      : { ...listed.data, ...raw.data };
    return { ...raw, data: { ...data, [FILLED]: true } };
  }

  function recordSelectResult(command, result) {
    if (!result?.ok || !result.data) return;
    if (command === "list_usb_devices") {
      window.__e2eLastListDevices = result.data.items || [];
    }
    if (command === "select_usb") {
      window.__e2eLastSelectDevices = result.data.devices || [];
      window.__e2eLastSelectValid = result.data.valid === true;
    }
    if (command === "prune_usb_device" && Array.isArray(result.data.devices)) {
      window.__e2eLastListDevices = result.data.devices;
      if (window.__e2eLastSelectDevices) window.__e2eLastSelectDevices = result.data.devices;
    }
  }

  function shaped(invoke) {
    return async (command, payload) => {
      const raw = await withPlaylists(invoke, command, await invoke(command, payload));
      const shape = SHAPES[command];
      const result = !shape || !raw?.ok || !raw.data || typeof raw.data !== "object"
        ? raw
        : { ...raw, data: shape(raw.data) };
      recordSelectResult(command, result);
      if (command !== "get_ui_texts") recordStrings(result);
      return result;
    };
  }

  // Wraps `core.invoke` -- including one a spec swaps in later, which may
  // call the one it replaced -- so its answers come out shaped.
  function shapeAnswers(core) {
    if (!core || typeof core.invoke !== "function") return;
    let inner = core.invoke;
    Object.defineProperty(core, "invoke", {
      configurable: true,
      enumerable: true,
      get: () => shaped(inner),
      set: (fn) => { inner = fn; }
    });
  }

  let tauri;
  Object.defineProperty(window, "__TAURI__", {
    configurable: true,
    get: () => tauri,
    set: (value) => {
      tauri = value;
      shapeAnswers(value?.core);
    }
  });

  window.__e2eBackend = backend;
})();
