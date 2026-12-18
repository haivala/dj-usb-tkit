//! Importing playlists from M3U/M3U8 files through `import_m3u_playlists`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use backend::commands::BackendCommands;
use backend::models::{
    AddSourceFoldersRequest, GetPlaylistTracksRequest, GetTrackDetailRequest,
    ImportM3uPlaylistsData, ImportM3uPlaylistsRequest, RemoveSourceFolderRequest,
};
use tempfile::{TempDir, tempdir};

// --- shared ------------------------------------------------------------

/// A fresh app: its data dir (kept alive by the `TempDir`) and its commands.
fn app() -> (TempDir, PathBuf, BackendCommands) {
    let dir = tempdir().expect("app data dir");
    let data_dir = dir.path().to_path_buf();
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    (dir, data_dir, backend)
}

/// A media folder with `names`, each a copy of the no-art fixture.
fn media(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    fs::create_dir_all(dir).expect("media dir");
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            fs::copy(common::fixture_audio_path("noart/track_no_art.mp3"), &path)
                .expect("copy fixture");
            path
        })
        .collect()
}

/// An M3U file listing `entries`, one per line.
fn m3u(dir: &Path, name: &str, entries: &[&Path]) -> PathBuf {
    let path = dir.join(name);
    let mut text = String::from("#EXTM3U\n");
    for entry in entries {
        text.push_str(&entry.to_string_lossy());
        text.push('\n');
    }
    fs::write(&path, text).expect("write m3u");
    path
}

fn import(backend: &BackendCommands, files: &[&Path]) -> ImportM3uPlaylistsData {
    let files: Vec<String> = files
        .iter()
        .map(|file| file.to_string_lossy().into_owned())
        .collect();
    let response = backend.import_m3u_playlists(ImportM3uPlaylistsRequest { files });
    assert!(response.ok, "import m3u: {response:?}");
    response.data.expect("import data").data
}

/// The playlist's tracks, in position order.
fn playlist_tracks(backend: &BackendCommands, playlist_id: &str) -> Vec<backend::models::Track> {
    let response = backend.get_playlist_tracks(GetPlaylistTracksRequest {
        playlist_id: playlist_id.to_string(),
        ..Default::default()
    });
    response.data.expect("playlist tracks").items
}

/// The playlist's track file paths, in position order.
fn playlist_paths(backend: &BackendCommands, playlist_id: &str) -> Vec<String> {
    playlist_tracks(backend, playlist_id)
        .iter()
        .map(|track| track.file_path.clone())
        .collect()
}

fn playlist_names(backend: &BackendCommands) -> Vec<String> {
    let response = backend.list_playlists();
    response
        .data
        .expect("playlists")
        .playlists
        .iter()
        .map(|playlist| playlist.name.clone())
        .collect()
}

// --- imports -----------------------------------------------------------

#[test]
fn imports_the_files_a_playlist_lists_and_names_it_from_the_file() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3", "b.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Warmup Set.m3u", &entries);

    let data = import(&backend, &[&file]);

    assert_eq!(data.imported, 1);
    assert_eq!(data.added, 2);
    assert_eq!(data.skipped, 0);
    assert_eq!(playlist_names(&backend), vec!["Warmup Set"]);
    assert_eq!(playlist_paths(&backend, &data.playlist_ids[0]).len(), 2);
    assert!(data.status_text.contains("Warmup Set"));
}

#[test]
fn resolves_relative_entries_against_the_playlist_folder() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    media(media_dir.path(), &["a.mp3"]);
    let file = media_dir.path().join("Set.m3u");
    fs::write(&file, "#EXTM3U\na.mp3\n").expect("write m3u");

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 1);
    let paths = playlist_paths(&backend, &data.playlist_ids[0]);
    assert!(paths[0].ends_with("a.mp3"), "{paths:?}");
}

#[test]
fn a_path_listed_twice_is_placed_twice() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let file = m3u(media_dir.path(), "Twice.m3u", &[&tracks[0], &tracks[0]]);

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 2);
    assert_eq!(data.skipped, 0);
    assert_eq!(playlist_paths(&backend, &data.playlist_ids[0]).len(), 2);
}

#[test]
fn skips_missing_and_unsupported_entries_and_reports_them() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let notes = media_dir.path().join("notes.txt");
    fs::write(&notes, "not audio").expect("write notes");
    let missing = media_dir.path().join("gone.mp3");
    let file = m3u(
        media_dir.path(),
        "Partly.m3u",
        &[&tracks[0], &notes, &missing],
    );

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 1);
    assert_eq!(data.skipped, 2);
    assert!(data.status_text.contains("skipped"), "{}", data.status_text);
    // The missing file is named in the Event Log, one entry per file.
    let warnings: Vec<String> = data.warnings.iter().map(|w| w.message.clone()).collect();
    assert!(
        warnings.iter().any(|w| w.contains("gone.mp3")),
        "{warnings:?}"
    );
}

#[test]
fn a_playlist_with_nothing_importable_is_not_created() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let missing = media_dir.path().join("gone.mp3");
    let file = m3u(media_dir.path(), "Empty.m3u", &[&missing]);

    let response = backend.import_m3u_playlists(ImportM3uPlaylistsRequest {
        files: vec![file.to_string_lossy().into_owned()],
    });

    let data = response.data.expect("import data").data;
    assert_eq!(data.imported, 0);
    assert_eq!(data.failed, 1);
    assert!(data.status_text.contains("Empty"), "{}", data.status_text);
    assert!(playlist_names(&backend).is_empty());
}

#[test]
fn importing_the_same_file_again_updates_its_playlist() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3", "b.mp3"]);
    let file = m3u(media_dir.path(), "Set.m3u", &[&tracks[0]]);
    let first = import(&backend, &[&file]);

    // The file grew: the playlist takes both, the one entry it had stays one.
    let file = m3u(media_dir.path(), "Set.m3u", &[&tracks[0], &tracks[1]]);
    let second = import(&backend, &[&file]);

    assert_eq!(playlist_names(&backend), vec!["Set"]);
    assert_eq!(second.playlist_ids[0], first.playlist_ids[0]);
    assert_eq!(playlist_paths(&backend, &second.playlist_ids[0]).len(), 2);
}

#[test]
fn a_folder_entry_stands_for_its_playlists_three_levels_down() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3", "b.mp3", "c.mp3"]);
    let one = m3u(media_dir.path(), "One.m3u", &[&tracks[0]]);
    let deep_dir = media_dir.path().join("d1/d2/d3/d4/d5");
    fs::create_dir_all(&deep_dir).expect("deep dir");
    m3u(&media_dir.path().join("d1/d2/d3"), "Two.m3u", &[&tracks[1]]);
    let too_deep = m3u(&deep_dir, "TooDeep.m3u", &[&tracks[2]]);
    let file = m3u(
        media_dir.path(),
        "Wrapper.m3u",
        &[&one, &media_dir.path().join("d1")],
    );

    let data = import(&backend, &[&file]);

    // "One" (same folder, listed) and "Two" (three levels down): the
    // fourth-level "TooDeep" is out of reach.
    let mut names = playlist_names(&backend);
    names.sort();
    assert_eq!(names, vec!["One", "Two"]);
    assert_eq!(data.imported, 2);
    assert!(too_deep.exists());
}

#[test]
fn a_picked_folder_stands_for_its_playlists_three_levels_down() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3", "b.mp3", "c.mp3"]);
    let lists = media_dir.path().join("Lists");
    let deep_dir = lists.join("d1/d2/d3/d4");
    fs::create_dir_all(&deep_dir).expect("deep dir");
    // The issue's shape: the playlists sit a level below the picked folder.
    m3u(&lists.join("d1"), "One.m3u8", &[&tracks[0]]);
    m3u(&lists.join("d1/d2/d3"), "Two.m3u", &[&tracks[1]]);
    let too_deep = m3u(&deep_dir, "TooDeep.m3u", &[&tracks[2]]);

    let data = import(&backend, &[&lists]);

    let mut names = playlist_names(&backend);
    names.sort();
    assert_eq!(names, vec!["One", "Two"]);
    assert_eq!(data.imported, 2);
    assert_eq!(data.failed, 0);
    assert_eq!(data.added, 2);
    assert!(data.status_text.contains("2 of 2"), "{}", data.status_text);
    assert!(too_deep.exists());
}

#[test]
fn a_picked_folder_without_playlists_fails() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    media(media_dir.path(), &["a.mp3"]);

    let data = import(&backend, &[media_dir.path()]);

    assert_eq!(data.imported, 0);
    assert_eq!(data.failed, 1);
    assert!(playlist_names(&backend).is_empty());
    assert!(
        data.status_text.contains("no playlist files"),
        "{}",
        data.status_text
    );
}

#[test]
fn stops_at_the_entry_cap() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = (0..10_000).map(|_| tracks[0].as_path()).collect();
    let file = m3u(media_dir.path(), "Huge.m3u", &entries);

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 9_999);
    let warnings: Vec<String> = data.warnings.iter().map(|w| w.message.clone()).collect();
    assert!(warnings.iter().any(|w| w.contains("9999")), "{warnings:?}");
}

#[test]
fn takes_exactly_the_entry_cap_without_a_cap_warning() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = (0..9_999).map(|_| tracks[0].as_path()).collect();
    let file = m3u(media_dir.path(), "Exact.m3u", &entries);

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 9_999);
    let warnings: Vec<String> = data.warnings.iter().map(|w| w.message.clone()).collect();
    assert!(!warnings.iter().any(|w| w.contains("9999")), "{warnings:?}");
}

#[test]
fn reads_a_windows_1252_file() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let file = media_dir.path().join("Café.m3u");
    let mut bytes = b"#EXTM3U\n#EXTINF:1,Caf\xe9\n".to_vec();
    bytes.extend_from_slice(tracks[0].to_string_lossy().as_bytes());
    bytes.push(b'\n');
    fs::write(&file, bytes).expect("write m3u");

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 1);
    assert_eq!(playlist_names(&backend), vec!["Café"]);
}

#[test]
fn takes_the_extinf_title_when_the_file_has_no_title_tag() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    // Junk bytes: an audio extension but no tags to read a title from.
    let track = media_dir.path().join("a.mp3");
    fs::write(&track, b"audio").expect("write media");
    let tracks = [track];
    let file = media_dir.path().join("Named.m3u");
    let text = format!(
        "#EXTM3U\n#EXTINF:123,Some Title\n{}\n",
        tracks[0].to_string_lossy()
    );
    fs::write(&file, text).expect("write m3u");

    let data = import(&backend, &[&file]);

    let track_id = playlist_tracks(&backend, &data.playlist_ids[0])[0]
        .id
        .clone();
    let detail = backend.get_track_detail(GetTrackDetailRequest { track_id });
    let detail = detail.data.expect("track detail");
    assert_eq!(detail.track.title, "Some Title");
}

#[test]
fn skips_a_url_entry() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let file = media_dir.path().join("Url.m3u");
    let text = format!(
        "#EXTM3U\nhttp://example.com/stream.mp3\n{}\n",
        tracks[0].to_string_lossy()
    );
    fs::write(&file, text).expect("write m3u");

    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 1);
    assert_eq!(data.skipped, 1);
}

#[test]
fn one_failed_file_does_not_stop_the_rest() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let good = m3u(media_dir.path(), "Good.m3u", &[&tracks[0]]);
    // A playlist that is gone by the time it is read.
    let broken = media_dir.path().join("Broken.m3u");

    let data = import(&backend, &[&broken, &good]);

    assert_eq!(data.imported, 1);
    assert_eq!(data.failed, 1);
    assert_eq!(data.added, 1);
    assert!(data.status_text.contains("Broken"), "{}", data.status_text);
}

#[test]
fn removing_the_source_folder_keeps_the_imported_playlists_tracks() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let music = media_dir.path().join("music");
    let tracks = media(&music, &["a.mp3"]);
    // Its own bytes: not a copy of "a".
    fs::write(music.join("b.mp3"), b"other audio").expect("write b");
    let file = m3u(media_dir.path(), "Gig.m3u", &[&tracks[0]]);
    let data = import(&backend, &[&file]);
    let playlist_id = data.playlist_ids[0].clone();

    // The music folder becomes a source folder, then goes again.
    let root = music.to_string_lossy().into_owned();
    let added = backend.add_source_folders(AddSourceFoldersRequest {
        paths: vec![root.clone()],
    });
    assert!(added.ok, "add folder: {added:?}");
    let removed = backend.remove_source_folder(RemoveSourceFolderRequest { path: root });
    let removed = removed.data.expect("remove folder");

    // The playlist's track stays; the one only the folder held goes.
    assert_eq!(
        playlist_paths(&backend, &playlist_id),
        vec![tracks[0].to_string_lossy().into_owned()]
    );
    assert_eq!(removed.removed, 1);
}
