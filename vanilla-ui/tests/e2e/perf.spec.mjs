// Performance baselines: the shell, the first library rows and a search
// keystroke to the rows replaced, with the backend answering at once (these
// measure the UI's own work, not the backend's -- docs/PERF.md has both).
// Each number is printed as `PERF <name> <ms>` and checked against its
// budget. The budgets are loose: they catch an order-of-magnitude regression
// on a slow CI machine, not a few percent.
import { test, expect } from "./coverage-fixture.mjs";

const BUDGET = {
  shell_ms: 2000,
  library_rows_ms: 3000,
  search_ms: 1000,
};

function report(name, ms) {
  console.log(`PERF ${name} ${Math.round(ms)}`);
  expect(ms, `${name} is over its budget (${BUDGET[name]} ms)`).toBeLessThanOrEqual(BUDGET[name]);
}

test("startup, first library rows and search", async ({ page }) => {
  await page.addInitScript(() => {
    // Marks the moments the spec times; navigation start is the baseline.
    window.__perfMarks = {};
    window.__perfMark = (name) => {
      if (!(name in window.__perfMarks)) window.__perfMarks[name] = performance.now();
    };
    const backend = window.__e2eBackend;
    window.__e2eSourceFolders = ["/music"];
    const tracks = Array.from({ length: 60 }, (_, n) => ({
      id: `perf-${n}`,
      title: `Perf Track ${String(n).padStart(2, "0")}`,
      artist: "Fixture Artist",
      filePath: `/music/perf-${n}.wav`,
    }));
    backend.seed({ tracks, playlists: [{ id: "pl-perf", name: "Perf Set" }] });
    backend.install();
  });

  await page.goto("/");
  // Marks are `performance.now()` in the page, so each is measured from the
  // page's own navigation start.
  const sinceNavigation = (name) => page.evaluate((n) => {
    const nav = performance.getEntriesByType("navigation")[0];
    return window.__perfMarks[n] - (nav ? nav.startTime : 0);
  }, name);

  // The shell is drawn once its playlists are in; the first page's rows
  // follow. Both marks are set by the app (`globalThis.__perfMark`).
  await page.waitForFunction(() => !!window.__perfMarks["rows:first"], null, { timeout: 5000 });
  report("shell_ms", await sinceNavigation("shell"));
  report("library_rows_ms", await sinceNavigation("rows:first"));

  // Search: a keystroke to the matching rows. The debounce (180 ms) is part
  // of the user's wait; the mark is set when the answer is drawn. The rows
  // on screen are the rendered window (the rest is padding), so the fixture
  // is known to be there by the first row's id.
  await expect(page.locator('#libraryTableBody .track-grid-row[data-track-id="perf-0"]')).toHaveCount(1);
  const searchStart = await page.evaluate(() => performance.now());
  await page.locator("#librarySearch").fill("Perf Track 07");
  await expect(page.locator("#libraryTableBody .track-grid-row")).toHaveCount(1);
  // The rows mark for a search: the answer has been drawn.
  const searchMs = await page.evaluate((start) => window.__perfMarks["rows:search"] - start, searchStart);
  expect(searchMs).toBeGreaterThan(0);

  report("search_ms", searchMs);
});
