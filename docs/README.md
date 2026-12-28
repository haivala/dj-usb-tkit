# Documentation

This is the documentation set for DJ USB Tkit.

## Terminology

- `PDB` = `export.pdb`
- `eDB` = `exportLibrary.db`
- `rekordbox DB` = `master.db` (rekordbox's desktop library)
- `Mixxx DB` = `mixxxdb.sqlite` (Mixxx's library)
- `local DB` = app local SQLite database

## Overview

- `docs/COMPARISON.md` - how this project differs from rekordbox

## Architecture

- `docs/APP_DATA_FLOW.md` - how reads and writes reach the PDB and eDB through one layer: staging, the locked write session, commit and rollback, and which database a track edit goes to

## Functional Docs

- `docs/LIBRARY_ANALYSIS.md` - library scanning, analysis, and waveform behavior
- `docs/EXTERNAL_LIBRARIES.md` - importing tracks and playlists from rekordbox and Mixxx
- `docs/M3U_IMPORT.md` - importing playlists from M3U/M3U8 files or a folder of them
- `docs/PLAYLISTS_PLAYBACK.md` - playlist workflows and native playback behavior
- `docs/CUE_EDITOR.md` - cue points, beat grid, playback start, keyboard shortcuts, metronome
- `docs/TRANSCODES.md` - Convert…: AIFF, WAV and MP3 files of library tracks for players that can't read FLAC, ALAC, OGG or Opus
- `docs/USB_PREPARE.md` - partitioning and formatting a USB drive on Linux, macOS, and Windows
- `docs/USB_CONNECT.md` - selecting a USB, what connecting does, and what changes while one is connected
- `docs/USB_IMPORT.md` - USB read/merge behavior and hydration model
- `docs/USB_EXPORT.md` - USB export behavior, the additive, mirror and purge export kinds, and strict parity expectations
- `docs/USB_BACKUPS.md` - database backups before every USB write, retention, and the Backups panel
- `docs/DIAGNOSTICS_REPAIRS.md` - the USB check, Check files, and Repair USB
- `docs/RELEASE_BUILD_INSTALL.md` - install/build/release workflow overview
- `docs/PERF.md` - performance baselines and budgets (backend fixture library, startup, first render, search)

## Reference Docs

- `docs/COMMANDS.md`
- `docs/APP_DATA_MODEL.md`
- `docs/PDB.md`
- `docs/eDB.md`
- `docs/ENGINE_DJ.md` - writing the Engine DJ library (Denon/Numark) from a USB export
- `docs/WAVEFORMS.md`
- `docs/THIRD_PARTY_LICENSES.md`
- `docs/TRANSLATING.md` - adding a language, the text catalog's rules, and adding UI text

## Validation Docs

- `docs/HARDWARE_TEST_MATRIX.md` - real hardware CDJ/XDJ compatibility validation matrix
