//! The track field table: which manifest field, eDB `content` column and
//! PDB track field carry the same value, for both export and the strict
//! parity repair, and which fields are deliberately not synced.
//!
//! Guards keep it complete: [`ExportManifestTrack`] and [`PdbTrackRowData`]
//! are destructured here with no `..`, so a new field doesn't compile until
//! it is mapped or listed as not synced, and a test fails on any eDB
//! template `content` column in neither list below.

use super::ExportManifestTrack;
use crate::edb::{EdbContentFields, is_placeholder_date};

use crate::pdb::encoding::PdbTrackRowData;
use std::collections::HashMap;

/// eDB `content` columns the writers sync from the manifest.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const EDB_CONTENT_SYNCED_COLUMNS: &[&str] = &[
    "title",
    "titleForSearch",
    "subtitle",
    "bpmx100",
    "length",
    "trackNo",
    "discNo",
    "artist_id_artist",
    "artist_id_remixer",
    "artist_id_originalArtist",
    "artist_id_composer",
    "artist_id_lyricist",
    "album_id",
    "genre_id",
    "label_id",
    "key_id",
    "color_id",
    "image_id",
    "djComment",
    "rating",
    "releaseYear",
    "releaseDate",
    "dateCreated",
    "dateAdded",
    "path",
    "fileName",
    "fileSize",
    "fileType",
    "bitrate",
    "bitDepth",
    "samplingRate",
    "isrc",
    "djPlayCount",
    "kuvoDeliveryComment",
    "masterDbId",
    "masterContentId",
    "analysisDataFilePath",
    "contentLink",
];

/// eDB `content` columns not synced from a manifest field: the row key, and
/// the export's own bookkeeping, which the eDB writer sets only for tracks
/// exported from the library (`ExportManifestTrack::from_library`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const EDB_CONTENT_NOT_SYNCED_COLUMNS: &[&str] = &[
    "content_id",
    "isHotCueAutoLoadOn",
    "isKuvoDeliverStatusOn",
    "analysedBits",
    "hasModified",
    "cueUpdateCount",
    "analysisDataUpdateCount",
    "informationUpdateCount",
];

/// Every [`ExportManifestTrack`] field by role. Compile-time guard only.
#[allow(dead_code)]
fn manifest_track_fields_are_classified(track: &ExportManifestTrack) {
    let ExportManifestTrack {
        // Synced into both DBs (eDB column / PDB field).
        master_db_id: _,       // masterDbId / master_db_id
        master_content_id: _,  // masterContentId / master_content_id
        content_link: _,       // contentLink / content_link
        track_number: _,       // trackNo / track_number
        title: _,              // title / title
        artist: _,             // artist_id_artist / artist_id (by name)
        album: _,              // album_id / album_id (by name)
        bpm: _,                // bpmx100 / bpm
        key: _,                // key_id / key_id (by name)
        exported_path: _,      // path, fileName / file_path, file_name
        file_size_bytes: _,    // fileSize / file_size_bytes
        sample_rate_hz: _,     // samplingRate / sample_rate_hz
        bit_depth: _,          // bitDepth / bit_depth
        bitrate_kbps: _,       // bitrate / bitrate_kbps
        comment: _,            // djComment / dj_comment
        rating: _,             // rating / rating
        color_id: _,           // color_id / color_id
        genre: _,              // genre_id / genre_id (by name)
        genre_id: _,           // genre_id when no name
        isrc: _,               // isrc / isrc
        release_year: _,       // releaseYear / release_year
        release_date: _,       // releaseDate / release_date
        file_type: _,          // fileType / file_type
        artwork_path: _,       // image_id / artwork_id (by path)
        waveform_path: _,      // analysisDataFilePath / anlz_path
        duration_ms: _,        // length / duration_seconds
        date_added: _,         // dateAdded / date_added
        label: _,              // label_id / label_id (by name)
        label_id: _,           // label_id when no name
        remixer: _,            // artist_id_remixer / remixer_id (by name)
        artist_id_remixer: _,  // artist_id_remixer when no name
        composer: _,           // artist_id_composer / composer_id (by name)
        artist_id_composer: _, // artist_id_composer when no name
        // eDB only: the PDB track row has no slot for these.
        disc_number: _,               // discNo
        subtitle: _,                  // subtitle
        title_for_search: _,          // titleForSearch
        kuvo_delivery_comment: _,     // kuvoDeliveryComment
        dj_play_count: _,             // djPlayCount
        artist_id_lyricist: _,        // artist_id_lyricist
        artist_id_original_artist: _, // artist_id_originalArtist
        date_created: _,              // dateCreated
        cues: _,                      // cue table (from_library only)
        // Not synced: identity, file copying and writer control.
        id: _,
        position: _,
        source_path: _,
        file_timestamp_at: _,
        recorded_date: _,
        first_beat_ms: _,
        owns_exported_media: _,
        owns_artwork: _,
        owns_waveform: _,
        from_library: _,
        pdb_track_id: _,
        edb_content_id: _,
    } = track;
}

/// Every [`PdbTrackRowData`] field by role. Compile-time guard only.
#[allow(dead_code)]
fn pdb_track_row_fields_are_classified(row: &PdbTrackRowData) {
    let PdbTrackRowData {
        // Synced from the manifest (see above).
        content_link: _,
        sample_rate_hz: _,
        file_size_bytes: _,
        master_content_id: _,
        master_db_id: _,
        artist_id: _,
        album_id: _,
        artwork_id: _,
        key_id: _,
        genre_id: _,
        composer_id: _,
        label_id: _,
        remixer_id: _,
        bitrate_kbps: _,
        track_number: _,
        bpm: _,
        release_year: _,
        bit_depth: _,
        duration_seconds: _,
        file_type: _,
        isrc: _,
        date_added: _,
        analyze_date: _,
        release_date: _,
        dj_comment: _,
        file_name: _,
        color_id: _,
        rating: _,
        title: _,
        anlz_path: _,
        file_path: _,
        // Not synced: the row id, and row bytes kept from the existing row.
        id: _,
        header_flags_u32: _,
        publish_track_info_on: _,
        autoload_hotcues_on: _,
    } = row;
}

/// The text, or `None` when missing or blank.
fn present(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|v| !v.is_empty())
}

/// The number, or `None` when missing or 0 (unknown on both sides).
fn known(v: Option<i64>) -> Option<i64> {
    v.filter(|v| *v != 0)
}

/// The synced fields that parity diagnostics report only as notes (beyond
/// the paths, dictionary ids, artwork, rating/colour and core metadata they
/// check), that differ between a track's eDB row and its PDB row. A value
/// missing on one side counts: the strict parity repair fills it.
pub(crate) fn note_field_differences(
    edb: &EdbContentFields,
    pdb: &crate::pdb::reader::PdbTrackRow,
    parsed: &crate::pdb::reader::ParsedPdb,
) -> Vec<&'static str> {
    fn name(map: &HashMap<u32, String>, id: u32) -> Option<&str> {
        present(
            (id != 0)
                .then(|| map.get(&id).map(String::as_str))
                .flatten(),
        )
    }
    let text_differs = |e: Option<&str>, p: Option<&str>| present(e) != present(p);
    let num_differs = |e: Option<i64>, p: Option<i64>| known(e) != known(p);
    // Genre, label and artist names are dictionary rows that the PDB writer
    // matches by `dictionary_name_key` (and the eDB's by case), so a
    // name that differs only in case or punctuation is one the writers keep
    // as it is on each side.
    let name_differs = |e: Option<&str>, p: Option<&str>| {
        present(e).map(super::dictionary_name_key) != present(p).map(super::dictionary_name_key)
    };
    let mut out = Vec::new();
    let checks: [(&'static str, bool); 13] = [
        (
            "comment",
            text_differs(edb.comment.as_deref(), pdb.dj_comment.as_deref()),
        ),
        (
            "isrc",
            text_differs(edb.isrc.as_deref(), pdb.isrc.as_deref()),
        ),
        (
            "genre",
            name_differs(edb.genre.as_deref(), name(&parsed.genres, pdb.genre_id)),
        ),
        (
            "label",
            name_differs(edb.label.as_deref(), name(&parsed.labels, pdb.label_id)),
        ),
        (
            "remixer",
            name_differs(
                edb.remixer.as_deref(),
                name(&parsed.artists, pdb.remixer_id),
            ),
        ),
        (
            "composer",
            name_differs(
                edb.composer.as_deref(),
                name(&parsed.artists, pdb.composer_id),
            ),
        ),
        (
            "releaseYear",
            num_differs(edb.release_year, pdb.release_year.map(i64::from)),
        ),
        (
            "releaseDate",
            text_differs(edb.release_date.as_deref(), pdb.release_date.as_deref()),
        ),
        // rekordbox writes the eDB's dateAdded to the PDB's slot 15 (and its
        // dateCreated to slot 10); the app writes it to both.
        ("dateAdded", {
            let slot_10 = pdb
                .date_added
                .as_deref()
                .filter(|d| !is_placeholder_date(d));
            let slot_15 = pdb
                .analyze_date
                .as_deref()
                .filter(|d| !is_placeholder_date(d));
            text_differs(edb.date_added.as_deref(), slot_10)
                && text_differs(edb.date_added.as_deref(), slot_15)
        }),
        (
            "bitrate",
            num_differs(edb.bitrate, pdb.bitrate_kbps.map(i64::from)),
        ),
        (
            "sampleRate",
            num_differs(edb.sampling_rate, pdb.sample_rate_hz.map(i64::from)),
        ),
        (
            "bitDepth",
            num_differs(edb.bit_depth, pdb.bit_depth.map(i64::from)),
        ),
        (
            "fileSize",
            num_differs(edb.file_size, pdb.file_size_bytes.map(i64::from)),
        ),
    ];
    for (field, differs) in checks {
        if differs {
            out.push(field);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn notes_skip_differences_the_writers_cannot_resolve() {
        let mut parsed = crate::pdb::reader::ParsedPdb::default();
        parsed.genres.insert(61, "drum & Bass".to_string());
        parsed.artists.insert(7, "PHOTEK-ISH".to_string());
        let pdb = crate::pdb::reader::PdbTrackRow {
            genre_id: 61,
            composer_id: 7,
            date_added: Some("1970-01-01".to_string()),
            ..Default::default()
        };
        let mut edb = EdbContentFields {
            genre: Some("Drum & Bass".to_string()),
            composer: Some("photek ish".to_string()),
            ..Default::default()
        };
        assert!(note_field_differences(&edb, &pdb, &parsed).is_empty());

        edb.genre = Some("Jungle".to_string());
        edb.date_added = Some("2020-09-18".to_string());
        assert_eq!(
            note_field_differences(&edb, &pdb, &parsed),
            vec!["genre", "dateAdded"]
        );
        // rekordbox's own row: dateCreated in slot 10, dateAdded in slot 15.
        let rekordbox_row = crate::pdb::reader::PdbTrackRow {
            date_added: Some("2020-09-01".to_string()),
            analyze_date: Some("2020-09-18".to_string()),
            ..pdb.clone()
        };
        edb.genre = Some("drum & Bass".to_string());
        assert!(note_field_differences(&edb, &rekordbox_row, &parsed).is_empty());
    }

    #[test]
    fn every_edb_template_content_column_is_mapped_or_listed_as_not_synced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = rusqlite::Connection::open(dir.path().join("t.db")).expect("open");
        conn.execute_batch(crate::edb::EDB_SCHEMA)
            .expect("template schema");
        let columns = crate::edb::load_table_columns(&conn, "content").expect("columns");
        let synced: HashSet<&str> = EDB_CONTENT_SYNCED_COLUMNS.iter().copied().collect();
        let not_synced: HashSet<&str> = EDB_CONTENT_NOT_SYNCED_COLUMNS.iter().copied().collect();
        assert!(synced.is_disjoint(&not_synced), "a column is in both lists");
        let unclassified: Vec<&String> = columns
            .iter()
            .filter(|c| !synced.contains(c.as_str()) && !not_synced.contains(c.as_str()))
            .collect();
        assert!(
            unclassified.is_empty(),
            "eDB content columns neither synced nor listed as not synced: {unclassified:?}"
        );
        let stale: Vec<&&str> = synced
            .iter()
            .chain(not_synced.iter())
            .filter(|c| !columns.iter().any(|col| col == **c))
            .collect();
        assert!(
            stale.is_empty(),
            "listed columns missing from the template: {stale:?}"
        );
    }
}
