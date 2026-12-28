//! Performance baselines on a fixed fixture library: library scan, first
//! library page (cold and warm), search, playlist reads and a USB export.
//! Run them with `cargo test -p backend --test perf_baseline -- --ignored --nocapture`
//! (they are `#[ignore]`d: they take seconds and measure, they don't check
//! behaviour). Each measurement prints `PERF <name> <ms>`; the budgets are the
//! upper bounds in `docs/PERF.md`.

mod common;
mod library_sources;

use std::fs;
use std::time::Instant;

use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, BrowseSourceFilesRequest, CreatePlaylistRequest,
    ExportToUsbOptions, ExportToUsbRequest, GetPlaylistTracksRequest, InitializeUsbRequest,
    ScanLibraryRequest, SelectUsbRequest,
};
use common::{copy_audio_fixture, seed_tracks_as_analyzed};
use tempfile::tempdir;

const TRACK_COUNT: usize = 120;
const PLAYED_TRACKS: usize = 30;

fn timed<T>(name: &str, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let value = run();
    println!("PERF {name} {}", start.elapsed().as_millis());
    value
}

fn build_library() -> (tempfile::TempDir, BackendCommands, String, String) {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("media dir");
    fs::create_dir_all(&usb).expect("usb dir");
    for n in 0..TRACK_COUNT {
        copy_audio_fixture(
            &media,
            "formats/track_format_wav.wav",
            &format!("Perf Fixture {n:03}.wav"),
        );
    }
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan: {scan:?}");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let tracks: Vec<String> = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 0,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items
        .into_iter()
        .map(|track| track.id)
        .collect();
    assert_eq!(tracks.len(), TRACK_COUNT, "the fixture library");
    seed_tracks_as_analyzed(&data_dir, &tracks);
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Perf Set".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: tracks[..PLAYED_TRACKS].to_vec(),
        ..Default::default()
    });
    assert!(added.ok, "add: {added:?}");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb: {initialized:?}");
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.ok, "select usb: {selected:?}");
    (
        root,
        backend,
        playlist_id,
        usb.to_string_lossy().to_string(),
    )
}

#[test]
#[ignore = "performance baseline: run with --ignored --nocapture"]
fn library_scan_first_page_search_and_playlist_reads() {
    let (_root, backend, playlist_id, _usb) = build_library();

    // `scan_library` is the whole walk and index of the folders (the command
    // the UI's first load and "rescan" call): the number the user waits on.
    let media = _root.path().join("media").to_string_lossy().to_string();
    timed("scan_cold", || {
        let scan = backend.scan_library(ScanLibraryRequest {
            source_roots: vec![media.clone()],
            incremental: false,
        });
        assert!(scan.ok, "scan: {scan:?}");
    });
    timed("scan_incremental", || {
        let scan = backend.scan_library(ScanLibraryRequest {
            source_roots: vec![media.clone()],
            incremental: true,
        });
        assert!(scan.ok, "scan: {scan:?}");
    });

    let first_page = || {
        let page = backend.browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 150,
            ..Default::default()
        });
        assert!(page.ok, "browse: {page:?}");
    };
    timed("library_first_page_cold", first_page);
    timed("library_first_page_warm", first_page);

    for query in ["Perf", "Fixture 07", "zz-no-match"] {
        let search = || {
            let page = backend.browse_source_files(BrowseSourceFilesRequest {
                query: query.to_string(),
                limit: 150,
                ..Default::default()
            });
            assert!(page.ok, "browse: {page:?}");
        };
        timed(&format!("search_cold:{query}"), search);
        timed(&format!("search_warm:{query}"), search);
    }

    timed("playlist_list", || {
        let listed = backend.list_playlists();
        assert!(listed.ok, "list: {listed:?}");
    });
    timed("playlist_tracks", || {
        let listed = backend.get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.clone(),
            query: String::new(),
            limit: 150,
            ..Default::default()
        });
        assert!(listed.ok, "tracks: {listed:?}");
    });
}

#[test]
#[ignore = "performance baseline: run with --ignored --nocapture"]
fn export_wall_clock() {
    let (_root, backend, playlist_id, usb) = build_library();
    timed("export_first", || {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.clone()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: true,
                    prune_stale: false,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export: {exported:?}");
    });
    timed("export_again", || {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.clone()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: true,
                    prune_stale: false,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export: {exported:?}");
    });
}
