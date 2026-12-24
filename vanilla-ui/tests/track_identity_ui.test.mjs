import test from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { showTrackRow } from "../components/library/actions.mjs";
import { resolveRowActionTrack } from "../components/track-list/track_actions.mjs";
import { makeTestCtx, makeTrack } from "./test_helpers.mjs";

test("showTrackRow with replaces shows a listed file's new library row in place of its own", () => {
  const ctx = makeTestCtx();
  const path = "/music/a.mp3";
  ctx.state.tracks = [makeTrack({ id: path, title: "A", filePath: path, durationMs: 1000, waveformPreview: [1] })];
  ctx.state.selectedTrackIds = new Set([path]);
  ctx.state.playlists = [{ tracks: [makeTrack({ id: path, title: "A", filePath: path })] }];
  ctx.el.libraryTableBody.append(ctx.buildTrackTableRow(ctx.state.tracks[0], { origin: "local", index: 0 }));
  const copy = ctx.state.tracks[0];

  showTrackRow(ctx, makeTrack({ id: "lib-1", title: "A", filePath: path, durationMs: 1000, bpm: 128, waveformPreview: [1] }),
    { replaces: path });

  // The same object, now the library row.
  assert.equal(ctx.state.tracks[0], copy);
  assert.equal(copy.id, "lib-1");
  assert.equal(copy.bpm, 128);
  assert.equal(ctx.state.playlists[0].tracks[0].id, "lib-1");
  assert.equal(ctx.state.selectedTrackIds.has("lib-1"), true);
  assert.equal(ctx.state.selectedTrackIds.has(path), false);
  const row = ctx.el.libraryTableBody.querySelector(".track-grid-row");
  assert.equal(row.dataset.trackId, "lib-1");
  for (const node of row.querySelectorAll("[data-id]")) assert.equal(node.dataset.id, "lib-1");
});

test("showTrackRow keeps the source a playlist's copy was read with", () => {
  const ctx = makeTestCtx();
  const usbOff = { kind: "usb", missing: true, tooltip: "USB not connected: /stick/a.mp3" };
  const copy = makeTrack({ id: "a", title: "Old", fileSource: usbOff });
  ctx.state.playlists = [{ id: "p1", name: "P1", tracks: [copy] }];
  showTrackRow(ctx, makeTrack({ id: "a", title: "New" }));
  assert.equal(copy.title, "New");
  assert.deepEqual(copy.fileSource, usbOff);
});

test("showTrackRow updates every repeated app-playlist copy and keeps its own entry", () => {
  const ctx = makeTestCtx();
  ctx.state.currentPlaylistId = "p1";
  const exportFile = { kind: "transcode", badge: "MP3", tooltip: "export" };
  const fileSource = { kind: "usb", missing: false, tooltip: "USB" };
  const first = makeTrack({ id: "a", entryId: "entry-1", title: "Old", exportFile, bpm: 120, year: 2001 });
  const second = makeTrack({ id: "a", entryId: "entry-2", title: "Old", fileSource, bpm: 120, year: 2001 });
  ctx.state.playlists = [{ id: "p1", name: "P1", tracks: [first, second] }];
  ctx.state.trackSelections.playlist.ids = new Set(["entry-2"]);
  for (const [index, copy] of [first, second].entries()) {
    ctx.el.playlistTracksBody.append(ctx.buildTrackTableRow(copy, { origin: "local", index }));
  }

  showTrackRow(ctx, makeTrack({ id: "a", entryId: "entry-from-update", title: "New", bpm: null, year: 2024 }));

  assert.equal(first.title, "New");
  assert.equal(second.title, "New");
  assert.equal(first.entryId, "entry-1");
  assert.equal(second.entryId, "entry-2");
  assert.deepEqual(first.exportFile, exportFile);
  assert.deepEqual(second.fileSource, fileSource);
  assert.equal(first.bpm, null);
  assert.equal(second.bpm, null);
  assert.equal(first.year, 2024);
  assert.equal(second.year, 2024);
  assert.equal(ctx.state.trackSelections.playlist.ids.has("entry-2"), true);
  const rows = ctx.el.playlistTracksBody.querySelectorAll(".track-grid-row");
  assert.equal(rows.length, 2);
  assert.equal(rows[0].dataset.trackId, "entry-1");
  assert.equal(rows[1].dataset.trackId, "entry-2");
  assert.equal(rows[0].querySelector(".td-year").textContent, "2024");
  assert.equal(rows[1].querySelector(".td-year").textContent, "2024");
});

test("showTrackRow updates every USB copy and keeps each occurrence identity", () => {
  const ctx = makeTestCtx();
  const path = "/Contents/a.mp3";
  const first = makeTrack({
    id: "501", title: "Old", usbMediaPath: path, entryId: "usb-entry:path:/Contents/a.mp3:0", bpm: 120, year: 2001,
  });
  const second = makeTrack({
    id: "501", title: "Old", usbMediaPath: path, entryId: "usb-entry:path:/Contents/a.mp3:1", bpm: 120, year: 2001,
  });
  const history = makeTrack({ id: "501", title: "Old", usbMediaPath: path, bpm: 120, year: 2001 });
  ctx.el.usbPlaylistTracks.append(ctx.buildTrackTableRow(first, { origin: "usb", index: 0 }));
  ctx.el.usbPlaylistTracks.append(ctx.buildTrackTableRow(second, { origin: "usb", index: 1 }));
  ctx.el.historyTracks.append(ctx.buildTrackTableRow(history, { origin: "usb", index: 0 }));
  ctx.usbPlaylistTracksCtl = {
    items: [first, second],
    keepPlace() {},
    patchRow(track, patcher) { return patcher(ctx.el.usbPlaylistTracks, track); },
  };
  ctx.usbHistoryTracksCtl = {
    items: [history],
    keepPlace() {},
    patchRow(track, patcher) { return patcher(ctx.el.historyTracks, track); },
  };

  showTrackRow(ctx, makeTrack({
    id: "501", title: "New", usbMediaPath: path, entryId: "usb-entry:path:/Contents/a.mp3:0", bpm: null, year: 2024,
  }));

  assert.equal(first.title, "New");
  assert.equal(second.title, "New");
  assert.equal(history.title, "New");
  assert.equal(first.entryId, "usb-entry:path:/Contents/a.mp3:0");
  assert.equal(second.entryId, "usb-entry:path:/Contents/a.mp3:1");
  assert.equal("entryId" in history, false);
  assert.equal(first.bpm, null);
  assert.equal(second.bpm, null);
  assert.equal(history.bpm, null);
  assert.equal(ctx.el.usbPlaylistTracks.querySelectorAll(".td-year")[0].textContent, "2024");
  assert.equal(ctx.el.usbPlaylistTracks.querySelectorAll(".td-year")[1].textContent, "2024");
  assert.equal(ctx.el.historyTracks.querySelector(".td-year").textContent, "2024");
});

test("row action fallback resolves a repeated playlist occurrence by its row identity", () => {
  const { document } = new JSDOM("<!doctype html><body></body></html>").window;
  const first = makeTrack({ id: "a", entryId: "entry-1", title: "A" });
  const second = makeTrack({ id: "a", entryId: "entry-2", title: "A" });
  const row = document.createElement("div");
  row.className = "track-grid-row";
  row.dataset.trackId = "entry-2";
  const control = document.createElement("button");
  control.dataset.id = "a";
  row.append(control);
  document.body.append(row);
  assert.equal(resolveRowActionTrack([first, second], control), second);
});

test("showTrackRow with replaces keeps a playlist entry and moves local selection and playback", () => {
  const ctx = makeTestCtx();
  const oldId = "/music/a.mp3";
  const newId = "lib-1";
  ctx.state.currentPlaylistId = "p1";
  ctx.state.tracks = [makeTrack({ id: oldId, title: "A", filePath: oldId })];
  const playlistCopy = makeTrack({ id: oldId, entryId: "entry-1", title: "A", filePath: oldId });
  ctx.state.playlists = [{ id: "p1", name: "P1", tracks: [playlistCopy] }];
  ctx.state.trackSelections.library.ids = new Set([oldId]);
  ctx.state.trackSelections.library.rows = new Map([[oldId, ctx.state.tracks[0]]]);
  ctx.state.playbackActive = true;
  ctx.state.playbackRowKey = `local:${oldId}`;
  ctx.state.playbackTrackId = oldId;
  ctx.el.libraryTableBody.append(ctx.buildTrackTableRow(ctx.state.tracks[0], { origin: "local", index: 0 }));
  ctx.el.playlistTracksBody.append(ctx.buildTrackTableRow(playlistCopy, { origin: "local", index: 0 }));

  showTrackRow(ctx, makeTrack({ id: newId, title: "A", filePath: oldId }), { replaces: oldId });

  assert.equal(playlistCopy.id, newId);
  assert.equal(playlistCopy.entryId, "entry-1");
  assert.equal(ctx.state.trackSelections.library.ids.has(newId), true);
  assert.equal(ctx.state.trackSelections.library.ids.has(oldId), false);
  assert.equal(ctx.state.trackSelections.library.rows.get(newId), ctx.state.tracks[0]);
  assert.equal(ctx.state.playbackRowKey, `local:${newId}`);
  assert.equal(ctx.state.playbackTrackId, newId);
  const libraryRow = ctx.el.libraryTableBody.querySelector(".track-grid-row");
  assert.equal(libraryRow.dataset.trackId, newId);
  assert.equal(libraryRow.dataset.playbackRow, `local:${newId}`);
  const playlistRow = ctx.el.playlistTracksBody.querySelector(".track-grid-row");
  assert.equal(playlistRow.dataset.trackId, "entry-1");
  assert.equal(playlistRow.dataset.playbackRow, "local:entry-1");
});
