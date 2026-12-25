# USB Export

## How it works

Export goes to the selected USB; see [USB_CONNECT.md](USB_CONNECT.md) for selecting one, what the
playlist page shows while it's connected, and why Export is disabled while an export runs.

USB export writes selected local playlist content into DJ-player-compatible USB structures. The export path includes media copies, playlist membership, and analysis/artwork references required for player compatibility.

Export supports two playlist sync modes:

- `mirror`: exported playlist membership on USB is replaced with the current local playlist membership.
- `additive`: exported tracks are added to existing USB playlist membership without removing existing members.

In practical terms:

- use `mirror` when you want the USB playlist to exactly match the current local playlist
- use `additive` when you want to keep existing USB playlist members and only append missing local members
- both modes affect only the exported playlist target; unrelated playlists are left as-is

An app playlist can hold the same track more than once (`docs/PLAYLISTS_PLAYBACK.md`). What the
export makes of that follows from the mode: **mirror** writes the app's entries in its order, so
the copies stay copies; **additive** preserves existing USB entries and appends only the missing
occurrences per track — a track already on the USB once gains another entry when the app
playlist lists it twice, while extra occurrences already on the USB stay — and a playlist that
isn't on the USB yet is written in full, copies included. Neither mode asks and neither is a
per-track choice: additive is how you append one occurrence to a playlist already on the stick.

The sync mode and the backup-before-export option are in Settings:

![Settings, with the Export sync mode and the Backups options](assets/settings.png)

Each USB also has an "Engine DJ library" setting on the USB page, on by default
for a stick that already has an `Engine Library` folder. With it on, every
export (and every other change to the stick's rekordbox data) also rebuilds the
Engine DJ library on the USB, so Denon and Numark players use the app's beat
grids and waveforms instead of analyzing each track again (`docs/ENGINE_DJ.md`).
See [ENGINE_DJ.md](ENGINE_DJ.md).

Tracks in a format the players don't play (`.ogg`, `.opus`, `.m4p`) stay in the library, and the
Library shows them with a "Players don't play this format" warning.

- An `.ogg` or `.opus` track (an `.ogg` file holding Opus audio is shown as Opus) goes on the USB
  as a transcode, made by the export when it has none, unless the USB takes no format the app
  converts to (see [TRANSCODES.md](TRANSCODES.md#on-a-usb)).
- Protected AAC (`.m4p`) can never go on a USB: the app can't convert it. A playlist doesn't take
  it: the row's "+" is off and says why, adding a selection leaves them out and the status line
  says how many, and a playlist imported from rekordbox or Mixxx leaves them out with a warning
  (the tracks still come into the library).
- Such a track already in a playlist, from before this rule, is left off the USB: each export lists it as skipped, with a
  warning naming the file. A mirror export still prunes; the track, if an older export copied it
  to the stick, drops out of the USB playlist. An export where every track is in such a format is
  refused.

Export is intentionally tied to a quick prep loop:

- users can prepare playlists first
- analyze only missing tracks for that playlist
- then export once required analysis fields are present

![Exporting a playlist: progress in the footer, then the export status](assets/export-playlist.webp)

### Exporting several playlists

Export playlists… under the sidebar's playlists (while a USB is connected) opens a page with every
playlist in the app's order: its tracks, length and size, whether the connected USB has it, what
exporting it would copy, and when and to which USB it was last exported. The status compares the
app playlist's content with the connected USB's staged playlist content — the same tracks in the
same order — and is independent of the "Last exported" column, which stays as the last successful
export record even after the playlist is edited. It also counts exports made to the connected USB on
another computer, when they are newer (see "Export stamps" below). The status cell combines that state with what
export would copy and, when the USB playlist still has tracks the app playlist no longer has,
how many a mirror export would remove.
The connected USB is identified by its drive name/identity rather than its mount path. Playlists waiting for analysis can be selected.
If any selected playlist needs analysis,
Analyze Missing Tracks replaces Export and analyzes missing tracks only in the selected playlists.
Once analysis finishes, the selection is kept and Export returns. Other blocked playlists are
greyed out with the reason. Every selectable playlist is chosen to start with; "New and
changed" chooses only the ones the USB lacks or has out of date. The line on top shows what the
choice copies against the free space, and the chosen playlists export as one job with one backup.
Playlists are listed in the sidebar's tree, every folder open and indented as in the sidebar; a
folder's box chooses all its playlists.

#### Exporting rekordbox and Mixxx lists

When rekordbox's or Mixxx's library is found, an **App | rekordbox | Mixxx** switch at the top of
the page picks where the rows come from; the choice is kept between runs, and falls back to App
when that library is gone. A library's lists export straight from its database, without importing
them as app playlists:

- **rekordbox**: playlists in rekordbox's folders (which become USB folders), and its history
  sessions at the top level. Each track goes with rekordbox's own values, cues, artwork and analysis
  files: the analysis bundle is copied as it is apart from the track's path in it (`PPTH`), and the
  USB rows carry rekordbox's database id and `ContentID` (`masterDbId`, `masterContentId`), as
  rekordbox's own export writes. No app track, playlist or identity row is made. A track whose
  format needs converting for the USB is left out with a warning.
- **Mixxx**: playlists, crates and set logs, all at the top level. Mixxx's waveforms can't be read,
  so a track the app hasn't analyzed is imported quietly and analyzed inside the export job, then
  exported as that app track; the row says how many tracks the export analyzes first ("Export
  analyzes 3 tracks first") and can be chosen as it is. A file Mixxx lists but that is gone is left
  out with a warning; one retagged since Mixxx's last scan is sized from disk. The cues are Mixxx's,
  not the app track's.

A file that is both an app track and a library track goes to the USB with the values of the source
being exported; the app track isn't changed. Its USB track is matched as any other (path, then
size, title and artist), so a rekordbox export rewrites the analysis bundle an app export wrote for
the same file, and the next export of either source sends its own again. A library list is matched
to a USB playlist by name in its folder, as an app playlist is: exporting rekordbox's "Friday"
updates the USB "Friday" an app export made, and in mirror mode leaves it exactly as rekordbox's
list. "Last exported" for a library list comes from the app's export log, keyed by the list
(`usb_device_exports.external_playlist_key`).

With every playlist chosen, "Use the app's playlist order" puts them on top of the USB's list in
the app's order. In additive mode, "Use the app's track order" also reorders the tracks of
playlists already on the USB. Without these, playlists already on the USB keep their place and
their track order, new playlists go on top and new tracks at the end.

#### Columns, sections and sorting

The table's header is grouped into **App playlist**, **rekordbox**, **Mixxx** and **USB** sections,
so the repeated "Tracks" headings stay short: App playlist holds the app's Tracks, Length and Size,
USB holds State and Last, and each external library has its own Tracks and Length columns. The
Columns button beside the page heading (with the "New and changed" quick choice) opens the
column editor, whose intro notes that this table has its own layout separate from the track
lists: untick a column to hide it, or drag it within its section to reorder it; the change
applies at once and is kept between runs. The playlist name
and the action column stay fixed, and a section's order never changes, so its heading can span its
columns. Folders stay in the app's tree; the folder name spans the app section and the folder's
status sits in the USB section's State column.

Clicking a data heading sorts the whole table by that column: ascending, descending, then back to
the app's folder tree. Sorting is a view operation only — rows are shown flat while a sort is
active, with each playlist's folder path shown in front of its name (`Sets / Friday`) so the
folders stay visible, and export still sends playlists in the app's order. Empty external counts
and durations and "Never" sort last in both directions.

The rekordbox and Mixxx Tracks and Length columns are off until ticked, and only offered when
that library was found when the app started. Their counts and durations are read lazily, only
for the columns currently shown, and cached for the session. A playlist is matched first by its
imported source (the rekordbox or Mixxx playlist, crate or history it came from, shown with a
link mark and the external playlist's name in the tooltip), then by the same trimmed name among
that library's playlists (shown with an `=` mark and named in the tooltip). When the external
Tracks count differs from the app playlist's own track count, a warning triangle is shown
beside it. No match shows `—`, and an unreadable or missing library shows `—` without blocking
the page.

In a library's mode the first section is named after the library and the table has only the
list's Tracks, Length and Size and the USB's State and Last: the rekordbox and Mixxx count columns
compare an app playlist with a library list, so they and their sections go. The Columns button is
hidden there: those columns keep the App layout's order and visibility, and a change made there
would carry over to App mode. The section row's USB heading starts
with a `›` chevron in every mode, so it reads "rekordbox › USB".

#### Purge

"Purge: leave only these playlists on the USB" makes the export leave the USB holding only the
chosen playlists (app playlists or library lists, whichever the switch shows). Everything else is deleted: the other playlists, the play history (the
players' and Engine DJ's), and every track, analysis file and artwork none of the chosen
playlists use, including copies another app (such as rekordbox) wrote of tracks the chosen
playlists also have. A track already on the USB is matched first and kept where it is, so it is
not copied again. The USB keeps its name, its background color and its player menu. Before
anything is written, a confirmation says how many playlists, history sessions and tracks the
purge deletes and how much space that frees; that space counts toward whether the export fits.
The databases are backed up first as for every export. Files outside the USB's `Contents`,
`PIONEER/USBANLZ` and `PIONEER/Artwork` folders and the Engine DJ library are never touched, and
neither is a library source folder on the USB: its music stays.

#### Folders

A playlist in app folders is exported into the same folders on the USB, in the PDB and the eDB
alike, with the same ids in both. A missing folder is made, first in its parent folder like a new
playlist; the app's playlist order (above) puts folders in the app's order too, as rekordbox
numbers folders and playlists in one order per parent. A playlist in folders is matched only in
its folder, so same-named playlists in different folders stay apart; a top-level app playlist is
matched by name in any USB folder, as before folders existed. Moving a playlist into another
folder after exporting it doesn't move or remove the USB copy: the next export makes a new one in
the new folder, and the old one stays until it is removed in USB → Playlists. Engine DJ export
still puts every playlist at the top level.

![Export playlists: every playlist, what exporting it would copy, and whether the USB has it](assets/export-playlists.png)

Export is designed for deterministic re-runs. Re-exporting the same playlist should produce predictable results, and mirror mode prunes the tracks a playlist dropped.

Each export also records local bookkeeping for the selected USB device. The
backend updates the `usb_devices` row for the root and appends a
`usb_device_exports` record with playlist name, export timestamp, track count,
and track fingerprints (for a library list, its key instead of an app playlist id). This history is local app state; it does not change
the player-visible USB database.

## Backup

Every export first backs up the USB's PDB and eDB (unless turned off in Settings). Backups,
their retention and the Backups panel are in [USB_BACKUPS.md](USB_BACKUPS.md).

Strict parity validation is handled as a separate diagnostics surface so users can distinguish between operationally usable media and strict database parity.

## Local HDD staging

`export.pdb` and `exportLibrary.db` are staged to a local working copy under the desktop app's
data directory (`usb_cache/<device-key>/PIONEER/rekordbox/...`) instead of being read directly off
the USB mount on every call. Selecting a USB (`select_usb`) checks each file against the
drive once: it's copied locally when its size/mtime differ from the last copy, and the last copy is
reused otherwise. For the rest of that connect, reads trust the local copy without touching the
USB mount again, so a change made to the drive by something else meanwhile is only picked up by
selecting the USB again (and blocks the next write-back, below). Writes go to the local copy
first and are committed back to the drive only if the local copy actually changed, via an atomic
temp-file-plus-rename, with the temp file flushed to the drive before the rename, so a crash or drive removal mid-write can't leave a half-written database on
the USB.

The staged PDB is parsed once per version of the file: the commands that only read it (selecting
the USB, its diagnostics and Check files, the USB playlists and history lists, the export
estimate, a track's USB details, a repair's own check) share one cached parse, kept while the staged
file's size and modification time are unchanged and dropped by every write to the stick.
The staged eDB works the same way: one read of its tracks, playlists and track dates serves
selecting the USB, its diagnostics and Check files, the USB playlists and history lists and a
track's USB details. A repair reads the eDB itself, on the connection it writes through.

`<device-key>` is the slugged form of the drive's user-assigned name (see "USB drive naming"
below) when the drive has one, so the same physical drive reuses the same cache directory
regardless of which port or computer's mount path the OS assigns it this time. An unnamed drive
falls back to a hash of its (unstable) mount path, prefixed `unnamed-` so the two key spaces can
never collide; that fallback is also why backup archiving ([USB_BACKUPS.md](USB_BACKUPS.md)) and naming-dependent features
require a named drive.

This is the desktop app's behavior specifically — it's the only context that enables staging, at
startup, right after the backend is constructed (`usb::staging::init_cache_root` in
`desktop/src-tauri/src/main.rs`). CLI dev tools (`backend/src/bin/*.rs`) and the automated test
suite never enable it, so they keep reading/writing the given path directly, matching behavior
from before staging existed.

USB repair reads and writes through the same staging layer (see `docs/DIAGNOSTICS_REPAIRS.md`).
Every fix in one repair run is written to the local copy first; the batch is flushed
back to the USB drive once, at the end of the apply, rather than once per fix. The player-menu
editor (`update_usb_player_menu_config`) is staged the same way, as its own standalone
backup-then-write-then-flush.

The Event Log records the local staging folder path the first time it's created for a device,
plus each individual stage-copy and write-back, so it's easy to find the working folder if you
want to inspect it directly.

If the drive's copy of a file changes between when it was staged and when a write-back is about
to commit — e.g. Rekordbox itself wrote to the drive in between — the write-back is aborted with
an error instead of silently overwriting that external change; re-opening the USB re-syncs the
local copy and the operation can be retried.

Implementation: [`backend/src/service/usb/staging.rs`](../backend/src/service/usb/staging.rs) (staging/write-back core),
[`backend/src/service/usb/staging.rs`](../backend/src/service/usb/staging.rs) (`open_edb_from_usb_root`/`open_edb_rw` route eDB access through it
transparently), `backend/src/service/usb/cache.rs` (`parse_staged_pdb` wraps `pdb::reader::parse_pdb`
for PDB reads).

## USB drive naming

Drives have no app-visible hardware serial/UUID — `resolve_usb_root` accepts any directory, not
just a real removable device — so identity is instead a name the user assigns. The app prompts
for a name the first time a valid, unnamed drive is connected; "Not now" leaves it unnamed, and
the drive name in the header names or renames the connected drive at any time. The name is stored
in a small marker file (`.dj-usb-tkit/drive.json`) written next to `PIONEER/` on the drive itself
(untouched by Rekordbox and by this app's own validation/repair scans). Because the marker file
travels with the drive, the same physical stick keeps its identity across replugs, different USB
ports, and even different computers — what the local HDD staging cache key (above) and backup
archiving (above) both depend on for stability.

Every eDB write (export and the repairs that write playlists) also sets the eDB's
`property.deviceName` to the drive name, the field rekordbox shows the drive under. A drive with
no name of its own (unnamed, or carrying another drive's name) keeps whatever is there, such as
a name set in rekordbox. The PDB's `t19` rows can carry the name too; the app leaves them as
they are.

Locally, the drive's `usb_devices` row mirrors it: `name_slug` is the uniqueness index, keyed
by the name's slug (the cache/backup key), so "My USB" and "my-usb" are the same name, and
`label` is the name as written, shown for a drive that isn't plugged in. The row is found by the
name, not the mount path: sticks with the same volume label usually mount at the same path (on
Windows, every stick can get the same letter), and each is its own drive. A name read from a
drive's marker registers it on connect, so drives named on another computer count as taken too.
Naming a drive gives it the row its mount path had while it was unnamed, with what was read from
it. A drive without a marker is unnamed, whatever a row says. Removing a drive from the recent
list forgets it and frees its name (`docs/APP_DATA_MODEL.md`).

Renaming moves the drive's HDD cache directory (staged databases and archived backups) to the new
name's key and frees the old name.

### Copies of a named drive

A copied stick or folder carries the original's marker. On every connect, before the databases
are staged, `check_drive_identity` compares the drive with what its `usb_devices` row remembers about
the drive holding that name:

- `total_bytes`: the drive's size (for a folder, its disk's). A different size means a different
  drive.
- `last_export_at`: the time of the last export this computer made to that drive (set only once
  the drive itself shows the export; seeded from `usb_device_exports` when the column is added). If
  this install's stamp on the connected drive (see "Export stamps") has that time, it's the same
  drive. Otherwise the drive's export log decides: without that record, it's a different drive. With
  no log, a stamp of another time means a different drive, and so does having no stamp on a drive
  last written by a version before 1.0.0. Exports from other computers have stamps and records of
  their own, so they never trip this; an unreadable log is ignored.

A drive that fails either check counts as unnamed for the rest of the session
(`usb::identity::drive_name`): it stages into its own cache, its backups stay on the USB, and it
isn't labelled with the other drive's name. The naming prompt says which name it carries, and the
OS label isn't suggested when it is that name. Giving it a new name makes it a drive of its own.
Giving it the carried name again makes it the drive that name is checked against (for a drive
that is the original after all, e.g. after a partition resize). An identical copy on a
same-size stick can't be told apart until one of the two gets an export; until then the two hold
the same content, so sharing the cache is harmless.

If the folder the user selected is on an actual removable USB device, the drive's own filesystem
volume label is read and pre-filled into the naming prompt as a suggestion (`GetVolumeInformationW`
on Windows, DiskArbitration via the `sysinfo` crate on macOS, `/dev/disk/by-label` on Linux,
matched by walking `/proc/mounts` for the longest mount-point prefix and confirming the underlying
device has a `usb-*` entry under `/dev/disk/by-id/`). The user can still edit or replace the
suggestion before saving; an arbitrary local directory that isn't backed by a removable device
gets no suggestion.

Implementation: `backend/src/service/usb/identity.rs`, `check_drive_identity` and
`set_usb_device_name` in `backend/src/service/usb/identity.rs`.

### Export stamps

`drive.json` also records the exports, so every computer the drive is used on sees them:

- `installs`: one entry per install of the app (its data directory) that exported to the drive: the
  `masterDbId` it gives its rows, the app version and the time of its last export. No computer or
  user name is written.
- `playlists`: one entry per exported playlist, at the folder path it has on the drive: when it was
  exported, by which install and version, and its track count.

They are written in one go after the databases are saved, so a failed export leaves them as they
were. Removing a playlist from the USB drops its entry, moving it (or a folder it is in) changes the
entry's path, and every export drops the entries of playlists the drive no longer has. The repair
that puts unlisted audio files in a playlist stamps that playlist too.

Implementation: `backend/src/service/usb/export_stamps.rs`.

## Deep technical details

Export is a coordinated write pipeline, not a single file copy. For each export operation, the backend prepares playlist membership, track metadata, and file-path mappings, then writes both database surfaces (PDB and eDB) plus filesystem assets under the expected USB tree.

For full field inventories and mapping notes, see `docs/PDB.md` and `docs/eDB.md`.

Known DB data written by export:

- eDB is the richer relational surface and is used for:
  - playlist rows (`playlist`)
  - ordered membership rows (`playlist_content`)
  - track metadata rows (`content`)
  - artwork lookup rows (`image`) and linked references
  - menu/category/sort/property baseline tables during USB initialization
  - history tables when present and synchronized by explicit flows
- PDB is the binary player-oriented surface and is used for:
  - track rows including core playback metadata and file/analysis paths
  - playlist tree and playlist-entry tables for hardware-visible playlist order
  - artwork/dictionary references used by track rows
  - history/runtime tables when already present or when first-export runtime
    rows must be synthesized in place

Known PDB track-row data currently mapped in export includes:

- core numeric fields: track ID, artist/album/key IDs, artwork ID, track number, tempo (`tempo_x100`), duration, file size, sample rate, bitrate, and app-owned identity fields (`master_db_id`, `master_content_id`, `content_link`)
- string-slot data: title, media path, analysis path range, export date (`date_added`), release date policy value, and other structural slots preserved for compatibility

Known eDB track-row data currently mapped in export includes:

- `content.length` from local `duration_ms` (seconds)
- `content.dateAdded` from export run day
- `content.dateCreated` fallback chain (`recorded_date` -> `release_date` -> file timestamp)
- `content.releaseDate` and the PDB release-date slot: the full `release_date` tag, else the
  file timestamp. When the tags carry only a year (or year and month) and the file timestamp
  falls outside it, the start of that year (or month) is used instead
- `content.releaseYear` and the PDB release-year field: the year tag, else the year of the
  release date above, so year and date always agree
- the file timestamp is the earlier of the source file's creation and modification time
  (whichever the OS provides); unzipping keeps the archive's modification time while a later
  tag edit bumps it, so the earlier one is the closest the file gets to the release
- `content.analysisDataFilePath`, media path, artwork linkage, and identity fields

Before writing exporter-owned metadata text, the exporter strips embedded NUL
bytes, caps any grapheme cluster (a base character plus its combining marks)
to 8 codepoints, caps the number of distinct Unicode scripts a single string
may mix to 3, and truncates to 255 Unicode characters. This applies to
playlist names, track title/subtitle/search/comment/KUVO-comment text, and
artist/album/genre metadata. It does not apply this metadata sanitizer to
key/tonality strings, media paths, or analysis paths.

The grapheme-cluster cap exists because "zalgo" text — dozens to hundreds of
Unicode combining marks stacked on one base character — has been observed to
hang CDJ hardware when it tries to render the track title, even though the
total character count is well under the 255-character limit. The
script-diversity cap exists because a separate, shallower pathological case
was also observed to hang CDJ hardware: a name mixing many unrelated scripts
(e.g. Braille, Yi, Georgian, Tibetan, Tamil, Bengali, Arabic all in ~25
characters) hung both the CDJ's Artist browse menu and its track-load screen,
even though no individual grapheme cluster was deep enough to trip the
combining-mark cap. Rather than curating a list of which scripts are "safe"
CDJ hardware can render, the cap is purely self-referential: once a string
has touched `MAX_DISTINCT_SCRIPTS` distinct scripts, characters belonging to
any further script are dropped — the allowed set is just whichever scripts
the string happens to touch first. Script-neutral characters (punctuation,
digits, combining marks that inherit their base's script) never count against
the budget.

Both caps are applied to the on-disk `/Contents/...` file and folder names the
exporter generates (see `sanitize_contents_component` in `export_paths.rs`),
since that text is also embedded verbatim in the ANLZ `PPTH` chunk written
into the waveform/beatgrid bundle (see `docs/WAVEFORMS.md`). Neither cap is
applied to the literal media path used to read the audio file itself — that
must always match the real file on disk.

### Tracks already on the USB

A stick can list a track in the PDB only, in the eDB only (for example a stick
whose PDB was lost or never written), or in both. Every check of what is
already on the USB reads both databases through one helper, `UsbTrackFacts`
(`backend/src/service/usb/track_facts.rs`): the PDB's track rows first, then the
eDB's `content` rows, which add the tracks the PDB doesn't list and fill in a
file size or content fingerprint a PDB row lacks. The content fingerprint is
the recorded file size plus the normalized title and artist
(`content_fingerprint_key`). It uses:

- **File names.** The `/Contents/...` name is cut to the USB's 48-character
  limit, so two tracks can end up with the same name. A name either database
  already holds belongs to that track unless the file size or fingerprint
  matches, in which case it is this track (edited since) and the file is
  updated in place. Otherwise this track gets the next free `-N` name, as
  rekordbox does. A row that records neither size nor fingerprint is settled
  by the file at that path: no file, or one of this track's size, means the
  name is free.
- **Reusing a file.** A track whose source isn't inside the USB's `Contents`
  tree, but whose fingerprint points at exactly one track on the USB, reuses
  that file and row instead of copying the audio again. A fingerprint the PDB
  records keeps the PDB's path; one several paths share is never used.
- **The export estimate and free-space check** (`get_playlist_export_space`,
  the export's own preflight) count a track as already on the USB when either
  database lists it.

### Export workflow

Every export, one playlist from its page or several from Export playlists, runs one pipeline
(`run_export` in `backend/src/service/export.rs`) under the USB write lock. It has three modes:
additive and mirror (the Settings sync mode, `pruneStale`), and purge (Export playlists' "Purge"
option, which overrides the sync mode). The steps are the same in all three; where they differ is
said at each step.

| Step | Additive | Mirror | Purge |
|---|---|---|---|
| 1. Check | same | same | same |
| 2. Plan | same | same, and counts what the mirror deletes as free space | same, and counts what the purge deletes as free space |
| 3. Copy files | here | after the delete (step 6) | after the delete (step 6) |
| 4. Databases | written into the stick's own | written into the stick's own | written into empty ones |
| 5. Stale tracks | none | rows removed | none (the databases start empty) |
| 6. Delete, then copy | nothing deleted | stale files deleted, then the copy | unused files, Engine DJ library and its history deleted, then the copy |
| 7. Commit | same | same | same |
| 8. Engine DJ library | rebuilt when on | rebuilt when on | rebuilt when on |
| 9. Bookkeeping | same | same | same |

1. **Check.** Nothing is written yet. A Mixxx list's tracks the app lacks are imported and analyzed
   first (`OpenLibrary::prepare` in `export_library.rs`); a rekordbox list is read from master.db
   as it is. Each playlist is loaded (an empty one is refused), tracks in a
   format the players don't play are left off with a warning, and the export is refused when a
   library source folder is missing or a track lacks analysis (`ensure_playlist_tracks_analysis_ready`;
   a rekordbox track's analysis is rekordbox's).
   Missing transcodes are made (the progress bar shows "Converting").
2. **Plan.** Each track gets its USB path ("Tracks already on the USB" above: names, `-N` suffixes,
   a file already on the stick reused by its fingerprint), its artwork (reused, or a new file) and
   its analysis bundle (a claimable one on the stick reused, else a new one). A rekordbox track's
   bundle goes as it is: one already on the stick is compared with it, size first, and rewritten
   when it differs. The result is the
   manifest, what the databases will say, and the list of writes to the stick. Last, those writes
   and the databases' growth are checked against the free space (`ensure_export_space`); the files a
   mirror (`mirror_removed_files`) or a purge (`tracks_purged`) deletes first count as free. The
   sizes are estimates, close to what the export writes; 64 MiB of headroom covers the difference
   ("Space estimate" below).
   An export that doesn't fit is refused here. Nothing is written yet.
3. **Copy files** (additive). The planned audio, artwork and analysis files are written
   track by track (`write_planned_tracks`); these are the progress bar's steps. An artwork that
   can't be written is left out of the manifest. A mirror and a purge copy in step 6 instead, once
   their delete has made room.
4. **Databases.** All database writes go to staged copies of the PDB and the eDB
   (`usb/staging.rs`); the stick's own files don't change before step 7. When "Back up before
   export" is on, the databases are backed up first ("Before export (additive)", "(mirror)" or
   "(purge)"). A purge then puts empty databases in their place, keeping the stick's name, the day
   it was made, its background color and its player menu (`start_from_empty_databases`). A stick
   with only one of the databases gets the other rebuilt (`rebuild_missing_database`). The eDB is
   written first and the PDB after it, with the eDB's playlist ids and folders. Additive appends new
   tracks to a playlist already on the USB; mirror, and "Use the app's track order", replace its
   entries with the app's. After each database, the export checks the rows it wrote, and in an
   additive export, that the files they name are on the stick.
5. **Stale tracks** (mirror). The tracks the target USB playlist held before the write and the new
   list dropped, read from the stick whichever source or playlist wrote them, are stale unless a
   playlist of this export uses them or another USB playlist or a play history holds them
   (`HeldElsewhere`). The stale tracks' rows are removed from both databases
   (`remove_orphaned_dropped_tracks_from_dbs`); a file a track left on the stick still names
   (shared artwork, a shared analysis bundle) isn't stale (`settle_mirror_drops`). See "Mirror vs
   additive behavior" below.
6. **Delete, then copy** (mirror and purge). The staged databases are checked first
   (`check_commit`), so an export refused there has deleted nothing.
   - Additive deletes nothing.
   - Mirror deletes the stale files, copies the planned files, then checks that every file the
     exported playlists use is on the stick (`validate_export_manifest_after_prune`,
     `verify_exported_files`).
   - Purge deletes every file in `Contents`, `PIONEER/USBANLZ` and `PIONEER/Artwork` that neither
     staged database names (`delete_unused_files`), and refuses to when those aren't the ones it
     wrote. Files directly in `USBANLZ` or `Artwork` (rekordbox's own) and files in a
     library source folder on the stick stay. Then it deletes the
     Engine DJ library with its play history (`forget_engine_history`), copies the planned files and
     checks them.
7. **Commit.** Both staged databases go to the stick, both or neither, once every file they name is
   there. An export that stops earlier leaves the stick's databases as they were, and the next
   export finishes the job. Until then, after a mirror or purge that stopped in step 6, they still
   list the tracks whose files it deleted.
8. **Engine DJ library.** Rebuilt when the stick's Engine DJ library setting is on
   (`refresh_engine_library`, see [ENGINE_DJ.md](ENGINE_DJ.md)). A failure here only warns: the
   rekordbox side is already written.
9. **Bookkeeping**, in the app's own database: each exported playlist's "last exported" line and
   the export log (a library list has only its log entry, keyed by the list); and the drive's
   export stamps.

The progress bar counts the tracks to copy, plus one step for the databases. In a mirror and
a purge the copy fills the bar after the delete. The databases go to the stick last in all three.

If playlist tracks are missing required analysis, export is blocked and UI instructs the user to run "Analyze Missing Tracks" for that playlist before retrying export. That button counts the same tracks the gate blocks, including analyzed tracks whose local analysis files are gone or damaged (`local_analysis_bundle_unusable`; damaged means a `DAT`, `EXT` or, when there is one, `2EX` whose chunks do not walk to its end). A USB-side bundle path can only be checked against the target stick; when only such files are missing or damaged, the message says to Reanalyze those tracks.

Analysis bundle handling is copy-only during export. Export requires the track to already have a `DAT` + `EXT` bundle (plus `2EX` when one exists; it is optional, though every bundle seen so far has one) and copies/reuses it even if the bundle is older or low-detail. Export does not decode source audio or regenerate ANLZ files; missing bundle files block export before media copy starts. See `docs/WAVEFORMS.md`. The exception is a track that goes on the USB as a transcode (the USB audio formats, see `docs/TRANSCODES.md`): its bundle is the track's own with the transcode's waveforms and its beat grid moved by the transcode's start offset, and export draws the transcode's waveforms when they aren't there yet. The analysis check before export looks at the track's own bundle.

On the USB the bundle goes into `PIONEER/USBANLZ/Pnnn/<hash>/`, the folder hashed
from the track's USB path. When two tracks' paths hash to the same folder, the
second gets `ANLZ0001` (the third `ANLZ0002`, and so on), each with a `PPTH`
naming its own track, as rekordbox does; export never reuses a bundle whose
`PPTH` names another track. See "Analysis File Ownership" in
`docs/DIAGNOSTICS_REPAIRS.md`.

**Cue points and edited beat grids** are the one exception to copy-only: when a
track has rows in `track_cues` or a user-set `first_beat_ms`, the copied
`.DAT` / `.EXT` are passed through `apply_analysis_edits_to_anlz` (after the
`PPTH` injection) so the exported bundle carries the current cue list and beat
grid — including on the "reuse an on-USB bundle" retain path
(`ensure_analysis_bundle_ppth`). That path also puts the library bundle's
waveform chunks on the reused bundle, so the stick shows the library's
waveform (one an earlier version drew stretched is replaced); every other
chunk, including what players wrote, is kept, and an unchanged file isn't
rewritten. The export's log record says so (`waveformsSynced`). **Each hot cue is written twice**: a memory
point (`PCPT`/`PCP2` with `hot_cue = 0`) and a hot-cue pad (`hot_cue = 1..8` by
position order), so a CDJ surfaces it both in the CALL/memory list and on a pad.
The optional **playback-start cue** (`is_playback_start`) is the exception: it
is written once, as a memory point only, before the hot cues, so the CDJ loads
the track there instead of on cue A. It is dropped when it coincides with a hot
cue (see `docs/CUE_EDITOR.md`). Each **memory cue** (`is_memory`) is also written
once, as a memory point with its own name and colour (`hot_cue = 0`).
In the eDB, `write_edb_cues_for_content` replaces the `cue` rows for the track's
`content_id` with **two rows per hot cue** (`kind = 0` memory /
`kind = 1` hot; one `kind = 0` row for the playback-start cue and for each
memory cue; `inUsec = position_ms × 1000`, `colorTableIndex` = palette index
for the hot row and a memory cue's row (`-1` when uncoloured) / `-1` for a hot
cue's memory row and the start cue's; MPEG/decoder seek fields left `0` — the
player recomputes them), adds the cues added and removed to `content.cueUpdateCount` (see
`docs/eDB.md`), and sets
`isHotCueAutoLoadOn`. `hotCueBankList` is intentionally left empty. In the PDB
the `autoload_hotcues` flag is already written `ON` for every exported track.
Unedited tracks are byte-identical to before (empty `PCOB`/`PCO2` placeholders,
`cueUpdateCount` untouched).

#### Cues set on a player

A CDJ writes the cues a DJ sets on it into the track's `.DAT` and `.EXT` only; both databases stay
as they were. The library remembers each USB track's cues as it last read or wrote them
(`usb_track_cues`), so a difference is the player's change (`backend/src/service/cue_sync.rs`):

- **Into the library.** Opening a USB row's cue editor copies the changes to the matched library
  track, silently, and so does an app export before it writes. Browsing only counts the cues (see
  `docs/CUE_EDITOR.md`). Cues added, renamed, recoloured or deleted on the player follow; the player
  wins on a cue both sides changed. A file that has lost every cue never empties the library's (it
  may be damaged or redrawn), and a hot cue past the library's eight isn't copied. The cue lists are
  read every time: a CDJ without a clock dates every write the same, and a moved cue keeps the
  file's size. A bundle whose `PPTH` names another track is that track's and is left out.
- **Which cues are the app's.** An export notes the cues it is about to write first (`writing`), so
  one that stops part way doesn't make them look like the player's. Cues imported from a USB with a
  track count as known there. A USB cue edit without a library track makes none known, and a tempo or
  key edit changes nothing.
- **App export.** The app's own cues are added and the ones deleted in the app removed; every other
  entry stays byte for byte, so pads and loops set on the player are kept
  (`merge_cues_into_anlz`). A player's loop renamed or recoloured in the app stays a loop, as
  far as the app knows one (`TODO.md`, "1.0.0: loops"). A cue save from a USB row merges the same way. A new hot cue takes the first free pad, and with all eight in use goes
  as a memory point only. When the file has no loop, no unknown cue and its pads are A, B, C… in
  position order, the list is written whole as before, so the letters match the cue editor's.
- **rekordbox and Mixxx exports** always write that library's own cues over all of the track's,
  none included. The app's library isn't changed.

Only a USB this library has exported to feeds cues back, never another DJ's that holds the same
songs. For one exported to by 0.9.0 or earlier the remembered cues start from the eDB's `cue` rows,
which still hold what the app wrote. On a USB without an eDB, a cue deleted or moved in the app
since its last export comes back once.

WAV media copy has one exception to plain byte-for-byte copying: if a source WAV's `fmt ` chunk uses `WAVE_FORMAT_EXTENSIBLE` and wraps plain PCM or IEEE-float data (flagged during scan — see `docs/LIBRARY_ANALYSIS.md`), export rewrites the header to a standard 16-byte PCM/float `fmt ` chunk before writing it to the USB drive, since some Pioneer CDJs reject the extensible form outright. This is a lossless, header-only rewrite: only the `fmt ` chunk bytes and the overall RIFF size are changed, sample data is streamed through unmodified. If the extensible header wraps some other subformat, there's nothing safe to rewrite and the file is copied unchanged (`copy_if_different`), keeping the hard warning from scan surfaced in the UI. See `backend/src/audio/wav.rs` (`rewrite_extensible_to_pcm`) and `copy_wav_normalized_if_needed` in `export_paths.rs`.

Current media-copy behavior is intentionally conservative: file copy/write steps
are sequential per export operation. This keeps ordering deterministic and
failure handling straightforward across USB devices.

### Space estimate

The export page and the export's own check add up the same parts with one function
(`estimate_export_space` in `backend/src/service/export.rs`). The page works from recorded data and
opens no music file; the check works from the finished plan, so more of its parts are real sizes.
The results are estimates, close to what the export writes.

An export fits when:

`files to copy + database growth + database copy + headroom <= free space + freed`

| Part | Export page | Export's check | Constant or function |
|---|---|---|---|
| Audio | size recorded in the database | size of the source file, less the file it replaces | `page_track_writes`, `planned_space_writes` |
| Transcode not made yet | MP3: seconds × 40,000. AIFF/WAV: seconds × sample rate × bit depth / 8 × 2 (44.1 kHz and 16 bit when unknown) | already made: size of the file | `estimated_transcode_bytes` |
| Analysis bundle (3 files) | 18,000 + 6 × waveform entries + 10 × beats | size of the local files, less the files they replace | `estimated_anlz_bundle_bytes` |
| Artwork (2 files) | 8 KiB + 56 KiB | same, less the files they replace | `estimated_artwork_bytes` |
| PDB growth | 1,024 per new track + 2 × comment bytes | exact: the new PDB is built in memory and compared | `PDB_NEW_TRACK_BYTES`, `planned_database_growth` |
| eDB growth | 1,024 per new track + 2 × comment bytes, + 96 per new track's playlist entry | 1,024 per new track + 2 × comment bytes, + 96 per playlist entry | `EDB_NEW_TRACK_BYTES`, `NEW_ENTRY_BYTES` |
| Database copy | size of the larger database on the stick: each is written beside the old one before it replaces it | same | `largest_database_file_size` |
| Freed, mirror | size on the stick of the files the dropped tracks leave unused | same | `mirror_removed_files` |
| Freed, purge | size on the stick of the files of every track not exported | same | `tracks_purged` |
| Headroom | 64 MiB | same | `EXPORT_FREE_SPACE_HEADROOM_BYTES` |

- Waveform entries are `ceil(seconds × 150) + 4`, at least 400. Beats are `ceil(minutes × BPM) + 1`,
  with 200 BPM when the BPM isn't known.
- Each file counts in whole clusters of the stick's filesystem; database growth in 4,096-byte pages.
- A track counts once, however many playlists hold it. Files already on the stick add nothing.

How the estimates compare with real output:

| Part | Estimate | Measured | Source |
|---|---|---|---|
| Analysis bundle, 30 s at 128 BPM | 45,674 | 44,864 | test with a long path and 16 commented cues |
| Analysis bundle, 3 min | 183,874 | 183,064 | same |
| Analysis bundle, 10 min | 570,834 | 570,024 | same |
| Analysis bundle, 60 min | 3,334,834 | 3,334,024 | same |
| Artwork, small + medium | 8 + 56 KB | average 3 + 19 KB, largest 6 + 38 KB; pure noise 13 + 114 KB | about 1,650 real covers |
| PDB growth per new track | 1,024 (page) | about 580 | export of 400 tracks with short names |
| | | 778 | export of 100 tracks, whole pages included |
| eDB growth per new track | 1,120 with its entry | about 400 | export of 400 tracks with short names |
| | | 246 | export of 100 tracks, whole pages included |

Bundle and database rows are in bytes. The bundle and 100-track rows come from
`estimated_anlz_bundle_bytes_is_not_less_than_the_real_bundle` and
`predicted_database_growth_bounds_a_real_export`, which fail when an estimate falls below the real
size.

Where the estimates are loosest, if they need improving:

| Gap | Effect |
|---|---|
| Artwork is one size for every cover | about 42 KB too much per new track on average, so about 40 MB per 1,000 tracks |
| Database rows are upper bounds | about 1 KB too much per new track |
| A transcode not made yet has no measurements, and its tags and artwork aren't counted | page only; the check has the real file |
| Cues added since the bundle was made aren't in its local size | a few KB too little per track with many cues |
| Files no database names, which a purge also deletes, aren't counted as freed | a purge frees more than shown |

### Mirror vs additive behavior

Mirror and additive are the same export path with one boolean flipped
(`pruneStale` / `mirror_playlist_entries`). Both run through the same manifest
build, the same eDB writer (`write_edb_playlist`) and PDB writer (`write_pdb`),
and the same page/footer conventions; for a USB that already has a PDB, both take
the topology-locked in-place additive patch and neither falls back to a full PDB
rebuild. The resulting databases are the same shape, and both are expected to
pass the USB check's strict parity comparison — the 0.1.32 fixes closed the last case where a
mirror drop left eDB `content` / PDB `tt=0` rows behind after their file was
pruned (which strict raw-coverage parity flagged as "indexed audio file(s)
missing from USB").

They differ only in:

- **Membership** — mirror replaces the target playlist's existing USB membership
  with the local playlist; additive keeps existing USB entries and appends the
  per-track occurrence deficit from the local playlist (extra USB occurrences
  stay).
- **Entry order** — mirror writes entry order from the local playlist; additive
  keeps the existing on-USB order and appends missing occurrences after it.
- **Pruning** — only mirror deletes anything (the files of tracks dropped from the playlist and
  held nowhere else, plus their eDB/PDB rows).
  Additive never removes a row or a file.

The mechanics of each difference:

- Mirror mode (`pruneStale = true`):
  - eDB path deletes existing `playlist_content` rows for the target playlist ID before relinking manifest members.
  - PDB path removes target playlist-entry rows in place, preserving table chains and inactive/tombstone state.
  - the tracks the USB playlist held before the write and the new list dropped are read from the
    stick, so a mirror export prunes the same way whichever source or app playlist wrote them.
  - When a track drops out of the exported playlist and the prune step is about to delete its
    media file, the exporter also removes that track's eDB `content` row and PDB `tt=0` track row
    in place (plus any `tt=13` artwork row / eDB `image` row that no other track still uses), so
    the databases don't keep referencing a file that no longer exists. A dropped track is left
    fully intact — row and files — when it is still a member of another USB playlist or is
    referenced by a device play-history entry, matching the guard `remove_playlist_and_tracks_from_pdb`
    and `filter_prunable_stale_paths_for_playlist` use. Track rows are tombstoned with the same
    in-place `remove_rows_inplace` + sentinel-rebuild path as the "remove USB playlist" feature;
    no table chain is relocated.
  - A file any track of this export uses, or any track left on the stick names (artwork shared
    between tracks, an analysis bundle shared after a path-hash collision), is never pruned, so
    re-exporting an unchanged playlist in mirror mode does not delete its own waveform/artwork
    files.
- Additive mode (`pruneStale = false`):
  - existing playlist membership rows are preserved.
  - missing occurrences (the per-track count difference) are linked and appended;
    extra occurrences already on the USB are kept.
  - entry sequencing continues from existing max order instead of resetting.
  - because of this, the app locks drag-reordering of a local playlist's tracks whenever a
    same-named playlist already exists on the connected USB — see "Deep technical details" in
    `docs/PLAYLISTS_PLAYBACK.md`.

Scope is playlist-local in both modes: unrelated playlists are not implicitly rewritten to mirror the exported playlist state.

Existing PDBs are topology-locked. Normal export does not fall back to a full
PDB rebuild (`pdb::writer::fresh`), does not plan a new page shape (`fresh`'s own
layout pass; `backend/src/shape_compare.rs` is what makes a shape difference
visible), and does not rewrite menu tables. If an export cannot be represented as
an in-place additive/mirror patch, the PDB write fails before commit rather than
producing a player-corrupt shape. `compare_usb_shape` (that module, driven by the
`compare_usb_shape` bin) diffs two sticks' PDB page/tree pointers and eDB schema;
`backend/tests/export_shape_parity_functional.rs` runs it against export output.
For PDB `t07` playlist_tree, new playlist rows are added into existing tail
capacity first, including tombstone-preserving tail pages. When existing
capacity is exhausted, a pure tail append (new pages chained after the
existing last page, with every pre-existing page remaining at its same
position in the chain) is allowed — this is how reference exporters
themselves grow playlist_tree, and multi-page chains are known to work on
hardware. Only a `last_page` change that is not a pure append — page
relocation, reordering, or a broken chain — is rejected.
The exported playlist is placed first in the playlist menu by patching only the
fixed-width `t07.sort_order` fields of active sibling playlist-tree rows. This
matches the intended playlist sibling order while preserving row lengths,
inactive rows, and table-chain topology. eDB `playlist.sequenceNo` is updated to
the same parent-scoped order. Reference exporters follow the same field semantics,
but their ordering comes from the app model and their PDB writers repack from a
static layout rather than preserving arbitrary existing USB topology.
For all reused PDB pages, normal export preserves existing row footer state:
existing `rowpf` and `tranrf` groups are not normalized, and only appended rows
OR in their own row-presence and transaction bits. This is required for
older PDB-first hardware compatibility even when the table topology is unchanged.
Strict-repair metadata fixes use the same path: t00 track rows may receive
direct scalar patches and same-length string-slot patches. When a mapped string
slot grows or shrinks, the old active t00 row is marked inactive and a
replacement row with the same track id is appended to the t00 chain. The
replacement keeps every byte of the old row the change doesn't touch (fixed
fields and string slots the writer doesn't model, such as composer, label and
remixer ids, mix name and message slots); only the changed slots take new
values. Unrelated PDB shape, inactive rows, and menu tables are not normalized.

The PDB writer also writes the composer, label and remixer dictionary ids
(track row offsets 12, 40 and 44), by name, adding label rows as needed.

Dictionary names (artist, album, genre, key, label, remixer, composer) and
artwork paths are matched ignoring case and punctuation. An existing track
keeps its row when that row already names the value, even if another row
matches too ("Drum & Bass" stays on its row rather than moving to a
"drum & Bass" row). Where several existing rows match a new value, the lowest
id wins, so the same input always gives the same PDB. Values are written as
given: blank values are skipped, but surrounding spaces are not trimmed.
A track handed over by a repair (not exported from the library) keeps the
artwork its PDB row already has; only a row without artwork takes the
manifest's.

Existing eDB `content` rows are updated column by column: a column is written
only when the track has a value for it and that value differs from the row's.
A missing or default value never clears the row's own value (a rekordbox
ISRC, release year or key the library doesn't have stays), the album is only
filled in, and the export date fills `dateAdded` only when the row has none.
A re-export of an unchanged track leaves its row as it was. The export's own
bookkeeping (cue rewrite, update counters, `analysedBits`, `hasModified`,
auto-load and KUVO flags) applies only to tracks exported from the library,
not to tracks the strict parity repair or the audio fixes hand the writers.

Deterministic rerun behavior is handled at this pipeline level. Re-exporting the same playlist uses stable identity/linkage rules so metadata and membership can be updated predictably without adding or moving entries unexpectedly.

Identity-linkage policy is app-owned and persistent:

- one stable `masterDbId` per app data directory
- one stable `masterContentId` per local track
- one stable `contentLink` scope per app data directory

This is intentional: app-exported tracks must keep app-owned identity values so USB-side ANLZ data is resolved from the exported stick for those tracks instead of collapsing resolution to unrelated local cache state.

### Player menu categories

Player browse-category metadata is stored in two related places:

- PDB `columns` table (t16) stores the legacy/player browse-category catalog.
- eDB `menuItem` stores the newer-player category catalog.
- eDB `category` stores the active/visible category subset and order through
  `isVisible` and `sequenceNo`.

The USB view's Player Menu editor shows and changes the visible categories:

![The Player Menu editor: the background colour on top, hidden categories on the left, the player's menu on the right](assets/player-menu.png)

App-initialized USBs seed the current 27-row PDB catalog, but existing USBs can
carry smaller or source-specific PDB menu profiles. Normal playlist export
preserves PDB t16/t17/t18 and eDB `menuItem`/`category`/`sort` state exactly.
Menu changes are explicit menu operations, not export side effects.

A menu edit, either database being optional:

1. Rewrites eDB `category` so those kinds are visible in the requested order.
2. Updates PDB `t17` to match, row by row. PDB `t16` is never changed.
3. If the eDB write fails, eDB is restored from its snapshot.

With only one database, the editor reads and writes that one. If both are present
and show different menus, the app logs it, shows the eDB's menu, and the next edit
writes it to both. TRACK, PLAYLIST, FOLDER, SEARCH and HISTORY can't be removed, as in
rekordbox, and DATE ADDED always shows, last, as on the players, and isn't edited. Items with no `category` row,
such as COMMENTS and CUE, aren't browse categories and aren't offered.

See `docs/PDB.md` for the t16 row layout and observed kind codes.

### Background colour

The player's background (menu highlight) colour is stored in both databases,
and rekordbox lets the two differ:

- PDB: byte 9 of the `t19` (history) rows, read by older players.
- eDB: `property.backGroundColorType`, read by newer players and rekordbox.

The values follow rekordbox's list: 0 = default, then 1 pink, 2 red, 3 orange,
4 yellow, 5 green, 6 aqua, 7 blue, 8 purple. `DEVSETTING.DAT` is not involved.

The Player Menu editor has one colour selector for both. A colour is selected
when both databases hold it; when rekordbox left them different, a note names
both, and choosing a colour sets both. `set_usb_background_color` writes the
eDB's `property` row and the PDB's live `t19` page in place, then saves both
to the USB or neither (see `docs/PDB.md`, "`tt=19` background colour"). Export
and repair never change either colour. A USB the app initializes starts purple
in both databases (rekordbox's own init uses the default).

Strict parity is intentionally separated from basic export success. A USB may be playable while still failing strict parity checks. The USB check in Health & Diagnostics compares the PDB and the eDB for deeper consistency such as:

- playlist membership equivalence across DB surfaces
- duplicate playlist-entry detection
- required metadata presence in PDB-linked rows
- media/analysis path consistency
- dictionary-id resolution integrity (artist/album/key/artwork references)

Strict parity also recognizes a small allowed-difference set where values are app-owned or analysis-path-specific. Current allowed-difference fields are `content.analysisDataFilePath`, `content.contentLink`, `content.masterContentId`, `content.masterDbId`, and `key.name`. Other compared fields are treated as blocking mismatches.

When strict mismatches are found, Repair USB corrects them; the check itself never writes.

When the USB has only one of the two databases, the strict parity repair creates the missing one first, as `initialize_usb` does, then merges every playlist of the other database into it through the same writers. Nothing is created until Repair USB runs. If the rebuild fails, the created database is removed, and a USB that had no PDB is never left with an empty one. The rebuilt database gets the other's play history in the same pass, linked by file path (see `sync_play_history` in `docs/DIAGNOSTICS_REPAIRS.md`). When both databases are missing there is nothing to rebuild from, and the fix is not offered.

Implementation anchors:

- export command façade: `backend/src/commands.rs`
- Tauri export handler: `backend/src/tauri_commands/export.rs`
- desktop invoke wiring: `desktop/src-tauri/src/main.rs`

## Verification links

- Export behavior: `backend/tests/export_functional.rs`, `backend/tests/export_shape_parity_functional.rs`, `backend/tests/pdb_writer_functional.rs`
- Frontend export flows: `vanilla-ui/tests/e2e/playlist_analysis_actions.spec.mjs`, `vanilla-ui/tests/e2e/usb_flows.spec.mjs`
