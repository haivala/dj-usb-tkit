//! What an export writes: the playlist and track data it starts from, the
//! manifest of what it wrote, and the dates it derives for a track.

use crate::edb::{EdbTrack, normalize_export_date};
use crate::service::track_metadata::{resolve_release_date, timestamp_date};
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct ExportPlaylistData {
    pub id: String,
    pub name: String,
    pub tracks: Vec<ExportTrackData>,
}

#[derive(Debug, Clone, Default)]
pub struct ExportTrackData {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub file_path: String,
    pub file_name: String,
    /// Unix seconds; the earlier of the source file's creation and
    /// modification time (see `ScannedTrack::file_timestamp`).
    pub file_timestamp_at: Option<i64>,
    pub file_size_bytes: Option<i64>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub disc_number: Option<u32>,
    pub subtitle: Option<String>,
    pub comment: Option<String>,
    pub title_for_search: Option<String>,
    pub kuvo_delivery_comment: Option<String>,
    pub dj_play_count: Option<u32>,
    pub rating: Option<u32>,
    pub color_id: Option<u32>,
    pub artist_id_lyricist: Option<u32>,
    pub artist_id_original_artist: Option<u32>,
    pub artist_id_remixer: Option<u32>,
    pub artist_id_composer: Option<u32>,
    pub genre_id: Option<u32>,
    pub genre: Option<String>,
    pub label_id: Option<u32>,
    pub isrc: Option<String>,
    pub release_year: Option<u32>,
    pub release_date: Option<String>,
    pub recorded_date: Option<String>,
    pub file_type: Option<i64>,
    pub artwork_path: Option<String>,
    pub waveform_peaks_path: Option<String>,
    pub duration_ms: Option<u64>,
    pub first_beat_ms: Option<u32>,
    /// The analysis bundle came from rekordbox and its tempo and first beat
    /// haven't been changed here since, so export keeps rekordbox's own
    /// (possibly variable-tempo) beat grid instead of rebuilding it.
    pub beatgrid_from_rekordbox: bool,
    pub cues: Vec<crate::models::TrackCue>,
    pub position: usize,
    /// The file exported is one of the track's transcodes, in this format
    /// (`"mp3"`): it is a USB track of its own, with its own
    /// masterContentId (see `export_identity_key`).
    pub transcode_format: Option<&'static str>,
    /// Exported straight from rekordbox's `master.db`: the ids rekordbox's
    /// own export writes, in place of the app's (see `LibraryIdentity`).
    pub library_identity: Option<LibraryIdentity>,
    /// The analysis bundle is rekordbox's own and goes on the stick as it is:
    /// only its `PPTH` is set to the track's USB path. The app's cues, grid
    /// and waveforms are not applied to it.
    pub analysis_as_is: bool,
}

/// A rekordbox track's ids, as rekordbox's own USB export writes them: its
/// library's database id (`djmdProperty.DBID`) as `masterDbId` and its
/// `djmdContent.ID` as `masterContentId`. Only rekordbox reads them, to link
/// the stick's track to its own library entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryIdentity {
    pub master_db_id: i64,
    pub master_content_id: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportManifestTrack {
    pub id: String,
    pub master_db_id: Option<i64>,
    pub master_content_id: Option<i64>,
    pub content_link: Option<i64>,
    pub position: usize,
    pub track_number: Option<u32>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub source_path: String,
    pub exported_path: String,
    /// Unix seconds; the earlier of the source file's creation and
    /// modification time (see `ScannedTrack::file_timestamp`).
    pub file_timestamp_at: Option<i64>,
    pub file_size_bytes: Option<i64>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub disc_number: Option<u32>,
    pub subtitle: Option<String>,
    pub comment: Option<String>,
    pub title_for_search: Option<String>,
    pub kuvo_delivery_comment: Option<String>,
    pub dj_play_count: Option<u32>,
    pub rating: Option<u32>,
    pub color_id: Option<u32>,
    pub artist_id_lyricist: Option<u32>,
    pub artist_id_original_artist: Option<u32>,
    pub artist_id_remixer: Option<u32>,
    pub artist_id_composer: Option<u32>,
    pub genre_id: Option<u32>,
    pub genre: Option<String>,
    pub label_id: Option<u32>,
    pub isrc: Option<String>,
    pub release_year: Option<u32>,
    pub release_date: Option<String>,
    pub recorded_date: Option<String>,
    pub file_type: Option<i64>,
    pub owns_exported_media: bool,
    pub owns_artwork: bool,
    pub owns_waveform: bool,
    pub artwork_path: Option<String>,
    pub waveform_path: Option<String>,
    pub duration_ms: Option<u64>,
    pub first_beat_ms: Option<u32>,
    pub cues: Vec<crate::models::TrackCue>,
    /// Date the track was added to the USB (`content.dateAdded`, the PDB's
    /// `date_added`). `None`: a new row gets the export date and an existing
    /// one keeps its own.
    pub date_added: Option<String>,
    /// `content.dateCreated`. `None` derives it from the recorded date,
    /// release date or file timestamp, as before.
    pub date_created: Option<String>,
    /// Label, remixer and composer names, written to both databases'
    /// dictionaries. `None` leaves what a row has.
    pub label: Option<String>,
    pub remixer: Option<String>,
    pub composer: Option<String>,
    /// Built from the app's library by an export. `false` for a track the
    /// repair builds from the USB's own databases: the writers then write
    /// only its data and keep the USB's cues, update counters and flags, and
    /// derive no dates.
    pub from_library: bool,
    /// The PDB track row and eDB content row this track already has on the
    /// USB, when the caller knows them (the repair does). The writers update
    /// those rows instead of matching by path, so a path that differs
    /// between the two databases is corrected rather than duplicated.
    pub pdb_track_id: Option<u32>,
    pub edb_content_id: Option<i64>,
}

pub fn resolve_track_created_date_for_export(track: &ExportManifestTrack) -> Option<String> {
    normalize_export_date(track.recorded_date.as_deref())
        .or_else(|| normalize_export_date(track.release_date.as_deref()))
        .or_else(|| timestamp_date(track.file_timestamp_at))
}

/// [`resolve_release_date`] for an export manifest track.
pub fn resolve_track_release_date_for_export(track: &ExportManifestTrack) -> Option<String> {
    resolve_release_date(
        track.release_date.as_deref(),
        track.release_year,
        track.file_timestamp_at,
    )
}

/// Release year written to both the PDB and the eDB: the year tag, else the
/// year of the release date, so the two fields never disagree.
pub fn resolve_track_release_year_for_export(track: &ExportManifestTrack) -> Option<u16> {
    track
        .release_year
        .and_then(|year| u16::try_from(year).ok())
        .filter(|year| *year > 0)
        .or_else(|| {
            resolve_track_release_date_for_export(track)?
                .get(..4)?
                .parse::<u16>()
                .ok()
                .filter(|year| *year > 0)
        })
}

impl ExportManifestTrack {
    /// The track as its eDB `content` row takes it. A library track
    /// (`from_library`) gets the dates the export derives; one the repair
    /// carries over from the USB keeps exactly the dates it has.
    pub fn edb_track(&self) -> EdbTrack {
        let (release_year, release_date, date_created) = if self.from_library {
            (
                resolve_track_release_year_for_export(self).map(u32::from),
                resolve_track_release_date_for_export(self),
                self.date_created
                    .clone()
                    .or_else(|| resolve_track_created_date_for_export(self)),
            )
        } else {
            (
                self.release_year,
                self.release_date.clone(),
                self.date_created.clone(),
            )
        };
        EdbTrack {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            bpm: self.bpm,
            key: self.key.clone(),
            exported_path: self.exported_path.clone(),
            artwork_path: self.artwork_path.clone(),
            waveform_path: self.waveform_path.clone(),
            duration_ms: self.duration_ms,
            track_number: self.track_number,
            disc_number: self.disc_number,
            file_size_bytes: self.file_size_bytes,
            file_type: self.file_type,
            sample_rate_hz: self.sample_rate_hz,
            bit_depth: self.bit_depth,
            bitrate_kbps: self.bitrate_kbps,
            subtitle: self.subtitle.clone(),
            comment: self.comment.clone(),
            title_for_search: self.title_for_search.clone(),
            kuvo_delivery_comment: self.kuvo_delivery_comment.clone(),
            isrc: self.isrc.clone(),
            release_year,
            release_date,
            date_created,
            date_added: self.date_added.clone(),
            dj_play_count: self.dj_play_count,
            rating: self.rating,
            color_id: self.color_id,
            artist_id_lyricist: self.artist_id_lyricist,
            artist_id_original_artist: self.artist_id_original_artist,
            artist_id_remixer: self.artist_id_remixer,
            artist_id_composer: self.artist_id_composer,
            genre: self.genre.clone(),
            label: self.label.clone(),
            label_id: self.label_id,
            remixer: self.remixer.clone(),
            composer: self.composer.clone(),
            content_link: self.content_link,
            master_content_id: self.master_content_id,
            master_db_id: self.master_db_id,
            from_library: self.from_library,
        }
    }
}
