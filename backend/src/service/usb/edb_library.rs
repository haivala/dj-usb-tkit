//! The eDB as the app shows it: its content rows as [`UsbTrack`]s, its
//! playlists with their folder paths, read through `crate::edb`.

use crate::edb::EdbContentRow;
use crate::logging;
use crate::models::UsbTrack;
use crate::service::usb::root::resolve_usb_side_path_lexical_text;
use crate::usb_playlist_path::{PlaylistPath, PlaylistTree};
use crate::utils::counted;
use std::collections::HashMap;
use std::path::Path;

/// What [`read_edb`] reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EdbRead {
    /// Every track (`EdbLibrary::tracks`).
    pub tracks: bool,
    /// The playlists with their tracks (`EdbLibrary::playlists`).
    pub playlists: bool,
    /// Each track's `dateCreated` (`EdbLibrary::date_created`).
    pub date_created: bool,
    /// What each track's rows tell of its cues (`EdbLibrary::cues`).
    pub cues: bool,
    /// Track file, artwork and analysis paths resolved against the USB root
    /// (which looks each one up on disk), instead of as the eDB stores them.
    pub resolve_paths: bool,
}

impl EdbRead {
    /// Everything, paths as stored: what the service caches for the staged eDB.
    pub(crate) const ALL: Self = Self {
        tracks: true,
        playlists: true,
        date_created: true,
        cues: true,
        resolve_paths: false,
    };
}

/// An eDB's tracks and playlists, as [`read_edb`] read them; what it wasn't
/// asked for is empty.
#[derive(Debug, Clone, Default)]
pub(crate) struct EdbLibrary {
    /// Every track, by `content_id`.
    pub tracks: HashMap<u32, UsbTrack>,
    /// The playlists by [`PlaylistPath::display`] ("Folder / Name"; the bare
    /// name at the top level), each with its tracks in order. A playlist may
    /// list a track more than once, and every copy is kept. Playlists that
    /// share a name in the same folder are one, under the first one's id;
    /// a track repeated across them is kept as many times as the playlist
    /// holding the most copies of it.
    ///
    /// [`PlaylistPath::display`]: PlaylistPath::display
    pub playlists: HashMap<String, ExportDbPlaylist>,
    /// The folders (read with the playlists): each one's path (its parent
    /// folders, then its own name) and `sequenceNo`.
    pub folders: Vec<(PlaylistPath, i64)>,
    /// `content_id` -> `dateCreated`, for the tracks that have one.
    pub date_created: HashMap<u32, String>,
    /// By the media path's `usb_path_key`, the tracks known to have cues.
    pub cues: HashMap<String, crate::edb::EdbCueInfo>,
}

impl EdbLibrary {
    /// The same library with its paths resolved against `usb_root`, as a
    /// `resolve_paths` read gives them.
    pub(crate) fn resolved(&self, usb_root: &Path) -> Self {
        Self {
            tracks: self.resolved_tracks(usb_root),
            playlists: self.resolved_playlists(usb_root),
            folders: self.folders.clone(),
            date_created: self.date_created.clone(),
            cues: self.cues.clone(),
        }
    }

    /// The tracks with their paths resolved against `usb_root`.
    pub(crate) fn resolved_tracks(&self, usb_root: &Path) -> HashMap<u32, UsbTrack> {
        self.tracks
            .iter()
            .map(|(id, track)| (*id, resolve_track_paths(track.clone(), usb_root)))
            .collect()
    }

    /// The playlists with their tracks' paths resolved against `usb_root`.
    pub(crate) fn resolved_playlists(&self, usb_root: &Path) -> HashMap<String, ExportDbPlaylist> {
        self.playlists
            .iter()
            .map(|(name, playlist)| {
                (
                    name.clone(),
                    ExportDbPlaylist {
                        playlist_id: playlist.playlist_id,
                        sort_order: playlist.sort_order,
                        path: playlist.path.clone(),
                        tracks: playlist
                            .tracks
                            .iter()
                            .map(|track| resolve_track_paths(track.clone(), usb_root))
                            .collect(),
                    },
                )
            })
            .collect()
    }

    /// The playlists, or `None` when there are none (or they weren't read).
    pub(crate) fn playlists_or_none(&self) -> Option<&HashMap<String, ExportDbPlaylist>> {
        (!self.playlists.is_empty()).then_some(&self.playlists)
    }
}

/// `track` (read with its paths as stored) with them resolved against `usb_root`.
fn resolve_track_paths(mut track: UsbTrack, usb_root: &Path) -> UsbTrack {
    let resolve =
        |path: Option<&str>| path.and_then(|p| resolve_usb_side_path_lexical_text(usb_root, p));
    track.file_path = resolve(track.usb_media_path.as_deref()).unwrap_or_default();
    track.artwork_path = resolve(track.artwork_path.as_deref());
    let analysis = resolve(track.usb_analysis_path_raw.as_deref());
    track.waveform_peaks_path = analysis.clone();
    track.usb_analysis_path = analysis;
    track
}

/// Reads what `what` asks for from an open eDB: the one reader of its tracks
/// and playlists. `None` when the eDB has no readable content or playlist
/// table.
pub(crate) fn read_edb(
    conn: &rusqlite::Connection,
    usb_root: &Path,
    what: EdbRead,
) -> Option<EdbLibrary> {
    let mut library = EdbLibrary::default();
    if !(what.tracks || what.playlists || what.date_created) {
        return Some(library);
    }
    for (content_id, track, date_created) in read_edb_content(conn)? {
        if what.date_created
            && let Some(date) = date_created
        {
            library.date_created.insert(content_id, date);
        }
        if what.tracks || what.playlists {
            library.tracks.insert(content_id, track);
        }
    }
    if what.playlists {
        (library.playlists, library.folders) = read_edb_playlists(conn, &library.tracks)?;
        logging::debug(
            "edb",
            format!(
                "loaded {} from eDB",
                counted(library.playlists.len(), "playlist", "playlists")
            ),
        );
    }
    if what.cues {
        library.cues = crate::edb::read_content_cue_info(conn)
            .unwrap_or_default()
            .into_iter()
            .map(|(path, info)| (crate::service::diagnostics::usb_path_key(&path), info))
            .collect();
    }
    if !what.tracks {
        library.tracks.clear();
    }
    // Resolving looks each path up on disk: only for the tracks returned.
    if what.resolve_paths {
        library = library.resolved(usb_root);
    }
    Some(library)
}

/// Every `content` row as a track (paths as stored), with its `dateCreated`.
fn read_edb_content(conn: &rusqlite::Connection) -> Option<Vec<(u32, UsbTrack, Option<String>)>> {
    let rows = match crate::edb::read_edb_content_rows(conn) {
        Ok(rows) => rows,
        Err(err) => {
            logging::debug("edb", format!("eDB content query failed: {err}"));
            return None;
        }
    };
    let tracks = rows
        .into_iter()
        .map(|row| {
            let date_created = row.date_created.clone();
            (row.content_id, content_track(row), date_created)
        })
        .collect::<Vec<_>>();
    logging::debug(
        "edb",
        format!("loaded {} track rows from eDB content", tracks.len()),
    );
    Some(tracks)
}

/// A `content` row as a track, its paths as stored.
fn content_track(row: EdbContentRow) -> UsbTrack {
    let format_ext = row
        .path
        .as_deref()
        .and_then(crate::audio::format_ext_from_path);
    UsbTrack {
        id: row.content_id.to_string(),
        entry_id: None,
        local_track_id: None,
        // A missing one stays empty: the page shows it in the user's
        // language.
        title: row.title.unwrap_or_default(),
        artist: row.artist.unwrap_or_default(),
        album: row.album,
        year: row.release_year,
        genre: None,
        rating: crate::service::track_metadata::rating_byte(row.rating),
        color_id: crate::service::track_metadata::color_byte(row.color_id),
        track_number: row.track_number,
        bpm: row.bpmx100.map(|v| v as f64 / 100.0),
        key: row.key,
        key_display: None,
        key_color: None,
        file_path: row.path.clone().unwrap_or_default(),
        needs_hydration: false,
        edit_mark: None,
        format_compat: crate::service::format_compat::compute_format_compat(
            format_ext.as_deref(),
            row.sample_rate_hz,
            row.bit_depth,
            None,
            None,
        ),
        format_ext,
        sample_rate_hz: row.sample_rate_hz,
        bit_depth: row.bit_depth,
        bitrate_kbps: None,
        sample_rate_text: None,
        bit_depth_text: None,
        usb_media_path: row.path,
        artwork_data_url: None,
        artwork_path: row.image_path,
        waveform_peaks_path: row.analysis_path.clone(),
        usb_analysis_path: row.analysis_path.clone(),
        usb_analysis_path_raw: row.analysis_path,
        waveform_preview: None,
        duration_ms: row
            .length_seconds
            .filter(|v| *v > 0)
            .map(|v| (v as u64).saturating_mul(1000)),
        duration_text: None,
        file_size_bytes: row.file_size.filter(|size| *size > 0),
    }
}

/// The playlists, each with its tracks from `tracks` in order, keyed as
/// [`EdbLibrary::playlists`] says; and the folders, as
/// [`EdbLibrary::folders`] lists them.
#[allow(clippy::type_complexity)]
fn read_edb_playlists(
    conn: &rusqlite::Connection,
    tracks: &HashMap<u32, UsbTrack>,
) -> Option<(HashMap<String, ExportDbPlaylist>, Vec<(PlaylistPath, i64)>)> {
    let tree_rows = match crate::edb::read_edb_playlist_tree(conn) {
        Ok(rows) => rows,
        Err(err) => {
            logging::debug("edb", format!("eDB playlist query failed: {err:?}"));
            return None;
        }
    };
    let tree = PlaylistTree::new(&tree_rows);
    let playlist_rows = tree_rows
        .iter()
        .filter(|row| !row.is_folder)
        .map(|row| (i64::from(row.id), tree.path(row), i64::from(row.sort_order)))
        .collect::<Vec<_>>();
    let folders = tree_rows
        .iter()
        .filter(|row| row.is_folder)
        .map(|row| (tree.path(row), i64::from(row.sort_order)))
        .collect::<Vec<_>>();

    let content_by_playlist = crate::edb::read_edb_playlist_content(conn).unwrap_or_default();

    let mut out = HashMap::<String, ExportDbPlaylist>::new();
    for (playlist_id, path, sort_order) in playlist_rows {
        let existing = out
            .entry(path.display())
            .or_insert_with(|| ExportDbPlaylist {
                playlist_id,
                sort_order,
                path,
                tracks: Vec::new(),
            });
        if sort_order < existing.sort_order
            || (sort_order == existing.sort_order && playlist_id < existing.playlist_id)
        {
            existing.playlist_id = playlist_id;
            existing.sort_order = sort_order;
        }
        // A playlist may hold the same track more than once. Keep every
        // copy; when same-name playlists merge, take the highest copy count
        // per track so shared members are not duplicated by the merge.
        let mut counts = existing.tracks.iter().map(|track| track.id.clone()).fold(
            HashMap::<String, usize>::new(),
            |mut counts, id| {
                *counts.entry(id).or_default() += 1;
                counts
            },
        );
        let content_ids = content_by_playlist
            .get(&playlist_id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut seen_in_playlist = HashMap::<String, usize>::new();
        for content_id in content_ids {
            let Some(track) = u32::try_from(*content_id)
                .ok()
                .and_then(|id| tracks.get(&id))
            else {
                continue;
            };
            let occurrence = seen_in_playlist.entry(track.id.clone()).or_default();
            *occurrence += 1;
            if *occurrence > counts.get(&track.id).copied().unwrap_or(0) {
                existing.tracks.push(track.clone());
                *counts.entry(track.id.clone()).or_default() += 1;
            }
        }
    }
    Some((out, folders))
}

#[derive(Debug, Clone)]
pub(crate) struct ExportDbPlaylist {
    pub playlist_id: i64,
    pub sort_order: i64,
    /// Its folders and name in the eDB's playlist tree.
    pub path: PlaylistPath,
    pub tracks: Vec<UsbTrack>,
}
