# DJ USB Tkit vs. Rekordbox

This page summarizes where DJ USB Tkit differs from
Rekordbox for the specific job both tools do: getting a library onto a USB
drive a CDJ/XDJ can play, and keeping that USB drive healthy.

This is not a full feature comparison — Rekordbox is a much larger application
(streaming integrations, DVS, video, Lighting, cloud library sync, and more).
The comparison below is scoped to library management, USB export, and USB
database health, which is what this project actually implements.

## Summary

| | DJ USB Tkit | Rekordbox |
| --- | --- | --- |
| Platform | Windows, macOS, Linux | Windows, macOS only ([no official Linux build](../docs/USB_IMPORT.md)) |
| License | Open source (AGPL-3.0-or-later) | Closed source, proprietary |
| Runs fully offline | Yes — local-first, no account or cloud dependency required | Has optional cloud/account-linked features |
| USB export sync control | Explicit `mirror` or `additive` mode per export, or a purge that leaves only the chosen playlists (see below) | Playlist re-export behavior is not user-selectable the same way |
| USB playlist sorting | Drag-and-drop or sort playlists already on the USB and the tracks in them, written back to PDB and eDB in place | Requires the library to be managed and re-exported from Rekordbox |
| USB diagnostics | One read-only check of both databases, in player terms, plus Check files for the audio and analysis files | Not exposed as a standalone diagnostic tool |
| USB repair | One-button repair (backup first, then every fix, then a re-check) for a defined set of PDB/eDB structural issues, hardware-validated | No equivalent user-facing repair tooling |
| Pre-export backups | Automatic timestamped PDB/eDB backups before every export and repair write | Not automatic in the same way |
| Analysis scope | Analyze only the tracks a target playlist needs, on demand | Typically analyzes more broadly as tracks are added |
| History session dates | Multi-source fallback chain fills in a session date even when PDB/eDB have none stored | N/A — imports what's on the USB as-is |

## Why this exists

Rekordbox owns the reference database format (PDB/eDB), and DJs are stuck
with it if they want to play off USB on Pioneer hardware. But Rekordbox
itself is a large, closed-source, Windows/macOS-only application, and the
parts of it that matter for USB prep — indexing, analysis, export, and
recovering a broken USB — are not independently inspectable, scriptable, or
fixable when something goes wrong. DJ USB Tkit re-implements just that slice,
openly, and adds tooling Rekordbox doesn't expose to users at all.

## Cross-platform, including Linux

Rekordbox has no official Linux release; DJ USB Tkit builds and runs on
Linux (Arch, Ubuntu/Debian, Fedora — see
[RELEASE_BUILD_INSTALL.md](RELEASE_BUILD_INSTALL.md)),
in addition to Windows and macOS.

## Open source

The full application — indexing, analysis, PDB/eDB writers, diagnostics, and
repair logic — is AGPL-3.0-or-later licensed and readable. See [LICENSE](../LICENSE) and
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Export you can control: mirror, additive or purge

Every export chooses one of two explicit sync modes, or purges the USB
(see [`docs/USB_EXPORT.md`](USB_EXPORT.md)):

- **`mirror`** — the USB playlist is replaced to exactly match the current
  local playlist.
- **`additive`** — new local tracks are appended to the USB playlist without
  touching or removing existing USB-side members.
- **purge** — the USB is left holding only the chosen playlists: the other
  playlists, the play history and every file they don't use are deleted, after
  a confirmation that says what goes.

This makes it possible to build up a playlist directly on a USB stick from
multiple sessions/machines without accidentally wiping prior additions, or to
force a clean resync when that's what's wanted instead.

## Reordering playlists directly on the USB

The USB Playlists panel's Edit order puts the playlists and folders on an
already-exported USB (also into other folders), and the tracks in them, in a new order by drag-and-drop
or a column sort; Save order writes it (`commit_usb_order_edit`). The playlist
order goes to `t07.sort_order` (and `parent_id` for a move into another
folder) in PDB, in place, and to eDB `playlist.sequenceNo` (and
`playlist_id_parent`); the track order to the PDB's t08 `entry_index` and the
eDB's `playlist_content.sequenceNo`. So the new order shows up on CDJs and in
Rekordbox itself, not
just in DJ USB Tkit — and strict-parity ordering checks stay green. See
"Playlist Reordering" in [`docs/PDB.md`](PDB.md). This works on the USB
directly; it doesn't require reordering the source playlist locally and
re-exporting.

## Diagnostics and repair for broken USB databases

DJ USB Tkit ships a read-only USB check (`run_usb_diagnostics`, and
`check_usb_files` for the audio and analysis files) and a one-button repair
for a defined catalog of PDB/eDB structural
problems — corrupted page footers, tombstoned rows, stale sentinel B-trees,
playlist parity mismatches between PDB and eDB, and more. See
[`docs/DIAGNOSTICS_REPAIRS.md`](DIAGNOSTICS_REPAIRS.md) for the full repair
catalog. A repair backs the databases up first, and repaired output has been validated on real CDJ-2000NXS,
CDJ-2000NXS2, and CDJ-3000 hardware (see
[`docs/HARDWARE_TEST_MATRIX.md`](HARDWARE_TEST_MATRIX.md)). Rekordbox does not expose
an equivalent repair surface for a broken export database — the common
workaround is deleting the `PIONEER` folder and re-exporting from scratch,
which loses history and any USB-only playlist state.

The check's PDB/eDB comparison is the *strict* part of that catalog: it verifies
that the PDB, which older players read, and the eDB, which newer ones read,
tell an identical story, not just that the USB works on the one player you
tested.
Different CDJ generations and firmware versions lean on PDB and eDB to
different degrees — a USB can play fine on the unit in front of you while
still disagreeing between PDB and eDB on playlist membership/order, track
metadata, dictionary IDs, or artwork, and surface that disagreement as a
problem on a different player. Strict parity checks both surfaces
field-by-field so the export is consistent across the CDJ lineup, not just
whichever hardware happened to be used for validation. Rekordbox's own
reference exporter produces this consistency by construction; DJ USB Tkit
verifies and repairs it explicitly since it's rebuilding both database
writers independently.

## Automatic backups before writes

Before every export and every repair, existing PDB/eDB files are
copied to a timestamped backup under `PIONEER/rekordbox/backups/` on the
drive itself, so a prior database state can potentially be restored. See
[`docs/USB_BACKUPS.md`](USB_BACKUPS.md).

## Hardware bugs found and worked around

Two CDJ firmware hang conditions were found through real hardware testing and
are actively defended against on export: track/playlist text with excessive
stacked Unicode combining marks ("zalgo" text), and text mixing too many
distinct Unicode scripts in a short string. Both have been observed to hang
CDJ browse/track-load screens; DJ USB Tkit caps and sanitizes text at export
time to avoid producing them. See the sanitizer notes in
[`docs/USB_EXPORT.md`](USB_EXPORT.md).

## Fast prep flow

Library scanning (indexing) and analysis (BPM/key/waveform/artwork) are
separate stages. Tracks are usable in playlists as soon as they're indexed;
analysis can then be run only for the tracks a specific target playlist
actually needs, instead of requiring broader up-front analysis. See
[`docs/LIBRARY_ANALYSIS.md`](LIBRARY_ANALYSIS.md).

## Tolerant USB import

Import reads PDB, eDB, and (optionally) Rekordbox's own local `master.db` as
fallback sources, resolves conflicts across them, and returns partial-but-usable
data with warnings when metadata is incomplete or corrupted rather than
failing the whole import. See [`docs/USB_IMPORT.md`](USB_IMPORT.md).

## Guessing dates for undated history sessions

CDJ history playlists don't reliably carry a usable session date in PDB/eDB.
When importing USB history, DJ USB Tkit resolves a date for each session
through a fallback chain instead of leaving it blank:

1. a date recorded directly on the parsed PDB history row, when present;
2. failing that, DJ USB Tkit's own export log (a local, app-written record
   that fingerprints which tracks were exported together and when) matched
   against that history session's track set;
3. failing that, the latest track `date_added`/`date_created` among the
   session's own tracks, carried forward across older, still-undated
   sessions in numeric history-slot order so gaps interpolate instead of
   showing nothing.

This is import-time inference for display, not a database write — the
underlying USB history rows aren't modified by it. See
`apply_history_dates_from_export_log` and
`apply_history_dates_from_track_date_created` in
[`backend/src/service/usb/history.rs`](../backend/src/service/usb/history.rs) and
[`backend/src/service/export_log.rs`](../backend/src/service/export_log.rs).
