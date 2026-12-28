// The frontend's import layers, lowest first. A module imports only from a
// lower layer or from its own folder (a feature: its own `components/<name>/`),
// so a feature reaches another feature through `ctx`, never by import.
//
//   base        root modules: utilities, texts, state, settings keys, waveforms
//   shared      components/shared/: dialogs and helpers more than one feature uses
//   track-list  components/track-list/: the track tables, their rows, sort, selection
//   feature     every other components/<name>/
//   wiring      app_context, ui_controller, startup_bootstrap, startup_cache, main.js: build ctx

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, normalize, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const WIRING = new Set(["app_context.mjs", "ui_controller.mjs", "startup_bootstrap.mjs", "startup_cache.mjs", "main.js"]);
const LAYER_RANK = { base: 0, shared: 1, "track-list": 2, feature: 3, wiring: 4 };

function layerOf(file) {
  if (WIRING.has(file)) return { layer: "wiring", folder: "" };
  const parts = file.split("/");
  if (parts.length === 1) return { layer: "base", folder: "" };
  const folder = parts.slice(0, 2).join("/");
  if (parts[1] === "shared" || parts[1] === "track-list") return { layer: parts[1], folder };
  return { layer: "feature", folder };
}

function sourceFiles(dir = ROOT) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      return ["dist", "node_modules", "tests", "test-results", "scripts"].includes(entry.name) ? [] : sourceFiles(path);
    }
    const file = relative(ROOT, path);
    if (file === "playwright.config.mjs") return [];
    return file.endsWith(".mjs") || file === "main.js" ? [file] : [];
  });
}

test("modules import only from lower layers or their own folder", () => {
  const violations = [];
  for (const file of sourceFiles()) {
    const from = layerOf(file);
    for (const [, spec] of readFileSync(join(ROOT, file), "utf8").matchAll(/^import[^"]*"(\.[^"]+)";/gm)) {
      const target = normalize(join(dirname(file), spec));
      const to = layerOf(target);
      const sameFolder = from.folder !== "" && from.folder === to.folder;
      if (sameFolder || LAYER_RANK[to.layer] < LAYER_RANK[from.layer]) continue;
      if (from.layer === to.layer && (from.layer === "base" || from.layer === "wiring")) continue;
      violations.push(`${file} (${from.layer}) imports ${target} (${to.layer})`);
    }
  }
  assert.deepEqual(violations, []);
});
