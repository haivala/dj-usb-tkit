# The text catalog: every user-facing text, in English. Other languages are
# locales/<language>.ftl with the same keys; a key missing there falls back
# to this file.
#
# Keys: [ui-]<area>-<thing>[-<variant>][-<attribute>], lowercase kebab-case.
# `ui-` marks a key JS or index.html reads. docs/TRANSLATING.md has the rules
# for keys and comments, and how to add a language.
#
# Areas:
#   pages:    library, usb, usb-playlists, usb-history, usb-player-menu, playlist,
#             event-log, backups, track-detail, settings, header, sidebar
#   dialogs:  add-to, convert, drive-name, group-edit, help, playlist-import,
#             tracklist-export
#   JS only:  startup
#   Rust:     export, diagnostics, parity, repair, track-list, analysis, scan,
#             migration, transcode, error, format (numbers and sizes), system
#   both:     job (also the progress bar), update, playback
#   shared:   common (a text with the same role in several areas: dialog buttons, actions
#             such as Remove, page names, track fields); markup repeated on
#             several pages: selection-bar, track-table, rating, colour; and one area per
#             <template> used on more than one page, named from its id
#             (tplTrackRow is track-row): track-row, track-row-empty, cover-img
#   status:   the status line's shared parts (the warning count), on every page
# A piece of work that needs a new area adds it here.

## status

# The link to the Event Log after a status line's result ("Playlist order saved | (2 warnings)").
# $count: how many warnings the operation logged; never 0, which shows no link.
status-warning-count = { $count ->
    [one] ({ $count } warning)
   *[other] ({ $count } warnings)
}

## usb

# The native folder dialog's title, from choosing a USB.
usb-root-dialog-title = Select USB root folder

# The status line after choosing a USB folder that's ready. $path: the folder.
usb-root-selected = USB root selected: { $path }. Running diagnostics...
# The status line after the USB selection is cleared.
usb-root-cleared = USB root cleared
# The same, with what the check noticed. $warnings: the warnings, joined with " | ".
usb-root-selected-with-warnings = USB root selected: { $path } ({ $warnings }). Running diagnostics...
# The status line for a writable folder without the rekordbox structure, and the hint beside Initialize.
usb-root-not-initialized = USB selected but not initialized. Click "Initialize USB Structure" to continue.
usb-root-init-hint-missing-structure = USB folder is writable but missing External library structure
# $warnings: what the check found, joined with " | ".
usb-root-init-hint-missing-structure-with-warnings = USB folder is writable but missing External library structure ({ $warnings })
# The status line for a folder that can't be used, and the hint beside Initialize.
# $reason: what the check found, or usb-root-invalid-unknown.
usb-root-invalid = USB root invalid: { $reason }
usb-root-invalid-unknown = invalid USB root
usb-root-init-hint-not-ready = USB folder is not ready for initialization
# $warnings: what the check found, joined with " | ".
usb-root-init-hint-not-ready-with-warnings = USB folder is not ready for initialization ({ $warnings })
# The status line after Initialize USB Structure.
usb-initialized = USB initialized
# The status lines after naming the drive. $name: the new name.
usb-drive-renamed = Drive renamed to { $name }.
usb-drive-name-unchanged = Drive name unchanged.

# The progress bar while the job runs.
usb-progress-resolving-root = USB: Resolving root
usb-progress-parsing-pdb = USB: Parsing PDB
usb-progress-reading-edb = USB: Reading eDB
usb-progress-resolving-edb-candidates = USB: Resolving eDB candidates
usb-progress-resolving-playlists = USB: Resolving playlists
usb-progress-finalizing-playlist-import = USB: Finalizing playlist import
usb-progress-resolving-usb-root = USB: Resolving USB root
usb-progress-backing-up-usb-databases = USB: Backing up USB databases
usb-progress-order-edit-pdb = USB: Writing the new order to the PDB
usb-progress-order-edit-edb = USB: Writing the new order to the eDB
usb-progress-order-edit-verify = USB: Checking the new order in both databases
usb-progress-order-edit-write-back = USB: Saving the databases to the USB
usb-progress-order-edit-engine = USB: Updating the Engine DJ library
usb-progress-resolving-playlist-identifiers = USB: Resolving playlist identifiers
usb-progress-analyzing-shared-tracks = USB: Analyzing playlists and shared tracks
usb-progress-deleting-exclusive-track-files = USB: Deleting exclusive track files
usb-progress-cleaning-empty-directories = USB: Cleaning empty directories
usb-progress-finalizing = USB: Finalizing
usb-progress-playlist-removal-completed = USB: Playlist removal completed
usb-progress-reading-supplemental-databases = USB: Reading supplemental databases
usb-progress-building-track-index = USB: Building track index
usb-progress-resolving-history-entries = USB: Resolving history entries
usb-progress-finalizing-history-import = USB: Finalizing history import

# The rename-drive dialog. $max: the longest name allowed.
usb-error-name-empty = Enter a name for this drive.
usb-error-name-too-long = Drive name must be { $max } characters or fewer
# $name: the name typed. $other: the drive that has it.
usb-error-name-taken = Drive name '{ $name }' is already used by another drive ('{ $other }')
usb-error-read-only-init = The USB is read-only, so it can't be initialized.
usb-error-no-player-database = This USB has no player database. Export a playlist to it, or prepare it first.
usb-error-no-pdb = This USB has only the eDB, not the PDB this needs. Repair USB in Health & Diagnostics can create the PDB from the eDB.
# $id: the track's id in the USB's databases.
usb-error-track-not-found = track { $id } not found on the USB

# Removing a USB from the recent list (prune_usb_device) and its confirmation. $name: its name, or its folder when it has none.
usb-forget-title = Delete { $name } from this computer?
usb-forget-intro = Deletes from this computer:
usb-forget-nothing-kept = This computer keeps nothing of it but its place in the list.
# $count: the tracks read from it that nothing else keeps.
usb-forget-tracks = { $count ->
    [one] { $count } track read from it
   *[other] { $count } tracks read from it
}
# $size: what its copies of the databases and its backups take. $backups: the backups.
usb-forget-cache = { $size } of copies of its databases and { $backups ->
    [0] no backups
    [one] { $backups } backup
   *[other] { $backups } backups
}
usb-forget-usb-backup-stays = The newest backup on the USB itself stays.
# A recent USB this computer keeps nothing of (no staged databases or backups). $path: its folder.
usb-recent-no-cache-tooltip = { $path }: this computer keeps no copy of its databases or backups
# A recent USB known only by what this computer keeps of it.
usb-recent-no-folder-tooltip = Its folder isn't known: only what this computer keeps of it is here
# $id: the entry's id.
usb-error-device-not-listed = { $id } isn't in the recent USB list any more

# Event Log warnings while connecting a USB (choosing its folder).
usb-warning-path-empty = USB path is empty
# $path: the folder chosen.
usb-warning-path-not-found = Path does not exist: { $path }
usb-warning-missing-vendor-root = Missing vendor root directory
usb-warning-missing-contents = Missing contents directory
usb-warning-read-only = USB appears read-only: imports may work but export will fail
# Event Log warnings while reading the stick. $root: the USB's folder.
usb-warning-pdb-not-found-edb-only = PDB not found under { $root }; continuing with eDB-only mode
usb-warning-pdb-not-found-db-fallback = PDB not found under { $root }; using DB fallback only
usb-warning-edb-unreadable = eDB unreadable: neither plain SQLite nor opened by the USB export key
# Event Log errors after changing the stick, when the changed database couldn't be copied
# back to it. $error: the reason, from the OS.
# The status line when the connected drive's name can't be read. $error: why it failed.
usb-name-check-failed = Could not check this drive's name: { $error }
# The Event Log warning when the selected USB's audio formats can't be read. $error: why it failed.
usb-audio-formats-read-failed = Could not read the USB's audio formats: { $error }
# The status line when initializing the USB's folder structure fails. $error: why it failed.
usb-initialize-failed = Initialize failed: { $error }

## usb-playlists

# The USB Playlists panel's totals. $playlists: the stick's playlists. $tracks: their tracks together.
usb-playlists-summary = { $playlists ->
    [one] { $playlists } playlist
   *[other] { $playlists } playlists
}, { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
}
# The status line after reading the stick's playlists; a warning count may follow.
# $count: how many playlists were read.
usb-playlists-loaded = USB playlists loaded: { $count }
# The progress bar when the read finishes. $summary: usb-playlists-summary.
usb-playlists-done = Done — { $summary }
# The status line after removing a playlist from the stick; a warning count may follow.
# $name: the playlist. $edb, $pdb: the rows removed from each database.
usb-playlists-removed = Removed USB playlist: { $name } [db { $edb }, pdb { $pdb }]

# The status line when a USB playlist is clicked.
# $name: the playlist's name. $count: how many tracks it has.
usb-playlists-selected = USB playlist selected: { $name } ({ $count ->
    [one] { $count } track
   *[other] { $count } tracks
})

# What the dialog asks before removing a playlist from the stick.
# $name: the playlist's name.
usb-playlists-remove-confirm = Remove USB playlist "{ $name }" from the stick?

# Event Log notes while reading or removing the stick's playlists.
# $count: how many playlists. $names: their names, comma-separated.
usb-playlists-warning-empty-source = { $count ->
    [one] { $count } playlist
   *[other] { $count } playlists
} with zero static track entries in export data: { $names }
# $count: tracks of the removed playlist kept because other playlists use them.
usb-playlists-warning-shared-tracks-kept = { $count ->
    [one] { $count } shared track preserved (used by other playlists)
   *[other] { $count } shared tracks preserved (used by other playlists)
}
# $count: files the removal would have deleted that were already gone.
usb-playlists-warning-files-missing = { $count ->
    [one] { $count } file already missing from USB
   *[other] { $count } files already missing from USB
}
# $path: a file deleted from the stick with the playlist.
usb-playlists-warning-file-deleted = deleted: { $path }
# Removing a playlist left a database unchanged. For the eDB, why it couldn't be opened is
# logged just before.
usb-playlists-warning-edb-removal-skipped = eDB playlist removal skipped: the eDB couldn't be opened
# The status line when removing a playlist from the USB fails. $error: why it failed.
usb-playlists-remove-failed = Remove USB playlist failed: { $error }

# The USB view's order edit (Edit order → drag or sort → Save order).
# The line beside the buttons while editing. $count: playlists whose track order changed.
usb-order-edit-editing = Editing order: nothing changed yet
usb-order-edit-editing-changed = Editing order: { $count ->
    [one] { $count } playlist changed
   *[other] { $count } playlists changed
}
usb-order-edit-editing-list-changed = Editing order: playlist order changed
usb-order-edit-editing-list-and-changed = Editing order: playlist order and { $count ->
    [one] { $count } playlist changed
   *[other] { $count } playlists changed
}
# Status lines after starting, saving and cancelling the edit.
usb-order-edit-started = Editing the order: drag playlists and tracks, or sort a playlist by a column. Nothing is written until Save order.
usb-order-edit-saved = Order saved to the USB
usb-order-edit-unchanged = Order unchanged: nothing to save
usb-order-edit-cancelled = Order changes discarded
# Why an order edit command was refused.
usb-order-edit-not-active = Order editing isn't on for this USB
usb-order-edit-move-into-playlist = Items go into folders, not into playlists
usb-order-edit-move-into-itself = A folder can't go into itself or a folder it holds
usb-order-edit-move-name-taken = There is already a playlist or folder named “{ $name }” there
usb-order-edit-saving = The new order is being saved to the USB; wait for it to finish
usb-write-busy = Another USB write is running; try again when it's done
usb-order-edit-read-only = This USB can't be written to, so its order can't be changed
# Edit order's tooltip until the USB check of the selected USB has finished.
usb-order-edit-checking = Wait for the USB check to finish.
# Edit order's tooltip while the USB check says some players show the playlists differently.
usb-order-edit-needs-repair = Some players show this USB's playlists differently, so a new order can't be saved. Run Repair USB in Health & Diagnostics first.
usb-order-edit-history-refused = A history list's order is the play order; it can't be changed
# $id: the row that isn't in the playlist.
usb-order-edit-track-not-found = Track { $id } isn't in this USB playlist
usb-order-edit-edb-open-failed = The USB's eDB couldn't be opened, so nothing was saved
usb-edb-checkpoint-failed = The eDB couldn't finish writing its changes, so nothing was saved
# Saving the order failed. $error: why.
usb-order-edit-save-failed = Failed to save the order: { $error }
# The save's check found the PDB and the eDB in a different order after writing; nothing was saved.
# $playlists: the playlists, comma-separated.
usb-order-edit-folder-missing = “{ $item }” can't go into “{ $folder }”: the USB's { $database } has no such folder, so nothing was saved to the USB. Run Repair USB in Health & Diagnostics, then save the order again.
usb-order-edit-verify-failed = The new order came out different in the PDB and the eDB for { $playlists }, so nothing was saved to the USB. Run Repair USB in Health & Diagnostics, then save the order again.
# A save wrote one database and then failed on the other. $saved, $failed: "PDB" or "eDB".
# $error: why.
# Event Log: a playlist whose PDB holds a track twice keeps its PDB order. $playlist: its id.
usb-order-edit-warning-pdb-duplicates = PDB track order not changed for { $playlist }: the PDB lists a track twice in it (Repair USB in Health & Diagnostics fixes that)

## usb-history

# The USB History panel's totals.
# $sessions: how many history sessions the stick has. $tracks: how many tracks they hold together.
usb-history-summary = { $sessions ->
    [one] { $sessions } session
   *[other] { $sessions } sessions
}, { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
}

# The status line after reading the stick's history; a warning count may follow.
# $sessions: how many sessions were read.
usb-history-loaded = USB histories loaded: { $sessions }
# Heading above a USB history session's track list. $name: the session's name.
# $databases: the database that has the session, "PDB" or "eDB", or usb-history-source-both.
usb-history-heading = { $name } ({ $databases })
# The $databases above for a session that's in both the PDB and the eDB.
usb-history-source-both = Both DBs
# Event Log warning when the stick has no PDB. $root: the USB's folder.
usb-history-warning-pdb-not-found = PDB not found under { $root }; history import requires PDB

## usb-player-menu

# Status lines after reading or changing the player menu.
usb-player-menu-loaded = Player menu loaded
usb-player-menu-updated = Player menu updated
usb-player-menu-unchanged = Player menu unchanged
# A menu item the databases give no name. $kind: its kind number.
usb-player-menu-unnamed = Menu { $kind }

usb-player-menu-error-no-edb = unable to open the USB's eDB for the player menu
usb-player-menu-error-tables = eDB missing menuItem/category tables
usb-player-menu-error-no-menu = this USB has no player menu in its eDB or PDB
usb-player-menu-error-cant-change = this USB's player menu can't be changed: it has no eDB and no menu rows in its PDB
# $name: the menu item. $kind: its number in the databases.
usb-player-menu-error-cant-remove = Player menu item "{ $name }" (kind { $kind }) cannot be removed
# Event Log notes for the player menu.
usb-player-menu-warning-databases-differ = The PDB and eDB show different player menus. Showing the eDB's: the next menu change writes it to both.
# $error: the reason. The menu change is then refused.
usb-player-menu-warning-edb-write-failed = eDB write failed ({ $error }); restoring eDB from snapshot

## usb-background-color

# The first background colour chip; the others are the ui-colour names.
usb-background-color-default = Default
# A colour number with no name. $color: the number.
usb-background-color-numbered = colour { $color }
# The note when the two databases hold different colours. $pdb, $edb: the colours' names.
usb-background-color-two-colors = rekordbox set two colours: { $pdb } for older players (PDB), { $edb } for newer players and rekordbox (eDB). Choosing a colour sets both.
# The note when no colour can be set.
usb-background-color-no-place = This USB has no place for a background colour.
usb-background-color-read-only = This USB is read-only, so its background colour can't be changed.
# Status lines after choosing a colour. $color: its name.
usb-background-color-set = Background colour set to { $color }
usb-background-color-unchanged = Background colour unchanged

usb-background-color-error-no-edb = unable to open the USB's eDB
# The status line when the USB's player background colour can't be read. $error: why it failed.
usb-background-color-read-failed = Failed to read the background colour: { $error }

## usb-audio-formats

# The USB audio formats list's hint; usb-settings-read-only is the hint of every USB setting when
# the stick can't be written.
usb-audio-formats-hint = The formats export puts on this USB · drag to set the order of preference
usb-settings-read-only = USB is read-only
# The tooltip of the only ticked format, which can't be unticked.
usb-audio-formats-last-ticked = At least one format stays ticked

usb-audio-formats-error-read-only = The USB is read-only, so its USB audio formats can't be changed
# The status line when an audio format ticked or unticked for the USB can't be saved.
# $error: why it failed.
usb-audio-formats-save-failed = Save USB audio formats failed: { $error }

## usb-engine-library

# The USB's "Engine DJ library" checkbox: its hint (usb-settings-read-only when the stick can't be written).
usb-engine-library-hint = Rebuilt whenever this app changes this USB, so these players use its beat grids, cues and playlists without analyzing again
usb-engine-library-error-read-only = The USB is read-only, so its Engine DJ library setting can't be changed
# The status line when the setting can't be saved. $error: why it failed.
usb-engine-library-save-failed = Save the Engine DJ library setting failed: { $error }
# The line under the USB's Engine DJ version choice. $players: ui-usb-engine-firmware-new or -old.
usb-engine-firmware-auto-found = Automatic keeps the version of the library on this USB: { $players }
usb-engine-firmware-auto-new = Automatic writes for Engine 4.1 and newer. Choose Engine 3 or 4.0 for players not updated to 4.1
usb-engine-firmware-new-hint = Players on Engine 3 or 4.0 can't read it
usb-engine-firmware-old-hint = A player on Engine 4.1 or newer converts it the first time it reads it; then Engine 3 and 4.0 players can't read it until this app writes it again
# The warning when the stick was written but its app-version stamp couldn't be, so the next
# version can't tell which app last wrote it. $error: why it failed.
usb-app-version-stamp-failed = The USB was written, but the app version that wrote it couldn't be recorded: { $error }

## backups

# The Backups list's count. $count: how many backups.
backups-summary = { $count ->
    [one] { $count } backup
   *[other] { $count } backups
}
backups-empty = No backups yet.
# What a backup holds, for the texts below.
backups-files-both = eDB and PDB
backups-files-edb = eDB
backups-files-pdb = PDB
backups-files-none = Backup
# A backup's details: where it is, and the playlists the stick had.
backups-on-usb = On USB
backups-on-computer = On this computer
# $count: the stick's playlists when the backup was taken.
backups-playlists = { $count ->
    [one] { $count } playlist
   *[other] { $count } playlists
}
# The dialogs before restoring and deleting. $files: backups-files-*. $time: when it was taken.
backups-restore-confirm = Restore { $files } from the backup taken at { $time }? The current files will themselves be backed up first.
backups-delete-confirm = Delete this { $files } backup permanently?
# Status lines after restoring and deleting. $files: backups-files-*.
backups-restored = Restored { $files } from backup
backups-deleted = Deleted { $files } backup
# Why a backup was taken, as the list shows it.
backups-reason-export = Before export
backups-reason-export-mirror = Before export (mirror)
backups-reason-export-additive = Before export (additive)
backups-reason-playlist-reorder = Before playlist reorder
backups-reason-order-edit = Before order edit
backups-reason-playlist-removal = Before playlist removal
backups-reason-menu-update = Before menu update
backups-reason-background-color = Before background color change
backups-reason-repair = Before repair
backups-reason-restore = Before restore

# $backup: the backup's timestamp.
backups-error-not-found = backup not found: { $backup }

# Event Log notes when a command backs up the USB's databases before changing them.
# $file: the backup file's name.
backups-note-written = Backup: { $file }
# $error: the reason, from the OS.
backups-warning-folder-failed = Backup skipped: could not create the backups folder: { $error }
# $file: the database: PDB or eDB.
backups-warning-copy-failed = Backup failed for { $file }: { $error }
# Status lines when restoring or deleting a backup fails. $error: why it failed.
backups-restore-failed = Restore failed: { $error }
backups-delete-failed = Delete failed: { $error }

## diagnostics

# The badge on the USB diagnostics report, for its overall result.
diagnostics-status-pass = PASS
diagnostics-status-warn = WARN
diagnostics-status-fail = FAIL
# The USB health dots' tooltip after diagnostics ran, for the same results.
diagnostics-health-good = USB health: good
diagnostics-health-warnings = USB health: warnings
diagnostics-health-issues = USB health: issues found
# The status line after diagnostics, and the report's header. $ms: how long it took, in milliseconds.
diagnostics-complete = Diagnostics complete ({ $ms }ms)
diagnostics-duration = Completed in { $ms }ms

# The diagnostics report's boxes, and the columns in them.
diagnostics-group-databases = Databases
diagnostics-group-library = Library
diagnostics-group-low-level = Low-level
diagnostics-group-drive = Drive
diagnostics-section-pdb = PDB
diagnostics-section-edb = eDB
diagnostics-section-engine = Engine DJ
diagnostics-section-analysis = Analysis
diagnostics-section-player-counters = Player counters
diagnostics-section-page-format = Page format
diagnostics-section-drive-format = Partitions & filesystem

diagnostics-area-playlists = Playlists
diagnostics-area-track-details = Track details

diagnostics-overview-pdb-unreadable = The player database is missing or can't be read, so these players won't show any music.
diagnostics-overview-edb-unreadable = The database newer players read can't be opened, so they may not show this USB's music.
# The "Denon / Numark players" row's button: writes the library now.
diagnostics-action-engine-write = Write Engine DJ Library Now
diagnostics-overview-drive-layout = Partitioned or formatted in a way not every player reads. If a player asks to format this USB or doesn't show it, reformat it as "Partitions & filesystem" below describes.

# The USB health card (`usb_health_summary`): one headline, what the user will notice at the
# player, and one action.
usb-health-ready = Ready to play
usb-health-needs-repair = This USB needs repair
usb-health-needs-attention = Needs your attention
# Under "This USB needs repair" when the two databases disagree.
usb-health-consequence-library = Some players will show a different library than others.
usb-health-consequence-damage = Players can freeze or lose playlists until it's repaired.
# Next to the Repair USB button.
usb-health-repair-backup = A backup is made first.
# The block shown until Check files has run.
usb-health-unchecked = Audio and waveform files haven't been checked, because it's slow.
usb-health-unchecked-repair = Repair USB checks and fixes them anyway. Check files looks for:
usb-health-unchecked-ready = Check files looks for:
usb-health-unchecked-audio = audio files that are missing, moved, copied twice, or don't show up on players
usb-health-unchecked-waveforms = waveforms that are wrong or empty
usb-health-unchecked-bpm = BPM or key that doesn't match the beat grid
# A line with its own button: the Engine DJ library is behind.
usb-health-engine-behind = The Engine DJ library is behind; the next export updates it.
# "Needs your attention": what Repair USB can't fix, as instructions.
usb-attention-no-database = This USB has no player database. Export to it first.
# After a repair: what it changed, in the symptom lines' words. $line: a symptom line.
usb-repaired-line = Fixed: { $line }
# $line: a symptom line the repair couldn't fix.
usb-repair-failed-line = Couldn't fix: { $line }
# $count: playlist entries removed because their audio file is missing.
usb-repaired-missing-audio-removed = { $count ->
    [one] Removed { $count } track whose audio file is missing from the databases.
   *[other] Removed { $count } tracks whose audio file is missing from the databases.
}
# $count: duplicate audio files deleted from the USB.
usb-repaired-duplicates-deleted = { $count ->
    [one] Deleted { $count } duplicate audio file from the USB.
   *[other] Deleted { $count } duplicate audio files from the USB.
}
# The name dialog Repair USB opens first. $count: the unlisted audio files.
usb-repair-name-needed = { $count ->
    [one] { $count } audio file is on this USB, but no player lists it. Repair USB adds it to a new playlist so it can be found and played. Name the playlist, or keep the suggested name.
   *[other] { $count } audio files are on this USB, but no player lists them. Repair USB adds them to a new playlist so they can be found and played. Name the playlist, or keep the suggested name.
}

# One symptom line per finding: what the user will notice at the player.
usb-symptom-damage = The USB has damage that can make players freeze or lose playlists.
usb-symptom-database-missing = Some players won't show any music: one of the two player databases is missing.
usb-symptom-playlists-missing = { $count ->
    [one] { $count } playlist is missing on some players.
   *[other] { $count } playlists are missing on some players.
}
usb-symptom-folders-missing = { $count ->
    [one] { $count } playlist folder is missing on some players.
   *[other] { $count } playlist folders are missing on some players.
}
usb-symptom-playlist-tracks = { $count ->
    [one] { $count } playlist has different tracks depending on the player.
   *[other] { $count } playlists have different tracks depending on the player.
}
usb-symptom-playlist-order = { $count ->
    [one] { $count } playlist plays in a different order depending on the player.
   *[other] { $count } playlists play in a different order depending on the player.
}
usb-symptom-playlist-position = { $count ->
    [one] { $count } playlist is in a different place in the list depending on the player.
   *[other] { $count } playlists are in a different place in the list depending on the player.
}
usb-symptom-duplicate-entries = { $count ->
    [one] { $count } playlist shows a track or playlist twice on some players.
   *[other] { $count } playlists show a track or playlist twice on some players.
}
usb-symptom-tracks-missing = { $count ->
    [one] { $count } track is missing on some players.
   *[other] { $count } tracks are missing on some players.
}
usb-symptom-track-count = Some players show the wrong number of tracks.
usb-symptom-history = { $count ->
    [one] { $count } play history session is missing on some players.
   *[other] { $count } play history sessions are missing on some players.
}
usb-symptom-track-details = { $count ->
    [one] { $count } track shows different details (artist, album, artwork…) depending on the player.
   *[other] { $count } tracks show different details (artist, album, artwork…) depending on the player.
}
usb-symptom-bpm-key = { $count ->
    [one] { $count } track shows a different BPM or key depending on the player.
   *[other] { $count } tracks show a different BPM or key depending on the player.
}
usb-symptom-missing-text = { $count ->
    [one] { $count } track shows garbled or missing text on some players.
   *[other] { $count } tracks show garbled or missing text on some players.
}
usb-symptom-missing-audio = { $count ->
    [one] { $count } track can't be played: its audio file is missing.
   *[other] { $count } tracks can't be played: their audio file is missing.
}
usb-symptom-moved-audio = { $count ->
    [one] { $count } track can't be played: its audio file was moved or renamed.
   *[other] { $count } tracks can't be played: their audio file was moved or renamed.
}
usb-symptom-duplicate-audio = { $count ->
    [one] { $count } audio file is on the USB twice.
   *[other] { $count } audio files are on the USB twice.
}
usb-symptom-unlisted-audio = { $count ->
    [one] { $count } audio file on the USB doesn't show up on players.
   *[other] { $count } audio files on the USB don't show up on players.
}
usb-symptom-empty-analysis = { $count ->
    [one] { $count } track has no waveform or beat grid.
   *[other] { $count } tracks have no waveform or beat grid.
}
usb-symptom-wrong-analysis = { $count ->
    [one] { $count } track shows a wrong waveform or beat grid.
   *[other] { $count } tracks show a wrong waveform or beat grid.
}
usb-symptom-irregular = Parts of the player databases are irregular; desktop DJ software may complain.

# The diagnostics report's checks: each check's label, then what it found. The words in
# code style (num_rl, nrs, u5, page_flags, tranrf, empty_candidate, playlist_tree, ACTV,
# repair_usb_diagnostics) are the PDB format's own names: keep them as they are.
diagnostics-check-pdb-exists = PDB exists
diagnostics-check-pdb-exists-found = Found
diagnostics-check-pdb-parseable = PDB parseable
# $error: why reading failed, in English.
diagnostics-check-pdb-parseable-error = Parse error: { $error }
# What the PDB holds. $tracks, $artists, $albums, $genres, $labels, $keys, $artworks: its rows of each.
diagnostics-check-pdb-parseable-counts = { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
}, { $artists ->
    [one] { $artists } artist
   *[other] { $artists } artists
}, { $albums ->
    [one] { $albums } album
   *[other] { $albums } albums
}, { $genres ->
    [one] { $genres } genre
   *[other] { $genres } genres
}, { $labels ->
    [one] { $labels } label
   *[other] { $labels } labels
}, { $keys ->
    [one] { $keys } key
   *[other] { $keys } keys
}, { $artworks ->
    [one] { $artworks } artwork
   *[other] { $artworks } artworks
}
diagnostics-check-pdb-header = PDB header compatibility
# $value: the number in the file header.
diagnostics-check-pdb-header-value = value { $value } at bytes 0x10..0x14
diagnostics-check-pdb-header-unknown = value { $value } at bytes 0x10..0x14; expected a known-compatible value
diagnostics-check-pdb-page-headers = PDB page headers
diagnostics-check-pdb-page-headers-valid = u5, page_flags, and tranrf are valid on all data pages
# The parts. $count: the pages.
diagnostics-check-pdb-page-headers-damaged = { $count ->
    [one] { $count } page
   *[other] { $count } pages
} with invalid page_flags or a wrong live-row count
diagnostics-check-pdb-page-headers-footer = { $count ->
    [one] { $count } page
   *[other] { $count } pages
} whose u5/num_rl don't match tranrf
# The parts. $count: the pages.
diagnostics-check-pdb-structure = PDB structural integrity
diagnostics-check-pdb-structure-ok = sentinel b-tree, page shapes, row IDs, and write pointers OK
# $parts: what rekordbox left, joined with "; ".
diagnostics-check-pdb-structure-ok-bookkeeping = sentinel b-tree, page shapes, row IDs, and write pointers OK; rekordbox transaction bookkeeping: { $parts }
# $parts: the problems, joined with "; ".
diagnostics-check-pdb-structure-fails = { $parts } — Repair USB fixes it
# The parts. $count: what the part counts.
diagnostics-check-pdb-structure-stale-btree = { $count ->
    [one] { $count } sentinel
   *[other] { $count } sentinels
} stale b-tree
diagnostics-check-pdb-structure-ec-conflict = { $count ->
    [one] { $count } table
   *[other] { $count } tables
} write-pointer conflict
diagnostics-check-pdb-structure-truncated = { $count ->
    [one] { $count } table
   *[other] { $count } tables
} with declared last page beyond physical file end
diagnostics-check-pdb-structure-torn-pages = { $count ->
    [one] { $count } empty_candidate page
   *[other] { $count } empty_candidate pages
} torn from interrupted export
diagnostics-check-pdb-structure-torn-tail = PDB tail torn from interrupted export
diagnostics-check-pdb-playlists = PDB playlists
# $nodes: the playlist tree's rows. $entries: the playlists' tracks.
diagnostics-check-pdb-playlists-counts = { $nodes ->
    [one] { $nodes } tree node
   *[other] { $nodes } tree nodes
}, { $entries ->
    [one] { $entries } entry
   *[other] { $entries } entries
}
diagnostics-check-pdb-history = PDB history
# $playlists, $entries, $rows: the history tables' rows.
diagnostics-check-pdb-history-counts = { $playlists ->
    [one] { $playlists } playlist
   *[other] { $playlists } playlists
}, { $entries ->
    [one] { $entries } entry
   *[other] { $entries } entries
}, { $rows ->
    [one] { $rows } row
   *[other] { $rows } rows
}
# A history check's detail when the database has no history.
diagnostics-check-history-empty = empty
diagnostics-check-num-rl-pages = num_rl=8191 pages
# $count: the pages with the value. $total: all pages.
diagnostics-check-num-rl-pages-detail = { $count } of { $total ->
    [one] { $total } page
   *[other] { $total } pages
} (using nrs fallback)
diagnostics-check-nrs-wrapping = nrs wrapping
# $count: the pages.
diagnostics-check-nrs-wrapping-detail = { $count ->
    [one] { $count } page
   *[other] { $count } pages
} with row count exceeding nrs header
diagnostics-check-orphaned-entries = Orphaned entries
# $entries: the playlist rows. $tracks: the missing track ids they point to.
diagnostics-check-orphaned-entries-detail = { $entries ->
    [one] { $entries } entry
   *[other] { $entries } entries
} referencing { $tracks ->
    [one] { $tracks } track ID
   *[other] { $tracks } track IDs
} not in PDB
diagnostics-check-empty-duplicate-playlists = Empty duplicate playlists
# $count: empty PDB playlists named like a playlist with tracks.
diagnostics-check-empty-duplicate-playlists-detail = { $count ->
    [0] no empty playlist has the name of a playlist with tracks
    [one] { $count } empty playlist has the name of a playlist with tracks; Repair USB removes it
   *[other] { $count } empty playlists have the name of a playlist with tracks; Repair USB removes them
}
diagnostics-check-parse-warnings = Parse warnings
# $count: the warnings.
diagnostics-check-parse-warnings-detail = { $count ->
    [one] { $count } warning
   *[other] { $count } warnings
} during parsing

diagnostics-check-edb = eDB
diagnostics-check-edb-missing = File not found
diagnostics-check-edb-opened = Opened successfully
diagnostics-check-edb-unable = Unable to open
diagnostics-check-pdb-paths = PDB indexed paths
diagnostics-check-edb-paths = eDB indexed paths
# $count: the track paths the database lists.
diagnostics-check-paths-count = { $count ->
    [one] { $count } canonical track path
   *[other] { $count } canonical track paths
}
diagnostics-check-path-agreement = PDB/eDB path agreement
diagnostics-check-path-agreement-agree = PDB/eDB canonical-path sets agree
# The parts of a disagreement, joined with "; ". $count: the paths or tracks.
diagnostics-check-path-agreement-pdb-only = { $count ->
    [one] { $count } PDB-only path
   *[other] { $count } PDB-only paths
}
diagnostics-check-path-agreement-edb-only = { $count ->
    [one] { $count } eDB-only path
   *[other] { $count } eDB-only paths
}
# Of the paths above, the played tracks (in a history session, in no playlist) the
# history sync copies to the database without them.
diagnostics-check-path-agreement-played-tracks = { $count ->
    [one] { $count } of them a played track, copied by "{ repair-fix-history-sync }"
   *[other] { $count } of them played tracks, copied by "{ repair-fix-history-sync }"
}
diagnostics-check-pdb-analysis = PDB analysis refs
# $with: the track rows with an analysis path. $total: all track rows. $refs: the different analysis files they point to.
diagnostics-check-pdb-analysis-detail = { $with }/{ $total } track rows with analysis paths; { $refs ->
    [one] { $refs } unique bundle reference
   *[other] { $refs } unique bundle references
}
diagnostics-check-no-pdb-data = No PDB data available
diagnostics-check-edb-analysis = eDB analysis refs
# $with: the content rows with an analysis path. $total: the playlists' content rows. $refs: the different analysis files they point to. $entries: the playlist rows.
diagnostics-check-edb-analysis-detail = { $with }/{ $total } playlist-linked content rows with analysis paths; { $refs ->
    [one] { $refs } unique bundle reference
   *[other] { $refs } unique bundle references
} from { $entries ->
    [one] { $entries } playlist entry
   *[other] { $entries } playlist entries
}
diagnostics-check-edb-analysis-no-tracks = No tracks in the eDB
diagnostics-check-edb-analysis-no-data = No eDB playlist data available
diagnostics-check-playlist-data = Playlist data
# Event Log line for a playlist only the eDB has. $playlist: its name. $count: its tracks.
diagnostics-warning-playlist-edb-only = { $playlist }: present in eDB only ({ $count ->
    [one] { $count } entry
   *[other] { $count } entries
}), missing from PDB
# Event Log lines for an empty playlist folder only one database has. $folder: its path.
diagnostics-warning-folder-pdb-only = { $folder }: empty folder present in PDB only, missing from eDB
diagnostics-warning-folder-edb-only = { $folder }: empty folder present in eDB only, missing from PDB
# The playlist table's matched column. $matched: playlist entries in both databases. $percent: their share of the larger side, such as 98.
diagnostics-matched-percent = { $matched } ({ $percent }%)
diagnostics-check-overall-resolution = Overall resolution
# $resolved: the playlist rows whose track exists. $total: all playlist rows. $percent: the share, such as 98.5. $playlists: the playlists.
diagnostics-check-overall-resolution-detail = { $resolved }/{ $total } entries resolve ({ NUMBER($percent) }%) across { $playlists ->
    [one] { $playlists } playlist
   *[other] { $playlists } playlists
}
diagnostics-check-unresolved-playlists = Unresolved playlists
# $count: the playlists with entries whose track is missing.
diagnostics-check-unresolved-playlists-detail = { $count ->
    [one] { $count } playlist
   *[other] { $count } playlists
} with entries whose track is missing. See Event Log for the list.
# Event Log line for a playlist with missing tracks. $playlist: its name. $resolved: its rows whose track exists. $total: its rows. $percent: the share, such as 98.5.
diagnostics-warning-playlist-unresolved = { $playlist }: { $resolved }/{ $total } entries resolve ({ NUMBER($percent) }%)

# The player counter checks. t00, t08, t11, t12, t17, t18, t19, ec, nrs, num_rl, rowpf0 and
# tranrf0 are the PDB format's own names: keep them as they are.
diagnostics-check-history-page = PDB history page
diagnostics-check-history-page-mismatch = t19 does not match the track count or the eDB's property row — older players may show 0 or 1 tracks. Repair fixes it.
diagnostics-check-predicted-counter = Predicted player counter
# $playlists, $songs: what a player would count. $confidence: high, medium or low (not translated).
diagnostics-check-predicted-counter-detail = playlists { $playlists }, songs { $songs } (confidence: { $confidence })
diagnostics-check-shape-mode = Shape mode
# $mode: runtime, baseline-init or unknown (not translated). $baseline: diagnostics-check-yes or -no.
diagnostics-check-shape-mode-detail = { $mode } (baseline-init-like: { $baseline })
diagnostics-check-yes = yes
diagnostics-check-no = no
diagnostics-check-cross-check = Cross-check
# $tracks: the PDB's track rows. $entries: its playlist rows.
diagnostics-check-cross-check-detail = t00 tracks { $tracks }, t08 entries { $entries }
diagnostics-check-history-pointers = History pointers
diagnostics-check-primitive-signal = Primitive signal

diagnostics-check-edb-history = eDB history
# $playlists, $entries: the eDB's history rows.
diagnostics-check-edb-history-counts = { $playlists ->
    [one] { $playlists } playlist
   *[other] { $playlists } playlists
}, { $entries ->
    [one] { $entries } entry
   *[other] { $entries } entries
}
diagnostics-check-string-alignment = Track/album string alignment
diagnostics-check-string-alignment-ok = All UTF-16 and long ASCII string slots are 4-byte aligned
# $count: the rows. The repair_* names are commands: keep them.
diagnostics-check-string-alignment-misaligned = { $count ->
    [one] { $count } row
   *[other] { $count } rows
} with a misaligned UTF-16 or long ASCII string slot — freezes/comm-errors CDJ hardware while browsing; Repair USB fixes it. See Event Log for the list.
diagnostics-check-artist-layout = Artist name layout
diagnostics-check-artist-layout-ok = All artist names are where rekordbox puts them
# $count: the artist rows.
diagnostics-check-artist-layout-moved = { $count ->
    [one] { $count } artist row
   *[other] { $count } artist rows
} with the name at a different offset than rekordbox uses; an Engine DJ player importing the PDB shows the artist's tracks without an artist; Repair USB fixes it
diagnostics-check-bpm-key = BPM/key consistency
diagnostics-check-bpm-key-ok = The PDB and the eDB agree on BPM and key for every track
# $count: the audio files.
diagnostics-check-bpm-key-mismatch = { $count ->
    [one] { $count } audio file
   *[other] { $count } audio files
} whose rows in the PDB and the eDB disagree on BPM or key -- CDJs may show a different BPM/key than the app; Repair USB fixes it, taking the BPM from the analysis file's beat grid. See Event Log for the list.
diagnostics-check-shared-analysis = Shared analysis files
diagnostics-check-shared-analysis-ok = every track has its own analysis file
# $tracks: the tracks. $files: the analysis files they share.
diagnostics-check-shared-analysis-shared = { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
} sharing { $files ->
    [one] { $files } analysis file
   *[other] { $files } analysis files
}, so players can show one track's waveform and beat grid for another; Repair USB fixes it. See Event Log for the list.
# The Engine DJ library's checks.
diagnostics-check-engine-missing = Not on this USB
diagnostics-check-engine-missing-detail = Only needed for Denon Prime / Numark Mixstream players. Turn on "Engine DJ library" for this USB before using it in one; otherwise the player imports the PDB itself and analyzes every track again
diagnostics-check-engine-upkeep = Kept up to date
diagnostics-check-engine-upkeep-on = Rebuilt whenever this app changes the USB
diagnostics-check-engine-upkeep-off = Off for this USB: this app leaves its Engine DJ library as it is, so its changes don't reach Denon Prime / Numark Mixstream players
diagnostics-check-engine-sync = Matches the PDB
# $pdb: the PDB's write counter.
diagnostics-check-engine-sync-ok = Written for PDB #{ $pdb }
diagnostics-check-engine-sync-no-pdb = Written without a PDB: the USB has none for the player to import
diagnostics-check-engine-not-written = Not written yet: the next export writes it
# $library: the counter the library was written for. $pdb: the PDB's. Either can be "?".
diagnostics-check-engine-sync-behind = Written for PDB #{ $library }, the USB has #{ $pdb }. The player may import the PDB again and analyze the tracks itself. The next export updates it
# $players: ui-usb-engine-firmware-new or -old.
diagnostics-check-engine-version-ok = Written for { $players }
# $written: the players the library on the USB is for; $wanted: the ones the USB is set to (ui-usb-engine-firmware-new or -old).
diagnostics-check-engine-version-other = Written for { $written }, and this USB is set to { $wanted }. The next export writes it again
# The USB drive's partition layout and filesystem, compared with one MBR partition with FAT32 (or HFS+).
diagnostics-check-drive-layout = Partition layout
# $fs: FAT32 or HFS+.
diagnostics-check-drive-layout-ok = One MBR partition with { $fs }, as players expect
# After the problems below: what to do about them.
diagnostics-check-drive-layout-reformat = To be sure every player reads it, back up the USB, reformat it with one MBR partition and FAT32 ("Preparing a USB Drive" in the app's documentation has the steps), and copy everything back.
# $version: FAT16 or FAT12.
diagnostics-drive-older-fat = The filesystem is { $version }, not FAT32.
diagnostics-drive-exfat = The filesystem is exFAT, which only newer players read.
# $name: the filesystem's name as the computer reports it, such as ntfs or apfs.
diagnostics-drive-other-fs = The filesystem is { $name }, which most players can't read.
diagnostics-drive-gpt = The partition table is GPT, which not every player reads.
diagnostics-drive-no-table = The drive has no partition table: the filesystem fills the whole drive.
# $name: the partition table's type as the computer reports it.
diagnostics-drive-other-table = The partition table is { $name }, not MBR.
# $number: which partition of the drive this USB is.
diagnostics-drive-not-first = This is partition { $number } of the drive; players only look at the first one.
# $count: the drive's partitions, always more than one.
diagnostics-drive-more-partitions = The drive has { $count } partitions; players only look at the first one.
# $filesystem, $partition: sizes, such as 7.5 GB.
diagnostics-drive-fs-smaller = The filesystem is { $filesystem } in a { $partition } partition.

diagnostics-check-parity-identity = Playlist identity parity
# $count: the playlists.
diagnostics-check-parity-identity-detail = { $count ->
    [one] { $count } playlist
   *[other] { $count } playlists
} with mismatched or unresolved playlist ids between PDB and eDB
diagnostics-check-parity-membership = Playlist membership parity
# $pdb: the playlist tracks only the PDB has. $edb: those only the eDB has.
diagnostics-check-parity-membership-detail = membership deltas: only-in-PDB={ $pdb }, only-in-eDB={ $edb }
diagnostics-check-parity-folders = Playlist folder parity
# $count: the empty folders that only one of the PDB and the eDB has.
diagnostics-check-parity-folders-detail = { $count ->
    [0] no empty folder is only in the PDB or only in the eDB
    [one] { $count } empty folder only in the PDB or only in the eDB
   *[other] { $count } empty folders only in the PDB or only in the eDB
}
diagnostics-check-parity-ordering = Playlist ordering parity
# $entries: the playlists whose tracks are in a different order. $playlists: those sorted differently.
diagnostics-check-parity-ordering-detail = entry-order mismatches={ $entries }, playlist-sort-order mismatches={ $playlists }
diagnostics-check-parity-duplicates = Duplicate PDB entries
# $count: the duplicate playlist rows.
diagnostics-check-parity-duplicates-detail = { $count ->
    [one] { $count } duplicate PDB playlist entry
   *[other] { $count } duplicate PDB playlist entries
} detected
diagnostics-check-parity-pdb-metadata = PDB metadata completeness
# $count: the tracks.
diagnostics-check-parity-pdb-metadata-detail = { $count ->
    [one] { $count } playlist-linked PDB track
   *[other] { $count } playlist-linked PDB tracks
} missing required player metadata
diagnostics-check-parity-paths = Media and analysis path parity
# $count: the tracks.
diagnostics-check-parity-paths-detail = { $count ->
    [one] { $count } playlist-linked track
   *[other] { $count } playlist-linked tracks
} with media or analysis path mismatches
diagnostics-check-parity-artwork = Artwork presence parity
# $count: the tracks.
diagnostics-check-parity-artwork-detail = { $count ->
    [one] { $count } playlist-linked track
   *[other] { $count } playlist-linked tracks
} with artwork in one DB but not the other
diagnostics-check-parity-dictionary = PDB dictionary id resolution
# $count: the tracks.
diagnostics-check-parity-dictionary-detail = { $count ->
    [one] { $count } playlist-linked track
   *[other] { $count } playlist-linked tracks
} with unresolved required PDB dictionary ids
diagnostics-check-parity-edb-metadata = eDB source completeness
# $count: the tracks.
diagnostics-check-parity-edb-metadata-detail = { $count ->
    [one] { $count } playlist-linked eDB track
   *[other] { $count } playlist-linked eDB tracks
} missing metadata used by strict parity comparison
diagnostics-check-parity-rating-colour = Rating and colour parity
# $count: the tracks. $ratings, $colours: those whose rating or colour differs.
diagnostics-check-parity-rating-colour-detail = { $count ->
    [one] { $count } playlist-linked track
   *[other] { $count } playlist-linked tracks
} with a different rating or colour in the PDB than in the eDB (rating differs: { $ratings }, colour differs: { $colours })

# The progress bar while the job runs; its first steps are usb-progress-resolving-root,
# usb-progress-parsing-pdb and usb-progress-reading-edb.
diagnostics-progress-checking-pdb-integrity = USB: Checking PDB integrity
diagnostics-progress-checking-database-access = USB: Checking database access
diagnostics-progress-checking-contents-integrity = USB: Checking contents integrity (DB-only)
diagnostics-progress-checking-analysis-references = USB: Checking analysis references
diagnostics-progress-comparing-playlist-sources = USB: Comparing playlist sources

diagnostics-warning-unindexed-audio = unindexed audio file: { $path }
diagnostics-warning-shared-analysis = shared analysis file: { $path } used by { $tracks }
# $path: the track's USB path.
diagnostics-warning-bpm-key-mismatch = BPM/key differs between the PDB and the eDB: { $path }
# $row: the PDB row, such as "track #12 (title)".
diagnostics-warning-string-misalignment = misaligned string slot: { $row }
# Event Log warnings for the stick's analysis folder. $path: the file or folder.
diagnostics-warning-anlz-malformed = analysis entry malformed: { $path }
diagnostics-warning-anlz-malformed-empty = analysis malformed entry is empty: { $path }
diagnostics-warning-anlz-empty = analysis file appears empty: { $path }
# $error: the reason, from the OS.
diagnostics-warning-anlz-unreadable = failed to read analysis file metadata { $path }: { $error }
diagnostics-warning-anlz-walk-failed = failed to walk USBANLZ analysis directory: { $error }

## repair

# The status line when Repair USB waits for the name of the playlist it adds.
repair-name-needed-status = Repair USB needs a name for the playlist of unlisted audio files.
# Check files' section under Technical details: each fix Repair USB would run.
repair-check-group = Audio and analysis files
repair-check-section = What Repair USB fixes
repair-check-nothing-found = Nothing found
repair-check-nothing-found-detail = Repair USB has nothing to fix on this USB.
# The status line after applying fixes. $applied, $failed: the fixes. $ms: how long it took.
repair-apply-complete = Repair apply complete: { $applied } applied, { $failed } failed ({ $ms }ms)
# The same, when diagnostics ran again after the fixes.
repair-apply-complete-refreshed = Repair apply complete: { $applied } applied, { $failed } failed ({ $ms }ms). Diagnostics refreshed.

# Repair USB's fixes: each fix's title, then what it does. The words in code style
# (DAT, EXT, 2EX, ANLZ, PPTH, PVBR, PVB2, tt=…, u5, num_rl, nrs, empty_candidate,
# next_unused_page, seqdb, playlist_entries, history_content) are file-format names: keep them.
repair-fix-empty-analysis = Fix Empty Analysis Files
repair-fix-empty-analysis-description = Regenerate missing/empty DAT/EXT/2EX bundles when source audio is resolvable.
repair-fix-bpm-key = Fix BPM/Key Mismatch
repair-fix-bpm-key-description = Give every PDB and eDB row of a track the BPM and key of its newest version, so every player reads the same BPM and key: the BPM its analysis file's beat grid has, the key of its newest row. A USB exported from several rekordbox libraries has a row per library for one file; the newest is the eDB's latest row, else the PDB's. Analysis files are not changed. See Event Log for the tracks.
repair-fix-app-analysis = Update Analysis Files From This App
# $count: the tracks.
repair-fix-app-analysis-description = Tracks whose analysis file an older version of this app wrote and that is out of date: { $count }. Each gets what it lacks: the library's waveform (drawn from its audio when the track isn't in the library) instead of a coarse or stretched one, a file of its own when it shares another track's, the track path (PPTH) players match by, the beat grid in rekordbox's format and the MP3 seek index (PVBR). A library track whose waveform isn't drawn yet is analyzed first. The BPM, beats, cues and what players wrote are kept; rekordbox's own analysis files are never changed. See Event Log for the list.
repair-fix-flac-seek = Add Missing FLAC Seek Data
repair-fix-flac-seek-description = Read each FLAC on the USB and write a seek index (PVB2 in the .EXT). For long tracks about 98% of its entries match rekordbox's; the rest are one frame later. Beat grids, cues and waveforms are kept. Files that don't parse cleanly are skipped and named in the Event Log.
repair-fix-ec-conflict = Repair Table Write-Pointer Conflict
# $count: the tables.
repair-fix-ec-conflict-description = Tables whose empty_candidate pointer targets a page already used as data by a different table: { $count }. The DJ software validates this invariant and reports 'database corrupted' when it finds a conflict. The repair reassigns each conflicting empty_candidate to a free page beyond the physical file and updates next_unused_page in the header.
repair-fix-truncated = Repair Truncated Table Chain
# $count: the tables.
repair-fix-truncated-description = Tables declaring a last page that does not physically exist in the file: { $count } (an additive-growth write was interrupted after the table pointer was advanced but before the new pages were flushed to disk). The repair points the table's last/empty_candidate fields back at the real last written page; no page content is changed. This is a structural prerequisite and always runs before other repairs, including the strict-parity upgrade.
repair-fix-torn-growth = Repair Torn Growth Pages (Interrupted Export)
# $count: the pages. The second form is for a file also left longer than its pages.
repair-fix-torn-growth-description = The export was interrupted (e.g. USB disconnected) while rekordbox was growing the PDB: table empty_candidate pages earmarked as the next slot to write ({ $count }) never received data, leaving non-zero garbage instead of the blank page the writer requires before reuse. This zeroes each such page and recomputes seqdb. No table chain, page index, or transaction history is touched. This is a structural prerequisite and always runs before other repairs, including the strict-parity upgrade: parity's additive writes can grow the file, and this repair's tail-truncation boundary would otherwise go stale and cut off tracks/playlists parity had just written.
repair-fix-torn-growth-description-tail = The export was interrupted (e.g. USB disconnected) while rekordbox was growing the PDB: table empty_candidate pages earmarked as the next slot to write ({ $count }) never received data, leaving non-zero garbage instead of the blank page the writer requires before reuse and left the file extended past next_unused_page with unpopulated content. This zeroes each such page and truncates the never-populated tail and recomputes seqdb. No table chain, page index, or transaction history is touched. This is a structural prerequisite and always runs before other repairs, including the strict-parity upgrade: parity's additive writes can grow the file, and this repair's tail-truncation boundary would otherwise go stale and cut off tracks/playlists parity had just written.
repair-fix-t19 = Activate PDB History Page
repair-fix-t19-description = The tt=19 page still has the single sealed row of a never-exported USB, the fixed two rows an older version wrote, or no USB name although the USB has one, so older players count 0 or 1 tracks. Rewrite it as the ring of one row per track rekordbox keeps, with the USB's name, keeping the template row, and mark the page active. No other page is changed.
repair-fix-string-alignment = Repair String Alignment
# $count: the track and album rows.
repair-fix-string-alignment-description = Re-encode { $count ->
    [one] { $count } track or album row
   *[other] { $count } track and album rows
} whose UTF-16 or long ASCII string slot (title, file name, comment, album name and so on) doesn't start at a 4-byte aligned offset. MIPS-based CDJ hardware requires 4-byte aligned reads for that 4-byte string header; a misaligned slot freezes/comm-errors the player while browsing, or as soon as the track list opens.
repair-fix-artist-layout = Repair Artist Name Layout
# $count: the artist rows.
repair-fix-artist-layout-description = Re-encode { $count ->
    [one] { $count } artist row
   *[other] { $count } artist rows
} the way rekordbox writes artist rows: a plain ASCII name at offset 10, a UTF-16 name at the 4-byte aligned offset 12. Older versions of this app put every artist name at 12, which an Engine DJ player's own import of the PDB reads as no artist.
repair-fix-header = Repair PDB Header Compatibility Field
# $current: the value in the file. $target: the value the repair writes.
repair-fix-header-description = Patch only bytes 0x10..0x14 from { $current } to the built-in compatibility value { $target }.
repair-fix-duplicate-copies = Remove Duplicate Audio Copies
# $count: the copies.
repair-fix-duplicate-copies-description = Audio files on the USB in no playlist, each a byte-for-byte copy of a track in the same folder: { $count }. Deletes each copy; the original track keeps its playlists, cues and analysis. See Event Log for the file list.
repair-fix-unindexed = Add Unindexed Audio to a Playlist
# $count: the files.
repair-fix-unindexed-description = Audio files on the USB in no playlist (e.g. after restoring the databases from a backup): { $count }. Adds each to the USB playlist named below, reusing its analysis files; nothing is copied or deleted. See Event Log for the file list.
# The name dialog's starting value: the playlist's name on the USB. Re-running the fix with the same name adds to that playlist.
repair-fix-unindexed-default-name = Unindexed
repair-fix-relink = Relink Moved Audio Files
# $count: the tracks.
repair-fix-relink-description = Tracks pointing to a missing file while the same track is on the USB under another name or folder: { $count }. Points each to the file found; it keeps its playlists, cues and analysis. See Event Log for the list.
repair-fix-missing-audio = Remove Missing Audio References
# $count: the files.
repair-fix-missing-audio-description = Audio files no longer on the USB: { $count }. Removes their tracks from both databases (track and content rows, playlist entries). Tracks in a history playlist are kept. See Event Log for the file list.
repair-fix-stray-tracks = Remove Tracks In No Playlist
repair-fix-stray-tracks-description = Tracks a database lists that none of its own playlists or play history sessions hold, each database checked on its own. Players browsing that database list a track no playlist has, and when the other database has no row for the file, players reading that one don't list it at all. Removes these rows (and artwork only they use) from the database that has them. Their audio and analysis files stay on the USB. See Event Log for the tracks.
repair-fix-history-sync = Sync Play History Between Databases
# $pdb: the sessions the PDB gets. $edb: the sessions the eDB gets. $tracks: played tracks copied first.
repair-fix-history-sync-description = Play history sessions only one database has, or has differently: { $pdb } to the PDB, { $edb } to the eDB. Played tracks only one database has, in no playlist ({ $tracks }), are first copied to the other like a playlist's tracks, so no session leaves them out. Writes each session the way USB History shows it to the other database: the PDB's copy when it has tracks, else the eDB's. Tracks are linked by file path, never by their numbers, which the two databases give on their own. An eDB session a player wrote with the PDB's track numbers is rewritten from the PDB's copy the same way. A session the PDB gets is appended on new pages, the way a player writes it.
repair-fix-strict-parity = Upgrade Export Data To Strict Parity
# $summary: repair-strict-parity-summary, what a dry run would change.
repair-fix-strict-parity-description = Collect the failing playlists from both eDB and PDB, merge metadata from both sides, and write both databases once through the export writers. { $summary }.
# $error: why the dry run failed, in English.
repair-fix-strict-parity-description-failed = Collect the failing playlists from both eDB and PDB, merge metadata from both sides, and write both databases once through the export writers. Dry run failed: { $error }.
repair-fix-strict-parity-pdb-missing = This USB has an eDB but no PDB, so older players show no music. Creates the PDB as Initialize USB does and writes every eDB playlist into it.
repair-fix-strict-parity-edb-missing = This USB has a PDB but no eDB, so newer players and rekordbox show no music. Creates the eDB as Initialize USB does and writes every PDB playlist into it.
# What the strict-parity upgrade changes. $playlists: the playlists merged. $edbadded, $edbchanged: eDB rows. $tracks, $trackschanged: PDB tracks. $pdbplaylists: PDB playlists added. $duplicates: duplicate entries removed.
repair-strict-parity-summary = merged { $playlists ->
    [one] { $playlists } playlist
   *[other] { $playlists } playlists
}; eDB: { $edbadded ->
    [one] { $edbadded } row
   *[other] { $edbadded } rows
} added, { $edbchanged } changed; PDB: { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
} added, { $trackschanged } changed, { $pdbplaylists ->
    [one] { $pdbplaylists } playlist
   *[other] { $pdbplaylists } playlists
} added, { $duplicates ->
    [one] { $duplicates } duplicate entry
   *[other] { $duplicates } duplicate entries
} removed
# The same, when played tracks only one database had (in a history session, in no
# playlist of its own) were copied to the other. $count: tracks; $summary: the line above.
repair-strict-parity-played-tracks = copied { $count ->
    [one] { $count } played track
   *[other] { $count } played tracks
} to the database without them; { $summary }
# The same, when the other database's play history was copied after the write (to a
# rebuilt database, or after copying played tracks). $count: sessions copied; $summary: the line above.
repair-strict-parity-history-synced = copied { $count ->
    [one] { $count } play history session
   *[other] { $count } play history sessions
}; { $summary }
# The same, when one database was missing. $summary: the line above.
repair-strict-parity-rebuilt-pdb = rebuilt the missing PDB from the eDB; { $summary }
repair-strict-parity-rebuilt-edb = rebuilt the missing eDB from the PDB; { $summary }
# The same, when the eDB had top-level copies of playlists that sit in folders
# (an earlier version's repair flattened them). $count: copies removed;
# $summary: the line above.
repair-strict-parity-flattened-copies = removed { $count ->
    [one] { $count } top-level eDB copy
   *[other] { $count } top-level eDB copies
} of playlists in folders; { $summary }
# The same, when empty folders only one database had were added to the other. $count: the
# folders; $summary: the line above.
repair-strict-parity-folders-added = added { $count ->
    [one] { $count } empty folder
   *[other] { $count } empty folders
} only one database had; { $summary }
# The same, when playlists of one folder whose names differ only in case or punctuation were
# merged into the first of them. $count: playlist rows removed (both databases); $summary: the line above.
repair-strict-parity-same-name-merged = merged playlists of the same name in one folder ({ $count ->
    [one] { $count } playlist removed
   *[other] { $count } playlists removed
}); { $summary }
repair-fix-empty-duplicate-playlists = Remove Empty Duplicate Playlists
# $count: the empty playlists.
repair-fix-empty-duplicate-playlists-description = { $count ->
    [one] { $count } empty playlist in the PDB has
   *[other] { $count } empty playlists in the PDB have
} the name of a playlist with tracks in the same folder. Removes the empty copies from the PDB, and from the eDB where it has them too; the playlists with tracks stay. Always runs before the strict parity upgrade, which matches playlists by name.

# The rows for what the repair can't fix: the problem, then what to do.
# $count: the entries.
repair-unsupported-malformed-analysis = { $count ->
    [one] { $count } malformed USBANLZ entry
   *[other] { $count } malformed USBANLZ entries
}
repair-unsupported-malformed-analysis-reason = These indicate USB analysis directory corruption or stray files. Inspect Event Log entries tagged 'analysis entry malformed' and re-export affected tracks (or rebuild USB analysis data).
# The USB drive's partitions or filesystem differ from one MBR partition with FAT32; its reason is diagnostics-check-drive-layout-reformat.
repair-unsupported-drive-layout = The USB drive is partitioned or formatted in a way not every player reads
# $count: the tracks. $format: MP3 or FLAC.
repair-unsupported-seek-data = { $count } { $format } { $count ->
    [one] track
   *[other] tracks
} without seek data that can't be added
repair-unsupported-seek-data-reason = The seek index can't be built from these files (Event Log names each one and why). A damaged file needs an intact copy.
# $count: the files.
repair-unsupported-no-audio = { $count ->
    [one] { $count } indexed audio file
   *[other] { $count } indexed audio files
} missing: the USB has no audio under Contents
repair-unsupported-no-audio-reason = Looks like a copy of the databases without the music. Copy the audio files back instead of removing every track.
# $count: the tracks.
repair-unsupported-history-audio = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in a history playlist with missing audio files
repair-unsupported-history-audio-reason = Tracks in a history playlist are not removed. Copy the files back to the USB (Event Log lists them).

# The fix rekordbox's bookkeeping needs, run with every repair and never listed: its title shows
# in the apply progress. Its description is for the CLI tool only and stays English.
repair-fix-stale-btree = Repair Stale Sentinel B-Tree Index
repair-fix-footer-transaction = Repair PDB Page Footers
# $count: the pages.
repair-fix-footer-transaction-description = Rewrite the u5/num_rl footer fields on { $count ->
    [one] { $count } PDB data page
   *[other] { $count } PDB data pages
} from the page's own tranrf bits, the shape rekordbox writes. Older versions of this app changed them, which makes rekordbox 6 crash or lose its playlists on its next export.
repair-fix-page-headers = Repair Damaged PDB Page Headers
# $count: the pages.
repair-fix-page-headers-description = Restore the page flags and live-row count on { $count ->
    [one] { $count } PDB data page
   *[other] { $count } PDB data pages
} from the page's row footer. rekordbox leaves pages like this when it crashes in the middle of an export.
repair-fix-damaged-tracks = Merge Damaged Track Rows
# $count: the track rows.
repair-fix-damaged-tracks-description = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} whose file name a crashed rekordbox write overwrote, next to an intact row for the same music file. Keeps the row in a play history, else the earlier one, moves the other row's playlist and history entries to it and removes the other row, in both databases.
repair-fix-rebuild-damaged-tracks = Rebuild Damaged Track Rows
# $count: the track rows.
repair-fix-rebuild-damaged-tracks-description = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} whose file name, title or other text a crashed rekordbox write overwrote, with no intact row for the same music file. Gives each its text back from the music file on the USB it still matches, by size and the characters that survived, keeping its playlist and history entries. A row whose music file can't be found is removed, or, when it is in a play history, kept with the damaged characters dropped.
repair-fix-damaged-playlists = Repair Damaged Playlists
# $count: the playlist rows.
repair-fix-damaged-playlists-description = { $count ->
    [one] { $count } playlist row
   *[other] { $count } playlist rows
} a crashed rekordbox write damaged. Gives damaged names back from the eDB, a backup or the old copies rekordbox left in the PDB, and removes a half-written playlist that took the id of another playlist; repair adds it back from the eDB when the eDB has it.

# The progress bar's detail, next to the elapsed time: counts, sizes and read speed of the step
# its message names. $done, $total: items done and in all.
progress-detail-count = { $done }/{ $total }
# $speed: megabytes per second, e.g. "0.12" or "2.6".
progress-detail-count-speed = { $done }/{ $total } · { $speed } MB/s
# $index, $count: which playlist of several being exported.
progress-detail-count-playlist = { $done }/{ $total } · playlist { $index }/{ $count }
progress-detail-count-playlist-speed = { $done }/{ $total } · playlist { $index }/{ $count } · { $speed } MB/s
# $done, $total: megabytes copied and the file's size, e.g. "1.2" and "1.9".
progress-detail-bytes = { $done }/{ $total } MB
progress-detail-bytes-speed = { $done }/{ $total } MB · { $speed } MB/s

# The progress bar while repairing.
repair-progress-baseline = USB: Checking the databases
repair-progress-collect = USB: Checking audio and analysis files
repair-progress-apply = USB: Repairing
repair-progress-backup = USB: Backing up databases before repair
# $file: the database being copied: PDB or eDB.
repair-progress-backup-file = USB: Backing up databases before repair — { $file }
repair-progress-open = USB: Opening repair databases
repair-progress-save = USB: Saving repaired databases
repair-progress-applied = USB: Repair apply complete
repair-progress-name-needed = USB: Waiting for the playlist name
# $fix: the fix's title (repair-fix-…), here and below.
repair-progress-applying = USB: Applying { $fix }
repair-progress-finished = USB: Finished { $fix }
# The fix reading a music file in full. $file: its name.
repair-progress-applying-file = USB: Applying { $fix } — { $file }

# Event Log warnings from Repair USB, the details its rows link to. $path: a file on
# the stick, here and below.
# $values: the BPM and key the track gets and what each row holds ("set to 128.00 / 8A (BPM
# from the analysis grid), PDB #12 127.00 / 8A, eDB #40 128.00 / 1A"): data, not translated.
repair-warning-bpm-key-mismatch = BPM/key mismatch: { $path } ({ $values })
# $tracks: the track files that name it, comma-separated. $owner: the one that keeps it.
repair-warning-shared-analysis = shared analysis file: { $path } used by { $tracks }; kept by { $owner }
repair-warning-shared-analysis-no-owner = shared analysis file: { $path } used by { $tracks }; kept by no track (each gets its own)
# $format: MP3 or FLAC. $reason: what in the audio file stops it (technical, not translated).
repair-warning-seek-data-unfixable-replace = { $format } seek data can't be added ({ $reason }; replace it with an intact copy): { $path }
repair-warning-seek-data-unfixable-report = { $format } seek data can't be added ({ $reason }; please report this file (format details, not the audio) so its seek data can be supported): { $path }
repair-warning-missing-audio-scan-skipped = missing-audio scan skipped: Contents directory is absent or empty (DB-only snapshot)
repair-warning-history-audio-missing = history track's audio file missing: { $path }
# $path: the damaged path, as the databases hold it.
repair-warning-damaged-track = track row damaged by a crashed rekordbox write, with no intact copy to merge into: { $path }
# $path: the damaged path, as the databases hold it.
repair-warning-damaged-track-removed = track row damaged by a crashed rekordbox write, its music file not found, removed: { $path }
# $path: the damaged path, as the databases hold it.
repair-warning-damaged-track-kept = track row damaged by a crashed rekordbox write, its music file not found, kept for its play history with the damaged characters dropped: { $path }
# $original: the indexed file it copies.
repair-warning-duplicate-audio = duplicate audio file: { $path } (copy of { $original })
# $old: where the databases point. $new: where the file is now.
repair-warning-moved-audio = moved audio: { $old } -> { $new }
repair-warning-missing-audio = missing-audio reference: { $path }
# $path: the track's audio file, as the database holds it.
repair-warning-stray-track-pdb = PDB track in no PDB playlist or history: { $path }
# $path: the track's audio file, as the database holds it.
repair-warning-stray-track-edb = eDB track in no eDB playlist or history: { $path }
# $name: the playlist.
repair-warning-empty-duplicate-playlist = empty duplicate playlist: { $name }
# $name: the playlist.
repair-warning-half-written-playlist = playlist half-written by a crashed rekordbox write, with the id of another playlist, removed: { $name }
# $name: the name the playlist gets.
repair-warning-damaged-playlist-name = playlist name damaged by a crashed rekordbox write, with no source to restore it from, renamed: { $name }
# $id: the playlist id. $names: the playlists that share it.
repair-warning-playlist-id-shared = playlists sharing id { $id } after a crashed rekordbox write, with no way to tell which one is real: { $names }
# $error: the reason, from the OS.
repair-warning-save-failed = Saving the repaired databases to the USB failed: { $error }

# Event Log notes while the fixes run.
repair-warning-duplicate-audio-removed = removed duplicate audio file: { $path }
# $track: the track's file. $path: its new analysis file.
repair-warning-analysis-separated = own analysis file for { $track }: { $path }
# $track: the track's USB path. $reasons: the repair-app-analysis-reason-* texts that apply, joined with ", ".
repair-warning-app-analysis = analysis file out of date: { $track } ({ $reasons })
repair-app-analysis-reason-shared = shares another track's file
repair-app-analysis-reason-repair-drawn = coarse waveform from an earlier repair
repair-app-analysis-reason-stretched = waveform stretched by analysis up to 0.6.6
repair-app-analysis-reason-grid = beat grid in the pre-0.3.7 format
repair-app-analysis-reason-track-path = no track path
repair-app-analysis-reason-mp3-seek = no MP3 seek data
repair-warning-app-analysis-unreadable = analysis file not updated: unable to analyze the audio of { $track }
repair-warning-app-analysis-library-failed = analysis file not updated: the library could not analyze { $track }
repair-warning-app-analysis-write-failed = analysis file not updated for { $track }: { $error }
repair-warning-app-analysis-check-failed = analysis files this app wrote not checked: { $error }
repair-warning-analysis-cancelled = not analyzed, analysis was cancelled: { $track }
repair-warning-beat-grid-not-constant = beat grid not rewritten (not a constant-tempo grid): { $path }
# Seek data couldn't be made, by a repair or by analysis. $format: MP3 or FLAC. $reason: what in the
# audio file stops it (technical, not translated).
repair-warning-seek-data-skipped-replace = { $format } seek data not added ({ $reason }): { $path }; replace it with an intact copy
repair-warning-seek-data-skipped-report = { $format } seek data not added ({ $reason }): { $path }; please report this file (format details, not the audio) so its seek data can be supported
# The empty analysis files fix. $path: the empty analysis file. $audio: the track's file.
repair-warning-empty-analysis-no-track = repair skipped (empty analysis): source audio mapping not found for { $path }
repair-warning-empty-analysis-audio-missing = repair skipped (empty analysis): source audio missing for { $path } -> { $audio }
repair-warning-empty-analysis-unreadable = repair failed (empty analysis): unable to analyze source audio { $audio }
repair-warning-empty-analysis-length-unknown = repair failed (empty analysis): track length unknown for { $audio }
# $error: the reason.
repair-warning-empty-analysis-write-failed = repair failed (empty analysis): { $path }: { $error }
repair-warning-relink-edb-unavailable = relink moved audio: eDB unavailable, only the PDB was updated
# The unindexed audio fix. $error: why the file couldn't be read.
repair-warning-unindexed-unreadable = unindexed audio skipped, unreadable: { $path }: { $error }
repair-warning-unindexed-no-analysis = unindexed audio has no analysis files on the USB: { $path }
repair-warning-missing-audio-edb-unavailable = repair skipped (missing audio): unable to open eDB read-write

# What each fix did, one Event Log line per fix after an apply. $outcome: one of the repair-outcome-* lines
# below.
repair-log-applied = repair applied: { $outcome }
repair-log-skipped = repair skipped: { $outcome }
repair-log-failed = repair failed: { $outcome }
# $fix: the fix's title. $detail: one of the repair-outcome-detail-* lines.
repair-outcome-applied = { $fix }: { $detail }
repair-outcome-nothing-to-apply = { $fix }: nothing to apply
# $error: the reason.
repair-outcome-failed = { $fix } failed: { $error }
# $outcome: the fix's repair-outcome-applied line, which the USB never got.
repair-outcome-not-saved = { $outcome } (not saved to the USB)
repair-outcome-not-run = { $fix }: not run, the repaired databases were not saved
repair-outcome-read-failed = Reading the PDB failed, nothing was applied: { $error }
repair-outcome-save-failed = Saving the repaired databases to the USB failed, the USB's databases are unchanged: { $error }
# Analysis files (empty analysis files) or tracks (seek data).
repair-outcome-detail-fixed-skipped = fixed { $fixed }, skipped { $skipped }
repair-outcome-detail-fixed-skipped-failed = fixed { $fixed }, skipped { $skipped }, failed { $failed }
repair-outcome-detail-empty-duplicate-playlists = removed { $count ->
    [one] { $count } empty playlist
   *[other] { $count } empty playlists
}
repair-outcome-detail-relinked = relinked { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
# $playlist: the USB playlist they were added to.
repair-outcome-detail-unindexed = added { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} to "{ $playlist }"
# $detail: repair-outcome-detail-unindexed. $notes: the lines below, joined with ", ".
repair-outcome-detail-unindexed-notes = { $detail } ({ $notes })
repair-outcome-detail-unindexed-analysed = { $count } analysed from the audio
repair-outcome-detail-unindexed-without-analysis = { $count } without analysis files
repair-outcome-detail-duplicate-copies = deleted { $count ->
    [one] { $count } file
   *[other] { $count } files
}
repair-outcome-detail-bpm-key = updated { $pdb ->
    [one] { $pdb } PDB row
   *[other] { $pdb } PDB rows
} and { $rows ->
    [one] { $rows } eDB row
   *[other] { $rows } eDB rows
}
repair-outcome-detail-stray-tracks = removed { $pdb ->
    [one] { $pdb } PDB row
   *[other] { $pdb } PDB rows
} and { $rows ->
    [one] { $rows } eDB row
   *[other] { $rows } eDB rows
}
# $updated: tracks whose analysis file was updated. $separated: tracks given a file of their own. $skipped: MP3s whose seek data couldn't be built, $failed: tracks left as they were (both named in the Event Log).
repair-outcome-detail-app-analysis = updated { $updated ->
    [one] { $updated } analysis file
   *[other] { $updated } analysis files
}, { $separated } new, { $skipped } skipped, { $failed } failed

## what a fix found

# The problem line above a fix in the diagnostics' fix list. $count is the number of items
# the fix would touch.

repair-issue-app-analysis = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} with an analysis file this app wrote that is out of date
repair-issue-inconsistent-footers = { $count ->
    [one] { $count } PDB data page
   *[other] { $count } PDB data pages
} whose u5/num_rl don't match their tranrf (rekordbox 6 crashes or loses its playlists on the next export)
repair-issue-damaged-page-headers = { $count ->
    [one] { $count } PDB data page
   *[other] { $count } PDB data pages
} with invalid page flags or a live-row count that doesn't match the row footer (left by a crashed rekordbox write)
repair-issue-ec-conflict = { $count ->
    [one] { $count } table
   *[other] { $count } tables
} with empty_candidate pointing to another table's data page (rejected as corrupted — aliased write pointer)
repair-issue-damaged-playlists = { $count ->
    [one] { $count } playlist row
   *[other] { $count } playlist rows
} damaged by a crashed rekordbox write
repair-issue-empty-duplicate-playlists = { $count ->
    [one] { $count } empty PDB playlist
   *[other] { $count } empty PDB playlists
} with the name of a playlist that has tracks
repair-issue-truncated-tables = { $count ->
    [one] { $count } table
   *[other] { $count } tables
} with a declared last page beyond the physical end of the file (interrupted export left growth pointers ahead of the actual written data)
# The torn-growth problem; -tail when the file also continues past next_unused_page.
repair-issue-torn-growth = PDB shows signs of a torn additive-growth write (mid-export USB disconnect): { $count ->
    [one] { $count } empty_candidate page
   *[other] { $count } empty_candidate pages
} with non-zero garbage instead of a blank reusable page
repair-issue-torn-growth-tail = PDB shows signs of a torn additive-growth write (mid-export USB disconnect): { $count ->
    [one] { $count } empty_candidate page
   *[other] { $count } empty_candidate pages
} with non-zero garbage instead of a blank reusable page, plus a never-populated file tail beyond next_unused_page
repair-issue-t19 = PDB history page (tt=19) does not match the USB's tracks or name (older players show 0 or 1 tracks)
repair-issue-misaligned-tracks = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} with a misaligned UTF-16 or long ASCII string slot (freezes/comm-errors CDJ hardware while browsing or opening the track list)
repair-issue-misaligned-albums = { $count ->
    [one] { $count } album row
   *[other] { $count } album rows
} with a misaligned UTF-16 name slot (freezes/comm-errors CDJ hardware while browsing)
repair-issue-artist-layout = { $count ->
    [one] { $count } artist row
   *[other] { $count } artist rows
} with the name at a different offset than rekordbox uses (Engine DJ players show the artist's tracks without an artist; a misaligned UTF-16 name also freezes CDJ hardware while browsing)
repair-issue-header = PDB header compatibility field 0x10..0x14 is { $value }
repair-issue-empty-analysis = { $count ->
    [one] { $count } empty USB analysis file
   *[other] { $count } empty USB analysis files
} detected
repair-issue-malformed-analysis = { $count ->
    [one] { $count } malformed entry
   *[other] { $count } malformed entries
} detected under USBANLZ
repair-issue-drive-layout = USB drive layout differs from one MBR partition with FAT32 or HFS+
repair-issue-bpm-key = { $count ->
    [one] { $count } audio file
   *[other] { $count } audio files
} whose rows disagree on BPM or key
repair-issue-stray-tracks = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} in no playlist or history of their database
# $tracks: how many tracks share the files and need one each.
repair-issue-shared-analysis = { $count ->
    [one] { $count } analysis file
   *[other] { $count } analysis files
} shared by tracks that need their own ({ $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
})
repair-issue-missing-audio = { $count ->
    [one] { $count } track reference
   *[other] { $count } track references
} to missing audio files under Contents
repair-issue-duplicate-audio = { $count ->
    [one] { $count } audio file
   *[other] { $count } audio files
} under Contents: unindexed copies of an indexed file in the same folder
repair-issue-unindexed-audio = { $count ->
    [one] { $count } audio file
   *[other] { $count } audio files
} under Contents missing from the canonical-path indexed set (PDB/eDB)
repair-issue-damaged-tracks = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} damaged by a crashed rekordbox write, next to an intact twin
repair-issue-damaged-tracks-no-twin = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} damaged by a crashed rekordbox write, with no intact twin
repair-issue-history-unshared = { $count ->
    [one] { $count } played track
   *[other] { $count } played tracks
} only in one database
repair-issue-history-differs = play history differs between the databases: { $pdb } sessions to the PDB, { $edb } to the eDB
repair-issue-history-uncomparable = play history could not be compared: { $error }
repair-issue-strict-parity = { $count ->
    [one] { $count } playlist
   *[other] { $count } playlists
} failing strict parity
repair-issue-folder-parity = { $count ->
    [one] { $count } empty folder
   *[other] { $count } empty folders
} in one database only

## what a fix reports it did

# How many pages, rows or tables a structural fix rewrote.
repair-detail-fixed-tables = fixed { $count ->
    [one] { $count } table
   *[other] { $count } tables
}
repair-detail-fixed-rows = fixed { $count ->
    [one] { $count } row
   *[other] { $count } rows
}
repair-detail-patched-pages = patched { $count ->
    [one] { $count } page
   *[other] { $count } pages
}
repair-detail-reset-sentinels = reset { $count ->
    [one] { $count } sentinel page
   *[other] { $count } sentinel pages
}
repair-detail-playlist-rows = PDB: repaired { $count ->
    [one] { $count } playlist row
   *[other] { $count } playlist rows
}
# The interrupted-export fix; -truncated when it also cut the unpopulated tail.
repair-detail-zeroed-pages = zeroed { $count ->
    [one] { $count } page
   *[other] { $count } pages
}
repair-detail-zeroed-pages-truncated = zeroed { $count ->
    [one] { $count } page
   *[other] { $count } pages
}, truncated unpopulated tail
# A damaged track row merged into its twin: per database, entries moved, duplicates dropped, rows deleted.
repair-detail-damaged-track-merged = eDB: moved { $edb_moved } entries, dropped { $edb_dropped } duplicate, deleted { $edb_deleted } rows; PDB: moved { $pdb_moved } entries, dropped { $pdb_dropped } duplicate, deleted { $pdb_deleted } rows
# A damaged track row with no twin: rebuilt from what was readable, the rest removed.
repair-detail-damaged-track-rebuilt = PDB: rebuilt { $pdb_rows ->
    [one] { $pdb_rows } track row
   *[other] { $pdb_rows } track rows
}, removed { $pdb_removed ->
    [one] { $pdb_removed } track row
   *[other] { $pdb_removed } track rows
}; eDB: rebuilt { $edb_rows ->
    [one] { $edb_rows } track row
   *[other] { $edb_rows } track rows
}, removed { $edb_removed ->
    [one] { $edb_removed } track row
   *[other] { $edb_removed } track rows
}
repair-detail-t19-rewritten = rewrote tt=19 page for the track count
repair-detail-t19-already = already matches the track count
repair-detail-header = wrote 0x10..0x14 { $from }->{ $to }
repair-detail-removed-missing-audio = removed content rows { $content }, playlist_content rows { $links }, PDB playlist entries { $entries }, PDB track rows { $tracks }
repair-detail-history-sync = played tracks copied { $tracks }, sessions written { $sessions }

## job

# The progress bar's texts while a backend job runs: job-<command>-started when it starts,
# -progress for a step, -completed when it ends. A failed job shows its error instead.

# When a job fails without a message.
job-failed-unknown = Operation failed
# Why a button is off while a job runs (the tooltip of every control the job blocks), by job,
# and while the USB Playlists page's order edit is open.
job-blocks-export = Wait for the export to finish.
job-blocks-usb-write = Wait for the change to the USB to finish.
job-blocks-usb-read = Wait for the USB to finish loading.
job-blocks-listing = Wait for the source folders to be read.
job-blocks-diagnostics = Wait for the USB check or repair to finish.
job-blocks-scan = Wait for the folder scan to finish.
job-blocks-source-removal = Wait for the source folder to be removed.
job-blocks-transcode = Wait for the conversion to finish, or cancel it.
job-blocks-analysis = Wait for the analysis to finish, or cancel it.
job-blocks-migration = Wait for the data upgrade to finish.
job-blocks-update = The update is being installed.
job-blocks-usb-order-edit = Save or cancel the order edit first.
job-save-usb-track-metadata-edits-started = USB: Saving track details
job-save-usb-track-metadata-edits-completed = USB: Track details saved
job-save-usb-track-analysis-edits-started = USB: Saving cue edits
job-save-usb-track-analysis-edits-completed = USB: Cue edits saved
job-validate-usb-root-started = USB: Validating root
job-validate-usb-root-completed = USB: Root validation complete
job-validate-usb-root-progress = USB: Checking folders and permissions
job-migrate-started = Upgrading analysis data
job-migrate-completed = Analysis data upgraded
job-fetch-usb-playlists-started = USB: Reading playlists
job-fetch-usb-playlists-completed = USB: Playlist read complete
job-fetch-usb-histories-started = USB: Reading history
job-fetch-usb-histories-completed = USB: History read complete
job-get-usb-player-menu-config-started = USB: Loading player menu
job-get-usb-player-menu-config-completed = USB: Player menu loaded
job-get-usb-player-menu-config-progress = USB: Reading menu configuration
job-update-usb-player-menu-config-started = USB: Updating player menu
job-update-usb-player-menu-config-completed = USB: Player menu updated
job-update-usb-player-menu-config-progress = USB: Writing menu configuration
job-get-usb-background-color-started = USB: Loading background color
job-get-usb-background-color-completed = USB: Background color loaded
job-get-usb-background-color-progress = USB: Reading background color
job-set-usb-background-color-started = USB: Setting background color
job-set-usb-background-color-completed = USB: Background color set
job-set-usb-background-color-progress = USB: Writing background color
job-remove-usb-playlist-started = USB: Removing playlist
job-remove-usb-playlist-completed = USB: Playlist removal complete
job-commit-usb-order-edit-started = USB: Saving the new order
job-commit-usb-order-edit-completed = USB: Order saved
job-export-to-usb-started = USB: Exporting playlist
job-export-playlists-to-usb-started = USB: Exporting playlists
job-export-to-usb-completed = USB: Export complete
job-run-usb-diagnostics-started = USB: Running diagnostics
job-run-usb-diagnostics-completed = USB: Diagnostics complete
job-check-usb-files-started = USB: Checking files
job-check-usb-files-completed = USB: File check complete
job-repair-usb-diagnostics-completed = USB: Repair complete
job-initialize-usb-started = USB: Initializing structure
job-initialize-usb-completed = USB: Initialization complete
job-initialize-usb-progress = USB: Creating External library directories
job-scan-library-started = Scanning media library
job-scan-library-progress = Discovering audio files
job-source-removal-started = Removing source folder
job-source-removal-progress = Removing the folder's tracks from the library
job-listing-started = Reading source folders
job-listing-files = Listing the source folders' audio files
job-listing-tags = Reading the tags of files not yet in the library
job-listing-comparing = Comparing files that look like copies of library files
job-listing-completed = Source folders read
# $count: audio files found so far.
progress-detail-files-found = { $count ->
    [one] { $count } file
   *[other] { $count } files
}
job-scan-library-completed = Library scan completed
# $indexed, $updated, $removed: track counts.
job-scan-library-completed-counts = Library scan completed: indexed { $indexed }, updated { $updated }, removed { $removed }
job-scan-rekordbox-db-progress = Reading desktop library database
job-scan-rekordbox-db-completed = Desktop library import completed
# $indexed, $updated: track counts.
job-scan-rekordbox-db-completed-counts = Desktop library import completed: indexed { $indexed }, updated { $updated }
job-scan-mixxx-db-progress = Reading Mixxx library database
job-scan-mixxx-db-completed = Mixxx library import completed
# $indexed, $updated: track counts.
job-scan-mixxx-db-completed-counts = Mixxx library import completed: indexed { $indexed }, updated { $updated }
job-transcode-tracks-started = Converting selected tracks
# Convert…, one per finished track. $file: the file's name.
job-transcode-tracks-progress = Converting { $file }
# $converted, $skipped, $failed: track counts.
job-transcode-tracks-completed = Converting finished: { $converted } converted, { $skipped } skipped, { $failed } failed
# $converted: tracks converted before the cancel.
job-transcode-tracks-cancelled = Converting cancelled: { $converted } converted
job-install-update-started = Checking for update...
# $version: the new version (1.2.3), here and below.
job-install-update-downloading = Downloading update { $version }...
job-install-update-waiting = Update { $version } downloaded, waiting for the running job to finish...
job-install-update-installing = Installing update { $version } and restarting...
# $error: the updater's reason, in English.
job-install-update-failed = Update failed: { $error }

## migration

# The data upgrades run once after an app update. Their names, shown in the progress bar.
migration-usb-devices = Importing USB devices from old settings
migration-fingerprints = Filling track fingerprints
migration-merge-usb-tracks = Merging duplicate USB tracks
migration-beat-grids = Upgrading cached beat grids
migration-mp3-seek = Adding MP3 seek data
migration-flac-seek = Adding FLAC seek data
migration-bpm-ranges = Reading tempo ranges
migration-forget-export-owned-files = Forgetting old export records
migration-file-modified-at = Storing file modification times as numbers
migration-usb-drive-names = Keying USB devices by their drive name
migration-long-track-waveforms = Redrawing the waveforms of long tracks
migration-stratum-v1-analysis = Marking tracks with an outdated BPM analysis for analysis
migration-forget-removed-usb-drives = Forgetting the tracks of USB devices removed from the list
migration-split-analysis-engine = Splitting the analysis engine setting into BPM and key
migration-mp3-timeline = Lining up waveforms, beat grids and cues with the players
migration-m3u-import-source-mtime = Recording file modification times for imported playlists
migration-same-file-copies = Removing duplicate entries for the same file

# Event Log warnings when a data upgrade fails. $migration: the upgrade (migration-*). $error: the reason.
migration-warning-failed = { $migration } failed ({ $error }); it runs again next launch
migration-warning-startup-failed = Data upgrades at startup failed ({ $error }); they run again next launch
# The Event Log entry when a data upgrade fails at startup. $error: why.
migration-failed = Data upgrade failed: { $error }

## transcode

# Convert…'s choices. $format: AIFF or WAV.
transcode-choice-lossless = { $format } (lossless)
transcode-choice-mp3 = MP3 320 kbps
# The status line after Convert…. $parts: the counts below, joined with ", ".
transcode-summary-done = Converting done: { $parts }
transcode-summary-cancelled = Converting cancelled: { $parts }
# $count: tracks, here and in the next two.
transcode-summary-converted = { $count ->
    [one] { $count } track converted
   *[other] { $count } tracks converted
}
transcode-summary-skipped = { $count } skipped
transcode-summary-failed = { $count } failed
# The status line after removing transcodes. $count: the transcodes removed.
transcode-removed = Removed { $count ->
    [one] { $count } transcode
   *[other] { $count } transcodes
}
# A transcode's tooltip in the track's details. $format: MP3 320, AIFF or WAV. $size: its size ("9 MB").
transcode-tooltip = { $format } transcode · { $size }
# $about: transcode-tooltip.
transcode-tooltip-outdated = { $about } — out of date: the source file changed since. Convert again to update it
# The FMT column's tooltip when a USB is set: which file goes to the USB.
# $format: the track's own file, as the FMT column describes it ("FLAC · 44.1 kHz · 16-bit").
transcode-export-source = source: { $format }
# $format: MP3 320, AIFF or WAV. $size: its size. $source: transcode-export-source.
transcode-export-exported = { $format } transcode · { $size }, exported to this USB — { $source }
# $format: what it's converted to. $source: transcode-export-source.
transcode-export-convert = Converted to { $format } on export — { $source }
# $file: the track's own file, as the FMT column describes it. $format: its format's name.
transcode-export-refused = { $file } — { $format } can't go on this USB: only lossless, OGG and Opus files can be converted

transcode-error-folder-in-source = the transcode folder can't be inside a source folder: the scan would list the transcodes as tracks

# Event Log notes per track. $file: the source file's name.
transcode-skipped-not-found = { $file }: file not found
transcode-skipped-already-format = { $file }: already this format
transcode-skipped-not-lossless = { $file }: not a lossless, OGG or Opus file
transcode-skipped-up-to-date = { $file }: already has an up-to-date transcode
# $reason: why the encoder failed (from the encoder, not translated).
transcode-failed = { $file }: { $reason }

## tracklist-export

# USB History's Export Tracklist, the status line after saving the file. $history: the history's name.
tracklist-export-done = Tracklist exported: { $history }
tracklist-export-cancelled = Tracklist export cancelled
# The tracklist file's last line: how many tracks it lists and their total length. $duration: like 1:02:05.
tracklist-export-total = { $count ->
    [one] { $count } track, { $duration }
   *[other] { $count } tracks, { $duration }
}
# The line under the total: the app that made the file (the app's name, kept as it is).
tracklist-export-credit = Made with DJ USB Tkit
# The native save dialog's title, and its filter for .txt files.
tracklist-export-dialog-title = Save tracklist
tracklist-export-dialog-filter-text = Text

## analysis

# The status line after asking for analysis. $count: the tracks queued.
analysis-submitted = Analyzing { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
# $count: tracks asked for that are already being analyzed.
analysis-submitted-already = Already analyzing { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
# $count: the tracks queued. $already: tracks asked for that are already being analyzed.
analysis-submitted-some-already = Analyzing { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}, { $already } already in progress
analysis-submitted-none = No tracks need analysis
# A queued track's tooltip.
analysis-waiting-tooltip = Waiting for its turn to be analyzed
# The progress bar.
analysis-started = Analyzing selected tracks
# $file: the file's name.
analysis-progress = Analyzing { $file }
# The Event Log entry when a track's analysis fails. $track: the track's title and id
# ("Title (id)"), or its id. $error: why.
analysis-job-track-failed = Track analysis failed: { $track } - { $error }
# Stands in for $error above when the analysis gave no reason.
analysis-job-track-failed-unknown = unknown analysis error
# The status line when the job ends. $analyzed, $failed, $incomplete: track counts.
analysis-finished = Analysis finished: analyzed { $analyzed }, failed { $failed }
analysis-finished-incomplete = Analysis finished: analyzed { $analyzed }, failed { $failed }, incomplete { $incomplete }
# The Event Log's line when the job ends. $count: tracks processed. $elapsed: how long it took ("1:05").
# $analyzed, $failed, $incomplete: track counts.
analysis-log = Analysis: { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in { $elapsed } (analyzed { $analyzed }, failed { $failed })
analysis-log-incomplete = Analysis: { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in { $elapsed } (analyzed { $analyzed }, failed { $failed }, incomplete { $incomplete })

# Event Log notes from an analysis job.
# $analyzed: tracks analyzed before the cancel. $total: tracks the job had.
analysis-cancelled = Analysis cancelled: { $analyzed } of { $total ->
    [one] { $total } track
   *[other] { $total } tracks
} analyzed
analysis-no-eligible-tracks = No eligible tracks found for analysis
# $path: the track's file. $reasons: analysis-incomplete-* joined with ", ".
analysis-track-incomplete = { $path }: { $reasons }
analysis-incomplete-no-bpm = no BPM detected
analysis-incomplete-no-duration = no duration
analysis-incomplete-no-waveform = no waveform
# $error: why it failed.
analysis-track-failed = { $path }: { $error }

## error

# Errors several pages show, in the status line after the command's own words ("Delete failed: …").
# $id: the track's or playlist's id in the app's library.
error-track-not-found = track not found: { $id }
error-playlist-not-found = playlist not found: { $id }
error-playlist-folder-not-found = playlist folder not found: { $id }
error-track-not-found-anywhere = track not found in Library or selected USB
# $playlist: the USB playlist's name or id.
error-usb-playlist-not-found = USB playlist not found: { $playlist }
# $history: the USB history's id.
error-usb-history-not-found = USB history not found: { $history }
# A remove that failed (a playlist, the Essentia engine). $error: why.
error-remove-failed = Remove failed: { $error }
# $path: the file that isn't there.
error-file-not-found = File not found: { $path }
# $path: the audio file, here and in the next one.
error-audio-file-not-found = audio file not found: { $path }
error-audio-path-not-file = audio path is not a file: { $path }
# The USB's eDB.
error-usb-edb-unreadable = USB library database (eDB) not found or unreadable
# $path: the track's analysis file as the USB lists it, here and in the next three.
error-usb-analysis-path-not-found = USB analysis path not found: { $path }
error-usb-analysis-unreadable = USB analysis bundle not readable: { $path }
error-usb-analysis-empty = USB analysis bundle is empty: { $path }
error-usb-analysis-missing = USB analysis bundle missing: { $path }
# $path: the USB folder.
error-usb-root-missing = requested usbRoot does not exist: { $path }
# A USB command was sent without a USB root.
error-usb-root-none = Select a USB first
# Refused while the data upgrade after an app update finishes.
error-data-upgrade-running = Finishing a data upgrade, try again in a moment

## export

# The playlist's export button with a USB selected, and its tooltip. $dir: the drive's name.
export-button = Export to USB: { $dir }
export-button-tooltip = Export current playlist to selected USB
# The same when the USB already has a playlist of this name, so export appends to it.
# $playlist: the playlist's name. $dir: the drive's name.
export-button-append = Append to ({ $playlist }) on USB: ({ $dir })
export-button-append-no-dir = Append to ({ $playlist }) on USB
export-button-append-tooltip = Append current playlist tracks to existing USB playlist "{ $playlist }"
# The export button with no USB selected, and its tooltip.
export-button-no-usb = Select USB first
export-button-no-usb-tooltip = Select a valid USB folder first
# The sidebar mark: with a USB selected that has this playlist, and with none selected for one exported before.
export-mark-on-usb = On this USB
export-mark-exported = Exported to USB
# The playlist heading's line about what an export would copy, its parts joined with " · ".
# $count: the tracks to copy. $total: the playlist's tracks.
export-space-to-copy = { $count } of { $total ->
    [one] { $total } track
   *[other] { $total } tracks
} to copy
export-space-all-on-usb = All tracks on USB
# The playlist heading's line about the USB audio formats, its parts joined with " · ".
# $count: the tracks the export converts.
export-format-convert = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} will be converted on export
# $count: the tracks the export converts. $format: the format they're converted to, such as MP3 320.
export-format-convert-to = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} will be converted to { $format } on export
# $count: the tracks the export refuses.
export-format-refused = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} can't go on this USB; export is blocked
# $count: the tracks the export refuses. $format: their format, such as FLAC.
export-format-refused-kind = { $count ->
    [one] { $count } { $format } track
   *[other] { $count } { $format } tracks
} can't go on this USB; export is blocked
# $size: the free space, such as 27.0 GB.
# $database: the database the USB lacks, "PDB" or "eDB".
export-space-creates-database = the USB has no { $database } yet: export creates it
export-space-free = { $size } free on USB
# Before the line when the export doesn't fit. $line: the line.
export-space-does-not-fit = Doesn't fit: { $line }
# The status line after an export. $playlist: its name. $count: the tracks exported.
# $skipped: the tracks left out. $mode: export-sync-mirror or export-sync-additive.
export-complete = Export complete: { $playlist } - { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}, { $skipped } skipped [sync: { $mode }]
export-sync-mirror = mirror
export-sync-additive = additive
export-sync-purge = purge
# The confirmation before a purge export (Export playlists page). $usb: the USB's name.
# $playlists: the playlists chosen. $others: the other playlists on the USB. $sessions: its
# play history sessions. $tracks: its tracks no chosen playlist has. $size: their size.
export-purge-confirm = Afterwards { $usb } holds only the { $playlists ->
    [one] chosen playlist
   *[other] { $playlists } chosen playlists
}. This deletes { $others ->
    [one] { $others } other playlist
   *[other] { $others } other playlists
}, { $sessions ->
    [one] { $sessions } play history session
   *[other] { $sessions } play history sessions
} and { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
} ({ $size }) from the USB. Tracks already on the USB aren't copied again. This can't be undone.
# Added to export-purge-confirm when the USB has an Engine DJ library.
export-purge-confirm-engine = The Engine DJ library starts over, without its play history.
# The status line after the Export playlists page's export. $playlists: the playlists
# exported. $count: their tracks. $skipped: the tracks left out. $mode: export-sync-*.
batch-export-complete = Export complete: { $playlists ->
    [one] { $playlists } playlist
   *[other] { $playlists } playlists
} - { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}, { $skipped } skipped [sync: { $mode }]
# Why the Export playlists page's export was refused.
batch-export-error-none-selected = Choose at least one playlist to export.
# $playlist: its name. $reason: one of the batch-export-reason-* texts.
batch-export-error-not-exportable = { $playlist } can't be exported: { $reason }
batch-export-error-order-needs-all = Keeping the app's playlist order needs every playlist chosen.
# Why a playlist on the Export playlists page can't be chosen.
batch-export-reason-empty = no tracks
batch-export-reason-none-playable = none of its tracks are in a format the players play
batch-export-reason-source-missing = its music folder isn't connected
batch-export-reason-not-analyzed = some tracks aren't analyzed yet
batch-export-reason-formats = some tracks are in formats this USB doesn't allow
# The Export playlists page's Analyze Missing Tracks tooltip (its label is playlist-analyze-missing).
batch-export-analyze-missing-tooltip = Add the missing waveform, BPM, key and first beat to the unanalyzed tracks of the selected playlists, so the playlists waiting for analysis can be exported; a BPM or key you edited or imported is kept
# What exporting a playlist on the Export playlists page would copy. $count: its tracks the
# USB lacks. $size: their size.
batch-export-copy = { $count ->
    [one] { $count } track · { $size }
   *[other] { $count } tracks · { $size }
}
# A playlist never exported, in the page's Last exported column.
batch-export-never = Never
# When and where a playlist was last exported, in that column. $date: when. $drive: the
# USB's name.
batch-export-last-exported = { $date } · { $drive }
batch-export-last-exported-no-drive = { $date }
# A playlist's status on the Export playlists page.
batch-export-status-new = Not on USB yet
batch-export-status-on-stick = On USB, matches
batch-export-status-changed = On USB, differs
# A changed playlist whose USB copy still has tracks the app playlist no longer
# has. $count: tracks a mirror export would remove from the USB playlist.
batch-export-removed-on-mirror = { $count ->
    [one] { $count } track would be removed on mirror export
   *[other] { $count } tracks would be removed on mirror export
}
# The compressed status labels shown in the table; the full text above is the
# cell's tooltip.
batch-export-status-new-short = Not on USB
batch-export-status-on-stick-short = Same
batch-export-status-changed-short = Differs
batch-export-removed-short = −{ $count }
# A Mixxx list's tracks the export analyzes before it copies them. $count: those tracks.
batch-export-analyzes = { $count ->
    [one] Export analyzes { $count } track first
   *[other] Export analyzes { $count } tracks first
}
batch-export-analyzes-short = { $count } to analyze
# The Export playlists page's source switch: the app's own playlists.
batch-export-source-app = App
# A folder's status when only some of its playlists are on the USB. $count: those on it.
# $total: all its playlists.
batch-export-folder-status-partly = { $count } of { $total } on USB
# The "Use the app's track order" tick's tooltip, in additive and in mirror mode.
batch-export-force-track-order-tooltip = Playlists already on the USB get the app's tracks in the app's order. Tracks only on the USB leave those playlists; their files stay. Without this, new tracks go at the end and the rest keep their order.
batch-export-force-track-order-mirror-tooltip = Mirror export always writes the app's track order.
# Status lines when an export is refused. The ones without an export-error-* key below
# (no space, the manifest checks) are also the error the Event Log shows.
# $required, $available: sizes, such as 1.2 GB.
export-refused-no-space = Export blocked: not enough free space on the USB drive — need about { $required }, { $available } free.
# $count: the tracks in a format the USB's formats don't allow.
export-refused-formats = Export blocked: { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in a format this USB's formats don't allow, and only lossless, OGG and Opus files can be converted. See Event Log for details.
# $missing: the tracks without analysis files. $total: the playlist's tracks.
export-refused-analysis-files = Export blocked: the analysis files of { $missing } of { $total ->
    [one] { $total } track
   *[other] { $total } tracks
} are missing or damaged. Select them and use Reanalyze.
# $missing: the tracks not analyzed. $total: the playlist's tracks.
export-refused-not-analyzed = Export blocked: { $missing } of { $total ->
    [one] { $total } track
   *[other] { $total } tracks
} not analyzed yet. Use Analyze Missing Tracks.
export-refused-read-only = USB is read-only. Remount as read-write before export.
export-refused-manifest = Export blocked: manifest invariant check failed.
export-refused-manifest-after-prune = Export finished with errors: the stale-file prune removed a file the exported playlist still references — the USB databases were written; restore from the pre-export backup.

# The progress bar while the job runs.
export-progress-preparing = USB: Preparing export
export-progress-finalizing-export-metadata = USB: Finalizing export metadata
export-progress-writing-engine-dj-library = USB: Writing Engine DJ library
export-progress-purging = USB: Deleting files nothing uses any more
export-progress-waiting-for-writes = USB: Waiting for files to finish writing
# $file: the track's file name. Here and below.
export-progress-copying = USB: Copying { $file }
# Analyzing a Mixxx list's track before the export copies it. $title: the track's title.
export-progress-analyzing = USB: Analyzing { $title }
# export-progress-copying ($step) while several playlists are exported. $playlist: its name.
export-progress-batch-playlist = { $step } for { $playlist }
# Lossless tracks converted for this USB's formats.
export-progress-converting = USB: Converting { $file }

# Why an export was refused: the error the Event Log shows (the status line has its own text above).
export-error-busy = Another export or change to the USB is still running. Export again once it has finished.
# $path: the USB folder.
export-error-usb-missing = USB root does not exist: { $path }
export-error-no-tracks = playlist has no tracks to export
export-error-none-playable = none of the playlist's tracks are in a format the players play (MP3, AAC, WAV, AIFF, FLAC, ALAC)
export-error-none-convertible = none of the playlist's tracks could be converted for this USB
# $count: the tracks refused. $tracks: their files, joined with ", ".
export-error-formats = Export blocked: { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in a format this USB's formats don't allow, and only lossless, OGG and Opus files can be converted: { $tracks }
# $missing: tracks without analysis. $total: the playlist's tracks.
export-error-not-analyzed = Export blocked: { $missing }/{ $total } playlist tracks are missing required analysis (waveform, bpm, duration, DAT/EXT files); run analysis first
# $folder: the missing source folder.
export-error-source-missing = Export blocked: source folder is missing: { $folder }. Relocate or remove it first.
# $path: where the eDB should be.
export-error-edb-missing = eDB not found at { $path }

# Event Log warnings during an export. $path: a track's file.
export-warning-unplayable-format = not exported, players don't play its format: { $path }
export-warning-source-missing = missing source file: { $path }
# The playlist was exported to the PDB but not to the eDB. $error: the reason.
# After copying: a file the export wrote is not on the USB. $track: the track's id. $path: the file.
export-warning-artwork-missing-after = export verification warning: artwork missing for track '{ $track }': { $path }
export-warning-analysis-missing-after = export verification warning: analysis bundle missing or damaged for track '{ $track }': { $path }
# A converted copy is exported without analysis. $path: the source track's file.
export-warning-transcode-no-analysis = no analysis for the transcode of { $path }
# A track left out because converting it failed. $path: its file. $reason: why, from the converter.
export-warning-transcode-failed = not exported, converting it failed: { $path }: { $reason }
export-warning-transcode-failed-unknown = not exported, converting it failed: { $path }
# The track's cover file. $path: the file. $error: the reason, from the image library.
export-warning-artwork-source-missing = artwork missing: { $path }
export-warning-artwork-unreadable = artwork decode failed for { $path }: { $error }
export-warning-artwork-write-failed = artwork encode failed for { $path }: { $error }
# The track's analysis files aren't in the app's data. $track: the track's id. $path: the file looked for.
export-warning-analysis-not-made = analysis bundle missing for track { $track } (no DAT path)
export-warning-analysis-files-missing = analysis bundle missing for track { $track }: { $path }

# Event Log notes after writing the Engine DJ library to the USB.
# $analyzed: tracks with a beat grid and waveform.
export-engine-written = Engine DJ library written (tracks: { $tracks }, analyzed: { $analyzed }, playlists: { $playlists })
# $error: the reason.
export-engine-not-written = Engine DJ library not written: { $error }
# $missing: tracks without analysis. $total: all tracks.
export-engine-tracks-without-analysis = { $missing } of { $total ->
    [one] { $total } track
   *[other] { $total } tracks
} without a usable beat grid or waveform on the USB; the Engine player analyzes those itself on load

## track-list

# A track list's heading when its size is known (without it, format-track-count).
# $count: the tracks. $size: their size, such as 412 MB.
track-list-summary-size = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} · { $size }
# Next to the library's track count: listed files left out as identical copies of library files, and their total size.
library-copies-summary = { $count ->
    [one] { $count } copy
   *[other] { $count } copies
} ({ $size })
# A track list's footer: the total length of its tracks.
# $duration: the length, as 1:02:03 or 3:45.
track-list-total-time = Total time: { $duration }
# The same, when some tracks have no known length. $count: how many.
track-list-total-time-unknown = Total time: { $duration } ({ $count ->
    [one] { $count } without length
   *[other] { $count } without length
})
# The library's, which counts only analyzed tracks. $count: the tracks not analyzed yet.
track-list-total-time-unanalyzed = Total time: { $duration } ({ $count ->
    [one] { $count } not analyzed
   *[other] { $count } not analyzed
})

## format

# The decimal separator in every number the app shows ("2.5 MB", "98.5%"): one character.
# No language groups digits, so a count and an id read alike.
format-decimal-separator = .

# A number of tracks (a list's heading, the import dialog's note on a list).
format-track-count = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}

# A size in binary units, as file managers show a USB stick's (1 KB is 1024 bytes).
# $size: the number, already rounded to the decimals the place shows.
format-size-b = { NUMBER($size) } B
format-size-kb = { NUMBER($size) } KB
format-size-mb = { NUMBER($size) } MB
format-size-gb = { NUMBER($size) } GB

## update

# The settings update line. $version: the newest release's version.
update-available = Version { $version } is available.
# The same line for an install managed by a Linux package manager (the AUR package).
update-available-package-manager = Version { $version } is available. Update it with your package manager.
update-check-failed = Couldn't check for updates.
update-up-to-date = Up to date.
# The banner for a release that fixes something important, or brings notable features.
# $version: the newest release's version.
update-banner-critical = Critical update available: { $version }
update-banner-feature = New features available: { $version }
# The critical banner when the release names what its critical fixes are for.
# $areas: the update-area-* names below, joined with "; ".
update-banner-critical-areas = Critical update available: { $version }. It fixes: { $areas }
# What a critical fix is for, as the critical banner lists it.
update-area-usb-database = USB databases
update-area-analysis-files = waveforms, beat grids and cues
update-area-engine-library = the Engine DJ library on the USB
update-area-audio = audio playback and conversion
update-area-detection = BPM and key detection
update-area-app = the app

## system

# The Event Log's first lines at every launch, so a support request shows the machine and
# where the app keeps its data. $threads: CPU threads. $total, $available: RAM (format-size-*).
system-resources = System: { $threads ->
        [one] { $threads } CPU thread
       *[other] { $threads } CPU threads
    }, { $total } RAM, { $available } available
# The same when the system's memory can't be read.
system-resources-ram-unknown = System: { $threads ->
        [one] { $threads } CPU thread
       *[other] { $threads } CPU threads
    }, RAM unknown
# $path: the app's data folder (library database, analysis files, settings).
system-data-folder = App data folder: { $path }

## settings

# The error when a language that has no catalog is saved as the app's language.
# $language: the language code that was sent.
settings-language-unknown = Unknown language: { $language }
# The Event Log warning at startup when the saved language has no catalog any more.
settings-warning-language-unavailable = The saved language { $language } isn't available; using English
# This catalog's language, named in itself ("English", "Deutsch"): the settings' language list shows it.
settings-language-name = English
# The status line when saving the language failed. $error: why.
settings-language-failed = Could not change the language: { $error }
# The native folder dialog's title, from the transcode folder's Change.
settings-transcode-folder-dialog-title = Select the folder for transcodes
# The status line when the transcode folder can't be read or changed. $error: why it failed.
settings-transcode-folder-failed = Transcode folder: { $error }
# Status lines after changing the export sync mode.
settings-sync-mode-mirror-saved = Export sync mode: mirror (exact match)
settings-sync-mode-additive-saved = Export sync mode: additive
# The same, when the open playlist is already on the USB, so additive export locks its order.
# $playlist: the open playlist's name.
settings-sync-mode-additive-locked = Export sync mode: additive — "{ $playlist }" already exists on USB, so its track order is locked here (current order kept).
# The same, when its column sort couldn't be saved first. $playlist: the open playlist's name.
settings-sync-mode-additive-locked-sort-failed = Export sync mode: additive — "{ $playlist }" already exists on USB, so its track order is locked here (couldn't save the current sort first).

## library

# The native folder dialog's title, from Add Folder.
library-source-folders-dialog-title = Select media source folders

# The status line after a source chip's switch changes.
# $enabled: the folders and imported libraries switched on (a missing folder counts as off).
# $total: all folders plus the imported libraries still found.
library-sources-filter-status = Source filters: { $enabled }/{ $total } enabled

# The status line after adding source folders and indexing them.
# $folders: how many source folders the library has now. $count: the tracks the scan found new.
library-folders-indexed = Source folders: { $folders } | indexed { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}

# The status line when adding source folders saved them but indexing them failed.
# $count: the folders added. $error: why the scan failed.
library-folders-added-index-failed = { $count ->
    [one] Added { $count } source folder
   *[other] Added { $count } source folders
}, but indexing failed: { $error }

# The Analyze button's label: more than one source folder.
library-analyze-button-many = Analyze Libraries

# The status line while Analyze looks through the source folders.
library-analyze-scanning = Scanning library files...

# The status line when analyzing one track that isn't in the library yet.
library-track-not-indexed = Track is not in the local library yet. Run Analyze Library first.

# The status line when every folder picked was already a source folder.
# $folders: how many source folders the library has.
library-folders-unchanged = Source folders unchanged: { $folders }

# The status line after removing a source folder.
# $folders: how many source folders are left. $count: the tracks that left the library with it.
library-folder-removed = Source folders: { $folders } | removed { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} from library

# The status line after relocating a source folder, when every track found its file.
# $count: the tracks whose path now points into the new folder.
library-relocated = Source relocated: { $count ->
    [one] { $count } track path
   *[other] { $count } track paths
} updated

# The same, when some tracks still point at the old folder.
# $count: the tracks whose path was updated. $unresolved: the tracks left pointing at the old folder.
library-relocated-unresolved = Source relocated: { $count ->
    [one] { $count } track path
   *[other] { $count } track paths
} updated | { $unresolved ->
    [one] { $unresolved } track
   *[other] { $unresolved } tracks
} still unresolved

# The relocation's status line, when indexing the new folder found files the library didn't have.
# $relocated: the relocation's own line (library-relocated or library-relocated-unresolved).
# $count: the tracks the scan indexed.
library-relocated-and-indexed = { $relocated } | indexed { $count ->
    [one] { $count } new track
   *[other] { $count } new tracks
}

# The relocation's status line, when indexing the new folder failed.
# $relocated: the relocation's own line. $error: why the scan failed.
library-relocated-index-failed = { $relocated } | indexing the new folder failed: { $error }

# The status line after importing the tracks of rekordbox's desktop library (master.db).
# $new: tracks new to the library. $updated: tracks already in it that were updated.
library-import-done-rekordbox = Desktop library import done: { $new } new, { $updated } updated

# The same for an M3U import.
library-import-done-m3u = M3U import done: { $new } new, { $updated } updated
# The same, when some of the files weren't found; the Event Log lists them.
# $new, $updated: as above. $count: the files not found.
library-import-done-m3u-not-found = M3U import done: { $new } new, { $updated } updated | { $count ->
    [one] { $count } file
   *[other] { $count } files
} not found (see event log)

# The same, when some of the library's files weren't found; the Event Log lists them.
# $new, $updated: as above. $count: the files not found.
library-import-done-rekordbox-not-found = Desktop library import done: { $new } new, { $updated } updated | { $count ->
    [one] { $count } file
   *[other] { $count } files
} not found (see event log)

# The status line after importing the tracks of a Mixxx library.
# $new: tracks new to the library. $updated: tracks already in it that were updated.
library-import-done-mixxx = Mixxx library import done: { $new } new, { $updated } updated

# The same, when some of the library's files weren't found; the Event Log lists them.
# $new, $updated: as above. $count: the files not found.
library-import-done-mixxx-not-found = Mixxx library import done: { $new } new, { $updated } updated | { $count ->
    [one] { $count } file
   *[other] { $count } files
} not found (see event log)

# Added to an import's status line when some of its files are byte-identical copies of
# library files: kept as one track, the Event Log names each. $count: the copies.
library-import-duplicate-files = { $count ->
    [one] { $count } duplicate file
   *[other] { $count } duplicate files
} (see event log)

# Scanning and importing refused.
library-error-no-source-folder = Add a source folder before scanning
library-error-no-source-enabled = Switch on at least one source folder before scanning
# $path: the file.
library-error-source-file-missing = source file does not exist: { $path }
# $folder: the source folder, here and below.
library-error-folder-not-configured = source folder not configured: { $folder }
# Relocate: the folder picked is the one the tracks are in already.
library-error-relocate-same = The new folder must be different from the old one
library-error-relocate-missing = The new folder does not exist or is not a folder: { $folder }
# The Mixxx and rekordbox imports. $error: SQLite's reason, in English. $path: the library's file. $id: the playlist's id there.
library-error-mixxx-not-found = Mixxx library not found
library-error-mixxx-not-found-at = Mixxx library not found: { $path }
library-error-mixxx-open = could not open Mixxx library: { $error }
library-error-mixxx-tables = Mixxx library opened but library/track_locations tables not found
library-error-mixxx-query = Mixxx library query failed: { $error }
library-error-mixxx-row = Mixxx library row error: { $error }
library-error-mixxx-playlist-query = Mixxx playlist query failed: { $error }
library-error-mixxx-playlist-not-found = Mixxx playlist not found: { $id }
library-error-rekordbox-not-found = master.db not found
library-error-rekordbox-not-found-at = master.db not found: { $path }
library-error-rekordbox-open = could not open master.db: { $error }
library-error-rekordbox-key = master.db key failed: { $error }
library-error-rekordbox-tables = master.db opened but djmdContent table not found (wrong key or version)
library-error-rekordbox-query = master.db query failed: { $error }
library-error-rekordbox-row = master.db row error: { $error }
library-error-rekordbox-playlist-not-found = rekordbox playlist not found: { $id }

# Event Log warnings from a scan. $duplicate: the file left out. $kept: the identical file the library keeps.
library-warning-duplicate-file = Same file in multiple places:

    1. { $kept }
    2. { $duplicate }

    The library uses the first file. Any one of the copies can be safely deleted.
# $folders: the folders, comma-separated.
library-warning-source-folders-missing = { $count ->
    [one] { $count } source folder
   *[other] { $count } source folders
} missing or not directories: { $folders }. Relocate or remove { $count ->
    [one] it
   *[other] them
}.
# $count: files; $folder: a source folder's path.
library-warning-cloud-only-files = { $count ->
    [one] { $count } file
   *[other] { $count } files
} in { $folder } { $count ->
    [one] is
   *[other] are
} stored only in iCloud. The library shows { $count ->
    [one] its file name
   *[other] their file names
} without reading tags, so nothing is downloaded just to list them. To keep the files on this Mac, choose Keep Downloaded for the folder in Finder.
# Windows' version of library-warning-cloud-only-files. $count: files; $folder: a source folder's path.
library-warning-cloud-only-files-windows = { $count ->
    [one] { $count } file
   *[other] { $count } files
} in { $folder } { $count ->
    [one] is
   *[other] are
} stored only online, in Dropbox, OneDrive or iCloud. The library shows { $count ->
    [one] its file name
   *[other] their file names
} without reading tags, so nothing is downloaded just to list them. To keep the files on this computer, make the folder available offline in File Explorer.

## scan

# Event Log notes after importing from rekordbox's or Mixxx's library. $library: rekordbox or Mixxx.
# $path: the file the library names.
scan-warning-analysis-not-found = analysis file not found: { $path }
scan-warning-artwork-not-found = artwork not found: { $path }
# A track the library lists whose audio file isn't there; the import skipped it.
scan-warning-track-file-not-found = track file not found, skipped: { $path }
# $track: the track's file.
scan-warning-cover-not-found = cover file not found: { $path } (for { $track })
# $error: the reason, from the OS.
scan-warning-artwork-copy-failed = artwork copy failed: { $path }: { $error }
scan-note-cues-imported = cues imported for { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
scan-note-hot-cues-imported = hot cues imported for { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
scan-note-cues-kept-local = library values kept for { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} whose cues, BPM, key or beat grid differ in { $library }
scan-note-unsupported-skipped = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} skipped: not a supported audio file
scan-warning-analysis-missing = { $count ->
    [one] { $count } analysis file
   *[other] { $count } analysis files
} not found on disk
scan-warning-artwork-missing = { $count ->
    [one] { $count } artwork file
   *[other] { $count } artwork files
} not found or copy failed
scan-warning-cover-missing = { $count ->
    [one] { $count } cover file
   *[other] { $count } cover files
} not found or copy failed
scan-warning-playlist-tracks-deleted = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in "{ $playlist }" no longer in the { $library } library
# $count: the list's tracks left out of the playlist, as their format can never go on a USB.
scan-warning-playlist-tracks-unplayable = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} in "{ $playlist }" left out: players don't play protected AAC and the app can't convert it

## playlist

# The status lines after creating and deleting a playlist. $name: the playlist's name.
playlist-created = Playlist created: { $name }
playlist-deleted = Playlist deleted: { $name }
# The same, for a playlist folder. $name: the folder's name.
playlist-folder-created = Folder created: { $name }
playlist-folder-deleted = Folder deleted: { $name }
# What the dialog asks before deleting a playlist folder. $name: the folder's name.
playlist-folder-delete-confirm = Delete the folder "{ $name }"?
# The same, for a folder that holds playlists or folders.
playlist-folder-delete-confirm-items = Delete the folder "{ $name }"?

    What it holds moves up one level. No playlist is deleted.

# The tooltips of a folder's arrow in the sidebar.
playlist-folder-collapse = Collapse
playlist-folder-expand = Expand

# What the dialog asks before deleting a playlist. $name: the playlist's name.
playlist-delete-confirm = Delete "{ $name }"?

    This removes the app playlist and its app playlist-track links.

# The same, for a playlist that was exported to a USB before.
playlist-delete-confirm-exported = Delete "{ $name }"?

    This removes the app playlist and its app playlist-track links.

    This playlist was exported before. It is easy to recreate by importing playlists from USB.

# The line under a playlist's title: its last export to a USB.
# $date: when, as 2026-04-07 12:00. $drive: the USB's name, or its folder.
# $count: the tracks exported.
playlist-export-last = Last exported { $date } to { $drive } ({ $count ->
    [one] { $count } track
   *[other] { $count } tracks
}).
# The same, for an export that recorded no USB.
playlist-export-last-no-drive = Last exported { $date } ({ $count ->
    [one] { $count } track
   *[other] { $count } tracks
}).
# The same, for an export that recorded no track count.
playlist-export-last-unknown-count = Last exported { $date } to { $drive } (unknown track count).
playlist-export-last-no-drive-unknown-count = Last exported { $date } (unknown track count).
# The line while a USB is selected: whether a playlist of this name is on it.
playlist-export-on-usb = On this USB.
playlist-export-not-on-usb = Not on this USB.
# The same, followed by the last export. $usb: one of the two lines above.
# $last: the last export, as "Last exported …".
playlist-export-usb-and-last = { $usb } { $last }

# The status line after adding tracks to a playlist.
# $count: the tracks added. $skipped: the tracks already in it. $name: the playlist's name.
playlist-tracks-added = Added { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} to { $name }
# The same line when some of the tracks were left out: they are in a format that can never go on a USB.
# $unplayable: the tracks left out.
playlist-tracks-added-unplayable = Added { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} to { $name }. Not added: { $unplayable ->
    [one] { $unplayable } track
   *[other] { $unplayable } tracks
} in protected AAC, which players don't play and the app can't convert

# The status line after removing tracks from a playlist.
# $count: the tracks removed. $name: the playlist's name.
playlist-tracks-removed = Removed { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} from { $name }

# The playlist page's button that analyzes its tracks that still need it, and its tooltip; the
# Export playlists page's button too. $count: how many tracks need analysis, each counted once.
playlist-analyze-missing = Analyze Missing Tracks ({ $count })
playlist-analyze-missing-tooltip = Add the missing waveform, BPM, key and first beat to this playlist's unanalyzed tracks; a BPM or key you edited or imported is kept
# The button's tooltip (it's hidden) when no track needs analysis.
playlist-analyze-missing-none-tooltip = No tracks in this playlist need analysis

# The tooltip on a playlist track's source icon: where its file is. $path: the file's path.
playlist-track-source-usb-not-connected = USB not connected: { $path }
playlist-track-source-on-usb = On USB: { $path }
playlist-track-source-local = In local library: { $path }

# The Add to… dialog's note beside a playlist that holds all of the selected tracks.
playlist-membership-all = Already in
# The same, for one holding some of them.
# $contained: the selected tracks it holds. $selected: how many tracks are selected.
playlist-membership-some = { $contained } of { $selected } in

# The tooltip on a playlist's sortable columns when exporting it can't change the order on the USB.
# $name: the playlist's name.
playlist-reorder-lock-tooltip = Won't reorder on USB — "{ $name }" already exists there, and additive export keeps its existing track order unchanged. New tracks are still added in your chosen order.

playlist-error-name-empty = playlist name must not be empty
# Status lines when a playlist action fails. $error: why it failed.
playlist-create-failed = Could not create playlist: { $error }
playlist-folder-error-name-empty = folder name must not be empty
playlist-folder-error-move-into-playlist = only a folder can hold other items
playlist-folder-error-move-into-itself = a folder can't go inside itself
playlist-folder-create-failed = Could not create the folder: { $error }
playlist-rename-failed = Rename failed: { $error }
playlist-order-failed = Save playlist order failed: { $error }
playlist-track-order-failed = Save track order failed: { $error }
# Why the update-from-file refuses a playlist that wasn't imported from one.
playlist-update-not-from-file = Only playlists imported from a file can be updated from a file
playlist-update-failed = Playlist update failed: { $error }
# The status line when the source file is gone or nothing in it can be imported.
playlist-update-file-failed = Could not update the playlist from its file: { $error }
# What updating a playlist from its file does, and the Update button's tooltip.
playlist-update-confirm = Update "{ $name }"?

    Its tracks and order are replaced with the file's. It keeps its name and place. Tracks whose files cannot be reached drop out.
playlist-update-tooltip-changed = The file changed since this playlist was imported.
playlist-update-tooltip-matches = The playlist matches its file.
playlist-update-tooltip-file-gone = The playlist's file was not found.
# The status line when the playlist wasn't deleted after all. $name: the playlist's name.
playlist-delete-failed = Delete failed: { $name }

## playlist-import

# The import dialog's note on a list imported before (one not imported yet: format-track-count).
# $count: its tracks. $name: the playlist importing it again updates.
playlist-import-note-updates = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} · updates "{ $name }"

# The status line after importing one list. $name: the playlist. $count: the tracks placed in it.
playlist-import-one-imported = Imported playlist { $name }: { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
# The same, when the import updated the playlist an earlier import made.
playlist-import-one-updated = Updated playlist { $name }: { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
# The status line after importing several lists.
# $imported: the lists imported. $count: the lists picked. $tracks: the tracks placed over all of them.
playlist-import-many = Imported { $imported } of { $count ->
    [one] { $count } playlist
   *[other] { $count } playlists
}: { $tracks ->
    [one] { $tracks } track
   *[other] { $tracks } tracks
}
# Added to an import's status line after " | ". $count: the list entries not placed.
playlist-import-skipped = { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} skipped (see event log)
# Added to an import's status line after " | ". $count: the lists that failed. $names: their names, comma-separated.
playlist-import-failed-lists = { $count } failed: { $names } (see event log)

# An imported list none of whose tracks could be added. $count: the tracks it lists. $playlist: its name.
playlist-import-error-nothing-imported = { $count ->
    [one] the only track in "{ $playlist }" could not be imported
   *[other] none of the { $count } tracks in "{ $playlist }" could be imported
}: files not found on this computer or not supported
# The status line when a library's lists can't be read. $library: rekordbox or Mixxx. $error: why.
playlist-import-list-failed = Could not read { $library } playlists: { $error }

# The Event Log entry for one list that could not be imported.
# $library: rekordbox or Mixxx. $playlist: the list's name. $error: why.
playlist-import-item-failed = { $library } playlist import: { $playlist }: { $error }
# The file dialog of the M3U import's "Choose playlist file…".
playlist-import-m3u-files-dialog-title = Choose playlist files
# Its filter: the M3U files.
playlist-import-m3u-filter = Playlists
# The folder dialog of the M3U import's "Choose folder of playlists…".
playlist-import-m3u-folder-dialog-title = Choose a folder of playlists
# Why a folder picked in "Choose folder of playlists…" imported nothing. $folder: its path.
playlist-import-m3u-folder-empty = no playlist files in { $folder } or three levels below it
# The Event Log entry for an M3U listing more entries than one import takes.
# $limit: the most entries taken.
playlist-import-m3u-capped = Only the first { $limit } entries were taken; the rest were left out
# The status line when no list could be imported. $library: rekordbox or Mixxx. $error: the first failure's reason.
playlist-import-one-failed = { $library } playlist import failed: { $error }
playlist-import-many-failed = Playlist import failed: { $error }

## selection-bar

# The tooltip of the selection bar's time when some selected tracks have no length yet.
# $count: how many of them.
selection-bar-duration-unknown = { $count ->
    [one] { $count } of the selected tracks has no length yet
   *[other] { $count } of the selected tracks have no length yet
}
# The same in the library, whose time counts only analyzed tracks. $count: the selected tracks not analyzed yet.
selection-bar-duration-unanalyzed = { $count ->
    [one] { $count } of the selected tracks is not analyzed yet
   *[other] { $count } of the selected tracks are not analyzed yet
}
# The selection bar's total length of the selected tracks.
# $duration: the length, as 1:02:03 or 3:45.
selection-bar-duration = · { $duration }
# The same, when some of them have no length yet (or aren't analyzed, in the library), so the total is at least this.
selection-bar-duration-at-least = · { $duration }+

## group-edit

# The status line when saving track details fails. $error: why it failed.
group-edit-save-failed = Could not save track details: { $error }

## track-detail

# The status line after saving genre, rating or release date of tracks.
# $count: the tracks saved.
track-detail-saved = Saved track details for { $count ->
    [one] { $count } track
   *[other] { $count } tracks
}
# The same, for tracks on the USB.
# $count: the tracks saved.
track-detail-saved-usb = Saved track details for { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} to USB

# The progress bar while the job runs.
track-detail-progress-checking-tracks = USB: Checking tracks
track-detail-progress-writing-pdb = USB: Writing PDB
track-detail-progress-writing-edb = USB: Writing eDB

# $min, $max: the earliest and latest year allowed.
track-detail-error-release-date = release date must be YYYY, YYYY-MM or YYYY-MM-DD, from { $min } to { $max }

## track-detail-cues

# The status line after saving a track's cues. $count: the cues saved.
track-detail-cues-saved = Saved { $count ->
    [one] { $count } cue
   *[other] { $count } cues
}
# The same, when the track's analysis cache couldn't be rewritten yet.
# $count: the cues saved.
track-detail-cues-saved-no-cache = Saved { $count ->
    [one] { $count } cue
   *[other] { $count } cues
} (analysis cache not updated yet)
# The same, for a track on the USB. $count: the cues saved.
track-detail-cues-saved-usb = Saved { $count ->
    [one] { $count } cue
   *[other] { $count } cues
} to USB

# The progress bar while the job runs.
track-detail-cues-progress-checking-track = USB: Checking track
track-detail-cues-progress-writing-analysis-files = USB: Writing analysis files
track-detail-cues-progress-updating-library-track = Updating library track

# Saving the cue editor. $path: the track's file on the USB.
track-detail-cues-error-not-in-usb-database = this track isn't in the USB's player database, so it can't be edited on the USB ({ $path }). Repair USB in Health & Diagnostics can add it.
# $path: the track's file on the USB. $database: "PDB" or "eDB".
usb-warning-track-missing-from-database = { $path } isn't in the USB's { $database }, so the edit was saved only to the other database. Repair USB in Health & Diagnostics adds it.
# $key: the key as typed.
track-detail-cues-error-unknown-key = unknown key: { $key }
# $max: the most cue points a track can have (8).
track-detail-cues-error-too-many = at most { $max } cue points are allowed
track-detail-cues-error-bpm-range = bpm must be greater than 0 and at most 999
# The status line when saving the cues fails. $error: why it failed.
track-detail-save-cues-failed = Could not save cues: { $error }

## playback

# Where a track plays from, in the status line below.
playback-source-library = Library
playback-source-usb = USB
# The status line while a track plays.
# $source: where it plays from (above). $track: "Artist - Title", or the title alone.
playback-playing = Playing from { $source }: { $track }

## track-table

# The BPM and key pills' tooltips: where the track's BPM or key came from, when not from this app's analysis.
track-table-source-user = Manually set
track-table-source-mixxx = From Mixxx
track-table-source-rekordbox = From rekordbox
# The same, for a BPM or key this app's analysis found. $analyzer: the analyzer's id, such as stratum-v4 or essentia.
track-table-source-analyzer = Analyzed with: { $analyzer }

# The FMT badge for a file with no extension.
track-table-format-unknown = Unknown
# Parts of the FMT badge's tooltip ("44.1 kHz · 16-bit").
# $khz: the sample rate in kHz. $bits: the bit depth. $kbps: the bitrate.
track-table-format-sample-rate = { NUMBER($khz) } kHz
# The Sample Rate cell, with the kHz unit in its column header.
track-table-format-sample-rate-value = { NUMBER($khz) }
track-table-format-bit-depth = { $bits }-bit
track-table-format-bitrate = { $kbps } kbps
# $lufs: the track's integrated loudness. $db: its sample peak, dBFS.
track-table-format-loudness = { NUMBER($lufs) } LUFS
track-table-format-peak = peak { NUMBER($db) } dBFS

## format-compat

# The FMT badge tooltip's warning when players may not play a library or USB file.
format-compat-unlisted = Unlisted format
format-compat-never-on-usb = Players don't play this format and the app can't convert it. Can't be added to playlists.
format-compat-converted-on-export = Players don't play this format. Export converts it to a format the USB allows.
format-compat-wav-extensible-autofix = Uses an extended WAV header (WAVE_FORMAT_EXTENSIBLE) that some CDJs reject. Will be automatically converted to standard PCM on export.
format-compat-wav-extensible-unsupported = Uses an extended WAV header with a non-standard subformat - cannot be safely converted and may not play on CDJ hardware.
format-compat-wave-extension = Uses the .wave extension, which CDJs don't recognise. Will be exported as .wav.
# $format: FLAC, ALAC, AIFF, WAV, MP3 or AAC.
format-compat-not-allowed-on-usb = { $format } is not allowed on this USB (USB audio formats)
format-compat-outside-wav = Outside WAV support (16/24-bit, 44.1/48/96 kHz)
format-compat-outside-mp3-sample-rate = Outside MP3 sample-rate support
format-compat-outside-mp3-bitrate = Outside MP3 bitrate support
format-compat-outside-aac = Outside AAC support (16-320 kbps, 16/22.05/24/32/44.1/48 kHz)
format-compat-outside-m4a = Outside AAC/ALAC support for .m4a
# $format: FLAC or AIFF.
format-compat-outside-lossless = Outside { $format } support (16/24-bit, 44.1/48/88.2/96 kHz)

## track-row

# A track row's title and artist when the file has none.
track-row-unknown-title = Unknown Title
track-row-unknown-artist = Unknown Artist
# The cue button's tooltip on a row that has cues, a beat grid set by hand, or both.
# $count: the track's cues.
track-row-edit-mark-cues = { $count ->
    [one] { $count } cue
   *[other] { $count } cues
}. Edit cue points & beat grid
track-row-edit-mark-grid = Beat grid set by hand. Edit cue points & beat grid
track-row-edit-mark-cues-grid = { $count ->
    [one] { $count } cue
   *[other] { $count } cues
}, beat grid set by hand. Edit cue points & beat grid

## ui-add-to

ui-add-to-apply = Add
ui-add-to-create = Create
ui-add-to-list-aria-label = Playlists
ui-add-to-new-name-aria-label = New playlist name
ui-add-to-new-name-placeholder = New playlist
ui-add-to-title = Add to playlists
# The dialog's title. $count: how many tracks are selected.
ui-add-to-title-count = { $count ->
    [one] Add { $count } track to playlists
   *[other] Add { $count } tracks to playlists
}
# The list when there are no playlists.
ui-add-to-empty = No playlists yet: create one below.

## ui-backups

ui-backups-delete-title = Delete Backup
ui-backups-intro = Each backup holds both of the USB's databases: legacy (PDB) and new (eDB).
ui-backups-load-failed = Failed to load backups
ui-backups-refresh = Refresh
ui-backups-restore = Restore
ui-backups-restore-title = Restore Backup

## ui-colour

# rekordbox's colours, for tracks and a USB's background.
ui-colour-pink = Pink
ui-colour-red = Red
ui-colour-orange = Orange
ui-colour-yellow = Yellow
ui-colour-green = Green
ui-colour-aqua = Aqua
ui-colour-blue = Blue
ui-colour-purple = Purple
ui-colour-none = No colour

## ui-common

# A remove action: a button, or the × on a chip or list row (its tooltip and aria-label).
ui-common-remove = Remove
# A delete action's button (a playlist, a backup).
ui-common-delete = Delete
# The × that closes a banner or the progress bar (its aria-label).
ui-common-dismiss = Dismiss
# A drag handle's tooltip and aria-label: playlists, track rows, the column editor's rows.
ui-common-drag-to-reorder = Drag to reorder
# A play button: a track row's, and the cue editor's while paused.
ui-common-play = Play
# A waveform's or cue's tooltip: clicking plays from that point.
ui-common-play-from-here-tooltip = Play from here
# Analyzes again: the selection bar's button and an analyzed track row's.
ui-common-reanalyze = Reanalyze
# Removes tracks from the open playlist: the selection bar's button, a row's button tooltip.
ui-common-remove-from-playlist = Remove from playlist
# The status line when analyzing fails. $error: the error's message.
ui-common-analyze-failed = Analyze failed: { $error }
# The status line when playback fails. $error: the error's message.
ui-common-playback-failed = Playback failed: { $error }
# An empty list's summary (Backups, Event Log).
ui-common-no-entries = No entries
# Imports playlists: the sidebar's button that opens the import dialog, and the dialog's button.
ui-common-import = Import
# Nothing is going on: the status line (at startup, once playback stops) and the progress bar.
ui-common-idle = Idle
# Opens the newer version's download page (update banner, Settings).
ui-common-update-download = Download
# Installs the newer version and restarts the app (update banner, Settings).
ui-common-update-restart = Update & restart
# A track's fields, as labels in the cue editor and the selection bar's Edit… dialog.
ui-common-genre = Genre
ui-common-release-date = Release date
ui-common-rating = Rating
ui-common-colour = Colour
# The pages' names, wherever a page is named: its title, the button or link that opens it.
ui-common-backups = Backups
ui-common-event-log = Event Log
ui-common-settings = Settings
ui-common-media-library = Media Library
ui-common-usb-playlists = USB Playlists
ui-common-usb = USB
# The language choice: Settings and the Quick Start dialog.
ui-common-language = Language
# Tracks are loading: the startup progress bar and a track table's placeholder.
ui-common-loading-tracks = Loading tracks...
ui-common-loading-playlists = Loading playlists...
ui-common-cancel = Cancel
# The confirm dialog's title and button when the asker names none.
ui-common-confirm = Confirm
ui-common-save = Save
ui-common-close = Close

## ui-convert

# Under the Convert… dialog's choices.
# $folder: the folder the converted files are saved in.
ui-convert-folder-hint = Saved in { $folder } (change it in Settings).
ui-convert-apply = Convert
ui-convert-format = Format
ui-convert-intro = Makes another file of each selected lossless, OGG or Opus track, for players that can't read FLAC, ALAC, OGG or Opus. It is still the same track: no new library row, and cues and edits stay on the track.
ui-convert-remove = Remove transcodes
ui-convert-remove-tooltip = Delete the selected tracks' transcode files
ui-convert-title = Convert tracks
# The dialog's title. $count: how many tracks are selected.
ui-convert-title-count = { $count ->
    [one] Convert { $count } track
   *[other] Convert { $count } tracks
}

## ui-cover-img

ui-cover-img-alt = cover

## ui-drive-name

# The name dialog, when the connected drive carries a name another drive here already has.
# $name: the name it carries.
ui-drive-name-conflict = This drive carries the name “{ $name }”, but it isn't the drive this computer knows by that name — most likely it's a copy of it. Give this one a name of its own so the two don't share backups.
ui-drive-name-input-placeholder = e.g. Club Stick
ui-drive-name-intro = Give this USB a name so backups and local caching can reliably follow it, even on a different computer. If this is a real USB drive with a volume label, it's pre-filled below — edit it or replace it with your own. Each drive needs its own name, even when several have the same volume label.
ui-drive-name-rename-note = The drive's backups and local cache stay with it under the new name.
ui-drive-name-skip = Not now
ui-drive-name-title-name = Name This Drive
ui-drive-name-title-rename = Rename This Drive

## ui-event-log

ui-event-log-clear = Clear
ui-event-log-coalesced-occurrences-tooltip = Coalesced occurrences
ui-event-log-level = Level
ui-event-log-level-filter-all = All
ui-event-log-level-filter-error = Error
ui-event-log-level-filter-info = Info
ui-event-log-level-filter-warn = Warn
# An Event Log row's level.
ui-event-log-row-level-error = error
ui-event-log-row-level-info = info
ui-event-log-row-level-warn = warn
ui-event-log-open-file = Open log file
ui-event-log-open-file-tooltip = Open this session's full log in a text viewer -- the list here keeps only the newest entries
ui-event-log-source = Source
# The header Event Log button's label with errors logged while it was closed.
# $count: how many.
ui-event-log-button-new-errors = { $count ->
    [one] Event Log, { $count } new error
   *[other] Event Log, { $count } new errors
}
# The same, when a USB report links to details in the log.
ui-event-log-button-linked-details = Event Log, has details for the USB report
# The same button while the Event Log is open: it goes back to the page the log was opened from.
ui-event-log-button-back = Back to the previous page
# The count above the list. $count: the entries shown.
ui-event-log-summary-count = { $count ->
    [one] { $count } event
   *[other] { $count } events
}
# The same, when some entries repeat. $count: the entries shown.
# $occurrences: how many times they happened in all.
ui-event-log-summary-count-repeats = { $count ->
    [one] { $count } event ({ $occurrences } occurrences)
   *[other] { $count } events ({ $occurrences } occurrences)
}
# An entry's code when it has none, shown in brackets.
ui-event-log-unknown-code = unknown
# The list when no entry matches the filters.
ui-event-log-empty = No events
# The status line when the log file can't be opened. $error: the error's message.
ui-event-log-open-file-failed = Could not open the log file: { $error }

## ui-export-playlists

# The Export playlists page: several playlists to the USB as one export.
ui-export-playlists-title = Export playlists to USB
# The title with the USB's name. $name: the USB's name.
ui-export-playlists-title-usb = Export playlists to { $name }
ui-export-playlists-select-all = Select all playlists
ui-export-playlists-select-changed = New and changed
ui-export-playlists-select-changed-tooltip = Select only the playlists the USB doesn't have yet or whose tracks differ from the USB's
ui-export-playlists-table-aria-label = Playlists to export
# The column editor's intro on this page: this table has its own layout, unlike the track lists.
ui-export-playlists-columns-intro = Tick the columns to show and drag them into order. This table has its own layout.
# The table's column headings. The compressed labels are shown; the tooltips
# carry the full wording.
ui-export-playlists-col-name = Playlist
ui-export-playlists-col-tracks = Tracks
ui-export-playlists-col-tracks-tooltip = Number of tracks in the playlist
ui-export-playlists-col-size = Size
ui-export-playlists-col-copy = Copy
ui-export-playlists-col-copy-tooltip = What exporting would copy to the USB
ui-export-playlists-col-status = USB state
ui-export-playlists-col-status-tooltip = Playlist's state on the connected USB
ui-export-playlists-col-last-exported = Last
ui-export-playlists-col-last-exported-tooltip = When the playlist was last exported
ui-export-playlists-section-app = App playlist
ui-export-playlists-section-rekordbox = rekordbox
ui-export-playlists-section-mixxx = Mixxx
ui-export-playlists-section-compare-rekordbox = In rekordbox
ui-export-playlists-section-compare-mixxx = In Mixxx
ui-export-playlists-section-compare-rekordbox-tooltip = The rekordbox playlist matching each app playlist, to compare them. These columns aren't exported
ui-export-playlists-section-compare-mixxx-tooltip = The Mixxx playlist matching each app playlist, to compare them. These columns aren't exported
ui-export-playlists-group-compare-rekordbox = In rekordbox (compared with the app playlist)
ui-export-playlists-group-compare-mixxx = In Mixxx (compared with the app playlist)
# The Export playlists page's source switch (App | rekordbox | Mixxx), for screen readers.
ui-export-playlists-source = Export from
ui-export-playlists-source-app-tooltip = Export the app's playlists
ui-export-playlists-source-rekordbox-tooltip = Export rekordbox's playlists straight from its library, with rekordbox's analysis, cues and artwork, without importing them
ui-export-playlists-source-mixxx-tooltip = Export Mixxx's playlists and crates without importing them. Tracks the app hasn't analyzed are analyzed during the export
ui-export-playlists-col-state = State
# The external track-count columns' tooltips. $library: the external library's name;
# $playlist: its playlist's name; $count: its track count.
ui-export-playlists-count-source-tooltip = Imported from this { $library } playlist: { $playlist } ({ $count } tracks)
ui-export-playlists-count-same-name-tooltip = Same name as this { $library } playlist: { $playlist } ({ $count } tracks)
# The external playlist length columns' tooltips. $library: the external library's name;
# $playlist: its playlist's name; $duration: its total length.
ui-export-playlists-length-source-tooltip = Imported from this { $library } playlist: { $playlist } ({ $duration })
ui-export-playlists-length-same-name-tooltip = Same name as this { $library } playlist: { $playlist } ({ $duration })
ui-export-playlists-count-none-tooltip = No matching { $library } playlist
ui-export-playlists-count-unavailable-tooltip = { $library } library not found
ui-export-playlists-empty = No playlists to export. Connect a USB and make a playlist first.
# How many are chosen. $count: the chosen playlists. $total: those that can be chosen.
ui-export-playlists-count = { $count } of { $total } selected
ui-export-playlists-force-order = Use the app's playlist order
# Beside the playlist-order tick: why it's off, and what it does.
ui-export-playlists-force-order-needs-all = Select all playlists to use it
ui-export-playlists-force-order-hint = The playlists go on top of the USB's list in this order. Without it, playlists already on the USB keep their place and new ones go on top.
ui-export-playlists-force-track-order = Use the app's track order in playlists already on the USB
ui-export-playlists-purge = Purge: leave only these playlists on the USB
ui-export-playlists-purge-hint = Everything that isn't in these playlists is deleted, play history included, and the USB is rebuilt with just them. Its settings are kept.
# The confirmation dialog before a purge export (its text: export-purge-confirm).
ui-export-playlists-purge-confirm-title = Purge the USB?
ui-export-playlists-purge-confirm = Purge and export
# The export button. $count: the chosen playlists.
ui-export-playlists-run = { $count ->
    [one] Export { $count } playlist
   *[other] Export { $count } playlists
}
# The export button with the USB's name. $count: the chosen playlists. $name: the USB's name.
ui-export-playlists-run-usb = { $count ->
    [one] Export { $count } playlist to { $name }
   *[other] Export { $count } playlists to { $name }
}
# The export button with Purge ticked. $count: the chosen playlists.
ui-export-playlists-run-purge = { $count ->
    [one] Purge and export { $count } playlist
   *[other] Purge and export { $count } playlists
}
# The same with the USB's name. $count: the chosen playlists. $name: the USB's name.
ui-export-playlists-run-purge-usb = { $count ->
    [one] Purge and export { $count } playlist to { $name }
   *[other] Purge and export { $count } playlists to { $name }
}
# The status line when the page can't be loaded. $error: why.
ui-export-playlists-load-failed = Could not load the playlists to export: { $error }

## ui-group-edit

ui-group-edit-apply = Apply
ui-group-edit-intro = Only the fields you change are written; the rest stay as they are on each track. An empty field clears it.
# A field's placeholder, or beside the rating, when the selected tracks differ.
ui-group-edit-mixed = Mixed
ui-group-edit-release-date-tooltip = YYYY-MM-DD, or just YYYY-MM or YYYY: export completes a month or year
# The release date field's placeholder when the selected tracks share no date.
ui-group-edit-release-date-placeholder = YYYY-MM-DD
ui-group-edit-title = Edit tracks
# The dialog's title. $count: how many tracks are selected.
ui-group-edit-title-count = { $count ->
    [one] Edit { $count } track
   *[other] Edit { $count } tracks
}
# The status line while a USB save waits for another USB job.
ui-group-edit-waiting-for-usb-job = Waiting for the running USB job to finish before saving...

## ui-header

# The header's drive badge, when a drive is connected but has no name yet.
ui-header-usb-name-badge-unnamed = Unnamed
# The header's drive badge, when no drive is connected.
ui-header-usb-name-badge-not-connected = Not connected
ui-header-usb-name-badge-name-tooltip = Name this drive
ui-header-usb-name-badge-rename-tooltip = Rename this drive

ui-header-badge-none = No active playlist
ui-header-help = Help
ui-header-playlist-badge = Playlist
# The Settings button's label when an update is available.
ui-header-settings-update-available = Settings (update available)
ui-header-update-banner-view-release = view release

## ui-help

ui-help-aria-label = Quick Start Help
ui-help-close-aria-label = Close help
ui-help-donate-heading = Support DJ USB Tkit
ui-help-donate-open = Open support page
ui-help-donate-text = Support options are maintained on chiph.art so payment links can stay current.
ui-help-step-analyze = Analyze:
ui-help-step-analyze-text = Click "Analyze Library" to check your folders for changes and analyze their tracks.
ui-help-step-export = Export:
ui-help-step-export-text = Open your playlist and click "Export to USB" to write it to your drive.
ui-help-step-folders = Add folders:
ui-help-step-folders-text = Click "+ Add Folder" in Library to add your music directories.
ui-help-step-playlist = Create playlist:
ui-help-step-playlist-text = Click "+ New" in the sidebar to create a playlist, then add tracks from Library or USB.
ui-help-step-usb = Connect USB:
ui-help-step-usb-text = Go to USB and select your External library USB drive.
ui-help-title = Quick Start

## ui-job

ui-job-cancel-analysis = Cancel analysis
ui-job-cancel-transcode-aria-label = Cancel converting
ui-job-cancel-transcode-title = Cancel converting (finished files are kept)
# The progress bar's text while a job runs with no step of its own.
ui-job-working = Working...
# After the elapsed time while analysis is paused.
ui-job-paused = paused
# A backend job's progress bar when it finished or failed without a message.
ui-job-done = Done
ui-job-failed = Failed
# The analysis pause button's label while paused.
ui-job-resume-analysis = Resume analysis
ui-job-pause-analysis = Pause analysis
ui-job-progress = Progress
ui-job-progress-aria-label = Operation progress

## ui-library

ui-library-add-source = + Add Folder
ui-library-analyze-library = Analyze Library
ui-library-filter-source-aria-label = Filter source
ui-library-folders = Folders
ui-library-import-from-mixxx = Import from Mixxx
ui-library-import-from-rekordbox = Import from rekordbox
ui-library-libraries = Libraries
ui-library-search-placeholder = Search title, artist, album, genre, year
ui-library-source-filter-indicator = Filtered
ui-library-sources = Sources
ui-library-toggle-mixxx-library-aria-label = Toggle Mixxx library
ui-library-toggle-rekordbox-library-aria-label = Toggle rekordbox library
# The tooltip of an imported library's chip before its tracks are imported.
ui-library-chip-not-imported-rekordbox-tooltip = Not imported yet: click ↻ to import from rekordbox
ui-library-chip-not-imported-mixxx-tooltip = Not imported yet: click ↻ to import from Mixxx
# A source folder chip whose folder is gone: the chip's tooltip, its switch's label,
# and its name's tooltip. $path: the folder.
ui-library-folder-missing-tooltip = Source folder missing. Click to relocate.
ui-library-folder-missing-aria-label = Source folder missing
ui-library-folder-missing-path-tooltip = Folder missing. Click to relocate: { $path }
# The status line while picking a source folder's new place. $path: the folder that's missing.
ui-library-relocate-starting = Relocate source folder: { $path }
# The library before any source is set up: its heading and buttons.
ui-library-empty-heading = Add a music folder to get started
ui-library-empty-add-folder = Add Folder
ui-library-empty-import-rekordbox = rekordbox library
ui-library-empty-import-mixxx = Mixxx library
# The progress bar while adding source folders: running, done, failed, then its steps.
ui-library-add-folders-progress = Loading media library...
ui-library-add-folders-progress-done = Loading media library done
ui-library-add-folders-progress-failed = Loading media library failed
ui-library-add-folders-indexing = Indexing new files...
ui-library-add-folders-building = Building track list...
ui-library-add-folders-refreshing = Refreshing playlist views...
# Asked before removing a source folder: the dialog's title, its text and its button.
# $path: the folder.
ui-library-remove-folder-title = Remove Source Folder
ui-library-remove-folder-confirm = Remove source folder?

    { $path }

    All tracks from this folder will be removed from the library. Tracks that are in a local playlist will also be removed from those playlists. Tracks that are also inside another source folder, that have an identical copy elsewhere in the library, that your rekordbox or Mixxx library holds, or that an imported M3U playlist lists stay in the library.

    Adding the folder again within a month brings its unchanged tracks back with their analysis, cues and playlist places.

# Importing the tracks of rekordbox's desktop library (master.db) or of Mixxx's library:
# the status line and the progress bar while it runs, and the status line when it fails.
# $error: the backend's message.
ui-library-import-rekordbox-starting = Importing from desktop library...
ui-library-import-rekordbox-failed = Desktop library import failed: { $error }
ui-library-import-mixxx-starting = Importing from Mixxx library...
ui-library-import-mixxx-failed = Mixxx library import failed: { $error }

## ui-playlist

ui-playlist-analyze-missing = Analyze Missing Tracks
ui-playlist-delete-playlist = Delete playlist
ui-playlist-export = Export to USB
ui-playlist-export-space-tooltip = The size to copy includes the tracks' analysis files and artwork, so it can be larger than the audio size in the title
ui-playlist-export-status = Not exported yet.
ui-playlist-format-warning-tooltip = Follows the USB's Audio formats (USB view). Only lossless, OGG and Opus tracks can be converted
ui-playlist-name-placeholder = Playlist name...
ui-playlist-rename-aria-label = Rename playlist
ui-playlist-rename-tooltip = Rename playlist (or double-click the name)
ui-playlist-search-placeholder = Search playlist tracks
ui-playlist-title = Playlist
# The tooltip of the active playlist (the one tracks are added to) in the sidebar.
ui-playlist-active-tooltip = Active playlist
# The status line when there's no active playlist to add tracks to.
ui-playlist-none-active = Create and activate a playlist first
# After the title, for a playlist imported from another library. $library: rekordbox or Mixxx.
ui-playlist-imported-from = · Imported from { $library }
# Status lines when an action fails. $error: the backend's message.
ui-playlist-export-failed = Export failed: { $error }
# Stands in for $error above when the failure has no message.
ui-playlist-export-failed-unknown = unknown error
ui-playlist-track-order-still-loading = Track order not saved: the list was still loading. Try again.
# Creating a playlist: the status line without a name, then the progress bar (running, done,
# failed) and its steps.
ui-playlist-name-required = Playlist name is required
ui-playlist-create-progress = Creating playlist...
ui-playlist-create-progress-done = Creating playlist done
ui-playlist-create-progress-failed = Creating playlist failed
ui-playlist-create-saving = Saving playlist...
# Asked before deleting a playlist: the dialog's title and its button.
ui-playlist-delete-title = Delete App Playlist
# The Update playlist button (playlist header): its label, its aria label, the
# confirm dialog's title and button, and the progress bar's texts.
ui-playlist-update-from-file = Update playlist
ui-playlist-update-aria-label = Update playlist from its M3U file
ui-playlist-update-title = Update Playlist
ui-playlist-update-confirm-label = Update
ui-playlist-update-progress = Updating playlist...
ui-playlist-update-progress-done = Updating playlist done
ui-playlist-update-progress-failed = Updating playlist failed
ui-playlist-update-starting = Reading the playlist file...
# Adding tracks to a playlist: the progress bar (done, failed; while running, ui-playlist-add-adding)
# and its steps, and the status line when none of the tracks could be found or none is ticked.
ui-playlist-add-progress-done = Adding tracks done
ui-playlist-add-progress-failed = Adding tracks failed
ui-playlist-add-resolving = Resolving tracks...
ui-playlist-add-adding = Adding tracks...
ui-playlist-add-refreshing = Refreshing playlist...
ui-playlist-add-none-resolved = No imported track IDs found to add
ui-playlist-add-select-first = Select at least one track to add
# An empty playlist: its heading and the buttons that lead to tracks to add.
ui-playlist-empty-heading = Browse Library or USB to add tracks

## import-conflicts

# After a rekordbox / Mixxx import: tracks whose values differ from the
# library's were kept as they are, and the user picks a side. $library:
# rekordbox or Mixxx.
import-conflicts-title = Different track data in { $library }
# $library: rekordbox or Mixxx. $count: tracks that differ.
import-conflicts-message = { $library } has different cues, BPM, key or beat grid for { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} than your library.
# The button that replaces the tracks' values. $library: rekordbox or Mixxx.
import-conflicts-use = Use { $library }'s
# What differs, listed after each track's name.
import-conflicts-field-cues = cues
import-conflicts-field-bpm = BPM
import-conflicts-field-key = key
import-conflicts-field-grid = beat grid
# The status line after "Use …". $count: tracks replaced. $library: rekordbox or Mixxx.
import-conflicts-applied = Took the cues, BPM, key and beat grid of { $count ->
    [one] { $count } track
   *[other] { $count } tracks
} from { $library }
# The button that keeps the library's values.
ui-import-conflicts-keep = Keep library's
ui-import-conflicts-list-aria-label = Tracks that differ

## ui-playlist-import

ui-playlist-import-intro = Each is imported as a new playlist. Tracks not yet in the library are imported with it. M3U playlist files work without a library.
# The import button with more than one list ticked. $count: how many.
ui-playlist-import-ok-count = { $count ->
    [one] Import { $count }
   *[other] Import { $count }
}
# A library's list of playlists. $library: rekordbox or Mixxx.
ui-playlist-import-column-aria-label = { $library } lists
ui-playlist-import-title = Import Playlists
# The dialog's other source: M3U files, with no library involved.
ui-playlist-import-m3u-heading = Or import M3U playlist files
ui-playlist-import-m3u-files = Choose playlist files…
ui-playlist-import-m3u-folder = Choose folder of playlists…
# The dialog's groups of lists in each library's column.
ui-playlist-import-group-playlists = Playlists
ui-playlist-import-group-crates = Crates
ui-playlist-import-group-history = History
# The tick box on a group heading that ticks every list in that group. $group: Playlists, Crates or History.
ui-playlist-import-group-select-all = Select all { $group }
# The status line when no library has a list with tracks.
ui-playlist-import-none-found = No playlists with tracks found
# The progress bar while importing one list (running, done, failed), then its first step.
# $library: rekordbox or Mixxx. $name: the list's name.
ui-playlist-import-one-progress = Importing { $library } playlist...
ui-playlist-import-one-progress-done = Importing { $library } playlist done
ui-playlist-import-one-progress-failed = Importing { $library } playlist failed
ui-playlist-import-one-starting = Importing { $name }...
# The M3U rows' progress: the files (or the folder's) are read first.
ui-playlist-import-m3u-progress = Importing playlists...
ui-playlist-import-m3u-progress-done = Importing playlists done
ui-playlist-import-m3u-progress-failed = Importing playlists failed
ui-playlist-import-m3u-starting = Reading the picked playlists...
# The same for several lists. $count: how many.
ui-playlist-import-many-progress = { $count ->
    [one] Importing { $count } playlist...
   *[other] Importing { $count } playlists...
}
ui-playlist-import-many-progress-done = { $count ->
    [one] Importing { $count } playlist done
   *[other] Importing { $count } playlists done
}
ui-playlist-import-many-progress-failed = { $count ->
    [one] Importing { $count } playlist failed
   *[other] Importing { $count } playlists failed
}
ui-playlist-import-many-starting = Importing playlists...

## ui-playback

# The status line while playback is paused.
ui-playback-paused = Paused
# The status line when the track to play is in neither the library nor the selected USB.
ui-playback-not-found = Cannot play: track not found in Library or selected USB.
# The status line when playback fails and the player gave no message.
ui-playback-failed-no-message = Playback failed

## ui-startup

# The status line when the app couldn't start. $error: why.
ui-startup-init-failed = Initialization failed: { $error }
# The progress bar while the first lists load: running, done, failed, then its steps.
ui-startup-progress = Initializing...
ui-startup-progress-done = Initializing done
ui-startup-progress-failed = Initializing failed

## ui-update

# The settings update line after the in-app install failed. $version: the version it tried.
ui-update-install-failed = Couldn't install version { $version }.

## ui-rating

ui-rating-1-star-aria-label = 1 star
ui-rating-2-stars-aria-label = 2 stars
ui-rating-3-stars-aria-label = 3 stars
ui-rating-4-stars-aria-label = 4 stars
ui-rating-5-stars-aria-label = 5 stars
ui-rating-tooltip = Click a star to rate; click the same star again to clear

## ui-selection-bar

# The selection bar's count of ticked tracks, on every track list.
# $count: how many tracks are ticked.
ui-selection-bar-count = { $count ->
    [one] { $count } selected
   *[other] { $count } selected
}

ui-selection-bar-add-to = Add to…
ui-selection-bar-add-to-target = Add to
ui-selection-bar-add-to-tooltip = Pick one or more playlists to add the selected tracks to
# The tooltip of "+ Add to" the active playlist. $playlist: its name.
ui-selection-bar-add-tooltip = Add the selected tracks to { $playlist }
# Selecting every track of the list: the progress bar (running, done, failed) and its step.
ui-selection-bar-select-all-progress = Selecting all matching tracks...
ui-selection-bar-select-all-progress-done = Selecting all matching tracks done
ui-selection-bar-select-all-progress-failed = Selecting all matching tracks failed
ui-selection-bar-enumerating = Enumerating tracks...
ui-selection-bar-clear-selection = Clear selection
ui-selection-bar-convert = Convert…
ui-selection-bar-convert-tooltip = Make AIFF, WAV or MP3 files of the selected lossless, OGG and Opus tracks for players that can't read FLAC, ALAC, OGG or Opus, or remove them
ui-selection-bar-count-none = 0 selected
ui-selection-bar-edit-details = Edit details…
ui-selection-bar-edit-short = Edit…
ui-selection-bar-edit-tooltip = Edit genre, release date, rating and colour of the selected tracks
ui-selection-bar-hint-library = Select tracks to add, reanalyze, convert or edit them
ui-selection-bar-hint-playlist = Select tracks to add, remove, reanalyze, convert or edit them
ui-selection-bar-hint-usb = Select tracks to add to a playlist or edit them
ui-selection-bar-reanalyze-tooltip = Reset waveform, BPM, key and first beat of the selected tracks to a fresh analysis, replacing imported or edited values (cues are kept)
ui-selection-bar-remove-tooltip = Remove the selected tracks from this playlist (they stay in the library)

## ui-settings

ui-settings-accent-pick = Pick the accent color
ui-settings-accent-reset = Reset
ui-settings-analysis = Analysis
ui-settings-analysis-engine-stratum = Stratum (built-in)
ui-settings-background-tint = Background tint
ui-settings-backup-before-export = Back up PDB and eDB before export
ui-settings-backup-before-export-hint = Before each export, copies the PDB and eDB into a timestamped backups folder alongside the originals.
ui-settings-backups-to-keep = Backups to keep per file
ui-settings-backups-to-keep-hint = The newest backup always stays on the USB; older ones are archived on this computer up to this count, then pruned.
ui-settings-bpm-engine = BPM engine
ui-settings-bpm-range = BPM range
ui-settings-close-aria-label = Close settings
ui-settings-corners = Corners
ui-settings-corners-rounded = Rounded
ui-settings-corners-square = Square
ui-settings-corners-subtle = Slightly rounded
ui-settings-essentia-download = Download ~5 MB
# The Essentia row's status.
ui-settings-essentia-ready = ✓ Essentia ready
ui-settings-essentia-downloading = Downloading...
ui-settings-essentia-not-installed = Essentia files not installed
# $error: why the download failed.
ui-settings-essentia-download-failed = Download failed: { $error }
# The progress bar while Essentia downloads.
ui-settings-essentia-downloading-progress = Downloading Essentia...
# Status lines after installing or removing Essentia.
ui-settings-essentia-installed = Essentia installed
ui-settings-essentia-removed = Essentia removed
# Status lines after the export checkboxes change.
ui-settings-export-backup-enabled = Export backup: enabled
ui-settings-export-backup-disabled = Export backup: disabled
# Status lines after a setting changes. $value: the backups kept. $range: the BPM range, such as 70-180.
ui-settings-backup-retention-saved = Backups to keep per file: { $value }
ui-settings-bpm-range-saved = Analysis BPM range: { $range }
# $notation: ui-settings-key-notation-camelot or -classic.
ui-settings-key-notation-saved = Key notation: { $notation }
ui-settings-key-notation-failed = Could not save key notation
# $engine: ui-settings-analysis-engine-stratum, or Essentia. The -changed ones are the Event Log entries.
ui-settings-bpm-engine-saved = BPM engine: { $engine }
ui-settings-bpm-engine-changed = BPM engine changed to { $engine }
ui-settings-key-engine-saved = Key engine: { $engine }
ui-settings-key-engine-changed = Key engine changed to { $engine }
# The app's version in the settings header. $version: the version.
ui-settings-version = Version { $version }
# Stands in for $version above outside the desktop app.
ui-settings-version-not-set = Not set
ui-settings-export = Export
ui-settings-general = General
ui-settings-get-node-js = Get Node.js
ui-settings-key-engine = Key engine
ui-settings-key-notation = Key notation
ui-settings-key-notation-camelot = Camelot (8A)
ui-settings-key-notation-classic = Classic (Am)
ui-settings-node-js-missing = Node.js not found —
ui-settings-sync-mode = Sync Mode
ui-settings-sync-mode-additive = Additive playlist update
ui-settings-sync-mode-additive-hint = Adds missing tracks to same-name USB playlists, but keeps existing USB tracks.
ui-settings-sync-mode-mirror = Mirror playlist (exact match)
ui-settings-sync-mode-mirror-hint = Same-name playlists on USB are rewritten to exactly match this app playlist (old tracks removed).
ui-settings-theme = Theme
ui-settings-theme-auto = Auto
ui-settings-theme-dark = Dark
ui-settings-theme-light = Light
ui-settings-transcode-folder-change = Change…
ui-settings-transcode-folder-default-tag = Default folder
ui-settings-transcode-folder-hint = Where Convert… saves the AIFF, WAV and MP3 files it makes. Keep it outside your music folders, so other music apps don't list the files twice. A new folder only applies to new files.
ui-settings-transcode-folder-reset = Use default
ui-settings-transcodes = Transcodes
ui-settings-update-check = Check for updates
ui-settings-update-release-link = What's new ↗

## ui-sidebar

ui-sidebar-collapse = Collapse sidebar
ui-sidebar-donate = Donate
ui-sidebar-donate-tooltip = Please consider donating
ui-sidebar-export-playlists = Export playlists…
ui-sidebar-export-playlists-tooltip = Export several playlists to the USB at once
ui-sidebar-expand = Expand sidebar
ui-sidebar-folder-delete = Delete folder
ui-sidebar-folder-delete-title = Delete Folder
ui-sidebar-folder-name-placeholder = Folder name
ui-sidebar-folder-new-playlist = New playlist in this folder
ui-sidebar-folder-rename = Rename folder
ui-sidebar-history = History
ui-sidebar-import-playlist-aria-label = Import playlists
ui-sidebar-import-playlist-tooltip = Import playlists from rekordbox, Mixxx or an M3U file
ui-sidebar-library = Library
ui-sidebar-manage = Manage
ui-sidebar-nav-aria-label = App sections
ui-sidebar-new-folder = New folder, inside the selected folder
ui-sidebar-new-playlist = New playlist, inside the selected folder
ui-sidebar-player-menu = Player Menu
ui-sidebar-playlists = Playlists
ui-sidebar-resizer-tooltip = Drag to resize · double-click to reset
ui-sidebar-website = Website

## ui-track-detail

ui-track-detail-add-cue = + Hot cue
ui-track-detail-add-memory-cue-aria-label = Add a memory cue
ui-track-detail-add-memory-cue-tooltip = Add a memory cue at the playhead (M)
ui-track-detail-beat-grid = Beat grid
ui-track-detail-bpm = BPM
ui-track-detail-bpm-double-tooltip = Double the BPM (analysis caught half tempo)
ui-track-detail-bpm-half-tooltip = Halve the BPM (analysis caught double tempo)
ui-track-detail-bpm-minus-tooltip = -0.01 BPM
# The BPM field of a track whose beat grid changes tempo within it: the field
# holds the average, this says what the grid runs at. $min, $max: its lowest and
# highest BPM.
ui-track-detail-bpm-range = Beat grid { $min }-{ $max } BPM: the tempo changes, the BPM above is the average
ui-track-detail-bpm-plus-tooltip = +0.01 BPM
ui-track-detail-close-aria-label = Close
ui-track-detail-cues = Cues
ui-track-detail-delete-cue-aria-label = Delete cue
ui-track-detail-delete-memory-cue-aria-label = Delete memory cue
ui-track-detail-first-beat = First beat
ui-track-detail-first-beat-at-playhead-aria-label = Set the first beat at the playhead
ui-track-detail-first-beat-at-playhead-tooltip = Set the first beat at the playhead (B)
ui-track-detail-first-beat-minus-tooltip = Back one beat
ui-track-detail-first-beat-plus-tooltip = Forward one beat
ui-track-detail-follow-grid-aria-label = Cues follow grid
ui-track-detail-follow-grid-tooltip = Cues follow grid: changing BPM or the first beat moves every cue so it stays on its beat. Off, cues keep their place in the audio, as in rekordbox
ui-track-detail-genre-tooltip = Genre: type one or pick one the library already has
ui-track-detail-grid-level-tooltip = How strongly the beat grid shows over the waveform
ui-track-detail-jump = Jump
ui-track-detail-jump-1-bar = 1 bar
ui-track-detail-jump-2-bars = 2 bars
ui-track-detail-jump-4-bars = 4 bars
ui-track-detail-jump-8-bars = 8 bars
ui-track-detail-jump-16-bars = 16 bars
ui-track-detail-jump-32-bars = 32 bars
ui-track-detail-jump-amount-aria-label = Jump amount
ui-track-detail-jump-start = Jump to the start (Home)
ui-track-detail-jump-back = Jump back (Alt+←)
ui-track-detail-jump-forward = Jump forward (Alt+→)
ui-track-detail-jump-end = Jump to the end (End)
ui-track-detail-key = Key
ui-track-detail-key-minus-tooltip = Previous key
ui-track-detail-key-plus-tooltip = Next key
ui-track-detail-memory-cue-badge = memory cue
ui-track-detail-memory-cue-colour-aria-label = Memory cue colour
ui-track-detail-memory-cue-only-tooltip = Memory cue only (no hot cue)
ui-track-detail-memory-cues = Memory cues:
ui-track-detail-metronome-aria-label = Metronome
ui-track-detail-metronome-mix = Mix
ui-track-detail-metronome-mix-tooltip = Metronome mix: left favours the music, right the clicks; in the middle both play at full level
ui-track-detail-metronome-tooltip = Metronome: click on every beat while playing, to hear whether the grid lines up (T)
ui-track-detail-ms = ms
ui-track-detail-name-placeholder = Name
ui-track-detail-next-memory-cue = Next memory cue
ui-track-detail-overview-aria-label = Whole track: click or drag to move the view
ui-track-detail-play-from-cue-aria-label = Play from this cue
ui-track-detail-play-from-memory-cue-aria-label = Play from this memory cue
ui-track-detail-playback-start = Playback start
ui-track-detail-previous-memory-cue = Previous memory cue
ui-track-detail-quantize = Q
ui-track-detail-quantize-tooltip = Quantize: new and dragged cues snap to the nearest beat (hold Shift to place freely). With Q off, a cue added while the track plays still snaps (Q)
ui-track-detail-redo = Redo
ui-track-detail-redo-tooltip = Redo (Ctrl+Shift+Z or Ctrl+Y)
ui-track-detail-release-date-tooltip = Release date: YYYY-MM-DD, or just YYYY-MM or YYYY (export completes a month or year); empty for none
ui-track-detail-reveal-aria-label = Show in folder
ui-track-detail-shortcuts-tooltip = Keyboard shortcuts and gestures
ui-track-detail-shortcuts-button = Shortcuts
ui-track-detail-shortcuts-title = Cue editor shortcuts
ui-track-detail-shortcuts-group-waveform = Waveform and gestures
ui-track-detail-shortcuts-group-playback = Playback
ui-track-detail-shortcuts-group-editing = Editing
ui-track-detail-shortcuts-waveform-click = Click: move the playhead there
ui-track-detail-shortcuts-waveform-drag = Drag the playhead or waveform: scrub the track
ui-track-detail-shortcuts-waveform-double-click = Double-click: add a cue there
ui-track-detail-shortcuts-waveform-scroll = Scroll: zoom
ui-track-detail-shortcuts-overview-drag = Drag the overview strip: jump
ui-track-detail-shortcuts-cue-marker-drag = Drag a cue marker: move the cue (Shift: free)
ui-track-detail-shortcuts-cue-marker-click = Click a cue marker: play from the cue
ui-track-detail-shortcuts-add-cue = Add a hot cue at the playhead (Shift: free)
ui-track-detail-shortcuts-add-memory-cue = Add a memory cue at the playhead (Shift: free)
ui-track-detail-shortcuts-play-hot-cue-number = Play hot cue 1–8
ui-track-detail-shortcuts-play-hot-cue-pad = Play hot cue F1–F8 (empty pad: add a cue)
ui-track-detail-shortcuts-nudge-cue = Move the selected cue one beat
ui-track-detail-shortcuts-nudge-cue-fine = Move the selected cue 10 ms
ui-track-detail-shortcuts-delete-cue = Delete the selected cue
ui-track-detail-shortcuts-play-pause = Play / pause
ui-track-detail-shortcuts-seek-jump = Move the playhead by the Jump amount
ui-track-detail-shortcuts-jump-amount = Increase / decrease the Jump amount
ui-track-detail-shortcuts-seek-edge = Jump to the start or end
ui-track-detail-shortcuts-quantize = Toggle quantize
ui-track-detail-shortcuts-metronome = Toggle the metronome
ui-track-detail-shortcuts-first-beat = First beat at the playhead
ui-track-detail-shortcuts-save-next-track = Save and open the previous / next track
ui-track-detail-start = Playback starts at
ui-track-detail-start-first-cue = First cue
ui-track-detail-start-first-cue-tooltip = The CDJ loads on its first cue: cue A, or a memory cue before it
ui-track-detail-start-note = No cue points yet: the CDJ starts at the first audio
ui-track-detail-title = Cue Points
ui-track-detail-undo = Undo
ui-track-detail-undo-tooltip = Undo (Ctrl+Z)
ui-track-detail-zoom-fit = Fit
ui-track-detail-zoom-fit-tooltip = Fit whole track
ui-track-detail-zoom-in = Zoom in
ui-track-detail-zoom-out = Zoom out
# The play button's label and tooltip while playing.
ui-track-detail-pause = Pause
# A cue marker's tooltip on the waveform. $time: the cue's position (m:ss.mmm).
ui-track-detail-marker-playback-start-tooltip = Playback start · { $time }
ui-track-detail-marker-memory-cue-tooltip = Memory cue · { $time }
# A named memory cue's marker. $name: the name the user gave it; $time: its position.
ui-track-detail-marker-memory-cue-named-tooltip = Memory cue · { $name } · { $time }
# A hot cue's marker. $cue: the cue's letter (A to H); $time: its position.
ui-track-detail-marker-hot-cue-tooltip = { $cue } · { $time }
# A hot cue's colour button. $cue: the cue's letter (A to H).
ui-track-detail-cue-colour-aria-label = Cue { $cue } colour
# "Playback starts at": the button that adds a start marker on the first beat, and its tooltip.
ui-track-detail-start-first-beat-tooltip = Adds a ▶ memory cue (no hot cue) on the first beat, so the CDJ loads there instead of on cue A
# The same button once the start marker is moved off the first beat, and its tooltip.
ui-track-detail-start-marker = Start marker
ui-track-detail-start-marker-tooltip = The CDJ loads on the ▶ start marker you placed; drag it on the waveform to move it
# Beside the zoom buttons when the view shows the whole track.
ui-track-detail-whole-track = Whole track
# The Show in folder button's tooltip. $path: the track's file.
ui-track-detail-reveal-tooltip = Show in folder: { $path }
# The status line when Show in folder fails. $error: the error's message.
ui-track-detail-reveal-failed = Could not show the file: { $error }
# Status lines when the cue editor can't open.
ui-track-detail-connect-usb-first = Connect the USB this track is on before editing its cues.
ui-track-detail-analyze-first = Analyze this track first to edit its cues.
# $error: the backend's message.
ui-track-detail-open-failed = Could not open cue editor: { $error }
# The status line while a USB save waits for another USB job.
ui-track-detail-waiting-for-usb-job = Waiting for the running USB job to finish before saving cues...
# The save wrote, but the device's cue list read back without these memory cues.
# $count: how many are missing; $positions: where, m:ss.mmm, comma separated.
ui-track-detail-usb-cue-verification-failed = Saved, but { $count ->
    [one] { $count } memory cue is
   *[other] { $count } memory cues are
} not on the device afterwards ({ $positions }). The editor stays open: Save again, or copy the cues off before closing.
# Status lines when a cue can't be added: all hot cue pads are taken, or a cue is at that spot.
ui-track-detail-max-cues = Maximum 8 cue points.
ui-track-detail-cue-already-there = A cue is already there.

## ui-track-columns

# The column editor: the button in every track list's last header cell, and its dialog. The
# layout is one for every track list.
ui-track-columns-button-tooltip = Show, hide and reorder columns
# The button's tooltip while a USB playlist's order is being edited.
ui-track-columns-blocked-order-edit = Save or cancel the order edit first to change the columns
ui-track-columns-title = Columns
ui-track-columns-intro = Tick the columns to show and drag them into order. Every track list uses this layout.
ui-track-columns-reset = Reset to default
ui-track-columns-done = Done

## ui-track-row

ui-track-row-edit-cues-aria-label = Cue points & beat grid
ui-track-row-empty = No tracks available.
ui-track-row-stop = Stop
ui-track-row-analyze = Analyze
# The Analyze and Reanalyze buttons' tooltips.
ui-track-row-analyze-tooltip = Add the missing waveform, BPM, key and first beat; a BPM or key you edited or imported is kept
ui-track-row-reanalyze-tooltip = Reset waveform, BPM, key and first beat to a fresh analysis, replacing imported or edited values (cues are kept)
# The cue editor button's tooltip: enabled, and before the track is analyzed.
ui-track-row-edit-cues-tooltip = Edit cue points & beat grid
ui-track-row-edit-cues-analyze-first-tooltip = Analyze this track first
# The BPM pill of a track whose beat grid changes tempo within it; the pill
# shows the range and the track's BPM (the average) is what exports carry.
# $min, $max: the grid's lowest and highest BPM.
ui-track-row-bpm-variable-tooltip = The tempo changes within this track: its beat grid runs { $min }-{ $max } BPM, and the BPM kept for exports is the average
# The row's "+" button. $playlist: the active playlist's name.
ui-track-row-add-to-tooltip = Add to { $playlist }
ui-track-row-add-no-playlist-tooltip = Create and activate a playlist first, then add tracks to it.
# The row's remove button in a playlist. $playlist: the playlist's name.
ui-track-row-remove-from-tooltip = Remove from { $playlist }
ui-track-row-waveform-preview-aria-label = waveform preview

## ui-track-table

ui-track-table-album = Album
ui-track-table-bit-depth = Bits
ui-track-table-bpm = BPM
ui-track-table-color = Colour
ui-track-table-fmt = Fmt
ui-track-table-genre = Genre
ui-track-table-key = Key
ui-track-table-length = Length
ui-track-table-library-tracks-aria-label = Library tracks
ui-track-table-playlist-tracks-aria-label = Playlist tracks
ui-track-table-rating = Rating
ui-track-table-sample-rate = kHz
ui-track-table-select-all-aria-label = Select all
ui-track-table-sort-hint = sorted by →
# The Track column's label while the list is sorted by artist, then by title.
ui-track-table-sort-artist = Artist
ui-track-table-sort-title = Title
ui-track-table-total-time = Total time: 0:00
ui-track-table-track = Track
ui-track-table-usb-history-tracks-aria-label = USB history tracks
ui-track-table-usb-playlist-tracks-aria-label = USB playlist tracks
ui-track-table-year = Year

# The status line when a row's stop fails. $error: the error's message.
ui-track-table-stop-failed = Stop failed: { $error }

## ui-tracklist-export

ui-tracklist-export-estimated-note = Times are estimated by summing track lengths in play order — CDJs do not record per-track playback times in the USB.
ui-tracklist-export-include-estimated-times = Include estimated times
ui-tracklist-export-ok = Export…
ui-tracklist-export-placement = Time placement
ui-tracklist-export-placement-after = After track (Artist - Title - 0:00)
ui-tracklist-export-placement-before = Before track (0:00 Artist - Title)
ui-tracklist-export-start-from = Start from track
ui-tracklist-export-title = Export Tracklist

## ui-usb

# The USB page's accordion holding the USB's own settings (audio formats, Engine DJ library).
ui-usb-settings = USB settings
ui-usb-audio-formats = Audio formats
ui-usb-engine-library = Engine DJ library
# The Engine DJ versions the USB's library is written for: the choice and its options.
ui-usb-engine-firmware = Engine DJ version
ui-usb-engine-firmware-auto = Automatic
ui-usb-engine-firmware-new = Engine 4.1 and newer
ui-usb-engine-firmware-old = Engine 3 or 4.0
# The checkbox: the players the library is for (product names, kept as they are).
ui-usb-engine-library-players = Denon Prime / Numark Mixstream
ui-usb-backups-tooltip = List, restore and delete backups of this USB's databases
ui-usb-diag-log-link = → event log
ui-library-copies-tooltip = Identical copies of library files in the shown folders: the library uses the other file. Click to list them in the Event Log.
ui-usb-drag-to-set-tooltip = Drag to set the order of preference
ui-usb-edb = eDB
ui-usb-forget-tooltip = Delete this USB from this computer
ui-usb-health-card = Health & Diagnostics
# The USB health dots' tooltip before diagnostics ran (after, the diagnostics send theirs).
ui-usb-health-unknown = USB health: unknown
# The USB page with no USB chosen: its heading (its button is ui-usb-select-usb-folder).
ui-usb-empty-heading = Connect a USB drive to browse and export
ui-usb-init-hint = No External library structure found.
ui-usb-initialize-usb = Initialize USB Structure
ui-usb-matched = Matched
ui-usb-pdb = PDB
ui-usb-playlist = Playlist
ui-usb-re-diagnose = Rediagnose USB
ui-usb-check-files = Check files
ui-usb-repair-usb = Repair USB
ui-usb-repair-name-title = Name the playlist
ui-usb-recent = Recent USBs
ui-usb-repair-technical-details = Technical details
ui-usb-root-path = No USB selected
ui-usb-select-usb-folder = Select USB Folder
ui-usb-status = Status
ui-usb-title = USB Browser

# The status line when the automatic diagnostics after selecting a USB fail.
# $error: why they failed.
ui-usb-auto-diagnostics-failed = Auto-diagnostics failed: { $error }
ui-usb-diagnostics-running = Running USB diagnostics...
ui-usb-check-files-running = Checking audio and analysis files...
ui-usb-repair-running = Repairing the USB...
# The status line while a playlist is exported.
# $name: the playlist's name.
ui-usb-export-running = Exporting { $name } to USB...
# The status line while the Export playlists page exports. $count: the playlists.
ui-usb-export-playlists-running = { $count ->
    [one] Exporting { $count } playlist to USB...
   *[other] Exporting { $count } playlists to USB...
}
ui-usb-export-starting = Starting USB export...
# The status line when an export fails and the backend sent no status line of its own.
# $error: why it failed, or ui-usb-export-failed-unknown when nothing says.
ui-usb-export-failed = Export failed: { $error }. See Event Log for details.
ui-usb-export-failed-unknown = USB export failed
# The aria-label of the button that deletes a recent USB.
# $path: the USB's folder.
ui-usb-forget-path-aria-label = Delete { $path }

## ui-usb-history

ui-usb-history-export-tracklist = Export Tracklist to Text File
# The status line when a history session's tracks can't be loaded.
# $error: why it failed.
ui-usb-history-load-failed = Failed to load USB history: { $error }
ui-usb-history-loading = Loading USB history...
ui-usb-history-search-placeholder = Search history tracks
ui-usb-history-title = USB History

## ui-usb-player-menu

ui-usb-player-menu-add = Add →
ui-usb-player-menu-available = Available (hidden)
ui-usb-player-menu-available-aria-label = Available hidden player menu items
ui-usb-player-menu-background-colour = Background colour
ui-usb-player-menu-background-colour-aria-label = Player background colour
ui-usb-player-menu-current = Current player menu
ui-usb-player-menu-current-aria-label = Current visible player menu items
ui-usb-player-menu-down = Move Down
ui-usb-player-menu-loading = Loading player menu configuration...
ui-usb-player-menu-remove = ← Remove
ui-usb-player-menu-title = Player Menu Editor
ui-usb-player-menu-up = Move Up

## ui-usb-playlists

ui-usb-playlists-compared = Playlists compared
# The USB playlists page's order edit: its buttons, the tooltips and the leave dialog.
ui-usb-playlists-edit-order = Edit order
ui-usb-playlists-edit-order-tooltip = Change the order of the playlists and of the tracks in them; nothing is written until Save order
ui-usb-playlists-save-order = Save order
ui-usb-playlists-order-edited = Track order changed
ui-usb-playlists-drag-search-active = Clear the search to drag tracks
ui-usb-playlists-leave-title = Unsaved order
ui-usb-playlists-leave-message = The new order of this USB's playlists isn't saved yet.
ui-usb-playlists-leave-discard = Discard changes
ui-usb-playlists-leave-stay = Stay
# The status line when a USB playlist's tracks can't be loaded.
# $error: why it failed.
ui-usb-playlists-load-failed = Failed to load USB playlist: { $error }
ui-usb-playlists-loading = Loading USB playlists...
# The progress bar when reading the USB's playlists fails.
ui-usb-playlists-read-failed = USB load failed
ui-usb-playlists-reading = Reading USB database...
ui-usb-playlists-remove-title = Remove USB Playlist
ui-usb-playlists-search-placeholder = Search USB playlist tracks

## USB autoconnect
ui-usb-disconnected = Disconnected
usb-autoconnect-other-drive = Another USB drive was connected.
usb-autoconnect-failed = The selected USB could not be connected.
usb-autoconnect-disconnected = The selected USB was disconnected.

repair-issue-pdb-track-rows = { $count ->
    [one] { $count } PDB track row
   *[other] { $count } PDB track rows
} has duplicate rows, a shared id, or sits on an orphaned page
repair-fix-pdb-track-rows = Repair PDB Track Rows
repair-fix-pdb-track-rows-description = { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
} need normalization before the databases are merged: duplicate rows for the same path are collapsed, shared track ids are made unique (using the eDB content id where possible), and rows left on orphaned pages are moved onto the live track table.
repair-outcome-detail-pdb-track-rows = normalized { $count ->
    [one] { $count } track row
   *[other] { $count } track rows
}
