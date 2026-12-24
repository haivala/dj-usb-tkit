mod common;
mod library_sources;

use common::vendor_db_dir;

use std::collections::{HashMap, HashSet};
use std::fs;

use backend::commands::BackendCommands;
use backend::error::ErrorCode;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, AddSourceFoldersRequest, BrowseSourceFilesRequest,
    CreatePlaylistRequest, DeleteUsbBackupRequest, ExportToUsbRequest, FetchUsbHistoriesRequest,
    FetchUsbPlaylistsRequest, GetPlaylistTracksRequest, GetTrackDetailRequest,
    InitializeUsbRequest, ListUsbBackupsRequest, MoveUsbPlaylistRequest, PlayResolvedTrackRequest,
    PruneUsbDeviceRequest, RemoveTracksFromPlaylistRequest, RemoveUsbPlaylistRequest,
    RenamePlaylistRequest, ReorderPlaylistTracksRequest, ResolveTrackIdentityRequest,
    RestoreUsbBackupRequest, RunUsbDiagnosticsRequest, SaveTrackAnalysisEditsRequest,
    ScanLibraryRequest, ScanRekordboxDbRequest, SelectUsbRequest, SetPlaybackMetronomeRequest,
    SetUsbDeviceNameRequest, TrackCueInput, UsbOrderEditRequest,
};
use tempfile::tempdir;

#[test]
fn browse_source_files_offset_pages_cover_the_list_once() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");

    for name in [
        "Artist - 01.mp3",
        "Artist - 02.mp3",
        "Artist - 03.mp3",
        "Artist - 04.mp3",
        "Artist - 05.mp3",
    ] {
        fs::write(media.join(name), name.as_bytes()).expect("write fixture track");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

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
    let page1 = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 2,
        ..Default::default()
    });
    assert!(page1.ok, "page1 failed: {page1:?}");
    let page1_data = page1.data.expect("page1 data");
    assert_eq!(page1_data.total, 5);
    assert_eq!(page1_data.items.len(), 2);

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let page2 = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 2,
        offset: Some(2),
        ..Default::default()
    });
    assert!(page2.ok, "page2 failed: {page2:?}");
    let page2_data = page2.data.expect("page2 data");
    assert_eq!(page2_data.total, 5);
    assert_eq!(page2_data.items.len(), 2);

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let page3 = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 2,
        offset: Some(4),
        ..Default::default()
    });
    assert!(page3.ok, "page3 failed: {page3:?}");
    let page3_data = page3.data.expect("page3 data");
    assert_eq!(page3_data.total, 5);
    assert_eq!(page3_data.items.len(), 1);

    let mut seen = HashSet::new();
    for item in page1_data
        .items
        .iter()
        .chain(page2_data.items.iter())
        .chain(page3_data.items.iter())
    {
        assert!(
            seen.insert(item.id.clone()),
            "duplicate track id across pages: {}",
            item.id
        );
    }
    assert_eq!(seen.len(), 5, "expected all tracks across 3 pages");
}

#[test]
fn command_surface_covers_usb_name_backup_identity_refresh_and_preflight_wrappers() {
    let root = tempdir().expect("temp root");
    let usb_root = root.path().join("usb");
    fs::create_dir_all(&usb_root).expect("create usb root");
    let usb_root_string = usb_root.to_string_lossy().to_string();
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");

    let identity = backend.resolve_track_identity(ResolveTrackIdentityRequest::default());
    assert!(identity.ok, "identity wrapper failed: {identity:?}");
    let identity = identity.data.expect("identity data");
    assert_eq!(identity.track_id, None);
    assert_eq!(identity.resolved_by, backend::models::ResolvedBy::NoMatch);
    assert!(!identity.materialized);

    let listed = backend.list_playlists();
    assert!(listed.ok, "list wrapper failed: {listed:?}");
    let listed = listed.data.expect("list data");
    assert_eq!(
        listed.playlist_usb_export_status.len(),
        listed.playlists.len()
    );

    let selected = backend.select_usb(SelectUsbRequest {
        path: usb_root_string.clone(),
        device_id: None,
    });
    assert!(selected.ok, "select wrapper failed: {selected:?}");
    let selected = selected.data.expect("select data");
    assert!(
        selected
            .data
            .device_name
            .is_none_or(|device_name| device_name.name.is_none())
    );

    let set_empty_name = backend.set_usb_device_name(SetUsbDeviceNameRequest {
        usb_root: usb_root_string.clone(),
        name: "   ".to_string(),
    });
    assert!(
        !set_empty_name.ok,
        "empty USB name should be rejected: {set_empty_name:?}"
    );

    let backups = backend.list_usb_backups(ListUsbBackupsRequest {
        usb_root: usb_root_string.clone(),
    });
    assert!(backups.ok, "list backups wrapper failed: {backups:?}");
    assert!(backups.data.expect("backup data").items.is_empty());

    let restore = backend.restore_usb_backup(RestoreUsbBackupRequest {
        usb_root: usb_root_string.clone(),
        timestamp: "2020-01-01_00-00-00".to_string(),
    });
    assert!(
        !restore.ok,
        "missing restore snapshot should fail: {restore:?}"
    );

    let delete = backend.delete_usb_backup(DeleteUsbBackupRequest {
        usb_root: usb_root_string,
        timestamp: "2020-01-01_00-00-00".to_string(),
    });
    assert!(
        !delete.ok,
        "missing delete snapshot should fail: {delete:?}"
    );
}

#[test]
fn playlist_order_remains_stable_after_remove_and_readd() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");

    for name in ["Artist - A.mp3", "Artist - B.mp3", "Artist - C.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write fixture track");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");

    let mut id_by_title = HashMap::new();
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    for track in backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
    {
        id_by_title.insert(track.title.clone(), track.id);
    }

    let track_a = id_by_title.get("A").expect("track A id").clone();
    let track_b = id_by_title.get("B").expect("track B id").clone();
    let track_c = id_by_title.get("C").expect("track C id").clone();

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Ordering Test".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let add_initial =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            track_ids: vec![track_a.clone(), track_b.clone(), track_c.clone()],
            ..Default::default()
        });
    assert!(add_initial.ok, "initial add failed: {add_initial:?}");
    assert_eq!(
        add_initial.data.expect("add data").data.status_text,
        "Added 3 tracks to Ordering Test"
    );

    let remove_middle = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_id.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![track_b.clone()],
    });
    assert!(remove_middle.ok, "remove failed: {remove_middle:?}");
    let removed = remove_middle.data.expect("remove data");
    assert_eq!(removed.data.removed, 1);
    assert_eq!(
        removed.data.status_text,
        "Removed 1 track from Ordering Test"
    );

    let after_remove = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.clone(),
            ..Default::default()
        })
        .data
        .expect("after remove data");
    // None of them is analyzed: the button offers both.
    assert_eq!(
        after_remove.analyze_missing_label,
        "Analyze Missing Tracks (2)"
    );
    let after_remove_titles = after_remove
        .items
        .into_iter()
        .map(|t| t.title)
        .collect::<Vec<_>>();
    assert_eq!(after_remove_titles, vec!["A".to_string(), "C".to_string()]);

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let readd = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track_b],
        ..Default::default()
    });
    assert!(readd.ok, "re-add failed: {readd:?}");
    assert_eq!(readd.data.expect("re-add data").data.added, 1);

    let final_titles = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            ..Default::default()
        })
        .data
        .expect("final tracks data")
        .items
        .into_iter()
        .map(|t| t.title)
        .collect::<Vec<_>>();
    assert_eq!(
        final_titles,
        vec!["A".to_string(), "C".to_string(), "B".to_string()]
    );
}

#[test]
fn reorder_playlist_tracks_persists_a_custom_order() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");

    for name in ["Artist - A.mp3", "Artist - B.mp3", "Artist - C.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write fixture track");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");

    let mut id_by_title = HashMap::new();
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    for track in backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
    {
        id_by_title.insert(track.title.clone(), track.id);
    }

    let track_a = id_by_title.get("A").expect("track A id").clone();
    let track_b = id_by_title.get("B").expect("track B id").clone();
    let track_c = id_by_title.get("C").expect("track C id").clone();

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Reorder Test".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let add_initial =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            track_ids: vec![track_a.clone(), track_b.clone(), track_c.clone()],
            ..Default::default()
        });
    assert!(add_initial.ok, "initial add failed: {add_initial:?}");

    let reorder = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
        playlist_id: playlist_id.clone(),
        move_entry_id: None,
        before_entry_id: None,
        move_track_id: Some(track_c.clone()),
        before_track_id: Some(track_a.clone()),
        ..Default::default()
    });
    assert!(reorder.ok, "reorder failed: {reorder:?}");
    assert_eq!(reorder.data.expect("reorder data").data.reordered, 3);

    let reordered_titles = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            ..Default::default()
        })
        .data
        .expect("reordered tracks data")
        .items
        .into_iter()
        .map(|t| t.title)
        .collect::<Vec<_>>();
    assert_eq!(
        reordered_titles,
        vec!["C".to_string(), "A".to_string(), "B".to_string()]
    );
}

#[test]
fn scan_library_reports_validation_for_empty_roots_and_tolerates_missing_root() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    // No roots given: the backend scans the switched-on source folders, and
    // says when there are none to scan.
    let scan_switched_on = || {
        backend
            .scan_library(ScanLibraryRequest {
                source_roots: Vec::new(),
                incremental: false,
            })
            .error
            .expect("validation error payload")
            .message
    };
    assert_eq!(scan_switched_on(), "Add a source folder before scanning");
    let music = root.path().join("music").to_string_lossy().to_string();
    library_sources::show_only(&backend, vec![music.clone()], false, false);
    library_sources::show_only(&backend, Vec::new(), false, false);
    assert_eq!(
        scan_switched_on(),
        "Switch on at least one source folder before scanning"
    );
    // Only an imported library switched on: nothing to scan, not an error,
    // so Analyze Library goes on to analyze the library's tracks.
    for (rekordbox, mixxx) in [(true, false), (false, true)] {
        library_sources::show_only(&backend, Vec::new(), rekordbox, mixxx);
        let scan = backend.scan_library(ScanLibraryRequest {
            source_roots: Vec::new(),
            incremental: false,
        });
        assert!(scan.ok, "library-only scan should not fail: {scan:?}");
        assert_eq!(scan.data.expect("library-only scan data").indexed, 0);
    }

    let missing_root = root.path().join("does-not-exist");
    let missing = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![missing_root.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(missing.ok, "missing root should not fail: {missing:?}");
    let missing_data = missing.data.expect("missing root scan data");
    assert_eq!(missing_data.indexed, 0);
    assert_eq!(missing_data.updated, 0);
    assert_eq!(missing_data.removed, 0);
}

#[test]
fn fetch_usb_playlists_with_progress_returns_ok_response_and_emits_progress() {
    let root = tempdir().expect("temp root");
    let usb_root = root.path().join("usb");
    fs::create_dir_all(&usb_root).expect("create usb root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let init = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb_root.to_string_lossy().to_string(),
    });
    assert!(init.ok, "initialize usb failed: {init:?}");

    let mut progress_messages = Vec::<String>::new();
    let response = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb_root.to_string_lossy().to_string()),
        },
        |_, _, message| progress_messages.push(message.to_string()),
    );

    assert!(response.ok, "fetch with progress failed: {response:?}");
    assert!(
        !progress_messages.is_empty(),
        "expected at least one progress callback"
    );
}

#[test]
fn run_usb_diagnostics_with_progress_returns_api_failure_for_missing_root() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let missing_usb = root.path().join("missing-usb");

    let mut progress_events = 0usize;
    let response = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(missing_usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {
            progress_events += 1;
        },
    );

    assert!(!response.ok, "missing root should fail: {response:?}");
    let error = response.error.expect("missing-root error payload");
    assert!(
        !error.message.trim().is_empty(),
        "expected non-empty error message"
    );
    let _ = progress_events;
}

#[test]
fn take_playback_transitions_hands_off_the_receiver_exactly_once() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    assert!(
        backend.take_playback_transitions().is_some(),
        "first caller should receive the transition channel"
    );
    assert!(
        backend.take_playback_transitions().is_none(),
        "second caller should find the channel already taken"
    );
}

#[test]
fn scan_rekordbox_db_reports_validation_error_for_missing_path() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let missing_path = root.path().join("does-not-exist/master.db");
    let response = backend.scan_rekordbox_db(ScanRekordboxDbRequest {
        path: Some(missing_path.to_string_lossy().to_string()),
    });

    assert!(!response.ok, "missing master.db should fail");
    let error = response.error.expect("error payload");
    assert!(error.message.contains("master.db not found"));
}

#[test]
fn list_tracks_paginates_the_full_library() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for name in ["Artist - 01.mp3", "Artist - 02.mp3", "Artist - 03.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write fixture track");
    }
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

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
    let page = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 2,
        ..Default::default()
    });
    assert!(page.ok, "list_tracks failed: {page:?}");
    let page_data = page.data.expect("page data");
    assert_eq!(page_data.total, 3);
    assert_eq!(page_data.items.len(), 2);

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let page2 = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 2,
        offset: Some(2),
        ..Default::default()
    });
    assert!(page2.ok, "second page failed: {page2:?}");
    let page2_data = page2.data.expect("page2 data");
    assert_eq!(page2_data.items.len(), 1);
}

#[test]
fn library_sources_report_missing_and_existing_folders() {
    let root = tempdir().expect("temp root");
    let existing = root.path().join("existing");
    fs::create_dir_all(&existing).expect("create existing root");
    let missing = root.path().join("missing");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let added = backend.add_source_folders(AddSourceFoldersRequest {
        paths: vec![
            existing.to_string_lossy().to_string(),
            missing.to_string_lossy().to_string(),
        ],
    });
    assert!(added.ok, "add_source_folders failed: {added:?}");
    let response = backend.get_library_sources();
    assert!(response.ok, "get_library_sources failed: {response:?}");
    let missing_flags: Vec<(String, bool)> = response
        .data
        .expect("get_library_sources data")
        .folders
        .into_iter()
        .map(|folder| (folder.path, folder.missing))
        .collect();
    assert_eq!(
        missing_flags,
        [
            (existing.to_string_lossy().to_string(), false),
            (missing.to_string_lossy().to_string(), true),
        ]
    );
}

#[test]
fn rename_playlist_updates_the_stored_name() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Original Name".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    let renamed = backend.rename_playlist(RenamePlaylistRequest {
        playlist_id: playlist_id.clone(),
        name: "New Name".to_string(),
    });
    assert!(renamed.ok, "rename failed: {renamed:?}");
    assert_eq!(renamed.data.expect("rename data").data.name, "New Name");

    let listed = backend.list_playlists();
    assert!(listed.ok, "list_playlists failed: {listed:?}");
    let found = listed
        .data
        .expect("list data")
        .playlists
        .into_iter()
        .find(|p| p.id == playlist_id)
        .expect("renamed playlist should still be present");
    assert_eq!(found.name, "New Name");
}

#[test]
fn list_usb_devices_and_prune_usb_device_roundtrip() {
    let root = tempdir().expect("temp root");
    let usb_root = root.path().join("USB_TEST");
    fs::create_dir_all(&usb_root).expect("create usb root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let init = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb_root.to_string_lossy().to_string(),
    });
    assert!(init.ok, "initialize usb failed: {init:?}");

    let validated = backend.select_usb(SelectUsbRequest {
        path: usb_root.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(validated.ok, "validate usb root failed: {validated:?}");

    let listed = backend.list_usb_devices();
    assert!(listed.ok, "list_usb_devices failed: {listed:?}");
    let devices = listed.data.expect("device list data").items;
    assert_eq!(devices.len(), 1, "expected exactly one registered device");
    let device_id = devices[0].id.clone();

    let pruned = backend.prune_usb_device(PruneUsbDeviceRequest {
        id: device_id.clone(),
    });
    assert!(pruned.ok, "prune failed: {pruned:?}");
    assert!(pruned.data.expect("prune data").pruned);

    let listed_after = backend.list_usb_devices();
    assert!(listed_after.ok, "list_usb_devices after prune failed");
    assert!(
        listed_after
            .data
            .expect("after prune data")
            .items
            .is_empty()
    );
}

#[test]
fn fetch_usb_histories_with_progress_returns_api_failure_for_missing_root() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let missing_usb = root.path().join("missing-usb");

    let mut progress_events = 0usize;
    let response = backend.fetch_usb_histories_with_progress(
        FetchUsbHistoriesRequest {
            usb_root: Some(missing_usb.to_string_lossy().to_string()),
        },
        |_, _, _| {
            progress_events += 1;
        },
    );

    assert!(!response.ok, "missing root should fail: {response:?}");
    let _ = progress_events;
}

#[test]
fn remove_usb_playlist_with_progress_removes_playlist_from_edb() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(vendor_db_dir(&usb)).expect("create usb dirs");
    let db_path = vendor_db_dir(&usb).join("exportLibrary.db");
    {
        let conn = backend::edb::create_edb_at(&db_path).expect("create export db");
        conn.execute_batch(
            r#"
            CREATE TABLE playlist (
              playlist_id INTEGER PRIMARY KEY,
              name TEXT,
              attribute INTEGER,
              sequenceNo INTEGER
            );
            CREATE TABLE playlist_content (
              playlist_id INTEGER,
              content_id INTEGER,
              sequenceNo INTEGER
            );
            INSERT INTO playlist (playlist_id, name, attribute, sequenceNo)
              VALUES (1, 'Progress Playlist', 0, 1);
            INSERT INTO playlist_content (playlist_id, content_id, sequenceNo)
              VALUES (1, 10, 1);
            "#,
        )
        .expect("seed export db");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let mut progress_messages = Vec::<String>::new();
    let response = backend.remove_usb_playlist_with_progress(
        RemoveUsbPlaylistRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: None,
            playlist_name: "Progress Playlist".to_string(),
        },
        |_, _, message| progress_messages.push(message.to_string()),
    );

    assert!(response.ok, "remove failed: {response:?}");
    assert_eq!(response.data.expect("remove data").removed_from_edb, 1);
    assert!(
        !progress_messages.is_empty(),
        "expected at least one progress callback"
    );
}

#[test]
fn usb_order_edit_moves_need_an_edit_and_ids_on_the_usb() {
    let root = tempdir().expect("temp root");
    let usb_root = root.path().join("usb");
    fs::create_dir_all(&usb_root).expect("create usb root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let init = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb_root.to_string_lossy().to_string(),
    });
    assert!(init.ok, "initialize usb failed: {init:?}");
    let usb = Some(usb_root.to_string_lossy().to_string());
    let move_missing = || {
        backend.move_usb_playlist(MoveUsbPlaylistRequest {
            usb_root: usb.clone(),
            playlist_id: "usb-pl-name-not-on-this-usb".to_string(),
            before_playlist_id: None,
            after_playlist_id: None,
            into_folder_id: None,
        })
    };

    let refused = move_missing();
    assert!(!refused.ok, "a move without an order edit is refused");
    assert!(matches!(
        refused.error.expect("error").code,
        ErrorCode::ValidationError
    ));

    // Edit order waits for the USB check, as after selecting the USB.
    let waiting = backend.begin_usb_order_edit(UsbOrderEditRequest {
        usb_root: usb.clone(),
    });
    assert!(!waiting.ok, "Edit order waits for the USB check");
    let check = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: usb.clone(),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(check.ok, "USB check failed: {check:?}");
    let begun = backend.begin_usb_order_edit(UsbOrderEditRequest {
        usb_root: usb.clone(),
    });
    assert!(begun.ok, "begin failed: {begun:?}");
    let missing = move_missing();
    assert!(!missing.ok, "an id that matches no playlist is refused");
    assert!(matches!(
        missing.error.expect("error").code,
        ErrorCode::NotFound
    ));

    let mut progress_events = 0usize;
    let saved = backend
        .commit_usb_order_edit_with_progress(UsbOrderEditRequest { usb_root: usb }, |_, _, _| {
            progress_events += 1
        });
    assert!(saved.ok, "saving an unchanged order succeeds: {saved:?}");
    assert!(
        progress_events > 0,
        "expected at least one progress callback"
    );
}

#[test]
fn set_analysis_paused_and_cancel_analysis_report_success() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let paused = backend.set_analysis_paused(true);
    assert!(paused.ok, "pause failed: {paused:?}");
    assert!(paused.data.expect("pause data").paused);

    let resumed = backend.set_analysis_paused(false);
    assert!(resumed.ok, "resume failed: {resumed:?}");
    assert!(!resumed.data.expect("resume data").paused);

    let cancelled = backend.cancel_analysis();
    assert!(cancelled.ok, "cancel failed: {cancelled:?}");
}

#[test]
fn export_to_usb_with_progress_reports_validation_error_for_empty_playlist_id() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let mut progress_events = 0usize;
    let response = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: None,
            playlist_id: String::new(),
            options: None,
            sort: None,
        },
        |_, _, _| {
            progress_events += 1;
        },
    );

    assert!(!response.ok, "empty playlist id should fail validation");
    let error = response.error.expect("error payload");
    assert!(error.message.contains("playlistId must not be empty"));
    let _ = progress_events;
}

#[test]
fn play_resolved_track_reports_not_found_without_library_or_usb_path() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let response = backend.play_resolved_track(PlayResolvedTrackRequest {
        title: "Missing".to_string(),
        artist: "Artist".to_string(),
        album: None,
        bpm: None,
        file_path: Some("/detached/track.mp3".to_string()),
        file_size_bytes: None,
        track_id: Some("usb-placeholder".to_string()),
        origin: Some("usb".to_string()),
        usb_root: Some("/usb".to_string()),
        usb_root_valid: true,
        start_offset_ms: None,
        start_ratio: None,
        start_paused: false,
    });

    assert!(!response.ok, "unresolved track should fail");
    let error = response.error.expect("error payload");
    assert!(
        error
            .message
            .contains("track not found in Library or selected USB")
    );
}

#[test]
fn stop_and_status_playback_native_report_idle_state_without_hardware() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let stopped = backend.stop_playback_native();
    assert!(stopped.ok, "stop failed: {stopped:?}");
    assert!(stopped.data.expect("stop data").stopped);

    let status = backend.get_playback_status_native();
    assert!(status.ok, "status failed: {status:?}");
    assert!(!status.data.expect("status data").playing);

    // Pause/resume with nothing loaded are quiet no-ops, not errors.
    for response in [
        backend.pause_playback_native(),
        backend.resume_playback_native(),
    ] {
        assert!(response.ok, "pause/resume failed: {response:?}");
        let data = response.data.expect("pause/resume data");
        assert!(!data.playing);
        assert!(!data.paused);
    }
}

#[test]
fn set_playback_metronome_turns_on_only_with_a_usable_bpm() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let request = |enabled, bpm| SetPlaybackMetronomeRequest {
        enabled,
        first_beat_ms: Some(120.0),
        bpm,
        mix: Some(0.8),
    };
    for (req, expected) in [
        (request(true, Some(128.0)), true),
        (request(true, None), false),
        (request(true, Some(0.0)), false),
        (request(false, Some(128.0)), false),
    ] {
        let response = backend.set_playback_metronome(req.clone());
        assert!(response.ok, "metronome failed for {req:?}: {response:?}");
        assert_eq!(
            response.data.expect("metronome data").enabled,
            expected,
            "{req:?}"
        );
    }
}

#[test]
fn check_usb_files_with_progress_returns_api_failure_for_missing_root() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let missing_usb = root.path().join("missing-usb");

    let response = backend.check_usb_files_with_progress(
        backend::models::CheckUsbFilesRequest {
            usb_root: Some(missing_usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );

    assert!(!response.ok, "missing root should fail: {response:?}");
    let error = response.error.expect("missing-root error payload");
    assert!(
        !error.message.trim().is_empty(),
        "expected non-empty error message"
    );
}

#[test]
fn save_track_analysis_edits_persists_cues_and_first_beat_and_validates() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::copy(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/noart/track_no_art.mp3"),
        media.join("track.mp3"),
    )
    .expect("copy fixture");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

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
    let listed = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 10,
        ..Default::default()
    });
    let track_id = listed
        .data
        .expect("search data")
        .items
        .first()
        .expect("one track")
        .id
        .clone();

    fn cue(pos: u32, color: Option<u8>, name: Option<&str>) -> TrackCueInput {
        TrackCueInput {
            position_ms: pos,
            color_id: color,
            name: name.map(str::to_string),
            playback_start: false,
            memory: false,
        }
    }

    // The library row's cue button: (number, tooltip), or not lit.
    let mark = || {
        backend
            .browse_source_files(BrowseSourceFilesRequest {
                query: String::new(),
                limit: 10,
                ..Default::default()
            })
            .data
            .expect("library page")
            .items
            .remove(0)
            .edit_mark
            .map(|mark| (mark.count_text, mark.tooltip))
    };
    let lit = |count: &str, tooltip: &str| Some((count.to_string(), tooltip.to_string()));
    assert_eq!(mark(), None);

    // A cue alone, whoever made it, then none again.
    for (cues, expected) in [
        (
            vec![cue(5_000, None, None)],
            lit("1", "1 cue. Edit cue points & beat grid"),
        ),
        (Vec::new(), None),
    ] {
        let saved = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
            track_id: track_id.clone(),
            first_beat_ms: None,
            bpm: None,
            key: None,
            cues: Some(cues),
        });
        assert!(saved.ok, "cue save failed: {saved:?}");
        assert_eq!(mark(), expected);
    }

    // Save three cue points and a first beat.
    let save = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: Some(321),
        bpm: None,
        key: None,
        cues: Some(vec![
            cue(64_000, None, None),
            cue(1_000, None, Some("Intro")),
            cue(2_000, Some(2), Some("Drop")),
        ]),
    });
    assert!(save.ok, "save failed: {save:?}");
    let both = lit(
        "3",
        "3 cues, beat grid set by hand. Edit cue points & beat grid",
    );
    assert_eq!(mark(), both);
    // The save's own row has it too, for the tables.
    assert_eq!(
        save.data
            .and_then(|data| data.track.edit_mark)
            .map(|mark| (mark.count_text, mark.tooltip)),
        both
    );

    // get_track_detail round-trips them in insert order.
    let track_detail = || {
        backend
            .get_track_detail(GetTrackDetailRequest {
                track_id: track_id.clone(),
            })
            .data
            .expect("detail data")
    };
    let detail = track_detail();
    assert_eq!(detail.first_beat_ms, Some(321));
    assert_eq!(detail.cues.len(), 3);
    // The editor's hot-cue slots are the save's limit.
    assert_eq!(detail.max_hot_cues, 8);
    // The key picker's options come with the detail.
    assert_eq!(
        detail
            .key_options
            .iter()
            .map(|g| g.keys.len())
            .sum::<usize>(),
        24
    );
    assert_eq!(detail.cues[1].name.as_deref(), Some("Intro"));
    // Every cue gets a colour (default green when omitted).
    assert!(detail.cues.iter().all(|c| c.color_id.is_some()));
    let drop = detail
        .cues
        .iter()
        .find(|c| c.name.as_deref() == Some("Drop"))
        .expect("drop cue");
    assert_eq!(drop.color_id, Some(2));

    // Re-saving with only first_beat_ms leaves the cue list untouched.
    let just_beat = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: Some(654),
        bpm: None,
        key: None,
        cues: None,
    });
    assert!(just_beat.ok, "beat-only save failed: {just_beat:?}");
    let detail = track_detail();
    assert_eq!(detail.first_beat_ms, Some(654));
    assert_eq!(detail.cues.len(), 3);

    // More than 8 cue points is rejected.
    let too_many = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: None,
        bpm: None,
        key: None,
        cues: Some((0..9).map(|i| cue(i * 1000, None, None)).collect()),
    });
    assert!(!too_many.ok, "9 cue points should be rejected");

    // Memory cues don't count toward the 8: 8 hot cues + 20 memory cues saves.
    let with_memory = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: None,
        bpm: None,
        key: None,
        cues: Some(
            (0..8)
                .map(|i| cue(i * 1000, None, None))
                .chain((0..20).map(|i| TrackCueInput {
                    memory: true,
                    ..cue(10_000 + i * 100, None, Some("Mark"))
                }))
                .collect(),
        ),
    });
    assert!(
        with_memory.ok,
        "8 hot + 20 memory cues failed: {with_memory:?}"
    );
    // More than 9 cues: the exact number is in the tooltip.
    assert_eq!(
        mark(),
        lit(
            "∞",
            "28 cues, beat grid set by hand. Edit cue points & beat grid"
        )
    );
    let saved = track_detail().cues;
    assert_eq!(saved.iter().filter(|c| c.memory).count(), 20);
    assert_eq!(saved.iter().filter(|c| c.is_hot()).count(), 8);

    // Unknown colour is rejected.
    let bad_color = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: None,
        bpm: None,
        key: None,
        cues: Some(vec![cue(1_000, Some(99), None)]),
    });
    assert!(!bad_color.ok, "unknown colorId should be rejected");

    // A BPM / key edit answers with the track's whole row as saved, for the
    // track tables.
    let tempo = backend
        .save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
            track_id: track_id.clone(),
            first_beat_ms: None,
            bpm: Some(131.5),
            key: Some("Em".to_string()),
            cues: None,
        })
        .data
        .expect("bpm/key save");
    assert_eq!(tempo.track.id, track_id);

    // No cues left, the grid still set by hand: lit, without a number.
    let cleared = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: None,
        bpm: None,
        key: None,
        cues: Some(Vec::new()),
    });
    assert!(cleared.ok, "clearing cues failed: {cleared:?}");
    assert_eq!(
        mark(),
        lit("", "Beat grid set by hand. Edit cue points & beat grid")
    );
    assert_eq!(
        (
            tempo.track.bpm,
            tempo.track.bpm_analyzer.as_deref(),
            tempo.track.key.as_deref(),
            tempo.track.key_display.as_deref()
        ),
        (Some(131.5), Some("user"), Some("Em"), Some("Em"))
    );

    // Unknown track id is a NotFound.
    let missing = backend.get_track_detail(GetTrackDetailRequest {
        track_id: "nope".to_string(),
    });
    assert!(!missing.ok, "unknown track should fail");
}

#[test]
fn detect_external_rekordbox_db_returns_a_response() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let response = backend.detect_external_rekordbox_db();
    assert!(response.ok, "detect failed: {response:?}");
}
