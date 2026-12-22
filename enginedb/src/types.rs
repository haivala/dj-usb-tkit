//! What the writer takes and what it keeps from an existing library.

use super::*;

/// One library (`m.db`) to write.
#[derive(Debug, Clone, Default)]
pub struct EngineLibrary {
    /// The schema to write; the companion databases follow it
    /// ([`crate::ensure_aux_dbs`]).
    pub schema: SchemaVersion,
    pub db_uuid: String,
    /// `export.pdb` header sequence. The player imports the PDB again when it
    /// differs from `Information.lastRekordBoxLibraryImportReadCounter`.
    /// `None` for a USB without a PDB (written as NULL).
    pub pdb_sequence: Option<u32>,
    pub current_played_indicator: Option<i64>,
    /// Lowest id a new track may get (ids of deleted tracks are never reused).
    pub track_id_floor: i64,
    pub tracks: Vec<EngineTrack>,
    /// Parents come before their children; siblings in display order.
    pub playlists: Vec<EnginePlaylist>,
    pub album_art: Vec<EngineAlbumArt>,
}

#[derive(Debug, Clone, Default)]
pub struct EngineAlbumArt {
    pub id: i64,
    pub hash: Option<String>,
    pub image: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct EngineTrack {
    pub id: i64,
    /// Relative to `Engine Library/`, e.g. `../Contents/A/B/x.mp3`.
    pub path: String,
    pub filename: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub comment: Option<String>,
    pub label: Option<String>,
    pub composer: Option<String>,
    pub remixer: Option<String>,
    pub year: Option<i64>,
    pub length_seconds: Option<i64>,
    pub bitrate_kbps: Option<i64>,
    pub file_bytes: Option<i64>,
    pub file_type: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<u8>,
    /// 0..=100.
    pub rating: i64,
    pub date_added: Option<i64>,
    pub album_art_id: Option<i64>,
    pub sample_rate: Option<f64>,
    pub sample_count: Option<i64>,
    pub grid: Vec<GridMarker>,
    pub overview: Option<Vec<[u8; 3]>>,
    pub hot_cues: Vec<Option<EngineCue>>,
    pub main_cue: Option<f64>,
    /// Play state carried over from the previous `m.db`.
    pub played: Option<PlayedState>,
}

#[derive(Debug, Clone, Default)]
pub struct PlayedState {
    pub is_played: Option<i64>,
    pub time_last_played: Option<i64>,
    pub played_indicator: Option<i64>,
}

impl EngineTrack {
    /// Analyzed when the player has a grid and an overview to show; otherwise
    /// it analyzes the track itself on load.
    pub fn is_analyzed(&self) -> bool {
        self.sample_rate.is_some() && !self.grid.is_empty() && self.overview.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridMarker {
    pub sample_offset: f64,
    pub beat_number: i64,
    pub beats_until_next: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineCue {
    pub label: String,
    pub sample_offset: f64,
    pub argb: [u8; 4],
}

#[derive(Debug, Clone, Default)]
pub struct EnginePlaylist {
    pub id: i64,
    /// 0 for a top-level list.
    pub parent_id: i64,
    pub title: String,
    pub track_ids: Vec<i64>,
}

/// What an existing `m.db` says that a rebuild keeps.
#[derive(Debug, Clone, Default)]
pub struct PreviousLibrary {
    pub db_uuid: String,
    pub current_played_indicator: Option<i64>,
    pub track_seq: i64,
    pub track_ids_by_path: HashMap<String, i64>,
    pub played_by_path: HashMap<String, PlayedState>,
}
