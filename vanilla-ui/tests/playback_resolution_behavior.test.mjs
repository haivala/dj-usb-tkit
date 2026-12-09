import test from "node:test";
import assert from "node:assert/strict";
import "./test_helpers.mjs";
import { playTrackFromOrigin } from "../components/playback/actions.mjs";

const localTrack = {
  id: "t-local",
  title: "Track",
  artist: "Artist",
  album: "Album",
  bpm: 124,
  fileSizeBytes: 1000,
  filePath: "/music/Track.mp3",
};
// A `UsbTrack` as the backend sends it: no album, BPM or size read yet.
const usbTrack = {
  id: "t-usb",
  title: "Track",
  artist: "Artist",
  album: null,
  bpm: null,
  fileSizeBytes: null,
  filePath: "/usb/Contents/Track.mp3",
};

function playbackState(overrides = {}) {
  return {
    usbRoot: null,
    usbRootValid: false,
    playbackActive: false,
    playbackTrackId: null,
    playbackPath: null,
    playbackRowKey: null,
    activeWaveform: null,
    ...overrides,
  };
}

function playbackCtx(state, { command, emitStatus = () => {} } = {}) {
  return {
    state,
    command,
    document: { querySelectorAll: () => [] },
    requestAnimationFrameFn: () => 0,
    cancelAnimationFrameFn: () => {},
    emitStatus,
    warn: () => {},
  };
}

function backendPlayback(overrides = {}) {
  return {
    path: "/music/Track.mp3",
    playing: true,
    durationMs: 1000,
    positionMs: 100,
    trackId: "t-local",
    matchedBy: "hash",
    source: "library",
    libraryResolved: true,
    hasUsbContext: false,
    playingText: "Playing from Library: Artist - Track",
    ...overrides,
  };
}

test("playTrackFromOrigin delegates playback resolution to one backend command", async () => {
  const calls = [];
  const state = playbackState({ usbRoot: "/usb", usbRootValid: true });
  let status = "";

  await playTrackFromOrigin(playbackCtx(state, {
    emitStatus: (text) => { status = text; },
    command: async (name, payload) => {
      calls.push({ name, payload });
      assert.equal(name, "play_resolved_track");
      return backendPlayback({
        hasUsbContext: true,
      });
    },
  }), usbTrack, "usb", { rowKey: "r1", startRatio: 0.25 });

  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0].payload, {
    title: "Track",
    artist: "Artist",
    album: null,
    bpm: null,
    filePath: "/usb/Contents/Track.mp3",
    fileSizeBytes: null,
    trackId: "t-usb",
    origin: "usb",
    usbRoot: "/usb",
    usbRootValid: true,
    startOffsetMs: null,
    startRatio: 0.25,
    startPaused: false,
  });
  assert.equal(state.playbackActive, true);
  assert.equal(state.playbackTrackId, "t-local");
  assert.equal(state.playbackPath, "/music/Track.mp3");
  assert.equal(state.playbackRowKey, "r1");
  assert.equal(state.playbackStatusText, "Playing from Library: Artist - Track");
  assert.match(status, /Playing from Library: Artist - Track/);
});

test("playTrackFromOrigin commits a backend USB fallback result without local fallback logic", async () => {
  const state = playbackState({ usbRoot: "/usb", usbRootValid: true });
  let status = "";

  await playTrackFromOrigin(playbackCtx(state, {
    emitStatus: (text) => { status = text; },
    command: async (name) => {
      assert.equal(name, "play_resolved_track");
      return backendPlayback({
        path: "/usb/Contents/Track.mp3",
        trackId: "t-usb",
        matchedBy: "none",
        source: "usb",
        libraryResolved: false,
        hasUsbContext: true,
        playingText: "Playing from USB: Artist - Track",
      });
    },
  }), usbTrack, "usb", { rowKey: "r1" });

  assert.equal(state.playbackTrackId, "t-usb");
  assert.equal(state.playbackPath, "/usb/Contents/Track.mp3");
  assert.equal(state.playbackStatusText, "Playing from USB: Artist - Track");
  assert.match(status, /Playing from USB: Artist - Track/);
});

test("playTrackFromOrigin reports backend not-found as a warning", async () => {
  const state = playbackState();
  let status = "";
  let statusMeta = null;

  await playTrackFromOrigin(playbackCtx(state, {
    emitStatus: (text, meta) => { status = text; statusMeta = meta; },
    command: async (name) => {
      assert.equal(name, "play_resolved_track");
      // Mirrors the enriched error the api_client `command()` throws.
      const err = new Error("track not found in Library or selected USB");
      err.code = "NOT_FOUND";
      throw err;
    },
  }), { id: "missing", title: "Track" }, "usb", {});

  assert.equal(state.playbackActive, false);
  assert.equal(status, "Cannot play: track not found in Library or selected USB.");
  assert.equal(statusMeta?.level, "warn");
  assert.equal(statusMeta?.source, "playback");
});

test("playTrackFromOrigin reports backend playback failures as event-log errors", async () => {
  const state = playbackState();
  let status = "";
  let statusMeta = null;

  await playTrackFromOrigin(playbackCtx(state, {
    emitStatus: (text, meta) => { status = text; statusMeta = meta; },
    command: async (name) => {
      assert.equal(name, "play_resolved_track");
      throw new Error("decoder error: unrecognized format");
    },
  }), localTrack, "local", { rowKey: "r1" });

  assert.match(status, /Playback failed: decoder error/);
  assert.equal(statusMeta?.level, "error");
  assert.equal(statusMeta?.source, "playback");
});

test("all playback origins route through play_resolved_track", async (t) => {
  for (const origin of ["local", "playlist", "usb", "history"]) {
    await t.test(`origin=${origin}`, async () => {
      const calls = [];
      const state = playbackState();

      await playTrackFromOrigin(playbackCtx(state, {
        command: async (name, payload) => {
          calls.push({ name, payload });
          return backendPlayback();
        },
      }), localTrack, origin, { rowKey: "r1" });

      assert.deepEqual(calls.map((c) => c.name), ["play_resolved_track"]);
      assert.equal(calls[0].payload.trackId, "t-local");
      assert.equal(calls[0].payload.origin, origin);
      assert.equal(state.playbackTrackId, "t-local");
      assert.equal(state.playbackPath, "/music/Track.mp3");
    });
  }
});
