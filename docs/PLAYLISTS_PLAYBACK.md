# Playlists + Playback

## How it works

Playlist management follows a local flow: create playlists, add tracks, keep order by stored playlist position, and remove tracks when needed. The same playlist context remains available while moving between library and USB sections.

Playback is backend-driven. Playback requests include the originating track id
when one is available, regardless of whether the user started playback from
the library, a local playlist, a USB playlist, or USB history. The backend
uses that id first when it points at a genuine local track; otherwise it falls
back to verified metadata matching and can still use the USB source path when
no safe local match exists.

Transport state is pushed through backend events, so the UI reflects start/progress/stop updates without tight polling loops.

In the sidebar, hovering a playlist shows a drag handle on its left and a pencil next to the
delete button. Drag the handle to reorder the playlists; click the pencil, or double-click the
name, to rename one. New playlists appear at the top.

The Playlists heading holds three small buttons: Import (↧, only when a rekordbox or Mixxx
library is found), New folder and New playlist (+). New folder and New playlist create inside the selected
folder (the folder last clicked; opening any view clears the selection), else at the top. Drag a playlist or a folder onto
the middle of a folder to put it inside (at the end; the folder opens), or onto the top or
bottom edge of a row to put it before or after that row. Folders nest as deep as you like.
Clicking a folder opens or closes it, and the app remembers which are closed. Hovering a folder
shows a + that makes a new playlist first in it, and a pencil to rename it. Deleting a folder
deletes only the folder: what it held moves up one level, in its place, and no playlist is
deleted.

The sidebar order is the app's own: it doesn't change the USB, whose playlist order is set in
USB → Playlists. Folders do go on the USB: a playlist in folders is exported into the same
folders there (see `docs/USB_EXPORT.md`), and the Add to… dialog and the Export playlists page
list the playlists in the sidebar's tree, every folder open and indented as in the sidebar; a
folder's box ticks all its playlists. Drag the sidebar's
right edge to make it wider or narrower, and double-click the edge to reset the width.

Playlists can also be imported from a rekordbox or Mixxx library with the
Import button (↧) on the sidebar's Playlists heading: tick as many as you like. Each
becomes an ordinary local playlist; see `docs/EXTERNAL_LIBRARIES.md`.

A playlist imported from an M3U file has an **Update playlist** button at the right of its
header (no other playlist has one). It asks first, then re-imports the playlist from the
same file: the file's entries replace the playlist's tracks and order, the playlist keeps
its name and place, and tracks whose files cannot be reached drop out. The button's
tooltip says whether the file changed since the import, still matches it, or was not
found. Nothing is checked or updated on its own — the button is the only trigger. The
import itself is described in `docs/M3U_IMPORT.md`.

### Track list columns

The button at the right end of a track list's header row opens the column editor. Untick a
column to hide it and drag the rows to put the columns in a new order; each change shows at
once, and **Reset to default** brings back every column in its first place. Album, Genre, Year,
BPM, Key, Rating, Colour, Length and Fmt can be hidden or moved; Genre, Rating and Colour are
hidden until you tick them; the checkbox, cover, waveform and Track columns
always come first and the row's buttons last. The layout is one for all four track lists
(Library, playlists, USB playlists and USB history) and is kept between runs. A list sorted by
a column you hide goes back to its own order. While a USB playlist's order is being edited the
button is off: save or cancel the edit first.

In the library and in playlists, Rating and Colour are set on the row itself: click a star (the
same star again clears it), or click the colour cell and pick a dot. It is saved at once, and in
a list sorted by that column the row keeps its place until the list is loaded again. USB rows
only show them; use the cue editor or **Edit** in the selection bar there.

![Two tracks rated and coloured on their rows, then the list sorted by rating](assets/rate-and-colour.webp)

![The column editor: Album and Fmt hidden, BPM moved before Year, Rating and Colour shown, and the same columns on a USB playlist](assets/track-columns.webp)

The backend owns which columns exist and the saved layout, and cleans every layout it gets
(`get_track_columns` / `set_track_columns` in `docs/COMMANDS.md`). The UI applies one to the
row templates and each grid's header row (`components/track-list/track_columns.mjs`): the cells are
put in the layout's order and a hidden one is marked `hidden`, so filling a row never misses a
cell; the rows on screen are then built again. The startup layout comes with
`get_frontend_settings`, before the first table paint.

The column editor, layout cleaning and DOM arranging are shared with the Export playlists page
(`components/shared/column_layout.mjs`, `backend/src/service/column_layout.rs`); that page groups
its columns into fixed App playlist, rekordbox, Mixxx and USB sections and adds sorting and
external library counts, described in `docs/USB_EXPORT.md`.

### Adding selected tracks

Every track list has a checkbox on each row and a select-all box in its header. Shift-clicking a
checkbox ticks, or unticks, every row between it and the checkbox clicked before. The selection
bar beside the search shows what is selected and what can be done with it. Next to the count it
shows the selected tracks' total time, with a "+" when some of them have no length yet (not yet
analyzed); hover it to see how many.

- **+ Add to** and the active playlist's name adds the selection to that playlist (Library, USB
  playlists and USB history). Without an active playlist the button is not shown.
- **Add to…** opens the list of playlists, in all four track lists. Tick one or more and click
  **Add**. A playlist that already holds every selected track is shown ticked and can't be picked;
  one that holds some of them shows how many. Type a name under the list and press **Create** (or
  Enter) to make a new playlist; it is ticked for you, and the active playlist stays as it was.

A playlist is a list of entries, not a set: the same track can be in it more than once, and each
copy is its own row with its own position, selection and playback. USB playlist and USB history
rows likewise keep a per-row key for selection, removal and playback. The picker's "already
holds" ticks still work per track, so a playlist holding every selected track shows as ticked.

![Ticking tracks, + Add to the active playlist, then Add to… another playlist and a new one](assets/selection-toolbar.webp)

## Deep technical details

Playlist state is modeled as local entities with ordered mapping rows. In practice, this means playlist metadata (`name`, identity, timestamps) is stored separately from ordered membership (`playlistId`, `trackId`, position, the row id being the entry). Each membership row is an occurrence with its own id and position even when it points at the same track; ordering is explicit and stable, avoiding accidental reshuffling during add/remove operations. Adding or removing playlist tracks also clears the playlist's cached USB export status so the UI stops showing stale "exported" state immediately.

The playlist command layer is intentionally CRUD-oriented:

- `create_playlist`, `rename_playlist`, `delete_playlist` change container metadata;
  `create_playlist` takes an optional `folderId`
- `create_playlist_folder`, `rename_playlist_folder`, `delete_playlist_folder` and
  `set_playlist_folder_collapsed` change the folders (`playlist_folders`); deleting one moves
  what it holds up one level, in its place
- `move_playlist_tree_item` moves a folder or a playlist before or after another item, or to
  the end of a folder. Folders (`playlist_folders.parent_id`) and playlists
  (`playlists.folder_id`) share one order per parent, `sort_order` on both tables; new items
  get a value below their parent's lowest so they land on top
- `list_playlists` reads container metadata in tree order, depth-first (items never moved
  come newest first), with the folders and the sidebar rows (`sidebar`: kind, id, depth;
  a collapsed folder's children left out); `get_playlist_tracks` reads ordered
  membership, paginated/searched/sorted server-side (see the "Paginated track
  lists" envelope in `docs/COMMANDS.md`; `limit: 0` returns the whole playlist).
  The whole-playlist `totalDurationMs` is computed over the filtered set, not the
  page.
- `add_library_selection_to_playlists` adds the library view's selection (or every
  track matching its filter, `allMatching`); `add_track_candidates_to_playlists` resolves
  frontend row candidates (a USB playlist or history row's "+"). Each resolves the
  selection once and adds it to every playlist in `playlistIds` (one for the open
  playlist's add, several for the selection bar's Add to…), as a new entry each
  time; `get_playlist_membership` says which playlists already hold all or part of a
  selection
- `remove_tracks_from_playlist` removes membership rows by `entryIds` (one row each,
  the track's other copies staying); `trackIds` is the older form that removes every
  copy of a track
- `reorder_playlist_tracks` persists a new entry order to `playlist_tracks.position`,
  in one of two modes: `sortBy`/`sortDir` (server sorts the whole playlist by that
  column — the same comparator `get_playlist_tracks` uses — and persists it;
  this is how a client column sort is committed on navigate-away; an export takes
  the sort itself, as `export_to_usb`'s `sort`), or
  `moveEntryId` + optional `beforeEntryId` (reposition one entry relative to a
  neighbour, so a paginated client can drag-reorder without holding every row).
  A playlist row's `entryId` (`Track::entryId`) is its `playlist_tracks` row id and
  the frontend keys rows, checkboxes and playback on it; `moveTrackId`/`beforeTrackId`
  move a track's first copy and remain for older callers.

Playlist export is blocked when the selected playlist contains local tracks
under a known missing source root. The user must relocate the source folder or
explicitly remove that source before export proceeds. This prevents a moved or
unmounted music folder from producing an empty or partially empty USB playlist
without an explicit user decision.

Track rows within an app playlist can be reordered by dragging. A column sort
is a reversible view op while browsing (it re-queries the page sorted, like
every other list) and only becomes the playlist's persisted order when
committed: on navigate-away via `reorder_playlist_tracks`'s `sortBy` mode, on
export as the export's own first step (`export_to_usb`'s `sort`). While the
order is locked (below), the backend leaves a committed sort unsaved. Dragging while sorted is allowed; the drop clears the sort and
sends a single-move. Dragging is disabled while a search filter is active
(the rendered rows are a filtered subset). It is also locked when the current
export sync mode is additive
(`pruneStale = false`, see `docs/USB_EXPORT.md`) and a same-named playlist
already exists on the connected USB, since an additive export never rewrites
the order of entries already on the device — a reorder there wouldn't be
reflected on next export. That lock condition is computed once, server-side,
as `locks_reorder` on `PlaylistUsbExportStatus`
(`backend/src/service/export.rs`, `compute_playlist_usb_export_status`) and
returned alongside `fetch_usb_playlists`/`run_usb_diagnostics` rather than
re-derived per UI spot from raw state; the same status also backs the Export
button's "Append to..." label.

The USB Playlists page shows a playlist on the stick in its own order. Browsing it, a column
sort only changes the view, and there are no drag handles. **Edit order** (in the page's title
row) turns on an edit of the whole stick's order: drag the playlists and folders in the list (a
folder takes what it holds along; dropped on a row's top or bottom an item goes before or after
it, in that row's folder, and on a folder's middle into it), drag tracks
inside a playlist (not while searching), or click a column sort to make it that playlist's order.
The backend holds the pending order and the pages show it; playlists whose track order changed
get a mark. Nothing is written until **Save order**, which saves it all in one write (see
`commit_usb_order_edit` in `docs/COMMANDS.md`); **Cancel** drops it. A failed save keeps the edit
on. Going to any other page with unsaved changes asks to save, discard or stay (with nothing
changed, the edit just ends), so the other USB pages' writes and selecting another stick only
happen once the edit is over. Edit order stays off until the USB check has run, and while the
check finds playlists that players show differently (a playlist, folder, track or database
missing on some players, or a playlist's tracks or place differing between the databases): a new order
can't be written the same way to both databases then, so the button's tooltip says to run Repair
USB first. Restoring a backup runs the check again. The app playlist and the USB playlist share
the track-row drag code (`components/track-list/track_drag_reorder.mjs`), both committing a view sort
the moment a drag starts.

![Edit order on the USB: a playlist and a track dragged, a BPM sort, then Save order](assets/usb-playlist-order.webp)

Each row of an app playlist has a small icon next to the checkbox: a USB plug for a track on a USB
stick (`Track.is_usb_path`), a folder for any other. It's red when the track isn't available: a USB track
whose USB isn't the selected one, or a file that can't be found. The icon, its state and its tooltip
are the backend's (`Track.fileSource`), read with the playlist, which reloads when another USB is
selected. A USB counts as connected by being selected (see `docs/USB_CONNECT.md`), so a stick that's
plugged in but not selected shows red, and nothing watches for a stick being pulled out.

Playback architecture is backend-owned so transport behavior stays consistent across views and source types. The frontend requests playback actions, but audio lifecycle state is emitted by backend events. The UI subscribes to those events and updates controls/playhead state from the push stream.

Playback resolution is source-aware:

1. The app starts playback with `play_resolved_track`, passing the originating `trackId` whenever possible.
2. The backend uses `resolve_playback_source`; if that id belongs to a non-USB-rooted local track, it resolves directly to that row. A library row showing the track at a recorded copy of its file (only the copy's folder shown, see `docs/APP_DATA_MODEL.md`) sends that path, and the copy plays.
3. If the id is missing or points at a stale USB placeholder, the backend falls through to fingerprint/title matching.
4. USB-rooted candidate rows are excluded from local substitution, so placeholder rows do not masquerade as real local media.
5. If no verified local candidate exists, the backend can fall back to USB path playback when the path is under the selected USB root.

This prevents the common failure mode of matching the wrong local file by loose metadata while still preserving USB playback for unresolved tracks. It also lets older playlist entries that still reference stale USB placeholder rows self-heal on next playback when a genuine local match exists.

Status queries (`get_playback_status_native`) allow the UI to render actionable state during transport actions. Stop behavior is explicit via `stop_playback_native`, which normalizes cleanup in both backend and UI. `pause_playback_native` / `resume_playback_native` hold and continue the loaded track in the engine.

The engine can also mix metronome clicks on a beat grid into the playing track (`set_playback_metronome`, `backend/src/metronome.rs`). The cue editor uses it to check a grid by ear; see `docs/CUE_EDITOR.md`.

Implementation anchors:

- playlist command façade: `backend/src/commands.rs`
- playback Tauri handlers and their event emission: `backend/src/tauri_commands/playback.rs`
- invoke registration: `desktop/src-tauri/src/main.rs`

## Verification links

- Playlist behavior: `backend/tests/user_flow_functional.rs`, `backend/tests/playlist_dedupe_functional.rs`
- Playback behavior: `vanilla-ui/tests/playback_controller.test.mjs`, `vanilla-ui/tests/playback_ui.test.mjs`, `vanilla-ui/tests/playback_resolution_behavior.test.mjs`
