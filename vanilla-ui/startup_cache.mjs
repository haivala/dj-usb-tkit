// The warm start: what the last start read (the playlists, the library's
// sources and its first page) is kept in `localStorage`, so the window shows
// the sidebar and the library rows at once instead of waiting for the backend
// to answer the same reads again. The backend's answers then replace it as
// they arrive.
//
// A snapshot is only a picture from the last run: the first load does not
// trust it for long. It carries the library's source folders, so a snapshot
// taken with another set of folders (or a newer shape) is dropped.

import { STORAGE_KEY_STARTUP_SNAPSHOT } from "./settings_keys.mjs";

const SNAPSHOT_VERSION = 1;

function storageOf(ctx) {
  try {
    return ctx.localStorage || null;
  } catch {
    return null;
  }
}

// The snapshot as stored, or null: missing, corrupt, or a shape this build
// doesn't know.
export function readStartupSnapshot(ctx) {
  const storage = storageOf(ctx);
  if (!storage) return null;
  let snapshot;
  try {
    snapshot = JSON.parse(storage.getItem(STORAGE_KEY_STARTUP_SNAPSHOT) || "null");
  } catch {
    return null;
  }
  if (!snapshot || snapshot.version !== SNAPSHOT_VERSION) return null;
  if (!snapshot.playlists || !Array.isArray(snapshot.playlists.playlists)) return null;
  if (!snapshot.librarySources) return null;
  if (snapshot.libraryPage && !Array.isArray(snapshot.libraryPage.items)) return null;
  return snapshot;
}

export function clearStartupSnapshot(ctx) {
  try {
    storageOf(ctx)?.removeItem(STORAGE_KEY_STARTUP_SNAPSHOT);
  } catch {
    // storage unavailable: nothing to clear
  }
}

// Writes the snapshot. A failed write (quota, storage off) leaves the app
// running without a warm start next time.
export function writeStartupSnapshot(ctx, snapshot) {
  try {
    storageOf(ctx)?.setItem(
      STORAGE_KEY_STARTUP_SNAPSHOT,
      JSON.stringify({ version: SNAPSHOT_VERSION, savedAt: Date.now(), ...snapshot }),
    );
  } catch {
    // keep going without the snapshot
  }
}

// The sources are the same set of folders, so the snapshot still describes
// the library the backend will answer for. A folder added or removed since
// makes the snapshot stale at once; the next answers replace it.
function sameSourceFolders(snapshot, sources) {
  const a = (snapshot.librarySources?.folders || []).map((folder) => folder.path).sort();
  const b = (sources?.folders || []).map((folder) => folder.path).sort();
  return a.length === b.length && a.every((path, i) => path === b[i]);
}

// Shows the last run's playlists and library first page. Returns whether it
// showed anything. Only the start's first view is restored: the search box
// and the sort are the defaults, and the library query is the empty one.
export function applyStartupSnapshot(ctx, snapshot) {
  const { state } = ctx;
  if (!snapshot) return false;
  if (state.libraryQuery) return false;
  // The library still has the folders the snapshot was taken with: the
  // state starts with no folders (or the old ones until the sources answer
  // is in), and the sources answer replaces both the snapshot and the page
  // if the folders changed.
  const current = state.librarySources;
  if (current?.folders?.length && !sameSourceFolders(snapshot, current)) return false;
  try {
    ctx.applyLibrarySources(snapshot.librarySources);
    ctx.applyPlaylistsState(snapshot.playlists);
    if (snapshot.libraryPage) ctx.libraryTracksCtl.restoreFirstPage(snapshot.libraryPage, snapshot.libraryQuery || "");
    return true;
  } catch (err) {
    console.warn("Startup snapshot could not be shown:", err);
    clearStartupSnapshot(ctx);
    return false;
  }
}

// Keeps the snapshot current: each of the start's answers updates its part,
// and the whole is written once (the last write wins). A part's answer
// replaces that part of the snapshot. When the folder set changes, the page
// read for the old set is dropped -- the next start shows it only after the
// sources and the page agree again.
export function createStartupSnapshotRecorder(ctx) {
  let snapshot = readStartupSnapshot(ctx);
  const pending = { playlists: null, librarySources: null, libraryPage: null };
  // The folder set the stored snapshot's page was read for.
  let heldFolders = snapshot?.librarySources?.folders || null;
  let timer = null;

  function flush() {
    timer = null;
    const next = {
      playlists: pending.playlists || snapshot?.playlists || null,
      librarySources: pending.librarySources || snapshot?.librarySources || null,
      libraryPage: pending.libraryPage,
      libraryQuery: "",
    };
    // The folders the snapshot held, not the ones the previous flush wrote.
    const foldersChanged = pending.librarySources && heldFolders
      && !sameSourceFolders({ librarySources: { folders: heldFolders } }, pending.librarySources);
    if (foldersChanged) {
      // The folders changed: the page read before belongs to the old set.
      next.libraryPage = null;
    }
    if (pending.librarySources) heldFolders = pending.librarySources.folders;
    if (pending.libraryPage) heldFolders = next.librarySources?.folders || heldFolders;
    pending.libraryPage = null;
    snapshot = next;
    if (foldersChanged) {
      // The stored picture is no longer of this library: the next start
      // waits for both answers instead of showing it.
      clearStartupSnapshot(ctx);
      snapshot = { ...next, libraryPage: null };
      return;
    }
    if (next.playlists && next.librarySources && next.libraryPage) {
      writeStartupSnapshot(ctx, next);
    }
  }

  function schedule() {
    if (timer) return;
    timer = setTimeout(flush, 0);
  }

  return {
    // The playlists answer (`list_playlists`).
    recordPlaylists(data) {
      pending.playlists = data;
      schedule();
    },
    // The sources answer (`get_library_sources`).
    recordLibrarySources(data) {
      pending.librarySources = data;
      schedule();
    },
    // The first library page (`browse_source_files` with offset 0).
    recordLibraryPage(data, libraryQuery = "") {
      pending.libraryPage = data;
      pending.libraryQuery = libraryQuery;
      schedule();
    },
    flushNow: flush,
  };
}
