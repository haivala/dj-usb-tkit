import test from "node:test";
import assert from "node:assert/strict";
import { isPlaybackTarget } from "../playback_ui_state.mjs";

test("USB row stays active when playback was redirected to local track id", () => {
  const state = {
    playbackActive: true,
    playbackRowKey: "usb:741",
    playbackTrackId: "local-123",
  };

  assert.equal(isPlaybackTarget(state, { rowKey: "usb:741", trackIds: ["741"] }), true);
  assert.equal(isPlaybackTarget(state, { rowKey: "usb:742", trackIds: ["742"] }), false);
});

test("falls back to the track ids when the row key doesn't match", () => {
  const state = {
    playbackActive: true,
    playbackRowKey: "",
    playbackTrackId: "local-22",
  };

  assert.equal(isPlaybackTarget(state, { rowKey: "", trackIds: ["local-22"] }), true);
  assert.equal(isPlaybackTarget(state, { rowKey: "", trackIds: ["local-23"] }), false);
  assert.equal(isPlaybackTarget(state, { rowKey: "usb:5", trackIds: ["5", "local-22"] }), true);
});

test("a row key is authoritative over shared track ids", () => {
  const state = {
    playbackActive: true,
    playbackRowKey: "usb:history-3",
    playbackTrackId: "local-22",
  };

  assert.equal(isPlaybackTarget(state, { rowKey: "usb:history-3", trackIds: ["101", "local-22"] }), true);
  assert.equal(isPlaybackTarget(state, { rowKey: "usb:history-1", trackIds: ["101", "local-22"] }), false);
});

test("inactive playback never marks a row playing", () => {
  const state = {
    playbackActive: false,
    playbackRowKey: "usb:9",
    playbackTrackId: "local-9",
  };

  assert.equal(isPlaybackTarget(state, { rowKey: "usb:9", trackIds: ["local-9"] }), false);
});

test("a pending stop immediately reads as not-playing even while playbackActive is still true", () => {
  const state = {
    playbackActive: true,
    playbackRowKey: "row:1",
    playbackTrackId: "local-1",
    playbackPendingKind: "stop",
  };

  assert.equal(isPlaybackTarget(state, { rowKey: "row:1", trackIds: ["local-1"] }), false);
});

test("a pending play immediately reads as playing for its target row before playbackActive flips", () => {
  const state = {
    playbackActive: false,
    playbackRowKey: null,
    playbackTrackId: null,
    playbackPendingKind: "play",
    playbackPendingRowKey: "row:2",
    playbackPendingTrackId: "local-2",
  };

  assert.equal(isPlaybackTarget(state, { rowKey: "row:2", trackIds: ["local-2"] }), true);
  assert.equal(isPlaybackTarget(state, { rowKey: "row:3", trackIds: ["local-3"] }), false);
  assert.equal(isPlaybackTarget(state, { rowKey: "", trackIds: ["local-2"] }), true);
});

test("empty ids never match an empty playback id", () => {
  assert.equal(isPlaybackTarget({ playbackActive: true }, { rowKey: "", trackIds: ["", undefined] }), false);
});
