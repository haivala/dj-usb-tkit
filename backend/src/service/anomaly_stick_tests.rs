//! Sticks rekordbox has written for years: first only a PDB, later both
//! databases, laid out its own way. The app's export never writes these
//! shapes, so each test plants one with the PDB writer and the eDB's own
//! rows, then runs the app's commands on it.

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;
use walkdir::WalkDir;

use crate::commands::BackendCommands;
use crate::models::*;
use crate::pdb_reader::parse_pdb;
use crate::service::export_helpers::{
    ExportManifest, ExportManifestTrack, ExportPlaylistData, write_pdb,
};
use crate::service::usb::vendor_compat::{
    DEFAULT_USB_EDB_KEY, USB_VENDOR_DB_DIR, USB_VENDOR_ROOT_DIR,
};

fn vendor_db_dir(usb_root: &Path) -> PathBuf {
    usb_root.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR)
}

/// Opens an eDB, unlocking it with the SQLCipher key when it is encrypted.
fn open_edb(path: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(path).expect("open eDB");
    let has_schema = conn
        .query_row(
            "SELECT COUNT(1) FROM sqlite_master WHERE type IN ('table','view')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0);
    if has_schema == 0 {
        conn.execute_batch(&format!("PRAGMA key='{DEFAULT_USB_EDB_KEY}';"))
            .expect("apply SQLCipher key");
    }
    conn
}

/// An analysis file with just its header.
fn empty_anlz_file() -> Vec<u8> {
    let mut file = b"PMAI".to_vec();
    file.extend_from_slice(&28u32.to_be_bytes());
    file.extend_from_slice(&28u32.to_be_bytes());
    file.resize(28, 0);
    file
}

/// The library shows exactly `roots` (added if new); the imported libraries
/// are off.
fn show_only(backend: &BackendCommands, roots: Vec<String>, rekordbox_db: bool, mixxx_db: bool) {
    let added = backend.add_source_folders(AddSourceFoldersRequest {
        paths: roots.clone(),
    });
    for folder in added.data.expect("add source folders").sources.folders {
        let enabled = roots.contains(&folder.path);
        if folder.enabled != enabled {
            let switched = backend.set_source_folder_enabled(SetSourceFolderEnabledRequest {
                path: folder.path,
                enabled,
            });
            assert!(switched.ok, "switch source folder: {switched:?}");
        }
    }
    for (library, enabled) in [
        (ExternalLibrary::Rekordbox, rekordbox_db),
        (ExternalLibrary::Mixxx, mixxx_db),
    ] {
        let switched = backend
            .set_external_library_enabled(SetExternalLibraryEnabledRequest { library, enabled });
        assert!(switched.ok, "switch library: {switched:?}");
    }
}

fn write_test_wav(path: &std::path::Path, freq_hz: f32, duration_ms: u32) {
    let sample_rate: u32 = 44_100;
    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let samples = (sample_rate as u64 * duration_ms as u64 / 1000) as usize;
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let data_len = samples * channels as usize * bytes_per_sample;
    let byte_rate = sample_rate * channels as u32 * bytes_per_sample as u32;
    let block_align = channels * bits_per_sample / 8;
    let riff_len = 36 + data_len as u32;

    let mut out = Vec::<u8>::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());

    for i in 0..samples {
        let t = i as f32 / sample_rate as f32;
        let s = (2.0f32 * std::f32::consts::PI * freq_hz * t).sin() * 0.25;
        let v = (s * i16::MAX as f32) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }

    fs::write(path, out).expect("write wav");
}

fn usb_tracks_via_pages(
    backend: &BackendCommands,
    usb_root: &Path,
) -> Vec<crate::models::UsbTrack> {
    let root = usb_root.to_string_lossy().to_string();
    let list = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(root.clone()),
        },
        |_, _, _| {},
    );
    assert!(list.ok, "fetch usb playlists failed: {list:?}");
    let mut out = Vec::new();
    for playlist in list.data.expect("usb playlist data").data.items {
        let page = backend.fetch_usb_playlist_tracks(FetchUsbTracksRequest {
            usb_root: Some(root.clone()),
            id: playlist.id,
            limit: 500,
            ..Default::default()
        });
        assert!(page.ok, "fetch usb playlist tracks failed: {page:?}");
        out.extend(page.data.expect("usb track page").items);
    }
    out
}

fn add_usb_track_to_new_playlist(
    backend: &BackendCommands,
    usb_root: &Path,
    track: &crate::models::UsbTrack,
) -> Option<String> {
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: format!("Added {}", track.title),
        folder_id: None,
    });
    assert!(created.ok, "create playlist failed: {created:?}");
    let root = usb_root.to_string_lossy().to_string();
    let added = backend.add_track_candidates_to_playlist(AddTrackCandidatesToPlaylistRequest {
        playlist_id: created.data.expect("playlist data").data.playlist_id,
        tracks: vec![AddTrackCandidate {
            track_id: Some(track.id.clone()),
            local_track_id: track.local_track_id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            bpm: track.bpm,
            file_path: Some(track.file_path.clone()),
            file_size_bytes: track.file_size_bytes,
            key: track.key.clone(),
            usb_root: Some(root.clone()),
            usb_analysis_path: track.usb_analysis_path.clone(),
            ..Default::default()
        }],
        usb_root: Some(root),
        usb_root_valid: true,
    });
    assert!(added.ok, "add usb track failed: {added:?}");
    added
        .data
        .expect("add data")
        .data
        .resolutions
        .into_iter()
        .next()
        .and_then(|r| r.track_id)
}

#[test]
fn adding_usb_track_clears_stale_local_key_when_usb_key_is_missing() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let init = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(init.ok, "initialize usb failed: {init:?}");

    let usb_file = usb
        .join("Contents")
        .join("Artist")
        .join("usb_key_clear")
        .join("Artist - usb_key_clear.wav");
    fs::create_dir_all(usb_file.parent().expect("usb file parent"))
        .expect("create usb contents parent");
    write_test_wav(&usb_file, 440.0, 1000);

    let stale_local_id = "usb-local-existing".to_string();
    let conn =
        rusqlite::Connection::open(backend.data_dir().join("backend.db")).expect("db connect");
    conn.execute(
        r#"INSERT INTO tracks (
            id, title, artist, album, bpm, tonality, file_path, file_size_bytes,
            artwork_path, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)"#,
        rusqlite::params![
            stale_local_id,
            "usb_key_clear",
            "Artist",
            "usb_key_clear",
            128.0_f64,
            "Am",
            usb_file.to_string_lossy().to_string(),
            std::fs::metadata(&usb_file)
                .ok()
                .and_then(|m| i64::try_from(m.len()).ok()),
            "/tmp/stale-cover.jpg",
            "2026-03-11T00:00:00Z"
        ],
    )
    .expect("seed stale local usb track");
    drop(conn);

    let playlist = ExportPlaylistData {
        id: "usb-playlist".to_string(),
        name: "USB Key Clear".to_string(),
        tracks: Vec::new(),
    };
    let manifest_track = ExportManifestTrack {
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
        id: "manifest-track".to_string(),
        master_db_id: None,
        master_content_id: None,
        content_link: None,
        position: 1,
        track_number: Some(1),
        title: "usb_key_clear".to_string(),
        artist: "Artist".to_string(),
        album: Some("usb_key_clear".to_string()),
        bpm: Some(128.0),
        key: None,
        source_path: usb_file.to_string_lossy().to_string(),
        exported_path: format!(
            "/Contents/Artist/usb_key_clear/{}",
            usb_file.file_name().expect("usb file").to_string_lossy()
        ),
        file_timestamp_at: Some(1_714_521_600),
        file_size_bytes: std::fs::metadata(&usb_file)
            .ok()
            .and_then(|m| i64::try_from(m.len()).ok()),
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
        file_type: Some(1),
        owns_exported_media: true,
        owns_artwork: true,
        owns_waveform: true,
        artwork_path: None,
        waveform_path: Some("/PIONEER/USBANLZ/P001/TEST/ANLZ0000.DAT".to_string()),
        duration_ms: Some(180_000),
    };
    let manifest = ExportManifest {
        generated_at: "1970-01-01T00:00:00Z".to_string(),
        playlist_id: playlist.id.clone(),
        playlist_name: playlist.name.clone(),
        usb_root: usb.to_string_lossy().to_string(),
        options: ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 1,
        skipped_tracks: 0,
        warnings: Vec::new(),
        tracks: vec![manifest_track],
    };
    write_pdb(&usb, &playlist, &manifest, false, None, None).expect("write export pdb");

    let export_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&export_db);
    conn.execute(
        r#"INSERT OR REPLACE INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (1, 'USB Key Clear', 0, 1)"#,
        [],
    )
    .expect("insert playlist");
    conn.execute(
        r#"INSERT OR REPLACE INTO artist (artist_id, name) VALUES (1, 'Artist')"#,
        [],
    )
    .expect("insert artist");
    conn.execute(
        r#"INSERT OR REPLACE INTO content (content_id, title, artist_id_artist, bpmx100, path, analysisDataFilePath, length, key_id)
           VALUES (1, 'Artist - usb_key_clear', 1, 12800, ?1, '/PIONEER/USBANLZ/P001/TEST/ANLZ0000.DAT', 180, NULL)"#,
        rusqlite::params![format!(
            "/Contents/Artist/usb_key_clear/{}",
            usb_file.file_name().expect("usb file").to_string_lossy()
        )],
    )
    .expect("insert content");
    conn.execute(
        r#"INSERT OR REPLACE INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (1, 1, 1)"#,
        [],
    )
    .expect("insert playlist content");
    drop(conn);

    let reload = || {
        backend
            .get_track_detail(GetTrackDetailRequest {
                track_id: stale_local_id.clone(),
            })
            .data
            .expect("materialized local track")
            .track
    };

    // Browsing is read-only: the stale local row is left as it was.
    let usb_tracks = usb_tracks_via_pages(&backend, &usb);
    assert_eq!(
        reload().key.as_deref(),
        Some("Am"),
        "browsing must not write the local row"
    );

    // Adding the USB track to a playlist refreshes the local row from the USB.
    let usb_track = usb_tracks
        .iter()
        .find(|t| t.title.contains("usb_key_clear"))
        .expect("usb track");
    add_usb_track_to_new_playlist(&backend, &usb, usb_track);
    let reloaded = reload();

    assert!(
        reloaded
            .key
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty(),
        "USB materialization should clear stale local key when USB row has no key: {:?}",
        reloaded
    );
    assert!(
        reloaded
            .artwork_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty(),
        "USB materialization should clear stale local artwork when USB row has no artwork: {:?}",
        reloaded
    );
}

#[test]
fn repair_usb_diagnostics_strict_upgrade_rewrites_pdb_from_edb() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let init = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(init.ok, "initialize usb failed: {init:?}");

    let playlist = ExportPlaylistData {
        id: "usb-pl-testi".to_string(),
        name: "Testi".to_string(),
        tracks: Vec::new(),
    };
    let manifest = ExportManifest {
        generated_at: "1970-01-01T00:00:00Z".to_string(),
        playlist_id: "pl-testi".to_string(),
        playlist_name: "Testi".to_string(),
        usb_root: usb.to_string_lossy().to_string(),
        options: ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        },
        exported_tracks: 3,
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
                id: "t-a".to_string(),
                master_db_id: None,
                master_content_id: None,
                content_link: None,
                position: 1,
                track_number: Some(1),
                title: "Track A".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                bpm: Some(128.0),
                key: Some("8A".to_string()),
                source_path: "/tmp/a.mp3".to_string(),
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
                id: "t-b".to_string(),
                master_db_id: None,
                master_content_id: None,
                content_link: None,
                position: 2,
                track_number: Some(2),
                title: "Track B".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                bpm: Some(129.0),
                key: Some("9A".to_string()),
                source_path: "/tmp/b.mp3".to_string(),
                exported_path: "/Contents/Artist/Album/b.mp3".to_string(),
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
                duration_ms: Some(181_000),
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
                id: "t-c".to_string(),
                master_db_id: None,
                master_content_id: None,
                content_link: None,
                position: 3,
                track_number: Some(3),
                title: "Track C".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                bpm: Some(130.0),
                key: Some("10A".to_string()),
                source_path: "/tmp/c.mp3".to_string(),
                exported_path: "/Contents/Artist/Album/c.mp3".to_string(),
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
                duration_ms: Some(182_000),
            },
        ],
    };

    write_pdb(&usb, &playlist, &manifest, true, None, None).expect("write pdb");
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    conn.execute(
        "INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (100, 'Testi', 0, 100)",
        [],
    )
    .expect("insert first testi playlist row");
    conn.execute(
        "INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (101, 'Testi', 0, 101)",
        [],
    )
    .expect("insert second testi playlist row");
    conn.execute(
        "INSERT OR REPLACE INTO artist (artist_id, name) VALUES (7, 'Artist')",
        [],
    )
    .expect("insert artist");
    conn.execute(
        "INSERT OR REPLACE INTO album (album_id, name, artist_id, isComplation) VALUES (9, 'Album', 7, 0)",
        [],
    )
    .expect("insert album");
    conn.execute(
        r#"INSERT OR REPLACE INTO "key" (key_id, name) VALUES (5, '8A')"#,
        [],
    )
    .expect("insert key");
    conn.execute(
        "INSERT OR REPLACE INTO image (image_id, path) VALUES (3, '/PIONEER/Artwork/00001/a00003.jpg')",
        [],
    )
    .expect("insert image");
    conn.execute(
        "INSERT INTO content (content_id, title, path, artist_id_artist, album_id, key_id, image_id, analysisDataFilePath, bpmx100, length, trackNo) VALUES (200, 'Track A', '/Contents/Artist/Album/a.mp3', 7, 9, 5, 3, '/PIONEER/USBANLZ/P001/A0000001/ANLZ0000.DAT', 12800, 180, 1)",
        [],
    )
    .expect("insert content a");
    conn.execute(
        "INSERT INTO content (content_id, title, path, artist_id_artist, album_id, key_id, image_id, analysisDataFilePath, bpmx100, length, trackNo) VALUES (201, 'Track B', '/Contents/Artist/Album/b.mp3', 7, 9, 5, 3, '/PIONEER/USBANLZ/P001/A0000002/ANLZ0000.DAT', 12900, 181, 2)",
        [],
    )
    .expect("insert content b");
    conn.execute(
        "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (100, 200, 1)",
        [],
    )
    .expect("link first row");
    conn.execute(
        "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (101, 201, 1)",
        [],
    )
    .expect("link duplicate row");
    drop(conn);

    let preview_response = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(
        preview_response.ok,
        "repair preview failed: {preview_response:?}"
    );
    let preview = preview_response.data.expect("repair preview");
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|f| f.id == "upgrade_export_data_to_strict_parity"),
        "strict upgrade fix should be proposed as supported"
    );

    let applied_response = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
        },
        |_, _, _| {},
    );
    assert!(
        applied_response.ok,
        "repair apply failed: {applied_response:?}"
    );
    let applied = applied_response.data.expect("repair apply");
    assert!(
        applied
            .data
            .applied_fixes
            .iter()
            .any(|line| line.starts_with("Upgrade Export Data To Strict Parity:")),
        "strict parity upgrade should apply"
    );

    let parity_response = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(
        parity_response.ok,
        "USB check after repair failed: {parity_response:?}"
    );
    let parity = parity_response.data.expect("USB check after repair").data;
    let playlist = parity
        .playlist_details
        .into_iter()
        .find(|detail| detail.name == "Testi")
        .expect("playlist detail");
    // Strict repair preserves existing playlist members and converges linkage
    // without silently dropping PDB-only members. Here eDB had 2 tracks
    // (A, B) and PDB had an extra member (C), so post-repair both sides
    // should include all 3 members.
    assert_eq!(
        playlist.pdb_tracks, 3,
        "strict repair should preserve existing playlist membership"
    );
    assert_eq!(playlist.edb_tracks, 3);
    assert_eq!(playlist.only_in_pdb, 0);
    assert_eq!(playlist.only_in_edb, 0);
}

#[test]
fn repair_usb_diagnostics_strict_upgrade_is_proposed_when_both_sides_are_thin() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let init = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(init.ok, "initialize usb failed: {init:?}");

    let playlist = ExportPlaylistData {
        id: "usb-pl-thin".to_string(),
        name: "Thin Repair".to_string(),
        tracks: Vec::new(),
    };
    let manifest = ExportManifest {
        generated_at: "1970-01-01T00:00:00Z".to_string(),
        playlist_id: "pl-thin".to_string(),
        playlist_name: "Thin Repair".to_string(),
        usb_root: usb.to_string_lossy().to_string(),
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
            id: "t-thin".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: None,
            title: "Thin Track".to_string(),
            artist: "Artist".to_string(),
            album: None,
            bpm: None,
            key: None,
            source_path: "/tmp/thin.mp3".to_string(),
            exported_path: "/Contents/Artist/Thin/thin.mp3".to_string(),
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
            owns_exported_media: false,
            owns_artwork: false,
            owns_waveform: false,
            artwork_path: None,
            waveform_path: None,
            duration_ms: None,
        }],
    };
    write_pdb(&usb, &playlist, &manifest, true, None, None).expect("write thin pdb");

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    conn.execute(
        "INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (1, 'Thin Repair', 0, 1)",
        [],
    )
    .expect("insert playlist");
    conn.execute(
        "INSERT INTO content (content_id, title, path) VALUES (1, 'Thin Track', '/Contents/Artist/Thin/thin.mp3')",
        [],
    )
    .expect("insert thin content");
    conn.execute(
        "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (1, 1, 1)",
        [],
    )
    .expect("insert thin playlist content");
    drop(conn);

    let preview_response = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(
        preview_response.ok,
        "repair preview failed: {preview_response:?}"
    );
    let preview = preview_response.data.expect("repair preview");

    // With collect-merge-write, repair is always proposed when parity fails —
    // even when both sides have thin metadata.  The merge ensures both sides
    // end up with the same data (parity), regardless of richness.
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|fix| fix.id == "upgrade_export_data_to_strict_parity"),
        "strict repair should be proposed even when both sides are thin (merge ensures parity)"
    );
}

#[test]
fn export_to_usb_fingerprint_fallback_reuses_foreign_scheme_track_instead_of_duplicating() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    // Seed a track already on the USB under a path this app's own
    // exported_media_target_path() would never generate — simulating a
    // Rekordbox-managed layout, or an older export run's naming scheme.
    let foreign_relative = "/Contents/Foreign Scheme/Steadfast-1.mp3";
    let foreign_abs = usb.join("Contents/Foreign Scheme/Steadfast-1.mp3");
    fs::create_dir_all(foreign_abs.parent().expect("foreign parent")).expect("create foreign dir");
    let audio_bytes = b"fake-mp3-bytes-for-fingerprint-fallback-regression-test";
    fs::write(&foreign_abs, audio_bytes).expect("write foreign audio");
    let file_size = audio_bytes.len() as i64;

    let playlist = ExportPlaylistData {
        id: "pl-foreign-seed".to_string(),
        name: "Foreign Seed".to_string(),
        tracks: Vec::new(),
    };
    let manifest = ExportManifest {
        generated_at: "1970-01-01T00:00:00Z".to_string(),
        playlist_id: "pl-foreign-seed".to_string(),
        playlist_name: "Foreign Seed".to_string(),
        usb_root: usb.to_string_lossy().to_string(),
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
            id: "t-foreign".to_string(),
            master_db_id: None,
            master_content_id: None,
            content_link: None,
            position: 1,
            track_number: Some(1),
            title: "Steadfast".to_string(),
            artist: "Kuro".to_string(),
            album: Some("TESTO".to_string()),
            bpm: Some(86.0),
            key: Some("8A".to_string()),
            source_path: "/tmp/does-not-matter.mp3".to_string(),
            exported_path: foreign_relative.to_string(),
            file_timestamp_at: None,
            file_size_bytes: Some(file_size),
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
            duration_ms: Some(163_000),
        }],
    };
    write_pdb(&usb, &playlist, &manifest, true, None, None).expect("seed foreign-scheme pdb row");

    let before = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse seeded pdb");
    assert_eq!(before.tracks.len(), 1);
    let seeded_track_id = before.tracks[0].id;

    // Materialize a LOCAL library track with matching size/title/artist but a
    // source file located OUTSIDE the USB, under a path this app's own naming
    // scheme would compute differently from the foreign scheme above.
    let source_dir = root.path().join("library-source");
    fs::create_dir_all(&source_dir).expect("create source dir");
    let source_path = source_dir.join("Steadfast.mp3");
    fs::write(&source_path, audio_bytes).expect("write local source audio");

    show_only(
        &backend,
        vec![source_dir.to_string_lossy().to_string()],
        false,
        false,
    );
    // Adding the folder indexed the file; the test gives the row the tags
    // the fake file lacks.
    let track_id = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            cursor: None,
            ..Default::default()
        })
        .data
        .expect("browse source files")
        .items
        .into_iter()
        .find(|track| Path::new(&track.file_path) == source_path)
        .expect("the added folder's file is indexed")
        .id;

    // Analysis is required for export regardless of include_analysis, so seed a
    // minimal (chunkless) DAT/EXT/2EX bundle and point the local track at it.
    let local_analysis_dir = root.path().join("local-analysis");
    fs::create_dir_all(&local_analysis_dir).expect("create local analysis dir");
    let waveform_dat = local_analysis_dir.join("ANLZ0000.DAT");
    for ext in ["DAT", "EXT", "2EX"] {
        fs::write(waveform_dat.with_extension(ext), empty_anlz_file())
            .expect("write analysis file");
    }

    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.execute(
        r#"
        UPDATE tracks
        SET title = 'Steadfast',
            artist = 'Kuro',
            album = 'TESTO',
            bpm = 86.0,
            duration_ms = 163000,
            waveform_peaks_path = ?1
        WHERE id = ?2
        "#,
        rusqlite::params![waveform_dat.to_string_lossy().to_string(), track_id],
    )
    .expect("seed local track analysis fields");
    drop(conn);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Fingerprint Fallback".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    let added = backend.add_library_selection_to_playlist(AddLibrarySelectionToPlaylistRequest {
        playlist_id: playlist_id.clone(),
        track_ids: vec![track_id],
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");

    let contents_before = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();

    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");

    let contents_after = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    assert_eq!(
        contents_after, contents_before,
        "re-exporting a track already on the USB under a foreign naming scheme must not copy a second audio file"
    );

    let after = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb after export");
    let steadfast_rows: Vec<_> = after
        .tracks
        .iter()
        .filter(|t| t.title == "Steadfast")
        .collect();
    assert_eq!(
        steadfast_rows.len(),
        1,
        "expected exactly one PDB row for the fingerprint-matched track, found: {:?}",
        after
            .tracks
            .iter()
            .map(|t| (t.id, t.track_file_path.as_str()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        steadfast_rows[0].id, seeded_track_id,
        "the existing seeded row's PDB track id must be reused, not replaced by a new one"
    );
    assert_eq!(steadfast_rows[0].track_file_path, foreign_relative);
}
