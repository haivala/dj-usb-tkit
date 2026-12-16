import test from "node:test";
import assert from "node:assert/strict";

import { openTrackDetail } from "../components/track-detail/actions.mjs";
import { makeTestCtx } from "./test_helpers.mjs";

// The real app elements (index.html), with the globals the controller's
// drawing helpers read.
function makeEl() {
  const ctx = makeTestCtx();
  global.window = ctx.dom.window;
  global.document = ctx.document;
  return ctx.el;
}

test("openTrackDetail bails when the track has no analysis waveform", async () => {
  makeEl();
  const emitted = [];
  let opened = false;
  await openTrackDetail(
    {
      command: async () => ({ track: { id: "local-x" }, cues: [], detailWaveform: null }),
      resolveLocalTrackIdAsync: async () => "local-x",
      trackDetailDialog: { open: async () => { opened = true; return null; } },
      emitStatus: (m) => emitted.push(m),
    },
    { id: "row-x" }
  );
  assert.equal(opened, false);
  assert.match(emitted.join(" "), /Analyze this track first/);
});
