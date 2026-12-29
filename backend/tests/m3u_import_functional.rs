//! Importing playlists from M3U/M3U8 files through `import_m3u_playlists`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use backend::commands::BackendCommands;
use backend::models::{
    AddSourceFoldersRequest, CreatePlaylistFolderRequest, CreatePlaylistRequest,
    GetPlaylistTracksRequest, GetTrackDetailRequest, ImportM3uPlaylistsData,
    ImportM3uPlaylistsRequest, MovePlaylistTreeItemRequest, PlaylistTreeItem, PlaylistTreeKind,
    PlaylistTreePlacement, ReloadPlaylistFromFileRequest, RemoveSourceFolderRequest,
    RenamePlaylistRequest,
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
fn import_records_the_source_files_modified_time() {
    let (_app_dir, data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Set.m3u", &entries);
    let data = import(&backend, &[&file]);
    let playlist_id = &data.playlist_ids[0];

    // The import records the M3U file's modified time, so a later "update from
    // file" can tell whether the file changed since.
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let mtime: Option<i64> = conn
        .query_row(
            "SELECT import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| row.get(0),
        )
        .expect("query mtime");
    let expected =
        backend::scanner::file_time_secs(fs::metadata(&file).expect("stat m3u").modified())
            .expect("mtime in range");
    assert_eq!(mtime, Some(expected));
}

#[test]
fn re_import_records_the_source_files_modified_time_again() {
    let (_app_dir, data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Set.m3u", &entries);
    let first = import(&backend, &[&file]);
    let playlist_id = first.playlist_ids[0].clone();

    // A stale recorded time, as if something else wrote it: re-importing the
    // same file must record the file's actual modified time again.
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.execute(
        "UPDATE playlists SET import_source_mtime = 999 WHERE id = ?1",
        rusqlite::params![playlist_id],
    )
    .expect("stale mtime");
    drop(conn);

    let second = import(&backend, &[&file]);
    assert_eq!(second.playlist_ids[0], playlist_id);

    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let mtime: Option<i64> = conn
        .query_row(
            "SELECT import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| row.get(0),
        )
        .expect("query mtime");
    let expected =
        backend::scanner::file_time_secs(fs::metadata(&file).expect("stat m3u").modified())
            .expect("mtime in range");
    assert_eq!(mtime, Some(expected));
}

#[test]
fn the_mtime_is_recorded_lazily_once_the_source_file_is_back() {
    let (_app_dir, data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Set.m3u", &entries);
    let data = import(&backend, &[&file]);
    let playlist_id = data.playlist_ids[0].clone();

    // As if the startup migration left the time unset because its file was
    // missing: clear it and take the file away.
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.execute(
        "UPDATE playlists SET import_source_mtime = NULL WHERE id = ?1",
        rusqlite::params![playlist_id],
    )
    .expect("clear mtime");
    drop(conn);
    fs::remove_file(&file).expect("remove m3u");

    // A read while the file is still gone leaves it unset, and still returns
    // the playlist's tracks.
    assert_eq!(playlist_tracks(&backend, &playlist_id).len(), 1);
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let mtime: Option<i64> = conn
        .query_row(
            "SELECT import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| row.get(0),
        )
        .expect("query mtime");
    assert_eq!(mtime, None);
    drop(conn);

    // Once the file is back, the next read records its time.
    fs::write(&file, "#EXTM3U\n").expect("rewrite m3u");
    let _ = playlist_tracks(&backend, &playlist_id);
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let mtime: Option<i64> = conn
        .query_row(
            "SELECT import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| row.get(0),
        )
        .expect("query mtime");
    let expected =
        backend::scanner::file_time_secs(fs::metadata(&file).expect("stat m3u").modified())
            .expect("mtime in range");
    assert_eq!(mtime, Some(expected));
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

// --- the storage a folder scan uses (plans/USB_ISSUE_25_26_PLAN_COMPLETED.md, piece 1)

/// The track row at `file_path` as both a folder scan and an M3U import
/// must store it: every column except the row id (random per store), the
/// `m3u_source` flag (only the import sets it) and the timestamps (when
/// each app stored the track).
fn track_row(data_dir: &Path, file_path: &str) -> Vec<(String, rusqlite::types::Value)> {
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let mut stmt = conn
        .prepare("SELECT * FROM tracks WHERE file_path = ?1")
        .expect("prepare");
    let names: Vec<String> = (0..stmt.column_count())
        .map(|column| stmt.column_name(column).unwrap_or_default().to_string())
        .collect();
    let mut rows = stmt
        .query_map(rusqlite::params![file_path], |row| {
            let mut cells = Vec::with_capacity(names.len());
            for (column, name) in names.iter().enumerate() {
                cells.push((
                    name.clone(),
                    row.get::<_, rusqlite::types::Value>(column)
                        .unwrap_or(rusqlite::types::Value::Null),
                ));
            }
            Ok(cells)
        })
        .expect("query");
    let row = rows.next().expect("a track row").expect("read the row");
    row.into_iter()
        .filter(|(name, _)| {
            !["id", "m3u_source", "created_at", "updated_at"].contains(&name.as_str())
        })
        .collect()
}

/// A cue on the track, as the analysis or the user would store it.
fn seed_cue(data_dir: &Path, track_id: &str) {
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.execute(
        "INSERT INTO track_cues (id, track_id, position_ms, created_at, updated_at)
         VALUES ('cue-1', ?1, 60000, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        rusqlite::params![track_id],
    )
    .expect("seed cue");
}

fn cue_count(data_dir: &Path, track_id: &str) -> i64 {
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.query_row(
        "SELECT COUNT(*) FROM track_cues WHERE track_id = ?1",
        rusqlite::params![track_id],
        |row| row.get(0),
    )
    .expect("count cues")
}

/// The contract of the unified storage: an M3U import indexes a file the
/// way a folder scan of the same file does — the same stored row, modulo
/// the id, the import flag and the timestamps.
#[test]
fn a_folder_scan_and_an_m3u_import_store_the_same_track() {
    let media = tempdir().expect("media dir");
    let track = media.path().join("track.mp3");
    fs::copy(common::fixture_audio_path("noart/track_no_art.mp3"), &track).expect("copy fixture");

    // One app indexes it by scanning its folder.
    let (_scan_app, scan_data, scan_backend) = app();
    let added = scan_backend.add_source_folders(AddSourceFoldersRequest {
        paths: vec![media.path().to_string_lossy().into_owned()],
    });
    assert!(added.ok, "scan: {added:?}");

    // Another app indexes the same file by importing a playlist naming it.
    let (_m3u_app, m3u_data, m3u_backend) = app();
    let lists = tempdir().expect("playlist dir");
    let file = m3u(lists.path(), "Set.m3u", &[&track]);
    import(&m3u_backend, &[&file]);

    let path = track.to_string_lossy().into_owned();
    assert_eq!(
        track_row(&scan_data, &path),
        track_row(&m3u_data, &path),
        "the two stores must hold the same row"
    );
}

/// #26: an imported FLAC is stored as the file it is — its real bit depth
/// and bitrate — and importing the playlist again after the file was
/// re-ripped at another depth corrects the stored values.
#[test]
fn an_imported_flac_stores_its_bit_depth_and_a_reimport_refreshes_it() {
    let (_app, _data, backend) = app();
    let media = tempdir().expect("media dir");
    let flac = media.path().join("set.flac");
    fs::copy(
        common::fixture_audio_path("formats/track_format_flac_24bit.flac"),
        &flac,
    )
    .expect("copy fixture");
    let file = m3u(media.path(), "Set.m3u", &[&flac]);

    let data = import(&backend, &[&file]);
    let track = &playlist_tracks(&backend, &data.playlist_ids[0])[0];
    assert_eq!(track.bit_depth, Some(24));
    assert!(
        track.bitrate_kbps.is_some(),
        "the bitrate must be stored, got {:?}",
        track.bitrate_kbps
    );

    // The file is replaced with a 16-bit rip: the re-import refreshes the
    // stored values, as a folder rescan of the changed file does.
    fs::copy(
        common::fixture_audio_path("formats/track_format_flac.flac"),
        &flac,
    )
    .expect("overwrite fixture");
    let data = import(&backend, &[&file]);
    let track = &playlist_tracks(&backend, &data.playlist_ids[0])[0];
    assert_eq!(track.bit_depth, Some(16));
}

/// #26: the imported MP3 stores its bitrate.
#[test]
fn an_imported_mp3_stores_its_bitrate() {
    let (_app, _data, backend) = app();
    let media = tempdir().expect("media dir");
    let track = media.path().join("track.mp3");
    fs::copy(common::fixture_audio_path("noart/track_no_art.mp3"), &track).expect("copy fixture");
    let file = m3u(media.path(), "Set.m3u", &[&track]);

    let data = import(&backend, &[&file]);
    let track = &playlist_tracks(&backend, &data.playlist_ids[0])[0];
    assert!(
        track.bitrate_kbps.is_some(),
        "the bitrate must be stored, got {:?}",
        track.bitrate_kbps
    );
}

/// The `#EXTINF` rule: a file with a title tag keeps its own title; the
/// tag is never overwritten by the playlist's line.
#[test]
fn a_tagged_file_keeps_its_own_title_over_the_extinf() {
    let (_app, _data, backend) = app();
    let media = tempdir().expect("media dir");
    let track = media.path().join("track.mp3");
    fs::copy(common::fixture_audio_path("noart/track_no_art.mp3"), &track).expect("copy fixture");
    let file = media.path().join("Set.m3u");
    fs::write(
        &file,
        format!(
            "#EXTM3U\n#EXTINF:123,Other Title\n{}\n",
            track.to_string_lossy()
        ),
    )
    .expect("write m3u");

    let data = import(&backend, &[&file]);
    let track_id = playlist_tracks(&backend, &data.playlist_ids[0])[0]
        .id
        .clone();
    let detail = backend
        .get_track_detail(GetTrackDetailRequest { track_id })
        .data
        .expect("track detail");
    assert_eq!(detail.track.title, "Fixture No Art");
}

/// The `#EXTINF` rule: a file without tags and without an `#EXTINF` line
/// keeps the name its path gives it.
#[test]
fn a_tagless_file_without_extinf_keeps_its_file_name() {
    let (_app, _data, backend) = app();
    let media = tempdir().expect("media dir");
    // Junk bytes: an audio extension, but no tags to read a title from.
    let track = media.path().join("My Tune.mp3");
    fs::write(&track, b"audio").expect("write media");
    let file = media.path().join("Set.m3u");
    fs::write(&file, format!("#EXTM3U\n{}\n", track.to_string_lossy())).expect("write m3u");

    let data = import(&backend, &[&file]);
    let track_id = playlist_tracks(&backend, &data.playlist_ids[0])[0]
        .id
        .clone();
    let detail = backend
        .get_track_detail(GetTrackDetailRequest { track_id })
        .data
        .expect("track detail");
    assert_eq!(detail.track.title, "My Tune");
}

/// The analysis pipeline stays single-writer: a reload of an M3U playlist
/// keeps the stored BPM, key, duration, waveforms and cues.
#[test]
fn an_analysed_track_keeps_its_analysis_across_an_m3u_reload() {
    let (_app, data_dir, backend) = app();
    let media = tempdir().expect("media dir");
    // Junk bytes: no tags, so the reload has nothing to overwrite with.
    let track = media.path().join("track.mp3");
    fs::write(&track, b"audio").expect("write media");
    let file = m3u(media.path(), "Set.m3u", &[&track]);
    let data = import(&backend, &[&file]);
    let track_id = playlist_tracks(&backend, &data.playlist_ids[0])[0]
        .id
        .clone();

    // The track is analysed, and a cue is stored with it.
    common::seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track_id));
    seed_cue(&data_dir, &track_id);

    // The playlist is imported again: the same file, the same playlist.
    import(&backend, &[&file]);

    // The cue survives the reload; the track keeps its analysed values.
    assert_eq!(cue_count(&data_dir, &track_id), 1);
    let detail = backend
        .get_track_detail(GetTrackDetailRequest { track_id })
        .data
        .expect("track detail");
    assert_eq!(detail.track.bpm, Some(120.0));
    assert_eq!(detail.track.key.as_deref(), Some("8A"));
    assert_eq!(detail.track.duration_ms, Some(180_000));
    assert!(
        detail.track.waveform_peaks_path.is_some(),
        "the waveform must stay"
    );
}

/// A file's own key tag replaces an analysed key on reload, as a folder
/// rescan of a changed file does; a tagless file keeps the analysed key
/// (the test above).
#[test]
fn a_files_tag_key_replaces_an_analysed_key_on_reload() {
    let (_app, data_dir, backend) = app();
    let media = tempdir().expect("media dir");
    let track = media.path().join("track.mp3");
    fs::copy(common::fixture_audio_path("noart/track_no_art.mp3"), &track).expect("copy fixture");
    let file = m3u(media.path(), "Set.m3u", &[&track]);
    let data = import(&backend, &[&file]);
    let track_id = playlist_tracks(&backend, &data.playlist_ids[0])[0]
        .id
        .clone();

    // An analysed key the file's tags don't carry...
    common::seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track_id));

    // ...is replaced by the file's own key tag (TKEY "11A") on reload.
    import(&backend, &[&file]);

    let detail = backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("track detail");
    assert_eq!(detail.track.key.as_deref(), Some("11A"));
    // The track is still the same one: its analysis survived.
    assert_eq!(detail.track.id, track_id);
}

// --- updating from the file (plans/USB_ISSUE_25_26_PLAN_COMPLETED.md, piece 3) ----

#[test]
fn a_reload_replaces_the_playlist_with_the_edited_file_and_keeps_name_and_folder() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    // Two distinct audio files: the library treats byte-identical files as
    // one track, so distinct fixtures keep both of the file's entries apart.
    let track = |name: &str, fixture: &str| {
        let path = media_dir.path().join(name);
        fs::copy(common::fixture_audio_path(fixture), &path).expect("copy fixture");
        path
    };
    let tracks = [
        track("a.mp3", "noart/track_no_art.mp3"),
        track("b.mp3", "embedded/track_embedded.mp3"),
    ];
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    // The playlist starts with the file's first track only.
    let file = m3u(media_dir.path(), "Set.m3u", &entries[..1]);
    let data = import(&backend, &[&file]);
    let playlist_id = data.playlist_ids[0].clone();

    // The user renamed the playlist and put it in a folder.
    let renamed = backend.rename_playlist(RenamePlaylistRequest {
        playlist_id: playlist_id.clone(),
        name: "My Set".to_string(),
    });
    assert!(renamed.ok, "rename: {renamed:?}");
    let folder = backend.create_playlist_folder(CreatePlaylistFolderRequest {
        name: "Live".to_string(),
        parent_id: None,
    });
    assert!(folder.ok, "create folder: {folder:?}");
    let folder_id = folder.data.expect("folder data").data.folder_id;
    let moved = backend.move_playlist_tree_item(MovePlaylistTreeItemRequest {
        item: PlaylistTreeItem {
            kind: PlaylistTreeKind::Playlist,
            id: playlist_id.clone(),
        },
        target: PlaylistTreeItem {
            kind: PlaylistTreeKind::Folder,
            id: folder_id,
        },
        placement: PlaylistTreePlacement::Inside,
    });
    assert!(moved.ok, "move: {moved:?}");

    // The file changed: it now holds both tracks.
    m3u(media_dir.path(), "Set.m3u", &entries);

    let response = backend.reload_playlist_from_file(ReloadPlaylistFromFileRequest {
        playlist_id: playlist_id.clone(),
    });
    assert!(response.ok, "reload: {response:?}");
    let reload = response.data.expect("reload data").data;
    assert_eq!(reload.imported, 1);
    assert_eq!(reload.playlist_ids, vec![playlist_id.clone()]);

    // The playlist kept its name and folder; its tracks are the file's, in
    // the file's order.
    let playlist = backend
        .list_playlists()
        .data
        .expect("playlists")
        .playlists
        .into_iter()
        .find(|playlist| playlist.id == playlist_id)
        .expect("playlist");
    assert_eq!(playlist.name, "My Set");
    assert_eq!(playlist.folder_path.as_deref(), Some("Live"));
    assert_eq!(
        playlist_paths(&backend, &playlist_id),
        vec![
            tracks[0].to_string_lossy().into_owned(),
            tracks[1].to_string_lossy().into_owned(),
        ]
    );
}

#[test]
fn a_reload_records_the_source_files_modified_time_again() {
    let (_app_dir, data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3", "b.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Set.m3u", &entries[..1]);
    let data = import(&backend, &[&file]);
    let playlist_id = data.playlist_ids[0].clone();

    // A stale recorded time, as if something else wrote it.
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.execute(
        "UPDATE playlists SET import_source_mtime = 999 WHERE id = ?1",
        rusqlite::params![playlist_id],
    )
    .expect("stale mtime");
    drop(conn);

    // The file changed after the import; the reload records its actual time
    // again.
    m3u(media_dir.path(), "Set.m3u", &entries);
    let response = backend.reload_playlist_from_file(ReloadPlaylistFromFileRequest {
        playlist_id: playlist_id.clone(),
    });
    assert!(response.ok, "reload: {response:?}");
    assert_eq!(response.data.expect("reload data").data.imported, 1);

    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let mtime: Option<i64> = conn
        .query_row(
            "SELECT import_source_mtime FROM playlists WHERE id = ?1",
            rusqlite::params![playlist_id],
            |row| row.get(0),
        )
        .expect("query mtime");
    let expected =
        backend::scanner::file_time_secs(fs::metadata(&file).expect("stat m3u").modified())
            .expect("mtime in range");
    assert_eq!(mtime, Some(expected));
}

#[test]
fn a_reload_refuses_a_playlist_that_was_not_imported_from_a_file() {
    let (_app_dir, _data_dir, backend) = app();
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Local".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist: {created:?}");
    let playlist_id = created.data.expect("playlist").data.playlist_id;

    let response = backend.reload_playlist_from_file(ReloadPlaylistFromFileRequest { playlist_id });
    assert!(!response.ok);
    let message = response.error.expect("error").message;
    assert!(
        message.contains("imported from a file"),
        "unexpected message: {message}"
    );
}

#[test]
fn a_reload_fails_and_keeps_the_playlist_when_the_source_file_is_gone() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Set.m3u", &entries);
    let data = import(&backend, &[&file]);
    let playlist_id = data.playlist_ids[0].clone();
    let before = playlist_paths(&backend, &playlist_id);

    fs::remove_file(&file).expect("remove m3u");
    let response = backend.reload_playlist_from_file(ReloadPlaylistFromFileRequest {
        playlist_id: playlist_id.clone(),
    });
    // The update fails the way the import fails a file: the playlist stays
    // as it was, and the status says why.
    assert!(response.ok, "reload: {response:?}");
    let reload = response.data.expect("reload data").data;
    assert_eq!(reload.imported, 0);
    assert_eq!(reload.failed, 1);
    assert!(!reload.status_text.is_empty(), "the status should say why");
    assert_eq!(playlist_paths(&backend, &playlist_id), before);
}

#[test]
fn the_update_tooltip_says_whether_the_file_changed_since_import() {
    let (_app_dir, _data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let tracks = media(media_dir.path(), &["a.mp3"]);
    let entries: Vec<&Path> = tracks.iter().map(PathBuf::as_path).collect();
    let file = m3u(media_dir.path(), "Set.m3u", &entries);
    let data = import(&backend, &[&file]);
    let playlist_id = data.playlist_ids[0].clone();

    // A fresh import: the playlist matches its file, and it is offered the
    // Update playlist button with what an update does.
    let listed = backend.list_playlists().data.expect("playlists");
    let playlist = listed
        .playlists
        .iter()
        .find(|playlist| playlist.id == playlist_id)
        .expect("imported playlist");
    assert!(playlist.can_update_from_file);
    assert!(!playlist.update_confirm_text.is_empty());
    let tooltip = |backend: &BackendCommands| -> String {
        backend
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: playlist_id.clone(),
                ..Default::default()
            })
            .data
            .expect("playlist tracks")
            .update_tooltip
    };
    let matches = tooltip(&backend);
    assert!(!matches.is_empty());

    // A local playlist is not offered the button and has no tooltip.
    let local = backend.create_playlist(CreatePlaylistRequest {
        name: "Local".to_string(),
        folder_id: None,
    });
    let local_id = local.data.expect("playlist").data.playlist_id;
    let local_listed = backend.list_playlists().data.expect("playlists");
    let local_row = local_listed
        .playlists
        .iter()
        .find(|playlist| playlist.id == local_id)
        .expect("local playlist");
    assert!(!local_row.can_update_from_file);
    assert!(
        backend
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: local_id,
                ..Default::default()
            })
            .data
            .expect("playlist tracks")
            .update_tooltip
            .is_empty()
    );

    // The file changed after the import: the tooltip says so. The modified
    // time has a one-second resolution, so give the rewrite a newer one.
    m3u(media_dir.path(), "Set.m3u", &entries);
    let file_handle = fs::File::options()
        .write(true)
        .open(&file)
        .expect("open m3u");
    let later = fs::metadata(&file)
        .expect("stat m3u")
        .modified()
        .expect("mtime")
        + std::time::Duration::from_secs(2);
    file_handle.set_modified(later).expect("set m3u mtime");
    drop(file_handle);
    let changed = tooltip(&backend);
    assert_ne!(changed, matches);

    // The file is gone: the tooltip says that too.
    fs::remove_file(&file).expect("remove m3u");
    let gone = tooltip(&backend);
    assert!(!gone.is_empty());
    assert_ne!(gone, changed);
}

/// An M3U that lists a file through a symlink alias of a scanned track adds
/// no second track, no copy row and no duplicate-file warning.
#[cfg(unix)]
#[test]
fn a_symlink_alias_in_an_m3u_is_the_same_file_not_a_copy() {
    let (_app, data_dir, backend) = app();
    let media_dir = tempdir().expect("media dir");
    let real_dir = media_dir.path().join("real");
    let alias_dir = media_dir.path().join("alias");
    fs::create_dir_all(&real_dir).unwrap();
    fs::create_dir_all(&alias_dir).unwrap();
    let real = real_dir.join("track.mp3");
    fs::copy(common::fixture_audio_path("noart/track_no_art.mp3"), &real).expect("copy fixture");
    let alias = alias_dir.join("track alias.mp3");
    std::os::unix::fs::symlink(&real, &alias).unwrap();

    let scan = backend.add_source_folders(AddSourceFoldersRequest {
        paths: vec![real_dir.to_string_lossy().into_owned()],
    });
    assert!(scan.ok, "scan: {scan:?}");
    let before: Vec<String> = rusqlite::Connection::open(data_dir.join("backend.db"))
        .unwrap()
        .prepare("SELECT file_path FROM tracks")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(before, vec![real.to_string_lossy().into_owned()]);
    let file = m3u(media_dir.path(), "Set.m3u", &[&alias]);
    let data = import(&backend, &[&file]);

    assert_eq!(data.added, 1);
    assert_eq!(playlist_paths(&backend, &data.playlist_ids[0]).len(), 1);
    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    let tracks: i64 = conn
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
        .unwrap();
    let copies: i64 = conn
        .query_row("SELECT COUNT(*) FROM track_file_copies", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tracks, 1);
    assert_eq!(copies, 0);
    assert!(
        !data
            .warnings
            .iter()
            .any(|w| w.code == "scan.duplicate-file"),
        "{:?}",
        data.warnings
    );
}
