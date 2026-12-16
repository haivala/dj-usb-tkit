// Shared helpers for the vanilla-ui node:test suite.

import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";
import { createAppContext } from "../app_context.mjs";
import { applyUiTexts, setUiTexts } from "../ui_texts.mjs";

const INDEX_HTML = readFileSync(new URL("../index.html", import.meta.url), "utf8");

// The UI's English texts, as the app loads them at startup (`get_ui_texts`; the file is
// kept current by a backend test).
setUiTexts(JSON.parse(readFileSync(new URL("./e2e/ui_texts.en.json", import.meta.url), "utf8")));

// Every <template> from index.html, for tests that build their own small DOM
// around code which clones them.
export const APP_TEMPLATES = (INDEX_HTML.match(/<template id="[^"]+">[\s\S]*?<\/template>/g) || []).join("\n");

// A track row as the backend sends it, with test overrides.
export function makeTrack(overrides = {}) {
  return {
    id: "track-1", title: "Track", artist: "Artist", album: null, year: null, genre: null,
    trackNumber: null, bpm: null, bpmAnalyzer: null, bpmSourceText: null, key: null, keySource: null,
    keySourceText: null, keyDisplay: null, keyColor: null, filePath: "/music/track.mp3", fileSizeBytes: null,
    formatExt: "mp3", sampleRateHz: null, bitDepth: null, bitrateKbps: null, wavExtensibleKind: null,
    durationMs: null, durationText: "-", artworkPath: null, artworkDataUrl: null, waveformPeaksPath: null,
    waveformPreview: null, createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z",
    rekordboxDbSource: false, mixxxDbSource: false, isUsbPath: false, analysisReady: false,
    formatCompat: { severity: "ok", badge: "MP3", warning: null, tooltip: null, addBlocked: false }, transcodes: [], ...overrides
  };
}

// A 2d canvas context that takes every call and draws nothing: jsdom has no
// canvas. (Not a thenable, so it can't be mistaken for a promise.)
export function fakeCanvasContext() {
  const ctx = new Proxy({}, {
    get: (target, key) => (key in target || key === "then" ? target[key] : () => ctx)
  });
  return ctx;
}

// What a browser has and Node doesn't (jsdom has no ResizeObserver either);
// nothing resizes or paints in a test anyway.
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
globalThis.requestAnimationFrame ??= (cb) => setTimeout(cb, 16);
globalThis.cancelAnimationFrame ??= (handle) => clearTimeout(handle);
globalThis.CSS ??= { escape: (text) => String(text).replace(/["\\]/g, "\\$&") };

// The real app context (every module action bound, exactly as main.js builds
// it) on a jsdom copy of index.html, with a stubbed backend. `overrides`
// replaces ctx entries afterwards -- `command`, `state`, or any action a test
// wants to observe (only calls made *through ctx* see an overridden action).
export function makeTestCtx(overrides = {}) {
  const dom = new JSDOM(INDEX_HTML);
  dom.window.HTMLCanvasElement.prototype.getContext = fakeCanvasContext;
  applyUiTexts(dom.window.document);
  const stored = new Map();
  const localStorage = {
    getItem: (key) => (stored.has(key) ? stored.get(key) : null),
    setItem: (key, value) => stored.set(key, String(value)),
    removeItem: (key) => stored.delete(key),
  };
  const ctx = createAppContext({
    document: dom.window.document,
    window: dom.window,
    navigator: {},
    localStorage,
    command: async () => ({}),
    invoke: async () => null,
    isTauriRuntime: () => false,
    getTauriEventListen: async () => null,
    tauriConvertFileSrc: null,
    tauriIsTauri: () => false,
    tauriGetVersion: async () => "0.0.0",
  });
  ctx.dom = dom;
  ctx.requestAnimationFrameFn = (cb) => setTimeout(cb, 0);
  ctx.cancelAnimationFrameFn = (handle) => clearTimeout(handle);
  ctx.nextPaint = async () => {};
  ctx.warn = () => {};
  return Object.assign(ctx, overrides);
}
