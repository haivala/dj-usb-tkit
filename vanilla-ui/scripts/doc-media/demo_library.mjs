// The docs media's made-up library (record.mjs): three albums of
// synthesized tracks (ffmpeg).
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";

export const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { stdio: "inherit", ...opts });

// The track the cue editor scenes open.
export const EDITOR_TITLE = "Demo Groove";
// Where the library is (long, so the source chips truncate).
export const SHOWN_ROOT = "/home/dj/Music/Projects/Chiphead.Music";
// Its two folders: the albums are in the first.
export const FOLDERS = ["Syyskuu", "Heinäkuu"];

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

/// Writes every album's tracks under `src`, one folder per album.
export function writeDemoLibrary(src) {
  for (const { folder, tracks, ...albumTags } of ALBUMS) {
    mkdirSync(join(src, folder), { recursive: true });
    tracks.forEach((track, i) => {
      const file = `${String(i + 1).padStart(2, "0")} ${track.title}.${albumTags.lossless ? "flac" : "mp3"}`;
      synthesizeTrack(join(src, folder, file), { ...albumTags, ...track });
    });
  }
}
