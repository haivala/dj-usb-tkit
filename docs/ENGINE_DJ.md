# Engine DJ library

Engine OS players (Denon Prime, Numark Mixstream) read their own library at
`Engine Library/Database2/` on the USB. When it's missing, they import
`export.pdb` themselves, but only the metadata, playlists and hot cues. That
import has no beat grid or waveform, so the player analyzes every track again
when it loads it, using its own grid.

"Engine DJ library" is a setting of each USB, on the USB page beside the audio
formats, stored in the stick's `.dj-usb-tkit/drive.json` so it travels with the
stick. Until it's changed, it's on for a stick that has an `Engine Library`
folder (one an Engine player already uses) and off for the others. While it's
on, the app rebuilds that library whenever it changes the stick's rekordbox
data: export, playlist reorder or removal, cue edits, backup restore, repairs
and player-menu changes. Turning it on writes nothing yet.

Health & Diagnostics shows an "Engine DJ Library" section. Off, it's a passing
note (to turn it on before using the stick in an Engine player when the stick
has no library). On, it warns when the library isn't written yet or is behind
`export.pdb` (for example after an export from rekordbox itself), says the next
export updates it, and the "Denon / Numark players" row has a "Write Engine DJ
Library Now" button (`write_usb_engine_library`). It's not a repair fix.
`write_engine_db` does the same rebuild from the command line. All build it
from what is already on the stick:
tracks and playlists from the PDB and the eDB merged, and beat grid, cues and
waveform from each track's ANLZ bundle, plus artwork from `PIONEER/Artwork`. The
player then uses our grid and skips analysis.

A track or playlist in both databases comes from the PDB. A track only the eDB
has (matched by file path) is added with its names, key and artwork; a playlist
or folder only the eDB has is added after the PDB's own at its level; and a
playlist in both gets the eDB's tracks its PDB list lacks, after its own. A
stick with only one database gets its library from that one, and the other
database is not created.

```sh
cargo run -p backend --bin write_engine_db -- /run/media/$USER/USB
```

Code: `backend/src/engine/` (format) and
`backend/src/service/engine_export.rs` (reading the USB, `rebuild_engine_library`).

## Files

| File | Written | Notes |
|---|---|---|
| `m.db` | rebuilt every run | the library |
| `hm.db` | only when missing or not schema 3.0.2 | play history; kept otherwise |
| `sm.db`, `stm.db` | only when missing or not schema 3.0.2 | empty as the device leaves them |
| `OverviewData/<uuid>/` | created for m, hm and stm | empty, as on a device-written stick |

The schema is **3.0.2**: `PRAGMA user_version = 4194305` and page size 4096.
`backend/src/engine/schema/*.sql` is the `sqlite_master` DDL of a library a
Mixstream Pro wrote, verbatim. A fresh database built from it has a `.schema`
identical to the device's.

`m.db` is built on the local disk, copied to the stick as `m.db.tmp`, flushed
and renamed into place. Any `m.db-journal` is
removed first, because SQLite would otherwise replay it onto the new file.

## Things the player checks

- **Re-import counter.** `Information.lastRekordBoxLibraryImportReadCounter`
  and `Track.pdbImportKey` hold the `export.pdb` header sequence (u32 LE at
  offset 20). The player imports the PDB again when the sequence on the stick
  differs from the counter. Run `write_engine_db` after every export so they match.
  On a stick without a PDB both are NULL: there is nothing for the player to
  import, and the library counts as up to date.
- **Track ids are never reused.** A trigger aborts inserting an id at or below
  `sqlite_sequence`. A rebuild keeps the previous `m.db`'s `Information.uuid`
  and each track's id (matched by path), and new tracks get ids above the old
  high-water mark. History in `hm.db`, which points at (uuid, track id), stays valid.
  Play state (`isPlayed`, `timeLastPlayed`, `playedIndicator`) is carried over.
- **Paths** are relative to `Engine Library/`: `../Contents/...`.
- **Playlists** are linked lists. `Playlist.nextListId` points at the next
  sibling (0 = last), and `PlaylistEntity.nextEntityId` points at the next
  track (0 = last; the first is the entity nobody points to). This matches the
  device's import of the same PDB exactly. Folders are playlists with children.
  Titles must be unique per parent, so duplicates get ` (2)`, ` (3)` and so on.
  The `PlaylistPath` view numbers siblings back to front; that is how the device's own
  data reads too.
  `PlaylistEntity` has `UNIQUE (listId, databaseUuid, trackId)`
  (`C_NAME_UNIQUE_FOR_LIST`): in Engine DJ 2.0+ and the 3.0.2 schema, a track
  can appear only once in a playlist. The writer therefore folds repeated
  playlist occurrences to one link.

## PerformanceData blobs

`qCompress` = u32 BE uncompressed length + zlib stream.

| Column | Encoding | Layout |
|---|---|---|
| `trackData` | qCompress | f64 BE sample rate, i64 BE sample count, i32 BE key, f64 BE low, mid and high average loudness (0.5 each), 24 zero bytes |
| `beatData` | qCompress | f64 BE sample rate, f64 BE sample count, u8 1, then the default and adjusted grid (same), each i64 BE count + markers *(f64 LE sample offset, i64 LE beat number, i32 LE beats to next marker, i32 LE 0)* |
| `overviewWaveFormData` | qCompress | i64 BE 1024, f64 BE samples per entry, 1024 × (u8 low, mid, high), then the per-band maximum |
| `quickCues` | qCompress | i64 BE 8, 8 × (u8 label length, UTF-8 label, f64 BE sample offset or -1, ARGB), f64 BE adjusted main cue, u8 0, f64 BE default main cue |
| `loops` | raw, LE | i64 8, 8 × (u8 label length, label, f64 start, f64 end, u8 start set, u8 end set, ARGB) |

The empty `quickCues` and `loops` blobs, and the two-cue blob of a test track,
match the device's byte for byte (unit tests in `engine/tests.rs`).

Mapping from the USB:

- **Sample count:** from the `.EXT`'s `PWV3` detail waveform, which has `ceil(seconds × 150) + 4`
  entries, so it is exact to 1/150 s. The PDB length is whole seconds only and is used when
  there is no detail waveform.
- **Beat grid:** from the `.DAT`'s `PQTZ`. There is one marker per tempo change. The first
  marker is moved back to at or before sample 0, and a closing marker is placed at or after the
  end of the track. Engine beat numbers start at 0 on a downbeat, so a first beat that is
  rekordbox bar position *n* gets beat number *n − 1*.
- **Overview:** from the `.EXT`'s `PWV4` (1200 entries; bytes 3/4/5 are
  low/mid/high, 0–127), as the per-bin maximum over 1024 bins, × 2.
- **Hot cues:** the first 8 hot cues in order onto pads 1–8. The label is
  the cue name, else `Cue N` as the device names them. Positions are
  `ms × rate / 1000`, unrounded, as the device converts them. The colour is the palette RGB
  with alpha `ff`. The device snaps red (`e12424` → `e12525`) and blue (`2a5bd8` →
  `2f5fd9`) to its own palette, and those use its values.
- **Main cue:** the playback-start cue, else the first memory cue, else the
  first beat. The device's own import leaves it unset.
- **Key:** `Track.key` 0..23 goes round the circle of fifths: C = 0, Am = 1, G = 2,
  … F = 22, Dm = 23. It is derived from the Camelot position (`(n + 4) mod 12 × 2`, + 1
  for minor) and matches the device's import on all 297 tracks of the test stick.
- **Rating:** stars × 20. **dateAdded:** the PDB date, UTC midnight, in Unix seconds.
- **Artwork:** the `_m` JPEG (else the small one) as stored, one `AlbumArt`
  row per PDB artwork. Row 1 is an empty placeholder for tracks without art.

- **Filename:** the last component of the path, as the device's import does. The PDB's
  filename slot isn't used: the export shortens names that mix many scripts there (to keep
  CDJ text rendering from hanging), so it can differ from the real file name.

A track with no ANLZ bundle, or with an empty `PQTZ`, gets `isAnalyzed = 0` and
no `trackData`/`beatData`/overview. The player analyzes it itself.

## Differences from the device's own import

Compared with the library a Mixstream Pro builds from the same `export.pdb`:

- **BPM:** the device's import keeps whole BPM only (`bpm` and `bpmAnalyzed` both
  rounded down). We write the PDB tempo with its decimals in `bpmAnalyzed` and rounded in `bpm`.
- **Year:** the device writes `0` when the PDB has none; we leave it NULL. The player shows
  both the same.
- **Main cue:** see above; the device's import has none.
- **Analysis:** the device's import has no `trackData`, `beatData` or overview; the player
  analyzes each track on first load.
- **Artist:** the device's import reads a short ASCII artist name only at offset 10 of the
  PDB artist row, where rekordbox puts it, and shows no artist when it is elsewhere.
  Exports made with older versions of this app put it at 12; USB diagnostics flag those
  rows and "Repair Artist Name Layout" moves them. Our own library reads the name wherever
  the row points, so it has the artist either way.
- Ids (`Track.id`, `AlbumArt.id`, `Information.uuid`) differ and don't need to match.

## What the player changes

Playing a track on the player rewrites some of its data, and the next rebuild replaces
those changes (`hm.db` history and the play state are kept):

- **Main cue set on the player** is replaced by ours.
- **`trackData`** is rewritten with the player's own per-band loudness values. Its sample
  count is one MPEG frame (1152 samples) more than ours on LAME-tagged MP3s, so the player
  counts the Xing/Info frame. `beatData` (our grid) is left as we wrote it.

## Not written

Loops (the ANLZ we write has none), smart lists, the prepare list, and
the average loudness (0.5 in each band).

## Hardware

Works on a Numark Mixstream Pro (2026-10-09), with `isMetadataImported = 1`
and `pdbImportKey` = PDB sequence (the device's own import writes 0 and the
sequence).

The player used our beat grid without analyzing again, and hot cues worked. A play recorded
on the player survived a re-run after another export: `hm.db` byte for byte, the track's id
and its play state in `m.db`.

Still to check: whether the grid lines up by ear on LAME MP3s, given the player's one-frame
longer sample count (see above).
