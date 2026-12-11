import { test, expect } from "./coverage-fixture.mjs";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => window.__e2eBackend.install(() => undefined));
});

// The import button needs no library: its dialog's M3U rows stand on their own.
test("The import button and its M3U rows work without a library", async ({ page }) => {
  await page.goto("/");

  const importBtn = page.locator("#importPlaylistBtn");
  await expect(importBtn).toBeVisible();
  await importBtn.click();

  await expect(page.locator("#playlistImportOverlay")).toBeVisible();
  await expect(page.locator("#playlistImportM3uFilesBtn")).toBeVisible();
  await expect(page.locator("#playlistImportM3uFolderBtn")).toBeVisible();
  // The library columns have nothing in them, so focus falls to the M3U rows.
  await expect(page.locator("#playlistImportM3uFilesBtn")).toBeFocused();
});

test("Choosing playlist files imports them and opens the playlist", async ({ page }) => {
  await page.goto("/");
  await page.locator("#importPlaylistBtn").click();
  await page.locator("#playlistImportM3uFilesBtn").click();

  await expect(page.locator("#playlistImportOverlay")).toBeHidden();
  await expect.poll(() => page.evaluate(() => window.__calls.map((c) => c.command)))
    .toContain("pick_m3u_files");
  await expect.poll(() => page.evaluate(() => window.__calls.find((c) =>
    c.command === "import_m3u_playlists")?.request?.files))
    .toEqual(["/music/M3U/a.mp3", "/music/M3U/b.mp3"]);

  await expect(page.locator("#statusText")).toContainText("Imported 1 playlist");
  await expect(page.locator("#navPlaylistList .nav-playlist-item")).toHaveCount(1);
  await expect(page.locator("#navPlaylistList .nav-playlist-item")).toHaveClass(/active/);
});

test("Choosing a folder sends the folder itself", async ({ page }) => {
  await page.goto("/");
  await page.locator("#importPlaylistBtn").click();
  await page.locator("#playlistImportM3uFolderBtn").click();

  await expect.poll(() => page.evaluate(() => window.__calls.find((c) =>
    c.command === "import_m3u_playlists")?.request?.files))
    .toEqual(["/music/M3U"]);
});

test("Cancelling the file picker imports nothing", async ({ page }) => {
  await page.addInitScript(() => {
    window.__e2eBackend.install((command) => (command === "pick_m3u_files" ? [] : undefined));
  });
  await page.goto("/");
  await page.locator("#importPlaylistBtn").click();
  await page.locator("#playlistImportM3uFilesBtn").click();

  await expect(page.locator("#playlistImportOverlay")).toBeHidden();
  await expect.poll(() => page.evaluate(() =>
    window.__calls.some((c) => c.command === "import_m3u_playlists"))).toBe(false);
});

test("A failing file picker is shown and logged", async ({ page }) => {
  await page.addInitScript(() => {
    window.__e2eBackend.install((command) => {
      if (command !== "pick_m3u_files") return undefined;
      throw new Error("Command failed: pick_m3u_files");
    });
  });
  await page.goto("/");
  await page.locator("#importPlaylistBtn").click();
  await page.locator("#playlistImportM3uFilesBtn").click();

  await expect(page.locator("#statusText")).toContainText("Command failed: pick_m3u_files");
  await page.locator("#eventLogBtn").click();
  await expect(page.locator("#eventLogList")).toContainText("Command failed: pick_m3u_files");
});

test("An import that places nothing shows the reason", async ({ page }) => {
  await page.addInitScript(() => {
    window.__e2eBackend.install((command) => (command === "import_m3u_playlists" ? {
      ok: true,
      data: {
        imported: 0, failed: 1, added: 0, skipped: 0, playlistIds: [], warnings: [],
        statusText: "M3U playlist import: Set: none of the 2 tracks could be imported"
      }
    } : undefined));
  });
  await page.goto("/");
  await page.locator("#importPlaylistBtn").click();
  await page.locator("#playlistImportM3uFilesBtn").click();

  await expect(page.locator("#statusText"))
    .toContainText("none of the 2 tracks could be imported");
});
