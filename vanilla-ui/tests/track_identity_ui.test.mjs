import test from "node:test";
import assert from "node:assert/strict";
import {
  setTrackAnalyzingState,
  showTrackRow
} from "../components/library/actions.mjs";
import { makeTestCtx } from "./test_helpers.mjs";

const track = (overrides = {}) => ({
  id: "track-1", title: "Track", artist: "Artist", album: null, year: null, genre: null,
  trackNumber: null, bpm: null, bpmAnalyzer: null, bpmSourceText: null, key: null, keySource: null,
  keySourceText: null, keyDisplay: null, keyColor: null, filePath: "/music/track.mp3", fileSizeBytes: null,
  formatExt: "mp3", sampleRateHz: null, bitDepth: null, bitrateKbps: null, wavExtensibleKind: null,
  durationMs: null, durationText: "-", artworkPath: null, artworkDataUrl: null, waveformPeaksPath: null,
  waveformPreview: null, createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z",
  rekordboxDbSource: false, mixxxDbSource: false, isUsbPath: false, analysisReady: false,
  formatCompat: { severity: "ok", badge: "MP3", warning: null, tooltip: null, addBlocked: false }, transcodes: [], ...overrides
});

test("setTrackAnalyzingState updates the set and the rendered library row", async () => {
  const ctx = makeTestCtx();
  ctx.state.tracks = [track({ id: "x", title: "X", durationMs: 1000, bpm: 120, waveformPreview: [1] })];
  ctx.el.libraryTableBody.append(ctx.buildTrackTableRow(ctx.state.tracks[0], { origin: "local", index: 0 }));
  const row = ctx.el.libraryTableBody.querySelector('.track-grid-row[data-track-id="x"]');

  setTrackAnalyzingState(ctx, "x", true);
  assert.equal(ctx.state.analyzingTrackIds.has("x"), true);
  assert.equal(row.classList.contains("is-analyzing"), true);

  setTrackAnalyzingState(ctx, "x", false);
  assert.equal(ctx.state.analyzingTrackIds.has("x"), false);
  assert.equal(row.classList.contains("is-analyzing"), false);
});

test("showTrackRow with replaces shows a listed file's new library row in place of its own", () => {
  const ctx = makeTestCtx();
  const path = "/music/a.mp3";
  ctx.state.tracks = [track({ id: path, title: "A", filePath: path, durationMs: 1000, waveformPreview: [1] })];
  ctx.state.selectedTrackIds = new Set([path]);
  ctx.state.playlists = [{ tracks: [track({ id: path, title: "A", filePath: path })] }];
  ctx.el.libraryTableBody.append(ctx.buildTrackTableRow(ctx.state.tracks[0], { origin: "local", index: 0 }));
  const copy = ctx.state.tracks[0];

  showTrackRow(ctx, track({ id: "lib-1", title: "A", filePath: path, durationMs: 1000, bpm: 128, waveformPreview: [1] }),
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
  const copy = track({ id: "a", title: "Old", fileSource: usbOff });
  ctx.state.playlists = [{ id: "p1", name: "P1", tracks: [copy] }];
  showTrackRow(ctx, track({ id: "a", title: "New" }));
  assert.equal(copy.title, "New");
  assert.deepEqual(copy.fileSource, usbOff);
});
