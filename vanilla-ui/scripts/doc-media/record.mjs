// Records the docs media in docs/assets/ -- the cue-editor, playlist-import,
// export, selection-toolbar, USB playlist order and track column animations (WebP) and the
// README / cue-editor / Backups / USB / transcode / Export playlists screenshots -- from the real
// frontend build.
//
//   npm run docs:media           (from vanilla-ui/; needs cargo and ffmpeg)
//   npm run docs:media -- cue-editor cue-editor-drag-cues   (only those)
//
// 1. Synthesises a made-up 15-track library (three albums, all in the checked
//    source folder; the other, unchecked one only shows the "Filtered" badge)
//    with ffmpeg: two albums in MP3, one in FLAC.
// 2. Scans and analyzes it with the real backend (`dump_doc_gif_fixture`
//    bin), converts two FLACs to MP3, exports the sidebar's playlists to a
//    scratch USB (and damages a copy of it, for the repair shots), reads an
//    unexported playlist for that USB with FLAC unticked, and dumps what the
//    frontend would receive.
// 3. Serves dist/ with Tauri's invoke stubbed from that dump (page_init.js,
//    which also stands in for the playlists and a connected USB), drives the
//    app in headless Chromium, and writes each animated scene (lossless frames
//    over CDP, encoded with ffmpeg) and each screenshot.
// 4. Every animation and screenshot gets a footer added below it (so it covers
//    nothing): the scene's caption and "DJ USB Tkit". No version anywhere,
//    so the media only needs re-recording after a UI change.
import { chromium } from "@playwright/test";
import { spawn, execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = resolve(here, "../..");
const repoDir = resolve(uiDir, "..");
const outDir = join(repoDir, "docs/assets");
const BASE_URL = "http://127.0.0.1:4173/";
const VIEWPORT = { width: 1280, height: 837 };
// For the USB views: their side list, the sidebar and the track table side by
// side, with no horizontal scrollbar on the table.
const WIDE_VIEWPORT = { ...VIEWPORT, width: 1500 };
const ANIM_WIDTH = 960;
// Margin around a cropped animation, in window pixels.
const CROP_PAD = 20;
const EDITOR_TITLE = "Demo Groove";
// What the source folders look like in the app (long, so the chips truncate).
const SHOWN_ROOT = "/home/dj/Music/Projects/Chiphead.Music";
// Where Convert… puts its files, as Settings shows it.
const SHOWN_TRANSCODES = "/home/dj/Music/Transcodes";
const FOLDERS = ["Syyskuu", "Heinäkuu"];
const FOOTER_HEIGHT = 28;
// ffmpeg filter: grow the image by the footer's height and lay the footer
// (ffmpeg input `input`) over the new strip.
const footerFilter = (input) =>
  `pad=iw:ih+${FOOTER_HEIGHT}[p];[p][${input}:v]overlay=0:H-h`;

const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { stdio: "inherit", ...opts });

// --- 1. Demo library ---

const ALBUMS = [
  {
    folder: "Syyskuu/Night Shift EP",
    album: "Night Shift EP",
    artist: "Kaamos Unit",
    released: "2025-11-14",
    cover:
      "gradients=s=400x400:c0=0x2e1065:c1=0xdb2777:c2=0xf59e0b:n=3:x0=0:y0=0:x1=400:y1=400:seed=7," +
      "drawgrid=w=40:h=40:t=1:c=white@0.12",
    tracks: [
      // The editor track of the GIFs: 150 s, kickless breakdown in bars 25–32.
      { title: EDITOR_TITLE, bpm: 129, rootHz: 55, seconds: 150, breakdown: 3, minor: true },
      { title: "Low Orbit", bpm: 124, rootHz: 49, seconds: 170, breakdown: 2, minor: false },
      { title: "Frost Line", bpm: 126, rootHz: 43.65, seconds: 160, breakdown: 4, minor: true },
      { title: "Northbound", bpm: 122, rootHz: 41.2, seconds: 185, breakdown: 3, minor: false },
      { title: "Afterglow", bpm: 128, rootHz: 61.74, seconds: 175, breakdown: 5, minor: true },
    ],
  },
  {
    folder: "Syyskuu/Lakeside Tapes",
    album: "Lakeside Tapes",
    artist: "Midsummer Static",
    released: "2024-06-21",
    cover:
      "mandelbrot=s=400x400:start_x=-0.7453:start_y=0.1127:start_scale=0.012:outer=normalized_iteration_count," +
      "hue=h=190:s=1.1,gblur=sigma=0.8",
    tracks: [
      { title: "Sauna Talk", bpm: 132, rootHz: 36.71, seconds: 165, breakdown: 2, minor: true },
      { title: "Pier Lights", bpm: 136, rootHz: 58.27, seconds: 155, breakdown: 4, minor: false },
      { title: "White Nights", bpm: 140, rootHz: 46.25, seconds: 180, breakdown: 3, minor: true },
      { title: "Driftwood", bpm: 134, rootHz: 65.41, seconds: 150, breakdown: 5, minor: false },
      { title: "Last Ferry", bpm: 138, rootHz: 51.91, seconds: 190, breakdown: 2, minor: true },
    ],
  },
  {
    // A third album, so the Library has more rows than fit and scrolls. In
    // FLAC, so it has lossless tracks to convert (docs/TRANSCODES.md).
    folder: "Syyskuu/Polar Night",
    lossless: true,
    album: "Polar Night",
    artist: "Revontuli Club",
    released: "2023-12-08",
    cover:
      "gradients=s=400x400:c0=0x064e3b:c1=0x22d3ee:c2=0xa3e635:n=3:x0=0:y0=400:x1=400:y1=0:seed=3," +
      "drawgrid=w=50:h=50:t=2:c=black@0.15",
    tracks: [
      { title: "Aurora Loop", bpm: 120, rootHz: 55, seconds: 160, breakdown: 3, minor: false },
      { title: "Ice Road", bpm: 123, rootHz: 41.2, seconds: 175, breakdown: 4, minor: true },
      { title: "Midnight Sun", bpm: 125, rootHz: 49, seconds: 150, breakdown: 2, minor: false },
      { title: "Snowblind", bpm: 127, rootHz: 61.74, seconds: 185, breakdown: 5, minor: true },
      { title: "Tundra", bpm: 130, rootHz: 36.71, seconds: 165, breakdown: 3, minor: true },
    ],
  },
];

// Kick + off-beat hats, bass from the third 8-bar section, a kickless
// breakdown in section `breakdown`, and a snare on 2 and 4 from the fifth, so
// the waveform and the overview strip have some shape. A sustained triad on
// the bass root gives the key analysis something to find.
function synthesizeTrack(path, { title, artist, album, released, cover, bpm, rootHz, minor, seconds, breakdown, lossless }) {
  const beat = `(60/${bpm})`;
  const t = "(t-0.05)";
  const inBeat = `mod(${t},${beat})`;
  const offBeat = `mod(${t}-${beat}/2,${beat})`;
  const section = `floor(${t}/(${beat}*32))`;
  const kick = `if(gte(${t},0),sin(2*PI*(45*${inBeat}+(110/28)*(1-exp(-28*${inBeat}))))*exp(-7*${inBeat}),0)`;
  const hat = `(random(0)*2-1)*exp(-70*${offBeat})*0.22`;
  const bass = `0.25*sin(2*PI*${rootHz}*t)*(1-exp(-20*${offBeat}))*exp(-6*${offBeat})`;
  const snare = `(random(1)*2-1)*exp(-25*mod(${t}-${beat},2*${beat}))*0.3`;
  const third = minor ? 1.18921 : 1.25992;
  const pad = [1, third, 1.49831].map((r) => `sin(2*PI*${(rootHz * 4 * r).toFixed(3)}*t)`).join("+");
  const mix = `0.8*(if(eq(${section},${breakdown}),0,${kick})+${hat}+if(gte(${section},2),${bass},0)+if(gte(${section},4),${snare},0)+0.07*(${pad}))`;
  run("ffmpeg", [
    "-v", "error", "-y",
    "-f", "lavfi", "-i", `aevalsrc=exprs='${mix}|${mix}':s=44100:d=${seconds}`,
    "-f", "lavfi", "-t", "0.04", "-i", cover,
    "-map", "0:a", "-map", "1:v", "-c:v", "mjpeg", "-disposition:v", "attached_pic",
    "-metadata", `title=${title}`, "-metadata", `artist=${artist}`, "-metadata", `album=${album}`,
    // A release date (TDRL; TDRC is read as the recording date), so the Year
    // column and the cue editor's date don't fall back to the files' own
    // (recording-day) dates.
    "-metadata", `TDRL=${released}`, "-metadata", `date=${released}`,
    // FLAC at 16-bit (ffmpeg would pick 32), else MP3.
    ...(lossless ? ["-c:a", "flac", "-sample_fmt", "s16"] : ["-b:a", "192k"]),
    path,
  ]);
}

// Sidebar order top to bottom; `current` is the active playlist. The ones
// with tracks are exported to the USB, in this order.
const PLAYLISTS = [
  // Not exported: read for the USB with FLAC unticked (`AUDIO_FORMATS`), it
  // shows what export would put on the USB (docs/TRANSCODES.md). First, so
  // the sidebar (newest first) lists it last.
  { id: "pl-warmup", name: "Warmup", titles: ["Aurora Loop", "Ice Road", "Midnight Sun", "Snowblind", "Low Orbit"], unexported: true },
  { id: "pl-event1", name: "Event 1", titles: ["Afterglow", "White Nights", "Last Ferry", "Pier Lights"] },
  { id: "pl-bass", name: "Bass", current: true, titles: ["Low Orbit", "Northbound", "Sauna Talk", "Driftwood", EDITOR_TITLE] },
  { id: "pl-house", name: "House", titles: ["Frost Line", "Afterglow", "Pier Lights"] },
  { id: "pl-1", name: "Playlist 1", titles: [] },
];
// Library folders, each with its playlists in its own order. Every view shows
// them: the sidebar, the Add to… dialog and the Export playlists page, and on
// the USB the ones exported (Warmup isn't), in the same folder.
const PLAYLIST_FOLDERS = [
  { name: "UG", playlists: ["Warmup", "Bass"] },
];
const folderOf = (name) => PLAYLIST_FOLDERS.find((folder) => folder.playlists.includes(name))?.name;
// The USB's Audio formats for the transcode shot: only MP3 and AAC ticked,
// as for older players. Two of Warmup's FLACs have an MP3 from Convert…
// already; the other two export would convert.
const AUDIO_FORMATS = {
  untick: ["flac", "alac", "aiff", "wav"],
  transcode: ["Ice Road", "Snowblind"],
  playlist: "Warmup",
};
// The Export playlists shot: after the exports, a track added to House (so
// the USB's copy is out of date), and Playlist 1 created empty.
const BATCH_EXPORT = {
  change: { name: "House", titles: ["Northbound"] },
  empty: "Playlist 1",
};
// USB history sessions (only a player writes these), from the USB's tracks.
const USB_HISTORY = [
  { id: "hist-2", name: "HISTORY 002", createdAt: "2026-09-26", titles: ["Northbound", "Low Orbit", "Sauna Talk", "Frost Line", "Afterglow", "Driftwood"] },
  { id: "hist-1", name: "HISTORY 001", createdAt: "2026-09-19", titles: ["White Nights", "Pier Lights", "Last Ferry"] },
];
const USB_NAME = "Chiphead";
const USB_ROOT = `/run/media/dj/${USB_NAME}`;

// Swaps the scratch paths in the backend's USB responses for the ones shown,
// and inlines artwork the page can't read from disk.
function presentUsbResponses(usb, swaps) {
  let text = JSON.stringify(usb);
  for (const [from, to] of swaps) text = text.split(from).join(to);
  const mime = { ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".png": "image/png" };
  const inline = (node) => {
    if (Array.isArray(node)) return node.forEach(inline);
    if (!node || typeof node !== "object") return;
    if (typeof node.artworkPath === "string") {
      const real = swaps.reduce((path, [from, to]) => path.split(to).join(from), node.artworkPath);
      try {
        const type = mime[extname(real).toLowerCase()] || "image/jpeg";
        node.artworkDataUrl = `data:${type};base64,${readFileSync(real).toString("base64")}`;
      } catch {
        // Not on disk: no artwork.
      }
      node.artworkPath = null;
    }
    Object.values(node).forEach(inline);
  };
  const out = JSON.parse(text);
  inline(out);
  return out;
}

function buildFixture(work) {
  const src = join(work, "Chiphead.Music");
  for (const { folder, tracks, ...albumTags } of ALBUMS) {
    mkdirSync(join(src, folder), { recursive: true });
    tracks.forEach((track, i) => {
      const file = `${String(i + 1).padStart(2, "0")} ${track.title}.${albumTags.lossless ? "flac" : "mp3"}`;
      synthesizeTrack(join(src, folder, file), { ...albumTags, ...track });
    });
  }

  const json = join(work, "fixture.json");
  const usbRoot = join(work, "usb");
  const brokenUsbRoot = join(work, "usb-broken");
  const usbSpec = join(work, "usb-spec.json");
  const transcodeFolder = join(work, "transcodes");
  writeFileSync(usbSpec, JSON.stringify({
    usbRoot,
    usbName: USB_NAME,
    brokenUsbRoot,
    // A folder's playlists go in at its top: the later one first.
    playlists: PLAYLISTS.filter((p) => p.titles.length && !p.unexported)
      .map(({ name, titles }) => ({ name, titles, folder: folderOf(name) })),
    audioFormats: {
      transcodeFolder,
      transcode: AUDIO_FORMATS.transcode,
      untick: AUDIO_FORMATS.untick,
      playlist: {
        name: AUDIO_FORMATS.playlist,
        titles: PLAYLISTS.find((p) => p.name === AUDIO_FORMATS.playlist).titles,
        folder: folderOf(AUDIO_FORMATS.playlist),
      },
    },
    batchExport: BATCH_EXPORT,
  }));
  run("cargo", [
    "run", "-q", "--release", "-p", "backend", "--features", "dev-tools", "--bin", "dump_doc_gif_fixture",
    "--", join(work, "data"), src, EDITOR_TITLE, json, usbSpec,
  ], { cwd: repoDir });

  const fixture = JSON.parse(readFileSync(json, "utf8"));
  // The broken copy's root first: the clean one is a prefix of it. The
  // backend's playlist ids become the sidebar's, so per-playlist export
  // status (e.g. the export button's label) finds its playlist.
  const playlistIds = Object.entries(fixture.usb.exports)
    .map(([name, { playlistId }]) => [playlistId, PLAYLISTS.find((p) => p.name === name).id]);
  const warmupId = PLAYLISTS.find((p) => p.name === AUDIO_FORMATS.playlist).id;
  const swaps = [
    [brokenUsbRoot, USB_ROOT], [usbRoot, USB_ROOT], [src, SHOWN_ROOT], [transcodeFolder, SHOWN_TRANSCODES],
    ...playlistIds, [fixture.usb.audioFormats.playlistId, warmupId],
    [fixture.usb.batchExport.emptyPlaylistId, PLAYLISTS.find((p) => p.name === BATCH_EXPORT.empty).id],
  ];
  fixture.usb = presentUsbResponses(fixture.usb, swaps);
  fixture.usb.batchExport.change = BATCH_EXPORT.change;
  fixture.transcodes = presentUsbResponses(fixture.transcodes, swaps);
  fixture.usbHistory = USB_HISTORY;
  // The page can't read local files: inline artwork, and show made-up paths.
  const mime = { ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".png": "image/png" };
  for (const track of fixture.tracks) {
    if (track.artworkPath) {
      const type = mime[extname(track.artworkPath).toLowerCase()] || "image/jpeg";
      track.artworkDataUrl = `data:${type};base64,${readFileSync(track.artworkPath).toString("base64")}`;
    }
    track.artworkPath = null;
    track.filePath = `${SHOWN_ROOT}/${relative(src, track.filePath)}`;
    track.waveformPeaksPath = track.waveformPeaksPath && `/analysis/${basename(track.waveformPeaksPath)}`;
    for (const transcode of track.transcodes || []) {
      transcode.filePath = transcode.filePath.split(transcodeFolder).join(SHOWN_TRANSCODES);
    }
  }
  // Album order, then track number (the file name), as a tidy library shows.
  fixture.tracks.sort((a, b) => {
    const folder = (t) => ALBUMS.findIndex((al) => t.filePath.includes(`/${al.folder}/`));
    return folder(a) - folder(b) || a.filePath.localeCompare(b.filePath);
  });
  fixture.detail.track = fixture.tracks.find((t) => t.id === fixture.detail.track.id);
  // The library's folder with its subfolders added too, grouped under its
  // chip as the backend sends them (tree order, parent, label). Only Syyskuu
  // is switched on, filtering the library to it, so the Library shows the
  // "Filtered" badge.
  fixture.sourceFolders = [
    { path: SHOWN_ROOT, label: SHOWN_ROOT, parent: null, enabled: false },
    ...FOLDERS.map((f, i) => ({ path: `${SHOWN_ROOT}/${f}`, label: `${f}/`, parent: SHOWN_ROOT, enabled: i === 0 })),
  ];
  fixture.playlists = PLAYLISTS.map(({ titles, ...playlist }) => ({
    ...playlist,
    tracks: fixture.tracks.filter((t) => titles.includes(t.title)),
  }));
  // The folders as the backend made them (id, texts), with their playlists'
  // page ids in the folder's order.
  const backendFolders = fixture.usb.batchExport.exportStatus.data.folders;
  fixture.playlistFolders = PLAYLIST_FOLDERS.map(({ name, playlists }) => ({
    ...backendFolders.find((folder) => folder.name === name),
    playlistIds: playlists.map((member) => PLAYLISTS.find((p) => p.name === member).id),
  }));
  // Warmup as the backend read it for the USB with FLAC unticked: each row
  // with what export puts there (`exportFile`) and its transcodes then.
  const forUsb = new Map(fixture.usb.audioFormats.playlistTracks.data.items.map((t) => [t.id, t]));
  const warmup = fixture.playlists.find((p) => p.id === warmupId);
  warmup.tracksForUsb = warmup.tracks.map((track) => {
    const read = forUsb.get(track.id);
    return { ...track, exportFile: read.exportFile, transcodes: read.transcodes };
  });
  return fixture;
}

// --- 2. Browser session + capture ---

// `sourcesOpen: false` closes the Sources accordion, as a click on its header
// does, so the GIFs show more of the Library.
async function openApp(browser, fixture, opts, { sourcesOpen = true, viewport = VIEWPORT } = {}) {
  const ctx = await browser.newContext({ viewport, deviceScaleFactor: 1, colorScheme: opts?.theme || "dark" });
  await ctx.addInitScript({
    content: `window.__DOC_GIF_FIXTURE__=${JSON.stringify(fixture)};window.__DOC_GIF_OPTS__=${JSON.stringify(opts)};`,
  });
  await ctx.addInitScript({ path: join(here, "page_init.js") });
  const page = await ctx.newPage();
  page.on("console", (msg) => {
    if (msg.type() === "warning" && msg.text().startsWith("doc-media:")) console.warn(msg.text());
    // The app's own errors: a scene that waits forever usually starts with one.
    if (msg.type() === "error") console.error(`doc-media: page error: ${msg.text()}`);
  });
  page.on("pageerror", (error) => console.error(`doc-media: page error: ${error.message}`));
  await page.goto(BASE_URL);
  await page.locator("#libraryTableBody .track-grid-row", { hasText: EDITOR_TITLE }).waitFor();
  if (!sourcesOpen) {
    await page.locator("#sourceFilterHeader").click();
    await page.locator("#sourceBar.collapsed").waitFor({ state: "attached" });
  }
  await page.waitForTimeout(300);
  return { ctx, page };
}

async function openEditor(page) {
  const row = page.locator("#libraryTableBody .track-grid-row", { hasText: EDITOR_TITLE });
  await row.locator('.waveform-cell [data-action="edit-track-detail"]').click();
  await page.locator("#trackDetailView").waitFor({ state: "visible" });
  await page.waitForTimeout(400);
  return page.locator("#trackDetailWaveform").boundingBox();
}

async function openSession(browser, fixture, opts, view) {
  const { ctx, page } = await openApp(browser, fixture, opts, view);
  const wf = await openEditor(page);
  return { ctx, page, wf };
}

// The app connects a USB only from the picker or a recent-USB button, and has
// no stored "current playlist": click both, as a user would, then go back to
// the Library.
async function connectUsbAndPickPlaylist(page, fixture) {
  await page.locator("[data-usb-recent-path]").first().dispatchEvent("click");
  await page.locator("#usbNameBadgeLabel", { hasText: "Chiphead" }).waitFor();
  await page.locator("#statusText", { hasText: "Diagnostics complete" }).waitFor();
  const current = fixture.playlists.find((p) => p.current);
  await page.locator(`.nav-playlist-item[data-playlist-id="${current.id}"]`).click();
  await page.locator("#playlistTracksBody .track-grid-row").first().waitFor();
  await page.locator('.nav-item[data-view="library"]').click();
  await page.locator("#libraryTableBody .track-grid-row").first().waitFor();
  await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
  await page.waitForTimeout(600);
}

// Scroll-zooms the editor to 0:00–0:15, then drags the view back to 0:00
// (zooming around the left edge drifts a fraction of a second in).
async function zoomToIntro(page, wf, { ticks = 14, tickDelay = 20 } = {}) {
  await page.mouse.move(wf.x + 4, wf.y + wf.height / 2, { steps: tickDelay > 30 ? 25 : 1 });
  for (let i = 0; i < ticks; i += 1) {
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(tickDelay);
  }
}
async function panToStart(page, wf) {
  const y = wf.y + wf.height * 0.8;
  await page.mouse.move(wf.x + wf.width / 2, y);
  await page.mouse.down();
  await page.mouse.move(wf.x + wf.width / 2 + 120, y, { steps: 8 });
  await page.mouse.up();
}

async function moveTo(page, x, y, steps = 18) {
  await page.mouse.move(x, y, { steps });
}
async function clickOn(page, locator, pause = 250) {
  const b = await locator.boundingBox();
  await moveTo(page, b.x + b.width / 2, b.y + b.height / 2);
  await page.waitForTimeout(120);
  await page.mouse.down();
  await page.waitForTimeout(70);
  await page.mouse.up();
  await page.waitForTimeout(pause);
}
async function typeInto(page, locator, text) {
  await clickOn(page, locator, 150);
  await page.keyboard.press("Control+A");
  await page.keyboard.type(text, { delay: 140 });
  await page.waitForTimeout(200);
  await page.keyboard.press("Enter");
  await locator.blur();
}
async function dragMarker(page, marker, dx, { shift = false, steps = 60, stepDelay = 28 } = {}) {
  const b = await marker.boundingBox();
  const x0 = b.x + b.width / 2;
  const y = b.y + b.height / 2;
  await moveTo(page, x0, y, 20);
  await page.waitForTimeout(250);
  if (shift) {
    const list = await page.locator("#trackDetailCueList").boundingBox();
    await page.keyboard.down("Shift");
    await page.evaluate(([x, top]) => window.__docGifKey("⇧ Shift", x, top), [list.x + list.width / 2, list.y - 30]);
    await page.waitForTimeout(350);
  }
  await page.mouse.down();
  for (let i = 1; i <= steps; i += 1) {
    await page.mouse.move(x0 + (dx * i) / steps, y);
    await page.waitForTimeout(stepDelay);
  }
  await page.waitForTimeout(250);
  await page.mouse.up();
  if (shift) {
    await page.waitForTimeout(250);
    await page.keyboard.up("Shift");
    await page.evaluate(() => window.__docGifKey(null));
  }
}

// Drags a row by its `handle` onto `target`'s top, middle or bottom (`at`):
// before it, inside it (a folder) or after it. Slowly enough for the
// animation (the rows move as it goes).
async function dragRow(page, handle, target, at) {
  const [x0, y0] = await center(handle);
  await moveTo(page, x0, y0, 20);
  await page.waitForTimeout(250);
  await page.mouse.down();
  await page.mouse.move(x0, y0 + 6, { steps: 4 });
  const b = await target.boundingBox();
  const y1 = b.y + b.height * { top: 0.15, middle: 0.5, bottom: 0.85 }[at];
  const steps = 30;
  for (let i = 1; i <= steps; i += 1) {
    await page.mouse.move(x0, y0 + ((y1 - y0) * i) / steps);
    await page.waitForTimeout(25);
  }
  await page.waitForTimeout(300);
  await page.mouse.up();
}

// Captures PNG frames over CDP while `scene` runs; returns the frame list and,
// for cropping, the union of the editor dialog's boxes before and after (it
// grows with the cue list) -- or the whole window with `fullWindow`.
async function capture(page, framesDir, scene, { fullWindow = false } = {}) {
  rmSync(framesDir, { recursive: true, force: true });
  mkdirSync(framesDir, { recursive: true });
  const dialog = page.locator("#trackDetailView > *").first();
  const cropBox = async () => (fullWindow ? { x: 0, y: 0, ...page.viewportSize() } : dialog.boundingBox());
  const boxes = [await cropBox()];
  const cdp = await page.context().newCDPSession(page);
  const frames = [];
  cdp.on("Page.screencastFrame", async ({ data, metadata, sessionId }) => {
    const file = join(framesDir, `${String(frames.length).padStart(5, "0")}.png`);
    frames.push({ file, t: metadata.timestamp });
    writeFileSync(file, Buffer.from(data, "base64"));
    await cdp.send("Page.screencastFrameAck", { sessionId }).catch(() => {});
  });
  await cdp.send("Page.startScreencast", { format: "png", everyNthFrame: 1 });
  await page.waitForTimeout(700);
  await scene();
  await page.waitForTimeout(300);
  await cdp.send("Page.stopScreencast");
  boxes.push(await cropBox());
  // The editor fills the window edge to edge, so its box has no margin of its
  // own: pad it (within the window) so the controls don't touch the frame.
  const pad = fullWindow ? 0 : CROP_PAD;
  const { width: vw, height: vh } = page.viewportSize();
  const x = Math.max(0, Math.floor(Math.min(...boxes.map((b) => b.x)) - pad));
  const y = Math.max(0, Math.floor(Math.min(...boxes.map((b) => b.y)) - pad));
  const right = Math.min(vw, Math.ceil(Math.max(...boxes.map((b) => b.x + b.width)) + pad));
  const bottom = Math.min(vh, Math.ceil(Math.max(...boxes.map((b) => b.y + b.height)) + pad));
  const crop = { x, y, w: right - x, h: bottom - y };
  return { frames, crop };
}

// Renders a footer `width` pixels wide in the app's font and dark colours:
// the caption on the left, the app name on the right.
// The footer's colours per theme: the app's --bg, --line, --muted and --ink.
const FOOTER_COLORS = {
  dark: { bg: "#0c0a12", line: "#2a2538", caption: "#9b93ad", name: "#e4dff0" },
  light: { bg: "#f0edf5", line: "#d8d2e4", caption: "#5c5470", name: "#1a1528" },
};

async function renderFooter(browser, caption, width, out, theme = "dark") {
  const c = FOOTER_COLORS[theme];
  const page = await browser.newPage({ viewport: { width, height: FOOTER_HEIGHT }, deviceScaleFactor: 1 });
  // Same origin as the fonts, which would otherwise be blocked as cross-origin.
  await page.goto(`${BASE_URL}styles.css`);
  await page.setContent(`<!doctype html><style>
    @font-face { font-family: Outfit; src: url(${BASE_URL}assets/fonts/google/Outfit-400.ttf); font-weight: 400; }
    @font-face { font-family: Outfit; src: url(${BASE_URL}assets/fonts/google/Outfit-500.ttf); font-weight: 500; }
    html, body { margin: 0; }
    footer { box-sizing: border-box; display: flex; align-items: center; gap: 16px; height: ${FOOTER_HEIGHT}px;
      padding: 0 10px; background: ${c.bg}; border-top: 1px solid ${c.line}; font: 400 12px/1 Outfit, sans-serif; }
    .caption { flex: 1; min-width: 0; color: ${c.caption}; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .app-name { color: ${c.name}; font-weight: 500; white-space: nowrap; }
  </style><footer><span class="caption"></span><span class="app-name">DJ USB Tkit</span></footer>`);
  await page.locator(".caption").evaluate((el, text) => { el.textContent = text; }, caption);
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: out });
  await page.close();
  return out;
}

function addFooter(raw, footer, out) {
  run("ffmpeg", ["-v", "error", "-y", "-i", raw, "-i", footer, "-lavfi", `[0:v]${footerFilter(1)}`, out]);
}

// Animated WebP rather than GIF: no 256-colour palette, and about a third of
// the size. GitHub shows it like any other image.
function encodeWebp({ frames, crop }, framesDir, footer, out) {
  // Frames only arrive when the page changes: hold each until the next one.
  let list = "";
  frames.forEach((f, i) => {
    const next = i + 1 < frames.length ? frames[i + 1].t : f.t + 0.5;
    list += `file '${f.file}'\nduration ${Math.max(0.01, next - f.t).toFixed(3)}\n`;
  });
  list += `file '${frames.at(-1).file}'\n`;
  const listFile = join(framesDir, "list.txt");
  writeFileSync(listFile, list);
  const vf = `fps=12,crop=${crop.w}:${crop.h}:${crop.x}:${crop.y},scale=${ANIM_WIDTH}:-1:flags=lanczos`;
  run("ffmpeg", [
    "-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", listFile, "-i", footer,
    "-lavfi", `[0:v]${vf},${footerFilter(1)}`,
    "-c:v", "libwebp_anim", "-lossless", "0", "-quality", "85", "-compression_level", "6", "-loop", "0",
    out,
  ]);
  console.log(`wrote ${relative(repoDir, out)}`);
}

// --- 3. Scenes ---

function scenes(fixture) {
  const bpm = fixture.detail.track.bpm;
  const firstBeat = fixture.detail.firstBeatMs ?? 0;
  const beatMs = 60000 / bpm;
  const onBeat = (n) => Math.round(firstBeat + n * beatMs);
  // Pixels per beat at the 0:00–0:15 zoom.
  const beatPx = (wf) => (beatMs / 15000) * wf.width;

  return [
    {
      // BPM and first beat off, then fixed by typing: the grid follows.
      name: "cue-editor-beatgrid",
      caption: "Typing the BPM and first beat: the beat grid follows",
      opts: { cues: [], bpm: bpm - 2, firstBeatMs: firstBeat + 215 },
      async run(page, wf, record) {
        await page.mouse.move(700, 230);
        await record(async () => {
          await zoomToIntro(page, wf, { tickDelay: 45 });
          await page.waitForTimeout(1300);
          await typeInto(page, page.locator("#trackDetailBpm"), String(bpm));
          await page.waitForTimeout(1500);
          await typeInto(page, page.locator("#trackDetailFirstBeatMs"), String(firstBeat));
          await page.waitForTimeout(1500);
          await clickOn(page, page.locator("#trackDetailFirstBeatPlus"), 1100);
          await clickOn(page, page.locator("#trackDetailFirstBeatMinus"), 900);
          await moveTo(page, wf.x + wf.width * 0.6, wf.y + wf.height * 0.55, 20);
          await page.waitForTimeout(1500);
        });
      },
    },
    {
      // Cue A dragged with Quantize on (hops beat to beat), cue B with Shift (free).
      name: "cue-editor-drag-cues",
      caption: "Dragging cues: A snaps beat to beat with Q on, B moves freely with Shift",
      opts: {
        cues: [
          { positionMs: onBeat(8), colorId: 5, name: "Intro" },
          { positionMs: onBeat(20), colorId: 1, name: "Build" },
        ],
      },
      async run(page, wf, record) {
        await zoomToIntro(page, wf);
        await panToStart(page, wf);
        await page.mouse.move(700, 230);
        await page.waitForTimeout(500);
        const markers = page.locator("#trackDetailCueMarkers .cue-marker:not(.is-playback-start)");
        await record(async () => {
          await dragMarker(page, markers.nth(0), beatPx(wf) * 5.6, { steps: 77 });
          await page.waitForTimeout(900);
          await dragMarker(page, markers.nth(1), -beatPx(wf) * 3.6, { shift: true, steps: 75 });
          await page.waitForTimeout(900);
          await moveTo(page, wf.x + wf.width * 0.85, wf.y + wf.height * 0.3, 20);
          await page.waitForTimeout(1400);
        });
      },
    },
    {
      // "First beat" adds the start marker; dragging it makes it a "Start marker".
      name: "cue-editor-playback-start",
      caption: "First beat adds the start marker; dragging it makes it a Start marker",
      opts: {
        cues: [
          { positionMs: onBeat(12), colorId: 5, name: "Drop in" },
          { positionMs: onBeat(24), colorId: 1, name: "Build" },
        ],
      },
      async run(page, wf, record) {
        await zoomToIntro(page, wf);
        await panToStart(page, wf);
        await page.mouse.move(700, 230);
        await page.waitForTimeout(500);
        await record(async () => {
          await page.waitForTimeout(500);
          await clickOn(page, page.locator("#trackDetailStartFirstBeat"), 1600);
          const marker = page.locator("#trackDetailCueMarkers .cue-marker.is-playback-start");
          await dragMarker(page, marker, beatPx(wf) * 4);
          await page.waitForTimeout(700);
          await moveTo(page, wf.x + wf.width * 0.8, wf.y + wf.height * 0.3, 20);
          await page.waitForTimeout(1500);
        });
      },
    },
    {
      // docs/EXTERNAL_LIBRARIES.md: Import under New, tick a rekordbox
      // playlist and a rekordbox folder with its box (both its playlists),
      // and every Mixxx crate with its group's box; rekordbox's differing
      // track data is taken, the folder's playlists land in the same folder
      // in the sidebar, and the first opens as a new playlist.
      name: "import-playlist",
      caption: "Importing a rekordbox playlist, a rekordbox folder and all Mixxx crates, taking rekordbox's track data",
      editor: false,
      opts: {
        importConflicts: {
          rekordbox: [
            { title: "Low Orbit", differs: "cues, BPM" },
            { title: "Pier Lights", differs: "beat grid" },
          ],
        },
        externalLibraries: {
          rekordbox: [
            { id: "3924571", name: "Friday Set", kind: "playlist", titles: ["Low Orbit", "Sauna Talk", "Pier Lights", "White Nights", "Afterglow"] },
            { id: "1180562", name: "Opening", folder: "Sets", kind: "playlist", titles: ["Northbound", "Driftwood", "Frost Line"] },
            { id: "1180563", name: "Closing", folder: "Sets", kind: "playlist", titles: ["Last Ferry", "Afterglow"] },
            { id: "8841207", name: "HISTORY 2026-09-19", kind: "history", titles: ["Frost Line", "Last Ferry"] },
          ],
          mixxx: [
            { id: "4", name: "Late Night", kind: "playlist", titles: ["Afterglow", "Last Ferry"] },
            { id: "2", name: "Peak Time", kind: "crate", titles: ["White Nights", "Last Ferry", "Pier Lights"] },
            { id: "5", name: "Sunrise", kind: "crate", titles: ["Northbound", "Frost Line"] },
            { id: "7", name: "2026-09-26", kind: "history", titles: ["Sauna Talk", "Driftwood"] },
          ],
        },
      },
      async run(page, _wf, record) {
        await page.mouse.move(820, 420);
        await page.waitForTimeout(300);
        await record(async () => {
          await page.waitForTimeout(600);
          await clickOn(page, page.locator("#importPlaylistBtn"), 900);
          // Tick a rekordbox playlist and a rekordbox folder (its box ticks
          // both its playlists), then every Mixxx crate with its group's
          // box, and import them together.
          const pick = (index) => page.locator("#playlistImportList input[data-group]").nth(index);
          await clickOn(page, pick(0), 700);
          await clickOn(page, page.locator("#playlistImportList input[data-folder-group]").first(), 700);
          const mixxxCrates = page.locator("#playlistImportList .playlist-import-column")
            .filter({ has: page.locator(".playlist-import-column-title", { hasText: "Mixxx" }) })
            .locator(".check-list-group", { hasText: "Crates" })
            .locator("input");
          await clickOn(page, mixxxCrates, 900);
          await page.waitForTimeout(500);
          await clickOn(page, page.locator("#playlistImportOkBtn"), 300);
          await page.locator("#playlistTracksBody .track-grid-row").first().waitFor();
          // The tracks rekordbox has other values for: take rekordbox's.
          await page.locator("#importConflictOverlay").waitFor();
          await page.waitForTimeout(2000);
          await clickOn(page, page.locator("#importConflictUseBtn"), 300);
          await moveTo(page, 820, 520, 20);
          await page.waitForTimeout(2200);
        }, { fullWindow: true });
      },
    },
    {
      // docs/PLAYLISTS_PLAYBACK.md: ticking tracks, "+ Add to" the active
      // playlist, then Add to… another playlist and a new one.
      name: "selection-toolbar",
      caption: "Selected tracks: + Add to the active playlist, or Add to… several, a new one too",
      editor: false,
      opts: {},
      async run(page, _wf, record) {
        const current = fixture.playlists.find((p) => p.current);
        await page.locator(`.nav-playlist-item[data-playlist-id="${current.id}"]`).click();
        await page.locator("#playlistTracksBody .track-grid-row").first().waitFor();
        await page.locator('.nav-item[data-view="library"]').click();
        await page.locator("#libraryTableBody .track-grid-row").first().waitFor();
        await page.mouse.move(820, 420);
        await page.waitForTimeout(300);
        const tick = (title) => page.locator("#libraryTableBody .track-grid-row", { hasText: title })
          .locator(".td-select input");
        const bar = page.locator('[data-selection-bar="library"]');
        const pick = (name) => page.locator("#addToList li", { hasText: name }).locator("input");
        await record(async () => {
          await page.waitForTimeout(600);
          for (const title of ["Low Orbit", "Frost Line", "Afterglow"]) await clickOn(page, tick(title), 350);
          await page.waitForTimeout(600);
          await clickOn(page, bar.locator('[data-selection-action="add"]'), 1400);
          await clickOn(page, bar.locator('[data-selection-action="add-to"]'), 1800);
          await clickOn(page, pick("House"), 700);
          await typeInto(page, page.locator("#addToNewName"), "Friday");
          await page.waitForTimeout(1100);
          await clickOn(page, page.locator("#addToApplyBtn"), 300);
          await page.locator("#statusText", { hasText: "Friday" }).waitFor();
          await moveTo(page, 820, 520, 20);
          await page.waitForTimeout(2200);
        }, { fullWindow: true });
      },
    },
    {
      // docs/PLAYLISTS_PLAYBACK.md: Edit order on the USB Playlists page -- a
      // playlist dragged into the UG folder, a track dragged, a column sort
      // made the order, then Save order. Opens House, Bass and Event 1 in
      // turn, so each playlist's own tracks show.
      name: "usb-playlist-order",
      caption: "Edit order on the USB: drag playlists into folders, drag tracks, or sort by a column, then Save order",
      editor: false,
      opts: {},
      viewport: WIDE_VIEWPORT,
      async run(page, _wf, record) {
        await connectUsbAndPickPlaylist(page, fixture);
        await openNav(page, "usb-playlists");
        // Start on House, so switching to Bass shows each USB playlist has
        // its own tracks.
        await openUsbListItem(page, { list: "#usbPlaylists", name: "House", heading: "#usbPlaylistHeading", body: "#usbPlaylistTracks" });
        await page.mouse.move(900, 300);
        await page.waitForTimeout(300);
        const playlistRow = (name) => page.locator("#usbPlaylists li", { hasText: name });
        const trackRows = page.locator("#usbPlaylistTracks .track-grid-row[data-track-id]");
        const openPlaylist = async (name) => {
          await clickOn(page, playlistRow(name).locator("button"), 300);
          await page.locator("#usbPlaylistHeading .track-list-heading-name", { hasText: name }).waitFor();
          await trackRows.first().waitFor();
          await page.waitForTimeout(1200);
        };
        await record(async () => {
          await page.waitForTimeout(1200);
          await clickOn(page, page.locator("#usbEditOrderBtn"), 1200);
          // The last playlist into the UG folder.
          const lastName = (await page.locator("#usbPlaylists li").last().locator(".playlist-label").textContent()).trim();
          const folderRow = page.locator('#usbPlaylists li[data-tree-kind="folder"]', { hasText: "UG" });
          await dragRow(page, playlistRow(lastName).locator("[data-usb-drag-handle]"), folderRow, "middle");
          await page.waitForTimeout(1200);
          // Bass's last track to the top.
          await openPlaylist("Bass");
          await dragRow(page, trackRows.last().locator("[data-playlist-track-drag-handle]"), trackRows.first(), "top");
          await page.waitForTimeout(1200);
          // A column sort is the new order too.
          await clickOn(page, page.locator('[data-body-id="usbPlaylistTracks"] [role="columnheader"][data-sort-key="bpm"]'), 1600);
          await clickOn(page, page.locator("#usbSaveOrderBtn"), 300);
          await page.locator("#statusText", { hasText: "Order saved to the USB" }).waitFor();
          await waitProgressHidden(page);
          await page.waitForTimeout(1000);
          // Another playlist, with tracks of its own.
          await openPlaylist("Event 1");
          await moveTo(page, 900, 300, 20);
          await page.waitForTimeout(2200);
        }, { fullWindow: true });
      },
    },
    {
      // docs/PLAYLISTS_PLAYBACK.md: the column editor -- columns hidden and
      // one moved in the Library, then the same layout on a USB playlist.
      name: "track-columns",
      caption: "Hide and reorder the columns: one layout for every track list",
      editor: false,
      opts: {},
      viewport: WIDE_VIEWPORT,
      async run(page, _wf, record) {
        await connectUsbAndPickPlaylist(page, fixture);
        await page.mouse.move(900, 300);
        await page.waitForTimeout(300);
        const item = (label) => page.locator("#trackColumnsList .track-columns-item", { hasText: label });
        await record(async () => {
          await page.waitForTimeout(700);
          await clickOn(page, page.locator("#panel-library [data-track-columns-button]"), 1200);
          await clickOn(page, item("Album").locator("input"), 900);
          await clickOn(page, item("Fmt").locator("input"), 900);
          // BPM to the top, before Year.
          await dragRow(page, item("BPM").locator("[data-track-column-drag-handle]"), item("Year"), "top");
          await page.waitForTimeout(1200);
          await clickOn(page, page.locator("#trackColumnsDoneBtn"), 1400);
          await openNav(page, "usb-playlists");
          await openUsbListItem(page, { list: "#usbPlaylists", name: "Bass", heading: "#usbPlaylistHeading", body: "#usbPlaylistTracks" });
          await moveTo(page, 900, 300, 20);
          await page.waitForTimeout(2400);
        }, { fullWindow: true });
      },
    },
    {
      // docs/USB_EXPORT.md: exporting a not-yet-exported playlist, with the
      // real export's progress messages.
      name: "export-playlist",
      caption: "Exporting a playlist to the USB: progress in the footer, then the export status",
      editor: false,
      opts: { unexported: ["pl-house"], exportMs: 3500, tauriRuntime: true },
      async run(page, _wf, record) {
        await connectUsbAndPickPlaylist(page, fixture);
        await page.locator('.nav-playlist-item[data-playlist-id="pl-house"]').click();
        await page.locator("#playlistTracksBody .track-grid-row").first().waitFor();
        await page.mouse.move(820, 420);
        await page.waitForTimeout(300);
        await record(async () => {
          await page.waitForTimeout(700);
          await clickOn(page, page.locator("#exportPlaylistBtn"), 300);
          await page.locator("#statusText", { hasText: "Export complete" }).waitFor({ timeout: 20000 });
          await moveTo(page, 820, 420, 20);
          await page.waitForTimeout(2500);
        }, { fullWindow: true });
      },
    },
  ];
}

async function openNav(page, view) {
  await page.locator(`.nav-item[data-view="${view}"]`).click();
  await page.waitForTimeout(300);
}

// Opens the USB view's Health & Diagnostics card.
async function openHealthCard(page) {
  await openNav(page, "usb");
  await page.locator("#usbHealthCard").evaluate((card) => { card.open = true; });
  await page.locator("#diagSections > *").first().waitFor();
}

// Shows a USB side list's item `name`. The list loads when its page opens, which
// also opens its first item, so wait for this item's heading and finished rows.
// Fails if the track table scrolls sideways: the shot needs a wider window.
async function openUsbListItem(page, { list, name, heading, body }) {
  await page.locator(`${list} li`, { hasText: name }).locator("button").click();
  await page.locator(`${heading} .track-list-heading-name`, { hasText: name }).waitFor();
  await page.locator(`${body}:not([aria-busy="true"]) .track-grid-row`).first().waitFor();
  await waitProgressHidden(page);
  const overflow = await page.locator(body).evaluate((el) => {
    const wrap = el.closest(".table-wrap");
    return wrap.scrollWidth - wrap.clientWidth;
  });
  if (overflow > 0) throw new Error(`${body}: track table overflows by ${overflow}px`);
}

// The progress footer lingers a moment after a job: wait it out.
async function waitProgressHidden(page) {
  await page.waitForFunction(() => !document.querySelector("#progressFooter")?.classList.contains("active"));
}

async function center(locator) {
  const b = await locator.boundingBox();
  return [b.x + b.width / 2, b.y + b.height / 2];
}

// --- 4. Screenshots ---

// Made-up backups for the Backups panel, newest first: the latest on the USB,
// older ones kept on this computer, each PDB + eDB with the reason it was taken.
const BACKUPS = [
  ["2026-09-26_18-04-12", "usb", "Before export (additive)", 4],
  ["2026-09-26_17-52-40", "cache", "Before repair", 4],
  ["2026-09-25_21-13-05", "cache", "Before menu update", 3],
  ["2026-09-25_20-47-31", "cache", "Before export (mirror)", 3],
  ["2026-09-19_22-30-18", "cache", "Before restore", 2],
  ["2026-09-19_22-02-56", "cache", "Before export (additive)", 2],
].map(([timestamp, location, reason, playlistCount], i) => {
  const timeText = `${timestamp.slice(0, 10)} ${timestamp.slice(11).replaceAll("-", ":")}`;
  const pdb = 1_480_000 + playlistCount * 12_288;
  const edb = 1_020_000 + playlistCount * 8_192 - i * 4_096;
  return {
    timestamp,
    timeText,
    reasonText: reason,
    detailText: `${((pdb + edb) / 1024 ** 2).toFixed(1)} MB · ${location === "usb" ? "On USB" : "On this computer"} · ${playlistCount} playlists`,
    location,
    reason,
    playlistCount,
    sizeBytes: pdb + edb,
    files: [
      { stem: "export", filename: "export.pdb", sizeBytes: pdb },
      { stem: "exportLibrary", filename: "exportLibrary.db", sizeBytes: edb },
    ],
  };
});

function shots(fixture) {
  const bpm = fixture.detail.track.bpm;
  const firstBeat = fixture.detail.firstBeatMs ?? 0;
  const onBeat = (n) => Math.round(firstBeat + n * (60000 / bpm));

  // README hero: the Library with a USB connected, a playlist active, the
  // source folders grouped under the folder they lie in (one switched on as
  // the filter), an imported Mixxx library, and more tracks than fit (so it
  // scrolls). One row hovered, so its play button shows on the cover art.
  // Shot in both themes; the README picks the one matching the reader's.
  const hero = (name, theme) => ({
    name,
    caption: "The Library, with a USB connected and a playlist active",
    opts: { externalLibraries: { mixxx: [] }, theme },
    async run(page) {
      const row = page.locator("#libraryTableBody .track-grid-row").nth(1);
      await row.locator(".track-grid-cell", { hasText: "Low Orbit" }).hover();
      await page.waitForTimeout(400);
    },
  });

  return [
    hero("DJ-USB-Tkit", "dark"),
    hero("DJ-USB-Tkit-light", "light"),
    {
      // docs/USB_BACKUPS.md: the Backups panel, opened from the USB page.
      name: "backup-view",
      caption: "Backups of the USB's databases, on the USB and on this computer",
      opts: { backups: BACKUPS },
      async run(page) {
        await openNav(page, "usb");
        await page.locator("#usbBackupsBtn").click();
        await page.locator("#backupsList .event-log-row").first().waitFor();
        await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/USB_IMPORT.md: a USB playlist open, one row hovered.
      name: "usb-playlists",
      caption: "USB Playlists: the playlists on the USB, and the open playlist's tracks",
      opts: {},
      viewport: WIDE_VIEWPORT,
      async run(page) {
        await openNav(page, "usb-playlists");
        await openUsbListItem(page, { list: "#usbPlaylists", name: "Bass", heading: "#usbPlaylistHeading", body: "#usbPlaylistTracks" });
        await page.locator("#usbPlaylistTracks .track-grid-row").nth(1).locator(".track-grid-cell").nth(2).hover();
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/USB_IMPORT.md: a history session played on a player.
      name: "usb-history",
      caption: "USB History: the sessions played on the USB, and the open session's tracks",
      opts: {},
      viewport: WIDE_VIEWPORT,
      async run(page) {
        await openNav(page, "usb-history");
        await openUsbListItem(page, { list: "#historyList", name: "HISTORY 002", heading: "#historyHeading", body: "#historyTracks" });
        await page.mouse.move(WIDE_VIEWPORT.width - 2, WIDE_VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/USB_EXPORT.md: the Player Menu editor.
      name: "player-menu",
      caption: "Player Menu: the browse categories the players show for this USB",
      opts: {},
      async run(page) {
        await openNav(page, "usb-player-menu");
        await page.locator("#usbPlayerMenuCurrent .player-menu-item", { hasText: "KEY" }).click();
        await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/DIAGNOSTICS_REPAIRS.md: the check of the exported USB: ready to
      // play, and what Check files reads.
      name: "usb-diagnostics",
      caption: "Health & Diagnostics: a USB that's ready to play, and what Check files reads",
      opts: {},
      async run(page) {
        await openHealthCard(page);
        await waitProgressHidden(page);
        await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // The check of the damaged copy (see usb-check-files), scrolled to
      // Technical details, open: the checks grouped by area.
      name: "usb-diagnostics-details",
      caption: "Health & Diagnostics: the checks under Technical details, grouped by area",
      opts: { brokenUsb: true },
      async run(page) {
        await openHealthCard(page);
        await waitProgressHidden(page);
        await page.locator("#diagSections .diag-technical").evaluate((details) => { details.open = true; });
        // Scrolled to Technical details, with the end of the card above it.
        await page.locator("#diagSections .diag-technical").evaluate((details) => {
          const body = document.getElementById("usbPanelBody");
          body.scrollTop += details.getBoundingClientRect().top - body.getBoundingClientRect().top - 120;
        });
        await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/DIAGNOSTICS_REPAIRS.md: the check of a copy of that USB with
      // a renamed audio file, an emptied analysis file and a playlist entry
      // missing from the eDB, before Check files: what players show, Repair
      // USB, and what Check files reads.
      name: "usb-check-files",
      caption: "A damaged USB: what players show, Repair USB, and Check files for the audio and analysis files",
      opts: { brokenUsb: true },
      async run(page) {
        await openHealthCard(page);
        await waitProgressHidden(page);
        await page.locator("#diagSections .usb-health-check-files-btn").waitFor();
        await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/TRANSCODES.md: an app playlist read for a USB whose Audio
      // formats leave the lossless ones out. The FMT column shows what each
      // track goes on the USB as (its MP3 transcode, an MP3 export makes
      // first, or its own MP3), the title row what the export converts, and
      // a converted track's tooltip its source.
      name: "transcode-playlist",
      caption: "An app playlist for a USB that takes only MP3 and AAC: what each track goes on it as",
      opts: { audioFormats: true },
      async run(page) {
        await page.locator('.nav-playlist-item[data-playlist-id="pl-warmup"]').click();
        await page.locator("#playlistFormatWarning:not(.hidden)").waitFor();
        const badge = page
          .locator("#playlistTracksBody .track-grid-row", { hasText: "Aurora Loop" })
          .locator(".format-badge");
        await badge.hover();
        await page.locator(".app-tooltip--visible").waitFor();
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/USB_EXPORT.md: the Export playlists page, a row per state (on
      // the USB and up to date, changed since, not on the USB, no tracks),
      // with "New and changed" chosen.
      name: "export-playlists",
      caption: "Export playlists: every playlist, what exporting it would copy, and whether the USB has it",
      opts: { audioFormats: true, batchExport: true },
      viewport: WIDE_VIEWPORT,
      async run(page) {
        await page.locator("#exportPlaylistsBtn").click();
        await page.locator("#exportPlaylistsList .export-playlists-row").first().waitFor();
        await page.locator("#exportPlaylistsSelectChangedBtn").click();
        await page.locator("#exportPlaylistsSpace:not(.hidden)").waitFor();
        await page.mouse.move(WIDE_VIEWPORT.width - 2, WIDE_VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // README / docs/USB_EXPORT.md: the Settings drawer, over the Library as
      // the README hero shows it. The key from Essentia, the BPM from Stratum:
      // the two engines are chosen apart.
      name: "settings",
      caption: "Settings: theme, analysis engines, export sync mode and backups",
      opts: {
        tauriRuntime: true,
        externalLibraries: { mixxx: [] },
        settings: { ui_key_engine_v1: "essentia" },
        essentiaInstalled: true,
      },
      async run(page) {
        await page.locator("#settingsBtn").click();
        await page.mouse.move(VIEWPORT.width / 3, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
    {
      // docs/CUE_EDITOR.md: a start marker off the first beat, one hot cue,
      // paused mid-intro, the hot cue selected.
      name: "cue-editor",
      caption: "The cue editor: a start marker, a hot cue and the beat grid",
      opts: {
        cues: [
          { positionMs: onBeat(3), playbackStart: true },
          { positionMs: onBeat(16), colorId: 5, name: "Drop" },
        ],
      },
      async run(page) {
        const wf = await openEditor(page);
        await zoomToIntro(page, wf, { ticks: 10 });
        await panToStart(page, wf);
        const playPause = page.locator("#trackDetailPlayPause");
        await playPause.click();
        await page.waitForTimeout(1500);
        await playPause.click();
        await page.locator("#statusText", { hasText: "Paused" }).waitFor();
        await page.locator("#trackDetailCueList .cue-row:not(.is-playback-start) .cue-row-pos").click();
        await page.mouse.move(VIEWPORT.width - 2, VIEWPORT.height - 2);
        await page.waitForTimeout(500);
      },
    },
  ];
}

// --- main ---

const work = mkdtempSync(join(tmpdir(), "doc-media-"));
let server = null;
let browser = null;
try {
  const fixture = buildFixture(work);
  run("node", ["scripts/build.mjs"], { cwd: uiDir });
  server = spawn("node", ["tests/e2e/static-server.mjs"], { cwd: uiDir, stdio: "ignore" });
  for (let i = 0; i < 50; i += 1) {
    if (await fetch(BASE_URL).then(() => true, () => false)) break;
    await new Promise((r) => setTimeout(r, 100));
  }
  // Headless Chromium hides scrollbars by default; the shots should show the
  // app's own (e.g. a Library with more tracks than fit).
  browser = await chromium.launch({ ignoreDefaultArgs: ["--hide-scrollbars"] });
  const only = process.argv.slice(2);
  const wanted = (name) => !only.length || only.includes(name);
  for (const scene of scenes(fixture)) {
    if (!wanted(scene.name)) continue;
    const view = { sourcesOpen: false, viewport: scene.viewport ?? VIEWPORT };
    const { ctx, page, wf } = scene.editor === false
      ? await openApp(browser, fixture, scene.opts, view)
      : await openSession(browser, fixture, scene.opts, view);
    const framesDir = join(work, `frames-${scene.name}`);
    let captured = null;
    await scene.run(page, wf, async (body, captureOpts) => {
      captured = await capture(page, framesDir, body, captureOpts);
    });
    await ctx.close();
    const footer = await renderFooter(browser, scene.caption, ANIM_WIDTH, join(work, `footer-${scene.name}.png`));
    encodeWebp(captured, framesDir, footer, join(outDir, `${scene.name}.webp`));
  }
  for (const shot of shots(fixture)) {
    if (!wanted(shot.name)) continue;
    const viewport = shot.viewport ?? VIEWPORT;
    const { ctx, page } = await openApp(browser, fixture, shot.opts, { viewport });
    await connectUsbAndPickPlaylist(page, fixture);
    await shot.run(page);
    const raw = join(work, `${shot.name}.png`);
    await page.screenshot({ path: raw });
    await ctx.close();
    const out = join(outDir, `${shot.name}.png`);
    const footer = await renderFooter(browser, shot.caption, viewport.width, join(work, `footer-${shot.name}.png`), shot.opts?.theme);
    addFooter(raw, footer, out);
    console.log(`wrote ${relative(repoDir, out)}`);
  }
} finally {
  await browser?.close();
  server?.kill();
  rmSync(work, { recursive: true, force: true });
}
