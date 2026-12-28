import { test, expect } from "./coverage-fixture.mjs";

// The Update playlist button: only a playlist imported from an M3U file has
// it, and it re-imports the playlist from that file after a confirmation.
const seedPlaylists = (page) => page.addInitScript(() => {
  const backend = window.__e2eBackend;
  backend.install(() => undefined);
  const track = backend.track({
    id: "m3u-track-1", title: "Song A", artist: "Artist A", album: "Album A",
    filePath: "/music/a.mp3", waveformPeaksPath: "", waveformPreview: [],
    durationMs: 180000, bpm: null, key: null, analysisReady: false
  });
  backend.seed({
    tracks: [track],
    playlists: [
      {
        id: "pl-m3u", name: "Set", source: "local", canUpdateFromFile: true,
        updateConfirmText: "Its tracks and order are replaced with the file's. It keeps its name and place. Tracks whose files cannot be reached drop out.",
        tracks: [track]
      },
      { id: "pl-local", name: "Local", source: "local", canUpdateFromFile: false, tracks: [] }
    ]
  });
});

test("An M3U-imported playlist shows the update button and a local one does not", async ({ page }) => {
  await seedPlaylists(page);
  await page.goto("/");

  await page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-m3u"]').click();
  await expect(page.locator("#updatePlaylistBtn")).toBeVisible();
  await expect(page.locator("#updatePlaylistBtn")).toHaveText("Update playlist");
  await expect(page.locator("#updatePlaylistBtn")).toHaveAttribute("aria-label", "Update playlist from its M3U file");

  await page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-local"]').click();
  await expect(page.locator("#updatePlaylistBtn")).toBeHidden();
});

test("Confirming the update calls the command, refreshes the playlist and shows the status", async ({ page }) => {
  await seedPlaylists(page);
  await page.goto("/");
  await page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-m3u"]').click();
  await expect(page.locator("#updatePlaylistBtn")).toBeVisible();
  await page.locator("#updatePlaylistBtn").click();

  await expect(page.locator("#confirmOverlay")).toBeVisible();
  await expect(page.locator("#confirmTitle")).toHaveText("Update Playlist");
  await expect(page.locator("#confirmMessage")).toContainText("Its tracks and order are replaced with the file's.");
  await expect(page.locator("#confirmOkBtn")).toHaveText("Update");

  await page.locator("#confirmOkBtn").click();

  await expect.poll(() => page.evaluate(() => window.__calls.filter((c) =>
    c.command === "reload_playlist_from_file").map((c) => c.request)))
    .toEqual([{ playlistId: "pl-m3u" }]);
  await expect(page.locator("#statusText")).toContainText("Updated playlist Set: 1 tracks");
  // The list was read again after the update.
  await expect.poll(() => page.evaluate(() => window.__calls.filter((c) =>
    c.command === "get_playlist_tracks").length)).toBeGreaterThan(1);
});

test("Cancelling the confirmation calls nothing", async ({ page }) => {
  await seedPlaylists(page);
  await page.goto("/");
  await page.locator('#navPlaylistList .nav-playlist-item[data-playlist-id="pl-m3u"]').click();
  await expect(page.locator("#updatePlaylistBtn")).toBeVisible();
  await page.locator("#updatePlaylistBtn").click();
  await expect(page.locator("#confirmOverlay")).toBeVisible();
  await page.locator("#confirmCancelBtn").click();

  await expect(page.locator("#confirmOverlay")).toBeHidden();
  await expect.poll(() => page.evaluate(() =>
    window.__calls.some((c) => c.command === "reload_playlist_from_file"))).toBe(false);
});
