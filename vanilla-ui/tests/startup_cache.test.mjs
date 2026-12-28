import test from "node:test";
import assert from "node:assert/strict";
import {
  readStartupSnapshot,
  writeStartupSnapshot,
  clearStartupSnapshot,
  applyStartupSnapshot,
  createStartupSnapshotRecorder,
} from "../startup_cache.mjs";
import { STORAGE_KEY_STARTUP_SNAPSHOT } from "../settings_keys.mjs";

function memoryStorage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (key) => (map.has(key) ? map.get(key) : null),
    setItem: (key, value) => { map.set(key, String(value)); },
    removeItem: (key) => { map.delete(key); },
    raw: map,
  };
}

const sources = (paths) => ({
  folders: paths.map((path) => ({ path, label: path, parent: null, enabled: true, missing: false })),
  everConfigured: true,
});
const playlists = { playlists: [{ id: "p1", name: "Set" }], folders: [], sidebar: [], playlistUsbExportStatus: {} };
const page = { items: [{ id: "t1" }], total: 1, durationText: "Total time: 0:00" };

function ctxWith(storage) {
  const calls = [];
  const ctx = {
    localStorage: storage,
    state: { libraryQuery: "" },
    applyLibrarySources: (s) => calls.push(["sources", s]),
    applyPlaylistsState: (p) => calls.push(["playlists", p]),
    libraryTracksCtl: { restoreFirstPage: (p, q) => calls.push(["page", p, q]), rerender: () => calls.push(["rerender"]) },
  };
  return { ctx, calls };
}

test("a snapshot is read back only in the shape this build wrote", () => {
  const storage = memoryStorage();
  const { ctx } = ctxWith(storage);
  writeStartupSnapshot(ctx, { playlists, librarySources: sources(["/music"]), libraryPage: page });
  const snapshot = readStartupSnapshot(ctx);
  assert.deepEqual(snapshot.playlists, playlists);
  assert.deepEqual(snapshot.libraryPage, page);
  assert.equal(snapshot.version, 1);

  // Another shape, or a corrupt value: nothing to restore.
  storage.setItem(STORAGE_KEY_STARTUP_SNAPSHOT, JSON.stringify({ version: 2, playlists }));
  assert.equal(readStartupSnapshot(ctx), null);
  storage.setItem(STORAGE_KEY_STARTUP_SNAPSHOT, "{not json");
  assert.equal(readStartupSnapshot(ctx), null);
  clearStartupSnapshot(ctx);
  assert.equal(readStartupSnapshot(ctx), null);
});

test("applying the snapshot shows the playlists, the sources and the first page at once", () => {
  const storage = memoryStorage();
  const { ctx, calls } = ctxWith(storage);
  writeStartupSnapshot(ctx, { playlists, librarySources: sources(["/music"]), libraryPage: page });
  const applied = applyStartupSnapshot(ctx, readStartupSnapshot(ctx));
  assert.equal(applied, true);
  assert.deepEqual(calls.map(([kind]) => kind), ["sources", "playlists", "page"]);
  assert.deepEqual(calls[2][1], page);
  assert.equal(calls[2][2], "");
});

test("a snapshot for another set of folders, or with a search, is not shown", () => {
  const storage = memoryStorage();
  const { ctx, calls } = ctxWith(storage);
  writeStartupSnapshot(ctx, { playlists, librarySources: sources(["/music"]), libraryPage: page });

  ctx.state.libraryQuery = "techno";
  assert.equal(applyStartupSnapshot(ctx, readStartupSnapshot(ctx)), false);
  ctx.state.libraryQuery = "";

  // The library's folders are no longer the ones the snapshot was taken
  // with: the snapshot is stale.
  ctx.state.librarySources = sources(["/music", "/more"]);
  assert.equal(applyStartupSnapshot(ctx, readStartupSnapshot(ctx)), false);
  assert.equal(calls.length, 0);
  // No folders yet (the start before the sources answer): the snapshot is
  // what the library will have, so it is shown.
  ctx.state.librarySources = sources([]);
  assert.equal(applyStartupSnapshot(ctx, readStartupSnapshot(ctx)), true);
  assert.equal(calls.length, 3);
});

test("the recorder writes a snapshot only once all three answers are in, and keeps it current", () => {
  const storage = memoryStorage();
  const { ctx } = ctxWith(storage);
  const recorder = createStartupSnapshotRecorder(ctx);

  recorder.recordPlaylists(playlists);
  recorder.recordLibrarySources(sources(["/music"]));
  recorder.flushNow();
  // No library page yet: nothing to restore, nothing written.
  assert.equal(readStartupSnapshot(ctx), null);

  recorder.recordLibraryPage(page, "");
  recorder.flushNow();
  const first = readStartupSnapshot(ctx);
  assert.deepEqual(first.playlists, playlists);
  assert.deepEqual(first.libraryPage, page);

  // A later answer replaces its part; the rest stays.
  const nextPage = { items: [{ id: "t2" }], total: 2, durationText: "Total time: 0:00" };
  recorder.recordLibraryPage(nextPage, "");
  recorder.flushNow();
  const second = readStartupSnapshot(ctx);
  assert.deepEqual(second.libraryPage, nextPage);
  assert.deepEqual(second.playlists, playlists);

  // The folders changed: the stored page belongs to the old set and is
  // dropped, so the next start doesn't show a stale library.
  recorder.recordLibrarySources(sources(["/music", "/more"]));
  recorder.flushNow();
  assert.equal(readStartupSnapshot(ctx), null);
});
