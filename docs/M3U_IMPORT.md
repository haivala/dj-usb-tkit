# M3U Playlist Import

## How it works

The sidebar's playlists header has an import button (↧, "Import playlists"). It
opens the import dialog, whose bottom section is **Or import M3U playlist
files**, with two choices:

- **Choose playlist files…** — one or more `.m3u` / `.m3u8` files
- **Choose folder of playlists…** — a folder to take every M3U from, three
  levels deep

The M3U rows work without a music folder: unlike the rekordbox and Mixxx
imports, which need one of those libraries to exist, a picked M3U file is
imported on its own.

Each file becomes a local playlist named after the file. An entry that is
itself an M3U or a folder stands for the M3Us in it, so one picked folder can
produce several playlists; a file whose entries are all M3Us or folders
produces no playlist of its own.

The import runs in the background like the other imports, and the first
imported playlist opens when it finishes. The status line reports how many
playlists were imported, how many tracks were placed, and what was skipped.
Running the import for the same file again updates the playlist it made
before.

That playlist also has an **Update playlist** button at the right of its
header (see `docs/PLAYLISTS_PLAYBACK.md`): it re-imports the playlist from the
same file without reopening the import dialog. Its tooltip says whether the
file changed since the import, still matches it, or was not found.

## What is read

The entry lines: one path each. `#EXTINF` and the other `#` lines are
comments, except that an `#EXTINF` title is used for its entry — a title tag
in the file itself still wins, and a file with neither gets its file name.
Relative entries resolve against the M3U's own folder, and `..` segments are
shortened so the playlist shows a readable path.

A UTF-8 BOM is dropped. A file that is not valid UTF-8 is read as
Windows-1252, which is what older Windows players wrote.

Not read: `#EXTINF`'s length, `#EXTGRP`, `#PLAYLIST`, and the `#EXTVLCOPT`
family. URL entries (`http://`, `m3u8` streams) are skipped and counted.

## What happens to the entries

Every entry is indexed the way a folder scan indexes the same file — the same
storage, the same fields: bit depth, bitrate, track and disc numbers, ISRC,
key and the file's own facts are all read from the file and stored, exactly
as scanning the file's folder would store them. Importing a playlist again
refreshes its tracks from their files, the way a rescan does. What the scan
skips, the import skips the same way:

- A file that is not there is skipped and listed in the warnings.
- A file with an extension the app can't read is skipped and listed.
- A file that is there and readable becomes a track of its playlist, read from
  where it is; nothing is copied, and the same track file is not stored twice.
- An M3U is a playlist, not a library source: the Library view shows its
  tracks only when they are under a source folder.
- A path listed twice is placed twice: a playlist holds entries, not a set of
  tracks.
- One failing file does not stop the rest.

The M3U itself carries no cues, beat grid, BPM or cover; tracks come in as
they are and get the app's analysis like any other library track. An analysed
track keeps its BPM, waveforms, duration and cues when its playlist is
imported again; a file whose own tags carry a key replaces an analysed one,
and a tagless file keeps the analysed key.

## Limits

- The first 9,999 entries of a file are taken, repeats included, matching
  rekordbox; the rest are dropped with a warning.
- A picked folder is searched three levels down.
- A file that ends up with nothing importable (only missing files, only URLs)
  makes no playlist; the status line says so.

## What it writes

Only the app's own library and playlists. The M3U files are never written to,
and the tracks they name stay where they are.
