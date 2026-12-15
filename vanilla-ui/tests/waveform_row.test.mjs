import test from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

import { drawWaveformCanvas } from "../waveform.mjs";

test("row waveform draws PWV4 absolute levels against 0..127", () => {
  const dom = new JSDOM(
    `<!doctype html><body><div id="w" class="waveform waveform-canvas"><canvas class="waveform-canvas-el"></canvas></div></body>`,
    { pretendToBeVisual: true }
  );
  global.window = dom.window;
  const bars = [];
  const ctx = {
    clearRect() {},
    createLinearGradient() { return { addColorStop() {} }; },
    fillRect(x, y, w, h) { if (h > 1) bars.push({ x, h }); },
  };
  dom.window.HTMLCanvasElement.prototype.getContext = () => ctx;
  const wrap = dom.window.document.getElementById("w");
  wrap.getBoundingClientRect = () => ({ width: 2, height: 100, left: 0, top: 0 });
  // 76 and 110 are moderate and loud absolute peaks; neither may become 0 or
  // be stretched to full height by percentile normalisation.
  wrap.dataset.peaks = [76, 0, 0, 0, 110, 0, 0, 0].join(",");

  drawWaveformCanvas(wrap);

  assert.equal(bars.length, 2);
  assert.ok(bars[0].h >= 60 && bars[0].h <= 65, `76/127 should be ~63px, got ${bars[0].h}`);
  assert.ok(bars[1].h >= 85 && bars[1].h <= 90, `110/127 should be ~87px, got ${bars[1].h}`);
});
