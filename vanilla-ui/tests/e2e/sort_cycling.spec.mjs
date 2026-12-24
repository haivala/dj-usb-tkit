import { test, expect, openUsb } from "./coverage-fixture.mjs";

function installSortMock(page) {
  return page.addInitScript(() => {
    window.__e2eSourceFolders = ["/music"];
    window.__e2eBackend.seed({
      tracks: [
        { id: "t1", title: "Zeta", artist: "Bob", album: "A", year: 2021, filePath: "/music/zeta.mp3" },
        { id: "t2", title: "Alpha", artist: "Bob", album: "A", year: 1994, filePath: "/music/alpha.mp3" },
        { id: "t3", title: "Beta", artist: "Alice", album: "A", filePath: "/music/beta.mp3" },
        { id: "t4", title: "Gamma", artist: "Cara", album: "A", year: 2008, filePath: "/music/gamma.mp3" }
      ]
    });
    window.__e2eBackend.install();
  });
}

async function rowTitles(page) {
  return page.locator("#libraryTableBody .track-grid-row .track-title").allTextContents();
}

test("sort cycling and the Year column", async ({ page }) => {
  await installSortMock(page);
  await page.goto("/");
  // Sort cycling on Track column.
  {
    await expect(page.locator("#libraryTableBody .track-grid-row")).toHaveCount(4);

    const header = page.locator('#panel-library .sortable[data-sort-key="artist"]');

    await header.click();
    await expect.poll(() => rowTitles(page)).toEqual(["Beta", "Alpha", "Zeta", "Gamma"]);

    await header.click();
    await expect.poll(() => rowTitles(page)).toEqual(["Gamma", "Zeta", "Alpha", "Beta"]);

    await header.click();
    await expect.poll(() => rowTitles(page)).toEqual(["Alpha", "Beta", "Gamma", "Zeta"]);

    await header.click();
    await expect.poll(() => rowTitles(page)).toEqual(["Zeta", "Gamma", "Beta", "Alpha"]);

    await header.click();
    await expect.poll(() => rowTitles(page)).toEqual(["Zeta", "Alpha", "Beta", "Gamma"]);
  }

  await page.reload();
  // Year column shows the release year and sorts by it.
  {
    await expect(page.locator("#libraryTableBody .track-grid-row")).toHaveCount(4);
    await expect(page.locator("#libraryTableBody .track-grid-row .td-year"))
      .toHaveText(["2021", "1994", "", "2008"]);

    await page.locator('#panel-library .sortable[data-sort-key="year"]').click();
    await expect.poll(() => rowTitles(page)).toEqual(["Beta", "Alpha", "Gamma", "Zeta"]);
  }
});


// The library, plus a USB playlist and a USB history (sorted by the request) to see the
// one column layout in every list. `trackColumns`: a layout saved before the app starts;
// `extra`: unrated tracks added to the library; `playlist`: an app playlist of the whole library.
function installColumnsMock(page, trackColumns, { extra = 0, playlist = false } = {}) {
  return page.addInitScript(({ trackColumns, extra, playlist }) => {
    window.__e2eSourceFolders = ["/music"];
    const backend = window.__e2eBackend;
    const track = (id, title, bpm, genre, rating = 0) => ({ id, title, artist: "Bob", album: "A", genre, rating, colorId: rating * 2, year: 2000, bpm, filePath: `/music/${id}.mp3` });
    const library = [track("t1", "One", 120, "Techno", 4), track("t2", "Two", 90, "House")];
    for (let i = 0; i < extra; i += 1) library.push(track(`x${i}`, `Extra ${i}`, 100, "House"));
    backend.seed({ tracks: library, trackColumns, playlists: playlist ? [{ id: "p1", name: "Set", tracks: library }] : [] });
    backend.install();
    const usbRows = [track("u1", "Usb One", 128)];
    const historyRows = [track("h1", "Late", 140), track("h2", "Early", 100), track("h3", "Mid", 120)];
    backend.override(async (command, request) => {
      if (command === "fetch_usb_playlists") {
        return backend.ok(backend.usbPlaylists({ items: [{ id: "usb-1", name: "Warmup", source: "mock", tracks: usbRows }] }));
      }
      if (command === "fetch_usb_playlist_tracks") return backend.ok(backend.listPage(usbRows, request));
      if (command === "fetch_usb_histories") {
        return backend.ok(backend.usbHistories({ items: [{ id: "h-1", name: "HISTORY 001", tracks: historyRows }] }));
      }
      if (command === "save_track_metadata_edits") {
        const { trackIds, ...edits } = request;
        (window.__saves ||= []).push(request);
        const saved = library.filter((row) => trackIds.includes(row.id)).map((row) => Object.assign(row, edits));
        return backend.ok({ items: [], tracks: saved.map((row) => backend.track(row)), replaced: [], statusText: "Saved track details for 1 track" });
      }
      if (command === "fetch_usb_history_tracks") return backend.ok(backend.listPage(historyRows, request));
    });
  }, { trackColumns, extra, playlist });
}

// The shown header cells of a grid, by column id (their td-* class).
function shownColumns(page, bodyId) {
  return page.locator(`[data-body-id="${bodyId}"] .track-grid-head .track-grid-row`).evaluate((row) =>
    [...row.children].filter((cell) => !cell.hidden)
      .map((cell) => [...cell.classList].find((name) => name.startsWith("td-")).slice(3)));
}

// The shown cells of a grid's first track row, by column id.
function shownRowCells(page, bodyId) {
  return page.locator(`#${bodyId} .track-grid-row[data-track-id]`).first().evaluate((row) =>
    [...row.children].filter((cell) => !cell.hidden)
      .map((cell) => [...cell.classList].find((name) => name.startsWith("td-")).slice(3)));
}

const historyTitles = (page) => page.locator("#historyTracks .track-grid-row .track-title").allTextContents();

test("the column editor hides and reorders the columns of every track list", async ({ page }) => {
  await installColumnsMock(page);
  await page.goto("/");
  await expect(page.locator("#libraryTableBody .track-grid-row")).toHaveCount(2);
  const all = ["select", "cover", "waveform", "track", "album", "year", "bpm", "key", "length", "format", "action"];
  expect(await shownColumns(page, "libraryTableBody")).toEqual(all);

  // Sort the history by BPM before the column goes.
  await openUsb(page, "usb-history");
  await expect.poll(() => historyTitles(page)).toEqual(["Late", "Early", "Mid"]);
  const historyBpm = page.locator('[data-body-id="historyTracks"] .sortable[data-sort-key="bpm"]');
  await historyBpm.click();
  await expect.poll(() => historyTitles(page)).toEqual(["Early", "Mid", "Late"]);

  await page.locator('.nav-item[data-view="library"]').click();
  await page.locator('#panel-library [data-track-columns-button]').click();
  const dialog = page.locator("#trackColumnsOverlay");
  await expect(dialog).toBeVisible();
  const item = (id) => page.locator(`#trackColumnsList [data-track-column="${id}"]`);
  await expect(page.locator("#trackColumnsList .add-to-name")).toHaveText(["Album", "Genre", "Year", "BPM", "Key", "Rating", "Colour", "Length", "Fmt"]);
  // Genre, Rating and Colour start hidden.
  await expect(item("genre").locator("input")).not.toBeChecked();
  await expect(item("rating").locator("input")).not.toBeChecked();
  await expect(item("color").locator("input")).not.toBeChecked();

  // Hide Album: gone from the library and from the USB lists too.
  await item("album").locator("input").uncheck();
  await expect.poll(() => shownColumns(page, "libraryTableBody")).toEqual(all.filter((id) => id !== "album"));
  expect(await shownRowCells(page, "libraryTableBody")).toEqual(all.filter((id) => id !== "album"));
  expect(await shownColumns(page, "historyTracks")).toEqual(all.filter((id) => id !== "album"));
  expect(await shownColumns(page, "usbPlaylistTracks")).toEqual(["drag", ...all.filter((id) => id !== "album")]);

  // BPM before Year, in the header and the rows.
  const handle = item("bpm").locator("[data-track-column-drag-handle]");
  const from = await handle.boundingBox();
  const to = await item("year").boundingBox();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2 - 5, { steps: 5 });
  await page.mouse.move(to.x + to.width / 2, to.y + to.height * 0.25, { steps: 10 });
  await page.mouse.up();
  const reordered = ["select", "cover", "waveform", "track", "bpm", "year", "key", "length", "format", "action"];
  await expect.poll(() => shownColumns(page, "libraryTableBody")).toEqual(reordered);
  expect(await shownRowCells(page, "libraryTableBody")).toEqual(reordered);
  expect(await page.evaluate(() => window.__calls.filter((c) => c.command === "set_track_columns").at(-1).request))
    .toEqual({ layout: { order: ["album", "genre", "bpm", "year", "key", "rating", "color", "length", "format"], hidden: ["album", "genre", "rating", "color"] } });

  // Show Genre: its cells hold the genre, and it sorts.
  await item("genre").locator("input").check();
  await expect.poll(() => shownColumns(page, "libraryTableBody"))
    .toEqual(["select", "cover", "waveform", "track", "genre", "bpm", "year", "key", "length", "format", "action"]);
  await expect(page.locator("#libraryTableBody .track-grid-row .td-genre")).toHaveText(["Techno", "House"]);
  await page.locator("#trackColumnsDoneBtn").click();
  await page.locator('#panel-library .sortable[data-sort-key="genre"]').click();
  await expect.poll(() => rowTitles(page)).toEqual(["Two", "One"]);
  await page.locator('#panel-library [data-track-columns-button]').click();

  // Show Rating: stars, blank without a rating, and it sorts unrated first.
  await item("rating").locator("input").check();
  await page.locator("#trackColumnsDoneBtn").click();
  await page.locator('#panel-library .sortable[data-sort-key="rating"]').click();
  await expect.poll(() => rowTitles(page)).toEqual(["Two", "One"]);
  const ratings = page.locator("#libraryTableBody .track-grid-row .td-rating");
  await expect(ratings.nth(0).locator(".is-on")).toHaveCount(0);
  await expect(ratings.nth(1).locator(".is-on")).toHaveCount(4);
  // A click on a row's star rates it at once; the row keeps its place in the
  // sorted list. The current rating's star clears it.
  const saves = () => page.evaluate(() => window.__saves);
  await ratings.nth(0).locator('[data-rating="5"]').click();
  await expect(ratings.nth(0).locator(".is-on")).toHaveCount(5);
  await expect(page.locator("#statusText")).toContainText("Saved track details");
  expect(await rowTitles(page)).toEqual(["Two", "One"]);
  await ratings.nth(0).locator('[data-rating="5"]').click();
  await expect(ratings.nth(0).locator(".is-on")).toHaveCount(0);
  expect(await saves()).toEqual([{ trackIds: ["t2"], rating: 5 }, { trackIds: ["t2"], rating: 0 }]);
  // A USB row's stars are only shown.
  await expect(page.locator("#historyTracks .td-rating button")).toHaveCount(0);
  await page.locator('#panel-library .sortable[data-sort-key="rating"]').click();
  await expect.poll(() => rowTitles(page)).toEqual(["One", "Two"]);
  await page.locator('#panel-library [data-track-columns-button]').click();
  await item("rating").locator("input").uncheck();

  // Show Colour: a dot named by its tooltip, blank without a colour, which sorts first.
  await item("color").locator("input").check();
  await page.locator("#trackColumnsDoneBtn").click();
  await page.locator('#panel-library .sortable[data-sort-key="color"]').click();
  await expect.poll(() => rowTitles(page)).toEqual(["Two", "One"]);
  const colors = page.locator("#libraryTableBody .track-grid-row .td-color");
  await expect(colors.nth(0).locator('.color-dot[data-color="0"]')).toHaveCount(1);
  await expect(colors.nth(1).locator('.color-dot[data-color="8"]')).toHaveAttribute("data-tooltip", "Purple");
  // The row's colour button opens the dots; Escape or a press elsewhere closes
  // them, a dot sets the colour and the row stays put.
  const popover = page.locator("#trackColorPopover");
  const colorButton = colors.nth(0).locator("button");
  await colorButton.click();
  await expect(popover.locator('[data-color="0"]')).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(popover).toBeHidden();
  await expect(colorButton).toBeFocused();
  await colorButton.click();
  await page.locator("#statusText").dispatchEvent("mousedown");
  await expect(popover).toBeHidden();
  await colors.nth(1).locator("button").click();
  await expect(popover.locator('[data-color="8"]')).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");
  await colorButton.click();
  await popover.locator('[data-color="3"]').click();
  await expect(popover).toBeHidden();
  await expect(colors.nth(0).locator('.color-dot[data-color="3"]')).toHaveAttribute("data-tooltip", "Orange");
  expect(await rowTitles(page)).toEqual(["Two", "One"]);
  expect((await saves()).at(-1)).toEqual({ trackIds: ["t2"], colorId: 3 });
  await expect(page.locator("#historyTracks .td-color button")).toHaveCount(0);
  await page.locator('#panel-library .sortable[data-sort-key="color"]').click();
  await expect.poll(() => rowTitles(page)).toEqual(["One", "Two"]);
  await page.locator('#panel-library [data-track-columns-button]').click();
  await item("color").locator("input").uncheck();

  // Hide BPM: the history sorted by it goes back to its own order, its arrow gone.
  await item("bpm").locator("input").uncheck();
  await page.locator("#trackColumnsDoneBtn").click();
  await expect(dialog).toBeHidden();
  await page.locator('.nav-item[data-view="usb-history"]').click();
  await expect.poll(() => historyTitles(page)).toEqual(["Late", "Early", "Mid"]);
  await expect(page.locator('[data-body-id="historyTracks"] .sort-asc, [data-body-id="historyTracks"] .sort-desc')).toHaveCount(0);
  await expect(page.locator('[data-body-id="historyTracks"] .sort-hint')).toBeHidden();
  expect(await shownColumns(page, "historyTracks"))
    .toEqual(["select", "cover", "waveform", "track", "genre", "year", "key", "length", "format", "action"]);

  // Reset to default brings every column back in its place.
  await page.locator('#panel-usb-history [data-track-columns-button]').click();
  await page.locator("#trackColumnsResetBtn").click();
  await expect.poll(() => shownColumns(page, "historyTracks")).toEqual(all);
  await expect(page.locator("#trackColumnsList .track-columns-item input:not(:checked)")).toHaveCount(3);
  await expect(item("genre").locator("input")).not.toBeChecked();
});

// Rating down a list sorted by rating: rows keep their place, and the part of the list
// loaded after that continues the same order, so no track is skipped or repeated.
test("rating rows of a sorted list, then scrolling on, shows every track once", async ({ page }) => {
  await installColumnsMock(page, { order: ["rating"], hidden: [] }, { extra: 200, playlist: true });
  await page.goto("/");
  for (const list of [
    { body: "libraryTableBody", open: '.nav-item[data-view="library"]' },
    { body: "playlistTracksBody", open: '#navPlaylistList [data-playlist-id="p1"]' },
  ]) {
    await page.locator(list.open).first().click();
    await page.locator(`[data-body-id="${list.body}"] .sortable[data-sort-key="rating"]`).click();
    const row = (index) => page.locator(`#${list.body} .track-grid-row[data-track-index="${index}"]`);
    // The first five are unrated (sorted first) in either list.
    await expect(row(0).locator(".td-rating .is-on")).toHaveCount(0);
    const first = await row(0).locator(".track-title").textContent();
    for (let index = 0; index < 5; index += 1) {
      await row(index).locator('.td-rating [data-rating="5"]').click();
      await expect(row(index).locator(".td-rating .is-on")).toHaveCount(5);
    }
    await expect(row(0).locator(".track-title")).toHaveText(first);
    const total = 202; // over one page (150)
    const seen = [];
    for (let index = 0; index < total; index += 25) {
      await page.locator(`#${list.body}`).evaluate((body, top) => {
        body.closest(".table-wrap").scrollTop = top * body.querySelector(".track-grid-row").offsetHeight;
      }, index);
      await expect(row(index).locator(".track-title")).toBeVisible();
      for (const [slot, title] of await page.locator(`#${list.body} .track-grid-row[data-track-id]`)
        .evaluateAll((rows) => rows.map((r) => [r.dataset.trackIndex, r.querySelector(".track-title").textContent]))) seen[slot] = title;
    }
    expect(new Set(seen).size).toBe(total);
  }
});

test("the saved column layout is there at the first paint", async ({ page }) => {
  await installColumnsMock(page, { order: ["format", "album", "year", "bpm", "key", "length"], hidden: ["year", "key"] });
  await page.addInitScript(() => {
    // Every header row the app shows, as the first rows appear.
    window.__firstPaint = null;
    new MutationObserver((_, observer) => {
      const row = document.querySelector("#libraryTableBody .track-grid-row[data-track-id]");
      if (!row || window.__firstPaint) return;
      const ids = (r) => [...r.children].filter((c) => !c.hidden).map((c) => [...c.classList].find((n) => n.startsWith("td-")).slice(3));
      window.__firstPaint = ids(row);
      observer.disconnect();
    }).observe(document, { childList: true, subtree: true });
  });
  await page.goto("/");
  await expect(page.locator("#libraryTableBody .track-grid-row")).toHaveCount(2);
  const expected = ["select", "cover", "waveform", "track", "format", "album", "bpm", "length", "action"];
  expect(await page.evaluate(() => window.__firstPaint)).toEqual(expected);
  expect(await shownColumns(page, "libraryTableBody")).toEqual(expected);
});
