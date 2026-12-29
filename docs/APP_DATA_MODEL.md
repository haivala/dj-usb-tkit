# App Data Model

This document describes the core entities exchanged between backend commands and UI flows.

For USB database field-level inventories, see `docs/PDB.md` and `docs/eDB.md`. For how these
entities move between the UI, the backend and the USB's databases, see `docs/APP_DATA_FLOW.md`.

## Core entities

### Track

Represents a local library track. Core fields include identity, display metadata (title/artist/album), timing metadata (duration, BPM), and analysis/artwork paths.

`is_usb_path` (sent to the frontend as `isUsbPath`) is derived, not stored: every command that returns `Track` rows to the frontend (`get_playlist_tracks`, `browse_source_files`, the analysis and edit responses) computes it fresh through `UsbPathCheck::is_usb_path` (`backend/src/service/settings.rs`), matching `file_path` against every known USB device root in the `usb_devices` registry (including pruned ones — same `untainted_usb_root_paths`/`browse_path_matches_root` logic `resolve_playback_source` already uses for playback safety). This replaced a frontend heuristic that only checked the currently-selected USB root.

`rekordboxDbSource` / `mixxxDbSource` are stored flags (`tracks.rekordbox_db_source`, `tracks.mixxx_db_source`) recording that the track was imported from a rekordbox or Mixxx library; a track in both carries both. The library filter uses them to show or hide those tracks (see `docs/EXTERNAL_LIBRARIES.md`).

#### A track is its audio, not one path

The same bytes at two paths are one track. `tracks.file_path` is where the track's own file is; every other place the folder scan, the library listing or a library import found the same bytes is a row of `track_file_copies` (`service::track_copies`): the copy's path, the track it belongs to, the size, modification time and content hash it was compared at, and which imported libraries list that path (`rekordbox_db_source` / `mixxx_db_source`, per path, beside the track-level flags above). A copy's path is never also a track's `file_path`, including another spelling of the same path on disk (a case-only difference or a symlink alias): two paths that resolve to one file are one track, with no copy row and no duplicate-file warning, and the track keeps the on-disk spelling. The track's id, analysis, cues, edits, playlist places, USB links and library flags are shared by all its places.

- **Which path a row carries.** A library row names the file in what is shown: the track's own path when its folder is shown, else a shown folder's copy (the first by path), else, for a track whose own file is a source folder's and that shows only through an imported library, the copy that library lists. Playlist, history and other rows carry the track's own path. Show in folder and playback (`resolve_playback_source`, which plays a row's copy when the request's `filePath` is one) use the row's path.
- **When the track's own file goes.** Removing its source folder, or a scan no longer finding the file, first tries the copies (`promote_copy`), including a copy the listing recorded before any scan: a copy in a source folder first, then one an imported library lists, then by path. A copy not on disk is passed over; one whose content hash no longer matches is forgotten. The first good copy becomes the track's `file_path`, and the track keeps everything. With no copy, a track that rekordbox or Mixxx holds stays, whether its folder was removed or a scan no longer finds its file, as an import keeps one whose file it can't find; any other is deleted, as before.
- **Staying true.** A copy whose size or modification time changed is forgotten and compared again when next met; so are the copies of a track whose own file changed. A folder's copies go with the folder when it is removed, and move with it when it is relocated or spelled another way.

`formatExt` is always populated on the wire, never inferred by the frontend. The scanner sets it from the file extension at index time; `row_to_track` falls back to `audio::format_ext_from_path(file_path)` for rows whose column is `NULL` (legacy rows, master.db import, USB placeholder merge). `UsbTrack` carries the same field, derived from the PDB track path. This replaced a frontend `describeTrackFormat` path-inference branch.

### Playlist and PlaylistTrack

`Playlist` is the user-managed container. `PlaylistTrack` stores ordered membership and position within the playlist; the same track may appear more than once, and each membership row is a separate occurrence with its own id and position.

A playlist imported from rekordbox or Mixxx stores its source in `playlists.import_source` (`<library>:<kind>:<id>`), so importing that list again updates it instead of creating a copy (see `docs/EXTERNAL_LIBRARIES.md`). `list_playlists` derives `importedFrom` ("Mixxx" / "rekordbox") from it for the playlist header.
A playlist imported from an M3U file stores `m3u:playlist:<file path>` there, and the file's
modified time in `playlists.import_source_mtime` (seconds, set on import and on every update
from the file; a `0.9.3-m3u-import-source-mtime` data migration baselines playlists imported
before the column existed, and a read baselines a playlist whose time is still NULL once its
file can be read). `list_playlists` answers `canUpdateFromFile` (the source parses as an M3U
playlist path) and `updateConfirmText`; `get_playlist_tracks` answers `updateTooltip` from one
stat of that file: changed since import, matches, or not found.

### TrackCue and the beat-grid first beat

The `track_cues` table holds user-editable cue points, one row per cue,
`ON DELETE CASCADE` from `tracks`. This app targets CDJ playback directly, so a
cue is just a position + colour + name. A **hot cue** (the default) is written
on export as *both* a memory point and a hot-cue pad (A–H by position order);
**at most 8** per track. A **memory cue** (`is_memory`) is a memory point only,
any number of them.

| column | notes |
| --- | --- |
| `position_ms` | cue position from track start |
| `color_id` | palette index (`service::cues::HOTCUE_PALETTE`, 1–8); defaults to green |
| `name` | optional comment/label |
| `sort_order` | insert order |
| `is_playback_start` | `1` for the track's optional playback-start cue: a memory point only (no pad, colour or name), never after the first hot cue, not counted in the 8. `TrackCue.playbackStart` on the wire. See `docs/CUE_EDITOR.md`. |
| `is_memory` | `1` for a memory cue: a memory point only (no pad), optional name and colour (`color_id` NULL when uncoloured), not counted in the 8, never on a hot cue's or the start cue's position. `TrackCue.memory` on the wire. See `docs/CUE_EDITOR.md`. |

The beat-grid anchor is `tracks.first_beat_ms` (already present). A companion
`tracks.first_beat_ms_source` column (`'estimated'` default, `'user'` once
edited) tells re-analysis to keep a user-set value instead of overwriting it
with `estimate_first_beat_ms`.

`tracks.bpm_min` / `tracks.bpm_max` hold a beat grid's lowest and highest
tempo when the tempo changes within the track (a rekordbox grid, or a stick's
own ANLZ): `tracks.bpm` is the average then, and stays the value written to
the stick. Both are `NULL` for a constant grid, and cleared when the track is
analyzed again or its BPM or first beat is edited here. See
`docs/EXTERNAL_LIBRARIES.md`.

`tracks.genre` comes from the file's tag on scan. A genre set in the cue editor
also sets `tracks.genre_source = 'user'`, and then rescans and rekordbox /
Mixxx imports leave it as it is. `tracks.rating` (0–5 stars) and
`tracks.color_id` (0 none, 1–8 rekordbox's pink to purple) are set only by the
cue editor and the selection bar's Edit.

Cues and the first beat are read via `get_track_detail` (returns `TrackDetail`
= `Track` + `firstBeatMs` + ordered `cues` + `detailWaveform`, the raw PWV5
colour-detail waveform for the modal) and replaced atomically via
`save_track_analysis_edits` (`cues: [{ positionMs, colorId, name, playbackStart }]`).
`TrackCue` is **not** on the grid `Track` model — only the per-track modal
fetches it. On save the local ANLZ cache (`.DAT`/`.EXT` at `waveform_peaks_path`)
is rewritten in place (`PQTZ`/`PQT2` + `PCOB`/`PCPT` + `PCO2`/`PCP2`, each cue
doubled to a memory + hot entry) and `last_exported_*` is cleared on every
playlist containing the track. See `docs/USB_EXPORT.md` / `docs/USB_IMPORT.md`
for the USB round-trip.

### UsbDevice, UsbPlaylist, UsbTrack, UsbHistory

These entities represent USB-side discovered state:

- connected USB root and identity
- imported playlist and history metadata
- USB track metadata (including `formatExt`, derived from the track's USB path) and optional preview payload fields

They are read from whichever of the USB's databases it has, the PDB first and the eDB where
there is no PDB, through the layer in `docs/APP_DATA_FLOW.md`.

`UsbDevice` state is backed by the local `usb_devices` table: one row per
drive this computer knows, carrying where it was last seen (`root_path`) and
mount/first-seen/last-seen state. A named drive's row is found by its name
(`name_slug`), wherever it mounts; an unnamed drive's by its mount path, one
row per path. So sticks that share a mount path (one drive letter on Windows,
one volume label on Linux) each keep their own row once named.
`usb_track_cues` holds the cues each USB track had when the library last read or
wrote it, to tell cues set on a player apart (`service::cue_sync`).

`track_usb_links` records which local track row corresponds to a given
media path on a drive, and `usb_device_exports` records per-drive playlist
export history even when that drive is not currently mounted. A rekordbox or
Mixxx list exported without importing it has no app playlist: its record has
`playlist_id` `NULL` and the list's key in `external_playlist_key`
(`rekordbox:playlist:42`, `mixxx:crate:4`), from which the Export playlists
page reads its "Last exported". What a mirror export removes is read from the
stick itself; the per-playlist record of written files the app kept before
(`export_owned_files_v1:` settings) is deleted by a data migration.

A named drive's row holds its user-assigned name (`label`, shown while the
drive isn't plugged in), its size and this computer's last export to it, to tell it
apart from a copy (see `docs/USB_EXPORT.md`'s "USB drive naming" section).
The name of record is a marker file on the drive itself.

Removing a drive from the recent list forgets it: its links and export
records go, then the track rows only those links kept (rows under a source
folder, from rekordbox or Mixxx, or in a playlist stay), its name is free, and
its HDD cache with the archived backups is deleted, and so is the cache its
mount path had before it was named (unless a listed drive mounts there). A mount path left without
a row keeps a forgotten one (`deleted_at`), so it still counts as removable
media. A drive that stays in the list keeps its links, also to files since
deleted from it; only removing the drive clears them.

The recent list always holds every drive this computer keeps anything of: on
each app start, `sync_recent_usbs_at_start` brings back the drive of each HDD cache dir
no listed drive has (a removal that kept the cache, or whose delete failed). A
forgotten row the dir is for comes back as it was; otherwise a row named by
the dir's key, with no known folder (`root_path` empty, never counted as
removable media). The list marks a drive this computer keeps no cache of
`missing` (shown red); it's forgotten like any other. A drive that isn't
plugged in isn't red: being away is normal.

### WarningEntry

Typed non-fatal warning/error payload used in diagnostics, import, export, and repair responses.

## Response payload families

Common command payload groups include:

- USB fetch payloads (`FetchUsbPlaylistsData`, `FetchUsbHistoriesData`)
- diagnostics payloads (`RunUsbDiagnosticsData`, with the playlist comparison)
- repair payloads (`RepairUsbDiagnosticsData`)
- export payloads (`ExportToUsbData`)

## Identity and export linkage

Export maintains app-owned identity values for stable metadata linking:

- app-level `masterDbId`
- app-level `contentLink`
- per-track `masterContentId`

These are intentionally app-owned and persisted locally rather than copied from arbitrary external USB references.

## Minimum relationship expectations

- `PlaylistTrack.playlistId -> Playlist.id`
- `PlaylistTrack.trackId -> Track.id`
- `TrackFileCopy.trackId -> Track.id` (`track_file_copies`; a merge moves a track's copies to the track kept and retargets every playlist and history entry without dropping repeated occurrences)
- `UsbPlaylist.usbDeviceId -> UsbDevice.id`
- `UsbTrack.usbDeviceId -> UsbDevice.id`
- `UsbHistory.usbDeviceId -> UsbDevice.id`
- `TrackUsbLink.trackId -> Track.id`
- `TrackUsbLink.usbDeviceId -> UsbDevice.id`
- `UsbDeviceExport.usbDeviceId -> UsbDevice.id`

## Settings model

Settings are stored as key/value records in backend storage, with frontend persistence mirroring selected keys for UX continuity.

`set_frontend_setting` only accepts keys listed in `frontend_ui_setting_keys` (`backend/src/service/settings.rs`); any other key fails with "unsupported frontend setting key". A new `FRONTEND_DB_KEY_*` in `vanilla-ui/settings_keys.mjs` must be added there too; the backend test `frontend_ui_setting_keys_cover_every_frontend_db_key` fails when one is missing.

## Data migrations

One-time upgrades of data that an older app version wrote live in one registry,
`MIGRATIONS` in `backend/src/service/migrations.rs`. The `data_migrations` table
(`id`, `applied_at`) records which ones have run. Schema changes are separate: they
stay in `db.rs` `migrate()` and are versioned by `schema_version`.

- **Startup** migrations are quick and run at the end of `BackendService::new`, before
  the UI reads anything. Moving USB devices out of the old settings keys, filling
  `match_fingerprint` and merging duplicate USB placeholder tracks are of this kind.
  So is `0.6.7-long-track-waveforms`: analysis before 0.6.7 drew a track longer than
  its decode cap (24,000,000 samples, about 9 minutes at 44.1 kHz; 48 kHz assumed when
  the rate is unknown) as its first part stretched over its whole length
  (`docs/WAVEFORMS.md`, "Decode Bounds"). Its cached bundle in `analysis/waveforms` is
  deleted and `waveform_peaks_path` cleared, so the track needs analysis again; BPM,
  key, cues and edits stay. A transcode that long loses its waveform bundle, which
  export draws again. Bundles from rekordbox or a USB aren't the app's and stay.
  `0.6.7-stratum-v1-analysis` does the same for a track whose BPM is still stratum's
  raw estimate (`bpm_analyzer = "stratum"`, written up to 0.3.3): the new analysis
  replaces that BPM, its beat grid and first beat, so every bundle in
  `analysis/waveforms` is from the current analysis. A separate id, so it also runs
  where `0.6.7-long-track-waveforms` already has. `0.6.7-forget-removed-usb-drives`:
  up to 0.6.6, removing a drive from the list only hid it, keeping its USB links and the
  track rows made for its tracks, which slowed every library listing. Those links and export
  records go, then the track rows from a stick (linked to a removed drive, or with their file
  on a known drive's path) that nothing keeps; a library track is never looked at. The
  removed drives' HDD caches stay: removing them didn't say they would go. They come back
  into the recent list (`sync_recent_usbs_at_start`), to forget there.
  `0.8.0-bpm-ranges` fills `bpm_min` / `bpm_max` for tracks that came from
  rekordbox and still have their ANLZ bundle, by reading the grid's `PQTZ`; a
  track already analyzed here or edited in the cue editor keeps `NULL`.
  `0.8.0-file-modified-at-integer` rebuilds `tracks` with `file_modified_at`
  as an INTEGER, and `0.8.0-key-usb-devices-by-name` rebuilds `usb_devices`
  around a `name_slug`, folding the older `usb_drive_names` registry into it
  and making one row of a drive that was seen at several paths. Those three
  used to be calls inside `Db::migrate`; they are recorded ids now, so each
  runs once and no-ops after.
  `0.9.3-same-file-case-copies` removes `track_file_copies` rows recorded for
  another spelling of the track's own file (case-only or a symlink alias) and
  respells the track to the directory entry; a file on an offline share is
  left for the next scan or import to heal.
  `0.6.7-split-analysis-engine`: up to 0.6.6 one setting (`ui_analysis_engine_v1`) chose
  the engine for both BPM and key; its value becomes `ui_bpm_engine_v1` and
  `ui_key_engine_v1`, unless one is already set, and the old key goes. A key with an empty
  `tonality_source` on a track whose `bpm_analyzer` is this app's (`stratum…`, `essentia`) takes
  that analyzer: up to 0.6.6 one run and engine found both, and only the BPM's source was
  recorded. A key from a file tag or an import keeps its own source, or none.
- **Background** migrations run through the `run_data_migrations` command. The frontend
  calls it once after the initial load, and it shows in the footer progress bar as a
  `migration` job. With nothing pending it returns at once and emits no job events. While
  one runs, starting analysis and saving analysis edits are refused with "Finishing a data
  upgrade", so a fresh analysis file can't be overwritten. `0.3.7-cache-beat-grids`
  rewrites cached beat grids in the 0.3.7 format (`docs/WAVEFORMS.md`, "Beat-grid
  layout"), and `0.3.7-cache-mp3-seek-index` adds rekordbox's `PVBR` seek index to
  cached MP3 bundles from their source files ("Seek-index chunks"). A track whose source
  file is missing has its cached bundle deleted and is marked for analysis, so it is
  rebuilt, seek data included, once the file is back. `0.7.3-cache-flac-seek-index` adds
  the `PVB2` seek index to cached FLAC bundles the same way; a FLAC whose file is missing
  keeps its bundle as it is, since it works without `PVB2`.
  `0.9.2-mp3-timeline` (`service/mp3_timeline.rs`) moves what was saved up to 0.9.1 to
  where the players have an MP3's audio (`docs/WAVEFORMS.md`, "MP3 timeline"): cached
  detail waveforms (4 entries at 44.1 kHz, without drawing them again), length, first beats
  and cues, 26 ms later. Values from rekordbox or a player stay; Mixxx's move by Mixxx's own
  offset. A first beat set by hand then snaps to the beat in the audio, at the track's BPM,
  when that is within 40 ms, since one set by ear was 25 ms further off; cues set by hand
  move with it. A track whose file is missing is told by its bundle's `PVBR`. Transcodes
  made from such an MP3 become outdated. `PWV3` of every format also loses the up to 4
  entries it was stretched by. A track has no waveform while its files are written, so one
  stopped there needs analysis and is never moved twice.

A migration that finishes is recorded and never runs again. One that reports
`RetryLater` or fails is logged, isn't recorded, and runs again on the next launch; it
never stops the app from starting.

To add one, append an entry to `MIGRATIONS`, with a new id such as
`"0.3.8-what-it-does"`. Rules:
- ids are never renamed or reused;
- a migration must be safe to re-run, so it touches only data still in the old state and
  writes files atomically (a crash before it is recorded just repeats harmless work);
- a `Background` migration reports progress per item.
