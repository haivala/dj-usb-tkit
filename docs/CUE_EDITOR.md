# Cue Editor

## How it works

The cue editor sets a track's cue points, its beat grid (BPM + first beat), its
key, its genre, star rating, colour and release date, and where a CDJ starts playback. Open it with the flag button next to
a track's waveform ("Edit cue points & beat grid") in the library, an app
playlist, a USB playlist, or USB history. The button is disabled until the track
is analyzed. It is lit once the track has cues,
with their number, or ∞ above 9 with the number in the tooltip (hot cues, memory cues and the start marker, imported ones
too), or without a number when only the beat grid was set by hand (library and
app playlists). A USB row shows its number without opening a file: the one read
from its analysis file while that is unchanged (`usb_read_cache.sqlite`), else
the `cue` rows of the staged `exportLibrary.db`. A file not read yet, or changed
since, is then read in the background, only its cue lists, and its number
replaces the one shown, higher or lower. Rows without cues in the database come
first, those with a `cueUpdateCount` before the rest; a CDJ-2000NXS2 leaves both
as they were. Opening the editor from a USB row reads the cues themselves, and
copies the ones set on a player to the library track (see "Cues set on a player"
in `docs/USB_EXPORT.md`).
Opened from a USB row, a save writes both the USB and the local
library (see `save_usb_track_analysis_edits` in `docs/COMMANDS.md`). On the USB
that is the ANLZ bundle, `exportLibrary.db` and `export.pdb` (tempo and key), so
every CDJ reads the same values. Opened from the library or an app playlist, a
save writes the library track, which every app playlist containing it shows.

![The cue editor with a start marker, one hot cue and the beat grid](assets/cue-editor.png)

### Beat grid, BPM and key

- **BPM**: type it, nudge it by 0.01 with −/+, or fix a half- or double-tempo
  analysis in one click with ÷2 / ×2.
- **Key**: step through the 24 keys with −/+ or pick one from the list.
- **First beat (ms)**: where the grid starts. Type it or move it one beat at a
  time with −/+ (the field's own arrows step 1 ms).
- **Genre** (next to the track name): type one or pick from the genres the library (and the USB, for a
  USB row) already has. An edited genre stays when the library is rescanned,
  even if the file's tag says otherwise. Empty clears it.
- **Release date** (next to the genre): `YYYY-MM-DD`, or just `YYYY-MM` or
  `YYYY`; empty for none. The field shows the date export writes to the PDB
  and the eDB, which CDJs that read only the eDB use: for a library track
  with only a year or month (or no date at all), that is the date completed
  from the file timestamp, as export does it. An edited date and its year
  stay when the library is rescanned. A library track keeps a year or month
  as entered and export completes it; on the USB, which holds only full
  dates, a year or month keeps the date already there when it falls inside
  it, else becomes the first day of that year or month.
- **Rating** (next to the track name): click a star (1–5); click the current rating's star to clear it.
- **Colour** (left of the rating): rekordbox's eight track colours, or the first dot for none.

A save writes only what changed: a genre, rating, colour or release date edit leaves
the beat grid, key and cues as they are, and a cue or beat-grid edit leaves the
genre, rating, colour and release date alone.

The grid redraws as you edit, so it can be lined up by eye: here a wrong BPM
(127) drifts off the kicks, 129 runs parallel, typing the first beat puts it on
them, and ± moves the bar starts one beat.

![Beat grid following BPM and first-beat edits](assets/cue-editor-beatgrid.webp)

Cues keep their place in the audio when the grid changes, as in rekordbox. To
fix a grid under cues that were placed on it, turn on **Cues follow grid** (the
button next to Q): BPM and first-beat edits then move every cue, the playback
start included, so it stays on its beat, and a cue placed between beats keeps
its offset. One undo puts the grid and the cues back.

### Waveform

The editor shows the full-detail colour waveform, zoomed to the first 60 bars at the track's BPM
on open.

- Scroll to zoom, drag to pan, double-click to add a cue.
- Click to move the playhead there: playback carries on from that spot, or, when
  nothing is playing, the track waits there paused and Play starts from it.
- Drag the playhead to hear the track follow the pointer. It goes quiet while the
  pointer rests, so the sound never runs ahead of the line. On release it goes back to
  how it was: still playing, or paused at the drop point.
- **Beat grid**: a line on every beat. Bar starts (every 4th beat from the first
  beat) are wider and brighter. The lines run into a thin strip above and below
  the waveform, so the beats stay readable where the waveform is loud, and bar
  numbers sit in the strip below (every bar when zoomed in, every 2nd/4th/… bar
  when zoomed out so they never crowd). Lines closer than 8 px would hatch over
  the waveform, so ordinary beat lines are left out until zooming in spreads
  them that far apart (the opening 60-bar view shows bar lines only). Bar lines
  keep a gap of at least eight of their own widths: when bars are closer than
  that they are drawn at beat-line width, and thin to every 2nd/4th/… bar when
  even those would crowd, so a thick grid never covers the waveform.
- **Beat grid slider**: how strongly and how thick the grid shows, 0–100
  (default 35, remembered). It mostly sets the ordinary beats (0.5–2 px wide):
  bar starts (2–4 px, once zoomed in far enough to have room) always stay
  visible.
- **Greyed-out start**: everything before where the CDJ will start playback
  (the playback-start marker, else the first cue) is greyed out. With no cues
  nothing is greyed: the CDJ starts at the first audio.
- **Overview strip**: under the waveform, the whole track with the visible part
  boxed and the cues marked. Click or drag it to move the view (zoom kept).
- **Footer**: the visible time range centred ("0:56–1:04", or "Whole track"),
  the track's total time on the right.
- **Hints**: the two usage lines show until the track has a cue; then they fold
  into a "?" whose tooltip also lists the keyboard shortcuts.

### Cue points

A track has up to **8 cue points**, lettered **A–H by position**, the same on
the waveform markers and in the list. Each gets a default name ("Cue N") and
colour when added, both editable. On export each cue point becomes a memory
point **and** a hot-cue pad (see `docs/USB_EXPORT.md`).

- **Add**: double-click the waveform, press "+ Hot cue" (at the playhead, or where
  playback is paused), or press **C**.
- **Move**: drag a marker. A plain click on a marker plays from that cue.
- **Quantize ("Q")**, on by default and remembered: added and dragged cues snap
  to the nearest beat. Hold **Shift** to place one freely. With Q off it is the
  other way round: Shift snaps. With Q off, a cue added at the
  playhead **while the track plays** snaps too: the playhead is ahead of what you
  hear by the audio output's delay (about 150 ms measured on one computer). Pause
  to place one freely.
- **Delete**: × on the cue's row.

![Dragging cues: A snaps beat to beat with Q on, B moves freely with Shift](assets/cue-editor-drag-cues.webp)

### Memory cues

Memory cues mark a track's structure, as in rekordbox: a memory point with no
hot-cue pad, reached on the CDJ with CUE/LOOP CALL. A track can have any
number, and they don't use up the 8 pads. Each has an optional name and colour.

- **On the waveform**: a **▼** flag with no letter, grey unless coloured; a
  short tick on the overview strip. Drag it to move it (Q and Shift work as
  for cue points); click it to select it and play from it.
- **The memory-cue slot** in the Cues header shows the selected memory cue:
  ‹ › to step to the previous / next one (selecting it and playing from it),
  play, its time, colour (or none), name, × to delete, its place ("2/5") and
  + to add one. With none selected it shows how many there are, with ‹ ›
  stepping from the playhead.
- **Add**: + in the slot, or **M**, at the playhead.
- A memory cue never shares a spot with another cue (the CDJ has one memory
  point per position): a drag stops short of one, and adding one there, or a
  cue point on a memory cue, does nothing.

The CDJ loads the track on its earliest memory point, a memory cue's included,
so the grey shading before playback start ends there.

### Playback start

"Playback starts at [First cue | First beat]" sets where a CDJ loads the track:

- **First cue**: on the track's first cue: cue A, or a memory cue before it
  (the CDJ loads on its earliest memory point).
- **First beat**: adds a **▶ start marker**, a memory point only (no hot-cue pad,
  no colour, no name), on the first beat. It is listed first and drawn dashed.
  It follows the first beat while untouched. Once dragged elsewhere the choice
  reads **Start marker**. It can never sit after cue A: dragging it past cue A
  stops it there, and dragging cue A before it pushes it back.

The choice is remembered and applied when a track gets its first cue (default:
First cue). Adding a track's first **memory cue** always adds the start marker
on the first beat, whatever the choice: with memory cues the CDJ loads on the
earliest one, so the start is set explicitly (unless that memory cue sits on
the first beat itself, where the CDJ then loads). The start marker stays while
the track has any cue, hot or memory. With no cues both options are disabled
and a note says the CDJ starts at the first audio.

![Choosing First beat adds the start marker; dragging it makes it a Start marker](assets/cue-editor-playback-start.webp)

### Known limitations

These happen only when a track's cues are edited and saved; a save that changes
only the BPM, key or first beat leaves a USB's cues as they are.

- **Hot-cue letters follow position.** Cue points are lettered A–H in time
  order, so a cue from rekordbox on a pad out of that order comes back on a
  different pad: one on pad C with A and B empty becomes A.
- **Loops become cue points.** A rekordbox hot loop or memory loop keeps its
  start as a cue (hot or memory) but loses its end.

### Keyboard shortcuts

| Key | Action |
| --- | --- |
| Space | Play / pause |
| C | Add a cue at the playhead (Shift: free placement with Q on) |
| M | Add a memory cue at the playhead (Shift: free placement with Q on) |
| 1–8 | Jump to cue A–H (plays from it and selects it) |
| ← / → | Move the selected cue one beat (with Q on: onto the previous/next beat line) |
| Shift + ← / → | Move the selected cue 10 ms |
| Ctrl+Z | Undo |
| Ctrl+Shift+Z, Ctrl+Y | Redo |
| Escape | Close (only when nothing is unsaved) |

The **selected cue** is the one last added, clicked, dragged or jumped to. It is
outlined on the waveform and highlighted in the list. Keys typed into a cue name
or any other field stay in that field (Ctrl+Z there is the field's own text
undo). Space never presses the focused button (Save has focus on open).

### Playing, pausing and the metronome

- **Play/pause**: the button left of the hints, or Space. Pause holds the track
  in the audio engine; "+ Hot cue" and C then land on the paused spot. The playhead
  view follows playback when zoomed in, unless you just panned or zoomed. When
  the track has played to its end, Play starts it from the beginning.
- **Metronome** (next to Q): clicks on every grid beat while playing, higher and
  louder on bar starts, so you can hear whether the grid lines up. Grid edits
  apply while it plays. It is off each time the editor opens and switches off
  when it closes.
- **Mix** (next to the metronome): balances the music against the clicks. In
  the middle both play at full level; to the left the clicks fade out, to the
  right the music does (all the way right plays the clicks alone). It only
  changes the sound while the metronome is on, applies while playing, and is
  remembered.

### Undo, saving and closing

- **Undo / Redo** (buttons at the bottom left, or the shortcuts) cover BPM,
  key, first beat, the playback-start choice, and every cue change. A typed name
  is one step, and so is one drag. Zoom, pan and the Beat grid slider are views,
  not edits, and are not undone.
- **Save** writes everything; **Cancel** or × discards. The editor closes
  only once the save went through, so a write that fails (the USB pulled, a
  page the device refuses, a memory cue it dropped) leaves the edits on
  screen to retry or copy. On a USB save the backend answers with the cue list
  it read back off the stick, and a memory cue missing from it is reported
  instead of the save being called done.
- A click outside the editor or Escape closes it only when nothing is unsaved.
  With unsaved changes the editor stays open and Save pulses. Undoing every edit
  counts as nothing unsaved.

### Remembered settings

| Setting | Default | Storage key / settings key |
| --- | --- | --- |
| Quantize (Q) | on | `djusbtkit.cueQuantize` / `ui_cue_quantize_v1` |
| Cues follow grid | off | `djusbtkit.cueFollowGrid` / `ui_cue_follow_grid_v1` |
| Beat grid slider | 35 | `djusbtkit.cueBeatgridLevel` / `ui_cue_beatgrid_level_v1` |
| Playback start choice for a track's first cue | First cue | `djusbtkit.cueStartOnFirstBeat` / `ui_cue_start_on_first_beat_v1` |
| Metronome Mix slider | 50 (both at full level) | `djusbtkit.cueMetronomeMix` / `ui_cue_metronome_mix_v1` |

Each is kept in `localStorage` and mirrored to the local database through
`set_frontend_setting` (`vanilla-ui/settings_keys.mjs`).

## Deep technical details

The editor loads a track with `get_track_detail` (or `get_usb_track_detail` for
a USB row). Both return the cues ready to edit (every hot cue coloured) and
`keyOptions`, the key picker's Major/Minor groups: exactly the keys a save
accepts. The editor keeps a working copy in the frontend controller
(`vanilla-ui/components/track-detail/actions.mjs`). Nothing is written until
Save, which sends the whole state in one `save_track_analysis_edits` /
`save_usb_track_analysis_edits` call: `firstBeatMs`, `bpm`, `key`, and the full
`cues` list (`{ positionMs, colorId, name, playbackStart }`, playback-start cue
first). The backend replaces the track's cues atomically and rewrites the
cached ANLZ bundle (`backend/src/service/cues.rs`). A USB save sends `cues` only
when they differ from what was opened (`cuesEdited` in the controller); otherwise
it sends `null` and the cues on the stick are left as they are, so a BPM, key or
first-beat edit can't change cues the editor can't represent, such as rekordbox
memory cues.

Genre, rating, colour and release date are not part of that call. When they changed, Save sends only
the changed ones through `save_track_metadata_edits` /
`save_usb_track_metadata_edits` (`metadataEdits` in the controller), and the
analysis save runs only when the beat grid, key or cues changed
(`analysisEdited`), so a genre, rating, colour or release date edit never rewrites the ANLZ
bundle or marks BPM / key as edited (`backend/src/service/track_metadata.rs`). A
library genre set here gets `genre_source = 'user'`, which rescans and
rekordbox / Mixxx imports keep; a release date gets
`release_date_source = 'user'` (with its year), which rescans keep. An empty
release date clears it and the year.

Undo/redo is editor-local: each edit records a JSON snapshot of the editable
state (`bpm`, `key`, `genre`, `rating`, `colorId`, `releaseDate`, `firstBeatMs`, `cues`) taken before it (`mutate` in the
controller). Consecutive edits sharing a key (one cue's name, one drag, one
held arrow key) collapse into one step; an edit that changes nothing records
nothing. "Unsaved" compares the save payload with the payload as opened.

### Playback-start cue

Stored as a `track_cues` row with `is_playback_start = 1` (`TrackCue.playbackStart`
on the wire; see `docs/APP_DATA_MODEL.md`). It does not count toward the 8. The
backend enforces the same rules as the editor (`normalize_cues`): at most one,
never named or coloured, dropped when the track has no other cue (hot or
memory), and pulled back to the earliest hot cue when it lies after it.

On export `split_cues` writes it as a single memory point before the
hot cues, in both the ANLZ cue chunks and the eDB `cue` table. It is dropped
when it coincides with a hot cue's position, since that hot cue's own memory
point already sits there. On import (`collapse_anlz_cues`), an unnamed,
uncoloured memory-only entry that comes first, with another cue after it, is
read back as the playback-start cue.

### Memory cues

Stored as a `track_cues` row with `is_memory = 1` (`TrackCue.memory` on the
wire), with an optional name and colour (`color_id` NULL when uncoloured) and
no limit on how many. They come from rekordbox's library and from USB sticks
prepared by rekordbox (`collapse_anlz_cues` reads every memory-only entry other
than the start cue as one, keeping its name and colour), from the editor, and
are exported as lone memory points with their name and colour (`split_cues`).
`normalize_cues` drops one on a hot cue's or the start cue's position; the
editor never lets one get there (`positionFree` in the controller).

### Metronome

The clicks come from the native playback engine, not the webview. The editor
sends `set_playback_metronome` (`{ enabled, firstBeatMs, bpm, mix }`) whenever
the toggle, the grid or the Mix slider changes, and `enabled: false` on close.
`mix` runs 0..1 (default 0.5): the music's gain is `min(1, 2·(1−mix))` and the
clicks' `min(1, 2·mix)`, so both are at full level in the middle. While the
metronome is off the music passes through untouched.
`backend/src/metronome.rs` wraps every playing track's decoded source in a
`MetronomeSource` that adds a short decaying sine click (1600 Hz on bar starts,
1000 Hz otherwise) to the samples at each grid beat. It tracks its own position
in the track (the playback start offset, reset by seeks), so each click lands
exactly on the beat that is heard, whatever the output latency. The settings are
lock-free atomics shared by `PlaybackController` and the audio thread, so a
toggle or grid edit takes effect while the track plays.

Mixing in the engine also means the metronome needs no webview audio:
WebKitGTK plays web audio through GStreamer's `autoaudiosink`, which may not be
installed.

### Cues follow grid

`moveCuesWithGrid` (in the controller) runs inside the same `mutate` as the BPM
or first-beat edit, so it is one undo step. Each cue's beat is
`(positionMs − firstBeat) / beatInterval` on the grid before the edit, and its
new position is `firstBeat + beat × beatInterval` on the new grid, rounded to
the ms and kept inside the track. The cue remembers the exact beat with the
position and grid it gave (`gridPin`, editor-only, never saved), so many 0.01
BPM steps up and back down land on the same ms. A pin only counts while both
still match, so a cue moved by hand, or a grid edit made with the option off,
starts from the cue's current position. Two hot cues that round onto the same
ms are kept 1 ms apart, and the playback start stays at or before the first hot
cue.

### Drags and text selection

Pointer drags (panning, cue markers, the overview) mark the page unselectable
and cancel `selectstart` until the button is released anywhere
(`vanilla-ui/components/track-detail/events.mjs`). `user-select` rules also
carry the `-webkit-` prefix for WebKitGTK.

Implementation anchors:

- editor state, rendering, undo: `vanilla-ui/components/track-detail/actions.mjs`
- pointer, keyboard and button wiring: `vanilla-ui/components/track-detail/events.mjs`
- waveform drawing: `vanilla-ui/components/track-detail/waveform_detail.mjs`
- cue storage, normalization, ANLZ encoding: `backend/src/service/cues.rs`
- eDB cue rows on export: `backend/src/service/export_helpers/edb_export.rs`
- metronome mixing: `backend/src/metronome.rs`, `backend/src/player.rs`

## Verification links

- Editor behavior: `vanilla-ui/tests/e2e/track_detail.spec.mjs`
- Cue save/export round-trip, playback-start cue: `backend/tests/user_flow_functional.rs`, `backend/src/service/cues.rs` (unit tests)
- Metronome mixing: `backend/src/metronome.rs` (unit tests); command contract: `backend/tests/core_command_contract_functional.rs`
- Hardware: `docs/HARDWARE_TEST_MATRIX.md` (`cue-points-and-edited-beatgrid`, `playback-start-position`)
