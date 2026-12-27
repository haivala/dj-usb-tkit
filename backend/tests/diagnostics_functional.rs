mod common;
mod library_sources;
mod parity_fixture;

use common::{open_edb, vendor_db_dir};

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, BrowseSourceFilesRequest, CheckUsbFilesRequest,
    CreatePlaylistRequest, DiagStatus, ExportToUsbOptions, ExportToUsbRequest,
    FetchUsbPlaylistsRequest, InitializeUsbRequest, RemoveUsbPlaylistRequest,
    RepairUsbDiagnosticsRequest, RunUsbDiagnosticsData, RunUsbDiagnosticsRequest,
    ScanLibraryRequest, UsbParityPlaylistDetail,
};
use backend::pdb::reader::parse_pdb;
use common::fixture_audio_path;
use parity_fixture::{
    copy_audio_fixture, seed_tracks_as_analyzed, setup_clean_strict_parity_fixture,
    setup_clean_strict_parity_fixture_with_length,
    setup_clean_strict_parity_fixture_with_local_key,
};
use tempfile::{TempDir, tempdir};

const USB_VENDOR_ROOT_DIR: &str = "PIONEER";
const PDB_HEADER_COMPATIBILITY_FIX_ID: &str = "repair_pdb_header_compatibility_field";
const STRICT_PARITY_FIX_ID: &str = "upgrade_export_data_to_strict_parity";
const PDB_DAMAGED_PAGE_HEADERS_FIX_ID: &str = "repair_pdb_damaged_page_headers";
const PDB_INCONSISTENT_FOOTERS_FIX_ID: &str = "repair_pdb_page_footer_transaction";
/// A flat waveform with the same level on every band.
fn flat_waveform(len: usize, level: u8) -> backend::anlz::WaveformData {
    let band = vec![level.min(127); len];
    backend::anlz::WaveformData {
        peaks: vec![level; len],
        bands: vec![3; len],
        low_energy: band.clone(),
        mid_energy: band.clone(),
        high_energy: band.clone(),
        low_energy_full: band.clone(),
        mid_energy_full: band.clone(),
        high_energy_full: band,
        peak_level: 1.0,
        three_band: backend::anlz::ThreeBandLevels::default(),
    }
}

/// Locate the first non-sentinel, non-empty data page of `table_type` in a
/// real exported PDB. Mirrors the page-header scan every `detect_pdb_*`
/// function in `service::repair` performs: idx@+4, table_type@+8,
/// flags@+0x1b (0x64 = sentinel/index page, skipped).
fn find_pdb_data_page(bytes: &[u8], page_size: usize, table_type: u32) -> Option<usize> {
    let total = bytes.len() / page_size;
    (1..total).find(|&i| {
        let off = i * page_size;
        let idx = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap());
        if idx == 0 {
            return false;
        }
        let flags = bytes[off + 0x1b];
        if flags == 0x64 {
            return false;
        }
        let tt = u32::from_le_bytes(bytes[off + 8..off + 12].try_into().unwrap());
        tt == table_type
    })
}

fn read_pdb_page_size(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize
}

fn read_pdb_header_compatibility_value(pdb_path: &Path) -> u32 {
    let bytes = fs::read(pdb_path).expect("read export pdb");
    u32::from_le_bytes(bytes[0x10..0x14].try_into().expect("header bytes"))
}

fn write_pdb_header_compatibility_value(pdb_path: &Path, value: u32) {
    let mut bytes = fs::read(pdb_path).expect("read export pdb");
    bytes[0x10..0x14].copy_from_slice(&value.to_le_bytes());
    fs::write(pdb_path, bytes).expect("write export pdb");
}

fn create_previous_pdb_snapshot_with_header(
    usb_root: &Path,
    source_pdb: &Path,
    file_name: &str,
    value: u32,
) -> PathBuf {
    let previous_dir = vendor_db_dir(usb_root).join("backups");
    fs::create_dir_all(&previous_dir).expect("create previous PDB dir");
    let previous_pdb = previous_dir.join(file_name);
    fs::copy(source_pdb, &previous_pdb).expect("copy previous PDB snapshot");
    write_pdb_header_compatibility_value(&previous_pdb, value);
    previous_pdb
}

fn assert_no_pdb_structural_repairs(backend: &BackendCommands, usb: &Path) {
    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "repair preview failed: {preview:?}");
    let preview_data = preview.data.expect("check files data");
    let sent = serde_json::to_value(&preview_data).expect("serialize");
    for field in ["foundFixes", "unsupportedItems", "detectedIssues"] {
        assert!(sent.get(field).is_none(), "{field} isn't sent to the UI");
    }
    let structural: Vec<String> = preview_data
        .found_fixes
        .iter()
        .filter(|f| f.id.starts_with("repair_pdb_"))
        .map(|f| format!("{} ({})", f.id, f.title))
        .collect();
    assert!(
        structural.is_empty(),
        "structural PDB repairs proposed after export:\n{structural:#?}"
    );
}

fn assert_pdb_crossrefs_clean(usb: &Path) {
    let pdb = vendor_db_dir(usb).join("export.pdb");
    let parsed = parse_pdb(&pdb).expect("parse PDB");

    let track_ids: HashSet<u32> = parsed.tracks.iter().map(|t| t.id).collect();
    let playlist_ids: HashSet<u32> = parsed.playlist_tree.iter().map(|p| p.id).collect();

    let mut errors: Vec<String> = vec![];

    for t in &parsed.tracks {
        if t.artist_id != 0 && !parsed.artists.contains_key(&t.artist_id) {
            errors.push(format!(
                "track {} artist_id={} not in artists",
                t.id, t.artist_id
            ));
        }
        if t.album_id != 0 && !parsed.albums.contains_key(&t.album_id) {
            errors.push(format!(
                "track {} album_id={} not in albums",
                t.id, t.album_id
            ));
        }
        if t.artwork_id != 0 && !parsed.artworks.contains_key(&t.artwork_id) {
            errors.push(format!(
                "track {} artwork_id={} not in artworks",
                t.id, t.artwork_id
            ));
        }
        if t.key_id != 0 && !parsed.keys.contains_key(&t.key_id) {
            errors.push(format!("track {} key_id={} not in keys", t.id, t.key_id));
        }
    }
    for e in &parsed.playlist_entries {
        if !track_ids.contains(&e.track_id) {
            errors.push(format!(
                "playlist_entry track_id={} not in tracks",
                e.track_id
            ));
        }
        if !playlist_ids.contains(&e.playlist_id) {
            errors.push(format!(
                "playlist_entry playlist_id={} not in playlist_tree",
                e.playlist_id
            ));
        }
    }
    for p in &parsed.playlist_tree {
        if p.parent_id != 0 && !playlist_ids.contains(&p.parent_id) {
            errors.push(format!(
                "playlist_tree id={} parent_id={} not in playlist_tree",
                p.id, p.parent_id
            ));
        }
    }

    let mut seen: HashMap<u32, usize> = HashMap::new();
    for t in &parsed.tracks {
        *seen.entry(t.id).or_insert(0) += 1;
    }
    for (id, count) in &seen {
        if *count > 1 {
            errors.push(format!("duplicate track_id={id} appears {count} times"));
        }
    }

    assert!(
        errors.is_empty(),
        "PDB cross-reference errors:\n{}",
        errors.join("\n")
    );
}

/// Runs `patch` on the PDB's first track row (from the row's start to its
/// page's end) and writes the file back.
fn patch_first_pdb_track_row(pdb_path: &Path, patch: impl FnOnce(&mut [u8])) {
    let mut bytes = fs::read(pdb_path).expect("read export pdb");
    let len_page = u32::from_le_bytes(bytes[4..8].try_into().expect("len_page bytes")) as usize;
    for page_idx in 1..(bytes.len() / len_page) {
        let start = page_idx * len_page;
        let page_index =
            u32::from_le_bytes(bytes[start + 4..start + 8].try_into().expect("page index"));
        let table_type =
            u32::from_le_bytes(bytes[start + 8..start + 12].try_into().expect("table type"));
        let used_s =
            u16::from_le_bytes(bytes[start + 30..start + 32].try_into().expect("used_s")) as usize;
        if page_index == 0 || table_type != 0 || used_s == 0 {
            continue;
        }
        patch(&mut bytes[start + 40..start + len_page]);
        fs::write(pdb_path, bytes).expect("write patched export pdb");
        return;
    }
    panic!("expected a PDB track row to patch");
}

fn thin_first_pdb_track_row_fields(pdb_path: &Path, clear_key_id: bool, clear_duration: bool) {
    patch_first_pdb_track_row(pdb_path, |row| {
        if clear_key_id {
            row[32..36].copy_from_slice(&0u32.to_le_bytes());
        }
        if clear_duration {
            row[84..86].copy_from_slice(&0u16.to_le_bytes());
        }
    });
}

fn mutate_first_pdb_analysis_path(pdb_path: &Path) {
    patch_first_pdb_track_row(pdb_path, |row| {
        let offset = |slot: usize| {
            u16::from_le_bytes(
                row[94 + slot * 2..96 + slot * 2]
                    .try_into()
                    .expect("offset"),
            ) as usize
        };
        let (body_start, body_end) = (offset(14) + 1, offset(15));
        let current = String::from_utf8(row[body_start..body_end].to_vec()).expect("anlz utf8");
        let replacement = current.replace("ANLZ0000.DAT", "ANLZ9999.DAT");
        assert_ne!(replacement, current, "expected analysis mutation target");
        assert_eq!(replacement.len(), current.len());
        row[body_start..body_end].copy_from_slice(replacement.as_bytes());
    });
}

/// Sets the PDB's first track row's bit depth to 0, as rekordbox writes it
/// for a file it couldn't fully read. Returns the track's id.
fn clear_first_pdb_track_bit_depth(pdb_path: &Path) -> u32 {
    let mut id = 0;
    patch_first_pdb_track_row(pdb_path, |row| {
        row[82..84].copy_from_slice(&0u16.to_le_bytes());
        id = u32::from_le_bytes(row[72..76].try_into().expect("track id"));
    });
    id
}

fn mutate_first_pdb_artist_id(pdb_path: &Path, artist_id: u32) {
    let mut bytes = fs::read(pdb_path).expect("read export pdb");
    let len_page = u32::from_le_bytes(bytes[4..8].try_into().expect("len_page bytes")) as usize;
    let mut mutated = false;
    for page_idx in 1..(bytes.len() / len_page) {
        let start = page_idx * len_page;
        if start + 128 > bytes.len() {
            break;
        }
        let page_index =
            u32::from_le_bytes(bytes[start + 4..start + 8].try_into().expect("page index"));
        let table_type =
            u32::from_le_bytes(bytes[start + 8..start + 12].try_into().expect("table type"));
        let used_s =
            u16::from_le_bytes(bytes[start + 30..start + 32].try_into().expect("used_s")) as usize;
        if page_index == 0 || table_type != 0 || used_s == 0 {
            continue;
        }
        let row_start = start + 40;
        bytes[row_start + 68..row_start + 72].copy_from_slice(&artist_id.to_le_bytes());
        mutated = true;
        break;
    }
    assert!(mutated, "expected to mutate one PDB track artist id");
    fs::write(pdb_path, bytes).expect("write artist-id-mutated export pdb");
}

fn mutate_first_pdb_playlist_tree_row_to_folder_with_id(pdb_path: &Path, folder_id: u32) {
    let mut bytes = fs::read(pdb_path).expect("read export pdb");
    let len_page = u32::from_le_bytes(bytes[4..8].try_into().expect("len_page bytes")) as usize;
    let mut mutated = false;
    for page_idx in 1..(bytes.len() / len_page) {
        let start = page_idx * len_page;
        if start + 80 > bytes.len() {
            break;
        }
        let page_index =
            u32::from_le_bytes(bytes[start + 4..start + 8].try_into().expect("page index"));
        let table_type =
            u32::from_le_bytes(bytes[start + 8..start + 12].try_into().expect("table type"));
        let used_s =
            u16::from_le_bytes(bytes[start + 30..start + 32].try_into().expect("used_s")) as usize;
        if page_index == 0 || table_type != 7 || used_s == 0 {
            continue;
        }

        let row_start = start + 40;
        bytes[row_start + 12..row_start + 16].copy_from_slice(&folder_id.to_le_bytes());
        bytes[row_start + 16..row_start + 20].copy_from_slice(&1u32.to_le_bytes());
        mutated = true;
        break;
    }
    assert!(mutated, "expected to mutate one PDB playlist-tree row");
    fs::write(pdb_path, bytes).expect("write folder-mutated export pdb");
}

fn setup_clean_strict_parity_fixture_with_artwork() -> (TempDir, BackendCommands, PathBuf, String) {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    let fixture_dir = fixture_audio_path("folder");
    for entry in fs::read_dir(&fixture_dir).expect("read fixture dir") {
        let entry = entry.expect("dir entry");
        fs::copy(entry.path(), media.join(entry.file_name())).expect("copy fixture");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 1);
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let cover_path = media.join("cover.jpg");
    assert!(
        cover_path.is_file(),
        "expected fixture cover at {}",
        cover_path.display()
    );
    common::seed_track_artwork_path(&data_dir, &track_ids[0], &cover_path);

    let playlist_name = "Clean Parity Artwork".to_string();
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.clone(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 1);

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: true,
                include_analysis: true,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");

    (root, backend, usb, playlist_name)
}

fn setup_two_playlist_strict_parity_fixture() -> (TempDir, BackendCommands, PathBuf, String, String)
{
    setup_two_playlist_fixture(["noart/track_no_art.mp3", "noart/track_no_art.mp3"])
}

/// Two tracks, from the audio fixtures `audio`, each exported in a playlist of
/// its own: "Repair Target" holds the first, "Repair Control" the second.
fn setup_two_playlist_fixture(
    audio: [&str; 2],
) -> (TempDir, BackendCommands, PathBuf, String, String) {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(&media, audio[0], "01 Fixture Artist - Repair A.mp3");
    copy_audio_fixture(&media, audio[1], "02 Fixture Artist - Repair B.mp3");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(tracks.len(), 2);
    let track_ids = tracks
        .iter()
        .map(|track| track.id.clone())
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    // Both tracks were copied from the same audio fixture, so they share
    // identical embedded ID3 title/artist tags and file size. Give each a
    // distinct title so they don't collide under export's content-fingerprint
    // (size + title + artist) match for tracks already on the USB — this
    // fixture wants two genuinely independent exported tracks, not one track
    // exported twice under different filenames.
    {
        let db_path = data_dir.join("backend.db");
        let conn = rusqlite::Connection::open(&db_path).expect("open backend db");
        for (idx, track_id) in track_ids.iter().enumerate() {
            conn.execute(
                "UPDATE tracks SET title = ?1 WHERE id = ?2",
                rusqlite::params![format!("Fixture No Art {idx}"), track_id],
            )
            .expect("seed distinct track title");
        }
    }

    let playlist_names = ["Repair Target".to_string(), "Repair Control".to_string()];
    for (playlist_name, track_id) in playlist_names.iter().zip(track_ids) {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: playlist_name.clone(),
            folder_id: None,
        });
        assert!(created.ok, "create failed: {created:?}");
        let playlist_id = created.data.expect("playlist data").data.playlist_id;
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.clone()],
                track_ids: vec![track_id],
                ..Default::default()
            });
        assert!(added.ok, "add failed: {added:?}");
        assert_eq!(added.data.expect("add data").data.added, 1);

        let export = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id,
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: true,
                    prune_stale: false,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(export.ok, "export failed: {export:?}");
    }

    (
        root,
        backend,
        usb,
        playlist_names[0].clone(),
        playlist_names[1].clone(),
    )
}

/// Every check in the report, whichever section it's shown in.
fn all_checks(data: &RunUsbDiagnosticsData) -> Vec<&backend::models::DiagCheck> {
    data.section_groups
        .iter()
        .flat_map(|group| &group.sections)
        .flat_map(|section| &section.checks)
        .collect()
}

fn parity_detail_for_playlist(
    backend: &BackendCommands,
    usb_root: &Path,
    playlist_name: &str,
) -> UsbParityPlaylistDetail {
    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb_root.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "parity failed: {parity:?}");
    parity
        .data
        .expect("parity data")
        .data
        .playlist_details
        .into_iter()
        .find(|detail| detail.name == playlist_name)
        .unwrap_or_else(|| panic!("playlist not found in parity report: {playlist_name}"))
}

fn edb_playlist_member_count(usb_root: &Path, playlist_name: &str) -> i64 {
    let vendor_db = vendor_db_dir(usb_root).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    conn.query_row(
        "SELECT COUNT(*)
         FROM playlist_content pc
         JOIN playlist p ON p.playlist_id = pc.playlist_id
         WHERE p.name = ?1",
        [playlist_name],
        |row| row.get(0),
    )
    .expect("playlist member count")
}

fn edb_artwork_fk_column(conn: &rusqlite::Connection) -> &'static str {
    let mut stmt = conn
        .prepare("PRAGMA table_info(content)")
        .expect("prepare table_info");
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query table_info")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect table_info");
    if columns.iter().any(|name| name == "imageFilePath_id") {
        "imageFilePath_id"
    } else {
        "image_id"
    }
}

fn first_playlist_edb_artwork(usb_root: &Path, playlist_name: &str) -> (i64, i64, String) {
    let vendor_db = vendor_db_dir(usb_root).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let artwork_fk = edb_artwork_fk_column(&conn);
    let sql = format!(
        "SELECT c.content_id, c.{artwork_fk}, i.path
         FROM playlist p
         JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
         JOIN content c ON c.content_id = pc.content_id
         JOIN image i ON i.image_id = c.{artwork_fk}
         WHERE p.name = ?1
         ORDER BY pc.sequenceNo ASC, pc.content_id ASC
         LIMIT 1"
    );
    conn.query_row(&sql, [&playlist_name], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .expect("first playlist eDB artwork")
}

fn first_playlist_pdb_artwork(usb_root: &Path, playlist_name: &str) -> (u32, u32, String) {
    let parsed = backend::pdb::reader::parse_pdb(&vendor_db_dir(usb_root).join("export.pdb"))
        .expect("parse pdb for artwork");
    let playlist_id = parsed
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_name)
        .map(|row| row.id)
        .expect("playlist row");
    let track_id = parsed
        .playlist_entries
        .iter()
        .filter(|entry| entry.playlist_id == playlist_id)
        .min_by_key(|entry| (entry.entry_index, entry.track_id))
        .map(|entry| entry.track_id)
        .expect("playlist track");
    let track = parsed
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .expect("pdb track");
    let artwork_path = parsed
        .artworks
        .get(&track.artwork_id)
        .cloned()
        .expect("pdb artwork path");
    (track.id, track.artwork_id, artwork_path)
}

fn assert_same_parity_detail(actual: &UsbParityPlaylistDetail, expected: &UsbParityPlaylistDetail) {
    assert_eq!(actual.name, expected.name);
    assert_eq!(actual.pdb_tracks, expected.pdb_tracks);
    assert_eq!(actual.edb_tracks, expected.edb_tracks);
    assert_eq!(actual.matched_tracks, expected.matched_tracks);
    assert_eq!(actual.only_in_pdb, expected.only_in_pdb);
    assert_eq!(actual.only_in_edb, expected.only_in_edb);
    assert_eq!(actual.order_mismatch, expected.order_mismatch);
    assert_eq!(actual.path_mismatch_tracks, expected.path_mismatch_tracks);
    assert_eq!(
        actual.dictionary_id_issue_tracks, expected.dictionary_id_issue_tracks,
        "dictionary id mismatch\nactual: {actual:?}\nexpected: {expected:?}"
    );
    assert_eq!(actual.playlist_in_both, expected.playlist_in_both);
    assert_eq!(actual.sort_order_match, expected.sort_order_match);
    assert_eq!(actual.parent_match, expected.parent_match);
    assert_eq!(actual.pdb_playlist_id, expected.pdb_playlist_id);
    assert_eq!(actual.edb_playlist_id, expected.edb_playlist_id);
    assert_eq!(actual.pdb_sort_order, expected.pdb_sort_order);
    assert_eq!(actual.edb_sort_order, expected.edb_sort_order);
    assert_eq!(actual.pdb_duplicate_entries, expected.pdb_duplicate_entries);
    assert_eq!(
        actual.edb_missing_core_metadata,
        expected.edb_missing_core_metadata
    );
    assert_eq!(
        actual.pdb_missing_core_metadata,
        expected.pdb_missing_core_metadata
    );
    assert_eq!(
        actual.artwork_mismatch_tracks,
        expected.artwork_mismatch_tracks
    );
    assert_eq!(actual.sample_only_in_pdb, expected.sample_only_in_pdb);
    assert_eq!(actual.sample_only_in_edb, expected.sample_only_in_edb);
    assert_eq!(
        actual.sample_metadata_mismatches,
        expected.sample_metadata_mismatches
    );
    assert_eq!(
        std::mem::discriminant(&actual.status),
        std::mem::discriminant(&expected.status)
    );
}

#[test]
fn diagnostics_parity_and_import_counts_stay_consistent_after_repeated_exports() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(&media, "noart/track_no_art.mp3", "Artist - One.mp3");
    copy_audio_fixture(&media, "embedded/track_embedded.mp3", "Artist - Two.mp3");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2);
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_name = "Diag Stable";
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 2);

    let options = Some(ExportToUsbOptions {
        include_artwork: false,
        include_analysis: true,
        prune_stale: false,
        ..Default::default()
    });
    let export_one = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: options.clone(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export_one.ok, "first export failed: {export_one:?}");
    let export_two = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export_two.ok, "second export failed: {export_two:?}");

    let imported = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(imported.ok, "fetch usb playlists failed: {imported:?}");
    let imported_data = imported.data.expect("imported data");
    let imported_playlist = imported_data
        .data
        .items
        .iter()
        .find(|p| p.name == playlist_name)
        .unwrap_or_else(|| {
            panic!(
                "playlist not found in import view: {:?}",
                imported_data.data.items
            )
        });
    let imported_count = imported_playlist.track_count;
    assert_eq!(imported_count, 2, "expected imported track count 2");

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");
    assert_eq!(
        diagnostics_data.data.status_text,
        format!(
            "Diagnostics complete ({}ms)",
            diagnostics_data.data.duration_ms
        )
    );
    assert_eq!(
        diagnostics_data.data.duration_text,
        format!("Completed in {}ms", diagnostics_data.data.duration_ms)
    );
    assert_eq!(
        serde_json::to_value(&diagnostics_data.data.overall_status).unwrap(),
        serde_json::Value::String(diagnostics_data.data.status_label.clone()),
        "the badge reads the overall status"
    );
    let health = match diagnostics_data.data.overall_status {
        DiagStatus::Pass => "USB health: good",
        DiagStatus::Warn => "USB health: warnings",
        DiagStatus::Fail => "USB health: issues found",
    };
    assert_eq!(diagnostics_data.data.health_text, health);
    let diag_playlist = diagnostics_data
        .data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .unwrap_or_else(|| {
            panic!(
                "playlist not found in diagnostics view: {:?}",
                diagnostics_data.data.playlist_details
            )
        });

    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "parity failed: {parity:?}");
    let parity_data = parity.data.expect("parity data").data;
    assert_eq!(
        parity_data.status_text,
        format!("Diagnostics complete ({}ms)", parity_data.duration_ms)
    );
    let parity_playlist = parity_data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .unwrap_or_else(|| {
            panic!(
                "playlist not found in parity view: {:?}",
                parity_data.playlist_details
            )
        });

    assert_eq!(diag_playlist.pdb_entries, imported_count);
    assert_eq!(diag_playlist.resolved_pdb_entries, imported_count);

    assert_eq!(parity_playlist.pdb_tracks, imported_count);
    assert_eq!(parity_playlist.edb_tracks, imported_count);
    assert_eq!(parity_playlist.matched_tracks, imported_count);
    assert_eq!(parity_playlist.only_in_pdb, 0);
    assert_eq!(parity_playlist.only_in_edb, 0);
    assert!(!parity_playlist.order_mismatch);
    assert_eq!(parity_playlist.pdb_duplicate_entries, 0);
    let _ = parity_playlist.pdb_missing_core_metadata;
    let _ = parity_playlist.edb_missing_core_metadata;
    let _ = parity_playlist.artwork_mismatch_tracks;
}

#[test]
fn clean_export_fixture_reaches_full_strict_parity_pass() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "parity failed: {parity:?}");
    let parity_data = parity.data.expect("parity data").data;

    let playlist = parity_data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist detail");
    assert!(
        playlist.playlist_in_both,
        "playlist ids should match: {playlist:?}"
    );
    assert!(
        playlist.sort_order_match,
        "sort order should match: {playlist:?}"
    );

    let identity_check = all_checks(&parity_data)
        .into_iter()
        .find(|c| c.label == "Playlist identity parity")
        .expect("playlist identity parity check");
    assert!(
        matches!(identity_check.status, backend::models::DiagStatus::Pass),
        "identity parity should pass once eDB playlist ids are carried through: {:?}",
        identity_check
    );

    let ordering_check = all_checks(&parity_data)
        .into_iter()
        .find(|c| c.label == "Playlist ordering parity")
        .expect("playlist ordering parity check");
    assert!(
        matches!(ordering_check.status, backend::models::DiagStatus::Pass),
        "ordering parity should pass once eDB sort order is carried through: {:?}",
        ordering_check
    );

    let expected_pass_checks = [
        "Playlist identity parity",
        "Playlist membership parity",
        "Playlist ordering parity",
        "Duplicate PDB entries",
        "PDB metadata completeness",
        "Media and analysis path parity",
        "Artwork presence parity",
        "PDB dictionary id resolution",
    ];
    for label in expected_pass_checks {
        let check = all_checks(&parity_data)
            .into_iter()
            .find(|c| c.label == label)
            .unwrap_or_else(|| panic!("missing parity check: {label}"));
        assert!(
            matches!(check.status, backend::models::DiagStatus::Pass),
            "strict clean fixture check should pass for '{label}': {:?}",
            check
        );
    }

    assert!(
        matches!(
            parity_data.overall_status,
            backend::models::DiagStatus::Pass
        ),
        "clean fixture should now achieve full strict parity pass: {:?}",
        parity_data.section_groups
    );

    assert!(
        matches!(playlist.status, backend::models::DiagStatus::Pass),
        "clean fixture playlist row should pass strict parity: {playlist:?}"
    );
    assert_eq!(playlist.only_in_pdb, 0);
    assert_eq!(playlist.only_in_edb, 0);
    assert!(
        !playlist.order_mismatch,
        "playlist order should match: {playlist:?}"
    );
    assert_eq!(playlist.pdb_duplicate_entries, 0);
    assert_eq!(playlist.pdb_missing_core_metadata, 0);
    assert_eq!(playlist.edb_missing_core_metadata, 0);
    assert_eq!(playlist.path_mismatch_tracks, 0);
    assert_eq!(playlist.dictionary_id_issue_tracks, 0);
    assert_eq!(playlist.artwork_mismatch_tracks, 0);
    assert!(
        playlist.sample_only_in_pdb.is_empty(),
        "unexpected only-in-PDB samples: {playlist:?}"
    );
    assert!(
        playlist.sample_only_in_edb.is_empty(),
        "unexpected only-in-eDB samples: {playlist:?}"
    );
    assert!(
        playlist.sample_metadata_mismatches.is_empty(),
        "unexpected metadata mismatch samples: {playlist:?}"
    );

    assert!(
        parity_data.summary.symptoms.is_empty() && !parity_data.summary.show_repair,
        "strict fixture should read as ready: {:?}",
        parity_data.summary
    );
}

#[test]
fn diagnostics_and_repair_pdb_header_compatibility_without_previous_snapshot() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let _ = fs::remove_dir_all(vendor_db_dir(&usb).join("backups"));
    write_pdb_header_compatibility_value(&pdb_path, 7);

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");
    let header_check = diagnostics_data
        .data
        .pdb_integrity
        .checks
        .iter()
        .find(|c| c.label == "PDB header compatibility")
        .expect("header compatibility check");
    assert!(
        matches!(header_check.status, backend::models::DiagStatus::Warn),
        "unexpected header check: {header_check:?}"
    );
    assert!(
        header_check.detail.contains("known-compatible"),
        "unexpected header detail: {header_check:?}"
    );

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "repair preview failed: {preview:?}");
    let preview_data = preview.data.expect("preview data");
    let proposal = preview_data
        .found_fixes
        .iter()
        .find(|fix| fix.id == PDB_HEADER_COMPATIBILITY_FIX_ID)
        .expect("header repair proposal");
    assert!(
        proposal
            .description
            .contains("built-in compatibility value"),
        "proposal should not require a previous snapshot: {proposal:?}"
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("Repair PDB Header Compatibility Field")),
        "repair should apply: {repair_data:?}"
    );
    assert!(repair_data.data.usb_content_changed);
    assert_eq!(
        repair_data.data.status_text,
        format!(
            "Repair apply complete: {} applied, {} failed ({}ms){}",
            repair_data.data.applied_fixes.len(),
            repair_data.data.failed_fixes.len(),
            repair_data.data.duration_ms,
            if repair_data.data.diagnostics.is_some() {
                ". Diagnostics refreshed."
            } else {
                ""
            },
        ),
    );
    assert!(
        !repair_data.state.playlist_usb_export_status.is_empty(),
        "an applied repair carries the export status of the fixture's playlist"
    );
    assert_eq!(read_pdb_header_compatibility_value(&pdb_path), 5);
}

#[test]
fn diagnostics_and_repair_pdb_header_compatibility_ignores_backup_snapshot_drift() {
    // Regression test: a previous version of this check compared the current
    // value against the most recent backup snapshot and flagged "drift" when
    // they differed. Since the writer always emits 5 on a fresh export while
    // this repair (when it existed) patched to 1, that comparison oscillated
    // forever across repeated apply/export cycles — the exact anti-pattern
    // `docs/PDB.md` and this repair are meant to avoid. Both 1 and 5 are
    // confirmed validator-accepted, so a differing backup snapshot must not
    // be treated as an issue, and the current value must not be "corrected"
    // to match it.
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    create_previous_pdb_snapshot_with_header(&usb, &pdb_path, "export_2099-01-01_00-00-00.pdb", 1);
    write_pdb_header_compatibility_value(&pdb_path, 5);

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");
    let header_check = diagnostics_data
        .data
        .pdb_integrity
        .checks
        .iter()
        .find(|c| c.label == "PDB header compatibility")
        .expect("header compatibility check");
    assert!(
        matches!(header_check.status, backend::models::DiagStatus::Pass),
        "known-compatible value differing from a backup snapshot must not warn: {header_check:?}"
    );

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "repair preview failed: {preview:?}");
    let preview_data = preview.data.expect("preview data");
    assert!(
        !preview_data
            .found_fixes
            .iter()
            .any(|fix| fix.id == PDB_HEADER_COMPATIBILITY_FIX_ID),
        "no repair should be proposed for a known-compatible value: {:?}",
        preview_data.found_fixes
    );
    assert_eq!(read_pdb_header_compatibility_value(&pdb_path), 5);
}

/// rekordbox itself writes 4 when it creates a database, so it never warns or
/// counts as an issue, but any repair that runs still sets it to 5.
#[test]
fn rekordbox_pdb_header_compatibility_value_4_never_warns_and_rides_along_with_any_repair() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    write_pdb_header_compatibility_value(&pdb_path, 4);

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");
    let header_check = diagnostics_data
        .data
        .pdb_integrity
        .checks
        .iter()
        .find(|c| c.label == "PDB header compatibility")
        .expect("header compatibility check");
    assert!(
        matches!(header_check.status, backend::models::DiagStatus::Pass),
        "value rekordbox writes must not warn: {header_check:?}"
    );

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "repair preview failed: {preview:?}");
    let preview_data = preview.data.expect("preview data");
    let proposal = preview_data
        .found_fixes
        .iter()
        .find(|fix| fix.id == PDB_HEADER_COMPATIBILITY_FIX_ID)
        .expect("header fix still proposed");
    // Bookkeeping: it rides along with a repair but is no finding.
    assert!(
        preview_data.summary.symptoms.is_empty() && !preview_data.summary.show_repair,
        "value 4 must not read as a problem: {proposal:?} {:?}",
        preview_data.summary
    );
    assert!(
        !preview_data
            .detected_issues
            .iter()
            .any(|issue| issue.contains("compatibility")),
        "value 4 must not count as an issue: {:#?}",
        preview_data.detected_issues
    );
    assert_eq!(read_pdb_header_compatibility_value(&pdb_path), 4);

    // A repair for something else normalizes the value too.
    break_page_footer(&pdb_path);
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair apply failed: {repair:?}");
    assert_eq!(read_pdb_header_compatibility_value(&pdb_path), 5);
}

#[test]
fn strict_repair_preview_and_apply_repopulate_edb_for_exported_playlist_gap_case() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let primary_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_name],
            |row| row.get(0),
        )
        .expect("primary playlist id");
    let content_two: i64 = conn
        .query_row(
            "SELECT content_id
             FROM playlist_content
             WHERE playlist_id = ?1
             ORDER BY sequenceNo ASC, content_id ASC
             LIMIT 1",
            [primary_playlist_id],
            |row| row.get(0),
        )
        .expect("playlist content row");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![primary_playlist_id, content_two],
    )
    .expect("remove playlist entry from primary row");
    drop(conn);

    let parity_before = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity_before.ok, "parity before failed: {parity_before:?}");
    let before_playlist = parity_before
        .data
        .expect("parity before data")
        .data
        .playlist_details
        .into_iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist in parity before");
    assert_eq!(before_playlist.pdb_tracks, 1);
    assert_eq!(before_playlist.edb_tracks, 0);
    assert_eq!(before_playlist.only_in_pdb, 1);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "strict repair should use the PDB-primary repopulation path: {repair_data:?}"
    );

    assert!(
        repair_data.data.failed_fixes.is_empty(),
        "strict repair should not report failed fixes: {repair_data:?}"
    );

    let parity_after = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity_after.ok, "parity after failed: {parity_after:?}");
    let after_playlist = parity_after
        .data
        .expect("parity after data")
        .data
        .playlist_details
        .into_iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist in parity after");
    assert_eq!(after_playlist.pdb_tracks, 1);
    assert_eq!(after_playlist.edb_tracks, 1);
    assert_eq!(after_playlist.only_in_pdb, 0);
    assert_eq!(after_playlist.only_in_edb, 0);
    assert!(!after_playlist.order_mismatch);
    assert!(after_playlist.playlist_in_both);
    assert!(after_playlist.sort_order_match);
}

/// An older strict parity repair wrote 1970-01-01 as the eDB's date added
/// for tracks it had no date for. Parity notes it, the repair is offered for
/// the playlist although nothing else differs, and one pass puts the PDB's
/// real date in the eDB instead of copying the placeholder into the PDB.
#[test]
fn strict_repair_replaces_placeholder_edb_dates_with_the_pdb_date() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let usb_root = Some(usb.to_string_lossy().to_string());
    let pdb_date = || {
        let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse PDB");
        assert_eq!(parsed.tracks.len(), 1);
        parsed.tracks[0].date_added.clone()
    };
    let real_date = pdb_date().expect("export writes a date added");
    assert!(!real_date.starts_with("1970"));

    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    conn.execute(
        "UPDATE content SET dateAdded = '1970-01-01', dateCreated = '1970-01-01'",
        [],
    )
    .expect("write placeholder dates");
    drop(conn);

    let field_notes = || {
        let parity = backend.run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: usb_root.clone(),
                db_only: false,
            },
            |_, _, _| {},
        );
        parity
            .data
            .expect("parity data")
            .data
            .playlist_details
            .into_iter()
            .find(|d| d.name == playlist_name)
            .expect("playlist detail")
            .field_note_tracks
    };
    assert_eq!(field_notes(), 1, "the placeholder date should be noted");

    let preview = backend.check_usb_files_with_progress(
        backend::models::CheckUsbFilesRequest {
            usb_root: usb_root.clone(),
        },
        |_, _, _| {},
    );
    let preview = preview.data.expect("preview data");
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|fix| fix.id == "upgrade_export_data_to_strict_parity"),
        "a playlist with field notes should get the strict parity repair: {:?}",
        preview.found_fixes
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: usb_root.clone(),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    let repair = repair.data.expect("repair data").data;
    assert!(repair.failed_fixes.is_empty(), "{:?}", repair.failed_fixes);

    assert_eq!(field_notes(), 0, "one repair pass should leave no notes");
    assert_eq!(pdb_date().as_deref(), Some(real_date.as_str()));
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let (date_added, date_created): (String, Option<String>) = conn
        .query_row("SELECT dateAdded, dateCreated FROM content", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("eDB dates");
    assert_eq!(date_added, real_date);
    assert!(
        date_created.is_some_and(|d| !d.starts_with("1970")),
        "the placeholder creation date should be replaced"
    );
}

#[test]
fn strict_repair_leaves_unrelated_playlists_unchanged() {
    let (_root, backend, usb, target_playlist, control_playlist) =
        setup_two_playlist_strict_parity_fixture();

    let initial_repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        initial_repair.ok,
        "initial repair failed: {initial_repair:?}"
    );

    let control_before = parity_detail_for_playlist(&backend, &usb, &control_playlist);
    let control_members_before = edb_playlist_member_count(&usb, &control_playlist);
    assert!(
        matches!(control_before.status, backend::models::DiagStatus::Pass),
        "control playlist should be strict-clean after initial repair: {control_before:?}"
    );

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let target_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&target_playlist],
            |row| row.get(0),
        )
        .expect("target playlist id");
    let target_content_id: i64 = conn
        .query_row(
            "SELECT content_id
             FROM playlist_content
             WHERE playlist_id = ?1
             ORDER BY sequenceNo ASC, content_id ASC
             LIMIT 1",
            [target_playlist_id],
            |row| row.get(0),
        )
        .expect("target playlist content row");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![target_playlist_id, target_content_id],
    )
    .expect("remove target playlist entry from eDB");
    drop(conn);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("Upgrade Export Data To Strict Parity")),
        "strict repair should apply to the target playlist: {repair_data:?}"
    );

    let target_after = parity_detail_for_playlist(&backend, &usb, &target_playlist);
    assert!(
        matches!(target_after.status, backend::models::DiagStatus::Pass),
        "target playlist should be restored to strict pass: {target_after:?}"
    );

    let control_after = parity_detail_for_playlist(&backend, &usb, &control_playlist);
    let control_members_after = edb_playlist_member_count(&usb, &control_playlist);
    assert!(control_after.sort_order_match);
    assert_eq!(control_after.pdb_sort_order, control_after.edb_sort_order);
    assert_eq!(
        control_after.pdb_sort_order, control_before.pdb_sort_order,
        "strict repair should preserve PDB playlist sorting for unrelated playlists"
    );

    assert_same_parity_detail(&control_after, &control_before);
    assert_eq!(control_members_after, control_members_before);
}

#[test]
fn strict_repair_syncs_all_edb_sort_orders_to_pdb() {
    // Verifies that after strict parity repair, eDB sequenceNos match PDB sort_orders
    // even when eDB sequenceNos start at arbitrary values far from PDB values.
    let (_root, backend, usb, target_playlist, control_playlist) =
        setup_two_playlist_strict_parity_fixture();

    // Corrupt eDB: set both playlists to arbitrary sequenceNos unrelated to PDB values.
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    conn.execute(
        "UPDATE playlist SET sequenceNo = 50 WHERE name = ?1",
        [&target_playlist],
    )
    .expect("corrupt target sequenceNo");
    conn.execute(
        "UPDATE playlist SET sequenceNo = 100 WHERE name = ?1",
        [&control_playlist],
    )
    .expect("corrupt control sequenceNo");

    // Also remove a content entry from target to trigger strict parity detection.
    let target_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 LIMIT 1",
            [&target_playlist],
            |r| r.get(0),
        )
        .expect("target id");
    let content_id: i64 = conn
        .query_row(
            "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 LIMIT 1",
            [target_id],
            |r| r.get(0),
        )
        .expect("content id");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![target_id, content_id],
    )
    .expect("delete content entry");
    drop(conn);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");

    let target_after = parity_detail_for_playlist(&backend, &usb, &target_playlist);
    let control_after = parity_detail_for_playlist(&backend, &usb, &control_playlist);

    assert!(
        matches!(target_after.status, backend::models::DiagStatus::Pass),
        "target should be strict pass after repair: {target_after:?}"
    );
    assert_eq!(
        target_after.pdb_sort_order, target_after.edb_sort_order,
        "target eDB sequenceNo must match PDB sort_order after repair"
    );
    assert_eq!(
        control_after.pdb_sort_order, control_after.edb_sort_order,
        "control eDB sequenceNo must match PDB sort_order after repair (was diverged)"
    );
}

#[test]
fn strict_repair_is_idempotent_after_successful_upgrade() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let content_id: i64 = conn
        .query_row(
            "SELECT content_id
             FROM playlist_content
             WHERE playlist_id = ?1
             ORDER BY sequenceNo ASC, content_id ASC
             LIMIT 1",
            [playlist_id],
            |row| row.get(0),
        )
        .expect("playlist content row");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![playlist_id, content_id],
    )
    .expect("remove playlist entry from eDB");
    drop(conn);

    let first_repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(first_repair.ok, "first repair failed: {first_repair:?}");
    let first_repair_data = first_repair.data.expect("first repair data");
    assert!(
        first_repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("Upgrade Export Data To Strict Parity")),
        "first strict repair should apply: {first_repair_data:?}"
    );

    let second_repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(second_repair.ok, "second repair failed: {second_repair:?}");
    let second_repair_data = second_repair.data.expect("second repair data");
    assert!(
        !second_repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("Upgrade Export Data To Strict Parity")),
        "second strict repair run should be a no-op after convergence: {second_repair_data:?}"
    );
    assert!(
        second_repair_data.data.proposed_fixes.is_empty(),
        "second strict repair run should find nothing: {second_repair_data:?}"
    );
    assert!(
        second_repair_data.data.failed_fixes.is_empty(),
        "second strict repair run should not fail: {second_repair_data:?}"
    );

    let playlist_after = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert!(
        matches!(playlist_after.status, backend::models::DiagStatus::Pass),
        "playlist should remain strict-clean after idempotent rerun: {playlist_after:?}"
    );
}

#[test]
fn strict_repair_pdb_primary_repopulates_thin_edb_and_restores_strict_parity() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let content_ids = {
        let mut stmt = conn
            .prepare(
                "SELECT content_id
                 FROM playlist_content
                 WHERE playlist_id = ?1
                 ORDER BY sequenceNo ASC, content_id ASC",
            )
            .expect("prepare content ids");
        let rows = stmt
            .query_map([playlist_id], |row| row.get::<_, i64>(0))
            .expect("query content ids");
        rows.collect::<Result<Vec<_>, _>>()
            .expect("collect content ids")
    };
    assert_eq!(
        content_ids.len(),
        1,
        "fixture should have one exported track"
    );
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1",
        [playlist_id],
    )
    .expect("delete playlist_content rows");
    for content_id in &content_ids {
        conn.execute("DELETE FROM content WHERE content_id = ?1", [content_id])
            .expect("delete content row");
    }
    drop(conn);

    let parity_before = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert_eq!(parity_before.pdb_tracks, 1);
    assert_eq!(parity_before.edb_tracks, 0);
    assert_eq!(parity_before.only_in_pdb, 1);
    assert_eq!(parity_before.only_in_edb, 0);
    assert!(
        !matches!(parity_before.status, backend::models::DiagStatus::Pass),
        "playlist should no longer be strict-clean once eDB is thinned: {parity_before:?}"
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "strict repair should take the PDB-primary repopulation path: {repair_data:?}"
    );
    assert!(
        repair_data.data.failed_fixes.is_empty(),
        "strict repair should not report failures in the PDB-primary path: {repair_data:?}"
    );

    let parity_after = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert!(
        matches!(parity_after.status, backend::models::DiagStatus::Pass),
        "PDB-primary strict repair should restore full strict parity: {parity_after:?}"
    );
    assert_eq!(parity_after.pdb_tracks, 1);
    assert_eq!(parity_after.edb_tracks, 1);
    assert_eq!(parity_after.only_in_pdb, 0);
    assert_eq!(parity_after.only_in_edb, 0);
    assert!(parity_after.playlist_in_both);
    assert!(parity_after.sort_order_match);
    assert_eq!(parity_after.pdb_missing_core_metadata, 0);
    assert_eq!(parity_after.edb_missing_core_metadata, 0);
    assert_eq!(edb_playlist_member_count(&usb, &playlist_name), 1);
}

#[test]
fn strict_repair_carries_the_edb_rating_and_colour_into_the_pdb() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");

    // rekordbox-style values in the eDB only (as an older app version left
    // them: its PDB rows had no rating or colour), and a playlist that needs
    // the strict repair: its eDB membership is gone, the track row stays.
    let conn = open_edb(&vendor_db);
    let playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    conn.execute("UPDATE content SET rating = 3, color_id = 5", [])
        .expect("set eDB rating and colour");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1",
        [playlist_id],
    )
    .expect("delete playlist_content rows");
    drop(conn);
    let pdb_rating_colour = || {
        let parsed = backend::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb");
        assert_eq!(parsed.tracks.len(), 1);
        (parsed.tracks[0].rating, parsed.tracks[0].color_id)
    };
    assert_eq!(pdb_rating_colour(), (0, 0));

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "strict repair should run: {repair_data:?}"
    );

    assert_eq!(pdb_rating_colour(), (3, 5));
    let conn = open_edb(&vendor_db);
    let edb: (i64, i64) = conn
        .query_row("SELECT rating, color_id FROM content", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("eDB rating and colour");
    assert_eq!(edb, (3, 5), "the eDB keeps its values");
}

/// Drop the eDB membership of `playlist_name`, which makes the playlist
/// fail strict parity while every track row stays.
fn drop_edb_membership(usb: &Path, playlist_name: &str) {
    let conn = open_edb(&vendor_db_dir(usb).join("exportLibrary.db"));
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id IN \
         (SELECT playlist_id FROM playlist WHERE name = ?1)",
        [playlist_name],
    )
    .expect("delete playlist_content rows");
}

/// Every column of every eDB `content` row, as text, by content_id.
fn edb_content_rows(usb: &Path) -> Vec<Vec<String>> {
    let conn = open_edb(&vendor_db_dir(usb).join("exportLibrary.db"));
    let mut stmt = conn
        .prepare("SELECT * FROM content ORDER BY content_id")
        .expect("prepare content");
    let n = stmt.column_count();
    stmt.query_map([], |row| {
        (0..n)
            .map(|i| {
                Ok(match row.get::<_, rusqlite::types::Value>(i)? {
                    rusqlite::types::Value::Null => "NULL".to_string(),
                    rusqlite::types::Value::Integer(v) => v.to_string(),
                    rusqlite::types::Value::Real(v) => v.to_string(),
                    rusqlite::types::Value::Text(v) => format!("'{v}'"),
                    rusqlite::types::Value::Blob(v) => format!("{v:?}"),
                })
            })
            .collect::<Result<Vec<_>, _>>()
    })
    .expect("query content")
    .collect::<Result<Vec<_>, _>>()
    .expect("collect content")
}

fn pdb_track_row_bytes(usb: &Path) -> Vec<(u32, String)> {
    let mut rows =
        backend::pdb::reader::parse_pdb_track_debug_rows(&vendor_db_dir(usb).join("export.pdb"))
            .expect("track debug rows")
            .into_iter()
            .map(|row| (row.id, row.raw_hex))
            .collect::<Vec<_>>();
    rows.sort();
    rows
}

fn preview_repair(backend: &BackendCommands, usb: &Path) -> RunUsbDiagnosticsData {
    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "preview failed: {preview:?}");
    preview.data.expect("preview data")
}

/// Diagnostics of a stick with one database: the missing one is a warning
/// that the repair builds, nothing fails, and the library checks read
/// whichever database is there.
fn assert_one_database_diagnostics(backend: &BackendCommands, usb: &Path, file_name: &str) {
    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let data = diagnostics.data.expect("diagnostics data").data;
    let checks = data
        .section_groups
        .iter()
        .flat_map(|g| &g.sections)
        .flat_map(|s| &s.checks)
        .collect::<Vec<_>>();
    let failed = checks
        .iter()
        .filter(|c| matches!(c.status, backend::models::DiagStatus::Fail))
        .collect::<Vec<_>>();
    assert!(failed.is_empty(), "{file_name} missing: {failed:?}");
    assert!(
        matches!(data.overall_status, backend::models::DiagStatus::Warn),
        "{:?}",
        data.overall_status
    );
    // Nothing compares against the database that isn't there.
    for text in ["path agreement", "No PDB data available"] {
        assert!(
            !checks
                .iter()
                .any(|c| c.label.contains(text) || c.detail.contains(text)),
            "{file_name} missing: {checks:?}"
        );
    }
    assert!(
        data.summary.show_repair
            && data
                .summary
                .symptoms
                .iter()
                .any(|line| line.contains("one of the two player databases is missing")),
        "{file_name} missing: {:?}",
        data.summary
    );
    // Both playlists resolve from whichever database is left.
    assert_eq!(
        data.playlist_details.len(),
        2,
        "{:?}",
        data.playlist_details
    );
}

/// Deletes one database from the two-playlist fixture, previews (which must
/// offer strict parity and write nothing), applies, and checks both
/// playlists are strict-clean against the rebuilt database.
fn assert_strict_repair_rebuilds_missing(file_name: &str, applied_line: &str) {
    let (_root, backend, usb, target, control) = setup_two_playlist_strict_parity_fixture();
    // A finding besides the missing database: it is offered in the same
    // pass, whichever database is left to find it in.
    let track = use_real_usb_bundles(&usb).remove(0);
    let dat = usb.join(track.anlz_path.trim_start_matches('/'));
    strip_anlz_ppth(&dat);
    let missing = vendor_db_dir(&usb).join(file_name);
    fs::remove_file(&missing).expect("delete database");

    assert_one_database_diagnostics(&backend, &usb, file_name);

    let preview = preview_repair(&backend, &usb);
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|fix| fix.id == "upgrade_export_data_to_strict_parity"),
        "strict parity should be offered for the missing {file_name}: {preview:?}"
    );
    let offered = preview
        .found_fixes
        .iter()
        .map(|fix| fix.id.as_str())
        .collect::<Vec<_>>();
    assert!(
        offered.contains(&"update_app_analysis_files"),
        "{offered:?}"
    );
    // Nothing that reads or writes only the PDB, or carries the PDB's
    // history to the eDB, without a PDB.
    if file_name == "export.pdb" {
        assert!(
            !offered
                .iter()
                .any(|id| id.starts_with("repair_pdb_") || id.contains("history")),
            "{offered:?}"
        );
    }
    assert!(!missing.exists(), "preview must not create {file_name}");

    // Everything the preview offers, in one pass.
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(data.failed_fixes.is_empty(), "{data:?}");
    assert!(
        data.applied_fixes
            .iter()
            .any(|line| line.contains(applied_line) && line.contains("merged 2 playlists")),
        "{data:?}"
    );
    assert!(missing.is_file(), "{file_name} should be rebuilt");

    for name in [&target, &control] {
        let detail = parity_detail_for_playlist(&backend, &usb, name);
        assert!(
            matches!(detail.status, backend::models::DiagStatus::Pass),
            "{name} should be strict-clean after the rebuild: {detail:?}"
        );
        assert_eq!(detail.pdb_tracks, 1);
        assert_eq!(detail.edb_tracks, 1);
    }
    assert_eq!(
        anlz_ppth(&dat).as_deref(),
        Some(track.track_file_path.as_str())
    );
    // One apply pass is enough: nothing is left to fix.
    let after = preview_repair(&backend, &usb);
    assert!(
        after.found_fixes.is_empty(),
        "one pass should leave the {file_name}-less stick clean: {:?}",
        after.found_fixes
    );
}

#[test]
fn strict_repair_rebuilds_a_missing_pdb_from_the_edb() {
    assert_strict_repair_rebuilds_missing("export.pdb", "rebuilt the missing PDB from the eDB");
}

/// A PDB rebuilt from an eDB whose dates are the 1970-01-01 placeholder,
/// on a stick where one track's audio is gone: the one pass that rebuilds
/// the PDB and drops the missing track leaves nothing for a second pass.
/// Both databases get the same date added, the PDB's tt=19 page follows the
/// track count after the removal, and so does the eDB's `numberOfContents`.
#[test]
fn strict_repair_rebuilds_a_missing_pdb_in_one_pass_with_placeholder_dates_and_missing_audio() {
    let (_root, backend, usb, _target, _control) = setup_two_playlist_strict_parity_fixture();
    use_real_usb_bundles(&usb);
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&edb_path);
    conn.execute("UPDATE content SET dateAdded = '1970-01-01'", [])
        .expect("write placeholder dates");
    let gone: String = conn
        .query_row(
            "SELECT path FROM content ORDER BY content_id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("a track path");
    drop(conn);
    fs::remove_file(usb.join(gone.trim_start_matches('/'))).expect("delete one track's audio");
    fs::remove_file(vendor_db_dir(&usb).join("export.pdb")).expect("delete the PDB");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(data.failed_fixes.is_empty(), "{data:?}");
    assert!(
        data.applied_fixes
            .iter()
            .any(|line| line.contains("rebuilt the missing PDB from the eDB")),
        "{data:?}"
    );

    let after = preview_repair(&backend, &usb);
    assert!(
        after.found_fixes.is_empty(),
        "one pass should leave nothing to fix: {:?}",
        after.found_fixes
    );

    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse PDB");
    assert_eq!(parsed.tracks.len(), 1, "the missing track is removed");
    let conn = open_edb(&edb_path);
    let (count, number_of_contents, date_added): (i64, i64, String) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM content), \
             (SELECT numberOfContents FROM property), \
             (SELECT dateAdded FROM content)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("eDB counts and date");
    assert_eq!((count, number_of_contents), (1, 1));
    assert!(!date_added.starts_with("1970"), "{date_added}");
    assert_eq!(
        parsed.tracks[0].date_added.as_deref(),
        Some(date_added.as_str())
    );
}

/// The PDB holds an empty playlist named like one with tracks, and the eDB
/// doesn't have it. Parity matches by name and would pick the empty copy,
/// so strict parity never settled. Diagnostics warn, the repair offers a
/// fix it always applies before strict parity, and one pass leaves the
/// stick clean with the real playlist kept.
#[test]
fn repair_removes_an_empty_duplicate_pdb_playlist_before_strict_parity() {
    let (_root, backend, usb, target, control) = setup_two_playlist_strict_parity_fixture();
    use_real_usb_bundles(&usb);
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");

    // Empty the control playlist the way the app does: its only track's
    // audio is gone and the missing-audio fix removes the track.
    let conn = open_edb(&edb_path);
    let control_track: String = conn
        .query_row(
            "SELECT c.path FROM content c \
             JOIN playlist_content pc ON pc.content_id = c.content_id \
             JOIN playlist p ON p.playlist_id = pc.playlist_id WHERE p.name = ?1",
            [&control],
            |row| row.get(0),
        )
        .expect("control track path");
    drop(conn);
    fs::remove_file(usb.join(control_track.trim_start_matches('/'))).expect("delete audio");
    let removed = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(removed.ok, "missing-audio removal failed: {removed:?}");

    // The empty playlist becomes a PDB-only copy of the target's name
    // (the same name but for an extra space, the same byte length).
    replace_bytes_in_file(&pdb_path, &control, "Repair  Target");
    let conn = open_edb(&edb_path);
    conn.execute("DELETE FROM playlist WHERE name = ?1", [&control])
        .expect("drop the eDB copy");
    drop(conn);
    let parsed = parse_pdb(&pdb_path).expect("parse PDB");
    assert_eq!(parsed.playlist_tree.len(), 2);

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    let diagnostics = diagnostics.data.expect("diagnostics data").data;
    let check = diagnostics
        .pdb_integrity
        .checks
        .iter()
        .find(|c| c.label == "Empty duplicate playlists")
        .expect("empty duplicate playlists check");
    assert!(
        matches!(check.status, backend::models::DiagStatus::Warn),
        "{check:?}"
    );

    let preview = preview_repair(&backend, &usb);
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|f| f.id == "remove_pdb_empty_duplicate_playlists"),
        "empty duplicate playlist fix offered"
    );
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(data.failed_fixes.is_empty(), "{data:?}");

    let after = preview_repair(&backend, &usb);
    assert!(
        after.found_fixes.is_empty(),
        "one pass should leave nothing to fix: {:?}",
        after.found_fixes
    );
    let parsed = parse_pdb(&pdb_path).expect("parse PDB");
    assert_eq!(parsed.playlist_tree.len(), 1);
    assert_eq!(parsed.playlist_tree[0].name, target);
    assert_eq!(parsed.playlist_entries.len(), 1);
    let detail = parity_detail_for_playlist(&backend, &usb, &target);
    assert!(
        matches!(detail.status, backend::models::DiagStatus::Pass),
        "{detail:?}"
    );
}

#[test]
fn strict_repair_rebuilds_a_missing_edb_from_the_pdb() {
    assert_strict_repair_rebuilds_missing(
        "exportLibrary.db",
        "rebuilt the missing eDB from the PDB",
    );
}

/// A track rekordbox gave bit depth 0 (a file it couldn't fully read): the
/// eDB rebuilt from the PDB keeps the 0 rather than the writer's default of
/// 16, so one pass leaves nothing for a second.
#[test]
fn strict_repair_keeps_a_zero_bit_depth_when_rebuilding_the_edb() {
    let (_root, backend, usb, _target, _control) = setup_two_playlist_strict_parity_fixture();
    use_real_usb_bundles(&usb);
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let id = clear_first_pdb_track_bit_depth(&pdb_path);
    fs::remove_file(&edb_path).expect("delete the eDB");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(data.failed_fixes.is_empty(), "{data:?}");
    assert!(edb_path.is_file(), "the eDB should be rebuilt");

    let after = preview_repair(&backend, &usb);
    assert!(
        after.found_fixes.is_empty(),
        "one pass should leave nothing to fix: {:?}",
        after.found_fixes
    );
    let parsed = parse_pdb(&pdb_path).expect("parse PDB");
    let track = parsed
        .tracks
        .iter()
        .find(|track| track.id == id)
        .expect("the track");
    // The reader gives 0 as none.
    assert_eq!(track.bit_depth, None, "the PDB keeps 0");
    let bit_depth: i64 = open_edb(&edb_path)
        .query_row(
            "SELECT bitDepth FROM content WHERE path = ?1",
            [&track.track_file_path],
            |row| row.get(0),
        )
        .expect("the eDB row");
    assert_eq!(bit_depth, 0, "the rebuilt eDB keeps 0");
}

#[test]
fn strict_repair_is_not_offered_when_both_databases_are_missing() {
    let (_root, backend, usb, _target, _control) = setup_two_playlist_strict_parity_fixture();
    for name in ["export.pdb", "exportLibrary.db"] {
        fs::remove_file(vendor_db_dir(&usb).join(name)).expect("delete database");
    }

    let preview = preview_repair(&backend, &usb);
    assert!(
        !preview
            .found_fixes
            .iter()
            .any(|fix| fix.id == "upgrade_export_data_to_strict_parity"),
        "{preview:?}"
    );
}

fn apply_strict_repair(
    backend: &BackendCommands,
    usb: &Path,
) -> backend::models::RepairUsbDiagnosticsData {
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    repair.data.expect("repair data").data
}

#[test]
fn strict_repair_writes_nothing_the_merge_does_not_change() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    // Values the export's own bookkeeping would rewrite: the repair must
    // leave them, and every unchanged PDB row, as they are.
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    conn.execute(
        "UPDATE content SET cueUpdateCount = 7, analysisDataUpdateCount = 8, \
         informationUpdateCount = 9, hasModified = 1",
        [],
    )
    .expect("seed counters");
    drop(conn);
    let content_before = edb_content_rows(&usb);
    let pdb_rows_before = pdb_track_row_bytes(&usb);
    drop_edb_membership(&usb, &playlist_name);

    let data = apply_strict_repair(&backend, &usb);
    assert!(data.failed_fixes.is_empty(), "{:#?}", data.failed_fixes);
    assert!(
        data.applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")
                && line.contains("eDB: 0 rows added, 0 changed")
                && line.contains("PDB: 0 tracks added, 0 changed")),
        "{:#?}",
        data.applied_fixes
    );
    assert_eq!(
        edb_content_rows(&usb),
        content_before,
        "eDB content rows untouched"
    );
    assert_eq!(
        pdb_track_row_bytes(&usb),
        pdb_rows_before,
        "PDB track rows byte-identical"
    );
    assert_eq!(edb_playlist_member_count(&usb, &playlist_name), 1);
    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");
}

#[test]
fn strict_repair_carries_pdb_only_fields_into_a_new_edb_row() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");

    // eDB-only values first: the repair carries them into the PDB.
    let conn = open_edb(&vendor_db);
    conn.execute(
        "UPDATE content SET djComment = 'Peak time', isrc = 'GBXXX2400001', \
         dateAdded = '2021-02-03'",
        [],
    )
    .expect("seed eDB values");
    drop(conn);
    drop_edb_membership(&usb, &playlist_name);
    let data = apply_strict_repair(&backend, &usb);
    assert!(data.failed_fixes.is_empty(), "{:#?}", data.failed_fixes);
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    assert_eq!(parsed.tracks.len(), 1);
    assert_eq!(parsed.tracks[0].dj_comment.as_deref(), Some("Peak time"));
    assert_eq!(parsed.tracks[0].isrc.as_deref(), Some("GBXXX2400001"));
    assert_eq!(parsed.tracks[0].date_added.as_deref(), Some("2021-02-03"));

    // Then the eDB loses the track: the new row takes the PDB's values.
    let conn = open_edb(&vendor_db);
    conn.execute("DELETE FROM playlist_content", [])
        .expect("delete links");
    conn.execute("DELETE FROM content", [])
        .expect("delete content");
    drop(conn);
    let data = apply_strict_repair(&backend, &usb);
    assert!(data.failed_fixes.is_empty(), "{:#?}", data.failed_fixes);
    let conn = open_edb(&vendor_db);
    let row: (String, String, String) = conn
        .query_row(
            "SELECT djComment, isrc, dateAdded FROM content",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("new eDB row");
    assert_eq!(
        row,
        (
            "Peak time".to_string(),
            "GBXXX2400001".to_string(),
            "2021-02-03".to_string()
        )
    );
    drop(conn);
    assert_eq!(edb_playlist_member_count(&usb, &playlist_name), 1);
    assert_one_repair_pass_clears_parity(&backend, &usb);
}

/// Rewrites the track row's string slot 10 (the PDB's date added) to `date`,
/// leaving slot 15: the shape rekordbox writes, with the collection date in
/// slot 10 and the date the track joined the USB in slot 15.
fn give_pdb_track_rekordbox_dates(pdb_path: &Path, date: &str) {
    let before = parse_pdb(pdb_path).expect("parse pdb").tracks[0].clone();
    let usb_date = before.date_added.clone().expect("export date");
    assert_eq!(before.analyze_date.as_deref(), Some(usb_date.as_str()));
    assert_eq!(usb_date.len(), date.len());
    let original = fs::read(pdb_path).expect("read pdb");
    let hits: Vec<usize> = original
        .windows(usb_date.len())
        .enumerate()
        .filter(|(_, w)| *w == usb_date.as_bytes())
        .map(|(i, _)| i)
        .collect();
    for at in hits {
        let mut bytes = original.clone();
        bytes[at..at + date.len()].copy_from_slice(date.as_bytes());
        fs::write(pdb_path, &bytes).expect("write pdb");
        let track = parse_pdb(pdb_path).expect("parse pdb").tracks[0].clone();
        if track.date_added.as_deref() == Some(date)
            && track.analyze_date.as_deref() == Some(usb_date.as_str())
        {
            return;
        }
    }
    panic!("no slot 10 date found");
}

#[test]
fn strict_parity_reads_rekordbox_track_dates() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    give_pdb_track_rekordbox_dates(&pdb_path, "2019-05-06");
    let usb_date = parse_pdb(&pdb_path).expect("parse pdb").tracks[0]
        .analyze_date
        .clone()
        .expect("slot 15 date");
    let conn = open_edb(&vendor_db);
    conn.execute(
        "UPDATE content SET dateCreated = '2019-05-06', dateAdded = ?1",
        [&usb_date],
    )
    .expect("seed eDB dates");
    drop(conn);

    // The eDB's dateAdded is the PDB's slot 15: nothing differs.
    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");

    // A new USB date reaches slot 15 only; slot 10 keeps rekordbox's date.
    let conn = open_edb(&vendor_db);
    conn.execute("UPDATE content SET dateAdded = '2021-02-03'", [])
        .expect("seed new date");
    drop(conn);
    drop_edb_membership(&usb, &playlist_name);
    let data = apply_strict_repair(&backend, &usb);
    assert!(data.failed_fixes.is_empty(), "{:#?}", data.failed_fixes);
    let track = parse_pdb(&pdb_path).expect("parse pdb").tracks[0].clone();
    assert_eq!(track.date_added.as_deref(), Some("2019-05-06"));
    assert_eq!(track.analyze_date.as_deref(), Some("2021-02-03"));
    assert_one_repair_pass_clears_parity(&backend, &usb);
}

/// Gives the eDB a second track the PDB doesn't have: the playlist's audio
/// file copied to a new path under `Contents/`, with a copy of its content
/// row (new id, that path, no analysis file, the given dates) appended to
/// `playlist_name`. Returns the new path.
fn add_edb_only_track(
    usb: &Path,
    playlist_name: &str,
    date_created: &str,
    date_added: &str,
) -> String {
    let conn = open_edb(&vendor_db_dir(usb).join("exportLibrary.db"));
    let (content_id, path): (i64, String) = conn
        .query_row(
            "SELECT c.content_id, c.path FROM content c JOIN playlist_content pc \
             USING(content_id) JOIN playlist p USING(playlist_id) WHERE p.name = ?1",
            [playlist_name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("playlist track");
    let source = usb.join(path.trim_start_matches('/'));
    let extension = source.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
    let new_path = format!("/Contents/Second Artist/Second Copy.{extension}");
    let target = usb.join(new_path.trim_start_matches('/'));
    fs::create_dir_all(target.parent().expect("parent")).expect("create dir");
    fs::copy(&source, &target).expect("copy audio");
    let new_id = content_id + 100;
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE copy AS SELECT * FROM content WHERE content_id = {content_id};
         UPDATE copy SET content_id = {new_id}, path = '{new_path}',
             fileName = 'Second Copy.{extension}', title = 'Second Copy',
             analysisDataFilePath = NULL,
             dateCreated = '{date_created}', dateAdded = '{date_added}';
         INSERT INTO content SELECT * FROM copy;
         CREATE TEMP TABLE link AS SELECT * FROM playlist_content WHERE content_id = {content_id};
         UPDATE link SET content_id = {new_id}, sequenceNo = sequenceNo + 1;
         INSERT INTO playlist_content SELECT * FROM link;"
    ))
    .expect("add eDB-only track");
    new_path
}

/// `(slot 10, slot 15)` dates of the PDB track row at `path`.
fn pdb_track_dates(pdb_path: &Path, path: &str) -> (Option<String>, Option<String>) {
    let parsed = parse_pdb(pdb_path).expect("parse pdb");
    assert_eq!(parsed.tracks.len(), 2, "a new row, not the old one moved");
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == path)
        .expect("track row added to the PDB");
    (track.date_added.clone(), track.analyze_date.clone())
}

#[test]
fn strict_repair_dates_a_new_pdb_row_like_the_rows_on_the_stick() {
    let dates = |collection: &str, usb: &str| (Some(collection.to_string()), Some(usb.to_string()));
    // A stick the app wrote: one date, the day the track reached the USB,
    // in both slots.
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let path = add_edb_only_track(&usb, &playlist_name, "2019-05-06", "2021-02-03");
    let data = apply_strict_repair(&backend, &usb);
    assert!(data.failed_fixes.is_empty(), "{:#?}", data.failed_fixes);
    assert_eq!(
        pdb_track_dates(&pdb_path, &path),
        dates("2021-02-03", "2021-02-03")
    );

    // A stick in rekordbox's shape: the collection date in slot 10.
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    give_pdb_track_rekordbox_dates(&pdb_path, "2018-01-02");
    let path = add_edb_only_track(&usb, &playlist_name, "2019-05-06", "2021-02-03");
    let data = apply_strict_repair(&backend, &usb);
    assert!(data.failed_fixes.is_empty(), "{:#?}", data.failed_fixes);
    assert_eq!(
        pdb_track_dates(&pdb_path, &path),
        dates("2019-05-06", "2021-02-03")
    );
}

#[test]
fn strict_repair_failure_leaves_both_databases_as_they_were() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    // The eDB lost the track, and refuses the repair's insert.
    let conn = open_edb(&vendor_db);
    conn.execute("DELETE FROM playlist_content", [])
        .expect("delete links");
    conn.execute("DELETE FROM content", [])
        .expect("delete content");
    conn.execute_batch(
        "CREATE TRIGGER refuse_content BEFORE INSERT ON content \
         BEGIN SELECT RAISE(ABORT, 'forced failure'); END;",
    )
    .expect("create trigger");
    drop(conn);
    let pdb_before = fs::read(&pdb_path).expect("read pdb");
    let content_before = edb_content_rows(&usb);

    let data = apply_strict_repair(&backend, &usb);
    assert!(
        data.failed_fixes
            .iter()
            .any(|line| line.contains("Upgrade Export Data To Strict Parity failed")),
        "{:#?}",
        data
    );
    assert_eq!(
        fs::read(&pdb_path).expect("read pdb"),
        pdb_before,
        "PDB untouched"
    );
    assert_eq!(edb_content_rows(&usb), content_before, "eDB untouched");
    assert_eq!(edb_playlist_member_count(&usb, &playlist_name), 0);
}

#[test]
fn strict_repair_avoids_playlist_id_collisions_with_existing_pdb_folders() {
    let (_root, backend, usb, _target_playlist, control_playlist) =
        setup_two_playlist_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let collision_id = 9000i64;

    mutate_first_pdb_playlist_tree_row_to_folder_with_id(&pdb_path, collision_id as u32);

    let conn = open_edb(&vendor_db);
    let control_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&control_playlist],
            |row| row.get(0),
        )
        .expect("control playlist id");
    conn.execute(
        "UPDATE playlist_content SET playlist_id = ?1 WHERE playlist_id = ?2",
        rusqlite::params![collision_id, control_playlist_id],
    )
    .expect("move playlist_content rows to collision id");
    conn.execute(
        "UPDATE playlist SET playlist_id = ?1 WHERE playlist_id = ?2",
        rusqlite::params![collision_id, control_playlist_id],
    )
    .expect("update playlist id to collision id");
    drop(conn);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("Upgrade Export Data To Strict Parity")),
        "strict repair should apply in folder-id-collision case: {repair_data:?}"
    );

    let parsed = backend::pdb::reader::parse_pdb(&pdb_path).expect("parse repaired pdb");
    let folder_ids = parsed
        .playlist_tree
        .iter()
        .filter(|row| row.is_folder)
        .map(|row| row.id)
        .collect::<Vec<_>>();
    let leaf_rows = parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder)
        .collect::<Vec<_>>();
    let unique_ids = parsed
        .playlist_tree
        .iter()
        .map(|row| row.id)
        .collect::<std::collections::HashSet<_>>();

    assert!(
        folder_ids.contains(&(collision_id as u32)),
        "folder row should keep the collision id in test setup: {:?}",
        parsed.playlist_tree
    );
    assert_eq!(
        unique_ids.len(),
        parsed.playlist_tree.len(),
        "playlist tree IDs must be globally unique after strict repair: {:?}",
        parsed.playlist_tree
    );

    let control_leaf = leaf_rows
        .into_iter()
        .find(|row| row.name == control_playlist)
        .expect("control playlist leaf row");
    assert_ne!(
        control_leaf.id, collision_id as u32,
        "leaf playlist ID must be remapped away from folder ID collision"
    );
}

#[test]
fn strict_repair_preserves_existing_pdb_playlist_ids_for_matched_playlists() {
    let (_root, backend, usb, playlist_a, playlist_b) = setup_two_playlist_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");

    let parsed_before = backend::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb before");
    let expected_id_a = parsed_before
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_a)
        .map(|row| row.id)
        .expect("playlist a id before");
    let expected_id_b = parsed_before
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_b)
        .map(|row| row.id)
        .expect("playlist b id before");

    let conn = open_edb(&vendor_db);
    let old_a: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_a],
            |row| row.get(0),
        )
        .expect("playlist a id in edb");
    let old_b: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_b],
            |row| row.get(0),
        )
        .expect("playlist b id in edb");
    // Force eDB IDs away from existing PDB IDs to ensure repair chooses the PDB IDs.
    let new_a = old_a + 5000;
    let new_b = old_b + 6000;
    conn.execute(
        "UPDATE playlist_content SET playlist_id = ?1 WHERE playlist_id = ?2",
        rusqlite::params![new_a, old_a],
    )
    .expect("move playlist_content for a");
    conn.execute(
        "UPDATE playlist_content SET playlist_id = ?1 WHERE playlist_id = ?2",
        rusqlite::params![new_b, old_b],
    )
    .expect("move playlist_content for b");
    conn.execute(
        "UPDATE playlist SET playlist_id = ?1 WHERE playlist_id = ?2",
        rusqlite::params![new_a, old_a],
    )
    .expect("update playlist id for a");
    conn.execute(
        "UPDATE playlist SET playlist_id = ?1 WHERE playlist_id = ?2",
        rusqlite::params![new_b, old_b],
    )
    .expect("update playlist id for b");
    drop(conn);
    // rekordbox numbers each database's playlists separately: different ids
    // alone pass parity.
    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");
    // A repair that runs for another reason writes the PDB's ids to the eDB.
    drop_edb_membership(&usb, &playlist_a);
    drop_edb_membership(&usb, &playlist_b);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");

    let parsed_after = backend::pdb::reader::parse_pdb(&pdb_path).expect("parse pdb after");
    let actual_id_a = parsed_after
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_a)
        .map(|row| row.id)
        .expect("playlist a id after");
    let actual_id_b = parsed_after
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_b)
        .map(|row| row.id)
        .expect("playlist b id after");
    assert_eq!(
        actual_id_a, expected_id_a,
        "matched playlist A should keep existing PDB ID"
    );
    assert_eq!(
        actual_id_b, expected_id_b,
        "matched playlist B should keep existing PDB ID"
    );

    let conn = open_edb(&vendor_db);
    let edb_id_a: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_a],
            |row| row.get(0),
        )
        .expect("playlist a id in edb after");
    let edb_id_b: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_b],
            |row| row.get(0),
        )
        .expect("playlist b id in edb after");
    assert_eq!(
        edb_id_a as u32, expected_id_a,
        "eDB A should mirror preserved PDB ID"
    );
    assert_eq!(
        edb_id_b as u32, expected_id_b,
        "eDB B should mirror preserved PDB ID"
    );
}

#[test]
fn operational_diagnostics_do_not_walk_usbanlz_files() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    // A filesystem-heavy ANLZ scan would report this unreferenced empty bundle
    // member. Operational diagnostics must stay DB-only and ignore it; explicit
    // repair/parity tooling owns expensive filesystem scans.
    let stray_dir = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join("USBANLZ")
        .join("P0AA")
        .join("DEADBEEF");
    fs::create_dir_all(&stray_dir).expect("create stray analysis dir");
    fs::write(stray_dir.join("ANLZ0000.DAT"), []).expect("write empty stray analysis file");

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let data = diagnostics.data.expect("diagnostics data");

    assert!(
        data.data
            .warnings
            .iter()
            .all(|warning| !warning.message.contains("analysis file appears empty")),
        "operational diagnostics should not scan raw USBANLZ files: {:?}",
        data.data.warnings
    );
    assert!(
        data.data
            .analysis_integrity
            .checks
            .iter()
            .any(|check| check.label == "PDB analysis refs"),
        "diagnostics should report DB-only PDB analysis refs: {:?}",
        data.data.analysis_integrity
    );
    assert!(
        data.data
            .analysis_integrity
            .checks
            .iter()
            .any(|check| check.label == "eDB analysis refs"),
        "diagnostics should report DB-only eDB analysis refs: {:?}",
        data.data.analysis_integrity
    );
    for forbidden_label in [
        "USBANLZ directory",
        "Analysis files",
        "Empty files",
        "Unreadable files",
        "Track analysis refs",
    ] {
        assert!(
            data.data
                .analysis_integrity
                .checks
                .iter()
                .all(|check| check.label != forbidden_label),
            "operational diagnostics should not expose filesystem ANLZ check '{forbidden_label}': {:?}",
            data.data.analysis_integrity
        );
    }
}

#[test]
fn strict_repair_chooses_richer_side_when_membership_matches_but_metadata_differs() {
    // PDB-primary metadata-only case: eDB membership stays intact, but required eDB metadata is thinned.
    let (_root_pdb, backend_pdb, usb_pdb, playlist_pdb) = setup_clean_strict_parity_fixture();
    let vendor_db = vendor_db_dir(&usb_pdb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let content_id: i64 = conn
        .query_row(
            "SELECT pc.content_id
             FROM playlist p
             JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
             WHERE p.name = ?1
             ORDER BY pc.sequenceNo ASC, pc.content_id ASC
             LIMIT 1",
            [&playlist_pdb],
            |row| row.get(0),
        )
        .expect("content id for pdb-primary metadata-only case");
    conn.execute(
        "UPDATE content
         SET album_id = NULL,
             key_id = NULL,
             image_id = NULL,
             bpmx100 = NULL,
             length = NULL,
             analysisDataFilePath = NULL
         WHERE content_id = ?1",
        [content_id],
    )
    .expect("thin eDB metadata");
    drop(conn);

    let before_pdb = parity_detail_for_playlist(&backend_pdb, &usb_pdb, &playlist_pdb);
    assert_eq!(before_pdb.only_in_pdb, 0);
    assert_eq!(before_pdb.only_in_edb, 0);
    assert!(
        before_pdb.edb_missing_core_metadata > 0,
        "eDB metadata thinning should be visible in parity: {before_pdb:?}"
    );

    let repair_pdb = backend_pdb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_pdb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_pdb.ok,
        "PDB-primary metadata-only repair failed: {repair_pdb:?}"
    );
    let repair_pdb_data = repair_pdb
        .data
        .expect("PDB-primary metadata-only repair data");
    assert!(
        repair_pdb_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "expected PDB-primary repair for metadata-only mismatch: {repair_pdb_data:?}"
    );
    let after_pdb = parity_detail_for_playlist(&backend_pdb, &usb_pdb, &playlist_pdb);
    assert!(
        matches!(after_pdb.status, backend::models::DiagStatus::Pass),
        "PDB-primary metadata-only repair should restore strict parity: {after_pdb:?}"
    );

    // eDB-primary metadata-only case: PDB membership stays intact, but required PDB metadata is thinned.
    let (_root_edb, backend_edb, usb_edb, playlist_edb) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb_edb).join("export.pdb");
    thin_first_pdb_track_row_fields(&pdb_path, true, true);

    let before_edb = parity_detail_for_playlist(&backend_edb, &usb_edb, &playlist_edb);
    assert_eq!(before_edb.only_in_pdb, 0);
    assert_eq!(before_edb.only_in_edb, 0);
    assert!(
        before_edb.pdb_missing_core_metadata > 0,
        "PDB metadata thinning should be visible in parity: {before_edb:?}"
    );

    let repair_edb = backend_edb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_edb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_edb.ok,
        "eDB-primary metadata-only repair failed: {repair_edb:?}"
    );
    let repair_edb_data = repair_edb
        .data
        .expect("eDB-primary metadata-only repair data");
    assert!(
        repair_edb_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "expected eDB-primary repair for metadata-only mismatch: {repair_edb_data:?}"
    );
    let after_edb = parity_detail_for_playlist(&backend_edb, &usb_edb, &playlist_edb);
    assert!(
        matches!(after_edb.status, backend::models::DiagStatus::Pass),
        "eDB-primary metadata-only repair should restore strict parity: {after_edb:?}"
    );
}

#[test]
fn strict_repair_copies_exact_source_artwork_paths_where_one_side_lacks_artwork() {
    // PDB-primary case: thin eDB artwork linkage and verify strict repair restores
    // the exact PDB artwork path instead of deriving a new one.
    let (_root_pdb, backend_pdb, usb_pdb, playlist_pdb) =
        setup_clean_strict_parity_fixture_with_artwork();
    let (_pdb_track_id, _pdb_artwork_id, expected_pdb_artwork_path) =
        first_playlist_pdb_artwork(&usb_pdb, &playlist_pdb);
    let vendor_db_pdb = vendor_db_dir(&usb_pdb).join("exportLibrary.db");
    let conn_pdb = open_edb(&vendor_db_pdb);
    let artwork_fk = edb_artwork_fk_column(&conn_pdb);
    let (content_id_pdb, _existing_image_id, _existing_path) =
        first_playlist_edb_artwork(&usb_pdb, &playlist_pdb);
    let thin_sql = format!(
        "UPDATE content
         SET album_id = NULL,
             key_id = NULL,
             {artwork_fk} = NULL,
             bpmx100 = NULL,
             length = NULL,
             analysisDataFilePath = NULL
         WHERE content_id = ?1"
    );
    conn_pdb
        .execute(&thin_sql, [content_id_pdb])
        .expect("thin eDB metadata incl artwork");
    drop(conn_pdb);

    let repair_pdb = backend_pdb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_pdb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_pdb.ok,
        "PDB-primary artwork repair failed: {repair_pdb:?}"
    );
    let (_content_id_after, _image_id_after, repaired_edb_artwork_path) =
        first_playlist_edb_artwork(&usb_pdb, &playlist_pdb);
    assert_eq!(
        repaired_edb_artwork_path, expected_pdb_artwork_path,
        "PDB-primary strict repair must copy the exact PDB artwork path into eDB"
    );

    // Both sides have artwork, at different paths: parity only needs both to
    // resolve, so the PDB keeps its own. Then the PDB row loses its artwork:
    // the repair fills in the exact eDB path.
    let (_root_edb, backend_edb, usb_edb, playlist_edb) =
        setup_clean_strict_parity_fixture_with_artwork();
    let (_pdb_track_id, _pdb_artwork_id, original_pdb_artwork_path) =
        first_playlist_pdb_artwork(&usb_edb, &playlist_edb);
    let vendor_db_edb = vendor_db_dir(&usb_edb).join("exportLibrary.db");
    let conn_edb = open_edb(&vendor_db_edb);
    let (_content_id_edb, image_id_edb, original_edb_artwork_path) =
        first_playlist_edb_artwork(&usb_edb, &playlist_edb);
    let replacement_edb_artwork_path = if original_edb_artwork_path.contains("/a") {
        original_edb_artwork_path.replacen("/a", "/b", 1)
    } else {
        original_edb_artwork_path.replacen("/b", "/a", 1)
    };
    assert_ne!(
        replacement_edb_artwork_path, original_edb_artwork_path,
        "expected artwork path mutation target"
    );
    conn_edb
        .execute(
            "UPDATE image SET path = ?1 WHERE image_id = ?2",
            rusqlite::params![replacement_edb_artwork_path, image_id_edb],
        )
        .expect("mutate eDB image path");
    drop(conn_edb);

    let pdb_path = vendor_db_dir(&usb_edb).join("export.pdb");
    thin_first_pdb_track_row_fields(&pdb_path, true, true);
    let repair_edb = backend_edb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_edb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_edb.ok,
        "eDB-primary artwork repair failed: {repair_edb:?}"
    );
    let (_track_id_after, _artwork_id_after, kept_pdb_artwork_path) =
        first_playlist_pdb_artwork(&usb_edb, &playlist_edb);
    assert_eq!(
        kept_pdb_artwork_path, original_pdb_artwork_path,
        "a PDB row that has artwork keeps it"
    );
    let (_, _, kept_edb_artwork_path) = first_playlist_edb_artwork(&usb_edb, &playlist_edb);
    assert_eq!(
        kept_edb_artwork_path, replacement_edb_artwork_path,
        "the eDB keeps its own"
    );

    clear_first_pdb_track_artwork(&pdb_path);
    let repair_edb = backend_edb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_edb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair_edb.ok, "artwork fill repair failed: {repair_edb:?}");
    let (_track_id_after, _artwork_id_after, filled_pdb_artwork_path) =
        first_playlist_pdb_artwork(&usb_edb, &playlist_edb);
    assert_eq!(
        filled_pdb_artwork_path, replacement_edb_artwork_path,
        "a PDB row without artwork takes the exact eDB artwork path"
    );
}

/// Zero the artwork id (row offset 0x1c) of the first PDB track row.
fn clear_first_pdb_track_artwork(pdb_path: &Path) {
    let mut bytes = fs::read(pdb_path).expect("read export pdb");
    let len_page = u32::from_le_bytes(bytes[4..8].try_into().expect("len_page bytes")) as usize;
    let mut mutated = false;
    for page_idx in 1..(bytes.len() / len_page) {
        let start = page_idx * len_page;
        let page_index =
            u32::from_le_bytes(bytes[start + 4..start + 8].try_into().expect("page index"));
        let table_type =
            u32::from_le_bytes(bytes[start + 8..start + 12].try_into().expect("table type"));
        let used_s =
            u16::from_le_bytes(bytes[start + 30..start + 32].try_into().expect("used_s")) as usize;
        if page_index == 0 || table_type != 0 || used_s == 0 {
            continue;
        }
        let row_start = start + 40;
        bytes[row_start + 0x1c..row_start + 0x20].copy_from_slice(&0u32.to_le_bytes());
        mutated = true;
        break;
    }
    assert!(mutated, "expected to mutate one PDB track row");
    fs::write(pdb_path, bytes).expect("write PDB without artwork");
}

#[test]
fn strict_repair_restores_path_only_pdb_mismatch_from_edb() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    mutate_first_pdb_analysis_path(&pdb_path);

    let before = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert_eq!(
        before.path_mismatch_tracks, 1,
        "path-only mutation should surface exactly one path mismatch: {before:?}"
    );
    assert_eq!(
        before.matched_tracks, 1,
        "analysis-path-only mutation should preserve track identity matching: {before:?}"
    );
    assert_eq!(
        before.only_in_pdb, 0,
        "analysis-path-only case should not create only-in-PDB drift: {before:?}"
    );
    assert_eq!(
        before.only_in_edb, 0,
        "analysis-path-only case should not create only-in-eDB drift: {before:?}"
    );
    assert_eq!(
        before.pdb_missing_core_metadata, 0,
        "path-only case should not rely on metadata gaps: {before:?}"
    );
    assert_eq!(
        before.dictionary_id_issue_tracks, 0,
        "path-only case should not rely on dictionary-id issues: {before:?}"
    );
    assert!(
        matches!(before.status, backend::models::DiagStatus::Fail),
        "path-only mismatch should fail strict parity before repair: {before:?}"
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "path-only repair failed: {repair:?}");
    let repair_data = repair.data.expect("path-only repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "path-only case should rewrite PDB from richer eDB data: {repair_data:?}"
    );

    let after = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert_eq!(
        after.path_mismatch_tracks, 0,
        "repair should clear path mismatches: {after:?}"
    );
    assert!(
        matches!(after.status, backend::models::DiagStatus::Pass),
        "path-only strict repair should restore strict parity pass: {after:?}"
    );
}

#[test]
fn strict_repair_retains_small_and_medium_artwork_variants_together() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture_with_artwork();
    let (_track_id_before, _artwork_id_before, small_artwork_path) =
        first_playlist_pdb_artwork(&usb, &playlist_name);
    let medium_artwork_path = small_artwork_path.replacen(".jpg", "_m.jpg", 1);
    let small_abs = usb.join(small_artwork_path.trim_start_matches('/'));
    let medium_abs = usb.join(medium_artwork_path.trim_start_matches('/'));
    assert!(small_abs.is_file(), "small artwork missing before repair");
    assert!(medium_abs.is_file(), "medium artwork missing before repair");

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let content_id: i64 = conn
        .query_row(
            "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 LIMIT 1",
            [playlist_id],
            |row| row.get(0),
        )
        .expect("content id");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![playlist_id, content_id],
    )
    .expect("delete playlist content");
    drop(conn);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");

    assert!(small_abs.is_file(), "small artwork missing after repair");
    assert!(medium_abs.is_file(), "medium artwork missing after repair");
}

#[test]
fn strict_repair_restores_unresolved_pdb_dictionary_ids_from_edb() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    mutate_first_pdb_artist_id(&pdb_path, 999);

    let before = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert_eq!(
        before.only_in_pdb, 0,
        "dictionary-id case should preserve membership: {before:?}"
    );
    assert_eq!(
        before.only_in_edb, 0,
        "dictionary-id case should preserve membership: {before:?}"
    );
    assert_eq!(
        before.path_mismatch_tracks, 0,
        "dictionary-id case should not rely on path mismatches: {before:?}"
    );
    assert!(
        before.dictionary_id_issue_tracks > 0,
        "broken artist dictionary id should be visible in strict parity: {before:?}"
    );
    assert!(
        before
            .sample_metadata_mismatches
            .iter()
            .any(|m| m.contains("artistDictId")),
        "expected explicit artist dictionary mismatch evidence: {before:?}"
    );
    assert!(
        matches!(before.status, backend::models::DiagStatus::Fail),
        "unresolved PDB dictionary ids should fail strict parity before repair: {before:?}"
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "dictionary-id repair failed: {repair:?}");
    let repair_data = repair.data.expect("dictionary-id repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "dictionary-id case should rewrite PDB from richer eDB data: {repair_data:?}"
    );

    let after = parity_detail_for_playlist(&backend, &usb, &playlist_name);
    assert_eq!(
        after.dictionary_id_issue_tracks, 0,
        "strict repair should clear unresolved PDB dictionary ids: {after:?}"
    );
    assert!(
        matches!(after.status, backend::models::DiagStatus::Pass),
        "dictionary-id-focused strict repair should restore strict parity pass: {after:?}"
    );
}

#[test]
fn strict_repair_preserves_sharp_keys_from_edb() {
    let (_root, backend, usb, playlist_name) =
        setup_clean_strict_parity_fixture_with_local_key(Some("C#"));
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    thin_first_pdb_track_row_fields(&pdb_path, true, false);

    let repair = backend.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "sharp-key repair failed: {repair:?}");

    let parsed = backend::pdb::reader::parse_pdb(&pdb_path).expect("parse repaired pdb");
    let playlist_id = parsed
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_name)
        .map(|row| row.id)
        .expect("playlist row");
    let track_id = parsed
        .playlist_entries
        .iter()
        .find(|entry| entry.playlist_id == playlist_id)
        .map(|entry| entry.track_id)
        .expect("playlist track");
    let track = parsed
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .expect("repaired pdb track");
    assert!(
        track.key_id > 0,
        "strict repair must restore a non-zero PDB key id for sharp keys"
    );
    assert_eq!(
        parsed.keys.get(&track.key_id).map(String::as_str),
        Some("C#"),
        "strict repair must preserve sharp keys exactly"
    );
}

#[test]
fn strict_repair_source_selection_matrix_uses_supported_deltas() {
    // eDB-primary metadata-only mismatch.
    let (_root_edb, backend_edb, usb_edb, playlist_edb) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb_edb).join("export.pdb");
    thin_first_pdb_track_row_fields(&pdb_path, true, true);
    let repair_edb = backend_edb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_edb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_edb.ok,
        "matrix eDB-primary repair failed: {repair_edb:?}"
    );
    let repair_edb_data = repair_edb.data.expect("matrix eDB-primary repair data");
    assert!(
        repair_edb_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "matrix eDB-primary case should choose eDB as richer source: {repair_edb_data:?}"
    );
    assert!(
        matches!(
            parity_detail_for_playlist(&backend_edb, &usb_edb, &playlist_edb).status,
            backend::models::DiagStatus::Pass
        ),
        "matrix eDB-primary case should end strict-clean"
    );

    // PDB-primary metadata-only mismatch.
    let (_root_pdb, backend_pdb, usb_pdb, playlist_pdb) = setup_clean_strict_parity_fixture();
    let vendor_db = vendor_db_dir(&usb_pdb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let content_id: i64 = conn
        .query_row(
            "SELECT pc.content_id
             FROM playlist p
             JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
             WHERE p.name = ?1
             ORDER BY pc.sequenceNo ASC, pc.content_id ASC
             LIMIT 1",
            [&playlist_pdb],
            |row| row.get(0),
        )
        .expect("content id for matrix pdb-primary");
    conn.execute(
        "UPDATE content
         SET album_id = NULL,
             key_id = NULL,
             image_id = NULL,
             bpmx100 = NULL,
             length = NULL,
             analysisDataFilePath = NULL
         WHERE content_id = ?1",
        [content_id],
    )
    .expect("thin eDB metadata for matrix pdb-primary");
    drop(conn);
    let repair_pdb = backend_pdb.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_pdb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_pdb.ok,
        "matrix PDB-primary repair failed: {repair_pdb:?}"
    );
    let repair_pdb_data = repair_pdb.data.expect("matrix PDB-primary repair data");
    assert!(
        repair_pdb_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("merged 1 playlist")),
        "matrix PDB-primary case should choose PDB as richer source: {repair_pdb_data:?}"
    );
    assert!(
        matches!(
            parity_detail_for_playlist(&backend_pdb, &usb_pdb, &playlist_pdb).status,
            backend::models::DiagStatus::Pass
        ),
        "matrix PDB-primary case should end strict-clean"
    );

    // Neither side sufficient.
    let (_root_none, backend_none, usb_none, playlist_none) = setup_clean_strict_parity_fixture();
    let vendor_db = vendor_db_dir(&usb_none).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [&playlist_none],
            |row| row.get(0),
        )
        .expect("playlist id for matrix neither");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1",
        [playlist_id],
    )
    .expect("delete playlist_content rows for matrix neither");
    conn.execute("DELETE FROM content", [])
        .expect("delete content rows for matrix neither");
    drop(conn);
    let parsed_before =
        backend::pdb::reader::parse_pdb(&vendor_db_dir(&usb_none).join("export.pdb"))
            .expect("parse pdb before matrix neither");
    let target_playlist_id = parsed_before
        .playlist_tree
        .iter()
        .find(|row| !row.is_folder && row.name == playlist_none)
        .map(|row| row.id)
        .expect("playlist id before matrix neither");
    let removed = backend_none.remove_usb_playlist_with_progress(
        RemoveUsbPlaylistRequest {
            usb_root: Some(usb_none.to_string_lossy().to_string()),
            playlist_id: Some(format!("usb-pl-{target_playlist_id}")),
            playlist_name: playlist_none.clone(),
        },
        |_, _, _| {},
    );
    assert!(
        removed.ok,
        "remove usb playlist for matrix neither failed: {removed:?}"
    );
    let repair_none = backend_none.repair_usb_diagnostics_with_progress(
        backend::models::RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_none.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair_none.ok,
        "matrix neither repair failed: {repair_none:?}"
    );
    let repair_none_data = repair_none.data.expect("matrix neither repair data");
    assert!(
        repair_none_data.data.applied_fixes.is_empty(),
        "matrix neither case should not apply repair: {repair_none_data:?}"
    );
    // When no playlists exist on either side, parity has nothing to fail,
    // so the merge fix is not found at all.
    assert!(
        !repair_none_data
            .data
            .proposed_fixes
            .iter()
            .any(|fix| fix.id == "upgrade_export_data_to_strict_parity"),
        "matrix neither case should not find the strict repair: {repair_none_data:?}"
    );
}

#[test]
fn parity_report_overall_status_and_required_summary_use_strict_player_wording() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(&media, "noart/track_no_art.mp3", "Artist - One.mp3");
    copy_audio_fixture(&media, "embedded/track_embedded.mp3", "Artist - Two.mp3");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2);
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_name = "Strict Summary";
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 2);

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let primary_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let content_two: i64 = conn
        .query_row(
            "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 ORDER BY sequenceNo DESC LIMIT 1",
            [primary_playlist_id],
            |row| row.get(0),
        )
        .expect("second content id");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![primary_playlist_id, content_two],
    )
    .expect("remove one playlist member from eDB");
    drop(conn);

    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "parity failed: {parity:?}");
    let parity_data = parity.data.expect("parity data").data;

    assert!(
        parity_data
            .summary
            .symptoms
            .contains(&"1 playlist has different tracks depending on the player.".to_string()),
        "{:?}",
        parity_data.summary
    );
    let playlist = parity_data
        .playlist_details
        .iter()
        .find(|d| d.only_in_pdb == 1)
        .expect("the playlist missing a member in the eDB");
    assert_eq!(playlist.only_in_edb, 0, "{playlist:?}");
}

#[test]
fn parity_report_fails_when_membership_exists_only_in_pdb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(&media, "noart/track_no_art.mp3", "Artist - One.mp3");
    copy_audio_fixture(&media, "embedded/track_embedded.mp3", "Artist - Two.mp3");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2);
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_name = "Only In eDB";
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 2);

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let primary_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let content_two: i64 = conn
        .query_row(
            "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 ORDER BY sequenceNo DESC LIMIT 1",
            [primary_playlist_id],
            |row| row.get(0),
        )
        .expect("content id");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![primary_playlist_id, content_two],
    )
    .expect("remove one playlist member from eDB");
    drop(conn);

    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "parity failed: {parity:?}");
    let parity_data = parity.data.expect("parity data").data;

    let playlist = parity_data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist detail");
    assert_eq!(playlist.only_in_edb, 0);
    assert_eq!(playlist.only_in_pdb, 1);
    assert!(
        matches!(playlist.status, backend::models::DiagStatus::Fail),
        "membership present only in PDB should fail strict parity: {:?}",
        playlist
    );

    let membership_check = all_checks(&parity_data)
        .into_iter()
        .find(|c| c.label == "Playlist membership parity")
        .expect("membership parity check");
    assert!(
        matches!(membership_check.status, backend::models::DiagStatus::Fail),
        "membership-only-in-PDB should fail strict membership parity: {:?}",
        membership_check
    );
    assert!(
        membership_check.detail.contains("only-in-PDB=1"),
        "membership check should surface the observed only-in-PDB count: {:?}",
        membership_check
    );
}

#[test]
fn playlist_resolution_stays_passable_for_partial_cross_source_match() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(
        &media,
        "noart/track_no_art.mp3",
        "Fixture Artist - Resolution Full.mp3",
    );
    copy_audio_fixture(
        &media,
        "embedded/track_embedded.mp3",
        "Fixture Artist - Resolution Partial One.mp3",
    );
    copy_audio_fixture(
        &media,
        "folder/track_folder.jpg.mp3",
        "Fixture Artist - Resolution Partial Two.mp3",
    );

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let scanned_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| (t.file_path.clone(), t.id))
        .collect::<Vec<_>>();
    assert_eq!(scanned_tracks.len(), 3);
    let track_ids = scanned_tracks
        .iter()
        .map(|(_, id)| id.clone())
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let full_playlist_name = "Resolution Full";
    let full_created = backend.create_playlist(CreatePlaylistRequest {
        name: full_playlist_name.to_string(),
        folder_id: None,
    });
    assert!(full_created.ok, "create failed: {full_created:?}");
    let full_playlist_id = full_created.data.expect("playlist data").data.playlist_id;
    let full_track_id = scanned_tracks
        .iter()
        .find(|(file_path, _)| file_path.contains("Resolution Full.mp3"))
        .map(|(_, id)| id.clone())
        .expect("full playlist fixture track");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let full_added =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![full_playlist_id.clone()],
            track_ids: vec![full_track_id],
            ..Default::default()
        });
    assert!(full_added.ok, "add failed: {full_added:?}");
    assert_eq!(full_added.data.expect("add data").data.added, 1);

    let playlist_name = "Resolution Partial";
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    let partial_track_ids = scanned_tracks
        .iter()
        .filter(|(file_path, _)| file_path.contains("Resolution Partial"))
        .map(|(_, id)| id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        partial_track_ids.len(),
        2,
        "expected two partial fixture tracks"
    );
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: partial_track_ids,
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 2);

    let full_export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: full_playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(full_export.ok, "full export failed: {full_export:?}");

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let primary_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let content_two: i64 = conn
        .query_row(
            "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 ORDER BY sequenceNo DESC LIMIT 1",
            [primary_playlist_id],
            |row| row.get(0),
        )
        .expect("content id");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
        rusqlite::params![primary_playlist_id, content_two],
    )
    .expect("remove one playlist member from eDB");
    drop(conn);

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");

    let playlist = diagnostics_data
        .data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist detail");
    // Every entry resolves, but the databases disagree on the members.
    assert_eq!(playlist.pdb_entries, 2);
    assert_eq!(playlist.resolved_pdb_entries, 2);
    assert_eq!(playlist.edb_tracks, 1);
    assert_eq!(playlist.matched_tracks, 1);
    assert_eq!(playlist.matched_text, "1 (50%)");
    assert!(
        matches!(playlist.status, backend::models::DiagStatus::Fail),
        "a playlist with different members per database fails: {playlist:?}"
    );
    let full_playlist = diagnostics_data
        .data
        .playlist_details
        .iter()
        .find(|d| d.name == full_playlist_name)
        .expect("full playlist detail");
    assert_eq!(full_playlist.pdb_entries, 1);
    assert_eq!(full_playlist.resolved_pdb_entries, 1);
    assert_eq!(full_playlist.edb_tracks, 1);
    assert_eq!(full_playlist.matched_text, "1 (100%)");
    assert!(
        !matches!(full_playlist.status, backend::models::DiagStatus::Fail),
        "control playlist should stay fully resolved: {:?}",
        full_playlist
    );
}

#[test]
fn playlist_resolution_warns_for_partially_resolved_playlist() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Artist - One.flac",
    );
    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Artist - Two.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Artist - Three.aif");
    copy_audio_fixture(&media, "noart/track_no_art.mp3", "Artist - Four.mp3");
    copy_audio_fixture(&media, "embedded/track_embedded.mp3", "Artist - Five.mp3");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 5);
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_name = "Partial Resolution";
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 5);

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");
    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let primary_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1 ORDER BY playlist_id ASC LIMIT 1",
            [playlist_name],
            |row| row.get(0),
        )
        .expect("playlist id");
    let missing_content_id: i64 = conn
        .query_row(
            "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 ORDER BY sequenceNo DESC LIMIT 1",
            [primary_playlist_id],
            |row| row.get(0),
        )
        .expect("missing content id");
    conn.execute(
        "DELETE FROM content WHERE content_id = ?1",
        [missing_content_id],
    )
    .expect("remove one referenced content row");
    drop(conn);

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");

    let playlist = diagnostics_data
        .data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist detail");
    // Every entry resolves; 4 of 5 are in both databases.
    assert_eq!(playlist.pdb_entries, 5);
    assert_eq!(playlist.resolved_pdb_entries, 5);
    assert_eq!(playlist.edb_tracks, 4);
    assert_eq!(playlist.matched_tracks, 4);
    assert_eq!(playlist.matched_text, "4 (80%)");
    assert!(
        matches!(playlist.status, backend::models::DiagStatus::Fail),
        "a playlist with different members per database fails: {playlist:?}"
    );

    let overall_resolution = diagnostics_data
        .data
        .playlist_resolution
        .checks
        .iter()
        .find(|c| c.label == "Overall resolution")
        .expect("overall resolution check");
    assert!(
        overall_resolution
            .detail
            .contains("5/5 entries resolve (100.0%)"),
        "overall resolution check should match the observed operational coverage: {:?}",
        overall_resolution
    );
}

#[test]
fn parity_report_flags_player_quality_metadata_gaps_and_required_section() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(&media, "noart/track_no_art.mp3", "Artist - One.mp3");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 1);
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_name = "Player Quality";
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_name.to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 1);

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");

    let vendor_db = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    let playlist_row: (i64, i64) = conn
        .query_row(
            "SELECT p.playlist_id, pc.content_id
             FROM playlist p
             JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
             WHERE p.name = ?1
             ORDER BY p.playlist_id ASC, pc.sequenceNo ASC
             LIMIT 1",
            [playlist_name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("playlist/content row");
    conn.execute(
        "UPDATE content
         SET album_id = 1,
             key_id = 1,
             image_id = 1,
             bpmx100 = 12345,
             length = 245
         WHERE content_id = ?1",
        [playlist_row.1],
    )
    .expect("enrich export db content");
    drop(conn);

    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let pdb_bytes = fs::read(&pdb_path).expect("read export pdb");
    assert!(
        !pdb_bytes.is_empty(),
        "PDB should not be empty after export"
    );
    let last_byte = pdb_bytes
        .last()
        .copied()
        .expect("PDB should have at least one byte");
    fs::write(&pdb_path, {
        let mut mutated = pdb_bytes.clone();
        let idx = mutated.len() - 1;
        mutated[idx] = last_byte.wrapping_add(1);
        mutated
    })
    .expect("mutate export pdb");

    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "parity failed: {parity:?}");
    let parity_data = parity.data.expect("parity data").data;

    assert!(
        parity_data
            .summary
            .symptoms
            .iter()
            .any(|line| line.contains("different details")),
        "{:?}",
        parity_data.summary
    );

    let metadata_check = all_checks(&parity_data)
        .into_iter()
        .find(|c| c.label == "PDB metadata completeness")
        .expect("PDB metadata completeness check");
    assert!(
        !matches!(metadata_check.status, backend::models::DiagStatus::Pass),
        "mutated PDB should no longer be player-quality pass: {:?}",
        metadata_check
    );

    let playlist = parity_data
        .playlist_details
        .iter()
        .find(|d| d.name == playlist_name)
        .expect("playlist detail");
    assert!(
        playlist.pdb_missing_core_metadata > 0
            || playlist.artwork_mismatch_tracks > 0
            || !playlist.sample_metadata_mismatches.is_empty(),
        "playlist should expose metadata/content quality issues: {:?}",
        playlist
    );
}

#[test]
fn multi_track_export_produces_structurally_clean_pdb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    // 12 unique-path copies of the same fixture so the PDB track table spans
    // multiple data pages, exercising sentinel and page-chain logic.
    for i in 0..12usize {
        copy_audio_fixture(
            &media,
            "noart/track_no_art.mp3",
            &format!("Fixture Artist - Track {i:02}.mp3"),
        );
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb: {initialized:?}");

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
    let all_ids: Vec<String> = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .iter()
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(all_ids.len(), 12, "expected 12 scanned tracks");
    seed_tracks_as_analyzed(&data_dir, &all_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Structural Check".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: all_ids,
        ..Default::default()
    });
    assert!(added.ok, "add tracks: {added:?}");

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: true,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "first export: {export:?}");

    assert_no_pdb_structural_repairs(&backend, &usb);
    assert_pdb_crossrefs_clean(&usb);

    // Second export (additive path): same playlist, verify structural integrity
    // is preserved after the additive writer runs again.
    let export2 = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: true,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export2.ok, "second export: {export2:?}");

    assert_no_pdb_structural_repairs(&backend, &usb);
    assert_pdb_crossrefs_clean(&usb);
}

// ── End-to-end PDB byte-corruption repair wiring ──────────────────────────
//
// These exercise the orchestrator wiring in
// `repair_usb_diagnostics_with_progress` (proposal + apply/skip branches
// per fix id) that the byte-level unit tests in `service::repair::tests`
// don't reach, by corrupting a single targeted field on a real page of a
// freshly exported PDB (same technique as `thin_first_pdb_track_row_fields`
// / `mutate_first_pdb_analysis_path` above) and driving the fix through
// `BackendCommands::repair_usb_diagnostics`.

fn read_write_pdb(pdb_path: &Path, mutate: impl FnOnce(&mut Vec<u8>, usize)) {
    let mut bytes = fs::read(pdb_path).expect("read export pdb");
    let page_size = read_pdb_page_size(&bytes);
    mutate(&mut bytes, page_size);
    fs::write(pdb_path, bytes).expect("write export pdb");
}

fn assert_fix_proposed(backend: &BackendCommands, usb: &Path, fix_id: &str) {
    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "repair preview failed: {preview:?}");
    let data = preview.data.expect("preview data");
    assert!(
        data.found_fixes.iter().any(|f| f.id == fix_id),
        "expected fix '{fix_id}' to be proposed: {:#?}",
        data.found_fixes
    );
}

fn assert_fix_not_proposed(backend: &BackendCommands, usb: &Path, fix_id: &str) {
    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "repair preview failed: {preview:?}");
    let data = preview.data.expect("preview data");
    assert!(
        !data.found_fixes.iter().any(|f| f.id == fix_id),
        "expected fix '{fix_id}' to no longer be proposed: {:#?}",
        data.found_fixes
    );
}

fn apply_fix_and_assert_applied(backend: &BackendCommands, usb: &Path, fix_id: &str) {
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair apply failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data.applied_fixes.iter().any(|m| !m.is_empty())
            && !data.data.applied_fixes.is_empty(),
        "expected '{fix_id}' to be applied: {data:#?}"
    );
    assert!(
        data.data.failed_fixes.is_empty(),
        "unexpected repair failures: {:#?}",
        data.data.failed_fixes
    );
}

#[test]
fn strict_parity_removes_duplicate_pdb_playlist_entries() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    read_write_pdb(&pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 8).expect("tt=8 playlist_entries page");
        let off = page * page_size;
        let page_end = off + page_size;
        let heap_start = off + 0x28;

        let packed = u32::from(bytes[off + 0x18])
            | (u32::from(bytes[off + 0x19]) << 8)
            | (u32::from(bytes[off + 0x1a]) << 16);
        let n = (packed & 0x1FFF) as usize; // active row count
        let used_s = u16::from_le_bytes(bytes[off + 0x1e..off + 0x20].try_into().unwrap()) as usize;

        // Resolve row 0's real heap offset via its offset-table entry (don't
        // assume it's 0) -- mirrors the read loop in
        // remove_duplicate_playlist_entries_inplace exactly.
        let rowpf_off = page_end - 4;
        let row0_heap_off =
            u16::from_le_bytes(bytes[rowpf_off - 2..rowpf_off].try_into().unwrap()) as usize;
        let row0 = heap_start + row0_heap_off;
        let orig_entry_index = u32::from_le_bytes(bytes[row0..row0 + 4].try_into().unwrap());
        let track_id = u32::from_le_bytes(bytes[row0 + 4..row0 + 8].try_into().unwrap());
        let playlist_id = u32::from_le_bytes(bytes[row0 + 8..row0 + 12].try_into().unwrap());

        // Append a duplicate of row 0 under a higher entry_index -- same
        // shape as the real-world stale-tail defect fixed in 0.1.27.
        let new_row = heap_start + used_s;
        bytes[new_row..new_row + 4].copy_from_slice(&(orig_entry_index + 1000).to_le_bytes());
        bytes[new_row + 4..new_row + 8].copy_from_slice(&track_id.to_le_bytes());
        bytes[new_row + 8..new_row + 12].copy_from_slice(&playlist_id.to_le_bytes());

        let new_n = (n + 1) as u32;
        let new_packed = (new_n & 0x1FFF) | ((new_n & 0x7FF) << 13);
        bytes[off + 0x18] = (new_packed & 0xFF) as u8;
        bytes[off + 0x19] = ((new_packed >> 8) & 0xFF) as u8;
        bytes[off + 0x1a] = ((new_packed >> 16) & 0xFF) as u8;
        bytes[off + 0x1e..off + 0x20].copy_from_slice(&((used_s + 12) as u16).to_le_bytes());

        let mut rowpf = u16::from_le_bytes(bytes[rowpf_off..rowpf_off + 2].try_into().unwrap());
        rowpf |= 1u16 << n;
        bytes[rowpf_off..rowpf_off + 2].copy_from_slice(&rowpf.to_le_bytes());

        let new_off_pos = rowpf_off - 2 * (n + 1);
        bytes[new_off_pos..new_off_pos + 2].copy_from_slice(&(used_s as u16).to_le_bytes());
    });

    // A duplicate entry fails strict parity, whose writer drops it.
    assert_fix_proposed(&backend, &usb, STRICT_PARITY_FIX_ID);
    apply_fix_and_assert_applied(&backend, &usb, STRICT_PARITY_FIX_ID);
    assert_fix_not_proposed(&backend, &usb, STRICT_PARITY_FIX_ID);
}

#[test]
fn strict_parity_accepts_a_track_listed_twice_on_a_playlist() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    read_write_pdb(&pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 8).expect("tt=8 playlist_entries page");
        let off = page * page_size;
        let page_end = off + page_size;
        let heap_start = off + 0x28;

        let packed = u32::from(bytes[off + 0x18])
            | (u32::from(bytes[off + 0x19]) << 8)
            | (u32::from(bytes[off + 0x1a]) << 16);
        let n = (packed & 0x1FFF) as usize;
        let used_s = u16::from_le_bytes(bytes[off + 0x1e..off + 0x20].try_into().unwrap()) as usize;

        let rowpf_off = page_end - 4;
        let row0_heap_off =
            u16::from_le_bytes(bytes[rowpf_off - 2..rowpf_off].try_into().unwrap()) as usize;
        let row0 = heap_start + row0_heap_off;
        let orig_entry_index = u32::from_le_bytes(bytes[row0..row0 + 4].try_into().unwrap());
        let track_id = u32::from_le_bytes(bytes[row0 + 4..row0 + 8].try_into().unwrap());
        let playlist_id = u32::from_le_bytes(bytes[row0 + 8..row0 + 12].try_into().unwrap());

        let new_row = heap_start + used_s;
        bytes[new_row..new_row + 4].copy_from_slice(&(orig_entry_index + 1).to_le_bytes());
        bytes[new_row + 4..new_row + 8].copy_from_slice(&track_id.to_le_bytes());
        bytes[new_row + 8..new_row + 12].copy_from_slice(&playlist_id.to_le_bytes());

        let new_n = (n + 1) as u32;
        let new_packed = (new_n & 0x1FFF) | ((new_n & 0x7FF) << 13);
        bytes[off + 0x18] = (new_packed & 0xFF) as u8;
        bytes[off + 0x19] = ((new_packed >> 8) & 0xFF) as u8;
        bytes[off + 0x1a] = ((new_packed >> 16) & 0xFF) as u8;
        bytes[off + 0x1e..off + 0x20].copy_from_slice(&((used_s + 12) as u16).to_le_bytes());

        let mut rowpf = u16::from_le_bytes(bytes[rowpf_off..rowpf_off + 2].try_into().unwrap());
        rowpf |= 1u16 << n;
        bytes[rowpf_off..rowpf_off + 2].copy_from_slice(&rowpf.to_le_bytes());
        let new_off_pos = rowpf_off - 2 * (n + 1);
        bytes[new_off_pos..new_off_pos + 2].copy_from_slice(&(used_s as u16).to_le_bytes());
    });

    // The eDB lists the same track twice too: both databases agree, so the
    // repeat is intentional and strict parity must leave it alone.
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    conn.execute(
        "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) \
         SELECT playlist_id, content_id, \
                (SELECT COALESCE(MAX(sequenceNo), 0) + 1 FROM playlist_content) \
         FROM playlist_content LIMIT 1",
        [],
    )
    .expect("duplicate eDB playlist entry");
    drop(conn);

    assert_fix_not_proposed(&backend, &usb, STRICT_PARITY_FIX_ID);
}

#[test]
fn repair_pdb_damaged_page_headers_detects_and_fixes_via_orchestrator() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    read_write_pdb(&pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 0).expect("tt=0 data page");
        bytes[page * page_size + 0x1b] = 0x10; // what a crashed rekordbox write leaves
    });

    assert_fix_proposed(&backend, &usb, PDB_DAMAGED_PAGE_HEADERS_FIX_ID);
    apply_fix_and_assert_applied(&backend, &usb, PDB_DAMAGED_PAGE_HEADERS_FIX_ID);
    assert_no_pdb_structural_repairs(&backend, &usb);
}

#[test]
fn repair_pdb_page_footer_without_transaction_bits_via_orchestrator() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    read_write_pdb(&pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 0).expect("tt=0 data page");
        let off = page * page_size;
        let rowpf_off = off + page_size - 4;
        let tranrf_off = off + page_size - 2;
        let rowpf = u16::from_le_bytes(bytes[rowpf_off..rowpf_off + 2].try_into().unwrap());
        assert_ne!(
            rowpf, 0,
            "expected the real track row to be active (rowpf != 0)"
        );
        bytes[tranrf_off..tranrf_off + 2].copy_from_slice(&0u16.to_le_bytes());
    });

    assert_fix_proposed(&backend, &usb, PDB_INCONSISTENT_FOOTERS_FIX_ID);
    apply_fix_and_assert_applied(&backend, &usb, PDB_INCONSISTENT_FOOTERS_FIX_ID);
    assert_no_pdb_structural_repairs(&backend, &usb);
}

#[test]
fn repair_pdb_page_footer_with_wrong_fields_via_orchestrator() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    break_page_footer(&vendor_db_dir(&usb).join("export.pdb"));

    assert_fix_proposed(&backend, &usb, PDB_INCONSISTENT_FOOTERS_FIX_ID);
    apply_fix_and_assert_applied(&backend, &usb, PDB_INCONSISTENT_FOOTERS_FIX_ID);
    assert_no_pdb_structural_repairs(&backend, &usb);
}

/// Give the playlist_tree page `(u5, num_rl)` that don't match its tranrf.
fn break_page_footer(pdb_path: &Path) {
    read_write_pdb(pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 7).expect("tt=7 data page");
        let off = page * page_size;
        bytes[off + 0x22..off + 0x24].copy_from_slice(&5u16.to_le_bytes());
    });
}

// ── fix_empty_analysis_files ──────────────────────────────────────────────

fn find_exported_anlz_dat(usb: &Path) -> PathBuf {
    walkdir::WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join("USBANLZ"))
        .into_iter()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name() == "ANLZ0000.DAT")
        .map(|e| e.path().to_path_buf())
        .expect("expected an exported ANLZ0000.DAT bundle")
}

#[test]
fn repair_fix_empty_analysis_files_regenerates_from_source_audio() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    let dat_path = find_exported_anlz_dat(&usb);
    let ext_path = dat_path.with_extension("EXT");
    let twoex_path = dat_path.with_extension("2EX");
    assert!(
        fs::metadata(&dat_path).expect("dat metadata").len() > 0,
        "fixture bundle should start non-empty"
    );

    // Corrupt: truncate the whole bundle to empty files.
    fs::write(&dat_path, []).expect("truncate DAT");
    fs::write(&ext_path, []).expect("truncate EXT");
    fs::write(&twoex_path, []).expect("truncate 2EX");

    assert_fix_proposed(&backend, &usb, "fix_empty_analysis_files");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    // scan_anlz_warnings reports each bundle member (.DAT/.EXT/.2EX)
    // separately, so a single regenerated bundle counts as 3 "fixed".
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("Fix Empty Analysis Files") && m.contains("fixed 3")),
        "expected the empty bundle to be reported fixed: {:#?}",
        data.data.applied_fixes
    );

    let regenerated_len = fs::metadata(&dat_path)
        .expect("dat metadata after repair")
        .len();
    assert!(
        regenerated_len > 0,
        "DAT bundle should be regenerated with real waveform content"
    );
    assert_fix_not_proposed(&backend, &usb, "fix_empty_analysis_files");
}

#[test]
fn repair_fix_empty_analysis_files_skips_unmapped_stray_bundle() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    // An empty analysis bundle with no corresponding PDB/eDB track mapping
    // (a stray leftover, not referenced by anything) can't be regenerated —
    // there's no source audio to derive it from.
    let stray_dir = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join("USBANLZ")
        .join("P0AA")
        .join("DEADBEEF");
    fs::create_dir_all(&stray_dir).expect("create stray analysis dir");
    fs::write(stray_dir.join("ANLZ0000.DAT"), []).expect("write empty stray DAT");
    fs::write(stray_dir.join("ANLZ0000.EXT"), []).expect("write empty stray EXT");
    fs::write(stray_dir.join("ANLZ0000.2EX"), []).expect("write empty stray 2EX");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    // Nothing was fixed (no mapping to regenerate from), so this lands in
    // `skipped_fixes` with the generic "nothing to apply" message rather
    // than `applied_fixes` — see `repair_usb_diagnostics_with_progress`'s
    // fixed/failed/else dispatch for "fix_empty_analysis_files".
    assert!(
        data.data
            .skipped_fixes
            .iter()
            .any(|m| m.contains("Fix Empty Analysis Files") && m.contains("nothing to apply")),
        "expected the stray bundle to be reported as skipped: {:#?}",
        data.data.skipped_fixes
    );
    assert!(
        data.data
            .warnings
            .iter()
            .any(|w| w.message.contains("source audio mapping not found")),
        "expected a skip-reason warning for the unmapped stray bundle: {:#?}",
        data.data.warnings
    );
}

// ── fix_bpm_key_mismatch ────────────────────────────────────────────────────

fn bpm_key_check_status(backend: &BackendCommands, usb: &Path) -> backend::models::DiagStatus {
    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    diagnostics
        .data
        .expect("diagnostics data")
        .data
        .analysis_integrity
        .checks
        .into_iter()
        .find(|c| c.label == "BPM/key consistency")
        .expect("BPM/key consistency check")
        .status
}

#[test]
fn repair_fix_bpm_key_mismatch_aligns_rows_to_the_newest_version_in_one_pass() {
    use backend::anlz::{build_anlz_dat_file, build_anlz_ext_file, read_beatgrid_tempo_from_anlz};

    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    // A normal export must never look mismatched.
    assert_fix_not_proposed(&backend, &usb, "fix_bpm_key_mismatch");

    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.tempo_x100 > 0)
        .expect("a PDB track with a tempo");
    let track_id = track.id;
    let grid_tempo: u32 = if track.tempo_x100 == 9_000 {
        9_100
    } else {
        9_000
    };
    let pdb_key = parsed
        .keys
        .get(&track.key_id)
        .cloned()
        .expect("fixture track has a PDB key");

    // The newest analysis has a beat grid at another tempo than both rows.
    let dat_path = find_exported_anlz_dat(&usb);
    let waveform = flat_waveform(400, 128);
    let track_path = track.track_file_path.clone();
    let bpm = Some(f64::from(grid_tempo) / 100.0);
    let dat = build_anlz_dat_file(&waveform, &track_path, bpm, 200_000, None, &[]);
    let ext = build_anlz_ext_file(&waveform, &track_path, bpm, 200_000, None, &[]);
    fs::write(&dat_path, &dat).expect("write DAT");
    fs::write(dat_path.with_extension("EXT"), &ext).expect("write EXT");
    // The automatic diagnosis is database-only: a beat grid alone never
    // trips it (it doesn't read the analysis files) ...
    assert!(matches!(
        bpm_key_check_status(&backend, &usb),
        backend::models::DiagStatus::Pass
    ));
    // ... but rows that disagree do. The eDB row is the newest version; it
    // has no key, so the key is the next newest row's, the PDB's.
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    open_edb(&edb_path)
        .execute(
            "UPDATE content SET bpmx100 = ?1, key_id = NULL WHERE path = ?2",
            rusqlite::params![12_345, track_path],
        )
        .expect("skew eDB bpm and key");
    assert!(matches!(
        bpm_key_check_status(&backend, &usb),
        backend::models::DiagStatus::Warn
    ));

    assert_fix_proposed(&backend, &usb, "fix_bpm_key_mismatch");
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("Fix BPM/Key Mismatch")
                && m.contains("updated 1 PDB row and 1 eDB row")),
        "expected the mismatch to be fixed: {:#?}",
        data.data.applied_fixes
    );

    // The analysis files' beat grids are the BPM's source: unchanged (the
    // repair's other fixes may update the rest of a bundle).
    assert_eq!(
        beat_grid_section(&fs::read(&dat_path).expect("read DAT")),
        beat_grid_section(&dat)
    );
    assert_eq!(
        beat_grid_section(&fs::read(dat_path.with_extension("EXT")).expect("read EXT")),
        beat_grid_section(&ext)
    );
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    let row = parsed
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .expect("track row");
    assert_eq!(row.tempo_x100, grid_tempo);
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&dat).map(u32::from),
        Some(grid_tempo)
    );
    let (edb_bpm, edb_key): (i64, String) = open_edb(&edb_path)
        .query_row(
            r#"SELECT c.bpmx100, k.name FROM content c JOIN "key" k ON k.key_id = c.key_id
               WHERE c.path = ?1"#,
            [&track_path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("eDB bpm/key");
    assert_eq!(edb_bpm, i64::from(grid_tempo));
    assert!(
        edb_key.eq_ignore_ascii_case(&pdb_key),
        "eDB key {edb_key} != PDB key {pdb_key}"
    );
    // One pass is enough: nothing left to propose.
    assert_fix_not_proposed(&backend, &usb, "fix_bpm_key_mismatch");
}

#[test]
fn database_only_repair_aligns_bpm_key_to_the_newest_row() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let _ = fs::remove_dir_all(vendor_db_dir(&usb).join("backups"));
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.tempo_x100 > 0)
        .expect("a PDB track with a tempo");
    let track_id = track.id;
    let track_path = track.track_file_path.clone();
    let edb_tempo: i64 = if track.tempo_x100 == 12_345 {
        12_346
    } else {
        12_345
    };
    // The eDB row, the newest version, has another BPM than the PDB row. A
    // database-only job has no analysis files: the BPM is the eDB row's.
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    open_edb(&edb_path)
        .execute(
            "UPDATE content SET bpmx100 = ?1 WHERE path = ?2",
            rusqlite::params![edb_tempo, track_path],
        )
        .expect("skew eDB bpm");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: true,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("Fix BPM/Key Mismatch") && m.contains("updated 1 PDB row")),
        "expected the mismatch to be fixed without analysis files: {:#?}",
        data.data.applied_fixes
    );
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    let row = parsed
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .expect("track row");
    assert_eq!(i64::from(row.tempo_x100), edb_tempo);
    let after = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: true,
        },
        |_, _, _| {},
    );
    let check = after
        .data
        .expect("diagnostics data")
        .data
        .analysis_integrity
        .checks
        .into_iter()
        .find(|c| c.label == "BPM/key consistency")
        .expect("BPM/key consistency check");
    assert!(
        matches!(check.status, backend::models::DiagStatus::Pass),
        "the database-only check agrees after the repair: {check:?}"
    );
}

// ── update_app_analysis_files: beat grid ────────────────────────────────────────────────────

#[test]
fn repair_fix_beat_grid_rewrites_pre_0_3_7_grids_once() {
    use backend::anlz::{build_anlz_dat_file, build_anlz_ext_file};

    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let track_path = parsed.tracks[0].track_file_path.clone();

    let dat_path = find_exported_anlz_dat(&usb);
    let ext_path = dat_path.with_extension("EXT");
    let waveform = flat_waveform(400, 128);
    let dat = build_anlz_dat_file(&waveform, &track_path, Some(120.0), 200_000, None, &[]);
    let ext = build_anlz_ext_file(&waveform, &track_path, Some(120.0), 200_000, None, &[]);

    // The same bundle as a pre-0.3.7 app wrote it: the PQTZ value two bytes
    // early, and a PQT2 without its checksum or sub-millisecond body.
    let pqtz_at = dat.windows(4).position(|w| w == b"PQTZ").expect("PQTZ");
    let mut old_dat = dat.clone();
    old_dat[pqtz_at + 12..pqtz_at + 20].copy_from_slice(&[0, 0, 0, 8, 0, 0, 0, 0]);
    let pqt2_at = ext.windows(4).position(|w| w == b"PQT2").expect("PQT2");
    let mut old_ext = ext.clone();
    old_ext[pqt2_at + 44..pqt2_at + 48].fill(0);
    let tag_len = u32::from_be_bytes(old_ext[pqt2_at + 8..pqt2_at + 12].try_into().unwrap());
    for (i, at) in (pqt2_at + 56..pqt2_at + tag_len as usize)
        .step_by(2)
        .enumerate()
    {
        old_ext[at..at + 2].copy_from_slice(&[(i % 4) as u8, 0]);
    }
    fs::write(&dat_path, &old_dat).expect("write DAT");
    fs::write(&ext_path, &old_ext).expect("write EXT");
    // Only a pre-0.3.7 export writes these grids, and it logged no appVersion.
    log_export_as_pre_versioning(&usb);

    assert_fix_proposed(&backend, &usb, "update_app_analysis_files");
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m == "Update Analysis Files From This App: updated 1 analysis file, 0 new, 0 skipped, 0 failed"),
        "expected the grid to be rewritten: {:#?} {:#?}",
        data.data.applied_fixes,
        data.data.warnings
    );
    // The outcome is in the Event Log too, not only in the repair dialog.
    assert!(
        data.data
            .warnings
            .iter()
            .any(|w| w.code == "usb.repair.applied"
                && w.level == "info"
                && w.message == "repair applied: Update Analysis Files From This App: updated 1 analysis file, 0 new, 0 skipped, 0 failed"),
        "expected the applied fix in the log: {:#?}",
        data.data.warnings
    );
    // The same fix adds the MP3's seek index (PVBR) too; the rest of the
    // .DAT is the grid in rekordbox's format.
    let mut patched = fs::read(&dat_path).expect("read DAT");
    let pvbr_at = patched
        .windows(4)
        .position(|w| w == b"PVBR")
        .expect("PVBR chunk");
    patched[pvbr_at + 16..pvbr_at + 16 + 1604].fill(0);
    assert_eq!(patched, dat);
    assert_eq!(fs::read(&ext_path).expect("read EXT"), ext);
    assert_fix_not_proposed(&backend, &usb, "update_app_analysis_files");
}

/// The stick's export log as a pre-0.3.7 app wrote it: no `appVersion`.
fn log_export_as_pre_versioning(usb: &Path) {
    let log_path = usb
        .join(".dj-usb-tkit")
        .join("dj_usb_tkit_export_log.v1.json");
    let log = fs::read_to_string(&log_path).expect("export log");
    let mut value: serde_json::Value = serde_json::from_str(&log).expect("parse log");
    for record in value["records"].as_array_mut().expect("records") {
        record.as_object_mut().expect("record").remove("appVersion");
    }
    fs::write(&log_path, serde_json::to_string(&value).unwrap()).expect("write log");
}

#[test]
fn diagnostics_flag_outdated_beat_grids_only_on_tracks_last_exported_by_older_versions() {
    use backend::anlz::build_anlz_dat_file;

    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let track_path = parsed.tracks[0].track_file_path.clone();
    let dat_path = find_exported_anlz_dat(&usb);
    let dat = build_anlz_dat_file(
        &flat_waveform(400, 128),
        &track_path,
        Some(120.0),
        200_000,
        None,
        &[],
    );
    let pqtz_at = dat.windows(4).position(|w| w == b"PQTZ").expect("PQTZ");
    let mut old_dat = dat.clone();
    old_dat[pqtz_at + 12..pqtz_at + 20].copy_from_slice(&[0, 0, 0, 8, 0, 0, 0, 0]);
    fs::write(&dat_path, &old_dat).expect("write DAT");

    // Exported by this version: the log says so, and the DAT isn't even read.
    let log_path = usb
        .join(".dj-usb-tkit")
        .join("dj_usb_tkit_export_log.v1.json");
    let log = fs::read_to_string(&log_path).expect("export log");
    assert!(log.contains("\"appVersion\""), "{log}");
    let grid_line =
        format!("analysis file out of date: {track_path} (beat grid in the pre-0.3.7 format");
    assert!(outdated_grids(&backend, &usb).is_empty());

    // The same export as a pre-0.3.7 app logged it: no appVersion. Check
    // files finds it; the card says how many, the Event Log names the track.
    log_export_as_pre_versioning(&usb);
    let grids = outdated_grids(&backend, &usb);
    assert!(
        grids.len() == 1 && grids[0].starts_with(&grid_line),
        "{grids:?}"
    );
    let checked = preview_repair(&backend, &usb);
    assert!(
        checked
            .summary
            .symptoms
            .contains(&"1 track shows a wrong waveform or beat grid.".to_string()),
        "{:?}",
        checked.summary
    );
    // Not read by the automatic check: it reads only the databases.
    assert!(
        !diagnostics_warnings(&backend, &usb)
            .iter()
            .any(|line| line.contains("beat grid"))
    );

    // Once fixed, the old export record alone isn't enough to flag it, and
    // the repair's own check after it already reads the rewritten grid.
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let after = repair
        .data
        .expect("repair data")
        .data
        .diagnostics
        .expect("diagnostics after the repair");
    assert!(
        !after
            .summary
            .symptoms
            .iter()
            .any(|l| l.contains("waveform or beat grid")),
        "{:?}",
        after.summary
    );
    assert!(outdated_grids(&backend, &usb).is_empty());

    // No export log: nothing this app exported, nothing to update.
    fs::remove_file(&log_path).expect("remove log");
    assert!(outdated_grids(&backend, &usb).is_empty());

    // An unreadable log: every track's .DAT is checked instead.
    fs::write(&dat_path, &old_dat).expect("write DAT");
    fs::write(&log_path, "not json").expect("write log");
    let grids = outdated_grids(&backend, &usb);
    assert!(
        grids.len() == 1 && grids[0].starts_with(&grid_line),
        "{grids:?}"
    );
}

/// An ANLZ file's beat grid section (PQTZ), tag header included.
fn beat_grid_section(anlz: &[u8]) -> Option<Vec<u8>> {
    let at = anlz.windows(4).position(|w| w == b"PQTZ")?;
    let len = u32::from_be_bytes(anlz[at + 8..at + 12].try_into().expect("tag length")) as usize;
    Some(anlz[at..at + len].to_vec())
}

/// The Event Log lines of [`outdated_analysis`] that name an old beat grid.
fn outdated_grids(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    outdated_analysis(backend, usb)
        .into_iter()
        .filter(|line| line.contains("beat grid in the pre-0.3.7 format"))
        .collect()
}

/// The Event Log lines Check files writes for analysis files this app
/// wrote that are out of date.
fn outdated_analysis(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    preview_repair(backend, usb)
        .warnings
        .into_iter()
        .filter(|w| w.code == "usb.diagnostics.app-analysis")
        .map(|w| w.message)
        .collect()
}

/// The Event Log lines a diagnosis of `usb` writes.
fn diagnostics_warnings(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    diagnostics
        .data
        .expect("diagnostics data")
        .data
        .warnings
        .into_iter()
        .map(|warning| warning.message)
        .collect()
}

// ── update_app_analysis_files: MP3 seek data / add_missing_flac_seek_data ───────────────────────────────────────────────────

#[test]
fn repair_update_app_analysis_files_fills_an_empty_pvbr_once() {
    use backend::anlz::{build_anlz_dat_file, build_anlz_ext_file};

    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let track_path = parsed.tracks[0].track_file_path.clone();
    assert!(track_path.ends_with(".mp3"), "{track_path}");

    // A bundle generated by the app: PVBR present but empty.
    let dat_path = find_exported_anlz_dat(&usb);
    let waveform = flat_waveform(400, 128);
    let dat = build_anlz_dat_file(&waveform, &track_path, Some(120.0), 200_000, None, &[]);
    let ext = build_anlz_ext_file(&waveform, &track_path, Some(120.0), 200_000, None, &[]);
    fs::write(&dat_path, &dat).expect("write DAT");
    fs::write(dat_path.with_extension("EXT"), &ext).expect("write EXT");

    assert_fix_proposed(&backend, &usb, "update_app_analysis_files");
    // The stick has no FLAC, so the FLAC fix has nothing to offer.
    assert_fix_not_proposed(&backend, &usb, "add_missing_flac_seek_data");

    let mut progress = Vec::new();
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |current, _, message| progress.push((current, message.to_string())),
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    // The fix's item moves the bar on from where the fix started.
    let percent_of = |wanted: &str| {
        progress
            .iter()
            .find(|(_, message)| message == wanted)
            .map(|(percent, _)| *percent)
            .unwrap_or_else(|| panic!("no progress {wanted:?}: {progress:?}"))
    };
    let started = percent_of("USB: Applying Update Analysis Files From This App");
    let item_done = percent_of(&backend::progress::with_detail(
        "USB: Applying Update Analysis Files From This App",
        "1/1",
    ));
    assert!(
        started < item_done && item_done < 100,
        "{started} {item_done}"
    );
    // The apply reads the audio: the progress names the file being read,
    // with the count in its detail.
    let file_name = track_path.rsplit('/').next().expect("file name");
    assert!(
        progress.contains(&(
            started,
            backend::progress::with_detail(
                format!("USB: Applying Update Analysis Files From This App — {file_name}"),
                "1/1"
            )
        )),
        "{progress:#?}"
    );
    // So does the backup's copy of each database.
    assert!(
        progress.iter().any(|(percent, text)| *percent < started
            && backend::progress::split(text)
                == (
                    "USB: Backing up databases before repair — PDB",
                    Some(
                        text.rsplit(backend::progress::DETAIL_SEPARATOR)
                            .next()
                            .unwrap()
                    )
                )
            && text.ends_with(" MB")),
        "{progress:#?}"
    );
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m == "Update Analysis Files From This App: updated 1 analysis file, 0 new, 0 skipped, 0 failed"),
        "expected the seek data to be added: {:#?} {:#?}",
        data.data.applied_fixes,
        data.data.warnings
    );

    let patched = fs::read(&dat_path).expect("read DAT");
    assert_eq!(patched.len(), dat.len(), "PVBR is filled in place");
    let pvbr_at = patched
        .windows(4)
        .position(|w| w == b"PVBR")
        .expect("PVBR chunk");
    let total = u32::from_be_bytes(
        patched[pvbr_at + 16 + 1600..pvbr_at + 16 + 1604]
            .try_into()
            .unwrap(),
    );
    assert!(total > 0 && total % 1152 == 0, "PVBR total {total}");
    let mut without_pvbr = patched.clone();
    without_pvbr[pvbr_at + 16..pvbr_at + 16 + 1604].fill(0);
    assert_eq!(without_pvbr, dat, "only the PVBR payload changed");
    assert_eq!(
        fs::read(dat_path.with_extension("EXT")).expect("read EXT"),
        ext,
        "an MP3's .EXT is left alone"
    );
    // One pass is enough: nothing left to propose.
    assert_fix_not_proposed(&backend, &usb, "update_app_analysis_files");
}

// ── remove_missing_audio_references ───────────────────────────────────────

fn find_contents_audio_file(usb: &Path) -> PathBuf {
    walkdir::WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(|e| e.ok())
        .find(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .expect("expected exported audio file under Contents")
}

#[test]
fn repair_remove_missing_audio_references_deletes_dangling_track_refs() {
    // Two tracks are needed: deleting the *only* audio file on the USB would
    // empty Contents/ entirely, which the detector treats as a DB-only
    // snapshot (can't tell what's "missing" vs. never-copied) rather than
    // evidence of a dangling reference — see `any_audio_on_usb` in
    // `repair_usb_diagnostics_with_progress`. Keeping a second track's audio
    // file in place is what makes the deleted one look genuinely missing.
    let (_root, backend, usb, _target_playlist, _control_playlist) =
        setup_two_playlist_strict_parity_fixture();

    let audio_files: Vec<PathBuf> = walkdir::WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();
    assert_eq!(audio_files.len(), 2, "expected two exported audio files");
    let missing_file = &audio_files[0];

    let track_id = {
        let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
        let file_name = missing_file
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        conn.query_row(
            "SELECT content_id FROM content WHERE path LIKE ?1",
            [format!("%{file_name}")],
            |r| r.get::<_, i64>(0),
        )
        .expect("content row for the file about to go missing")
    };

    fs::remove_file(missing_file).expect("delete one referenced audio file");

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "preview failed: {preview:?}");
    let preview_data = preview.data.expect("preview data");
    assert!(
        preview_data
            .detected_issues
            .iter()
            .any(|i| i.contains("missing audio")),
        "expected missing-audio issue detected: {:#?}",
        preview_data.detected_issues
    );
    let proposal = preview_data
        .found_fixes
        .iter()
        .find(|f| f.id == "remove_missing_audio_references")
        .expect("remove_missing_audio_references should be proposed");
    let _ = proposal;

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("Remove Missing Audio References")),
        "expected the fix to be applied: {:#?}",
        data.data.applied_fixes
    );

    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let remaining_content: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM content WHERE content_id = ?1",
            [track_id],
            |r| r.get(0),
        )
        .expect("count content");
    assert_eq!(remaining_content, 0, "content row should be removed");
    let remaining_links: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM playlist_content WHERE content_id = ?1",
            [track_id],
            |r| r.get(0),
        )
        .expect("count playlist_content");
    assert_eq!(
        remaining_links, 0,
        "playlist_content link should be removed"
    );

    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let parsed = parse_pdb(&pdb_path).expect("parse pdb after repair");
    assert!(
        parsed
            .playlist_entries
            .iter()
            .all(|e| e.track_id != track_id as u32),
        "PDB playlist entry for the missing track should be removed: {:?}",
        parsed.playlist_entries
    );
}

#[test]
fn repair_relinks_a_renamed_audio_file_instead_of_removing_it() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    // The exported file was renamed and moved: its DB reference is now
    // missing and the file itself unindexed. They are the same track.
    let original = find_contents_audio_file(&usb);
    let moved_dir = usb.join("Contents").join("Renamed Folder");
    fs::create_dir_all(&moved_dir).expect("create moved dir");
    fs::rename(&original, moved_dir.join("Renamed Track.mp3")).expect("rename audio");
    let new_rel = "/Contents/Renamed Folder/Renamed Track.mp3";

    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let track_id_before = parse_pdb(&pdb_path).expect("parse pdb").tracks[0].id;
    let content_id_before: i64 = open_edb(&edb_path)
        .query_row("SELECT content_id FROM content LIMIT 1", [], |r| r.get(0))
        .expect("content row");

    let preview = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data");
    let ids: Vec<&str> = preview.found_fixes.iter().map(|f| f.id.as_str()).collect();
    assert!(ids.contains(&"relink_moved_audio"), "{ids:?}");
    assert!(!ids.contains(&"add_unindexed_audio_playlist"), "{ids:?}");
    assert!(!ids.contains(&"remove_missing_audio_references"), "{ids:?}");
    // The moved-audio pairs are in the Event Log, so the fix links to it.
    let relink = preview
        .found_fixes
        .iter()
        .find(|f| f.id == "relink_moved_audio")
        .expect("relink fix");
    assert_eq!(relink.link.as_deref(), Some("event-log"));

    // Default selection: every supported fix.
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m == "Relink Moved Audio Files: relinked 1 track"),
        "applied {:#?} failed {:#?}",
        data.data.applied_fixes,
        data.data.failed_fixes
    );
    assert!(
        data.data.failed_fixes.is_empty(),
        "{:#?}",
        data.data.failed_fixes
    );

    // Same PDB row and eDB row, new path, still in the original playlist.
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.id == track_id_before)
        .expect("track row kept");
    assert_eq!(track.track_file_path, new_rel);
    let playlist = parsed
        .playlist_tree
        .iter()
        .find(|p| p.name == playlist_name)
        .expect("original playlist");
    assert!(
        parsed
            .playlist_entries
            .iter()
            .any(|e| e.playlist_id == playlist.id && e.track_id == track_id_before),
        "track must stay in its playlist"
    );
    assert!(!parsed.playlist_tree.iter().any(|p| p.name == "Unindexed"));
    let edb_path_after: String = open_edb(&edb_path)
        .query_row(
            "SELECT path FROM content WHERE content_id = ?1",
            [content_id_before],
            |r| r.get(0),
        )
        .expect("content row kept");
    assert_eq!(edb_path_after, new_rel);

    // One pass: parity is clean and nothing is left to relink, add or remove.
    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");
    let after = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data");
    assert!(
        !after.found_fixes.iter().any(|f| matches!(
            f.id.as_str(),
            "relink_moved_audio"
                | "add_unindexed_audio_playlist"
                | "remove_missing_audio_references"
        )),
        "{:#?}",
        after.found_fixes
    );
}

#[test]
fn repair_removes_missing_and_adds_unrelated_unindexed_audio_in_one_pass() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    // The exported file is gone, and a different track (other size, tags
    // and name) sits unindexed on the USB: no pairing, so the reference is
    // removed and the new file added.
    fs::remove_file(find_contents_audio_file(&usb)).expect("delete referenced audio file");
    let stray_dir = usb
        .join("Contents")
        .join("Stray Artist")
        .join("Stray Album");
    fs::create_dir_all(&stray_dir).expect("create stray contents dir");
    copy_audio_fixture(
        &stray_dir,
        "embedded/track_embedded.mp3",
        "99 Unrelated.mp3",
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: Some("Unindexed".to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data.failed_fixes.is_empty(),
        "{:#?}",
        data.data.failed_fixes
    );
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.starts_with("Add Unindexed Audio to a Playlist: added 1 track")),
        "{:#?}",
        data.data.applied_fixes
    );
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.starts_with("Remove Missing Audio References: removed")),
        "{:#?}",
        data.data.applied_fixes
    );
    assert!(
        !data
            .data
            .applied_fixes
            .iter()
            .any(|m| m.starts_with("Relink")),
        "{:#?}",
        data.data.applied_fixes
    );

    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");

    let after = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data");
    assert!(
        !after.found_fixes.iter().any(|f| matches!(
            f.id.as_str(),
            "relink_moved_audio"
                | "add_unindexed_audio_playlist"
                | "remove_missing_audio_references"
        )),
        "{:#?}",
        after.found_fixes
    );
}

fn proposed_fix_ids(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data")
        .found_fixes
        .into_iter()
        .map(|f| f.id)
        .collect()
}

/// Puts `<stem>-1.<ext>` next to the exported file: the name export gives a
/// second file with the same name, so it must not count as indexed just
/// because it differs from an indexed one only by that suffix.
fn numbered_sibling(original: &Path) -> PathBuf {
    let stem = original.file_stem().and_then(|s| s.to_str()).expect("stem");
    let ext = original.extension().and_then(|s| s.to_str()).expect("ext");
    original.with_file_name(format!("{stem}-1.{ext}"))
}

#[test]
fn repair_deletes_unindexed_copy_of_an_indexed_audio_file() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let original = find_contents_audio_file(&usb);
    let copy = numbered_sibling(&original);
    fs::copy(&original, &copy).expect("copy exported audio");

    // Check files finds the copy, and repair deletes it rather than
    // adding the same track to the "Unindexed" playlist.
    let preview = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data");
    let fix = preview
        .found_fixes
        .iter()
        .find(|f| f.id == "remove_duplicate_audio_copies")
        .unwrap_or_else(|| panic!("{:#?}", preview.found_fixes));
    assert_eq!(fix.estimated_deletes, 1);
    assert_eq!(fix.link.as_deref(), Some("event-log"));
    assert!(
        !preview
            .found_fixes
            .iter()
            .any(|f| f.id == "add_unindexed_audio_playlist"),
        "{:#?}",
        preview.found_fixes
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data.failed_fixes.is_empty(),
        "{:#?}",
        data.data.failed_fixes
    );
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m == "Remove Duplicate Audio Copies: deleted 1 file"),
        "{:#?}",
        data.data.applied_fixes
    );
    assert!(!copy.exists(), "copy must be deleted");
    assert!(original.exists(), "indexed file must be kept");

    // One pass: parity is clean and nothing is left to fix.
    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");
    let ids = proposed_fix_ids(&backend, &usb);
    assert!(
        !ids.iter().any(|id| matches!(
            id.as_str(),
            "remove_duplicate_audio_copies" | "add_unindexed_audio_playlist"
        )),
        "{ids:?}"
    );
}

#[test]
fn repair_adds_numbered_unindexed_audio_that_is_not_a_copy() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let original = find_contents_audio_file(&usb);
    let sibling = numbered_sibling(&original);
    fs::copy(fixture_audio_path("embedded/track_embedded.mp3"), &sibling)
        .expect("copy other audio");

    // Check files finds the file and offers a fix for it.
    let ids = proposed_fix_ids(&backend, &usb);
    assert!(
        ids.iter().any(|id| id == "add_unindexed_audio_playlist"),
        "{ids:?}"
    );
    assert!(
        !ids.iter().any(|id| id == "remove_duplicate_audio_copies"),
        "{ids:?}"
    );

    assert_one_repair_pass_clears_parity(&backend, &usb);
    assert!(
        sibling.exists(),
        "a file that is not a copy is never deleted"
    );
}

#[test]
fn strict_repair_and_unindexed_audio_fix_clear_parity_in_one_pass() {
    // Both fixes write both databases: each must build on what the other
    // wrote (staged copies), and the run writes both back once.
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let original = find_contents_audio_file(&usb);
    fs::copy(
        fixture_audio_path("embedded/track_embedded.mp3"),
        numbered_sibling(&original),
    )
    .expect("copy other audio");
    drop_edb_membership(&usb, &playlist_name);
    let ids = proposed_fix_ids(&backend, &usb);
    for id in [
        "upgrade_export_data_to_strict_parity",
        "add_unindexed_audio_playlist",
    ] {
        assert!(ids.iter().any(|p| p == id), "{id} not proposed: {ids:?}");
    }

    assert_one_repair_pass_clears_parity(&backend, &usb);
    assert_eq!(edb_playlist_member_count(&usb, &playlist_name), 1);
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    assert_eq!(parsed.tracks.len(), 2, "the unindexed file joined the PDB");
}

/// What Check files still finds: checks that are not Pass, as
/// "label: detail", then the health card's lines.
fn failing_parity_checks(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    let checked = backend.check_usb_files_with_progress(
        backend::models::CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(checked.ok, "check files failed: {checked:?}");
    let data = checked.data.expect("check files data");
    all_checks(&data)
        .into_iter()
        .filter(|c| !matches!(c.status, DiagStatus::Pass))
        .map(|c| format!("{}: {}", c.label, c.detail))
        .chain(data.summary.symptoms.iter().cloned())
        .chain(data.summary.attention.iter().cloned())
        .collect()
}

/// Runs every default fix once and asserts the parity report is clean
/// afterwards: what the report flags, one repair pass resolves.
fn assert_one_repair_pass_clears_parity(backend: &BackendCommands, usb: &Path) {
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: Some("Unindexed".to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data.failed_fixes.is_empty(),
        "{:#?}",
        data.data.failed_fixes
    );
    let failing = failing_parity_checks(backend, usb);
    assert!(
        failing.is_empty(),
        "parity still flags after one pass: {failing:#?}\napplied: {:#?}",
        data.data.applied_fixes
    );
}

#[test]
fn repair_removes_missing_track_from_both_databases_in_one_pass() {
    // Two tracks so Contents/ still holds audio once one file is deleted
    // (an empty Contents/ is a databases-only snapshot, see below).
    let (_root, backend, usb, _target_playlist, _control_playlist) =
        setup_two_playlist_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let gone = find_contents_audio_file(&usb);
    let gone_rel = format!(
        "/{}",
        gone.strip_prefix(&usb)
            .expect("under usb")
            .to_string_lossy()
            .replace('\\', "/")
    );
    fs::remove_file(&gone).expect("delete referenced audio file");
    assert!(!failing_parity_checks(&backend, &usb).is_empty());

    assert_one_repair_pass_clears_parity(&backend, &usb);
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    assert!(
        !parsed
            .tracks
            .iter()
            .any(|t| t.track_file_path.eq_ignore_ascii_case(&gone_rel)),
        "the PDB track row must go too, or parity keeps listing the file"
    );
    assert_eq!(parsed.tracks.len(), 1, "the other track is kept");
}

#[test]
fn repair_removes_edb_only_content_row_for_missing_file() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&edb_path);
    conn.execute(
        "INSERT INTO content (content_id, path, title) VALUES (987654, '/Contents/Gone Artist/Gone.mp3', 'Gone')",
        [],
    )
    .expect("insert eDB-only content row");
    drop(conn);
    let failing = failing_parity_checks(&backend, &usb);
    assert!(
        failing
            .iter()
            .any(|c| c.contains("its audio file is missing")),
        "{failing:#?}"
    );
    assert!(
        proposed_fix_ids(&backend, &usb)
            .iter()
            .any(|id| id == "remove_missing_audio_references")
    );

    assert_one_repair_pass_clears_parity(&backend, &usb);
    let remaining: i64 = open_edb(&edb_path)
        .query_row(
            "SELECT COUNT(*) FROM content WHERE content_id = 987654",
            [],
            |r| r.get(0),
        )
        .expect("count content");
    assert_eq!(remaining, 0);
}

#[test]
fn repair_removes_an_edb_track_in_no_playlist_and_keeps_its_file() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    // A second eDB row at a copy of the playlist's audio file, in no
    // playlist: the PDB, and so the players that read it, never lists it.
    let conn = open_edb(&edb_path);
    let (content_id, path): (i64, String) = conn
        .query_row(
            "SELECT c.content_id, c.path FROM content c JOIN playlist_content pc \
             USING(content_id) JOIN playlist p USING(playlist_id) WHERE p.name = ?1",
            [&playlist_name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("playlist track");
    let source = usb.join(path.trim_start_matches('/'));
    let extension = source.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
    let orphan_path = format!("/Contents/Orphan Artist/Orphan.{extension}");
    let orphan_file = usb.join(orphan_path.trim_start_matches('/'));
    fs::create_dir_all(orphan_file.parent().expect("parent")).expect("create dir");
    fs::copy(&source, &orphan_file).expect("copy audio");
    let orphan_id = content_id + 100;
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE copy AS SELECT * FROM content WHERE content_id = {content_id};
         UPDATE copy SET content_id = {orphan_id}, path = '{orphan_path}',
             fileName = 'Orphan.{extension}', title = 'Orphan',
             analysisDataFilePath = NULL;
         INSERT INTO content SELECT * FROM copy;"
    ))
    .expect("add eDB-only track");
    drop(conn);

    assert_fix_proposed(&backend, &usb, "remove_stray_tracks");
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("Remove Tracks In No Playlist")
                && m.contains("0 PDB rows and 1 eDB row")),
        "expected the eDB-only row to be removed: {:#?}",
        data.data.applied_fixes
    );
    let rows: i64 = open_edb(&edb_path)
        .query_row(
            "SELECT COUNT(*) FROM content WHERE content_id = ?1",
            [orphan_id],
            |r| r.get(0),
        )
        .expect("count content");
    assert_eq!(rows, 0, "the row is gone");
    let playlist_rows: i64 = open_edb(&edb_path)
        .query_row(
            "SELECT COUNT(*) FROM content WHERE content_id = ?1",
            [content_id],
            |r| r.get(0),
        )
        .expect("count content");
    assert_eq!(playlist_rows, 1, "the playlist's track stays");
    assert!(orphan_file.is_file(), "its audio file stays on the USB");
}

#[test]
fn repair_keeps_tracks_in_edb_history_when_their_file_is_missing() {
    let (_root, backend, usb, _target_playlist, _control_playlist) =
        setup_two_playlist_strict_parity_fixture();
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let gone = find_contents_audio_file(&usb);
    let gone_name = gone
        .file_name()
        .and_then(|n| n.to_str())
        .expect("file name")
        .to_string();
    let conn = open_edb(&edb_path);
    let content_id: i64 = conn
        .query_row(
            "SELECT content_id FROM content WHERE path LIKE '%' || ?1",
            [&gone_name],
            |r| r.get(0),
        )
        .expect("content row of the file");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS history_content(history_id integer, content_id integer, sequenceNo integer);",
    )
    .expect("history_content table");
    conn.execute(
        "INSERT INTO history_content (history_id, content_id, sequenceNo) VALUES (1, ?1, 1)",
        [content_id],
    )
    .expect("history row");
    drop(conn);
    fs::remove_file(&gone).expect("delete referenced audio file");

    let preview = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data");
    assert!(
        !preview
            .found_fixes
            .iter()
            .any(|f| f.id == "remove_missing_audio_references"),
        "{:#?}",
        preview.found_fixes
    );
    assert!(
        preview
            .unsupported_items
            .iter()
            .any(|u| u.issue.contains("in a history playlist")),
        "{:#?}",
        preview.unsupported_items
    );
}

#[test]
fn audio_written_twice_by_rekordbox_counts_both_copies_as_indexed() {
    // rekordbox can leave a track as two files, "Track.mp3" and
    // "Track-1.mp3", with the PDB row naming one and the eDB row the other.
    // Both copies are indexed: no unindexed, duplicate or missing finding.
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let original = find_contents_audio_file(&usb);
    let copy = numbered_sibling(&original);
    fs::copy(&original, &copy).expect("copy exported audio");
    let copy_rel = format!(
        "/{}",
        copy.strip_prefix(&usb)
            .expect("under usb")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    conn.execute("UPDATE content SET path = ?1", [&copy_rel])
        .expect("point eDB at the copy");
    drop(conn);

    let ids = proposed_fix_ids(&backend, &usb);
    assert!(
        !ids.iter().any(|id| matches!(
            id.as_str(),
            "add_unindexed_audio_playlist"
                | "remove_duplicate_audio_copies"
                | "remove_missing_audio_references"
                | "relink_moved_audio"
        )),
        "{ids:?}"
    );
}

#[test]
fn repair_resolves_a_rating_or_colour_only_mismatch_in_one_pass() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    conn.execute("UPDATE content SET rating = 3, color_id = 5", [])
        .expect("set eDB rating and colour");
    drop(conn);
    let failing = failing_parity_checks(&backend, &usb);
    assert!(
        failing
            .iter()
            .any(|c| c.starts_with("Rating and colour parity")),
        "{failing:#?}"
    );
    assert!(
        proposed_fix_ids(&backend, &usb)
            .iter()
            .any(|id| id == "upgrade_export_data_to_strict_parity")
    );

    assert_one_repair_pass_clears_parity(&backend, &usb);
}

#[test]
fn repair_resolves_an_artwork_only_mismatch_in_one_pass() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture_with_artwork();
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let artwork_fk = edb_artwork_fk_column(&conn);
    let (content_id, _image_id, _path) = first_playlist_edb_artwork(&usb, &playlist_name);
    conn.execute(
        &format!("UPDATE content SET {artwork_fk} = NULL WHERE content_id = ?1"),
        [content_id],
    )
    .expect("drop eDB artwork link");
    drop(conn);
    let failing = failing_parity_checks(&backend, &usb);
    assert!(
        failing
            .iter()
            .any(|c| c.starts_with("Artwork presence parity")),
        "{failing:#?}"
    );
    assert!(
        proposed_fix_ids(&backend, &usb)
            .iter()
            .any(|id| id == "upgrade_export_data_to_strict_parity")
    );

    assert_one_repair_pass_clears_parity(&backend, &usb);
}

/// The `PPTH` track path of an ANLZ file, if any.
fn anlz_ppth(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    let mut pos = u32::from_be_bytes(data.get(4..8)?.try_into().ok()?) as usize;
    while pos + 12 <= data.len() {
        let header_len = u32::from_be_bytes(data[pos + 4..pos + 8].try_into().ok()?) as usize;
        let total_len = u32::from_be_bytes(data[pos + 8..pos + 12].try_into().ok()?) as usize;
        if total_len == 0 || pos + total_len > data.len() {
            return None;
        }
        if &data[pos..pos + 4] == b"PPTH" {
            let units = data[pos + header_len..pos + total_len]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .take_while(|u| *u != 0)
                .collect::<Vec<_>>();
            return String::from_utf16(&units).ok();
        }
        pos += total_len;
    }
    None
}

/// Rewrite an ANLZ file without its `PPTH` chunk, as old exports left it.
fn strip_anlz_ppth(path: &Path) {
    let data = fs::read(path).expect("read anlz");
    let header = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
    let mut out = data[..header].to_vec();
    let mut pos = header;
    while pos + 12 <= data.len() {
        let total_len = u32::from_be_bytes(data[pos + 8..pos + 12].try_into().unwrap()) as usize;
        if &data[pos..pos + 4] != b"PPTH" {
            out.extend_from_slice(&data[pos..pos + total_len]);
        }
        pos += total_len;
    }
    let len = out.len() as u32;
    out[8..12].copy_from_slice(&len.to_be_bytes());
    fs::write(path, out).expect("write anlz");
}

/// Replace every occurrence of `from` with the equally long `to` in a file.
fn replace_bytes_in_file(path: &Path, from: &str, to: &str) {
    assert_eq!(from.len(), to.len());
    let mut data = fs::read(path).expect("read");
    let mut replaced = 0;
    let mut i = 0;
    while i + from.len() <= data.len() {
        if &data[i..i + from.len()] == from.as_bytes() {
            data[i..i + from.len()].copy_from_slice(to.as_bytes());
            replaced += 1;
            i += from.len();
        } else {
            i += 1;
        }
    }
    assert!(replaced > 0, "{from} not found in {}", path.display());
    fs::write(path, data).expect("write");
}

/// Write a real ANLZ bundle (`.DAT`, `.EXT`, `.2EX`) at `dat` in place of the
/// fixture's placeholder files: 120 BPM, 180 s, as `seed_tracks_as_analyzed`
/// seeds. An empty `track_path` writes no `PPTH`, like the local cache.
fn write_real_bundle(dat: &Path, track_path: &str) {
    use backend::anlz::{
        WaveformData, build_anlz_2ex_file, build_anlz_dat_file, build_anlz_ext_file,
    };
    let band = vec![40u8; 400];
    let waveform = WaveformData {
        peaks: vec![80; 400],
        bands: vec![3; 400],
        low_energy: band.clone(),
        mid_energy: band.clone(),
        high_energy: band.clone(),
        low_energy_full: band.clone(),
        mid_energy_full: band.clone(),
        high_energy_full: band,
        peak_level: 1.0,
        three_band: backend::anlz::ThreeBandLevels::default(),
    };
    fs::create_dir_all(dat.parent().expect("parent")).expect("create bundle dir");
    let dat_bytes = build_anlz_dat_file(&waveform, track_path, Some(120.0), 180_000, None, &[]);
    let ext_bytes = build_anlz_ext_file(&waveform, track_path, Some(120.0), 180_000, None, &[]);
    fs::write(dat, dat_bytes).expect("write DAT");
    fs::write(dat.with_extension("EXT"), ext_bytes).expect("write EXT");
    fs::write(
        dat.with_extension("2EX"),
        build_anlz_2ex_file(&waveform, track_path, 180_000),
    )
    .expect("write 2EX");
}

/// The fixture's exported tracks, with real bundles naming their track.
fn use_real_usb_bundles(usb: &Path) -> Vec<backend::pdb::reader::PdbTrackRow> {
    let tracks = parse_pdb(&vendor_db_dir(usb).join("export.pdb"))
        .expect("parse pdb")
        .tracks;
    for track in &tracks {
        write_real_bundle(
            &usb.join(track.anlz_path.trim_start_matches('/')),
            &track.track_file_path,
        );
    }
    tracks
}

#[test]
fn repair_gives_tracks_sharing_an_analysis_file_their_own_in_one_pass() {
    let (root, backend, usb, _target, _control) = setup_two_playlist_strict_parity_fixture();
    // Each library track has a memory cue at 5 s: a track given a bundle of
    // its own gets its library cues there.
    let library = rusqlite::Connection::open(root.path().join("data").join("backend.db"))
        .expect("open library");
    library
        .execute(
            "INSERT INTO track_cues (id, track_id, position_ms, is_memory, created_at, updated_at) \
             SELECT 'cue-' || id, id, 5000, 1, 'now', 'now' FROM tracks",
            [],
        )
        .expect("seed cues");
    drop(library);
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let tracks = use_real_usb_bundles(&usb);
    assert_eq!(tracks.len(), 2);
    let (a, b) = (&tracks[0], &tracks[1]);
    // Track B's rows point at track A's bundle, which has no PPTH: what an
    // old export left when two paths hashed to the same folder.
    replace_bytes_in_file(&pdb_path, &b.anlz_path, &a.anlz_path);
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    conn.execute(
        "UPDATE content SET analysisDataFilePath = ?1 WHERE analysisDataFilePath = ?2",
        [&a.anlz_path, &b.anlz_path],
    )
    .expect("point eDB at the shared bundle");
    drop(conn);
    let a_dat = usb.join(a.anlz_path.trim_start_matches('/'));
    for file in [
        a_dat.clone(),
        a_dat.with_extension("EXT"),
        a_dat.with_extension("2EX"),
    ] {
        strip_anlz_ppth(&file);
    }

    let ids = proposed_fix_ids(&backend, &usb);
    assert!(
        ids.iter().any(|id| id == "update_app_analysis_files"),
        "{ids:?}"
    );
    assert!(
        !ids.iter().any(|id| id == "fix_bpm_key_mismatch"),
        "{ids:?}"
    );

    assert_one_repair_pass_clears_parity(&backend, &usb);
    let ids = proposed_fix_ids(&backend, &usb);
    assert!(ids.is_empty(), "{ids:?}");
    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    assert_ne!(parsed.tracks[0].anlz_path, parsed.tracks[1].anlz_path);
    let separated = parsed
        .tracks
        .iter()
        .filter(|track| track.anlz_path != a.anlz_path)
        .collect::<Vec<_>>();
    assert!(!separated.is_empty());
    for track in separated {
        let dat = fs::read(usb.join(track.anlz_path.trim_start_matches('/'))).expect("read DAT");
        let cues = backend::anlz::read_cues_from_anlz(&dat);
        assert!(
            cues.iter().any(|cue| cue.position_ms == 5000),
            "{}: {cues:?}",
            track.track_file_path
        );
    }
    for track in &parsed.tracks {
        let dat = usb.join(track.anlz_path.trim_start_matches('/'));
        for file in [dat.clone(), dat.with_extension("EXT")] {
            assert_eq!(
                anlz_ppth(&file).as_deref(),
                Some(track.track_file_path.as_str()),
                "{}",
                file.display()
            );
        }
    }
}

#[test]
fn repair_names_the_track_in_an_analysis_file_without_ppth() {
    let (_root, backend, usb, _playlist) = setup_clean_strict_parity_fixture();
    let track = use_real_usb_bundles(&usb).remove(0);
    let dat = usb.join(track.anlz_path.trim_start_matches('/'));
    strip_anlz_ppth(&dat);
    let ids = proposed_fix_ids(&backend, &usb);
    assert!(
        ids.iter().any(|id| id == "update_app_analysis_files"),
        "{ids:?}"
    );

    assert_one_repair_pass_clears_parity(&backend, &usb);
    assert_eq!(
        anlz_ppth(&dat).as_deref(),
        Some(track.track_file_path.as_str())
    );
    let ids = proposed_fix_ids(&backend, &usb);
    assert!(ids.is_empty(), "{ids:?}");
}

#[test]
fn export_never_overwrites_another_tracks_analysis_file() {
    let (root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let track = parse_pdb(&pdb_path).expect("parse pdb").tracks.remove(0);
    let dat = usb.join(track.anlz_path.trim_start_matches('/'));
    // What export copies from: a real bundle, without PPTH as the app's
    // analysis cache keeps it.
    write_real_bundle(
        &root
            .path()
            .join("data")
            .join("analysis")
            .join("waveforms")
            .join("waveform-0.DAT"),
        "",
    );
    // Another track whose path hashes to the same folder owns ANLZ0000.
    write_real_bundle(&dat, "/Contents/Someone Else/Other Album/Other Track.mp3");
    let foreign = fs::read(&dat).expect("read foreign dat");

    let playlist_id = backend
        .list_playlists()
        .data
        .expect("playlists")
        .playlists
        .into_iter()
        .find(|p| p.name == playlist_name)
        .expect("playlist")
        .id;
    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: true,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");

    assert_eq!(
        fs::read(&dat).expect("read"),
        foreign,
        "the other track's file is kept"
    );
    let track = parse_pdb(&pdb_path).expect("parse pdb").tracks.remove(0);
    assert!(
        track.anlz_path.ends_with("/ANLZ0001.DAT"),
        "{}",
        track.anlz_path
    );
    let own = usb.join(track.anlz_path.trim_start_matches('/'));
    assert_eq!(own.parent(), dat.parent(), "same hash folder");
    // The exported bundle names its track in every file.
    for file in [
        own.clone(),
        own.with_extension("EXT"),
        own.with_extension("2EX"),
    ] {
        assert_eq!(
            anlz_ppth(&file).as_deref(),
            Some(track.track_file_path.as_str()),
            "{}",
            file.display()
        );
    }
}

#[test]
fn repair_lists_mp3_whose_seek_data_cant_be_built_once_the_apply_skipped_it() {
    let (_root, backend, usb, _playlist) = setup_clean_strict_parity_fixture();
    use_real_usb_bundles(&usb);
    // A large zero-filled region in the middle of the audio: the seek index
    // can't be built, so the fix skips the file.
    let audio = find_contents_audio_file(&usb);
    let bytes = fs::read(&audio).expect("read audio");
    let middle = bytes.len() / 2;
    let corrupted = [&bytes[..middle], &vec![0u8; 128 * 1024], &bytes[middle..]].concat();
    fs::write(&audio, corrupted).expect("corrupt audio");
    let usb_root = Some(usb.to_string_lossy().to_string());
    let check = || {
        backend
            .check_usb_files_with_progress(
                backend::models::CheckUsbFilesRequest {
                    usb_root: usb_root.clone(),
                },
                |_, _, _| {},
            )
            .data
            .expect("check files data")
    };
    let seek_fix_proposed = |data: &backend::models::RunUsbDiagnosticsData| {
        data.found_fixes
            .iter()
            .any(|f| f.id == "update_app_analysis_files")
    };

    // The preview reads no audio: every bundle without seek data is offered.
    let preview = check();
    assert!(seek_fix_proposed(&preview), "{:#?}", preview.found_fixes);

    // The apply's full read finds the damage and skips the file.
    let applied = backend
        .repair_usb_diagnostics_with_progress(
            RepairUsbDiagnosticsRequest {
                usb_root: usb_root.clone(),
                unindexed_playlist_name: None,
                db_only: false,
            },
            |_, _, _| {},
        )
        .data
        .expect("apply data");
    assert!(
        applied
            .data
            .applied_fixes
            .iter()
            .any(|fix| fix == "Update Analysis Files From This App: updated 0 analysis files, 0 new, 1 skipped, 0 failed"),
        "{:#?}",
        applied.data.applied_fixes
    );
    assert!(
        applied
            .data
            .warnings
            .iter()
            .any(|warning| warning.code == "usb.repair.seek-data.skipped")
    );

    // Remembered: the next preview lists it instead of offering the fix again.
    let preview = check();
    assert!(!seek_fix_proposed(&preview), "{:#?}", preview.found_fixes);
    assert!(
        preview.unsupported_items.iter().any(|u| u
            .issue
            .contains("without seek data that can't be added")
            && u.link.as_deref() == Some("event-log")),
        "{:#?}",
        preview.unsupported_items
    );
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.message.contains("zero-filled region")),
        "the Event Log names the file and why"
    );

    // A replaced file is tried again.
    fs::write(&audio, &bytes).expect("restore audio");
    let preview = check();
    assert!(seek_fix_proposed(&preview), "{:#?}", preview.found_fixes);
}

// ── Remaining repair_usb_diagnostics_with_progress orchestrator branches ──

#[test]
fn repair_detects_unindexed_audio_under_contents() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    let stray_dir = usb
        .join("Contents")
        .join("Stray Artist")
        .join("Stray Album");
    fs::create_dir_all(&stray_dir).expect("create stray contents dir");
    copy_audio_fixture(
        &stray_dir,
        "noart/track_no_art.mp3",
        "99 Unindexed Stray.mp3",
    );

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "preview failed: {preview:?}");
    let data = preview.data.expect("preview data");

    assert!(
        data.detected_issues
            .iter()
            .any(|i| i.contains("missing from the canonical-path indexed set")),
        "expected unindexed-audio issue detected: {:#?}",
        data.detected_issues
    );
    assert!(
        data.found_fixes.iter().any(|f| {
            f.id == "add_unindexed_audio_playlist"
                && f.description.contains(
                    "in no playlist (e.g. after restoring the databases from a backup): 1.",
                )
                && f.link.as_deref() == Some("event-log")
        }),
        "expected the unindexed-audio playlist fix: {:#?}",
        data.found_fixes
    );
    assert!(
        data.summary
            .symptoms
            .contains(&"1 audio file on the USB doesn't show up on players.".to_string()),
        "{:?}",
        data.summary
    );

    // Repair USB asks for the playlist's name first, starting from
    // "Unindexed", and writes nothing until it has one.
    let pdb_before = fs::read(vendor_db_dir(&usb).join("export.pdb")).expect("read pdb");
    let asked = backend
        .repair_usb_diagnostics_with_progress(
            RepairUsbDiagnosticsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                unindexed_playlist_name: None,
                db_only: false,
            },
            |_, _, _| {},
        )
        .data
        .expect("repair data")
        .data;
    let needed = asked.name_needed.clone().expect("asks for a name");
    assert_eq!(
        (needed.count, needed.default_name.as_str()),
        (1, "Unindexed")
    );
    assert!(asked.applied_fixes.is_empty(), "{asked:?}");
    assert_eq!(
        fs::read(vendor_db_dir(&usb).join("export.pdb")).expect("read pdb"),
        pdb_before
    );
}

#[test]
fn repair_adds_unindexed_audio_to_usb_playlist_in_one_pass() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    let stray_dir = usb
        .join("Contents")
        .join("Stray Artist")
        .join("Stray Album");
    fs::create_dir_all(&stray_dir).expect("create stray contents dir");
    copy_audio_fixture(
        &stray_dir,
        "noart/track_no_art.mp3",
        "99 Unindexed Stray.mp3",
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: Some("Unindexed".to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("added 1 track")
                && m.contains("\"Unindexed\"")
                && m.contains("1 analysed from the audio")),
        "expected the fix to report the added track: applied {:#?} failed {:#?}",
        data.data.applied_fixes,
        data.data.failed_fixes
    );
    assert!(
        data.data.failed_fixes.is_empty(),
        "{:#?}",
        data.data.failed_fixes
    );
    // Added through the export's own path, so the export log lists it as
    // this app's, like an exported track.
    let log = fs::read_to_string(
        usb.join(".dj-usb-tkit")
            .join("dj_usb_tkit_export_log.v1.json"),
    )
    .expect("export log");
    assert!(
        log.contains("path:/contents/stray artist/stray album/99 unindexed stray.mp3"),
        "{log}"
    );

    // Both databases now carry the playlist with the stray file; the
    // existing playlist is untouched.
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let edb_paths: Vec<String> = conn
        .prepare(
            "SELECT c.path FROM playlist p
             JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
             JOIN content c ON c.content_id = pc.content_id
             WHERE p.name = 'Unindexed'",
        )
        .expect("prepare")
        .query_map([], |r| r.get::<_, String>(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(
        edb_paths,
        vec!["/Contents/Stray Artist/Stray Album/99 Unindexed Stray.mp3".to_string()]
    );
    // rekordbox never leaves `dateCreated` empty: the track gets the day it
    // joined the USB, the date the PDB's date-added slot holds too.
    let (date_created, date_added): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT dateCreated, dateAdded FROM content WHERE path LIKE '%/99 Unindexed Stray.mp3'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("content row");
    assert!(date_created.is_some(), "dateCreated left NULL");
    assert_eq!(date_created, date_added);
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let pdb_date = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path.ends_with("/99 Unindexed Stray.mp3"))
        .and_then(|t| t.date_added.clone());
    assert_eq!(pdb_date, date_created, "both databases hold the same day");
    let names: Vec<&str> = parsed
        .playlist_tree
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert!(names.contains(&"Unindexed"), "PDB playlists: {names:?}");
    assert!(
        names.contains(&playlist_name.as_str()),
        "PDB playlists: {names:?}"
    );
    assert!(
        parsed
            .tracks
            .iter()
            .any(|t| t.track_file_path.ends_with("/99 Unindexed Stray.mp3")),
        "stray file should have a PDB track row"
    );

    // The file had no analysis bundle on the USB; one is generated, so the
    // track is complete and parity is clean after this one pass.
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path.ends_with("/99 Unindexed Stray.mp3"))
        .expect("track row");
    assert!(
        usb.join(track.anlz_path.trim_start_matches('/')).is_file(),
        "analysis bundle written: {}",
        track.anlz_path
    );
    let failing = failing_parity_checks(&backend, &usb);
    assert!(failing.is_empty(), "{failing:#?}");

    // One pass is enough: a fresh preview no longer sees unindexed audio.
    let after = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("preview data");
    assert!(
        !after
            .found_fixes
            .iter()
            .any(|f| f.id == "add_unindexed_audio_playlist"),
        "unindexed audio still reported: {:#?}",
        after.detected_issues
    );
}

#[test]
fn repair_adds_unindexed_audio_to_the_playlist_name_typed_for_it() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let stray_dir = usb.join("Contents/Stray Artist/Stray Album");
    fs::create_dir_all(&stray_dir).expect("create stray contents dir");
    copy_audio_fixture(
        &stray_dir,
        "noart/track_no_art.mp3",
        "99 Unindexed Stray.mp3",
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: Some("Found On Stick".to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("added 1 track") && m.contains("\"Found On Stick\"")),
        "applied {:#?} failed {:#?}",
        data.data.applied_fixes,
        data.data.failed_fixes
    );

    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let edb_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM playlist p
             JOIN playlist_content pc ON pc.playlist_id = p.playlist_id
             WHERE p.name = 'Found On Stick'",
            [],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(edb_count, 1);
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let names: Vec<&str> = parsed
        .playlist_tree
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert!(
        names.contains(&"Found On Stick"),
        "PDB playlists: {names:?}"
    );
    assert!(!names.contains(&"Unindexed"), "PDB playlists: {names:?}");
}

#[test]
fn repair_unindexed_audio_playlist_reuses_the_files_analysis_bundle() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    // Simulate an exported track whose DB rows were lost: an audio file
    // under a new path, with an analysis bundle (126.50 BPM grid) where
    // export puts the bundle for that path.
    let rel = "/Contents/Lost Artist/Lost Album/01 Lost Track.mp3";
    let lost_dir = usb.join("Contents/Lost Artist/Lost Album");
    fs::create_dir_all(&lost_dir).expect("create lost dir");
    copy_audio_fixture(&lost_dir, "noart/track_no_art.mp3", "01 Lost Track.mp3");
    let backend::anlz::AnlzBundlePaths {
        dat_path: dat,
        ext_path: ext,
        twoex_path: twoex,
    } = backend::service::anlz_bundles::canonical_analysis_bundle_paths(&usb, rel);
    fs::create_dir_all(dat.parent().unwrap()).expect("create anlz dir");
    backend::anlz::write_generated_anlz_bundle(
        &backend::anlz::WaveformData::empty(),
        &backend::anlz::AnlzBundlePaths {
            dat_path: dat.clone(),
            ext_path: ext,
            twoex_path: twoex,
        },
        rel,
        Some(126.5),
        180_000,
        Some(250),
        &[],
    )
    .expect("write analysis bundle");
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: Some("Unindexed".to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("added 1 track") && !m.contains("without analysis")),
        "applied {:#?} failed {:#?}",
        data.data.applied_fixes,
        data.data.failed_fixes
    );

    let parsed = parse_pdb(&pdb_path).expect("parse pdb");
    let added = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == rel)
        .expect("lost track indexed in PDB");
    let expected_anlz = format!("/{}", dat.strip_prefix(&usb).unwrap().to_string_lossy());
    assert_eq!(added.anlz_path, expected_anlz);
    assert_eq!(added.tempo_x100, 12650);
}

#[test]
fn repair_reports_missing_audio_scan_skipped_when_contents_absent() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    fs::remove_dir_all(usb.join("Contents")).expect("remove Contents directory");

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(preview.ok, "preview failed: {preview:?}");
    let data = preview.data.expect("preview data");
    assert!(
        data.warnings.iter().any(|w| w
            .message
            .contains("missing-audio scan skipped: Contents directory is absent or empty")),
        "expected the DB-only-snapshot warning: {:#?}",
        data.warnings
    );
}

#[test]
fn repair_reports_parity_preview_unavailable_when_edb_unreadable() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();

    // Truncate the eDB to a few garbage bytes so it can't be opened as SQLite
    // at all — the parity report must fail gracefully with a warning rather
    // than aborting the whole repair preview.
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    fs::write(&edb_path, b"not a sqlite database").expect("corrupt eDB");

    let preview = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(
        preview.ok,
        "repair preview must still succeed (graceful degradation): {preview:?}"
    );
    let data = preview.data.expect("preview data");
    assert!(
        data.warnings.iter().any(|w| w.code == "edb.open.failed"),
        "expected an eDB-unreadable warning: {:#?}",
        data.warnings
    );
}

#[test]
fn repair_apply_reports_failure_when_pdb_is_read_only() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    read_write_pdb(&pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 0).expect("tt=0 data page");
        bytes[page * page_size + 0x1b] = 0x10; // invalid flags
    });
    assert_fix_proposed(&backend, &usb, PDB_DAMAGED_PAGE_HEADERS_FIX_ID);

    let mut perms = fs::metadata(&pdb_path).expect("pdb metadata").permissions();
    perms.set_readonly(true);
    fs::set_permissions(&pdb_path, perms).expect("make pdb read-only");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );

    // Restore write permission before any assertion can early-return, so the
    // TempDir's own cleanup never trips over a read-only file.
    let mut perms = fs::metadata(&pdb_path).expect("pdb metadata").permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&pdb_path, perms).expect("restore pdb write permission");

    assert!(
        repair.ok,
        "repair call itself should still return ok: {repair:?}"
    );
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .failed_fixes
            .iter()
            .any(|m| m.contains("Repair Damaged PDB Page Headers")),
        "expected the write failure to be reported in failed_fixes: {:#?}",
        data.data.failed_fixes
    );
}

// ── apply_strict_parity_upgrade edge cases ────────────────────────────────

#[test]
fn strict_repair_picks_up_pdb_only_playlist_with_no_edb_counterpart() {
    let (_root, backend, usb, target_playlist, control_playlist) =
        setup_two_playlist_strict_parity_fixture();

    // Delete the eDB-side playlist row (and its membership) for the control
    // playlist, leaving only the PDB playlist_tree/playlist_entries rows —
    // the `(None, Some(pdb))` arm in apply_strict_parity_upgrade's playlist
    // identity match.
    {
        let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
        let playlist_id: i64 = conn
            .query_row(
                "SELECT playlist_id FROM playlist WHERE name = ?1",
                [&control_playlist],
                |r| r.get(0),
            )
            .expect("control playlist id");
        conn.execute(
            "DELETE FROM playlist_content WHERE playlist_id = ?1",
            [playlist_id],
        )
        .expect("delete control playlist_content");
        conn.execute("DELETE FROM playlist WHERE playlist_id = ?1", [playlist_id])
            .expect("delete control playlist row");
    }

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .applied_fixes
            .iter()
            .any(|m| m.contains("Upgrade Export Data To Strict Parity")),
        "expected strict parity upgrade to apply: {:#?}",
        data.data.applied_fixes
    );

    // The PDB-only playlist must have been written back into eDB.
    let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let restored: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM playlist WHERE name = ?1",
            [&control_playlist],
            |r| r.get(0),
        )
        .expect("count restored control playlist");
    assert_eq!(
        restored, 1,
        "PDB-only playlist should be propagated back into eDB"
    );

    let _ = target_playlist;
}

#[test]
fn strict_repair_skips_orphaned_playlist_tree_entry_without_erroring() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");

    // Change the exported track's own id in its PDB row, leaving the
    // playlist_entries row (which still references the old id) dangling —
    // `pdb_track_by_id.get(&entry.track_id)` must not find it and the entry
    // must be skipped rather than panicking.
    read_write_pdb(&pdb_path, |bytes, page_size| {
        let page = find_pdb_data_page(bytes, page_size, 0).expect("tt=0 data page");
        let id_off = page * page_size + 0x28 + 72; // heap_start + TOMBSTONE_ID_TABLES[tt=0] offset
        let old_id = u32::from_le_bytes(bytes[id_off..id_off + 4].try_into().unwrap());
        let new_id = old_id + 1000;
        bytes[id_off..id_off + 4].copy_from_slice(&new_id.to_le_bytes());
    });

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(
        repair.ok,
        "repair must complete without erroring on a dangling playlist_tree entry: {repair:?}"
    );
    let data = repair.data.expect("repair data");
    assert!(
        data.data.failed_fixes.is_empty(),
        "orphaned entry must be skipped, not reported as a failure: {:#?}",
        data.data.failed_fixes
    );
}

#[test]
fn strict_repair_reports_failure_when_pdb_rewrite_cannot_be_written() {
    let (_root, backend, usb, playlist_name) = setup_clean_strict_parity_fixture();

    // Force a genuine strict-parity discrepancy so the upgrade actually has
    // a playlist to rewrite (a byte-clean export has nothing to do).
    {
        let conn = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
        let playlist_id: i64 = conn
            .query_row(
                "SELECT playlist_id FROM playlist WHERE name = ?1",
                [&playlist_name],
                |r| r.get(0),
            )
            .expect("playlist id");
        let content_id: i64 = conn
            .query_row(
                "SELECT content_id FROM playlist_content WHERE playlist_id = ?1 LIMIT 1",
                [playlist_id],
                |r| r.get(0),
            )
            .expect("content id");
        conn.execute(
            "DELETE FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2",
            rusqlite::params![playlist_id, content_id],
        )
        .expect("delete content entry to force strict-parity drift");
    }
    assert_fix_proposed(&backend, &usb, "upgrade_export_data_to_strict_parity");

    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let mut perms = fs::metadata(&pdb_path).expect("pdb metadata").permissions();
    perms.set_readonly(true);
    fs::set_permissions(&pdb_path, perms).expect("make pdb read-only");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );

    let mut perms = fs::metadata(&pdb_path).expect("pdb metadata").permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&pdb_path, perms).expect("restore pdb write permission");

    assert!(
        repair.ok,
        "repair call itself should still return ok: {repair:?}"
    );
    let data = repair.data.expect("repair data");
    assert!(
        data.data
            .failed_fixes
            .iter()
            .any(|m| m.contains("Upgrade Export Data To Strict Parity")),
        "expected the PDB write failure to be reported: {:#?}",
        data.data.failed_fixes
    );
}

/// Overwrites two bytes of `text`, starting at byte `at`, with NULs in the
/// USB's PDB, as a crashed rekordbox write does. `text` occurs once there.
fn nul_damage_pdb_text(usb: &Path, text: &str, at: usize) {
    let path = vendor_db_dir(usb).join("export.pdb");
    let mut bytes = fs::read(&path).expect("read PDB");
    let hits: Vec<usize> = bytes
        .windows(text.len())
        .enumerate()
        .filter(|(_, window)| *window == text.as_bytes())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(hits.len(), 1, "{text:?} in the PDB: {hits:?}");
    bytes[hits[0] + at] = 0;
    bytes[hits[0] + at + 1] = 0;
    fs::write(&path, bytes).expect("write PDB");
}

/// The text with two characters from `at` replaced by NULs.
fn nul_damaged(text: &str, at: usize) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    chars[at] = '\0';
    chars[at + 1] = '\0';
    chars.into_iter().collect()
}

/// The first fixture track's PDB row: its id, path and title.
fn repair_target_pdb_track(usb: &Path) -> (u32, String, String) {
    let parsed = parse_pdb(&vendor_db_dir(usb).join("export.pdb")).expect("parse PDB");
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path.ends_with("Repair A.mp3") || t.track_file_path.contains('\0'))
        .expect("Repair A in the PDB");
    (track.id, track.track_file_path.clone(), track.title.clone())
}

fn assert_no_damage_left(backend: &BackendCommands, usb: &Path) {
    let preview = preview_repair(backend, usb);
    let ids: Vec<&str> = preview.found_fixes.iter().map(|f| f.id.as_str()).collect();
    for id in [
        "merge_damaged_track_rows",
        "rebuild_damaged_track_rows",
        "remove_missing_audio_references",
        "add_unindexed_audio_playlist",
        "relink_moved_audio",
    ] {
        assert!(!ids.contains(&id), "{id} still proposed: {ids:?}");
    }
    assert!(
        !preview
            .warnings
            .iter()
            .any(|w| w.code == "usb.diagnostics.damaged-track"),
        "{:?}",
        preview.warnings
    );
}

#[test]
fn damaged_track_rows_without_a_twin_are_rebuilt_even_when_not_selected() {
    let (_root, backend, usb, _, _) =
        setup_two_playlist_fixture(["embedded/track_embedded.mp3", "folder/track_folder.jpg.mp3"]);
    let (id, path, title) = repair_target_pdb_track(&usb);
    assert!(!title.is_empty());
    // The PDB row's path and title, and the eDB row's path, as a crashed
    // rekordbox write leaves them. The eDB's title stays intact.
    nul_damage_pdb_text(&usb, &path, 2);
    nul_damage_pdb_text(&usb, &title, 1);
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let changed = edb
        .execute(
            "UPDATE content SET path = ?1 WHERE path = ?2",
            rusqlite::params![nul_damaged(&path, 12), path],
        )
        .expect("damage the eDB path");
    assert_eq!(changed, 1);
    drop(edb);

    let preview = preview_repair(&backend, &usb);
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|f| f.id == "rebuild_damaged_track_rows"),
        "no rebuild proposed: {:?}",
        preview.found_fixes
    );

    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    let applied = applied.data.expect("apply").data;
    assert!(
        applied.failed_fixes.is_empty(),
        "{:?}",
        applied.failed_fixes
    );
    assert!(
        applied
            .applied_fixes
            .iter()
            .any(|f| f.contains("Rebuild Damaged Track Rows")),
        "{:?}",
        applied.applied_fixes
    );

    let (rebuilt_id, rebuilt_path, rebuilt_title) = repair_target_pdb_track(&usb);
    assert_eq!(rebuilt_id, id);
    assert_eq!(rebuilt_path, path);
    assert_eq!(rebuilt_title, title, "the title comes back from the eDB");
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let edb_paths: i64 = edb
        .query_row(
            "SELECT COUNT(*) FROM content WHERE path = ?1",
            [&path],
            |row| row.get(0),
        )
        .expect("eDB paths");
    assert_eq!(edb_paths, 1, "the eDB row names the file again");
    drop(edb);
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse PDB");
    assert!(
        parsed.playlist_entries.iter().any(|e| e.track_id == id),
        "the rebuilt row keeps its playlist entry"
    );
    assert_no_damage_left(&backend, &usb);
}

#[test]
fn damaged_track_rows_are_rebuilt_on_a_usb_without_an_edb() {
    let (_root, backend, usb, _, _) =
        setup_two_playlist_fixture(["embedded/track_embedded.mp3", "folder/track_folder.jpg.mp3"]);
    let (id, path, title) = repair_target_pdb_track(&usb);
    nul_damage_pdb_text(&usb, &path, 2);
    nul_damage_pdb_text(&usb, &title, 1);
    fs::remove_file(vendor_db_dir(&usb).join("exportLibrary.db")).expect("remove the eDB");

    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    let applied = applied.data.expect("apply").data;
    assert!(
        applied.failed_fixes.is_empty(),
        "{:?}",
        applied.failed_fixes
    );

    let (rebuilt_id, rebuilt_path, rebuilt_title) = repair_target_pdb_track(&usb);
    assert_eq!(rebuilt_id, id);
    assert_eq!(rebuilt_path, path);
    assert!(
        !rebuilt_title.is_empty() && !rebuilt_title.contains('\0'),
        "{rebuilt_title:?}"
    );
    // The eDB the repair builds from the PDB has the rebuilt row, not the damaged one.
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let damaged: i64 = edb
        .query_row(
            "SELECT COUNT(*) FROM content WHERE instr(path, char(0)) > 0 OR instr(title, char(0)) > 0",
            [],
            |row| row.get(0),
        )
        .expect("eDB damage");
    assert_eq!(damaged, 0);
    let rebuilt: i64 = edb
        .query_row(
            "SELECT COUNT(*) FROM content WHERE path = ?1",
            [&path],
            |row| row.get(0),
        )
        .expect("eDB paths");
    assert_eq!(rebuilt, 1);
    drop(edb);
    assert_no_damage_left(&backend, &usb);
}

/// Gives the first fixture track a second, newer eDB row, as rekordbox does,
/// moves its playlist entries there and damages the earlier row's path.
/// Returns the path and the (earlier, newer) content ids.
fn add_newer_edb_twin_and_damage_the_earlier(usb: &Path) -> (String, i64, i64) {
    let (_, path, _) = repair_target_pdb_track(usb);
    let edb = open_edb(&vendor_db_dir(usb).join("exportLibrary.db"));
    let earlier: i64 = edb
        .query_row(
            "SELECT content_id FROM content WHERE path = ?1",
            [&path],
            |row| row.get(0),
        )
        .expect("earlier row");
    edb.execute_batch(&format!(
        "CREATE TEMP TABLE twin AS SELECT * FROM content WHERE content_id = {earlier};
         UPDATE twin SET content_id = (SELECT MAX(content_id) + 1 FROM content);
         INSERT INTO content SELECT * FROM twin;"
    ))
    .expect("add the newer twin");
    let newer: i64 = edb
        .query_row("SELECT MAX(content_id) FROM content", [], |row| row.get(0))
        .expect("newer row");
    let moved = edb
        .execute(
            "UPDATE playlist_content SET content_id = ?1 WHERE content_id = ?2",
            [newer, earlier],
        )
        .expect("move the entry");
    assert!(moved > 0);
    edb.execute(
        "UPDATE content SET path = ?1 WHERE content_id = ?2",
        rusqlite::params![nul_damaged(&path, 12), earlier],
    )
    .expect("damage the earlier row");
    (path, earlier, newer)
}

/// Applies the default repair and returns the eDB rows left of `ids` and how
/// many playlist entries each holds.
fn apply_and_read_twins(
    backend: &BackendCommands,
    usb: &Path,
    ids: [i64; 2],
) -> Vec<(i64, String, i64)> {
    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    let applied = applied.data.expect("apply").data;
    assert!(
        applied.failed_fixes.is_empty(),
        "{:?}",
        applied.failed_fixes
    );
    let edb = open_edb(&vendor_db_dir(usb).join("exportLibrary.db"));
    edb.prepare(
        "SELECT content_id, path, \
             (SELECT COUNT(*) FROM playlist_content p WHERE p.content_id = c.content_id) \
             FROM content c WHERE content_id IN (?1, ?2)",
    )
    .expect("prepare")
    .query_map(ids, |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
    .expect("query")
    .flatten()
    .collect()
}

#[test]
fn a_damaged_earlier_row_stays_and_its_newer_twin_goes() {
    let (_root, backend, usb, _, _) =
        setup_two_playlist_fixture(["embedded/track_embedded.mp3", "folder/track_folder.jpg.mp3"]);
    let (path, earlier, newer) = add_newer_edb_twin_and_damage_the_earlier(&usb);
    let rows = apply_and_read_twins(&backend, &usb, [earlier, newer]);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (id, kept_path, entries) = &rows[0];
    assert_eq!(
        (*id, kept_path.as_str()),
        (earlier, path.as_str()),
        "the earlier row stays, repaired"
    );
    assert!(*entries > 0, "the entries move back to the earlier row");
    assert_no_damage_left(&backend, &usb);
}

#[test]
fn a_newer_twin_a_cdj_played_stays() {
    let (_root, backend, usb, _, _) =
        setup_two_playlist_fixture(["embedded/track_embedded.mp3", "folder/track_folder.jpg.mp3"]);
    let (path, earlier, newer) = add_newer_edb_twin_and_damage_the_earlier(&usb);
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    edb.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS history_content(history_id integer, content_id integer, sequenceNo integer);
         INSERT INTO history_content(history_id, content_id, sequenceNo) VALUES (1, {newer}, 1);"
    ))
    .expect("play the newer row");
    drop(edb);
    let rows = apply_and_read_twins(&backend, &usb, [earlier, newer]);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (id, kept_path, entries) = &rows[0];
    assert_eq!(
        (*id, kept_path.as_str()),
        (newer, path.as_str()),
        "the played row stays"
    );
    assert!(*entries > 0);
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let history: i64 = edb
        .query_row(
            "SELECT COUNT(*) FROM history_content WHERE content_id = ?1",
            [newer],
            |row| row.get(0),
        )
        .expect("history");
    assert_eq!(history, 1, "history still names the played row");
}

/// A live playlist-tree (t07) row slot: where its row starts and where its
/// footer bits sit, as byte offsets into the PDB.
struct TreeSlot {
    page_start: usize,
    slot: usize,
    row_start: usize,
    tranrf_off: usize,
    bit: u16,
}

fn live_tree_slots(bytes: &[u8]) -> Vec<TreeSlot> {
    let read_u16 = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let read_u32 = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let len_page = read_u32(4) as usize;
    let mut out = Vec::new();
    for page in 1..bytes.len() / len_page {
        let start = page * len_page;
        if read_u32(start + 8) != 7 || bytes[start + 0x1b] & 0x40 != 0 {
            continue;
        }
        let slots = (read_u32(start + 0x18) & 0x1fff) as usize;
        for slot in 0..slots {
            let (group, j) = (slot / 16, slot % 16);
            let base = start + len_page - group * 0x24;
            let bit = 1u16 << j;
            if read_u16(base - 4) & bit == 0 {
                continue;
            }
            out.push(TreeSlot {
                page_start: start,
                slot,
                row_start: start + 40 + read_u16(base - 6 - 2 * j) as usize,
                tranrf_off: base - 2,
                bit,
            });
        }
    }
    out
}

/// The live playlist rows of the PDB as `(id, name)`, NULs kept, sorted.
fn live_playlist_rows(usb: &Path) -> Vec<(u32, String)> {
    let bytes = fs::read(vendor_db_dir(usb).join("export.pdb")).expect("read PDB");
    let mut rows: Vec<(u32, String)> = live_tree_slots(&bytes)
        .iter()
        .map(|s| {
            let id = u32::from_le_bytes(
                bytes[s.row_start + 12..s.row_start + 16]
                    .try_into()
                    .unwrap(),
            );
            let kind = bytes[s.row_start + 20] as usize;
            assert_eq!(kind % 2, 1, "short ASCII names in the fixture");
            let len = (kind >> 1) - 1;
            let name = &bytes[s.row_start + 21..s.row_start + 21 + len];
            (id, name.iter().map(|&b| b as char).collect())
        })
        .collect();
    rows.sort();
    rows
}

/// What a crashed rekordbox write leaves when it was adding a playlist: the
/// row of `half_written` carries the id of `real`, and the page's last write
/// touched only that row. Returns `real`'s id.
fn half_write_playlist_row(usb: &Path, half_written: &str, real: &str) -> u32 {
    let rows = live_playlist_rows(usb);
    let id_of = |name: &str| rows.iter().find(|(_, n)| n == name).expect(name).0;
    let real_id = id_of(real);
    let half_id = id_of(half_written);
    let path = vendor_db_dir(usb).join("export.pdb");
    let mut bytes = fs::read(&path).expect("read PDB");
    let slots = live_tree_slots(&bytes);
    let slot = slots
        .iter()
        .find(|s| {
            u32::from_le_bytes(
                bytes[s.row_start + 12..s.row_start + 16]
                    .try_into()
                    .unwrap(),
            ) == half_id
        })
        .expect("half-written row");
    bytes[slot.row_start + 12..slot.row_start + 16].copy_from_slice(&real_id.to_le_bytes());
    for other in slots.iter().filter(|s| s.page_start == slot.page_start) {
        bytes[other.tranrf_off..other.tranrf_off + 2].copy_from_slice(&0u16.to_le_bytes());
    }
    bytes[slot.tranrf_off..slot.tranrf_off + 2].copy_from_slice(&slot.bit.to_le_bytes());
    let header = slot.page_start + 0x20;
    bytes[header..header + 2].copy_from_slice(&1u16.to_le_bytes());
    bytes[header + 2..header + 4].copy_from_slice(&(slot.slot as u16).to_le_bytes());
    fs::write(&path, bytes).expect("write PDB");
    real_id
}

fn assert_no_playlist_damage_left(backend: &BackendCommands, usb: &Path) {
    let next = preview_repair(backend, usb);
    for id in [
        "repair_damaged_playlist_rows",
        "remove_pdb_empty_duplicate_playlists",
        "upgrade_export_data_to_strict_parity",
    ] {
        assert!(
            !next.found_fixes.iter().any(|f| f.id == id),
            "{id} still proposed: {:?}",
            next.found_fixes
        );
    }
}

/// Deletes every backup PDB under `dir`, on the stick and in the app's cache.
fn remove_backup_pdbs(dir: &Path) {
    for entry in fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            remove_backup_pdbs(&path);
        } else if name.starts_with("export_") && name.ends_with(".pdb") {
            fs::remove_file(&path).expect("remove backup");
        }
    }
}

fn apply_default_repair(backend: &BackendCommands, usb: &Path) {
    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    let applied = applied.data.expect("apply").data;
    assert!(
        applied.failed_fixes.is_empty(),
        "{:?}",
        applied.failed_fixes
    );
}

#[test]
fn a_half_written_playlist_goes_and_damaged_names_come_back() {
    let (_root, backend, usb, _, _) = setup_two_playlist_strict_parity_fixture();
    let target_id = half_write_playlist_row(&usb, "Repair Control", "Repair Target");
    nul_damage_pdb_text(&usb, "Repair Target", 3);

    let preview = preview_repair(&backend, &usb);
    assert!(
        preview
            .found_fixes
            .iter()
            .any(|f| f.id == "repair_damaged_playlist_rows"),
        "no playlist repair: {:?}",
        preview.found_fixes
    );
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.code == "usb.diagnostics.half-written-playlist"),
        "{:?}",
        preview.warnings
    );

    apply_default_repair(&backend, &usb);

    let rows = live_playlist_rows(&usb);
    let names: Vec<&str> = rows.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names.len(), 2, "{rows:?}");
    assert!(
        names.contains(&"Repair Target"),
        "the name comes back from the eDB: {rows:?}"
    );
    assert!(
        names.contains(&"Repair Control"),
        "strict parity adds it back from the eDB: {rows:?}"
    );
    assert_eq!(
        rows.iter().filter(|(id, _)| *id == target_id).count(),
        1,
        "one row per id: {rows:?}"
    );
    assert_no_playlist_damage_left(&backend, &usb);
}

#[test]
fn a_half_written_playlist_goes_on_a_usb_without_an_edb() {
    let (root, backend, usb, _, _) = setup_two_playlist_strict_parity_fixture();
    let target_id = half_write_playlist_row(&usb, "Repair Control", "Repair Target");
    nul_damage_pdb_text(&usb, "Repair Target", 3);
    fs::remove_file(vendor_db_dir(&usb).join("exportLibrary.db")).expect("remove the eDB");
    // No backup either: the name can only come from the app's library.
    remove_backup_pdbs(root.path());

    apply_default_repair(&backend, &usb);

    let rows = live_playlist_rows(&usb);
    assert_eq!(
        rows,
        vec![(target_id, "Repair Target".to_string())],
        "the half-written row goes; the name comes back from the library"
    );
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    let damaged: i64 = edb
        .query_row(
            "SELECT COUNT(*) FROM playlist WHERE instr(name, char(0)) > 0",
            [],
            |row| row.get(0),
        )
        .expect("eDB names");
    assert_eq!(damaged, 0, "the rebuilt eDB has the repaired name");
    drop(edb);
    assert_no_playlist_damage_left(&backend, &usb);
}

#[test]
fn playlists_sharing_an_id_without_a_half_written_one_are_left_alone() {
    let (_root, backend, usb, _, _) = setup_two_playlist_strict_parity_fixture();
    half_write_playlist_row(&usb, "Repair Control", "Repair Target");
    // Both rows in the last write: nothing tells which one is real.
    let path = vendor_db_dir(&usb).join("export.pdb");
    let mut bytes = fs::read(&path).expect("read PDB");
    for slot in live_tree_slots(&bytes) {
        let at = slot.tranrf_off;
        let bits = u16::from_le_bytes([bytes[at], bytes[at + 1]]) | slot.bit;
        bytes[at..at + 2].copy_from_slice(&bits.to_le_bytes());
    }
    fs::write(&path, bytes).expect("write PDB");

    let preview = preview_repair(&backend, &usb);
    assert!(
        !preview
            .found_fixes
            .iter()
            .any(|f| f.id == "repair_damaged_playlist_rows"),
        "{:?}",
        preview.found_fixes
    );
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.code == "usb.diagnostics.playlist-id-shared"),
        "{:?}",
        preview.warnings
    );
}

#[test]
fn a_half_written_playlist_goes_when_the_edb_numbers_playlists_differently() {
    let (_root, backend, usb, _, _) = setup_two_playlist_strict_parity_fixture();
    // rekordbox numbers the eDB's playlists on its own.
    let edb = open_edb(&vendor_db_dir(&usb).join("exportLibrary.db"));
    edb.execute_batch(
        "UPDATE playlist SET playlist_id = playlist_id + 100;
         UPDATE playlist_content SET playlist_id = playlist_id + 100;",
    )
    .expect("renumber the eDB playlists");
    drop(edb);
    half_write_playlist_row(&usb, "Repair Control", "Repair Target");

    let preview = preview_repair(&backend, &usb);
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.code == "usb.diagnostics.half-written-playlist"),
        "{:?}",
        preview.warnings
    );
    apply_default_repair(&backend, &usb);

    let names: Vec<String> = live_playlist_rows(&usb)
        .into_iter()
        .map(|(_, n)| n)
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"Repair Target".to_string()), "{names:?}");
    assert!(names.contains(&"Repair Control".to_string()), "{names:?}");
    assert_no_playlist_damage_left(&backend, &usb);
}

#[test]
fn a_damaged_track_row_whose_file_is_gone_is_removed_even_when_missing_audio_is_not_selected() {
    let (_root, backend, usb, _, _) =
        setup_two_playlist_fixture(["embedded/track_embedded.mp3", "folder/track_folder.jpg.mp3"]);
    let (id, path, _) = repair_target_pdb_track(&usb);
    fs::remove_file(usb.join(path.trim_start_matches('/'))).expect("remove the music file");
    nul_damage_pdb_text(&usb, &path, 2);

    let preview = preview_repair(&backend, &usb);
    let rebuild = preview
        .found_fixes
        .iter()
        .find(|f| f.id == "rebuild_damaged_track_rows")
        .unwrap_or_else(|| panic!("no rebuild proposed: {:?}", preview.found_fixes));
    assert_eq!(rebuild.estimated_deletes, 1);
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.code == "usb.diagnostics.damaged-track-removed"),
        "{:?}",
        preview.warnings
    );

    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    let applied = applied.data.expect("apply").data;
    assert!(
        applied.failed_fixes.is_empty(),
        "{:?}",
        applied.failed_fixes
    );

    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse PDB");
    assert!(
        !parsed.tracks.iter().any(|t| t.id == id),
        "the damaged row is gone"
    );
    assert!(
        !parsed
            .tracks
            .iter()
            .any(|t| t.track_file_path.contains('\0')),
        "no NUL left in the PDB"
    );
    let next = preview_repair(&backend, &usb);
    let ids: Vec<&str> = next.found_fixes.iter().map(|f| f.id.as_str()).collect();
    for fix in ["rebuild_damaged_track_rows", "merge_damaged_track_rows"] {
        assert!(!ids.contains(&fix), "{fix} still proposed: {ids:?}");
    }
}

// ── update_app_analysis_files: waveforms ────────────────────────────────────

/// A waveform of `bins` bins that changes from bin to bin.
fn varied_waveform(bins: usize, seed: usize) -> backend::anlz::WaveformData {
    let energy = (0..bins)
        .map(|i| ((i + seed) * 13 % 127) as u8)
        .collect::<Vec<_>>();
    backend::anlz::WaveformData {
        peaks: (0..bins)
            .map(|i| ((i + seed) * 37 % 90) as u8 + 5)
            .collect(),
        bands: (0..bins).map(|i| ((i + seed) % 6) as u8).collect(),
        low_energy: energy.clone(),
        mid_energy: energy.clone(),
        high_energy: energy.clone(),
        low_energy_full: energy.clone(),
        mid_energy_full: energy.clone(),
        high_energy_full: energy,
        peak_level: 1.0,
        three_band: backend::anlz::ThreeBandLevels::default(),
    }
}

/// The detail waveform (`PWV3`) of the bundle at `dat`.
fn detail_waveform(dat: &Path) -> Vec<u8> {
    let ext = fs::read(dat.with_extension("EXT")).expect("read EXT");
    backend::anlz::anlz_chunk_payload(&ext, b"PWV3")
        .expect("PWV3")
        .to_vec()
}

/// The fixture's exported track, its bundle replaced by one a repair up to
/// 0.6.6 drew (2,400 bins stretched over 180 s) with a hot cue. Returns its
/// `.DAT`, its bytes and the library bundle's `.DAT`.
fn setup_repair_drawn_bundle() -> (TempDir, BackendCommands, PathBuf, PathBuf, Vec<u8>, PathBuf) {
    use backend::anlz::{AnlzCue, build_anlz_2ex_file, build_anlz_dat_file, build_anlz_ext_file};
    let (root, backend, usb, _playlist) = setup_clean_strict_parity_fixture();
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let track_path = parsed.tracks[0].track_file_path.clone();
    let dat = find_exported_anlz_dat(&usb);
    let cues = [AnlzCue {
        position_ms: 1_000,
        hot_cue: 1,
        ..AnlzCue::default()
    }];
    let drawn = varied_waveform(2400, 0);
    let dat_bytes =
        build_anlz_dat_file(&drawn, &track_path, Some(120.0), 180_000, Some(250), &cues);
    fs::write(&dat, &dat_bytes).expect("write DAT");
    fs::write(
        dat.with_extension("EXT"),
        build_anlz_ext_file(&drawn, &track_path, Some(120.0), 180_000, Some(250), &cues),
    )
    .expect("write EXT");
    fs::write(
        dat.with_extension("2EX"),
        build_anlz_2ex_file(&drawn, &track_path, 180_000),
    )
    .expect("write 2EX");

    // The library's bundle: one value per detail entry, as analysis draws.
    let conn = rusqlite::Connection::open(root.path().join("data").join("backend.db"))
        .expect("open library");
    let library_dat: String = conn
        .query_row("SELECT waveform_peaks_path FROM tracks", [], |row| {
            row.get(0)
        })
        .expect("library bundle");
    let library_dat = PathBuf::from(library_dat);
    let detail = varied_waveform(27_004, 3);
    fs::write(
        &library_dat,
        build_anlz_dat_file(&detail, "", Some(120.0), 180_000, Some(250), &[]),
    )
    .expect("write library DAT");
    fs::write(
        library_dat.with_extension("EXT"),
        build_anlz_ext_file(&detail, "", Some(120.0), 180_000, Some(250), &[]),
    )
    .expect("write library EXT");
    fs::write(
        library_dat.with_extension("2EX"),
        build_anlz_2ex_file(&detail, "", 180_000),
    )
    .expect("write library 2EX");
    (root, backend, usb, dat, dat_bytes, library_dat)
}

fn apply_app_analysis_fix(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    assert_fix_proposed(backend, usb, "update_app_analysis_files");
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(
        data.failed_fixes.is_empty(),
        "{:#?} {:#?}",
        data.failed_fixes,
        data.warnings
    );
    // One pass is enough.
    assert_fix_not_proposed(backend, usb, "update_app_analysis_files");
    data.applied_fixes
}

/// The beat grid and cues of a `.DAT`: what the fix keeps.
fn grid_and_cues(dat: &[u8]) -> (Option<u16>, Option<u32>, usize) {
    use backend::anlz::{
        read_beatgrid_tempo_from_anlz, read_cues_from_anlz, read_first_beat_from_anlz,
    };
    (
        read_beatgrid_tempo_from_anlz(dat),
        read_first_beat_from_anlz(dat),
        read_cues_from_anlz(dat).len(),
    )
}

#[test]
fn repair_copies_the_library_waveform_over_a_repair_drawn_one() {
    let (_root, backend, usb, dat, before, library_dat) = setup_repair_drawn_bundle();
    let applied = apply_app_analysis_fix(&backend, &usb);
    assert!(
        applied.iter().any(|line| line
            == "Update Analysis Files From This App: updated 1 analysis file, 0 new, 0 skipped, 0 failed"),
        "{applied:#?}"
    );
    assert_eq!(detail_waveform(&dat), detail_waveform(&library_dat));
    let after = fs::read(&dat).expect("read DAT");
    assert_eq!(grid_and_cues(&after), grid_and_cues(&before));
    assert_eq!(grid_and_cues(&after).2, 1, "the hot cue is kept");
}

#[test]
fn repair_draws_a_repair_drawn_waveform_from_the_audio_when_the_track_left_the_library() {
    let (root, backend, usb, dat, before, _library_dat) = setup_repair_drawn_bundle();
    let conn = rusqlite::Connection::open(root.path().join("data").join("backend.db"))
        .expect("open library");
    conn.execute_batch("DELETE FROM playlist_tracks; DELETE FROM tracks;")
        .expect("empty the library");
    drop(conn);

    apply_app_analysis_fix(&backend, &usb);
    // The fixture's audio is 12 s: 150 detail entries a second, plus 4.
    let entries = detail_waveform(&dat).len();
    assert!(
        (1_804..1_820).contains(&entries),
        "drawn at detail resolution over the audio's own length: {entries}"
    );
    assert_eq!(
        grid_and_cues(&fs::read(&dat).expect("read DAT")),
        grid_and_cues(&before),
        "BPM, first beat and cues are the USB's"
    );
}

#[test]
fn repair_has_the_library_analyze_a_track_before_copying_its_waveform() {
    let (root, backend, usb, dat, _before, _library_dat) = setup_repair_drawn_bundle();
    let db = root.path().join("data").join("backend.db");
    let conn = rusqlite::Connection::open(&db).expect("open library");
    // The fixture's audio is silence: a BPM and key the user set are kept,
    // so analysis only draws the waveform.
    conn.execute(
        "UPDATE tracks SET waveform_peaks_path = NULL, bpm_analyzer = 'user', \
         tonality = '8A', tonality_source = 'user'",
        [],
    )
    .expect("no library waveform");
    drop(conn);

    apply_app_analysis_fix(&backend, &usb);
    let conn = rusqlite::Connection::open(&db).expect("open library");
    let library_dat: Option<String> = conn
        .query_row("SELECT waveform_peaks_path FROM tracks", [], |row| {
            row.get(0)
        })
        .expect("library row");
    let library_dat = PathBuf::from(library_dat.expect("the library analyzed the track"));
    assert_eq!(detail_waveform(&dat), detail_waveform(&library_dat));
}

// ── update_app_analysis_files: long-track waveforms ─────────────────────────

/// What Check files says about stretched waveforms: the Event Log lines.
fn stretched_waveforms(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    outdated_analysis(backend, usb)
        .into_iter()
        .filter(|line| line.contains("waveform stretched by analysis up to 0.6.6"))
        .collect()
}

/// The Engine DJ library's `trackData` is in the layout a 3.0.2 player
/// writes (key, then three loudness bands), and its sample count is the
/// detail waveform's length, not the PDB's whole seconds.
#[test]
fn engine_track_data_has_the_player_layout_and_the_waveform_length() {
    use std::io::Read;
    let (_root, _backend, usb, _playlist) = setup_clean_strict_parity_fixture_with_length(187_420);
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    assert_eq!(parsed.tracks[0].duration_seconds, Some(187));
    // The seeded bundle is empty: give the stick's one a grid and waveforms.
    let dat = find_exported_anlz_dat(&usb);
    let track_path = parsed.tracks[0].track_file_path.clone();
    let detail = varied_waveform(28_117, 3);
    fs::write(
        &dat,
        backend::anlz::build_anlz_dat_file(
            &detail,
            &track_path,
            Some(120.0),
            187_420,
            Some(250),
            &[],
        ),
    )
    .expect("write DAT");
    fs::write(
        dat.with_extension("EXT"),
        backend::anlz::build_anlz_ext_file(
            &detail,
            &track_path,
            Some(120.0),
            187_420,
            Some(250),
            &[],
        ),
    )
    .expect("write EXT");

    backend::service::rebuild_engine_library(&usb).expect("engine export");
    let conn =
        rusqlite::Connection::open(usb.join("Engine Library").join("Database2").join("m.db"))
            .expect("open m.db");
    let (blob, key): (Vec<u8>, Option<i64>) = conn
        .query_row(
            "SELECT p.trackData, t.key FROM PerformanceData p JOIN Track t ON t.id = p.trackId",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("trackData");
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&blob[4..])
        .read_to_end(&mut raw)
        .expect("inflate trackData");
    assert_eq!(raw.len(), 68);
    let f64_at = |at: usize| f64::from_be_bytes(raw[at..at + 8].try_into().unwrap());
    assert_eq!(f64_at(0), 44100.0);
    // 187.42 s, as the detail waveform's 28,117 entries give it.
    let sample_count = i64::from_be_bytes(raw[8..16].try_into().unwrap());
    assert_eq!(sample_count, 8_265_222);
    let track_data_key = i32::from_be_bytes(raw[16..20].try_into().unwrap());
    assert_eq!(i64::from(track_data_key), key.unwrap_or(0));
    assert_eq!([f64_at(20), f64_at(28), f64_at(36)], [0.5; 3]);
    assert!(raw[44..].iter().all(|&b| b == 0));
}

/// The fixture with a 10-minute track, exported by this build (still called
/// 0.6.6: its export is one whose waveform may be stretched), with a
/// detailed waveform in the library.
fn setup_long_track() -> (TempDir, BackendCommands, PathBuf, PathBuf, PathBuf) {
    let (root, backend, usb, dat, library_dat, _playlist) = setup_long_track_in_playlist();
    (root, backend, usb, dat, library_dat)
}

/// [`setup_long_track`], with the name of the playlist it was exported in.
fn setup_long_track_in_playlist() -> (TempDir, BackendCommands, PathBuf, PathBuf, PathBuf, String) {
    use backend::anlz::{build_anlz_2ex_file, build_anlz_dat_file, build_anlz_ext_file};
    let (root, backend, usb, playlist) = setup_clean_strict_parity_fixture_with_length(600_000);
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    assert_eq!(parsed.tracks[0].duration_seconds, Some(600));
    let conn = rusqlite::Connection::open(root.path().join("data").join("backend.db"))
        .expect("open library");
    let library_dat: String = conn
        .query_row("SELECT waveform_peaks_path FROM tracks", [], |row| {
            row.get(0)
        })
        .expect("library bundle");
    let library_dat = PathBuf::from(library_dat);
    let detail = varied_waveform(90_004, 3);
    fs::write(
        &library_dat,
        build_anlz_dat_file(&detail, "", Some(120.0), 600_000, Some(250), &[]),
    )
    .expect("write library DAT");
    fs::write(
        library_dat.with_extension("EXT"),
        build_anlz_ext_file(&detail, "", Some(120.0), 600_000, Some(250), &[]),
    )
    .expect("write library EXT");
    fs::write(
        library_dat.with_extension("2EX"),
        build_anlz_2ex_file(&detail, "", 600_000),
    )
    .expect("write library 2EX");
    // The stick's bundle: what analysis up to 0.6.6 drew, the first 9
    // minutes spread over all 10.
    let dat = find_exported_anlz_dat(&usb);
    let track_path = parsed.tracks[0].track_file_path.clone();
    let stretched = varied_waveform(90_004, 11);
    fs::write(
        &dat,
        build_anlz_dat_file(
            &stretched,
            &track_path,
            Some(120.0),
            600_000,
            Some(250),
            &[],
        ),
    )
    .expect("write DAT");
    fs::write(
        dat.with_extension("EXT"),
        build_anlz_ext_file(
            &stretched,
            &track_path,
            Some(120.0),
            600_000,
            Some(250),
            &[],
        ),
    )
    .expect("write EXT");
    fs::write(
        dat.with_extension("2EX"),
        build_anlz_2ex_file(&stretched, &track_path, 600_000),
    )
    .expect("write 2EX");
    assert_ne!(detail_waveform(&dat), detail_waveform(&library_dat));
    // The export as 0.6.6 and earlier logged it: without `waveformsSynced`.
    let log_path = usb
        .join(".dj-usb-tkit")
        .join("dj_usb_tkit_export_log.v1.json");
    let log = fs::read_to_string(&log_path).expect("export log");
    let mut value: serde_json::Value = serde_json::from_str(&log).expect("parse log");
    for record in value["records"].as_array_mut().expect("records") {
        record
            .as_object_mut()
            .expect("record")
            .remove("waveformsSynced");
    }
    fs::write(&log_path, serde_json::to_string(&value).unwrap()).expect("write log");
    (root, backend, usb, dat, library_dat, playlist)
}

fn export_log_modes(usb: &Path) -> Vec<String> {
    let log = fs::read_to_string(
        usb.join(".dj-usb-tkit")
            .join("dj_usb_tkit_export_log.v1.json"),
    )
    .expect("export log");
    let value: serde_json::Value = serde_json::from_str(&log).expect("parse log");
    value["records"]
        .as_array()
        .expect("records")
        .iter()
        .map(|record| record["mode"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn a_long_track_old_versions_drew_stretched_is_redrawn_once_and_logged() {
    let (_root, backend, usb, dat, library_dat) = setup_long_track();
    // The Event Log names the track.
    let track_path = parse_pdb(&vendor_db_dir(&usb).join("export.pdb"))
        .expect("parse pdb")
        .tracks[0]
        .track_file_path
        .clone();
    let stretched = stretched_waveforms(&backend, &usb);
    assert!(
        stretched.len() == 1 && stretched[0].contains(&track_path),
        "{stretched:?}"
    );

    apply_app_analysis_fix(&backend, &usb);
    assert_eq!(detail_waveform(&dat), detail_waveform(&library_dat));
    assert_eq!(
        export_log_modes(&usb).last().map(String::as_str),
        Some("waveform-redrawn")
    );
    assert!(stretched_waveforms(&backend, &usb).is_empty());
}

#[test]
fn a_long_track_is_redrawn_on_a_usb_with_only_an_edb() {
    let (_root, backend, usb, dat, library_dat) = setup_long_track();
    fs::remove_file(vendor_db_dir(&usb).join("export.pdb")).expect("remove PDB");
    assert_eq!(stretched_waveforms(&backend, &usb).len(), 1);

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(
        data.applied_fixes
            .iter()
            .any(|line| line.starts_with("Update Analysis Files From This App:")),
        "{:#?} {:#?} {:#?} {:#?}",
        data.applied_fixes,
        data.failed_fixes,
        data.skipped_fixes,
        data.proposed_fixes
            .iter()
            .map(|f| &f.id)
            .collect::<Vec<_>>()
    );
    assert_eq!(detail_waveform(&dat), detail_waveform(&library_dat));
    assert!(stretched_waveforms(&backend, &usb).is_empty());
}

#[test]
fn exporting_again_puts_the_library_waveform_on_a_reused_bundle() {
    let (_root, backend, usb, dat, library_dat, playlist_name) = setup_long_track_in_playlist();
    assert_eq!(stretched_waveforms(&backend, &usb).len(), 1);

    let playlist_id = backend
        .list_playlists()
        .data
        .expect("playlists")
        .playlists
        .into_iter()
        .find(|p| p.name == playlist_name)
        .expect("playlist")
        .id;
    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: true,
                prune_stale: false,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");

    // The stick's bundle, reused, now shows the library's waveform, and the
    // export logged that it synced it: nothing left to repair.
    assert_eq!(detail_waveform(&dat), detail_waveform(&library_dat));
    assert!(stretched_waveforms(&backend, &usb).is_empty());
    let preview = preview_repair(&backend, &usb);
    let reasons = preview
        .warnings
        .iter()
        .filter(|w| w.code == "usb.diagnostics.app-analysis")
        .map(|w| w.message.clone())
        .collect::<Vec<_>>();
    assert!(
        !reasons
            .iter()
            .any(|line| line.contains("waveform stretched")),
        "{reasons:#?}"
    );
    // What's left is the fixture's own: its MP3 bundle has an empty seek
    // index, which the same fix adds.
    assert!(
        reasons
            .iter()
            .all(|line| line.ends_with("(no MP3 seek data)")),
        "{reasons:#?}"
    );
}

/// (history_id, content_id, sequenceNo) of every eDB history entry.
fn edb_history_entries(usb: &Path) -> Vec<(i64, i64, i64)> {
    let conn = open_edb(&vendor_db_dir(usb).join("exportLibrary.db"));
    let mut stmt = conn
        .prepare(
            "SELECT history_id, content_id, sequenceNo FROM history_content \
             ORDER BY history_id, sequenceNo",
        )
        .expect("prepare history_content");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query history_content")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect history_content")
}

/// USB History's sessions: (name, source, in both, track paths).
fn usb_history_sessions(
    backend: &BackendCommands,
    usb: &Path,
) -> Vec<(String, String, bool, Vec<String>)> {
    let histories = backend.fetch_usb_histories_with_progress(
        backend::models::FetchUsbHistoriesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(histories.ok, "fetch histories failed: {histories:?}");
    histories
        .data
        .expect("histories data")
        .items
        .into_iter()
        .map(|h| {
            let paths = h.tracks.into_iter().map(|t| t.file_path).collect();
            (h.name, h.source, h.in_both, paths)
        })
        .collect()
}

fn history_fix_ids(preview: &RunUsbDiagnosticsData) -> Vec<String> {
    preview
        .found_fixes
        .iter()
        .filter(|f| f.id.contains("history"))
        .map(|f| f.id.clone())
        .collect()
}

/// A session only the eDB has reaches the PDB, one only the PDB has reaches
/// the eDB, each by file path, and after one repair both databases agree.
#[test]
fn repair_syncs_play_history_both_ways() {
    let (_root, backend, usb, _, _) = setup_two_playlist_strict_parity_fixture();
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let edb_tracks = {
        let conn = open_edb(&edb_path);
        let mut stmt = conn
            .prepare("SELECT content_id FROM content ORDER BY content_id")
            .expect("prepare content");
        stmt.query_map([], |row| row.get::<_, i64>(0))
            .expect("query content")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect content")
    };
    assert_eq!(edb_tracks.len(), 2);
    // A session a player wrote to the eDB only, with an entry for a track
    // the stick doesn't have.
    {
        let conn = open_edb(&edb_path);
        conn.execute_batch(&format!(
            "INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent) \
             VALUES (1, 0, 'HISTORY 001', 0, 0); \
             INSERT INTO history_content(history_id, content_id, sequenceNo) \
             VALUES (1, {b}, 1), (1, 99999, 2), (1, {a}, 3);",
            a = edb_tracks[0],
            b = edb_tracks[1],
        ))
        .expect("seed eDB history");
    }
    let before = usb_history_sessions(&backend, &usb);
    assert_eq!(before.len(), 1);
    assert_eq!((before[0].1.as_str(), before[0].2), ("eDB", false));
    let expected_paths = before[0].3[..1]
        .iter()
        .chain(&before[0].3[2..])
        .cloned()
        .collect::<Vec<_>>();

    let preview = preview_repair(&backend, &usb);
    assert_eq!(history_fix_ids(&preview), ["sync_play_history"]);
    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(applied.ok, "repair failed: {applied:?}");

    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse pdb");
    let pdb_sessions = parsed
        .history_playlists
        .iter()
        .filter(|row| row.source_table == 11)
        .map(|row| (row.id, row.name.clone()))
        .collect::<Vec<_>>();
    assert_eq!(pdb_sessions, [(1, "HISTORY 001".to_string())]);
    let path_by_pdb_id = parsed
        .tracks
        .iter()
        .map(|t| (t.id, t.track_file_path.clone()))
        .collect::<HashMap<_, _>>();
    let pdb_paths = parsed
        .history_entries
        .iter()
        .filter(|row| row.source_table == 12)
        .map(|row| {
            let id = row.track_id.expect("t12 rows carry a track");
            path_by_pdb_id[&id].clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        pdb_paths.len(),
        2,
        "the unknown track stays in the eDB only"
    );
    let after = usb_history_sessions(&backend, &usb);
    assert_eq!(after.len(), 1);
    assert_eq!((after[0].1.as_str(), after[0].2), ("PDB", true));
    assert_eq!(after[0].3, expected_paths);
    // The eDB's own copy is left as the player wrote it.
    assert_eq!(edb_history_entries(&usb).len(), 3);
    assert!(history_fix_ids(&preview_repair(&backend, &usb)).is_empty());
    assert_no_pdb_structural_repairs(&backend, &usb);

    // Now the eDB loses the session: the PDB's copy goes back.
    {
        let conn = open_edb(&edb_path);
        conn.execute_batch("DELETE FROM history_content; DELETE FROM history;")
            .expect("drop eDB history");
    }
    assert_eq!(
        history_fix_ids(&preview_repair(&backend, &usb)),
        ["sync_play_history"]
    );
    let applied = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(applied.ok, "repair failed: {applied:?}");
    assert_eq!(
        edb_history_entries(&usb),
        [(1, edb_tracks[1], 1), (1, edb_tracks[0], 3)]
    );
    let after = usb_history_sessions(&backend, &usb);
    assert_eq!((after[0].1.as_str(), after[0].2), ("PDB", true));
    assert_eq!(after[0].3, expected_paths);
    assert!(history_fix_ids(&preview_repair(&backend, &usb)).is_empty());
}

/// A stick that lost one database while the other holds a play history
/// session: the repair that rebuilds the missing database copies the
/// session into it in the same pass, linked by path, and leaves nothing for
/// a second pass.
fn assert_rebuild_copies_history(file_name: &str) {
    let (_root, backend, usb, _, _) = setup_two_playlist_strict_parity_fixture();
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    {
        let conn = open_edb(&edb_path);
        let ids = {
            let mut stmt = conn
                .prepare("SELECT content_id FROM content ORDER BY content_id")
                .expect("prepare content");
            stmt.query_map([], |row| row.get::<_, i64>(0))
                .expect("query content")
                .collect::<Result<Vec<_>, _>>()
                .expect("collect content")
        };
        conn.execute_batch(&format!(
            "INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent) \
             VALUES (1, 0, 'HISTORY 001', 0, 0); \
             INSERT INTO history_content(history_id, content_id, sequenceNo) \
             VALUES (1, {b}, 1), (1, {a}, 2);",
            a = ids[0],
            b = ids[1],
        ))
        .expect("seed eDB history");
    }
    if file_name == "exportLibrary.db" {
        // The PDB gets the session first, then the eDB goes.
        let synced = backend.repair_usb_diagnostics_with_progress(
            RepairUsbDiagnosticsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                unindexed_playlist_name: None,
                db_only: false,
            },
            |_, _, _| {},
        );
        assert!(synced.ok, "history sync failed: {synced:?}");
    }
    let before = usb_history_sessions(&backend, &usb);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].3.len(), 2);
    fs::remove_file(vendor_db_dir(&usb).join(file_name)).expect("delete database");

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(data.failed_fixes.is_empty(), "{data:?}");
    assert!(
        data.applied_fixes
            .iter()
            .any(|line| line.contains("copied 1 play history session")),
        "{data:?}"
    );

    let after = usb_history_sessions(&backend, &usb);
    assert_eq!(after.len(), 1, "{after:?}");
    assert!(
        after[0].2,
        "the session should be in both databases: {after:?}"
    );
    assert_eq!(after[0].0, "HISTORY 001");
    assert_eq!(after[0].3, before[0].3);
    let again = preview_repair(&backend, &usb);
    assert!(
        again.found_fixes.is_empty(),
        "one pass should leave nothing to fix: {:?}",
        again.found_fixes
    );
}

#[test]
fn rebuilding_a_missing_pdb_copies_the_edb_history() {
    assert_rebuild_copies_history("export.pdb");
}

#[test]
fn rebuilding_a_missing_edb_copies_the_pdb_history() {
    assert_rebuild_copies_history("exportLibrary.db");
}

/// Applies every fix the preview offers, in one pass, and returns the
/// preview it applied.
fn repair_all(backend: &BackendCommands, usb: &Path) -> RunUsbDiagnosticsData {
    let preview = preview_repair(backend, usb);
    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            unindexed_playlist_name: None,
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let data = repair.data.expect("repair data").data;
    assert!(data.failed_fixes.is_empty(), "{data:?}");
    preview
}

/// The path agreement check of the stick's diagnostics.
fn path_agreement(backend: &BackendCommands, usb: &Path) -> backend::models::DiagCheck {
    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    diagnostics
        .data
        .expect("diagnostics data")
        .data
        .section_groups
        .into_iter()
        .flat_map(|g| g.sections)
        .flat_map(|s| s.checks)
        .find(|c| c.label.contains("path agreement"))
        .expect("path agreement check")
}

/// A played track only the PDB has (its playlist removed, the eDB row gone):
/// diagnostics count it as a path the databases disagree on, the history
/// sync alone copies it to the eDB with its session, and one pass leaves
/// nothing to fix.
#[test]
fn history_sync_copies_a_played_track_only_the_pdb_has() {
    let (_root, backend, usb, _target, control) = setup_two_playlist_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let parsed = parse_pdb(&pdb_path).expect("parse PDB");
    let control_id = parsed
        .playlist_tree
        .iter()
        .find(|row| row.name == control)
        .expect("control playlist")
        .id;
    let played = parsed
        .playlist_entries
        .iter()
        .find(|e| e.playlist_id == control_id)
        .expect("control entry")
        .track_id;
    let played_path = parsed
        .tracks
        .iter()
        .find(|t| t.id == played)
        .expect("played track")
        .track_file_path
        .clone();
    common::append_history_to_pdb(&pdb_path, 1, &[played]);
    // Its playlist goes; the history keeps the track in both databases.
    let removed = backend.remove_usb_playlist_with_progress(
        RemoveUsbPlaylistRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: None,
            playlist_name: control.clone(),
        },
        |_, _, _| {},
    );
    assert!(removed.ok, "removal failed: {removed:?}");
    // Then the eDB loses its row.
    open_edb(&edb_path)
        .execute("DELETE FROM content WHERE path = ?1", [&played_path])
        .expect("drop the eDB row");

    let check = path_agreement(&backend, &usb);
    assert!(
        matches!(check.status, backend::models::DiagStatus::Warn),
        "{check:?}"
    );
    assert!(
        check.detail.contains("1 of them a played track"),
        "{check:?}"
    );

    let preview = repair_all(&backend, &usb);
    let offered = preview
        .found_fixes
        .iter()
        .map(|f| f.id.as_str())
        .collect::<Vec<_>>();
    assert!(offered.contains(&"sync_play_history"), "{offered:?}");
    assert!(
        !offered.contains(&"upgrade_export_data_to_strict_parity"),
        "the history sync copies played tracks without parity: {offered:?}"
    );

    let conn = open_edb(&edb_path);
    let content_id: i64 = conn
        .query_row(
            "SELECT content_id FROM content WHERE path = ?1",
            [&played_path],
            |row| row.get(0),
        )
        .expect("the played track is back in the eDB");
    let in_history: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM history_content WHERE content_id = ?1",
            [content_id],
            |row| row.get(0),
        )
        .expect("eDB history entry");
    assert_eq!(in_history, 1);
    let sessions = usb_history_sessions(&backend, &usb);
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert!(sessions[0].2, "in both databases: {sessions:?}");
    assert!(
        preview_repair(&backend, &usb).found_fixes.is_empty(),
        "one pass should leave nothing to fix"
    );
    assert!(
        matches!(
            path_agreement(&backend, &usb).status,
            backend::models::DiagStatus::Pass
        ),
        "the databases agree"
    );
}

/// A played track only the eDB has (a row of its own, in no playlist): the
/// history sync writes it to the PDB as a track row with no playlist entry,
/// then appends its session.
#[test]
fn history_sync_copies_a_played_track_only_the_edb_has() {
    let (_root, backend, usb, _target, _control) = setup_two_playlist_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&edb_path);
    let (source_id, source_path): (i64, String) = conn
        .query_row(
            "SELECT content_id, path FROM content ORDER BY content_id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("a track");
    let played_path = format!(
        "{}/Played Only.mp3",
        source_path.rsplit_once('/').expect("folder").0
    );
    fs::copy(
        usb.join(source_path.trim_start_matches('/')),
        usb.join(played_path.trim_start_matches('/')),
    )
    .expect("copy audio");
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE played AS SELECT * FROM content WHERE content_id = {source_id};
         UPDATE played SET content_id = 9001, path = '{played_path}', title = 'Played Only', \
             analysisDataFilePath = NULL;
         INSERT INTO content SELECT * FROM played;
         INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent)
           VALUES (1, 0, 'HISTORY 001', 0, 0);
         INSERT INTO history_content(history_id, content_id, sequenceNo) VALUES (1, 9001, 1);"
    ))
    .expect("seed an eDB-only played track");
    drop(conn);

    let check = path_agreement(&backend, &usb);
    assert!(
        check.detail.contains("1 of them a played track"),
        "{check:?}"
    );

    repair_all(&backend, &usb);

    let parsed = parse_pdb(&pdb_path).expect("parse PDB");
    let track = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == played_path)
        .expect("the played track has a PDB row");
    assert_eq!(track.title, "Played Only");
    assert!(
        !parsed
            .playlist_entries
            .iter()
            .any(|e| e.track_id == track.id),
        "in no playlist"
    );
    assert!(
        parsed
            .history_entries
            .iter()
            .any(|e| e.source_table == 12 && e.track_id == Some(track.id)),
        "the PDB's session lists it"
    );
    let sessions = usb_history_sessions(&backend, &usb);
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert!(sessions[0].2, "in both databases: {sessions:?}");
    assert_eq!(sessions[0].3.len(), 1);
    assert!(sessions[0].3[0].ends_with(&played_path), "{sessions:?}");
    let after = preview_repair(&backend, &usb);
    assert!(
        after.found_fixes.is_empty(),
        "one pass should leave nothing to fix: {:?} {:?}",
        after.found_fixes,
        after.detected_issues
    );
    assert_no_pdb_structural_repairs(&backend, &usb);
}

/// A FLAC played track only the eDB has, whose analysis lacks the FLAC seek
/// data: the preview offers the seek data for it, since the history sync
/// copies it to the PDB first, and one pass leaves nothing to fix. The FLAC
/// seek data is bookkeeping: the history sync's symptoms are the only ones,
/// and neither they nor Technical details name the seek data.
#[test]
fn copied_flac_played_track_gets_seek_data_in_the_same_pass() {
    let preview = assert_copied_played_track_fixed_in_one_pass(
        "formats/track_format_flac.flac",
        "flac",
        "add_missing_flac_seek_data",
    );
    assert!(
        !preview
            .summary
            .symptoms
            .iter()
            .any(|line| line.contains("FLAC")),
        "{:?}",
        preview.summary
    );
    let titles = preview
        .section_groups
        .iter()
        .flat_map(|group| &group.sections)
        .flat_map(|section| &section.checks)
        .map(|check| check.label.as_str())
        .collect::<Vec<_>>();
    assert!(
        !titles.iter().any(|name| name.contains("FLAC")),
        "{titles:?}"
    );
}

/// The same for an MP3: its empty seek index is one of the things "Update
/// Analysis Files From This App" fixes, which runs after the history sync.
#[test]
fn copied_mp3_played_track_gets_seek_data_in_the_same_pass() {
    assert_copied_played_track_fixed_in_one_pass(
        "embedded/track_embedded.mp3",
        "mp3",
        "update_app_analysis_files",
    );
}

/// A played track only the eDB has, at a new `.ext` path copied from
/// `audio`, with an app-made analysis without seek data: the preview offers
/// `seek_fix` with the history sync, and one pass leaves nothing to fix.
fn assert_copied_played_track_fixed_in_one_pass(
    audio: &str,
    ext: &str,
    seek_fix: &str,
) -> RunUsbDiagnosticsData {
    use backend::anlz::{build_anlz_dat_file, build_anlz_ext_file};

    let (_root, backend, usb, _target, _control) = setup_two_playlist_fixture([audio, audio]);
    let edb_path = vendor_db_dir(&usb).join("exportLibrary.db");
    let conn = open_edb(&edb_path);
    let (source_id, source_path): (i64, String) = conn
        .query_row(
            "SELECT content_id, path FROM content ORDER BY content_id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("a track");
    let played_path = format!(
        "{}/Played Only.{ext}",
        source_path.rsplit_once('/').expect("folder").0
    );
    fs::copy(
        usb.join(source_path.trim_start_matches('/')),
        usb.join(played_path.trim_start_matches('/')),
    )
    .expect("copy audio");
    // Its own analysis, without the FLAC seek data.
    let anlz_rel = "/PIONEER/USBANLZ/P0FF/0000F001/ANLZ0000.DAT";
    let dat_path = usb.join(anlz_rel.trim_start_matches('/'));
    fs::create_dir_all(dat_path.parent().expect("bundle dir")).expect("bundle dir");
    let waveform = flat_waveform(400, 128);
    fs::write(
        &dat_path,
        build_anlz_dat_file(&waveform, &played_path, Some(120.0), 200_000, None, &[]),
    )
    .expect("write DAT");
    fs::write(
        dat_path.with_extension("EXT"),
        build_anlz_ext_file(&waveform, &played_path, Some(120.0), 200_000, None, &[]),
    )
    .expect("write EXT");
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE played AS SELECT * FROM content WHERE content_id = {source_id};
         UPDATE played SET content_id = 9001, path = '{played_path}', title = 'Played Only', \
           analysisDataFilePath = '{anlz_rel}';
         INSERT INTO content SELECT * FROM played;
         INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent)
           VALUES (1, 0, 'HISTORY 001', 0, 0);
         INSERT INTO history_content(history_id, content_id, sequenceNo) VALUES (1, 9001, 1);"
    ))
    .expect("seed an eDB-only played FLAC track");
    drop(conn);

    let preview = repair_all(&backend, &usb);
    let offered = preview
        .found_fixes
        .iter()
        .map(|f| f.id.as_str())
        .collect::<Vec<_>>();
    assert!(offered.contains(&"sync_play_history"), "{offered:?}");
    assert!(
        offered.contains(&seek_fix),
        "the copied track's seek data is offered with it: {offered:?}"
    );
    let parsed = parse_pdb(&vendor_db_dir(&usb).join("export.pdb")).expect("parse PDB");
    assert!(
        parsed
            .tracks
            .iter()
            .any(|t| t.track_file_path == played_path),
        "the played track is in the PDB"
    );
    let after = preview_repair(&backend, &usb);
    assert!(
        after.found_fixes.is_empty(),
        "one pass should leave nothing to fix: {:?} {:?}",
        after.found_fixes,
        after.detected_issues
    );
    preview
}

/// A database-only job carries no audio, so the repair must neither report
/// the audio as missing nor stop applying the database fixes.
#[test]
fn database_only_repair_skips_the_audio_detectors() {
    let (_root, backend, usb, _playlist_name) = setup_clean_strict_parity_fixture();
    let pdb_path = vendor_db_dir(&usb).join("export.pdb");
    let _ = fs::remove_dir_all(vendor_db_dir(&usb).join("backups"));
    write_pdb_header_compatibility_value(&pdb_path, 7);
    let usb_root = usb.to_string_lossy().to_string();

    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb_root.clone()),
            db_only: true,
        },
        |_, _, _| {},
    );
    assert!(diagnostics.ok, "diagnostics failed: {diagnostics:?}");
    let diagnostics_data = diagnostics.data.expect("diagnostics data");
    assert!(
        !diagnostics_data
            .data
            .section_groups
            .iter()
            .any(|group| group.title == "Partitions & filesystem"),
        "a database-only job has no drive to check: {:?}",
        diagnostics_data.data.section_groups
    );
    // The database checks are untouched.
    assert!(
        diagnostics_data
            .data
            .pdb_integrity
            .checks
            .iter()
            .any(|c| c.label == "PDB header compatibility"),
        "the database checks still run"
    );

    let repair = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_root.clone()),
            unindexed_playlist_name: None,
            db_only: true,
        },
        |_, _, _| {},
    );
    assert!(repair.ok, "repair failed: {repair:?}");
    let repair_data = repair.data.expect("repair data");
    assert!(
        repair_data
            .data
            .applied_fixes
            .iter()
            .any(|line| line.contains("Repair PDB Header Compatibility Field")),
        "the database fix still applies: {repair_data:?}"
    );
    let audio_entries = |lines: &[String]| {
        lines
            .iter()
            .filter(|line| line.to_lowercase().contains("audio"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(
        audio_entries(&repair_data.data.detected_issues).is_empty(),
        "no audio issues in a database-only job: {:?}",
        repair_data.data.detected_issues
    );
    assert!(
        repair_data.data.unsupported_items.is_empty(),
        "nothing to hand back in a database-only job: {:?}",
        repair_data.data.unsupported_items
    );
    let after = repair_data.data.diagnostics.expect("post-check");
    assert!(
        !after
            .summary
            .attention
            .iter()
            .any(|line| line.to_lowercase().contains("audio")),
        "no audio attention: {:?}",
        after.summary.attention
    );
}
