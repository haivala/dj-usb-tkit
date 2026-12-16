# Connecting a USB

Everything the app does with a USB starts from the one you've selected. This page covers how to
select one, what happens when you do, and what changes in the app while one is selected.

The app watches USB drives as they are plugged in and pulled out. A newly connected drive never
silently replaces the selected one; the selected drive reconnects by its name (or by its folder
when unnamed) when it returns, even at a different mount path. If the selected drive is unplugged,
the app keeps it as the saved selection and shows it disconnected until it returns.

## Selecting a USB

Open **USB Browser** in the sidebar and click **Select USB Folder**. Pick the top folder of the
stick: the one that holds (or will hold) the `PIONEER` folder (`.PIONEER` on an HFS+ stick). Any
folder works, so a folder on your hard drive can stand in for a stick, which is handy for testing.

Every USB you've selected before is listed under **Recent USBs**, by its name, with its folder in
the tooltip. Click one to select it again. The list closes once a USB is selected, and clicking its
heading opens it again.

The **×** next to an entry deletes what this computer keeps of that USB, for a stick that isn't
yours, read to fix it. First it asks, saying what goes: the tracks read from it (unless the library
or a playlist has them), and how much space its database copies and backups take on this computer,
with how many backups there are. **Delete** removes them, takes the USB off the list and frees its
name for another drive. The newest backup on the USB itself stays, and selecting the USB again
puts it back on the list.

The list always holds every USB this computer keeps anything of: on each start, a USB whose
database copies or backups are still here comes back into it, under the name of its folder in
the app's `usb_cache` when its own name isn't known. An entry is red when the list knows the USB but this computer keeps no copy
of its databases or backups; it's deleted the same way. A USB that's only unplugged isn't red.

The app remembers the last USB between sessions and reconnects it automatically on start when it
is plugged in. With no saved selection, a single eligible USB plugged in is selected
automatically; if several drives are present, pick one from **Recent USBs**. Clicking a drive in
**Recent USBs** selects it again, picking up its current mount path and contents.

A named USB is found wherever it's plugged in. If it comes back at another folder (another drive
letter on Windows, or `/Volumes/NAME 1` on a Mac), clicking it in **Recent USBs** selects it there,
by the name it carries.

## What happens when you select one

1. **The folder is checked.** A folder without the player databases offers **Initialize USB
   Structure**, which creates an empty library the players can read. A stick that is mounted
   read-only can be browsed but not exported to.
2. **The drive's name is read.** The first time a drive is selected, the app asks for a name,
   pre-filled with the stick's volume label when it has one. Give every drive its own name, even
   sticks that share a volume label: the name is how the app tells drives apart, and it keeps
   each drive's backups and local working copy separate. **Not now** leaves the drive unnamed.
3. **Copies are recognised.** A stick or folder copied from a named drive carries that drive's
   name. Once the copy is a different size from the original, or the original has had an export
   the copy doesn't have, the app asks for a name of its own. Until it gets one, it's treated as
   unnamed, so nothing is shared with the original.
4. **The databases are staged.** The stick's player databases are copied to your computer, or
   the copy from last time is reused if the stick hasn't changed since. A database the stick
   doesn't have is removed from the copy, so an old one never stands in for it. See
   [Staging](#staging-the-local-working-copy) below.
5. **Diagnostics run.** The result shows as the dot next to the drive's name in the header:
   good, warnings, or issues found (hover it to see which). **Health & Diagnostics** in the USB
   Browser has the details ([DIAGNOSTICS_REPAIRS.md](DIAGNOSTICS_REPAIRS.md)).

## Staging: the local working copy

The app never works on the stick's player databases directly. Selecting a USB copies them to your
computer, and everything the app reads from or changes in those databases uses the copy:
browsing playlists and history, diagnostics, the export estimate, exports, repairs and edits.
Reading a stick is slow, so this keeps the app quick: the databases are read from the stick once
per connect. Music, analysis and artwork files are still read and written on the stick itself.

- **Changes are written back in one go.** An export, a repair or an edit changes the copy first.
  At the end, the copy is written back to the stick, and only if something actually changed. The
  stick's file is replaced in one step, so pulling the stick or a crash in the middle never leaves
  a half-written database on it. Still wait for the footer to say the export has finished before
  pulling the stick: the music files are copied straight to the stick.
- **Changes made elsewhere need a reconnect.** The app notices the stick being pulled out, but it
  doesn't re-read the stick's databases while the same selection stays connected. So when you take
  the stick to a player (which records history on it), or change it with rekordbox or the app on
  another computer, select it again in **Recent USBs** once it's back. If you don't, the app's
  next write is refused instead of overwriting those changes, with an error asking you to re-open
  the USB and try again.
- **Each drive has its own copy**, kept under its name, so it's reused whichever port or computer
  path the stick gets. A drive that isn't named yet, or a copy of a named drive that hasn't got
  its own name, gets one of its own too. Renaming a drive moves its copy along with it.
- **Where it is:** the `usb_cache` folder in the app's data folder (on Linux,
  `~/.local/share/art.chiph.djusbtkit/usb_cache`). The Event Log shows the exact folder the first
  time it's created for a drive. A named drive's older backups are moved there too: only the
  newest one stays on the stick ([USB_BACKUPS.md](USB_BACKUPS.md)).

The technical details are under "Local HDD staging" in [USB_EXPORT.md](USB_EXPORT.md).

## While a USB is connected

- **Header:** shows the drive's name ("Unnamed" for a drive without one). Click the name to
  rename the drive, or to name it. Its backups and local working copy move with it.
- **USB views:** **Playlists**, **History** and **Player Menu** appear under **USB Browser** in
  the sidebar ([USB_IMPORT.md](USB_IMPORT.md)), and **Backups** works.
- **Sidebar playlists:** the checkmark next to a playlist means "on this USB": the USB has a
  playlist with that name.
- **Playlist page:**
  - The line under the title starts with "On this USB." or "Not on this USB.", followed by when
    the playlist was last exported and to which drive, also when another computer exported it to
    this USB.
  - The title row shows how many tracks and how much data an export would still copy, and how
    much space is free on the USB. It says "Doesn't fit" when the export won't fit. Tracks
    already on the USB aren't counted. Working this out doesn't read your music files: it uses
    the sizes the library recorded when the files were scanned, so it doesn't wake a sleeping
    disk. The line is worked out after the track list is shown, so it can appear a moment after
    the tracks.
  - When the USB audio formats mean some tracks go on the USB converted, the title row says
    so: "2 tracks will be converted to MP3 on export". MP3 or AAC tracks in a format the USB
    doesn't allow can't be converted: "3 AAC tracks can't go on this USB; export is blocked", in
    the warning colour ([TRANSCODES.md](TRANSCODES.md#on-a-usb)).
  - The export button names the drive: **Export to USB: \<name\>**. In additive sync mode, when
    the USB already has a playlist with the same name, it reads **Append to (\<playlist\>) on USB**
    instead, and the playlist's tracks can't be reordered by dragging, since an append keeps the
    order already on the USB ([PLAYLISTS_PLAYBACK.md](PLAYLISTS_PLAYBACK.md)).
- **Track editing:** cues, beat grids and tags can be edited straight on the USB's tracks
  ([CUE_EDITOR.md](CUE_EDITOR.md)).

## USB audio formats

The **Audio formats** row, above Health & Diagnostics, says which audio formats export puts on
this USB: FLAC, ALAC, AIFF, WAV, MP3 and AAC, each with a tick box. Set it for the players the
stick goes into next; they change from gig to gig, so the app doesn't guess.

- **Ticked** means export may put it on the USB. A USB that was never set has all six ticked, so
  nothing changes until you untick one.
- **Order:** drag a format by its handle to move it. The order is your preference among the
  ticked formats.
- **At least one stays ticked:** the last ticked box can't be unticked.
- **Stored on the USB** (in `.dj-usb-tkit/drive.json`, next to the drive's name), so the setting
  goes with the stick to another computer. On a read-only USB the row can't be changed.
- **What it does:** export puts each track on the USB as its own file or one of its transcodes,
  the first in a ticked format, and converts lossless, OGG and Opus tracks that have neither
  ([TRANSCODES.md](TRANSCODES.md#on-a-usb)). The USB's playlist and history tracks in an
  unticked format get a warning in the FMT column ("FLAC is not allowed on this USB"), and an
  app playlist's title row says what the export will convert or refuse (see above). ALAC and AAC
  files both end in `.m4a`; the app tells them apart by the audio inside.

## While the app is working on the USB

While a job runs, every button that would get in its way is off, and hovering it says which job
to wait for. The app refuses those actions itself too, so nothing slips through. During an
export, a change to the USB, a playlist or history import, diagnostics or repairs:

- **Select USB Folder** and the **Recent USBs** entries (selecting and deleting) are off, and the
  drive can't be renamed.
- **Export is off from the moment you click it until the export has finished**, so a second
  click never starts a second export.
- The USB's audio formats, backups, Player Menu and background colour wait for the job.
- An export or a change to the USB also holds off source-folder changes, rekordbox and Mixxx
  imports and converting.
- Saving edits to the USB's tracks waits for the running job to finish instead of being dropped.

The footer shows the progress. At the end of an export it says when it's waiting for the stick
to finish writing the copied files, which can take a while on slow sticks.

## Without a USB

- The sidebar checkmark means the playlist has been exported at some point.
- The line under a playlist's title says when it was last exported and to which drive, named as
  the drive was called at that export (or as it was renamed since in the app). Another stick
  later mounted at the same place doesn't take that name over. Exports from older versions,
  which didn't keep the name, show the drive's mount path instead.
- The export button reads **Select USB first** and takes you to the USB Browser.
- The USB views under **USB Browser** are hidden.
