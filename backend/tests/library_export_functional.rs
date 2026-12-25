//! Exporting rekordbox and Mixxx lists to a USB without importing them
//! first: the Export playlists page's library sources.

mod common;
mod library_sources;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use backend::anlz::{WaveformData, build_anlz_dat_file, build_anlz_ext_file};
use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, BatchExportRow, BatchExportStatus,
    BrowseSourceFilesRequest, CreatePlaylistRequest, ExportPlaylistsToUsbRequest, ExportSource,
    ExportToUsbOptions, ExportToUsbRequest, GetBatchExportOverviewRequest, InitializeUsbRequest,
    ScanLibraryRequest, SelectUsbRequest,
};
use common::{copy_audio_fixture, edb_path, open_edb, seed_tracks_as_analyzed};
use rusqlite::{Connection, params};
use tempfile::{TempDir, tempdir};
use walkdir::WalkDir;

const REKORDBOX_ENV: &str = "DJUSBTKIT_REKORDBOX_DB_PATH";
const MIXXX_ENV: &str = "DJUSBTKIT_MIXXX_DB_PATH";
const RB_DB_ID: i64 = 777_123;

/// The library databases are found through process-wide env overrides: one
/// test at a time sets them.
fn library_env() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Points the app at `master` and `mixxx` (each unset when `None`) while
/// the guard lives.
struct Libraries<'a> {
    _guard: MutexGuard<'a, ()>,
}

impl Libraries<'_> {
    fn point_at(master: Option<&Path>, mixxx: Option<&Path>) -> Self {
        let guard = library_env();
        for (key, path) in [(REKORDBOX_ENV, master), (MIXXX_ENV, mixxx)] {
            // SAFETY: the lock above keeps the env to one test at a time.
            unsafe {
                match path {
                    Some(path) => std::env::set_var(key, path),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { _guard: guard }
    }
}

impl Drop for Libraries<'_> {
    fn drop(&mut self) {
        // SAFETY: still under the lock.
        unsafe {
            std::env::remove_var(REKORDBOX_ENV);
            std::env::remove_var(MIXXX_ENV);
        }
    }
}

struct Setup {
    root: TempDir,
    data_dir: PathBuf,
    usb: PathBuf,
    media: PathBuf,
    backend: BackendCommands,
}

impl Setup {
    fn new(titles: &[&str]) -> Self {
        let root = tempdir().expect("temp root");
        let media = root.path().join("media");
        let usb = root.path().join("usb");
        fs::create_dir_all(&media).expect("media dir");
        fs::create_dir_all(&usb).expect("usb dir");
        for title in titles {
            copy_audio_fixture(
                &media,
                "formats/track_format_wav.wav",
                &format!("Lumen Drift - {title}.wav"),
            );
        }
        let data_dir = root.path().join("data");
        let backend = BackendCommands::new(&data_dir).expect("create backend");
        let initialized = backend.initialize_usb(InitializeUsbRequest {
            usb_root: usb.to_string_lossy().to_string(),
        });
        assert!(initialized.ok, "initialize usb: {initialized:?}");
        let selected = backend.select_usb(SelectUsbRequest {
            path: usb.to_string_lossy().to_string(),
            device_id: None,
        });
        assert!(selected.ok, "select usb: {selected:?}");
        Self {
            root,
            data_dir,
            usb,
            media,
            backend,
        }
    }

    fn media_file(&self, title: &str) -> PathBuf {
        self.media.join(format!("Lumen Drift - {title}.wav"))
    }

    fn app_db(&self) -> Connection {
        Connection::open(self.data_dir.join("backend.db")).expect("open backend db")
    }

    fn count(&self, table: &str) -> i64 {
        self.app_db()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .expect("count")
    }

    fn export(
        &self,
        source: ExportSource,
        ids: &[&str],
        mirror: bool,
    ) -> backend::models::ExportPlaylistsToUsbData {
        self.export_with(source, ids, mirror, false)
    }

    fn export_with(
        &self,
        source: ExportSource,
        ids: &[&str],
        mirror: bool,
        purge: bool,
    ) -> backend::models::ExportPlaylistsToUsbData {
        let exported = self.backend.export_playlists_to_usb_with_progress(
            ExportPlaylistsToUsbRequest {
                source,
                usb_root: Some(self.usb.to_string_lossy().to_string()),
                playlist_ids: ids.iter().map(|id| id.to_string()).collect(),
                force_playlist_order: false,
                force_track_order: false,
                purge,
                options: Some(ExportToUsbOptions {
                    include_artwork: true,
                    prune_stale: mirror,
                    ..Default::default()
                }),
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export: {exported:?}");
        exported.data.expect("export data").data
    }

    fn overview(&self, source: ExportSource) -> Vec<BatchExportRow> {
        let overview = self
            .backend
            .get_batch_export_overview(GetBatchExportOverviewRequest {
                source: Some(source),
            });
        assert!(overview.ok, "overview: {overview:?}");
        let data = overview.data.expect("overview data");
        assert_eq!(data.source, source, "the overview is of the asked source");
        data.rows
    }

    /// Scans the media folder; the app's track ids by title.
    fn scan_app_tracks(&self) -> std::collections::HashMap<String, String> {
        let scan = self.backend.scan_library(ScanLibraryRequest {
            source_roots: vec![self.media.to_string_lossy().to_string()],
            incremental: false,
        });
        assert!(scan.ok, "scan: {scan:?}");
        library_sources::show_only(
            &self.backend,
            vec![self.media.to_string_lossy().to_string()],
            false,
            false,
        );
        let ids = self
            .backend
            .browse_source_files(BrowseSourceFilesRequest {
                query: String::new(),
                limit: 50,
                ..Default::default()
            })
            .data
            .expect("browse data")
            .items
            .into_iter()
            .map(|track| (track.title, track.id))
            .collect::<std::collections::HashMap<_, _>>();
        seed_tracks_as_analyzed(&self.data_dir, &ids.values().cloned().collect::<Vec<_>>());
        ids
    }

    fn app_playlist(&self, name: &str, track_ids: Vec<String>) -> String {
        let id = self
            .backend
            .create_playlist(CreatePlaylistRequest {
                name: name.to_string(),
                folder_id: None,
            })
            .data
            .expect("playlist data")
            .data
            .playlist_id;
        let added = self.backend.add_library_selection_to_playlists(
            AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![id.clone()],
                track_ids,
                ..Default::default()
            },
        );
        assert!(added.ok, "add: {added:?}");
        id
    }

    fn export_app(&self, playlist_id: &str, mirror: bool) {
        let exported = self.backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(self.usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.to_string(),
                options: Some(ExportToUsbOptions {
                    include_artwork: true,
                    prune_stale: mirror,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "app export: {exported:?}");
    }

    fn edb(&self) -> Connection {
        open_edb(&edb_path(&self.usb))
    }

    /// The titles of a USB playlist, in order, from the eDB.
    fn usb_titles(&self, playlist: &str) -> Vec<String> {
        self.edb()
            .prepare(
                "SELECT c.title FROM playlist_content pc
                 JOIN playlist p ON p.playlist_id = pc.playlist_id
                 JOIN content c ON c.content_id = pc.content_id
                 WHERE p.name = ?1 ORDER BY pc.sequenceNo",
            )
            .expect("prepare")
            .query_map([playlist], |r| r.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("titles")
    }

    /// The audio files under the stick's `Contents`, by file name.
    fn usb_audio(&self) -> HashSet<String> {
        WalkDir::new(self.usb.join("Contents"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect()
    }

    fn check_usb(&self) {
        let checked = self.backend.run_usb_diagnostics_with_progress(
            backend::models::RunUsbDiagnosticsRequest {
                usb_root: Some(self.usb.to_string_lossy().to_string()),
                db_only: false,
            },
            |_, _, _| {},
        );
        assert!(checked.ok, "USB check: {checked:?}");
        for detail in &checked.data.expect("check data").data.playlist_details {
            assert!(
                detail.sort_order_match,
                "PDB and eDB differ for {}: {detail:?}",
                detail.name
            );
        }
    }
}

// --- rekordbox -------------------------------------------------------------

/// A `master.db` beside the setup's media, shaped like rekordbox 6/7's:
/// a "Sets" folder holding "Friday", and a top-level "Openers".
fn create_master_db(setup: &Setup, songs: &[(&str, &str)]) -> PathBuf {
    let dir = setup.root.path().join("rekordbox");
    fs::create_dir_all(&dir).expect("rekordbox dir");
    let path = dir.join("master.db");
    let conn = backend::edb::create_master_db_at(&path).expect("create master db");
    conn.execute_batch(&format!(
        r#"
        CREATE TABLE djmdProperty (DBID VARCHAR(255) PRIMARY KEY);
        INSERT INTO djmdProperty VALUES ('{RB_DB_ID}');
        CREATE TABLE djmdArtist (ID VARCHAR(255) PRIMARY KEY, Name TEXT);
        INSERT INTO djmdArtist VALUES ('ar1', 'Lumen Drift');
        CREATE TABLE djmdAlbum (ID VARCHAR(255) PRIMARY KEY, Name TEXT);
        CREATE TABLE djmdKey (ID VARCHAR(255) PRIMARY KEY, ScaleName TEXT);
        INSERT INTO djmdKey VALUES ('k1', 'Am');
        CREATE TABLE djmdGenre (ID VARCHAR(255) PRIMARY KEY, Name TEXT);
        CREATE TABLE djmdContent (
          ID VARCHAR(255) PRIMARY KEY, FolderPath TEXT, Title TEXT, SrcArtistName TEXT,
          ArtistID TEXT, AlbumID TEXT, BPM INTEGER, KeyID TEXT, Length INTEGER,
          AnalysisDataPath TEXT, ImagePath TEXT, GenreID TEXT, FileSize INTEGER,
          rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdPlaylist (
          ID VARCHAR(255) PRIMARY KEY, Seq INTEGER, Name TEXT, Attribute INTEGER,
          ParentID VARCHAR(255), SmartList TEXT, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdSongPlaylist (
          ID VARCHAR(255) PRIMARY KEY, PlaylistID VARCHAR(255), ContentID VARCHAR(255),
          TrackNo INTEGER, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdCue (
          ID VARCHAR(255) PRIMARY KEY, ContentID VARCHAR(255), InMsec INTEGER,
          OutMsec INTEGER, Kind INTEGER, Color INTEGER, ColorTableIndex INTEGER,
          Comment TEXT, rb_local_deleted INTEGER DEFAULT 0
        );
        INSERT INTO djmdPlaylist VALUES
          ('10', 1, 'Sets', 1, 'root', NULL, 0),
          ('11', 1, 'Friday', 0, '10', NULL, 0),
          ('13', 2, 'Openers', 0, 'root', NULL, 0);
        "#
    ))
    .expect("create schema");
    let share = dir.join("share/PIONEER/USBANLZ");
    for (index, (id, title)) in songs.iter().enumerate() {
        let file = setup.media_file(title);
        let anlz = format!("/PIONEER/USBANLZ/{id}/ANLZ0000.DAT");
        let anlz_dir = share.join(id);
        fs::create_dir_all(&anlz_dir).expect("anlz dir");
        let waveform = WaveformData::empty();
        let first_beat = 400 + index as u32;
        fs::write(
            anlz_dir.join("ANLZ0000.DAT"),
            build_anlz_dat_file(&waveform, "", Some(126.0), 3_000, Some(first_beat), &[]),
        )
        .expect("write dat");
        fs::write(
            anlz_dir.join("ANLZ0000.EXT"),
            build_anlz_ext_file(&waveform, "", Some(126.0), 3_000, Some(first_beat), &[]),
        )
        .expect("write ext");
        conn.execute(
            "INSERT INTO djmdContent (ID, FolderPath, Title, SrcArtistName, ArtistID, BPM, KeyID,
               Length, AnalysisDataPath, FileSize)
             VALUES (?1, ?2, ?3, 'Lumen Drift', 'ar1', 12600, 'k1', 3, ?4, ?5)",
            params![
                id,
                file.to_string_lossy(),
                title,
                anlz,
                fs::metadata(&file).expect("media size").len() as i64
            ],
        )
        .expect("insert content");
        conn.execute(
            "INSERT INTO djmdCue (ID, ContentID, InMsec, OutMsec, Kind, Color)
             VALUES (?1, ?2, 1000, -1, 1, -1)",
            params![format!("cue{id}"), id],
        )
        .expect("insert cue");
    }
    path
}

fn set_rekordbox_list(master: &Path, playlist_id: &str, content_ids: &[&str]) {
    let conn = backend::edb::create_master_db_at(master).expect("open master db");
    conn.execute(
        "DELETE FROM djmdSongPlaylist WHERE PlaylistID = ?1",
        [playlist_id],
    )
    .expect("clear list");
    for (index, content_id) in content_ids.iter().enumerate() {
        conn.execute(
            "INSERT INTO djmdSongPlaylist VALUES (?1, ?2, ?3, ?4, 0)",
            params![
                format!("{playlist_id}-{index}"),
                playlist_id,
                content_id,
                index as i64 + 1
            ],
        )
        .expect("add list entry");
    }
}

/// An ANLZ file without its `PPTH` chunk and with its file length zeroed:
/// what an export may change in a bundle that goes as it is.
fn without_ppth(file: &[u8]) -> Vec<u8> {
    let header_len = u32::from_be_bytes(file[4..8].try_into().unwrap()) as usize;
    let mut out = file[..header_len].to_vec();
    out[8..12].fill(0);
    let mut at = header_len;
    while at + 12 <= file.len() {
        let len = u32::from_be_bytes(file[at + 8..at + 12].try_into().unwrap()) as usize;
        if &file[at..at + 4] != b"PPTH" {
            out.extend_from_slice(&file[at..at + len]);
        }
        at += len;
    }
    out
}

/// The analysis file of the track titled `title` in rekordbox's list
/// `list`, on the stick (its eDB path).
fn usb_analysis_file(setup: &Setup, title: &str) -> PathBuf {
    usb_analysis_file_in(setup, "Friday", title)
}

fn usb_analysis_file_in(setup: &Setup, list: &str, title: &str) -> PathBuf {
    let path: String = setup
        .edb()
        .query_row(
            "SELECT c.analysisDataFilePath FROM playlist_content pc
             JOIN playlist p ON p.playlist_id = pc.playlist_id
             JOIN content c ON c.content_id = pc.content_id
             WHERE p.name = ?1 AND c.title = ?2",
            [list, title],
            |r| r.get(0),
        )
        .expect("analysis path");
    setup.usb.join(path.trim_start_matches('/'))
}

fn row<'a>(rows: &'a [BatchExportRow], name: &str) -> &'a BatchExportRow {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("no row {name}: {rows:?}"))
}

#[test]
fn a_rekordbox_list_exports_straight_from_master_db() {
    let setup = Setup::new(&["Amber", "Basalt"]);
    let master = create_master_db(&setup, &[("201", "Amber"), ("202", "Basalt")]);
    set_rekordbox_list(&master, "11", &["202", "201"]);
    let _libraries = Libraries::point_at(Some(&master), None);

    let rows = setup.overview(ExportSource::Rekordbox);
    let friday = row(&rows, "Friday");
    assert_eq!(friday.playlist_id, "rekordbox:playlist:11");
    assert_eq!(friday.track_count, 2);
    assert_eq!(
        friday.analyze_count, 0,
        "rekordbox's lists need no analysis"
    );
    assert!(friday.disabled_reason.is_none(), "{friday:?}");
    assert!(
        rows.iter().all(|row| row.name != "Sets"),
        "a folder is not a list: {rows:?}"
    );

    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], false);
    setup.check_usb();

    assert_eq!(setup.count("tracks"), 0, "no app tracks");
    assert_eq!(setup.count("playlists"), 0, "no app playlists");
    assert_eq!(setup.usb_titles("Friday"), ["Basalt", "Amber"]);

    // rekordbox's own ids.
    let edb = setup.edb();
    let ids: Vec<(String, i64, i64)> = edb
        .prepare("SELECT title, masterDbId, masterContentId FROM content ORDER BY title")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        ids,
        [
            ("Amber".to_string(), RB_DB_ID, 201),
            ("Basalt".to_string(), RB_DB_ID, 202)
        ]
    );

    // The folder came along.
    let folder: (i64, String) = edb
        .query_row(
            "SELECT f.attribute, f.name FROM playlist p JOIN playlist f
               ON f.playlist_id = p.playlist_id_parent WHERE p.name = 'Friday'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("Friday's folder");
    assert_eq!(folder.1, "Sets");

    // rekordbox's analysis as it is, apart from its path.
    for (id, title) in [("201", "Amber"), ("202", "Basalt")] {
        let dat = usb_analysis_file(&setup, title);
        let source = master
            .parent()
            .unwrap()
            .join(format!("share/PIONEER/USBANLZ/{id}/ANLZ0000.DAT"));
        assert_eq!(
            without_ppth(&fs::read(&dat).expect("usb dat")),
            without_ppth(&fs::read(&source).expect("source dat")),
            "{title}'s .DAT"
        );
        assert_eq!(
            without_ppth(&fs::read(dat.with_extension("EXT")).expect("usb ext")),
            without_ppth(&fs::read(source.with_extension("EXT")).expect("source ext")),
            "{title}'s .EXT"
        );
    }

    // rekordbox's hot cue, with its memory point as the export writes one.
    let cues: Vec<i64> = edb
        .prepare(
            "SELECT DISTINCT cu.inUsec FROM cue cu JOIN content c ON c.content_id = cu.content_id
             WHERE c.title = 'Amber'",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(cues, [1_000_000]);
    drop(edb);

    // Same on the stick; then the list changes in rekordbox.
    let rows = setup.overview(ExportSource::Rekordbox);
    assert_eq!(row(&rows, "Friday").status, BatchExportStatus::OnStick);
    assert_ne!(row(&rows, "Friday").last_exported_at, "");
    set_rekordbox_list(&master, "11", &["202"]);
    let rows = setup.overview(ExportSource::Rekordbox);
    assert_ne!(row(&rows, "Friday").status, BatchExportStatus::OnStick);

    // A re-export with nothing changed rewrites no analysis file.
    set_rekordbox_list(&master, "11", &["202", "201"]);
    let dat = usb_analysis_file(&setup, "Amber");
    let modified = fs::metadata(&dat).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], false);
    assert_eq!(fs::metadata(&dat).unwrap().modified().unwrap(), modified);
}

#[test]
fn a_rekordbox_mirror_export_removes_what_the_list_dropped_unless_held_elsewhere() {
    let setup = Setup::new(&["Amber", "Basalt", "Cobalt"]);
    let master = create_master_db(
        &setup,
        &[("201", "Amber"), ("202", "Basalt"), ("203", "Cobalt")],
    );
    set_rekordbox_list(&master, "11", &["201", "202", "203"]);
    set_rekordbox_list(&master, "13", &["203"]);
    let _libraries = Libraries::point_at(Some(&master), None);
    setup.export(
        ExportSource::Rekordbox,
        &["rekordbox:playlist:11", "rekordbox:playlist:13"],
        false,
    );
    assert_eq!(setup.usb_audio().len(), 3);
    let amber_dat = usb_analysis_file(&setup, "Amber");

    set_rekordbox_list(&master, "11", &["202"]);
    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], true);
    setup.check_usb();
    assert_eq!(setup.usb_titles("Friday"), ["Basalt"]);
    assert_eq!(setup.usb_titles("Openers"), ["Cobalt"]);
    let audio = setup.usb_audio();
    assert!(
        !audio.iter().any(|name| name.contains("Amber")),
        "dropped and held nowhere: {audio:?}"
    );
    assert!(
        audio.iter().any(|name| name.contains("Cobalt")),
        "Openers holds it: {audio:?}"
    );
    assert!(!amber_dat.exists(), "its analysis went with it");
    assert_eq!(setup.count("tracks"), 0);
}

#[test]
fn a_rekordbox_list_mirrors_over_an_app_export_of_the_same_name() {
    let setup = Setup::new(&["Amber", "Basalt", "Cobalt", "Dune"]);
    let app_tracks = setup.scan_app_tracks();
    let app_openers = setup.app_playlist(
        "Openers",
        vec![app_tracks["Basalt"].clone(), app_tracks["Cobalt"].clone()],
    );
    let keeper = setup.app_playlist("Keeper", vec![app_tracks["Cobalt"].clone()]);
    setup.export_app(&app_openers, false);
    setup.export_app(&keeper, false);
    assert_eq!(setup.usb_titles("Openers"), ["Basalt", "Cobalt"]);
    let app_rows_before = setup.count("tracks");

    let master = create_master_db(&setup, &[("201", "Amber"), ("204", "Dune")]);
    set_rekordbox_list(&master, "13", &["201", "204"]);
    let _libraries = Libraries::point_at(Some(&master), None);
    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:13"], true);
    setup.check_usb();

    assert_eq!(setup.usb_titles("Openers"), ["Amber", "Dune"]);
    assert_eq!(setup.usb_titles("Keeper"), ["Cobalt"]);
    let audio = setup.usb_audio();
    assert!(
        !audio.iter().any(|name| name.contains("Basalt")),
        "the app export's track the rekordbox list dropped: {audio:?}"
    );
    assert!(
        audio.iter().any(|name| name.contains("Cobalt")),
        "another playlist holds it: {audio:?}"
    );
    assert_eq!(
        setup.count("tracks"),
        app_rows_before,
        "app tracks untouched"
    );
}

/// Gives `content_ids` one artwork file under rekordbox's `share`.
fn share_artwork(master: &Path, content_ids: &[&str]) {
    let dir = master.parent().unwrap().join("share/PIONEER/Artwork/00");
    fs::create_dir_all(&dir).expect("artwork dir");
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/artwork/embedded_cover.jpg"),
        dir.join("a1.jpg"),
    )
    .expect("copy artwork");
    let conn = backend::edb::create_master_db_at(master).expect("open master db");
    for id in content_ids {
        conn.execute(
            "UPDATE djmdContent SET ImagePath = '/PIONEER/Artwork/00/a1.jpg' WHERE ID = ?1",
            [id],
        )
        .expect("set artwork");
    }
}

#[test]
fn a_dropped_tracks_artwork_stays_while_another_track_shows_it() {
    let setup = Setup::new(&["Amber", "Basalt", "Cobalt"]);
    let master = create_master_db(
        &setup,
        &[("201", "Amber"), ("202", "Basalt"), ("203", "Cobalt")],
    );
    share_artwork(&master, &["201", "203"]);
    set_rekordbox_list(&master, "11", &["201", "202"]);
    set_rekordbox_list(&master, "13", &["203"]);
    let _libraries = Libraries::point_at(Some(&master), None);
    setup.export(
        ExportSource::Rekordbox,
        &["rekordbox:playlist:11", "rekordbox:playlist:13"],
        false,
    );
    // As on a stick rekordbox wrote: Cobalt shows Amber's artwork file.
    let edb = setup.edb();
    let (amber_image, amber_art): (i64, String) = edb
        .query_row(
            "SELECT i.image_id, i.path FROM content c JOIN image i ON i.image_id = c.image_id
             WHERE c.title = 'Amber'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("Amber's artwork");
    edb.execute(
        "UPDATE content SET image_id = ?1 WHERE title = 'Cobalt'",
        [amber_image],
    )
    .expect("share the artwork");
    drop(edb);
    let amber_art = setup.usb.join(amber_art.trim_start_matches('/'));
    assert!(amber_art.is_file());

    // Friday drops Amber; Openers' Cobalt isn't in this export.
    set_rekordbox_list(&master, "11", &["202"]);
    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], true);
    assert_eq!(setup.usb_titles("Friday"), ["Basalt"]);
    assert!(
        !setup.usb_audio().iter().any(|name| name.contains("Amber")),
        "Amber left the stick"
    );
    assert!(amber_art.is_file(), "Cobalt still shows its artwork");
}

#[test]
fn a_purge_leaves_only_the_chosen_library_lists() {
    let setup = Setup::new(&["Amber", "Basalt"]);
    let master = create_master_db(&setup, &[("201", "Amber"), ("202", "Basalt")]);
    set_rekordbox_list(&master, "11", &["201"]);
    set_rekordbox_list(&master, "13", &["202"]);
    let _libraries = Libraries::point_at(Some(&master), None);
    setup.export(
        ExportSource::Rekordbox,
        &["rekordbox:playlist:11", "rekordbox:playlist:13"],
        false,
    );
    assert_eq!(setup.usb_audio().len(), 2);

    setup.export_with(
        ExportSource::Rekordbox,
        &["rekordbox:playlist:13"],
        true,
        true,
    );
    setup.check_usb();
    let names: Vec<String> = setup
        .edb()
        .prepare("SELECT name FROM playlist WHERE attribute = 0 ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(names, ["Openers"]);
    let audio = setup.usb_audio();
    assert_eq!(audio.len(), 1, "{audio:?}");
    assert!(
        audio.iter().all(|name| name.contains("Basalt")),
        "{audio:?}"
    );
}

#[test]
fn a_file_that_is_also_an_app_track_gets_rekordboxs_values_and_bundle() {
    let setup = Setup::new(&["Amber"]);
    let app_tracks = setup.scan_app_tracks();
    let app_list = setup.app_playlist("Mine", vec![app_tracks["Amber"].clone()]);
    setup.export_app(&app_list, false);
    let app_bpm_before: f64 = setup
        .app_db()
        .query_row("SELECT bpm FROM tracks", [], |r| r.get(0))
        .unwrap();

    let master = create_master_db(&setup, &[("201", "Amber")]);
    set_rekordbox_list(&master, "11", &["201"]);
    let _libraries = Libraries::point_at(Some(&master), None);
    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], false);
    setup.check_usb();

    let (tempo, master_content_id): (i64, i64) = setup
        .edb()
        .query_row(
            "SELECT c.bpmx100, c.masterContentId FROM playlist_content pc
             JOIN playlist p ON p.playlist_id = pc.playlist_id
             JOIN content c ON c.content_id = pc.content_id WHERE p.name = 'Friday'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("Friday's track");
    assert_eq!(tempo, 12600, "rekordbox's tempo");
    let rows: i64 = setup
        .edb()
        .query_row("SELECT COUNT(*) FROM content", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1, "one USB track for the one file");
    assert_eq!(setup.usb_titles("Mine"), ["Amber"]);
    assert_eq!(master_content_id, 201);
    let dat = usb_analysis_file(&setup, "Amber");
    let source = master
        .parent()
        .unwrap()
        .join("share/PIONEER/USBANLZ/201/ANLZ0000.DAT");
    assert_eq!(
        without_ppth(&fs::read(&dat).unwrap()),
        without_ppth(&fs::read(&source).unwrap()),
        "the stick's bundle is rekordbox's"
    );
    let app_bpm_after: f64 = setup
        .app_db()
        .query_row("SELECT bpm FROM tracks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(app_bpm_after, app_bpm_before, "the app track is unchanged");
}

#[test]
fn an_app_playlists_mirror_export_prunes_from_the_stick() {
    let setup = Setup::new(&["Amber", "Basalt"]);
    let app_tracks = setup.scan_app_tracks();
    let list = setup.app_playlist(
        "Mine",
        vec![app_tracks["Amber"].clone(), app_tracks["Basalt"].clone()],
    );
    setup.export_app(&list, false);
    assert_eq!(setup.usb_audio().len(), 2);
    let removed = setup.backend.remove_tracks_from_playlist(
        backend::models::RemoveTracksFromPlaylistRequest {
            playlist_id: list.clone(),
            entry_ids: Vec::new(),
            track_ids: vec![app_tracks["Amber"].clone()],
        },
    );
    assert!(removed.ok, "remove: {removed:?}");
    setup.export_app(&list, true);
    setup.check_usb();
    assert_eq!(setup.usb_titles("Mine"), ["Basalt"]);
    let audio = setup.usb_audio();
    assert_eq!(audio.len(), 1, "{audio:?}");
}

// --- Mixxx -----------------------------------------------------------------

/// A Mixxx library with one playlist ("Warmup", id 1) of `titles`.
fn create_mixxx_db(setup: &Setup, titles: &[&str]) -> PathBuf {
    let path = setup.root.path().join("mixxxdb.sqlite");
    let conn = Connection::open(&path).expect("create mixxx db");
    conn.execute_batch(
        r#"
        CREATE TABLE track_locations (
          id INTEGER PRIMARY KEY, location TEXT, filename TEXT, directory TEXT,
          filesize INTEGER, fs_deleted INTEGER, needs_verification INTEGER
        );
        CREATE TABLE library (
          id INTEGER PRIMARY KEY, artist TEXT, title TEXT, album TEXT, location INTEGER,
          duration REAL, bpm REAL, key TEXT, key_id INTEGER, samplerate INTEGER,
          mixxx_deleted INTEGER, coverart_type INTEGER, coverart_location TEXT, genre TEXT
        );
        CREATE TABLE cues (
          id INTEGER PRIMARY KEY, track_id INTEGER, type INTEGER, position REAL,
          length REAL, hotcue INTEGER, label TEXT, color INTEGER
        );
        CREATE TABLE Playlists (
          id INTEGER PRIMARY KEY, name TEXT, position INTEGER, hidden INTEGER,
          date_created TEXT, date_modified TEXT, locked INTEGER
        );
        CREATE TABLE PlaylistTracks (
          id INTEGER PRIMARY KEY, playlist_id INTEGER, track_id INTEGER, position INTEGER
        );
        CREATE TABLE crates (id INTEGER PRIMARY KEY, name TEXT, count INTEGER, show INTEGER);
        CREATE TABLE crate_tracks (crate_id INTEGER, track_id INTEGER);
        INSERT INTO Playlists (id, name, position, hidden, locked) VALUES (1, 'Warmup', 1, 0, 0);
        "#,
    )
    .expect("create mixxx schema");
    for (index, title) in titles.iter().enumerate() {
        let id = index as i64 + 1;
        let file = setup.media_file(title);
        conn.execute(
            "INSERT INTO track_locations (id, location, filesize, fs_deleted) VALUES (?1, ?2, 1, 0)",
            params![id, file.to_string_lossy()],
        )
        .expect("insert location");
        conn.execute(
            "INSERT INTO library (id, artist, title, album, location, duration, bpm, key,
               key_id, samplerate, mixxx_deleted, genre)
             VALUES (?1, 'Lumen Drift', ?2, '', ?1, 3.0, 124.0, 'Am', 0, 44100, 0, '')",
            params![id, title],
        )
        .expect("insert library row");
        conn.execute(
            "INSERT INTO PlaylistTracks (playlist_id, track_id, position) VALUES (1, ?1, ?2)",
            params![id, id],
        )
        .expect("insert playlist track");
    }
    path
}

#[test]
fn a_mixxx_list_imports_and_analyzes_only_what_the_app_lacks() {
    let setup = Setup::new(&["Amber", "Basalt", "Cobalt"]);
    // The app has Amber, analyzed; Basalt and Cobalt are only Mixxx's.
    let scan = setup.backend.scan_library(ScanLibraryRequest {
        source_roots: vec![setup.media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan: {scan:?}");
    let conn = setup.app_db();
    let amber: String = conn
        .query_row(
            "SELECT id FROM tracks WHERE title LIKE '%Amber%'",
            [],
            |r| r.get(0),
        )
        .expect("amber");
    conn.execute("DELETE FROM tracks WHERE id != ?1", [&amber])
        .expect("keep only Amber");
    drop(conn);
    seed_tracks_as_analyzed(&setup.data_dir, std::slice::from_ref(&amber));

    let mixxx = create_mixxx_db(&setup, &["Amber", "Basalt", "Cobalt"]);
    // Cobalt is gone since Mixxx's last scan.
    fs::remove_file(setup.media_file("Cobalt")).expect("remove Cobalt");
    let _libraries = Libraries::point_at(None, Some(&mixxx));

    let rows = setup.overview(ExportSource::Mixxx);
    let warmup = row(&rows, "Warmup");
    assert_eq!(warmup.playlist_id, "mixxx:playlist:1");
    assert_eq!(warmup.analyze_count, 1, "Basalt: {warmup:?}");
    assert!(warmup.disabled_reason.is_none(), "{warmup:?}");

    let exported = setup.export(ExportSource::Mixxx, &["mixxx:playlist:1"], false);
    setup.check_usb();
    assert_eq!(exported.exported_playlists, 1);
    assert_eq!(setup.count("tracks"), 2, "Basalt joined the app");
    assert_eq!(setup.count("playlists"), 0, "no app playlist");
    assert_eq!(setup.usb_titles("Warmup").len(), 2, "Cobalt left out");
    let basalt_bpm: Option<f64> = setup
        .app_db()
        .query_row(
            "SELECT bpm FROM tracks WHERE file_path LIKE '%Basalt%'",
            [],
            |r| r.get(0),
        )
        .expect("Basalt");
    assert_eq!(basalt_bpm, Some(124.0), "Mixxx's tempo kept");

    let rows = setup.overview(ExportSource::Mixxx);
    assert_eq!(row(&rows, "Warmup").analyze_count, 0);
    assert_eq!(row(&rows, "Warmup").status, BatchExportStatus::OnStick);
}

/// Adds a hot cue to a bundle on the stick, as a player does.
fn add_hot_cue_on_player(ext: &Path, position_ms: u32) {
    use backend::anlz::{AnlzAnalysisEdits, AnlzCue, apply_analysis_edits_to_anlz};
    let cues = [AnlzCue {
        position_ms,
        hot_cue: 1,
        ..Default::default()
    }];
    let edits = AnlzAnalysisEdits {
        bpm: None,
        duration_ms: None,
        first_beat_ms: None,
        cues: Some(&cues),
    };
    for path in [ext.with_extension("DAT"), ext.to_path_buf()] {
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, apply_analysis_edits_to_anlz(&bytes, &edits)).unwrap();
    }
    assert_eq!(hot_cues(ext), [position_ms], "the player's cue");
}

fn hot_cues(ext: &Path) -> Vec<u32> {
    backend::anlz::read_cues_from_anlz(&fs::read(ext).unwrap())
        .iter()
        .filter(|cue| cue.hot_cue != 0)
        .map(|cue| cue.position_ms)
        .collect()
}

#[test]
fn a_rekordbox_export_replaces_cues_set_on_a_player() {
    let setup = Setup::new(&["Amber"]);
    let master = create_master_db(&setup, &[("201", "Amber")]);
    set_rekordbox_list(&master, "11", &["201"]);
    let _libraries = Libraries::point_at(Some(&master), None);
    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], false);
    let ext = usb_analysis_file(&setup, "Amber").with_extension("EXT");
    let before = hot_cues(&ext);
    add_hot_cue_on_player(&ext, 1_620);

    setup.export(ExportSource::Rekordbox, &["rekordbox:playlist:11"], false);
    assert_eq!(hot_cues(&ext), before, "rekordbox's own cues");
}

#[test]
fn a_mixxx_export_replaces_the_players_and_the_apps_cues_with_mixxxs() {
    let setup = Setup::new(&["Amber"]);
    let mixxx = create_mixxx_db(&setup, &["Amber"]);
    // A hot cue at 1 s: Mixxx counts interleaved stereo samples.
    Connection::open(&mixxx)
        .unwrap()
        .execute(
            "INSERT INTO cues (track_id, type, position, hotcue) VALUES (1, 1, 88200, 0)",
            [],
        )
        .unwrap();
    let _libraries = Libraries::point_at(None, Some(&mixxx));
    setup.export(ExportSource::Mixxx, &["mixxx:playlist:1"], false);
    let title = setup.usb_titles("Warmup").pop().expect("one track");
    let ext = usb_analysis_file_in(&setup, "Warmup", &title).with_extension("EXT");
    assert_eq!(hot_cues(&ext), [1_000]);
    let library_cues = || -> Vec<i64> {
        setup
            .app_db()
            .prepare("SELECT position_ms FROM track_cues ORDER BY position_ms")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(library_cues(), [1_000], "imported with the track");
    setup
        .app_db()
        .execute("UPDATE track_cues SET position_ms = 1500", [])
        .unwrap();
    add_hot_cue_on_player(&ext, 1_620);

    setup.export(ExportSource::Mixxx, &["mixxx:playlist:1"], false);
    assert_eq!(hot_cues(&ext), [1_000], "Mixxx's cue");
    assert_eq!(library_cues(), [1_500], "the app track is unchanged");
}
