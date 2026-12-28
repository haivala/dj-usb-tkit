//! Local playlists and imported-playlist bookkeeping.

use super::import_conflicts::merge_import_conflicts;
use super::*;
use crate::i18n::{Text, tr};
use crate::track_formats::never_goes_on_usb;
use crate::utils::LeftOut;
use std::collections::{HashMap, HashSet};

/// A playlist row's source icon: USB or local (`is_usb` is the track's
/// `UsbPathCheck`), and whether it's available. A USB is connected by being
/// selected in the app, so a USB track outside `usb_root` (the selected USB)
/// isn't available, whether or not that stick is plugged in.
pub(crate) fn track_file_source(
    is_usb: bool,
    file_path: &str,
    usb_root: Option<&str>,
) -> TrackFileSource {
    let connected =
        !is_usb || usb_root.is_some_and(|root| browse_path_matches_root(file_path, root));
    let found = connected && stored_file_path(file_path).is_file();
    let tooltip = match (is_usb, connected, found) {
        (true, false, _) => tr::playlist_track_source_usb_not_connected(file_path),
        (true, true, true) => tr::playlist_track_source_on_usb(file_path),
        (false, _, true) => tr::playlist_track_source_local(file_path),
        (_, _, false) => tr::error_file_not_found(file_path),
    }
    .render();
    TrackFileSource {
        kind: if is_usb { "usb" } else { "local" }.to_string(),
        missing: !found,
        tooltip,
    }
}

pub(super) fn track_id_exists(conn: &rusqlite::Connection, track_id: &str) -> BackendResult<bool> {
    let found = conn
        .query_row(
            "SELECT id FROM tracks WHERE id = ?1 LIMIT 1",
            params![track_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    Ok(found.is_some())
}

pub(super) fn add_candidate_is_usb_origin(
    candidate: &AddTrackCandidate,
    request_usb_root: Option<&str>,
) -> bool {
    let usb_analysis_path = candidate.usb_analysis_path.as_deref().unwrap_or("").trim();
    if !usb_analysis_path.is_empty() {
        return true;
    }

    let file_path = candidate.file_path.as_deref().unwrap_or("").trim();
    let usb_root = candidate
        .usb_root
        .as_deref()
        .or(request_usb_root)
        .unwrap_or("")
        .trim();
    !file_path.is_empty() && !usb_root.is_empty() && browse_path_matches_root(file_path, usb_root)
}

/// Each library track's id, with whether its format can never go on a USB
/// (`never_goes_on_usb`): a playlist is what goes on one, so it doesn't take
/// such a track.
pub(crate) fn tracks_never_on_usb(
    conn: &rusqlite::Connection,
) -> BackendResult<std::collections::HashMap<String, bool>> {
    let mut stmt = conn.prepare_cached("SELECT id, format_ext FROM tracks")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    let mut tracks = std::collections::HashMap::new();
    for row in rows {
        let (id, format_ext) = row?;
        tracks.insert(id, format_ext.as_deref().is_some_and(never_goes_on_usb));
    }
    Ok(tracks)
}

/// An imported list's tracks without those a playlist doesn't take
/// (`tracks_never_on_usb`), and how many those were. They stay in the
/// library.
pub(crate) fn without_tracks_never_on_usb(
    conn: &rusqlite::Connection,
    track_ids: Vec<String>,
) -> BackendResult<(Vec<String>, usize)> {
    let never = tracks_never_on_usb(conn)?;
    let listed = track_ids.len();
    let kept: Vec<String> = track_ids
        .into_iter()
        .filter(|id| !never.get(id).copied().unwrap_or(false))
        .collect();
    let left_out = listed - kept.len();
    Ok((kept, left_out))
}

/// Create a local playlist holding `track_ids` in order, first in `folder`
/// (none: the top level); returns its id.
pub(crate) fn insert_local_playlist(
    conn: &rusqlite::Connection,
    name: &str,
    folder: Option<&str>,
    track_ids: &[String],
) -> BackendResult<String> {
    let id = Uuid::now_v7().to_string();
    let now = now();
    let sort_order = super::playlist_tree::first_sort_order(conn, folder)?;
    conn.execute(
        "INSERT INTO playlists (id, name, source, last_exported_at, last_exported_usb_root, last_exported_track_count, created_at, updated_at, sort_order, folder_id) VALUES (?1, ?2, 'local', NULL, NULL, NULL, ?3, ?3, ?4, ?5)",
        params![id, name, now, sort_order, folder],
    )?;
    append_playlist_tracks(conn, &id, track_ids, 1, &now)?;
    Ok(id)
}

/// Put `track_ids` in the playlist in order, from `first_position` on.
fn append_playlist_tracks(
    conn: &rusqlite::Connection,
    playlist_id: &str,
    track_ids: &[String],
    first_position: i64,
    now: &str,
) -> BackendResult<()> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO playlist_tracks (id, playlist_id, track_id, position, added_at) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (position, track_id) in (first_position..).zip(track_ids) {
        stmt.execute(params![
            Uuid::now_v7().to_string(),
            playlist_id,
            track_id,
            position,
            now
        ])?;
    }
    Ok(())
}

/// Puts `track_ids` at the end of `playlist_id`, if it's still there.
pub(super) fn append_to_playlist_end(
    conn: &rusqlite::Connection,
    playlist_id: &str,
    track_ids: &[String],
    now: &str,
) -> BackendResult<()> {
    let next_position: Option<i64> = conn
        .query_row(
            "SELECT (SELECT COALESCE(MAX(position), 0) + 1 FROM playlist_tracks
                      WHERE playlist_id = ?1)
               FROM playlists WHERE id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(next_position) = next_position else {
        return Ok(());
    };
    append_playlist_tracks(conn, playlist_id, track_ids, next_position, now)?;
    mark_playlist_updated(conn, playlist_id, now)
}

/// A playlist whose tracks, order or name changed. Its last-export record
/// stays as history; the batch export status compares the content instead.
fn mark_playlist_updated(
    conn: &rusqlite::Connection,
    playlist_id: &str,
    now: &str,
) -> BackendResult<()> {
    conn.execute(
        "UPDATE playlists SET updated_at = ?1 WHERE id = ?2",
        params![now, playlist_id],
    )?;
    Ok(())
}

/// The `playlists.import_source` of a list imported from an external library,
/// e.g. `mixxx:crate:4` (Mixxx playlist and crate ids overlap).
pub(crate) fn external_playlist_key(library: &str, kind: ExternalPlaylistKind, id: &str) -> String {
    let kind = match kind {
        ExternalPlaylistKind::Playlist => "playlist",
        ExternalPlaylistKind::Crate => "crate",
        ExternalPlaylistKind::History => "history",
    };
    format!("{library}:{kind}:{}", id.trim())
}

/// The library's name as the app shows it.
pub(super) fn external_library_label(library: ExternalLibrary) -> &'static str {
    match library {
        ExternalLibrary::Rekordbox => "rekordbox",
        ExternalLibrary::Mixxx => "Mixxx",
        ExternalLibrary::M3u => "M3U",
    }
}

/// The library name shown for a playlist's `import_source` (see
/// [`external_playlist_key`]).
pub(super) fn imported_from_label(import_source: &str) -> Option<&'static str> {
    match import_source.split(':').next()? {
        "mixxx" => Some("Mixxx"),
        "m3u" => Some("M3U"),
        "rekordbox" => Some("rekordbox"),
        _ => None,
    }
}

/// The local playlist an earlier import of `key` made, if it still exists.
pub(crate) fn find_imported_playlist(
    conn: &rusqlite::Connection,
    key: &str,
) -> BackendResult<Option<ImportedPlaylistRef>> {
    Ok(conn
        .query_row(
            "SELECT id, name FROM playlists WHERE import_source = ?1 ORDER BY created_at LIMIT 1",
            params![key],
            |row| {
                Ok(ImportedPlaylistRef {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            },
        )
        .optional()?)
}

/// Mark each listed external playlist that was imported before.
pub(crate) fn annotate_imported_playlists(
    conn: &rusqlite::Connection,
    library: &str,
    items: &mut [ExternalPlaylistSummary],
) -> BackendResult<()> {
    for item in items {
        item.existing_playlist =
            find_imported_playlist(conn, &external_playlist_key(library, item.kind, &item.id))?;
        item.note_text = match &item.existing_playlist {
            Some(existing) => tr::playlist_import_note_updates(item.track_count, &existing.name),
            None => tr::format_track_count(item.track_count),
        }
        .render();
    }
    Ok(())
}

/// Save an imported list's tracks: into the playlist an earlier import of
/// `key` made (its tracks and order replaced, its name and place kept), or
/// into a new playlist named `name` in the
/// library folders `folders` (outermost first, found by name or made; none:
/// the top level). Returns the playlist, and whether it was an existing one.
pub(crate) fn save_imported_playlist(
    conn: &rusqlite::Connection,
    key: &str,
    name: &str,
    folders: &[String],
    track_ids: &[String],
) -> BackendResult<(ImportedPlaylistRef, bool)> {
    if let Some(existing) = find_imported_playlist(conn, key)? {
        conn.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
            params![existing.id],
        )?;
        let now = now();
        append_playlist_tracks(conn, &existing.id, track_ids, 1, &now)?;
        mark_playlist_updated(conn, &existing.id, &now)?;
        return Ok((existing, true));
    }
    let folder = super::playlist_tree::ensure_folder_path(conn, folders)?;
    let id = insert_local_playlist(conn, name, folder.as_deref(), track_ids)?;
    conn.execute(
        "UPDATE playlists SET import_source = ?1 WHERE id = ?2",
        params![key, id],
    )?;
    Ok((
        ImportedPlaylistRef {
            id,
            name: name.to_string(),
        },
        false,
    ))
}

/// "Last exported 2026-04-07 13:00 to MY USB (12 tracks).", naming the USB by its name, else
/// its folder; `None` for a playlist never exported.
pub(crate) fn last_export_text(playlist: &Playlist) -> Option<Text> {
    let date = crate::utils::local_date_time(
        playlist
            .last_exported_at
            .as_deref()
            .and_then(crate::utils::non_blank)?,
    );
    let drive = playlist
        .last_exported_usb_name
        .as_deref()
        .and_then(crate::utils::non_blank)
        .or_else(|| {
            playlist
                .last_exported_usb_root
                .as_deref()
                .and_then(crate::utils::non_blank)
        });
    Some(match (drive, playlist.last_exported_track_count) {
        (Some(drive), Some(count)) => tr::playlist_export_last(date, drive, count),
        (None, Some(count)) => tr::playlist_export_last_no_drive(date, count),
        (Some(drive), None) => tr::playlist_export_last_unknown_count(date, drive),
        (None, None) => tr::playlist_export_last_no_drive_unknown_count(date),
    })
}

/// The line under the playlist's title with no USB selected.
pub(crate) fn export_status_text(playlist: &Playlist) -> String {
    last_export_text(playlist)
        .unwrap_or_else(tr::ui_playlist_export_status)
        .render()
}

/// The USB's folder, when the line names the USB by its name.
pub(crate) fn export_status_tooltip(playlist: &Playlist) -> Option<String> {
    playlist
        .last_exported_at
        .as_deref()
        .and_then(crate::utils::non_blank)?;
    playlist
        .last_exported_usb_name
        .as_deref()
        .and_then(crate::utils::non_blank)?;
    playlist
        .last_exported_usb_root
        .as_deref()
        .and_then(crate::utils::non_blank)
        .map(str::to_string)
}

impl BackendService {
    /// The playlist import dialog's picks, one after another; a failed one
    /// doesn't stop the rest.
    pub fn import_external_playlists(
        &self,
        req: ImportExternalPlaylistsRequest,
    ) -> BackendResult<ImportExternalPlaylistsData> {
        let mut out = ImportExternalPlaylistsData::default();
        let picked = req.items.len();
        let single_library = match req.items.as_slice() {
            [only] => Some(only.library),
            _ => None,
        };
        // A new playlist and a new folder both go before what is already in
        // their sidebar level, so importing a rekordbox batch in its checklist
        // order would leave the sidebar reversed. Rekordbox's picks (already in
        // `master.db` tree order) run backwards to cancel that out; the other
        // libraries keep their order. Each outcome stays at its request index,
        // so results and counts are still built in checklist order.
        // (outcome, the list's name) at each request index.
        type Done = Option<(ImportExternalPlaylistOutcome, String)>;
        let mut done: Vec<Done> = req.items.iter().map(|_| None).collect();
        for rekordbox in [false, true] {
            let mut indices: Vec<usize> = (0..req.items.len())
                .filter(|i| (req.items[*i].library == ExternalLibrary::Rekordbox) == rekordbox)
                .collect();
            if rekordbox {
                indices.reverse();
            }
            for index in indices {
                let item = &req.items[index];
                let name = item.name.clone();
                let result = match item.library {
                    ExternalLibrary::Rekordbox => {
                        self.import_rekordbox_playlist(item.request.clone())
                    }
                    ExternalLibrary::Mixxx => self.import_mixxx_playlist(item.request.clone()),
                    // M3U files have their own command (`import_m3u_playlists`).
                    ExternalLibrary::M3u => Err(crate::error::BackendError::Internal(
                        "M3U playlists are imported by import_m3u_playlists".into(),
                    )),
                };
                let outcome = match result {
                    Ok(playlist) => ImportExternalPlaylistOutcome {
                        playlist: Some(playlist),
                        error: None,
                    },
                    Err(err) => {
                        let error = err.render();
                        // The Event Log keeps each failed list's reason; the
                        // status line names them.
                        logging::log_text(
                            Level::Error,
                            "playlist-import",
                            "playlist_import.failed",
                            &tr::playlist_import_item_failed(
                                external_library_label(item.library),
                                &name,
                                error.clone(),
                            ),
                        );
                        ImportExternalPlaylistOutcome {
                            playlist: None,
                            error: Some(error),
                        }
                    }
                };
                done[index] = Some((outcome, name));
            }
        }

        let mut failed_names = Vec::new();
        let mut first_error = None;
        let mut conflicts = Vec::new();
        for (outcome, name) in done.into_iter().flatten() {
            match outcome.playlist {
                Some(mut playlist) => {
                    conflicts.extend(playlist.conflicts.take());
                    out.imported += 1;
                    out.added += playlist.added;
                    out.skipped += playlist.skipped;
                    out.results.push(ImportExternalPlaylistOutcome {
                        playlist: Some(playlist),
                        error: None,
                    });
                }
                None => {
                    out.failed += 1;
                    let error = outcome.error.unwrap_or_default();
                    failed_names.push(name);
                    first_error.get_or_insert_with(|| error.clone());
                    out.results.push(ImportExternalPlaylistOutcome {
                        playlist: None,
                        error: Some(error),
                    });
                }
            }
        }
        out.conflicts = merge_import_conflicts(conflicts);
        out.status_text = match first_error {
            // Nothing imported: the first failure is the status line.
            Some(error) if out.imported == 0 => match single_library {
                Some(library) => {
                    tr::playlist_import_one_failed(external_library_label(library), error)
                }
                None => tr::playlist_import_many_failed(error),
            }
            .render(),
            _ => import_status_text(&out, picked, &failed_names),
        };
        Ok(out)
    }
}

/// An import's status line: the one list's outcome, or the totals over
/// several, then the skipped entries and the failed lists.
fn import_status_text(
    out: &ImportExternalPlaylistsData,
    picked: usize,
    failed_names: &[String],
) -> String {
    let single = out
        .results
        .first()
        .and_then(|outcome| outcome.playlist.as_ref())
        .filter(|_| picked == 1);
    let mut parts = vec![
        match single {
            Some(playlist) if playlist.updated_existing => {
                tr::playlist_import_one_updated(&playlist.name, playlist.added)
            }
            Some(playlist) => tr::playlist_import_one_imported(&playlist.name, playlist.added),
            None => tr::playlist_import_many(out.imported, picked, out.added),
        }
        .render(),
    ];
    if out.skipped > 0 {
        parts.push(tr::playlist_import_skipped(out.skipped).render());
    }
    if picked > 1 && out.failed > 0 {
        parts.push(tr::playlist_import_failed_lists(out.failed, failed_names.join(", ")).render());
    }
    parts.join(" | ")
}

/// A playlist's name, `None` when there's no such playlist.
pub(super) fn find_playlist_name(
    conn: &rusqlite::Connection,
    playlist_id: &str,
) -> BackendResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT name FROM playlists WHERE id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// A playlist's name, for its status lines.
pub(super) fn playlist_name(
    conn: &rusqlite::Connection,
    playlist_id: &str,
) -> BackendResult<String> {
    Ok(find_playlist_name(conn, playlist_id)?.unwrap_or_default())
}

/// "Added 2 tracks to Warmup".
fn tracks_added_status(
    conn: &rusqlite::Connection,
    playlist_id: &str,
    added: usize,
    unplayable: usize,
) -> BackendResult<String> {
    let name = playlist_name(conn, playlist_id)?;
    Ok(tracks_added_text(added, unplayable, name).render())
}

/// The status line of an add to the playlist(s) `names`: `unplayable` of
/// the tracks were left out (`never_goes_on_usb`).
fn tracks_added_text(added: usize, unplayable: usize, names: String) -> Text {
    if unplayable == 0 {
        tr::playlist_tracks_added(added, names)
    } else {
        tr::playlist_tracks_added_unplayable(added, names, unplayable)
    }
}

/// An add's result in the Event Log (`playlist_add.result`): the status line
/// over `playlist_ids`, which it returns, and its counts in the log file.
fn log_playlist_add(
    conn: &rusqlite::Connection,
    playlist_ids: &[String],
    added: usize,
    unplayable: usize,
    counts: String,
) -> BackendResult<Text> {
    let names = playlist_ids
        .iter()
        .map(|id| playlist_name(conn, id))
        .collect::<BackendResult<Vec<_>>>()?;
    let text = tracks_added_text(added, unplayable, names.join(", "));
    logging::log_text(Level::Info, "playlist-add", "playlist_add.result", &text);
    logging::debug("playlist-add", counts);
    Ok(text)
}

/// An external playlist import that found none of its tracks: failing beats
/// creating an empty playlist.
pub(crate) fn no_importable_tracks_error(name: &str, listed: usize) -> BackendError {
    BackendError::Validation(tr::playlist_import_error_nothing_imported(listed, name))
}

impl BackendService {
    pub fn create_playlist(&self, req: CreatePlaylistRequest) -> BackendResult<CreatePlaylistData> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(BackendError::Validation(tr::playlist_error_name_empty()));
        }

        let conn = self.db.connect()?;
        let folder = req.folder_id.as_deref();
        if let Some(folder) = folder {
            super::playlist_tree::ensure_folder_exists(&conn, folder)?;
        }
        let id = insert_local_playlist(&conn, name, folder, &[])?;

        Ok(CreatePlaylistData {
            playlist_id: id,
            name: name.to_string(),
            status_text: tr::playlist_created(name).render(),
        })
    }

    pub fn rename_playlist(&self, req: RenamePlaylistRequest) -> BackendResult<RenamePlaylistData> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(BackendError::Validation(tr::playlist_error_name_empty()));
        }

        ensure_playlist_exists(&self.db, &req.playlist_id)?;

        let now = now();
        let conn = self.db.connect()?;
        conn.execute(
            "UPDATE playlists SET name = ?1 WHERE id = ?2",
            params![name, req.playlist_id],
        )?;
        mark_playlist_updated(&conn, &req.playlist_id, &now)?;

        Ok(RenamePlaylistData {
            playlist_id: req.playlist_id,
            name: name.to_string(),
        })
    }

    pub fn delete_playlist(&self, req: DeletePlaylistRequest) -> BackendResult<DeletePlaylistData> {
        ensure_playlist_exists(&self.db, &req.playlist_id)?;

        let conn = self.db.connect()?;
        let name = playlist_name(&conn, &req.playlist_id)?;
        let deleted = conn.execute(
            "DELETE FROM playlists WHERE id = ?1",
            params![req.playlist_id.clone()],
        )?;

        let status_text = if deleted > 0 {
            tr::playlist_deleted(name)
        } else {
            tr::playlist_delete_failed(name)
        };
        Ok(DeletePlaylistData {
            playlist_id: req.playlist_id,
            deleted: deleted > 0,
            status_text: status_text.render(),
        })
    }

    /// Local playlists in sidebar tree order (see `playlist_tree`), with the
    /// folders and the rows the sidebar draws.
    pub fn list_playlists(&self) -> BackendResult<ListPlaylistsData> {
        let conn = self.db.connect()?;
        let mut stmt = conn.prepare_cached(
            r#"
            SELECT id, name, source, last_exported_at, last_exported_usb_root, last_exported_track_count, created_at, updated_at, import_source, last_exported_usb_name
            FROM playlists
            "#,
        )?;

        let rows = stmt.query_map([], |row| {
            let name: String = row.get(1)?;
            let last_exported_at: Option<String> = row.get(3)?;
            let delete_confirm_text = if last_exported_at.is_some() {
                tr::playlist_delete_confirm_exported(&name)
            } else {
                tr::playlist_delete_confirm(&name)
            }
            .render();
            let update_confirm_text = tr::playlist_update_confirm(&name).render();
            let import_source: Option<String> = row.get(8)?;
            let can_update_from_file = import_source
                .as_deref()
                .and_then(|source| super::export_library_counts::parse_import_source(source, "m3u"))
                .is_some_and(|(kind, _)| {
                    matches!(kind, crate::models::ExternalPlaylistKind::Playlist)
                });
            Ok(Playlist {
                id: row.get(0)?,
                name,
                source: row.get(2)?,
                last_exported_at,
                last_exported_usb_root: row.get(4)?,
                last_exported_track_count: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
                imported_from: import_source
                    .as_deref()
                    .and_then(imported_from_label)
                    .map(str::to_string),
                can_update_from_file,
                update_confirm_text,
                last_exported_usb_name: row.get(9)?,
                delete_confirm_text,
                export_status_text: String::new(),
                export_status_tooltip: None,
                folder_id: None,
                folder_path: None,
            })
        })?;

        let mut items = rows.collect::<Result<Vec<_>, _>>()?;
        for playlist in &mut items {
            playlist.export_status_text = export_status_text(playlist);
            playlist.export_status_tooltip = export_status_tooltip(playlist);
        }
        let (items, folders, sidebar) = super::playlist_tree::arrange_playlists(&conn, items)?;
        Ok(ListPlaylistsData {
            items,
            folders,
            sidebar,
        })
    }

    /// The playlist's tracks as local library rows, in playlist position order.
    /// Shared by `get_playlist_tracks`, the saved column sort and the
    /// playlist-scoped analyze path so all see the exact same rows (USB-only
    /// entries with no local row drop out of the join).
    pub(crate) fn load_playlist_tracks_ordered(
        &self,
        conn: &rusqlite::Connection,
        playlist_id: &str,
    ) -> BackendResult<Vec<Track>> {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {TRACK_COLS}, pt.entry_id AS playlist_entry_id FROM tracks
             JOIN (SELECT id AS entry_id, track_id, position AS playlist_position
                   FROM playlist_tracks WHERE playlist_id = ?1) pt ON pt.track_id = tracks.id
             ORDER BY pt.playlist_position ASC"
        ))?;
        // The row is the identity: a track may be in the playlist twice.
        let mut items = stmt
            .query_map(params![playlist_id], |row| {
                let mut track = row_to_track(row, true)?;
                track.entry_id = Some(row.get("playlist_entry_id")?);
                Ok(track)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        apply_frontend_track_fields(conn, &mut items)?;
        // The export gate also needs the analysis files, so a playlist track
        // whose files are gone or damaged needs analysis even with its fields set:
        // "Analyze Missing Tracks" then rewrites them instead of the export
        // failing with nothing to click.
        for track in &mut items {
            if track.analysis_ready
                && track
                    .waveform_peaks_path
                    .as_deref()
                    .is_some_and(crate::service::usb::stick_files::local_analysis_bundle_unusable)
            {
                track.analysis_ready = false;
            }
        }
        Ok(items)
    }

    /// Local track ids in `playlist_ids` that still need core analysis, each
    /// once, honoring the same `query` filter `get_playlist_tracks` applies to
    /// its `unanalyzed_count`. Playlist then position order.
    pub(crate) fn collect_playlists_unanalyzed_track_ids(
        &self,
        conn: &rusqlite::Connection,
        playlist_ids: &[&str],
        query: &str,
    ) -> BackendResult<Vec<String>> {
        let query = TrackQuery::new(query);
        let mut seen = std::collections::HashSet::new();
        let mut ids = Vec::new();
        for playlist_id in playlist_ids {
            for track in self.load_playlist_tracks_ordered(conn, playlist_id)? {
                if query.matches(&track) && !track.analysis_ready && seen.insert(track.id.clone()) {
                    ids.push(track.id);
                }
            }
        }
        Ok(ids)
    }

    pub fn get_playlist_tracks(
        &self,
        req: GetPlaylistTracksRequest,
    ) -> BackendResult<GetPlaylistTracksData> {
        ensure_playlist_exists(&self.db, &req.playlist_id)?;

        let conn = self.db.connect()?;
        // Lazily baseline the source file's modified time for a playlist the
        // startup migration left unset (issue 25): its file was missing or
        // the share was offline then, and now it can be read, so the first
        // read records the file's current time. Bookkeeping only; it never
        // changes the tracks this read returns.
        super::m3u_import::baseline_m3u_mtime_if_unset(&conn, &req.playlist_id)?;
        let mut items = self.load_playlist_tracks_ordered(&conn, &req.playlist_id)?;
        let (list_track_count, list_size_bytes) = list_totals(&items);

        let query = TrackQuery::new(&req.query);
        query.retain(&mut items);

        // Computed once server-side (here) over the whole filtered playlist, not
        // just the returned page -- see `GetPlaylistTracksData::total_duration_ms`.
        let (total_duration_ms, duration_unknown_count) = duration_totals(&items);
        let unanalyzed_count = items.iter().filter(|track| !track.analysis_ready).count();
        let total = items.len();

        // Default order is playlist position (the SQL `ORDER BY`); a client
        // column sort overrides it, applied server-side so it spans the whole
        // playlist.
        let sort =
            TrackSort::new(req.sort_by.as_deref(), req.sort_dir.as_deref()).keeping(&req.sorted_as);
        sort.apply(&mut items);

        let range = super::track_list::page_range(total, req.offset, req.limit);
        let mut page: Vec<Track> = items
            .into_iter()
            .skip(range.start)
            .take(range.len())
            .collect();
        let usb_root = req
            .usb_root
            .as_deref()
            .filter(|root| !root.trim().is_empty());
        if let Some(usb_root) = usb_root {
            super::transcode_export::fill_track_export_files(
                &conn,
                &mut page,
                Path::new(usb_root),
            )?;
        }
        for track in &mut page {
            track.file_source = Some(track_file_source(
                track.is_usb_path,
                &track.file_path,
                usb_root,
            ));
        }
        let update_tooltip = super::m3u_import::update_source_tooltip(&conn, &req.playlist_id)?;

        Ok(GetPlaylistTracksData {
            playlist_id: req.playlist_id,
            items: page,
            total,
            total_duration_ms,
            duration_unknown_count,
            unanalyzed_count,
            analyze_missing_label: if unanalyzed_count > 0 {
                tr::playlist_analyze_missing(unanalyzed_count)
            } else {
                tr::ui_playlist_analyze_missing()
            }
            .render(),
            analyze_missing_tooltip: if unanalyzed_count > 0 {
                tr::playlist_analyze_missing_tooltip()
            } else {
                tr::playlist_analyze_missing_none_tooltip()
            }
            .render(),
            update_tooltip,
            list_track_count,
            list_size_bytes,
            list_summary_text: crate::utils::track_list_summary(list_track_count, list_size_bytes),
            duration_text: crate::utils::track_list_total_time(
                total_duration_ms,
                duration_unknown_count,
                crate::utils::LeftOut::NoLength,
            ),
        })
    }

    pub(crate) fn add_tracks_to_playlist(
        &self,
        req: AddTracksToPlaylistRequest,
    ) -> BackendResult<AddTracksToPlaylistData> {
        if req.track_ids.is_empty() {
            return Err(BackendError::Internal(
                "trackIds must contain at least one id".to_string(),
            ));
        }

        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        ensure_playlist_exists_conn(&tx, &req.playlist_id)?;

        let next_position: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM playlist_tracks WHERE playlist_id = ?1",
            params![req.playlist_id],
            |row| row.get(0),
        )?;

        let mut unplayable = 0usize;
        let now = now();

        // Pre-load existing track IDs to avoid N+1 queries, each with
        // whether its format can never go on a USB.
        let existing_tracks = tracks_never_on_usb(&tx)?;

        // A track already in the playlist is added again: the playlist holds
        // entries, and only the `never_on_usb` rule keeps one out.
        let mut to_add = Vec::new();

        for track_id in &req.track_ids {
            let Some(&never_on_usb) = existing_tracks.get(track_id.as_str()) else {
                return Err(BackendError::NotFound(tr::error_track_not_found(track_id)));
            };
            // A playlist is what goes on a USB: a track that never can
            // stays out of it.
            if never_on_usb {
                unplayable += 1;
                continue;
            }

            to_add.push(track_id.clone());
        }
        append_playlist_tracks(&tx, &req.playlist_id, &to_add, next_position, &now)?;
        let added = to_add.len();
        mark_playlist_updated(&tx, &req.playlist_id, &now)?;

        let status_text = tracks_added_status(&tx, &req.playlist_id, added, unplayable)?;
        tx.commit()?;

        Ok(AddTracksToPlaylistData {
            playlist_id: req.playlist_id,
            added,
            skipped: 0,
            unplayable,
            status_text,
        })
    }

    pub fn list_matching_track_ids(
        &self,
        req: ListMatchingTrackIdsRequest,
    ) -> BackendResult<ListMatchingTrackIdsData> {
        let conn = self.db.connect()?;
        let visible = self.compute_visible_library_tracks(&conn, &req.query)?;
        let track_ids: Vec<String> = visible.into_iter().map(|track| track.id).collect();
        let total = track_ids.len();
        Ok(ListMatchingTrackIdsData { track_ids, total })
    }

    /// The selection bar's total time: the ticked tracks of one view's list,
    /// summed by the same rule as that list's "Total time". The whole list,
    /// not the searched one, so a ticked track the search now hides still
    /// counts while it stays ticked.
    pub fn get_selection_duration(
        &self,
        req: GetSelectionDurationRequest,
    ) -> BackendResult<GetSelectionDurationData> {
        match req {
            GetSelectionDurationRequest::Library { track_ids } => {
                let conn = self.db.connect()?;
                let items = self.compute_visible_library_tracks(&conn, "")?;
                Ok(selection_duration(
                    &items,
                    &track_ids,
                    library_length_known,
                    LeftOut::NotAnalyzed,
                ))
            }
            GetSelectionDurationRequest::Playlist { id, track_ids } => {
                ensure_playlist_exists(&self.db, &id)?;
                let conn = self.db.connect()?;
                let items = self.load_playlist_tracks_ordered(&conn, &id)?;
                Ok(selection_duration(
                    &items,
                    &track_ids,
                    |_| true,
                    LeftOut::NoLength,
                ))
            }
            GetSelectionDurationRequest::UsbPlaylist {
                usb_root,
                id,
                track_ids,
            } => self.usb_selection_duration(usb_root.as_deref(), false, &id, &track_ids),
            GetSelectionDurationRequest::UsbHistory {
                usb_root,
                id,
                track_ids,
            } => self.usb_selection_duration(usb_root.as_deref(), true, &id, &track_ids),
        }
    }

    /// Library rows (the ticked ones, or every row matching the search with
    /// `all_matching`), resolved once, added to each of `playlist_ids`.
    pub fn add_library_selection_to_playlists(
        &self,
        req: AddLibrarySelectionToPlaylistsRequest,
    ) -> BackendResult<AddTracksToPlaylistsData> {
        let conn = self.db.connect()?;
        let playlist_ids = checked_playlist_ids(&conn, &req.playlist_ids)?;
        let track_ids =
            self.resolve_library_selection(&conn, &req.query, &req.track_ids, req.all_matching)?;
        drop(conn);
        // "All matching" asks for whatever matches: all of it resolves.
        let requested = if req.all_matching {
            track_ids.len()
        } else {
            req.track_ids.len()
        };
        self.add_resolved_to_playlists(&playlist_ids, track_ids, requested, Vec::new())
    }

    /// The ticked library rows (or every row, with `all_matching`) under the
    /// current filter, as local track ids. Every visible row is either a real
    /// `tracks` row or a browse-only file that isn't indexed yet (`id ==
    /// file_path`); the latter are indexed so a playlist references a
    /// stable local id, matching what the single-row "+" does. Enumerating
    /// against the filter means a selection spanning pages the user scrolled
    /// past is never lost.
    fn resolve_library_selection(
        &self,
        conn: &rusqlite::Connection,
        query: &str,
        wanted_ids: &[String],
        all_matching: bool,
    ) -> BackendResult<Vec<String>> {
        let visible = self.compute_visible_library_tracks(conn, query)?;

        let wanted: HashSet<&str> = wanted_ids.iter().map(String::as_str).collect();
        let chosen: Vec<&Track> = visible
            .iter()
            .filter(|track| all_matching || wanted.contains(track.id.as_str()))
            .collect();

        let mut track_ids = Vec::<String>::with_capacity(chosen.len());
        for track in chosen {
            if track_id_exists(conn, &track.id)? {
                track_ids.push(track.id.clone());
                continue;
            }
            track_ids.push(super::library::index_listed_file_at(
                conn,
                &track.file_path,
            )?);
        }
        Ok(track_ids)
    }

    /// USB or playlist rows: the candidates, resolved (and materialized)
    /// once, added to each of `playlist_ids`.
    pub fn add_track_candidates_to_playlists(
        &self,
        req: AddTrackCandidatesToPlaylistsRequest,
    ) -> BackendResult<AddTracksToPlaylistsData> {
        let playlist_ids = checked_playlist_ids(&*self.db.connect()?, &req.playlist_ids)?;
        let (track_ids, resolutions) = self.resolve_add_track_candidates(
            &req.tracks,
            req.usb_root.as_deref(),
            req.usb_root_valid,
        )?;
        self.add_resolved_to_playlists(&playlist_ids, track_ids, req.tracks.len(), resolutions)
    }

    /// Local track ids of the candidates that resolve, in order, and each
    /// candidate's resolution.
    fn resolve_add_track_candidates(
        &self,
        tracks: &[AddTrackCandidate],
        usb_root: Option<&str>,
        usb_root_valid: bool,
    ) -> BackendResult<(Vec<String>, Vec<AddTrackCandidateResolution>)> {
        let conn = self.db.connect()?;
        let mut track_ids = Vec::<String>::new();
        let mut resolutions = Vec::<AddTrackCandidateResolution>::with_capacity(tracks.len());
        for candidate in tracks {
            let resolution =
                self.resolve_add_track_candidate(&conn, candidate, usb_root, usb_root_valid)?;
            if let Some(track_id) = resolution.track_id.as_ref() {
                track_ids.push(track_id.clone());
            }
            resolutions.push(resolution);
        }
        Ok((track_ids, resolutions))
    }

    fn add_resolved_to_playlists(
        &self,
        playlist_ids: &[String],
        track_ids: Vec<String>,
        requested: usize,
        resolutions: Vec<AddTrackCandidateResolution>,
    ) -> BackendResult<AddTracksToPlaylistsData> {
        let mut items = Vec::with_capacity(playlist_ids.len());
        for playlist_id in playlist_ids {
            items.push(if track_ids.is_empty() {
                AddTracksToPlaylistData {
                    playlist_id: playlist_id.clone(),
                    added: 0,
                    skipped: 0,
                    unplayable: 0,
                    status_text: String::new(),
                }
            } else {
                self.add_tracks_to_playlist(AddTracksToPlaylistRequest {
                    playlist_id: playlist_id.clone(),
                    track_ids: track_ids.clone(),
                })?
            });
        }
        let status_text = if track_ids.is_empty() {
            String::new()
        } else {
            let conn = self.db.connect()?;
            let added: usize = items.iter().map(|item| item.added).sum();
            let skipped: usize = items.iter().map(|item| item.skipped).sum();
            // The same tracks went to every playlist, so each left out the
            // same ones.
            let unplayable = items.first().map_or(0, |item| item.unplayable);
            log_playlist_add(
                &conn,
                playlist_ids,
                added,
                unplayable,
                format!(
                    "requested={requested} | resolved={} | added={added} | skipped={skipped} | unplayable={unplayable}",
                    track_ids.len()
                ),
            )?
            .render()
        };
        Ok(AddTracksToPlaylistsData {
            requested,
            resolved: track_ids.len(),
            unresolved: requested.saturating_sub(track_ids.len()),
            added: items.iter().map(|item| item.added).sum(),
            skipped: items.iter().map(|item| item.skipped).sum(),
            items,
            resolutions,
            status_text,
        })
    }

    /// Every local playlist in sidebar order, with how many of the selected
    /// tracks it already holds -- what the "Add to…" picker shows.
    pub fn get_playlist_membership(
        &self,
        req: GetPlaylistMembershipRequest,
    ) -> BackendResult<GetPlaylistMembershipData> {
        let selected = req.track_ids.len();
        let requested_counts = req
            .track_ids
            .iter()
            .filter_map(|id| id.as_deref().and_then(crate::utils::non_blank))
            .fold(HashMap::<&str, usize>::new(), |mut counts, id| {
                *counts.entry(id).or_default() += 1;
                counts
            });

        // playlist id -> selected track -> number of entries. Both the
        // selection and a destination playlist may repeat one track, so the
        // picker must compare occurrences rather than merely membership.
        let mut held: HashMap<String, HashMap<String, usize>> = HashMap::new();
        if !requested_counts.is_empty() {
            let conn = self.db.connect()?;
            let mut stmt =
                conn.prepare_cached("SELECT playlist_id, track_id FROM playlist_tracks")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (playlist_id, track_id) = row?;
                if requested_counts.contains_key(track_id.as_str()) {
                    *held
                        .entry(playlist_id)
                        .or_default()
                        .entry(track_id)
                        .or_default() += 1;
                }
            }
        }

        let items = self
            .list_playlists()?
            .items
            .into_iter()
            .map(|playlist| {
                let contained = held.get(&playlist.id).map_or(0, |tracks| {
                    requested_counts
                        .iter()
                        .map(|(track_id, requested)| {
                            tracks
                                .get(*track_id)
                                .copied()
                                .unwrap_or_default()
                                .min(*requested)
                        })
                        .sum()
                });
                let state = if contained == 0 {
                    PlaylistMembershipState::None
                } else if contained >= selected {
                    PlaylistMembershipState::All
                } else {
                    PlaylistMembershipState::Some
                };
                let note_text = match state {
                    PlaylistMembershipState::None => String::new(),
                    PlaylistMembershipState::Some => {
                        tr::playlist_membership_some(contained, selected).render()
                    }
                    PlaylistMembershipState::All => tr::playlist_membership_all().render(),
                };
                PlaylistMembership {
                    playlist_id: playlist.id,
                    name: playlist.name,
                    contained,
                    state,
                    note_text,
                }
            })
            .collect::<Vec<PlaylistMembership>>();
        let ids: Vec<&str> = items.iter().map(|item| item.playlist_id.as_str()).collect();
        let tree = super::playlist_tree::playlist_list_rows(&*self.db.connect()?, &ids)?;
        Ok(GetPlaylistMembershipData { items, tree })
    }

    pub(super) fn resolve_add_track_candidate(
        &self,
        conn: &rusqlite::Connection,
        candidate: &AddTrackCandidate,
        request_usb_root: Option<&str>,
        request_usb_root_valid: bool,
    ) -> BackendResult<AddTrackCandidateResolution> {
        let previous_id = trimmed_string(candidate.track_id.as_deref());
        // A USB-origin candidate carries the absolute path to its on-USB ANLZ
        // bundle; its cues / beat-grid are imported lazily (not during the USB
        // import) so they must be pulled in now, before the track can be
        // exported from this local playlist.
        let usb_anlz = candidate
            .usb_analysis_path
            .as_deref()
            .and_then(crate::utils::non_blank)
            .map(Path::new);

        // The stick's audio file the bundle belongs to.
        let usb_media = candidate
            .file_path
            .as_deref()
            .and_then(crate::utils::non_blank)
            .map(Path::new);

        let usb_origin = add_candidate_is_usb_origin(candidate, request_usb_root);
        if usb_origin {
            // Browsing a USB is read-only, so adding is where a USB track's
            // local row is created (or matched) and linked to this device,
            // and its ANLZ analysis imported.
            if let Some(track_id) =
                self.materialize_usb_add_candidate(candidate, request_usb_root)?
            {
                return Ok(AddTrackCandidateResolution {
                    previous_id,
                    track_id: Some(track_id),
                    resolved_by: ResolvedBy::UsbMaterialized,
                    materialized: true,
                    track: None,
                });
            }
        }

        if let Some(local_track_id) = trimmed_string(candidate.local_track_id.as_deref()) {
            if let Some(path) = usb_anlz
                && track_id_exists(conn, &local_track_id)?
            {
                self.ensure_usb_analysis_imported(&local_track_id, path, usb_media)?;
            }
            return Ok(AddTrackCandidateResolution {
                previous_id,
                track_id: Some(local_track_id),
                resolved_by: ResolvedBy::LocalTrackId,
                materialized: false,
                track: None,
            });
        }

        if let Some(track_id) = previous_id.as_deref()
            && track_id_exists(conn, track_id)?
        {
            if let Some(path) = usb_anlz {
                self.ensure_usb_analysis_imported(track_id, path, usb_media)?;
            }
            return Ok(AddTrackCandidateResolution {
                previous_id: previous_id.clone(),
                track_id: Some(track_id.to_string()),
                resolved_by: ResolvedBy::SelfId,
                materialized: false,
                track: None,
            });
        }

        if usb_origin {
            return Ok(AddTrackCandidateResolution {
                previous_id,
                track_id: None,
                resolved_by: ResolvedBy::UsbOrigin,
                materialized: false,
                track: None,
            });
        }

        let identity = self.resolve_track_identity(ResolveTrackIdentityRequest {
            track_id: previous_id.clone(),
            title: candidate.title.clone(),
            artist: candidate.artist.clone(),
            album: candidate.album.clone(),
            bpm: candidate.bpm,
            file_path: candidate.file_path.clone(),
            file_size_bytes: candidate.file_size_bytes,
            usb_root: candidate
                .usb_root
                .clone()
                .or_else(|| trimmed_string(request_usb_root)),
            usb_root_valid: candidate.usb_root_valid || request_usb_root_valid,
            usb_analysis_path: candidate.usb_analysis_path.clone(),
        })?;

        Ok(AddTrackCandidateResolution {
            previous_id,
            track_id: identity.track_id,
            resolved_by: identity.resolved_by,
            materialized: identity.materialized,
            track: identity.track,
        })
    }

    pub fn remove_tracks_from_playlist(
        &self,
        req: RemoveTracksFromPlaylistRequest,
    ) -> BackendResult<RemoveTracksFromPlaylistData> {
        if req.entry_ids.is_empty() && req.track_ids.is_empty() {
            return Err(BackendError::Internal(
                "entryIds or trackIds must contain at least one id".to_string(),
            ));
        }

        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        ensure_playlist_exists_conn(&tx, &req.playlist_id)?;

        // An entry is a row: removing it leaves the track's other copies
        // alone. `track_ids` is the older, whole-track form: it removes every
        // copy of the track.
        let mut removed = 0usize;
        if !req.entry_ids.is_empty() {
            let mut uniq_entry_ids = req.entry_ids.clone();
            uniq_entry_ids.sort();
            uniq_entry_ids.dedup();
            for entry_id in &uniq_entry_ids {
                removed += tx.execute(
                    "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND id = ?2",
                    params![req.playlist_id, entry_id],
                )?;
            }
        } else {
            let mut uniq_track_ids = req.track_ids.clone();
            uniq_track_ids.sort();
            uniq_track_ids.dedup();
            for track_id in &uniq_track_ids {
                removed += tx.execute(
                    "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND track_id = ?2",
                    params![req.playlist_id, track_id],
                )?;
            }
        }

        let row_ids: Vec<String> = tx
            .prepare(
                "SELECT id FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC, id ASC",
            )?
            .query_map(params![req.playlist_id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        for (idx, row_id) in row_ids.iter().enumerate() {
            tx.execute(
                "UPDATE playlist_tracks SET position = ?1 WHERE id = ?2",
                params![(idx as i64) + 1, row_id],
            )?;
        }

        mark_playlist_updated(&tx, &req.playlist_id, &now())?;

        let status_text =
            tr::playlist_tracks_removed(removed, playlist_name(&tx, &req.playlist_id)?).render();
        tx.commit()?;
        Ok(RemoveTracksFromPlaylistData {
            playlist_id: req.playlist_id,
            removed,
            status_text,
        })
    }

    /// Saves a new track order. A sort (`sortBy`) is the open playlist's column sort, saved
    /// as its order; it is left unsaved, `reordered` 0, while exporting the playlist to the
    /// selected USB couldn't change its order there (`playlist_sort_locked`).
    pub fn reorder_playlist_tracks(
        &self,
        req: ReorderPlaylistTracksRequest,
    ) -> BackendResult<ReorderPlaylistTracksData> {
        let sort_mode = req.move_track_id.is_none() && req.sort_by.is_some();
        if sort_mode {
            let prune_stale = export_prune_stale_setting(&*self.db.connect()?)?;
            let usb_root = self.selected_usb_root();
            if self.playlist_sort_locked(&req.playlist_id, usb_root.as_deref(), prune_stale)? {
                return Ok(ReorderPlaylistTracksData {
                    playlist_id: req.playlist_id,
                    reordered: 0,
                });
            }
        }
        self.save_playlist_track_order(req)
    }

    /// Whether a column sort of `playlist_id` stays a view: exporting it to `usb_root` with
    /// `prune_stale` adds to the USB's playlist of the same name, whose order the export
    /// never changes (`playlist_locks_reorder_on_export`).
    pub(crate) fn playlist_sort_locked(
        &self,
        playlist_id: &str,
        usb_root: Option<&std::path::Path>,
        prune_stale: bool,
    ) -> BackendResult<bool> {
        let Some(usb_root) = usb_root else {
            return Ok(false);
        };
        let conn = self.db.connect()?;
        let Some(name) = find_playlist_name(&conn, playlist_id)? else {
            return Ok(false);
        };
        let folder_path = super::playlist_tree::playlist_folder_path(&conn, playlist_id)?;
        let same_name_exists_on_usb = self
            .usb_playlist_names(usb_root)
            .contains(&name, folder_path.as_deref());
        Ok(super::export::playlist_locks_reorder_on_export(
            prune_stale,
            same_name_exists_on_usb,
        ))
    }

    /// `reorder_playlist_tracks` without the sort lock.
    pub(crate) fn save_playlist_track_order(
        &self,
        req: ReorderPlaylistTracksRequest,
    ) -> BackendResult<ReorderPlaylistTracksData> {
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        ensure_playlist_exists_conn(&tx, &req.playlist_id)?;

        // The playlist's rows in position order, and the row id of each
        // track. A track may repeat, so the row is what moves.
        let mut current_rows: Vec<(String, String)> = Vec::new();
        let mut track_by_row: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        {
            let mut stmt = tx.prepare(
                "SELECT id, track_id FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position ASC",
            )?;
            let rows = stmt.query_map(params![req.playlist_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (row_id, track_id) = row?;
                track_by_row.insert(row_id.clone(), track_id.clone());
                current_rows.push((row_id, track_id));
            }
        }
        let row_ids: Vec<String> = current_rows.iter().map(|(id, _)| id.clone()).collect();

        // Resolve the complete new order, as row ids, from whichever mode the
        // request uses.
        let ordered_row_ids: Vec<String> = if let Some(move_entry) = req.move_entry_id.as_deref() {
            if !track_by_row.contains_key(move_entry) {
                return Err(BackendError::Internal(
                    "moveEntryId is not in this playlist".to_string(),
                ));
            }
            let mut order: Vec<String> = row_ids
                .iter()
                .filter(|id| id.as_str() != move_entry)
                .cloned()
                .collect();
            let insert_at = match req.before_entry_id.as_deref() {
                Some(before) => order
                    .iter()
                    .position(|id| id == before)
                    .unwrap_or(order.len()),
                None => order.len(),
            };
            order.insert(insert_at, move_entry.to_string());
            order
        } else if let Some(move_id) = req.move_track_id.as_deref() {
            // The older, whole-track form: the track's first copy moves.
            let Some(moving) = current_rows
                .iter()
                .find(|(_, track_id)| track_id == move_id)
                .map(|(row_id, _)| row_id.clone())
            else {
                return Err(BackendError::Internal(
                    "moveTrackId is not in this playlist".to_string(),
                ));
            };
            let mut order: Vec<String> = row_ids
                .iter()
                .filter(|id| **id != moving)
                .cloned()
                .collect();
            let insert_at = match req.before_track_id.as_deref() {
                Some(before) => order
                    .iter()
                    .position(|id| track_by_row.get(id).map(String::as_str) == Some(before))
                    .unwrap_or(order.len()),
                None => order.len(),
            };
            order.insert(insert_at, moving);
            order
        } else if req.sort_by.is_some() {
            // The rows the view sorted (`get_playlist_tracks`), so the saved
            // order is the one the user saw. A track's copies are handed out
            // in their current order.
            let mut tracks = self.load_playlist_tracks_ordered(&tx, &req.playlist_id)?;
            TrackSort::new(req.sort_by.as_deref(), req.sort_dir.as_deref()).apply(&mut tracks);
            let mut rows_by_track: std::collections::HashMap<&str, Vec<&str>> =
                std::collections::HashMap::new();
            for (row_id, track_id) in &current_rows {
                rows_by_track
                    .entry(track_id.as_str())
                    .or_default()
                    .push(row_id.as_str());
            }
            let mut order = Vec::with_capacity(current_rows.len());
            for track in &tracks {
                let row_id = rows_by_track
                    .get_mut(track.id.as_str())
                    .and_then(|rows| rows.first().copied())
                    .map(str::to_string)
                    .or_else(|| track.entry_id.clone());
                match row_id {
                    Some(row_id) => order.push(row_id),
                    None => {
                        return Err(BackendError::Internal(format!(
                            "sorted track {} has no playlist row",
                            track.id
                        )));
                    }
                }
                if let Some(rows) = rows_by_track.get_mut(track.id.as_str()) {
                    rows.remove(0);
                }
            }
            order
        } else {
            return Err(BackendError::Internal(
                "reorder_playlist_tracks needs moveEntryId, moveTrackId or sortBy".to_string(),
            ));
        };

        // Two-phase update: `playlist_tracks` has UNIQUE(playlist_id, position),
        // so writing final positions directly can collide mid-transaction with
        // whatever a row currently holds. Shift every row to a disjoint negative
        // range first, then assign the real 1..N positions in a second pass.
        for (idx, row_id) in ordered_row_ids.iter().enumerate() {
            tx.execute(
                "UPDATE playlist_tracks SET position = ?1 WHERE id = ?2",
                params![-((idx as i64) + 1), row_id],
            )?;
        }
        for (idx, row_id) in ordered_row_ids.iter().enumerate() {
            tx.execute(
                "UPDATE playlist_tracks SET position = ?1 WHERE id = ?2",
                params![(idx as i64) + 1, row_id],
            )?;
        }

        mark_playlist_updated(&tx, &req.playlist_id, &now())?;

        tx.commit()?;
        Ok(ReorderPlaylistTracksData {
            playlist_id: req.playlist_id,
            reordered: ordered_row_ids.len(),
        })
    }
}

/// `playlist_ids` without repeats, in order, each an existing playlist.
fn checked_playlist_ids(
    conn: &rusqlite::Connection,
    playlist_ids: &[String],
) -> BackendResult<Vec<String>> {
    let mut seen = HashSet::new();
    let ids: Vec<String> = playlist_ids
        .iter()
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect();
    if ids.is_empty() {
        return Err(BackendError::Internal(
            "playlistIds must contain at least one id".to_string(),
        ));
    }
    for id in &ids {
        ensure_playlist_exists_conn(conn, id)?;
    }
    Ok(ids)
}

pub(super) fn ensure_playlist_exists_conn(
    conn: &rusqlite::Connection,
    playlist_id: &str,
) -> BackendResult<()> {
    if find_playlist_name(conn, playlist_id)?.is_none() {
        return Err(BackendError::NotFound(tr::error_playlist_not_found(
            playlist_id,
        )));
    }

    Ok(())
}

pub(super) fn ensure_playlist_exists(db: &Db, playlist_id: &str) -> BackendResult<()> {
    let conn = db.connect()?;
    ensure_playlist_exists_conn(&conn, playlist_id)
}
