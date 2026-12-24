//! Every command that writes the PDB, run one after another on a stick this
//! app made and on one whose pages are shaped the way rekordbox leaves them
//! (`0x34` page flags, a multi-row last transaction). After each write the
//! PDB must hold nothing `pdb_shape_problems` finds: the check every write's
//! commit passes, here held to the stricter "nothing at all", since both
//! sticks start clean.

mod common;
mod library_sources;

use common::{copy_audio_fixture, open_edb, pdb_path, seed_tracks_as_analyzed};

use std::fs;
use std::path::{Path, PathBuf};

use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, BrowseSourceFilesRequest, CreatePlaylistFolderRequest,
    CreatePlaylistRequest, ExportToUsbOptions, ExportToUsbRequest, FetchUsbPlaylistsRequest,
    InitializeUsbRequest, MoveUsbPlaylistRequest, MoveUsbPlaylistTrackRequest,
    RemoveTracksFromPlaylistRequest, RemoveUsbPlaylistRequest, RepairUsbDiagnosticsRequest,
    RunUsbDiagnosticsRequest, SaveUsbTrackAnalysisEditsRequest, SaveUsbTrackMetadataEditsRequest,
    ScanLibraryRequest, SetExportSyncModeRequest, SetUsbBackgroundColorRequest,
    SortUsbPlaylistTracksRequest, TrackCueInput, UpdateUsbPlayerMenuConfigRequest,
    UsbMetadataEditTrack, UsbOrderEditRequest, UsbPlayerMenuEdit, UsbPlaylist,
};
use backend::pdb;
use backend::service::pdb_shape_problems;
use tempfile::{TempDir, tempdir};

/// Tracks per playlist. Three playlists of this many grow the track table
/// over several pages.
const PER_PLAYLIST: usize = 12;

struct Stick {
    _root: TempDir,
    backend: BackendCommands,
    usb: PathBuf,
    /// Library playlist ids, A, B and C.
    playlists: Vec<String>,
    /// Library track ids per playlist.
    tracks: Vec<Vec<String>>,
}

impl Stick {
    fn root(&self) -> Option<String> {
        Some(self.usb.to_string_lossy().to_string())
    }

    fn export(&self, playlist: usize, prune_stale: bool) {
        let exported = self.backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: self.root(),
                playlist_id: self.playlists[playlist].clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: true,
                    prune_stale,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export {playlist}: {exported:?}");
    }

    fn usb_playlists(&self) -> Vec<UsbPlaylist> {
        self.backend
            .fetch_usb_playlists_with_progress(
                FetchUsbPlaylistsRequest {
                    usb_root: self.root(),
                },
                |_, _, _| {},
            )
            .data
            .expect("fetch usb playlists")
            .data
            .items
    }

    fn usb_playlist(&self, name: &str) -> UsbPlaylist {
        self.usb_playlists()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no USB playlist {name}"))
    }
}

/// Three library playlists of distinct tracks, the USB initialized.
fn stick() -> Stick {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("media dir");
    fs::create_dir_all(&usb).expect("usb dir");
    let formats = [
        "formats/track_format_wav.wav",
        "formats/track_format_flac.flac",
        "formats/track_format_aif.aif",
    ];
    for i in 0..PER_PLAYLIST * 3 {
        let fixture = formats[i % formats.len()];
        let ext = fixture.rsplit('.').next().unwrap();
        copy_audio_fixture(
            &media,
            fixture,
            &format!("Gate Artist {i:02} - Gate Track {i:02}.{ext}"),
        );
    }
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("backend");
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
    let mut scanned: Vec<(String, String)> = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "gate".to_string(),
            limit: 100,
            ..Default::default()
        })
        .data
        .expect("browse")
        .items
        .into_iter()
        .map(|t| (t.file_path, t.id))
        .collect();
    scanned.sort();
    assert_eq!(scanned.len(), PER_PLAYLIST * 3);
    let ids: Vec<String> = scanned.into_iter().map(|(_, id)| id).collect();
    seed_tracks_as_analyzed(&data_dir, &ids);

    let mut playlists = Vec::new();
    let mut tracks = Vec::new();
    for (n, chunk) in ids.chunks(PER_PLAYLIST).enumerate() {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: format!("Gate {}", ["A", "B", "C"][n]),
            folder_id: None,
        });
        let id = created.data.expect("playlist").data.playlist_id;
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![id.clone()],
                track_ids: chunk.to_vec(),
                ..Default::default()
            });
        assert!(added.ok, "add: {added:?}");
        playlists.push(id);
        tracks.push(chunk.to_vec());
    }
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize: {initialized:?}");
    Stick {
        _root: root,
        backend,
        usb,
        playlists,
        tracks,
    }
}

/// The stick after a write: a PDB with nothing wrong, and this build's stamp.
/// Then an older app's stamp goes on, so the next write has to set its own.
fn assert_clean(usb: &Path, step: &str) {
    assert_readable(usb, step);
    assert_stamped(usb, step);
    set_stamp(usb, "0.1.0");
}

fn assert_readable(usb: &Path, step: &str) {
    let bytes = fs::read(pdb_path(usb)).expect("read PDB");
    let problems = pdb_shape_problems(&bytes);
    assert!(problems.is_empty(), "after {step}: {problems:#?}");
}

fn marker(usb: &Path) -> serde_json::Value {
    let bytes = fs::read(usb.join(".dj-usb-tkit/drive.json")).expect("drive.json");
    serde_json::from_slice(&bytes).expect("drive.json parses")
}

/// The stamped playlists as "Folder/Name", sorted.
fn stamped_playlists(usb: &Path) -> Vec<String> {
    let marker = marker(usb);
    let mut paths: Vec<String> = marker["playlists"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|stamp| {
            let mut path: Vec<&str> = stamp["folders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|folder| folder.as_str())
                .collect();
            path.push(stamp["name"].as_str().expect("stamp name"));
            path.join("/")
        })
        .collect();
    paths.sort();
    paths
}

/// The app version the stick's marker says last wrote to it.
fn stamped_version(usb: &Path) -> Option<String> {
    let bytes = fs::read(usb.join(".dj-usb-tkit/drive.json")).ok()?;
    let marker: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    marker["app_version"].as_str().map(str::to_string)
}

/// The marker says this build wrote the stick last: every successful write
/// stamps it, whatever else the write was for.
fn assert_stamped(usb: &Path, step: &str) {
    assert_eq!(
        stamped_version(usb).as_deref(),
        Some(env!("CARGO_PKG_VERSION")),
        "after {step}"
    );
}

/// Puts `version` in the marker as the version that wrote the stick last,
/// keeping its other fields: what an older app leaves behind.
fn set_stamp(usb: &Path, version: &str) {
    let path = usb.join(".dj-usb-tkit/drive.json");
    let mut marker: serde_json::Value = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    marker["app_version"] = serde_json::Value::String(version.to_string());
    fs::create_dir_all(path.parent().expect("marker folder")).unwrap();
    fs::write(&path, serde_json::to_vec(&marker).unwrap()).unwrap();
}

/// Reshapes the data pages the way rekordbox leaves them: on a page with two
/// rows or more, a last transaction holding its last two rows instead of one
/// (or all), and flags `0x34` on every page of a table whose index page lists
/// pages (rekordbox's index lists its `0x34` pages). Content stays the same.
fn give_pages_rekordbox_shape(usb: &Path) {
    let path = pdb_path(usb);
    let mut bytes = fs::read(&path).expect("read PDB");
    let page_size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let indexed: Vec<u32> = bytes
        .chunks_exact(page_size)
        .skip(1)
        .filter(|page| page[0x1b] == 0x64 && u16::from_le_bytes([page[0x38], page[0x39]]) > 0)
        .map(|page| u32::from_le_bytes(page[8..12].try_into().unwrap()))
        .collect();
    assert!(!indexed.is_empty(), "no index page lists pages");
    let mut reshaped = 0;
    for page in bytes.chunks_exact_mut(page_size).skip(1) {
        let stored = u32::from_le_bytes(page[4..8].try_into().unwrap());
        if stored == 0 || page[0x1b] & 0x40 != 0 {
            continue; // blank or index page
        }
        let Some((slots, _)) = pdb::page::read_slot_counts(page) else {
            continue;
        };
        if slots == 0 || !pdb::page::footer_clear_of_heap(page, slots) {
            continue;
        }
        if indexed.contains(&u32::from_le_bytes(page[8..12].try_into().unwrap())) {
            page[0x1b] = 0x34;
        }
        if slots >= 2 {
            pdb::page::write_transaction(page, slots, &[slots - 2, slots - 1]);
        }
        reshaped += 1;
    }
    assert!(reshaped > 0, "no data pages to reshape");
    fs::write(&path, bytes).expect("write PDB");
}

fn run_every_write(rekordbox_shaped: bool) {
    let stick = stick();
    let usb = stick.usb.clone();
    let backend = &stick.backend;
    let root = stick.root();
    assert_clean(&usb, "initialize");

    stick.export(0, false);
    assert_clean(&usb, "first export");
    if rekordbox_shaped {
        give_pages_rekordbox_shape(&usb);
        assert_readable(&usb, "the rekordbox-shaped pages themselves");
    }

    // Exports onto the stick, growing the track table onto new pages.
    stick.export(1, false);
    assert_clean(&usb, "export onto the stick");
    stick.export(2, false);
    assert_clean(&usb, "second export onto the stick");
    assert_eq!(stamped_playlists(&usb), ["Gate A", "Gate B", "Gate C"]);

    // Mirror export: tracks dropped from a playlist leave the stick.
    let dropped = stick.tracks[0][..3].to_vec();
    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: stick.playlists[0].clone(),
        entry_ids: Vec::new(),
        track_ids: dropped,
    });
    assert!(removed.ok, "remove tracks: {removed:?}");
    let mirror = backend.set_export_sync_mode(SetExportSyncModeRequest {
        prune_stale: true,
        playlist_id: Some(stick.playlists[0].clone()),
        sort: None,
    });
    assert!(mirror.ok, "mirror mode: {mirror:?}");
    stick.export(0, true);
    assert_eq!(stick.usb_playlist("Gate A").track_count, PER_PLAYLIST - 3);
    assert_clean(&usb, "mirror export with removals");

    // Track details edited on the stick.
    let b = stick.usb_playlist("Gate B");
    let edited: Vec<UsbMetadataEditTrack> = b.tracks[..2]
        .iter()
        .map(|t| UsbMetadataEditTrack {
            usb_media_path_raw: t.usb_media_path.clone().expect("media path"),
            local_track_id: t.local_track_id.clone(),
            title: Some(t.title.clone()),
            artist: Some(t.artist.clone()),
            album: t.album.clone(),
        })
        .collect();
    let saved = backend.save_usb_track_metadata_edits_with_progress(
        SaveUsbTrackMetadataEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            tracks: edited,
            genre: Some("Gate Genre With A Much Longer Name".to_string()),
            rating: Some(4),
            color_id: Some(2),
            release_date: Some("2001-02-03".to_string()),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "metadata edit: {saved:?}");
    assert_clean(&usb, "track metadata edit");

    // BPM edited on the stick (the track editor's save).
    let track = &stick.usb_playlist("Gate B").tracks[2];
    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: track.usb_analysis_path_raw.clone().expect("analysis path"),
            usb_media_path_raw: track.usb_media_path.clone().expect("media path"),
            bpm: Some(track.bpm.unwrap_or(120.0) + 1.0),
            key: None,
            duration_ms: track.duration_ms,
            first_beat_ms: None,
            cues: None,
            local_track_id: track.local_track_id.clone(),
            title: Some(track.title.clone()),
            artist: Some(track.artist.clone()),
            album: track.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "analysis edit: {saved:?}");
    assert_clean(&usb, "BPM edit");

    // Player menu: hide a category, show it again, move it.
    const KEY_KIND: u32 = 139;
    for action in [
        UsbPlayerMenuEdit::Remove,
        UsbPlayerMenuEdit::Add,
        UsbPlayerMenuEdit::MoveUp,
    ] {
        let edit = backend.update_usb_player_menu_config(UpdateUsbPlayerMenuConfigRequest {
            usb_root: root.clone(),
            action,
            kind: KEY_KIND,
        });
        assert!(edit.ok, "menu {action:?}: {edit:?}");
        assert_clean(&usb, &format!("player menu {action:?}"));
    }
    let color = backend.set_usb_background_color(SetUsbBackgroundColorRequest {
        usb_root: root.clone(),
        color: 5,
    });
    assert!(color.ok, "background colour: {color:?}");
    assert_clean(&usb, "background colour");

    // Order edit: playlists and tracks moved, a playlist sorted.
    let order = || UsbOrderEditRequest {
        usb_root: root.clone(),
    };
    // Edit order waits for the USB check, as after selecting the USB.
    let check = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: root.clone(),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(check.ok, "USB check: {check:?}");
    assert!(backend.begin_usb_order_edit(order()).ok, "begin order edit");
    let a = stick.usb_playlist("Gate A");
    let c = stick.usb_playlist("Gate C");
    let moved = backend.move_usb_playlist(MoveUsbPlaylistRequest {
        usb_root: root.clone(),
        playlist_id: c.id.clone(),
        before_playlist_id: Some(a.id.clone()),
        after_playlist_id: None,
        into_folder_id: None,
    });
    assert!(moved.ok, "move playlist: {moved:?}");
    let moved = backend.move_usb_playlist_track(MoveUsbPlaylistTrackRequest {
        usb_root: root.clone(),
        playlist_id: a.id.clone(),
        move_entry_id: Some(a.tracks.last().expect("track").id.clone()),
        before_entry_id: Some(a.tracks[0].id.clone()),
        move_track_id: None,
        before_track_id: None,
    });
    assert!(moved.ok, "move track: {moved:?}");
    let sorted = backend.sort_usb_playlist_tracks(SortUsbPlaylistTracksRequest {
        usb_root: root.clone(),
        playlist_id: c.id.clone(),
        sort_by: Some("title".to_string()),
        sort_dir: Some("desc".to_string()),
    });
    assert!(sorted.ok, "sort: {sorted:?}");
    let committed = backend.commit_usb_order_edit_with_progress(order(), |_, _, _| {});
    assert!(committed.ok, "commit order edit: {committed:?}");
    assert_clean(&usb, "order edit");

    // A playlist removed from the stick, with its tracks.
    let removed = backend.remove_usb_playlist_with_progress(
        RemoveUsbPlaylistRequest {
            usb_root: root.clone(),
            playlist_id: None,
            playlist_name: "Gate B".to_string(),
        },
        |_, _, _| {},
    );
    assert!(removed.ok, "remove playlist: {removed:?}");
    assert_clean(&usb, "remove playlist");
    assert_eq!(stamped_playlists(&usb), ["Gate A", "Gate C"]);

    // Re-exported after the removal: the freed rows and pages get reused.
    stick.export(1, false);
    assert_clean(&usb, "export after a removal");

    // Strict parity carrying eDB-only values into the PDB's rows.
    let conn = open_edb(&pdb_path(&usb).with_file_name("exportLibrary.db"));
    conn.execute("UPDATE content SET rating = 2, color_id = 3", [])
        .expect("eDB rating and colour");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id IN \
         (SELECT playlist_id FROM playlist WHERE name = 'Gate C')",
        [],
    )
    .expect("drop eDB membership");
    drop(conn);
    let before = fs::read(pdb_path(&usb)).expect("read PDB");
    apply_every_fix(&stick);
    assert_ne!(fs::read(pdb_path(&usb)).expect("read PDB"), before);
    assert_clean(&usb, "strict parity repair");

    // A missing PDB rebuilt from the eDB.
    fs::remove_file(pdb_path(&usb)).expect("remove PDB");
    apply_every_fix(&stick);
    assert_clean(&usb, "PDB rebuilt by repair");

    // A write that fails leaves the stamp of the version before it, and the
    // next one that succeeds sets this version again.
    let refused = backend.move_usb_playlist(MoveUsbPlaylistRequest {
        usb_root: root.clone(),
        playlist_id: "no-such-playlist".to_string(),
        before_playlist_id: None,
        after_playlist_id: None,
        into_folder_id: None,
    });
    assert!(!refused.ok, "a missing playlist: {refused:?}");
    assert_eq!(
        stamped_version(&usb).as_deref(),
        Some("0.1.0"),
        "a failed write leaves the stamp alone"
    );
    let colored = backend.set_usb_background_color(SetUsbBackgroundColorRequest {
        usb_root: root.clone(),
        color: 7,
    });
    assert!(
        colored.ok,
        "background colour after the failure: {colored:?}"
    );
    assert_clean(&usb, "a write after a failed one");
}

/// Applies every fix the repair offers.
fn apply_every_fix(stick: &Stick) {
    let checked = stick
        .backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: stick.root(),
            },
            |_, _, _| {},
        )
        .data
        .expect("check files");
    assert!(
        !checked.found_fixes.is_empty(),
        "nothing to repair: {:?}",
        checked.summary
    );
    let applied = stick
        .backend
        .repair_usb_diagnostics_with_progress(
            RepairUsbDiagnosticsRequest {
                usb_root: stick.root(),
                unindexed_playlist_name: None,
                db_only: false,
            },
            |_, _, _| {},
        )
        .data
        .expect("repair apply")
        .data;
    assert!(
        applied.failed_fixes.is_empty(),
        "{:?}",
        applied.failed_fixes
    );
}

#[test]
fn every_write_leaves_an_app_made_pdb_readable() {
    run_every_write(false);
}

#[test]
fn every_write_leaves_a_rekordbox_shaped_pdb_readable() {
    run_every_write(true);
}

/// A cue-only save on a stick with no eDB changes neither database, only the
/// track's analysis files.
#[test]
fn a_cue_edit_on_a_stick_without_an_edb_is_stamped() {
    let stick = stick();
    stick.export(0, false);
    fs::remove_file(pdb_path(&stick.usb).with_file_name("exportLibrary.db")).expect("drop eDB");
    let track = &stick.usb_playlist("Gate A").tracks[0];
    set_stamp(&stick.usb, "0.1.0");
    let saved = stick.backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: stick.usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: track.usb_analysis_path_raw.clone().expect("analysis path"),
            usb_media_path_raw: track.usb_media_path.clone().expect("media path"),
            bpm: None,
            key: None,
            duration_ms: track.duration_ms,
            first_beat_ms: None,
            cues: Some(vec![TrackCueInput {
                position_ms: 1000,
                color_id: None,
                name: None,
                playback_start: false,
                memory: false,
            }]),
            local_track_id: track.local_track_id.clone(),
            title: Some(track.title.clone()),
            artist: Some(track.artist.clone()),
            album: track.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "cue edit: {saved:?}");
    assert_stamped(&stick.usb, "cue edit without an eDB");
}

/// A playlist's stamp has the path the playlist has on the stick, and follows
/// it into another folder.
#[test]
fn playlist_stamps_follow_an_order_edit() {
    let stick = stick();
    let folder = stick
        .backend
        .create_playlist_folder(CreatePlaylistFolderRequest {
            name: "Sets".to_string(),
            parent_id: None,
        });
    let folder_id = folder.data.expect("folder").data.folder_id;
    let created = stick.backend.create_playlist(CreatePlaylistRequest {
        name: "Gate D".to_string(),
        folder_id: Some(folder_id),
    });
    let in_folder = created.data.expect("playlist").data.playlist_id;
    let added =
        stick
            .backend
            .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![in_folder.clone()],
                track_ids: stick.tracks[2].clone(),
                ..Default::default()
            });
    assert!(added.ok, "add: {added:?}");
    let mut stick = stick;
    stick.playlists.push(in_folder);
    stick.export(0, false);
    stick.export(3, false);
    assert_eq!(stamped_playlists(&stick.usb), ["Gate A", "Sets/Gate D"]);

    let check = stick.backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: stick.root(),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(check.ok, "USB check: {check:?}");
    let order = || UsbOrderEditRequest {
        usb_root: stick.root(),
    };
    assert!(stick.backend.begin_usb_order_edit(order()).ok);
    let moved = stick.backend.move_usb_playlist(MoveUsbPlaylistRequest {
        usb_root: stick.root(),
        playlist_id: stick.usb_playlist("Gate A").id,
        before_playlist_id: None,
        after_playlist_id: None,
        into_folder_id: Some("usb-f-sets".to_string()),
    });
    assert!(moved.ok, "move into folder: {moved:?}");
    let committed = stick
        .backend
        .commit_usb_order_edit_with_progress(order(), |_, _, _| {});
    assert!(committed.ok, "commit: {committed:?}");
    assert_eq!(
        stamped_playlists(&stick.usb),
        ["Sets/Gate A", "Sets/Gate D"]
    );
    // Exported again, the library's top-level playlist goes to where it now is.
    stick.export(0, false);
    assert_eq!(
        stamped_playlists(&stick.usb),
        ["Sets/Gate A", "Sets/Gate D"]
    );
}

/// An export that can't write the databases leaves the stamps as they were.
#[test]
fn a_failed_export_changes_no_stamps() {
    let stick = stick();
    stick.export(0, false);
    let before = marker(&stick.usb);
    fs::write(
        pdb_path(&stick.usb).with_file_name("exportLibrary.db"),
        b"not a database",
    )
    .expect("damage the eDB");
    let failed = stick.backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: stick.root(),
            playlist_id: stick.playlists[1].clone(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(!failed.ok, "export onto a damaged eDB: {failed:?}");
    assert_eq!(marker(&stick.usb), before);
}
