import test from "node:test";
import assert from "node:assert/strict";

import { startPlayheadInterpolation, stopPlayheadInterpolation } from "../components/playback/actions.mjs";
import { scrubRatioFromPointer } from "../waveform.mjs";

test("scrubRatioFromPointer clamps pointer positions to 0..1", () => {
  const waveform = { getBoundingClientRect: () => ({ left: 10, width: 100 }) };
  assert.equal(scrubRatioFromPointer({ clientX: 60 }, waveform), 0.5);
  assert.equal(scrubRatioFromPointer({ clientX: -50 }, waveform), 0);
  assert.equal(scrubRatioFromPointer({ clientX: 1000 }, waveform), 1);
});

// A waveform element that records each playhead position it's given.
function recordingWaveform(ticks) {
  let fraction = null;
  return {
    clientWidth: 100,
    style: {
      setProperty(name, value) {
        if (name === "--playhead-position") fraction = parseFloat(value) / 100;
      }
    },
    classList: { toggle(name, on) { if (name === "is-playing") ticks.push({ fraction, playing: on }); } }
  };
}

function startHarness({ durationMs = 20000 } = {}) {
  const ticks = [];
  const waveformEl = recordingWaveform(ticks);
  const state = { activeWaveform: waveformEl };
  let scheduled = null;
  startPlayheadInterpolation({
    state,
    requestAnimationFrameFn: (fn) => { scheduled = fn; return 7; },
    cancelAnimationFrameFn: () => {}
  }, {
    waveformEl,
    initialPositionMs: 5000,
    durationMs,
    nowFn: () => 0
  });
  return { state, ticks, scheduled };
}

test("startPlayheadInterpolation schedules active waveforms and ignores invalid or superseded ones", () => {
  const started = startHarness();
  assert.equal(started.ticks.length, 1);
  assert.equal(started.ticks[0].fraction, 0.25);
  assert.equal(started.ticks[0].playing, true);
  assert.equal(started.state.playheadAnimationHandle, 7);
  assert.equal(typeof started.scheduled, "function");

  const superseded = startHarness({ durationMs: 10000 });
  superseded.state.activeWaveform = { id: "other" };
  superseded.scheduled();
  assert.equal(superseded.ticks.length, 1, "tick should no-op once superseded");

  for (const invalid of [{ waveformEl: null, durationMs: 10000 }, { waveformEl: recordingWaveform([]), durationMs: 0 }]) {
    let scheduledFrames = 0;
    startPlayheadInterpolation({
      state: {},
      requestAnimationFrameFn: () => { scheduledFrames += 1; return 1; },
      cancelAnimationFrameFn: () => {}
    }, {
      ...invalid,
      initialPositionMs: 0
    });
    assert.equal(scheduledFrames, 0);
  }
});

test("stopPlayheadInterpolation cancels a scheduled frame and no-ops without one", () => {
  const state = { playheadAnimationHandle: 42 };
  const cancelled = [];
  stopPlayheadInterpolation({ state, cancelAnimationFrameFn: (handle) => cancelled.push(handle) });
  assert.deepEqual(cancelled, [42]);
  assert.equal(state.playheadAnimationHandle, null);

  stopPlayheadInterpolation({ state, cancelAnimationFrameFn: () => cancelled.push("unexpected") });
  assert.deepEqual(cancelled, [42]);
  assert.equal(state.playheadAnimationHandle, null);
});
