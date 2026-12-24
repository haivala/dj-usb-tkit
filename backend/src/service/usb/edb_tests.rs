//! Opening the USB's eDB through the staging layer, and reading it as the
//! app's tracks and playlists.

use super::edb_library::{EdbRead, read_edb};
use super::staging::{open_edb, open_edb_from_usb_root, open_edb_rw};
use super::vendor_compat::{USB_CONTENTS_DIR, USB_VENDOR_DB_DIR, USB_VENDOR_ROOT_DIR};
use tempfile::tempdir;
use uuid::Uuid;

fn export_db_path(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    std::fs::create_dir_all(&dir).expect("create vendor db dir");
    dir.join("exportLibrary.db")
}

#[test]
fn open_edb_rw_opens_plain_sqlite() {
    let temp = tempdir().expect("tempdir");
    let db_path = export_db_path(temp.path());
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute(
        "CREATE TABLE playlist (playlist_id INTEGER PRIMARY KEY)",
        [],
    )
    .expect("create schema");
    drop(conn);

    let conn = open_edb_rw(temp.path());

    assert!(conn.is_some(), "plain sqlite db should open");
}

#[test]
fn open_edb_rw_refuses_db_without_schema() {
    let temp = tempdir().expect("tempdir");
    let db_path = export_db_path(temp.path());
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    drop(conn);

    let conn = open_edb_rw(temp.path());

    assert!(conn.is_none(), "schema-less db should not open");
}

#[test]
fn open_edb_reports_unreadable_db() {
    let temp = tempdir().expect("tempdir");
    let db_path = export_db_path(temp.path());
    let _conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");

    let mut warnings = Vec::new();
    let conn = open_edb(&db_path, &mut warnings);
    assert!(conn.is_none(), "schema-less db should not open");
    assert!(
        warnings
            .iter()
            .any(|w| w.message.starts_with("eDB unreadable")),
        "expected unreadable warning: {warnings:?}"
    );
}

fn export_db_with_schema(root: &std::path::Path) -> std::path::PathBuf {
    let db_path = export_db_path(root);
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute(
        "CREATE TABLE playlist (playlist_id INTEGER PRIMARY KEY)",
        [],
    )
    .expect("create schema");
    db_path
}

// These three tests specifically verify that `open_edb_rw`/
// `open_edb_from_usb_root` route through `usb::staging::stage_edb` (the
// global-reading wrapper production code relies on) rather than through
// `usb::staging`'s own `_with_root` test entry points (which take an
// explicit root and are covered by `usb::staging`'s own test module).
// `set_cache_root_for_test` only overrides `cache_root()` for the
// *calling thread* (see its doc comment in usb/staging.rs) -- since
// `cargo test` never runs two tests concurrently on the same thread,
// this needs no lock and can't race with unrelated tests running on
// other threads. The returned guard resets the override on drop
// (including on panic), so nothing here leaks to a later test the
// harness schedules on the same reused thread. The cache dir is still
// leaked (`.keep()`, never deleted) as harmless extra insurance.
#[test]
fn open_edb_rw_with_staging_enabled_creates_local_cache_copy() {
    let cache_dir = tempdir().expect("cache dir").keep();
    let _guard = super::staging::set_cache_root_for_test(Some(cache_dir));

    let temp = tempdir().expect("tempdir");
    let db_path = export_db_with_schema(temp.path());

    let conn = open_edb_rw(temp.path());
    assert!(conn.is_some(), "staged db should still open");
    drop(conn);

    let staged_path = super::staging::stage_edb(temp.path()).expect("stage");
    assert!(
        staged_path.is_file(),
        "expected local cache copy at {staged_path:?}"
    );
    assert_ne!(
        staged_path, db_path,
        "staged path must differ from the real USB path"
    );
}

#[test]
fn open_edb_from_usb_root_with_staging_skips_recopy_when_usb_source_unchanged() {
    let cache_dir = tempdir().expect("cache dir").keep();
    let _guard = super::staging::set_cache_root_for_test(Some(cache_dir));

    let temp = tempdir().expect("tempdir");
    export_db_with_schema(temp.path());

    let mut warnings = Vec::new();
    let _conn1 = open_edb_from_usb_root(temp.path(), &mut warnings);
    let staged_path = super::staging::stage_edb(temp.path()).expect("stage");
    let mtime_before = std::fs::metadata(&staged_path)
        .expect("stat staged copy")
        .modified()
        .expect("mtime");

    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut warnings2 = Vec::new();
    let _conn2 = open_edb_from_usb_root(temp.path(), &mut warnings2);
    let mtime_after = std::fs::metadata(&staged_path)
        .expect("stat staged copy")
        .modified()
        .expect("mtime");
    assert_eq!(
        mtime_before, mtime_after,
        "unchanged USB source should not trigger a re-copy on repeated opens"
    );
}

#[test]
fn open_edb_from_usb_root_with_staging_recopies_after_usb_side_change() {
    let cache_dir = tempdir().expect("cache dir").keep();
    let _guard = super::staging::set_cache_root_for_test(Some(cache_dir));

    let temp = tempdir().expect("tempdir");
    let db_path = export_db_with_schema(temp.path());

    let mut warnings = Vec::new();
    let _conn1 = open_edb_from_usb_root(temp.path(), &mut warnings);

    // Simulate an external change landing directly on the USB file
    // (e.g. Rekordbox itself writing to the drive).
    std::thread::sleep(std::time::Duration::from_millis(20));
    let conn = rusqlite::Connection::open(&db_path).expect("reopen usb db");
    conn.execute("CREATE TABLE extra (id INTEGER PRIMARY KEY)", [])
        .expect("add table directly on usb");
    drop(conn);

    let mut warnings2 = Vec::new();
    let _conn2 = open_edb_from_usb_root(temp.path(), &mut warnings2);
    let staged_path = super::staging::stage_edb(temp.path()).expect("stage");
    let staged_conn = rusqlite::Connection::open(&staged_path).expect("open staged copy");
    let has_extra: i64 = staged_conn
        .query_row(
            "SELECT COUNT(1) FROM sqlite_master WHERE type='table' AND name='extra'",
            [],
            |row| row.get(0),
        )
        .expect("query sqlite_master");
    assert_eq!(
        has_extra, 1,
        "local cache should reflect the USB-side change after reopening"
    );
}

#[test]
fn open_edb_rw_with_staging_disabled_preserves_direct_usb_behavior() {
    let _guard = super::staging::set_cache_root_for_test(None);

    let temp = tempdir().expect("tempdir");
    export_db_with_schema(temp.path());

    let conn = open_edb_rw(temp.path());
    assert!(
        conn.is_some(),
        "with staging disabled, connection should still open directly against the USB path"
    );
}

#[test]
fn read_edb_reads_basic_track_data() {
    let temp = tempdir().expect("tempdir");
    let db_path = export_db_path(temp.path());
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE artist (artist_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE album (album_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE "key" (key_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE image (image_id INTEGER PRIMARY KEY, path TEXT);
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          artist_id_artist INTEGER,
          album_id INTEGER,
          key_id INTEGER,
          image_id INTEGER,
          path TEXT,
          analysisDataFilePath TEXT,
          bpmx100 INTEGER,
          length INTEGER,
          fileSize INTEGER,
          rating INTEGER,
          color_id INTEGER
        );
        INSERT INTO artist (artist_id, name) VALUES (1, 'Artist');
        INSERT INTO album (album_id, name) VALUES (1, 'Album');
        INSERT INTO "key" (key_id, name) VALUES (1, '8A');
        INSERT INTO image (image_id, path) VALUES (1, '/Contents/art.jpg');
        INSERT INTO content (
          content_id, title, artist_id_artist, album_id, key_id, image_id,
          path, analysisDataFilePath, bpmx100, length, fileSize, rating, color_id
        ) VALUES (
          10, 'Track', 1, 1, 1, 1,
          '/Contents/track.mp3', '/PIONEER/USBANLZ/P001/T/ANLZ0000.DAT', 12800, 180, 4096, 4, 7
        );
        "#,
    )
    .expect("seed eDB");

    let mut warnings = Vec::new();
    let conn = open_edb_from_usb_root(temp.path(), &mut warnings).expect("open eDB");
    let tracks = EdbRead {
        tracks: true,
        resolve_paths: true,
        ..EdbRead::default()
    };
    let library = read_edb(&conn, temp.path(), tracks).expect("eDB read");
    assert!(library.playlists.is_empty(), "only what was asked for");
    let index = library.tracks;
    let track = index.get(&10).expect("content id 10");
    assert_eq!(track.title, "Track");
    assert_eq!(track.artist, "Artist");
    assert_eq!(track.album.as_deref(), Some("Album"));
    assert_eq!(track.key.as_deref(), Some("8A"));
    assert_eq!(track.bpm, Some(128.0));
    assert_eq!(track.duration_ms, Some(180_000));
    assert_eq!(track.file_size_bytes, Some(4096), "the recorded size");
    assert_eq!((track.rating, track.color_id), (4, 7));
}

#[test]
fn read_edb_reads_playlists_and_date_created() {
    let temp = tempdir().expect("tempdir");
    let db_path = export_db_path(temp.path());
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE artist (artist_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE album (album_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE "key" (key_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE image (image_id INTEGER PRIMARY KEY, path TEXT);
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          artist_id_artist INTEGER,
          album_id INTEGER,
          key_id INTEGER,
          image_id INTEGER,
          path TEXT,
          analysisDataFilePath TEXT,
          bpmx100 INTEGER,
          length INTEGER,
          trackNo INTEGER,
          dateCreated TEXT,
          fileSize INTEGER
        );
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO artist (artist_id, name) VALUES (1, 'Artist');
        INSERT INTO album (album_id, name) VALUES (1, 'Album');
        INSERT INTO "key" (key_id, name) VALUES (1, '8A');
        INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (2, 'Set A', 0, 1);
        INSERT INTO content (
          content_id, title, artist_id_artist, album_id, key_id,
          path, analysisDataFilePath, bpmx100, length, trackNo, dateCreated, fileSize
        ) VALUES (
          42, 'Track A', 1, 1, 1,
          '/Contents/a.mp3', '/PIONEER/USBANLZ/P001/A/ANLZ0000.DAT', 12500, 200, 3, '2024-02-10',
          5120
        );
        INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (2, 42, 1);
        "#,
    )
    .expect("seed eDB");

    let mut warnings = Vec::new();
    let conn = open_edb_from_usb_root(temp.path(), &mut warnings)
        .expect("open_edb_from_usb_root should resolve path");
    let resolved = EdbRead {
        playlists: true,
        resolve_paths: true,
        ..EdbRead::default()
    };
    let library = read_edb(&conn, temp.path(), resolved).expect("eDB read");
    assert!(library.tracks.is_empty() && library.date_created.is_empty());
    let playlists = library.playlists;
    let set_a = playlists.get("Set A").expect("Set A playlist");
    assert_eq!(set_a.playlist_id, 2);
    assert_eq!(set_a.tracks.len(), 1);
    assert_eq!(set_a.tracks[0].track_number, Some(3));
    assert_eq!(
        set_a.tracks[0].file_size_bytes,
        Some(5120),
        "the recorded size"
    );
    assert!(
        std::path::Path::new(&set_a.tracks[0].file_path).starts_with(temp.path()),
        "default reader should resolve USB-relative media paths: {:?}",
        set_a.tracks[0]
    );

    // Everything, paths as stored; resolving them afterwards gives what a
    // resolving read gives.
    let all = read_edb(&conn, temp.path(), EdbRead::ALL).expect("eDB read");
    assert_eq!(
        all.resolved_playlists(temp.path())["Set A"].tracks[0].file_path,
        set_a.tracks[0].file_path
    );
    let db_only_playlists = &all.playlists;
    let db_only_set_a = db_only_playlists.get("Set A").expect("Set A playlist");
    assert_eq!(db_only_set_a.tracks.len(), 1);
    let db_only_track = &db_only_set_a.tracks[0];
    assert_eq!(db_only_track.file_path, "/Contents/a.mp3");
    assert_eq!(
        db_only_track.usb_analysis_path.as_deref(),
        Some("/PIONEER/USBANLZ/P001/A/ANLZ0000.DAT")
    );
    assert_eq!(
        db_only_track.waveform_peaks_path.as_deref(),
        Some("/PIONEER/USBANLZ/P001/A/ANLZ0000.DAT")
    );

    let dates = &all.date_created;
    assert_eq!(dates.get(&42).map(String::as_str), Some("2024-02-10"));
}

#[test]
fn try_read_playlists_from_edb_merges_duplicate_same_name_playlists() {
    let tmp = tempdir().unwrap();
    let vendor_db = tmp.path().join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    std::fs::create_dir_all(&vendor_db).unwrap();

    let db_path = vendor_db.join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE artist (artist_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE album (album_id INTEGER PRIMARY KEY, artist_id INTEGER, name TEXT);
        CREATE TABLE "key" (key_id INTEGER PRIMARY KEY, scaleName TEXT, seq INTEGER, name TEXT);
        CREATE TABLE image (image_id INTEGER PRIMARY KEY, path TEXT);
        CREATE TABLE playlist (playlist_id INTEGER PRIMARY KEY, name TEXT, attribute INTEGER, sequenceNo INTEGER);
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          artist_id_artist INTEGER,
          album_id INTEGER,
          key_id INTEGER,
          image_id INTEGER,
          path TEXT,
          analysisDataFilePath TEXT,
          bpmx100 INTEGER,
          length INTEGER
        );
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO artist (artist_id, name) VALUES (1, 'Artist');
        INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES
          (1, 'Testi', 0, 1),
          (2, 'Testi', 0, 2);
        INSERT INTO content (content_id, title, artist_id_artist, path, bpmx100, length) VALUES
          (11, 'Old A', 1, '/Contents/A.mp3', 12000, 180),
          (12, 'Old B', 1, '/Contents/B.mp3', 12100, 181),
          (13, 'New C', 1, '/Contents/C.mp3', 12200, 182);
        INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES
          (1, 11, 1),
          (1, 12, 2),
          (2, 13, 1);
        "#,
    )
    .unwrap();
    drop(conn);

    std::fs::create_dir_all(tmp.path().join("Contents")).unwrap();
    std::fs::write(tmp.path().join("Contents/A.mp3"), b"a").unwrap();
    std::fs::write(tmp.path().join("Contents/B.mp3"), b"b").unwrap();
    std::fs::write(tmp.path().join("Contents/C.mp3"), b"c").unwrap();

    let mut warnings = Vec::new();
    let conn = open_edb_from_usb_root(tmp.path(), &mut warnings).unwrap();
    let playlists = super::edb_library::read_edb(
        &conn,
        tmp.path(),
        super::edb_library::EdbRead {
            playlists: true,
            resolve_paths: true,
            ..super::edb_library::EdbRead::default()
        },
    )
    .unwrap()
    .playlists;
    let testi = playlists.get("Testi").expect("merged playlist");
    assert_eq!(
        testi.playlist_id, 1,
        "same-name merge should keep the earliest playlist id"
    );
    assert_eq!(
        testi.sort_order, 1,
        "same-name merge should keep the earliest playlist sort order"
    );
    assert_eq!(
        testi.tracks.len(),
        3,
        "same-name export DB playlists should merge"
    );
}

#[test]
fn try_read_playlists_from_edb_keeps_duplicate_tracks_in_one_playlist() {
    let tmp = tempdir().unwrap();
    let vendor_db = tmp.path().join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    std::fs::create_dir_all(&vendor_db).unwrap();

    let db_path = vendor_db.join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE artist (artist_id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE album (album_id INTEGER PRIMARY KEY, artist_id INTEGER, name TEXT);
        CREATE TABLE "key" (key_id INTEGER PRIMARY KEY, scaleName TEXT, seq INTEGER, name TEXT);
        CREATE TABLE image (image_id INTEGER PRIMARY KEY, path TEXT);
        CREATE TABLE playlist (playlist_id INTEGER PRIMARY KEY, name TEXT, attribute INTEGER, sequenceNo INTEGER);
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          artist_id_artist INTEGER,
          album_id INTEGER,
          key_id INTEGER,
          image_id INTEGER,
          path TEXT,
          analysisDataFilePath TEXT,
          bpmx100 INTEGER,
          length INTEGER
        );
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO artist (artist_id, name) VALUES (1, 'Artist');
        INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES
          (1, 'Twice', 0, 1);
        INSERT INTO content (content_id, title, artist_id_artist, path, bpmx100, length) VALUES
          (11, 'Repeat A', 1, '/Contents/A.mp3', 12000, 180),
          (12, 'Other B', 1, '/Contents/B.mp3', 12100, 181);
        INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES
          (1, 11, 1),
          (1, 11, 2),
          (1, 12, 3);
        "#,
    )
    .unwrap();
    drop(conn);

    let mut warnings = Vec::new();
    let conn = open_edb_from_usb_root(tmp.path(), &mut warnings).unwrap();
    let playlists = super::edb_library::read_edb(
        &conn,
        tmp.path(),
        super::edb_library::EdbRead {
            playlists: true,
            resolve_paths: false,
            ..super::edb_library::EdbRead::default()
        },
    )
    .unwrap()
    .playlists;
    let twice = playlists.get("Twice").expect("playlist");
    let ids: Vec<&str> = twice.tracks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec!["11", "11", "12"], "every playlist copy is kept");
}

#[test]
fn usb_tracks_from_edb_defer_artwork_data_url_to_lazy_load() {
    let tmp = std::env::temp_dir().join(format!("__test_usb_artwork_db_{}__", Uuid::now_v7()));
    let rb = tmp.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    std::fs::create_dir_all(&rb).unwrap();

    // Create a fake artwork file on the USB
    let artwork_dir = tmp.join(USB_CONTENTS_DIR).join("artwork");
    std::fs::create_dir_all(&artwork_dir).unwrap();
    let artwork_file = artwork_dir.join("cover.jpg");
    std::fs::write(
        &artwork_file,
        [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x02, 0x00, 0x00, 0xFF, 0xD9],
    )
    .unwrap();

    // Create an eDB with proper schema (JOINed tables)
    let db_path = rb.join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE artist (
          artist_id INTEGER PRIMARY KEY,
          name TEXT
        );
        CREATE TABLE album (
          album_id INTEGER PRIMARY KEY,
          name TEXT
        );
        CREATE TABLE "key" (
          key_id INTEGER PRIMARY KEY,
          name TEXT
        );
        CREATE TABLE image (
          image_id INTEGER PRIMARY KEY,
          path TEXT
        );
        CREATE TABLE content (
          content_id INTEGER PRIMARY KEY,
          title TEXT,
          artist_id_artist INTEGER,
          album_id INTEGER,
          key_id INTEGER,
          image_id INTEGER,
          path TEXT,
          analysisDataFilePath TEXT,
          bpmx100 INTEGER
        );
        CREATE TABLE playlist_content (
          playlist_id INTEGER,
          content_id INTEGER,
          sequenceNo INTEGER
        );
        INSERT INTO artist (artist_id, name) VALUES (1, 'Test Artist');
        INSERT INTO image (image_id, path) VALUES (1, '/Contents/artwork/cover.jpg');
        INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (1, 'ArtTest', 0, 1);
        INSERT INTO content (content_id, title, artist_id_artist, image_id, path, bpmx100)
          VALUES (1, 'Track With Art', 1, 1, '/Contents/track.mp3', 12800);
        INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (1, 1, 1);
        "#,
    )
    .unwrap();
    drop(conn);

    // Use the function that reads tracks from export DB
    let mut warnings = Vec::new();
    let playlists = open_edb_from_usb_root(&tmp, &mut warnings)
        .and_then(|conn| {
            super::edb_library::read_edb(
                &conn,
                &tmp,
                super::edb_library::EdbRead {
                    playlists: true,
                    resolve_paths: true,
                    ..super::edb_library::EdbRead::default()
                },
            )
        })
        .map(|library| library.playlists)
        .filter(|playlists| !playlists.is_empty());
    assert!(
        playlists.is_some(),
        "should read playlists from export db, warnings: {warnings:?}"
    );
    let playlists = playlists.unwrap();

    let track = playlists
        .values()
        .flat_map(|playlist| playlist.tracks.iter())
        .find(|t| t.title == "Track With Art");
    assert!(track.is_some(), "should find the test track");
    let track = track.unwrap();

    assert!(
        track.artwork_path.is_some(),
        "USB track artwork_path should be populated when artwork exists"
    );
    let artwork_path = track.artwork_path.as_ref().unwrap();
    assert!(
        artwork_path.ends_with("/Contents/artwork/cover.jpg"),
        "artwork_path should resolve to USB artwork location: {artwork_path}"
    );
    assert!(
        track.artwork_data_url.is_none(),
        "USB import should defer artwork_data_url loading until inspect/hydration"
    );

    std::fs::remove_dir_all(&tmp).ok();
}
