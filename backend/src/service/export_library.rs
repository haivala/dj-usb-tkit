//! The Export playlists page's library sources: rekordbox's and Mixxx's own
//! lists, exported without importing them (see `docs/USB_EXPORT.md`,
//! "Exporting several playlists").
//!
//! - A rekordbox list is exported straight from `master.db`: its tracks,
//!   metadata, BPM and key from `djmdContent`, its cues from `djmdCue`, its
//!   analysis bundle and artwork from rekordbox's `share` folder. No app
//!   playlist or track is made, and nothing the app computes reaches it.
//! - A Mixxx list's tracks have no analysis the app can use: the export
//!   imports the ones the app hasn't analyzed (as the playlist import does),
//!   analyzes them, and exports them as those app tracks. The list itself
//!   stays Mixxx's.
//!
//! The page and the export read each list the same way, so the page's
//! counts, sizes and states are what the export does. A list's row id is its
//! `external_playlist_key` (`rekordbox:playlist:42`, `mixxx:crate:4`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::export_helpers::{ExportPlaylistData, ExportTrackData, LibraryIdentity};
use super::mixxx_import::{
    MixxxExportList, MixxxTrack, list_mixxx_export_lists, load_mixxx_export_list,
    load_mixxx_tracks, open_mixxx_db,
};
use super::rekordbox_import::{
    RbExportList, RbExportTrack, list_rekordbox_export_lists, load_rekordbox_export_list,
    load_rekordbox_export_tracks, open_rekordbox_db, rekordbox_db_id, rekordbox_export_extras,
};
use super::{BackendService, external_playlist_key};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::models::{
    AnalyzeNewTracksRequest, ExportSource, ExternalPlaylistKind, PlaylistListRow, PlaylistTreeKind,
    WarningEntry,
};

const REKORDBOX: &str = "rekordbox";
const MIXXX: &str = "mixxx";

/// A library list, as its row id names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LibraryListRef {
    pub source: ExportSource,
    pub kind: ExternalPlaylistKind,
    pub id: String,
}

impl LibraryListRef {
    /// Its row id: the list's `external_playlist_key`.
    pub(crate) fn key(&self) -> String {
        external_playlist_key(library_prefix(self.source), self.kind, &self.id)
    }

    /// The list a row id names; `None` for an app playlist's id.
    pub(crate) fn parse(key: &str) -> Option<Self> {
        let mut parts = key.trim().splitn(3, ':');
        let source = match parts.next()? {
            REKORDBOX => ExportSource::Rekordbox,
            MIXXX => ExportSource::Mixxx,
            _ => return None,
        };
        let kind = match parts.next()? {
            "playlist" => ExternalPlaylistKind::Playlist,
            "crate" if source == ExportSource::Mixxx => ExternalPlaylistKind::Crate,
            "history" => ExternalPlaylistKind::History,
            _ => return None,
        };
        let id = parts.next()?.trim();
        (!id.is_empty()).then(|| Self {
            source,
            kind,
            id: id.to_string(),
        })
    }
}

fn library_prefix(source: ExportSource) -> &'static str {
    match source {
        ExportSource::Rekordbox => REKORDBOX,
        ExportSource::Mixxx => MIXXX,
        ExportSource::App => "app",
    }
}

/// One library list as the page and the export read it.
pub(crate) struct LibraryList {
    pub list: LibraryListRef,
    pub name: String,
    /// Its library folders, outermost first: rekordbox's playlist folders;
    /// none for Mixxx's lists and the histories of both.
    pub folders: Vec<String>,
    /// The export's data for it, its id the list's key.
    pub playlist: ExportPlaylistData,
    /// Its tracks the export still has to analyze (Mixxx), each once.
    pub to_analyze: usize,
    /// Entries whose track the library has deleted: left out.
    pub deleted: usize,
}

/// A library's lists for the page, and their tree (folder rows by
/// `rekordbox:folder:<id>`, list rows by key).
pub(crate) struct LibraryLists {
    pub lists: Vec<LibraryList>,
    pub tree: Vec<PlaylistListRow>,
}

/// rekordbox's `master.db`, open for an export or the page.
pub(crate) struct RekordboxExport {
    conn: Connection,
    master_path: PathBuf,
    db_id: Option<i64>,
    tracks: HashMap<String, RbExportTrack>,
}

impl RekordboxExport {
    pub(crate) fn open() -> BackendResult<Self> {
        let (master_path, conn) = open_rekordbox_db(None)?;
        let tracks = load_rekordbox_export_tracks(&conn, &master_path)?;
        let db_id = rekordbox_db_id(&conn);
        Ok(Self {
            conn,
            master_path,
            db_id,
            tracks,
        })
    }

    /// Every list with tracks, for the page: what rekordbox stores, without
    /// reading its analysis or artwork files.
    pub(crate) fn lists(&self) -> BackendResult<LibraryLists> {
        let (lists, tree) = list_rekordbox_export_lists(&self.conn)?;
        let lists = lists
            .into_iter()
            .map(|list| self.library_list(list, false))
            .collect::<BackendResult<Vec<_>>>()?;
        let tree = rekordbox_tree(&tree, &lists);
        Ok(LibraryLists { lists, tree })
    }

    /// One list for an export, with its tracks' analysis bundles, artwork
    /// and cues.
    pub(crate) fn list(&self, list: &LibraryListRef) -> BackendResult<LibraryList> {
        let found = load_rekordbox_export_list(&self.conn, list.kind, &list.id)?;
        self.library_list(found, true)
    }

    /// One list as the page reads it ([`Self::lists`]).
    pub(crate) fn page_list(&self, list: &LibraryListRef) -> BackendResult<LibraryList> {
        let found = load_rekordbox_export_list(&self.conn, list.kind, &list.id)?;
        self.library_list(found, false)
    }

    fn library_list(&self, list: RbExportList, full: bool) -> BackendResult<LibraryList> {
        let list_ref = LibraryListRef {
            source: ExportSource::Rekordbox,
            kind: list.kind,
            id: list.id,
        };
        let mut tracks = Vec::with_capacity(list.content_ids.len());
        let mut deleted = 0usize;
        for content_id in &list.content_ids {
            let Some(track) = self.tracks.get(content_id) else {
                deleted += 1;
                continue;
            };
            let position = tracks.len();
            tracks.push(self.export_track(track, position, full)?);
        }
        Ok(LibraryList {
            playlist: ExportPlaylistData {
                id: list_ref.key(),
                name: export_name(&list.name, "rekordbox"),
                tracks,
            },
            name: export_name(&list.name, "rekordbox"),
            folders: list.folders,
            list: list_ref,
            to_analyze: 0,
            deleted,
        })
    }

    /// A rekordbox track as the export writes it. With `full`, its analysis
    /// bundle (copied as it is), artwork, first beat and cues too.
    fn export_track(
        &self,
        t: &RbExportTrack,
        position: usize,
        full: bool,
    ) -> BackendResult<ExportTrackData> {
        let file_path = t.file_path.to_string_lossy().to_string();
        let file_name = file_name_of(&file_path);
        let mut track = ExportTrackData {
            id: format!("{REKORDBOX}:{}", t.content_id),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            track_number: t.track_number,
            bpm: t.bpm,
            key: t.key.clone(),
            file_type: file_type_of(&file_path, t.bit_depth),
            file_path,
            file_name,
            // The file's own size: rekordbox's `FileSize` goes stale when
            // the file is retagged, and the stick matches tracks by size.
            file_size_bytes: std::fs::metadata(&t.file_path)
                .ok()
                .and_then(|meta| i64::try_from(meta.len()).ok())
                .or(t.file_size_bytes),
            sample_rate_hz: t.sample_rate_hz,
            bit_depth: t.bit_depth,
            bitrate_kbps: t.bitrate_kbps,
            disc_number: t.disc_number,
            subtitle: t.subtitle.clone(),
            comment: t.comment.clone(),
            dj_play_count: t.dj_play_count,
            color_id: t.color_id,
            genre: t.genre.clone(),
            isrc: t.isrc.clone(),
            release_year: t.release_year,
            release_date: t.release_date.clone(),
            duration_ms: t.duration_ms,
            position,
            beatgrid_from_rekordbox: true,
            analysis_as_is: true,
            library_identity: self.db_id.zip(t.content_id.trim().parse::<i64>().ok()).map(
                |(master_db_id, master_content_id)| LibraryIdentity {
                    master_db_id,
                    master_content_id,
                },
            ),
            ..ExportTrackData::default()
        };
        if full {
            let extras = rekordbox_export_extras(&self.conn, &self.master_path, t)?;
            track.waveform_peaks_path = extras
                .analysis_path
                .map(|path| path.to_string_lossy().to_string());
            track.artwork_path = extras
                .artwork_path
                .map(|path| path.to_string_lossy().to_string());
            track.first_beat_ms = extras.first_beat_ms;
            track.cues = extras.cues;
            track.file_timestamp_at = file_timestamp(Path::new(&track.file_path));
        }
        Ok(track)
    }
}

/// The page's tree of rekordbox lists: its playlist folders and playlists
/// (`rb_playlist_tree`, ids made the page's), then the history sessions at
/// the top level.
fn rekordbox_tree(tree: &[PlaylistListRow], lists: &[LibraryList]) -> Vec<PlaylistListRow> {
    let playlist_key = |id: &str| {
        LibraryListRef {
            source: ExportSource::Rekordbox,
            kind: ExternalPlaylistKind::Playlist,
            id: id.to_string(),
        }
        .key()
    };
    let mut rows: Vec<PlaylistListRow> = tree
        .iter()
        .map(|row| PlaylistListRow {
            kind: row.kind,
            id: match row.kind {
                PlaylistTreeKind::Folder => format!("{REKORDBOX}:folder:{}", row.id),
                PlaylistTreeKind::Playlist => playlist_key(&row.id),
            },
            depth: row.depth,
            name: row.name.clone(),
            playlist_ids: row.playlist_ids.iter().map(|id| playlist_key(id)).collect(),
        })
        .collect();
    rows.extend(
        lists
            .iter()
            .filter(|list| list.list.kind == ExternalPlaylistKind::History)
            .map(|list| top_level_row(&list.playlist.id)),
    );
    rows
}

fn top_level_row(id: &str) -> PlaylistListRow {
    PlaylistListRow {
        kind: PlaylistTreeKind::Playlist,
        id: id.to_string(),
        depth: 0,
        name: String::new(),
        playlist_ids: Vec::new(),
    }
}

/// A list with no name is called "<library> playlist", as on import.
fn export_name(name: &str, library: &str) -> String {
    crate::utils::non_blank(name)
        .map(str::to_string)
        .unwrap_or_else(|| format!("{library} playlist"))
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("track")
        .to_string()
}

fn file_type_of(path: &str, bit_depth: Option<u8>) -> Option<i64> {
    crate::audio::format_ext_of(Path::new(path))
        .as_deref()
        .map(|ext| crate::track_formats::track_rekordbox_file_type(ext, bit_depth))
}

/// The earlier of the file's creation and modification time, as the scan
/// records it (`ScannedTrack::file_timestamp`).
fn file_timestamp(path: &Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    let secs = |time: std::io::Result<std::time::SystemTime>| {
        time.ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
    };
    match (secs(meta.created()), secs(meta.modified())) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Mixxx's `mixxxdb.sqlite`, open for an export or the page.
pub(crate) struct MixxxExport {
    conn: Connection,
    tracks: HashMap<i64, MixxxTrack>,
}

/// Where each Mixxx entry's track stands in the app's library.
enum MixxxEntry<'a> {
    /// An app track the export can use as it is.
    Analyzed(ExportTrackData),
    /// Its file, not yet analyzed in the app (or not in it at all): the
    /// export imports and analyzes it first. Carries the app's data for it
    /// when the app has the track, else Mixxx's.
    ToAnalyze(&'a MixxxTrack, ExportTrackData),
}

impl MixxxExport {
    pub(crate) fn open() -> BackendResult<Self> {
        let conn = open_mixxx_db(None)?;
        let tracks = load_mixxx_tracks(&conn)?
            .into_iter()
            .map(|track| (track.mixxx_id, track))
            .collect();
        Ok(Self { conn, tracks })
    }

    /// Every list with tracks, for the page: a track the app has is
    /// counted with its app values, any other with Mixxx's row and its
    /// file's size on disk.
    pub(crate) fn lists(
        &self,
        service: &BackendService,
        usb_root: &Path,
    ) -> BackendResult<LibraryLists> {
        let app = AppTracks::load(service, self.tracks.values())?;
        let lists = list_mixxx_export_lists(&self.conn)?
            .into_iter()
            .map(|list| Ok(self.library_list(list, &app, usb_root)))
            .collect::<BackendResult<Vec<_>>>()?;
        let tree = lists
            .iter()
            .map(|list| top_level_row(&list.playlist.id))
            .collect();
        Ok(LibraryLists { lists, tree })
    }

    /// One list for an export: [`Self::prepare`] has made its tracks app
    /// tracks with analysis, so each is the app's.
    pub(crate) fn list(
        &self,
        service: &BackendService,
        list: &LibraryListRef,
        usb_root: &Path,
    ) -> BackendResult<LibraryList> {
        let found = load_mixxx_export_list(&self.conn, list.kind, &list.id)?;
        let app = AppTracks::load(service, self.tracks.values())?;
        let mixxx_ids = found.track_ids.clone();
        let mut list = self.library_list(found, &app, usb_root);
        // Mixxx's own cues go to the stick, whatever the app's track has.
        let mut by_track = HashMap::new();
        for mixxx in mixxx_ids.iter().filter_map(|id| self.tracks.get(id)) {
            let cues = super::mixxx_import::mixxx_track_cues(&self.conn, mixxx)?;
            if let Some(track) = app.track_for(&mixxx.file_path) {
                by_track.insert(track.id.clone(), cues);
            }
        }
        for track in &mut list.playlist.tracks {
            if let Some(cues) = by_track.get(&track.id) {
                track.cues.clone_from(cues);
            }
        }
        Ok(list)
    }

    fn library_list(&self, list: MixxxExportList, app: &AppTracks, usb_root: &Path) -> LibraryList {
        let list_ref = LibraryListRef {
            source: ExportSource::Mixxx,
            kind: list.kind,
            id: list.id,
        };
        let mut tracks = Vec::with_capacity(list.track_ids.len());
        let mut deleted = 0usize;
        let mut to_analyze = HashSet::new();
        for mixxx_id in &list.track_ids {
            let Some(entry) = self.entry(*mixxx_id, app, usb_root) else {
                deleted += 1;
                continue;
            };
            let mut track = match entry {
                MixxxEntry::Analyzed(track) => track,
                MixxxEntry::ToAnalyze(mixxx, track) => {
                    to_analyze.insert(mixxx.file_path.clone());
                    track
                }
            };
            track.position = tracks.len();
            tracks.push(track);
        }
        let name = export_name(&list.name, "Mixxx");
        LibraryList {
            playlist: ExportPlaylistData {
                id: list_ref.key(),
                name: name.clone(),
                tracks,
            },
            name,
            folders: Vec::new(),
            list: list_ref,
            to_analyze: to_analyze.len(),
            deleted,
        }
    }

    /// A Mixxx entry's track; `None` when Mixxx deleted it, its file is
    /// gone, or the library leaves its format out.
    fn entry(&self, mixxx_id: i64, app: &AppTracks, usb_root: &Path) -> Option<MixxxEntry<'_>> {
        let mixxx = self.tracks.get(&mixxx_id)?;
        let path = Path::new(&mixxx.file_path);
        // Mixxx's `fs_deleted` and file size are only as fresh as its last
        // rescan: the file itself says whether it is there, and its size.
        let size = std::fs::metadata(path).ok().filter(|m| m.is_file())?.len();
        if !crate::scanner::is_library_audio_file(path) {
            return None;
        }
        match app.track_for(&mixxx.file_path) {
            Some(track) if super::export::has_required_analysis(usb_root, track) => {
                Some(MixxxEntry::Analyzed(track.clone()))
            }
            Some(track) => Some(MixxxEntry::ToAnalyze(mixxx, track.clone())),
            None => Some(MixxxEntry::ToAnalyze(
                mixxx,
                mixxx_export_track(mixxx, i64::try_from(size).ok()),
            )),
        }
    }

    /// Before an export of `lists`: imports the tracks the app hasn't
    /// analyzed into the library (as the playlist import does), then
    /// analyzes them, reporting to `on_progress`. Each is done once,
    /// whatever lists hold it. An analysis cancelled or failed leaves them
    /// without analysis, and the export then stops before it writes.
    pub(crate) fn prepare(
        &self,
        service: &BackendService,
        usb_root: &Path,
        lists: &[LibraryListRef],
        warnings: &mut Vec<WarningEntry>,
        on_progress: &mut dyn FnMut(usize, usize, &str),
    ) -> BackendResult<()> {
        let app = AppTracks::load(service, self.tracks.values())?;
        let mut wanted: Vec<&MixxxTrack> = Vec::new();
        let mut seen = HashSet::new();
        for list in lists {
            let found = load_mixxx_export_list(&self.conn, list.kind, &list.id)?;
            for mixxx_id in found.track_ids {
                if let Some(MixxxEntry::ToAnalyze(mixxx, _)) = self.entry(mixxx_id, &app, usb_root)
                    && seen.insert(mixxx.file_path.clone())
                {
                    wanted.push(mixxx);
                }
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let (imported, import_warnings) =
            service.import_mixxx_tracks_quietly(&self.conn, &wanted)?;
        warnings.extend(import_warnings);
        let mut track_ids: Vec<String> = wanted
            .iter()
            .filter_map(|track| imported.get(&track.file_path).cloned())
            .collect();
        track_ids.sort();
        track_ids.dedup();
        if track_ids.is_empty() {
            return Ok(());
        }
        let total = track_ids.len();
        let analyzed = service.analyze_new_tracks_with_progress(
            AnalyzeNewTracksRequest {
                track_ids,
                ..AnalyzeNewTracksRequest::default()
            },
            |progress| {
                if progress.track_ready {
                    let text = crate::progress::count(
                        tr::export_progress_analyzing(&progress.track_title).render(),
                        progress.current,
                        total,
                    );
                    on_progress(progress.current, total, &text);
                }
            },
        )?;
        warnings.extend(analyzed.warnings);
        Ok(())
    }
}

/// A Mixxx track the app doesn't have, as the page counts it: Mixxx's
/// metadata, its file's size on disk, no analysis.
fn mixxx_export_track(t: &MixxxTrack, file_size_bytes: Option<i64>) -> ExportTrackData {
    ExportTrackData {
        id: format!("{MIXXX}:{}", t.mixxx_id),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: crate::utils::non_blank(&t.album).map(str::to_string),
        bpm: t.bpm,
        key: t.key.clone(),
        genre: t.genre.clone(),
        file_type: file_type_of(&t.file_path, None),
        file_name: file_name_of(&t.file_path),
        file_path: t.file_path.clone(),
        file_size_bytes,
        duration_ms: t
            .duration_ms
            .and_then(|ms| u64::try_from(ms).ok())
            .filter(|ms| *ms > 0),
        ..ExportTrackData::default()
    }
}

/// The app's tracks for library files: matched by path, else by a recorded
/// copy of the file (`track_file_copies`), each with the export's data.
struct AppTracks {
    by_path: HashMap<String, String>,
    tracks: HashMap<String, ExportTrackData>,
}

impl AppTracks {
    fn load<'a>(
        service: &BackendService,
        library: impl Iterator<Item = &'a MixxxTrack>,
    ) -> BackendResult<Self> {
        let conn = service.db.connect()?;
        let wanted: HashSet<&str> = library.map(|t| t.file_path.as_str()).collect();
        let mut by_path = HashMap::new();
        for sql in [
            "SELECT file_path, id FROM tracks",
            "SELECT file_path, track_id FROM track_file_copies",
        ] {
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (path, id) = row?;
                if wanted.contains(path.as_str()) {
                    by_path.entry(path).or_insert(id);
                }
            }
        }
        let ids: Vec<String> = by_path.values().cloned().collect();
        let tracks = BackendService::load_export_tracks_by_id(&conn, &ids)?;
        Ok(Self { by_path, tracks })
    }

    fn track_for(&self, path: &str) -> Option<&ExportTrackData> {
        self.tracks.get(self.by_path.get(path)?)
    }
}

/// The library a source reads, open; `None` for the app.
pub(crate) enum OpenLibrary {
    Rekordbox(RekordboxExport),
    Mixxx(MixxxExport),
}

impl OpenLibrary {
    pub(crate) fn open(source: ExportSource) -> BackendResult<Option<Self>> {
        Ok(match source {
            ExportSource::App => None,
            ExportSource::Rekordbox => Some(Self::Rekordbox(RekordboxExport::open()?)),
            ExportSource::Mixxx => Some(Self::Mixxx(MixxxExport::open()?)),
        })
    }

    /// Every list of the library, for the page.
    pub(crate) fn lists(
        &self,
        service: &BackendService,
        usb_root: &Path,
    ) -> BackendResult<LibraryLists> {
        match self {
            Self::Rekordbox(library) => library.lists(),
            Self::Mixxx(library) => library.lists(service, usb_root),
        }
    }

    /// One list as the page reads it (rekordbox: without its analysis,
    /// artwork and cues).
    pub(crate) fn page_list(
        &self,
        service: &BackendService,
        list: &LibraryListRef,
        usb_root: &Path,
    ) -> BackendResult<LibraryList> {
        match self {
            Self::Rekordbox(library) => library.page_list(list),
            Self::Mixxx(library) => library.list(service, list, usb_root),
        }
    }

    /// One list, for an export (Mixxx: after [`Self::prepare`]).
    pub(crate) fn list(
        &self,
        service: &BackendService,
        list: &LibraryListRef,
        usb_root: &Path,
    ) -> BackendResult<LibraryList> {
        match self {
            Self::Rekordbox(library) => library.list(list),
            Self::Mixxx(library) => library.list(service, list, usb_root),
        }
    }

    /// Makes the lists' tracks ready for the export (Mixxx: imports and
    /// analyzes them); rekordbox's are exported as they are.
    pub(crate) fn prepare(
        &self,
        service: &BackendService,
        usb_root: &Path,
        lists: &[LibraryListRef],
        warnings: &mut Vec<WarningEntry>,
        on_progress: &mut dyn FnMut(usize, usize, &str),
    ) -> BackendResult<()> {
        match self {
            Self::Rekordbox(_) => Ok(()),
            Self::Mixxx(library) => {
                library.prepare(service, usb_root, lists, warnings, on_progress)
            }
        }
    }
}

/// The library lists `ids` name, refused when one doesn't belong to
/// `source`.
pub(crate) fn library_list_refs(
    source: ExportSource,
    ids: &[String],
) -> BackendResult<Vec<LibraryListRef>> {
    ids.iter()
        .map(|id| {
            LibraryListRef::parse(id)
                .filter(|list| list.source == source)
                .ok_or_else(|| BackendError::NotFound(tr::error_playlist_not_found(id)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_key_names_its_library_kind_and_id() {
        let list = LibraryListRef::parse("rekordbox:playlist:42").expect("rekordbox list");
        assert_eq!(list.source, ExportSource::Rekordbox);
        assert_eq!(list.kind, ExternalPlaylistKind::Playlist);
        assert_eq!(list.id, "42");
        assert_eq!(list.key(), "rekordbox:playlist:42");
        let crate_list = LibraryListRef::parse("mixxx:crate:4").expect("Mixxx crate");
        assert_eq!(crate_list.kind, ExternalPlaylistKind::Crate);
        assert_eq!(crate_list.key(), "mixxx:crate:4");
    }

    #[test]
    fn an_app_playlist_id_or_a_rekordbox_crate_is_no_library_list() {
        assert!(LibraryListRef::parse("0193b6e0-0000-7000-8000-000000000000").is_none());
        assert!(LibraryListRef::parse("rekordbox:crate:4").is_none());
        assert!(LibraryListRef::parse("rekordbox:folder:4").is_none());
        assert!(LibraryListRef::parse("mixxx:playlist:").is_none());
    }
}
