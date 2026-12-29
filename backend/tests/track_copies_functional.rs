//! A track is its audio, not one path: byte-identical copies of its file in
//! other source folders are recorded as its copies, show the track when only
//! their folder is shown, and take the track's place when its own file goes.
//! Driven through the commands the library UI calls.

mod common;
mod library_sources;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, BrowseSourceFilesRequest, CreatePlaylistRequest,
    GetPlaylistTracksRequest, RelocateSourceRootRequest, RemoveSourceFolderRequest,
    ResolvePlaybackSourceRequest, SaveTrackAnalysisEditsRequest, ScanLibraryRequest,
};
use backend::service::BackendService;
use lofty::config::WriteOptions;
use lofty::id3::v2::Id3v2Tag;
use lofty::tag::{Accessor, TagExt};
use std::collections::BTreeSet;
use tempfile::{TempDir, tempdir};

/// A library with source folders `A` and `B` holding the same file:
/// `A/Artist - Song.mp3` (the track's own, first by path) and its copy
/// `B/Artist - Song.mp3`.
struct Library {
    root: TempDir,
    svc: BackendService,
}

impl Library {
    fn new() -> Self {
        let root = tempdir().expect("temp root");
        for folder in ["A", "B"] {
            let file = root.path().join(folder).join("Artist - Song.mp3");
            fs::create_dir_all(file.parent().unwrap()).expect("create folder");
            fs::write(&file, b"identical audio bytes").expect("write track");
        }
        let svc = BackendService::new(root.path().join("data")).expect("create service");
        let library = Self { root, svc };
        library_sources::show_only(&library.svc, library.folders(&["A", "B"]), false, false);
        library
    }

    fn folder(&self, name: &str) -> String {
        self.root.path().join(name).to_string_lossy().to_string()
    }

    /// A library whose source folders hold `files` (paths relative to the
    /// root), all byte-identical to one MP3 tagged `Test Artist` / `Test
    /// Album` / `Test Track 1` / track 1. Tagged once, then copied, so the
    /// bytes really are the same.
    fn tagged(files: &[&str]) -> Self {
        let root = tempdir().expect("temp root");
        let template = root.path().join("tagged.mp3");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/noart/track_no_art.mp3"),
            &template,
        )
        .expect("copy fixture");
        let mut tag = Id3v2Tag::new();
        tag.set_title("Test Track 1".to_string());
        tag.set_artist("Test Artist".to_string());
        tag.set_album("Test Album".to_string());
        tag.set_track(1);
        tag.save_to_path(&template, WriteOptions::default())
            .expect("write tags");
        for file in files {
            let target = root.path().join(file);
            fs::create_dir_all(target.parent().unwrap()).expect("create folder");
            fs::copy(&template, &target).expect("write track");
        }
        let svc = BackendService::new(root.path().join("data")).expect("create service");
        let library = Self { root, svc };
        let folders = files
            .iter()
            .filter_map(|file| file.split('/').next())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        library_sources::show_only(&library.svc, library.folders(&folders), false, false);
        library
    }

    fn at(&self, relative: &str) -> String {
        self.root
            .path()
            .join(relative)
            .to_string_lossy()
            .to_string()
    }

    /// Another byte-identical copy, met by the next scan.
    fn write_copy(&self, relative: &str) {
        let target = self.root.path().join(relative);
        fs::create_dir_all(target.parent().unwrap()).expect("create folder");
        fs::copy(self.root.path().join("tagged.mp3"), &target).expect("write copy");
    }

    fn folders(&self, names: &[&str]) -> Vec<String> {
        names.iter().map(|name| self.folder(name)).collect()
    }

    fn file(&self, folder: &str) -> PathBuf {
        self.root.path().join(folder).join("Artist - Song.mp3")
    }

    fn path(&self, folder: &str) -> String {
        self.file(folder).to_string_lossy().to_string()
    }

    fn scan(&self) {
        self.svc
            .scan_library(ScanLibraryRequest {
                source_roots: Vec::new(),
                incremental: false,
            })
            .expect("scan");
    }

    fn incremental_scan(&self) {
        self.svc
            .scan_library(ScanLibraryRequest {
                source_roots: Vec::new(),
                incremental: true,
            })
            .expect("incremental scan");
    }

    /// (id, file path) of every row the library shows with only `folders`.
    fn shown(&self, folders: &[&str]) -> Vec<(String, String)> {
        library_sources::show_only(&self.svc, self.folders(folders), false, false);
        let mut rows = self
            .svc
            .browse_source_files(BrowseSourceFilesRequest {
                query: String::new(),
                limit: 50,
                ..Default::default()
            })
            .expect("browse")
            .items
            .into_iter()
            .map(|track| (track.id, track.file_path))
            .collect::<Vec<_>>();
        rows.sort();
        rows
    }

    /// (id, file path) of every track in the library.
    fn tracks(&self) -> Vec<(String, String)> {
        let conn = self.svc.db.connect().expect("connect");
        let mut stmt = conn
            .prepare("SELECT id, file_path FROM tracks ORDER BY file_path")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// (copy path, track id) of every recorded copy.
    fn copies(&self) -> Vec<(String, String)> {
        let conn = self.svc.db.connect().expect("connect");
        let mut stmt = conn
            .prepare("SELECT file_path, track_id FROM track_file_copies ORDER BY file_path")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn only_track(&self) -> String {
        let tracks = self.tracks();
        assert_eq!(tracks.len(), 1, "one track for the two files: {tracks:?}");
        tracks[0].0.clone()
    }

    /// The track gets a BPM of its own and a place in a playlist: what must
    /// survive its file moving to a copy.
    fn give_it_data(&self, track_id: &str) -> String {
        let saved = self
            .svc
            .save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
                track_id: track_id.to_string(),
                first_beat_ms: None,
                cues: None,
                bpm: Some(128.0),
                key: None,
            })
            .expect("save bpm");
        assert_eq!(saved.track.bpm, Some(128.0));
        let playlist_id = self
            .svc
            .create_playlist(CreatePlaylistRequest {
                name: "Set".to_string(),
                folder_id: None,
            })
            .expect("create playlist")
            .playlist_id;
        self.svc
            .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.clone()],
                track_ids: vec![track_id.to_string()],
                ..Default::default()
            })
            .expect("add to playlist");
        playlist_id
    }

    fn bpm_and_playlist(&self, track_id: &str, playlist_id: &str) -> (Option<f64>, bool) {
        let conn = self.svc.db.connect().expect("connect");
        conn.query_row(
            "SELECT bpm, EXISTS(SELECT 1 FROM playlist_tracks
                                WHERE playlist_id = ?2 AND track_id = tracks.id)
             FROM tracks WHERE id = ?1",
            [track_id, playlist_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("track row")
    }

    /// Gives the track a real analysis bundle and the fields that make it
    /// `analysis_ready`.
    fn give_it_analysis_bundle(&self, track_id: &str) -> PathBuf {
        let data_dir = self.root.path().join("data");
        let bundle = common::seed_test_analysis_bundle(&data_dir, track_id);
        let conn = self.svc.db.connect().expect("connect");
        conn.execute(
            "UPDATE tracks SET waveform_peaks_path = ?1, duration_ms = 180000 WHERE id = ?2",
            rusqlite::params![bundle.to_string_lossy().to_string(), track_id],
        )
        .expect("seed analysis bundle");
        bundle
    }

    fn waveform_peaks_path(&self, track_id: &str) -> Option<String> {
        let conn = self.svc.db.connect().expect("connect");
        conn.query_row(
            "SELECT waveform_peaks_path FROM tracks WHERE id = ?1",
            [track_id],
            |row| row.get(0),
        )
        .expect("track row")
    }

    fn browse_track(&self, track_id: &str) -> backend::models::Track {
        self.svc
            .browse_source_files(BrowseSourceFilesRequest {
                query: String::new(),
                limit: 50,
                ..Default::default()
            })
            .expect("browse")
            .items
            .into_iter()
            .find(|track| track.id == track_id)
            .expect("track in browse")
    }

    fn playlist(&self, playlist_id: &str) -> backend::models::GetPlaylistTracksData {
        self.svc
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: playlist_id.to_string(),
                ..Default::default()
            })
            .expect("playlist tracks")
    }

    fn remove_folder(&self, name: &str) -> usize {
        self.svc
            .remove_source_folder(RemoveSourceFolderRequest {
                path: self.folder(name),
            })
            .expect("remove folder")
            .removed
    }
}

fn assert_bundle_intact(dat: &Path) {
    for path in [
        dat.to_path_buf(),
        dat.with_extension("EXT"),
        dat.with_extension("2EX"),
    ] {
        assert!(
            path.is_file(),
            "analysis bundle file missing: {}",
            path.display()
        );
    }
}

/// Rewrites a file's bytes keeping its size and modification time, as a tag
/// editor that pads in place and keeps the time can.
fn edit_in_place(path: &Path) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    fs::write(path, b"different audio bytes").expect("rewrite");
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn the_scan_records_a_copy_and_either_folder_shows_the_track() {
    let lib = Library::new();
    let id = lib.only_track();
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("A"))]);
    assert_eq!(lib.copies(), vec![(lib.path("B"), id.clone())]);

    assert_eq!(lib.shown(&["A"]), vec![(id.clone(), lib.path("A"))]);
    assert_eq!(
        lib.shown(&["B"]),
        vec![(id.clone(), lib.path("B"))],
        "only the copy's folder shown: the track, at the copy"
    );
    assert_eq!(lib.shown(&["A", "B"]), vec![(id.clone(), lib.path("A"))]);

    // A rescan knows the copy; still one track.
    lib.scan();
    assert_eq!(lib.only_track(), id);
    assert_eq!(lib.copies(), vec![(lib.path("B"), id)]);
}

/// The library list's "N copies (size)" next to its counts: the listed files
/// it leaves out as identical copies, recorded by a scan or found by the
/// listing, but not the copy a track shows at.
#[test]
fn the_library_counts_the_copies_it_leaves_out() {
    let lib = Library::new();
    let copies_text = |folders: &[&str]| {
        library_sources::show_only(&lib.svc, lib.folders(folders), false, false);
        lib.svc
            .browse_source_files(BrowseSourceFilesRequest {
                query: String::new(),
                limit: 50,
                ..Default::default()
            })
            .expect("browse")
            .list_copies_text
    };
    let one_copy = |text: Option<String>| text.is_some_and(|text| text.starts_with("1 copy ("));

    // B's file, a recorded copy, is left out while A's file shows the track.
    assert!(one_copy(copies_text(&["A", "B"])));
    assert_eq!(copies_text(&["A"]), None);
    assert_eq!(copies_text(&["B"]), None, "the track shows at B's file");

    // A copy the listing finds before any scan records it counts too, and
    // the Event Log gets both.
    fs::write(
        lib.root.path().join("B").join("Song again.mp3"),
        b"identical audio bytes",
    )
    .expect("write another copy");
    library_sources::refresh_after_outside_change(&lib.svc);
    let text = copies_text(&["A", "B"]).expect("copies text");
    assert!(text.starts_with("2 copies ("), "{text}");
    assert_eq!(lib.svc.log_library_copies().expect("log copies"), 2);
}

#[test]
fn a_row_shown_at_a_copy_plays_the_copy() {
    let lib = Library::new();
    let id = lib.only_track();
    let resolve = |file_path: String| {
        lib.svc
            .resolve_playback_source(ResolvePlaybackSourceRequest {
                title: "Song".to_string(),
                artist: "Artist".to_string(),
                album: None,
                bpm: None,
                file_path: Some(file_path),
                file_size_bytes: None,
                track_id: Some(id.clone()),
            })
            .expect("resolve")
    };
    let copy = resolve(lib.path("B"));
    assert_eq!(copy.resolved_path, Some(lib.path("B")));
    assert_eq!(copy.track_id.as_deref(), Some(id.as_str()));
    assert_eq!(resolve(lib.path("A")).resolved_path, Some(lib.path("A")));
}

#[test]
fn removing_the_tracks_folder_moves_the_track_to_its_copy() {
    let lib = Library::new();
    let id = lib.only_track();
    let playlist = lib.give_it_data(&id);

    assert_eq!(lib.remove_folder("A"), 0, "nothing removed");
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("B"))]);
    assert_eq!(lib.bpm_and_playlist(&id, &playlist), (Some(128.0), true));
    assert!(
        lib.copies().is_empty(),
        "the copy is the track's own file now"
    );
}

#[test]
fn a_copy_found_by_the_listing_takes_the_tracks_place_when_its_file_goes() {
    let lib = Library::new();
    // First scan sees only A, so B is not recorded as a copy yet.
    fs::remove_file(lib.file("B")).expect("hide the copy from the first scan");
    lib.scan();
    let id = lib.only_track();
    let playlist = lib.give_it_data(&id);
    let bundle = lib.give_it_analysis_bundle(&id);
    assert!(lib.copies().is_empty(), "B has not been seen yet");

    // The listing is the first to see the copy made after the scan.
    fs::copy(lib.file("A"), lib.file("B")).expect("write the copy");
    library_sources::refresh_after_outside_change(&lib.svc);
    lib.shown(&["A", "B"]);
    assert_eq!(lib.copies(), vec![(lib.path("B"), id.clone())]);

    // Deleting A's file and returning to the app: the focus check lists the
    // track at B, and Analyze Library's incremental scan keeps it there.
    fs::remove_file(lib.file("A")).expect("delete the track's file");
    library_sources::refresh_after_outside_change(&lib.svc);
    assert_eq!(lib.shown(&["A", "B"]), vec![(id.clone(), lib.path("B"))]);
    lib.incremental_scan();
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("B"))]);
    assert_eq!(lib.bpm_and_playlist(&id, &playlist), (Some(128.0), true));
    assert_eq!(
        lib.waveform_peaks_path(&id),
        Some(bundle.to_string_lossy().to_string())
    );
    assert_bundle_intact(&bundle);
    let track = lib.browse_track(&id);
    assert_eq!(track.file_path, lib.path("B"));
    assert!(track.analysis_ready);
    let playlist_data = lib.playlist(&playlist);
    assert_eq!(playlist_data.unanalyzed_count, 0);
    assert_eq!(playlist_data.total, 1);
    assert_eq!(playlist_data.items[0].id, id);
    assert!(playlist_data.items[0].analysis_ready);
}

#[test]
fn deleting_a_copy_found_by_the_listing_keeps_the_track_at_its_own_file() {
    let lib = Library::new();
    fs::remove_file(lib.file("B")).expect("hide the copy from the first scan");
    lib.scan();
    let id = lib.only_track();
    let playlist = lib.give_it_data(&id);
    let bundle = lib.give_it_analysis_bundle(&id);

    fs::copy(lib.file("A"), lib.file("B")).expect("write the copy");
    library_sources::refresh_after_outside_change(&lib.svc);
    lib.shown(&["A", "B"]);
    assert_eq!(lib.copies(), vec![(lib.path("B"), id.clone())]);

    fs::remove_file(lib.file("B")).expect("delete the copy");
    library_sources::refresh_after_outside_change(&lib.svc);
    lib.incremental_scan();
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("A"))]);
    assert!(lib.copies().is_empty());
    assert_eq!(lib.bpm_and_playlist(&id, &playlist), (Some(128.0), true));
    assert_eq!(
        lib.waveform_peaks_path(&id),
        Some(bundle.to_string_lossy().to_string())
    );
    assert_bundle_intact(&bundle);
    assert!(lib.browse_track(&id).analysis_ready);
    let playlist_data = lib.playlist(&playlist);
    assert_eq!(playlist_data.unanalyzed_count, 0);
    assert_eq!(playlist_data.total, 1);
    assert!(playlist_data.items[0].analysis_ready);
}

#[test]
fn a_deleted_track_file_moves_the_track_to_its_copy_on_the_next_scan() {
    let lib = Library::new();
    let id = lib.only_track();
    let playlist = lib.give_it_data(&id);

    fs::remove_file(lib.file("A")).expect("delete the track's file");
    lib.scan();
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("B"))]);
    assert_eq!(lib.bpm_and_playlist(&id, &playlist), (Some(128.0), true));
}

#[test]
fn a_copy_edited_in_place_does_not_take_the_tracks_place() {
    let lib = Library::new();
    let id = lib.only_track();
    edit_in_place(&lib.file("B"));

    assert_eq!(lib.remove_folder("A"), 1, "no copy to move to: removed");
    assert!(!lib.tracks().iter().any(|(track, _)| *track == id));
    assert!(lib.copies().is_empty());
}

#[test]
fn a_changed_track_file_drops_its_copies() {
    let lib = Library::new();
    let id = lib.only_track();
    // The track's own file is retagged: a new modification time, other bytes.
    let file = lib.file("A");
    fs::write(&file, b"retagged audio bytes!").expect("retag");
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();

    lib.scan();
    let tracks = lib.tracks();
    assert_eq!(tracks.len(), 2, "different files now: {tracks:?}");
    assert!(tracks.contains(&(id, lib.path("A"))));
    assert!(lib.copies().is_empty());
}

#[test]
fn relocating_a_copys_folder_moves_the_copy() {
    let lib = Library::new();
    let id = lib.only_track();
    fs::rename(lib.root.path().join("B"), lib.root.path().join("C")).expect("move folder");

    lib.svc
        .relocate_source_root_with_progress(
            RelocateSourceRootRequest {
                old_root: lib.folder("B"),
                new_root: lib.folder("C"),
            },
            || {},
        )
        .expect("relocate");
    assert_eq!(lib.copies(), vec![(lib.path("C"), id.clone())]);
    assert_eq!(lib.shown(&["C"]), vec![(id, lib.path("C"))]);
}

#[test]
fn merged_identical_tracks_keep_analysis_and_a_later_promotion_keeps_it_too() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let (a, b) = (root.path().join("A/x.mp3"), root.path().join("B/x.mp3"));
    for (path, bytes) in [(&a, b"audio bytes one"), (&b, b"audio bytes two")] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let svc = BackendService::new(&data_dir).expect("create service");
    let folders = ["A", "B"].map(|name| root.path().join(name).to_string_lossy().to_string());
    library_sources::show_only(&svc, folders.to_vec(), false, false);
    svc.scan_library(ScanLibraryRequest {
        source_roots: Vec::new(),
        incremental: false,
    })
    .expect("first scan");

    let conn = svc.db.connect().unwrap();
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT id, file_path FROM tracks ORDER BY file_path")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows.len(), 2, "different files first: {rows:?}");
    let a_id = rows
        .iter()
        .find(|(_, path)| path == &a.to_string_lossy())
        .unwrap()
        .0
        .clone();
    let b_id = rows
        .iter()
        .find(|(_, path)| path == &b.to_string_lossy())
        .unwrap()
        .0
        .clone();

    // Both tracks are analyzed with their own valid bundle and in a playlist.
    let bundle_a = common::seed_test_analysis_bundle(&data_dir, &a_id);
    let bundle_b = common::seed_test_analysis_bundle(&data_dir, &b_id);
    for (id, bundle, bpm) in [(&a_id, &bundle_a, 120.0), (&b_id, &bundle_b, 128.0)] {
        conn.execute(
            "UPDATE tracks SET waveform_peaks_path = ?1, duration_ms = 180000, bpm = ?2 WHERE id = ?3",
            rusqlite::params![bundle.to_string_lossy().to_string(), bpm, id],
        )
        .unwrap();
    }
    let playlist_id = svc
        .create_playlist(CreatePlaylistRequest {
            name: "Merge".to_string(),
            folder_id: None,
        })
        .expect("create playlist")
        .playlist_id;
    svc.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![a_id.clone(), b_id.clone()],
        ..Default::default()
    })
    .expect("add to playlist");

    // Made identical after both became tracks: the next scan merges them.
    fs::write(&a, b"audio bytes two").unwrap();
    let edited = fs::metadata(&a).unwrap().modified().unwrap() + Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(edited)
        .unwrap();
    svc.scan_library(ScanLibraryRequest {
        source_roots: Vec::new(),
        incremental: false,
    })
    .expect("merge scan");

    let tracks: Vec<(String, String, Option<String>)> = conn
        .prepare("SELECT id, file_path, waveform_peaks_path FROM tracks")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(tracks.len(), 1, "identical tracks merged: {tracks:?}");
    let (kept_id, kept_path, kept_waveform) = tracks[0].clone();
    let kept_bundle = PathBuf::from(kept_waveform.expect("kept bundle"));
    assert_bundle_intact(&kept_bundle);
    let copy: (String, String) = conn
        .query_row(
            "SELECT file_path, track_id FROM track_file_copies",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("one copy");
    let other_path = if kept_path == a.to_string_lossy() {
        b.to_string_lossy().to_string()
    } else {
        a.to_string_lossy().to_string()
    };
    assert_eq!(copy, (other_path.clone(), kept_id.clone()));
    let playlist_data = svc
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id: playlist_id.clone(),
            ..Default::default()
        })
        .expect("playlist tracks");
    assert_eq!(playlist_data.unanalyzed_count, 0);
    assert_eq!(playlist_data.total, 2);
    assert!(
        playlist_data
            .items
            .iter()
            .all(|track| track.id == kept_id && track.analysis_ready)
    );

    // Deleting the surviving file promotes the track to the recorded copy,
    // with the same bundle and analysis.
    fs::remove_file(&kept_path).expect("delete the surviving file");
    library_sources::refresh_after_outside_change(&svc);
    svc.scan_library(ScanLibraryRequest {
        source_roots: Vec::new(),
        incremental: true,
    })
    .expect("promotion scan");
    let tracks: Vec<(String, String, Option<String>)> = conn
        .prepare("SELECT id, file_path, waveform_peaks_path FROM tracks")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        tracks,
        vec![(
            kept_id.clone(),
            other_path,
            Some(kept_bundle.to_string_lossy().to_string())
        )]
    );
    assert_bundle_intact(&kept_bundle);
    let playlist_data = svc
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            ..Default::default()
        })
        .expect("playlist tracks after promotion");
    assert_eq!(playlist_data.unanalyzed_count, 0);
    assert_eq!(playlist_data.total, 2);
    assert!(
        playlist_data
            .items
            .iter()
            .all(|track| track.id == kept_id && track.analysis_ready)
    );
}

/// The file the tags were written for wins: the stick file gets that name and
/// the other path stays behind as a copy.
#[test]
fn a_better_named_file_takes_the_tracks_place() {
    let lib = Library::tagged(&[
        "Copies/copy of track 1.mp3",
        "Test Artist - Test Album/01 - Test Track 1.mp3",
    ]);
    // "Copies" sorts first, so the badly named file becomes the track first.
    lib.scan();
    let id = lib.only_track();
    let good = lib.at("Test Artist - Test Album/01 - Test Track 1.mp3");

    assert_eq!(lib.tracks(), vec![(id.clone(), good.clone())]);
    assert_eq!(
        lib.copies(),
        vec![(lib.at("Copies/copy of track 1.mp3"), id.clone())]
    );

    // Stable: the copy does not take the place back on a rescan.
    lib.scan();
    assert_eq!(lib.tracks(), vec![(id, good)]);
}

/// A worse named copy met after the good file keeps the good name.
#[test]
fn a_worse_named_copy_does_not_take_the_tracks_place() {
    let lib = Library::tagged(&["AAA/01 - Test Track 1.mp3", "Zed/copy of track 1.mp3"]);
    lib.scan();
    let id = lib.only_track();

    assert_eq!(
        lib.tracks(),
        vec![(id.clone(), lib.at("AAA/01 - Test Track 1.mp3"))]
    );
    assert_eq!(lib.copies(), vec![(lib.at("Zed/copy of track 1.mp3"), id)]);
}

/// Another identical file met after a promotion still resolves to the track
/// instead of being taken for a new one.
#[test]
fn a_further_copy_after_a_promotion_still_lands_on_the_track() {
    let lib = Library::tagged(&[
        "Copies/copy of track 1.mp3",
        "Test Artist - Test Album/01 - Test Track 1.mp3",
    ]);
    lib.scan();
    let id = lib.only_track();
    let good = lib.at("Test Artist - Test Album/01 - Test Track 1.mp3");

    lib.write_copy("Copies/copy of track 1 again.mp3");
    lib.scan();

    assert_eq!(lib.tracks(), vec![(id.clone(), good)]);
    assert_eq!(lib.copies().len(), 2);
    assert!(lib.copies().iter().all(|(_, copy_id)| *copy_id == id));
}

/// The name carrying the most of the tags wins.
#[test]
fn the_name_with_the_most_tags_wins() {
    let lib = Library::tagged(&[
        "AAA/copy of track 1.mp3",
        "BBB/01 - Test Track 1.mp3",
        "CCC/Test Artist - Test Album - Test Track 1.mp3",
    ]);
    lib.scan();
    let id = lib.only_track();

    assert_eq!(
        lib.tracks(),
        vec![(
            id.clone(),
            lib.at("CCC/Test Artist - Test Album - Test Track 1.mp3")
        )]
    );
    assert_eq!(lib.copies().len(), 2);
    assert!(lib.copies().iter().all(|(_, copy_id)| *copy_id == id));
}

/// On a case-insensitive filesystem or through a symlink, two paths can name
/// one file. It is not a copy: one track, no copy row, no duplicate warning.
#[cfg(unix)]
#[test]
fn a_symlink_alias_is_the_same_file_not_a_copy() {
    let lib = Library::tagged(&["A/Artist - Song.mp3"]);
    let real = lib.root.path().join("A/Artist - Song.mp3");
    let alias_dir = lib.root.path().join("B");
    fs::create_dir_all(&alias_dir).unwrap();
    let alias = alias_dir.join("Artist - Song alias.mp3");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    library_sources::show_only(&lib.svc, lib.folders(&["A", "B"]), false, false);

    let scanned = lib
        .svc
        .scan_library(ScanLibraryRequest {
            source_roots: Vec::new(),
            incremental: false,
        })
        .expect("scan");
    let id = lib.only_track();
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("A"))]);
    assert!(lib.copies().is_empty());
    assert!(
        !scanned
            .warnings
            .iter()
            .any(|w| w.code == "scan.duplicate-file"),
        "{:?}",
        scanned.warnings
    );

    // A second scan with both paths listed stays stable: no flip-flop.
    lib.scan();
    assert_eq!(lib.only_track(), id);
    assert_eq!(lib.tracks(), vec![(id.clone(), lib.path("A"))]);
    assert!(lib.copies().is_empty());
}

/// Two tracks whose paths name one file are folded into one track, without a
/// copy row or a duplicate warning.
#[cfg(unix)]
#[test]
fn same_file_tracks_merge_without_a_copy_row() {
    let lib = Library::tagged(&["A/Artist - Song.mp3"]);
    lib.scan();
    let real = lib.root.path().join("A/Artist - Song.mp3");
    let alias_dir = lib.root.path().join("B");
    fs::create_dir_all(&alias_dir).unwrap();
    let alias = alias_dir.join("Artist - Song alias.mp3");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let alias_path = alias.to_string_lossy().into_owned();
    let conn = lib.svc.db.connect().unwrap();
    let size = fs::metadata(&real).unwrap().len() as i64;
    conn.execute(
        "INSERT INTO tracks (id, title, artist, file_path, file_size_bytes, created_at, updated_at)
         VALUES ('alias-track', 'Test Track 1', 'Test Artist', ?1, ?2, 'x', 'x')",
        rusqlite::params![alias_path, size],
    )
    .unwrap();
    drop(conn);
    library_sources::show_only(&lib.svc, lib.folders(&["A", "B"]), false, false);

    let scanned = lib
        .svc
        .scan_library(ScanLibraryRequest {
            source_roots: Vec::new(),
            incremental: false,
        })
        .expect("merge scan");
    let id = lib.only_track();
    assert_eq!(lib.tracks(), vec![(id, lib.path("A"))]);
    assert!(lib.copies().is_empty());
    assert!(
        !scanned
            .warnings
            .iter()
            .any(|w| w.code == "scan.duplicate-file"),
        "{:?}",
        scanned.warnings
    );
}
