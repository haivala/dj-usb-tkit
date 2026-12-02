import { test, expect, uiTextCheck, useTestLanguage } from "./coverage-fixture.mjs";

function installWaveformStartupMock(page) {
  return page.addInitScript(() => {
    const backend = window.__e2eBackend;
    window.__e2eSourceFolders = ["/music"];
    const track = (n, extra) => ({
      id: `t-${n}`,
      title: `Track ${["One", "Two", "Three"][n - 1]}`,
      artist: "Artist",
      album: "Album",
      filePath: `/music/Track ${["One", "Two", "Three"][n - 1]}.mp3`,
      fileSizeBytes: 999 + n,
      waveformPeaksPath: `/tmp/t-${n}.DAT`,
      // The page carries its rows' waveforms.
      waveformPreview: [8, 60, 20, 5, 20, 40, 40, 10, 42, 30, 40, 20, 65, 10, 20, 60, 30, 50, 30, 10, 55, 5, 30, 70],
      ...extra
    });
    // Entries of height, low, mid, high: the same shape, but track one is
    // all bass and track two all treble.
    const shape = [8, 20, 42, 65, 30, 55];
    // Track three is a loud master: over 95% of its entries at the top of
    // the scale, one dip.
    const loud = Array.from({ length: 60 }, (_, i) => (i === 30 ? 110 : 127));
    const tracks = [
      track(1, { analysisReady: true, waveformPreview: shape.flatMap((h) => [h, 100, 0, 0]) }),
      track(2, { waveformPreview: shape.flatMap((h) => [h, 0, 0, 100]) }),
      track(3, { waveformPreview: loud.flatMap((h) => [h, 50, 50, 50]) })
    ];
    backend.seed({ tracks });
    backend.install((command, r) => {
      if (command === "resolve_track_identity") return backend.ok({ trackId: r.trackId ?? null });
      if (command === "get_track_detail") {
        // Two minutes of PWV5 detail entries (2 bytes each, ~150/s):
        // R(3) G(3) B(3) height(5), with a varying height.
        let bytes = "";
        for (let i = 0; i < 120 * 150; i += 1) {
          const entry = (7 << 13) | (5 << 10) | (3 << 7) | ((4 + ((i * 7) % 28)) << 2);
          bytes += String.fromCharCode(entry >> 8, entry & 0xff);
        }
        return backend.ok({
          track: { ...tracks[0], durationMs: 120_000, bpm: 120 },
          detailWaveform: btoa(bytes),
          firstBeatMs: 100,
          keyOptions: []
        });
      }
    });
  });
}

// The average colour of the drawn pixels of every canvas matching `selector`.
function canvasColors(page, selector) {
  return page.evaluate(
    (sel) =>
      [...document.querySelectorAll(sel)].map((canvas) => {
        const pixels = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
        const sum = [0, 0, 0];
        let count = 0;
        for (let i = 0; i < pixels.length; i += 4) {
          if (pixels[i + 3] === 0) continue;
          sum[0] += pixels[i];
          sum[1] += pixels[i + 1];
          sum[2] += pixels[i + 2];
          count += 1;
        }
        return sum.map((value) => Math.round(value / Math.max(1, count)));
      }),
    selector
  );
}

// Whether every canvas matching `selector` has visible pixels drawn on it.
function canvasesDrawn(page, selector) {
  return page.evaluate(
    (sel) =>
      [...document.querySelectorAll(sel)].map((canvas) => {
        if (!canvas.width || !canvas.height) return false;
        const pixels = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
        return pixels.some((value, i) => i % 4 === 3 && value > 0);
      }),
    selector
  );
}

// For every canvas matching `selector`, the share of its columns whose drawn
// bar reaches above half its height.
function tallColumnShare(page, selector) {
  return page.evaluate(
    (sel) =>
      [...document.querySelectorAll(sel)].map((canvas) => {
        const { width, height } = canvas;
        const pixels = canvas.getContext("2d").getImageData(0, 0, width, height).data;
        let tall = 0;
        for (let x = 0; x < width; x += 1) {
          let top = height;
          for (let y = 0; y < height; y += 1) {
            if (pixels[(y * width + x) * 4 + 3] > 0) {
              top = y;
              break;
            }
          }
          if (top < height / 2) tall += 1;
        }
        return Math.round((100 * tall) / Math.max(1, width));
      }),
    selector
  );
}

test("waveforms at startup and in the cue editor", async ({ page }) => {
  await installWaveformStartupMock(page);
  await page.goto("/");
  // Startup draws the waveforms the library page carries.
  {
    await expect(page.locator("#libraryTableBody .track-grid-row")).toHaveCount(3);

    await expect.poll(async () => {
      return page.locator("#libraryTableBody .waveform.waveform-canvas").count();
    }).toBe(3);

    // The waveforms are actually drawn, not just laid out: every row canvas
    // has visible pixels.
    await expect
      .poll(() => canvasesDrawn(page, "#libraryTableBody .waveform-canvas-el"))
      .toEqual([true, true, true]);

    // Drawn in the theme's colours, shaded by the sound: the bass track and
    // the treble track come out in different shades.
    const [bass, treble] = await canvasColors(page, "#libraryTableBody .waveform-canvas-el");
    const difference = bass.reduce((sum, value, i) => sum + Math.abs(value - treble[i]), 0);
    expect(difference, `bass ${bass}, treble ${treble}`).toBeGreaterThan(30);

    // The loud master draws as tall bars, not as a flat line along the bottom.
    const [, , loudTall] = await tallColumnShare(page, "#libraryTableBody .waveform-canvas-el");
    expect(loudTall).toBeGreaterThan(80);
  }

  await page.reload();
  // The cue editor draws the track's detail waveform.
  {
    const row = page.locator("#libraryTableBody .track-grid-row").first();
    await row.hover();
    await row.locator('[data-action="edit-track-detail"]').click();
    await expect(page.locator("#trackDetailView")).toBeVisible();

    await expect
      .poll(() => canvasesDrawn(page, "#trackDetailWaveform > .waveform-canvas-el"))
      .toEqual([true]);
  }
});

function installSourceChipAnalysisMock(page) {
  return page.addInitScript(() => {
    // The backend's library sources; the source commands below change them
    // as the real backend does.
    const folder = (path) => ({ path, label: path, parent: null, enabled: true, missing: false, fullyAnalyzed: true });
    window.__sources = {
      folders: [folder("/music")], rekordboxDbEnabled: false, mixxxDbEnabled: false, rekordboxDbFullyAnalyzed: true, mixxxDbFullyAnalyzed: false, everConfigured: true, analyzeButtonLabel: "Analyze Library", analyzeScanningStatus: "Scanning library files...", trackNotInLibraryStatus: "Track is not in the local library yet. Run Analyze Library first."
    };
    window.__libraryToggles = [];
    window.__folderToggles = [];
    window.__browseCalls = 0;
    window.__scanCalls = 0;
    window.__addPayloads = [];
    window.__picked = false;

    const tracks = [
      {
        id: "t-1",
        title: "Track One",
        artist: "Artist",
        album: "Album",
        filePath: "/music/Track One.mp3",
        fileSizeBytes: 1000,
        waveformPeaksPath: "/tmp/t-1.DAT",
        waveformPreview: [8, 60, 20, 5, 20, 40, 40, 10, 42, 30, 40, 20, 65, 10, 20, 60, 30, 50, 30, 10, 55, 5, 30, 70],
        bpm: 128,
        key: "8A",
        durationMs: 195000,
        createdAt: "2026-03-01T00:00:00Z",
        updatedAt: "2026-03-01T00:00:00Z"
      },
      {
        id: "t-2",
        title: "Track Two",
        artist: "Artist",
        album: "Album",
        filePath: "/music2/Track Two.mp3",
        fileSizeBytes: 1001,
        waveformPeaksPath: "/tmp/t-2.DAT",
        waveformPreview: [7, 60, 20, 5, 19, 40, 40, 10, 43, 30, 40, 20, 61, 10, 20, 60, 34, 50, 30, 10, 57, 5, 30, 70],
        bpm: 126,
        key: "9A",
        durationMs: 201000,
        createdAt: "2026-03-01T00:00:00Z",
        updatedAt: "2026-03-01T00:00:00Z"
      }
    ];

    window.__e2eBackend.seed({ tracks });
    const backend = window.__e2eBackend;
    backend.install((command, request, payload) => {
      const sources = window.__sources;
      if (command === "get_library_sources") return { ok: true, data: sources };
      if (command === "add_source_folders") {
        const known = new Set(sources.folders.map((f) => f.path));
        const added = payload.request.paths.filter((path) => !known.has(path));
        sources.folders.push(...added.map(folder));
        window.__addPayloads.push(payload.request);
        return {
          ok: true,
          data: { sources, added, statusText: `Source folders: ${sources.folders.length} | indexed 1 track` }
        };
      }
      if (command === "set_source_folder_enabled") {
        const { path, enabled } = payload.request;
        window.__folderToggles.push({ path, enabled });
        sources.folders.find((f) => f.path === path).enabled = enabled;
        return { ok: true, data: sources };
      }
      if (command === "set_external_library_enabled") {
        const { library, enabled } = payload.request;
        window.__libraryToggles.push({ library, enabled });
        sources[library === "mixxx" ? "mixxxDbEnabled" : "rekordboxDbEnabled"] = enabled;
        return { ok: true, data: sources };
      }
      if (command === "detect_external_rekordbox_db") {
        return { ok: true, data: { found: true, path: "/music/master.db", imported: true } };
      }
      if (command === "detect_external_mixxx_db") {
        // Not imported until "Import from Mixxx" (the chip's ↻) runs.
        return {
          ok: true,
          data: { found: true, path: "/home/dj/.mixxx/mixxxdb.sqlite", imported: !!window.__mixxxImported }
        };
      }
      // The backend's question after an import whose tracks differ from the library's.
      const conflictsFrom = (library, path) => {
        const label = library === "mixxx" ? "Mixxx" : "rekordbox";
        return {
          library, path, trackIds: [`${library}-t1`, `${library}-t2`],
          titleText: `Different track data in ${label}`,
          messageText: `${label} has different cues, BPM, key or beat grid for 2 tracks than your library.`,
          useLabel: `Use ${label}'s`,
          rows: [
            { trackId: `${library}-t1`, nameText: "Artist A – Track A", differsText: "cues, BPM" },
            { trackId: `${library}-t2`, nameText: "Track B", differsText: "key" }
          ]
        };
      };
      if (command === "apply_external_track_data") {
        window.__applied = [...(window.__applied || []), payload.request];
        const label = payload.request.library === "mixxx" ? "Mixxx" : "rekordbox";
        return backend.ok({
          updated: payload.request.trackIds.length,
          statusText: `Took the cues, BPM, key and beat grid of ${payload.request.trackIds.length} tracks from ${label}`
        });
      }
      if (command === "scan_rekordbox_db") {
        if (window.__failRekordboxScan) return backend.fail("db locked");
        return backend.ok({
          indexed: 3, updated: 1, warnings: [], statusText: "Desktop library import done: 3 new, 1 updated",
          ...(window.__rekordboxConflicts ? { conflicts: conflictsFrom("rekordbox", "/music/master.db") } : {})
        });
      }
      if (command === "scan_mixxx_db") {
        window.__mixxxImported = true;
        window.__mixxxScanPayload = payload?.request || null;
        return { ok: true, data: { indexed: 2, updated: 0, removed: 0, warnings: [] } };
      }
      if (command === "list_mixxx_playlists") {
        return backend.ok({
          items: [
            {
              id: "4", name: "Test playlist", kind: "playlist", trackCount: 3,
              existingPlaylist: { id: "pl-old", name: "My Test playlist" },
              noteText: '3 tracks · updates "My Test playlist"'
            },
            { id: "7", name: "Peak", kind: "crate", trackCount: 2, noteText: "2 tracks" },
            { id: "8", name: "Warmup", kind: "crate", trackCount: 5, noteText: "5 tracks" },
            { id: "3", name: "2026-09-30", kind: "history", trackCount: 4, noteText: "4 tracks" }
          ],
          tree: [{ kind: "playlist", id: "4", depth: 0, name: "", playlistIds: [] }]
        });
      }
      if (command === "list_rekordbox_playlists") {
        return backend.ok({
          items: [
            { id: "21", name: "Opening Set", kind: "playlist", trackCount: 12, noteText: "12 tracks" },
            { id: "22", name: "Closing Set", kind: "playlist", trackCount: 9, noteText: "9 tracks" },
            { id: "1234567890", name: "Winter Party", kind: "playlist", trackCount: 40, noteText: "40 tracks" },
            { id: "1122334455", name: "HISTORY 2025-01-01", kind: "history", trackCount: 7, noteText: "7 tracks" }
          ],
          // Weekend / Saturday / Opening Set, Weekend / Closing Set, Winter Party.
          tree: [
            { kind: "folder", id: "20", depth: 0, name: "Weekend", playlistIds: ["21", "22"] },
            { kind: "folder", id: "23", depth: 1, name: "Saturday", playlistIds: ["21"] },
            { kind: "playlist", id: "21", depth: 2, name: "", playlistIds: [] },
            { kind: "playlist", id: "22", depth: 1, name: "", playlistIds: [] },
            { kind: "playlist", id: "1234567890", depth: 0, name: "", playlistIds: [] }
          ]
        });
      }
      window.__importedPlaylists = window.__importedPlaylists || [];
      if (command === "import_external_playlists") {
        const items = payload?.request?.items || [];
        if (window.__failImports) {
          // None imported: the backend logs each failure and says the first.
          window.__failedImports = [...(window.__failedImports || []), ...items];
          return backend.ok({
            results: items.map(() => ({ error: "the reason" })),
            imported: 0, failed: items.length, added: 0, skipped: 0,
            statusText: "rekordbox playlist import failed: the reason"
          });
        }
        const results = items.map((item) => {
          const mixxx = item.library === "mixxx";
          const playlistId = mixxx ? "pl-mixxx" : "pl-rekordbox";
          // Its tracks are Mixxx-library tracks now, as the real backend reports.
          if (mixxx) window.__mixxxImported = true;
          window.__playlistImports = [...(window.__playlistImports || []), item];
          window.__importedPlaylists.push({
            id: playlistId, name: playlistId, trackCount: 2,
            importedFrom: mixxx ? "Mixxx" : "rekordbox",
            createdAt: "2026-03-01T00:00:00Z", updatedAt: "2026-03-01T00:00:00Z"
          });
          return {
            playlist: { playlistId, name: playlistId, added: 2, skipped: 0, indexed: 2, warnings: [] }
          };
        });
        // Several lists: both libraries' tracks differ.
        const conflicts = results.length > 1
          ? [conflictsFrom("rekordbox", "/music/master.db"), conflictsFrom("mixxx", "/home/dj/.mixxx/mixxxdb.sqlite")]
          : [];
        return backend.ok({
          results, imported: results.length, failed: 0, added: 2 * results.length, skipped: 0, conflicts,
          statusText: results.length === 1
            ? `Imported playlist ${results[0].playlist.name}: 2 tracks`
            : `Imported ${results.length} of ${results.length} playlists: ${2 * results.length} tracks`
        });
      }
      if (command === "list_playlists") {
        return { ok: true, data: { playlists: window.__importedPlaylists, playlistUsbExportStatus: [] } };
      }
      if (command === "pick_source_folders") {
        window.__picked = true;
        return ["/music2"];
      }
      if (command === "scan_library") {
        window.__scanCalls += 1;
        return { ok: true, data: { indexed: 1, updated: 0, removed: 0 } };
      }
      if (command === "browse_source_files") window.__browseCalls += 1;
    });
  });
}

test("source chips and playlist import", async ({ page }) => {
  await installSourceChipAnalysisMock(page);
  await page.goto("/");
  // Source chips show analyzed green on startup and adding a source indexes it.
  {
    await expect(page.locator("#sourceChipsContainer .source-chip.source-chip-analyzed")).toHaveCount(1);
    await page.locator("#addSourceBtn").click();
    // Adding a folder indexes it in the same command (metadata only, no
    // analysis), so its tracks are playable right away without a manual
    // "Analyze Library" click -- see backend/src/service/source_roots.rs
    // add_source_folders. No separate scan follows.
    await expect.poll(async () => page.evaluate(() => window.__addPayloads)).toEqual([{ paths: ["/music2"] }]);
    await expect(page.locator("#statusText")).toContainText("indexed 1 track");
    expect(await page.evaluate(() => window.__scanCalls)).toBe(0);
    await expect(page.locator("#sourceChipsContainer .source-chip.source-chip-analyzed")).toHaveCount(2);

    // The library chips sit in their own "Libraries" row, not among the folders.
    await expect(page.locator("#libraryChipsRow")).toBeVisible();
    await expect(page.locator("#sourceChipsContainer .source-chip-toggle[data-rekordbox-db]")).toHaveCount(0);

    // The rekordbox chip's checkbox (imported library) is a pure browse-filter
    // toggle -- it must never trigger a rescan, only the switch and a reload of
    // what's already indexed.
    const rekordboxDbToggle = page.locator('#libraryChipsContainer .source-chip-toggle[data-rekordbox-db="true"]');
    await expect(rekordboxDbToggle).toBeVisible();
    await expect(rekordboxDbToggle).toHaveAttribute("aria-label", "Toggle rekordbox library");
    await expect(rekordboxDbToggle).toBeEnabled();
    // Library chips go green from the backend's analyzed flag, as folder chips do.
    await expect(page.locator("#libraryChipsContainer .source-chip")).toHaveClass([/source-chip-analyzed/, /^(?!.*source-chip-analyzed)/]);
    const browseCalls = await page.evaluate(() => window.__browseCalls);
    await rekordboxDbToggle.check();
    await expect(rekordboxDbToggle).toBeChecked();
    await expect.poll(async () => page.evaluate(() => window.__browseCalls)).toBeGreaterThan(browseCalls);
    await expect.poll(async () => page.evaluate(() => window.__scanCalls)).toBe(0);

    // Mixxx isn't imported yet: its checkbox is disabled until the chip's ↻ runs
    // the import, which then switches it on.
    const mixxxToggle = page.locator('#libraryChipsContainer .source-chip-toggle[data-mixxx-db="true"]');
    await expect(mixxxToggle).toHaveAttribute("aria-label", "Toggle Mixxx library");
    await expect(mixxxToggle).toBeDisabled();
    await expect(mixxxToggle).not.toBeChecked();
    await page.locator('#libraryChipsContainer .source-chip-import[data-import-library="mixxx"]').click();
    await expect.poll(async () => page.evaluate(() => window.__mixxxScanPayload)).toEqual({
      path: "/home/dj/.mixxx/mixxxdb.sqlite"
    });
    await expect(mixxxToggle).toBeEnabled();
    await expect(mixxxToggle).toBeChecked();
    await expect(rekordboxDbToggle).toBeChecked();

    // Unticking only switches it off: no import.
    await mixxxToggle.uncheck();
    await expect(mixxxToggle).not.toBeChecked();
    await expect.poll(async () => page.evaluate(() => window.__libraryToggles)).toEqual([
      { library: "rekordbox", enabled: true },
      { library: "mixxx", enabled: true },
      { library: "mixxx", enabled: false },
    ]);
    await expect.poll(async () => page.evaluate(() => window.__scanCalls)).toBe(0);

    // Importing from rekordbox again: the backend's status line, or why it failed.
    const rekordboxImport = page.locator('#libraryChipsContainer .source-chip-import[data-import-library="rekordbox"]');
    await rekordboxImport.click();
    await expect(page.locator("#statusText")).toContainText("Desktop library import done: 3 new, 1 updated");
    const conflictOverlay = page.locator("#importConflictOverlay");
    await expect(conflictOverlay).toBeHidden();

    // Tracks whose values differ: the backend's question and list. Keep (the
    // focused default) leaves them; Use takes rekordbox's.
    await page.evaluate(() => { window.__rekordboxConflicts = true; });
    await rekordboxImport.click();
    await expect(conflictOverlay).toBeVisible();
    await expect(page.locator("#importConflictTitle")).toHaveText("Different track data in rekordbox");
    await expect(page.locator("#importConflictMessage")).toContainText("for 2 tracks");
    await expect(page.locator("#importConflictList .add-to-name")).toHaveText(["Artist A – Track A", "Track B"]);
    await expect(page.locator("#importConflictList .add-to-note")).toHaveText(["cues, BPM", "key"]);
    await expect(page.locator("#importConflictUseBtn")).toHaveText("Use rekordbox's");
    await expect(page.locator("#importConflictKeepBtn")).toHaveText("Keep library's");
    await expect(page.locator("#importConflictKeepBtn")).toBeFocused();
    await page.locator("#importConflictKeepBtn").click();
    await expect(conflictOverlay).toBeHidden();
    expect(await page.evaluate(() => window.__applied || null)).toBeNull();
    await expect(page.locator("#statusText")).toContainText("Desktop library import done: 3 new, 1 updated");

    await rekordboxImport.click();
    await page.locator("#importConflictUseBtn").click();
    await expect(conflictOverlay).toBeHidden();
    await expect.poll(async () => page.evaluate(() => window.__applied)).toEqual([
      { library: "rekordbox", path: "/music/master.db", trackIds: ["rekordbox-t1", "rekordbox-t2"] }
    ]);
    await expect(page.locator("#statusText")).toContainText("Took the cues, BPM, key and beat grid of 2 tracks from rekordbox");
    await page.evaluate(() => { window.__rekordboxConflicts = false; window.__applied = null; });
    await page.evaluate(() => { window.__failRekordboxScan = true; });
    await rekordboxImport.click();
    await expect(page.locator("#statusText")).toContainText("Desktop library import failed:");
    await expect(page.locator("#statusText")).toContainText("db locked");
  }

  await page.reload();
  // Import ticks rekordbox and Mixxx playlists, imports each and opens the first.
  {
    const importBtn = page.locator("#importPlaylistBtn");
    await expect(importBtn).toBeVisible();
    await importBtn.click();

    const overlay = page.locator("#playlistImportOverlay");
    const list = page.locator("#playlistImportList");
    const row = (name) => list.locator("li", { hasText: name });
    const okBtn = page.locator("#playlistImportOkBtn");
    await expect(overlay).toBeVisible();
    // A column per library, its lists grouped by kind.
    await expect(list.locator(".playlist-import-column-title")).toHaveText(["rekordbox", "Mixxx"]);
    const column = (label) => list.locator(".playlist-import-column", { hasText: label });
    await expect(column("rekordbox").locator(".check-list-group")).toHaveText(["Playlists", "History"]);
    await expect(column("Mixxx").locator(".check-list-group")).toHaveText(["Playlists", "Crates", "History"]);
    await expect(row("Peak").locator(".add-to-note")).toHaveText("2 tracks");
    // A list imported before says which playlist importing it again updates.
    await expect(row("Test playlist").locator(".add-to-note")).toHaveText('3 tracks · updates "My Test playlist"');
    // Nothing ticked: nothing to import.
    await expect(okBtn).toBeDisabled();
    await row("Peak").locator("input").check();
    await expect(okBtn).toBeEnabled();
    await expect(okBtn).toHaveText("Import");
    await row("Winter Party").locator("input").check();
    await expect(okBtn).toHaveText("Import 2");
    // A group heading's box ticks the whole group, shows when some of it is
    // ticked, and unticks it again.
    const groupBox = (label, group) =>
      column(label).locator(".check-list-group", { hasText: group }).locator("input");
    const crates = groupBox("Mixxx", "Crates");
    await expect(crates).toHaveAttribute("aria-label", "Select all Crates");
    await expect(crates).toBeChecked({ indeterminate: true });
    await expect(groupBox("rekordbox", "Playlists")).toBeChecked({ indeterminate: true });
    await expect(groupBox("Mixxx", "Playlists")).not.toBeChecked();
    await crates.check();
    await expect(row("Peak").locator("input")).toBeChecked();
    await expect(row("Warmup").locator("input")).toBeChecked();
    await expect(okBtn).toHaveText("Import 3");
    await row("Warmup").locator("input").uncheck();
    await expect(crates).toBeChecked({ indeterminate: true });
    await row("Warmup").locator("input").check();
    await expect(crates).toBeChecked();
    await crates.uncheck();
    await expect(row("Peak").locator("input")).not.toBeChecked();
    await expect(row("Warmup").locator("input")).not.toBeChecked();
    await expect(okBtn).toHaveText("Import");

    // rekordbox's playlists sit in its folders, indented; a folder's box
    // ticks every playlist in it at any depth and shows when some are ticked.
    await expect(column("rekordbox").locator(".add-to-name")).toHaveText([
      "Weekend", "Saturday", "Opening Set", "Closing Set", "Winter Party", "HISTORY 2025-01-01"
    ]);
    await expect(row("Opening Set").locator(".add-to-item")).toHaveAttribute("style", /--list-depth: 2/);
    const folderBox = (name) => list.locator(".add-to-folder", { hasText: name }).locator("input");
    await expect(folderBox("Weekend")).toHaveAttribute("aria-label", "Select all Weekend");
    await folderBox("Weekend").check();
    await expect(row("Opening Set").locator("input")).toBeChecked();
    await expect(row("Closing Set").locator("input")).toBeChecked();
    await expect(folderBox("Saturday")).toBeChecked();
    await expect(okBtn).toHaveText("Import 3");
    await row("Opening Set").locator("input").uncheck();
    await expect(folderBox("Saturday")).not.toBeChecked();
    await expect(folderBox("Weekend")).toBeChecked({ indeterminate: true });
    await folderBox("Saturday").check();
    await expect(folderBox("Weekend")).toBeChecked();
    await folderBox("Weekend").uncheck();
    await expect(row("Opening Set").locator("input")).not.toBeChecked();
    await expect(row("Closing Set").locator("input")).not.toBeChecked();
    await expect(row("Winter Party").locator("input")).toBeChecked();
    await expect(okBtn).toHaveText("Import");

    // Escape cancels without importing.
    await page.keyboard.press("Escape");
    await expect(overlay).toBeHidden();
    expect(await page.evaluate(() => window.__playlistImports || null)).toBeNull();
    await expect(importBtn).toBeFocused();

    await importBtn.click();
    await overlay.click({ position: { x: 5, y: 5 } });
    await expect(overlay).toBeHidden();
    await expect(importBtn).toBeFocused();
    expect(await page.evaluate(() => window.__playlistImports || null)).toBeNull();

    // One list: imported and opened.
    await importBtn.click();
    await expect(okBtn).toBeDisabled();
    await row("2026-09-30").locator("input").check();
    await okBtn.click();
    await expect(overlay).toBeHidden();
    await expect.poll(async () => page.evaluate(() => window.__playlistImports)).toEqual([
      { library: "mixxx", name: "2026-09-30", path: "/home/dj/.mixxx/mixxxdb.sqlite", kind: "history", id: "3" }
    ]);
    // Nothing differs: no question.
    await expect(page.locator("#importConflictOverlay")).toBeHidden();
    await expect(page.locator('.nav-playlist-item[data-playlist-id="pl-mixxx"]')).toHaveClass(/active/);
    await expect(page.locator("#playlistPanelTitle")).toHaveText(/ · Imported from Mixxx$/);
    await expect(page.locator('.source-chip-toggle[data-mixxx-db="true"]')).toBeChecked();

    // Several lists from both libraries: each imported in list order; the
    // first opens, and both libraries' chips turn on.
    await importBtn.click();
    await row("Peak").locator("input").check();
    await row("Winter Party").locator("input").check();
    await okBtn.click();
    await expect.poll(async () => page.evaluate(() => window.__playlistImports.slice(1))).toEqual([
      { library: "rekordbox", name: "Winter Party", path: "/music/master.db", kind: "playlist", id: "1234567890" },
      { library: "mixxx", name: "Peak", path: "/home/dj/.mixxx/mixxxdb.sqlite", kind: "crate", id: "7" }
    ]);
    await expect(page.locator('.nav-playlist-item[data-playlist-id="pl-rekordbox"]')).toHaveClass(/active/);
    await expect(page.locator('.source-chip-toggle[data-rekordbox-db="true"]')).toBeChecked();
    await expect(page.locator('.source-chip-toggle[data-mixxx-db="true"]')).toBeChecked();
    await expect(page.locator("#statusText")).toContainText("Imported 2 of 2 playlists: 4 tracks");
    // Both libraries' tracks differ: one question each, in turn. rekordbox's
    // values are taken; Escape keeps the library's against Mixxx's.
    const conflictTitle = page.locator("#importConflictTitle");
    await expect(conflictTitle).toHaveText("Different track data in rekordbox");
    await page.locator("#importConflictUseBtn").click();
    await expect(conflictTitle).toHaveText("Different track data in Mixxx");
    await expect(page.locator("#importConflictUseBtn")).toHaveText("Use Mixxx's");
    await page.keyboard.press("Escape");
    await expect(page.locator("#importConflictOverlay")).toBeHidden();
    await expect.poll(async () => page.evaluate(() => window.__applied)).toEqual([
      { library: "rekordbox", path: "/music/master.db", trackIds: ["rekordbox-t1", "rekordbox-t2"] }
    ]);
    await expect(page.locator("#statusText")).toContainText("from rekordbox");

    // Nothing imported: the backend's status line says why, and the open
    // playlist stays.
    await page.evaluate(() => { window.__failImports = true; });
    await importBtn.click();
    await row("Winter Party").locator("input").check();
    await okBtn.click();
    await expect.poll(async () => page.evaluate(() => (window.__failedImports || []).length)).toBe(1);
    await expect(page.locator("#statusText")).toHaveText("rekordbox playlist import failed: the reason");
    await expect(page.locator('.nav-playlist-item[data-playlist-id="pl-rekordbox"]')).toHaveClass(/active/);
  }
});

test("source folders inside another one show grouped under its chip", async ({ page }) => {
  await installSourceChipAnalysisMock(page);
  await page.addInitScript(() => {
    // As the backend sends them: tree order, each with its parent and label.
    const folder = (path, label, parent) => ({
      path, label, parent, enabled: parent === null, missing: false, fullyAnalyzed: false
    });
    window.__sources.folders = [
      folder("/music", "/music", null),
      folder("/music/house", "house/", "/music"),
      folder("/music/house/deep", "deep/", "/music/house"),
      folder("/mnt/raid/music/techno", "techno/", "/music"),
      folder("/other", "/other", null),
    ];
  });
  await page.goto("/");

  const container = page.locator("#sourceChipsContainer");
  const group = container.locator(":scope > .source-chip-group");
  await expect(group).toHaveCount(1);
  await expect(group.locator(":scope > .source-chip .source-chip-path")).toHaveText("/music");
  const children = group.locator(":scope > .source-chip-children");
  await expect(children.locator(":scope > .source-chip .source-chip-path")).toHaveText(["techno/"]);
  const nested = children.locator(":scope > .source-chip-group");
  await expect(nested.locator(":scope > .source-chip .source-chip-path")).toHaveText("house/");
  await expect(nested.locator(".source-chip-children .source-chip-path")).toHaveText("deep/");
  await expect(container.locator(":scope > .source-chip .source-chip-path")).toHaveText("/other");
  // The tooltip keeps the full path.
  await expect(nested.locator(".source-chip-children .source-chip-path"))
    .toHaveAttribute("data-tooltip", "/music/house/deep");

  // A nested chip's switch is that folder's own.
  await children.locator(":scope > .source-chip .source-chip-toggle").check();
  await expect.poll(async () => page.evaluate(() => window.__folderToggles)).toEqual([
    { path: "/mnt/raid/music/techno", enabled: true },
  ]);
});

test("in the test language, the playlist import dialog shows only catalog text and data", async ({ page }) => {
  await installSourceChipAnalysisMock(page);
  await useTestLanguage(page);
  await page.goto("/");
  await page.locator("#importPlaylistBtn").click();
  await expect(page.locator("#playlistImportOverlay")).toBeVisible();
  await expect(page.locator("#playlistImportList .playlist-import-column")).toHaveCount(2);
  const check = uiTextCheck(page);
  await check.collect();
  await check.expectNoEnglish();
});
