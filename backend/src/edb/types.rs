/// A track as its eDB `content` row takes it: what an insert writes and an
/// update compares. Dates come as they are to be written (the caller derives
/// any), and a `None` leaves the row's own value on an update.
#[derive(Debug, Clone, Default)]
pub struct EdbTrack {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    /// Its path on the USB (`content.path`).
    pub exported_path: String,
    pub artwork_path: Option<String>,
    /// Its analysis file on the USB (`analysisDataFilePath`).
    pub waveform_path: Option<String>,
    pub duration_ms: Option<u64>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub file_size_bytes: Option<i64>,
    pub file_type: Option<i64>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub subtitle: Option<String>,
    pub comment: Option<String>,
    pub title_for_search: Option<String>,
    pub kuvo_delivery_comment: Option<String>,
    pub isrc: Option<String>,
    pub release_year: Option<u32>,
    pub release_date: Option<String>,
    /// `content.dateCreated`.
    pub date_created: Option<String>,
    /// `content.dateAdded`. `None`: a new row gets the export date and an
    /// existing one keeps its own.
    pub date_added: Option<String>,
    pub dj_play_count: Option<u32>,
    pub rating: Option<u32>,
    pub color_id: Option<u32>,
    pub artist_id_lyricist: Option<u32>,
    pub artist_id_original_artist: Option<u32>,
    pub artist_id_remixer: Option<u32>,
    pub artist_id_composer: Option<u32>,
    /// Genre, label, remixer and composer names, looked up or added in the
    /// eDB's own tables. `None` leaves what a row has.
    pub genre: Option<String>,
    pub label: Option<String>,
    pub label_id: Option<u32>,
    pub remixer: Option<String>,
    pub composer: Option<String>,
    pub content_link: Option<i64>,
    pub master_content_id: Option<i64>,
    pub master_db_id: Option<i64>,
    /// Built from the app's library: the row also gets the app's export
    /// flags (`analysedBits`, hot-cue auto load, KUVO, modified) and, on an
    /// update, the export date as a `dateAdded` the row lacks.
    pub from_library: bool,
}
