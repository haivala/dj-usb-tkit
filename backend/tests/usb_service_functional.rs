//! Functional coverage for `service::usb`: root validation, single-track
//! inspection, and history import. These paths don't need the essentia
//! runner (unlike `user_flow_functional.rs`'s end-to-end flow), so they run
//! unconditionally in CI and sandboxed environments alike.

mod common;
mod library_sources;

use common::{copy_audio_fixture, pdb_path, seed_tracks_as_analyzed};

use std::fs;
use std::path::Path;

use backend::commands::BackendCommands;
use backend::error::ErrorCode;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, AddTrackCandidate, AddTrackCandidatesToPlaylistsRequest,
    BrowseSourceFilesRequest, BuildUsbHistoryTracklistRequest, CreatePlaylistRequest,
    DeletePlaylistRequest, ExportToUsbOptions, ExportToUsbRequest, FetchUsbHistoriesRequest,
    FetchUsbPlaylistsRequest, FetchUsbTracksRequest, GetPlaylistTracksRequest,
    GetSelectionDurationRequest, GetTracksMetadataSummaryRequest,
    GetUsbHistoryTracklistOptionsRequest, GetUsbTracksMetadataSummaryRequest, InitializeUsbRequest,
    InspectUsbTrackRequest, SaveTrackMetadataEditsRequest, SaveUsbTrackMetadataEditsRequest,
    ScanLibraryRequest, SelectUsbRequest, SetFrontendSettingRequest, SetUsbDeviceNameRequest,
    SharedValue, TracklistTimeMode, UsbMetadataEditTrack,
};
use backend::pdb::reader::parse_pdb;
use tempfile::tempdir;

/// Scans one fixture track into its own source dir, adds it to a fresh
/// playlist, and exports that playlist to `usb`. Returns the local track id
/// plus its scanned title/artist, for callers that need to cross-check
/// against what ends up on the USB.
fn scan_and_export_single_track(
    backend: &BackendCommands,
    data_dir: &Path,
    media: &Path,
    usb: &Path,
    fixture_relative: &str,
    target_name: &str,
    playlist_name: &str,
) -> (String, String, String) {
    fs::create_dir_all(media).expect("create media dir");
    copy_audio_fixture(media, fixture_relative, target_name);

    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let scanned = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track = scanned
        .iter()
        .find(|t| t.file_path.contains(target_name))
        .unwrap_or_else(|| panic!("expected scanned track for {target_name}"));
    let track_id = track.id.clone();
    let title = track.title.clone();
    let artist = track.artist.clone();
    seed_tracks_as_analyzed(data_dir, std::slice::from_ref(&track_id));

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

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
    assert_eq!(exported.data.expect("export data").data.exported_tracks, 1);

    (track_id, title, artist)
}

/// Scans several fixture tracks into their own source dir, adds them all to
/// one fresh playlist (in the order given), and exports that playlist to
/// `usb` in a single export call. Returns (track_id, title, artist) per
/// track, in the same order as `files`.
fn scan_and_export_tracks(
    backend: &BackendCommands,
    data_dir: &Path,
    media: &Path,
    usb: &Path,
    files: &[(&str, &str)],
    playlist_name: &str,
) -> Vec<(String, String, String)> {
    fs::create_dir_all(media).expect("create media dir");
    for (fixture_relative, target_name) in files {
        copy_audio_fixture(media, fixture_relative, target_name);
    }

    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let scanned = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;

    let mut track_ids = Vec::with_capacity(files.len());
    let mut result = Vec::with_capacity(files.len());
    for (_, target_name) in files {
        let track = scanned
            .iter()
            .find(|t| t.file_path.contains(target_name))
            .unwrap_or_else(|| panic!("expected scanned track for {target_name}"));
        track_ids.push(track.id.clone());
        result.push((track.id.clone(), track.title.clone(), track.artist.clone()));
    }
    seed_tracks_as_analyzed(data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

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
    assert_eq!(
        exported.data.expect("export data").data.exported_tracks,
        files.len()
    );

    result
}

// --- validate_usb_root -------------------------------------------------

#[test]
fn select_usb_saves_the_folder_and_an_empty_path_clears_it() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let missing = root.path().join("no-such-usb");
    let selected = backend.select_usb(SelectUsbRequest {
        path: missing.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.ok, "{selected:?}");
    let saved = |backend: &BackendCommands| {
        backend
            .get_frontend_settings()
            .data
            .expect("settings")
            .values
            .get("ui_usb_root_v1")
            .cloned()
    };
    // Even a folder that isn't a USB is the one the app shows when it starts again.
    assert_eq!(saved(&backend), Some(missing.to_string_lossy().to_string()));
    // The folder is saved by selecting it, never as a plain setting.
    let set_directly = backend.set_frontend_setting(SetFrontendSettingRequest {
        key: "ui_usb_root_v1".to_string(),
        value: Some("/elsewhere".to_string()),
    });
    assert!(!set_directly.ok, "{set_directly:?}");

    // An empty path selects no USB and forgets the folder (saved empty), without a warning.
    let result = backend.select_usb(SelectUsbRequest {
        path: "   ".to_string(),
        device_id: None,
    });
    assert!(result.ok, "{result:?}");
    let data = result.data.expect("select data");
    assert!(!data.data.usb.valid);
    assert_eq!(data.data.usb.normalized_root, None);
    assert_eq!(data.data.usb.status_text, "USB root cleared");
    assert!(data.data.usb.warnings.is_empty());
    assert!(data.data.audio_formats.is_none() && data.data.device_name.is_none());
    assert!(
        data.state
            .playlist_usb_export_status
            .iter()
            .all(|status| !status.usb_selected)
    );
    assert_eq!(saved(&backend), Some(String::new()));
}

#[test]
fn validate_usb_root_reports_missing_path_as_invalid() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let missing = root.path().join("does-not-exist");

    let result = backend.select_usb(SelectUsbRequest {
        path: missing.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(result.ok);
    let data = result.data.expect("validate data").data.usb;
    assert!(!data.valid);
    assert_eq!(data.normalized_root, None);
    assert!(
        data.warnings
            .iter()
            .any(|w| w.code == "usb.import.path-not-found"),
        "expected path-not-found warning, got {:?}",
        data.warnings
    );
}

#[test]
fn validate_usb_root_reports_uninitialized_directory_as_invalid() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create bare usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let result = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(result.ok);
    let data = result.data.expect("validate data").data.usb;
    assert!(
        !data.valid,
        "a bare directory without PIONEER/Contents should be invalid"
    );
    assert!(data.normalized_root.is_some());
    assert!(
        data.warnings
            .iter()
            .any(|w| w.code == "usb.import.missing-vendor-root")
    );
    assert!(
        data.warnings
            .iter()
            .any(|w| w.code == "usb.import.missing-contents")
    );
}

#[test]
fn validate_usb_root_reports_initialized_root_as_valid_with_pdb_and_edb() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let result = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(result.ok);
    let data = result.data.expect("validate data").data.usb;
    assert!(data.valid, "freshly initialized USB root should be valid");
    assert!(
        common::pdb_path(&usb).is_file(),
        "initialize_usb should seed a full-shape PDB"
    );
    assert!(
        common::edb_path(&usb).is_file(),
        "initialize_usb should seed a full-shape eDB"
    );
    assert!(data.has_write_access);
    assert!(
        data.warnings.is_empty(),
        "no warnings expected for a fully initialized root: {:?}",
        data.warnings
    );
}

// --- drive names ----------------------------------------------------------

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create copy dir");
    for entry in fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("dir entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

fn connect_and_get_name(
    backend: &BackendCommands,
    usb: &Path,
) -> backend::models::GetUsbDeviceNameData {
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    selected
        .data
        .expect("select data")
        .data
        .device_name
        .expect("a valid USB's name")
}

#[test]
fn a_copy_of_a_named_drive_needs_its_own_name_once_the_drive_gets_an_export() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let copy = root.path().join("usb_copy");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    fs::create_dir_all(&usb).expect("create usb dir");
    assert!(
        backend
            .initialize_usb(InitializeUsbRequest {
                usb_root: usb.to_string_lossy().to_string(),
            })
            .ok
    );
    connect_and_get_name(&backend, &usb);
    let named = backend.set_usb_device_name(SetUsbDeviceNameRequest {
        usb_root: usb.to_string_lossy().to_string(),
        name: "Club Stick".to_string(),
    });
    assert!(named.ok, "name failed: {named:?}");
    copy_tree(&usb, &copy);

    // An identical copy can't be told apart yet, and sharing is harmless.
    assert_eq!(
        connect_and_get_name(&backend, &copy).name.as_deref(),
        Some("Club Stick")
    );

    scan_and_export_single_track(
        &backend,
        &data_dir,
        &root.path().join("media"),
        &usb,
        "formats/track_format_flac.flac",
        "Drive Artist - Drive Title.flac",
        "Drive Playlist",
    );

    let copy_name = connect_and_get_name(&backend, &copy);
    assert_eq!(
        copy_name.name, None,
        "the copy lacks the export's log record"
    );
    assert_eq!(copy_name.name_taken_by.as_deref(), Some("Club Stick"));
    let renamed = backend.set_usb_device_name(SetUsbDeviceNameRequest {
        usb_root: copy.to_string_lossy().to_string(),
        name: "Booth Stick".to_string(),
    });
    assert!(renamed.ok, "naming the copy failed: {renamed:?}");

    assert_eq!(
        connect_and_get_name(&backend, &usb).name.as_deref(),
        Some("Club Stick")
    );
    assert_eq!(
        connect_and_get_name(&backend, &copy).name.as_deref(),
        Some("Booth Stick")
    );
}

fn drive_json(usb: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(usb.join(".dj-usb-tkit/drive.json")).expect("drive.json"))
        .expect("drive.json parses")
}

/// The Export playlists page's "Last exported" and the status line under the
/// playlist's title, for `playlist`.
fn last_exported(backend: &BackendCommands, playlist: &str) -> (String, String) {
    let rows = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
        .data
        .expect("overview")
        .rows;
    let row = rows
        .iter()
        .find(|row| row.name == playlist)
        .expect("playlist row");
    let statuses = backend
        .list_playlists()
        .data
        .expect("playlists")
        .playlist_usb_export_status;
    let status = statuses
        .iter()
        .find(|status| status.playlist_name == playlist)
        .expect("playlist status");
    (
        row.last_exported_text.clone(),
        status.export_status_text.clone(),
    )
}

#[test]
fn another_computer_sees_when_a_playlist_was_exported() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let media = root.path().join("media");
    fs::create_dir_all(&usb).expect("create usb dir");
    let (home_dir, club_dir) = (root.path().join("home"), root.path().join("club"));
    let home = BackendCommands::new(&home_dir).expect("home backend");
    let club = BackendCommands::new(&club_dir).expect("club backend");
    let usb_root = usb.to_string_lossy().to_string();
    assert!(
        home.initialize_usb(InitializeUsbRequest {
            usb_root: usb_root.clone()
        })
        .ok
    );
    connect_and_get_name(&home, &usb);
    let named = home.set_usb_device_name(SetUsbDeviceNameRequest {
        usb_root,
        name: "Club Stick".to_string(),
    });
    assert!(named.ok, "name failed: {named:?}");
    let export = |backend: &BackendCommands, data_dir: &Path| {
        scan_and_export_single_track(
            backend,
            data_dir,
            &media,
            &usb,
            "formats/track_format_flac.flac",
            "Drive Artist - Drive Title.flac",
            "Drive Playlist",
        );
    };
    export(&home, &home_dir);

    // The other computer has a playlist of that name, never exported there.
    assert!(
        club.create_playlist(CreatePlaylistRequest {
            name: "Drive Playlist".to_string(),
            folder_id: None,
        })
        .ok
    );
    assert_eq!(
        connect_and_get_name(&club, &usb).name.as_deref(),
        Some("Club Stick")
    );
    let (page, line) = last_exported(&club, "Drive Playlist");
    assert!(page.contains("Club Stick"), "{page}");
    assert!(line.contains("Club Stick"), "{line}");
}

/// Both computers export to the stick; each still knows it as the same drive,
/// also once the export log is gone, as 1.0.0 leaves it.
#[test]
fn exports_from_two_computers_keep_the_drives_name_on_both() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let media = root.path().join("media");
    let copy = root.path().join("usb_copy");
    fs::create_dir_all(&usb).expect("create usb dir");
    let (home_dir, club_dir) = (root.path().join("home"), root.path().join("club"));
    let home = BackendCommands::new(&home_dir).expect("home backend");
    let club = BackendCommands::new(&club_dir).expect("club backend");
    let usb_root = usb.to_string_lossy().to_string();
    assert!(
        home.initialize_usb(InitializeUsbRequest {
            usb_root: usb_root.clone()
        })
        .ok
    );
    connect_and_get_name(&home, &usb);
    assert!(
        home.set_usb_device_name(SetUsbDeviceNameRequest {
            usb_root,
            name: "Club Stick".to_string(),
        })
        .ok
    );
    connect_and_get_name(&club, &usb);
    let log = usb.join(".dj-usb-tkit/dj_usb_tkit_export_log.v1.json");
    for (backend, data_dir, playlist) in [
        (&home, &home_dir, "Home Playlist"),
        (&club, &club_dir, "Club Playlist"),
    ] {
        if playlist == "Club Playlist" {
            copy_tree(&usb, &copy);
        }
        scan_and_export_single_track(
            backend,
            data_dir,
            &media,
            &usb,
            "formats/track_format_flac.flac",
            "Drive Artist - Drive Title.flac",
            playlist,
        );
    }
    let marker = drive_json(&usb);
    assert_eq!(marker["installs"].as_array().map(Vec::len), Some(2));
    assert_eq!(marker["playlists"].as_array().map(Vec::len), Some(2));

    let name = |backend: &BackendCommands, usb: &Path| connect_and_get_name(backend, usb).name;
    let club_stick = Some("Club Stick".to_string());
    assert_eq!(name(&home, &usb), club_stick);
    assert_eq!(name(&club, &usb), club_stick);
    fs::remove_file(&log).expect("drop the log");
    assert_eq!(name(&home, &usb), club_stick);
    assert_eq!(name(&club, &usb), club_stick);
    // The copy has the home computer's export, not the club's.
    assert_eq!(name(&home, &copy), club_stick);
    assert_eq!(name(&club, &copy), None);
}

// --- inspect_usb_track ---------------------------------------------------

#[test]
fn inspect_usb_track_finds_track_by_id_with_no_hints() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let (_local_id, title, artist) = scan_and_export_single_track(
        &backend,
        &data_dir,
        &media,
        &usb,
        "formats/track_format_flac.flac",
        "Inspect Artist - Inspect Title.flac",
        "Inspect Playlist",
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let usb_track_id = parsed
        .tracks
        .first()
        .expect("expected exported track in pdb")
        .id;

    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        track_id: usb_track_id.to_string(),
        file_path: None,
        title: None,
        artist: None,
    });
    assert!(inspected.ok, "inspect usb track failed: {inspected:?}");
    let data = inspected.data.expect("inspect data");
    assert_eq!(data.source, "pdb");
    assert_eq!(data.track.title, title);
    assert_eq!(data.track.artist, artist);
    assert!(data.track.usb_media_path.is_some());
    assert!(!data.track.needs_hydration);
}

#[test]
fn inspect_usb_track_matches_via_title_and_artist_hints() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let (_local_id, title, artist) = scan_and_export_single_track(
        &backend,
        &data_dir,
        &media,
        &usb,
        "noart/track_no_art.mp3",
        "Hint Artist - Hint Title.mp3",
        "Hint Playlist",
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let usb_track_id = parsed
        .tracks
        .first()
        .expect("expected exported track in pdb")
        .id;

    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        track_id: usb_track_id.to_string(),
        file_path: Some("Hint Artist - Hint Title.mp3".to_string()),
        title: Some(title),
        artist: Some(artist),
    });
    assert!(
        inspected.ok,
        "inspect usb track with matching hints failed: {inspected:?}"
    );
    let data = inspected.data.expect("inspect data");
    assert_eq!(data.source, "pdb");
}

#[test]
fn inspect_usb_track_falls_back_to_edb_when_title_and_artist_hints_reject_the_pdb_row() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let (_local_id, title, artist) = scan_and_export_single_track(
        &backend,
        &data_dir,
        &media,
        &usb,
        "formats/track_format_flac.flac",
        "Fallback Artist - Fallback Title.flac",
        "Fallback Playlist",
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let usb_track_id = parsed
        .tracks
        .first()
        .expect("expected exported track in pdb")
        .id;

    // Title/artist hints disagree with the PDB row (score <= 0), but no
    // file_path hint is supplied -- the eDB fallback only checks file_hint,
    // so the lookup should still resolve the id via the eDB and return the
    // *real* title/artist rather than failing outright.
    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        track_id: usb_track_id.to_string(),
        file_path: None,
        title: Some("Completely Different Title".to_string()),
        artist: Some("Completely Different Artist".to_string()),
    });
    assert!(
        inspected.ok,
        "expected eDB fallback to resolve despite mismatched PDB hints: {inspected:?}"
    );
    let data = inspected.data.expect("inspect data");
    assert_eq!(data.source, "eDB");
    assert_eq!(data.track.title, title);
    assert_eq!(data.track.artist, artist);
}

#[test]
fn inspect_usb_track_reports_not_found_when_hints_dont_match_pdb_or_edb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media,
        &usb,
        "formats/track_format_flac.flac",
        "Mismatch Artist - Mismatch Title.flac",
        "Mismatch Playlist",
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let usb_track_id = parsed
        .tracks
        .first()
        .expect("expected exported track in pdb")
        .id;

    // The id is real, but every hint disagrees with both the PDB row and the
    // eDB fallback, so the lookup should exhaust both sources and fail
    // rather than return a mismatched track.
    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        track_id: usb_track_id.to_string(),
        file_path: Some("completely/unrelated/path.flac".to_string()),
        title: Some("Completely Unrelated Title".to_string()),
        artist: Some("Completely Unrelated Artist".to_string()),
    });
    assert!(
        !inspected.ok,
        "expected inspect to fail when no hint matches: {inspected:?}"
    );
    let error = inspected.error.expect("inspect error");
    assert!(matches!(error.code, ErrorCode::ValidationError));
    assert!(error.message.contains("not found on the USB"));
}

#[test]
fn inspect_usb_track_rejects_non_numeric_track_id() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        track_id: "not-a-number".to_string(),
        file_path: None,
        title: None,
        artist: None,
    });
    assert!(!inspected.ok, "expected non-numeric trackId to be rejected");
    let error = inspected.error.expect("inspect error");
    assert!(matches!(error.code, ErrorCode::InternalError));
    assert!(error.message.contains("must be a numeric USB track id"));
}

#[test]
fn inspect_usb_track_reports_not_found_for_unknown_id() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        track_id: "999999".to_string(),
        file_path: None,
        title: None,
        artist: None,
    });
    assert!(!inspected.ok, "expected unknown trackId to be rejected");
    let error = inspected.error.expect("inspect error");
    assert!(matches!(error.code, ErrorCode::ValidationError));
    assert!(error.message.contains("not found on the USB"));
}

#[test]
fn inspect_usb_track_resolves_each_exported_format() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let exported = scan_and_export_tracks(
        &backend,
        &data_dir,
        &media,
        &usb,
        &[
            (
                "formats/track_format_flac.flac",
                "Batch Artist A - Song A.flac",
            ),
            ("noart/track_no_art.mp3", "Batch Artist B - Song B.mp3"),
            (
                "formats/track_format_wav.wav",
                "Batch Artist C - Song C.wav",
            ),
        ],
        "Batch Inspect Playlist",
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    for (target_name_hint, (_track_id, title, artist)) in [
        "Batch Artist A - Song A.flac",
        "Batch Artist B - Song B.mp3",
        "Batch Artist C - Song C.wav",
    ]
    .into_iter()
    .zip(exported.iter())
    {
        let pdb_track = parsed
            .tracks
            .iter()
            .find(|t| t.track_file_path.contains(target_name_hint))
            .unwrap_or_else(|| panic!("expected exported pdb row for {target_name_hint}"));
        let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            track_id: pdb_track.id.to_string(),
            file_path: None,
            title: None,
            artist: None,
        });
        assert!(
            inspected.ok,
            "inspect {target_name_hint} failed: {inspected:?}"
        );
        let data = inspected.data.expect("inspect data");
        assert_eq!(data.source, "pdb");
        assert_eq!(&data.track.title, title);
        assert_eq!(&data.track.artist, artist);
    }
}

#[test]
fn fetch_usb_histories_returns_empty_result_when_pdb_is_missing() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create bare usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let histories = backend.fetch_usb_histories_with_progress(
        FetchUsbHistoriesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(histories.ok, "fetch usb histories failed: {histories:?}");
    let data = histories.data.expect("history data");
    assert!(data.items.is_empty());
    assert!(
        data.warnings
            .iter()
            .any(|w| w.code == "usb.histories.pdb-not-found")
    );
}

#[test]
fn validate_usb_root_says_what_a_folder_is_and_what_to_do() {
    let root = tempdir().expect("temp root");
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let validate = |path: &Path| {
        backend
            .select_usb(SelectUsbRequest {
                path: path.to_string_lossy().to_string(),
                device_id: None,
            })
            .data
            .expect("validate data")
            .data
            .usb
    };

    let missing = validate(&root.path().join("no-such-folder"));
    assert!(!missing.can_initialize);
    assert!(
        missing
            .status_text
            .starts_with("USB root invalid: Path does not exist: ")
    );
    assert!(
        missing
            .init_hint_text
            .starts_with("USB folder is not ready for initialization (Path does not exist: ")
    );

    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let empty = validate(&usb);
    assert!(empty.can_initialize);
    assert_eq!(
        empty.status_text,
        "USB selected but not initialized. Click \"Initialize USB Structure\" to continue."
    );
    assert!(
        empty
            .init_hint_text
            .starts_with("USB folder is writable but missing External library structure (")
    );
    assert!(
        empty
            .init_hint_text
            .contains("Missing vendor root directory | Missing contents directory")
    );

    let initialized = backend
        .initialize_usb(InitializeUsbRequest {
            usb_root: usb.to_string_lossy().to_string(),
        })
        .data
        .expect("initialize data");
    assert_eq!(initialized.status_text, "USB initialized");
    fs::remove_file(pdb_path(&usb)).expect("remove PDB");
    let without_pdb = validate(&usb);
    assert!(without_pdb.valid, "a missing database is fine");
    assert!(
        without_pdb.warnings.is_empty(),
        "{:?}",
        without_pdb.warnings
    );
    let ready = validate(&usb);
    assert!(ready.valid && !ready.can_initialize);
    let sent = serde_json::to_value(&ready).expect("serialize");
    assert!(sent.get("hasPdb").is_none() && sent.get("hasVendorRoot").is_none());
    assert_eq!(ready.init_hint_text, "");
    let normalized = ready.normalized_root.clone().expect("root");
    assert_eq!(
        ready.status_text,
        format!("USB root selected: {normalized}. Running diagnostics...")
    );
}

#[test]
fn fetch_usb_histories_marks_a_session_with_no_tracks_as_not_exportable() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    common::append_history_to_pdb(&pdb_path(&usb), 1, &[]);

    let data = backend
        .fetch_usb_histories_with_progress(
            FetchUsbHistoriesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("history data");
    assert_eq!(data.items.len(), 1);
    let history = &data.items[0];
    assert_eq!(history.track_count, 0);
    assert!(!history.can_export_tracklist);
    let sent = serde_json::to_value(history).expect("serialize history");
    assert_eq!(sent["canExportTracklist"], false);
}

#[test]
fn fetch_usb_histories_reads_injected_pdb_history_rows_and_materializes_tracks() {
    let root = tempdir().expect("temp root");
    let media_a = root.path().join("media-a");
    let media_b = root.path().join("media-b");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_a,
        &usb,
        "formats/track_format_flac.flac",
        "History Artist - History Track A.flac",
        "History Source Playlist A",
    );
    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_b,
        &usb,
        "noart/track_no_art.mp3",
        "History Artist - History Track B.mp3",
        "History Source Playlist B",
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let history_track_ids = parsed.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(history_track_ids.len(), 2, "need two exported track ids");
    common::append_history_to_pdb(&pdb_path(&usb), 1, &history_track_ids[..1]);
    common::append_history_to_pdb(&pdb_path(&usb), 2, &history_track_ids);

    let histories = backend.fetch_usb_histories_with_progress(
        FetchUsbHistoriesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(histories.ok, "fetch usb histories failed: {histories:?}");
    let data = histories.data.expect("history data");
    assert_eq!(data.items.len(), 2);
    assert_eq!(data.items.iter().map(|h| h.track_count).sum::<usize>(), 3);
    // Newest first, and the same from the cache.
    let ids = |items: &[backend::models::UsbHistory]| {
        items.iter().map(|h| h.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&data.items), ["usb-h-2", "usb-h-1"]);
    let cached = backend
        .fetch_usb_histories_with_progress(
            FetchUsbHistoriesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("cached history data");
    assert_eq!(ids(&cached.items), ["usb-h-2", "usb-h-1"]);
    assert_eq!(data.summary_text, "2 sessions, 3 tracks");
    assert_eq!(data.status_text, "USB histories loaded: 2");
    let history = &data.items[0];
    assert!(history.can_export_tracklist);
    assert_eq!(history.track_count, 2);
    // The UI reads tracks in pages: the list response doesn't carry them.
    let sent = serde_json::to_value(history).expect("serialize history");
    assert_eq!(sent["trackCount"], 2);
    assert!(sent.get("tracks").is_none());

    let options = backend
        .get_usb_history_tracklist_options(GetUsbHistoryTracklistOptionsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            id: history.id.clone(),
        })
        .data
        .expect("tracklist options");
    assert_eq!(options.start_tracks.len(), 2);
    assert!(options.start_tracks[1].starts_with("2. "));
    // A start past the end clamps to the last track.
    let tracklist = backend
        .build_usb_history_tracklist(BuildUsbHistoryTracklistRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            id: history.id.clone(),
            start_index: 99,
            time_mode: TracklistTimeMode::Before,
        })
        .data
        .expect("tracklist");
    assert_eq!(
        tracklist.suggested_file_name,
        format!("{}.txt", history.name)
    );
    // The one track, then a blank line, the total and the app's line.
    let lines: Vec<&str> = tracklist.contents.lines().collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert!(lines[0].starts_with("0:00 "), "{lines:?}");
    assert_eq!(lines[1], "");
    assert!(lines[2].starts_with("1 track, "), "{lines:?}");
    assert_eq!(lines[3], "Made with DJ USB Tkit");
    assert_eq!(
        tracklist.exported_text,
        format!("Tracklist exported: {}", history.name)
    );
    assert_eq!(tracklist.cancelled_text, "Tracklist export cancelled");
    let unknown = backend.build_usb_history_tracklist(BuildUsbHistoryTracklistRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        id: "usb-h-missing".to_string(),
        start_index: 0,
        time_mode: TracklistTimeMode::Off,
    });
    assert!(!unknown.ok);
    assert_eq!(
        history.tracks.len(),
        2,
        "expected both tracks in history order"
    );

    // Materialization moved to the paginated page fetch.
    let page = backend.fetch_usb_history_tracks(FetchUsbTracksRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        id: history.id.clone(),
        limit: 150,
        ..Default::default()
    });
    assert!(page.ok, "fetch usb history tracks failed: {page:?}");
    let page_items = page.data.expect("history track page").items;
    assert_eq!(page_items.len(), 2, "expected both tracks in the page");
    assert!(
        page_items.iter().all(|t| t.local_track_id.is_some()),
        "history tracks should be materialized into the local library: {page_items:?}"
    );
}

#[test]
fn usb_history_occurrences_keep_distinct_ids_for_selection_and_adding() {
    let root = tempdir().expect("temp root");
    let media_a = root.path().join("media-a");
    let media_b = root.path().join("media-b");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_a,
        &usb,
        "formats/track_format_flac.flac",
        "History Artist - History Track A.flac",
        "History Occurrence Source A",
    );
    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_b,
        &usb,
        "noart/track_no_art.mp3",
        "History Artist - History Track B.mp3",
        "History Occurrence Source B",
    );
    // A third USB track absent from every app playlist after export: history
    // must still resolve it from the USB catalog.
    let media_c = root.path().join("media-c");
    let (_, title_c, artist_c) = scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_c,
        &usb,
        "formats/track_format_wav.wav",
        "History Artist - History Track C.wav",
        "History Occurrence Source C",
    );
    let playlists = backend.list_playlists().data.expect("playlists");
    let source_c = playlists
        .playlists
        .iter()
        .find(|p| p.name == "History Occurrence Source C")
        .expect("source C playlist");
    let deleted = backend.delete_playlist(DeletePlaylistRequest {
        playlist_id: source_c.id.clone(),
    });
    assert!(deleted.ok, "delete source C playlist failed: {deleted:?}");

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let pdb_track_count = parsed.tracks.len();
    let track_id = |name: &str| {
        parsed
            .tracks
            .iter()
            .find(|t| t.track_file_path.contains(name))
            .expect("track in PDB")
            .id
    };
    let track_a = track_id("History Track A");
    let track_b = track_id("History Track B");
    let track_c = track_id("History Track C");
    // A,B,A in session 1; the foreign track C alone in session 2.
    common::append_history_to_pdb(&pdb_path(&usb), 1, &[track_a, track_b, track_a]);
    common::append_history_to_pdb(&pdb_path(&usb), 2, &[track_c]);

    let usb_root = Some(usb.to_string_lossy().to_string());
    let histories = backend
        .fetch_usb_histories_with_progress(
            FetchUsbHistoriesRequest {
                usb_root: usb_root.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("history data");
    let session1 = histories
        .items
        .iter()
        .find(|h| h.id == "usb-h-1")
        .expect("session 1");
    let session2 = histories
        .items
        .iter()
        .find(|h| h.id == "usb-h-2")
        .expect("session 2");
    let expected_track_ids = [
        track_a.to_string(),
        track_b.to_string(),
        track_a.to_string(),
    ];
    assert_eq!(
        session1
            .tracks
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        expected_track_ids
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    let entry_ids = session1
        .tracks
        .iter()
        .map(|t| t.entry_id.clone().expect("history entry id"))
        .collect::<Vec<_>>();
    assert_eq!(entry_ids.len(), 3);
    assert_eq!(
        entry_ids,
        [
            "usb-history-entry:1:1:1",
            "usb-history-entry:1:2:1",
            "usb-history-entry:1:3:1",
        ]
    );
    assert_ne!(
        entry_ids[0], entry_ids[2],
        "repeated history events need separate ids"
    );
    assert_eq!(
        session2.tracks[0].entry_id.as_deref(),
        Some("usb-history-entry:2:1:1")
    );
    assert_ne!(session2.tracks[0].entry_id.as_ref(), Some(&entry_ids[0]));
    assert_eq!(session2.tracks[0].title, title_c);
    assert_eq!(session2.tracks[0].artist, artist_c);
    assert!(
        session2.tracks[0].local_track_id.is_none(),
        "history resolution must not invent a local library copy"
    );
    assert_eq!(
        parse_pdb(&pdb_path(&usb))
            .expect("reparse exported pdb")
            .tracks
            .len(),
        pdb_track_count,
        "history resolution must not invent a USB track copy"
    );

    // Displayed rows and page boundaries reuse the cached identities.
    let page = backend
        .fetch_usb_history_tracks(FetchUsbTracksRequest {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
            limit: 150,
            ..Default::default()
        })
        .data
        .expect("history page");
    assert_eq!(
        page.items
            .iter()
            .map(|t| t.entry_id.as_deref())
            .collect::<Vec<_>>(),
        entry_ids
            .iter()
            .map(|id| Some(id.as_str()))
            .collect::<Vec<_>>()
    );
    let middle = backend
        .fetch_usb_history_tracks(FetchUsbTracksRequest {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
            offset: Some(1),
            limit: 1,
            ..Default::default()
        })
        .data
        .expect("middle page");
    assert_eq!(middle.items.len(), 1);
    assert_eq!(
        middle.items[0].entry_id.as_deref(),
        Some(entry_ids[1].as_str())
    );
    let filtered = backend
        .fetch_usb_history_tracks(FetchUsbTracksRequest {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
            query: "History Track A".to_string(),
            limit: 150,
            ..Default::default()
        })
        .data
        .expect("filtered page");
    assert_eq!(
        filtered
            .items
            .iter()
            .map(|t| t.entry_id.as_deref())
            .collect::<Vec<_>>(),
        [Some(entry_ids[0].as_str()), Some(entry_ids[2].as_str())]
    );

    let duration_a = page.items[0].duration_ms.expect("track A duration");
    let one = backend
        .get_selection_duration(GetSelectionDurationRequest::UsbHistory {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
            track_ids: vec![entry_ids[0].clone()],
        })
        .data
        .expect("one selected");
    assert_eq!(one.track_count, 1);
    assert_eq!(one.total_duration_ms, duration_a);
    let both = backend
        .get_selection_duration(GetSelectionDurationRequest::UsbHistory {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
            track_ids: vec![entry_ids[0].clone(), entry_ids[2].clone()],
        })
        .data
        .expect("both selected");
    assert_eq!(both.track_count, 2);
    assert_eq!(both.total_duration_ms, duration_a * 2);

    // Tracklist start-index/text order is unchanged.
    let options = backend
        .get_usb_history_tracklist_options(GetUsbHistoryTracklistOptionsRequest {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
        })
        .data
        .expect("tracklist options");
    assert_eq!(options.start_tracks.len(), 3);
    let expected_labels = page
        .items
        .iter()
        .enumerate()
        .map(|(index, t)| format!("{}. {} - {}", index + 1, t.artist, t.title))
        .collect::<Vec<_>>();
    assert_eq!(options.start_tracks, expected_labels);
    let tracklist = backend
        .build_usb_history_tracklist(BuildUsbHistoryTracklistRequest {
            usb_root: usb_root.clone(),
            id: "usb-h-1".to_string(),
            start_index: 1,
            time_mode: TracklistTimeMode::Off,
        })
        .data
        .expect("tracklist from second track");
    assert_eq!(
        tracklist.contents,
        format!(
            "{} - {}\n{} - {}\n\n2 tracks, 6:00\nMade with DJ USB Tkit",
            page.items[1].artist, page.items[1].title, page.items[2].artist, page.items[2].title
        )
    );
    let foreign_options = backend
        .get_usb_history_tracklist_options(GetUsbHistoryTracklistOptionsRequest {
            usb_root: usb_root.clone(),
            id: "usb-h-2".to_string(),
        })
        .data
        .expect("foreign tracklist options");
    assert_eq!(
        foreign_options.start_tracks,
        [format!("1. {artist_c} - {title_c}")]
    );

    // Adding both selected occurrences from the history page adds both rows.
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "History Occurrence Target".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    let candidates = page
        .items
        .iter()
        .filter(|t| {
            t.entry_id.as_deref() == Some(entry_ids[0].as_str())
                || t.entry_id.as_deref() == Some(entry_ids[2].as_str())
        })
        .map(|t| AddTrackCandidate {
            track_id: Some(t.id.clone()),
            local_track_id: t.local_track_id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            file_path: Some(t.file_path.clone()),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    assert_eq!(candidates.len(), 2);
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: candidates,
        usb_root: usb_root.clone(),
        usb_root_valid: true,
    });
    assert!(added.ok, "add history occurrences failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 2);
    let playlist_tracks = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            limit: 150,
            ..Default::default()
        })
        .data
        .expect("playlist tracks")
        .items;
    assert_eq!(playlist_tracks.len(), 2);
    assert!(playlist_tracks.iter().all(|t| t.entry_id.is_some()));
    assert_ne!(playlist_tracks[0].entry_id, playlist_tracks[1].entry_id);
}

#[test]
fn fetch_usb_histories_lists_sessions_from_both_databases() {
    let root = tempdir().expect("temp root");
    let media_a = root.path().join("media-a");
    let media_b = root.path().join("media-b");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_a,
        &usb,
        "formats/track_format_flac.flac",
        "History Artist - History Track A.flac",
        "History Source Playlist A",
    );
    scan_and_export_single_track(
        &backend,
        &data_dir,
        &media_b,
        &usb,
        "noart/track_no_art.mp3",
        "History Artist - History Track B.mp3",
        "History Source Playlist B",
    );

    // Session 1 in both databases, session 2 only in the eDB, each naming a
    // track by its own database's ID.
    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let track_a = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path.contains("Track A"))
        .expect("track A in PDB")
        .id;
    common::append_history_to_pdb(&pdb_path(&usb), 1, &[track_a]);
    let edb = common::open_edb(&common::vendor_db_dir(&usb).join("exportLibrary.db"));
    let content_id = |name: &str| -> i64 {
        edb.query_row(
            "SELECT content_id FROM content WHERE path LIKE ?1",
            [format!("%{name}%")],
            |row| row.get(0),
        )
        .expect("track in eDB")
    };
    let (edb_track_a, edb_track_b) = (content_id("Track A"), content_id("Track B"));
    edb.execute_batch(&format!(
        "INSERT INTO history (history_id, sequenceNo, name, attribute, history_id_parent) \
         VALUES (1, 0, 'HISTORY 1', 0, 0), (2, 0, 'HISTORY 002', 0, 0); \
         INSERT INTO history_content (history_id, content_id, sequenceNo) \
         VALUES (1, {edb_track_a}, 1), (2, {edb_track_b}, 1);"
    ))
    .expect("add eDB history");
    drop(edb);

    let data = backend
        .fetch_usb_histories_with_progress(
            FetchUsbHistoriesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("history data");
    let listed = data
        .items
        .iter()
        .map(|h| {
            let titles = h.tracks.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
            (h.id.as_str(), h.heading_text.as_str(), titles)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        [
            (
                "usb-h-2",
                "HISTORY 002 (eDB)",
                vec!["Fixture No Art".to_string()]
            ),
            (
                "usb-h-1",
                "HISTORY 1 (Both DBs)",
                vec!["History Track A".to_string()]
            ),
        ]
    );
}

// --- group edits (the selection bar's Edit) --------------------------------

/// Several USB tracks get one genre / release date / rating edit: one new genre row
/// in the PDB shared by all of them, the eDB rows and the library copies
/// follow, and a track left out keeps what it had. The summary reports what
/// a selection shares, or that it's mixed.
#[test]
fn usb_group_edit_writes_every_selected_track_and_summary_reports_mixed_values() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    let exported = scan_and_export_tracks(
        &backend,
        &data_dir,
        &media,
        &usb,
        &[
            ("formats/track_format_flac.flac", "Group Artist - One.flac"),
            ("noart/track_no_art.mp3", "Group Artist - Two.mp3"),
            ("formats/track_format_wav.wav", "Group Artist - Three.wav"),
        ],
        "Group Edit Playlist",
    );
    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    let media_path = |hint: &str| {
        parsed
            .tracks
            .iter()
            .find(|t| t.track_file_path.contains(hint))
            .unwrap_or_else(|| panic!("pdb row for {hint}"))
            .track_file_path
            .clone()
    };
    let (one, two, three) = (media_path("One"), media_path("Two"), media_path("Three"));
    let usb_root = usb.to_string_lossy().to_string();
    let summary = |paths: &[&String]| {
        backend
            .get_usb_tracks_metadata_summary(GetUsbTracksMetadataSummaryRequest {
                usb_root: usb_root.clone(),
                usb_media_paths_raw: paths.iter().map(|p| (*p).clone()).collect(),
            })
            .data
            .expect("summary")
    };

    let saved = backend.save_usb_track_metadata_edits_with_progress(
        SaveUsbTrackMetadataEditsRequest {
            usb_root: usb_root.clone(),
            // What the app sends for each row: its path plus the row's
            // library hints.
            tracks: [&one, &two]
                .into_iter()
                .zip(&exported)
                .map(|(path, (local_id, title, artist))| UsbMetadataEditTrack {
                    usb_media_path_raw: path.clone(),
                    local_track_id: Some(local_id.clone()),
                    title: Some(title.clone()),
                    artist: Some(artist.clone()),
                    album: None,
                })
                .collect(),
            genre: Some("Acid Polka".to_string()),
            rating: Some(3),
            color_id: Some(7),
            release_date: Some("2003-06-21".to_string()),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "group save failed: {saved:?}");
    let saved = saved.data.expect("save data");
    assert_eq!(saved.status_text, "Saved track details for 2 tracks to USB");
    let items = saved.items;
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| item.local_track_id.is_some()));

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb after save");
    let acid_ids: Vec<u32> = parsed
        .genres
        .iter()
        .filter(|(_, name)| name.as_str() == "Acid Polka")
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(acid_ids.len(), 1, "one genre row for the whole edit");
    for path in [&one, &two] {
        let row = parsed
            .tracks
            .iter()
            .find(|t| &t.track_file_path == path)
            .expect("row");
        assert_eq!(
            (
                row.genre_id,
                row.rating,
                row.color_id,
                row.release_year,
                row.release_date.as_deref()
            ),
            (acid_ids[0], 3, 7, Some(2003), Some("2003-06-21"))
        );
    }
    let untouched = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == three)
        .expect("row");
    assert_ne!(untouched.genre_id, acid_ids[0]);
    assert_ne!(untouched.release_year, Some(2003));

    let shared = summary(&[&one, &two]);
    assert_eq!(shared.count, 2);
    assert_eq!(
        shared.genre,
        SharedValue {
            value: Some("Acid Polka".to_string()),
            mixed: false
        }
    );
    assert_eq!(shared.release_date.value.as_deref(), Some("2003-06-21"));
    assert_eq!(
        (shared.rating.value, shared.color_id.value),
        (Some(3), Some(7))
    );
    assert!(shared.genre_options.iter().any(|g| g == "Acid Polka"));
    let mixed = summary(&[&one, &two, &three]);
    assert!(mixed.genre.mixed && mixed.release_date.mixed && mixed.rating.mixed);
    assert!(mixed.color_id.mixed);
    assert_eq!(mixed.genre.value, None);

    // The library copies got the edit too.
    let library = backend
        .get_tracks_metadata_summary(GetTracksMetadataSummaryRequest {
            track_ids: exported
                .iter()
                .take(2)
                .map(|(id, _, _)| id.clone())
                .collect(),
        })
        .data
        .expect("library summary");
    assert_eq!(library.genre.value.as_deref(), Some("Acid Polka"));
    assert_eq!(library.release_date.value.as_deref(), Some("2003-06-21"));
}

/// A library group edit changes only the fields it names, on every track;
/// the summary shows a shared value or mixed.
#[test]
fn library_group_edit_changes_only_named_fields_on_every_track() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for name in ["Artist - A.mp3", "Artist - B.mp3", "Artist - C.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write track");
    }
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let roots = vec![media.to_string_lossy().to_string()];
    assert!(
        backend
            .scan_library(ScanLibraryRequest {
                source_roots: roots.clone(),
                incremental: false
            })
            .ok
    );
    library_sources::show_only(&backend, roots, false, false);
    let ids: Vec<String> = backend
        .browse_source_files(BrowseSourceFilesRequest {
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("library")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(ids.len(), 3);
    let save = |track_ids: &[String], req: SaveTrackMetadataEditsRequest| {
        let saved = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
            track_ids: track_ids.to_vec(),
            ..req
        });
        assert!(saved.ok, "save failed: {saved:?}");
        saved.data.expect("save data").items
    };
    let summary = || {
        backend
            .get_tracks_metadata_summary(GetTracksMetadataSummaryRequest {
                track_ids: ids.clone(),
            })
            .data
            .expect("summary")
    };

    save(
        &ids[..1],
        SaveTrackMetadataEditsRequest {
            rating: Some(5),
            release_date: Some("1999-12-31".to_string()),
            ..Default::default()
        },
    );
    let before = summary();
    assert!(before.rating.mixed && before.release_date.mixed);
    assert_eq!(
        before.genre,
        SharedValue {
            value: None,
            mixed: false
        }
    );

    // Genre only: the first track keeps its rating and release date.
    let items = save(
        &ids,
        SaveTrackMetadataEditsRequest {
            genre: Some("Gabber Waltz".to_string()),
            ..Default::default()
        },
    );
    assert_eq!(items.len(), 3);
    assert_eq!(
        (items[0].rating, items[0].release_date.as_deref()),
        (5, Some("1999-12-31"))
    );
    let after = summary();
    assert_eq!(after.genre.value.as_deref(), Some("Gabber Waltz"));
    assert!(after.rating.mixed && after.release_date.mixed);
}

#[test]
fn usb_playlist_rows_carry_the_exported_release_year() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    scan_and_export_tracks(
        &backend,
        &data_dir,
        &media,
        &usb,
        &[("noart/track_no_art.mp3", "Year Artist - One.mp3")],
        "Year Playlist",
    );
    // Export always dates a track (here from the file), so the PDB has a year.
    let pdb_year = parse_pdb(&pdb_path(&usb)).expect("parse pdb").tracks[0]
        .release_year
        .map(u32::from);
    assert!(pdb_year.is_some());

    // The playlist's rows come from the eDB, which carries the same year.
    let usb_root = Some(usb.to_string_lossy().to_string());
    let playlist = backend
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: usb_root.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb playlists")
        .data
        .items
        .remove(0);
    assert_eq!(playlist.source, "eDB");
    assert_eq!(playlist.tracks[0].year, pdb_year);
    let page = backend
        .fetch_usb_playlist_tracks(FetchUsbTracksRequest {
            usb_root,
            id: playlist.id,
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("usb playlist page");
    assert_eq!(page.items[0].year, pdb_year);
    assert_eq!(
        page.list_summary_text,
        backend::utils::track_list_summary(page.list_track_count, page.list_size_bytes),
    );
}
