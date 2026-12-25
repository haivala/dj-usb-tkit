# Waveforms and ANLZ

## How it works

Waveform and ANLZ data are generated from local audio. USB metadata is not a waveform truth source.

The track tables' small waveform is read from each track's bundle, never drawn separately, so a row always shows what the file holds.

## Resolution Rules

- The track tables' waveform (`waveformPreview`) is the bundle's `PWV4` read back, rekordbox's or this app's alike (`row_waveform_from_pwv4` in `anlz/read.rs`): its 1,200 entries shrunk to 600, each the loudest of the two it covers, as four values (height, low, mid, high, 0–127). The file is never changed. A bundle without `PWV4` gives the heights of its `PWV3`, `PWAV` or `PWV2` with no bands. During analysis, the row gets the same values from the `PWV4` the writer builds for the file (`pwv4_payload`). The UI draws every track the same way, in the theme's colours: each column's height from the heights, its shade from the bands of its loudest entry, from the theme hue for bass up to 60° round and lighter for treble (`waveformBarColors` in `waveform.mjs`); without bands, the theme's colours as they are. rekordbox's own `PWV4` colours are not shown.
- Local ANLZ cache generation uses detail-resolution waveform data: `max(2400, ceil(duration_seconds * 150))` bins (`MIN_WAVEFORM_BINS` keeps a short track enough bins for the preview chunks).
- USB export does not generate ANLZ; it copies previously generated `DAT/EXT/2EX` bundles.
- Normal USB export requires waveform path, BPM, duration, and existing `DAT` + `EXT` files before media copy starts. A `2EX` is copied when present; it is optional, though every bundle seen so far has one.
- ANLZ detail chunk entry counts are `ceil(duration_seconds * 150)`, with a minimum of `400`.
- Preview chunks stay fixed-size:
  - `PWAV` = 400 entries in `.DAT`
  - `PWV2` = 100 entries in `.DAT`
  - `PWV4` = 1200 entries in `.EXT`
  - `PWV6` = 1200 entries in `.2EX`
- Detail chunks use duration-derived entry counts:
  - `PWV3` = mono detail in `.EXT`
  - `PWV5` = color detail in `.EXT`
  - `PWV7` = 3-band detail in `.2EX`

For example, a 180 second track needs `27000` detail entries (`ceil(180 * 150)`).

### 3-band waveforms (`PWV6`, `PWV7`)

Every entry is three bytes, `[low, mid, high]`, each 0–127. `anlz/three_band.rs` draws them from
levels that `ThreeBandAccumulator` (`service/analysis.rs`) measures while the audio is decoded.
Bands, decays and curves were fitted to rekordbox's:

- **Bands:** low is below 300 Hz (2nd-order Butterworth), mid 250–1300 Hz (2nd-order each side),
  high above 2 kHz (4th-order).
- **`PWV7` (zoomed):** absolute scale, nothing scaled per track. Each band jumps to the entry's
  peak and falls off exponentially, to 0.96 (low), 0.91 (mid) and 0.84 (high) of its level per
  entry. A fixed curve per band turns the level into a height. Very loud masters reach the top
  of the curves anyway; scaling them down by loudness was tried and dropped (2026-12-22).
- **`PWV6` (overview):** the real level, the same scale for every track, so a quiet track has a
  small overview. Each band is the mean RMS over that entry's share of the track, through its
  own curve; the windows start 8 detail entries early. Mids and highs are first evened out
  between tracks by how strong the band is in the track (its 75th percentile,
  `preview_band_gain`): a dull track's highs are raised, up to 4×, and a bright track's lowered,
  so short high-frequency hits show on every track. Bass isn't touched.

The cutoffs, decays, curves and the evening-out were fitted to rekordbox's own files for the same
audio on 11 tracks and checked on 7 others. The byte order was checked the same way: rekordbox's first byte follows the bass, its second the mids and
its third the treble.

These levels are separate from `low_energy` / `mid_energy` / `high_energy`, which `PWAV` and
BPM/key detection use. Tuning the 3-band waveforms changes neither.

Bundles written by 0.8.6 and earlier store the bytes as `[mid, high, low]`, so players draw bass
as treble (white) in their 3-band view. Analyze the tracks again and export them to replace those.

### RGB detail waveform (`PWV5`)

Drawn from the same levels as the 3-band waveforms, also fitted to rekordbox's files:

- **Colour:** bass is red, mids teal (green up to 5 plus some blue) and treble blue, from each
  band's peak averaged over 3 entries and weighted (`COLOR_WEIGHTS`). Colours are relative to the
  strongest band, so bass on its own is pure red however quiet it is.
- **Height:** the square of the full-range peak, on an absolute scale, up to 31.

### Entry count

Detail entry `i` is the audio at `i / 150` s, in the files, on the players and in the cue
editor (`drawDetailWaveform`). There are `ceil(duration_seconds * 150)` of them, at least 400;
entries past the audio are empty. The duration is `detect_track_duration_ms`: the length on the
timeline below, not the trimmed one `ffmpeg` and `mutagen` report.

In rekordbox's exports the count is exactly `ceil(PVBR total ÷ sample rate × 150)` for MP3s.
Up to 0.9.1 this app added 4 entries. That was the header frame it left out of the duration:
1,152 samples are 3.9 entries.

Two differences from rekordbox are left. The duration is stored in whole milliseconds, so the
count is one short on a few tracks. On FLACs rekordbox has one more block of entries (4,096
samples, about 14) at the end; ours end with the audio.

### MP3 timeline

rekordbox and the players play three things at the start of an MP3 that other software trims:

| Part | Samples | At 44.1 kHz |
|---|---|---|
| Header frame (`Xing`/`Info`), as silence | 1,152 | 26.1 ms |
| LAME's encoder delay | 576 | 13.1 ms |
| The decoder's delay | 529 | 12.0 ms |

Whether the header frame is played follows the encoder in it, the same rule as for `PVBR`
("Counted frames" below): `LAME…` and `iTunes…` are, ffmpeg's and `Lame…` aren't. One with the
MPEG CRC flag always is. An encoder not seen in a rekordbox export counts as not played.
`audio/decode.rs` (`make_timeline_decoder`, `timeline_lead_in_frames`) puts all of it into
analysis, transcodes and the app's own playback, so a position is the same audio everywhere.

- Checked against rekordbox's own waveforms of two LAME 3.99r files (2026-12-25): the audio is
  26 ms after where it is without the header frame, in 1 ms steps, correlation 0.94 and 0.95.
  For iTunes and ffmpeg headers only the frame count is checked.
- **Mixxx** keeps the delays but always drops the first frame, header or not (its
  `soundsourcemp3.cpp` says so), so the import moves its cues and grids one frame later unless
  the players skip that frame too (`mp3_shift_from_mixxx_ms`).
- **Up to 0.9.1** analysis left the header frame out unless it had the CRC flag, and playback
  trimmed the delays as well. The `0.9.2-mp3-timeline` migration moves what was saved then
  (`docs/APP_DATA_MODEL.md`, "Data migrations").
- **AAC** is played with its priming, which symphonia doesn't trim either.

## Export Cache Policy

USB export does not generate or regenerate ANLZ from source audio. Export is a copy/linking step:

- if a track has a local or USB-side `DAT/EXT/2EX` bundle, export uses that bundle even if the
  contents are older or low-detail,
- the stored path may name any file of the bundle (a rekordbox import stores the `.EXT`); export
  always resolves the `.DAT`, `.EXT` and `.2EX` siblings from it,
- a rekordbox bundle whose tempo and first beat haven't been edited here keeps its own
  `PQTZ`/`PQT2` beat grid; otherwise the grid is rebuilt from the track's tempo and first beat,
- local analysis cache bundles are generated without a `PPTH` path chunk,
- export injects or replaces the `PPTH` path chunk when the file is structurally parseable,
- export writes the bundle as the first `ANLZnnnn` in the track's hash folder that is free or
  already names the track, so tracks whose paths hash to the same folder each get their own
  (see "Analysis File Ownership" in `docs/DIAGNOSTICS_REPAIRS.md`),
- if the bundle files are missing, export is blocked before media copy starts.

Run track analysis before export to create or refresh the local bundle. This keeps CPU-heavy audio
decoding out of the USB export path.

## Cue and beat-grid chunks

`anlz/build.rs` writes **real** cue chunks when a track has edited cues (builders
in `anlz/cues.rs`, see `docs/APP_DATA_MODEL.md` → TrackCue):

- `.DAT`: `PCOB`/`PCPT` (hot + memory)
- `.EXT`: `PCOB`/`PCPT` + `PCO2`/`PCP2` (hot + memory) — `PCP2` carries the
  hot-cue colour and comment.

A hot cue set on a CDJ-2000NXS2 (firmware 1.87) has `color_id` 0 and colour
code 0 in its `PCP2`; its colour is only the RGB after the comment, fixed per
pad: A `#ff0017`, B `#00c4ff`, C `#33ff00`, D `#4d00ff`, E `#00ff30`,
F `#ff5e00`, G `#0000ff`, H `#ffe800`. Reading cues (`collapse_anlz_cues`)
takes `color_id` when it is a palette id and otherwise the palette colour
nearest the RGB, so A-H come in as red, aqua, green, purple, green, orange,
blue and yellow. The palette has no lime, so C and E are both green. The
player's entries are also 88 bytes long and write "no loop" as 0, where
the app writes `0xFFFFFFFF`.

A track with no cues still emits the historical **empty** `PCOB`/`PCO2`
placeholders byte-for-byte, so unedited exports are unchanged.

`save_track_analysis_edits` and USB export both apply
`apply_analysis_edits_to_anlz`, an in-place transform that rebuilds only
`PQTZ`/`PQT2` (from `first_beat_ms`) and the cue chunks, copying every other
chunk — including any `PSSI` phrase data rekordbox wrote — verbatim. This
app never writes `PSSI` itself: it doesn't analyze phrases. `read_cues_from_anlz` /
`read_first_beat_from_anlz` decode them back on USB re-import.

The beat grid also rebuilds from `bpm` **alone**, with no explicit
`first_beat_ms` and no cues: when a track's on-USB bundle already exists
(the export "retain" path, `ensure_analysis_bundle_ppth`), a positive
`track.bpm` is enough to trigger `apply_analysis_edits_to_anlz`, which reuses
whatever anchor is already embedded in the bundle (`read_first_beat_from_anlz`)
rather than requiring a fresh one. This closes a real failure mode: a track
re-analyzed to the correct BPM but with no confident first-beat detection
(`stratum-dsp` can return a tempo with an empty `beat_grid.beats`) used to
leave its *existing* beat grid untouched on every future export — including
one baked at a stale tempo by an earlier analysis. The ANLZ writer never
invents a tempo or a length: with no known BPM it writes no beat grid
(`PQTZ`/`PQT2`), and it takes the track length as a required input (the
detail waveform's entry count and the grid's beat count both come from it),
so a track with no known length gets no bundle. `fix_empty_analysis_files`
draws its bundle with the analysis pipeline, keeping the track's real PDB
`tempo_x100` and placing its first beat from the audio. PDB
and eDB tempo metadata could be completely correct while CDJ hardware still
read the stale beat-grid tempo for its live/master display — a normal
re-export now corrects it.

The track-detail modal renders the **PWV5 colour-detail** waveform from the
`.EXT`, read raw by `read_pwv5_from_anlz` (`anlz/read.rs`), **base64-encoded**
onto `get_track_detail`'s `detailWaveform` (the raw payload is tens of KB — a
JSON number array would be ~3× that on the wire). The modal decodes it and
renders only the visible `[startMs, endMs]` slice, so **scroll-to-zoom /
drag-to-pan** shows the full ~150 entries/sec detail; it opens zoomed to the
first 60 bars at the track's BPM. The magnifier button is disabled for tracks with no analysis
(no `.EXT` ⇒ no PWV5). See `vanilla-ui/components/track-detail/waveform_detail.mjs`.

## Beat-grid layout (`PQTZ`, `PQT2`)

The XDJ-AZ's manual says Beat Sync and Key Sync need tracks "analyzed by rekordbox", while
quantize and beat-grid adjustment also accept its own analysis. On app-analysed tracks it
refused Sync ("please analyse this track in rekordbox"), so it evidently discards analysis
files that fail its checks. Before 0.3.7 the app's beat grids differed from rekordbox's in
two ways, both now fixed. Every rekordbox bundle checked (about 1,530 across four sticks)
matches the layouts below exactly.

`PQTZ` (`.DAT`): the 12 header bytes after the common 12 are `u32` 0, `u32` `0x00080000`,
`u32` beat count. The app wrote `0x00080000` two bytes early (`00000008 00000000`).

`PQT2` (`.EXT`, `len_header` 56), chunk offsets:

| Offset | Value |
|---|---|
| 12 | `u32` 0 |
| 16 | `u32` `0x01000002` |
| 20 | `u32` 0 |
| 24 | first beat: `u16` beat number, `u16` tempo × 100, `u32` time in ms (as in `PQTZ`) |
| 32 | last beat, same layout |
| 40 | `u32` beat count, equal to `PQTZ`'s |
| 44 | `u32` checksum: the sum of beat number + tempo + time over every `PQTZ` beat |
| 48 | 8 zero bytes |
| 56+ | one `u16` per beat: the microseconds of the beat's time (0–999) |

`PQTZ` holds the floored milliseconds of the same exact time. At exactly 100 BPM with the
first beat at 355.102 ms, every body entry is `0x0066`. The app wrote the checksum as 0 and
`(i % 4, 0)` as the body.

Both chunks now come from one constant-tempo grid (`BeatGrid` in `anlz/grid.rs`). Export rebuilds
the grid of every app-made bundle with a known tempo, so re-exporting fixes a stick. The USB
repair **Update Analysis Files From This App** (`update_app_analysis_files`) rewrites both
chunks on the stick without an export, from the grid the `.DAT` already holds: within 1 ms of the old beat times, and
using the beats' own spacing when the tempo field is rounded.

## Seek-index chunks (`PVBR`, `PVB2`)

rekordbox writes two chunks that help a player find the byte position of a given time in
files whose bitrate varies. Bundles imported from rekordbox are exported with these chunks
intact. Up to 0.7.2 the bundles this app generated had `PVBR` all zeros for non-MP3s and no
`PVB2`. Tracks play correctly that way on a CDJ-2000NXS2, including FLACs.

An XDJ-AZ, though, rejected the beat grid of app-analysed tracks ("please analyse this
track in rekordbox") while accepting rekordbox's bundles for the same files. Filling in
`PVBR` and `PVB2` (0.3.7-rc.1) did not change that, so seek data is not, or not alone, the
cause; see "Beat-grid layout" above. A fresh 0.3.7-rc.3 export, with the beat-grid fix but
the empty `PVBR` and no `PVB2`, shows the beat grid and allows Beat Sync on the XDJ-AZ
(fw 1.30), so that player does not need seek data either.

Whatever the player needs, the app writes what rekordbox writes where that is known exactly:

- **`PVBR` for MP3s**, at analysis and when "Fix Empty Analysis Files" regenerates a bundle
  (`fill_seek_index` in `anlz/seek.rs`). CBR files get zero offsets and the counted sample total,
  byte for byte what rekordbox wrote for the CBR files checked; VBR files also get the
  offsets. Bundles analysed before 0.3.7 get it once through the `0.3.7-cache-mp3-seek-index`
  data migration (`docs/APP_DATA_MODEL.md`, "Data migrations"), which needs each source file;
  a track whose file isn't there has its cached bundle deleted and is marked for analysis.
  On a stick, **Update Analysis Files From This App** (`update_app_analysis_files`) does the
  same.
  A file the rules below don't cover keeps the empty `PVBR`, never a guessed one, and is
  named in the Event Log ("MP3 seek data not added (reason): …; please report this file")
  so the layout can be supported.
- **`PVB2` for FLACs**, at analysis, in the same step as an MP3's `PVBR` (`fill_seek_index`
  in `anlz/seek.rs`). Its long-track rule matches about 98% of rekordbox's entries (the rest are one
  frame later); rekordbox has accepted it on every stick checked. Bundles analysed before 0.7.3
  get it once through the `0.7.3-cache-flac-seek-index` data migration; a track whose file
  isn't there keeps its bundle without `PVB2`. Before 0.7.3 only the USB repair **Add Missing
  FLAC Seek Data** (`add_missing_flac_seek_data`, see `docs/DIAGNOSTICS_REPAIRS.md`) wrote it,
  and every export dropped it again by copying the app's bundle over the stick's. The repair
  stays for sticks written that way or by other software.
  A file the rules don't cover gets no `PVB2` and is named in the Event Log, as for MP3s.

The seek data is computed from the audio file (`backend/src/anlz/seek.rs`) with
the rules below, which were worked out from rekordbox exports.

### `PVBR` (`.DAT`, MP3 seek index)

Layout: `len_header` 16, `len_tag` 1620. The body is 400 big-endian `u32` entries followed
by a `u32` total sample count.

What rekordbox writes:

| File | Entries | Total |
|---|---|---|
| CBR MP3 | all 0 | counted frames × 1152 |
| VBR MP3 | byte offsets (below) | counted frames × 1152 |
| FLAC / WAV / AIFF / ALAC | all 0 | 0 |
| some AAC `.m4a` | all 0 | the stream's sample count, for some files only |

- **VBR entries:** `entry[i]` is the byte offset of counted frame
  `max(floor((i + 1) · N / 400) − 8, 0)`. `N` is the number of counted frames, and the
  offset is measured from the first counted frame, not from the start of the file.
- **Counted frames** are the MPEG frames after any ID3v2 tag and before the tags at the end
  (APEv2, Lyrics3v2, ID3v1, in any combination; each is taken off by its own size). A short
  non-frame preamble (up to 4 KiB) directly before the first MPEG frame is also left out; this
  covers legacy ID3v1 tags and FFmpeg-accepted encoder preambles. Whether
  the first frame (a `Xing`/`Info` header) counts depends on the encoder string in that
  header:
  - `LAME…` or `iTunes…` → counted
  - `Lavc…` / `Lavf…` (ffmpeg) or mixed-case `Lame…` → **not** counted; offsets start at the
    second frame
  - no header → every frame counts
- **CBR vs VBR** is decided by whether the audio frames' bitrates vary.
- **Two damaged layouts**, seen only on CBR files without a `Xing`/`Info` header:
  - a run of zero bytes exactly one frame long before the first frame (a wiped header
    frame) is skipped: it isn't counted, and the frames after it are;
  - a truncated last frame isn't counted.

Checked byte for byte against four rekordbox exports: a fresh export of a purpose-built
test set (encoders, bitrate modes, header types, tags, short clips, other formats), two
real libraries built up over years, and an export of files the earlier rules refused
(APE and Lyrics3 tags on VBR and CBR files, the two damaged layouts above). Every MP3 these
rules cover matched, except one CBR file that got a filled index for no reason we could
find in the file.

rekordbox's behaviour is not known or not predictable in these cases, so the repair keeps
`PVBR` at zeros for them:

- **VBRI headers:** rekordbox skipped the header frame in some files and counted it in
  others.
- **The damaged layouts on VBR files or with a `Xing`/`Info` header,** and a zero run of
  any other length: not seen in a rekordbox export yet.
- **Anything else that doesn't parse cleanly:** lost sync, a `Xing` frame count that
  disagrees with the file, an unknown encoder string, or an APE/Lyrics3 tag whose size
  doesn't fit.
- **MPEG-2 / 2.5:** one example used frames × 576.

A file with a zero-filled region of 64 KiB or more inside the audio is damaged rather than
an unusual layout. Its Event Log line says "audio corrupted" and suggests replacing the file
instead of reporting it. Zeros at the very end are encoder tail fill and are fine.

### `PVB2` (`.EXT`, FLAC seek index)

Layout: `len_header` 32, `len_tag` 8032. The header after the common 12 bytes is:
- 4 zero bytes
- `u64` total samples, equal to `STREAMINFO`
- `u32` entry count
- `u32` 20 (entry size)

Each 20-byte entry is `u64` first sample of the frame, `u64` byte offset of the frame, and
`u32` samples in the frame (the block size, for example 1152, 4096 or 4608). The byte
offset is measured from the first audio frame, not the start of the file. rekordbox
writes it for every FLAC, with or without a `SEEKTABLE`. It isn't copied from the file's
own `SEEKTABLE`.

- **Tracks of 400 frames or fewer** get one entry per frame except the last.
- **Longer tracks** get 400 entries. Each entry is the last frame starting at or before
  position `i / 400` of a length slightly shorter than the real total: 0.3–8 ms shorter
  at 44.1 kHz.
  - That shortfall depends on the audio. The same audio in six different FLAC encodings
    gave the same shortfall, and different tracks gave different ones. A 48 kHz file
    matched the plain `i · total / 400` rule exactly.
  - This suggests rekordbox measures the length after its own resampling, which can't be
    reproduced exactly. The plain rule matches about 98% of entries; the others are one
    frame earlier in rekordbox.

## Decode Bounds

Analysis keeps up to `24_000_000` mono samples (`BPM_KEY_MAX_SAMPLES`, about 9 minutes at
44.1 kHz) for BPM and key: detection holds them all at once and its working set grows with their
length, so the cap bounds a worker's memory however long the track. Duration for ANLZ entry
counts is resolved from track duration metadata first, then falls back to decoded sample count.

The waveform is not drawn from those samples: spread over the track's length, they would
stretch the first 9 minutes of a longer track over all of it. `decode_audio_mono_chunks`
decodes the file once, keeping the capped samples and feeding all of the audio, a chunk at a
time, to a `WaveformAccumulator`, whose bins each cover their own stretch of the track's length
(`duration × rate / bins` samples), so nothing is held whole. It is the only waveform builder:
when the file's metadata has no length, the decode stops at the cap and `waveform_from_samples`
feeds the kept samples to it at once, over their own length. Fed the same samples, the
accumulator gives byte-for-byte the waveform the earlier one-slice builder gave (checked against
it before that builder was removed). Track analysis, a transcode's bundle and the USB repairs
all decode this way, through one core (`analyze_audio_core` in `analysis.rs`): it needs no
library row, keeps a BPM it is given (detecting nothing when it is also given no key to find)
and places the first beat. One writer (`write_track_bundle`) writes every new bundle with the
MP3 seek index. Up to 0.6.6 the repairs drew their own 2,400-bin waveform from the first
2,000,000 samples (about 45 s) and stretched it over the track;
`update_app_analysis_files` finds and replaces those.

Measured on 20 library tracks (release build, best of 3, 6–12 minutes, FLAC/WAV/AIFF/MP3), the
decode and waveform stage takes 28% less time than the earlier capped decode plus one-slice
builder, even for the tracks it now decodes in full: it makes one pass and keeps no filtered
copies of the signal. BPM and key detection take about 95% of a track's analysis, so the whole analysis is about
1% faster.

## Implementation Anchors

- Local analysis path: `backend/src/service/analysis.rs`
- USB export ANLZ path: `backend/src/service/export_helpers/export_paths.rs`
- ANLZ chunk writer: `backend/src/anlz/`
- MP3/FLAC seek-index parser: `backend/src/anlz/seek.rs`
- Waveform dev tools (`waveform_render_gate`, `render_waveform_pair`,
  `render_3way_waveform`, `compare_anlz_beatgrids`): the bins in
  `backend/src/bin/`, sharing `backend/src/waveform_tools.rs` for finding a
  stick's bundles, reading their waveform chunks, comparing two waveforms and
  drawing overlays

## Verification

- `cargo test -q --manifest-path backend/Cargo.toml waveform_detail`
- `cargo test -q --manifest-path backend/Cargo.toml persisted_waveform_preview`
- `cargo test -q --manifest-path backend/Cargo.toml export_analysis`
- `cargo test -q --manifest-path backend/Cargo.toml anlz_pipeline_with_generated_kick_pattern`
