// Encoding the docs media (record.mjs): animations as WebP, screenshots as PNG, each with a footer added below it
// (so it covers nothing): the scene's caption and "DJ USB Tkit", in the app's
// font and colours. No version anywhere, so the media only needs
// re-recording after a UI change.
import { copyFileSync, existsSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { run } from "./demo_library.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const uiDir = resolve(here, "../..");
const repoDir = resolve(uiDir, "..");
const FONTS = join(uiDir, "assets/fonts/google");

const ANIM_WIDTH = 960;
const FOOTER_HEIGHT = 28;
// The footer's colours per theme: the app's --bg, --line, --muted and --ink.
const FOOTER_COLORS = {
  dark: { bg: "#0c0a12", line: "#2a2538", caption: "#9b93ad", name: "#e4dff0" },
  light: { bg: "#f0edf5", line: "#d8d2e4", caption: "#5c5470", name: "#1a1528" },
};

/// ffmpeg filters that grow the picture by the footer's height and draw the
/// footer there: a top line, the caption on the left, the app name on the
/// right. The caption goes through a file, so it needs no escaping.
function footerFilters(caption, theme, work) {
  const c = FOOTER_COLORS[theme];
  const captionFile = join(work, `caption-${Date.now()}-${Math.random().toString(36).slice(2)}.txt`);
  writeFileSync(captionFile, caption);
  const text = (font, color) =>
    `drawtext=fontfile=${join(FONTS, font)}:fontsize=12:fontcolor=${color}:y_align=font:y=h-${FOOTER_HEIGHT}+8`;
  return [
    `pad=iw:ih+${FOOTER_HEIGHT}:0:0:color=${c.bg}`,
    `drawbox=x=0:y=ih-${FOOTER_HEIGHT}:w=iw:h=1:color=${c.line}:t=fill`,
    `${text("Outfit-400.ttf", c.caption)}:textfile=${captionFile}:x=10`,
    `${text("Outfit-500.ttf", c.name)}:text='DJ USB Tkit':x=w-tw-10`,
  ].join(",");
}

/// An animated WebP of `input` (ffmpeg input args), cropped to `crop`
/// ({ x, y, w, h }), scaled to ANIM_WIDTH, at 12 fps, with the footer.
/// Animated WebP rather than GIF: no 256-colour palette, and about a third
/// of the size. GitHub shows it like any other image.
export function encodeAnimation({ input, crop, caption, out, work, theme = "dark" }) {
  const vf = [
    "fps=12",
    `crop=${crop.w}:${crop.h}:${crop.x}:${crop.y}`,
    `scale=${ANIM_WIDTH}:-1:flags=lanczos`,
    footerFilters(caption, theme, work),
  ].join(",");
  run("ffmpeg", [
    "-v", "error", "-y", ...input, "-vf", vf,
    "-c:v", "libwebp_anim", "-lossless", "0", "-quality", "85", "-compression_level", "6", "-loop", "0",
    out,
  ]);
  console.log(`wrote ${relative(repoDir, out)}`);
}

/// The screenshot `raw` with the footer, as `out`. An `out` that differs from
/// it only by rendering noise (WebKit draws some images and canvases a few
/// colour levels apart from run to run) is kept, so re-recording an
/// unchanged UI changes no file.
export function encodeScreenshot({ raw, caption, out, work, theme = "dark" }) {
  const encoded = join(work, `encoded-${basename(out)}`);
  run("ffmpeg", ["-v", "error", "-y", "-i", raw, "-vf", footerFilters(caption, theme, work), encoded]);
  if (existsSync(out) && onlyNoiseApart(out, encoded)) {
    console.log(`kept ${relative(repoDir, out)} (unchanged)`);
    return;
  }
  copyFileSync(encoded, out);
  console.log(`wrote ${relative(repoDir, out)}`);
}

// Noise: no colour more than a few levels apart, in a few hundred pixels at most.
const NOISE_LEVELS = 16;
const NOISE_PIXELS = 500;

function rgbPixels(file) {
  const probe = execFileSync("ffprobe", ["-v", "error", "-select_streams", "v:0",
    "-show_entries", "stream=width,height", "-of", "csv=p=0", file]).toString().trim();
  const pixels = execFileSync("ffmpeg", ["-v", "error", "-i", file, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
    { maxBuffer: 256 * 1024 * 1024 });
  return { size: probe, pixels };
}

function onlyNoiseApart(a, b) {
  const one = rgbPixels(a);
  const two = rgbPixels(b);
  if (one.size !== two.size) return false;
  let differing = 0;
  for (let i = 0; i < one.pixels.length; i += 3) {
    let apart = 0;
    for (let c = 0; c < 3; c++) apart = Math.max(apart, Math.abs(one.pixels[i + c] - two.pixels[i + c]));
    if (apart > NOISE_LEVELS) return false;
    if (apart > 0 && ++differing > NOISE_PIXELS) return false;
  }
  return true;
}
