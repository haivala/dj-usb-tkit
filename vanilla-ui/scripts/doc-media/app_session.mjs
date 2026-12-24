// The real app (Tauri + WebKitGTK) for record.mjs: started off-screen on
// Xvfb, sandboxed with bubblewrap so it sees the demo home as /home/dj (its
// data, settings and music there; the user's own are hidden) and the demo
// USB as /run/media/dj/Chiphead, on a fixed clock (libfaketime), and driven
// with real X11 input (xdotool). WebKit's remote inspector is used only to
// read the page (where things are, what they say) and to call the app's own
// commands; ffmpeg records the display.
//
// Needs Xvfb, bwrap, xdotool, ffmpeg and libfaketime, and the debug app
// build (the inspector needs its devtools).
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoDir = resolve(here, "../../..");
const APP_BINARY = join(repoDir, "target/debug/dj_usb_tkit_desktop");
export const SANDBOX_HOME = "/home/dj";
export const USB_ROOT = "/run/media/dj/Chiphead";
// The USB is a 32 GB tmpfs in the sandbox, filled from the demo's USB folder
// (bound beside the home, on the sandbox's own /home tmpfs, out of the drive
// list): its size and free space are then the same on every recording, not
// those of the disk the folder sits on. The app knows the stick by its size,
// so the demo-data steps see the same one.
const USB_SIZE = 32_000_000_000;
const USB_SOURCE = "/home/.demo-usb";
const FAKETIME_LIB = "/usr/lib/faketime/libfaketime.so.1";

/// What the app and the demo-data tools run with: English, Finnish time, and
/// no network for the update check (a dead proxy: it fails quietly, so no
/// update banner).
function sandboxEnv(extra = {}) {
  return {
    ...process.env,
    LANG: "en_US.UTF-8",
    LC_ALL: "en_US.UTF-8",
    LANGUAGE: "en_US",
    TZ: "Europe/Helsinki",
    HTTPS_PROXY: "http://127.0.0.1:9",
    https_proxy: "http://127.0.0.1:9",
    NO_PROXY: "127.0.0.1,localhost",
    no_proxy: "127.0.0.1,localhost",
    ...extra,
  };
}

/// bwrap arguments: the whole system as it is, but /home holds only the
/// demo home (`home` on the host), as /home/dj, and /run/media only the demo
/// USB (`usb` on the host), as USB_ROOT. No sound devices: ALSA's default is
/// the demo home's null device (see writeSandboxHome), so playback plays to
/// nothing and nothing probes the real hardware. What runs in it starts with
/// the clock at `clock` ("2026-09-26 18:04:12", local time), each process on
/// its own: the media show the same dates on every recording. The monotonic
/// clock stays real, so timers and sleeps work, and so do file times: each
/// process starts its own clock, so faked ones would differ between them (the
/// app's USB cache would see every database as changed). `program` is what
/// runs in it, let through when the checkout is under the hidden /home.
function sandboxArgs(home, usb, clock, program) {
  if (!existsSync(FAKETIME_LIB)) throw new Error(`no ${FAKETIME_LIB}: install libfaketime`);
  return [
    "--setenv", "LD_PRELOAD", FAKETIME_LIB,
    "--setenv", "FAKETIME", `@${clock}`,
    "--setenv", "DONT_FAKE_MONOTONIC", "1",
    "--setenv", "NO_FAKE_STAT", "1",
    "--dev-bind", "/", "/",
    "--tmpfs", "/dev/snd",
    "--tmpfs", "/home",
    "--ro-bind", program, program,
    "--bind", home, SANDBOX_HOME,
    "--tmpfs", "/run/media",
    ...(usb ? ["--size", String(USB_SIZE), "--tmpfs", USB_ROOT, "--bind", usb, USB_SOURCE] : []),
    "--setenv", "HOME", SANDBOX_HOME,
    "--setenv", "XDG_DATA_HOME", `${SANDBOX_HOME}/.local/share`,
    "--setenv", "XDG_CONFIG_HOME", `${SANDBOX_HOME}/.config`,
    "--setenv", "XDG_CACHE_HOME", `${SANDBOX_HOME}/.cache`,
  ];
}

/// What a demo home needs before anything runs in it: ALSA's default device
/// a null one.
export function writeSandboxHome(home) {
  mkdirSync(home, { recursive: true });
  writeFileSync(join(home, ".asoundrc"), "pcm.!default { type null }\nctl.!default { type hw card 0 }\n");
}

/// Runs `cmd` in the sandbox (e.g. the demo-data bin) at `clock`, so the
/// paths and dates it stores are the ones the app will see.
export function runInSandbox({ home, usb, clock }, cmd, args) {
  execFileSync("bwrap", [...sandboxArgs(home, usb, clock, cmd), "--", ...withUsb(usb, true), cmd, ...args], {
    stdio: "inherit",
    env: sandboxEnv(),
  });
}

/// The command line that fills the sandbox's USB from the demo's folder,
/// runs the command (`"$@"`), and with `keep` puts the USB back in the folder.
function withUsb(usb, keep) {
  if (!usb) return [];
  const fill = `cp -a ${USB_SOURCE}/. ${USB_ROOT}/`;
  const back = `find ${USB_SOURCE} -mindepth 1 -delete && cp -a ${USB_ROOT}/. ${USB_SOURCE}/`;
  const script = keep ? `${fill} && "$@" && ${back}` : `${fill} && exec "$@"`;
  return ["sh", "-c", script, "sh"];
}

function freePort() {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolvePort(port));
    });
  });
}

/// Xvfb on the first free display: resolves with its number.
function startXvfb({ width, height }) {
  // Xvfb 26's monitor is 1280x1024 whatever the screen's size, and the pointer
  // can't leave it; older ones have no such option, and no such limit.
  const help = spawnSync("Xvfb", ["-help"], { encoding: "utf8" });
  const monitor = `${help.stdout}${help.stderr}`.includes("-crtcs") ? ["-crtcs", `1@${width}x${height}`] : [];
  const xvfb = spawn("Xvfb", ["-displayfd", "3", "-screen", "0", `${width}x${height}x24`, ...monitor, "-nolisten", "tcp"], {
    // Its stderr is only noise: -displayfd probing displays already in use.
    stdio: ["ignore", "ignore", "ignore", "pipe"],
  });
  return new Promise((resolveDisplay, reject) => {
    let text = "";
    xvfb.stdio[3].on("data", (chunk) => {
      text += chunk;
      if (text.includes("\n")) resolveDisplay({ xvfb, display: `:${text.trim()}` });
    });
    xvfb.once("exit", (code) => reject(new Error(`Xvfb exited (${code})`)));
  });
}

/// WebKit's inspector for the app's page: `Runtime.evaluate` reaches the page
/// only wrapped for its target.
async function connectInspector(port) {
  const url = `http://127.0.0.1:${port}/`;
  for (let i = 0; ; i += 1) {
    const page = await fetch(url).then((r) => r.text(), () => "");
    if (page.includes("/socket/")) break;
    if (i > 300) throw new Error("the app's inspector never came up");
    await sleep(100);
  }
  const ws = new WebSocket(`ws://127.0.0.1:${port}/socket/1/1/WebPage`);
  let target = null;
  let nextId = 1;
  const pending = new Map();
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.method === "Target.targetCreated") target = msg.params.targetInfo.targetId;
    if (msg.method !== "Target.dispatchMessageFromTarget") return;
    const inner = JSON.parse(msg.params.message);
    pending.get(inner.id)?.(inner);
    pending.delete(inner.id);
  };
  await new Promise((r, reject) => {
    ws.onopen = r;
    ws.onerror = () => reject(new Error("inspector connection failed"));
  });
  while (!target) await sleep(20);

  return {
    /// `expression`'s value (JSON-able), evaluated in the page.
    evaluate(expression) {
      const id = nextId++;
      const message = JSON.stringify({
        id,
        method: "Runtime.evaluate",
        params: { expression: `JSON.stringify((() => (${expression}))() ?? null)`, returnByValue: true },
      });
      ws.send(JSON.stringify({ id, method: "Target.sendMessageToTarget", params: { targetId: target, message } }));
      return new Promise((resolveValue, reject) => pending.set(id, (inner) => {
        if (inner.error || inner.result?.wasThrown) {
          reject(new Error(`evaluate failed: ${JSON.stringify(inner).slice(0, 500)}`));
        } else {
          resolveValue(JSON.parse(inner.result.result.value));
        }
      }));
    },
    close: () => ws.close(),
  };
}

/// The app, started on its own display with the demo home and USB, its window
/// `size`, at `clock`. `ready` is a selector that is on screen once the app
/// has loaded.
export async function startAppSession({ home, usb, clock, work, ready, size = { width: 1280, height: 840 } }) {
  const { xvfb, display } = await startXvfb(size);
  const port = await freePort();
  const runtimeDir = join(work, "xdg-runtime");
  mkdirSync(runtimeDir, { recursive: true, mode: 0o700 });
  const env = sandboxEnv({
    DISPLAY: display,
    GDK_BACKEND: "x11",
    WAYLAND_DISPLAY: "",
    XDG_RUNTIME_DIR: runtimeDir,
    NO_AT_BRIDGE: "1",
    WEBKIT_DISABLE_DMABUF_RENDERER: "1",
    WEBKIT_INSPECTOR_HTTP_SERVER: `127.0.0.1:${port}`,
  });
  // Its own process group: stopping it stops bwrap and the app.
  // What the app writes to the USB is thrown away (each scene starts on a
  // fresh copy anyway).
  const app = spawn("bwrap", [...sandboxArgs(home, usb, clock, APP_BINARY), "--", ...withUsb(usb, false), APP_BINARY], {
    env, detached: true, stdio: ["ignore", "ignore", "inherit"],
  });
  const xenv = { ...process.env, DISPLAY: display };
  const xdo = (...args) => execFileSync("xdotool", args.map(String), { env: xenv });

  let inspector;
  const stop = async () => {
    inspector?.close();
    try { process.kill(-app.pid, "SIGTERM"); } catch { /* gone */ }
    xvfb.kill();
    await sleep(300);
  };
  try {
    inspector = await connectInspector(port);
  } catch (err) {
    await stop();
    throw err;
  }
  const { evaluate } = inspector;

  // --- Reading the page ---

  /// The client rect of the `nth` match of `selector`, or null while it has none.
  const box = (selector, nth = 0) => evaluate(`(() => {
    const el = document.querySelectorAll(${JSON.stringify(selector)})[${nth}];
    if (!el || !el.getClientRects().length) return null;
    const r = el.getBoundingClientRect();
    return r.width || r.height ? { x: r.x, y: r.y, width: r.width, height: r.height } : null;
  })()`);

  async function waitUntil(expression, what = expression, timeout = 15000) {
    const until = Date.now() + timeout;
    for (;;) {
      const value = await evaluate(expression);
      if (value) return value;
      if (Date.now() > until) throw new Error(`timed out waiting for ${what}`);
      await sleep(100);
    }
  }

  async function waitFor(selector, nth = 0, timeout = 15000) {
    const until = Date.now() + timeout;
    for (;;) {
      const b = await box(selector, nth);
      if (b) return b;
      if (Date.now() > until) throw new Error(`timed out waiting for ${selector}`);
      await sleep(100);
    }
  }

  const waitForText = (selector, text, timeout) => waitUntil(
    `document.querySelector(${JSON.stringify(selector)})?.textContent.includes(${JSON.stringify(text)})`,
    `${selector} to say "${text}"`,
    timeout,
  );

  /// The app's own command `command`, as the UI calls it; its data, or throws.
  async function invoke(command, request = null) {
    const id = `i${Date.now()}${Math.random().toString(36).slice(2)}`;
    await evaluate(`(() => {
      const results = (window.__docInvoke ||= {});
      window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(request === null ? {} : { request })})
        .then((response) => { results[${JSON.stringify(id)}] = { response }; },
              (error) => { results[${JSON.stringify(id)}] = { error: String(error) }; });
    })()`);
    const { response, error } = await waitUntil(
      `(() => { const r = window.__docInvoke?.[${JSON.stringify(id)}]; if (r) delete window.__docInvoke[${JSON.stringify(id)}]; return r; })()`,
      command,
      120000,
    );
    if (error) throw new Error(`${command}: ${error}`);
    if (!response?.ok) throw new Error(`${command}: ${JSON.stringify(response?.error)}`);
    return response.data;
  }

  /// Reload the page (the backend keeps running) and wait for it.
  async function reload() {
    await evaluate("(location.reload(), true)");
    await sleep(500);
    await waitFor(ready, 0, 30000);
  }

  // --- Real input ---

  let pointer = { x: size.width - 2, y: size.height - 2 };
  xdo("mousemove", pointer.x, pointer.y);

  /// Glide the pointer to (x, y): `steps` moves, `stepMs` apart.
  function moveTo(x, y, steps = 18, stepMs = 12) {
    const args = [];
    for (let i = 1; i <= steps; i += 1) {
      const px = Math.round(pointer.x + ((x - pointer.x) * i) / steps);
      const py = Math.round(pointer.y + ((y - pointer.y) * i) / steps);
      args.push("mousemove", px, py, "sleep", (stepMs / 1000).toFixed(3));
    }
    xdo(...args);
    pointer = { x: Math.round(x), y: Math.round(y) };
  }

  const center = (b) => [b.x + b.width / 2, b.y + b.height / 2];

  /// Glide to the middle of `target` (a box or a selector) and click it.
  async function clickOn(target, pause = 250) {
    const b = typeof target === "string" ? await waitFor(target) : target;
    moveTo(...center(b));
    await sleep(120);
    xdo("mousedown", 1);
    await sleep(70);
    xdo("mouseup", 1);
    await sleep(pause);
  }

  /// Press at the pointer, glide to (x, y), release.
  async function dragTo(x, y, { steps = 60, stepMs = 28, hold = 250 } = {}) {
    xdo("mousedown", 1);
    moveTo(x, y, steps, stepMs);
    await sleep(hold);
    xdo("mouseup", 1);
  }

  /// Mouse-wheel ticks at the pointer: up (`-1`) or down (`1`).
  async function wheel(direction, delayMs = 20) {
    xdo("click", direction < 0 ? 4 : 5);
    await sleep(delayMs);
  }

  const key = (...keys) => xdo("key", ...keys);
  const keyDown = (k) => xdo("keydown", k);
  const keyUp = (k) => xdo("keyup", k);
  const type = (text, delayMs = 140) => xdo("type", "--delay", delayMs, text);

  /// The key `label` shown as a keycap centred at (x, y), or hidden with no
  /// label: a screen recording shows the pointer, but not a held key.
  const showKey = (label, x = 0, y = 0) => evaluate(`(() => {
    let cap = document.getElementById("docKeycap");
    if (!cap) {
      cap = document.createElement("div");
      cap.id = "docKeycap";
      cap.style.cssText = "position:fixed;z-index:2147483647;pointer-events:none;transform:translateX(-50%);" +
        "font:600 15px system-ui,sans-serif;color:#fff;background:rgba(20,20,30,.85);" +
        "border:1px solid rgba(255,255,255,.35);border-bottom-width:3px;border-radius:8px;padding:6px 12px";
      document.body.appendChild(cap);
    }
    cap.textContent = ${JSON.stringify(label || "")};
    cap.style.left = "${x}px";
    cap.style.top = "${y}px";
    cap.style.display = ${label ? '"block"' : '"none"'};
    return true;
  })()`);

  // Xvfb has no window manager to give the window keyboard focus, or to
  // size it: the window fills the display.
  await waitFor(ready, 0, 60000);
  xdo("search", "--sync", "--name", "DJ USB Tkit", "windowmove", "--sync", 0, 0,
    "windowsize", "--sync", size.width, size.height, "windowfocus", "--sync");
  await waitUntil(`innerWidth === ${size.width} && innerHeight === ${size.height}`, "the window size");

  // --- Recording ---

  /// Records the display while `body` runs: a lossless video at `file`.
  async function record(file, body) {
    const ff = spawn("ffmpeg", [
      "-v", "error", "-y", "-f", "x11grab", "-draw_mouse", "1", "-framerate", "30",
      "-video_size", `${size.width}x${size.height}`, "-i", `${display}.0+0,0`,
      "-c:v", "libx264rgb", "-crf", "0", "-preset", "ultrafast", file,
    ], { env: xenv, stdio: ["pipe", "ignore", "inherit"] });
    const exited = new Promise((r) => ff.once("exit", r));
    await sleep(700);
    try {
      await body();
      await sleep(300);
    } finally {
      ff.stdin.write("q");
      await exited;
    }
  }

  /// The display as a PNG at `file`; with `cursor`, the pointer drawn too.
  const screenshot = (file, { cursor = false } = {}) => execFileSync("ffmpeg", [
    "-v", "error", "-y", "-f", "x11grab", "-draw_mouse", cursor ? "1" : "0",
    "-video_size", `${size.width}x${size.height}`,
    "-i", `${display}.0+0,0`, "-frames:v", "1", file,
  ], { env: xenv });

  return {
    size, evaluate, box, waitFor, waitUntil, waitForText, invoke, reload,
    moveTo, center, clickOn, dragTo, wheel, key, keyDown, keyUp, type, showKey,
    get pointer() { return { ...pointer }; },
    record, screenshot, stop,
  };
}
