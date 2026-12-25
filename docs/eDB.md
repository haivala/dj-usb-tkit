# eDB

This document describes the eDB database used on USB exports. It
records facts implemented by this repository and facts required for export,
import, diagnostics, and repair behavior.

## How eDB Works

`exportLibrary.db` is the encrypted SQLite database stored at
`PIONEER/rekordbox/exportLibrary.db` on a USB export. In this repository, eDB
means encrypted DB.

eDB sits beside `export.pdb`, the legacy binary PDB database:

- Hardware players read both databases.
- CDJ-3000 reads eDB as the primary database.
- CDJ-2000NXS2 and older players read PDB as the primary database.
- Desktop DJ software validates the USB as a combined database set.

eDB contains the richer relational model for tracks, playlists, dictionaries,
history, navigation menus, user tags, and recommendation metadata. PDB contains
the legacy player-oriented binary surface. A compatible export has matching
playlist and track meaning across both databases, but the two files are not
interchangeable mirrors.

Normal export writes eDB playlist and track data first, then writes PDB so the
PDB playlist ids and ordering match the eDB result. `exportExt.pdb` can carry
newer extension tag data on some vendor USBs, but this app does not write that
file and keeps any existing `exportExt.pdb` byte-stable.

## Compatibility Rules

Known eDB rules:

- eDB is a SQLCipher-encrypted SQLite database.
- The baseline schema listed here is what this repository initializes for fresh
  USB roots.
- Existing USBs can have schema variants. The implementation probes table and
  column existence before writing optional fields.
- eDB `playlist_content` is authoritative for eDB-side playlist membership and
  order.
- eDB `category` is the Active Category state; hidden categories remain present
  with `isVisible = 0` and `sequenceNo = 0`.
- eDB `menuItem` remains the full category catalog; normal playlist export does
  not trim it.
- Strict parity compares eDB against PDB, but the check does not mutate
  either database.

## Schema Layout

The baseline eDB schema contains these table families:

| Table family | Tables | Current use |
| --- | --- | --- |
| content and metadata dictionaries | `content`, `artist`, `album`, `key`, `genre`, `label`, `color`, `image` | track metadata and id-to-name/path resolution |
| playlist and membership | `playlist`, `playlist_content` | playlist tree rows and ordered membership |
| history and membership | `history`, `history_content` | history sessions; a CDJ-3000 writes them at `dbVersion` 10000 (see below) |
| cue and hot-cue banks | `cue`, `hotCueBankList`, `hotCueBankList_cue` | `cue` is populated on export from the app's `track_cues` (see below); `hotCueBankList*` remain baseline-only |
| navigation/config | `property`, `menuItem`, `category`, `sort` | device/db metadata, browse catalog, visible category state, sort state |
| user tags and recommendations | `myTag`, `myTag_content`, `recommendedLike` | user/My Tag tree, tag-to-track links, recommendation rows |

Baseline indexes currently initialized:

| Index | Table/column |
| --- | --- |
| `index_hotCueBankList_cue_hotCueBankList_id` | `hotCueBankList_cue.hotCueBankList_id` |
| `index_myTag_content_content_id` | `myTag_content.content_id` |
| `index_myTag_content_myTag_id` | `myTag_content.myTag_id` |
| `index_playlist_content_playlist_id` | `playlist_content.playlist_id` |

## Content Rows

`content` is the central track metadata table used by import, export, parity,
and repair.

Known `content` columns:

| Column | Usage in app |
| --- | --- |
| `content_id` | primary track identity key; playlist/history membership linkage |
| `title` | core display/parity metadata |
| `titleForSearch` | search-oriented normalized title metadata |
| `subtitle` | optional subtitle/mix-name family |
| `bpmx100` | tempo parity and DJ metadata |
| `length` | duration parity and API duration mapping |
| `trackNo` | track number parity |
| `discNo` | optional disc metadata |
| `artist_id_artist` | primary artist dictionary linkage |
| `artist_id_remixer` | remixer linkage |
| `artist_id_originalArtist` | original-artist linkage |
| `artist_id_composer` | composer linkage |
| `artist_id_lyricist` | lyricist linkage |
| `album_id` | album dictionary linkage |
| `genre_id` | genre dictionary linkage |
| `label_id` | label dictionary linkage |
| `key_id` | key dictionary linkage |
| `color_id` | color dictionary linkage |
| `image_id` | artwork linkage into `image` table |
| `djComment` | comment metadata used in parity/roundtrip |
| `rating` | rating metadata used in diagnostics/parity |
| `releaseYear` | release-year metadata |
| `releaseDate` | export release-date policy target |
| `dateCreated` | origin-date fallback chain target |
| `dateAdded` | export-run date target |
| `path` | core media path used for identity and parity |
| `fileName` | optional file-name metadata |
| `fileSize` | metadata parity and diagnostics |
| `fileType` | metadata parity |
| `bitrate` | metadata parity |
| `bitDepth` | metadata parity |
| `samplingRate` | metadata parity |
| `isrc` | identifier metadata |
| `djPlayCount` | play-count metadata |
| `isHotCueAutoLoadOn` | hot-cue auto-load export flag |
| `isKuvoDeliverStatusOn` | publish/export flag |
| `kuvoDeliveryComment` | optional delivery-comment metadata |
| `masterDbId` | app-owned export identity scope |
| `masterContentId` | app-owned per-track export identity |
| `analysisDataFilePath` | analysis bundle path used by import/export/parity |
| `analysedBits` | analysis/status bitfield: 41 on a new row with analysis, 105 once the row is re-exported (as rekordbox) |
| `contentLink` | app-owned identity/linkage value |
| `hasModified` | change state tracking |
| `cueUpdateCount` | cue-update counter metadata: NULL on a new row without cues, empty string once re-exported without cues. rekordbox's value is its tally of cue edits, +1 for each add or removal (it rose from 9 to 13 after 4 edits, with 9 cues on the track both times). The app counts the same way, from the analysis files before and after its write: an export or a USB cue editor save adds one per cue added and one per cue removed (a moved cue is both; a new name or colour adds nothing). A row without a count starts at the cues the track had. A CDJ-2000NXS2 leaves it alone, so cues set there are missing from it |
| `analysisDataUpdateCount` | analysis-update counter metadata: NULL on a new row, 2 once re-exported, then unchanged (as rekordbox) |
| `informationUpdateCount` | information-update counter metadata: NULL on a new row, 2 once re-exported, then unchanged (as rekordbox) |

Export updates `content` rows for exported tracks from the app's canonical
playlist/track model.

## Playlist and History Rows

Playlist rows live in `playlist`:

| Column | Usage |
| --- | --- |
| `playlist_id` | playlist identity |
| `sequenceNo` | sibling/order field |
| `name` | UI-visible playlist or folder name |
| `image_id` | optional playlist artwork link |
| `attribute` | folder/list semantics and filtering |
| `playlist_id_parent` | hierarchy support |

Playlist membership rows live in `playlist_content`:

| Column | Usage |
| --- | --- |
| `playlist_id` | playlist id |
| `content_id` | linked track id |
| `sequenceNo` | order inside the playlist |

History rows live in `history` and `history_content`:

| Table | Usage |
| --- | --- |
| `history` | history playlist identity, order, name, attribute, and parent id |
| `history_content` | ordered track membership for history sessions |

Every stick seen with history has it in the PDB's `t11/t12` (`docs/PDB.md`).
A CDJ-3000 also writes these tables when `property.dbVersion` is 10000, as
rekordbox 7 and `initialize_usb` write it. What has been seen:

- CDJ-2000NXS2 (firmware 1.87): never. It reads and writes only the PDB, also
  with `dbVersion` 10000 in the eDB and `"10000"` in the PDB's `t19` rows.
- CDJ-3000, `dbVersion` 1000: it left them alone. A session it recorded after
  an app export is only in the PDB; the eDB's sessions there are older copies
  of the PDB's.
- CDJ-3000, `dbVersion` 10000: it wrote its sessions to both databases, under
  the same ids. Its `history_content` names tracks by their PDB
  id, which on that stick is not always the eDB's `content_id` for the same
  file, so some entries name a missing or different `content` row.
- eDB history on other sticks, `dbVersion` 1000 and 10000, matches the PDB's
  sessions with tracks linked by path, as the history sync below writes it.

Because of that, USB History prefers the PDB's copy of a session
(`docs/USB_IMPORT.md`).

The repair's history sync (`sync_play_history`, `plan_history_sync` in
`backend/src/service/repair/history.rs`) writes each session the way USB
History shows it to the database whose copy differs. A new eDB session keeps
its id as `history_id`, with `sequenceNo`, `attribute` and
`history_id_parent` 0; its entries keep their entry index as `sequenceNo`,
and each track is linked to the eDB's `content_id` by file path, never by id.
A session whose `content_id`s are the PDB's track ids, as on the `dbVersion`
10000 stick above, is just a differing copy: it is rebuilt from the PDB's
copy the same way.

## Dictionary and Artwork Rows

Dictionary and artwork tables resolve ids used by `content` rows:

| Table | Usage |
| --- | --- |
| `artist` | artist id to name/search name |
| `album` | album id to name, artist id, optional image id, search name |
| `key` | key id to key name |
| `genre` | genre id to name |
| `label` | label id to name |
| `color` | color id to name |
| `image` | artwork image id to path |

Diagnostics and strict parity use these tables to detect dictionary-id
collapses, for example a non-resolving artist, album, key, or artwork id where
linked metadata should exist.

## Navigation and Menu Tables

Navigation/config rows live in `property`, `menuItem`, `category`, and `sort`.

| Table | Usage |
| --- | --- |
| `property` | device/db metadata (`dbVersion` `10000` as rekordbox 7 and `initialize_usb` write it, `1000` from rekordbox 6), content count, background color type (player background colour, 0 = default, 1–8 = pink, red, orange, yellow, green, aqua, blue, purple; kept apart from the PDB's `t19` byte 9, see `docs/USB_EXPORT.md` "Background colour"), My Tag master DB id |
| `menuItem` | full browse-category catalog: kind and display name |
| `category` | Active Category state: linked `menuItem`, visible order, hidden state |
| `sort` | visible/selected sort settings per menu item |

Initialization seeds these tables with known-good defaults so fresh USB roots
start with complete menu and sort metadata.

### Active Category Behavior

`menuItem` is the category catalog. `category` is the Active Category state: it
links selected `menuItem` rows and stores their visible order.

When a category is removed from Active Category, vendor software keeps the
catalog row and hides the `category` row instead of deleting the corresponding
PDB `t16` catalog row. For KEY (`kind = 139`), the resulting state is:

- `menuItem`: KEY remains present.
- `category`: KEY remains present but hidden (`isVisible = 0`, `sequenceNo = 0`).
- PDB `t16`: KEY remains present in the full 27-row catalog.

The app follows this behavior for menu saves. PDB `t16` repair is a separate
operation used only when the PDB catalog itself has been truncated.

## User Tag Rows

User tag rows live in `myTag` and `myTag_content`:

| Table | Usage |
| --- | --- |
| `myTag` | user/My Tag tree: top-level tag groups and child tags |
| `myTag_content` | tag-to-track links through `myTag_id` and `content_id` |

Fresh initialization seeds the user tag tree with the baseline groups and child
tags used by the current schema. `exportExt.pdb` can also carry newer extension
tag data on vendor USBs, but this app does not currently write it.

## Export Writer Behavior

Export writes eDB from one canonical playlist/track model, including:

- playlist rows and ordered playlist membership;
- core `content` metadata for exported tracks;
- media path, analysis path, identity fields, and dictionary/artwork links;
- date fields with explicit policy: `dateAdded`, `dateCreated`, and
  `releaseDate`;
- eDB `playlist.sequenceNo` matching the same parent-scoped order used for PDB
  `t07.sort_order`.

Export writes eDB before PDB. The PDB writer then uses the eDB playlist id and
sort order so both database surfaces describe the same exported playlist.

Outside of export, the user-triggered `commit_usb_order_edit` command (Edit
order on the USB Playlists page, see `docs/PDB.md` "Playlist Reordering") writes
every leaf playlist's position in the whole list to `playlist.sequenceNo`,
matched by folder path and name, including playlists with no PDB row — a flat,
non-parent-scoped order, unlike the per-parent order export assigns to a newly
exported playlist. An edited playlist's track order goes to
`playlist_content.sequenceNo`, renumbered from the playlist's lowest one, in the
same transaction; the eDB is checkpointed before it is saved to the USB.

## Repair and Parity Behavior

Repair flows can:

- remove stale `content` and `playlist_content` references;
- synchronize eDB history tables from parsed PDB-derived history payloads;
- apply strict parity upgrade behavior while preserving the report-vs-repair
  boundary;
- mirror eDB `category` state from PDB menu kinds for explicit menu repair;
- rebuild PDB `t16` and PDB `t17` menu/category surfaces from eDB menu data
  when the user explicitly requests the PDB menu restore action.

Strict parity compares concrete PDB/eDB relationships:

- playlist existence on both sides;
- playlist membership counts and ordering;
- per-track core metadata presence and value alignment;
- media and analysis path consistency;
- dictionary-id resolution for artist, album, key, and artwork references.

Most shared fields are `must_match`. Current allowed-difference fields are
`analysisDataFilePath`, `contentLink`, `masterContentId`, `masterDbId`, and
`key.name`.

**`playlist_id` collision avoidance must consider all rows, not just
`attribute = 0`.** `replace_export_playlist_row_with_identity`
([`backend/src/edb/write.rs`](../backend/src/edb/write.rs)) reassigns a colliding existing row before
inserting a playlist at a specific target `playlist_id`; a relocated folder
takes its children along (their `playlist_id_parent` follows). The row it
replaces is the same-named playlist in the same folder only: same-named
playlists in other folders are other playlists. The `playlist_id`
UNIQUE constraint applies across the whole `playlist` table regardless of
`attribute` — folders (`attribute != 0`) share the same id space as
playlists (`attribute = 0`). Scoping the collision *check* or the
reassignment *update* to `attribute = 0` lets a same-id folder row go
undetected (or detected but left unmoved), so the subsequent `INSERT` fails
with `UNIQUE constraint failed: playlist.playlist_id`. This surfaced on a
real corrupted export (the additional-fix fixture) where several playlists that only
existed in eDB (needing a fresh PDB-side id) landed on ids already occupied by an
eDB-side folder row. The id is allocated inline in `merge_strict_parity_playlists`
(`backend/src/service/repair/strict_parity.rs`) against every PDB tree id (folders and
playlists) plus the ids it has already handed out. Regression test: `replace_export_playlist_row_with_identity_relocates_folder_collider`
in [`backend/src/edb/tests.rs`](../backend/src/edb/tests.rs)'s own test module.

## Known Unknowns

These eDB areas are intentionally handled conservatively:

- optional/variant schema columns on USBs not initialized by this app;
- optional columns such as `imageFilePath_id` that may appear on some USBs;
- tag data carried only through `exportExt.pdb`, which this app keeps
  byte-stable rather than rewriting;
- hot-cue-bank, recommendation, and metadata families not actively
  mutated by normal export.

The current policy is to probe schema shape before writing optional fields and
to keep report commands read-only.

### `cue` table on export

`write_edb_cues_for_content` (in `export_helpers/edb_export.rs`) rewrites the `cue`
rows for each exported track's `content_id` from the app's `track_cues`
(max 8 hot cues, any number of memory cues):

- `DELETE FROM cue WHERE content_id = ?` then **two `INSERT`s per hot cue** —
  a memory row and a hot row — and **one per memory cue** and for the
  playback-start cue (columns probed against the USB's actual `cue` schema);
- `kind` = `0` for a memory row / `1` for the hot row; `colorTableIndex` =
  the palette index on the hot row / `-1` on a hot cue's memory row and the
  start cue's / a memory cue's own colour, or `-1`; `cueComment` = the cue's
  name;
- `inUsec = position_ms × 1000`, `in150FramePerSec = round(position_ms × 0.15)`,
  `outUsec`/`out150FramePerSec` = `-1`;
- MPEG-frame / block-offset / decoding-start columns are written `0` — the
  player recomputes precise seek anchors from `inUsec` + the ANLZ file (**risk
  flagged**: unverified on hardware);
- `content.cueUpdateCount` goes up by the cues added and removed (`''` stays for
  tracks that never had one) and
  `isHotCueAutoLoadOn` is set.

`hotCueBankList` / `hotCueBankList_cue` are still left empty — CDJs read A–H
pads from the `cue` table plus the ANLZ `PCPT`/`PCP2` chunks.
