//! Write the Engine DJ library for a USB from what is already on it: tracks
//! and playlists from the PDB and the eDB merged (or the one the stick has),
//! beat grid, cues and waveform from each
//! track's ANLZ bundle, artwork from `PIONEER/Artwork`. Rebuilds `m.db`
//! every time; keeps the player's history (`hm.db`) and the track ids it
//! refers to. When the app's media library knows the track, its local
//! analysis bundle and artwork are preferred over the stick's copies.
//! Format layer: [`enginedb`].

use super::BackendService;
use super::cues::{DEFAULT_HOTCUE_COLOR_ID, collapse_anlz_cues, palette_entry};
use super::engine_local_sources::{EngineLocalSources, LocalEngineSource};
use super::key_notation::camelot_position;
use super::usb::identity::{read_usb_engine_firmware, read_usb_engine_library};
use super::usb::staging;
use crate::anlz::anlz_chunk_payload;
use crate::anlz::pqtz_beats;
use crate::error::{BackendError, BackendResult};
use crate::i18n::Text;
use crate::i18n::tr;
use crate::logging::{self, Level};
use crate::models::{DiagCheck, DiagSection, DiagStatus, EngineFirmware, TrackCue, WarningEntry};
use crate::pdb::reader::{
    ParsedPdb, PdbPlaylistEntryRow, PdbPlaylistTreeRow, PdbTrackRow, parse_pdb_bytes,
};
use crate::service::diagnostics::usb_path_key;
use crate::service::export_helpers::artwork_size_variants;
use crate::service::usb::root::resolve_usb_side_path;
use crate::service::usb::text::canonicalize_playlist_name;
use enginedb::{
    EngineAlbumArt, EngineCue, EngineLibrary, EnginePlaylist, EngineTrack, GridMarker,
    HOT_CUE_SLOTS, OVERVIEW_ENTRIES, SchemaVersion, engine_db_dir, engine_key_from_camelot,
    engine_m_db_path, ensure_aux_dbs, read_pdb_import_counter, read_previous_library,
    read_schema_version, write_engine_m_db,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// `AlbumArt` row for tracks without artwork (every track points at a row,
/// as on a device-written library).
const NO_ART_ID: i64 = 1;

/// What [`rebuild_engine_library`] wrote.
#[derive(Debug, Clone)]
pub struct EngineLibrarySummary {
    pub tracks: usize,
    /// Tracks written with a beat grid and waveform (the player analyzes the
    /// rest on load).
    pub analyzed_tracks: usize,
    pub playlists: usize,
    pub warnings: Vec<WarningEntry>,
}

impl BackendService {
    /// Rebuild the Engine DJ library after anything rewrote `export.pdb` or an
    /// ANLZ bundle, when the stick's setting is on ([`read_usb_engine_library`]).
    /// Every PDB write bumps its sequence, and a library left on the old one is
    /// stale or re-imported by the player. The rekordbox side is already
    /// written by then, so a failure only warns.
    pub(crate) fn refresh_engine_library(&self, usb_root: &Path) -> Vec<WarningEntry> {
        if !read_usb_engine_library(usb_root) {
            return Vec::new();
        }
        let local = self.local_engine_sources();
        write_engine_library_logged_with_local(usb_root, local.as_ref())
    }

    fn local_engine_sources(&self) -> Option<EngineLocalSources> {
        let conn = self.db.connect().ok()?;
        EngineLocalSources::load(&conn, &self.db.data_dir()).ok()
    }

    /// Rebuild the stick's Engine library, preferring the app's local
    /// analysis bundles and artwork for tracks in the media library.
    pub(crate) fn rebuild_engine_library_with_local_sources(
        &self,
        usb_root: &Path,
    ) -> BackendResult<EngineLibrarySummary> {
        let local = self.local_engine_sources();
        rebuild_engine_library_with_local(usb_root, local.as_ref())
    }

    /// Health & Diagnostics section, by the stick's setting: off, a passing
    /// note (so Pioneer-only users aren't warned); on, whether the library is
    /// written for the PDB the stick has. Not written yet or out of date is
    /// a warning the next export clears, or "Write Engine DJ Library Now".
    pub(crate) fn engine_library_section(&self, usb_root: &Path) -> DiagSection {
        let enabled = read_usb_engine_library(usb_root);
        let status = engine_library_status(usb_root);
        let checks = match (enabled, status) {
            (false, None) => vec![DiagCheck::new(
                tr::diagnostics_check_engine_missing(),
                DiagStatus::Pass,
                tr::diagnostics_check_engine_missing_detail(),
            )],
            (false, Some(_)) => vec![DiagCheck::new(
                tr::diagnostics_check_engine_upkeep(),
                DiagStatus::Pass,
                tr::diagnostics_check_engine_upkeep_off(),
            )],
            (true, None) => vec![DiagCheck::new(
                tr::diagnostics_check_engine_sync(),
                DiagStatus::Warn,
                tr::diagnostics_check_engine_not_written(),
            )],
            (true, Some(status)) => vec![
                DiagCheck::new(
                    tr::diagnostics_check_engine_upkeep(),
                    DiagStatus::Pass,
                    tr::diagnostics_check_engine_upkeep_on(),
                ),
                engine_version_check(usb_root, status.schema),
                match (status.library_counter, status.pdb_sequence) {
                    (None, None) => DiagCheck::new(
                        tr::diagnostics_check_engine_sync(),
                        DiagStatus::Pass,
                        tr::diagnostics_check_engine_sync_no_pdb(),
                    ),
                    (Some(library), Some(pdb)) if library == i64::from(pdb) => DiagCheck::new(
                        tr::diagnostics_check_engine_sync(),
                        DiagStatus::Pass,
                        tr::diagnostics_check_engine_sync_ok(pdb),
                    ),
                    (library, pdb) => DiagCheck::new(
                        tr::diagnostics_check_engine_sync(),
                        DiagStatus::Warn,
                        tr::diagnostics_check_engine_sync_behind(
                            library.map_or_else(|| "?".to_string(), |n| n.to_string()),
                            pdb.map_or_else(|| "?".to_string(), |n| n.to_string()),
                        ),
                    ),
                },
            ],
        };
        let worst = DiagStatus::of_checks(&checks);
        DiagSection {
            key: "",
            title: "Engine DJ Library".into(),
            status: worst,
            checks,
            counts: None,
        }
    }
}

/// [`rebuild_engine_library`], its outcome in the Event Log and returned,
/// with the app's media library available as a local source for analysis
/// bundles and artwork.
pub(crate) fn write_engine_library_logged_with_local(
    usb_root: &Path,
    local: Option<&EngineLocalSources>,
) -> Vec<WarningEntry> {
    match rebuild_engine_library_with_local(usb_root, local) {
        Ok(summary) => {
            let mut warnings = summary.warnings;
            warnings.push(logging::log_text(
                Level::Info,
                "engine-export",
                "engine.library-written",
                &tr::export_engine_written(
                    summary.tracks,
                    summary.analyzed_tracks,
                    summary.playlists,
                ),
            ));
            warnings
        }
        Err(err) => vec![logging::log_text(
            Level::Warn,
            "engine-export",
            "engine.library-skipped",
            &tr::export_engine_not_written(&err),
        )],
    }
}

/// An Engine library on a USB, against the `export.pdb` next to it.
pub(crate) struct EngineLibraryStatus {
    pub library_counter: Option<i64>,
    pub pdb_sequence: Option<u32>,
    /// The library's schema version; `None` when it can't be read.
    pub schema: Option<(i64, i64, i64)>,
}

/// Whether the library on the stick is for the Engine DJ versions the stick
/// is set to. In Automatic it always is: the setting follows the library.
fn engine_version_check(usb_root: &Path, written: Option<(i64, i64, i64)>) -> DiagCheck {
    let written =
        written.map(|(major, minor, patch)| SchemaVersion::for_existing(major, minor, patch));
    let wanted = match read_usb_engine_firmware(usb_root) {
        EngineFirmware::Auto => written,
        _ => Some(engine_schema(usb_root)),
    };
    match (written, wanted) {
        (Some(written), Some(wanted)) if written.major() != wanted.major() => DiagCheck::new(
            tr::ui_usb_engine_firmware(),
            DiagStatus::Warn,
            tr::diagnostics_check_engine_version_other(
                engine_players(written).render(),
                engine_players(wanted).render(),
            ),
        ),
        (Some(written), _) => DiagCheck::new(
            tr::ui_usb_engine_firmware(),
            DiagStatus::Pass,
            tr::diagnostics_check_engine_version_ok(engine_players(written).render()),
        ),
        (None, _) => DiagCheck::new(
            tr::ui_usb_engine_firmware(),
            DiagStatus::Warn,
            tr::diagnostics_check_engine_version_other(
                "?".to_string(),
                engine_players(engine_schema(usb_root)).render(),
            ),
        ),
    }
}

/// `None` when the USB has no Engine library (`Database2/m.db`).
pub(crate) fn engine_library_status(usb_root: &Path) -> Option<EngineLibraryStatus> {
    let m_db = engine_m_db_path(usb_root);
    if !m_db.is_file() {
        return None;
    }
    let pdb_sequence = staging::UsbDatabases::present(usb_root)
        .ok()
        .flatten()
        .and_then(|databases| databases.pdb().map(Path::to_path_buf))
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| crate::pdb::file::seqdb(&bytes));
    Some(EngineLibraryStatus {
        library_counter: read_pdb_import_counter(&m_db),
        pdb_sequence,
        schema: read_schema_version(&m_db),
    })
}

/// The schema version the stick's library is written in, by its setting
/// ([`read_usb_engine_firmware`]): in Automatic, the one for the library
/// already on the stick, so a library a player converted stays converted and
/// one written for older players stays readable to them.
pub(crate) fn engine_schema(usb_root: &Path) -> SchemaVersion {
    match read_usb_engine_firmware(usb_root) {
        EngineFirmware::Engine41 => SchemaVersion::V3_0_2,
        EngineFirmware::Engine3 => SchemaVersion::V2_21_0,
        EngineFirmware::Auto => read_schema_version(&engine_m_db_path(usb_root))
            .map_or(SchemaVersion::LATEST, |(major, minor, patch)| {
                SchemaVersion::for_existing(major, minor, patch)
            }),
    }
}

/// The Engine DJ versions that read `schema`.
fn engine_players(schema: SchemaVersion) -> Text {
    if schema.major() >= 3 {
        tr::ui_usb_engine_firmware_new()
    } else {
        tr::ui_usb_engine_firmware_old()
    }
}

/// The line under the stick's Engine DJ version choice: what it writes.
pub(crate) fn engine_firmware_hint(usb_root: &Path) -> Text {
    match read_usb_engine_firmware(usb_root) {
        EngineFirmware::Auto => match read_schema_version(&engine_m_db_path(usb_root)) {
            Some(_) => tr::usb_engine_firmware_auto_found(engine_players(engine_schema(usb_root))),
            None => tr::usb_engine_firmware_auto_new(),
        },
        EngineFirmware::Engine41 => tr::usb_engine_firmware_new_hint(),
        EngineFirmware::Engine3 => tr::usb_engine_firmware_old_hint(),
    }
}

/// Regenerate `Engine Library/Database2/m.db` (and any missing companion
/// databases) from the USB's rekordbox export: the PDB and the eDB merged,
/// or the one the stick has. Creates neither database.
pub fn rebuild_engine_library(usb_root: &Path) -> BackendResult<EngineLibrarySummary> {
    rebuild_engine_library_with_local(usb_root, None)
}

/// [`rebuild_engine_library`] with local library sources; rows it cannot
/// match read their bundle and artwork from the USB as before.
pub(crate) fn rebuild_engine_library_with_local(
    usb_root: &Path,
    local: Option<&EngineLocalSources>,
) -> BackendResult<EngineLibrarySummary> {
    let mut warnings = Vec::<WarningEntry>::new();
    let (pdb, pdb_sequence) = engine_source(usb_root, &mut warnings)?;

    let db_dir = engine_db_dir(usb_root);
    let schema = engine_schema(usb_root);
    let previous = read_previous_library(&engine_m_db_path(usb_root)).unwrap_or_default();
    let db_uuid = if previous.db_uuid.is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        previous.db_uuid.clone()
    };

    let mut next_id = previous.track_seq + 1;
    let mut art = ArtCollector::new(usb_root);
    let mut engine_ids = HashMap::<u32, i64>::new();
    let mut tracks = Vec::with_capacity(pdb.tracks.len());
    let mut pdb_tracks: Vec<&PdbTrackRow> = pdb.tracks.iter().collect();
    pdb_tracks.sort_by_key(|t| t.id);
    for row in pdb_tracks {
        let rel = row.track_file_path.trim().trim_start_matches('/');
        if rel.is_empty() || engine_ids.contains_key(&row.id) {
            continue;
        }
        let path = format!("../{rel}");
        let id = match previous.track_ids_by_path.get(&path) {
            Some(id) => *id,
            None => {
                next_id += 1;
                next_id - 1
            }
        };
        engine_ids.insert(row.id, id);
        let local_source = local.and_then(|sources| sources.find(&pdb, row));
        let mut track = engine_track(usb_root, &pdb, row, id, path, local_source.as_ref());
        track.album_art_id = Some(
            art.id_for(
                &pdb,
                row.artwork_id,
                local_source
                    .as_ref()
                    .and_then(|source| source.artwork.as_deref()),
            ),
        );
        track.played = previous.played_by_path.get(&track.path).cloned();
        tracks.push(track);
    }
    if engine_ids.len() != engine_ids.values().collect::<HashSet<_>>().len() {
        return Err(BackendError::Internal(
            "two USB tracks share one file path".into(),
        ));
    }

    let analyzed_tracks = tracks.iter().filter(|t| t.is_analyzed()).count();
    if analyzed_tracks < tracks.len() {
        warnings.push(logging::log_text(
            Level::Warn,
            "engine-export",
            "engine.tracks-without-analysis",
            &tr::export_engine_tracks_without_analysis(
                tracks.len() - analyzed_tracks,
                tracks.len(),
            ),
        ));
    }

    let playlists = engine_playlists(&pdb, &engine_ids);
    let library = EngineLibrary {
        schema,
        db_uuid,
        pdb_sequence,
        current_played_indicator: previous.current_played_indicator,
        track_id_floor: previous.track_seq + 1,
        tracks,
        playlists,
        album_art: art.into_rows(),
    };
    write_engine_m_db(&db_dir, &library)?;
    ensure_aux_dbs(&db_dir, &library.db_uuid, schema)?;

    Ok(EngineLibrarySummary {
        tracks: library.tracks.len(),
        analyzed_tracks,
        playlists: library.playlists.len(),
        warnings,
    })
}

/// What the Engine library is built from: the PDB and the eDB merged (a
/// track or playlist in both comes from the PDB, see [`merge_edb_into_pdb`]),
/// or the one the stick has. With a PDB, its header sequence too.
fn engine_source(
    usb_root: &Path,
    warnings: &mut Vec<WarningEntry>,
) -> BackendResult<(ParsedPdb, Option<u32>)> {
    let databases = staging::UsbDatabases::of(usb_root)?;
    let pdb = match databases.pdb() {
        Some(path) => {
            let bytes = std::fs::read(path)?;
            let sequence = crate::pdb::file::seqdb(&bytes)
                .ok_or_else(|| BackendError::Internal("export.pdb is too short".into()))?;
            Some((parse_pdb_bytes(&bytes)?, sequence))
        }
        None => None,
    };
    // An eDB that can't be opened is left out (the open logged why).
    let edb = databases
        .open_edb(warnings)
        .map(|conn| crate::edb::edb_as_parsed_pdb(&conn))
        .transpose()?;
    match (pdb, edb) {
        (Some((pdb, sequence)), Some(edb)) => Ok((merge_edb_into_pdb(pdb, &edb), Some(sequence))),
        (Some((pdb, sequence)), None) => Ok((pdb, Some(sequence))),
        (None, Some(edb)) => Ok((edb, None)),
        (None, None) => Err(BackendError::NotFound(tr::usb_error_no_player_database())),
    }
}

/// Ids for names (artists, albums, ...) in one id space: an existing name
/// keeps its id, a new one gets the next free id.
struct NameIds<'m> {
    map: &'m mut HashMap<u32, String>,
    by_name: HashMap<String, u32>,
    next: u32,
}

impl<'m> NameIds<'m> {
    fn new(map: &'m mut HashMap<u32, String>) -> Self {
        let by_name = map.iter().map(|(id, name)| (name.clone(), *id)).collect();
        let next = map.keys().max().copied().unwrap_or(0) + 1;
        Self { map, by_name, next }
    }

    /// The id of `name` (0 for none).
    fn id(&mut self, name: Option<&String>) -> u32 {
        let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
            return 0;
        };
        if let Some(id) = self.by_name.get(name) {
            return *id;
        }
        let id = self.next;
        self.next += 1;
        self.map.insert(id, name.clone());
        self.by_name.insert(name.clone(), id);
        id
    }
}

/// Each playlist tree row's path of canonical names from the root, folders
/// marked, so a playlist in both databases is found by where it sits.
fn playlist_paths(tree: &[PdbPlaylistTreeRow]) -> HashMap<u32, String> {
    let rows = tree
        .iter()
        .map(|row| (row.id, row))
        .collect::<HashMap<_, _>>();
    let mut out = HashMap::new();
    for row in tree {
        let mut parts = Vec::new();
        let mut current = Some(row);
        // Bounded: a parent loop in a broken tree ends the walk.
        for _ in 0..64 {
            let Some(at) = current else { break };
            parts.push(format!(
                "{}{}",
                if at.is_folder { "+" } else { "-" },
                canonicalize_playlist_name(&at.name)
            ));
            current = (at.parent_id != 0 && at.parent_id != at.id)
                .then(|| rows.get(&at.parent_id).copied())
                .flatten();
        }
        parts.reverse();
        out.insert(row.id, parts.join("/"));
    }
    out
}

/// Adds to `merged` (the PDB) what only the eDB has: tracks by file path,
/// with their names, key and artwork; playlists and folders by their place
/// in the tree, after the PDB's own at each level; and in a playlist both
/// have, the eDB's tracks the PDB's list lacks, after its own.
fn merge_edb_into_pdb(mut merged: ParsedPdb, edb: &ParsedPdb) -> ParsedPdb {
    let mut by_path = merged
        .tracks
        .iter()
        .map(|t| (usb_path_key(&t.track_file_path), t.id))
        .collect::<HashMap<_, _>>();
    let mut next_track = merged.tracks.iter().map(|t| t.id).max().unwrap_or(0);
    let mut track_ids = HashMap::<u32, u32>::new();
    {
        let mut artists = NameIds::new(&mut merged.artists);
        let mut albums = NameIds::new(&mut merged.albums);
        let mut genres = NameIds::new(&mut merged.genres);
        let mut labels = NameIds::new(&mut merged.labels);
        let mut keys = NameIds::new(&mut merged.keys);
        let mut artworks = NameIds::new(&mut merged.artworks);
        for row in &edb.tracks {
            let key = usb_path_key(&row.track_file_path);
            if key.is_empty() {
                continue;
            }
            if let Some(id) = by_path.get(&key) {
                track_ids.insert(row.id, *id);
                continue;
            }
            next_track += 1;
            merged.tracks.push(PdbTrackRow {
                id: next_track,
                artist_id: artists.id(edb.artists.get(&row.artist_id)),
                composer_id: artists.id(edb.artists.get(&row.composer_id)),
                remixer_id: artists.id(edb.artists.get(&row.remixer_id)),
                album_id: albums.id(edb.albums.get(&row.album_id)),
                genre_id: genres.id(edb.genres.get(&row.genre_id)),
                label_id: labels.id(edb.labels.get(&row.label_id)),
                key_id: keys.id(edb.keys.get(&row.key_id)),
                artwork_id: artworks.id(edb.artworks.get(&row.artwork_id)),
                ..row.clone()
            });
            by_path.insert(key, next_track);
            track_ids.insert(row.id, next_track);
        }
    }

    let merged_paths = playlist_paths(&merged.playlist_tree)
        .into_iter()
        .map(|(id, path)| (path, id))
        .collect::<HashMap<_, _>>();
    let edb_paths = playlist_paths(&edb.playlist_tree);
    let mut next_playlist = merged.playlist_tree.iter().map(|r| r.id).max().unwrap_or(0);
    let mut playlist_ids = HashMap::<u32, u32>::new();
    // Parents before children: a shorter path is never deeper.
    let mut edb_rows = edb.playlist_tree.iter().collect::<Vec<_>>();
    edb_rows.sort_by_key(|row| {
        (
            edb_paths.get(&row.id).map_or(0, |p| p.matches('/').count()),
            row.sort_order,
            row.id,
        )
    });
    // After the PDB's own lists at the same level, in the eDB's order.
    const AFTER_PDB_LISTS: u32 = 1 << 20;
    for row in edb_rows {
        if let Some(id) = edb_paths.get(&row.id).and_then(|p| merged_paths.get(p)) {
            playlist_ids.insert(row.id, *id);
            continue;
        }
        next_playlist += 1;
        merged.playlist_tree.push(PdbPlaylistTreeRow {
            id: next_playlist,
            parent_id: playlist_ids.get(&row.parent_id).copied().unwrap_or(0),
            sort_order: AFTER_PDB_LISTS.saturating_add(row.sort_order),
            is_folder: row.is_folder,
            name: row.name.clone(),
        });
        playlist_ids.insert(row.id, next_playlist);
    }

    let mut listed = HashMap::<u32, (HashMap<u32, usize>, u32)>::new();
    for entry in &merged.playlist_entries {
        let (tracks, last) = listed.entry(entry.playlist_id).or_default();
        *tracks.entry(entry.track_id).or_default() += 1;
        *last = (*last).max(entry.entry_index);
    }
    let mut edb_entries = edb.playlist_entries.iter().collect::<Vec<_>>();
    edb_entries.sort_by_key(|e| (e.playlist_id, e.entry_index));
    for entry in edb_entries {
        let (Some(playlist_id), Some(track_id)) = (
            playlist_ids.get(&entry.playlist_id).copied(),
            track_ids.get(&entry.track_id).copied(),
        ) else {
            continue;
        };
        let (tracks, last) = listed.entry(playlist_id).or_default();
        if let Some(remaining) = tracks.get_mut(&track_id)
            && *remaining > 0
        {
            *remaining -= 1;
            continue;
        }
        *last += 1;
        merged.playlist_entries.push(PdbPlaylistEntryRow {
            entry_index: *last,
            track_id,
            playlist_id,
        });
    }
    merged
}

fn engine_track(
    usb_root: &Path,
    pdb: &ParsedPdb,
    row: &PdbTrackRow,
    id: i64,
    path: String,
    local: Option<&LocalEngineSource>,
) -> EngineTrack {
    let name = |map: &HashMap<u32, String>, id: u32| {
        map.get(&id)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    // The device's own import names the file after the path, not the PDB filename slot, which
    // `sanitize_metadata` may have shortened (dropping characters of a far-off script).
    let filename = path.rsplit('/').next().unwrap_or_default().to_string();
    let sample_rate = row.sample_rate_hz.map(f64::from);
    let sample_count = sample_rate
        .zip(row.duration_seconds)
        .map(|(rate, secs)| (rate * f64::from(secs)).round() as i64);
    let key = name(&pdb.keys, row.key_id)
        .and_then(|k| camelot_position(&k))
        .and_then(|(number, minor)| engine_key_from_camelot(number, minor));

    let mut track = EngineTrack {
        id,
        file_type: Path::new(&path)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase()),
        path,
        filename,
        title: Some(row.title.clone()).filter(|t| !t.is_empty()),
        artist: name(&pdb.artists, row.artist_id),
        album: name(&pdb.albums, row.album_id),
        genre: name(&pdb.genres, row.genre_id),
        comment: row.dj_comment.clone(),
        label: name(&pdb.labels, row.label_id),
        composer: name(&pdb.artists, row.composer_id),
        remixer: name(&pdb.artists, row.remixer_id),
        year: row.release_year.map(i64::from),
        length_seconds: row.duration_seconds.map(i64::from),
        bitrate_kbps: row.bitrate_kbps.map(i64::from),
        file_bytes: row.file_size_bytes.map(i64::from),
        bpm: (row.tempo_x100 > 0).then(|| f64::from(row.tempo_x100) / 100.0),
        key,
        rating: i64::from(row.rating.min(5)) * 20,
        date_added: row.date_added.as_deref().and_then(date_to_epoch),
        sample_rate,
        sample_count,
        hot_cues: vec![None; HOT_CUE_SLOTS],
        ..EngineTrack::default()
    };

    let Some((dat, ext)) = read_analysis(usb_root, row, local) else {
        return track;
    };
    if let Some(count) = sample_rate.and_then(|rate| detail_sample_count(&ext, rate)) {
        track.sample_count = Some(count);
    }
    let (Some(rate), Some(count)) = (sample_rate, track.sample_count) else {
        return track;
    };
    let beats = pqtz_beats(&dat);
    if let Some(beats) = &beats {
        track.grid = engine_grid(beats, rate, count);
    }
    track.overview = overview_from_ext(&ext);

    let cues = collapse_anlz_cues(if ext.is_empty() { &dat } else { &ext });
    // Unrounded, as the device converts them.
    let to_samples = |ms: u32| f64::from(ms) * rate / 1000.0;
    for (slot, cue) in cues
        .iter()
        .filter(|c| c.is_hot())
        .take(HOT_CUE_SLOTS)
        .enumerate()
    {
        track.hot_cues[slot] = Some(EngineCue {
            label: cue
                .name
                .clone()
                .unwrap_or_else(|| format!("Cue {}", slot + 1)),
            sample_offset: to_samples(cue.position_ms),
            argb: engine_cue_argb(cue),
        });
    }
    // Where the player parks on load: the playback-start cue, else the first
    // memory cue, else the first beat.
    track.main_cue = cues
        .iter()
        .find(|c| c.playback_start)
        .or_else(|| cues.iter().find(|c| c.memory))
        .map(|c| to_samples(c.position_ms))
        .or_else(|| {
            beats
                .as_ref()
                .and_then(|b| b.first().copied())
                .map(|(_, _, ms)| to_samples(ms))
        });
    track
}

/// The track's ANLZ bundle: the local library copy when it has one, else
/// the stick's. Local bytes are used only when the `.DAT` is present; a
/// missing local copy falls back to the USB.
fn read_analysis(
    usb_root: &Path,
    row: &PdbTrackRow,
    local: Option<&LocalEngineSource>,
) -> Option<(Vec<u8>, Vec<u8>)> {
    if let Some(files) = local.and_then(|source| source.analysis.as_ref()) {
        let dat = std::fs::read(&files.dat).unwrap_or_default();
        if !dat.is_empty() {
            let ext = std::fs::read(&files.ext).unwrap_or_default();
            return Some((dat, ext));
        }
    }
    let dat_path = resolve_usb_side_path(usb_root, &row.anlz_path)?;
    let dat = std::fs::read(&dat_path).unwrap_or_default();
    let ext = std::fs::read(dat_path.with_extension("EXT")).unwrap_or_default();
    Some((dat, ext))
}

/// The track's length in samples from the `.EXT`'s `PWV3` detail waveform,
/// which has `ceil(seconds × 150)` one-byte entries (at least 400), so it
/// is exact to 1/150 s where the PDB has whole seconds only.
fn detail_sample_count(ext: &[u8], rate: f64) -> Option<i64> {
    let entries = anlz_chunk_payload(ext, b"PWV3")?.len();
    (entries > 400).then(|| (entries as f64 / 150.0 * rate).round() as i64)
}

/// The rekordbox palette colour as ARGB. A Mixstream Pro snaps some colours
/// to its own palette on import; those use its values.
fn engine_cue_argb(cue: &TrackCue) -> [u8; 4] {
    let rgb = cue
        .color_id
        .and_then(palette_entry)
        .or_else(|| palette_entry(DEFAULT_HOTCUE_COLOR_ID))
        .map_or((0x4E, 0xB6, 0x48), |e| e.rgb);
    let (r, g, b) = match rgb {
        (0xE1, 0x24, 0x24) => (0xE1, 0x25, 0x25),
        (0x2A, 0x5B, 0xD8) => (0x2F, 0x5F, 0xD9),
        other => other,
    };
    [0xFF, r, g, b]
}

/// `PQTZ` beats (bar position 1-4, tempo x100, ms) as Engine grid markers:
/// one per tempo change, the first moved back to at or before the track
/// start and a closing one at or after its end, as Engine's own grids are.
/// Engine counts beats from 0 with the downbeat on multiples of 4.
fn engine_grid(beats: &[(u16, u16, u32)], rate: f64, sample_count: i64) -> Vec<GridMarker> {
    let Some(&(first_number, _, _)) = beats.first() else {
        return Vec::new();
    };
    let time = |i: usize| f64::from(beats[i].2) * rate / 1000.0;
    let first_beat_number = i64::from(first_number.clamp(1, 4)) - 1;
    let last = beats.len() - 1;
    let starts: Vec<usize> = (0..beats.len())
        .filter(|&i| i == 0 || beats[i].1 != beats[i - 1].1)
        .collect();

    let mut markers = Vec::with_capacity(starts.len() + 1);
    let mut intervals = Vec::with_capacity(starts.len());
    for (j, &start) in starts.iter().enumerate() {
        let end = starts.get(j + 1).copied().unwrap_or(last);
        let interval = if end > start {
            (time(end) - time(start)) / (end - start) as f64
        } else {
            60.0 * rate * 100.0 / f64::from(beats[start].1)
        };
        if !interval.is_finite() || interval <= 0.0 {
            return Vec::new();
        }
        intervals.push(interval);
        markers.push(GridMarker {
            sample_offset: time(start),
            beat_number: first_beat_number + start as i64,
            beats_until_next: (end - start) as i32,
        });
    }

    // Close past both the last beat and the end of the track.
    let interval = intervals[intervals.len() - 1];
    let tail = markers.last_mut().expect("at least one marker");
    let to_end = ((sample_count as f64 - tail.sample_offset) / interval).ceil() as i32;
    tail.beats_until_next = to_end.max(tail.beats_until_next + 1);
    let closing = GridMarker {
        sample_offset: tail.sample_offset + f64::from(tail.beats_until_next) * interval,
        beat_number: tail.beat_number + i64::from(tail.beats_until_next),
        beats_until_next: 0,
    };
    markers.push(closing);

    // Open at or before the track start.
    let head = &mut markers[0];
    if head.sample_offset > 0.0 {
        let back = (head.sample_offset / intervals[0]).ceil() as i32;
        head.sample_offset -= f64::from(back) * intervals[0];
        head.beat_number -= i64::from(back);
        head.beats_until_next += back;
    }
    markers
}

/// The `.EXT`'s `PWV4` colour preview (1200 entries; bytes 3/4/5 are the
/// low/mid/high bands, 0-127) as Engine's 1024-entry 0-255 overview.
fn overview_from_ext(ext: &[u8]) -> Option<Vec<[u8; 3]>> {
    let payload = anlz_chunk_payload(ext, b"PWV4")?;
    let (entries, _) = payload.as_chunks::<6>();
    if entries.len() < OVERVIEW_ENTRIES / 4 {
        return None;
    }
    let n = entries.len();
    let overview: Vec<[u8; 3]> = (0..OVERVIEW_ENTRIES)
        .map(|i| {
            let start = i * n / OVERVIEW_ENTRIES;
            let end = ((i + 1) * n / OVERVIEW_ENTRIES).max(start + 1).min(n);
            let mut out = [0u8; 3];
            for entry in &entries[start..end] {
                for band in 0..3 {
                    let value = (u16::from(entry[3 + band].min(127)) * 2) as u8;
                    out[band] = out[band].max(value);
                }
            }
            out
        })
        .collect();
    overview.iter().any(|e| e != &[0; 3]).then_some(overview)
}

/// The PDB playlist tree as Engine lists: parents first, siblings in
/// rekordbox order, names made unique per parent (Engine requires it).
fn engine_playlists(pdb: &ParsedPdb, engine_ids: &HashMap<u32, i64>) -> Vec<EnginePlaylist> {
    let mut children: HashMap<u32, Vec<_>> = HashMap::new();
    for row in &pdb.playlist_tree {
        children.entry(row.parent_id).or_default().push(row);
    }
    for list in children.values_mut() {
        list.sort_by_key(|r| (r.sort_order, r.id));
    }
    let mut entries: HashMap<u32, Vec<_>> = HashMap::new();
    for entry in &pdb.playlist_entries {
        entries.entry(entry.playlist_id).or_default().push(entry);
    }

    let mut out = Vec::new();
    // (pdb id, engine parent id), depth-first so parents come first.
    let mut stack: Vec<(u32, i64)> = vec![(0, 0)];
    let mut visited = HashSet::new();
    while let Some((pdb_parent, engine_parent)) = stack.pop() {
        if !visited.insert(pdb_parent) {
            continue;
        }
        let mut used_titles = HashSet::new();
        let mut level = Vec::new();
        for row in children.get(&pdb_parent).into_iter().flatten() {
            if row.id == pdb_parent {
                continue;
            }
            let base = if row.name.trim().is_empty() {
                "Playlist".to_string()
            } else {
                row.name.clone()
            };
            let mut title = base.clone();
            let mut n = 2;
            while !used_titles.insert(title.clone()) {
                title = format!("{base} ({n})");
                n += 1;
            }
            let mut list_entries = entries.get(&row.id).cloned().unwrap_or_default();
            list_entries.sort_by_key(|e| e.entry_index);
            let id = out.len() as i64 + 1;
            out.push(EnginePlaylist {
                id,
                parent_id: engine_parent,
                title,
                track_ids: list_entries
                    .iter()
                    .filter_map(|e| engine_ids.get(&e.track_id).copied())
                    .collect(),
            });
            if row.is_folder {
                level.push((row.id, id));
            }
        }
        stack.extend(level.into_iter().rev());
    }
    out
}

/// One `AlbumArt` row per PDB artwork.
struct ArtCollector<'a> {
    usb_root: &'a Path,
    rows: Vec<EngineAlbumArt>,
    by_artwork: HashMap<u32, i64>,
}

impl<'a> ArtCollector<'a> {
    fn new(usb_root: &'a Path) -> Self {
        Self {
            usb_root,
            rows: vec![EngineAlbumArt {
                id: NO_ART_ID,
                ..EngineAlbumArt::default()
            }],
            by_artwork: HashMap::new(),
        }
    }

    fn id_for(&mut self, pdb: &ParsedPdb, artwork_id: u32, local_art: Option<&Path>) -> i64 {
        if artwork_id == 0 {
            return NO_ART_ID;
        }
        if let Some(id) = self.by_artwork.get(&artwork_id) {
            return *id;
        }
        let usb_path = pdb.artworks.get(&artwork_id);
        let image = local_art
            .and_then(load_local_art)
            .map(|bytes| {
                let hash = usb_path
                    .cloned()
                    .unwrap_or_else(|| local_art.unwrap().to_string_lossy().to_string());
                (hash, bytes)
            })
            .or_else(|| usb_path.and_then(|path| load_art(self.usb_root, path)));
        let id = match image {
            Some((hash, image)) => {
                let id = self.rows.len() as i64 + 1;
                self.rows.push(EngineAlbumArt {
                    id,
                    hash: Some(hash),
                    image: Some(image),
                });
                id
            }
            None => NO_ART_ID,
        };
        self.by_artwork.insert(artwork_id, id);
        id
    }

    fn into_rows(self) -> Vec<EngineAlbumArt> {
        self.rows
    }
}

fn load_local_art(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    image::guess_format(&bytes).ok()?;
    Some(bytes)
}

/// The medium (`_m`) artwork when present, else the small one, as stored
/// (JPEG; the player decodes it), with its USB path as the hash.
fn load_art(usb_root: &Path, raw: &str) -> Option<(String, Vec<u8>)> {
    // `artwork_size_variants`: the small file, then the medium one.
    let bytes = artwork_size_variants(raw)
        .iter()
        .rev()
        .find_map(|path| std::fs::read(resolve_usb_side_path(usb_root, path)?).ok())?;
    image::guess_format(&bytes).ok()?;
    Some((raw.to_string(), bytes))
}

/// rekordbox's `YYYY-MM-DD` as Unix seconds (UTC midnight).
fn date_to_epoch(date: &str) -> Option<i64> {
    chrono::NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
        .map(|dt| dt.and_utc().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant_beats(first_number: u16, first_ms: u32, count: u32) -> Vec<(u16, u16, u32)> {
        // 120 BPM: a beat every 500 ms.
        (0..count)
            .map(|i| {
                (
                    ((u32::from(first_number) - 1 + i) % 4 + 1) as u16,
                    12000,
                    first_ms + i * 500,
                )
            })
            .collect()
    }

    #[test]
    fn constant_grid_spans_the_track() {
        let rate = 44100.0;
        let count = 44100 * 10; // 10 s
        let grid = engine_grid(&constant_beats(1, 250, 19), rate, count);
        assert_eq!(grid.len(), 2);
        let beat = 22050.0;
        // 250 ms = half a beat in: one beat back puts the head before 0.
        assert!((grid[0].sample_offset - (11025.0 - beat)).abs() < 1e-6);
        assert_eq!(grid[0].beat_number, -1);
        assert!(grid[1].sample_offset >= count as f64);
        assert_eq!(
            grid[1].beat_number - grid[0].beat_number,
            i64::from(grid[0].beats_until_next)
        );
        let spacing =
            (grid[1].sample_offset - grid[0].sample_offset) / f64::from(grid[0].beats_until_next);
        assert!((spacing - beat).abs() < 1e-6);
        // Beat 0 (a downbeat) lands on the first rekordbox beat.
        let zero = grid[0].sample_offset + f64::from(-grid[0].beat_number as i32) * spacing;
        assert!((zero - 11025.0).abs() < 1e-6);
    }

    #[test]
    fn grid_keeps_bar_position() {
        // First beat is beat 3 of its bar: Engine beat number 2.
        let grid = engine_grid(&constant_beats(3, 0, 8), 48000.0, 48000 * 4);
        assert_eq!(grid[0].sample_offset, 0.0);
        assert_eq!(grid[0].beat_number, 2);
    }

    #[test]
    fn tempo_change_adds_a_marker() {
        let mut beats = constant_beats(1, 0, 8);
        // From beat 8 on, 100 BPM (600 ms).
        let t8 = 4000;
        beats.extend((0..8).map(|i| (((8 + i) % 4 + 1) as u16, 10000, t8 + i * 600)));
        let grid = engine_grid(&beats, 1000.0, 20_000);
        assert_eq!(grid.len(), 3);
        assert_eq!(grid[0].beats_until_next, 8);
        assert_eq!(grid[1].sample_offset, 4000.0);
        assert_eq!(grid[1].beat_number, 8);
        let tail_spacing =
            (grid[2].sample_offset - grid[1].sample_offset) / f64::from(grid[1].beats_until_next);
        assert!((tail_spacing - 600.0).abs() < 1e-6);
        assert!(grid[2].sample_offset >= 20_000.0);
    }

    #[test]
    fn single_beat_uses_tempo() {
        let grid = engine_grid(&[(1, 12000, 1000)], 1000.0, 3000);
        assert_eq!(grid.len(), 2);
        assert_eq!(grid[0].sample_offset, 0.0);
        assert_eq!(grid[0].beat_number, -2);
        assert!(grid[1].sample_offset >= 3000.0);
    }

    #[test]
    fn empty_beats_give_no_grid() {
        assert!(engine_grid(&[], 44100.0, 1000).is_empty());
    }

    #[test]
    fn local_analysis_is_preferred_over_the_usb_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let dat = dir.path().join("a.DAT");
        let ext = dir.path().join("a.EXT");
        std::fs::write(&dat, b"LOCAL-DAT").unwrap();
        std::fs::write(&ext, b"LOCAL-EXT").unwrap();
        let local = LocalEngineSource {
            analysis: Some(super::super::engine_local_sources::AnalysisFiles { dat, ext }),
            artwork: None,
        };
        let row = PdbTrackRow {
            id: 1,
            anlz_path: "/PIONEER/a.DAT".to_string(),
            ..Default::default()
        };
        let usb = tempfile::tempdir().unwrap();
        let (bytes_dat, bytes_ext) = read_analysis(usb.path(), &row, Some(&local)).unwrap();
        assert_eq!(bytes_dat, b"LOCAL-DAT");
        assert_eq!(bytes_ext, b"LOCAL-EXT");

        let usb_dat = usb.path().join("PIONEER/a.DAT");
        std::fs::create_dir_all(usb_dat.parent().unwrap()).unwrap();
        std::fs::write(&usb_dat, b"USB-DAT").unwrap();
        std::fs::write(usb.path().join("PIONEER/a.EXT"), b"USB-EXT").unwrap();
        let (bytes_dat, bytes_ext) = read_analysis(usb.path(), &row, None).unwrap();
        assert_eq!(bytes_dat, b"USB-DAT");
        assert_eq!(bytes_ext, b"USB-EXT");
    }

    #[test]
    fn date_parses_to_utc_midnight() {
        assert_eq!(date_to_epoch("1970-01-02"), Some(86_400));
        assert_eq!(date_to_epoch("junk"), None);
    }

    fn track_row(id: u32, path: &str) -> PdbTrackRow {
        PdbTrackRow {
            id,
            track_file_path: path.to_string(),
            title: format!("T{id}"),
            ..Default::default()
        }
    }

    fn playlist_row(id: u32, name: &str) -> PdbPlaylistTreeRow {
        PdbPlaylistTreeRow {
            id,
            parent_id: 0,
            sort_order: id,
            is_folder: false,
            name: name.to_string(),
        }
    }

    fn entry(playlist_id: u32, entry_index: u32, track_id: u32) -> PdbPlaylistEntryRow {
        PdbPlaylistEntryRow {
            entry_index,
            track_id,
            playlist_id,
        }
    }

    fn sequence(pdb: &ParsedPdb, playlist_id: u32) -> Vec<(u32, u32)> {
        let mut entries = pdb
            .playlist_entries
            .iter()
            .filter(|entry| entry.playlist_id == playlist_id)
            .map(|entry| (entry.entry_index, entry.track_id))
            .collect::<Vec<_>>();
        entries.sort();
        entries
    }

    #[test]
    fn merge_pdb_only_keeps_repeated_playlist_entries() {
        let pdb = ParsedPdb {
            tracks: vec![track_row(1, "/a.mp3"), track_row(2, "/b.mp3")],
            playlist_tree: vec![playlist_row(1, "Set")],
            playlist_entries: vec![entry(1, 1, 1), entry(1, 2, 2), entry(1, 3, 1)],
            ..Default::default()
        };

        let merged = merge_edb_into_pdb(pdb, &ParsedPdb::default());

        assert_eq!(sequence(&merged, 1), [(1, 1), (2, 2), (3, 1)]);
    }

    #[test]
    fn merge_edb_only_adds_new_playlist_with_all_occurrences() {
        let edb = ParsedPdb {
            tracks: vec![track_row(10, "/a.mp3"), track_row(20, "/b.mp3")],
            playlist_tree: vec![playlist_row(7, "Set")],
            playlist_entries: vec![entry(7, 1, 10), entry(7, 2, 20), entry(7, 3, 10)],
            ..Default::default()
        };

        let merged = merge_edb_into_pdb(ParsedPdb::default(), &edb);

        assert_eq!(merged.tracks.len(), 2);
        assert_eq!(merged.playlist_tree.len(), 1);
        assert_eq!(sequence(&merged, 1), [(1, 1), (2, 2), (3, 1)]);
    }

    #[test]
    fn merge_combined_appends_only_edb_occurrence_deficits() {
        let pdb = ParsedPdb {
            tracks: vec![track_row(1, "/a.mp3"), track_row(2, "/b.mp3")],
            playlist_tree: vec![playlist_row(1, "Set")],
            playlist_entries: vec![entry(1, 1, 1), entry(1, 2, 2), entry(1, 3, 1)],
            ..Default::default()
        };
        let edb = ParsedPdb {
            tracks: vec![
                track_row(10, "/a.mp3"),
                track_row(20, "/b.mp3"),
                track_row(30, "/c.mp3"),
            ],
            playlist_tree: vec![playlist_row(5, "Set")],
            playlist_entries: vec![
                entry(5, 1, 20),
                entry(5, 2, 10),
                entry(5, 3, 30),
                entry(5, 4, 20),
            ],
            ..Default::default()
        };

        let merged = merge_edb_into_pdb(pdb, &edb);

        // PDB order A,B,A stays; eDB deficits C,B append in eDB order.
        assert_eq!(
            sequence(&merged, 1),
            [(1, 1), (2, 2), (3, 1), (4, 3), (5, 2)]
        );
    }

    #[test]
    fn merge_combined_does_not_duplicate_occurrences_already_in_both() {
        let pdb = ParsedPdb {
            tracks: vec![track_row(1, "/a.mp3"), track_row(2, "/b.mp3")],
            playlist_tree: vec![playlist_row(1, "Set")],
            playlist_entries: vec![entry(1, 1, 1), entry(1, 2, 2), entry(1, 3, 1)],
            ..Default::default()
        };
        let edb = ParsedPdb {
            tracks: vec![track_row(10, "/a.mp3"), track_row(20, "/b.mp3")],
            playlist_tree: vec![playlist_row(5, "Set")],
            playlist_entries: vec![entry(5, 1, 10), entry(5, 2, 20)],
            ..Default::default()
        };

        let merged = merge_edb_into_pdb(pdb, &edb);

        assert_eq!(sequence(&merged, 1), [(1, 1), (2, 2), (3, 1)]);
    }

    #[test]
    fn merge_combined_adds_new_edb_playlist_with_all_occurrences() {
        let pdb = ParsedPdb {
            tracks: vec![track_row(1, "/a.mp3")],
            playlist_tree: vec![playlist_row(1, "Existing")],
            playlist_entries: vec![entry(1, 1, 1)],
            ..Default::default()
        };
        let edb = ParsedPdb {
            tracks: vec![track_row(10, "/a.mp3"), track_row(20, "/b.mp3")],
            playlist_tree: vec![playlist_row(7, "New")],
            playlist_entries: vec![entry(7, 1, 10), entry(7, 2, 20), entry(7, 3, 10)],
            ..Default::default()
        };

        let merged = merge_edb_into_pdb(pdb, &edb);

        let new_id = merged
            .playlist_tree
            .iter()
            .find(|row| row.name == "New")
            .unwrap()
            .id;
        assert_eq!(sequence(&merged, new_id), [(1, 1), (2, 2), (3, 1)]);
        assert_eq!(sequence(&merged, 1), [(1, 1)]);
    }

    #[test]
    fn cue_colours_use_device_palette() {
        let cue = |color_id| TrackCue {
            id: String::new(),
            position_ms: 0,
            color_id: Some(color_id),
            name: None,
            playback_start: false,
            memory: false,
        };
        assert_eq!(engine_cue_argb(&cue(1)), [0xFF, 0xDE, 0x44, 0xCF]);
        assert_eq!(engine_cue_argb(&cue(2)), [0xFF, 0xE1, 0x25, 0x25]);
        assert_eq!(engine_cue_argb(&cue(7)), [0xFF, 0x2F, 0x5F, 0xD9]);
        assert_eq!(engine_cue_argb(&cue(99)), [0xFF, 0x4E, 0xB6, 0x48]);
    }
}
