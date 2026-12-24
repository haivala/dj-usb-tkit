//! Builds the demo data the docs' screenshots and animations are recorded
//! from (see `vanilla-ui/scripts/doc-media/record.mjs`), through the real
//! backend: `doc_media_demo <data_dir> <ops.json>` runs the ops in order on
//! the app's data dir. The recorder runs it once per moment of the demo's
//! timeline, each on its own fixed clock (libfaketime), so every date the
//! media show is the same on each recording.
//!
//! The ops (JSON objects, by `op`):
//! - `addSources { paths }`, `sourceEnabled { path, enabled }`: library folders.
//! - `analyze`: analyzes every track listed.
//! - `convert { folder, titles }`: the transcode folder, and an MP3 of each track.
//! - `playlist { name, folder?, titles }`: a playlist (in the top-level
//!   library folder `folder`, made the first time it's named), with tracks.
//! - `trackEdits { tracks }`: `{ title: { rating?, colorId?, cueBeats? } }`, a rating
//!   and colour as the track row saves them, and hot cues on those beats of the grid.
//! - `setting { key, value }`: a saved setting, as the frontend saves it.
//! - `initUsb { usbRoot, name }`, `export { usbRoot, playlist }` (with the
//!   backup before it, as the app's default), `connect { usbRoot }` (as the
//!   app connects a USB: selected, then checked, which reads what a player
//!   changed).
//! - `playerHistory { usbRoot, titles }`: a session played on an older player
//!   (written to the PDB only).
//! - `playerMenu { usbRoot, action, name }`: an edit in the Player Menu editor.
//! - `repair { usbRoot }`: Repair USB.
//! - `breakCopy { from, to }`: a copy of the USB with one audio file renamed,
//!   one analysis file emptied and one playlist entry (and its track) dropped
//!   from the eDB only.
//! - `mixxxDb { path, playlists, crates, setLogs }` (each `[{ name, titles }]`)
//!   and `rekordboxDb { path, drive, playlists, folders, history, differ }`:
//!   a Mixxx / rekordbox library of the demo tracks, with those lists;
//!   `differ` gives rekordbox other values for some tracks (`{ title: { bpm?,
//!   key?, cues? } }`), so importing asks which to keep.
//! - `scanMixxx { path }`, `externalEnabled { library, enabled }`: a Mixxx
//!   library imported, and an imported library switched on or off.
use backend::models::{AnalyzeNewTracksRequest, BrowseSourceFilesRequest};
use backend::service::BackendService;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn fail(what: &str, err: impl backend::i18n::IntoArg) -> ! {
    eprintln!("{what} failed: {}", backend::i18n::shown(err));
    std::process::exit(1);
}

/// A request from its camelCase JSON, as the frontend sends it.
fn request<T: DeserializeOwned>(what: &str, value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| fail(what, e))
}

fn str_of<'a>(op: &'a Value, key: &str) -> &'a str {
    op[key]
        .as_str()
        .unwrap_or_else(|| fail("ops", format!("{} needs {key:?}", op["op"])))
}

fn titles_of(op: &Value, key: &str) -> Vec<String> {
    op[key]
        .as_array()
        .unwrap_or_else(|| fail("ops", format!("{} needs {key:?}", op["op"])))
        .iter()
        .map(|t| t.as_str().expect("title").to_string())
        .collect()
}

/// Every track listed (the switched-on folders'), as the frontend gets them.
fn library(svc: &BackendService) -> Vec<Value> {
    let items = svc
        .browse_source_files(BrowseSourceFilesRequest {
            limit: 0,
            ..Default::default()
        })
        .unwrap_or_else(|e| fail("browse_source_files", e))
        .items;
    serde_json::to_value(items)
        .expect("serialize")
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn track<'a>(tracks: &'a [Value], title: &str) -> &'a Value {
    tracks
        .iter()
        .find(|t| t["title"] == title)
        .unwrap_or_else(|| fail("demo", format!("no track titled {title:?}")))
}

fn ids_of(tracks: &[Value], titles: &[String]) -> Vec<String> {
    titles
        .iter()
        .map(|title| track(tracks, title)["id"].as_str().expect("id").to_string())
        .collect()
}

fn main() {
    let args = env::args().collect::<Vec<_>>();
    if args.len() != 3 {
        eprintln!(
            "usage: cargo run --features dev-tools --bin doc_media_demo -- <data_dir> <ops.json>"
        );
        std::process::exit(2);
    }
    // As the desktop app starts: USB writes staged in this computer's cache,
    // where older backups are archived too.
    backend::service::usb::staging::init_cache_root(Path::new(&args[1]));
    let svc = BackendService::new(&args[1]).unwrap_or_else(|e| fail("open backend", e));
    let ops: Vec<Value> =
        serde_json::from_str(&fs::read_to_string(&args[2]).unwrap_or_else(|e| fail("read ops", e)))
            .unwrap_or_else(|e| fail("parse ops", e));
    for op in &ops {
        run_op(&svc, op);
    }
}

fn run_op(svc: &BackendService, op: &Value) {
    match str_of(op, "op") {
        "addSources" => {
            svc.add_source_folders(request(
                "add_source_folders",
                json!({ "paths": op["paths"] }),
            ))
            .unwrap_or_else(|e| fail("add_source_folders", e));
        }
        "sourceEnabled" => {
            svc.set_source_folder_enabled(request(
                "set_source_folder_enabled",
                json!({ "path": op["path"], "enabled": op["enabled"] }),
            ))
            .unwrap_or_else(|e| fail("set_source_folder_enabled", e));
        }
        "analyze" => {
            let ids = library(svc)
                .iter()
                .map(|t| t["id"].as_str().expect("id").to_string())
                .collect();
            svc.analyze_new_tracks(AnalyzeNewTracksRequest {
                track_ids: ids,
                ..Default::default()
            })
            .unwrap_or_else(|e| fail("analyze_new_tracks", e));
        }
        "convert" => convert(svc, op),
        "playlist" => {
            let id = create_playlist(svc, op);
            let tracks = library(svc);
            add_tracks(svc, &id, &ids_of(&tracks, &titles_of(op, "titles")));
        }
        "trackEdits" => edit_tracks(svc, op),
        "setting" => {
            svc.set_frontend_setting(request(
                "set_frontend_setting",
                json!({ "key": op["key"], "value": op["value"] }),
            ))
            .unwrap_or_else(|e| fail("set_frontend_setting", e));
        }
        "initUsb" => {
            let usb_root = str_of(op, "usbRoot");
            svc.initialize_usb(request("initialize_usb", json!({ "usbRoot": usb_root })))
                .unwrap_or_else(|e| fail("initialize_usb", e));
            svc.set_usb_device_name(request(
                "set_usb_device_name",
                json!({ "usbRoot": usb_root, "name": op["name"] }),
            ))
            .unwrap_or_else(|e| fail("set_usb_device_name", e));
        }
        "connect" => {
            svc.select_usb(request("select_usb", json!({ "path": op["usbRoot"] })))
                .unwrap_or_else(|e| fail("select_usb", e));
            svc.run_usb_diagnostics_with_progress(
                request("run_usb_diagnostics", json!({ "usbRoot": op["usbRoot"] })),
                |_, _, _| {},
            )
            .unwrap_or_else(|e| fail("run_usb_diagnostics", e));
        }
        "export" => {
            let name = str_of(op, "playlist");
            let playlist_id = playlist_id(svc, name);
            svc.export_to_usb_with_progress(
                request(
                    "export_to_usb",
                    json!({ "usbRoot": op["usbRoot"], "playlistId": playlist_id }),
                ),
                |_, _, _| {},
            )
            .unwrap_or_else(|e| fail("export_to_usb", e));
        }
        "playerHistory" => {
            backend::service::usb::player_history::append_player_history_session(
                Path::new(str_of(op, "usbRoot")),
                &titles_of(op, "titles"),
            )
            .unwrap_or_else(|e| fail("player history", e));
        }
        "playerMenu" => player_menu(svc, op),
        "repair" => {
            let done = svc
                .repair_usb_diagnostics_with_progress(
                    request(
                        "repair_usb_diagnostics",
                        json!({ "usbRoot": op["usbRoot"] }),
                    ),
                    |_, _, _| {},
                )
                .unwrap_or_else(|e| fail("repair_usb_diagnostics", e));
            let done = serde_json::to_value(done).expect("serialize");
            if done["nameNeeded"] == true {
                fail("repair_usb_diagnostics", "it asks for a playlist name");
            }
        }
        "breakCopy" => break_usb_copy(Path::new(str_of(op, "from")), Path::new(str_of(op, "to"))),
        "mixxxDb" => write_mixxx_db(&library(svc), op),
        "rekordboxDb" => write_rekordbox_db(&library(svc), op),
        "scanMixxx" => {
            svc.scan_mixxx_db(request("scan_mixxx_db", json!({ "path": op["path"] })))
                .unwrap_or_else(|e| fail("scan_mixxx_db", e));
        }
        "externalEnabled" => {
            svc.set_external_library_enabled(request(
                "set_external_library_enabled",
                json!({ "library": op["library"], "enabled": op["enabled"] }),
            ))
            .unwrap_or_else(|e| fail("set_external_library_enabled", e));
        }
        other => fail("ops", format!("unknown op {other:?}")),
    }
}

/// The ratings, colours and cues of the op's `tracks`.
fn edit_tracks(svc: &BackendService, op: &Value) {
    let listed = library(svc);
    let edits = op["tracks"]
        .as_object()
        .unwrap_or_else(|| fail("ops", "trackEdits needs \"tracks\""));
    for (title, edit) in edits {
        let id = &track(&listed, title)["id"];
        svc.save_track_metadata_edits(request(
            "save_track_metadata_edits",
            json!({ "trackIds": [id], "rating": edit["rating"], "colorId": edit["colorId"] }),
        ))
        .unwrap_or_else(|e| fail("save_track_metadata_edits", e));
        let Some(beats) = edit["cueBeats"].as_array() else {
            continue;
        };
        let detail = svc
            .get_track_detail(request("get_track_detail", json!({ "trackId": id })))
            .unwrap_or_else(|e| fail("get_track_detail", e));
        let detail = serde_json::to_value(detail).expect("serialize");
        let bpm = detail["track"]["bpm"].as_f64().expect("bpm");
        let first_beat_ms = detail["firstBeatMs"].as_f64().unwrap_or(0.0);
        let cues = beats
            .iter()
            .map(|beat| {
                let beat = beat.as_f64().expect("beat");
                json!({
                    "positionMs": (first_beat_ms + beat * 60_000.0 / bpm).round() as u64,
                    "colorId": 5,
                    "name": "",
                })
            })
            .collect::<Vec<_>>();
        svc.save_track_analysis_edits(request(
            "save_track_analysis_edits",
            json!({ "trackId": id, "cues": cues }),
        ))
        .unwrap_or_else(|e| fail("save_track_analysis_edits", e));
    }
}

/// The id of the library playlist `name`.
fn playlist_id(svc: &BackendService, name: &str) -> String {
    svc.playlists_state()
        .unwrap_or_else(|e| fail("playlists_state", e))
        .playlists
        .into_iter()
        .find(|p| p.name == name)
        .map(|p| p.id)
        .unwrap_or_else(|| fail("demo", format!("no playlist {name:?}")))
}

/// The playlist `spec` names (`{ name, folder? }`), made empty in the
/// library: in the top-level folder `folder` when given, which is made the
/// first time it's named.
fn create_playlist(svc: &BackendService, spec: &Value) -> String {
    let folder_id = spec["folder"].as_str().map(|name| {
        let state = svc
            .playlists_state()
            .unwrap_or_else(|e| fail("playlists_state", e));
        state
            .folders
            .iter()
            .find(|folder| folder.name == name && folder.parent_id.is_none())
            .map(|folder| folder.id.clone())
            .unwrap_or_else(|| {
                svc.create_playlist_folder(request(
                    "create_playlist_folder",
                    json!({ "name": name }),
                ))
                .unwrap_or_else(|e| fail("create_playlist_folder", e))
                .folder_id
            })
    });
    svc.create_playlist(request(
        "create_playlist",
        json!({ "name": spec["name"], "folderId": folder_id }),
    ))
    .unwrap_or_else(|e| fail("create_playlist", e))
    .playlist_id
}

fn add_tracks(svc: &BackendService, playlist_id: &str, track_ids: &[String]) {
    if track_ids.is_empty() {
        return;
    }
    let roots = svc
        .get_library_sources()
        .unwrap_or_else(|e| fail("get_library_sources", e))
        .folders
        .into_iter()
        .map(|folder| folder.path)
        .collect::<Vec<_>>();
    svc.add_library_selection_to_playlists(request(
        "add_library_selection_to_playlists",
        json!({ "playlistIds": [playlist_id], "sourceRoots": roots, "trackIds": track_ids }),
    ))
    .unwrap_or_else(|e| fail("add_library_selection_to_playlists", e));
}

/// Convert…: the transcode folder `folder`, and an MP3 of each track titled
/// in `titles`.
fn convert(svc: &BackendService, op: &Value) {
    svc.set_transcode_folder(request(
        "set_transcode_folder",
        json!({ "path": op["folder"] }),
    ))
    .unwrap_or_else(|e| fail("set_transcode_folder", e));
    let track_ids = ids_of(&library(svc), &titles_of(op, "titles"));
    let made = svc
        .transcode_tracks_with_progress(
            request(
                "transcode_tracks",
                json!({ "trackIds": track_ids, "format": "mp3" }),
            ),
            |_| {},
        )
        .unwrap_or_else(|e| fail("transcode_tracks", e));
    if made.transcoded != track_ids.len() {
        fail("transcode_tracks", made.summary);
    }
}

/// One Player Menu edit (`action`: add, remove, moveUp, moveDown) of the
/// category `name`.
fn player_menu(svc: &BackendService, op: &Value) {
    let usb_root = str_of(op, "usbRoot");
    let name = str_of(op, "name");
    let menu = svc
        .get_usb_player_menu_config(request(
            "get_usb_player_menu_config",
            json!({ "usbRoot": usb_root }),
        ))
        .unwrap_or_else(|e| fail("get_usb_player_menu_config", e));
    let items = menu.current_items.iter().chain(&menu.available_items);
    let Some(item) = items.clone().find(|item| item.name == name) else {
        let names = items.map(|item| item.name.as_str()).collect::<Vec<_>>();
        fail("player menu", format!("no {name:?} in {names:?}"));
    };
    svc.update_usb_player_menu_config(request(
        "update_usb_player_menu_config",
        json!({ "usbRoot": usb_root, "action": op["action"], "kind": item.kind }),
    ))
    .unwrap_or_else(|e| fail("update_usb_player_menu_config", e));
}

/// The demo library as Mixxx keeps it at `path`: every track (no BPM, key or
/// cues of its own, so importing changes nothing), and the playlists, crates
/// and set logs named.
fn write_mixxx_db(tracks: &[Value], op: &Value) {
    let path = Path::new(str_of(op, "path"));
    fs::create_dir_all(path.parent().expect("parent")).unwrap_or_else(|e| fail("mixxx dir", e));
    let conn = rusqlite::Connection::open(path).unwrap_or_else(|e| fail("create mixxx db", e));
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
        "#,
    )
    .unwrap_or_else(|e| fail("mixxx schema", e));
    let mixxx_id = |title: &str| {
        tracks
            .iter()
            .position(|t| t["title"] == title)
            .map(|i| i as i64 + 1)
            .unwrap_or_else(|| fail("mixxx", format!("no track titled {title:?}")))
    };
    for (i, t) in tracks.iter().enumerate() {
        let id = i as i64 + 1;
        let duration = t["durationMs"].as_f64().unwrap_or(0.0) / 1000.0;
        conn.execute(
            "INSERT INTO track_locations (id, location, fs_deleted) VALUES (?1, ?2, 0)",
            rusqlite::params![id, t["filePath"].as_str()],
        )
        .unwrap_or_else(|e| fail("mixxx location", e));
        conn.execute(
            "INSERT INTO library (id, artist, title, album, location, duration, samplerate, mixxx_deleted)
             VALUES (?1, ?2, ?3, ?4, ?1, ?5, 44100, 0)",
            rusqlite::params![id, t["artist"].as_str(), t["title"].as_str(), t["album"].as_str(), duration],
        )
        .unwrap_or_else(|e| fail("mixxx track", e));
    }
    // Playlists (hidden 0) and set logs (hidden 2: Mixxx's history).
    let lists = [("playlists", 0), ("setLogs", 2)];
    let mut next_id = 1;
    for (key, hidden) in lists {
        for list in op[key].as_array().into_iter().flatten() {
            conn.execute(
                "INSERT INTO Playlists (id, name, position, hidden, locked) VALUES (?1, ?2, ?1, ?3, 0)",
                rusqlite::params![next_id, str_of(list, "name"), hidden],
            )
            .unwrap_or_else(|e| fail("mixxx playlist", e));
            for (position, title) in titles_of(list, "titles").iter().enumerate() {
                conn.execute(
                    "INSERT INTO PlaylistTracks (playlist_id, track_id, position) VALUES (?1, ?2, ?3)",
                    rusqlite::params![next_id, mixxx_id(title), position as i64 + 1],
                )
                .unwrap_or_else(|e| fail("mixxx playlist track", e));
            }
            next_id += 1;
        }
    }
    for (i, list) in op["crates"].as_array().into_iter().flatten().enumerate() {
        let id = i as i64 + 1;
        conn.execute(
            "INSERT INTO crates (id, name, show) VALUES (?1, ?2, 1)",
            rusqlite::params![id, str_of(list, "name")],
        )
        .unwrap_or_else(|e| fail("mixxx crate", e));
        for title in titles_of(list, "titles") {
            conn.execute(
                "INSERT INTO crate_tracks (crate_id, track_id) VALUES (?1, ?2)",
                rusqlite::params![id, mixxx_id(&title)],
            )
            .unwrap_or_else(|e| fail("mixxx crate track", e));
        }
    }
}

/// The demo library as rekordbox (under Wine) keeps it at `path`, its files
/// on the Wine drive `drive` (e.g. `Z:`, the Linux root): every track, the
/// playlists named (`folders` holding theirs), history sessions (`{ name,
/// date, titles }`), and rekordbox's own values for the tracks in `differ`.
/// Without a BPM or key of its own a track has nothing to differ.
fn write_rekordbox_db(tracks: &[Value], op: &Value) {
    let path = Path::new(str_of(op, "path"));
    fs::create_dir_all(path.parent().expect("parent")).unwrap_or_else(|e| fail("rekordbox dir", e));
    let conn =
        backend::edb::create_master_db_at(path).unwrap_or_else(|e| fail("create master.db", e));
    conn.execute_batch(
        r#"
        CREATE TABLE djmdArtist (ID VARCHAR(255) PRIMARY KEY, Name TEXT);
        CREATE TABLE djmdAlbum (ID VARCHAR(255) PRIMARY KEY, Name TEXT);
        CREATE TABLE djmdKey (ID VARCHAR(255) PRIMARY KEY, ScaleName TEXT);
        CREATE TABLE djmdGenre (ID VARCHAR(255) PRIMARY KEY, Name TEXT);
        CREATE TABLE djmdContent (
          ID VARCHAR(255) PRIMARY KEY, FolderPath TEXT, Title TEXT, SrcArtistName TEXT,
          ArtistID TEXT, AlbumID TEXT, BPM INTEGER, KeyID TEXT, Length INTEGER,
          AnalysisDataPath TEXT, ImagePath TEXT, GenreID TEXT, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdPlaylist (
          ID VARCHAR(255) PRIMARY KEY, Seq INTEGER, Name TEXT, Attribute INTEGER,
          ParentID VARCHAR(255), SmartList TEXT, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdSongPlaylist (
          ID VARCHAR(255) PRIMARY KEY, PlaylistID VARCHAR(255), ContentID VARCHAR(255),
          TrackNo INTEGER, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdHistory (
          ID VARCHAR(255) PRIMARY KEY, Seq INTEGER, Name TEXT, Attribute INTEGER,
          ParentID VARCHAR(255), DateCreated TEXT, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdSongHistory (
          ID VARCHAR(255) PRIMARY KEY, HistoryID VARCHAR(255), ContentID VARCHAR(255),
          TrackNo INTEGER, rb_local_deleted INTEGER DEFAULT 0
        );
        CREATE TABLE djmdCue (
          ID VARCHAR(255) PRIMARY KEY, ContentID VARCHAR(255), InMsec INTEGER,
          OutMsec INTEGER, Kind INTEGER, Color INTEGER, ColorTableIndex INTEGER,
          Comment TEXT, rb_local_deleted INTEGER DEFAULT 0
        );
        "#,
    )
    .unwrap_or_else(|e| fail("rekordbox schema", e));
    let drive = str_of(op, "drive");
    let differ = &op["differ"];
    let content_id = |title: &str| {
        tracks
            .iter()
            .position(|t| t["title"] == title)
            .map(|i| (i + 101).to_string())
            .unwrap_or_else(|| fail("rekordbox", format!("no track titled {title:?}")))
    };
    let mut keys = 0;
    let mut cues = 0;
    for t in tracks {
        let title = t["title"].as_str().expect("title");
        let id = content_id(title);
        let own = &differ[title];
        let key_id = own["key"].as_str().map(|key| {
            keys += 1;
            conn.execute(
                "INSERT INTO djmdKey VALUES (?1, ?2)",
                rusqlite::params![format!("k{keys}"), key],
            )
            .unwrap_or_else(|e| fail("rekordbox key", e));
            format!("k{keys}")
        });
        let bpm = own["bpm"].as_f64().map(|bpm| (bpm * 100.0).round() as i64);
        conn.execute(
            "INSERT INTO djmdContent (ID, FolderPath, Title, SrcArtistName, BPM, KeyID, Length)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                format!("{drive}{}", t["filePath"].as_str().expect("filePath")),
                title,
                t["artist"].as_str(),
                bpm,
                key_id,
                t["durationMs"].as_i64().unwrap_or(0) / 1000,
            ],
        )
        .unwrap_or_else(|e| fail("rekordbox track", e));
        // Hot cues: A, B, … (Kind 1, 2, …).
        for (slot, at) in own["cues"].as_array().into_iter().flatten().enumerate() {
            cues += 1;
            conn.execute(
                "INSERT INTO djmdCue (ID, ContentID, InMsec, OutMsec, Kind, Color, ColorTableIndex)
                 VALUES (?1, ?2, ?3, -1, ?4, -1, ?5)",
                rusqlite::params![
                    format!("q{cues}"),
                    id,
                    at.as_i64(),
                    slot as i64 + 1,
                    slot as i64 + 1
                ],
            )
            .unwrap_or_else(|e| fail("rekordbox cue", e));
        }
    }
    let mut next_id = 10;
    let mut entries = 0;
    let mut add_list = |name: &str, attribute: i64, parent: &str, seq: usize, titles: &[String]| {
        next_id += 1;
        let id = next_id.to_string();
        conn.execute(
            "INSERT INTO djmdPlaylist (ID, Seq, Name, Attribute, ParentID) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, seq as i64 + 1, name, attribute, parent],
        )
        .unwrap_or_else(|e| fail("rekordbox playlist", e));
        for (n, title) in titles.iter().enumerate() {
            entries += 1;
            conn.execute(
                "INSERT INTO djmdSongPlaylist (ID, PlaylistID, ContentID, TrackNo) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![format!("e{entries}"), id, content_id(title), n as i64 + 1],
            )
            .unwrap_or_else(|e| fail("rekordbox playlist entry", e));
        }
        id
    };
    let mut seq = 0;
    for list in op["playlists"].as_array().into_iter().flatten() {
        add_list(
            str_of(list, "name"),
            0,
            "root",
            seq,
            &titles_of(list, "titles"),
        );
        seq += 1;
    }
    for folder in op["folders"].as_array().into_iter().flatten() {
        let folder_id = add_list(str_of(folder, "name"), 1, "root", seq, &[]);
        seq += 1;
        for (i, list) in folder["playlists"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            add_list(
                str_of(list, "name"),
                0,
                &folder_id,
                i,
                &titles_of(list, "titles"),
            );
        }
    }
    // History: year and month folders, then the sessions.
    for (i, session) in op["history"].as_array().into_iter().flatten().enumerate() {
        let date = str_of(session, "date");
        let (year, month) = (&date[..4], &date[..7]);
        for (id, name, parent) in [(year, year, "root"), (month, &date[5..7], year)] {
            conn.execute(
                "INSERT OR IGNORE INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated)
                 VALUES (?1, 1, ?2, 1, ?3, ?4)",
                rusqlite::params![id, name.trim_start_matches('0'), parent, format!("{date} 00:00:00")],
            )
            .unwrap_or_else(|e| fail("rekordbox history folder", e));
        }
        let id = format!("h{}", i + 1);
        conn.execute(
            "INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated)
             VALUES (?1, ?2, ?3, 0, ?4, ?5)",
            rusqlite::params![
                id,
                i as i64 + 1,
                str_of(session, "name"),
                month,
                format!("{date} 22:00:00")
            ],
        )
        .unwrap_or_else(|e| fail("rekordbox history", e));
        for (n, title) in titles_of(session, "titles").iter().enumerate() {
            entries += 1;
            conn.execute(
                "INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![format!("e{entries}"), id, content_id(title), n as i64 + 1],
            )
            .unwrap_or_else(|e| fail("rekordbox history entry", e));
        }
    }
}

/// Copies the USB to `broken`, then renames its first audio file (as if
/// renamed by hand), empties the analysis file of another track, and drops
/// one playlist entry and its track from the eDB but not the PDB (so they
/// disagree).
fn break_usb_copy(usb: &Path, broken: &Path) {
    let files = |root: &Path, ext: &str| {
        let mut found = walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .map(|e| e.into_path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)))
            .collect::<Vec<PathBuf>>();
        found.sort();
        found
    };
    for entry in walkdir::WalkDir::new(usb)
        .into_iter()
        .filter_map(Result::ok)
    {
        let target = broken.join(entry.path().strip_prefix(usb).expect("under usb"));
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).unwrap_or_else(|e| fail("copy usb", e));
        } else {
            fs::copy(entry.path(), &target).unwrap_or_else(|e| fail("copy usb", e));
        }
    }
    let audio = files(&broken.join("Contents"), "mp3");
    let renamed = audio
        .first()
        .unwrap_or_else(|| fail("break usb", "no audio"));
    let stem = renamed.file_stem().expect("stem").to_string_lossy();
    fs::rename(
        renamed,
        renamed.with_file_name(format!("{stem} (edit).mp3")),
    )
    .unwrap_or_else(|e| fail("rename audio", e));
    let edb = backend::service::usb::vendor_compat::vendor_edb_path(broken);
    // PIONEER/rekordbox/exportLibrary.db: the analysis is beside rekordbox/.
    let vendor_dir = edb.parent().and_then(Path::parent).expect("vendor dir");
    let analysis = files(
        &vendor_dir.join(backend::service::usb::vendor_compat::USB_ANALYSIS_DIR),
        "dat",
    );
    let emptied = analysis
        .last()
        .unwrap_or_else(|| fail("break usb", "no analysis"));
    fs::write(emptied, []).unwrap_or_else(|e| fail("empty analysis", e));

    let conn = backend::edb::open_edb_rw_at(&edb).unwrap_or_else(|| fail("open eDB", "unreadable"));
    // Drop the last playlist entry's track: its entry and its own row, so
    // the PDB has a track the eDB lacks (the diagnostics summary warns for
    // newer players).
    let (_, content_id) = backend::edb::read_playlist_content_pairs(&conn)
        .unwrap_or_else(|e| fail("find eDB playlist entry", e))
        .last()
        .copied()
        .unwrap_or_else(|| fail("find eDB playlist entry", "no entries"));
    let (entries, rows) = backend::edb::delete_edb_content(&conn, content_id)
        .unwrap_or_else(|e| fail("drop eDB track", e));
    // A playlist may hold the same track more than once, so its content id
    // can sit in several entries.
    if entries < 1 || rows != 1 {
        fail(
            "drop eDB track",
            format!("{entries} entries and {rows} rows deleted"),
        );
    }
}
