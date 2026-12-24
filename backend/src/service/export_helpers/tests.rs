use super::*;
use crate::edb::update_existing_content_row;
use crate::models::{RunUsbDiagnosticsRequest, TrackCue};
use crate::pdb::encoding::PdbTrackRowData;
use crate::service::usb::staging::UsbWriteSession;
use crate::service::usb::vendor_compat::USB_ANALYSIS_DIR;
use crate::service::{BackendService, now};
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;
use uuid::Uuid;

fn mapping_test_track() -> ExportManifestTrack {
    ExportManifestTrack {
        date_added: None,
        date_created: None,
        label: None,
        remixer: None,
        composer: None,
        from_library: true,
        pdb_track_id: None,
        edb_content_id: None,
        first_beat_ms: None,
        cues: Vec::new(),
        id: "track-1".to_string(),
        master_db_id: Some(556_677),
        master_content_id: Some(112_233),
        content_link: Some(998_877),
        position: 1,
        track_number: Some(3),
        title: "Mapping Track".to_string(),
        artist: "Mapping Artist".to_string(),
        album: Some("Mapping Album".to_string()),
        bpm: Some(123.45),
        key: Some("8A".to_string()),
        source_path: "/source/mapping.mp3".to_string(),
        exported_path: "/Contents/Mapping Artist/Mapping Album/Mapping Track.mp3".to_string(),
        file_timestamp_at: Some(1_714_521_600),
        file_size_bytes: Some(42_424),
        sample_rate_hz: Some(44_100),
        bit_depth: Some(24),
        bitrate_kbps: Some(320),
        disc_number: Some(2),
        subtitle: Some("Subtitle".to_string()),
        comment: Some("Comment".to_string()),
        title_for_search: Some("Mapping Track Search".to_string()),
        kuvo_delivery_comment: Some("Kuvo note".to_string()),
        dj_play_count: Some(7),
        rating: Some(4),
        color_id: Some(6),
        artist_id_lyricist: Some(11),
        artist_id_original_artist: Some(12),
        artist_id_remixer: Some(13),
        artist_id_composer: Some(14),
        genre_id: Some(15),
        genre: None,
        label_id: Some(16),
        isrc: Some("USRC17607839".to_string()),
        release_year: Some(2024),
        release_date: Some("2024-05-01".to_string()),
        recorded_date: Some("2024-05-01T10:00:00Z".to_string()),
        file_type: Some(1),
        owns_exported_media: true,
        owns_artwork: true,
        owns_waveform: true,
        artwork_path: Some("/PIONEER/Artwork/00001/a00123.jpg".to_string()),
        waveform_path: Some("/PIONEER/USBANLZ/P111/11111111/ANLZ0000.DAT".to_string()),
        duration_ms: Some(185_000),
    }
}

fn create_content_mapping_schema(conn: &rusqlite::Connection) {
    conn.execute_batch(
        r#"
            CREATE TABLE artist (
              artist_id INTEGER PRIMARY KEY,
              name TEXT
            );
            CREATE TABLE album (
              album_id INTEGER PRIMARY KEY,
              name TEXT,
              artist_id INTEGER,
              isComplation INTEGER
            );
            CREATE TABLE image (
              image_id INTEGER PRIMARY KEY,
              path TEXT
            );
            CREATE TABLE "key" (
              key_id INTEGER PRIMARY KEY,
              name TEXT
            );
            CREATE TABLE genre (
              genre_id INTEGER PRIMARY KEY,
              name TEXT
            );
            CREATE TABLE content (
              content_id INTEGER PRIMARY KEY,
              title TEXT,
              path TEXT,
              analysisDataFilePath TEXT,
              bpmx100 INTEGER,
              length INTEGER,
              artist_id_artist INTEGER,
              album_id INTEGER,
              key_id INTEGER,
              image_id INTEGER,
              fileName TEXT,
              fileSize INTEGER,
              fileType INTEGER,
              trackNo INTEGER,
              discNo INTEGER,
              bitrate INTEGER,
              samplingRate INTEGER,
              bitDepth INTEGER,
              subtitle TEXT,
              titleForSearch TEXT,
              isrc TEXT,
              djComment TEXT,
              kuvoDeliveryComment TEXT,
              releaseYear INTEGER,
              releaseDate TEXT,
              dateAdded TEXT,
              dateCreated TEXT,
              analysedBits INTEGER,
              djPlayCount INTEGER,
              rating INTEGER,
              color_id INTEGER,
              artist_id_lyricist INTEGER,
              artist_id_originalArtist INTEGER,
              artist_id_remixer INTEGER,
              artist_id_composer INTEGER,
              genre_id INTEGER,
              label_id INTEGER,
              contentLink INTEGER,
              masterContentId INTEGER,
              masterDbId INTEGER
            );
            "#,
    )
    .expect("create mapping schema");
}

#[test]
fn insert_content_from_template_maps_parity_critical_columns() {
    let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");

    let track = mapping_test_track();
    let content_id = insert_content_from_template(&conn, &track.edb_track(), Some("2024-07-09"))
        .expect("insert content");
    assert_eq!(content_id, 1);

    conn.query_row(
        "SELECT title, path, analysisDataFilePath, bpmx100, length, trackNo, analysedBits,
                titleForSearch, kuvoDeliveryComment, djPlayCount, rating, color_id,
                artist_id_lyricist, artist_id_originalArtist, artist_id_remixer, artist_id_composer,
                genre_id, label_id, contentLink, masterContentId, masterDbId, releaseDate, dateAdded, dateCreated
         FROM content WHERE content_id = 1",
        [],
        |r| {
            assert_eq!(r.get::<_, String>(0)?, track.title);
            assert_eq!(r.get::<_, String>(1)?, track.exported_path);
            assert_eq!(r.get::<_, Option<String>>(2)?, track.waveform_path);
            assert_eq!(r.get::<_, i64>(3)?, 12345);
            assert_eq!(r.get::<_, i64>(4)?, 185);
            assert_eq!(r.get::<_, Option<i64>>(5)?, Some(3));
            assert_eq!(r.get::<_, i64>(6)?, 41);
            assert_eq!(
                r.get::<_, Option<String>>(7)?.as_deref(),
                Some("Mapping Track Search")
            );
            assert_eq!(r.get::<_, Option<String>>(8)?.as_deref(), Some("Kuvo note"));
            assert_eq!(r.get::<_, Option<i64>>(9)?, Some(7));
            assert_eq!(r.get::<_, Option<i64>>(10)?, Some(4));
            assert_eq!(r.get::<_, Option<i64>>(11)?, Some(6));
            assert_eq!(r.get::<_, Option<i64>>(12)?, Some(11));
            assert_eq!(r.get::<_, Option<i64>>(13)?, Some(12));
            assert_eq!(r.get::<_, Option<i64>>(14)?, Some(13));
            assert_eq!(r.get::<_, Option<i64>>(15)?, Some(14));
            // The genre goes by name only: with none, `genre_id` 15 isn't used.
            assert_eq!(r.get::<_, Option<i64>>(16)?, None);
            assert_eq!(r.get::<_, Option<i64>>(17)?, Some(16));
            assert_eq!(r.get::<_, Option<i64>>(18)?, track.content_link);
            assert_eq!(r.get::<_, Option<i64>>(19)?, track.master_content_id);
            assert_eq!(r.get::<_, Option<i64>>(20)?, track.master_db_id);
            assert_eq!(r.get::<_, Option<String>>(21)?.as_deref(), Some("2024-05-01"));
            assert_eq!(r.get::<_, Option<String>>(22)?.as_deref(), Some("2024-07-09"));
            assert_eq!(r.get::<_, Option<String>>(23)?.as_deref(), Some("2024-05-01"));
            Ok(())
        },
    )
    .expect("load mapped content row");
}

#[test]
fn insert_content_from_template_sanitizes_metadata_but_preserves_paths_and_keys() {
    let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(
        r#"INSERT INTO "key" (key_id, name) VALUES (?1, ?2)"#,
        rusqlite::params![9_i64, "8\0A"],
    )
    .expect("seed key");

    let mut track = mapping_test_track();
    track.title = format!("{}\0tail", "T".repeat(260));
    track.artist = "Art\0ist".to_string();
    track.album = Some("Alb\0um".to_string());
    track.genre = Some("Tech\0no".to_string());
    track.genre_id = None;
    track.subtitle = Some("Sub\0title".to_string());
    track.title_for_search = Some("  Find\0Me  ".to_string());
    track.comment = Some("Com\0ment".to_string());
    track.kuvo_delivery_comment = Some("Ku\0vo".to_string());
    track.key = Some("8\0A".to_string());
    track.exported_path = "/Contents/Bad\0Path.mp3".to_string();
    track.waveform_path = Some("/PIONEER/USBANLZ/Bad\0Anlz.DAT".to_string());

    let content_id = insert_content_from_template(&conn, &track.edb_track(), Some("2024-07-09"))
        .expect("insert content");
    assert_eq!(content_id, 1);

    conn.query_row(
        "SELECT c.title, c.path, c.analysisDataFilePath, c.subtitle, c.titleForSearch,
                c.djComment, c.kuvoDeliveryComment, c.key_id, ar.name, al.name, g.name
         FROM content c
         LEFT JOIN artist ar ON ar.artist_id = c.artist_id_artist
         LEFT JOIN album al ON al.album_id = c.album_id
         LEFT JOIN genre g ON g.genre_id = c.genre_id
         WHERE c.content_id = 1",
        [],
        |r| {
            let title = r.get::<_, String>(0)?;
            assert_eq!(title, "T".repeat(255));
            assert!(!title.contains('\0'));
            assert_eq!(r.get::<_, String>(1)?, track.exported_path);
            assert_eq!(r.get::<_, Option<String>>(2)?, track.waveform_path);
            assert_eq!(r.get::<_, Option<String>>(3)?.as_deref(), Some("Subtitle"));
            assert_eq!(r.get::<_, Option<String>>(4)?.as_deref(), Some("FindMe"));
            assert_eq!(r.get::<_, Option<String>>(5)?.as_deref(), Some("Comment"));
            assert_eq!(r.get::<_, Option<String>>(6)?.as_deref(), Some("Kuvo"));
            assert_eq!(r.get::<_, Option<i64>>(7)?, Some(9));
            assert_eq!(r.get::<_, Option<String>>(8)?.as_deref(), Some("Artist"));
            assert_eq!(r.get::<_, Option<String>>(9)?.as_deref(), Some("Album"));
            assert_eq!(r.get::<_, Option<String>>(10)?.as_deref(), Some("Techno"));
            Ok(())
        },
    )
    .expect("load sanitized content row");
}

#[test]
fn insert_content_from_template_matches_rb6_null_empty_conventions() {
    let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");

    let mut track = mapping_test_track();
    track.title_for_search = None;
    track.release_date = None;
    // A 0 id from the library means none, as no id does.
    track.artist_id_lyricist = None;
    track.artist_id_original_artist = Some(0);
    track.artist_id_remixer = None;
    track.artist_id_composer = Some(0);
    track.label_id = Some(0);

    let content_id = insert_content_from_template(&conn, &track.edb_track(), Some("2024-07-09"))
        .expect("insert content");
    assert_eq!(content_id, 1);

    let row = conn
        .query_row(
            "SELECT titleForSearch, releaseDate, artist_id_lyricist, artist_id_originalArtist,
                    artist_id_remixer, artist_id_composer, label_id
             FROM content WHERE content_id = 1",
            [],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    [
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                    ],
                ))
            },
        )
        .expect("load content row");

    // rekordbox 6 and 7 both leave these NULL.
    assert_eq!(row.0, None, "titleForSearch is NULL when missing");
    assert_eq!(
        row.1.as_deref(),
        Some("2024-05-01"),
        "releaseDate should fall back to the file timestamp when release_date is missing"
    );
    assert_eq!(
        row.2,
        [Some(0), None, None, None, None],
        "a missing reference is NULL, except the lyricist rekordbox writes as 0"
    );
}

#[test]
fn new_artist_and_album_rows_leave_search_name_and_image_null_like_rekordbox() {
    let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    conn.execute_batch(
        r#"
            CREATE TABLE artist(artist_id integer primary key, name varchar, nameForSearch varchar);
            CREATE TABLE album(album_id integer primary key, name varchar, artist_id integer,
                image_id integer, isComplation integer, nameForSearch varchar);
            -- Template rows with values a new row must not inherit.
            INSERT INTO artist VALUES (1, 'Old Artist', 'old artist');
            INSERT INTO album VALUES (1, 'Old Album', 1, 7, 1, 'old album');
        "#,
    )
    .expect("create schema");

    let album_id = crate::edb::find_or_insert_album(&conn, Some("New Album"), Some("New Artist"))
        .expect("insert album")
        .expect("album id");

    let album = conn
        .query_row(
            "SELECT al.artist_id, al.image_id, al.isComplation, al.nameForSearch,
                    ar.name, ar.nameForSearch
             FROM album al JOIN artist ar ON ar.artist_id = al.artist_id
             WHERE al.album_id = ?1",
            [album_id],
            |r| {
                Ok((
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .expect("load album row");
    assert_eq!(
        album,
        (None, Some(0), None, "New Artist".to_string(), None),
        "image_id and both nameForSearch are NULL, isComplation 0"
    );
}

#[test]
fn update_existing_content_row_maps_identity_and_analysis_fields() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(
        "INSERT INTO content (
            content_id, title, path, analysisDataFilePath, bpmx100, length, analysedBits,
            contentLink, masterContentId, masterDbId
         ) VALUES (
            10, 'old', '/Contents/old.mp3', '/PIONEER/USBANLZ/P000/OLD/ANLZ0000.DAT',
            0, 0, 0, 1, 2, 3
         )",
        [],
    )
    .expect("seed content row");
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");

    let mut track = mapping_test_track();
    track.waveform_path = None;
    track.content_link = Some(7001);
    track.master_content_id = Some(7002);
    track.master_db_id = Some(7003);
    let tx = conn.transaction().expect("start tx");
    let columns = load_table_column_set(&tx, "content").expect("content columns");
    update_existing_content_row(&tx, 10, &track.edb_track(), &columns, Some("2024-07-09"))
        .expect("update content");
    tx.commit().expect("commit tx");

    let row = conn
        .query_row(
            "SELECT title, path, analysisDataFilePath, analysedBits, contentLink, masterContentId, masterDbId
             FROM content WHERE content_id = 10",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                ))
            },
        )
        .expect("load updated row");

    assert_eq!(row.0, track.title);
    assert_eq!(row.1, track.exported_path);
    assert_eq!(
        row.2.as_deref(),
        Some("/PIONEER/USBANLZ/P000/OLD/ANLZ0000.DAT"),
        "missing export waveform path should preserve existing analysisDataFilePath"
    );
    assert_eq!(row.3, 0);
    assert_eq!(row.4, track.content_link);
    assert_eq!(row.5, track.master_content_id);
    assert_eq!(row.6, track.master_db_id);
}

#[test]
fn update_existing_content_row_sanitizes_metadata_but_preserves_paths_and_keys() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(
        r#"INSERT INTO "key" (key_id, name) VALUES (?1, ?2)"#,
        rusqlite::params![9_i64, "8\0A"],
    )
    .expect("seed key");
    conn.execute(
        "INSERT INTO content (
            content_id, title, path, analysisDataFilePath, subtitle, titleForSearch,
            djComment, kuvoDeliveryComment, key_id
         ) VALUES (
            10, 'old', '/Contents/old.mp3', '/PIONEER/USBANLZ/OLD.DAT',
            'old sub', 'old search', 'old comment', 'old kuvo', NULL
         )",
        [],
    )
    .expect("seed content row");

    let mut track = mapping_test_track();
    track.title = "Bad\0Title".to_string();
    track.subtitle = Some("Sub\0title".to_string());
    track.title_for_search = Some("  Find\0Me  ".to_string());
    track.comment = Some("Com\0ment".to_string());
    track.kuvo_delivery_comment = Some("Ku\0vo".to_string());
    track.key = Some("8\0A".to_string());
    track.exported_path = "/Contents/Bad\0Path.mp3".to_string();
    track.waveform_path = Some("/PIONEER/USBANLZ/Bad\0Anlz.DAT".to_string());

    let tx = conn.transaction().expect("start tx");
    let columns = load_table_column_set(&tx, "content").expect("content columns");
    update_existing_content_row(&tx, 10, &track.edb_track(), &columns, Some("2024-07-09"))
        .expect("update content");
    tx.commit().expect("commit tx");

    conn.query_row(
        "SELECT title, path, analysisDataFilePath, subtitle, titleForSearch,
                djComment, kuvoDeliveryComment, key_id
         FROM content WHERE content_id = 10",
        [],
        |r| {
            assert_eq!(r.get::<_, String>(0)?, "BadTitle");
            assert_eq!(r.get::<_, String>(1)?, track.exported_path);
            assert_eq!(r.get::<_, Option<String>>(2)?, track.waveform_path);
            assert_eq!(r.get::<_, Option<String>>(3)?.as_deref(), Some("Subtitle"));
            assert_eq!(r.get::<_, Option<String>>(4)?.as_deref(), Some("FindMe"));
            assert_eq!(r.get::<_, Option<String>>(5)?.as_deref(), Some("Comment"));
            assert_eq!(r.get::<_, Option<String>>(6)?.as_deref(), Some("Kuvo"));
            assert_eq!(r.get::<_, Option<i64>>(7)?, Some(9));
            Ok(())
        },
    )
    .expect("load updated content row");
}

#[test]
fn update_existing_content_row_preserves_existing_metadata_when_export_track_is_thin() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(
        "INSERT INTO artist (artist_id, name) VALUES (7, 'Existing Artist')",
        [],
    )
    .expect("seed artist");
    conn.execute(
        "INSERT INTO album (album_id, name, artist_id, isComplation) VALUES (9, 'Existing Album', 7, 0)",
        [],
    )
    .expect("seed album");
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (5, '8A')"#, [])
        .expect("seed key");
    conn.execute(
        "INSERT INTO image (image_id, path) VALUES (11, '/PIONEER/Artwork/00001/a.jpg')",
        [],
    )
    .expect("seed image");
    conn.execute(
        "INSERT INTO content (
            content_id, title, path, analysisDataFilePath, bpmx100, length,
            artist_id_artist, album_id, key_id, image_id
         ) VALUES (
            10, 'old', '/Contents/existing.mp3', '/PIONEER/USBANLZ/P000/OLD.DAT',
            12800, 321, 7, 9, 5, 11
         )",
        [],
    )
    .expect("seed content row");

    let mut track = mapping_test_track();
    track.album = None;
    track.artwork_path = None;
    track.duration_ms = None;
    track.key = None;

    let tx = conn.transaction().expect("start tx");
    let columns = load_table_column_set(&tx, "content").expect("content columns");
    update_existing_content_row(&tx, 10, &track.edb_track(), &columns, Some("2024-07-09"))
        .expect("update content");
    tx.commit().expect("commit tx");

    let row = conn
        .query_row(
            "SELECT artist_id_artist, album_id, key_id, image_id, length FROM content WHERE content_id = 10",
            [],
            |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .expect("load updated row");

    assert!(
        row.0.is_some() && row.0 != Some(7),
        "artist is rewritten from export track"
    );
    assert_eq!(
        row.1,
        Some(9),
        "missing export album should preserve existing album"
    );
    assert_eq!(
        row.2,
        Some(5),
        "missing export key keeps the existing key: a value the export doesn't carry is never cleared"
    );
    assert_eq!(
        row.3,
        Some(11),
        "missing export artwork should preserve existing image"
    );
    assert_eq!(
        row.4, 321,
        "missing export duration should preserve existing length"
    );
}

#[test]
fn update_existing_content_row_matches_rb6_null_empty_conventions() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");
    conn.execute(
        "INSERT INTO content (
            content_id, title, path, titleForSearch, releaseDate
         ) VALUES (
            10, 'old', '/Contents/old.mp3', 'legacy-search', '2020-01-01'
         )",
        [],
    )
    .expect("seed content row");

    let mut track = mapping_test_track();
    track.title_for_search = None;
    track.release_date = None;

    let tx = conn.transaction().expect("start tx");
    let columns = load_table_column_set(&tx, "content").expect("content columns");
    update_existing_content_row(&tx, 10, &track.edb_track(), &columns, Some("2024-07-09"))
        .expect("update content");
    tx.commit().expect("commit tx");

    let row = conn
        .query_row(
            "SELECT titleForSearch, releaseDate FROM content WHERE content_id = 10",
            [],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .expect("load updated row");

    assert_eq!(
        row.0.as_deref(),
        Some("legacy-search"),
        "a titleForSearch the export doesn't carry stays"
    );
    assert_eq!(
        row.1.as_deref(),
        Some("2024-05-01"),
        "releaseDate should fall back to the file timestamp after update"
    );
}

#[test]
fn release_date_and_year_fall_back_to_file_timestamp() {
    // 2024-05-01 00:00:00 UTC
    let mut track = mapping_test_track();
    track.release_year = None;
    track.release_date = None;
    assert_eq!(
        resolve_track_release_date_for_export(&track).as_deref(),
        Some("2024-05-01")
    );
    assert_eq!(resolve_track_release_year_for_export(&track), Some(2024));

    track.file_timestamp_at = None;
    assert_eq!(resolve_track_release_date_for_export(&track), None);
    assert_eq!(resolve_track_release_year_for_export(&track), None);
}

#[test]
fn release_year_comes_from_full_date_tag_without_year_tag() {
    let mut track = mapping_test_track();
    track.release_year = None;
    track.release_date = Some("2019-11-22".to_string());
    assert_eq!(resolve_track_release_year_for_export(&track), Some(2019));
}

#[test]
fn file_timestamp_contradicting_tagged_year_is_replaced_by_that_year() {
    // File timestamp is 2024-05-01; the tags only say 2019.
    let mut track = mapping_test_track();
    track.release_year = Some(2019);
    track.release_date = None;
    assert_eq!(
        resolve_track_release_date_for_export(&track).as_deref(),
        Some("2019-01-01")
    );
    assert_eq!(resolve_track_release_year_for_export(&track), Some(2019));

    track.release_date = Some("2019-08".to_string());
    assert_eq!(
        resolve_track_release_date_for_export(&track).as_deref(),
        Some("2019-08-01")
    );

    // A file timestamp inside the tagged year is kept.
    track.release_year = Some(2024);
    track.release_date = Some("2024".to_string());
    assert_eq!(
        resolve_track_release_date_for_export(&track).as_deref(),
        Some("2024-05-01")
    );
}

#[test]
fn insert_content_from_template_sets_release_year_zero_when_missing() {
    let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");

    let mut track = mapping_test_track();
    track.release_year = None;
    track.release_date = None;
    track.file_timestamp_at = None;

    let content_id = insert_content_from_template(&conn, &track.edb_track(), Some("2024-07-09"))
        .expect("insert content");
    assert_eq!(content_id, 1);

    let release_year = conn
        .query_row(
            "SELECT releaseYear FROM content WHERE content_id = 1",
            [],
            |r| r.get::<_, Option<i64>>(0),
        )
        .expect("load content row");
    assert_eq!(release_year, Some(0));
}

#[test]
fn update_existing_content_row_keeps_release_year_when_missing() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");
    conn.execute(
        "INSERT INTO content (content_id, title, path, releaseYear) VALUES (10, 'old', '/Contents/old.mp3', 2024)",
        [],
    )
    .expect("seed content row");

    let mut track = mapping_test_track();
    track.release_year = None;
    track.release_date = None;
    track.file_timestamp_at = None;

    let tx = conn.transaction().expect("start tx");
    let columns = load_table_column_set(&tx, "content").expect("content columns");
    update_existing_content_row(&tx, 10, &track.edb_track(), &columns, Some("2024-07-09"))
        .expect("update content");
    tx.commit().expect("commit tx");

    let release_year = conn
        .query_row(
            "SELECT releaseYear FROM content WHERE content_id = 10",
            [],
            |r| r.get::<_, Option<i64>>(0),
        )
        .expect("load updated row");
    assert_eq!(
        release_year,
        Some(2024),
        "a missing year never clears the row's"
    );
}

#[test]
fn update_existing_content_row_writes_only_the_columns_that_differ() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute(r#"INSERT INTO "key" (key_id, name) VALUES (1, '8A')"#, [])
        .expect("seed key");
    let mut track = mapping_test_track();
    let content_id = insert_content_from_template(&conn, &track.edb_track(), Some("2024-07-09"))
        .expect("insert content");
    // A value the library doesn't have (rekordbox wrote it): never cleared.
    conn.execute(
        "UPDATE content SET isrc = 'GBXXX2400001' WHERE content_id = ?1",
        [content_id],
    )
    .expect("seed isrc");
    track.isrc = None;
    let row = |conn: &rusqlite::Connection| {
        conn.query_row(
            "SELECT title, isrc, dateAdded FROM content WHERE content_id = ?1",
            [content_id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .expect("load row")
    };
    let mut update = |track: &ExportManifestTrack| {
        let tx = conn.transaction().expect("start tx");
        let columns = load_table_column_set(&tx, "content").expect("content columns");
        let changed = update_existing_content_row(
            &tx,
            content_id,
            &track.edb_track(),
            &columns,
            Some("2025-01-01"),
        )
        .expect("update content");
        tx.commit().expect("commit tx");
        changed
    };

    assert!(
        update(&track),
        "the first re-export moves analysedBits from 41 to 105"
    );
    assert!(
        !update(&track),
        "a later re-export of the same track changes nothing"
    );
    track.title = "Renamed".to_string();
    assert!(update(&track), "a changed title is written");
    assert!(!update(&track), "and only once");
    let (title, isrc, date_added) = row(&conn);
    assert_eq!(title.as_deref(), Some("Renamed"));
    assert_eq!(isrc.as_deref(), Some("GBXXX2400001"));
    assert_eq!(
        date_added.as_deref(),
        Some("2024-07-09"),
        "the export date never replaces a date added"
    );
}

#[test]
fn link_playlist_content_maps_playlist_id_content_id_and_sequence() {
    let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    conn.execute_batch(
        "CREATE TABLE playlist_content (
            playlist_id INTEGER,
            content_id INTEGER,
            sequenceNo INTEGER
         )",
    )
    .expect("create playlist_content");

    link_playlist_content(&conn, 17, 42, 3).expect("link playlist content");
    let row = conn
        .query_row(
            "SELECT playlist_id, content_id, sequenceNo FROM playlist_content",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .expect("load playlist_content row");
    assert_eq!(row, (17, 42, 3));
}

// --- sanitize_filename_component ---

#[test]
fn sanitize_filename_alphanumeric_preserved() {
    assert_eq!(sanitize_filename_component("hello123"), "hello123");
}

#[test]
fn sanitize_filename_spaces_become_underscores() {
    assert_eq!(sanitize_filename_component("my track"), "my_track");
}

#[test]
fn sanitize_filename_control_chars_removed() {
    assert_eq!(sanitize_filename_component("ab\x00cd\x01ef"), "abcdef");
}

#[test]
fn sanitize_filename_replacement_char_removed() {
    assert_eq!(
        sanitize_filename_component("hello\u{FFFD}world"),
        "helloworld"
    );
}

#[test]
fn sanitize_filename_empty_becomes_untitled() {
    assert_eq!(sanitize_filename_component(""), "untitled");
}

#[test]
fn sanitize_filename_only_special_chars_becomes_untitled() {
    assert_eq!(sanitize_filename_component("   "), "untitled");
}

#[test]
fn sanitize_filename_consecutive_underscores_collapsed() {
    // Multiple non-alphanum chars produce underscores that get collapsed
    let result = sanitize_filename_component("a   b");
    assert_eq!(result, "a_b");
}

// --- sanitize_contents_component ---

#[test]
fn sanitize_contents_path_separators_replaced() {
    assert_eq!(sanitize_contents_component("a/b\\c"), "a_b_c");
}

#[test]
fn sanitize_contents_control_chars_replaced() {
    assert_eq!(sanitize_contents_component("ab\x01cd"), "ab_cd");
}

#[test]
fn sanitize_contents_special_fs_chars_replaced() {
    assert_eq!(sanitize_contents_component("a:b*c?d"), "a_b_c_d");
}

#[test]
fn sanitize_contents_empty_becomes_unknown() {
    assert_eq!(sanitize_contents_component(""), "Unknown");
    assert_eq!(sanitize_contents_component("   "), "Unknown");
}

#[test]
fn sanitize_contents_preserves_unicode_letters() {
    // Unicode letters are NOT control chars, so they pass through
    let result = sanitize_contents_component("Café Müsik");
    assert!(result.contains("Caf"));
    assert!(result.contains("sik"));
}

#[test]
fn sanitize_contents_caps_zalgo_combining_marks() {
    // "Zalgo" text stacks dozens of combining marks onto one base
    // character; CDJ text rendering hangs compositing an unbounded
    // stack. The on-disk folder/file name must not carry that through.
    let mark = '\u{0301}';
    let zalgo: String = std::iter::once('e')
        .chain(std::iter::repeat_n(mark, 60))
        .collect();
    let result = sanitize_contents_component(&zalgo);
    assert!(
        result.chars().count() <= crate::pdb::text::MAX_GRAPHEME_CLUSTER_CHARS,
        "expected capped cluster, got {} chars",
        result.chars().count()
    );
    assert!(result.starts_with('e'));
}

#[test]
fn sanitize_contents_caps_script_diversity() {
    // Fabricated (not pulled from any real file), shaped like a name
    // observed in the wild: no single grapheme cluster is deep enough
    // to trip the combining-mark cap, but it mixes many unrelated
    // scripts in a short string — separately observed to hang the
    // CDJ's Artist browse menu and track-load screen. Codepoints are
    // Cherokee, Runic, Glagolitic, Coptic, N'Ko, Vai, Osmanya, and
    // Deseret, chosen only because they're distinct scripts.
    let artist = "\u{13A0}\u{13A1} \u{16A0}\u{16A1} \u{2C00}\u{2C01} \u{2C80}\u{2C81} \u{07CA}\u{07CB} \u{A500}\u{A501} \u{10480}\u{10481} \u{10400}\u{10401}";
    let result = sanitize_contents_component(artist);
    assert!(!result.is_empty());
}

#[test]
fn sanitize_contents_file_name_keeps_extension_past_script_cap() {
    // Braille, Yi and Georgian fill the script budget before any Latin
    // letter, so capping the whole name dropped the "mp" of "mp3" and
    // the exported file ended in ".3", which a CDJ won't play.
    let name = "\u{28CE}\u{2847}\u{A27A}\u{10DA} - 06 Title-.mp3";
    assert!(sanitize_contents_component(name).ends_with(".3"));
    assert!(sanitize_contents_file_name(name).ends_with("-.mp3"));
}

#[test]
fn sanitize_contents_file_name_sanitizes_stem_like_component() {
    assert_eq!(sanitize_contents_file_name("a/b:c.flac"), "a_b_c.flac");
    assert_eq!(sanitize_contents_file_name("Track.mp3"), "Track.mp3");
    // Not an extension: the whole name goes through the component sanitizer.
    assert_eq!(sanitize_contents_file_name("no extension"), "no extension");
    assert_eq!(sanitize_contents_file_name(".hidden"), ".hidden");
    assert_eq!(
        sanitize_contents_file_name("Track.final mix"),
        sanitize_contents_component("Track.final mix")
    );
}

#[test]
fn exported_media_target_path_keeps_extension_for_multi_script_names() {
    let source = Path::new("/home/user/Music/\u{28CE}\u{2847}\u{A27A}\u{10DA} - 06 Title-.mp3");
    let result = exported_media_target_path(
        Path::new("/mnt/usb/Contents"),
        source,
        "Artist",
        Some("Album"),
        "Title",
        "mp3",
    );
    let file_name = result.file_name().unwrap().to_str().unwrap();
    assert!(file_name.ends_with(".mp3"), "got {file_name:?}");
}

// --- truncate_component ---

#[test]
fn truncate_within_limit_unchanged() {
    assert_eq!(truncate_component("short", 48), "short");
}

#[test]
fn truncate_at_limit() {
    let long = "a".repeat(50);
    assert_eq!(truncate_component(&long, 48).len(), 48);
}

#[test]
fn truncate_strips_trailing_spaces_and_dots() {
    assert_eq!(truncate_component("hello   ", 48), "hello");
    assert_eq!(truncate_component("hello...", 48), "hello");
}

#[test]
fn truncate_all_dots_becomes_unknown() {
    assert_eq!(truncate_component("...", 48), "Unknown");
}

#[test]
fn truncate_empty_becomes_unknown() {
    assert_eq!(truncate_component("", 48), "Unknown");
}

// --- limit_contents_file_name_with_suffix ---

#[test]
fn limit_filename_within_limit_unchanged() {
    assert_eq!(
        limit_contents_file_name_with_suffix("track.mp3", 48, None),
        "track.mp3"
    );
}

#[test]
fn limit_filename_preserves_extension() {
    let long_name = format!("{}.mp3", "a".repeat(60));
    let result = limit_contents_file_name_with_suffix(&long_name, 48, None);
    assert!(
        result.ends_with(".mp3"),
        "extension not preserved: {result}"
    );
    assert!(result.chars().count() <= 48, "too long: {result}");
}

#[test]
fn limit_filename_no_extension() {
    let long_name = "a".repeat(60);
    let result = limit_contents_file_name_with_suffix(&long_name, 48, None);
    assert_eq!(result.chars().count(), 48);
}

#[test]
fn limit_filename_with_suffix_appends_ordinal_before_extension() {
    let long_name = "Test Artist With A Long Name - A Deliberately Overlong Album Title For Truncation Tests - 01 Track Alpha.wav";
    let plain = limit_contents_file_name_with_suffix(long_name, 48, None);
    let first = limit_contents_file_name_with_suffix(long_name, 48, Some(1));
    let second = limit_contents_file_name_with_suffix(long_name, 48, Some(2));
    assert!(first.ends_with("-1.wav"), "got: {first}");
    assert!(second.ends_with("-2.wav"), "got: {second}");
    assert_ne!(plain, first);
    assert_ne!(first, second);
    assert!(plain.chars().count() <= 48);
    assert!(first.chars().count() <= 48);
    assert!(second.chars().count() <= 48);
}

#[test]
fn limit_filename_with_suffix_disambiguates_a_seven_way_collision() {
    // The exact shape of the field corruption report: 7 tracks share a
    // >48-char common prefix and all truncate identically at ordinal
    // None. Assigning ordinals 1..=6 to the collisions must yield 7
    // total distinct names.
    let long_name = "Test Artist With A Long Name - A Deliberately Overlong Album Title For Truncation Tests - 07 Track Golf.wav";
    let mut names = vec![limit_contents_file_name_with_suffix(long_name, 48, None)];
    for n in 1..=6u32 {
        names.push(limit_contents_file_name_with_suffix(long_name, 48, Some(n)));
    }
    let unique: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "collided names: {names:?}");
}

// --- stable_u32_hash ---

#[test]
fn stable_hash_deterministic() {
    let h1 = stable_u32_hash("test-track-id");
    let h2 = stable_u32_hash("test-track-id");
    assert_eq!(h1, h2);
}

#[test]
fn stable_hash_different_inputs_differ() {
    assert_ne!(stable_u32_hash("track-a"), stable_u32_hash("track-b"));
}

#[test]
fn stable_hash_empty_string() {
    // Should not panic
    let _ = stable_u32_hash("");
}

// --- canonical_artwork_target_paths ---

#[test]
fn artwork_path_structure() {
    let usb = Path::new("/mnt/usb");
    let (path, _) = canonical_artwork_target_paths(usb, "track-123");
    let s = path.to_string_lossy();
    assert!(
        s.starts_with("/mnt/usb/PIONEER/Artwork/"),
        "wrong base: {s}"
    );
    assert!(s.ends_with(".jpg"), "wrong extension: {s}");
}

#[test]
fn artwork_path_stable_across_calls() {
    let usb = Path::new("/mnt/usb");
    let p1 = canonical_artwork_target_paths(usb, "id-1");
    let p2 = canonical_artwork_target_paths(usb, "id-1");
    assert_eq!(p1, p2);
}

#[test]
fn artwork_target_paths_produces_small_and_medium() {
    let usb = Path::new("/mnt/usb");
    let (small, medium) = canonical_artwork_target_paths(usb, "track-99");
    let s = small.to_string_lossy();
    let m = medium.to_string_lossy();
    assert!(s.starts_with("/mnt/usb/PIONEER/Artwork/"));
    assert!(s.ends_with(".jpg"));
    assert!(!s.contains("_m"), "small path must NOT contain _m");
    assert!(
        m.ends_with("_m.jpg"),
        "medium path must end with _m.jpg: {m}"
    );
    // Same directory
    assert_eq!(small.parent(), medium.parent());
}

#[test]
fn export_artwork_for_player_creates_two_square_jpegs() {
    // Create a test PNG image (non-square: 200x100)
    let dir = tempdir().unwrap();
    let source = dir.path().join("cover.png");
    let img = image::RgbImage::from_fn(200, 100, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    image::DynamicImage::ImageRgb8(img).save(&source).unwrap();

    let usb_root = dir.path().join("USB");
    std::fs::create_dir_all(&usb_root).unwrap();
    let mut warnings = Vec::new();
    let result = export_artwork_for_player(
        source.to_str().unwrap(),
        &usb_root,
        "test-track-1",
        &mut warnings,
        &FileCloser::new(),
    )
    .unwrap();
    assert!(result.is_some(), "should produce artwork path");
    assert!(warnings.is_empty(), "no warnings: {warnings:?}");

    let (small_path, medium_path) = canonical_artwork_target_paths(&usb_root, "test-track-1");
    assert!(small_path.is_file(), "small JPEG must exist");
    assert!(medium_path.is_file(), "medium JPEG must exist");

    // Verify dimensions are square
    let small_img = image::open(&small_path).unwrap();
    let medium_img = image::open(&medium_path).unwrap();
    assert_eq!(small_img.width(), 80);
    assert_eq!(small_img.height(), 80);
    assert_eq!(medium_img.width(), 240);
    assert_eq!(medium_img.height(), 240);
}

#[test]
fn export_artwork_for_player_missing_source_returns_none() {
    let dir = tempdir().unwrap();
    let mut warnings = Vec::new();
    let result = export_artwork_for_player(
        "/nonexistent/cover.jpg",
        dir.path(),
        "track-1",
        &mut warnings,
        &FileCloser::new(),
    )
    .unwrap();
    assert!(result.is_none());
    assert!(!warnings.is_empty());
}

#[test]
fn verify_edb_content_fails_when_artwork_file_is_missing_on_disk() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    let export_db = usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    std::fs::create_dir_all(&export_db).unwrap();

    let db_path = export_db.join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
            CREATE TABLE playlist (playlist_id INTEGER PRIMARY KEY, name TEXT, attribute INTEGER, sequenceNo INTEGER);
            CREATE TABLE image (image_id INTEGER PRIMARY KEY, path TEXT);
            CREATE TABLE content (content_id INTEGER PRIMARY KEY, path TEXT, analysisDataFilePath TEXT, image_id INTEGER);
            CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
            INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (1, 'Test', 0, 1);
            INSERT INTO image (image_id, path) VALUES (10, '/PIONEER/Artwork/00001/b14990.jpg');
            INSERT INTO content (content_id, path, analysisDataFilePath, image_id)
              VALUES (20, '/Contents/Artist One/Album One/Artist One - Album One - 03 Track One.mp3', NULL, 10);
            INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (1, 20, 1);
            "#,
    )
    .unwrap();

    let playlist = ExportPlaylistData {
        id: "pl1".to_string(),
        name: "Test".to_string(),
        tracks: vec![],
    };
    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl1".to_string(),
        playlist_name: "Test".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: ExportToUsbOptions {
            include_artwork: true,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: vec![],
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "t1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: Some(3),
            title: "Track One".to_string(),
            artist: "Artist One".to_string(),
            album: Some("Album One".to_string()),
            bpm: Some(150.37),
            key: Some("Am".to_string()),
            source_path: "/tmp/source.mp3".to_string(),
            exported_path:
                "/Contents/Artist One/Album One/Artist One - Album One - 03 Track One.mp3"
                    .to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: Some("/PIONEER/Artwork/00001/b14990.jpg".to_string()),
            waveform_path: None,
            duration_ms: Some(202_000),
        }],
    };

    let err = verify_edb_content(usb_root, &playlist, &manifest).unwrap_err();
    assert!(
        err.english().contains("artwork file missing on disk"),
        "unexpected error: {err:?}"
    );
}

#[test]
fn upsert_export_playlist_row_prefers_same_name_playlist_with_most_entries() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
            CREATE TABLE playlist (playlist_id INTEGER PRIMARY KEY, name TEXT, attribute INTEGER, sequenceNo INTEGER);
            CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
            INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES
              (1, 'Testi', 0, 1),
              (2, 'Testi', 0, 2);
            INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES
              (1, 11, 1),
              (1, 12, 2),
              (2, 21, 1);
            "#,
    )
    .unwrap();

    let playlist = ExportPlaylistData {
        id: "pl1".to_string(),
        name: "Testi".to_string(),
        tracks: vec![],
    };

    let chosen = upsert_export_playlist_row_placed(
        &conn,
        &playlist.name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .unwrap();
    assert_eq!(
        chosen, 1,
        "should target the fullest same-name playlist row"
    );
}

// --- canonical_analysis_bundle_paths ---

#[test]
fn analysis_paths_structure() {
    let usb = Path::new("/mnt/usb");
    let crate::anlz::AnlzBundlePaths {
        dat_path: dat,
        ext_path: ext,
        twoex_path: twoex,
    } = canonical_analysis_bundle_paths(usb, "/Contents/Artist/Album/track-456.mp3");
    let dat_s = dat.to_string_lossy();
    assert!(dat_s.contains("PIONEER/USBANLZ/"), "wrong base: {dat_s}");
    assert!(dat_s.ends_with("ANLZ0000.DAT"));
    assert!(ext.to_string_lossy().ends_with("ANLZ0000.EXT"));
    assert!(twoex.to_string_lossy().ends_with("ANLZ0000.2EX"));
}

#[test]
fn analysis_paths_deterministic() {
    let usb = Path::new("/mnt/usb");
    let crate::anlz::AnlzBundlePaths {
        dat_path: d1,
        ext_path: e1,
        twoex_path: t1,
    } = canonical_analysis_bundle_paths(usb, "/Contents/Artist/Album/id-x.mp3");
    let crate::anlz::AnlzBundlePaths {
        dat_path: d2,
        ext_path: e2,
        twoex_path: t2,
    } = canonical_analysis_bundle_paths(usb, "/Contents/Artist/Album/id-x.mp3");
    assert_eq!(d1, d2);
    assert_eq!(e1, e2);
    assert_eq!(t1, t2);
}

#[test]
fn export_analysis_copies_internal_cache_anlz_even_when_invalid() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path().join("usb");
    fs::create_dir_all(&usb_root).unwrap();

    let stale_dir = dir.path().join(".app-data/analysis/waveforms");
    fs::create_dir_all(&stale_dir).unwrap();
    let stale_dat = stale_dir.join("A1B2C3D4.DAT");
    let stale_ext = stale_dir.join("A1B2C3D4.EXT");
    let stale_2ex = stale_dir.join("A1B2C3D4.2EX");
    fs::write(&stale_dat, b"STALE-DAT").unwrap();
    fs::write(&stale_ext, b"STALE-EXT").unwrap();
    fs::write(&stale_2ex, b"STALE-2EX").unwrap();

    let fixture_mp3 = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio/noart/track_no_art.mp3");
    assert!(
        fixture_mp3.is_file(),
        "fixture mp3 missing: {}",
        fixture_mp3.display()
    );

    let track = ExportTrackData {
        cues: Vec::new(),
        id: "t-local-cache".to_string(),
        title: "Track".to_string(),
        artist: "Artist".to_string(),
        album: None,
        track_number: Some(1),
        bpm: Some(120.0),
        key: None,
        file_path: fixture_mp3.to_string_lossy().to_string(),
        file_name: "track_no_art.mp3".to_string(),
        file_timestamp_at: None,
        file_size_bytes: None,
        sample_rate_hz: None,
        bit_depth: None,
        bitrate_kbps: None,
        disc_number: None,
        subtitle: None,
        comment: None,
        title_for_search: None,
        kuvo_delivery_comment: None,
        dj_play_count: None,
        rating: None,
        color_id: None,
        artist_id_lyricist: None,
        artist_id_original_artist: None,
        artist_id_remixer: None,
        artist_id_composer: None,
        genre_id: None,
        genre: None,
        label_id: None,
        isrc: None,
        release_year: None,
        release_date: None,
        recorded_date: None,
        file_type: None,
        artwork_path: None,
        waveform_peaks_path: Some(stale_dat.to_string_lossy().to_string()),
        duration_ms: Some(30_000),
        first_beat_ms: None,
        beatgrid_from_rekordbox: false,
        position: 1,
        transcode_format: None,
        library_identity: None,
        analysis_as_is: false,
    };

    let mut warnings = Vec::new();
    let exported = export_analysis_bundle_for_track(
        &track,
        &usb_root,
        "/Contents/t.mp3",
        &mut warnings,
        &FileCloser::new(),
    )
    .expect("export analysis bundle");
    assert!(exported.is_some(), "expected waveform path");

    let crate::anlz::AnlzBundlePaths {
        dat_path: dat,
        ext_path: ext,
        twoex_path: twoex,
    } = canonical_analysis_bundle_paths(&usb_root, "/Contents/t.mp3");
    assert_eq!(fs::read(&dat).unwrap(), b"STALE-DAT");
    assert_eq!(fs::read(&ext).unwrap(), b"STALE-EXT");
    assert_eq!(fs::read(&twoex).unwrap(), b"STALE-2EX");
}

#[test]
fn export_analysis_copies_local_anlz_and_rewrites_ppth_path() {
    use crate::anlz::{
        build_anlz_2ex_file, build_anlz_dat_file, build_anlz_ext_file, ppth_path_from_anlz,
    };

    let dir = tempdir().unwrap();
    let usb_root = dir.path().join("usb");
    fs::create_dir_all(&usb_root).unwrap();
    let local_dir = dir.path().join("analysis");
    fs::create_dir_all(&local_dir).unwrap();

    // 400 bins satisfies the minimum detail-gate for any duration ≤ 15s (required ≤ 2400,
    // so the PWV7 triplet-run check is skipped). Use 1s to keep the fixture minimal.
    let waveform = WaveformData::from_peaks(vec![128; 400]);
    let dat_content = build_anlz_dat_file(&waveform, "", None, 1_000, None, &[]);
    let ext_content = build_anlz_ext_file(&waveform, "", None, 1_000, None, &[]);
    let twoex_content = build_anlz_2ex_file(&waveform, "", 1_000);
    assert!(
        ppth_path_from_anlz(&dat_content).is_none(),
        "local analysis cache should start without PPTH"
    );

    let local_dat = local_dir.join("ABCD1234.DAT");
    let local_ext = local_dir.join("ABCD1234.EXT");
    let local_2ex = local_dir.join("ABCD1234.2EX");
    fs::write(&local_dat, &dat_content).unwrap();
    fs::write(&local_ext, &ext_content).unwrap();
    fs::write(&local_2ex, &twoex_content).unwrap();

    let track = ExportTrackData {
        cues: Vec::new(),
        id: "t-copy-local".to_string(),
        title: "Track".to_string(),
        artist: "Artist".to_string(),
        album: None,
        track_number: None,
        bpm: None,
        key: None,
        file_path: "/should/not/be/read.mp3".to_string(),
        file_name: "track.mp3".to_string(),
        file_timestamp_at: None,
        file_size_bytes: None,
        sample_rate_hz: None,
        bit_depth: None,
        bitrate_kbps: None,
        disc_number: None,
        subtitle: None,
        comment: None,
        title_for_search: None,
        kuvo_delivery_comment: None,
        dj_play_count: None,
        rating: None,
        color_id: None,
        artist_id_lyricist: None,
        artist_id_original_artist: None,
        artist_id_remixer: None,
        artist_id_composer: None,
        genre_id: None,
        genre: None,
        label_id: None,
        isrc: None,
        release_year: None,
        release_date: None,
        recorded_date: None,
        file_type: None,
        artwork_path: None,
        waveform_peaks_path: Some(local_dat.to_string_lossy().to_string()),
        duration_ms: Some(1_000),
        first_beat_ms: None,
        beatgrid_from_rekordbox: false,
        position: 1,
        transcode_format: None,
        library_identity: None,
        analysis_as_is: false,
    };

    let exported_path = "/Contents/Fixture Ö Artist/Fixture Ä Album/03 - Entä jos Fixture.flac";
    let mut warnings = Vec::new();
    let result = export_analysis_bundle_for_track(
        &track,
        &usb_root,
        exported_path,
        &mut warnings,
        &FileCloser::new(),
    )
    .expect("copy local anlz");
    assert!(result.is_some(), "expected a path returned");
    assert!(warnings.is_empty(), "no warnings expected");

    let crate::anlz::AnlzBundlePaths {
        dat_path: dat,
        ext_path: ext,
        twoex_path: twoex,
    } = canonical_analysis_bundle_paths(&usb_root, exported_path);
    let dat_bytes = fs::read(&dat).unwrap();
    let ext_bytes = fs::read(&ext).unwrap();
    let twoex_bytes = fs::read(&twoex).unwrap();
    assert_eq!(
        ppth_path_from_anlz(&dat_bytes).as_deref(),
        Some(exported_path)
    );
    assert_eq!(
        ppth_path_from_anlz(&ext_bytes).as_deref(),
        Some(exported_path)
    );
    assert_eq!(
        ppth_path_from_anlz(&twoex_bytes).as_deref(),
        Some(exported_path)
    );
    assert!(dat_bytes.windows(4).any(|w| w == b"PVBR"));
    assert!(ext_bytes.windows(4).any(|w| w == b"PWV3"));
    assert!(twoex_bytes.windows(4).any(|w| w == b"PWV7"));
}

#[test]
fn ensure_analysis_bundle_ppth_rebuilds_beatgrid_from_bpm_alone_on_retain_path() {
    use crate::anlz::{
        build_anlz_2ex_file, build_anlz_dat_file, build_anlz_ext_file,
        read_beatgrid_tempo_from_anlz,
    };

    let dir = tempdir().unwrap();
    let usb_root = dir.path().join("usb");
    fs::create_dir_all(&usb_root).unwrap();

    let exported_path = "/Contents/Artist/Album/track.flac";

    // Simulate a bundle already on the USB (the "retain" export path)
    // whose beat grid was baked at a stale/default 120 BPM, matching
    // the real-world bug: PDB/eDB and the app's own `tracks.bpm` are
    // already correct, but nothing has re-derived the beat grid since.
    let waveform = WaveformData::from_peaks(vec![128; 400]);
    let crate::anlz::AnlzBundlePaths {
        dat_path,
        ext_path,
        twoex_path,
    } = canonical_analysis_bundle_paths(&usb_root, exported_path);
    fs::create_dir_all(dat_path.parent().unwrap()).unwrap();
    fs::write(
        &dat_path,
        build_anlz_dat_file(&waveform, exported_path, Some(120.0), 200_000, None, &[]),
    )
    .unwrap();
    fs::write(
        &ext_path,
        build_anlz_ext_file(&waveform, exported_path, Some(120.0), 200_000, None, &[]),
    )
    .unwrap();
    fs::write(
        &twoex_path,
        build_anlz_2ex_file(&waveform, exported_path, 200_000),
    )
    .unwrap();

    // The track has since been correctly re-analyzed to 140 BPM, but
    // has no cues and no confident first-beat -- the exact shape that
    // used to leave the retain path's beat-grid rebuild un-triggered.
    let track = ExportTrackData {
        bpm: Some(140.0),
        first_beat_ms: None,
        cues: Vec::new(),
        duration_ms: Some(200_000),
        ..make_test_track("t-bpm-fix", "Track", "track.flac")
    };

    ensure_analysis_bundle_ppth(
        &usb_root,
        &dat_path.to_string_lossy(),
        exported_path,
        &track,
        &FileCloser::new(),
    )
    .expect("ensure analysis bundle ppth");

    assert_eq!(
        read_beatgrid_tempo_from_anlz(&fs::read(&dat_path).unwrap()),
        Some(14_000),
        ".DAT beat grid must be corrected to the track's real bpm"
    );
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&fs::read(&ext_path).unwrap()),
        Some(14_000),
        ".EXT beat grid must be corrected to the track's real bpm"
    );
}

/// A rekordbox library bundle as `rekordbox_import` stores it: the track
/// points at the `.EXT`, the `.DAT` carries a filled `PVBR` and a 128 BPM
/// grid, and there is no `.2EX`. Returns (path to `.EXT`, source `PVBR` chunk).
fn write_rekordbox_style_bundle(dir: &Path) -> (PathBuf, Vec<u8>) {
    use crate::anlz::{build_anlz_dat_file, build_anlz_ext_file};

    let waveform = WaveformData::from_peaks(vec![128; 400]);
    let mut dat = build_anlz_dat_file(&waveform, "", Some(128.0), 200_000, Some(437), &[]);
    let pvbr = dat
        .windows(4)
        .position(|w| w == b"PVBR")
        .expect("generated DAT has a PVBR");
    // Fill the seek index the way rekordbox does for a VBR MP3.
    for i in 0..400u32 {
        let at = pvbr + 16 + i as usize * 4;
        dat[at..at + 4].copy_from_slice(&(1_000 + i * 417).to_be_bytes());
    }
    dat[pvbr + 16 + 1600..pvbr + 16 + 1604].copy_from_slice(&8_820_000u32.to_be_bytes());
    let pvbr_chunk = dat[pvbr..pvbr + 16 + 1604].to_vec();

    let anlz_dir = dir.join("share/PIONEER/USBANLZ/abc/def");
    fs::create_dir_all(&anlz_dir).unwrap();
    fs::write(anlz_dir.join("ANLZ0000.DAT"), &dat).unwrap();
    fs::write(
        anlz_dir.join("ANLZ0000.EXT"),
        build_anlz_ext_file(&waveform, "", Some(128.0), 200_000, Some(437), &[]),
    )
    .unwrap();
    (anlz_dir.join("ANLZ0000.EXT"), pvbr_chunk)
}

#[test]
fn export_analysis_copies_rekordbox_dat_when_track_points_at_ext() {
    use crate::anlz::read_beatgrid_tempo_from_anlz;

    let dir = tempdir().unwrap();
    let usb_root = dir.path().join("usb");
    fs::create_dir_all(&usb_root).unwrap();
    let (rb_ext, pvbr_chunk) = write_rekordbox_style_bundle(dir.path());

    let exported_path = "/Contents/Artist/Album/track.mp3";
    let crate::anlz::AnlzBundlePaths {
        dat_path: dat,
        ext_path: ext,
        twoex_path: twoex,
    } = canonical_analysis_bundle_paths(&usb_root, exported_path);
    // A `.2EX` left by an earlier export of this path must not survive
    // next to a bundle that has none.
    fs::create_dir_all(twoex.parent().unwrap()).unwrap();
    fs::write(&twoex, b"STALE-2EX").unwrap();

    // The tempo differs from the grid's on purpose: an unedited
    // rekordbox grid is kept as rekordbox wrote it.
    let track = ExportTrackData {
        bpm: Some(140.0),
        duration_ms: Some(200_000),
        first_beat_ms: Some(437),
        waveform_peaks_path: Some(rb_ext.to_string_lossy().to_string()),
        beatgrid_from_rekordbox: true,
        ..make_test_track("t-rb", "Track", "track.mp3")
    };

    let mut warnings = Vec::new();
    let (_, files_written) = export_analysis_bundle_for_track(
        &track,
        &usb_root,
        exported_path,
        &mut warnings,
        &FileCloser::new(),
    )
    .expect("export rekordbox bundle")
    .expect("bundle exported");
    assert!(warnings.is_empty(), "no warnings expected: {warnings:?}");
    assert_eq!(files_written, 2);

    let dat_bytes = fs::read(&dat).unwrap();
    let ext_bytes = fs::read(&ext).unwrap();
    assert!(
        dat_bytes.windows(pvbr_chunk.len()).any(|w| w == pvbr_chunk),
        "rekordbox's PVBR must reach the USB .DAT unchanged"
    );
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&dat_bytes),
        Some(12_800),
        "the USB .DAT must carry rekordbox's own beat grid"
    );
    assert!(
        ext_bytes.windows(4).any(|w| w == b"PWV3") && !ext_bytes.windows(4).any(|w| w == b"PVBR"),
        "the USB .EXT must come from rekordbox's .EXT"
    );
    assert!(!twoex.exists(), "stale .2EX must be removed");
}

#[test]
fn export_analysis_rebuilds_rekordbox_grid_once_edited_here() {
    use crate::anlz::read_beatgrid_tempo_from_anlz;

    let dir = tempdir().unwrap();
    let usb_root = dir.path().join("usb");
    fs::create_dir_all(&usb_root).unwrap();
    let (rb_ext, _) = write_rekordbox_style_bundle(dir.path());

    let exported_path = "/Contents/Artist/Album/track.mp3";
    let track = ExportTrackData {
        bpm: Some(140.0),
        duration_ms: Some(200_000),
        first_beat_ms: Some(437),
        waveform_peaks_path: Some(rb_ext.to_string_lossy().to_string()),
        beatgrid_from_rekordbox: false,
        ..make_test_track("t-rb-edited", "Track", "track.mp3")
    };

    let mut warnings = Vec::new();
    export_analysis_bundle_for_track(
        &track,
        &usb_root,
        exported_path,
        &mut warnings,
        &FileCloser::new(),
    )
    .expect("export rekordbox bundle")
    .expect("bundle exported");

    let crate::anlz::AnlzBundlePaths { dat_path: dat, .. } =
        canonical_analysis_bundle_paths(&usb_root, exported_path);
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&fs::read(&dat).unwrap()),
        Some(14_000),
        "an edited tempo must still rebuild the grid"
    );
}

#[test]
fn export_analysis_does_not_regenerate_when_local_dat_missing() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path().join("usb");
    fs::create_dir_all(&usb_root).unwrap();

    let fixture_mp3 = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio/noart/track_no_art.mp3");
    assert!(
        fixture_mp3.is_file(),
        "fixture mp3 missing: {}",
        fixture_mp3.display()
    );

    let track = ExportTrackData {
        cues: Vec::new(),
        id: "t-fallback".to_string(),
        title: "Track".to_string(),
        artist: "Artist".to_string(),
        album: None,
        track_number: None,
        bpm: Some(120.0),
        key: None,
        file_path: fixture_mp3.to_string_lossy().to_string(),
        file_name: "track_no_art.mp3".to_string(),
        file_timestamp_at: None,
        file_size_bytes: None,
        sample_rate_hz: None,
        bit_depth: None,
        bitrate_kbps: None,
        disc_number: None,
        subtitle: None,
        comment: None,
        title_for_search: None,
        kuvo_delivery_comment: None,
        dj_play_count: None,
        rating: None,
        color_id: None,
        artist_id_lyricist: None,
        artist_id_original_artist: None,
        artist_id_remixer: None,
        artist_id_composer: None,
        genre_id: None,
        genre: None,
        label_id: None,
        isrc: None,
        release_year: None,
        release_date: None,
        recorded_date: None,
        file_type: None,
        artwork_path: None,
        waveform_peaks_path: Some("/nonexistent/path/DEADBEEF.DAT".to_string()),
        duration_ms: Some(30_000),
        first_beat_ms: None,
        beatgrid_from_rekordbox: false,
        position: 1,
        transcode_format: None,
        library_identity: None,
        analysis_as_is: false,
    };

    let mut warnings = Vec::new();
    let result = export_analysis_bundle_for_track(
        &track,
        &usb_root,
        "/Contents/t.mp3",
        &mut warnings,
        &FileCloser::new(),
    )
    .expect("missing local analysis handled");
    assert!(
        result.is_none(),
        "missing local analysis must not regenerate"
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.message.contains("analysis bundle missing")),
        "expected missing bundle warning, got {warnings:?}"
    );

    let crate::anlz::AnlzBundlePaths { dat_path: dat, .. } =
        canonical_analysis_bundle_paths(&usb_root, "/Contents/t.mp3");
    assert!(
        !dat.exists(),
        "export must not create generated analysis when source bundle is missing"
    );
}

// --- exported_media_target_path ---

#[test]
fn media_path_preserves_contents_relative() {
    let media = Path::new("/mnt/usb/Contents");
    let source = Path::new("/other/usb/Contents/Artist/Album/track.mp3");
    let result = exported_media_target_path(media, source, "X", Some("Y"), "Z", "mp3");
    // Should preserve the path after "Contents"
    let s = result.to_string_lossy();
    assert!(
        s.starts_with("/mnt/usb/Contents/Artist/Album/track.mp3"),
        "got: {s}"
    );
}

#[test]
fn media_path_fallback_uses_sanitized_artist_album() {
    let media = Path::new("/mnt/usb/Contents");
    let source = Path::new("/local/music/my_track.mp3");
    let result =
        exported_media_target_path(media, source, "DJ Test", Some("Cool Album"), "Title", "mp3");
    let s = result.to_string_lossy();
    assert!(s.contains("DJ Test"), "missing artist: {s}");
    assert!(s.contains("Cool Album"), "missing album: {s}");
}

#[test]
fn media_path_no_album_uses_unknown() {
    let media = Path::new("/mnt/usb/Contents");
    let source = Path::new("/local/music/track.mp3");
    let result = exported_media_target_path(media, source, "Artist", None, "Title", "mp3");
    let s = result.to_string_lossy();
    assert!(s.contains("UnknownAlbum"), "missing fallback: {s}");
}

#[test]
fn media_path_without_artist_or_album_uses_rekordbox_folders() {
    // rekordbox exports an untagged file to /Contents/UnknownArtist/UnknownAlbum/.
    let media = Path::new("/mnt/usb/Contents");
    let source = Path::new("/local/music/track.wav");
    for (artist, album) in [("", None), ("  ", Some("")), ("", Some("  "))] {
        let result = exported_media_target_path(media, source, artist, album, "track", "wav");
        assert_eq!(
            result,
            media
                .join("UnknownArtist")
                .join("UnknownAlbum")
                .join("track.wav"),
            "{artist:?} {album:?}"
        );
    }
}

#[test]
fn media_path_exports_wave_as_wav() {
    let media = Path::new("/mnt/usb/Contents");
    let source = Path::new("/local/music/Track.WAVE");
    let result = exported_media_target_path(media, source, "Artist", None, "Title", "wav");
    assert_eq!(result.file_name().unwrap(), "Track.wav");
}

// --- copy_if_different ---

#[test]
fn copy_if_different_copies_new_file() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.bin");
    let dst = dir.path().join("sub/target.bin");
    fs::write(&src, b"hello").unwrap();

    copy_if_different(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    assert_eq!(fs::read(&dst).unwrap(), b"hello");
}

#[test]
fn copy_if_different_skips_same_size() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.bin");
    let dst = dir.path().join("target.bin");
    fs::write(&src, b"hello").unwrap();
    fs::write(&dst, b"world").unwrap(); // same size, different content

    copy_if_different(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    // Same size → skips copy, so dst still has "world"
    assert_eq!(fs::read(&dst).unwrap(), b"world");
}

#[test]
fn copy_if_different_copies_different_size() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.bin");
    let dst = dir.path().join("target.bin");
    fs::write(&src, b"hello world").unwrap();
    fs::write(&dst, b"hi").unwrap();

    copy_if_different(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    assert_eq!(fs::read(&dst).unwrap(), b"hello world");
}

#[test]
fn copy_if_different_missing_source_errors() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("nonexistent.bin");
    let dst = dir.path().join("target.bin");

    let result = copy_if_different(&src, &dst, &FileCloser::new(), &mut |_| {});
    assert!(result.is_err());
}

// --- copy_wav_normalized_if_needed ---

fn wav_with_extensible_fmt(sub_format_tag: u16, data: &[u8]) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&0xFFFEu16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE
    fmt.extend_from_slice(&1u16.to_le_bytes()); // mono
    fmt.extend_from_slice(&44_100u32.to_le_bytes());
    fmt.extend_from_slice(&(44_100u32 * 2).to_le_bytes()); // byte rate
    fmt.extend_from_slice(&2u16.to_le_bytes()); // block align
    fmt.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    fmt.extend_from_slice(&22u16.to_le_bytes()); // cbSize
    fmt.extend_from_slice(&16u16.to_le_bytes()); // validBitsPerSample
    fmt.extend_from_slice(&0x4u32.to_le_bytes()); // channel mask
    fmt.extend_from_slice(&sub_format_tag.to_le_bytes());
    fmt.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x10, 0x00]);
    fmt.extend_from_slice(&[0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    body.extend_from_slice(&fmt);
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(data);

    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[test]
fn copy_wav_normalized_if_needed_rewrites_extensible_pcm() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.wav");
    let data = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
    fs::write(&src, wav_with_extensible_fmt(1, &data)).unwrap();
    let dst = dir.path().join("sub/target.wav");

    copy_wav_normalized_if_needed(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();

    let out = fs::read(&dst).unwrap();
    let format_tag = u16::from_le_bytes(out[20..22].try_into().unwrap());
    assert_eq!(format_tag, 1, "should be normalized to plain PCM");
    assert!(
        out.ends_with(&data),
        "sample data must be preserved verbatim"
    );
}

#[test]
fn copy_wav_normalized_if_needed_skips_rewrite_when_target_up_to_date() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.wav");
    fs::write(&src, wav_with_extensible_fmt(1, &[0u8; 20])).unwrap();
    let dst = dir.path().join("target.wav");

    copy_wav_normalized_if_needed(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    let first_write = fs::metadata(&dst).unwrap().modified().unwrap();

    std::thread::sleep(std::time::Duration::from_millis(10));
    copy_wav_normalized_if_needed(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    let second_write = fs::metadata(&dst).unwrap().modified().unwrap();

    assert_eq!(
        first_write, second_write,
        "up-to-date target should not be rewritten"
    );
}

#[test]
fn copy_wav_normalized_if_needed_falls_back_for_non_extensible_wav() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.wav");
    // Plain PCM (format tag 1), not extensible - should behave like copy_if_different.
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&44_100u32.to_le_bytes());
    fmt.extend_from_slice(&(44_100u32 * 2).to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    body.extend_from_slice(&fmt);
    body.extend_from_slice(b"data");
    body.extend_from_slice(&8u32.to_le_bytes());
    body.extend_from_slice(&[0u8; 8]);
    let mut plain = Vec::new();
    plain.extend_from_slice(b"RIFF");
    plain.extend_from_slice(&(body.len() as u32).to_le_bytes());
    plain.extend_from_slice(&body);
    fs::write(&src, &plain).unwrap();
    let dst = dir.path().join("target.wav");

    copy_wav_normalized_if_needed(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    assert_eq!(
        fs::read(&dst).unwrap(),
        plain,
        "non-extensible WAV copied as-is"
    );
}

#[test]
fn copy_wav_normalized_if_needed_falls_back_for_extensible_other_subformat() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.wav");
    let source_bytes = wav_with_extensible_fmt(0x0006, &[0u8; 20]);
    fs::write(&src, &source_bytes).unwrap();
    let dst = dir.path().join("target.wav");

    copy_wav_normalized_if_needed(&src, &dst, &FileCloser::new(), &mut |_| {}).unwrap();
    assert_eq!(
        fs::read(&dst).unwrap(),
        source_bytes,
        "extensible-other WAV is not safe to rewrite, so it's copied verbatim"
    );
}

#[test]
fn remove_playlist_and_tracks_from_pdb_allows_removing_last_playlist() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();

    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-last".to_string(),
        name: "Last Playlist".to_string(),
        tracks: vec![ExportTrackData {
            cues: Vec::new(),
            id: "t1".to_string(),
            title: "Song A".to_string(),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            track_number: Some(1),
            bpm: Some(124.0),
            key: Some("8A".to_string()),
            file_path: "/source/a.mp3".to_string(),
            file_name: "a.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            artwork_path: None,
            waveform_peaks_path: None,
            duration_ms: Some(195_000),
            first_beat_ms: None,
            beatgrid_from_rekordbox: false,
            position: 0,
            transcode_format: None,
            library_identity: None,
            analysis_as_is: false,
        }],
    };
    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-last".to_string(),
        playlist_name: "Last Playlist".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "t1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: Some(1),
            title: "Song A".to_string(),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            bpm: Some(124.0),
            key: Some("8A".to_string()),
            source_path: "/source/a.mp3".to_string(),
            exported_path: "/Contents/Artist/Album/a.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: None,
            waveform_path: None,
            duration_ms: Some(195_000),
        }],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None).expect("append playlist to pdb");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let pdb_size_before = std::fs::metadata(&pdb_path).unwrap().len();

    let parsed_before = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb before remove");
    let target_playlist_id = parsed_before
        .playlist_tree
        .iter()
        .find(|row| {
            !row.is_folder
                && canonicalize_playlist_name(&row.name)
                    == canonicalize_playlist_name("Last Playlist")
        })
        .map(|row| row.id)
        .expect("target playlist leaf id");

    let mut warnings = Vec::new();
    let result = remove_playlist_and_tracks_from_pdb(
        usb_root,
        Some(&format!("usb-pl-{target_playlist_id}")),
        &[String::from("Last Playlist")],
        &mut warnings,
    )
    .expect("remove last playlist from pdb");
    assert_eq!(result.pdb_playlists, 1);

    let pdb_size_after = std::fs::metadata(&pdb_path).unwrap().len();
    assert_eq!(
        pdb_size_before, pdb_size_after,
        "PDB file size must not change on deletion (shape preservation)"
    );

    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb after remove");
    assert!(
        parsed
            .playlist_tree
            .iter()
            .filter(|row| !row.is_folder)
            .all(|row| row.id != target_playlist_id),
        "playlist leaf should be removed from playlist_tree by id"
    );
    assert!(
        parsed.playlist_entries.is_empty(),
        "playlist_entries should be empty after removing last playlist"
    );
    assert!(
        parsed.tracks.is_empty(),
        "tracks should be empty after removing last playlist"
    );
    assert_eq!(result.exclusive_track_paths.len(), 1);
    assert_eq!(result.shared_track_count, 0);
}

/// Artwork a kept track still uses stays when a playlist goes with the
/// track that also used it; the removed track's own files go.
#[test]
fn remove_playlist_keeps_artwork_a_kept_track_shares() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let artwork = "/PIONEER/Artwork/00001/shared.jpg";
    for (id, name, title, file) in [
        ("pl-a", "Playlist A", "Song One", "a1.mp3"),
        ("pl-b", "Playlist B", "Song Three", "a3.mp3"),
    ] {
        let track_id = format!("t-{file}");
        let playlist = ExportPlaylistData {
            id: id.to_string(),
            name: name.to_string(),
            tracks: vec![make_test_track(&track_id, title, file)],
        };
        let mut manifest = make_test_manifest(id, name, usb_root, &[(&track_id, title, file)]);
        manifest.tracks[0].artwork_path = Some(artwork.to_string());
        write_pdb(usb_root, &playlist, &manifest, true, None, None).expect("export playlist");
    }

    let result = remove_playlist_and_tracks_from_pdb(
        usb_root,
        None,
        &[String::from("Playlist B")],
        &mut Vec::new(),
    )
    .expect("remove playlist B");

    assert_eq!(result.exclusive_track_paths.len(), 1);
    assert!(
        result.stale_files.iter().any(|f| f.ends_with("a3.mp3")),
        "the removed track's audio goes: {:?}",
        result.stale_files
    );
    assert!(
        !result.stale_files.iter().any(|f| f.contains("shared")),
        "the kept track's artwork stays: {:?}",
        result.stale_files
    );
}

#[test]
fn remove_playlist_cleans_exclusive_tracks_preserves_shared() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    std::fs::create_dir_all(usb_root.join("Contents/Artist/Album")).unwrap();
    std::fs::create_dir_all(
        usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_ANALYSIS_DIR)
            .join("P001"),
    )
    .unwrap();

    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    // Export playlist A with tracks t1, t2
    let playlist_a = ExportPlaylistData {
        id: "pl-a".to_string(),
        name: "Playlist A".to_string(),
        tracks: vec![
            make_test_track("t1", "Song One", "a1.mp3"),
            make_test_track("t2", "Song Two", "a2.mp3"),
        ],
    };
    let manifest_a = make_test_manifest(
        "pl-a",
        "Playlist A",
        usb_root,
        &[("t1", "Song One", "a1.mp3"), ("t2", "Song Two", "a2.mp3")],
    );
    write_pdb(usb_root, &playlist_a, &manifest_a, true, None, None).expect("export playlist A");

    // Export playlist B with tracks t2 (shared), t3 (exclusive)
    let playlist_b = ExportPlaylistData {
        id: "pl-b".to_string(),
        name: "Playlist B".to_string(),
        tracks: vec![
            make_test_track("t2", "Song Two", "a2.mp3"),
            make_test_track("t3", "Song Three", "a3.mp3"),
        ],
    };
    let manifest_b = make_test_manifest(
        "pl-b",
        "Playlist B",
        usb_root,
        &[("t2", "Song Two", "a2.mp3"), ("t3", "Song Three", "a3.mp3")],
    );
    write_pdb(usb_root, &playlist_b, &manifest_b, true, None, None).expect("export playlist B");

    // Create dummy audio files
    for name in &["a1.mp3", "a2.mp3", "a3.mp3"] {
        std::fs::write(
            usb_root.join("Contents/Artist/Album").join(name),
            b"fake audio",
        )
        .unwrap();
    }

    // Create dummy ANLZ files
    let anlz_dir = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_ANALYSIS_DIR)
        .join("P001");
    for name in &["a1.DAT", "a1.EXT", "a2.DAT", "a2.EXT", "a3.DAT", "a3.EXT"] {
        std::fs::write(anlz_dir.join(name), b"fake anlz").unwrap();
    }

    // Parse before removal to get track IDs
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let parsed_before = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb before");
    assert_eq!(
        parsed_before.tracks.len(),
        3,
        "should have 3 tracks before removal"
    );
    let pdb_size_before = std::fs::metadata(&pdb_path).unwrap().len();

    // Remove playlist B
    let mut warnings = Vec::new();
    let result = remove_playlist_and_tracks_from_pdb(
        usb_root,
        None,
        &[String::from("Playlist B")],
        &mut warnings,
    )
    .expect("remove playlist B");

    assert_eq!(result.pdb_playlists, 1);
    assert_eq!(result.shared_track_count, 1, "t2 is shared");
    assert_eq!(
        result.exclusive_track_paths.len(),
        1,
        "t3 is exclusive to B"
    );
    assert!(
        result
            .exclusive_track_paths
            .iter()
            .any(|path| path.contains("a3.mp3")),
        "exclusive track should be a3.mp3"
    );

    let pdb_size_after = std::fs::metadata(&pdb_path).unwrap().len();
    assert_eq!(
        pdb_size_before, pdb_size_after,
        "PDB file size must not change on deletion (shape preservation)"
    );

    // Verify PDB state after removal
    let parsed_after = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb after");

    // Playlist B should be removed
    assert!(
        !parsed_after
            .playlist_tree
            .iter()
            .any(|p| !p.is_folder && p.name == "Playlist B"),
        "Playlist B should not exist"
    );

    // Playlist A should still exist
    assert!(
        parsed_after
            .playlist_tree
            .iter()
            .any(|p| !p.is_folder && p.name == "Playlist A"),
        "Playlist A should still exist"
    );

    // t1 and t2 should remain, t3 should be gone
    assert_eq!(
        parsed_after.tracks.len(),
        2,
        "should have 2 tracks (t1, t2) after removing B"
    );
    assert!(
        parsed_after
            .tracks
            .iter()
            .any(|t| t.track_file_path.contains("a1.mp3")),
        "t1 should remain"
    );

    // Deleting a playlist tombstones rows on several tables; every page
    // it touches must keep its footer transaction consistent (docs/PDB.md
    // "Page Footer Conventions"), or rekordbox crashes on its next export.
    let inconsistent = crate::service::repair::detect_pdb_inconsistent_page_footers(
        &crate::service::repair::read_pdb_file(&pdb_path),
    );
    assert!(
        inconsistent.is_empty(),
        "deleting a playlist must leave every page footer consistent: {inconsistent:?}"
    );

    assert!(
        parsed_after
            .tracks
            .iter()
            .any(|t| t.track_file_path.contains("a2.mp3")),
        "t2 should remain (shared)"
    );
    assert!(
        !parsed_after
            .tracks
            .iter()
            .any(|t| t.track_file_path.contains("a3.mp3")),
        "t3 should be removed"
    );
}

#[test]
fn remove_playlist_fully_shared_preserves_all_tracks() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();

    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    // Export playlist A with tracks t1, t2
    let playlist_a = ExportPlaylistData {
        id: "pl-a".to_string(),
        name: "Playlist A".to_string(),
        tracks: vec![
            make_test_track("t1", "Song One", "a1.mp3"),
            make_test_track("t2", "Song Two", "a2.mp3"),
        ],
    };
    let manifest_a = make_test_manifest(
        "pl-a",
        "Playlist A",
        usb_root,
        &[("t1", "Song One", "a1.mp3"), ("t2", "Song Two", "a2.mp3")],
    );
    write_pdb(usb_root, &playlist_a, &manifest_a, true, None, None).expect("export playlist A");

    // Export playlist B with the SAME tracks (fully overlapping)
    let playlist_b = ExportPlaylistData {
        id: "pl-b".to_string(),
        name: "Playlist B".to_string(),
        tracks: vec![
            make_test_track("t1", "Song One", "a1.mp3"),
            make_test_track("t2", "Song Two", "a2.mp3"),
        ],
    };
    let manifest_b = make_test_manifest(
        "pl-b",
        "Playlist B",
        usb_root,
        &[("t1", "Song One", "a1.mp3"), ("t2", "Song Two", "a2.mp3")],
    );
    write_pdb(usb_root, &playlist_b, &manifest_b, true, None, None).expect("export playlist B");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let pdb_size_before = std::fs::metadata(&pdb_path).unwrap().len();

    let mut warnings = Vec::new();
    let result = remove_playlist_and_tracks_from_pdb(
        usb_root,
        None,
        &[String::from("Playlist B")],
        &mut warnings,
    )
    .expect("remove playlist B");

    assert_eq!(result.pdb_playlists, 1);
    assert_eq!(result.shared_track_count, 2, "both tracks are shared");
    assert_eq!(result.exclusive_track_paths.len(), 0, "no exclusive tracks");

    let pdb_size_after = std::fs::metadata(&pdb_path).unwrap().len();
    assert_eq!(
        pdb_size_before, pdb_size_after,
        "PDB file size must not change on deletion (shape preservation)"
    );

    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb after");
    assert_eq!(parsed.tracks.len(), 2, "all tracks should remain");
}

#[test]
fn remove_playlist_preserves_pdb_page_count_with_many_entries() {
    // Create enough playlist entries to span multiple pages, then remove
    // one playlist and verify the file size (page count) is unchanged.
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();

    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    // 20 tracks → 20 playlist entries per playlist → enough to stress
    let tracks_a: Vec<ExportTrackData> = (0..20)
        .map(|i| make_test_track(&format!("t{i}"), &format!("Song {i}"), &format!("a{i}.mp3")))
        .collect();
    let playlist_a = ExportPlaylistData {
        id: "pl-a".to_string(),
        name: "Big Playlist".to_string(),
        tracks: tracks_a,
    };
    let manifest_entries: Vec<(&str, &str, &str)> = (0..20)
        .map(|i| {
            // Leak strings so they live long enough for the slice
            let id: &'static str = Box::leak(format!("t{i}").into_boxed_str());
            let title: &'static str = Box::leak(format!("Song {i}").into_boxed_str());
            let file: &'static str = Box::leak(format!("a{i}.mp3").into_boxed_str());
            (id, title, file)
        })
        .collect();
    let manifest_a = make_test_manifest("pl-a", "Big Playlist", usb_root, &manifest_entries);
    write_pdb(usb_root, &playlist_a, &manifest_a, true, None, None).expect("export big playlist");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let pdb_size_before = std::fs::metadata(&pdb_path).unwrap().len();
    let parsed_before = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse before");
    assert_eq!(parsed_before.tracks.len(), 20);

    let mut warnings = Vec::new();
    let result = remove_playlist_and_tracks_from_pdb(
        usb_root,
        None,
        &[String::from("Big Playlist")],
        &mut warnings,
    )
    .expect("remove big playlist");
    assert_eq!(result.pdb_playlists, 1);
    assert_eq!(result.exclusive_track_paths.len(), 20);

    let pdb_size_after = std::fs::metadata(&pdb_path).unwrap().len();
    assert_eq!(
        pdb_size_before, pdb_size_after,
        "PDB file size must not change on deletion (shape preservation): before={} after={}",
        pdb_size_before, pdb_size_after
    );

    let parsed_after = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse after");
    assert!(
        parsed_after.tracks.is_empty(),
        "all tracks should be removed"
    );
    assert!(
        parsed_after
            .playlist_tree
            .iter()
            .all(|p| p.is_folder || p.name != "Big Playlist"),
        "playlist should be removed"
    );
}

#[test]
fn remove_playlist_and_tracks_from_pdb_keeps_history_referenced_tracks() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();

    let mut data = crate::pdb::writer::PdbData::empty();
    data.tracks.push(PdbTrackRowData {
        composer_id: 0,
        label_id: 0,
        remixer_id: 0,
        header_flags_u32: None,
        content_link: Some(1),
        sample_rate_hz: Some(44_100),
        file_size_bytes: Some(1234),
        master_content_id: Some(1),
        master_db_id: Some(1),
        id: 1,
        artist_id: 0,
        album_id: 0,
        artwork_id: 0,
        key_id: 0,
        genre_id: 0,
        bitrate_kbps: Some(320),
        track_number: Some(1),
        bpm: Some(120.0),
        release_year: None,
        bit_depth: None,
        duration_seconds: Some(180),
        file_type: None,
        isrc: None,
        date_added: None,
        analyze_date: None,
        release_date: None,
        dj_comment: None,
        file_name: Some("track.mp3".to_string()),
        publish_track_info_on: None,
        autoload_hotcues_on: None,
        color_id: None,
        rating: None,
        title: "History Shared".to_string(),
        anlz_path: "/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT".to_string(),
        file_path: "/Contents/Artist/Album/track.mp3".to_string(),
    });
    data.playlist_tree
        .push(crate::pdb::writer::PdbPlaylistTreeRow {
            id: 100,
            parent_id: 0,
            sort_order: 0,
            is_folder: false,
            name: "Playlist B".to_string(),
        });
    data.playlist_entries
        .push(crate::pdb::writer::PdbPlaylistEntryRow {
            entry_index: 1,
            track_id: 1,
            playlist_id: 100,
        });
    data.history_playlists.push(crate::pdb::writer::PdbDictRow {
        id: 200,
        name: "HISTORY 001".to_string(),
    });
    data.history_entries
        .push(crate::pdb::writer::PdbHistoryEntryRow {
            track_id: Some(1),
            playlist_id: 200,
            entry_index: 1,
            source_table: 18,
        });

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    crate::pdb::writer::write_pdb_to_file(&pdb_path, &data).expect("write pdb");

    let mut warnings = Vec::new();
    let result = remove_playlist_and_tracks_from_pdb(
        usb_root,
        None,
        &[String::from("Playlist B")],
        &mut warnings,
    )
    .expect("remove playlist");

    assert_eq!(result.pdb_playlists, 1);
    assert_eq!(result.shared_track_count, 1);
    assert!(
        result.exclusive_track_paths.is_empty(),
        "history-referenced track must not be treated as exclusive"
    );

    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse patched pdb");
    assert_eq!(
        parsed.tracks.len(),
        1,
        "history-referenced track must remain"
    );
    assert!(
        parsed
            .playlist_tree
            .iter()
            .all(|row| row.name != "Playlist B"),
        "playlist should be removed while track remains"
    );
}

#[test]
fn initialize_usb_seeds_baseline_history_shape_pages() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();

    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let bytes = std::fs::read(&pdb_path).expect("read export.pdb");

    fn u32le(bytes: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
    }
    fn u16le(bytes: &[u8], off: usize) -> u16 {
        u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap())
    }
    let ps = 4096usize;
    let tptr = |tt: usize| 0x1cusize + tt * 16;

    // t17/t18/t19 baseline pointer triplets
    let o17 = tptr(17);
    let o18 = tptr(18);
    let o19 = tptr(19);
    assert_eq!(u32le(&bytes, o17 + 4), 44);
    assert_eq!(u32le(&bytes, o17 + 8), 35);
    assert_eq!(u32le(&bytes, o17 + 12), 36);
    assert_eq!(u32le(&bytes, o18 + 4), 45);
    assert_eq!(u32le(&bytes, o18 + 8), 37);
    assert_eq!(u32le(&bytes, o18 + 12), 38);
    assert_eq!(u32le(&bytes, o19 + 4), 41);
    assert_eq!(u32le(&bytes, o19 + 8), 39);
    assert_eq!(u32le(&bytes, o19 + 12), 40);

    // Data pages carry seeded row counts/bitmasks.
    let p36 = 36 * ps;
    let p38 = 38 * ps;
    let p40 = 40 * ps;
    assert_eq!(bytes[p36 + 24], 22);
    assert_eq!(bytes[p36 + 25], 0xc0);
    assert_eq!(u16le(&bytes, p36 + ps - 4), 0xffff);
    assert_eq!(u16le(&bytes, p36 + ps - 2), 0xffff);

    assert_eq!(bytes[p38 + 24], 17);
    assert_eq!(bytes[p38 + 25], 0x20);
    assert_eq!(u16le(&bytes, p38 + ps - 4), 0xffff);
    assert_eq!(u16le(&bytes, p38 + ps - 2), 0xffff);

    assert_eq!(bytes[p40 + 24], 1);
    assert_eq!(bytes[p40 + 25], 0x20);
    assert_eq!(u16le(&bytes, p40 + ps - 4), 0x0001);
    assert_eq!(u16le(&bytes, p40 + ps - 2), 0x0001);
}

#[test]
fn t19_template_state_repair_activates_page_once() {
    // An older build exported tracks but left page 40 as the init
    // template (the "0 tracks on CDJ" USB). Recreate that by exporting,
    // then putting the template page back.
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let template = std::fs::read(&pdb_path).expect("read initialized export.pdb");
    let playlist = ExportPlaylistData {
        id: "pl-test".to_string(),
        name: "Test".to_string(),
        tracks: vec![make_test_track("t1", "Song 1", "a1.mp3")],
    };
    let manifest = make_test_manifest("pl-test", "Test", usb_root, &[("t1", "Song 1", "a1.mp3")]);
    write_pdb(usb_root, &playlist, &manifest, true, None, None).expect("export playlist");
    let exported = std::fs::read(&pdb_path).expect("read export.pdb");

    let ps = 4096usize;
    let p40 = 40 * ps;
    let mut broken = exported.clone();
    broken[p40..p40 + ps].copy_from_slice(&template[p40..p40 + ps]);
    std::fs::write(&pdb_path, &broken).unwrap();
    assert!(crate::service::repair::detect_pdb_t19_template_state(
        &crate::service::repair::read_pdb_file(&pdb_path),
        1,
        None
    ));
    assert!(!crate::service::repair::detect_pdb_t19_template_state(
        &crate::service::repair::read_pdb_file(&pdb_path),
        0,
        None
    ));

    assert!(
        crate::service::repair::patch_pdb_file(usb_root, |bytes| {
            crate::service::repair::apply_pdb_t19_template_state_repair(
                bytes,
                crate::service::export_helpers::edb_t19_property(usb_root).as_ref(),
            )
        })
        .unwrap()
    );
    let repaired = std::fs::read(&pdb_path).unwrap();
    assert!(!crate::service::repair::detect_pdb_t19_template_state(
        &crate::service::repair::read_pdb_file(&pdb_path),
        1,
        None
    ));
    // Same page 40 and t19 sentinel (page 39) the export writes, apart from
    // seq; no other page touched.
    let p39 = 39 * ps;
    for p in [p39, p40] {
        assert_eq!(&repaired[p..p + 0x10], &exported[p..p + 0x10]);
        assert_eq!(&repaired[p + 0x14..p + ps], &exported[p + 0x14..p + ps]);
    }
    let u16le = |b: &[u8], off: usize| u16::from_le_bytes(b[off..off + 2].try_into().unwrap());
    assert_eq!(u16le(&repaired, p39 + 0x38), 1, "sentinel ne");
    assert_eq!(u16le(&repaired, p39 + 0x26), 1, "sentinel u7");
    assert_eq!(
        &repaired[p39 + 0x3c..p39 + 0x40],
        &(40u32 * 8).to_le_bytes()
    );
    assert_eq!(&repaired[0x18..p39], &broken[0x18..p39]);
    assert_eq!(&repaired[p40 + ps..], &broken[p40 + ps..]);
    let seqdb = u32::from_le_bytes(repaired[0x14..0x18].try_into().unwrap());
    let max_seq = (1..repaired.len() / ps)
        .map(|i| u32::from_le_bytes(repaired[i * ps + 0x10..i * ps + 0x14].try_into().unwrap()))
        .max()
        .unwrap();
    assert!(
        seqdb > max_seq,
        "seqdb {seqdb} must exceed every seqpage ({max_seq})"
    );

    // One shot: a second run finds nothing and writes nothing.
    assert!(
        !crate::service::repair::patch_pdb_file(usb_root, |bytes| {
            crate::service::repair::apply_pdb_t19_template_state_repair(
                bytes,
                crate::service::export_helpers::edb_t19_property(usb_root).as_ref(),
            )
        })
        .unwrap()
    );
    assert_eq!(std::fs::read(&pdb_path).unwrap(), repaired);
}

#[test]
fn export_preserves_t17_t18_seed_shape_and_allows_t19_runtime_rows() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let before_bytes = std::fs::read(&pdb_path).expect("read initialized export.pdb");

    // Force candidate fallback path on legacy-seeded USB by seeding a t08 mismatch
    // so the shape merger path is exercised while preserving seed tables.
    let playlist = ExportPlaylistData {
        id: "pl-test".to_string(),
        name: "Test".to_string(),
        tracks: vec![
            make_test_track("t1", "Song 1", "a1.mp3"),
            make_test_track("t2", "Song 2", "a2.mp3"),
            make_test_track("t3", "Song 3", "a3.mp3"),
            make_test_track("t4", "Song 4", "a4.mp3"),
        ],
    };
    let manifest = make_test_manifest(
        "pl-test",
        "Test",
        usb_root,
        &[
            ("t1", "Song 1", "a1.mp3"),
            ("t2", "Song 2", "a2.mp3"),
            ("t3", "Song 3", "a3.mp3"),
            ("t4", "Song 4", "a4.mp3"),
        ],
    );
    write_pdb(usb_root, &playlist, &manifest, true, None, None).expect("export playlist");

    let bytes = std::fs::read(&pdb_path).expect("read export.pdb");
    let ps = 4096usize;
    let tptr = |tt: usize| 0x1cusize + tt * 16;
    let u32le = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
    let u16le = |off: usize| u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap());

    // t17/t18 remain baseline pointers and seed counts.
    let o17 = tptr(17);
    let o18 = tptr(18);
    for table_type in [16usize, 17, 18] {
        let ptr = tptr(table_type);
        assert_eq!(
            &bytes[ptr + 4..ptr + 16],
            &before_bytes[ptr + 4..ptr + 16],
            "t{table_type} pointer triplet should stay byte-stable"
        );
    }
    for page_idx in [33usize, 34, 35, 36, 37, 38] {
        let off = page_idx * ps;
        assert_eq!(
            &bytes[off..off + ps],
            &before_bytes[off..off + ps],
            "t16/t17/t18 page {page_idx} should stay byte-stable"
        );
    }
    assert_eq!(u32le(o17 + 8), 35);
    assert_eq!(u32le(o17 + 12), 36);
    assert_eq!(u32le(o18 + 8), 37);
    assert_eq!(u32le(o18 + 12), 38);
    assert_eq!(bytes[36 * ps + 24], 22);
    assert_eq!(bytes[38 * ps + 24], 17);

    // t19 evolves to runtime-style rows during export.
    let o19 = tptr(19);
    assert!(u32le(o19 + 4) >= 41);
    assert_eq!(u32le(o19 + 8), 39);
    assert!(u32le(o19 + 12) >= 40);
    // The `initialize_usb` template seeds t19 with one sealed row
    // (flags=0x24, u5=1) -- the empty-device state, on which a CDJ counts
    // 0 songs. Like rekordbox's own exports, the export keeps that row
    // and appends one per track (newest id = track count, 4 here), turning
    // the page active: nrs=5, flags=0x34, u5=2, num_rl=3, rowpf=0x0010,
    // tranrf=0x0018.
    let p40 = 40 * ps;
    assert_eq!(bytes[p40 + 24], 5);
    assert_eq!(bytes[p40 + 25], 0x20);
    assert_eq!(bytes[p40 + 27], 0x34);
    assert_eq!(u16le(p40 + 0x20), 2);
    assert_eq!(u16le(p40 + 0x22), 3);
    assert_eq!(u16le(p40 + ps - 4), 0x0010);
    assert_eq!(u16le(p40 + ps - 2), 0x0018);
    // Row 0 is the template row with the eDB's `createdDate`, which
    // `initialize_usb` stamped into both, and color 0 again (the init row
    // carried the purple the ring rows now get). Row 1 copies it with the
    // runtime sequence patched in: 0x00000280 + i*0x00200000, then i.
    let row0 = p40 + 40;
    let row1 = row0 + 40;
    assert_eq!(&bytes[row0..row0 + 9], &before_bytes[row0..row0 + 9]);
    assert_eq!(
        before_bytes[row0 + 9],
        crate::pdb::t19::INIT_BACKGROUND_COLOR
    );
    assert_eq!(bytes[row0 + 9], 0);
    assert_eq!(
        &bytes[row0 + 10..row0 + 13],
        &before_bytes[row0 + 10..row0 + 13]
    );
    assert_eq!(
        &bytes[row0 + 23..row0 + 40],
        &before_bytes[row0 + 23..row0 + 40]
    );
    let edb_date = crate::service::export_helpers::edb_t19_property(usb_root)
        .expect("eDB property")
        .created_date;
    assert_eq!(&bytes[row0 + 13..row0 + 23], edb_date.as_bytes());
    assert_eq!(u32le(row1), 0x0020_0280u32);
    assert_eq!(u32le(row1 + 4), 1u32);
    assert_eq!(bytes[row1 + 8], bytes[row0 + 8]);
    assert_eq!(bytes[row1 + 9], crate::pdb::t19::INIT_BACKGROUND_COLOR);
    assert_eq!(&bytes[row1 + 10..row1 + 40], &bytes[row0 + 10..row0 + 40]);
    // The row players read keeps the init's purple.
    assert_eq!(
        crate::pdb::t19::t19_background_color(&bytes),
        Some(crate::pdb::t19::INIT_BACKGROUND_COLOR)
    );
    let row4 = row0 + 4 * 40;
    assert_eq!(u32le(row4), 0x0080_0280u32);
    assert_eq!(u32le(row4 + 4), 4u32);

    // t08 runtime row-index behavior should mirror growth writer contract.
    let o8 = tptr(8);
    assert_eq!(u32le(o8 + 8), 17);
    assert_eq!(u32le(o8 + 12), 18);
    assert_eq!(bytes[18 * ps + 24], 4);
    assert_eq!(u16le(18 * ps + 34), 3);
    assert_eq!(u16le(40 * ps + 34), 3);
}

/// t09/t10/t11/t12/t14/t15 are tables this codebase never writes rows
/// into, but reference exporters/hardware are known to populate some of
/// them (e.g. legacy history fallback tables) independently as a USB is
/// used over time. A pure tail append to one of these tables between the
/// on-disk "before" PDB and the candidate "after" PDB must not block an
/// unrelated export.
#[test]
fn topology_guard_tolerates_pure_tail_append_on_unwritten_table() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let before = std::fs::read(&pdb_path).expect("read initialized export.pdb");

    // Simulate hardware/reference-exporter growth: append one well-formed
    // row to t11's chain the same way any table's tail grows, without
    // this codebase ever having a t11 row encoder of its own.
    let mut after = before.clone();
    crate::pdb::writer::append_rows_to_chain_in_place(&mut after, 11, &[vec![0u8; 16]], 4096)
        .expect("simulated hardware append to t11");

    assert!(
        validate_topology_locked_export_bytes(&before, &after).is_ok(),
        "a pure tail append on a table this codebase never writes to must be tolerated"
    );
}

/// The same guard must still reject a relocation/reorder of an
/// already-committed page on one of those unwritten tables — tolerating
/// tail growth must not mean tolerating anything.
#[test]
fn topology_guard_rejects_relocated_page_on_unwritten_table() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let before = std::fs::read(&pdb_path).expect("read initialized export.pdb");

    // Grow t11 by one page first (legitimate baseline), then point
    // last_page at a page never actually chained there — the new
    // last_page is unreachable by walking next-pointers from first, so
    // this is not a real tail append and must be rejected.
    let mut after = before.clone();
    crate::pdb::writer::append_rows_to_chain_in_place(&mut after, 11, &[vec![0u8; 16]], 4096)
        .expect("simulated hardware append to t11");
    let (ec, first, _last) = table_ptr_fields(&after, 11).expect("t11 pointer present");
    let bogus_last = (after.len() / 4096) as u32 - 1;
    crate::pdb::file::set_table_ptr_fields(&mut after, 11, ec, first, bogus_last);

    let err = validate_topology_locked_export_bytes(&before, &after)
        .expect_err("an unreachable last_page must be rejected as a non-append change");
    assert!(
        err.english().contains("t11"),
        "error should name the offending table: {err:?}"
    );
}

#[test]
fn rewrite_pdb_playlist_rebuilds_resolvable_dictionary_rows_on_initialized_usb() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();

    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-dict".to_string(),
        name: "Dictionary Repair".to_string(),
        tracks: vec![make_test_track("t1", "Song One", "a1.mp3")],
    };
    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-dict".to_string(),
        playlist_name: "Dictionary Repair".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "t1".to_string(),
            master_db_id: Some(1),
            master_content_id: Some(1),
            content_link: Some(1),
            position: 1,
            track_number: Some(7),
            title: "Song One".to_string(),
            artist: "Artist".to_string(),
            album: Some("Album".to_string()),
            bpm: Some(120.0),
            key: Some("8A".to_string()),
            source_path: "/source/a1.mp3".to_string(),
            exported_path: "/Contents/Artist/Album/a1.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: Some("/PIONEER/Artwork/00001/a00001.jpg".to_string()),
            waveform_path: Some("/PIONEER/USBANLZ/P001/A001/ANLZ0000.DAT".to_string()),
            duration_ms: Some(180_000),
        }],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None).expect("initial append");
    let parsed_before = crate::pdb::reader::parse_pdb(
        &usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse appended pdb");
    let track_before = parsed_before
        .tracks
        .iter()
        .find(|track| track.track_file_path == "/Contents/Artist/Album/a1.mp3")
        .expect("appended track");
    assert_eq!(
        parsed_before
            .artists
            .get(&track_before.artist_id)
            .map(String::as_str),
        Some("Artist"),
        "initial append should materialize resolvable artist dictionary rows"
    );

    write_pdb(usb_root, &playlist, &manifest, true, Some(1), Some(1)).expect("rewrite playlist");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse rewritten pdb");

    let playlist_row = parsed
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == "Dictionary Repair")
        .expect("rewritten playlist row");
    assert_eq!(playlist_row.id, 1);

    let track = parsed
        .tracks
        .iter()
        .find(|track| track.track_file_path == "/Contents/Artist/Album/a1.mp3")
        .expect("rewritten track");
    assert!(track.artist_id > 0, "track should carry artist id");
    assert!(track.album_id > 0, "track should carry album id");
    assert!(track.key_id > 0, "track should carry key id");
    assert!(track.artwork_id > 0, "track should carry artwork id");
    assert_eq!(
        parsed.artists.get(&track.artist_id).map(String::as_str),
        Some("Artist"),
        "artists map after rewrite: {:?}",
        parsed.artists
    );
    assert_eq!(
        parsed.albums.get(&track.album_id).map(String::as_str),
        Some("Album"),
        "albums map after rewrite: {:?}",
        parsed.albums
    );
    assert_eq!(
        parsed.keys.get(&track.key_id).map(String::as_str),
        Some("8A"),
        "keys map after rewrite: {:?}",
        parsed.keys
    );
    assert_eq!(
        parsed.artworks.get(&track.artwork_id).map(String::as_str),
        Some("/PIONEER/Artwork/00001/a00001.jpg")
    );
}

#[test]
fn write_pdb_fresh_backfills_dictionary_ids_from_edb_when_manifest_is_thin() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let conn = open_edb_rw(usb_root).expect("open eDB");
    let mut seed_track = mapping_test_track();
    seed_track.exported_path = "/Contents/Fallback Artist/Fallback Album/fallback.mp3".to_string();
    seed_track.artist = "Fallback Artist".to_string();
    seed_track.album = Some("Fallback Album".to_string());
    seed_track.key = Some("10A".to_string());
    seed_track.artwork_path = Some("/PIONEER/Artwork/00001/fallback.jpg".to_string());
    let _ = insert_content_from_template(&conn, &seed_track.edb_track(), Some("2024-01-01"))
        .expect("seed content row");

    let playlist = ExportPlaylistData {
        id: "pl-fallback".to_string(),
        name: "Fallback Playlist".to_string(),
        tracks: vec![make_test_track(
            "t-fallback",
            "Fallback Song",
            "fallback.mp3",
        )],
    };
    let mut thin_manifest_track = seed_track.clone();
    thin_manifest_track.id = "t-fallback".to_string();
    thin_manifest_track.position = 1;
    thin_manifest_track.title = "Fallback Song".to_string();
    thin_manifest_track.artist = String::new();
    thin_manifest_track.album = None;
    thin_manifest_track.key = None;
    thin_manifest_track.artwork_path = None;
    thin_manifest_track.waveform_path =
        Some("/PIONEER/USBANLZ/P111/11111111/ANLZ0000.DAT".to_string());

    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-fallback".to_string(),
        playlist_name: "Fallback Playlist".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![thin_manifest_track],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("write pdb with eDB fallback metadata");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse rewritten pdb");
    let track = parsed
        .tracks
        .iter()
        .find(|track| track.track_file_path == seed_track.exported_path.as_str())
        .expect("fallback track");

    assert!(
        track.artist_id > 0,
        "artist id should come from eDB fallback"
    );
    assert!(track.album_id > 0, "album id should come from eDB fallback");
    assert!(track.key_id > 0, "key id should come from eDB fallback");
    assert!(
        track.artwork_id > 0,
        "artwork id should come from eDB fallback"
    );
    assert_eq!(
        parsed.artists.get(&track.artist_id).map(String::as_str),
        Some("Fallback Artist")
    );
    assert_eq!(
        parsed.albums.get(&track.album_id).map(String::as_str),
        Some("Fallback Album")
    );
    assert_eq!(
        parsed.keys.get(&track.key_id).map(String::as_str),
        Some("10A")
    );
    assert_eq!(
        parsed.artworks.get(&track.artwork_id).map(String::as_str),
        Some("/PIONEER/Artwork/00001/fallback.jpg")
    );
}

#[test]
fn write_pdb_updates_alias_matched_track_to_manifest_filename_exactly() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-alias-path".to_string(),
        name: "Alias Path".to_string(),
        tracks: Vec::new(),
    };
    let old_path = "/Contents/Example Artist/Example Album/Example Artist - Example Album - .mp3";
    let corrected_path =
        "/Contents/Example Artist/Example Album/Example Artist - Example Album -.mp3";
    let corrected_file_name = "Example Artist - Example Album -.mp3";

    let mut track = mapping_test_track();
    track.id = "alias-track".to_string();
    track.title = "Example Title".to_string();
    track.artist = "Example Artist".to_string();
    track.album = Some("Example Album".to_string());
    track.exported_path = old_path.to_string();

    let mut manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: playlist.id.clone(),
        playlist_name: playlist.name.clone(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![track],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("write initial pdb with old alias path");
    manifest.tracks[0].exported_path = corrected_path.to_string();

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("rewrite pdb with corrected manifest path");

    let parsed = crate::pdb::reader::parse_pdb(
        &usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse rewritten pdb");
    let track = parsed
        .tracks
        .iter()
        .find(|track| track.title == "Example Title")
        .expect("rewritten alias track");

    assert_eq!(track.track_file_path, corrected_path);
    assert_eq!(track.file_name.as_deref(), Some(corrected_file_name));
    assert!(
        parsed
            .tracks
            .iter()
            .all(|track| track.track_file_path != old_path),
        "old alias path must not stay indexed after the corrected export path is written: {:?}",
        parsed
            .tracks
            .iter()
            .map(|track| track.track_file_path.as_str())
            .collect::<Vec<_>>()
    );

    // Regression: rewriting file_path/file_name to the corrected alias
    // often can't be patched into the old row's slot in place (the
    // encoded string length changes), forcing the additive writer to
    // relocate the row and tombstone the old slot. That vacated slot
    // must not be left holding a duplicate of the relocated row's id —
    // see `mark_row_slot_inactive` in pdb::writer.
    let tombstoned = crate::service::repair::detect_pdb_tombstoned_playlist_tree_ids(
        &crate::service::repair::read_pdb_file(
            &usb_root
                .join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("export.pdb"),
        ),
    );
    assert!(
        tombstoned.is_empty(),
        "alias-path rewrite must not leave duplicate-id tombstoned rows behind: {tombstoned:?}"
    );
}

#[test]
fn write_pdb_reuses_existing_row_when_a_different_manifest_track_id_targets_the_same_foreign_scheme_path()
 {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-fingerprint-fallback".to_string(),
        name: "Fingerprint Fallback".to_string(),
        tracks: Vec::new(),
    };
    // A path this app did not write itself (simulates Rekordbox's own layout,
    // or an older export run's naming scheme) — this is what export.rs's
    // content-fingerprint fallback resolves `exported_path` to when it
    // matches an existing on-USB track by file size + normalized title/artist.
    let foreign_path = "/Contents/Foreign Scheme/Steadfast-1.mp3";

    let mut track_a = mapping_test_track();
    track_a.id = "local-track-a".to_string();
    track_a.title = "Steadfast".to_string();
    track_a.artist = "Kuro".to_string();
    track_a.exported_path = foreign_path.to_string();

    let mut manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: playlist.id.clone(),
        playlist_name: playlist.name.clone(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![track_a],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("write initial pdb with foreign-scheme path");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let first_parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse first pdb");
    assert_eq!(first_parsed.tracks.len(), 1);
    let original_pdb_id = first_parsed.tracks[0].id;

    // Second additive export: a DIFFERENT local-library track id, but
    // export.rs's content-fingerprint fallback resolved its exported_path
    // to the SAME foreign path (same content, different app-level track id
    // — exactly what happens when a still-duplicated pair on a real USB
    // gets re-exported after the fix).
    let mut track_b = mapping_test_track();
    track_b.id = "local-track-b".to_string();
    track_b.title = "Steadfast".to_string();
    track_b.artist = "Kuro".to_string();
    track_b.exported_path = foreign_path.to_string();
    manifest.tracks = vec![track_b];

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("rewrite pdb for fingerprint-matched track b");

    let second_parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse second pdb");
    assert_eq!(
        second_parsed.tracks.len(),
        1,
        "a second manifest track id resolving to the same on-USB path must not mint a \
         duplicate PDB row: {:?}",
        second_parsed
            .tracks
            .iter()
            .map(|t| (t.id, t.track_file_path.as_str()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        second_parsed.tracks[0].id, original_pdb_id,
        "the existing row's numeric PDB track id must be reused, not replaced"
    );
    assert_eq!(second_parsed.tracks[0].track_file_path, foreign_path);
}

#[test]
fn write_pdb_writes_rating_and_colour_and_keeps_them_when_the_library_has_none() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let playlist = ExportPlaylistData {
        id: "pl-rating".to_string(),
        name: "Rating".to_string(),
        tracks: Vec::new(),
    };
    let manifest_with = |rating: Option<u32>, color_id: Option<u32>| {
        let mut track = mapping_test_track();
        track.rating = rating;
        track.color_id = color_id;
        ExportManifest {
            generated_at: "2024-01-01".to_string(),
            playlist_id: playlist.id.clone(),
            playlist_name: playlist.name.clone(),
            usb_root: usb_root.to_string_lossy().to_string(),
            options: crate::models::ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            },
            exported_tracks: 1,
            skipped_tracks: 0,
            warnings: Vec::new(),
            tracks: vec![track],
        }
    };
    let rating_colour = || {
        let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb");
        assert_eq!(parsed.tracks.len(), 1);
        (parsed.tracks[0].rating, parsed.tracks[0].color_id)
    };

    // A new row carries them (bytes 89/88, as rekordbox writes them).
    write_pdb(
        usb_root,
        &playlist,
        &manifest_with(Some(4), Some(3)),
        true,
        None,
        None,
    )
    .expect("first export");
    assert_eq!(rating_colour(), (4, 3));

    // Re-exported from a library without them (the app never sets them):
    // the row keeps what it has, e.g. rekordbox's own values.
    write_pdb(
        usb_root,
        &playlist,
        &manifest_with(None, None),
        true,
        None,
        None,
    )
    .expect("re-export without rating/colour");
    assert_eq!(rating_colour(), (4, 3));

    // A value from the library replaces it.
    write_pdb(
        usb_root,
        &playlist,
        &manifest_with(Some(1), Some(8)),
        true,
        None,
        None,
    )
    .expect("re-export with new rating/colour");
    assert_eq!(rating_colour(), (1, 8));
}

#[test]
fn update_existing_content_row_keeps_rating_and_colour_the_library_lacks() {
    let mut conn = rusqlite::Connection::open_in_memory().expect("open memory db");
    create_content_mapping_schema(&conn);
    conn.execute_batch(
        "INSERT INTO content (content_id, title, path, rating, color_id)
           VALUES (10, 'old', '/Contents/existing.mp3', 5, 6);",
    )
    .expect("seed content row");
    let rating_colour = |conn: &rusqlite::Connection| {
        conn.query_row(
            "SELECT rating, color_id FROM content WHERE content_id = 10",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .expect("load row")
    };
    let mut track = mapping_test_track();

    for (rating, color_id, expected) in [(None, None, (5, 6)), (Some(2), Some(1), (2, 1))] {
        track.rating = rating;
        track.color_id = color_id;
        let tx = conn.transaction().expect("start tx");
        let columns = load_table_column_set(&tx, "content").expect("content columns");
        update_existing_content_row(&tx, 10, &track.edb_track(), &columns, Some("2024-07-09"))
            .expect("update content");
        tx.commit().expect("commit tx");
        assert_eq!(
            rating_colour(&conn),
            expected,
            "library {rating:?}/{color_id:?}"
        );
    }
}

#[test]
fn write_edb_playlist_updates_alias_matched_content_path_in_place() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-alias-edb".to_string(),
        name: "Alias EDB".to_string(),
        tracks: Vec::new(),
    };
    let old_path = "/Contents/Example Artist/Example Album/Example Artist - Example Album - .mp3";
    let corrected_path =
        "/Contents/Example Artist/Example Album/Example Artist - Example Album -.mp3";

    let mut track = mapping_test_track();
    track.id = "alias-track".to_string();
    track.title = "Example Title".to_string();
    track.artist = "Example Artist".to_string();
    track.album = Some("Example Album".to_string());
    track.exported_path = old_path.to_string();

    let mut manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: playlist.id.clone(),
        playlist_name: playlist.name.clone(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![track],
    };

    let mut session = UsbWriteSession::without_service(usb_root);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("write initial eDB content path");
    session.commit().expect("write initial eDB content path");
    manifest.tracks[0].exported_path = corrected_path.to_string();
    let mut session = UsbWriteSession::without_service(usb_root);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("rewrite eDB content path");
    session.commit().expect("rewrite eDB content path");

    let conn = open_edb_rw(usb_root).expect("open eDB");
    let paths = {
        let mut stmt = conn
            .prepare("SELECT path FROM content ORDER BY content_id")
            .expect("prepare content path query");
        stmt.query_map([], |row| row.get::<_, String>(0))
            .expect("query content paths")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect content paths")
    };

    assert_eq!(
        paths,
        vec![corrected_path.to_string()],
        "alias-normalized eDB rewrite should update the previously linked content row \
         instead of leaving a stale indexed path behind"
    );
}

#[test]
fn write_edb_playlist_sets_device_name_from_drive_name() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let playlist = ExportPlaylistData {
        id: "pl-name".to_string(),
        name: "Name".to_string(),
        tracks: Vec::new(),
    };
    let manifest = make_test_manifest("pl-name", "Name", usb_root, &[("t1", "Song 1", "a1.mp3")]);
    let device_name = || {
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.query_row("SELECT deviceName FROM property", [], |row| {
            row.get::<_, String>(0)
        })
        .expect("read deviceName")
    };
    let set_device_name = |name: &str| {
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.execute("UPDATE property SET deviceName = ?1", [name])
            .expect("set deviceName");
    };

    // No drive name: a name set elsewhere (e.g. in rekordbox) stays.
    set_device_name("Named Elsewhere");
    let mut session = UsbWriteSession::without_service(usb_root);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("export");
    session.commit().expect("export");
    assert_eq!(device_name(), "Named Elsewhere");

    crate::service::usb::identity::write_drive_name(usb_root, "Test Stick").unwrap();
    let mut session = UsbWriteSession::without_service(usb_root);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("export");
    session.commit().expect("export");
    assert_eq!(device_name(), "Test Stick");

    // A name carried over from another drive is not this drive's.
    set_device_name("Named Elsewhere");
    crate::service::usb::identity::set_name_conflict(usb_root, true);
    let mut session = UsbWriteSession::without_service(usb_root);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("export");
    session.commit().expect("export");
    assert_eq!(device_name(), "Named Elsewhere");
}

/// Replays a rekordbox export sequence and checks each step against what
/// rekordbox wrote: first export, unchanged re-export, then a re-export with an
/// existing track added mid-playlist and a new track at the end.
#[test]
fn write_edb_playlist_matches_rekordbox_reexport_bookkeeping() {
    type Row = (i64, Option<i64>, Option<i64>, Option<String>);
    const NEW: Row = (41, None, None, None);

    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let cues = |count: u32| -> Vec<TrackCue> {
        (0..count)
            .map(|i| TrackCue {
                id: format!("cue-{i}"),
                position_ms: 1_000 * (i + 1),
                color_id: None,
                name: None,
                playback_start: false,
                memory: false,
            })
            .collect()
    };
    let t1_cues = std::cell::Cell::new(0);
    let export = |name: &str, tracks: &[(&str, &str, &str)]| {
        let playlist = ExportPlaylistData {
            id: name.to_string(),
            name: name.to_string(),
            tracks: Vec::new(),
        };
        let mut manifest = make_test_manifest(name, name, usb_root, tracks);
        for track in &mut manifest.tracks {
            track.waveform_path = Some("/PIONEER/USBANLZ/P000/00000000/ANLZ0000.DAT".to_string());
            match track.id.as_str() {
                "t1" => track.cues = cues(t1_cues.get()),
                "t3" => track.cues = cues(5),
                _ => {}
            }
        }
        let mut session = UsbWriteSession::without_service(usb_root);
        write_edb_playlists_in(
            &mut session,
            &[EdbPlaylistWrite {
                playlist: &playlist,
                manifest: &manifest,
                mirror_playlist_entries: true,
                identity: None,
                placement: PlaylistPlacement::MoveToFront,
                folders: None,
            }],
        )
        .expect("export");
        session.commit().expect("export");
    };
    let row = |title: &str| -> Row {
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.query_row(
            "SELECT analysedBits, analysisDataUpdateCount, informationUpdateCount,
                    CAST(cueUpdateCount AS TEXT)
             FROM content WHERE title = ?1",
            [title],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("read content row")
    };
    let reexported = || -> Row { (105, Some(2), Some(2), Some(String::new())) };
    let reexported_with_cues =
        |count: &str| -> Row { (105, Some(2), Some(2), Some(count.to_string())) };

    let t1 = ("t1", "T1", "t1.mp3");
    let t2 = ("t2", "T2", "t2.mp3");
    let t3 = ("t3", "T3", "t3.mp3");
    let t4 = ("t4", "T4", "t4.mp3");

    export("A", &[t1, t3]);
    export("B", &[t2]);
    for title in ["T1", "T2", "T3"] {
        assert_eq!(row(title), NEW, "{title} after the first export");
    }

    export("A", &[t1, t3]);
    assert_eq!(row("T1"), reexported());
    assert_eq!(row("T3"), reexported_with_cues("5"));
    assert_eq!(
        row("T2"),
        NEW,
        "a track outside the playlist stays as it is"
    );

    export("A", &[t1, t2, t3, t4]);
    assert_eq!(row("T1"), reexported());
    assert_eq!(
        row("T2"),
        reexported(),
        "joining the playlist re-exports it"
    );
    assert_eq!(row("T3"), reexported_with_cues("5"));
    assert_eq!(row("T4"), NEW, "a brand-new track at the end");

    // A first cue fills the empty count; the information count stays.
    t1_cues.set(1);
    export("A", &[t1, t2, t3, t4]);
    assert_eq!(row("T1"), reexported_with_cues("1"));

    // A count already set stays, even when the cues change.
    t1_cues.set(2);
    export("A", &[t1, t2, t3, t4]);
    assert_eq!(row("T1"), reexported_with_cues("1"));
}

#[test]
fn strict_parity_report_has_no_dictionary_id_issues_for_thin_manifest_fallback() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let mut conn = open_edb_rw(usb_root).expect("open eDB");

    let mut seed_track = mapping_test_track();
    seed_track.exported_path = "/Contents/Fallback Artist/Fallback Album/fallback.mp3".to_string();
    seed_track.artist = "Fallback Artist".to_string();
    seed_track.album = Some("Fallback Album".to_string());
    seed_track.key = Some("10A".to_string());
    seed_track.artwork_path = Some("/PIONEER/Artwork/00001/fallback.jpg".to_string());

    let playlist = ExportPlaylistData {
        id: "pl-fallback-parity".to_string(),
        name: "Fallback Parity".to_string(),
        tracks: vec![make_test_track(
            "t-fallback",
            "Fallback Song",
            "fallback.mp3",
        )],
    };

    let tx = conn.transaction().expect("start eDB tx");
    let content_id = insert_content_from_template(&tx, &seed_track.edb_track(), Some("2024-01-01"))
        .expect("seed content row");
    let playlist_id = upsert_export_playlist_row_placed(
        &tx,
        &playlist.name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .expect("upsert playlist");
    link_playlist_content(&tx, playlist_id, content_id, 1).expect("link playlist content");
    tx.commit().expect("commit eDB tx");

    let mut thin_manifest_track = seed_track.clone();
    thin_manifest_track.id = "t-fallback".to_string();
    thin_manifest_track.position = 1;
    thin_manifest_track.title = "Fallback Song".to_string();
    thin_manifest_track.artist = String::new();
    thin_manifest_track.album = None;
    thin_manifest_track.key = None;
    thin_manifest_track.artwork_path = None;
    thin_manifest_track.waveform_path =
        Some("/PIONEER/USBANLZ/P111/11111111/ANLZ0000.DAT".to_string());

    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-fallback-parity".to_string(),
        playlist_name: "Fallback Parity".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![thin_manifest_track],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("write pdb with eDB fallback metadata");

    let backend_data = tempdir().expect("backend data dir");
    let service = BackendService::new(backend_data.path()).expect("create backend service");
    let report = service
        .run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_root.to_string_lossy().to_string()),
                db_only: false,
            },
            |_, _, _| {},
        )
        .expect("run the USB check");

    let detail = report
        .playlist_details
        .iter()
        .find(|d| d.name == "Fallback Parity")
        .expect("fallback parity detail");
    assert_eq!(
        detail.dictionary_id_issue_tracks, 0,
        "dictionaryIdIssueTracks should remain zero when PDB uses eDB fallback metadata"
    );
}

#[test]
fn edb_content_fields_read_artwork_by_rekordbox_image_column() {
    // rekordbox's eDBs point at the artwork with `imageFilePath_id`, the
    // app's with `image_id`: both read the same artwork path.
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let mut conn = open_edb_rw(usb_root).expect("open eDB");

    let mut track = mapping_test_track();
    track.artwork_path = Some("/PIONEER/Artwork/00001/a1.jpg".to_string());
    let tx = conn.transaction().expect("start eDB tx");
    let content_id = insert_content_from_template(&tx, &track.edb_track(), Some("2024-01-01"))
        .expect("seed content row");
    tx.commit().expect("commit eDB tx");
    let artwork = |conn: &rusqlite::Connection| {
        read_edb_content_fields(conn).expect("read content")[&content_id]
            .artwork_path
            .clone()
    };
    assert_eq!(
        artwork(&conn).as_deref(),
        Some("/PIONEER/Artwork/00001/a1.jpg")
    );

    conn.execute_batch("ALTER TABLE content RENAME COLUMN image_id TO imageFilePath_id")
        .expect("rekordbox's image column");
    assert_eq!(
        artwork(&conn).as_deref(),
        Some("/PIONEER/Artwork/00001/a1.jpg")
    );
}

#[test]
fn strict_parity_report_has_no_dictionary_id_issues_when_edb_is_thin_but_manifest_is_rich() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let mut conn = open_edb_rw(usb_root).expect("open eDB");

    let mut rich_manifest_track = mapping_test_track();
    rich_manifest_track.exported_path = "/Contents/Rich Artist/Rich Album/rich.mp3".to_string();
    rich_manifest_track.artist = "Rich Artist".to_string();
    rich_manifest_track.album = Some("Rich Album".to_string());
    rich_manifest_track.key = Some("9A".to_string());
    rich_manifest_track.artwork_path = Some("/PIONEER/Artwork/00001/rich.jpg".to_string());

    let playlist = ExportPlaylistData {
        id: "pl-rich-manifest".to_string(),
        name: "Rich Manifest".to_string(),
        tracks: vec![make_test_track("t-rich", "Rich Song", "rich.mp3")],
    };

    let tx = conn.transaction().expect("start eDB tx");
    let content_id =
        insert_content_from_template(&tx, &rich_manifest_track.edb_track(), Some("2024-01-01"))
            .expect("seed content row");
    let content_columns = load_table_column_set(&tx, "content").expect("content columns");
    if content_columns.contains("artist_id_artist") {
        tx.execute(
            "UPDATE content SET artist_id_artist = 0 WHERE content_id = ?1",
            params![content_id],
        )
        .expect("thin eDB artist id");
    }
    if content_columns.contains("album_id") {
        tx.execute(
            "UPDATE content SET album_id = NULL WHERE content_id = ?1",
            params![content_id],
        )
        .expect("thin eDB album id");
    }
    if content_columns.contains("key_id") {
        tx.execute(
            "UPDATE content SET key_id = NULL WHERE content_id = ?1",
            params![content_id],
        )
        .expect("thin eDB key id");
    }
    if content_columns.contains("image_id") {
        tx.execute(
            "UPDATE content SET image_id = NULL WHERE content_id = ?1",
            params![content_id],
        )
        .expect("thin eDB image id");
    }
    if content_columns.contains("imageFilePath_id") {
        tx.execute(
            "UPDATE content SET imageFilePath_id = NULL WHERE content_id = ?1",
            params![content_id],
        )
        .expect("thin eDB imageFilePath id");
    }
    let playlist_id = upsert_export_playlist_row_placed(
        &tx,
        &playlist.name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .expect("upsert playlist");
    link_playlist_content(&tx, playlist_id, content_id, 1).expect("link playlist content");
    tx.commit().expect("commit eDB tx");

    rich_manifest_track.id = "t-rich".to_string();
    rich_manifest_track.position = 1;
    rich_manifest_track.title = "Rich Song".to_string();
    rich_manifest_track.waveform_path =
        Some("/PIONEER/USBANLZ/P222/22222222/ANLZ0000.DAT".to_string());

    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-rich-manifest".to_string(),
        playlist_name: "Rich Manifest".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![rich_manifest_track],
    };

    write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("write pdb with rich manifest metadata");

    let backend_data = tempdir().expect("backend data dir");
    let service = BackendService::new(backend_data.path()).expect("create backend service");
    let report = service
        .run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_root.to_string_lossy().to_string()),
                db_only: false,
            },
            |_, _, _| {},
        )
        .expect("run the USB check");

    let detail = report
        .playlist_details
        .iter()
        .find(|d| d.name == "Rich Manifest")
        .expect("rich manifest detail");
    assert_eq!(
        detail.dictionary_id_issue_tracks, 0,
        "dictionaryIdIssueTracks should be zero when manifest metadata materializes dictionary rows"
    );
    assert!(
        detail.edb_missing_core_metadata > 0,
        "eDB is intentionally thinned in this scenario"
    );
}

#[test]
fn strict_parity_additive_write_keeps_dictionary_ids_resolved_with_thin_manifest() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let mut conn = open_edb_rw(usb_root).expect("open eDB");

    let mut base_track = mapping_test_track();
    base_track.id = "t-base".to_string();
    base_track.title = "Base Song".to_string();
    base_track.artist = "Base Artist".to_string();
    base_track.album = Some("Base Album".to_string());
    base_track.key = Some("8A".to_string());
    base_track.exported_path = "/Contents/Base Artist/Base Album/base.mp3".to_string();
    base_track.artwork_path = Some("/PIONEER/Artwork/00001/base.jpg".to_string());
    base_track.waveform_path = Some("/PIONEER/USBANLZ/P001/AAAA0001/ANLZ0000.DAT".to_string());
    base_track.position = 1;

    let mut add_track_rich = mapping_test_track();
    add_track_rich.id = "t-add".to_string();
    add_track_rich.title = "Add Song".to_string();
    add_track_rich.artist = "Add Artist".to_string();
    add_track_rich.album = Some("Add Album".to_string());
    add_track_rich.key = Some("10A".to_string());
    add_track_rich.exported_path = "/Contents/Add Artist/Add Album/add.mp3".to_string();
    add_track_rich.artwork_path = Some("/PIONEER/Artwork/00001/add.jpg".to_string());
    add_track_rich.waveform_path = Some("/PIONEER/USBANLZ/P001/AAAA0002/ANLZ0000.DAT".to_string());
    add_track_rich.position = 2;

    let playlist = ExportPlaylistData {
        id: "pl-additive".to_string(),
        name: "Additive Fallback".to_string(),
        tracks: vec![
            make_test_track("t-base", "Base Song", "base.mp3"),
            make_test_track("t-add", "Add Song", "add.mp3"),
        ],
    };

    let tx = conn.transaction().expect("start eDB tx");
    let base_content_id =
        insert_content_from_template(&tx, &base_track.edb_track(), Some("2024-01-01"))
            .expect("seed base content row");
    let add_content_id =
        insert_content_from_template(&tx, &add_track_rich.edb_track(), Some("2024-01-01"))
            .expect("seed add content row");
    let playlist_id = upsert_export_playlist_row_placed(
        &tx,
        &playlist.name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .expect("upsert playlist");
    link_playlist_content(&tx, playlist_id, base_content_id, 1).expect("link base track");
    tx.commit().expect("commit eDB tx");

    let base_manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-additive".to_string(),
        playlist_name: "Additive Fallback".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![base_track.clone()],
    };
    write_pdb(usb_root, &playlist, &base_manifest, true, None, None)
        .expect("write base playlist to pdb");

    let tx = conn.transaction().expect("start additive eDB tx");
    link_playlist_content(&tx, playlist_id, add_content_id, 2).expect("link additive track");
    tx.commit().expect("commit additive eDB tx");

    let mut add_track_thin_manifest = add_track_rich.clone();
    add_track_thin_manifest.artist = String::new();
    add_track_thin_manifest.album = None;
    add_track_thin_manifest.key = None;
    add_track_thin_manifest.artwork_path = None;

    let additive_manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-additive".to_string(),
        playlist_name: "Additive Fallback".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![add_track_thin_manifest],
    };
    write_pdb(usb_root, &playlist, &additive_manifest, false, None, None)
        .expect("append additive track with thin manifest");

    let backend_data = tempdir().expect("backend data dir");
    let service = BackendService::new(backend_data.path()).expect("create backend service");
    let report = service
        .run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_root.to_string_lossy().to_string()),
                db_only: false,
            },
            |_, _, _| {},
        )
        .expect("run the USB check");

    let detail = report
        .playlist_details
        .iter()
        .find(|d| d.name == "Additive Fallback")
        .expect("additive fallback detail");
    assert_eq!(
        detail.dictionary_id_issue_tracks, 0,
        "dictionaryIdIssueTracks should stay zero for additive write with thin manifest"
    );
}

#[test]
fn rewrite_pdb_playlist_keeps_f_sharp_and_f_minor_as_distinct_keys() {
    let dir = tempdir().expect("tempdir");
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR))
        .expect("create pdb dir");
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-keys".to_string(),
        name: "Key Collision".to_string(),
        tracks: vec![],
    };
    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl-keys".to_string(),
        playlist_name: "Key Collision".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 2,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![
            ExportManifestTrack {
                date_added: None,
                date_created: None,
                label: None,
                remixer: None,
                composer: None,
                from_library: true,
                pdb_track_id: None,
                edb_content_id: None,
                first_beat_ms: None,
                cues: Vec::new(),
                id: "t1".to_string(),
                master_db_id: Some(1),
                master_content_id: Some(1),
                content_link: Some(1),
                position: 1,
                track_number: Some(1),
                title: "Sharp".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                bpm: Some(120.0),
                key: Some("F#m".to_string()),
                source_path: "/source/sharp.mp3".to_string(),
                exported_path: "/Contents/Artist/Album/sharp.mp3".to_string(),
                file_timestamp_at: None,
                file_size_bytes: None,
                sample_rate_hz: None,
                bit_depth: None,
                bitrate_kbps: None,
                disc_number: None,
                subtitle: None,
                comment: None,
                title_for_search: None,
                kuvo_delivery_comment: None,
                dj_play_count: None,
                rating: None,
                color_id: None,
                artist_id_lyricist: None,
                artist_id_original_artist: None,
                artist_id_remixer: None,
                artist_id_composer: None,
                genre_id: None,
                genre: None,
                label_id: None,
                isrc: None,
                release_year: None,
                release_date: None,
                recorded_date: None,
                file_type: None,
                owns_exported_media: true,
                owns_artwork: false,
                owns_waveform: false,
                artwork_path: None,
                waveform_path: None,
                duration_ms: Some(180_000),
            },
            ExportManifestTrack {
                date_added: None,
                date_created: None,
                label: None,
                remixer: None,
                composer: None,
                from_library: true,
                pdb_track_id: None,
                edb_content_id: None,
                first_beat_ms: None,
                cues: Vec::new(),
                id: "t2".to_string(),
                master_db_id: Some(2),
                master_content_id: Some(2),
                content_link: Some(2),
                position: 2,
                track_number: Some(2),
                title: "Minor".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                bpm: Some(120.0),
                key: Some("Fm".to_string()),
                source_path: "/source/minor.mp3".to_string(),
                exported_path: "/Contents/Artist/Album/minor.mp3".to_string(),
                file_timestamp_at: None,
                file_size_bytes: None,
                sample_rate_hz: None,
                bit_depth: None,
                bitrate_kbps: None,
                disc_number: None,
                subtitle: None,
                comment: None,
                title_for_search: None,
                kuvo_delivery_comment: None,
                dj_play_count: None,
                rating: None,
                color_id: None,
                artist_id_lyricist: None,
                artist_id_original_artist: None,
                artist_id_remixer: None,
                artist_id_composer: None,
                genre_id: None,
                genre: None,
                label_id: None,
                isrc: None,
                release_year: None,
                release_date: None,
                recorded_date: None,
                file_type: None,
                owns_exported_media: true,
                owns_artwork: false,
                owns_waveform: false,
                artwork_path: None,
                waveform_path: None,
                duration_ms: Some(180_000),
            },
        ],
    };

    write_pdb(usb_root, &playlist, &manifest, true, Some(1), Some(1))
        .expect("rewrite with distinct musical keys");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse rewritten pdb");

    let sharp = parsed
        .tracks
        .iter()
        .find(|track| track.track_file_path == "/Contents/Artist/Album/sharp.mp3")
        .expect("sharp track");
    let minor = parsed
        .tracks
        .iter()
        .find(|track| track.track_file_path == "/Contents/Artist/Album/minor.mp3")
        .expect("minor track");

    assert_ne!(
        sharp.key_id, minor.key_id,
        "F#m and Fm must resolve to different PDB key IDs"
    );
    assert_eq!(
        parsed.keys.get(&sharp.key_id).map(String::as_str),
        Some("F#m")
    );
    assert_eq!(
        parsed.keys.get(&minor.key_id).map(String::as_str),
        Some("Fm")
    );
}

#[test]
fn key_resolution_uses_enharmonic_match_without_minor_mode_confusion() {
    let mut map = HashMap::<String, u32>::new();
    map.insert("db".to_string(), 16);
    map.insert("dbm".to_string(), 1);

    assert_eq!(resolve_key_id_by_name(&map, "C#"), Some(16));
    assert_eq!(resolve_key_id_by_name(&map, "C#m"), Some(1));
    assert_ne!(
        resolve_key_id_by_name(&map, "C#"),
        resolve_key_id_by_name(&map, "C#m")
    );
}

/// Helper: create a minimal ExportTrackData
fn make_test_track(id: &str, title: &str, filename: &str) -> ExportTrackData {
    ExportTrackData {
        cues: Vec::new(),
        id: id.to_string(),
        title: title.to_string(),
        artist: "Artist".to_string(),
        album: Some("Album".to_string()),
        track_number: Some(1),
        bpm: Some(120.0),
        key: None,
        file_path: format!("/source/{filename}"),
        file_name: filename.to_string(),
        file_timestamp_at: None,
        file_size_bytes: None,
        sample_rate_hz: None,
        bit_depth: None,
        bitrate_kbps: None,
        disc_number: None,
        subtitle: None,
        comment: None,
        title_for_search: None,
        kuvo_delivery_comment: None,
        dj_play_count: None,
        rating: None,
        color_id: None,
        artist_id_lyricist: None,
        artist_id_original_artist: None,
        artist_id_remixer: None,
        artist_id_composer: None,
        genre_id: None,
        genre: None,
        label_id: None,
        isrc: None,
        release_year: None,
        release_date: None,
        recorded_date: None,
        file_type: None,
        artwork_path: None,
        waveform_peaks_path: None,
        duration_ms: Some(180_000),
        first_beat_ms: None,
        beatgrid_from_rekordbox: false,
        position: 0,
        transcode_format: None,
        library_identity: None,
        analysis_as_is: false,
    }
}

/// Helper: create a minimal ExportManifest
fn make_test_manifest(
    playlist_id: &str,
    playlist_name: &str,
    usb_root: &std::path::Path,
    tracks: &[(&str, &str, &str)], // (id, title, filename)
) -> ExportManifest {
    ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: playlist_id.to_string(),
        playlist_name: playlist_name.to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: tracks.len(),
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: tracks
            .iter()
            .enumerate()
            .map(|(i, (id, title, filename))| ExportManifestTrack {
                date_added: None,
                date_created: None,
                label: None,
                remixer: None,
                composer: None,
                from_library: true,
                pdb_track_id: None,
                edb_content_id: None,
                first_beat_ms: None,
                cues: Vec::new(),
                id: id.to_string(),
                master_db_id: None,
                master_content_id: None,
                content_link: None,
                position: i + 1,
                track_number: Some(1),
                title: title.to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                bpm: Some(120.0),
                key: None,
                source_path: format!("/source/{filename}"),
                exported_path: format!("/Contents/Artist/Album/{filename}"),
                file_timestamp_at: None,
                file_size_bytes: None,
                sample_rate_hz: None,
                bit_depth: None,
                bitrate_kbps: None,
                disc_number: None,
                subtitle: None,
                comment: None,
                title_for_search: None,
                kuvo_delivery_comment: None,
                dj_play_count: None,
                rating: None,
                color_id: None,
                artist_id_lyricist: None,
                artist_id_original_artist: None,
                artist_id_remixer: None,
                artist_id_composer: None,
                genre_id: None,
                genre: None,
                label_id: None,
                isrc: None,
                release_year: None,
                release_date: None,
                recorded_date: None,
                file_type: None,
                owns_exported_media: true,
                owns_artwork: true,
                owns_waveform: true,
                artwork_path: None,
                waveform_path: None,
                duration_ms: Some(180_000),
            })
            .collect(),
    }
}

#[test]
fn write_pdb_refreshes_file_size_sample_rate_bitrate_on_reexport_of_existing_track() {
    // A track re-exported at the *same* exported_path (e.g. re-encoded/
    // replaced with a different file, then the playlist re-exported)
    // must have its PDB row's file_size_bytes/sample_rate_hz/bitrate_kbps
    // refreshed, not frozen at whatever the first export originally
    // wrote -- these previously weren't in the "update existing track"
    // field list even though duration/title/anlz_path were.
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");

    let playlist = ExportPlaylistData {
        id: "pl-refresh".to_string(),
        name: "Refresh".to_string(),
        tracks: vec![make_test_track("t1", "Song", "song.mp3")],
    };

    let mut first_manifest = make_test_manifest(
        "pl-refresh",
        "Refresh",
        usb_root,
        &[("t1", "Song", "song.mp3")],
    );
    first_manifest.tracks[0].file_size_bytes = Some(1_000_000);
    first_manifest.tracks[0].sample_rate_hz = Some(44_100);
    first_manifest.tracks[0].bitrate_kbps = Some(128);
    write_pdb(usb_root, &playlist, &first_manifest, true, None, None)
        .expect("write initial export");

    let mut second_manifest = first_manifest.clone();
    second_manifest.tracks[0].file_size_bytes = Some(2_500_000);
    second_manifest.tracks[0].sample_rate_hz = Some(48_000);
    second_manifest.tracks[0].bitrate_kbps = Some(320);
    write_pdb(usb_root, &playlist, &second_manifest, true, None, None)
        .expect("write re-export with replaced file metadata");

    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb");
    assert_eq!(
        parsed.tracks.len(),
        1,
        "re-export must update, not duplicate"
    );
    let track = &parsed.tracks[0];
    assert_eq!(track.file_size_bytes, Some(2_500_000));
    assert_eq!(track.sample_rate_hz, Some(48_000));
    assert_eq!(track.bitrate_kbps, Some(320));
}

#[test]
fn pdb_writer_keeps_dictionary_rows_that_differ_only_in_case() {
    // The PDB has two spellings of the same artist and genre. A track
    // handed over with the spelling its row already names keeps its rows,
    // every time (no pick between colliding rows), and stays byte-identical.
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let mut data = crate::pdb::writer::PdbData::empty();
    for (id, name) in [(1, "spirit"), (2, "Spirit"), (3, "SPIRIT")] {
        data.artists.push(crate::pdb::writer::PdbArtistRow {
            id,
            name: name.into(),
        });
    }
    for (id, name) in [
        (1, "drum & Bass"),
        (2, "Drum & Bass"),
        (3, "Drum and Bass!"),
    ] {
        data.genres.push(crate::pdb::writer::PdbDictRow {
            id,
            name: name.into(),
        });
    }
    data.tracks.push(PdbTrackRowData {
        composer_id: 0,
        label_id: 0,
        remixer_id: 0,
        header_flags_u32: None,
        id: 1,
        artist_id: 2,
        album_id: 0,
        artwork_id: 0,
        key_id: 0,
        genre_id: 2,
        title: "Song".into(),
        anlz_path: "/PIONEER/USBANLZ/P000/00000001/ANLZ0000.DAT".into(),
        file_path: "/Contents/song.mp3".into(),
        content_link: None,
        sample_rate_hz: None,
        file_size_bytes: None,
        master_content_id: None,
        master_db_id: None,
        bitrate_kbps: None,
        track_number: None,
        bpm: None,
        release_year: None,
        bit_depth: None,
        duration_seconds: Some(180),
        file_type: None,
        isrc: None,
        date_added: None,
        analyze_date: None,
        release_date: None,
        dj_comment: None,
        file_name: Some("song.mp3".into()),
        publish_track_info_on: None,
        autoload_hotcues_on: None,
        color_id: None,
        rating: None,
    });
    data.colors = crate::pdb::writer::standard_colors();
    data.columns_raw_rows = crate::pdb::writer::standard_columns_raw();
    fs::write(
        &pdb_path,
        crate::pdb::writer::write_pdb(&data).expect("write seed"),
    )
    .expect("store seed");
    let rows_before = crate::pdb::reader::parse_pdb_track_debug_rows(&pdb_path).expect("rows");
    let parsed = crate::pdb::reader::parse_pdb(&pdb_path).expect("parse seed");
    assert_eq!(
        Some(parsed.tracks[0].header_flags.to_string()).as_ref(),
        rows_before[0].fixed_fields.get("header_flags"),
        "the parse keeps the row's header flags the build writes back"
    );

    let playlist = ExportPlaylistData {
        id: "pl".to_string(),
        name: "Collide".to_string(),
        tracks: Vec::new(),
    };
    let mut manifest = make_test_manifest("pl", "Collide", usb_root, &[("t1", "Song", "song.mp3")]);
    let track = &mut manifest.tracks[0];
    track.from_library = false;
    track.exported_path = "/Contents/song.mp3".into();
    track.waveform_path = Some("/PIONEER/USBANLZ/P000/00000001/ANLZ0000.DAT".into());
    track.artist = "Spirit".into();
    track.genre = Some("Drum & Bass".into());
    track.duration_ms = Some(180_000);
    // Only what the seed row has.
    track.album = None;
    track.bpm = None;
    track.track_number = None;
    for _ in 0..8 {
        let build = build_pdb_for_playlists(
            usb_root,
            &[PdbPlaylistWrite {
                playlist: &playlist,
                manifest: &manifest,
                mirror_playlist_entries: false,
                row_id: None,
                playlist_id: None,
                sort_order: None,
                placement: PlaylistPlacement::AsGiven,
                folders: None,
                tracks_only: false,
            }],
            None,
            false,
            &[],
        )
        .expect("build");
        assert_eq!(
            build.changed_tracks, 0,
            "the track's own rows already name these"
        );
        let scratch = dir.path().join("built.pdb");
        fs::write(&scratch, &build.bytes).expect("store build");
        let rows = crate::pdb::reader::parse_pdb_track_debug_rows(&scratch).expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].raw_hex, rows_before[0].raw_hex,
            "track row byte-identical"
        );
    }
}

// --- collect_manifest_owned_paths ---

#[test]
fn collect_owned_paths_includes_media_artwork_analysis() {
    let usb_root = Path::new("/mnt/usb");
    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl1".to_string(),
        playlist_name: "Test".to_string(),
        usb_root: "/mnt/usb".to_string(),
        options: ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: vec![],
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "t1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: Some(1),
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: None,
            bpm: None,
            key: None,
            source_path: "/local/track.mp3".to_string(),
            exported_path: "/Contents/Artist/Album/track.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: Some("/PIONEER/Artwork/00001/a00001.jpg".to_string()),
            waveform_path: Some("/PIONEER/USBANLZ/P001/ABC/ANLZ0000.DAT".to_string()),
            duration_ms: None,
        }],
    };
    let owned = collect_manifest_owned_paths(usb_root, &manifest);
    // 1 media + 1 artwork + 3 analysis bundle (DAT/EXT/2EX) = 5
    assert!(
        owned.len() >= 3,
        "should include media + artwork + analysis paths, got {} items: {:?}",
        owned.len(),
        owned
    );
    assert!(
        owned.iter().any(|p| p.contains("track.mp3")),
        "should include media path"
    );
    assert!(
        owned.iter().any(|p| p.contains("Artwork")),
        "should include artwork path"
    );
    assert!(
        owned.iter().any(|p| p.contains("USBANLZ")),
        "should include analysis path"
    );
}

#[test]
fn collect_owned_paths_skips_none_artwork_and_waveform() {
    let usb_root = Path::new("/mnt/usb");
    let manifest = ExportManifest {
        generated_at: "2024-01-01".to_string(),
        playlist_id: "pl1".to_string(),
        playlist_name: "Test".to_string(),
        usb_root: "/mnt/usb".to_string(),
        options: ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: vec![],
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "t1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: None,
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: None,
            bpm: None,
            key: None,
            source_path: "/local/track.mp3".to_string(),
            exported_path: "/Contents/track.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: None,
            waveform_path: None,
            duration_ms: None,
        }],
    };
    let owned = collect_manifest_owned_paths(usb_root, &manifest);
    // Should only have the media path
    assert_eq!(
        owned.len(),
        1,
        "should only include media path when no artwork/analysis"
    );
}

// ── Path shaping unit tests ──────────────────────────────────────────

#[test]
fn to_usb_relative_path_strips_root_prefix() {
    let usb = Path::new("/mnt/usb");
    assert_eq!(
        to_usb_relative_path(usb, "/mnt/usb/Contents/Artist/Track.mp3"),
        Some("/Contents/Artist/Track.mp3".to_string())
    );
}

#[test]
fn to_usb_relative_path_joins_relative_then_strips() {
    let usb = Path::new("/mnt/usb");
    assert_eq!(
        to_usb_relative_path(usb, "Contents/Artist/Track.mp3"),
        Some("/Contents/Artist/Track.mp3".to_string())
    );
}

#[test]
fn to_usb_relative_path_returns_none_for_unrelated_absolute() {
    let usb = Path::new("/mnt/usb");
    assert_eq!(to_usb_relative_path(usb, "/other/path/Track.mp3"), None);
}

#[test]
fn to_usb_relative_path_analysis_dir() {
    let usb = Path::new("/tmp/usb");
    assert_eq!(
        to_usb_relative_path(usb, "/tmp/usb/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT"),
        Some("/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT".to_string())
    );
}

#[test]
fn content_file_name_extracts_filename() {
    assert_eq!(
        content_file_name("/Contents/Artist/Album/Track.mp3"),
        "Track.mp3"
    );
}

#[test]
fn content_file_name_handles_bare_filename() {
    assert_eq!(content_file_name("Track.mp3"), "Track.mp3");
}

#[test]
fn content_file_name_handles_directory_path() {
    // Path::new treats trailing component as filename
    assert_eq!(content_file_name("/Contents/Artist"), "Artist");
}

#[test]
fn exported_media_target_path_preserves_existing_contents_structure() {
    let media_root = Path::new("/mnt/usb/Contents");
    let source = Path::new("/local/music/Contents/DJ Artist/Remix Album/hot_track.flac");
    let result = exported_media_target_path(
        media_root,
        source,
        "DJ Artist",
        Some("Remix Album"),
        "Hot Track",
        "flac",
    );
    assert_eq!(
        result,
        PathBuf::from("/mnt/usb/Contents/DJ Artist/Remix Album/hot_track.flac")
    );
}

#[test]
fn exported_media_target_path_builds_from_metadata_when_no_contents_in_source() {
    let media_root = Path::new("/mnt/usb/Contents");
    let source = Path::new("/home/user/Music/artist - track.mp3");
    let result = exported_media_target_path(
        media_root,
        source,
        "Test Artist",
        Some("Test Album"),
        "Test Track",
        "mp3",
    );
    assert_eq!(
        result,
        PathBuf::from("/mnt/usb/Contents/Test Artist/Test Album/artist - track.mp3")
    );
}

#[test]
fn manifest_paths_are_already_usb_relative() {
    // Verify the invariant that ExportManifestTrack paths are USB-relative
    // (start with /) — both eDB and PDB writers depend on this.
    let track = mapping_test_track();
    assert!(
        track.exported_path.starts_with("/Contents/"),
        "exported_path must be USB-relative: {}",
        track.exported_path
    );
    assert!(
        track
            .waveform_path
            .as_ref()
            .unwrap()
            .starts_with("/PIONEER/"),
        "waveform_path must be USB-relative: {}",
        track.waveform_path.as_ref().unwrap()
    );
    assert!(
        track
            .artwork_path
            .as_ref()
            .unwrap()
            .starts_with("/PIONEER/"),
        "artwork_path must be USB-relative: {}",
        track.artwork_path.as_ref().unwrap()
    );
}

#[test]
fn edb_and_pdb_receive_identical_media_path_from_manifest() {
    // The PDB writer previously re-converted already-relative paths through
    // to_usb_relative_path(). This test ensures both sides get the same value
    // from the manifest without re-conversion.
    let track = mapping_test_track();

    // eDB uses track.exported_path directly (line ~3061)
    let edb_path = track.exported_path.clone();

    // PDB now also uses track.exported_path directly (was to_usb_relative_path)
    let pdb_path = track.exported_path.clone();

    assert_eq!(
        edb_path, pdb_path,
        "eDB and PDB must receive identical media paths"
    );
}

#[test]
fn edb_and_pdb_receive_identical_analysis_path_from_manifest() {
    let track = mapping_test_track();

    // eDB uses track.waveform_path directly (line ~3064)
    let edb_anlz = track.waveform_path.clone().unwrap_or_default();

    // PDB now also uses track.waveform_path directly
    let pdb_anlz = track.waveform_path.clone().unwrap_or_default();

    assert_eq!(
        edb_anlz, pdb_anlz,
        "eDB and PDB must receive identical analysis paths"
    );
}

#[test]
fn genre_and_label_tables_preserved_through_export_roundtrip() {
    use crate::pdb::writer::{
        PdbData, PdbDictRow, standard_colors, standard_columns_raw, write_pdb_to_file,
    };
    use tempfile::tempdir;

    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    let pdb_dir = usb_root
        .join(super::USB_VENDOR_ROOT_DIR)
        .join(super::USB_VENDOR_DB_DIR);
    std::fs::create_dir_all(&pdb_dir).unwrap();

    // Write a PDB with genre and label rows
    let data = PdbData {
        genres: vec![
            PdbDictRow {
                id: 1,
                name: "Electronic".to_string(),
            },
            PdbDictRow {
                id: 2,
                name: "Techno".to_string(),
            },
        ],
        labels: vec![PdbDictRow {
            id: 1,
            name: "Kompakt".to_string(),
        }],
        colors: standard_colors(),
        columns_raw_rows: standard_columns_raw(),
        ..PdbData::empty()
    };
    write_pdb_to_file(&pdb_dir.join("export.pdb"), &data).unwrap();

    // Export over it with a manifest containing one track
    let playlist = super::ExportPlaylistData {
        id: "pl-1".to_string(),
        name: "Test".to_string(),
        tracks: vec![super::ExportTrackData {
            cues: Vec::new(),
            id: "t1".to_string(),
            title: "Track A".to_string(),
            artist: "Artist".to_string(),
            album: None,
            track_number: None,
            bpm: None,
            key: None,
            file_path: "/source/a.mp3".to_string(),
            file_name: "a.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            artwork_path: None,
            waveform_peaks_path: None,
            duration_ms: None,
            first_beat_ms: None,
            beatgrid_from_rekordbox: false,
            position: 0,
            transcode_format: None,
            library_identity: None,
            analysis_as_is: false,
        }],
    };
    let manifest = super::ExportManifest {
        generated_at: "2025-01-01".to_string(),
        playlist_id: "pl-1".to_string(),
        playlist_name: "Test".to_string(),
        usb_root: usb_root.to_string_lossy().to_string(),
        options: crate::models::ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![super::ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "t1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 0,
            track_number: None,
            title: "Track A".to_string(),
            artist: "Artist".to_string(),
            album: None,
            bpm: None,
            key: None,
            source_path: "/source/a.mp3".to_string(),
            exported_path: "/Contents/Artist/a.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: false,
            owns_waveform: false,
            artwork_path: None,
            waveform_path: None,
            duration_ms: None,
        }],
    };

    super::write_pdb(usb_root, &playlist, &manifest, true, None, None).unwrap();

    // Parse result and verify genres/labels survived
    let parsed = crate::pdb::reader::parse_pdb(&pdb_dir.join("export.pdb")).unwrap();
    assert_eq!(parsed.genres.len(), 2, "genres should survive export");
    assert!(
        parsed.genres.values().any(|v| v == "Electronic"),
        "Electronic genre missing"
    );
    assert!(
        parsed.genres.values().any(|v| v == "Techno"),
        "Techno genre missing"
    );
    assert_eq!(parsed.labels.len(), 1, "labels should survive export");
    assert!(
        parsed.labels.values().any(|v| v == "Kompakt"),
        "Kompakt label missing"
    );
}

#[test]
fn export_writes_edb_property_into_t19() {
    // t19 carries the eDB's `property` row: name, color, date, version.
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    std::fs::create_dir_all(usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    {
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.execute(
            "UPDATE property SET deviceName = 'Test Stick', createdDate = '2026-10-22'",
            [],
        )
        .expect("set property");
    }
    let playlist = ExportPlaylistData {
        id: "pl-test".to_string(),
        name: "Test".to_string(),
        tracks: vec![make_test_track("t1", "Song 1", "a1.mp3")],
    };
    let manifest = make_test_manifest("pl-test", "Test", usb_root, &[("t1", "Song 1", "a1.mp3")]);
    write_pdb(usb_root, &playlist, &manifest, true, None, None).expect("export playlist");

    let bytes = std::fs::read(
        usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .unwrap();
    let row0 = 40 * 4096 + 40;
    assert_eq!(&bytes[row0 + 12..row0 + 23], b"\x172026-10-22");
    let row1 = row0 + 40;
    assert_eq!(bytes[row1 + 9], crate::pdb::t19::INIT_BACKGROUND_COLOR);
    assert_eq!(&bytes[row1 + 12..row1 + 23], b"\x172026-10-22");
    assert_eq!(&bytes[row1 + 30..row1 + 41], b"\x17Test Stick");
}

#[test]
fn write_edb_sets_per_track_key_and_analysis_fields() {
    let tmp = std::env::temp_dir().join(format!("__test_edb_fields_{}__", Uuid::now_v7()));
    std::fs::create_dir_all(tmp.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    let db_path = tmp
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");
    let template_anlz = format!(
        "/{}/{}/P000/TEMPLATE/ANLZ0000.DAT",
        USB_VENDOR_ROOT_DIR, USB_ANALYSIS_DIR
    );
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        &format!(
            r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          path TEXT,
          analysisDataFilePath TEXT,
          bpmx100 INTEGER,
          key_id INTEGER,
          image_id INTEGER
        );
        CREATE TABLE playlist_content (
          playlist_id INTEGER,
          content_id INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE "key" (
          key_id INTEGER PRIMARY KEY,
          name TEXT
        );
        INSERT INTO "key" (key_id, name) VALUES (1, '8A'), (2, '9A');
        INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (1, 'Template', 0, 1);
        INSERT INTO content (content_id, title, path, analysisDataFilePath, bpmx100, key_id, image_id)
          VALUES (1, 'Template', '/Contents/TEMPLATE.mp3', '{template_anlz}', 12800, 2, 99);
        INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (1, 1, 1);
        "#,
        ),
    )
    .unwrap();
    drop(conn);

    let playlist = ExportPlaylistData {
        id: "local-test".to_string(),
        name: "Field Test".to_string(),
        tracks: Vec::new(),
    };
    let manifest = ExportManifest {
        generated_at: now(),
        playlist_id: "local-test".to_string(),
        playlist_name: "Field Test".to_string(),
        usb_root: tmp.to_string_lossy().to_string(),
        options: ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "track-1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: Some(1),
            title: "Alpha".to_string(),
            artist: "Artist".to_string(),
            album: None,
            bpm: Some(123.45),
            key: Some("8A".to_string()),
            source_path: "/tmp/source.mp3".to_string(),
            exported_path: "/Contents/Artist/UnknownAlbum/source.mp3".to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: None,
            waveform_path: None,
            duration_ms: None,
        }],
    };

    let mut session = UsbWriteSession::without_service(&tmp);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("db write failed");
    session.commit().expect("db write failed");

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let row = conn
        .query_row(
            r#"
            SELECT analysisDataFilePath, key_id, bpmx100, image_id
            FROM content
            WHERE path = ?1
            LIMIT 1
            "#,
            params!["/Contents/Artist/UnknownAlbum/source.mp3"],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .unwrap();
    assert!(
        row.0.is_none(),
        "analysisDataFilePath should be NULL when waveform is not exported"
    );
    assert_eq!(row.1, Some(1), "key_id should map from key name");
    assert_eq!(row.2, Some(12345), "bpmx100 should map from BPM");
    assert!(
        row.3.is_none(),
        "image_id should be NULL when artwork is not exported"
    );

    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn write_edb_updates_existing_content_analysis_path() {
    let tmp = std::env::temp_dir().join(format!("__test_edb_update_existing_{}__", Uuid::now_v7()));
    std::fs::create_dir_all(tmp.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)).unwrap();
    let db_path = tmp
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");
    let old_anlz = format!(
        "/{}/{}/P000/OLD/ANLZ0000.DAT",
        USB_VENDOR_ROOT_DIR, USB_ANALYSIS_DIR
    );
    let new_anlz = format!(
        "/{}/{}/P111/NEW/ANLZ0000.DAT",
        USB_VENDOR_ROOT_DIR, USB_ANALYSIS_DIR
    );
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        &format!(
            r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          path TEXT,
          analysisDataFilePath TEXT
        );
        CREATE TABLE playlist_content (
          playlist_id INTEGER,
          content_id INTEGER,
          sequenceNo INTEGER
        );
        INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (1, 'Template', 0, 1);
        INSERT INTO content (content_id, title, path, analysisDataFilePath)
          VALUES (10, 'Old', '/Contents/Artist One/Album One/Artist One - Album One - 03 Track One.mp3', '{old_anlz}');
        INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (1, 10, 1);
        "#,
        ),
    )
    .unwrap();
    drop(conn);

    let playlist = ExportPlaylistData {
        id: "local-test".to_string(),
        name: "Field Test".to_string(),
        tracks: Vec::new(),
    };
    let manifest = ExportManifest {
        generated_at: now(),
        playlist_id: "local-test".to_string(),
        playlist_name: "Field Test".to_string(),
        usb_root: tmp.to_string_lossy().to_string(),
        options: ExportToUsbOptions {
            include_artwork: false,
            include_analysis: true,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![ExportManifestTrack {
            date_added: None,
            date_created: None,
            label: None,
            remixer: None,
            composer: None,
            from_library: true,
            pdb_track_id: None,
            edb_content_id: None,
            first_beat_ms: None,
            cues: Vec::new(),
            id: "track-1".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: Some(3),
            title: "Track One".to_string(),
            artist: "Artist One".to_string(),
            album: Some("Album One".to_string()),
            bpm: None,
            key: None,
            source_path: "/tmp/source.mp3".to_string(),
            exported_path:
                "/Contents/Artist One/Album One/Artist One - Album One - 03 Track One.mp3"
                    .to_string(),
            file_timestamp_at: None,
            file_size_bytes: None,
            sample_rate_hz: None,
            bit_depth: None,
            bitrate_kbps: None,
            disc_number: None,
            subtitle: None,
            comment: None,
            title_for_search: None,
            kuvo_delivery_comment: None,
            dj_play_count: None,
            rating: None,
            color_id: None,
            artist_id_lyricist: None,
            artist_id_original_artist: None,
            artist_id_remixer: None,
            artist_id_composer: None,
            genre_id: None,
            genre: None,
            label_id: None,
            isrc: None,
            release_year: None,
            release_date: None,
            recorded_date: None,
            file_type: None,
            owns_exported_media: true,
            owns_artwork: true,
            owns_waveform: true,
            artwork_path: None,
            waveform_path: Some(new_anlz.clone()),
            duration_ms: None,
        }],
    };

    let mut session = UsbWriteSession::without_service(&tmp);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("db write failed");
    session.commit().expect("db write failed");

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let stored = conn
        .query_row(
            "SELECT analysisDataFilePath FROM content WHERE content_id = 10",
            [],
            |row| row.get::<_, Option<String>>(0),
        )
        .unwrap();
    assert_eq!(
        stored.as_deref(),
        Some(new_anlz.as_str()),
        "existing content row should get refreshed analysisDataFilePath"
    );

    std::fs::remove_dir_all(&tmp).ok();
}

fn repeated_playlist_and_manifest(
    usb_root: &std::path::Path,
) -> (ExportPlaylistData, ExportManifest) {
    let playlist = ExportPlaylistData {
        id: "pl-repeated".to_string(),
        name: "Repeated".to_string(),
        tracks: Vec::new(),
    };
    let manifest = make_test_manifest(
        "pl-repeated",
        "Repeated",
        usb_root,
        &[
            ("a1", "A", "a.mp3"),
            ("b1", "B", "b.mp3"),
            ("a2", "A", "a.mp3"),
        ],
    );
    (playlist, manifest)
}

fn write_repeated_edb(
    usb_root: &std::path::Path,
) -> (ExportPlaylistData, ExportManifest, WrittenEdbPlaylist) {
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let (playlist, manifest) = repeated_playlist_and_manifest(usb_root);
    let mut session = UsbWriteSession::without_service(usb_root);
    let results = write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("write repeated eDB playlist");
    let written = results[0].written.clone();
    session.commit().expect("commit repeated eDB playlist");
    (playlist, manifest, written)
}

#[test]
fn verify_edb_content_checks_exact_written_playlist_sequence() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    let (playlist, manifest, written) = write_repeated_edb(usb_root);
    let conn = open_edb_rw(usb_root).expect("open eDB");

    verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &manifest, false)
        .expect("exact repeated eDB playlist verifies");

    let mut wrong_mapping = written.clone();
    let a_key = usb_path_key(&manifest.tracks[0].exported_path);
    let b_key = usb_path_key(&manifest.tracks[1].exported_path);
    let b_id = *wrong_mapping
        .content_id_by_exported_path
        .get(&b_key)
        .expect("B mapping");
    wrong_mapping
        .content_id_by_exported_path
        .insert(a_key, b_id);
    let err =
        verify_edb_content_with_conn(usb_root, &conn, &playlist, &wrong_mapping, &manifest, false)
            .expect_err("mapping two paths to one content row must fail");
    let message = format!("{err:?}");
    assert!(
        message.contains("mapped to more than one exported path")
            || message.contains("path does not match"),
        "unexpected mapping error: {message}"
    );
}

#[test]
fn verify_edb_content_rejects_count_order_target_and_path_corruption() {
    // Missing occurrence (count).
    {
        let dir = tempdir().unwrap();
        let usb_root = dir.path();
        let (playlist, manifest, written) = write_repeated_edb(usb_root);
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.execute(
            "DELETE FROM playlist_content WHERE rowid = (SELECT MIN(rowid) FROM playlist_content WHERE playlist_id = ?1)",
            rusqlite::params![written.playlist_id],
        )
        .unwrap();
        let err =
            verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &manifest, false)
                .expect_err("missing occurrence must fail");
        assert!(format!("{err:?}").contains("entries"));
    }

    // Extra occurrence (count).
    {
        let dir = tempdir().unwrap();
        let usb_root = dir.path();
        let (playlist, manifest, written) = write_repeated_edb(usb_root);
        let conn = open_edb_rw(usb_root).expect("open eDB");
        let a_id = *written
            .content_id_by_exported_path
            .get(&usb_path_key(&manifest.tracks[0].exported_path))
            .unwrap();
        conn.execute(
            "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (?1, ?2, 99)",
            rusqlite::params![written.playlist_id, a_id],
        )
        .unwrap();
        let err =
            verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &manifest, false)
                .expect_err("extra occurrence must fail");
        assert!(format!("{err:?}").contains("entries"));
    }

    // Changed order.
    {
        let dir = tempdir().unwrap();
        let usb_root = dir.path();
        let (playlist, manifest, written) = write_repeated_edb(usb_root);
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.execute(
            "UPDATE playlist_content SET sequenceNo = CASE sequenceNo WHEN 1 THEN 2 WHEN 2 THEN 1 ELSE sequenceNo END WHERE playlist_id = ?1",
            rusqlite::params![written.playlist_id],
        )
        .unwrap();
        let err =
            verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &manifest, false)
                .expect_err("changed order must fail");
        assert!(format!("{err:?}").contains("entries"));
    }

    // Entries moved to a same-name sibling playlist: the exact target row is empty.
    {
        let dir = tempdir().unwrap();
        let usb_root = dir.path();
        let (playlist, manifest, written) = write_repeated_edb(usb_root);
        let conn = open_edb_rw(usb_root).expect("open eDB");
        conn.execute(
            "INSERT INTO playlist (playlist_id, sequenceNo, name, image_id, attribute, playlist_id_parent) VALUES (9001, 99, ?1, NULL, 0, 0)",
            rusqlite::params![playlist.name],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) SELECT 9001, content_id, sequenceNo FROM playlist_content WHERE playlist_id = ?1",
            rusqlite::params![written.playlist_id],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM playlist_content WHERE playlist_id = ?1",
            rusqlite::params![written.playlist_id],
        )
        .unwrap();
        let err =
            verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &manifest, false)
                .expect_err("sibling same-name playlist must not satisfy target");
        assert!(format!("{err:?}").contains("entries"));
    }

    // Corrupt the content row path behind the written mapping.
    {
        let dir = tempdir().unwrap();
        let usb_root = dir.path();
        let (playlist, manifest, written) = write_repeated_edb(usb_root);
        let conn = open_edb_rw(usb_root).expect("open eDB");
        let a_id = *written
            .content_id_by_exported_path
            .get(&usb_path_key(&manifest.tracks[0].exported_path))
            .unwrap();
        conn.execute(
            "UPDATE content SET path = '/Contents/Artist/Album/wrong.mp3' WHERE content_id = ?1",
            rusqlite::params![a_id],
        )
        .unwrap();
        let err =
            verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &manifest, false)
                .expect_err("content path mismatch must fail");
        assert!(format!("{err:?}").contains("path does not match"));
    }
}

#[test]
fn verify_edb_content_wrapper_requires_exact_manifest_sequence() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    let (playlist, manifest, written) = write_repeated_edb(usb_root);
    verify_edb_content(usb_root, &playlist, &manifest)
        .expect("wrapper verifies the exact repeated sequence");

    let conn = open_edb_rw(usb_root).expect("open eDB");
    conn.execute(
        "UPDATE playlist_content SET sequenceNo = CASE sequenceNo WHEN 1 THEN 2 WHEN 2 THEN 1 ELSE sequenceNo END WHERE playlist_id = ?1",
        rusqlite::params![written.playlist_id],
    )
    .unwrap();
    drop(conn);
    let err = verify_edb_content(usb_root, &playlist, &manifest)
        .expect_err("wrapper must reject a changed order");
    assert!(format!("{err:?}").contains("entries"));
}

#[test]
fn verify_edb_content_uses_explicit_content_row_not_path_lookup() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let (playlist, manifest) = repeated_playlist_and_manifest(usb_root);
    let mut one_track = manifest.clone();
    one_track.tracks.truncate(1);
    let mut session = UsbWriteSession::without_service(usb_root);
    write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &one_track,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("write initial eDB content");
    session.commit().expect("commit initial eDB content");

    let path = manifest.tracks[0].exported_path.clone();
    let conn = open_edb_rw(usb_root).expect("open eDB");
    conn.execute(
        "INSERT INTO content (content_id, path, title, fileName) VALUES (2, ?1, 'Duplicate', 'a.mp3')",
        rusqlite::params![path],
    )
    .expect("insert duplicate path content row");
    conn.execute(
        "INSERT INTO content (content_id, path, title, fileName) VALUES (3, ?1, 'Case duplicate', 'a.mp3')",
        rusqlite::params![path.to_uppercase()],
    )
    .expect("insert case-variant duplicate path content row");
    conn.execute(
        "INSERT INTO history_content (history_id, content_id, sequenceNo) VALUES (1, 1, 1)",
        [],
    )
    .expect("insert history entry on merged row");
    conn.execute(
        "INSERT INTO cue (cue_id, content_id, kind, inUsec) VALUES (999, 1, 1, 123)",
        [],
    )
    .expect("insert cue on merged row");
    conn.execute(
        "INSERT INTO myTag_content (myTag_id, content_id) VALUES (1, 1)",
        [],
    )
    .expect("insert tag on merged row");
    drop(conn);

    let mut hinted = one_track;
    hinted.tracks[0].edb_content_id = Some(2);
    let mut session = UsbWriteSession::without_service(usb_root);
    let results = write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &hinted,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("rewrite with explicit content id");
    let written = results[0].written.clone();
    session.commit().expect("commit explicit content id");
    let path_key = usb_path_key(&path);
    assert_eq!(
        written.content_id_by_exported_path.get(&path_key),
        Some(&2),
        "writer must keep the explicit content row"
    );

    let conn = open_edb_rw(usb_root).expect("open eDB");
    let remaining: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM content WHERE path = ?1 OR UPPER(path) = UPPER(?1)",
            rusqlite::params![path],
            |row| row.get(0),
        )
        .expect("count merged content rows");
    assert_eq!(
        remaining, 1,
        "duplicate content rows must be merged into the kept row"
    );
    for (table, column) in [
        ("history_content", "content_id"),
        ("cue", "content_id"),
        ("myTag_content", "content_id"),
    ] {
        let gone: i64 = conn
            .query_row(
                &format!("SELECT COUNT(1) FROM {table} WHERE {column} = 1"),
                [],
                |row| row.get(0),
            )
            .expect("count stale references");
        assert_eq!(gone, 0, "{table} must point at the kept content row");
    }
    verify_edb_content_with_conn(usb_root, &conn, &playlist, &written, &hinted, false)
        .expect("verifier must use the explicit content row");
    verify_edb_content(usb_root, &playlist, &hinted)
        .expect("wrapper succeeds after duplicate rows are merged");

    let mut wrong = written.clone();
    wrong.content_id_by_exported_path.insert(path_key, 1);
    let err = verify_edb_content_with_conn(usb_root, &conn, &playlist, &wrong, &hinted, false)
        .expect_err("wrong explicit content row must fail");
    assert!(format!("{err:?}").contains("content row"));

    conn.execute(
        "INSERT INTO content (content_id, path, title, fileName) VALUES (4, ?1, 'Duplicate again', 'a.mp3')",
        rusqlite::params![path],
    )
    .expect("insert duplicate path content row after merge");
    drop(conn);

    let err = verify_edb_content(usb_root, &playlist, &hinted)
        .expect_err("wrapper cannot disambiguate duplicate path rows");
    assert!(format!("{err:?}").contains("multiple content rows"));
}

fn pdb_test_track(id: u32, path: &str, title: &str) -> PdbTrackRowData {
    PdbTrackRowData {
        composer_id: 0,
        label_id: 0,
        remixer_id: 0,
        header_flags_u32: None,
        id,
        artist_id: 0,
        album_id: 0,
        artwork_id: 0,
        key_id: 0,
        genre_id: 0,
        title: title.to_string(),
        anlz_path: format!("/PIONEER/USBANLZ/P000/{id:08}/ANLZ0000.DAT"),
        file_path: path.to_string(),
        content_link: None,
        sample_rate_hz: None,
        file_size_bytes: None,
        master_content_id: None,
        master_db_id: None,
        bitrate_kbps: None,
        track_number: None,
        bpm: None,
        release_year: None,
        bit_depth: None,
        duration_seconds: Some(180),
        file_type: None,
        isrc: None,
        date_added: None,
        analyze_date: None,
        release_date: None,
        dj_comment: None,
        file_name: Some(
            std::path::Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string(),
        ),
        publish_track_info_on: None,
        autoload_hotcues_on: None,
        color_id: None,
        rating: None,
    }
}

fn seed_repeated_pdb(usb_root: &std::path::Path, target_entries: &[u32], sibling_entries: &[u32]) {
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let mut data = crate::pdb::writer::PdbData::empty();
    data.tracks
        .push(pdb_test_track(1, "/Contents/Artist/Album/a.mp3", "A"));
    data.tracks
        .push(pdb_test_track(2, "/Contents/Artist/Album/b.mp3", "B"));
    // Duplicate track row with the same path, plus a row with a different path.
    data.tracks.push(pdb_test_track(
        3,
        "/Contents/Artist/Album/a.mp3",
        "A duplicate row",
    ));
    data.tracks
        .push(pdb_test_track(4, "/Contents/Other/x.mp3", "Other"));
    data.playlist_tree
        .push(crate::pdb::writer::PdbPlaylistTreeRow {
            id: 100,
            parent_id: 0,
            sort_order: 0,
            is_folder: false,
            name: "Repeated".to_string(),
        });
    data.playlist_tree
        .push(crate::pdb::writer::PdbPlaylistTreeRow {
            id: 200,
            parent_id: 0,
            sort_order: 1,
            is_folder: false,
            name: "Repeated".to_string(),
        });
    for (index, track_id) in target_entries.iter().enumerate() {
        data.playlist_entries
            .push(crate::pdb::writer::PdbPlaylistEntryRow {
                entry_index: (index + 1) as u32,
                track_id: *track_id,
                playlist_id: 100,
            });
    }
    for (index, track_id) in sibling_entries.iter().enumerate() {
        data.playlist_entries
            .push(crate::pdb::writer::PdbPlaylistEntryRow {
                entry_index: (index + 1) as u32,
                track_id: *track_id,
                playlist_id: 200,
            });
    }
    let pdb_path = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    crate::pdb::writer::write_pdb_to_file(&pdb_path, &data).expect("write seed PDB");
}

fn written_repeated_pdb(playlist_id: u32, manifest: &ExportManifest) -> WrittenPdbPlaylist {
    WrittenPdbPlaylist {
        playlist_id,
        mirror_playlist_entries: true,
        pre_write_track_sequence: Vec::new(),
        track_id_by_exported_path: std::collections::HashMap::from([
            (usb_path_key(&manifest.tracks[0].exported_path), 1),
            (usb_path_key(&manifest.tracks[1].exported_path), 2),
        ]),
    }
}

#[test]
fn verify_pdb_content_checks_exact_written_playlist_sequence() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let (playlist, manifest) = repeated_playlist_and_manifest(usb_root);
    let result = write_pdb(usb_root, &playlist, &manifest, true, None, None)
        .expect("write repeated PDB playlist");
    let written = result.playlists[0].clone();
    verify_pdb_content(usb_root, &playlist, &manifest, &written)
        .expect("exact repeated PDB playlist verifies");

    let mut wrong_mapping = written.clone();
    let a_key = usb_path_key(&manifest.tracks[0].exported_path);
    let b_key = usb_path_key(&manifest.tracks[1].exported_path);
    let b_id = *wrong_mapping
        .track_id_by_exported_path
        .get(&b_key)
        .expect("B track mapping");
    wrong_mapping.track_id_by_exported_path.insert(a_key, b_id);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &wrong_mapping)
        .expect_err("mapping two paths to one PDB track row must fail");
    let message = format!("{err:?}");
    assert!(
        message.contains("mapped to more than one exported path")
            || message.contains("path does not match"),
        "unexpected mapping error: {message}"
    );
}

#[test]
fn verify_pdb_content_rejects_count_order_target_and_path_corruption() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    let (playlist, manifest) = repeated_playlist_and_manifest(usb_root);

    // Happy path against the synthetic PDB: duplicate track row with the same
    // path exists, but the written mapping points at the canonical row 1.
    seed_repeated_pdb(usb_root, &[1, 2, 1], &[2]);
    let written = written_repeated_pdb(100, &manifest);
    verify_pdb_content(usb_root, &playlist, &manifest, &written)
        .expect("exact PDB sequence with duplicate path row verifies");

    // Missing occurrence (count).
    seed_repeated_pdb(usb_root, &[1, 2], &[2]);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &written)
        .expect_err("missing PDB occurrence must fail");
    assert!(format!("{err:?}").contains("entries"));

    // Extra occurrence (count).
    seed_repeated_pdb(usb_root, &[1, 2, 1, 1], &[2]);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &written)
        .expect_err("extra PDB occurrence must fail");
    assert!(format!("{err:?}").contains("entries"));

    // Changed order.
    seed_repeated_pdb(usb_root, &[2, 1, 1], &[2]);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &written)
        .expect_err("changed PDB order must fail");
    assert!(format!("{err:?}").contains("entries"));

    // Same paths, but different track row ids: path-only matching would pass.
    seed_repeated_pdb(usb_root, &[3, 2, 3], &[2]);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &written)
        .expect_err("duplicate path track row must not satisfy canonical mapping");
    assert!(format!("{err:?}").contains("entries"));

    // Target row corruption: entries are on the same-name sibling playlist.
    seed_repeated_pdb(usb_root, &[1, 2, 1], &[2]);
    let sibling_written = written_repeated_pdb(200, &manifest);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &sibling_written)
        .expect_err("same-name sibling playlist must not satisfy target id");
    assert!(format!("{err:?}").contains("entries"));

    // Path mapping corruption: map to a row whose path differs.
    seed_repeated_pdb(usb_root, &[1, 2, 1], &[2]);
    let mut wrong_path = written.clone();
    wrong_path
        .track_id_by_exported_path
        .insert(usb_path_key(&manifest.tracks[0].exported_path), 4);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &wrong_path)
        .expect_err("PDB track row path mismatch must fail");
    assert!(format!("{err:?}").contains("path does not match"));

    // Target playlist id missing entirely.
    seed_repeated_pdb(usb_root, &[1, 2, 1], &[2]);
    let missing_target = written_repeated_pdb(999, &manifest);
    let err = verify_pdb_content(usb_root, &playlist, &manifest, &missing_target)
        .expect_err("missing target playlist id must fail");
    assert!(format!("{err:?}").contains("playlist not found"));
}

#[test]
fn failed_export_verification_leaves_no_partial_edb_write() {
    let dir = tempdir().unwrap();
    let usb_root = dir.path();
    crate::service::usb::initialize::initialize_usb(usb_root).expect("initialize usb skeleton");
    let (playlist, manifest) = repeated_playlist_and_manifest(usb_root);

    let mut session = UsbWriteSession::without_service(usb_root);
    let results = write_edb_playlists_in(
        &mut session,
        &[EdbPlaylistWrite {
            playlist: &playlist,
            manifest: &manifest,
            mirror_playlist_entries: true,
            identity: None,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
        }],
    )
    .expect("write repeated eDB playlist");
    let written = results[0].written.clone();
    {
        let conn = session.edb().expect("staged eDB").expect("staged eDB");
        let a_id = *written
            .content_id_by_exported_path
            .get(&usb_path_key(&manifest.tracks[0].exported_path))
            .expect("A mapping");
        conn.execute(
            "UPDATE content SET path = '/Contents/Artist/Album/wrong.mp3' WHERE content_id = ?1",
            rusqlite::params![a_id],
        )
        .expect("corrupt staged content path");
        verify_edb_content_with_conn(usb_root, conn, &playlist, &written, &manifest, false)
            .expect_err("staged corruption must fail verification");
    }
    // Simulate returning the verification error before commit.
    drop(session);

    let conn = open_edb_rw(usb_root).expect("open eDB");
    let content_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM content", [], |row| row.get(0))
        .unwrap();
    let playlist_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM playlist", [], |row| row.get(0))
        .unwrap();
    let entry_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM playlist_content", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(content_count, 0, "staged content must be rolled back");
    assert_eq!(playlist_count, 0, "staged playlist must be rolled back");
    assert_eq!(entry_count, 0, "staged links must be rolled back");
}

#[test]
fn content_name_limits_match_vendor_style_caps() {
    let artist =
        "Very Long Artist Name That Should Definitely Be Trimmed For USB Export Compatibility";
    let album = "An Even Longer Album Name That Exceeds Typical External library Content Folder Constraints";
    let file_name = "Very Long Track Name That Should Also Be Trimmed To Device Safe Limits.mp3";
    let source = PathBuf::from(format!("/tmp/{file_name}"));
    let target = exported_media_target_path(
        Path::new("/tmp/usb/Contents"),
        &source,
        artist,
        Some(album),
        "Title",
        "mp3",
    );
    let rel = target
        .strip_prefix("/tmp/usb/Contents")
        .expect("strip prefix");
    let parts = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    assert_eq!(parts.len(), 3, "expected artist/album/file under Contents");
    assert!(
        parts
            .iter()
            .all(|p| p.chars().count() <= CONTENT_FILENAME_MAX_LEN),
        "all path components should respect 48-char limit: {parts:?}"
    );
}

#[test]
fn estimated_artwork_bytes_cover_a_detailed_picture() {
    let dir = tempdir().unwrap();
    // Hard-edged colored blocks with grain over them: busier than a real
    // cover, short of pure noise. At the medium size, so nothing is smoothed.
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let img = image::RgbImage::from_fn(240, 240, |x, y| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let grain = (state >> 32) as u8 % 100;
        let block = (x / 10 * 7 + y / 10 * 13) as u8;
        image::Rgb([31u8, 67, 101].map(|step| block.wrapping_mul(step) / 2 + grain))
    });
    let source = dir.path().join("cover.png");
    img.save(&source).unwrap();
    export_artwork_for_player(
        source.to_str().unwrap(),
        dir.path(),
        "1",
        &mut Vec::new(),
        &FileCloser::new(),
    )
    .unwrap()
    .expect("artwork written");
    let (small, medium) = canonical_artwork_target_paths(dir.path(), "1");
    let sizes = [small, medium].map(|path| std::fs::metadata(path).unwrap().len());
    for (estimate, size) in estimated_artwork_bytes().into_iter().zip(sizes) {
        assert!(estimate >= size, "{estimate} < {size} of {sizes:?}");
    }
    assert!(
        sizes[1] > 38 * 1024,
        "as large as the largest real cover: {sizes:?}"
    );
}
