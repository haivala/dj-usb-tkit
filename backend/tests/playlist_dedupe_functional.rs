mod library_sources;

use std::fs;

use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, AddTrackCandidate, AddTrackCandidatesToPlaylistsRequest,
    BrowseSourceFilesRequest, CreatePlaylistRequest, GetPlaylistMembershipRequest,
    GetPlaylistTracksRequest, ListMatchingTrackIdsRequest, PlaylistMembershipState,
    RemoveTracksFromPlaylistRequest, ReorderPlaylistTracksRequest, ScanLibraryRequest,
};
use tempfile::tempdir;

#[test]
fn adding_a_track_already_in_the_playlist_adds_it_again() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");

    let track_path = media.join("Artist - Single.mp3");
    fs::write(&track_path, b"audio").expect("write track");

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
    let track_id = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("indexed track")
        .id;

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Dedupe Test".to_string(),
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
    let add_first =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            track_ids: vec![track_id.clone()],
            ..Default::default()
        });
    assert!(add_first.ok, "add failed: {add_first:?}");
    let add_first_data = add_first.data.expect("add data");
    assert_eq!(add_first_data.data.added, 1);
    assert_eq!(add_first_data.data.skipped, 0);

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let add_again =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            track_ids: vec![track_id.clone()],
            ..Default::default()
        });
    assert!(add_again.ok, "add again failed: {add_again:?}");
    let add_again_data = add_again.data.expect("add again data");
    assert_eq!(add_again_data.data.added, 1);
    assert_eq!(add_again_data.data.skipped, 0);

    let playlist_tracks = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.clone(),
            ..Default::default()
        })
        .data
        .expect("playlist tracks data")
        .items;
    assert_eq!(
        playlist_tracks.len(),
        2,
        "the track is in the playlist twice"
    );
    assert!(playlist_tracks.iter().all(|track| track.id == track_id));
    let entry_ids: Vec<String> = playlist_tracks
        .iter()
        .map(|track| track.entry_id.clone().expect("entry id"))
        .collect();
    assert_ne!(entry_ids[0], entry_ids[1], "each copy is its own entry");
}

#[test]
fn a_removed_entry_leaves_the_tracks_other_copies() {
    let root = tempdir().expect("temp root");
    let (backend, playlist_id, track_id) = playlist_with_a_track_twice(root.path());

    let entries = playlist_entries(&backend, &playlist_id);
    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_id.clone(),
        entry_ids: vec![entries[0].clone()],
        track_ids: Vec::new(),
    });
    assert!(removed.ok, "remove failed: {removed:?}");
    assert_eq!(removed.data.expect("remove data").data.removed, 1);

    let left = playlist_entries(&backend, &playlist_id);
    assert_eq!(left, vec![entries[1].clone()]);
    let tracks = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.clone(),
            ..Default::default()
        })
        .data
        .expect("playlist tracks data")
        .items;
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, track_id);

    // The older, whole-track form still removes every copy.
    let removed_all = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_id.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![track_id],
    });
    assert!(removed_all.ok, "remove all failed: {removed_all:?}");
    assert!(playlist_entries(&backend, &playlist_id).is_empty());
}

#[test]
fn an_entry_is_moved_on_its_own() {
    let root = tempdir().expect("temp root");
    let (backend, playlist_id, _track_id) = playlist_with_a_track_twice(root.path());
    let entries = playlist_entries(&backend, &playlist_id);

    let reordered = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
        playlist_id: playlist_id.clone(),
        move_entry_id: Some(entries[0].clone()),
        before_entry_id: None,
        ..Default::default()
    });
    assert!(reordered.ok, "reorder failed: {reordered:?}");

    assert_eq!(
        playlist_entries(&backend, &playlist_id),
        vec![entries[1].clone(), entries[0].clone()]
    );
}

// A playlist holding one track twice, and the ids of both entries.
fn playlist_with_a_track_twice(root: &std::path::Path) -> (BackendCommands, String, String) {
    let media = root.join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Single.mp3"), b"audio").expect("write track");

    let backend = BackendCommands::new(root.join("data")).expect("create backend");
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
    let track_id = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("indexed track")
        .id;

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Duplicates".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    for _ in 0..2 {
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.clone()],
                track_ids: vec![track_id.clone()],
                ..Default::default()
            });
        assert!(added.ok, "add failed: {added:?}");
    }
    (backend, playlist_id, track_id)
}

fn playlist_entries(backend: &BackendCommands, playlist_id: &str) -> Vec<String> {
    backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.to_string(),
            ..Default::default()
        })
        .data
        .expect("playlist tracks data")
        .items
        .iter()
        .map(|track| track.entry_id.clone().expect("entry id"))
        .collect()
}

#[test]
fn library_selection_is_enumerated_and_added_entirely_server_side() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for name in ["Artist - One.mp3", "Artist - Two.mp3", "Artist - Three.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write track");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let roots = vec![media.to_string_lossy().to_string()];
    assert!(
        backend
            .scan_library(ScanLibraryRequest {
                source_roots: roots.clone(),
                incremental: false,
            })
            .ok
    );

    // Every matching id, enumerated server-side (no need to page the list).
    library_sources::show_only(&backend, roots.clone(), false, false);
    let matching = backend
        .list_matching_track_ids(ListMatchingTrackIdsRequest {
            query: String::new(),
        })
        .data
        .expect("matching ids");
    assert_eq!(matching.total, 3);
    assert_eq!(matching.track_ids.len(), 3);

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Server-side selection".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;

    // `all_matching` adds the whole filtered set even though the caller passed
    // no ids at all.
    library_sources::show_only(&backend, roots.clone(), false, false);
    let added_all = backend
        .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            query: String::new(),
            track_ids: Vec::new(),
            all_matching: true,
        })
        .data
        .expect("add-all data");
    assert_eq!(added_all.data.added, 3);

    // A second call with explicit ids adds the tracks again.
    library_sources::show_only(&backend, roots, false, false);
    let added_again = backend
        .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            query: String::new(),
            track_ids: matching.track_ids.clone(),
            all_matching: false,
        })
        .data
        .expect("add-again data");
    assert_eq!(added_again.data.added, 3);
    assert_eq!(added_again.data.skipped, 0);

    let count = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            ..Default::default()
        })
        .data
        .expect("playlist tracks")
        .items
        .len();
    assert_eq!(count, 6, "every track is in the playlist twice");
}

fn playlist_entry_rows(
    data_dir: &std::path::Path,
    playlist_id: &str,
) -> Vec<(String, String, i64)> {
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    db.prepare(
        "SELECT id, track_id, position FROM playlist_tracks
         WHERE playlist_id = ?1 ORDER BY position",
    )
    .expect("prepare entries")
    .query_map([playlist_id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .expect("query entries")
    .collect::<Result<_, _>>()
    .expect("collect entries")
}

fn playlist_track_ids(backend: &BackendCommands, playlist_id: &str) -> Vec<String> {
    backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.to_string(),
            ..Default::default()
        })
        .data
        .expect("playlist tracks")
        .items
        .into_iter()
        .map(|track| track.id)
        .collect()
}

fn membership(
    backend: &BackendCommands,
    track_ids: &[Option<&str>],
) -> Vec<(String, usize, PlaylistMembershipState)> {
    let data = backend
        .get_playlist_membership(GetPlaylistMembershipRequest {
            track_ids: track_ids.iter().map(|id| id.map(str::to_string)).collect(),
        })
        .data
        .expect("membership");
    data.items
        .into_iter()
        .map(|item| (item.name, item.contained, item.state))
        .collect()
}

/// The note the "Add to…" picker shows beside each playlist, in sidebar order.
fn membership_notes(backend: &BackendCommands, track_ids: &[Option<&str>]) -> Vec<String> {
    backend
        .get_playlist_membership(GetPlaylistMembershipRequest {
            track_ids: track_ids.iter().map(|id| id.map(str::to_string)).collect(),
        })
        .data
        .expect("membership")
        .items
        .into_iter()
        .map(|item| item.note_text)
        .collect()
}

#[test]
fn add_to_picker_shows_membership_and_adds_the_selection_to_several_playlists() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for name in ["Artist - One.mp3", "Artist - Two.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write track");
    }
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let roots = vec![media.to_string_lossy().to_string()];
    assert!(
        backend
            .scan_library(ScanLibraryRequest {
                source_roots: roots.clone(),
                incremental: false,
            })
            .ok
    );
    library_sources::show_only(&backend, roots.clone(), false, false);
    let ids = backend
        .list_matching_track_ids(ListMatchingTrackIdsRequest {
            query: String::new(),
        })
        .data
        .expect("matching ids")
        .track_ids;
    let create = |name: &str| {
        backend
            .create_playlist(CreatePlaylistRequest {
                name: name.to_string(),
                folder_id: None,
            })
            .data
            .expect("playlist")
            .data
            .playlist_id
    };
    let warmup = create("Warmup");
    let peak = create("Peak");
    library_sources::show_only(&backend, roots.clone(), false, false);
    let added = backend
        .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![warmup.clone()],
            track_ids: vec![ids[0].clone()],
            ..Default::default()
        })
        .data
        .expect("add first");
    assert_eq!(added.data.added, 1);

    // Sidebar order (newest first). A track with no local row (`None`)
    // counts toward the selection but is in no playlist.
    use PlaylistMembershipState::{All, None as Neither, Some as Part};
    assert_eq!(
        membership(&backend, &[Some(&ids[0]), Some(&ids[1]), None]),
        vec![
            ("Peak".to_string(), 0, Neither),
            ("Warmup".to_string(), 1, Part)
        ]
    );
    assert_eq!(
        membership_notes(&backend, &[Some(&ids[0]), Some(&ids[1]), None]),
        ["", "1 of 3 in"]
    );
    assert_eq!(
        membership_notes(&backend, &[Some(&ids[0])]),
        ["", "Already in"]
    );
    assert_eq!(
        membership(&backend, &[Some(&ids[0])]),
        vec![
            ("Peak".to_string(), 0, Neither),
            ("Warmup".to_string(), 1, All)
        ]
    );

    // Both the selected source and destination may contain repeated entries.
    // One destination copy satisfies only one selected occurrence, so Add to…
    // must keep the destination available for the other copy.
    let duplicate = backend
        .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![warmup.clone()],
            track_ids: vec![ids[0].clone()],
            ..Default::default()
        })
        .data
        .expect("add duplicate");
    assert_eq!(duplicate.data.added, 1);
    assert_eq!(
        membership(&backend, &[Some(&ids[0]), Some(&ids[0])]),
        vec![
            ("Peak".to_string(), 0, Neither),
            ("Warmup".to_string(), 2, All)
        ]
    );
    // Removing one occurrence makes the two-entry selection only partly held.
    let warmup_rows = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: warmup.clone(),
            ..Default::default()
        })
        .data
        .expect("warmup rows")
        .items;
    backend
        .remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
            playlist_id: warmup.clone(),
            entry_ids: vec![warmup_rows[0].entry_id.clone().expect("entry id")],
            track_ids: Vec::new(),
        })
        .data
        .expect("remove one duplicate");
    assert_eq!(
        membership(&backend, &[Some(&ids[0]), Some(&ids[0])]),
        vec![
            ("Peak".to_string(), 0, Neither),
            ("Warmup".to_string(), 1, Part)
        ]
    );

    // No playlist, or one that doesn't exist: nothing is added anywhere.
    library_sources::show_only(&backend, roots.clone(), false, false);
    let none = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        track_ids: ids.clone(),
        ..Default::default()
    });
    assert!(!none.ok);
    library_sources::show_only(&backend, roots.clone(), false, false);
    let unknown =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![peak.clone(), "missing".to_string()],
            track_ids: ids.clone(),
            ..Default::default()
        });
    assert!(!unknown.ok);
    assert!(playlist_track_ids(&backend, &peak).is_empty());

    // Both playlists, one named twice: each gets the selection once.
    library_sources::show_only(&backend, roots, false, false);
    let multi = backend
        .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![warmup.clone(), peak.clone(), warmup.clone()],
            track_ids: ids.clone(),
            ..Default::default()
        })
        .data
        .expect("add to playlists");
    assert_eq!(
        (
            multi.data.requested,
            multi.data.resolved,
            multi.data.unresolved
        ),
        (2, 2, 0)
    );
    assert_eq!((multi.data.added, multi.data.skipped), (4, 0));
    // The playlists in request order, each once.
    assert_eq!(multi.data.status_text, "Added 4 tracks to Warmup, Peak");
    let per_playlist: Vec<_> = multi
        .data
        .items
        .iter()
        .map(|item| (item.playlist_id.clone(), item.added, item.skipped))
        .collect();
    assert_eq!(
        per_playlist,
        vec![(warmup.clone(), 2, 0), (peak.clone(), 2, 0)]
    );
    // Warmup keeps its earlier copy and takes both again.
    assert_eq!(
        playlist_track_ids(&backend, &warmup),
        vec![ids[0].clone(), ids[0].clone(), ids[1].clone()]
    );
    assert_eq!(playlist_track_ids(&backend, &peak), ids);
    assert_eq!(
        membership(&backend, &[Some(&ids[0]), Some(&ids[1])]),
        vec![("Peak".to_string(), 2, All), ("Warmup".to_string(), 2, All)]
    );
}

#[test]
fn add_to_picker_resolves_track_candidates_once_for_every_playlist() {
    let root = tempdir().expect("temp root");
    let file_path = root.path().join("Artist - Loose.mp3");
    fs::write(&file_path, b"audio").expect("write track");
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let playlist_ids: Vec<String> = ["A", "B"]
        .into_iter()
        .map(|name| {
            backend
                .create_playlist(CreatePlaylistRequest {
                    name: name.to_string(),
                    folder_id: None,
                })
                .data
                .expect("playlist")
                .data
                .playlist_id
        })
        .collect();

    let path = file_path.to_string_lossy().to_string();
    let added = backend
        .add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
            playlist_ids: playlist_ids.clone(),
            tracks: vec![AddTrackCandidate {
                track_id: Some(path.clone()),
                title: "Loose".to_string(),
                artist: "Artist".to_string(),
                file_path: Some(path),
                ..Default::default()
            }],
            ..Default::default()
        })
        .data
        .expect("add candidates");
    assert_eq!(
        (added.data.requested, added.data.resolved, added.data.added),
        (1, 1, 2)
    );
    assert_eq!(added.data.resolutions.len(), 1);
    assert!(added.data.resolutions[0].materialized);
    let local_id = added.data.resolutions[0]
        .track_id
        .clone()
        .expect("resolved id");
    for playlist_id in &playlist_ids {
        assert_eq!(
            playlist_track_ids(&backend, playlist_id),
            vec![local_id.clone()]
        );
    }
}

fn scan(backend: &BackendCommands, media: &std::path::Path) -> backend::models::ScanLibraryData {
    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");
    scan.data.expect("scan data")
}

/// (id, file path) of every library track under `media`, by path.
fn library_tracks(backend: &BackendCommands, media: &std::path::Path) -> Vec<(String, String)> {
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let mut tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items
        .into_iter()
        .map(|track| (track.id, track.file_path))
        .collect::<Vec<_>>();
    tracks.sort_by(|a, b| a.1.cmp(&b.1));
    tracks
}

fn duplicate_warnings(data: &backend::models::ScanLibraryData) -> Vec<String> {
    data.warnings
        .iter()
        .filter(|w| w.code == "scan.duplicate-file")
        .map(|w| w.message.clone())
        .collect()
}

#[test]
fn scan_keeps_one_track_for_identical_files_and_warns_every_scan() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let first = media.join("A").join("Artist - Song.mp3");
    let copy = media.join("B").join("Artist - Song.mp3");
    for path in [&first, &copy] {
        fs::create_dir_all(path.parent().unwrap()).expect("create dir");
        fs::write(path, b"identical audio bytes").expect("write track");
    }
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");

    for pass in ["first scan", "rescan"] {
        let data = scan(&backend, &media);
        let tracks = library_tracks(&backend, &media);
        assert_eq!(tracks.len(), 1, "{pass}: one track for two identical files");
        assert_eq!(
            tracks[0].1,
            first.to_string_lossy(),
            "{pass}: first path kept"
        );
        let warnings = duplicate_warnings(&data);
        assert_eq!(warnings.len(), 1, "{pass}: {warnings:?}");
        assert!(
            warnings[0].contains(&format!("1. {}", first.to_string_lossy()))
                && warnings[0].contains(&format!("2. {}", copy.to_string_lossy()))
                && warnings[0].contains("The library uses the first file."),
            "{pass}: warning lists the kept file first and its copy second: {}",
            warnings[0]
        );
    }
}

#[test]
fn scan_merges_identical_tracks_already_in_the_library_into_the_one_in_more_playlists() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let a = media.join("A").join("Artist - Song.mp3");
    let b = media.join("B").join("Artist - Song.mp3");
    // Same size, different bytes: two tracks, as an older version would also
    // have made of two identical files.
    for (path, bytes) in [(&a, b"audio bytes one"), (&b, b"audio bytes two")] {
        fs::create_dir_all(path.parent().unwrap()).expect("create dir");
        fs::write(path, bytes).expect("write track");
    }
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    assert!(duplicate_warnings(&scan(&backend, &media)).is_empty());
    let tracks = library_tracks(&backend, &media);
    assert_eq!(tracks.len(), 2, "different files stay separate tracks");
    let (a_id, b_id) = (tracks[0].0.clone(), tracks[1].0.clone());

    let playlist = |name: &str, ids: &[&String]| {
        let id = backend
            .create_playlist(CreatePlaylistRequest {
                name: name.to_string(),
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
        let add =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![id.clone()],
                track_ids: ids.iter().map(|id| id.to_string()).collect(),
                ..Default::default()
            });
        assert!(add.ok, "add failed: {add:?}");
        id
    };
    let both = playlist("Both", &[&a_id, &b_id]);
    let only_b = playlist("Only B", &[&b_id]);

    fs::write(&a, b"audio bytes two").expect("make A identical to B");
    // A later edit: the scan reads a file whose size or date changed.
    let edited = fs::metadata(&a)
        .expect("A's metadata")
        .modified()
        .expect("A's date")
        + std::time::Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&a)
        .expect("open A")
        .set_modified(edited)
        .expect("date A's edit");
    let data = scan(&backend, &media);

    let tracks = library_tracks(&backend, &media);
    assert_eq!(tracks.len(), 1, "identical tracks merged");
    assert_eq!(tracks[0].0, b_id, "the track in more playlists is kept");
    assert_eq!(
        playlist_track_ids(&backend, &both),
        vec![b_id.clone(), b_id.clone()],
        "both entries stay, retargeted to the kept track"
    );
    assert_eq!(playlist_track_ids(&backend, &only_b), vec![b_id.clone()]);
    let warnings = duplicate_warnings(&data);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains(&*a.to_string_lossy()) && warnings[0].contains(&*b.to_string_lossy()),
        "warning names both files: {}",
        warnings[0]
    );
}

#[test]
fn scan_merge_retargets_every_occurrence_and_keeps_entry_ids_and_positions() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let a = media.join("A").join("A.mp3");
    let b = media.join("B").join("B.mp3");
    let c = media.join("C").join("C.mp3");
    for (path, bytes) in [
        (&a, b"audio bytes one".as_slice()),
        (&b, b"audio bytes two".as_slice()),
        (&c, b"audio bytes three".as_slice()),
    ] {
        fs::create_dir_all(path.parent().unwrap()).expect("create dir");
        fs::write(path, bytes).expect("write track");
    }
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    assert!(duplicate_warnings(&scan(&backend, &media)).is_empty());
    let tracks = library_tracks(&backend, &media);
    assert_eq!(tracks.len(), 3, "three distinct files before the merge");
    let id_for = |path: &std::path::Path| {
        let path = path.to_string_lossy();
        tracks
            .iter()
            .find(|(_, shown)| shown == &path)
            .map(|(id, _)| id.clone())
            .expect("track row")
    };
    let (a_id, b_id, c_id) = (id_for(&a), id_for(&b), id_for(&c));

    let new_playlist = |name: &str| {
        backend
            .create_playlist(CreatePlaylistRequest {
                name: name.to_string(),
                folder_id: None,
            })
            .data
            .expect("playlist data")
            .data
            .playlist_id
    };
    let add_one = |playlist_id: &str, track_id: &str| {
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.to_string()],
                track_ids: vec![track_id.to_string()],
                ..Default::default()
            });
        assert!(added.ok, "add failed: {added:?}");
    };
    let mixed = new_playlist("Mixed");
    for track_id in [&a_id, &b_id, &a_id, &c_id, &b_id] {
        add_one(&mixed, track_id);
    }
    let only_b = new_playlist("Only B");
    add_one(&only_b, &b_id);
    add_one(&only_b, &b_id);
    let only_a = new_playlist("Only A");
    add_one(&only_a, &a_id);
    let empty = new_playlist("Empty");

    {
        let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
        db.execute(
            "INSERT INTO track_cues (id, track_id, position_ms, sort_order, created_at, updated_at)
             VALUES ('cue-a', ?1, 1000, 0, 'x', 'x')",
            [&a_id],
        )
        .expect("cue A");
    }

    let playlists = [&mixed, &only_b, &only_a, &empty];
    let before: Vec<Vec<(String, String, i64)>> = playlists
        .iter()
        .map(|playlist_id| playlist_entry_rows(&data_dir, playlist_id))
        .collect();
    let before_ids_positions: Vec<Vec<(String, i64)>> = before
        .iter()
        .map(|entries| {
            entries
                .iter()
                .map(|(id, _, position)| (id.clone(), *position))
                .collect()
        })
        .collect();

    fs::write(&a, b"audio bytes two").expect("make A identical to B");
    let edited = fs::metadata(&a)
        .expect("A's metadata")
        .modified()
        .expect("A's date")
        + std::time::Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&a)
        .expect("open A")
        .set_modified(edited)
        .expect("date A's edit");
    let _ = scan(&backend, &media);

    let tracks = library_tracks(&backend, &media);
    assert_eq!(tracks.len(), 2, "one surviving A plus C");
    let shown_a = a.to_string_lossy().to_string();
    let shown_c = c.to_string_lossy().to_string();
    assert!(
        tracks
            .iter()
            .any(|(id, path)| id == &a_id && path == &shown_a),
        "A survives with its id: {tracks:?}"
    );
    assert!(
        tracks
            .iter()
            .any(|(id, path)| id == &c_id && path == &shown_c),
        "C is untouched: {tracks:?}"
    );
    assert!(
        tracks.iter().all(|(id, _)| id != &b_id),
        "B was merged into A"
    );

    let after: Vec<Vec<(String, String, i64)>> = playlists
        .iter()
        .map(|playlist_id| playlist_entry_rows(&data_dir, playlist_id))
        .collect();
    for (index, entries) in after.iter().enumerate() {
        let ids_positions: Vec<(String, i64)> = entries
            .iter()
            .map(|(id, _, position)| (id.clone(), *position))
            .collect();
        assert_eq!(
            ids_positions, before_ids_positions[index],
            "playlist {index} keeps every entry id and position"
        );
    }
    assert_eq!(
        after[0]
            .iter()
            .map(|(_, track_id, _)| track_id.as_str())
            .collect::<Vec<_>>(),
        vec![
            a_id.as_str(),
            a_id.as_str(),
            a_id.as_str(),
            c_id.as_str(),
            a_id.as_str()
        ],
        "A,B,A,C,B becomes A,A,A,C,A"
    );
    assert_eq!(
        after[1]
            .iter()
            .map(|(_, track_id, _)| track_id.as_str())
            .collect::<Vec<_>>(),
        vec![a_id.as_str(), a_id.as_str()],
        "the only-source playlist keeps both occurrences"
    );
    assert_eq!(
        after[2]
            .iter()
            .map(|(_, track_id, _)| track_id.as_str())
            .collect::<Vec<_>>(),
        vec![a_id.as_str()],
        "the only-target playlist is unchanged"
    );
    assert!(after[3].is_empty(), "the empty playlist stays empty");

    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let cue_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM track_cues WHERE track_id = ?1 AND position_ms = 1000",
            [&a_id],
            |row| row.get(0),
        )
        .expect("count cue");
    assert_eq!(cue_count, 1, "the surviving A keeps its cue");
    let copy_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM track_file_copies WHERE file_path = ?1 AND track_id = ?2",
            rusqlite::params![b.to_string_lossy().to_string(), a_id],
            |row| row.get(0),
        )
        .expect("count copy");
    assert_eq!(copy_count, 1, "B's file is recorded as a copy of A");

    let _ = scan(&backend, &media);
    let repeated: Vec<Vec<(String, String, i64)>> = playlists
        .iter()
        .map(|playlist_id| playlist_entry_rows(&data_dir, playlist_id))
        .collect();
    assert_eq!(repeated, after, "repeating the merge changes nothing");
    assert_eq!(library_tracks(&backend, &media).len(), 2);
}
