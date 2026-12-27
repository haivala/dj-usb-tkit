# Diagnostics and Repairs

This document describes the USB check, Check files, and the repairs
implemented by this repository.

## How Diagnostics and Repairs Work

Selecting a USB runs the check (`run_usb_diagnostics`). It reads only the PDB
and the eDB, and compares their playlists (see "What Strict Parity Means"). It
writes nothing to the USB.

![Health & Diagnostics: a USB that's ready to play, and what Check files reads](assets/usb-diagnostics.png)

The result shows under Health & Diagnostics on the USB Browser page, as a
health card:

- a headline: **Ready to play**, **Needs repair** or **Needs your
  attention**;
- what players show because of each problem found, one line each, in player
  terms ("N tracks show no waveform"), never fix names or table numbers;
- under "Needs your attention", what no repair can fix, such as a drive
  partitioned unlike [USB_PREPARE.md](USB_PREPARE.md) or a missing audio file
  of a track in a history playlist;
- notes that are no problem for the USB, such as an Engine DJ library that is
  behind, with the button that deals with it ("Write Engine DJ Library Now");
- **Repair USB**, only when the USB has something a repair fixes;
- what the check didn't read (the audio files under `Contents/` and the
  analysis files under `USBANLZ`), with a **Check files** button.

The individual checks sit under a collapsed **Technical details**, grouped
into Drive (only for a USB device), Databases (PDB, eDB and Engine DJ side by
side), Library and Low-level, followed by the per-playlist comparison table:

![Health & Diagnostics: the checks under Technical details, grouped by area](assets/usb-diagnostics-details.png)

**Check files** (`check_usb_files`) runs the check plus what reading the
stick's files finds: missing, moved and unlisted audio, empty or damaged
analysis files, outdated beat grids and waveforms.
It writes nothing either.

**Repair USB** (`repair_usb_diagnostics`) backs the databases up, runs every
fix Check files finds, in the order under "Repair Flow", and then checks the
USB again; the card then lists what was repaired and what failed. There is no
selection: a fix that is found runs. When the repair would add unlisted audio
to a new playlist, it first asks for that playlist's name.

**Rediagnose USB** next to the page title runs the check again.

## What Strict Parity Means

A USB export is really two separate databases that both have to be trusted:
`export.pdb`, the PDB, for older players, and `exportLibrary.db`, the eDB, for
newer ones; desktop DJ software validates both. See
`docs/PDB.md` "How PDB Works" and `docs/eDB.md` "How eDB Works" for why the
app keeps both instead of one.

The check's database checks ask whether *each* database, taken on its own,
looks structurally sound and playable. Its playlist comparison asks a
stricter, narrower question: does
eDB's view of the library — playlists, membership, order, per-track
metadata, media/analysis paths, dictionary-id resolution — match PDB's view,
field for field. See `## Diagnostic Scope` below for exactly what each part
checks.

These can disagree. A USB can play back correctly on the exact hardware you
tested (passing the database checks) while still failing strict parity —
for example, eDB has a playlist entry PDB doesn't, or a track's BPM differs
between the two files. That gap might not visibly break playback on the one
player you tried, but it is a real divergence: since different players treat
different files as authoritative, the same USB can behave differently
depending on which one it lands on. Strict parity exists to catch that class
of problem before it surfaces as a hardware-specific bug report.

The comparison only reads. `upgrade_export_data_to_strict_parity` is the
repair that reconciles differences by
merging and rewriting both databases to match — see "Repair Flow" below.

## Diagnostic Scope

The check (`run_usb_diagnostics`, and Check files with it) covers these
areas:

| Area | What it checks |
| --- | --- |
| USB drive | Only when the selected folder is exactly the mount point of a USB device; a folder used as a USB, or a folder on a stick, gets no check. Warns when the drive differs from [USB_PREPARE.md](USB_PREPARE.md)'s layout: a filesystem other than FAT32 or HFS+, a partition table other than MBR (or none), the USB not being the drive's first partition or the drive having more than one, and a filesystem under 90% of its partition. Linux reads `/proc/mounts`, udev's database and sysfs, all without root; Windows and macOS check only the filesystem type. The Event Log names each difference. No repair: it is listed under "Needs your attention" |
| PDB integrity | `export.pdb` exists, parses, has expected header/page state, and has parseable playlists/history |
| eDB access | encrypted DB can be opened, required tables can be read, and history counts can be inspected |
| Contents integrity | PDB and eDB indexed media-path sets agree at DB level, matched by the same path key as Check files' raw audio coverage (a playlist's folder names and name joined by `" / "`, ignoring case and extra spaces, `PlaylistPath::key` in `backend/src/usb_playlist_path.rs`) |
| Analysis integrity | PDB/eDB analysis-path references exist in database rows |
| Shared analysis files (under Analysis integrity) | Database-only: warns when several PDB track rows point at the same analysis bundle, so players can show one track's waveform and beat grid for another. The Event Log lists each bundle and its tracks. Points to `update_app_analysis_files`; Check files also reads each bundle's `PPTH` (see "Analysis file ownership") |
| Beat grid format (under Analysis integrity, Check files only) | Warns about tracks whose latest export on the stick was written by an app version before 0.3.7 (an export-log record without `appVersion`) and whose `.DAT` still has the old `PQTZ` header. Only those tracks' `.DAT` files are read, and only their first 4 KB. Passes with "no tracks on this USB were exported by this app" when the stick has no export log. When the log can't be read, every track's `.DAT` is checked (first 4 KB each) instead. The window gives the count and links to the Event Log, which names each track. Points to `update_app_analysis_files` or a re-export |
| Long-track waveforms (under Analysis integrity, Check files only) | Warns about tracks at least as long as analysis up to 0.6.6 decoded (24M samples, about 9 minutes at 44.1 kHz) whose waveform it drew stretched: the stick's export log lists them in an export by 0.6.6 or earlier and in no `waveform-redrawn` record (see "App-written analysis files"). Reads only the export log and the PDB or eDB; works on a stick with either database. The window gives the count and links to the Event Log, which names each track. Points to `update_app_analysis_files` |
| Playlist resolution | playlist rows resolve to tracks across PDB and eDB |
| Engine DJ library | By the USB's "Engine DJ library" setting (`docs/ENGINE_DJ.md`). Off: a passing note, "Not on this USB" (turn it on before using the USB in an Engine player) or, with a library, that this app leaves it as it is. On: warns when `Engine Library/Database2/m.db` is missing, or its `lastRekordBoxLibraryImportReadCounter` differs from the `export.pdb` header sequence (e.g. after an export from rekordbox itself); the next export updates it. The health card shows it as a note, not a problem, with a "Write Engine DJ Library Now" button that writes it at once. Not a repair fix |

The automatic check is deliberately DB-focused: it reads no file under
`Contents/` or `PIONEER/USBANLZ`. Check files reads them, and so do the
repair's own detectors.

The playlist comparison checks:

| Area | What it checks |
| --- | --- |
| Playlist identity | every playlist is in both PDB and eDB, matched by its folder path and name, so same-named playlists in different folders are different playlists. The ids may differ: rekordbox numbers each database's playlists separately, so a playlist its sync recreates gets a reused id in the PDB and a new one in the eDB |
| Empty folders | an empty playlist folder (no playlist anywhere below it) that only one database has, matched by folder path like playlists: shown as "playlist folders are missing on some players". A folder holding playlists isn't counted, since its playlists are reported. Same-named folders under different folder paths are different folders |
| Playlist membership | tracks only in PDB, tracks only in eDB, and PDB entries beyond the eDB's count for a track (a track may repeat; a repeat the app doesn't have is stale) |
| Playlist order | common entries appear in the same order within a playlist, and each playlist sits in the same place in both databases' playlist list: its position among the playlists both have in its folder, by PDB `t07.sort_order` and eDB `playlist.sequenceNo` (the values themselves may differ, as rekordbox writes them); both dimensions are reported together as "Playlist ordering parity" |
| Track metadata | title, artist, album, key, track number, BPM, duration |
| Paths | media path and analysis path parity |
| Artwork | artwork presence on both sides |
| PDB dictionaries | artist, album, key, and artwork ids resolve when linked metadata exists |
| Raw audio coverage (Check files only) | "Indexed audio file presence": every path a PDB track row or eDB `content` row holds exists under `Contents/`, and every audio file there is held by one of them. Paths match exactly except for a trailing space before the extension and letter case (FAT32/exFAT); a `-1`/`-2` suffix makes a different file, since rekordbox can write a track twice as `Track.mp3` and `Track-1.mp3`. The repair's audio fixes use the same scan |
| Rating and colour | a playlist track's star rating and colour match between the eDB and its PDB row (bytes 89/88). A mismatch is a warning: the "Track details" row and the overall parity status show Warn, not Fail. The playlist is counted for "Upgrade Export Data To Strict Parity", which carries the eDB's values into the PDB |

Every finding of the comparison has a repair or an entry under
"Unsupported and Manual Cases", and one Repair USB leaves it clean.

Strict parity can match tracks by normalized media path, analysis path, metadata
fallback, or id fallback depending on which data is available.

## Repair Flow

`repair_usb_diagnostics` (`{ usbRoot, unindexedPlaylistName? }`) runs the
check and Check files' detectors, then builds the repair catalog from what
they find. Every fix found runs; the request selects none.

![A damaged USB: what players show, Repair USB, and Check files for the audio and analysis files](assets/usb-check-files.png)

When `add_unindexed_audio_playlist` is found and the request has no
`unindexedPlaylistName`, nothing is written: the answer carries `nameNeeded`
(the message and the default name, `Unindexed`), and the app asks for the
name in a dialog, then sends the request again with it. Cancel repairs
nothing.

Otherwise:

- database backups are created before repair writes;
- the damage repairs run first, in this order: `repair_pdb_truncated_table_chain`,
  `repair_pdb_torn_growth_pages`, `repair_pdb_damaged_page_headers`,
  `merge_damaged_track_rows`, `rebuild_damaged_track_rows`,
  `repair_damaged_playlist_rows` and
  `remove_pdb_empty_duplicate_playlists`:
  - `repair_pdb_truncated_table_chain` because additive track appends hard-fail
    while a table's chain is unreachable;
  - `repair_pdb_torn_growth_pages` before anything grows the file, because its
    dirty-tail truncation boundary is computed once, up front, and would
    otherwise cut off rows written after it;
  - `repair_pdb_damaged_page_headers` because the writers and the parser read
    the live-row count;
  - `merge_damaged_track_rows` and `rebuild_damaged_track_rows` so that every
    later fix, strict parity included, works on repaired track rows: a damaged
    row's entries sit on its twin, and a missing database is rebuilt from
    repaired rows, never damaged ones;
  - `repair_damaged_playlist_rows` because strict parity refuses to write
    while a playlist row changed under it, and the empty-duplicate check
    compares the repaired names (it is detected on the tree as this fix
    leaves it);
  - `remove_pdb_empty_duplicate_playlists` because strict parity matches
    playlists by folder path and name;
- the other fixes follow: `fix_empty_analysis_files`, then
  `repair_pdb_t19_template_state` (before strict parity upgrade, so its additive
  write finds `t19` already counting the tracks and leaves it alone), then strict
  parity upgrade; all other structural PDB page repairs run *after* strict
  parity upgrade, and `repair_pdb_page_footer_transaction` is detected again on
  the PDB strict parity left;
- bookkeeping fixes (see below) run with every repair;
- the check and Check files remain read-only.

The answer carries applied, skipped and failed fixes, warnings, and
`diagnostics`: the check of the repaired USB, whose health card lists what was
repaired and what failed, in the same player terms as the symptoms.

## App-written analysis files

`update_app_analysis_files` only touches bundles this app wrote, and never
rekordbox's own, even for a track in the library (rekordbox-exact). The
chunk layout can't tell them apart, so each finding is one only an app
bundle can have. The waveform checks below only look at tracks the stick's
export log lists (any export, any machine): a track it doesn't list came
from rekordbox. A track whose library BPM came from rekordbox
(`bpm_analyzer = "rekordbox"`) has rekordbox's bundle, which export copied
as it was, so it never needs a new waveform. Nothing is decoded to find
them:

- shared bundles and bundles without a `PPTH` (see "Analysis File
  Ownership");
- a beat grid in the pre-0.3.7 format, which only an export from those
  versions wrote (the export log says which tracks; see "Beat grid format");
- an MP3 `PVBR` with a zero sample total (app bundles from before 0.3.7;
  rekordbox's always have the total);
- a waveform a USB repair drew up to 0.6.6: 2,400 bins stretched to the
  detail length (`peaks_to_levels`), so its `PWV3` is constant over each of
  the 2,400 index buckets. rekordbox and analysis draw each entry from its
  own stretch of audio, so theirs never are. A track under about 18 s has
  too few entries to tell, and a waveform that hardly changes from bin to bin
  (silence) isn't told apart either; both are left alone;
- a waveform stretched by analysis up to 0.6.6: a track at least as long
  as analysis then decoded (24M samples, about 9 minutes at 44.1 kHz; the
  PDB's or eDB's length and sample rate) whose latest record in the stick's
  export log is an export without `waveformsSynced`: every export by 0.6.6
  or earlier, from whichever machine (`waveforms_maybe_stretched`). Such a
  waveform has the right length and entry count, only its content is the
  first 9 minutes spread over the track, so the bundle alone can't tell; and
  each install has its own `masterDbId`, so the row can't either. Exports
  from 0.7.0 on put the library's waveforms on every bundle they write or
  reuse (`ensure_analysis_bundle_ppth`) and mark their record
  `waveformsSynced`, so exporting again clears a track. Once the repair has
  replaced a track's waveform it appends one `waveform-redrawn` record (its
  own `mode`) listing the tracks, which clears them too; every reader of
  exports skips those records. Check files' "Long-track waveforms" check
  (under Analysis integrity) reports the same tracks.

The new waveform comes from the library track the stick's track is, matched
exactly: the track export wrote that file from (the row's
`masterContentId` in `track_export_identity`; `<id>:<format>` is that
track's transcode, whose own waveform bundle is used), else the library
track at the same file, else the one with the same content (size, title,
artist) and length, when only one has it. Anything looser counts as not in
the library: a wrong match would write another version's waveform for good.
A library track without a waveform yet is analyzed first by library
analysis (its coordinator, so its worker cap and pause apply); a transcode
whose waveform bundle is gone gets it drawn from its file. Neither finding
needs the library: a track that isn't in it gets its waveform drawn from the
stick's audio by the
analysis pipeline, with the stick's BPM, in the same analysis queue
(`analyze_audio_files`); it isn't added to the library.
Only the waveform chunks change (`PWAV`, `PWV2`…`PWV7`, `PWVC`): BPM, beat
grid and cues stay what the stick's databases and players have, since
changing them is export's job.

This depends on every library bundle's waveform being current: a change to
how waveforms are drawn has to clear or redraw the library's outdated ones,
as the `0.6.7-long-track-waveforms` migration did.

## Current Repair Catalog

The current code can propose these repair IDs:

| Repair ID | Applies to | What it does |
| --- | --- | --- |
| `upgrade_export_data_to_strict_parity` | PDB and eDB playlist parity failures, including playlists whose only difference is artwork presence or a track's rating/colour; a USB that has only one of the two databases | Creates a missing PDB or eDB as `initialize_usb` does (see "Missing database" below), merges playlists from both databases (matched by folder path and name), keeps their folders, creating any folder the other database lacks (empty ones too), preserves membership from both sides, rewrites PDB and eDB through the export writers, drops PDB playlist-entry rows beyond the eDB's count for a track (a track's repeats in the eDB are kept as they are), and puts eDB playlists and folders in the PDB's `t07.sort_order` order, numbered 0..n per folder (folders and playlists together) as rekordbox numbers them |
| `fix_empty_analysis_files` | empty USB analysis files with resolvable source audio | Draws `DAT/EXT/2EX` bundles for the affected analysis directory with the library's analysis pipeline (`analyze_audio_core`, `write_track_bundle`): the waveform at detail resolution over the whole track, the track's PDB/eDB tempo kept with its first beat placed from the audio (a tempo detected when the databases have none), rekordbox's MP3 seek index and, as repairs always have, a FLAC's `PVB2`. The audio is analysed in the one analysis queue (the coordinator's, after whatever is waiting, under its worker budget; paused and cancelled with it). A track whose audio has no known length is reported as failed |
| `update_app_analysis_files` | tracks whose analysis bundle this app wrote and that is out of date (see "App-written analysis files") | Gives each what it lacks, in one pass: a waveform in place of a coarse or stretched one (from the library's bundle, else drawn from the stick's audio by the analysis pipeline), a bundle of its own when it shares one (the next free `ANLZnnnn` in its hash folder, drawn from its audio with its PDB tempo, with the library track's cues when the library has it, moved by a transcode's offset; its PDB row and eDB `analysisDataFilePath` point there; marked in the Event Log), the `PPTH` naming it, the beat grid in rekordbox's format (rebuilt from the grid it holds, beat times within 1 ms; a grid that isn't one constant tempo is skipped with `usb.repair.beat-grid.skipped`) and an MP3's `PVBR` (as the MP3 seek data has always been built: byte for byte as rekordbox, a file that can't be reproduced exactly skipped with `usb.repair.seek-data.skipped`, remembered, and listed as unsupported by later file checks). BPM, beat positions, cues and what players wrote (`PVB2`) are kept. A track that fails is named with `usb.repair.app-analysis.failed`; the others are still done. Re-detected at apply time, so bundles regenerated by `fix_empty_analysis_files` in the same pass are covered. Runs before `fix_bpm_key_mismatch` |
| `fix_bpm_key_mismatch` | tracks whose eDB `content.bpmx100` or key differs from the PDB `tempo_x100` / key, or whose ANLZ beat-grid tempo (`.DAT`/`.EXT`) differs from the PDB tempo. The automatic diagnosis shows only the database part, as the "BPM/key consistency" check under Analysis Files; the ANLZ files are read only by Check files and the repair | Rebuilds `PQTZ`/`PQT2` from the PDB tempo and length (the audio file's own length when the PDB has none; with neither, the grid is left alone and a warning names the track) with `apply_analysis_edits_to_anlz` (keeping the bundle's first beat, cues, waveforms and any rekordbox `PSSI`), and sets eDB `bpmx100` and `key_id` from the PDB (key names match sharp/flat-insensitively, as on export). Mismatches are re-detected at apply time, so one pass leaves nothing behind. A track using a bundle that isn't its own (shared, not the owner) is left to `update_app_analysis_files`, which gives it its own: rebuilding the grid for it would break it for the owner, and the next scan would flag the owner |
| `add_missing_flac_seek_data` | FLAC tracks whose `.EXT` has no `PVB2`. Only the bundles are read for Check files | Parses each FLAC on the USB and appends `PVB2` to the `.EXT`. For long tracks about 98% of its entries match rekordbox's (the rest are one frame later). From 0.7.3 analysis writes the same `PVB2`, so this fix finds only bundles from older app versions or other software. Bookkeeping (see below): no player is known to need `PVB2`, so it runs with every repair and is never a finding. Files that don't parse cleanly are skipped and named in the Event Log when it runs, and are no finding either |
| `repair_pdb_string_alignment` | `t00` track or `t03` album rows with a long-form string slot (UTF-16 `0x90` or long ASCII `0x40`) that isn't 4-byte aligned: MIPS CDJs freeze or give communication errors while browsing, or (misaligned long ASCII comments) as soon as the track list opens. Shown as the "Track/album string alignment" check under Contents integrity | Re-encodes each track and album row with the same content through the current, aligned encoder and relocates it, in one PDB write. One pass leaves nothing flagged. Misaligned artist names go through `repair_pdb_artist_name_layout`. Nothing else rewrites these rows: until the fix is applied, diagnostics keeps the check (and the "Older Pioneer players" line) at FAIL |
| `repair_pdb_artist_name_layout` | `t02` artist rows whose name isn't where rekordbox puts it: a short ASCII name not at offset 10 (written by app versions before 0.4.1, which put every name at 12), or a UTF-16 name not 4-byte aligned. Shown as the "Artist name layout" check under Contents integrity. CDJs read the ASCII rows fine, but an Engine DJ player's own import of `export.pdb` shows those tracks without an artist | Re-encodes each row with the same id and name (ASCII at 10, UTF-16 at 12) and relocates it within `t02`. One pass leaves nothing flagged |
| `repair_pdb_header_compatibility_field` | PDB header bytes `0x10..0x14` | Writes only that 4-byte field to the built-in compatibility value `5`. Bookkeeping (see below): it runs with every repair. A value rekordbox writes (`1`, `4`) is no warning; any other value is the check's "PDB header compatibility" warning, which makes the USB need a repair. A local backup snapshot's value is never used |
| `repair_pdb_page_footer_transaction` | data pages whose `u5`/`num_rl` don't follow their own `tranrf` (docs/PDB.md, "The transaction rule"): rekordbox 6 crashes or loses its playlists on its next export. Older app versions left these on rekordbox's pages. Shown as a FAIL "PDB page headers" check | Sets `(u5, num_rl)` from the page's `tranrf`. A group whose `tranrf` an old repair filled from `rowpf` gets its copy dropped first when other groups still hold rekordbox's own bits; a page with no `tranrf` bit at all gets the table's fresh-write shape. A page that follows the rule is never touched. Re-detected after strict parity |
| `repair_pdb_damaged_page_headers` | data pages a crashed rekordbox write left with flags other than `0x24`/`0x34` (`0x10`) or a live-row count that doesn't match `rowpf`. Shown as a FAIL "PDB page headers" check | Sets flags `0x24` and the live-row count to the number of `rowpf` bits. Runs before strict parity |
| `merge_damaged_track_rows` | a track row whose path or title holds NUL runs from a crashed rekordbox write and whose file is missing, next to exactly one intact row for the same audio: same file size and duration (and, in the eDB, the same rekordbox `masterDbId`/`masterContentId`), with its file present and its path fitting the damaged one (each NUL run stands for up to as many characters). Each database is matched on its own | The row in a play history stays (a CDJ may have played rekordbox's newer copy); when both or neither are, the earlier row (lower id) stays, since it was written before the crash and the newer one is rekordbox's copy. The other row's playlist and history entries move to it (a playlist entry is dropped where the playlist already holds it; history is never dropped), then the other row is deleted, in both databases. When the damaged row is the one that stays, `rebuild_damaged_track_rows` gives it its twin's path and undamaged strings. Merged rows are left out of the missing-audio fixes. A damaged row without exactly one twin goes to `rebuild_damaged_track_rows`. Runs before strict parity |
| `rebuild_damaged_track_rows` | a track row with NUL runs from a crashed rekordbox write (or an emptied path) and no twin for `merge_damaged_track_rows`, in either database on its own: (a) its path is damaged and the stick still identifies its file, or (b) its path is intact and the file is there but another string is damaged | (a) Finds the file from: the stick's files no intact row of that database points at, with the row's file size, whose path fits the damaged one (each NUL run stands for up to as many characters; a path without its extension was cut short); the `PPTH` of the bundle an undamaged analysis path names; the newest backup PDB's row with the same id (PDB rows); the other database's one intact row with the same size and duration. A source only counts when it names such a file; the row is rebuilt when the sources together name exactly one file and no other damaged row names it. Works without an eDB. (b) and (a) then rewrite every damaged string: path and file name from the file, others from the other database's row for the same file where that string is undamaged, else the title from the file's tags (or name) and the analysis path from the bundle whose `PPTH` names the file, the rest emptied. Ids, numbers, playlist and history entries stay. A row no source repairs is still damage rekordbox breaks on, so it doesn't stay as it is: with its path intact (its file missing) its other strings are repaired the same way, the rest emptied; with its path lost (NUL runs or emptied) it is removed from that database with its playlist entries (`usb.diagnostics.damaged-track-removed`), or, when it is in a play history, kept with the NULs dropped from every string (`usb.diagnostics.damaged-track-kept`). After this fix no crash-damaged track row is left, so strict parity never rewrites one. Runs before strict parity |
| `repair_damaged_playlist_rows` | playlist-tree (t07) rows a crashed rekordbox write damaged, in the PDB: (a) two live rows with the same id where only one was touched by the page's last write (`tranrf`), and, when there is an eDB, it has a playlist whose name the other row's name fits; (b) live names with NUL runs | Playlists are matched by name only, in any folder, since the PDB and the eDB number their playlists on their own. (a) Removes the half-written row (the one in the last write); the earlier row stays. The two shared one list of entries, so strict parity adds the half-written playlist back from the eDB when the eDB has it; without an eDB it is lost, and the Event Log says so. (b) Gives the name back from the first source with exactly one name that fits (each NUL run stands for up to as many characters, the rest in full): the eDB's playlists, the backup PDBs' (newest first), the tree's deleted rows, the app's playlists last exported to this USB. When more than one fits, names other playlists already have don't count, and rows are resolved in passes; a row all of whose fitting names are taken is a copy and gets the first of them, so `remove_pdb_empty_duplicate_playlists` (detected on the repaired tree) removes it when it is empty. With no fitting name, drops the NULs and says so in the Event Log. Renames in place when the name encodes to the same length, else writes a new row with the same id, parent and sort order. Live rows sharing an id that this can't decide (the last write touched both or neither, or no eDB playlist fits) get a `usb.diagnostics.playlist-id-shared` warning and are left alone. Runs before strict parity |
| `repair_pdb_stale_sentinel_btree` | sentinel pages with stale B-tree entries | Resets the sentinel B-tree index area to the empty state |
| `repair_pdb_ec_data_page_conflict` | table `empty_candidate` pointer aliasing another table's data page | Assigns each conflicting table a new empty candidate beyond the current file tail and updates `next_unused_page` |
| `repair_pdb_torn_growth_pages` | torn additive-growth write left by an interrupted export (e.g. USB disconnected mid-write) | Zeroes `empty_candidate` page(s) that hold garbage instead of a blank reusable page, truncates any never-populated file tail beyond `next_unused_page`, and recomputes `seqdb` |
| `repair_pdb_t19_template_state` | the PDB has tracks but its `t19` page does not match them and the eDB's `property` row: still the empty-device template (one sealed row, flags `0x24`, `u5=1`, `rowpf=0x0001`; older players show 0 tracks), or a ring whose newest row id is not the track count (an older build always wrote ids `0..1`; older players show 1 track and can hang on a communication error) or whose version or name is not the eDB's (a ring keeps its own date and colour). Shown as a WARN "PDB history page" check in the PDB section (the players show a wrong track count but still work), and in the overview as older players showing 0 or 1 tracks | Rewrites the page as the ring rekordbox keeps for the PDB's track count and the eDB's `property` row (`docs/PDB.md`, "`tt=19` activation") and marks it active (flags `0x34`, `u5=2`). Also points the `t19` sentinel's B-tree at that page, as an export does; touches no other page. A page a player has added rows to is left alone, as is a `t19` with more than one data page (rekordbox's, after a rename). Re-checked at apply time, so a second run is a no-op |
| `repair_pdb_truncated_table_chain` | a table's declared last page is beyond the physical end of the file (interrupted export left growth pointers ahead of the actual written data) | Points the table's `last`/`empty_candidate` fields back at the real last written page (found by walking the chain to the last page that still holds live rows — a trailing all-zero reserve page linked in by the interrupted write is skipped); does not touch page content. Applied before strict parity, since additive track appends hard-fail while the chain is unreachable |
| `relink_moved_audio` | a referenced file is missing while the same track sits unindexed under another path (renamed file, moved or re-cased folder) | Pairs missing references with unindexed files of the same audio format by content fingerprint (size + title + artist), else by file name; only one-to-one pairs. Rewrites the PDB track row's path/file name/size in place (same id), updates the eDB `content` row's path, and the bundle's `PPTH`. Applied before the two fixes below, which only see unmatched items |
| `add_unindexed_audio_playlist` | audio files under `Contents/` not indexed by PDB/eDB (e.g. databases restored from an older backup), matched by exact path like Check files' indexed-file presence check | Additive export of a USB-only playlist named in the fix's row (`Unindexed` unless changed; an existing playlist of that name is appended to): tags read from each file, BPM/first beat/cues from the file's canonical ANLZ bundle (bundle reused, not rewritten). A file without a bundle is analysed as a new library track is (the analysis pipeline, in the one analysis queue: BPM, first beat, waveform, and the key when its tags have none) and gets one; only a file that can't be analysed is added without. Each track's eDB `dateCreated` and PDB date added are the day of the repair. Written through the export's own path (`write_edb_playlists_in`, then `write_pdb_playlists_in`, into whichever databases the stick has) and recorded in the export log like an export, so its tracks count as this app's. Nothing is copied or deleted |
| `remove_duplicate_audio_copies` | an unindexed audio file under `Contents/` that is a byte-for-byte copy of an indexed file in the same folder (e.g. `Track.mp3` next to the exported `Track-1.mp3`) | Deletes the copy after comparing it with the original again; the indexed track and its playlists, cues and analysis are untouched. These files are taken out of `add_unindexed_audio_playlist`, so the same track is not added twice. |
| `remove_missing_audio_references` | PDB track rows or eDB `content` rows whose audio file is missing from the USB, by Check files' presence scan | Removes the eDB `content` rows and their `playlist_content` links, and the PDB playlist entries, track rows and now-unused artwork rows. Paired references are relinked instead; tracks in a history playlist are never removed (see below) |
| `remove_stray_tracks` | PDB track rows that no PDB playlist or PDB history session holds, and eDB `content` rows that no eDB playlist or eDB history session holds; each database is checked on its own. Covers tracks only one database lists (Check files counts them as missing on some players) and the extra rows of a file a USB exported from several rekordbox libraries keeps once per library | Removes those rows: eDB `content` rows with their unused `image` rows, PDB track rows with their unused artwork rows. Detected again after strict parity and the history sync, which may give a track a playlist or a history session. Audio, analysis and artwork files are never deleted. Runs in database-only jobs too |
| `sync_play_history` | a play history session (`HISTORY NNN`) one database has and the other lacks, or has differently on the tracks both databases have. Both databases' sessions are matched by session id, as USB History does; the PDB's copy wins when it has tracks, else the eDB's | Writes the winning copy to the other database, on both as the earlier fixes left them. Tracks are linked by audio path, never by id, since the two databases number tracks on their own (an eDB session a player wrote with the PDB's track ids is just a differing copy); an entry whose track the other database lacks is left out of that copy and doesn't count as a difference. The eDB gets a new `history` row or its session's `history_content` replaced. The PDB only ever gets sessions appended, as a CDJ writes them: a fresh `t11` page per session and fresh `t12` pages for its entries (`docs/PDB.md`). A session with no track the other database has is not copied. A played track only one database has (played from outside any playlist) is first copied to the other as a track in no playlist, so no session leaves it out. Runs after the fixes that add or remove tracks and before the analysis fixes, whose findings already count the tracks it copies, so those get their analysis and seek data in the same pass. Needs both databases; the rebuild of a missing database runs the same sync |

### Bookkeeping

Some state real rekordbox exports carry is bookkeeping: players and
rekordbox read a stick fine either way and this app's exporter works on top
of it. These fixes are bookkeeping:

- `repair_pdb_stale_sentinel_btree`
- `repair_pdb_header_compatibility_field`
- `add_missing_flac_seek_data`: rekordbox writes `PVB2` for every FLAC, but
  FLACs without it play and seek fine on the players tested

Diagnostics report rekordbox's shapes as Pass, and they are not detected
issues. Check files still finds them, so tests can assert that the writer
never produces these shapes, but neither the health card nor Technical
details shows a line for them, and every repair runs them alongside the other
fixes, detected again on the PDB as the other fixes left it. A header value
rekordbox doesn't write is the check's own warning, not this fix's.

rekordbox's own page footers and flags are not bookkeeping to normalize: a
rekordbox page carries whatever transaction last touched it, `0x34` flags occur
on any table, and tombstoned rows keep their ids. The app leaves all of that as
it is. Rewriting it to the writer's fresh-write shapes, as older versions did,
made rekordbox 6 crash on its next export (docs/PDB.md, "The transaction rule").

## Unsupported and Manual Cases

Some findings intentionally do not have automatic repairs:

| Finding | Behavior |
| --- | --- |
| USB drive partitioned or formatted unlike [USB_PREPARE.md](USB_PREPARE.md) | listed under "Needs your attention"; the app doesn't format drives. Back up the stick, reformat it as that page describes and copy everything back |
| malformed entries under `PIONEER/USBANLZ` | reported as unsupported; inspect event-log warnings and re-export affected tracks |
| playlist comparison unavailable | the check and the repair continue, but strict parity upgrade is not found, unless exactly one database is missing (see "Missing database") |
| both the PDB and the eDB missing | nothing to rebuild from; strict parity upgrade is not proposed. Initialize the USB and export again |
| an MP3/FLAC whose seek index can't be built (e.g. a large zero-filled region in the audio) | skipped by the apply, then reported as unsupported with the reason in the Event Log; a damaged file needs an intact copy |
| a track in a history playlist (PDB history or eDB `history_content`) whose audio file is missing | reported as unsupported; the track is kept so the play history stays intact. Copy the file back (the Event Log lists the paths) |
| indexed audio missing while `Contents/` holds no audio at all | reported as unsupported: a databases-only copy, not tracks to remove. Copy the audio back |

## Analysis File Ownership

A track's analysis bundle lives in `PIONEER/USBANLZ/Pnnn/<hash>/`, where the
folder is a hash of the track's USB path (`canonical_analysis_bundle_paths`).
Players find a track's bundle from its path, not from the database. The hash
is reduced to about 200,000 folders, so in a large library two tracks can land
in the same one. rekordbox then writes `ANLZ0000` for one and `ANLZ0001` for
the other, each naming its track in the `PPTH` chunk, which is how the two are
told apart. rekordbox reads an app-exported stick laid out this way correctly
(checked 2026-10-14 with three tracks in one folder and two in another); a CDJ
check is still open.

- Export picks the first `ANLZnnnn` in the hash folder that is free or already
  names the track (`analysis_bundle_paths_for_track`), and never reuses a
  bundle whose `PPTH` names another track. A bundle without `PPTH` is never
  taken over for a new track.
- The repair decides whose a bundle is with `scan_analysis_ownership`. The
  owner of a shared bundle is the track its `PPTH` names; else the one
  sharing track this app exported (its export wrote the current contents);
  else none, and every sharing track gets its own.

## Player Menu Behavior

Normal playlist export preserves PDB `t16`, `t17`, and `t18` and does not
rewrite eDB `menuItem`, `category`, or `sort` menu state.

Menu commands are separate from diagnostics repair:

| Command | Behavior |
| --- | --- |
| `update_usb_player_menu_config` | writes the menu to eDB `category` and PDB `t17`, or to the one the stick has; keeps required player menu kinds visible; never changes PDB `t16` |

## Strict Parity Upgrade

`upgrade_export_data_to_strict_parity` collects, merges and hands the result
to the export writers. The repair writes nothing itself:

- **Collect.** Parse the staged PDB once and read the eDB's playlists and
  every `content` row with its dictionary names (raw values; nothing is
  substituted for a missing one).
- **Merge** the playlists that fail strict parity, by the rules in
  "Merge rules" below. Every folder of each database goes into the other,
  empty ones included, so the repair also runs when only an empty folder
  differs.
- **Write once, all or nothing.** The eDB writer writes every merged playlist
  in one transaction; the PDB writer builds the new PDB in memory from the
  staged copy (same transaction's t19 property; duplicate playlist entries
  dropped); the staged PDB is written, then the eDB transaction commits. A
  failure before the commit rolls the eDB back and leaves the staged PDB as
  it was; a failed commit puts the old PDB bytes back. The repair run writes
  both staged databases back to the USB once, after all fixes.

The writers write only what differs. Merged tracks are handed over as not
exported from the library, so the export's own touches (cue rewrite, update
counters, `analysedBits`, `hasModified`, auto-load and KUVO flags, derived
dates) are skipped. A track whose merged values equal its rows leaves both
rows as they are: PDB track rows stay byte-identical, and a track keeps
its dictionary rows when they already name the merged value (see
`docs/USB_EXPORT.md`). A PDB track row that
has to grow is relocated with every byte the change doesn't touch kept.

Check files runs the same collect, merge and writers with the eDB
transaction rolled back and the PDB bytes dropped, so what it finds (rows
added and changed on each side) is what the repair writes, before the
structural prerequisites that run first.

Fixes that act on page or row targets (history page shape, table
write-pointer conflict, string alignment) detect their targets again on the
current PDB bytes at apply time, since strict parity and the audio fixes may
have rewritten it.

The strict repair converges on rerun. It does not compact PDB tables,
rebuild an existing PDB from scratch, or remove playlist membership that
exists on only one side.

### Merge rules

Every choice the merge makes about which value, row or order wins. Change
one only on purpose, and update this list with it.

**Which rows are one track**

- A USB exported from several rekordbox libraries can list one audio file
  as several rows, one per library, in the PDB and the eDB alike. That is
  rekordbox's normal shape, not damage: such rows are one track and share
  one analysis file.
- The newest row of a file holds its newest data: the eDB row with the
  highest `content_id` when the eDB lists the file, else the PDB row with
  the highest id.
- An eDB playlist entry pairs with its file's newest PDB row, and a PDB-only
  entry with its file's newest eDB row. Ids never pair rows or playlists
  across the databases: rekordbox numbers each database on its own.
- Paths match exactly first. Only when no row has the exact path do they
  match ignoring case (and a blank before the extension). rekordbox can list
  two files whose paths differ only in case, each with its own rows and
  analysis file.

**Track fields**

- Per field, a non-empty eDB value wins, else the PDB's. A side without a
  value never blanks the other. The eDB's rating and colour win whenever it
  has the track (0 is a rating).
- A track number of 0 is no number: a PDB row with 0 and an eDB row
  without one agree.
- Keys in different notations are the same key (`Em` and `9A`, `B` and
  `1B`): players show keys in their own notation, whatever the databases
  hold.
- Artist, album, genre and label names that differ only in case or
  punctuation are one name (`dictionary_name_key`): the PDB keeps one
  dictionary row for them. A name made only of punctuation, such as the
  album `=` or `-` rekordbox writes, is matched by its own text.
- A release date reads as `YYYY-MM-DD` where it can: rekordbox can write one
  as `20150316-01-01`, which the PDB's ten characters cut to `20150316-0`;
  both become `2015-03-16`. A release year is never left at 0 while another
  row of the same file has one; else it comes from the release date.
- A track without a title in either database gets its file name, without
  the extension, as its title.
- Artwork only needs to resolve on both sides (not the same file): a PDB row
  that has artwork keeps it, and a side without artwork takes the other
  side's exact path.
- A track the eDB doesn't have yet takes its creation date from the audio
  file on the USB, else its PDB date added. A 1970-01-01 date added or
  created is the placeholder an older strict parity repair wrote and counts
  as no date.

**Playlists and folders**

- Membership is the union: eDB members in eDB order, then members only the
  PDB has. Membership on one side is never pruned.
- Playlists are matched by folder path and name, ignoring case and extra
  spaces but not punctuation: `[CD 2]` and `CD2` are two playlists, as they
  are in rekordbox. Same-named playlists in different folders stay apart, and
  same-named ones in one folder become one. rekordbox doesn't allow two (it
  offers to overwrite the existing one), so two in one folder are left over
  from a damaged write or made by a user working around that, and merging
  them keeps every track. The first in the folder's order keeps its name and
  place and lists its own tracks, then the others' tracks it lacks, in their
  order; the others are removed from both databases. Parity shows such a
  folder's playlist with a "same-name copies" badge.
- Matched and PDB-only playlists keep their PDB playlist id, sort order and
  folder; eDB-only playlists keep their eDB folder and get a free id after
  the existing ones. A folder one database lacks is created there, empty
  ones too, found by name under its parent or added with the other
  database's id when free.
- The eDB's playlists and folders follow the PDB's order.
- A top-level eDB playlist the PDB has only inside folders the eDB lacks is
  a copy earlier versions of this repair flattened (they wrote every
  playlist at the top level, same-named ones merged): it is removed, and the
  PDB's playlists are written into their folders in its place.

**BPM and key** (`fix_bpm_key_mismatch`, a fix of its own)

- Every PDB and eDB row of a file gets the key of its newest row (the next
  newest with one when it has none) and the BPM of its newest row's analysis
  file beat grid (`.DAT`, else `.EXT`), else the newest row's BPM. Analysis
  files are never changed.

### Missing database

When the USB has only one of the two databases, the fix rebuilds the other:

- **Collect** first stages the missing database exactly as `initialize_usb`
  creates it: the full-shape PDB template, or the encrypted eDB with its
  schema and default rows. A local copy left from an earlier session is
  discarded first, so it never stands in for the USB's.
- Every playlist of the existing database is then merged into it, through
  the same merge and writers as above. The PDB's t19 follows the eDB's
  `property`, as on a first export.
- Check files finds the fix without counts; nothing is created until Repair
  USB runs it. If the rebuild fails, the created database is removed, and a USB
  that had no PDB is never left with an empty one.
- Once the playlists are in both databases, the play history is synced in
  the same pass (`sync_play_history_in_session`), so the rebuilt database
  gets the other's history sessions, linked by file path.
- Diagnostics show the missing database as a warning, not a failure. They
  skip the checks that compare the two databases or read PDB bytes, and
  check playlists, analysis references and beat grids from the database
  the USB has. On a stick without a PDB, that means the eDB.

### Track field table

`service/export_helpers/field_table.rs` lists which manifest field, eDB
`content` column and PDB track field carry the same value, for export and
the repair alike. Adding a field to `ExportManifestTrack` or
`PdbTrackRowData` doesn't compile until it is classified there, and a test
fails on any eDB template `content` column that is neither synced nor listed
as not synced.

Parity diagnostics report differences in the other synced fields (comment,
ISRC, genre, label, remixer, composer, release year and date, date added,
bitrate, sample rate, bit depth, file size) only as notes: the "Other track
field differences (note)" summary row and a per-playlist `field notes N`
label. They never fail parity, but Repair USB runs the strict parity
repair for a playlist that has them: its merge fills a value one side lacks
and makes both carry the eDB's otherwise. A 1970-01-01 date added or created
is no date (see "Merge rules"), so the other side's real date replaces it. The eDB's date added matches when
either of the PDB track row's two date slots holds it: rekordbox writes it to
the second and its collection date to the first (see `docs/PDB.md`). Names that are one
name by the merge rules aren't noted.

## Write gate

Every PDB write, whatever made it (fresh export, export onto a stick, mirror
export, repair, track or cue edit, playlist change, player menu), goes
through a `UsbWriteSession`, and its commit checks the staged PDB before
anything reaches the USB (`pdb_write_problems` in
`backend/src/service/repair/write_gate.rs`). The commit fails, and the USB
keeps both databases as they were, when the new PDB has a problem the old
one didn't:

- a page whose footer breaks the transaction rule (`docs/PDB.md`, "Page
  Footer Conventions");
- a damaged page header: flags other than `0x24`/`0x34`, or a live-row count
  that isn't the page's `rowpf` bits;
- a footer that runs into the page's rows;
- a track or album string where the players can't read it;
- a table chain that doesn't link from its first page to its last, ends past
  the file, or whose next free page isn't what its last page points at, or
  is another table's data; half-written growth pages;
- a header seq not above every page's seq;
- an index page that doesn't point at its table's pages;
- two live track or playlist rows with one id, or a playlist entry, folder or
  dictionary reference that names no row.

These are the shapes the repair detectors find, so report, repair and gate
share one detector each. A problem the stick already had doesn't stop a
write; the repairs handle those. Every PDB rekordbox wrote without crashing
passes the same checks with nothing to report
(`cargo run --features dev-tools --bin check_pdb_shape -- <export.pdb>`).
`backend/tests/write_paths_functional.rs` runs every write command on an
app-made stick and on one with rekordbox's page shapes and checks the PDB
after each.

## Implementation Anchors

| Area | File |
| --- | --- |
| the check and its health card | `backend/src/service/diagnostics/` (`run.rs` holds the entry points, `summary.rs` the card) |
| PDB/eDB playlist comparison | `backend/src/service/diagnostics/parity.rs` |
| repair catalog and apply flow | `backend/src/service/repair/` (`run.rs` drives one pass) |
| PDB/eDB field context | `docs/PDB.md`, `docs/eDB.md` |

The `diagnostics` module's PDB reads (integrity checks, playlist comparison) go through the local HDD staging
layer described in `docs/USB_EXPORT.md`'s "Local HDD staging" section, same as export. eDB access
is always staged transparently regardless of caller (`edb::open_edb_from_usb_root`/`open_edb_rw`).

The `repair` module's PDB/eDB reads and writes go through the same staging layer. Both databases are
staged when the USB is connected (`select_usb`). The PDB detectors (`detect_pdb_*`) take PDB
bytes, so a diagnostics pass reads the staged PDB once. A `repair_usb_diagnostics` request
works like this:

1. Read the staged PDB once into memory (`StagedPdb` in `repair/run.rs`). The page-level fixes
   (`apply_pdb_*`) patch those bytes, each on a copy that is kept only when the fix succeeds.
2. Fixes that read or write the staged PDB file themselves (strict parity, the audio and analysis
   fixes) get the current bytes saved there first and read back afterwards. eDB fixes share one
   connection on the staged eDB.
3. After every fix, save the bytes to the staged PDB and write both databases back to the
   USB, both or neither (`write_back_both_or_neither`). Both USB copies are first checked for
   changes made since staging. If the eDB write fails after the PDB was written, the PDB the USB
   held before is put back. On failure the staged copies are staged again from the USB, every
   applied fix is reported as failed ("not saved to the USB"), and the Engine DJ rebuild is skipped.

Analysis and audio files (ANLZ bundles, duplicate audio copies) are not staged: those fixes change
them on the USB as they run, before the databases are written back, so the databases never point at
a file that isn't there yet.
`update_usb_player_menu_config` is staged the same way but is a standalone operation outside the
apply-batch flow, so it backs up and flushes on its own.

## Verification

Relevant test areas:

- `backend/tests/diagnostics_functional.rs`
- `backend/tests/export_shape_parity_functional.rs`
- `backend/tests/write_paths_functional.rs`: every USB write command, run on an
  app-made and a rekordbox-shaped stick, leaves a PDB the write gate finds
  nothing in
- `backend/src/service/diagnostics/tests.rs` unit tests
- `backend/src/service/repair/tests.rs` unit tests
- [`backend/src/edb/tests.rs`](../backend/src/edb/tests.rs) unit tests
- `vanilla-ui/tests/e2e/usb_flows.spec.mjs`
