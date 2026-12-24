mod common;
mod library_sources;

use std::fs;

use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, AddSourceFoldersRequest, AddTrackCandidate,
    AddTrackCandidatesToPlaylistsRequest, AnalyzeNewTracksRequest, BrowseSourceFilesRequest,
    CreatePlaylistRequest, GetPlaylistTracksRequest, RelocateSourceRootRequest,
    RemoveSourceFolderRequest, SaveTrackMetadataEditsRequest, ScanLibraryRequest,
};
use tempfile::tempdir;

#[test]
fn scan_incremental_covers_unchanged_new_and_deleted_files() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");

    let track_a = media.join("Artist - A.mp3");
    let track_b = media.join("Artist - B.mp3");
    let track_c = media.join("Artist - C.mp3");
    fs::write(&track_a, b"audio-a").expect("write track a");
    fs::write(&track_b, b"audio-b").expect("write track b");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let add = |paths: Vec<String>| {
        backend
            .add_source_folders(AddSourceFoldersRequest { paths })
            .data
            .expect("add source folders")
    };
    // A new folder is indexed as it is added; its scan says the status line.
    let first_data = add(vec![media.to_string_lossy().to_string()]);
    assert_eq!(first_data.added.len(), 1);
    assert_eq!(
        first_data.status_text,
        "Source folders: 1 | indexed 2 tracks"
    );
    let first_data = first_data.scan.expect("the added folder's scan");
    assert_eq!(first_data.indexed, 2);
    assert_eq!(
        add(vec![media.to_string_lossy().to_string()]).status_text,
        "Source folders unchanged: 1"
    );
    assert_eq!(first_data.updated, 0);
    assert_eq!(first_data.removed, 0);

    let unchanged = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(unchanged.ok, "unchanged scan failed: {unchanged:?}");
    let unchanged_data = unchanged.data.expect("unchanged scan data");
    assert_eq!(unchanged_data.indexed, 0);
    assert_eq!(unchanged_data.updated, 0);
    assert_eq!(unchanged_data.removed, 0);

    fs::write(&track_c, b"audio-c").expect("write track c");
    let with_new = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(with_new.ok, "scan with new track failed: {with_new:?}");
    let with_new_data = with_new.data.expect("scan with new data");
    assert_eq!(with_new_data.indexed, 1);
    assert_eq!(
        with_new_data.status_text,
        "Source folders: 1 | indexed 1 track"
    );
    assert_eq!(with_new_data.updated, 0);
    assert_eq!(with_new_data.removed, 0);

    fs::remove_file(&track_b).expect("remove track b");
    let with_delete = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(with_delete.ok, "scan with delete failed: {with_delete:?}");
    let with_delete_data = with_delete.data.expect("scan with delete data");
    assert_eq!(with_delete_data.indexed, 0);
    assert_eq!(with_delete_data.updated, 0);
    assert_eq!(with_delete_data.removed, 1);

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let final_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("final search data");
    assert_eq!(final_tracks.total, 2, "expected A and C after delete");
}

// A search is answered from the library list kept since the last one, so
// that list must follow a track's edit and a file added to its folder.
#[test]
fn library_search_sees_track_edits_and_new_files() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Song.mp3"), b"audio-a").expect("write indexed");
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let search = |query: &str| {
        backend
            .browse_source_files(BrowseSourceFilesRequest {
                query: query.to_string(),
                limit: 10,
                ..Default::default()
            })
            .data
            .expect("browse")
            .items
    };
    let all = search("");
    assert_eq!(all.len(), 1);
    assert!(search("neurofunk").is_empty());

    let saved = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![all[0].id.clone()],
        genre: Some("Neurofunk".to_string()),
        ..Default::default()
    });
    assert!(saved.ok, "{:?}", saved.error);
    assert_eq!(search("neurofunk").len(), 1);

    fs::write(media.join("Other - Neurofunk Tune.mp3"), b"audio-b").expect("write new");
    library_sources::refresh_after_outside_change(&backend);
    let found = search("neurofunk");
    assert_eq!(found.len(), 2);

    // The new file is listed without a library track: rating it makes one.
    let listed = found
        .iter()
        .find(|track| track.id == track.file_path)
        .expect("listed row");
    let rated = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![listed.id.clone()],
        rating: Some(4),
        ..Default::default()
    });
    assert!(rated.ok, "{:?}", rated.error);
    let rated = rated.data.expect("rated");
    assert_eq!(rated.tracks[0].rating, 4);
    assert_ne!(rated.tracks[0].id, listed.id);
    assert_eq!(rated.replaced[0].previous_id, listed.id);
    assert_eq!(rated.replaced[0].track_id, rated.tracks[0].id);
    assert_eq!(search("neurofunk").len(), 2);

    // An id that is neither a track nor a file changes nothing.
    let unknown = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![rated.tracks[0].id.clone(), "no-such-track".to_string()],
        rating: Some(1),
        ..Default::default()
    });
    assert!(!unknown.ok);
    let kept = search("neurofunk");
    assert!(kept.iter().any(|track| track.rating == 4));
}

// A listed file's tags are kept for the next start until a library scan
// takes the file in: from then on its library row holds them.
#[test]
fn library_scan_drops_the_saved_tags_of_files_it_takes_in() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    let data = root.path().join("data");
    let backend = BackendCommands::new(&data).expect("create backend");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    fs::write(media.join("Artist - New.mp3"), b"audio-a").expect("write new file");
    library_sources::refresh_after_outside_change(&backend);
    let listed = backend
        .browse_source_files(BrowseSourceFilesRequest {
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("browse");
    assert_eq!(listed.total, 1);
    let saved_reads = || -> i64 {
        rusqlite::Connection::open(data.join("library_tag_cache.sqlite"))
            .expect("tag cache")
            .query_row("SELECT COUNT(*) FROM file_tags", [], |row| row.get(0))
            .expect("count")
    };
    assert_eq!(saved_reads(), 1);

    scan(&backend, &media);
    assert_eq!(saved_reads(), 0);
}

// The scan's analysis picks what the library shows as unanalyzed. A file
// the scan hasn't indexed is listed by its path but has no track to analyze:
// it's skipped.
#[test]
fn scan_analysis_skips_unindexed_files() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Indexed.mp3"), b"audio-a").expect("write indexed");
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let roots = vec![media.to_string_lossy().to_string()];
    // Adding the folder indexes the file in it; the one written after isn't.
    library_sources::show_only(&backend, roots.clone(), false, false);
    fs::write(media.join("Artist - Unindexed.mp3"), b"audio-b").expect("write unindexed");
    // The window regaining focus: the folders may have changed outside the app.
    library_sources::refresh_after_outside_change(&backend);
    let listed = backend
        .browse_source_files(BrowseSourceFilesRequest {
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("browse")
        .items;
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|track| track.id == track.file_path));

    library_sources::show_only(&backend, roots, false, false);
    let run = backend
        .analyze_new_tracks(AnalyzeNewTracksRequest {
            scope_to_library_filter: true,
            ..Default::default()
        })
        .data
        .expect("analysis");
    // Only the indexed track is attempted (its fake audio fails to decode).
    assert_eq!(run.analyzed + run.incomplete + run.failed, 1);
}

#[test]
fn scan_missing_source_root_reports_not_found_without_pruning_tracks() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - A.mp3"), b"audio-a").expect("write track a");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let source_root = media.to_string_lossy().to_string();

    let first = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source_root.clone()],
        incremental: false,
    });
    assert!(first.ok, "first scan failed: {first:?}");
    assert_eq!(first.data.expect("first scan data").indexed, 1);
    let library = || {
        library_sources::show_only(&backend, vec![source_root.clone()], false, false);
        backend
            .browse_source_files(BrowseSourceFilesRequest {
                query: String::new(),
                limit: 50,
                ..Default::default()
            })
            .data
            .expect("library data")
            .items
    };
    let track_id = library()[0].id.clone();

    // The drive is unplugged: its folder is gone.
    let away = root.path().join("unplugged");
    fs::rename(&media, &away).expect("unplug media dir");

    let missing = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source_root.clone()],
        incremental: false,
    });
    assert!(missing.ok, "missing-root scan failed: {missing:?}");
    let missing_data = missing.data.expect("missing scan data");
    assert_eq!(missing_data.indexed, 0);
    assert_eq!(missing_data.updated, 0);
    assert_eq!(missing_data.removed, 0);
    assert!(
        missing_data
            .warnings
            .iter()
            .any(|w| w.message.contains(&source_root)),
        "the missing folder is logged: {:?}",
        missing_data.warnings
    );

    // Plugged back in, the library shows the same track again: the scan of
    // the missing root didn't prune it.
    fs::rename(&away, &media).expect("plug media dir back in");
    let tracks = library();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, track_id, "missing root must not prune tracks");
}

#[test]
fn scan_of_a_folder_nested_in_another_source_folder_indexes_its_files_once() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let nested = media.join("Sub");
    fs::create_dir_all(&nested).expect("create media dirs");
    fs::write(media.join("Artist - A.mp3"), b"audio-a").expect("write track a");
    fs::write(nested.join("Artist - B.mp3"), b"audio-b").expect("write track b");

    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    let added = backend.add_source_folders(AddSourceFoldersRequest {
        paths: vec![
            nested.to_string_lossy().to_string(),
            media.to_string_lossy().to_string(),
        ],
    });
    assert!(added.ok, "adding nested source folders failed: {added:?}");
    let scan = added
        .data
        .expect("add source folders")
        .scan
        .expect("the added folders' scan");
    assert_eq!(scan.indexed, 2);
    assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
}

#[test]
fn relocate_source_root_rewrites_paths_and_preserves_playlist_membership() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let nested = media.join("Artist");
    fs::create_dir_all(&nested).expect("create media dir");
    fs::write(nested.join("Artist - A.mp3"), b"audio-a").expect("write track a");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let old_root = media.to_string_lossy().to_string();

    // Adding the folder indexes it.
    library_sources::show_only(&backend, vec![old_root.clone()], false, false);
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search data");
    assert_eq!(tracks.total, 1);
    let track_id = tracks.items[0].id.clone();

    let playlist = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Crate".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data");
    library_sources::show_only(&backend, vec![old_root.clone()], false, false);
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist.data.playlist_id.clone()],
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

    let new_media = root.path().join("relocated");
    fs::rename(&media, &new_media).expect("move media dir");
    let new_root = new_media.to_string_lossy().to_string();
    // A file only the new folder has: relocating indexes it.
    fs::write(new_media.join("Artist - B.mp3"), b"audio-b").expect("write track b");

    let relocated = backend.relocate_source_root_with_progress(
        RelocateSourceRootRequest {
            old_root: old_root.clone(),
            new_root: new_root.clone(),
        },
        || {},
    );
    assert!(relocated.ok, "relocation failed: {relocated:?}");
    let relocated_data = relocated.data.expect("relocation data");
    assert_eq!(relocated_data.matched, 1);
    assert_eq!(relocated_data.updated, 1);
    assert_eq!(relocated_data.missing_at_new_root, 0);
    assert_eq!(relocated_data.conflicts, 0);
    assert_eq!(
        relocated_data.status_text,
        "Source relocated: 1 track path updated | indexed 1 new track"
    );

    library_sources::show_only(&backend, vec![new_root.clone()], false, false);
    let tracks_after = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search data after relocation");
    assert_eq!(tracks_after.total, 2);
    assert!(
        tracks_after
            .items
            .iter()
            .all(|track| track.file_path.starts_with(&new_root))
    );
    let moved = tracks_after
        .items
        .iter()
        .find(|track| track.id == track_id)
        .expect("the moved track keeps its id");
    assert!(moved.file_path.ends_with("Artist - A.mp3"));
    let found = tracks_after
        .items
        .iter()
        .find(|track| track.id != track_id)
        .expect("the new folder's own file");
    assert_ne!(found.id, found.file_path, "indexed, not only listed");

    let playlist_tracks = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist.data.playlist_id,
            ..Default::default()
        })
        .data
        .expect("playlist tracks data");
    assert_eq!(playlist_tracks.items.len(), 1);
    assert_eq!(playlist_tracks.items[0].id, track_id);
    assert!(playlist_tracks.items[0].file_path.starts_with(&new_root));
}

fn set_waveform_path(data_dir: &std::path::Path, file_name: &str, dat: &std::path::Path) {
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let updated = conn
        .execute(
            "UPDATE tracks SET waveform_peaks_path = ?1 WHERE file_path LIKE ?2",
            rusqlite::params![dat.to_string_lossy(), format!("%{file_name}")],
        )
        .expect("set waveform path");
    assert_eq!(updated, 1, "expected one track row for {file_name}");
}

fn waveform_path(data_dir: &std::path::Path, file_name: &str) -> Option<String> {
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.query_row(
        "SELECT waveform_peaks_path FROM tracks WHERE file_path LIKE ?1",
        rusqlite::params![format!("%{file_name}")],
        |row| row.get(0),
    )
    .expect("query waveform path")
}

/// Writes a bundle whose `.2EX` holds `chunks` (tag, payload), in order.
fn write_bundle(dat: &std::path::Path, chunks: &[(&[u8; 4], &[u8])]) {
    let mut twoex = common::empty_anlz_file();
    for (tag, payload) in chunks {
        twoex.extend_from_slice(*tag);
        twoex.extend_from_slice(&12u32.to_be_bytes());
        twoex.extend_from_slice(&(12 + payload.len() as u32).to_be_bytes());
        twoex.extend_from_slice(payload);
    }
    let len = twoex.len() as u32;
    twoex[8..12].copy_from_slice(&len.to_be_bytes());
    fs::create_dir_all(dat.parent().unwrap()).expect("create bundle dir");
    fs::write(dat, common::empty_anlz_file()).expect("write DAT");
    fs::write(dat.with_extension("EXT"), common::empty_anlz_file()).expect("write EXT");
    fs::write(dat.with_extension("2EX"), twoex).expect("write 2EX");
}

fn scan(backend: &BackendCommands, media: &std::path::Path) {
    let res = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(res.ok, "scan failed: {res:?}");
}

/// A scan leaves the analysis bundles of the tracks it still finds as they
/// are, the app's own cached ones and one on a USB stick alike.
#[test]
fn scan_leaves_the_analysis_bundles_of_present_tracks_alone() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for name in ["Cached.mp3", "Usb.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write track");
    }
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    scan(&backend, &media);

    let cached = data_dir
        .join("analysis")
        .join("waveforms")
        .join("0A1B2C3D.DAT");
    let usb = root
        .path()
        .join("usb/PIONEER/USBANLZ/P001/0000ABCD/ANLZ0000.DAT");
    write_bundle(&cached, &[(b"PPTH", b""), (b"PWV7", b"")]);
    write_bundle(&usb, &[(b"PPTH", b""), (b"PWV7", b"")]);
    set_waveform_path(&data_dir, "Cached.mp3", &cached);
    set_waveform_path(&data_dir, "Usb.mp3", &usb);

    scan(&backend, &media);

    for (name, dat) in [("Cached.mp3", &cached), ("Usb.mp3", &usb)] {
        for ext in ["DAT", "EXT", "2EX"] {
            assert!(dat.with_extension(ext).exists(), "{name} .{ext} deleted");
        }
        assert_eq!(
            waveform_path(&data_dir, name).as_deref(),
            Some(dat.to_string_lossy().as_ref())
        );
    }
}

#[test]
fn scan_removing_a_track_deletes_its_hashed_cache_bundle_unless_shared() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for name in ["Gone.mp3", "GoneShared.mp3", "Kept.mp3"] {
        fs::write(media.join(name), name.as_bytes()).expect("write track");
    }
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    scan(&backend, &media);

    let cache = data_dir.join("analysis").join("waveforms");
    let own = cache.join("11111111.DAT");
    let shared = cache.join("22222222.DAT");
    write_bundle(&own, &[(b"PWV6", b"")]);
    write_bundle(&shared, &[(b"PWV6", b"")]);
    set_waveform_path(&data_dir, "Gone.mp3", &own);
    set_waveform_path(&data_dir, "GoneShared.mp3", &shared);
    set_waveform_path(&data_dir, "Kept.mp3", &shared);

    fs::remove_file(media.join("Gone.mp3")).expect("remove Gone");
    fs::remove_file(media.join("GoneShared.mp3")).expect("remove GoneShared");
    scan(&backend, &media);

    for ext in ["DAT", "EXT", "2EX"] {
        assert!(
            !own.with_extension(ext).exists(),
            "orphaned .{ext} not deleted"
        );
        assert!(shared.with_extension(ext).exists(), "shared .{ext} deleted");
    }
}

// A rescan opens only the files whose size or date changed: an unchanged
// file keeps what its row holds, an edited one is read again.
#[test]
fn rescan_reads_only_files_whose_size_or_date_changed() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    let track = media.join("Artist - Title.mp3");
    fs::write(&track, b"audio-a").expect("write track");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let title = || -> String {
        db.query_row("SELECT title FROM tracks", [], |row| row.get(0))
            .expect("track title")
    };
    assert_eq!(title(), "Title");
    // What the row holds, unlike the file: kept while the file is unchanged.
    db.execute("UPDATE tracks SET title = 'Stored'", [])
        .expect("change the row");
    let rescan = || {
        let scan = backend.scan_library(ScanLibraryRequest {
            source_roots: vec![media.to_string_lossy().to_string()],
            incremental: false,
        });
        assert!(scan.ok, "rescan failed: {scan:?}");
    };
    rescan();
    assert_eq!(title(), "Stored");

    let edited = fs::metadata(&track)
        .expect("metadata")
        .modified()
        .expect("date")
        + std::time::Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&track)
        .expect("open track")
        .set_modified(edited)
        .expect("date the edit");
    rescan();
    assert_eq!(title(), "Title");
}

// After a restart the library lists a folder from its tracks at once; the
// background walk then drops a file deleted meanwhile and adds a new one.
#[test]
fn a_restart_lists_the_library_from_its_tracks_and_walks_in_the_background() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Kept.mp3"), b"audio-a").expect("write kept");
    fs::write(media.join("Artist - Deleted.mp3"), b"audio-b").expect("write deleted");
    let data_dir = root.path().join("data");
    {
        let backend = BackendCommands::new(&data_dir).expect("create backend");
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
    }
    // While the app was closed.
    fs::remove_file(media.join("Artist - Deleted.mp3")).expect("delete");
    fs::write(media.join("Artist - New.mp3"), b"audio-c").expect("write new");

    let backend = BackendCommands::new(&data_dir).expect("restart backend");
    let (changed, wait) = std::sync::mpsc::channel();
    let changed = std::sync::Mutex::new(changed);
    backend.set_listing_changed_sink(std::sync::Arc::new(move || {
        let _ = changed.lock().unwrap().send(());
    }));
    let titles = || {
        let mut titles = backend
            .browse_source_files(BrowseSourceFilesRequest {
                limit: 10,
                ..Default::default()
            })
            .data
            .expect("browse")
            .items
            .into_iter()
            .map(|track| track.title)
            .collect::<Vec<_>>();
        titles.sort();
        titles
    };
    assert_eq!(titles(), ["Deleted", "Kept"]);
    wait.recv_timeout(std::time::Duration::from_secs(30))
        .expect("the walk changes the listing");
    // A partial post may come first: the walk's end leaves exactly these.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while titles() != ["Kept", "New"] && std::time::Instant::now() < deadline {
        let _ = wait.recv_timeout(std::time::Duration::from_secs(1));
    }
    assert_eq!(titles(), ["Kept", "New"]);
}

// Analyze Library's scan takes a folder walked this run as its listing has
// it: a file the listing hasn't seen waits for the focus check (or the next
// start), and a folder not walked yet this run is walked by the scan.
#[test]
fn an_incremental_scan_takes_the_folder_as_listed() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - A.mp3"), b"audio-a").expect("write a");
    let data_dir = root.path().join("data");
    let roots = vec![media.to_string_lossy().to_string()];
    let rows = || -> i64 {
        rusqlite::Connection::open(data_dir.join("backend.db"))
            .expect("open db")
            .query_row("SELECT COUNT(*) FROM tracks", [], |row| row.get(0))
            .expect("count tracks")
    };
    let incremental_scan = |backend: &BackendCommands| {
        let scan = backend.scan_library(ScanLibraryRequest {
            source_roots: Vec::new(),
            incremental: true,
        });
        assert!(scan.ok, "scan failed: {scan:?}");
    };
    {
        let backend = BackendCommands::new(&data_dir).expect("create backend");
        library_sources::show_only(&backend, roots.clone(), false, false);
        assert_eq!(rows(), 1);

        fs::write(media.join("Artist - B.mp3"), b"audio-b").expect("write b");
        incremental_scan(&backend);
        assert_eq!(rows(), 1, "not listed yet: the folder isn't walked");

        library_sources::refresh_after_outside_change(&backend);
        incremental_scan(&backend);
        assert_eq!(rows(), 2, "the focus check listed it");
    }

    // Written while the app was closed: the next run's scan walks the folder.
    fs::write(media.join("Artist - C.mp3"), b"audio-c").expect("write c");
    let backend = BackendCommands::new(&data_dir).expect("restart backend");
    incremental_scan(&backend);
    assert_eq!(rows(), 3);
}

// A file deleted while the app runs: the focus check takes it off the library
// list, and Analyze Library's scan then removes its track, or moves the track
// to a copy of the file that is still there.
#[test]
fn a_file_deleted_while_the_app_runs_goes_at_the_next_incremental_scan() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(media.join("Backup")).expect("create media dir");
    fs::create_dir_all(media.join("Album")).expect("create album dir");
    fs::write(media.join("Artist - Kept.mp3"), b"audio-a").expect("write kept");
    fs::write(media.join("Artist - Deleted.mp3"), b"audio-b").expect("write deleted");
    fs::write(media.join("Artist - Copied.mp3"), b"audio-c").expect("write copied");
    fs::write(media.join("Backup/Artist - Copied.mp3"), b"audio-c").expect("write copy");
    fs::write(media.join("Album/Artist - Album.mp3"), b"audio-d").expect("write album track");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    // Each track's title, id and file.
    let rows = || -> Vec<(String, String, String)> {
        let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
        let mut stmt = db
            .prepare("SELECT title, id, file_path FROM tracks ORDER BY title")
            .expect("prepare");
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    };
    let titles = |rows: &[(String, String, String)]| {
        rows.iter().map(|row| row.0.clone()).collect::<Vec<_>>()
    };
    let before = rows();
    assert_eq!(titles(&before), ["Album", "Copied", "Deleted", "Kept"]);
    let copied = before[1].clone();
    let copy = if copied.2.contains("Backup") {
        media.join("Artist - Copied.mp3")
    } else {
        media.join("Backup/Artist - Copied.mp3")
    };

    fs::remove_file(media.join("Artist - Deleted.mp3")).expect("delete file");
    fs::remove_file(&copied.2).expect("delete the copied track's file");
    fs::remove_dir_all(media.join("Album")).expect("delete folder");
    library_sources::refresh_after_outside_change(&backend);
    let listed = backend
        .browse_source_files(BrowseSourceFilesRequest {
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("browse")
        .items
        .into_iter()
        .map(|track| track.title)
        .collect::<Vec<_>>();
    assert!(
        !listed.contains(&"Deleted".to_string()) && !listed.contains(&"Album".to_string()),
        "gone from the list at once: {listed:?}"
    );

    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: Vec::new(),
        incremental: true,
    });
    assert_eq!(scan.data.expect("scan").removed, 2);
    let after = rows();
    assert_eq!(titles(&after), ["Copied", "Kept"]);
    assert_eq!(after[0].1, copied.1, "the same track");
    assert_eq!(after[0].2, copy.to_string_lossy(), "on its copy");
}

// A removed folder's tracks are kept: adding the folder again brings each
// unchanged one back as it was, with its analysis, cues and playlist places.
#[test]
fn adding_a_removed_folder_again_brings_its_tracks_back() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Kept.mp3"), b"audio-a").expect("write kept");
    fs::write(media.join("Artist - Changed.mp3"), b"audio-b").expect("write changed");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let folder = media.to_string_lossy().to_string();
    let add = || {
        let added = backend.add_source_folders(AddSourceFoldersRequest {
            paths: vec![folder.clone()],
        });
        assert!(added.ok, "add folder: {added:?}");
    };
    add();
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let id_of = |title: &str| -> Option<String> {
        db.query_row("SELECT id FROM tracks WHERE title = ?1", [title], |row| {
            row.get(0)
        })
        .ok()
    };
    let kept_id = id_of("Kept").expect("kept track");
    let changed_id = id_of("Changed").expect("changed track");
    db.execute("UPDATE tracks SET bpm = 128.5 WHERE id = ?1", [&kept_id])
        .expect("analysis");
    db.execute(
        "INSERT INTO track_cues (id, track_id, position_ms, created_at, updated_at)
         VALUES ('cue-1', ?1, 1000, 'now', 'now')",
        [&kept_id],
    )
    .expect("cue");
    let playlist = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Set".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist.clone()],
        track_ids: vec![kept_id.clone(), changed_id.clone()],
        ..Default::default()
    });
    assert!(added.ok, "add to playlist: {added:?}");
    let playlist_ids = || -> Vec<String> {
        backend
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: playlist.clone(),
                limit: 10,
                ..Default::default()
            })
            .data
            .expect("playlist tracks")
            .items
            .into_iter()
            .map(|track| track.id)
            .collect()
    };

    let removed = backend.remove_source_folder(RemoveSourceFolderRequest {
        path: folder.clone(),
    });
    assert_eq!(removed.data.expect("remove folder").removed, 2);
    assert!(playlist_ids().is_empty());
    assert_eq!(id_of("Kept"), None);

    // While it was out, one file changed: that one comes back as a new track.
    fs::write(media.join("Artist - Changed.mp3"), b"audio-b, edited").expect("edit");
    add();
    assert_eq!(id_of("Kept").as_deref(), Some(kept_id.as_str()));
    let bpm: f64 = db
        .query_row("SELECT bpm FROM tracks WHERE id = ?1", [&kept_id], |row| {
            row.get(0)
        })
        .expect("bpm");
    assert_eq!(bpm, 128.5);
    let cues: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM track_cues WHERE track_id = ?1",
            [&kept_id],
            |row| row.get(0),
        )
        .expect("cues");
    assert_eq!(cues, 1);
    assert_eq!(playlist_ids(), vec![kept_id]);
    assert_ne!(id_of("Changed"), Some(changed_id));
}

// Removing a folder and adding it again keeps the promised number of playlist
// memberships, including repeated copies of one track.
#[test]
fn adding_a_removed_folder_again_keeps_repeated_playlist_memberships() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Repeated.mp3"), b"audio-a").expect("write track");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let folder = media.to_string_lossy().to_string();
    let add_folder = || {
        let added = backend.add_source_folders(AddSourceFoldersRequest {
            paths: vec![folder.clone()],
        });
        assert!(added.ok, "add folder: {added:?}");
    };
    add_folder();
    let track_id: String = rusqlite::Connection::open(data_dir.join("backend.db"))
        .expect("open db")
        .query_row("SELECT id FROM tracks LIMIT 1", [], |row| row.get(0))
        .expect("track id");
    let playlist = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Set".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    let candidate = AddTrackCandidate {
        track_id: Some(track_id.clone()),
        local_track_id: Some(track_id.clone()),
        ..Default::default()
    };
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist.clone()],
        tracks: vec![candidate.clone(), candidate],
        ..Default::default()
    });
    assert!(added.ok, "add repeated copies: {added:?}");
    let playlist_ids = || -> Vec<String> {
        backend
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: playlist.clone(),
                limit: 10,
                ..Default::default()
            })
            .data
            .expect("playlist tracks")
            .items
            .into_iter()
            .map(|track| track.id)
            .collect()
    };
    assert_eq!(playlist_ids(), vec![track_id.clone(), track_id.clone()]);

    let removed = backend.remove_source_folder(RemoveSourceFolderRequest {
        path: folder.clone(),
    });
    assert_eq!(removed.data.expect("remove folder").removed, 1);
    assert!(playlist_ids().is_empty());

    add_folder();
    assert_eq!(playlist_ids(), vec![track_id.clone(), track_id]);
}

// A month after the removal the kept tracks go for good, with the cached
// analysis files nothing else uses.
#[test]
fn a_removed_folders_tracks_go_for_good_a_month_later() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Gone.mp3"), b"audio-a").expect("write track");
    let data_dir = root.path().join("data");
    let folder = media.to_string_lossy().to_string();
    let bundle = data_dir
        .join("analysis")
        .join("waveforms")
        .join("33333333.DAT");
    {
        let backend = BackendCommands::new(&data_dir).expect("create backend");
        let added = backend.add_source_folders(AddSourceFoldersRequest {
            paths: vec![folder.clone()],
        });
        assert!(added.ok, "add folder: {added:?}");
        write_bundle(&bundle, &[(b"PWV6", b"")]);
        set_waveform_path(&data_dir, "Artist - Gone.mp3", &bundle);
        let removed = backend.remove_source_folder(RemoveSourceFolderRequest { path: folder });
        assert_eq!(removed.data.expect("remove folder").removed, 1);
    }
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let kept = || -> i64 {
        db.query_row("SELECT COUNT(*) FROM removed_tracks", [], |row| row.get(0))
            .expect("count kept")
    };
    // Kept while it's fresh: a restart leaves it and its analysis.
    drop(BackendCommands::new(&data_dir).expect("restart"));
    assert_eq!(kept(), 1);
    assert!(bundle.exists());

    db.execute(
        "UPDATE removed_tracks SET removed_at = '2000-01-01T00:00:00+00:00'",
        [],
    )
    .expect("age it");
    drop(BackendCommands::new(&data_dir).expect("restart"));
    assert_eq!(kept(), 0);
    assert!(!bundle.exists());
}

// A copy of a kept track's file sorts before it ("-" before "."): adding the
// folder again still brings the track back with the copy as its copy, not
// the copy as a second, new track.
#[test]
fn a_kept_tracks_copy_met_first_stays_a_copy() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist - Title.mp3"), b"audio-a").expect("write track");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let folder = media.to_string_lossy().to_string();
    let add = || {
        let added = backend.add_source_folders(AddSourceFoldersRequest {
            paths: vec![folder.clone()],
        });
        assert!(added.ok, "add folder: {added:?}");
    };
    add();
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let track_id: String = db
        .query_row("SELECT id FROM tracks", [], |row| row.get(0))
        .expect("track");
    let removed = backend.remove_source_folder(RemoveSourceFolderRequest {
        path: folder.clone(),
    });
    assert_eq!(removed.data.expect("remove folder").removed, 1);

    fs::copy(
        media.join("Artist - Title.mp3"),
        media.join("Artist - Title-1.mp3"),
    )
    .expect("copy track");
    add();
    let tracks: Vec<String> = db
        .prepare("SELECT id FROM tracks")
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("tracks");
    assert_eq!(tracks, vec![track_id.clone()]);
    let copy_of: String = db
        .query_row(
            "SELECT track_id FROM track_file_copies WHERE file_path LIKE '%Title-1.mp3'",
            [],
            |row| row.get(0),
        )
        .expect("copy row");
    assert_eq!(copy_of, track_id);
}
