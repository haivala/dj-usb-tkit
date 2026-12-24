//! Genre, star-rating, colour and release-date edits from the cue editor. Saved on
//! their own, so these changes leave the beat grid, key and cues exactly as
//! they are (no ANLZ rewrite, no BPM/key marked as user-edited).

use super::cues::{
    UsbLocalTrackHint, mark_track_edited_tx, pdb_track_by_media_path, read_usb_pdb,
    report_usb_database_gaps, track_not_in_usb_database,
};
use super::library::stored_file_path;
use super::usb::staging::{SessionBackup, UsbDatabases};
use super::{BackendService, now};
use crate::edb::load_table_column_set;
use crate::edb::{find_or_insert_genre, normalize_export_date};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging;
use crate::models::{
    GetTracksMetadataSummaryRequest, GetUsbTracksMetadataSummaryRequest,
    SaveTrackMetadataEditsData, SaveTrackMetadataEditsRequest, SaveUsbTrackMetadataEditsData,
    SaveUsbTrackMetadataEditsRequest, SharedValue, TrackMetadataValues, TracksMetadataSummary,
    UsbMetadataEditResult, UsbMetadataEditTrack,
};
use crate::pdb::file::pdb_page_size;
use crate::service::usb::root::resolve_usb_root;
use crate::utils::non_blank;
use chrono::TimeZone;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

/// Highest star rating (the PDB row byte and the eDB column are 0–5).
const MAX_RATING: u8 = 5;

/// Highest track colour: 0 is none, 1 to 8 are rekordbox's pink, red, orange,
/// yellow, green, aqua, blue and purple, in both databases.
const MAX_COLOR_ID: u8 = 8;

/// A requested genre edit: `None` leaves the genre alone, `Some(None)` clears
/// it (an empty or blank name), `Some(Some(name))` sets the trimmed name.
type GenreEdit = Option<Option<String>>;

fn genre_edit(genre: Option<&str>) -> GenreEdit {
    genre.map(|g| Some(g.trim()).filter(|g| !g.is_empty()).map(str::to_string))
}

/// A requested release-date edit: `None` leaves the date alone, `Some(None)`
/// clears it, `Some(Some(date))` sets it (`YYYY`, `YYYY-MM` or `YYYY-MM-DD`).
type ReleaseDateEdit = Option<Option<String>>;

/// Earliest year the editor accepts; the latest is next year.
const MIN_YEAR: u32 = 1000;

/// `None` leaves the date alone and blank text clears it. Anything else must
/// be `YYYY`, `YYYY-MM` or `YYYY-MM-DD` (month and day may have one digit), a
/// real date in a year from 1000 to next year; it comes back zero-padded.
fn validate_release_date(text: Option<&str>) -> BackendResult<ReleaseDateEdit> {
    use chrono::Datelike;
    let Some(text) = text.map(str::trim) else {
        return Ok(None);
    };
    if text.is_empty() {
        return Ok(Some(None));
    }
    let max_year = u32::try_from(chrono::Local::now().year() + 1).unwrap_or(u32::MAX);
    let invalid =
        || BackendError::Validation(tr::track_detail_error_release_date(MIN_YEAR, max_year));
    let number = |part: &str, max_len: usize| {
        (!part.is_empty() && part.len() <= max_len && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
            .ok_or_else(invalid)
    };
    let parts: Vec<&str> = text.split('-').collect();
    let year = number(parts[0], 4)?;
    if parts[0].len() != 4 || !(MIN_YEAR..=max_year).contains(&year) {
        return Err(invalid());
    }
    let date = match parts[1..] {
        [] => format!("{year:04}"),
        [month] => match number(month, 2)? {
            month @ 1..=12 => format!("{year:04}-{month:02}"),
            _ => return Err(invalid()),
        },
        [month, day] => {
            chrono::NaiveDate::from_ymd_opt(year as i32, number(month, 2)?, number(day, 2)?)
                .ok_or_else(invalid)?
                .format("%Y-%m-%d")
                .to_string()
        }
        _ => return Err(invalid()),
    };
    Ok(Some(Some(date)))
}

/// The year of a validated release date.
fn year_of(date: &str) -> Option<u32> {
    date.get(..4)?.parse().ok()
}

/// The full date a release-date edit writes to a USB's PDB or eDB, which
/// hold only full dates: the edit itself, or for a year or month the date
/// already there when it falls inside it, else the start of that year or
/// month.
fn usb_release_date(edit: &str, existing: Option<&str>) -> String {
    if edit.len() == 10 {
        edit.to_string()
    } else {
        complete_partial_date(edit, existing.map(str::trim))
    }
}

/// A USB track's release date after `edit` (`Some(None)` clears it), from
/// the date its row has: see [`usb_release_date`].
fn usb_release_date_after(edit: &Option<String>, existing: Option<&str>) -> Option<String> {
    edit.as_deref().map(|edit| usb_release_date(edit, existing))
}

/// A USB row's release date as the editor shows it: the date string, else
/// just the year.
fn date_or_year(date: Option<String>, year: Option<i64>) -> Option<String> {
    date.as_deref()
        .and_then(non_blank)
        .map(str::to_string)
        .or_else(|| year.filter(|y| *y > 0).map(|y| format!("{y:04}")))
}

fn validate_up_to(field: &str, value: Option<u8>, max: u8) -> BackendResult<Option<u8>> {
    match value {
        Some(v) if v > max => Err(BackendError::Internal(format!(
            "{field} must be 0 to {max}"
        ))),
        other => Ok(other),
    }
}

/// The library's genres plus `extra`, each once (ignoring case) and sorted
/// ignoring case: what the editor's genre field suggests.
pub(super) fn genre_options(
    conn: &Connection,
    extra: impl IntoIterator<Item = String>,
) -> BackendResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT TRIM(genre) FROM tracks WHERE genre IS NOT NULL AND TRIM(genre) != ''",
    )?;
    let library = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut by_key = std::collections::BTreeMap::<String, String>::new();
    for name in library.into_iter().chain(extra) {
        let name = name.trim();
        if !name.is_empty() {
            by_key
                .entry(name.to_lowercase())
                .or_insert_with(|| name.to_string());
        }
    }
    Ok(by_key.into_values().collect())
}

/// The fields the cue editor edits besides the analysis.
#[derive(Debug, Default, PartialEq)]
pub(super) struct EditableMetadata {
    pub genre: Option<String>,
    /// Star rating, 0 to 5.
    pub rating: u8,
    /// Colour, 0 to 8.
    pub color_id: u8,
    /// The release date export writes for the track (`YYYY-MM-DD`), or as
    /// much of one as the track has.
    pub release_date: Option<String>,
}

/// A library track's genre, star rating, colour and the release date export writes
/// for it: the date the track has, completed from its file timestamp like
/// export does.
pub(super) fn library_metadata(
    conn: &Connection,
    track_id: &str,
) -> BackendResult<EditableMetadata> {
    let row = conn
        .query_row(
            "SELECT genre, rating, release_date, release_year,
                    MIN(COALESCE(file_created_at, file_modified_at),
                        COALESCE(file_modified_at, file_created_at)),
                    color_id
             FROM tracks WHERE id = ?1",
            params![track_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<u32>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            },
        )
        .optional()?
        .unwrap_or_default();
    Ok(EditableMetadata {
        genre: row.0.as_deref().and_then(non_blank).map(str::to_string),
        rating: rating_byte(row.1),
        color_id: color_byte(row.5),
        release_date: resolve_release_date(row.2.as_deref(), row.3.filter(|y| *y > 0), row.4),
    })
}

/// A stored star rating as 0 (none) to 5.
pub(super) fn rating_byte(rating: Option<i64>) -> u8 {
    rating.unwrap_or(0).clamp(0, i64::from(MAX_RATING)) as u8
}

/// A stored track colour, 1 to 8; anything else is 0 (none).
pub(crate) fn color_byte(color_id: Option<i64>) -> u8 {
    color_id
        .and_then(|id| u8::try_from(id).ok())
        .filter(|id| *id <= MAX_COLOR_ID)
        .unwrap_or(0)
}

/// A USB track's genre, star rating, colour and release date as its PDB row has
/// them, else as its eDB `content` row has them, plus every genre name in
/// that database.
pub(super) fn usb_metadata(
    usb_root: &Path,
    media_path: &str,
) -> BackendResult<(EditableMetadata, Vec<String>)> {
    let source = UsbMetadataSource::read(usb_root)?;
    Ok((source.metadata(media_path)?, source.genres()?))
}

/// What a USB track's genre, rating, colour and release date are read from: the
/// stick's PDB, else its eDB.
struct UsbMetadataSource {
    databases: UsbDatabases,
    pdb: Option<crate::pdb::reader::ParsedPdb>,
    edb: Option<Connection>,
}

impl UsbMetadataSource {
    fn read(usb_root: &Path) -> BackendResult<Self> {
        let databases = UsbDatabases::of(usb_root)?;
        let pdb = read_usb_pdb(&databases)?.map(|(_, parsed)| parsed);
        let edb = if pdb.is_none() {
            databases.open_edb(&mut Vec::new())
        } else {
            None
        };
        Ok(Self {
            databases,
            pdb,
            edb,
        })
    }

    fn metadata(&self, media_path: &str) -> BackendResult<EditableMetadata> {
        if let Some(parsed) = &self.pdb {
            return Ok(pdb_row_metadata(
                parsed,
                pdb_track_by_media_path(parsed, media_path)?,
            ));
        }
        let location = self
            .databases
            .locate_track(None, self.edb.as_ref(), media_path)?;
        match (self.edb.as_ref(), location.edb_content_id) {
            (Some(conn), Some(content_id)) => edb_content_metadata(conn, content_id),
            _ => Err(track_not_in_usb_database(media_path)),
        }
    }

    fn genres(&self) -> BackendResult<Vec<String>> {
        if let Some(parsed) = &self.pdb {
            return Ok(parsed.genres.values().cloned().collect());
        }
        match self.edb.as_ref() {
            Some(conn) => Ok(crate::edb::read_genre_names(conn)?),
            None => Ok(Vec::new()),
        }
    }
}

/// An eDB `content` row's genre, rating, colour and release date: the date string,
/// else just the year, as [`pdb_row_metadata`] reads a PDB row.
fn edb_content_metadata(conn: &Connection, content_id: i64) -> BackendResult<EditableMetadata> {
    let crate::edb::EdbGenreRatingRelease {
        genre,
        rating,
        color_id,
        release_date: date,
        release_year: year,
    } = crate::edb::read_content_genre_rating_release(conn, content_id)?;
    Ok(EditableMetadata {
        genre: genre.as_deref().and_then(non_blank).map(str::to_string),
        rating: rating_byte(rating),
        color_id: color_byte(color_id),
        release_date: date_or_year(date, year),
    })
}

/// A PDB track row's genre, rating, colour and release date: the date string, else
/// just the year.
fn pdb_row_metadata(
    parsed: &crate::pdb::reader::ParsedPdb,
    row: &crate::pdb::reader::PdbTrackRow,
) -> EditableMetadata {
    EditableMetadata {
        genre: parsed
            .genres
            .get(&row.genre_id)
            .and_then(|genre| non_blank(genre))
            .map(str::to_string),
        rating: row.rating.min(MAX_RATING),
        color_id: color_byte(Some(i64::from(row.color_id))),
        release_date: date_or_year(row.release_date.clone(), row.release_year.map(i64::from)),
    }
}

/// Write an edit onto a library track. The date
/// is stored as entered (export completes a year or month as it does a
/// tag's) with its year. The genre and the date are marked as the user's, so
/// a rescan or import keeps them over the file's tags.
fn apply_local_metadata_edits_tx(
    tx: &rusqlite::Transaction<'_>,
    track_id: &str,
    edits: &MetadataEdits,
    now: &str,
) -> BackendResult<()> {
    if let Some(genre) = &edits.genre {
        tx.execute(
            "UPDATE tracks SET genre = ?1, genre_source = 'user' WHERE id = ?2",
            params![genre, track_id],
        )?;
    }
    if let Some(rating) = edits.rating {
        tx.execute(
            "UPDATE tracks SET rating = ?1 WHERE id = ?2",
            params![rating, track_id],
        )?;
    }
    if let Some(color_id) = edits.color_id {
        tx.execute(
            "UPDATE tracks SET color_id = ?1 WHERE id = ?2",
            params![color_id, track_id],
        )?;
    }
    if let Some(date) = &edits.release_date {
        tx.execute(
            "UPDATE tracks SET release_date = ?1, release_year = ?2, release_date_source = 'user'
             WHERE id = ?3",
            params![date, date.as_deref().and_then(year_of), track_id],
        )?;
    }
    if edits.genre.is_some()
        || edits.rating.is_some()
        || edits.color_id.is_some()
        || edits.release_date.is_some()
    {
        mark_track_edited_tx(tx, track_id, now)?;
    }
    Ok(())
}

/// A validated genre / rating / colour / release-date edit: `None` fields are left
/// alone.
struct MetadataEdits {
    genre: GenreEdit,
    rating: Option<u8>,
    color_id: Option<u8>,
    release_date: ReleaseDateEdit,
}

impl MetadataEdits {
    fn from_request(
        genre: Option<&str>,
        rating: Option<u8>,
        color_id: Option<u8>,
        release_date: Option<&str>,
    ) -> BackendResult<Self> {
        Ok(Self {
            genre: genre_edit(genre),
            rating: validate_up_to("rating", rating, MAX_RATING)?,
            color_id: validate_up_to("colorId", color_id, MAX_COLOR_ID)?,
            release_date: validate_release_date(release_date)?,
        })
    }
}

/// Trimmed, non-empty and each once, in request order.
fn distinct_trimmed<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    values
        .into_iter()
        .map(str::trim)
        .filter(|v| !v.is_empty() && seen.insert(v.to_string()))
        .map(str::to_string)
        .collect()
}

/// One field across tracks: what they all share, or mixed.
fn shared_value<T: PartialEq + Clone>(
    values: impl IntoIterator<Item = Option<T>>,
) -> SharedValue<T> {
    let mut values = values.into_iter();
    let Some(first) = values.next() else {
        return SharedValue {
            value: None,
            mixed: false,
        };
    };
    if values.all(|v| v == first) {
        SharedValue {
            value: first,
            mixed: false,
        }
    } else {
        SharedValue {
            value: None,
            mixed: true,
        }
    }
}

fn summarize(metadata: &[EditableMetadata], genre_options: Vec<String>) -> TracksMetadataSummary {
    TracksMetadataSummary {
        count: metadata.len(),
        genre: shared_value(metadata.iter().map(|m| m.genre.clone())),
        rating: shared_value(metadata.iter().map(|m| Some(m.rating))),
        color_id: shared_value(metadata.iter().map(|m| Some(m.color_id))),
        release_date: shared_value(metadata.iter().map(|m| m.release_date.clone())),
        genre_options,
    }
}

/// The staged PDB with each track row's genre, rating, colour and release date (and
/// its year) patched in place, or `None` when the rows already have them. A
/// genre the PDB lacks gets one new genre row, shared by every track.
struct PdbMetadataPatch {
    /// The patched bytes; `None` when nothing changed.
    write: Option<Vec<u8>>,
    /// Each track's release date after the edit, in `rows` order; `None`
    /// for a track the PDB lacks.
    release_dates: Vec<Option<Option<String>>>,
}

/// `bytes`, the staged PDB parsed as `parsed`, with the edit made to each of
/// `rows` (the edited tracks' rows, `None` where the PDB lacks one).
fn build_pdb_metadata_patch(
    mut bytes: Vec<u8>,
    parsed: &crate::pdb::reader::ParsedPdb,
    rows: &[Option<&crate::pdb::reader::PdbTrackRow>],
    edits: &MetadataEdits,
) -> BackendResult<PdbMetadataPatch> {
    let page_size = pdb_page_size(&bytes)?;

    let genre_id = match &edits.genre {
        None => None,
        Some(None) => Some(0),
        Some(Some(name)) => {
            let wanted = name.to_lowercase();
            let existing = parsed
                .genres
                .iter()
                .filter(|(_, existing)| existing.trim().to_lowercase() == wanted)
                .map(|(id, _)| *id)
                .min();
            Some(match existing {
                Some(id) => id,
                None => {
                    let new_id = parsed.genres.keys().copied().max().unwrap_or(0) + 1;
                    crate::pdb::writer::append_genres_in_place(
                        &mut bytes,
                        &[(new_id, name.as_str())],
                        page_size,
                    )?;
                    new_id
                }
            })
        }
    };

    let mut mutations = Vec::new();
    let mut release_dates = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(row) = *row else {
            release_dates.push(None);
            continue;
        };
        let mut data = crate::pdb::encoding::PdbTrackRowData::from_reader_row(row);
        let mut changed_fields = Vec::<&'static str>::new();
        if let Some(genre_id) = genre_id
            && row.genre_id != genre_id
        {
            data.genre_id = genre_id;
            changed_fields.push("genre_id");
        }
        if let Some(rating) = edits.rating
            && row.rating != rating
        {
            data.rating = Some(rating);
            changed_fields.push("rating");
        }
        if let Some(color_id) = edits.color_id
            && row.color_id != color_id
        {
            data.color_id = Some(color_id);
            changed_fields.push("color_id");
        }
        if let Some(edit) = &edits.release_date {
            let date = usb_release_date_after(edit, row.release_date.as_deref());
            let year = date
                .as_deref()
                .and_then(year_of)
                .and_then(|y| u16::try_from(y).ok());
            if row.release_year != year {
                data.release_year = year;
                changed_fields.push("release_year");
            }
            if row.release_date.as_deref().unwrap_or("") != date.as_deref().unwrap_or("") {
                data.release_date = date.clone();
                changed_fields.push("release_date");
            }
            release_dates.push(Some(date));
        } else {
            release_dates.push(Some(pdb_row_metadata(parsed, row).release_date));
        }
        if !changed_fields.is_empty() {
            mutations.push(crate::pdb::writer::PdbTrackRowMutation {
                row: data,
                changed_fields,
            });
        }
    }

    // No row changes: nothing is written, not even a new genre row.
    if mutations.is_empty() {
        return Ok(PdbMetadataPatch {
            write: None,
            release_dates,
        });
    }
    crate::pdb::writer::mutate_tracks_in_place(&mut bytes, &mutations, page_size)?;
    Ok(PdbMetadataPatch {
        write: Some(bytes),
        release_dates,
    })
}

impl BackendService {
    pub fn save_track_metadata_edits(
        &self,
        req: SaveTrackMetadataEditsRequest,
    ) -> BackendResult<SaveTrackMetadataEditsData> {
        self.ensure_no_data_migration()?;
        let track_ids = distinct_trimmed(req.track_ids.iter().map(String::as_str));
        if track_ids.is_empty() {
            return Err(BackendError::Internal("trackIds is required".to_string()));
        }
        let edits = MetadataEdits::from_request(
            req.genre.as_deref(),
            req.rating,
            req.color_id,
            req.release_date.as_deref(),
        )?;

        let mut conn = self.db.connect()?;
        {
            let mut exists = conn.prepare("SELECT 1 FROM tracks WHERE id = ?1")?;
            for track_id in &track_ids {
                if !exists.exists(params![track_id])? && !stored_file_path(track_id).is_file() {
                    return Err(BackendError::NotFound(tr::error_track_not_found(track_id)));
                }
            }
        }
        // A file the library lists but holds no track for yet is indexed first.
        let mut replaced = Vec::new();
        let track_ids = self.index_listed_track_ids(&conn, &track_ids, &mut replaced)?;
        let tx = conn.transaction()?;
        let now = now();
        for track_id in &track_ids {
            apply_local_metadata_edits_tx(&tx, track_id, &edits, &now)?;
        }
        tx.commit()?;

        let items = track_ids
            .into_iter()
            .map(|track_id| {
                let metadata = library_metadata(&conn, &track_id)?;
                let year = conn
                    .query_row(
                        "SELECT release_year FROM tracks WHERE id = ?1",
                        params![track_id],
                        |row| row.get::<_, Option<u32>>(0),
                    )?
                    .filter(|y| *y > 0);
                Ok(TrackMetadataValues {
                    track_id,
                    genre: metadata.genre,
                    rating: metadata.rating,
                    color_id: metadata.color_id,
                    year,
                    release_date: metadata.release_date,
                })
            })
            .collect::<BackendResult<Vec<_>>>()?;
        let ids: Vec<String> = items.iter().map(|item| item.track_id.clone()).collect();
        let tracks = super::library::track_rows(&conn, &ids)?;
        let status_text = tr::track_detail_saved(items.len()).render();
        Ok(SaveTrackMetadataEditsData {
            items,
            tracks,
            replaced,
            status_text,
        })
    }

    /// What library tracks share, for the selection bar's Edit.
    pub fn get_tracks_metadata_summary(
        &self,
        req: GetTracksMetadataSummaryRequest,
    ) -> BackendResult<TracksMetadataSummary> {
        let conn = self.db.connect()?;
        let metadata = distinct_trimmed(req.track_ids.iter().map(String::as_str))
            .iter()
            .map(|id| library_metadata(&conn, id))
            .collect::<BackendResult<Vec<_>>>()?;
        Ok(summarize(&metadata, genre_options(&conn, Vec::new())?))
    }

    /// What USB tracks share, as the USB's PDB has them, else its eDB.
    pub fn get_usb_tracks_metadata_summary(
        &self,
        req: GetUsbTracksMetadataSummaryRequest,
    ) -> BackendResult<TracksMetadataSummary> {
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        let source = UsbMetadataSource::read(&usb_root)?;
        let metadata = distinct_trimmed(req.usb_media_paths_raw.iter().map(String::as_str))
            .iter()
            .map(|path| source.metadata(path))
            .collect::<BackendResult<Vec<_>>>()?;
        let usb_genres = source.genres()?;
        Ok(summarize(
            &metadata,
            genre_options(&*self.db.connect()?, usb_genres)?,
        ))
    }

    /// Write a genre / rating / colour / release-date edit made from a USB view onto the USB's
    /// PDB and eDB in place, and onto each matched library track. Like the cue
    /// save, a track in only one of the databases is written there and the
    /// gap is reported; one in neither blocks the save before anything is
    /// written. Holds `usb_write_lock` for the whole save.
    pub fn save_usb_track_metadata_edits_with_progress<F>(
        &self,
        req: SaveUsbTrackMetadataEditsRequest,
        mut on_progress: F,
    ) -> BackendResult<SaveUsbTrackMetadataEditsData>
    where
        F: crate::progress::ProgressFn,
    {
        const STEPS: usize = 3;
        let _usb_write_guard = self.lock_usb_writes();
        on_progress(
            0,
            STEPS,
            &tr::track_detail_progress_checking_tracks().render(),
        );

        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        let mut seen = std::collections::HashSet::new();
        let tracks: Vec<UsbMetadataEditTrack> = req
            .tracks
            .into_iter()
            .map(|mut track| {
                track.usb_media_path_raw = track.usb_media_path_raw.trim().to_string();
                track
            })
            .filter(|t| {
                !t.usb_media_path_raw.is_empty() && seen.insert(t.usb_media_path_raw.clone())
            })
            .collect();
        if tracks.is_empty() {
            return Err(BackendError::Internal(
                "tracks with a usbMediaPathRaw are required".to_string(),
            ));
        }
        let edits = MetadataEdits::from_request(
            req.genre.as_deref(),
            req.rating,
            req.color_id,
            req.release_date.as_deref(),
        )?;

        // Each track located in each database the stick has before anything
        // is written: a track in neither blocks the save; one in only one of
        // the two is written there, and the gap reported.
        let databases = UsbDatabases::of(&usb_root)?;
        let pdb = read_usb_pdb(&databases)?;
        let mut session = self.usb_write_session(
            &_usb_write_guard,
            &usb_root,
            SessionBackup::None,
            &mut Vec::new(),
        );
        if databases.edb().is_some() && session.edb()?.is_none() {
            return Err(BackendError::NotFound(tr::error_usb_edb_unreadable()));
        }
        let parsed = pdb.as_ref().map(|(_, parsed)| parsed);
        let mut pdb_rows = Vec::with_capacity(tracks.len());
        let mut content_ids = Vec::with_capacity(tracks.len());
        let mut gaps = Vec::with_capacity(tracks.len());
        for track in &tracks {
            let location = databases
                .locate_track(
                    parsed,
                    session.edb()?.map(|conn| &*conn),
                    &track.usb_media_path_raw,
                )?
                .require(|| track_not_in_usb_database(&track.usb_media_path_raw))?;
            pdb_rows.push(location.pdb_row);
            content_ids.push(location.edb_content_id);
            gaps.push(location.gaps());
        }
        let pdb_patch = match &pdb {
            Some((bytes, parsed)) => {
                build_pdb_metadata_patch(bytes.clone(), parsed, &pdb_rows, &edits)?
            }
            None => PdbMetadataPatch {
                write: None,
                release_dates: vec![None; tracks.len()],
            },
        };
        // A track the PDB lacks: its release date after the edit, from its
        // eDB row.
        let mut release_dates = Vec::with_capacity(tracks.len());
        for ((track, pdb_date), content_id) in
            tracks.iter().zip(pdb_patch.release_dates).zip(&content_ids)
        {
            release_dates.push(match (pdb_date, content_id, session.edb()?) {
                (Some(date), _, _) => date,
                (None, Some(content_id), Some(conn)) => {
                    let existing = edb_content_metadata(conn, *content_id)?.release_date;
                    match &edits.release_date {
                        Some(edit) => usb_release_date_after(edit, existing.as_deref()),
                        None => existing,
                    }
                }
                _ => return Err(track_not_in_usb_database(&track.usb_media_path_raw)),
            });
        }

        on_progress(1, STEPS, &tr::track_detail_progress_writing_pdb().render());
        if let Some(bytes) = pdb_patch.write {
            session.write_pdb(&bytes)?;
        }

        // The library tracks, before the eDB commit, as the cue save does.
        let mut items = Vec::with_capacity(tracks.len());
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        let now = now();
        for (track, release_date) in tracks.iter().zip(release_dates) {
            let hint = UsbLocalTrackHint {
                usb_media_path_raw: &track.usb_media_path_raw,
                local_track_id: track.local_track_id.as_deref(),
                title: track.title.as_deref(),
                artist: track.artist.as_deref(),
                album: track.album.as_deref(),
                bpm: None,
            };
            let local_track_id = self.resolve_local_track_id_for_usb(&usb_root, &hint);
            match local_track_id.as_deref() {
                Some(track_id) => apply_local_metadata_edits_tx(&tx, track_id, &edits, &now)?,
                None => logging::debug(
                    "track-metadata",
                    format!(
                        "USB genre/rating/colour/release date edit for {} matched no local track; device written, local master not",
                        track.usb_media_path_raw
                    ),
                ),
            }
            items.push(UsbMetadataEditResult {
                usb_media_path_raw: track.usb_media_path_raw.clone(),
                local_track_id,
                year: release_date.as_deref().and_then(year_of),
                release_date,
            });
        }
        tx.commit()?;

        on_progress(2, STEPS, &tr::track_detail_progress_writing_edb().render());
        let content_ids: Vec<i64> = content_ids.into_iter().flatten().collect();
        if let Some(edb_conn) = session.edb()?
            && !content_ids.is_empty()
        {
            let tx = edb_conn.transaction()?;
            let content_columns = load_table_column_set(&tx, "content")?;
            let edb_genre_id = match &edits.genre {
                Some(Some(name)) if content_columns.contains("genre_id") => {
                    find_or_insert_genre(&tx, name)?
                }
                _ => None,
            };
            for &content_id in &content_ids {
                let mut values = Vec::new();
                if edits.genre.is_some() && content_columns.contains("genre_id") {
                    values.push((
                        "genre_id",
                        edb_genre_id.map_or(
                            rusqlite::types::Value::Null,
                            rusqlite::types::Value::Integer,
                        ),
                    ));
                }
                if let Some(rating) = edits.rating
                    && content_columns.contains("rating")
                {
                    values.push(("rating", rusqlite::types::Value::Integer(i64::from(rating))));
                }
                if let Some(color_id) = edits.color_id
                    && content_columns.contains("color_id")
                {
                    values.push((
                        "color_id",
                        rusqlite::types::Value::Integer(i64::from(color_id)),
                    ));
                }
                if let Some(edit) = &edits.release_date {
                    // Without a releaseDate column only the year is written,
                    // which completing the date leaves as it is.
                    let existing =
                        crate::edb::content_release_date(&tx, content_id, &content_columns)?;
                    let date = usb_release_date_after(edit, existing.as_deref());
                    if content_columns.contains("releaseYear") {
                        values.push((
                            "releaseYear",
                            rusqlite::types::Value::Integer(i64::from(
                                date.as_deref().and_then(year_of).unwrap_or(0),
                            )),
                        ));
                    }
                    if content_columns.contains("releaseDate") {
                        values.push((
                            "releaseDate",
                            rusqlite::types::Value::Text(date.unwrap_or_default()),
                        ));
                    }
                }
                crate::edb::update_content_values(&tx, content_id, &values)?;
            }
            tx.commit()?;
        }
        session.commit()?;
        for (track, gaps) in tracks.iter().zip(&gaps) {
            report_usb_database_gaps(&track.usb_media_path_raw, gaps);
        }
        self.refresh_engine_library(&usb_root);

        on_progress(
            STEPS,
            STEPS,
            &tr::job_save_usb_track_metadata_edits_completed().render(),
        );
        let paths: Vec<String> = items
            .iter()
            .map(|item| item.usb_media_path_raw.clone())
            .collect();
        let tracks = self
            .usb_track_rows(&usb_root, &paths)?
            .into_iter()
            .flatten()
            .collect();
        let local_ids: Vec<String> = items
            .iter()
            .filter_map(|item| item.local_track_id.clone())
            .collect();
        let local_tracks = super::library::track_rows(&*self.db.connect()?, &local_ids)?;
        let status_text = tr::track_detail_saved_usb(items.len()).render();
        Ok(SaveUsbTrackMetadataEditsData {
            items,
            tracks,
            local_tracks,
            status_text,
        })
    }
}

/// The local day a file timestamp (Unix seconds) falls on.
pub(crate) fn timestamp_date(secs: Option<i64>) -> Option<String> {
    let dt = chrono::Local.timestamp_opt(secs?, 0).single()?;
    Some(dt.format("%Y-%m-%d").to_string())
}

/// The part of the release date the tags do pin down when there's no full
/// date: `YYYY-MM` or `YYYY` from a partial date, else `YYYY` from the year.
fn partial_release_date(release_date: Option<&str>, release_year: Option<u32>) -> Option<String> {
    let tag = release_date.map(str::trim).unwrap_or("");
    fn digits(s: Option<&str>) -> Option<&str> {
        s.filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
    }
    if let (Some(year), Some("-"), Some(month)) =
        (digits(tag.get(..4)), tag.get(4..5), digits(tag.get(5..7)))
    {
        return Some(format!("{year}-{month}"));
    }
    if let Some(year) = digits(tag.get(..4)) {
        return Some(year.to_string());
    }
    release_year
        .filter(|year| (1..=9999).contains(year))
        .map(|year| format!("{year:04}"))
}

/// A partial date (`YYYY` or `YYYY-MM`) made a full one: `candidate` when it
/// falls inside it, else the start of that year or month.
pub(crate) fn complete_partial_date(partial: &str, candidate: Option<&str>) -> String {
    match candidate {
        Some(date) if date.len() == 10 && date.starts_with(partial) => date.to_string(),
        _ if partial.len() == 4 => format!("{partial}-01-01"),
        _ => format!("{partial}-01"),
    }
}

/// Release date written to both the PDB and the eDB: the full date, else the
/// file timestamp (Unix seconds). A file timestamp that contradicts a year
/// (or month) the date or the year do carry is replaced by the start of that
/// year (or month).
pub(crate) fn resolve_release_date(
    release_date: Option<&str>,
    release_year: Option<u32>,
    file_timestamp_at: Option<i64>,
) -> Option<String> {
    normalize_export_date(release_date).or_else(|| {
        let file_date = timestamp_date(file_timestamp_at);
        match partial_release_date(release_date, release_year) {
            Some(partial) => Some(complete_partial_date(&partial, file_date.as_deref())),
            None => file_date,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_date_edit_leaves_clears_sets_or_rejects() {
        let set = |text: &str| validate_release_date(Some(text)).unwrap();
        assert_eq!(validate_release_date(None).unwrap(), None);
        assert_eq!(set(" "), Some(None));
        assert_eq!(set("1994"), Some(Some("1994".to_string())));
        assert_eq!(set("1994-3"), Some(Some("1994-03".to_string())));
        assert_eq!(set(" 1994-03-07 "), Some(Some("1994-03-07".to_string())));
        assert_eq!(set("2024-2-29"), Some(Some("2024-02-29".to_string())));
        for bad in [
            "999",
            "0999",
            "9999",
            "94",
            "1994-13",
            "1994-00",
            "2023-02-29",
            "1994-03-07-1",
            "1994/03/07",
            "1994-",
            "1994-003",
            "07.03.1994",
        ] {
            assert!(validate_release_date(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn usb_release_date_completes_a_year_or_month() {
        assert_eq!(
            usb_release_date("2016-05-03", Some("2009-10-09")),
            "2016-05-03"
        );
        assert_eq!(usb_release_date("2016", Some("2016-05-01")), "2016-05-01");
        assert_eq!(usb_release_date("2016", Some("2009-10-09")), "2016-01-01");
        assert_eq!(
            usb_release_date("2016-05", Some("2016-05-20")),
            "2016-05-20"
        );
        assert_eq!(
            usb_release_date("2016-05", Some("2016-06-20")),
            "2016-05-01"
        );
        assert_eq!(usb_release_date("2016", None), "2016-01-01");
    }
}
