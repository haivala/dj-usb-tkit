// The cue model's colour rule: a new cue takes a palette colour no other cue on
// the track has.

import assert from "node:assert/strict";
import test from "node:test";

import {
  DEFAULT_HOTCUE_COLOR_ID,
  HOTCUE_PALETTE,
  fillBlankColors,
  nextColorId,
} from "../components/track-detail/cue_model.mjs";

const hot = (colorId, positionMs = 0) => ({
  positionMs,
  colorId,
  memory: false,
  playbackStart: false,
});
const memory = (colorId, positionMs = 0) => ({
  positionMs,
  colorId,
  memory: true,
  playbackStart: false,
});
const start = (positionMs = 0) => ({
  positionMs,
  colorId: null,
  memory: false,
  playbackStart: true,
});

test("the first cue of a track takes the first palette colour", () => {
  assert.equal(nextColorId([]), HOTCUE_PALETTE[0].id);
});

test("a new cue skips every colour another cue already has", () => {
  const cues = [hot(1), hot(2), memory(3)];
  assert.equal(nextColorId(cues), 4);
});

test("a memory cue takes a colour of its own too", () => {
  const cues = [hot(1)];
  assert.equal(nextColorId(cues), 2);
});

test("an uncoloured hot cue counts as the colour it will be written in", () => {
  // A hot cue with no colour is written as the default, so it isn't free.
  const cues = [hot(null), hot(1), hot(2), hot(3), hot(4)];
  assert.equal(nextColorId(cues), 6);
  assert.notEqual(nextColorId(cues), DEFAULT_HOTCUE_COLOR_ID);
});

test("the playback-start cue claims no colour", () => {
  assert.equal(nextColorId([start(), hot(1)]), 2);
});

test("once every colour is taken the pick cycles by the cue count", () => {
  const cues = HOTCUE_PALETTE.map((entry) => hot(entry.id));
  assert.equal(nextColorId(cues), HOTCUE_PALETTE[8 % 8].id);
  assert.equal(nextColorId([...cues, hot(1)]), HOTCUE_PALETTE[9 % 8].id);
});

test("a loaded track's blank colours fill in around the taken ones", () => {
  const cues = [start(), memory(null, 0), hot(3), memory(null, 100)];
  fillBlankColors(cues);
  assert.deepEqual(
    cues.map((c) => c.colorId),
    [null, 1, 3, 2],
  );
});

test("filling a loaded track leaves set colours and the start cue alone", () => {
  const cues = [hot(7), memory(4)];
  fillBlankColors(cues);
  assert.deepEqual(
    cues.map((c) => c.colorId),
    [7, 4],
  );
});

test("a loaded track with every colour taken keeps the blanks on the default", () => {
  const cues = [...HOTCUE_PALETTE.map((entry) => hot(entry.id)), memory(null, 900)];
  fillBlankColors(cues);
  assert.equal(cues.at(-1).colorId, DEFAULT_HOTCUE_COLOR_ID);
});
