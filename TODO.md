# TODO

## 1.0.0: move repairs for old app damage into Upgrade USB

The damage these fix came from this app's own earlier writers. Sticks from
those versions keep it, because the additive export appends and patches
instead of rewriting. From 1.0.0, a stick with an export log or a version
stamp from before 1.0.0 needs one Upgrade USB before any other write. The
fixes run only there, in every later version too, so a stick can skip 1.0.0.
They leave the normal check, the repair and the catalog in
`docs/DIAGNOSTICS_REPAIRS.md`; their code and tests stay. A stick with neither
sign doesn't need them.

Moves to Upgrade USB:

- rekordbox bookkeeping: the stale sentinel B-tree fix, and
  `repair_pdb_header_compatibility_field` setting rekordbox's 1/4 to 5
  (unknown values stay in normal repair). Keep a test-only check that the
  writer never produces these shapes.
- `repair_pdb_ec_data_page_conflict`
- strict parity's tt=8 duplicate playlist-entry phase
- `repair_pdb_artist_name_layout`, `repair_pdb_string_alignment`
- `repair_pdb_t19_template_state` (export still rewrites an app-written `t19`)
- ANLZ: `update_app_analysis_files`, which replaced `fix_beat_grid_header`,
  `add_missing_mp3_seek_data`, `add_analysis_track_path` and
  `separate_shared_analysis` and also replaces the waveforms the repairs and
  analysis up to 0.6.6 drew coarse or stretched.
- strict parity's flattened-copy removal (`flattened_edb_copies`): top-level
  eDB copies of playlists in folders, which the repair wrote before it kept
  folders

Comes with it:

- The PDB and eDB stay the stick's only databases. What they can't hold goes in
  `.dj-usb-tkit/drive.json`: which installs of the app wrote to the stick (by
  `masterDbId`, with each one's last export) and when and by which version each
  playlist was last exported. Another computer then sees those too. The next
  0.x release starts writing them, beside the export log.
- From 1.0.0 the app doesn't write the export log. Upgrade USB reads it one
  last time, saves the stamps and deletes it, so a log on an upgraded stick
  means an older app exported to it. The `waveform-redrawn` record,
  `waveforms_maybe_stretched`, the "Long-track waveforms" check and the play
  history dates taken from the log go with it.
- Library migration: tracks whose app-drawn waveform is from before
  `stratum-v3` are marked for analysis; rekordbox's and Mixxx's own analysis
  files are left alone.

Stays in normal repair, since other writers or interrupted writes cause these
too: torn growth pages, truncated table chain, unknown header compatibility
values, empty duplicate playlists, strict parity, the audio fixes, history
sync, the Engine DJ library, page footer transaction (a crashed rekordbox write
breaks it too), damaged page headers, the damaged track row merge and rebuild,
and the damaged playlist repair.

## Hardware: CDJ-3000 eDB history on an app-initialized stick

A CDJ-3000 writes play history to both databases on a `dbVersion` 10000 stick
and to the PDB only on a 1000 one; the CDJ-2000NXS2 writes the PDB only
(`docs/eDB.md`). `initialize_usb` now writes 10000, as rekordbox 7 does. Not
yet tested: play a few tracks on a CDJ-3000 from a stick the app initialized
and exported, and check that `history`/`history_content` gain rows and that
the app's history sync leaves the CDJ's eDB sessions matching the PDB's. Also
untested: whether the CDJ-3000X behaves like the CDJ-3000, and whether
rekordbox 7 imports the app's 10000 stick as before. Sticks initialized
before this change stay at 1000; nothing bumps them.

## Possibility: copy cues added on a CDJ back to the library

Cues added on a CDJ don't reach a library track that already has cues:
`import_anlz_cues_for_track` (`backend/src/service/cues.rs`) skips those. The
next export then replaces the stick's cues with the library's
(`ensure_analysis_bundle_ppth` in
`backend/src/service/export_helpers/export_paths.rs`), so the CDJ's cues are
lost. Found by reading the code; the loss itself hasn't been seen on a stick
yet, but the CDJ side is now known (below).

Idea: when a track's cues on the stick have changed since the last export,
replace the library track's cues with the stick's, all of them, with no
cue-by-cue merge. CDJ removals then carry over too.

- Export saves the ANLZ cue list it wrote for each track on that stick, and the
  stick's list is compared with it. `cueUpdateCount` can't be used: the CDJ
  doesn't touch it (below).
- "The `.EXT` changed" isn't a cue change either: the CDJ also rewrites the
  `.EXT` of tracks it only played, to add `PVB2`. Compare the cue lists.
- Ask when the track was also edited in the library since the last export: a
  rewrite would lose those edits, and "local edits win" is the rule today.
- The import's time shift for transcoded files still applies.

Checked on a CDJ-2000NXS2 (firmware 1.87). The app exported at 15:58, and the CDJ's own writes
are the files dated 2024-01-01 02:00, since it has no clock:

- `export.pdb` and `exportLibrary.db` are untouched. The eDB still has no `cue`
  rows and a NULL `cueUpdateCount` for every track.
- "Horse On Wheels" (`P051/00018F1B`) got two hot cues, A at 23 ms and B at
  9620 ms. They were written to both the `.DAT` (`PCOB`) and the `.EXT` (`PCOB`
  plus `PCO2`, colour 0), and the `.EXT` also got a `PVB2` tag. The `.2EX` was
  left alone.
- "Dry Your Eyes" (`P04C/00014CD0`) only had its `.EXT` rewritten, to add
  `PVB2`. Its cue lists are still empty.

Still unchecked:

- Memory cues. None were found on the stick, so the player may write them
  differently.
- Loops, cue comments and colours from players that have them.
- Other models: a CDJ-3000 or a player that reads `exportLibrary.db` may update
  `cueUpdateCount` or the eDB `cue` table as well.
- Re-exporting the stick to see the CDJ's cues get replaced.

## Hardware glance: Engine library from a stick without a PDB

On a stick with only the eDB, the Engine DJ library is written from the eDB,
and its PDB import counter (`lastRekordBoxLibraryImportReadCounter` /
`pdbImportKey`) is NULL, since there is no PDB for the player to import. No
player has read such a library yet. Next time an eDB-only stick is near the
Mixstream Pro, check that it opens the library without importing anything
and shows the tracks, playlists and cues.

## Per-USB key notation

Today the app writes a track's key as the track carries it, in whatever
notation (classic, Camelot, Open Key, odd spellings like "9d (A♭)"). Export
reuses a key row only for the same spelling: the PDB also merges sharp/flat
spellings (`key_names_match` in `pdb_export.rs`), the eDB matches the name
without case only (`find_key_id_by_name` in `edb.rs`), so an app-written eDB
can hold `Dbm` and `C#m` while its PDB has one row. Cue/BPM/key edits on the
USB follow the PDB rule. Diagnostics treat notation-only differences as equal
(`same_key_any_notation`). The app's key notation setting only changes what
the app shows.

rekordbox keeps one key row per spelling too: sticks exported from several
libraries carry the same key twice or more (one has all 24 keys in both
Camelot and classic, another `Bm`/`10A`, `C`/`Cmaj`, `Bb`/`A#`). Key rows
are what the CDJ's key browse menu lists, and it most likely doesn't combine
them, so the menu shows one key under several names and browsing one misses
the tracks filed under the others. Check on a CDJ: browse by key on a stick
holding one key in two notations.

Idea: a key notation setting per USB (classic or Camelot, kept in
`drive.json` with its audio formats), what export writes. Export converts a
parseable key to the stick's notation and reuses the row of that name, so
each key has one row in both databases; an unparseable key is written as is.
Default: classic for a stick the app initializes, else the notation most of
its key rows use. Open: whether Repair USB merges a stick's existing doubles
into its notation, whether changing the setting rewrites the key rows the
stick has, and whether Open Key is a third choice. `parse_key_pitch_mode`
(`pdb_export.rs`) repeats `key_notation::camelot_position`; fold them when
this is built.
