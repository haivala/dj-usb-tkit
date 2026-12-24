// Records the docs media in docs/assets/ -- the animations (WebP) and the
// screenshots (PNG) the docs and the README use -- from the real app.
//
//   npm run docs:media                        (from vanilla-ui/)
//   npm run docs:media -- cue-editor backup-view   (only those)
//
// Needs cargo, ffmpeg, Xvfb, bwrap, xdotool and libfaketime (see
// app_session.mjs).
//
// 1. Synthesises the made-up 15-track library (demo_library.mjs) in a demo
//    home, which the app and the demo-data bin see as /home/dj, beside a demo
//    USB they see as /run/media/dj/Chiphead.
// 2. Builds the demo's data with the real backend (`doc_media_demo` bin, in
//    the sandbox): the library scanned and analyzed, its playlists, a Mixxx
//    library imported, and the USB used over two weeks -- exports, sessions
//    played on a player, a Player Menu edit and a repair, each at its own
//    fixed time (TIMELINE), so the dates the media show (backups, history,
//    "last exported") are the same on every recording. Then a damaged copy
//    of the USB, for the repair shots.
// 3. For each scene: a fresh copy of the demo home and USB, the app started
//    on Xvfb at a fixed time (app_session.mjs), the scene's own state set up
//    through the app's commands or the UI, then driven with real input while
//    the display is recorded, or shot.
// 4. Crops each recording and encodes it, and each screenshot, with its
//    footer (media_encode.mjs).
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { setTimeout as sleep } from "node:timers/promises";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { EDITOR_TITLE, FOLDERS, SHOWN_ROOT, run, writeDemoLibrary } from "./demo_library.mjs";
import { encodeAnimation, encodeScreenshot } from "./media_encode.mjs";
import { SANDBOX_HOME, USB_ROOT, runInSandbox, startAppSession, writeSandboxHome } from "./app_session.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = resolve(here, "../..");
const repoDir = resolve(uiDir, "..");
const outDir = join(repoDir, "docs/assets");
const DEMO_BIN = join(repoDir, "target/release/doc_media_demo");
const DATA_DIR = `${SANDBOX_HOME}/.local/share/art.chiph.djusbtkit`;
const VIEWPORT = { width: 1280, height: 840 };
// For the USB views: their side list, the sidebar and the track table side by
// side, with no horizontal scrollbar on the table.
const WIDE_VIEWPORT = { ...VIEWPORT, width: 1500 };
// On screen once the app has loaded the library.
const READY = "#libraryTableBody .track-grid-row";
// Margin around a cropped animation, in window pixels.
const CROP_PAD = 20;
const J = JSON.stringify;

// --- 1.-2. The demo ---

const USB_NAME = "Chiphead";
// Where Convert… puts its files.
const TRANSCODES = `${SANDBOX_HOME}/Music/Transcodes`;
const MIXXX_DB = `${SANDBOX_HOME}/.mixxx/mixxxdb.sqlite`;
// The rekordbox library (under Wine), kept aside: only the import scene puts
// it where the app finds it (`REKORDBOX_PREFIX`), so the other media show no
// rekordbox library.
const REKORDBOX_KEPT = `.demo/rekordbox-master.db`;
const REKORDBOX_PREFIX = ".wine";
const REKORDBOX_DB = `${REKORDBOX_PREFIX}/drive_c/users/dj/AppData/Roaming/Pioneer/rekordbox/master.db`;
// The damaged copy of the USB, made in the demo home and moved out of it.
const BROKEN_USB_KEPT = ".demo/usb-broken";
// The time the app runs at: the morning after the last change to the USB.
const APP_CLOCK = "2026-09-27 10:04:00";

// The library's playlists, in the order made: the sidebar lists the newest
// first. A playlist in `folder` is in that library folder (a folder's
// playlists go in at its top: the later one first). Warmup is never
// exported: read for a USB that takes no FLAC, it shows what export would put
// there (docs/TRANSCODES.md).
const PLAYLISTS = [
  { name: "Event 1", titles: ["Afterglow", "White Nights", "Last Ferry", "Pier Lights"] },
  { name: "Bass", folder: "UG", titles: ["Low Orbit", "Northbound", "Sauna Talk", "Driftwood", EDITOR_TITLE] },
  { name: "House", titles: ["Frost Line", "Afterglow", "Pier Lights"] },
  { name: "Warmup", folder: "UG", titles: ["Aurora Loop", "Ice Road", "Midnight Sun", "Snowblind", "Low Orbit"] },
  { name: "Playlist 1", titles: [] },
];
// The playlist the shots have open ("a playlist active").
const CURRENT_PLAYLIST = "Bass";
// Two of Warmup's FLACs have an MP3 from Convert… already; the other two
// export would convert.
const CONVERTED = ["Ice Road", "Snowblind"];
// The USB's Audio formats for the transcode shots: only MP3 and AAC, as for
// older players.
const UNTICKED_FORMATS = ["flac", "alac", "aiff", "wav"];
// Sessions played on the USB, on an older player (it writes the PDB only).
const SESSIONS = [
  ["White Nights", "Pier Lights", "Last Ferry"],
  ["Northbound", "Low Orbit", "Sauna Talk", "Frost Line", "Afterglow", "Driftwood"],
];

const usbOp = (op, more = {}) => ({ op, usbRoot: USB_ROOT, ...more });
// What happened when (local time), oldest first. Each export, the Player Menu
// edit and the repair back the USB's databases up first: the Backups panel
// lists them, the newest on the USB. After a player wrote to it, the USB is
// connected again first, as the app reads what the player changed then.
const TIMELINE = [
  ["2026-09-12 20:15:00", [
    { op: "addSources", paths: [SHOWN_ROOT, ...FOLDERS.map((f) => `${SHOWN_ROOT}/${f}`)] },
    { op: "analyze" },
    // The library's folder is grouped with its subfolders; only Syyskuu is
    // switched on, so the Library shows the "Filtered" badge.
    { op: "sourceEnabled", path: SHOWN_ROOT, enabled: false },
    { op: "sourceEnabled", path: `${SHOWN_ROOT}/${FOLDERS[1]}`, enabled: false },
    // Low Orbit and Frost Line stay unrated: the rate-and-colour scene rates them.
    {
      op: "trackEdits",
      tracks: {
        [EDITOR_TITLE]: { rating: 4, colorId: 6, cueBeats: [32, 96, 192, 256] },
        "Sauna Talk": { rating: 4, colorId: 3 },
        "Pier Lights": { rating: 3 },
        "White Nights": { rating: 5, colorId: 2 },
        "Driftwood": { rating: 2 },
        "Last Ferry": { rating: 5, colorId: 8, cueBeats: [64, 128] },
        "Northbound": { rating: 3, colorId: 5 },
        "Afterglow": { rating: 5, colorId: 2 },
        "Aurora Loop": { rating: 4, colorId: 6, cueBeats: [32] },
      },
    },
    { op: "convert", folder: TRANSCODES, titles: CONVERTED },
    ...PLAYLISTS.map(({ name, folder, titles }) => ({ op: "playlist", name, folder, titles })),
    // A Mixxx library, imported and switched off.
    {
      op: "mixxxDb",
      path: MIXXX_DB,
      playlists: [{ name: "Late Night", titles: ["Afterglow", "Last Ferry"] }],
      setLogs: [{ name: "2026-09-05", titles: ["Sauna Talk", "Driftwood"] }],
      crates: [
        { name: "Peak Time", titles: ["White Nights", "Last Ferry", "Pier Lights"] },
        { name: "Sunrise", titles: ["Northbound", "Frost Line"] },
      ],
    },
    { op: "scanMixxx", path: MIXXX_DB },
    { op: "externalEnabled", library: "mixxx", enabled: false },
    // rekordbox has other cues and BPM for Low Orbit and another key for
    // Pier Lights: importing them asks which to keep.
    {
      op: "rekordboxDb",
      path: `${SANDBOX_HOME}/${REKORDBOX_KEPT}`,
      drive: "Z:",
      playlists: [{ name: "Friday Set", titles: ["Low Orbit", "Sauna Talk", "Pier Lights", "White Nights", "Afterglow"] }],
      folders: [{
        name: "Sets",
        playlists: [
          { name: "Opening", titles: ["Northbound", "Driftwood", "Frost Line"] },
          { name: "Closing", titles: ["Last Ferry", "Afterglow"] },
        ],
      }],
      history: [{ name: "HISTORY 2026-09-05", date: "2026-09-05", titles: ["Frost Line", "Last Ferry"] }],
      differ: {
        "Low Orbit": { bpm: 125, cues: [7742, 38710] },
        "Pier Lights": { key: "Fm" },
      },
    },
    { op: "setting", key: "ui_help_seen_v1", value: "1" },
    { op: "setting", key: "ui_theme_v1", value: "dark" },
    { op: "setting", key: "ui_accent_hue_v1", value: "270" },
    { op: "setting", key: "ui_cue_start_on_first_beat_v1", value: "0" },
    { op: "setting", key: "ui_cue_quantize_v1", value: "1" },
  ]],
  ["2026-09-19 21:40:12", [usbOp("initUsb", { name: USB_NAME }), usbOp("export", { playlist: "Event 1" })]],
  ["2026-09-19 23:58:00", [usbOp("playerHistory", { titles: SESSIONS[0] })]],
  ["2026-09-25 20:47:20", [usbOp("connect")]],
  ["2026-09-25 20:47:31", [usbOp("export", { playlist: "Bass" })]],
  ["2026-09-25 21:02:05", [usbOp("export", { playlist: "House" })]],
  ["2026-09-25 21:13:05", [usbOp("playerMenu", { action: "add", name: "RATING" })]],
  ["2026-09-26 23:41:00", [usbOp("playerHistory", { titles: SESSIONS[1] })]],
  ["2026-09-27 09:52:30", [usbOp("connect")]],
  ["2026-09-27 09:52:40", [
    usbOp("repair"),
    usbOp("connect"),
    { op: "breakCopy", from: USB_ROOT, to: `${SANDBOX_HOME}/${BROKEN_USB_KEPT}` },
  ]],
];

/// The demo, built once: `{ home, usb, brokenUsb }` on the host.
function buildDemo(work) {
  const demo = join(work, "demo");
  const home = join(demo, "home");
  const usb = join(demo, "usb");
  mkdirSync(usb, { recursive: true });
  writeSandboxHome(home);
  const library = join(home, relative(SANDBOX_HOME, SHOWN_ROOT));
  writeDemoLibrary(library);
  for (const folder of FOLDERS) mkdirSync(join(library, folder), { recursive: true });
  TIMELINE.forEach(([clock, ops], i) => {
    const opsFile = join(home, `.demo/ops-${i}.json`);
    mkdirSync(dirname(opsFile), { recursive: true });
    writeFileSync(opsFile, J(ops));
    runInSandbox({ home, usb, clock }, DEMO_BIN, [DATA_DIR, `${SANDBOX_HOME}/${relative(home, opsFile)}`]);
  });
  const brokenUsb = join(demo, "usb-broken");
  renameSync(join(home, BROKEN_USB_KEPT), brokenUsb);
  return { home, usb, brokenUsb };
}

/// Starts the app once on the demo, as its user has before: what a first
/// start does (e.g. upgrading analysis data) is done before any scene.
async function warmUp(demo, work) {
  const s = await startAppSession({ home: demo.home, usb: demo.usb, clock: APP_CLOCK, work, ready: READY });
  await sleep(2000);
  await s.stop();
}

/// A fresh copy of the demo for one scene: `{ home, usb }` (the damaged USB
/// with `broken`).
function freshDemo(demo, work, { broken = false } = {}) {
  const fresh = join(work, "run");
  rmSync(fresh, { recursive: true, force: true });
  mkdirSync(fresh);
  execFileSync("cp", ["-a", demo.home, join(fresh, "home")]);
  execFileSync("cp", ["-a", broken ? demo.brokenUsb : demo.usb, join(fresh, "usb")]);
  return { home: join(fresh, "home"), usb: join(fresh, "usb") };
}

/// The rekordbox library where the app finds it, its files on Wine's Z:
/// drive (the Linux root).
function placeRekordboxLibrary(home) {
  const db = join(home, REKORDBOX_DB);
  mkdirSync(dirname(db), { recursive: true });
  copyFileSync(join(home, REKORDBOX_KEPT), db);
  mkdirSync(join(home, REKORDBOX_PREFIX, "dosdevices"), { recursive: true });
  symlinkSync("/", join(home, REKORDBOX_PREFIX, "dosdevices/z:"));
}

// --- Finding and clicking ---

/// The box of the `nth` (negative: from the end) `selector` whose text has
/// `text`, or of `inner` inside it; waits until there is one.
function boxOf(s, selector, { text = null, inner = null, nth = 0 } = {}) {
  return s.waitUntil(`(() => {
    const hits = [...document.querySelectorAll(${J(selector)})]
      .filter((el) => ${J(text)} === null || el.textContent.includes(${J(text)}));
    let el = hits.at(${nth});
    if (el && ${J(inner)}) el = el.querySelector(${J(inner)});
    if (!el || !el.getClientRects().length) return null;
    const r = el.getBoundingClientRect();
    return r.width || r.height ? { x: r.x, y: r.y, width: r.width, height: r.height } : null;
  })()`, `${selector} ${text ?? ""} ${inner ?? ""}`);
}

/// Clicks what boxOf finds, at once and shown or not (setting a scene up,
/// not recorded; e.g. a recent-USB button in its closed menu).
async function clickNow(s, selector, { text = null, inner = null, nth = 0 } = {}) {
  await s.waitUntil(`(() => {
    const hits = [...document.querySelectorAll(${J(selector)})]
      .filter((el) => ${J(text)} === null || el.textContent.includes(${J(text)}));
    let el = hits.at(${nth});
    if (el && ${J(inner)}) el = el.querySelector(${J(inner)});
    el?.click();
    return !!el;
  })()`, `${selector} ${text ?? ""} ${inner ?? ""}`);
  await sleep(300);
}

const restPointer = (s) => s.moveTo(s.size.width - 1, s.size.height - 1, 1);

async function openNav(s, view) {
  await clickNow(s, `.nav-item[data-view="${view}"]`);
}

const playlistNav = (name) => ({ selector: ".nav-playlist-item", text: name });

async function openPlaylist(s, name) {
  const { selector, text } = playlistNav(name);
  await clickNow(s, selector, { text });
  await s.waitFor("#playlistTracksBody .track-grid-row");
}

// The app connects a USB from the picker or a recent-USB button, and has no
// stored "current playlist": click both, as a user would, then go back to
// the Library.
async function connectUsbAndPickPlaylist(s) {
  await clickNow(s, "[data-usb-recent-path]");
  await s.waitForText("#usbNameBadgeLabel", USB_NAME);
  await s.waitForText("#statusText", "Diagnostics complete", 60000);
  await openPlaylist(s, CURRENT_PLAYLIST);
  await openNav(s, "library");
  await s.waitFor(READY);
  await sleep(600);
}

// Opens the USB view's Health & Diagnostics card.
async function openHealthCard(s) {
  await openNav(s, "usb");
  await s.evaluate(`(document.querySelector("#usbHealthCard").open = true)`);
  await s.waitFor("#diagSections > *");
}

// The progress footer lingers a moment after a job: wait it out.
const waitProgressHidden = (s) =>
  s.waitUntil(`!document.querySelector("#progressFooter")?.classList.contains("active")`, "the progress footer", 60000);

// Shows a USB side list's item `name`. The list loads when its page opens, which
// also opens its first item, so wait for this item's heading and finished rows.
// Fails if the track table scrolls sideways: the shot needs a wider window.
async function openUsbListItem(s, { list, name, heading, body }) {
  await clickNow(s, `${list} li`, { text: name, inner: "button" });
  await s.waitForText(`${heading} .track-list-heading-name`, name);
  await s.waitFor(`${body}:not([aria-busy="true"]) .track-grid-row`);
  await waitProgressHidden(s);
  const overflow = await s.evaluate(`(() => {
    const wrap = document.querySelector(${J(body)}).closest(".table-wrap");
    return wrap.scrollWidth - wrap.clientWidth;
  })()`);
  if (overflow > 0) throw new Error(`${body}: track table overflows by ${overflow}px`);
}

// The USB's Audio formats with only MP3 and AAC ticked (selecting the USB
// reads them).
async function untickLosslessFormats(s) {
  const { audioFormats: { formats } } = await s.invoke("select_usb", { path: USB_ROOT });
  await s.invoke("set_usb_audio_formats", {
    usbRoot: USB_ROOT,
    formats: formats.map(({ format }) => ({ format, allowed: !UNTICKED_FORMATS.includes(format) })),
  });
}

async function trackId(s, title) {
  const { items } = await s.invoke("browse_source_files", { query: title, offset: 0, limit: 10 });
  return items.find((t) => t.title === title).id;
}

async function playlistId(s, name) {
  const { playlists } = await s.invoke("list_playlists");
  return playlists.find((p) => p.name === name).id;
}

// Closes the Library's Sources accordion, which the app opens once its start is done.
async function closeSources(s) {
  await s.waitUntil(`!document.querySelector("#sourceBar.collapsed")`, "the Sources accordion to open");
  await clickNow(s, "#sourceFilterHeader");
  await s.waitUntil(`!!document.querySelector("#sourceBar.collapsed")`, "the Sources accordion to close");
}

// The Library with the Rating and Colour columns in place of Album and Fmt.
async function showRatingAndColour(s) {
  await s.invoke("set_track_columns", {
    layout: {
      order: ["album", "genre", "year", "bpm", "key", "rating", "color", "length", "format"],
      hidden: ["album", "genre", "format"],
    },
  });
  await s.reload();
}

// --- Real input ---

async function typeInto(s, selector, text) {
  await s.clickOn(selector, 150);
  s.key("ctrl+a");
  s.type(text);
  await sleep(200);
  s.key("Return");
  await s.evaluate("(document.activeElement?.blur(), true)");
}

// Drags a row by its `handle` (a box) onto `target`'s (a box) top, middle or
// bottom (`at`): before it, inside it (a folder) or after it. Slowly enough
// for the animation (the rows move as it goes).
async function dragRow(s, handle, target, at) {
  const [x0, y0] = s.center(handle);
  s.moveTo(x0, y0, 20);
  await sleep(250);
  const y1 = target.y + target.height * { top: 0.15, middle: 0.5, bottom: 0.85 }[at];
  await s.dragTo(x0, y1, { steps: 34, stepMs: 25, hold: 300 });
}

// --- The cue editor ---

async function openEditor(s) {
  await s.clickOn(await boxOf(s, "#libraryTableBody .track-grid-row", {
    text: EDITOR_TITLE, inner: '.waveform-cell [data-action="edit-track-detail"]',
  }));
  await s.waitFor("#trackDetailView");
  await sleep(400);
  return s.waitFor("#trackDetailWaveform");
}

/// The view's span in seconds, from the zoom range ("0:00–0:15").
async function viewSpanSeconds(s) {
  const text = await s.evaluate(`document.querySelector("#trackDetailZoomRange")?.textContent || ""`);
  const [from, to] = text.split("–").map((t) => t.split(":").reduce((m, sec) => m * 60 + Number(sec), 0));
  return Number.isFinite(from) && Number.isFinite(to) ? to - from : Infinity;
}

/// Scroll-zooms in at the waveform's left edge until it shows 15 s (0:00–0:15).
async function zoomToIntro(s, wf, { tickDelay = 20 } = {}) {
  s.moveTo(wf.x + 4, wf.y + wf.height / 2, tickDelay > 30 ? 25 : 1);
  for (let i = 0; i < 40 && (await viewSpanSeconds(s)) > 15; i += 1) {
    await s.wheel(-1, tickDelay);
  }
}

/// Drags the view back to 0:00 (zooming around the left edge drifts a
/// fraction of a second in).
async function panToStart(s, wf) {
  const y = wf.y + wf.height * 0.8;
  s.moveTo(wf.x + wf.width / 2, y);
  await s.dragTo(wf.x + wf.width / 2 + 120, y, { steps: 8, stepMs: 12, hold: 0 });
  await sleep(300);
}

/// Opens the editor showing the track's first 15 s, from 0:00; returns the waveform's box.
async function openEditorAtIntro(s) {
  const wf = await openEditor(s);
  await zoomToIntro(s, wf);
  await panToStart(s, wf);
  return wf;
}

/// Pixels per beat on screen now, from two neighbouring beat-grid lines.
const beatPx = (s) => s.evaluate(`(() => {
  const xs = [...document.querySelectorAll("#trackDetailBeatgrid .beatgrid-line")]
    .map((line) => line.getBoundingClientRect().x).sort((a, b) => a - b);
  return Math.min(...xs.slice(1).map((x, i) => x - xs[i]).filter((gap) => gap > 1));
})()`);

/// Drags the `nth` `marker` (a selector) by `dx` pixels; with `shift`, Shift
/// is held (and shown) through the drag.
async function dragMarker(s, marker, dx, { nth = 0, shift = false, steps = 60, stepMs = 28 } = {}) {
  const [x0, y] = s.center(await s.waitFor(marker, nth));
  s.moveTo(x0, y, 20);
  await sleep(250);
  if (shift) {
    const list = await s.waitFor("#trackDetailCueList");
    s.keyDown("shift");
    await s.showKey("⇧ Shift", list.x + list.width / 2, list.y - 30);
    await sleep(350);
  }
  await s.dragTo(x0 + dx, y, { steps, stepMs });
  if (shift) {
    await sleep(250);
    s.keyUp("shift");
    await s.showKey(null);
  }
}

const HOT_MARKER = "#trackDetailCueMarkers .cue-marker:not(.is-playback-start)";

/// The editor track's analysed grid, and the beat `n` on it.
async function editorGrid(s) {
  const id = await trackId(s, EDITOR_TITLE);
  const detail = await s.invoke("get_track_detail", { trackId: id });
  const grid = { id, bpm: detail.track.bpm, firstBeatMs: detail.firstBeatMs ?? 0 };
  return { ...grid, onBeat: (n) => Math.round(grid.firstBeatMs + (n * 60000) / grid.bpm) };
}

/// Saves the editor track's beat grid and cues, as the editor's Save does.
async function saveEditorTrack(s, grid, edits) {
  await s.invoke("save_track_analysis_edits", { trackId: grid.id, bpm: grid.bpm, firstBeatMs: grid.firstBeatMs, ...edits });
  await s.reload();
  // Before a row is clicked: opening, it moves the rows down.
  await closeSources(s);
}

// --- 3. Scenes ---

// Each animation: `setup` (optional) gets the app ready before recording,
// `run` records with `record(body)`. `crop: "editor"` crops to the cue
// editor (at its widest), else the whole window. `size`, `broken` (the
// damaged USB) and `prepare` (the demo home before the app starts) as for
// the screenshots.
const SCENES = [
  {
    // docs/CUE_EDITOR.md: BPM and first beat off, then fixed by typing: the
    // grid follows.
    name: "cue-editor-beatgrid",
    caption: "Typing the BPM and first beat: the beat grid follows",
    crop: "editor",
    async run(s, record) {
      const grid = await editorGrid(s);
      await saveEditorTrack(s, grid, { bpm: grid.bpm - 2, firstBeatMs: grid.firstBeatMs + 215, cues: [] });
      const wf = await openEditor(s);
      s.moveTo(wf.x + wf.width * 0.85, wf.y + wf.height * 0.3);
      await record(async () => {
        await zoomToIntro(s, wf, { tickDelay: 45 });
        await sleep(1300);
        await typeInto(s, "#trackDetailBpm", String(grid.bpm));
        await sleep(1500);
        await typeInto(s, "#trackDetailFirstBeatMs", String(grid.firstBeatMs));
        await sleep(1500);
        await s.clickOn("#trackDetailFirstBeatPlus", 1100);
        await s.clickOn("#trackDetailFirstBeatMinus", 900);
        s.moveTo(wf.x + wf.width * 0.6, wf.y + wf.height * 0.55, 20);
        await sleep(1500);
      });
    },
  },
  {
    // Cue A dragged with Quantize on (hops beat to beat), cue B with Shift (free).
    name: "cue-editor-drag-cues",
    caption: "Dragging cues: A snaps beat to beat with Q on, B moves freely with Shift",
    crop: "editor",
    async run(s, record) {
      const grid = await editorGrid(s);
      await saveEditorTrack(s, grid, {
        cues: [
          { positionMs: grid.onBeat(8), colorId: 5, name: "Intro" },
          { positionMs: grid.onBeat(20), colorId: 1, name: "Build" },
        ],
      });
      const wf = await openEditorAtIntro(s);
      s.moveTo(wf.x + wf.width * 0.85, wf.y + wf.height * 0.3);
      await sleep(500);
      const px = await beatPx(s);
      await record(async () => {
        await dragMarker(s, HOT_MARKER, px * 5.6, { steps: 77 });
        await sleep(900);
        await dragMarker(s, HOT_MARKER, -px * 3.6, { nth: 1, shift: true, steps: 75 });
        await sleep(900);
        s.moveTo(wf.x + wf.width * 0.85, wf.y + wf.height * 0.3, 20);
        await sleep(1400);
      });
    },
  },
  {
    // "First beat" adds the start marker; dragging it makes it a "Start marker".
    name: "cue-editor-playback-start",
    caption: "First beat adds the start marker; dragging it makes it a Start marker",
    crop: "editor",
    async run(s, record) {
      const grid = await editorGrid(s);
      await saveEditorTrack(s, grid, {
        cues: [
          { positionMs: grid.onBeat(12), colorId: 5, name: "Drop in" },
          { positionMs: grid.onBeat(24), colorId: 1, name: "Build" },
        ],
      });
      const wf = await openEditorAtIntro(s);
      s.moveTo(wf.x + wf.width * 0.85, wf.y + wf.height * 0.3);
      await sleep(500);
      const px = await beatPx(s);
      await record(async () => {
        await sleep(500);
        await s.clickOn("#trackDetailStartFirstBeat", 1600);
        await dragMarker(s, "#trackDetailCueMarkers .cue-marker.is-playback-start", px * 4);
        await sleep(700);
        s.moveTo(wf.x + wf.width * 0.8, wf.y + wf.height * 0.3, 20);
        await sleep(1500);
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
    prepare: placeRekordboxLibrary,
    async run(s, record) {
      s.moveTo(820, 420, 1);
      await sleep(300);
      await record(async () => {
        await sleep(600);
        await s.clickOn("#importPlaylistBtn", 900);
        await s.clickOn(await boxOf(s, "#playlistImportList input[data-group]"), 700);
        await s.clickOn(await boxOf(s, "#playlistImportList input[data-folder-group]"), 700);
        await s.clickOn(await s.waitUntil(`(() => {
          const column = [...document.querySelectorAll("#playlistImportList .playlist-import-column")]
            .find((c) => c.querySelector(".playlist-import-column-title")?.textContent.includes("Mixxx"));
          const group = [...(column?.querySelectorAll(".check-list-group") || [])]
            .find((g) => g.textContent.includes("Crates"));
          const r = group?.querySelector("input")?.getBoundingClientRect();
          return r?.width ? { x: r.x, y: r.y, width: r.width, height: r.height } : null;
        })()`, "Mixxx's Crates box"), 900);
        await sleep(500);
        await s.clickOn("#playlistImportOkBtn", 300);
        await s.waitFor("#playlistTracksBody .track-grid-row", 0, 60000);
        // The tracks rekordbox has other values for: take rekordbox's.
        await s.waitFor("#importConflictOverlay");
        await sleep(2000);
        await s.clickOn("#importConflictUseBtn", 300);
        s.moveTo(820, 520, 20);
        await sleep(2200);
      });
    },
  },
  {
    // docs/PLAYLISTS_PLAYBACK.md: ticking tracks, "+ Add to" the active
    // playlist, then Add to… another playlist and a new one.
    name: "selection-toolbar",
    caption: "Selected tracks: + Add to the active playlist, or Add to… several, a new one too",
    async run(s, record) {
      await openPlaylist(s, CURRENT_PLAYLIST);
      await openNav(s, "library");
      await s.waitFor(READY);
      s.moveTo(820, 420, 1);
      await sleep(300);
      const tick = (title) => boxOf(s, "#libraryTableBody .track-grid-row", { text: title, inner: ".td-select input" });
      const bar = '[data-selection-bar="library"]';
      await record(async () => {
        await sleep(600);
        for (const title of ["Low Orbit", "Frost Line", "Afterglow"]) await s.clickOn(await tick(title), 350);
        await sleep(600);
        await s.clickOn(`${bar} [data-selection-action="add"]`, 1400);
        await s.clickOn(`${bar} [data-selection-action="add-to"]`, 1800);
        await s.clickOn(await boxOf(s, "#addToList li", { text: "House", inner: "input" }), 700);
        await typeInto(s, "#addToNewName", "Friday");
        await sleep(1100);
        await s.clickOn("#addToApplyBtn", 300);
        await s.waitForText("#statusText", "Friday");
        s.moveTo(820, 520, 20);
        await sleep(2200);
      });
    },
  },
  {
    // docs/PLAYLISTS_PLAYBACK.md: Edit order on the USB Playlists page -- a
    // playlist dragged into the UG folder, a track dragged, a column sort
    // made the order, then Save order. Opens House, Bass and Event 1 in
    // turn, so each playlist's own tracks show.
    name: "usb-playlist-order",
    caption: "Edit order on the USB: drag playlists into folders, drag tracks, or sort by a column, then Save order",
    size: WIDE_VIEWPORT,
    async run(s, record) {
      await connectUsbAndPickPlaylist(s);
      await openNav(s, "usb-playlists");
      const item = { list: "#usbPlaylists", heading: "#usbPlaylistHeading", body: "#usbPlaylistTracks" };
      // Start on House, so switching to Bass shows each USB playlist has
      // its own tracks.
      await openUsbListItem(s, { ...item, name: "House" });
      s.moveTo(900, 300, 1);
      await sleep(300);
      const tracks = "#usbPlaylistTracks .track-grid-row[data-track-id]";
      const openUsbPlaylist = async (name) => {
        await s.clickOn(await boxOf(s, "#usbPlaylists li", { text: name, inner: "button" }), 300);
        await s.waitForText("#usbPlaylistHeading .track-list-heading-name", name);
        await s.waitFor(tracks);
        await sleep(1200);
      };
      await record(async () => {
        await sleep(1200);
        await s.clickOn("#usbEditOrderBtn", 1200);
        // The last playlist into the UG folder.
        await dragRow(s,
          await boxOf(s, "#usbPlaylists li", { nth: -1, inner: "[data-usb-drag-handle]" }),
          await boxOf(s, '#usbPlaylists li[data-tree-kind="folder"]', { text: "UG" }),
          "middle");
        await sleep(1200);
        // Bass's last track to the top.
        await openUsbPlaylist("Bass");
        await dragRow(s,
          await boxOf(s, tracks, { nth: -1, inner: "[data-playlist-track-drag-handle]" }),
          await boxOf(s, tracks),
          "top");
        await sleep(1200);
        // A column sort is the new order too.
        await s.clickOn('[data-body-id="usbPlaylistTracks"] [role="columnheader"][data-sort-key="bpm"]', 1600);
        await s.clickOn("#usbSaveOrderBtn", 300);
        await s.waitForText("#statusText", "Order saved to the USB", 60000);
        await waitProgressHidden(s);
        await sleep(1000);
        // Another playlist, with tracks of its own.
        await openUsbPlaylist("Event 1");
        s.moveTo(900, 300, 20);
        await sleep(2200);
      });
    },
  },
  {
    // docs/PLAYLISTS_PLAYBACK.md: the column editor -- columns hidden and
    // one moved in the Library, Rating and Colour shown, then the same
    // layout on a USB playlist.
    name: "track-columns",
    caption: "Hide, show and reorder the columns: one layout for every track list",
    size: WIDE_VIEWPORT,
    async run(s, record) {
      await connectUsbAndPickPlaylist(s);
      s.moveTo(900, 300, 1);
      await sleep(300);
      const item = (label) => boxOf(s, "#trackColumnsList .track-columns-item", { text: label, inner: "input" });
      const handle = (label) => boxOf(s, "#trackColumnsList .track-columns-item", { text: label, inner: "[data-track-column-drag-handle]" });
      await record(async () => {
        await sleep(700);
        await s.clickOn("#panel-library [data-track-columns-button]", 1200);
        await s.clickOn(await item("Album"), 900);
        await s.clickOn(await item("Fmt"), 900);
        await s.clickOn(await item("Rating"), 700);
        await s.clickOn(await item("Colour"), 900);
        // BPM to the top, before Year.
        await dragRow(s, await handle("BPM"), await boxOf(s, "#trackColumnsList .track-columns-item", { text: "Year" }), "top");
        await sleep(1200);
        await s.clickOn("#trackColumnsDoneBtn", 1400);
        await s.clickOn('.nav-item[data-view="usb-playlists"]', 300);
        await openUsbListItem(s, { list: "#usbPlaylists", name: "Bass", heading: "#usbPlaylistHeading", body: "#usbPlaylistTracks" });
        s.moveTo(900, 300, 20);
        await sleep(2400);
      });
    },
  },
  {
    // docs/PLAYLISTS_PLAYBACK.md: two tracks rated and coloured on their
    // rows, then the list sorted by rating, the best first.
    name: "rate-and-colour",
    caption: "Rate and colour tracks on their rows, then sort by rating",
    async run(s, record) {
      await showRatingAndColour(s);
      await s.waitFor(READY);
      await closeSources(s);
      s.moveTo(820, 420, 1);
      await sleep(300);
      const cell = (title, inner) => boxOf(s, "#libraryTableBody .track-grid-row", { text: title, inner });
      const colour = async (title, id) => {
        await s.clickOn(await cell(title, ".td-color button"), 800);
        await s.clickOn(await boxOf(s, `#trackColorPopover [data-color="${id}"]`), 900);
      };
      const sortByRating = '[data-body-id="libraryTableBody"] [role="columnheader"][data-sort-key="rating"]';
      await record(async () => {
        await sleep(700);
        await s.clickOn(await cell("Low Orbit", '.td-rating [data-rating="5"]'), 800);
        await colour("Low Orbit", 7);
        await s.clickOn(await cell("Frost Line", '.td-rating [data-rating="4"]'), 800);
        await colour("Frost Line", 5);
        await s.clickOn(sortByRating, 700);
        await s.clickOn(sortByRating, 300);
        s.moveTo(820, 520, 20);
        await sleep(2400);
      });
    },
  },
  {
    // docs/USB_EXPORT.md: exporting a not-yet-exported playlist, with the
    // real export's progress messages.
    name: "export-playlist",
    caption: "Exporting a playlist to the USB: progress in the footer, then the export status",
    async run(s, record) {
      await connectUsbAndPickPlaylist(s);
      await openPlaylist(s, "Warmup");
      s.moveTo(820, 420, 1);
      await sleep(300);
      await record(async () => {
        await sleep(700);
        await s.clickOn("#exportPlaylistBtn", 300);
        await s.waitForText("#statusText", "Export complete", 120000);
        s.moveTo(820, 420, 20);
        await sleep(2500);
      });
    },
  },
];

// --- Screenshots ---

// Each: `setup` (optional) runs before the USB is connected and a playlist
// picked, `run` makes the shot's state (`cursor`: the pointer shows, for a
// hover). `theme` is the footer's (and the app's, light set here).
const SHOTS = [
  // README hero: the Library with a USB connected, a playlist active, the
  // source folders grouped under the folder they lie in (one switched on as
  // the filter), an imported Mixxx library, and more tracks than fit (so it
  // scrolls), with the Rating and Colour columns shown. One row hovered, so its play button shows on the cover art.
  // Shot in both themes; the README picks the one matching the reader's.
  ...[["DJ-USB-Tkit", "dark"], ["DJ-USB-Tkit-light", "light"]].map(([name, theme]) => ({
    name,
    theme,
    caption: "The Library, with a USB connected and a playlist active",
    cursor: true,
    setup: showRatingAndColour,
    async run(s) {
      const cell = await boxOf(s, "#libraryTableBody .track-grid-row .track-grid-cell", { text: "Low Orbit" });
      s.moveTo(...s.center(cell), 12);
      await sleep(600);
    },
  })),
  {
    // docs/USB_BACKUPS.md: the Backups panel, opened from the USB page.
    name: "backup-view",
    caption: "Backups of the USB's databases, on the USB and on this computer",
    async run(s) {
      await openNav(s, "usb");
      await clickNow(s, "#usbBackupsBtn");
      await s.waitFor("#backupsList .event-log-row");
    },
  },
  {
    // docs/USB_IMPORT.md: a USB playlist open, one row hovered.
    name: "usb-playlists",
    caption: "USB Playlists: the playlists on the USB, and the open playlist's tracks",
    size: WIDE_VIEWPORT,
    cursor: true,
    async run(s) {
      await openNav(s, "usb-playlists");
      await openUsbListItem(s, { list: "#usbPlaylists", name: "Bass", heading: "#usbPlaylistHeading", body: "#usbPlaylistTracks" });
      const cell = await boxOf(s, "#usbPlaylistTracks .track-grid-row", { nth: 1, inner: ".track-grid-cell:nth-child(3)" });
      s.moveTo(...s.center(cell), 12);
      await sleep(600);
    },
  },
  {
    // docs/USB_IMPORT.md: a history session played on a player.
    name: "usb-history",
    caption: "USB History: the sessions played on the USB, and the open session's tracks",
    size: WIDE_VIEWPORT,
    async run(s) {
      await openNav(s, "usb-history");
      await openUsbListItem(s, { list: "#historyList", name: "HISTORY 002", heading: "#historyHeading", body: "#historyTracks" });
    },
  },
  {
    // docs/USB_EXPORT.md: the Player Menu editor.
    name: "player-menu",
    caption: "Player Menu: the browse categories the players show for this USB",
    async run(s) {
      await openNav(s, "usb-player-menu");
      await clickNow(s, "#usbPlayerMenuCurrent .player-menu-item", { text: "KEY" });
    },
  },
  {
    // docs/DIAGNOSTICS_REPAIRS.md: the check of the exported USB: ready to
    // play, and what Check files reads.
    name: "usb-diagnostics",
    caption: "Health & Diagnostics: a USB that's ready to play, and what Check files reads",
    async run(s) {
      await openHealthCard(s);
      await waitProgressHidden(s);
    },
  },
  {
    // The check of the damaged copy (see usb-check-files), scrolled to
    // Technical details, open: the checks grouped by area.
    name: "usb-diagnostics-details",
    caption: "Health & Diagnostics: the checks under Technical details, grouped by area",
    broken: true,
    async run(s) {
      await openHealthCard(s);
      await waitProgressHidden(s);
      await s.waitFor("#diagSections .diag-technical");
      // Open, scrolled to it, with the end of the card above it.
      await s.evaluate(`(() => {
        const details = document.querySelector("#diagSections .diag-technical");
        details.open = true;
        const body = document.getElementById("usbPanelBody");
        body.scrollTop += details.getBoundingClientRect().top - body.getBoundingClientRect().top - 120;
        return true;
      })()`);
    },
  },
  {
    // docs/DIAGNOSTICS_REPAIRS.md: the check of a copy of that USB with
    // a renamed audio file, an emptied analysis file and a playlist entry
    // missing from the eDB, before Check files: what players show, Repair
    // USB, and what Check files reads.
    name: "usb-check-files",
    caption: "A damaged USB: what players show, Repair USB, and Check files for the audio and analysis files",
    broken: true,
    async run(s) {
      await openHealthCard(s);
      await waitProgressHidden(s);
      await s.waitFor("#diagSections .usb-health-check-files-btn");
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
    cursor: true,
    setup: untickLosslessFormats,
    async run(s) {
      await openPlaylist(s, "Warmup");
      await s.waitFor("#playlistFormatWarning:not(.hidden)");
      const badge = await boxOf(s, "#playlistTracksBody .track-grid-row", { text: "Aurora Loop", inner: ".format-badge" });
      s.moveTo(...s.center(badge), 12);
      await s.waitFor(".app-tooltip--visible");
      await sleep(500);
    },
  },
  {
    // docs/USB_EXPORT.md: the Export playlists page, a row per state (on
    // the USB and up to date, changed since, not on the USB, no tracks),
    // with "New and changed" chosen.
    name: "export-playlists",
    caption: "Export playlists: every playlist, what exporting it would copy, and whether the USB has it",
    size: WIDE_VIEWPORT,
    async setup(s) {
      await untickLosslessFormats(s);
      // House changed since its export: the USB's copy is out of date.
      await s.invoke("add_library_selection_to_playlists", {
        playlistIds: [await playlistId(s, "House")],
        sourceRoots: [SHOWN_ROOT],
        trackIds: [await trackId(s, "Northbound")],
      });
    },
    async run(s) {
      await clickNow(s, "#exportPlaylistsBtn");
      await s.waitFor("#exportPlaylistsList .export-playlists-row");
      await clickNow(s, "#exportPlaylistsSelectChangedBtn");
      await s.waitFor("#exportPlaylistsSpace:not(.hidden)");
    },
  },
  {
    // README / docs/USB_EXPORT.md: the Settings drawer, over the Library as
    // the README hero shows it. No version anywhere, so the media only
    // needs re-recording after a UI change, and no update check (offline in
    // the sandbox, it says it couldn't check). Hidden through the elements'
    // own style: the app's CSP drops a <style> added to the page.
    name: "settings",
    caption: "Settings: theme, analysis engines, export sync mode and backups",
    async run(s) {
      await clickNow(s, "#settingsBtn");
      await s.evaluate(`(() => {
        document.getElementById("settingsVersionText").style.visibility = "hidden";
        document.getElementById("settingsUpdateSection").style.display = "none";
        return true;
      })()`);
    },
  },
  {
    // docs/CUE_EDITOR.md: a start marker off the first beat, one hot cue,
    // the playhead placed in the intro (paused), the hot cue selected.
    name: "cue-editor",
    caption: "The cue editor: a start marker, a hot cue and the beat grid",
    async setup(s) {
      const grid = await editorGrid(s);
      await saveEditorTrack(s, grid, {
        cues: [
          { positionMs: grid.onBeat(3), playbackStart: true },
          { positionMs: grid.onBeat(16), colorId: 5, name: "Drop" },
        ],
      });
    },
    async run(s) {
      const wf = await openEditorAtIntro(s);
      // A click on the waveform places the playhead there, paused (the
      // sandbox's sound device has no clock, so nothing plays in time).
      const at = 2.9 / (await viewSpanSeconds(s));
      await s.clickOn({ x: wf.x + wf.width * at, y: wf.y + wf.height * 0.6, width: 2, height: 2 }, 300);
      await s.waitForText("#statusText", "Paused");
      // The hot cue selected: its row clicked off its controls (its time
      // plays from it).
      const row = await s.waitFor("#trackDetailCueList .cue-row:not(.is-playback-start)");
      await s.clickOn({ x: row.x + 2, y: row.y + 2, width: 2, height: 2 }, 300);
    },
  },
];

// --- main ---

const only = process.argv.slice(2);
const wanted = (name) => !only.length || only.includes(name);
const unknown = only.filter((name) => ![...SCENES, ...SHOTS].some((item) => item.name === name));
if (unknown.length) throw new Error(`no scene or shot named ${unknown.join(", ")}`);

/// The app on a fresh copy of the demo, for `item`: its window size, USB and
/// demo home; the Sources accordion closed for an animation (so it shows
/// more of the Library), and in its theme.
async function startItem(demo, work, item, { animation }) {
  const { home, usb } = freshDemo(demo, work, { broken: item.broken });
  item.prepare?.(home);
  const s = await startAppSession({
    home, usb, clock: APP_CLOCK, work, ready: READY, size: item.size ?? VIEWPORT,
  });
  if (item.theme === "light") {
    await s.invoke("set_frontend_setting", { key: "ui_theme_v1", value: "light" });
    await s.reload();
  }
  if (animation) {
    await closeSources(s);
  }
  restPointer(s);
  await sleep(300);
  return s;
}

/// Records the animation `scene` in session `s`, cropped and encoded.
async function recordScene(s, scene, work) {
  const raw = join(work, `${scene.name}.mkv`);
  const boxes = [];
  const cropBox = () => (scene.crop === "editor" ? s.waitFor("#trackDetailView > *") : { x: 0, y: 0, ...s.size });
  await scene.run(s, async (body) => {
    boxes.push(await cropBox());
    await s.record(raw, body);
    boxes.push(await cropBox());
  });
  // 4. The editor fills the window edge to edge, so its box has no margin
  // of its own: pad it (within the window) so the controls don't touch the
  // frame.
  const pad = scene.crop === "editor" ? CROP_PAD : 0;
  const { width: vw, height: vh } = s.size;
  const x = Math.max(0, Math.floor(Math.min(...boxes.map((b) => b.x)) - pad));
  const y = Math.max(0, Math.floor(Math.min(...boxes.map((b) => b.y)) - pad));
  const right = Math.min(vw, Math.ceil(Math.max(...boxes.map((b) => b.x + b.width)) + pad));
  const bottom = Math.min(vh, Math.ceil(Math.max(...boxes.map((b) => b.y + b.height)) + pad));
  encodeAnimation({
    input: ["-i", raw],
    crop: { x, y, w: right - x, h: bottom - y },
    caption: scene.caption,
    out: join(outDir, `${scene.name}.webp`),
    work,
  });
}

/// Takes the screenshot `shot` in session `s`, with its footer.
/// What varies per run, held still so a screenshot is the same file on every
/// recording: durations the app measured ("Diagnostics complete (9ms)",
/// "Completed in 8ms") show one fixed value, and looping animations (the USB
/// status dot's pulse) stop at their start.
async function holdStill(s) {
  await s.evaluate(`(() => {
    for (const animation of document.getAnimations()) {
      if (animation.effect?.getTiming().iterations !== Infinity) continue;
      animation.pause();
      animation.currentTime = 0;
    }
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const pinned = node.nodeValue.replace(/\\b\\d+ms\\b/g, "8ms");
      if (pinned !== node.nodeValue) node.nodeValue = pinned;
    }
    return true;
  })()`);
}

async function takeShot(s, shot, work) {
  await shot.setup?.(s);
  await connectUsbAndPickPlaylist(s);
  await shot.run(s);
  if (!shot.cursor) restPointer(s);
  await sleep(500);
  await holdStill(s);
  // Grabbed until two grabs in a row match: the page has settled.
  const raw = join(work, `${shot.name}.png`);
  const again = join(work, `${shot.name}-again.png`);
  s.screenshot(raw, { cursor: !!shot.cursor });
  for (let tries = 0; tries < 20; tries++) {
    await sleep(300);
    s.screenshot(again, { cursor: !!shot.cursor });
    if (readFileSync(again).equals(readFileSync(raw))) break;
    renameSync(again, raw);
  }
  encodeScreenshot({
    raw, caption: shot.caption, out: join(outDir, `${shot.name}.png`), work, theme: shot.theme,
  });
}

const work = mkdtempSync(join(tmpdir(), "doc-media-"));
const failed = [];
try {
  // The app (it embeds dist/) and the demo-data bin.
  run("node", ["scripts/build.mjs"], { cwd: uiDir });
  run("cargo", ["build", "-q", "-p", "dj_usb_tkit_desktop"], { cwd: repoDir });
  run("cargo", ["build", "-q", "--release", "-p", "backend", "--features", "dev-tools", "--bin", "doc_media_demo"], { cwd: repoDir });
  const demo = buildDemo(work);
  await warmUp(demo, work);

  // One app per item, on its own copy of the demo. An item that fails leaves
  // its file as it was, and a screenshot of where it stopped, beside the
  // others in the work folder.
  const items = [
    ...SCENES.map((item) => ({ item, animation: true, make: recordScene })),
    ...SHOTS.map((item) => ({ item, animation: false, make: takeShot })),
  ].filter(({ item }) => wanted(item.name));
  for (const { item, animation, make } of items) {
    let s = null;
    try {
      s = await startItem(demo, work, item, { animation });
      await make(s, item, work);
    } catch (err) {
      failed.push(item.name);
      console.error(`${item.name} failed: ${err.stack || err}`);
      try { s?.screenshot(join(work, `${item.name}-failed.png`), { cursor: true }); } catch { /* none */ }
    } finally {
      await s?.stop();
    }
  }
} finally {
  // DOC_MEDIA_KEEP=1 keeps the demo and recordings, to look into a failure.
  if (process.env.DOC_MEDIA_KEEP) console.log(`kept ${work}`);
  else rmSync(work, { recursive: true, force: true });
}
if (failed.length) {
  console.error(`failed: ${failed.join(", ")}`);
  process.exit(1);
}
