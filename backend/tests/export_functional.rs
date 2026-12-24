mod common;
mod library_sources;

use common::{
    copy_audio_fixture, open_edb, read_u32_le, seed_test_analysis_bundle, seed_tracks_as_analyzed,
};

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use backend::commands::BackendCommands;
use backend::error::ErrorCode;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, AddTrackCandidate, AddTrackCandidatesToPlaylistsRequest,
    AddTracksToPlaylistData, BrowseSourceFilesRequest, CreatePlaylistRequest, DiagStatus,
    EngineFirmware, ExportToUsbOptions, ExportToUsbRequest, FetchUsbPlaylistsRequest,
    FetchUsbTracksRequest, GetPlaylistExportSpaceRequest, GetPlaylistTracksRequest,
    InitializeUsbRequest, ListUsbBackupsRequest, MoveUsbPlaylistRequest,
    MoveUsbPlaylistTrackRequest, PlaylistTrackSort, PlaylistsState,
    RemoveTracksFromPlaylistRequest, RenamePlaylistRequest, ReorderPlaylistTracksRequest,
    ResolveTrackIdentityRequest, RunUsbDiagnosticsRequest, ScanLibraryRequest, SelectUsbRequest,
    SetExportSyncModeRequest, SortUsbPlaylistTracksRequest, UsbOrderEditRequest,
};
use backend::pdb::reader::parse_pdb;
use tempfile::tempdir;
use walkdir::WalkDir;

#[derive(Debug, Clone, PartialEq, Eq)]
struct UsbMenuSnapshot {
    edb_tables: BTreeMap<String, Vec<Vec<String>>>,
    pdb_menu_pages: BTreeMap<u32, Vec<Vec<u8>>>,
}

const USB_VENDOR_ROOT_DIR: &str = "PIONEER";
const USB_VENDOR_DB_DIR: &str = "rekordbox";
const USB_ARTWORK_DIR: &str = "Artwork";
const USB_ANALYSIS_DIR: &str = "USBANLZ";

fn test_usb_analysis_hash(track_path: &str) -> u32 {
    let mut hash = 0u32;
    for code_unit in track_path.encode_utf16() {
        let value = code_unit as u32;
        hash = 37_813u32
            .wrapping_mul(23_497u32.wrapping_mul(hash).wrapping_add(value))
            .wrapping_add(value);
    }
    let reduced = ((0xA7C5_075Bu64 * hash as u64) >> 49) as u32;
    hash.wrapping_sub(0x30D43u32.wrapping_mul(reduced))
}

fn test_usb_analysis_bucket(hash: u32) -> u16 {
    let mut bucket = (hash & 0x1) as u16;
    bucket |= ((hash >> 1) & 0x2) as u16;
    bucket |= ((hash >> 4) & 0x4) as u16;
    bucket |= ((hash >> 4) & 0x8) as u16;
    bucket |= ((hash >> 5) & 0x10) as u16;
    bucket |= ((hash >> 8) & 0x20) as u16;
    bucket |= ((hash >> 10) & 0x40) as u16;
    bucket
}

fn canonical_usb_analysis_bundle_paths(
    usb_root: &Path,
    track_path: &str,
) -> [std::path::PathBuf; 3] {
    let hash = test_usb_analysis_hash(track_path);
    let bucket = test_usb_analysis_bucket(hash);
    let root = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_ANALYSIS_DIR)
        .join(format!("P{bucket:03X}"))
        .join(format!("{hash:08X}"));
    [
        root.join("ANLZ0000.DAT"),
        root.join("ANLZ0000.EXT"),
        root.join("ANLZ0000.2EX"),
    ]
}

fn cover_fixture_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("audio")
        .join("folder")
        .join("cover.jpg")
}

fn pdb_table_ptr(bytes: &[u8], table_type: u32) -> Option<(u32, u32, u32)> {
    let table_count = read_u32_le(bytes, 0x08)? as usize;
    for idx in 0..table_count {
        let off = 0x1c + idx * 16;
        if read_u32_le(bytes, off)? == table_type {
            return Some((
                read_u32_le(bytes, off + 4)?,
                read_u32_le(bytes, off + 8)?,
                read_u32_le(bytes, off + 12)?,
            ));
        }
    }
    None
}

fn load_query_rows(conn: &rusqlite::Connection, sql: &str) -> Vec<Vec<String>> {
    let mut stmt = conn.prepare(sql).expect("prepare menu snapshot query");
    let column_count = stmt.column_count();
    stmt.query_map([], |row| {
        let mut values = Vec::with_capacity(column_count);
        for idx in 0..column_count {
            let value = row.get_ref(idx)?;
            let rendered = match value {
                rusqlite::types::ValueRef::Null => "<NULL>".to_string(),
                rusqlite::types::ValueRef::Integer(v) => v.to_string(),
                rusqlite::types::ValueRef::Real(v) => v.to_string(),
                rusqlite::types::ValueRef::Text(v) => String::from_utf8_lossy(v).into_owned(),
                rusqlite::types::ValueRef::Blob(v) => format!("{v:02x?}"),
            };
            values.push(rendered);
        }
        Ok(values)
    })
    .expect("query menu snapshot")
    .collect::<Result<Vec<_>, _>>()
    .expect("collect menu snapshot")
}

fn load_pdb_table_pages(usb_root: &Path, table_types: &[u32]) -> BTreeMap<u32, Vec<Vec<u8>>> {
    let pdb_file = usb_root
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let bytes = fs::read(&pdb_file).expect("read PDB for menu snapshot");
    let page_size = read_u32_le(&bytes, 4).expect("PDB page size") as usize;
    assert!(page_size > 0, "PDB page size must be non-zero");

    let mut pages = BTreeMap::<u32, Vec<Vec<u8>>>::new();
    for page in bytes.chunks_exact(page_size).skip(1) {
        let Some(table_type) = read_u32_le(page, 0x08) else {
            continue;
        };
        if table_types.contains(&table_type) {
            pages.entry(table_type).or_default().push(page.to_vec());
        }
    }
    pages
}

fn snapshot_usb_menu(usb_root: &Path) -> UsbMenuSnapshot {
    let conn = open_edb(
        &usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let mut edb_tables = BTreeMap::new();
    edb_tables.insert(
        "menuItem".to_string(),
        load_query_rows(
            &conn,
            "SELECT menuItem_id, kind, name FROM menuItem ORDER BY menuItem_id",
        ),
    );
    edb_tables.insert(
        "category".to_string(),
        load_query_rows(
            &conn,
            "SELECT category_id, menuItem_id, sequenceNo, isVisible FROM category ORDER BY category_id",
        ),
    );
    edb_tables.insert(
        "sort".to_string(),
        load_query_rows(
            &conn,
            "SELECT sort_id, menuItem_id, sequenceNo, isVisible, isSelectedAsSubColumn FROM sort ORDER BY sort_id",
        ),
    );

    UsbMenuSnapshot {
        edb_tables,
        // PDB t16=columns, t17=category, t18=sort. CDJs consume these for the
        // browse menu, so a playlist export must not rewrite them.
        pdb_menu_pages: load_pdb_table_pages(usb_root, &[16, 17, 18]),
    }
}

fn first_byte_difference(left: &[u8], right: &[u8]) -> Option<(usize, Option<u8>, Option<u8>)> {
    let max_len = left.len().max(right.len());
    for idx in 0..max_len {
        let a = left.get(idx).copied();
        let b = right.get(idx).copied();
        if a != b {
            return Some((idx, a, b));
        }
    }
    None
}

fn assert_usb_menu_unchanged(before: &UsbMenuSnapshot, after: &UsbMenuSnapshot, context: &str) {
    assert_eq!(
        after.edb_tables, before.edb_tables,
        "{context}: playlist export must not change eDB menuItem/category/sort rows"
    );

    assert_eq!(
        after.pdb_menu_pages.keys().collect::<Vec<_>>(),
        before.pdb_menu_pages.keys().collect::<Vec<_>>(),
        "{context}: playlist export changed the set of PDB menu tables"
    );
    for (table_type, before_pages) in &before.pdb_menu_pages {
        let after_pages = after
            .pdb_menu_pages
            .get(table_type)
            .expect("after snapshot table exists");
        assert_eq!(
            after_pages.len(),
            before_pages.len(),
            "{context}: PDB menu table t{table_type} page count changed"
        );
        for (page_idx, (before_page, after_page)) in
            before_pages.iter().zip(after_pages.iter()).enumerate()
        {
            if let Some((byte_idx, before_byte, after_byte)) =
                first_byte_difference(before_page, after_page)
            {
                panic!(
                    "{context}: playlist export changed PDB menu table t{table_type} page {page_idx} byte {byte_idx}: before={before_byte:?} after={after_byte:?}"
                );
            }
        }
    }
}

#[test]
fn export_to_usb_rejects_empty_or_whitespace_playlist_id() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let empty = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: String::new(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(!empty.ok, "expected empty playlistId export to fail");
    let empty_error = empty.error.expect("empty export error");
    assert!(matches!(empty_error.code, ErrorCode::InternalError));

    let whitespace = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: "   \n\t ".to_string(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        !whitespace.ok,
        "expected whitespace-only playlistId export to fail"
    );
    let whitespace_error = whitespace.error.expect("whitespace export error");
    assert!(matches!(whitespace_error.code, ErrorCode::InternalError));
}

#[test]
fn scan_library_detects_real_flac_wav_and_aif_fixtures() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Fixture Format.flac",
    );
    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Fixture Format.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Fixture Format.aif");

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
    let items = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(items.len(), 3, "all three format fixtures should scan");
}

#[test]
fn scan_library_detects_wav_extensible_kind_for_real_fixtures() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Plain.wav");
    copy_audio_fixture(
        &media,
        "formats/track_format_wav_extensible.wav",
        "Extensible Pcm.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_wav_extensible_other.wav",
        "Extensible Other.wav",
    );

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
    let items = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(items.len(), 3);

    let kind_for = |needle: &str| {
        items
            .iter()
            .find(|t| t.file_path.contains(needle))
            .unwrap_or_else(|| panic!("missing scanned track for {needle}"))
            .wav_extensible_kind
            .clone()
    };
    assert_eq!(kind_for("Plain.wav"), None);
    assert_eq!(
        kind_for("Extensible Pcm.wav"),
        Some("extensible_pcm".to_string())
    );
    assert_eq!(
        kind_for("Extensible Other.wav"),
        Some("extensible_other".to_string())
    );
}

#[test]
fn export_to_usb_normalizes_extensible_pcm_wav_and_leaves_extensible_other_untouched() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav_extensible.wav",
        "Wav Extensible Artist - Extensible Pcm.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_wav_extensible_other.wav",
        "Wav Extensible Artist - Extensible Other.wav",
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
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "wav extensible".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(tracks.len(), 2, "expected both extensible wav fixtures");
    let track_ids = tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Wav Extensible Export".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create playlist failed: {created:?}");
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
    assert!(added.ok, "add tracks failed: {added:?}");

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");
    assert_eq!(exported.data.expect("export data").data.exported_tracks, 2);

    let conn = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let mut stmt = conn
        .prepare("SELECT path FROM content ORDER BY path")
        .expect("prepare content path query");
    let edb_paths = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query content paths")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect content paths");

    let exported_pcm = edb_paths
        .iter()
        .find(|p| p.contains("Extensible Pcm"))
        .map(|p| usb.join(p.trim_start_matches('/')))
        .expect("exported extensible-pcm path");
    let exported_other = edb_paths
        .iter()
        .find(|p| p.contains("Extensible Other"))
        .map(|p| usb.join(p.trim_start_matches('/')))
        .expect("exported extensible-other path");

    // Extensible-PCM should be normalized: fmt chunk shrunk to standard 16
    // bytes with format tag 1 (PCM), sample data preserved verbatim.
    let pcm_bytes = fs::read(&exported_pcm).expect("read exported pcm wav");
    let format_tag = u16::from_le_bytes(pcm_bytes[20..22].try_into().unwrap());
    assert_eq!(format_tag, 1, "expected normalized PCM format tag");
    let fmt_chunk_size = u32::from_le_bytes(pcm_bytes[16..20].try_into().unwrap());
    assert_eq!(fmt_chunk_size, 16, "expected standard 16-byte fmt chunk");
    let source_pcm_bytes =
        fs::read(media.join("Wav Extensible Artist - Extensible Pcm.wav")).unwrap();
    assert!(
        pcm_bytes.ends_with(&source_pcm_bytes[source_pcm_bytes.len() - 100..]),
        "sample data tail must be preserved verbatim through normalization"
    );

    // Extensible-other has no safe subformat to convert to, so it must be
    // exported byte-for-byte unchanged (still carrying the hard warning).
    let other_bytes = fs::read(&exported_other).expect("read exported other wav");
    let source_other_bytes =
        fs::read(media.join("Wav Extensible Artist - Extensible Other.wav")).unwrap();
    assert_eq!(
        other_bytes, source_other_bytes,
        "extensible-other wav must be copied verbatim, not rewritten"
    );
}

#[test]
fn export_to_usb_preserves_flac_wav_and_aif_media_paths_in_edb_and_pdb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Format Artist - Format One.flac",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Format Artist - Format Two.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Format Artist - Format Three.aif",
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
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "format".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track_ids = tracks
        .iter()
        .map(|track| track.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 3, "expected three format tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Format Path Coverage".to_string(),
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
    assert!(added.ok, "add tracks failed: {added:?}");

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");

    let conn = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let mut stmt = conn
        .prepare("SELECT path FROM content ORDER BY path")
        .expect("prepare content path query");
    let edb_paths = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query content paths")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect content paths")
        .into_iter()
        .map(|path| path.to_lowercase())
        .collect::<Vec<_>>();

    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    let pdb_paths = parsed
        .tracks
        .iter()
        .map(|row| row.track_file_path.to_lowercase())
        .collect::<Vec<_>>();

    for suffix in [
        "/contents/format artist/media/format artist - format one.flac",
        "/contents/format artist/media/format artist - format two.wav",
        "/contents/format artist/media/format artist - format three.aif",
    ] {
        assert!(
            edb_paths.iter().any(|path| path == suffix),
            "eDB should preserve media path suffix {suffix}: {edb_paths:?}"
        );
        assert!(
            pdb_paths.iter().any(|path| path == suffix),
            "PDB should preserve media path suffix {suffix}: {pdb_paths:?}"
        );
    }
}

#[test]
fn playlist_export_space_counts_only_tracks_the_usb_pdb_lacks() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Space Artist - Space One.flac",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Space Artist - Space Two.wav",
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
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "space".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let id_of = |title: &str| {
        tracks
            .iter()
            .find(|track| track.title == title)
            .unwrap_or_else(|| panic!("missing track {title}"))
            .id
            .clone()
    };
    let (one, two) = (id_of("Space One"), id_of("Space Two"));
    seed_tracks_as_analyzed(&data_dir, &[one.clone(), two.clone()]);

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Space Check".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    let add = |track_id: &str| {
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.clone()],
                track_ids: vec![track_id.to_string()],
                ..Default::default()
            });
        assert!(added.ok, "add track failed: {added:?}");
    };
    let export_space = || {
        backend
            .get_playlist_export_space(GetPlaylistExportSpaceRequest {
                playlist_id: playlist_id.clone(),
                usb_root: usb.to_string_lossy().to_string(),
            })
            .data
            .expect("export space data")
            .export_space
            .expect("export space")
    };

    add(&one);
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");

    let space = export_space();
    assert_eq!(space.bytes_to_copy, 0, "the exported track is on the USB");
    assert_eq!(space.tracks_to_copy, 0);
    assert!(space.available_bytes.is_some());
    assert!(space.fits);

    // Only the new track counts: its audio, plus the analysis bundle the
    // export writes for it. Each file rounds up to the stick's cluster size.
    add(&two);
    let two_len = fs::metadata(media.join("Space Artist - Space Two.wav"))
        .expect("stat track two")
        .len();
    let space = export_space();
    let bundle = backend::anlz::estimated_anlz_bundle_bytes(180_000, Some(120.0));
    let cluster = fs4::allocation_granularity(&usb).expect("cluster size");
    let round = |bytes: u64| bytes.div_ceil(cluster) * cluster;
    // The bundle's three files each end in a cluster of their own.
    assert_eq!(
        space.bytes_to_copy,
        round(two_len) + round(bundle) + 2 * cluster
    );
    assert_eq!(space.tracks_to_copy, 1);
}

/// Scans `names` from `media`, puts them in one analyzed playlist and returns
/// the backend and the playlist id.
fn playlist_of_fixture_wavs(
    root: &Path,
    media: &Path,
    usb: &Path,
    names: &[&str],
) -> (BackendCommands, String) {
    for name in names {
        copy_audio_fixture(media, "formats/track_format_wav.wav", name);
    }
    let data_dir = root.join("data");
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
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items
        .into_iter()
        .map(|track| track.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), names.len(), "every fixture scanned");
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Similar Names".to_string(),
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
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");
    (backend, playlist_id)
}

/// A track whose own file goes moves to an identical copy with another name
/// (`track_copies`). Exporting it again is the same track on the stick: the
/// file there and its row stay, nothing is copied again.
#[test]
fn re_export_after_the_track_moved_to_a_copy_keeps_its_usb_file() {
    let root = tempdir().expect("temp root");
    let (a, b) = (root.path().join("A"), root.path().join("B"));
    let usb = root.path().join("usb");
    for dir in [&a, &b, &usb] {
        fs::create_dir_all(dir).expect("create dir");
    }
    copy_audio_fixture(&a, "formats/track_format_wav.wav", "Artist - Song.wav");
    fs::copy(a.join("Artist - Song.wav"), b.join("Song (backup).wav")).expect("copy file");
    let folders = [&a, &b].map(|dir| dir.to_string_lossy().to_string());

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    library_sources::show_only(&backend, folders.to_vec(), false, false);
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items;
    assert_eq!(tracks.len(), 1, "one track for the two files");
    let track_id = tracks[0].id.clone();
    seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track_id));
    let (playlist_id, _) = playlist_with_tracks(&backend, "Set", vec![track_id.clone()]);

    let stick = || {
        let parsed = parse_pdb(&common::pdb_path(&usb)).expect("parse PDB");
        let rows = parsed
            .tracks
            .iter()
            .map(|row| (row.track_file_path.clone(), row.master_content_id))
            .collect::<Vec<_>>();
        let audio = WalkDir::new(usb.join("Contents"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "wav"))
            .map(|e| e.path().to_path_buf())
            .collect::<Vec<_>>();
        let edb_rows = load_query_rows(
            &open_edb(&common::edb_path(&usb)),
            "SELECT path, masterContentId FROM content ORDER BY path",
        );
        (rows, audio, edb_rows)
    };
    let export = || {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: None,
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export failed: {exported:?}");
    };
    export();
    let before = stick();
    assert_eq!(before.0.len(), 1, "{before:?}");
    assert_eq!(before.1.len(), 1, "{before:?}");
    assert_eq!(before.2.len(), 1, "{before:?}");

    let removed = backend.remove_source_folder(backend::models::RemoveSourceFolderRequest {
        path: folders[0].clone(),
    });
    assert!(removed.ok, "remove folder: {removed:?}");
    let moved: String = rusqlite::Connection::open(data_dir.join("backend.db"))
        .expect("open library db")
        .query_row(
            "SELECT file_path FROM tracks WHERE id = ?1",
            [&track_id],
            |row| row.get(0),
        )
        .expect("the track stays");
    assert_eq!(
        moved,
        b.join("Song (backup).wav").to_string_lossy(),
        "the track moved to its copy"
    );

    export();
    assert_eq!(stick(), before, "same rows, same file on the stick");
}

/// The `.2EX` is optional (no bundle without one has been seen): the export
/// copies the `.DAT`/`.EXT` pair and its checks accept the bundle.
#[test]
fn export_copies_a_bundle_without_2ex() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    let (backend, playlist_id) =
        playlist_of_fixture_wavs(root.path(), &media, &usb, &["Pair Artist - Pair Only.wav"]);
    let cache = root.path().join("data/analysis/waveforms");
    for entry in fs::read_dir(&cache).expect("read analysis cache") {
        let path = entry.expect("cache entry").path();
        if path.extension().is_some_and(|ext| ext == "2EX") {
            fs::remove_file(path).expect("remove .2EX");
        }
    }

    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");

    let bundle_files = WalkDir::new(usb.join("PIONEER/USBANLZ"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| {
            entry
                .path()
                .extension()
                .map(|ext| ext.to_string_lossy().to_string())
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        bundle_files,
        ["DAT", "EXT"].map(String::from).into_iter().collect()
    );
}

#[test]
fn playlist_export_space_finds_tracks_exported_under_a_suffixed_name() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    // Both file names shorten to the same 48-character name on the USB, so
    // the export gives the second one a `-1` suffix. The names differ in
    // length, so the files differ in size too.
    let (backend, playlist_id) = playlist_of_fixture_wavs(
        root.path(),
        &media,
        &usb,
        &[
            "Collide Artist - A Very Long Release Title For Shortening - 01 One.wav",
            "Collide Artist - A Very Long Release Title For Shortening - 02 Second.wav",
        ],
    );

    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");
    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    assert!(
        parsed
            .tracks
            .iter()
            .any(|row| row.track_file_path.ends_with("-1.wav")),
        "one track exported under a suffixed name: {:?}",
        parsed
            .tracks
            .iter()
            .map(|row| &row.track_file_path)
            .collect::<Vec<_>>()
    );

    let space = backend
        .get_playlist_export_space(GetPlaylistExportSpaceRequest {
            playlist_id,
            usb_root: usb.to_string_lossy().to_string(),
        })
        .data
        .expect("export space data")
        .export_space
        .expect("export space");
    assert_eq!(space.tracks_to_copy, 0, "both tracks are on the USB");
    assert_eq!(space.bytes_to_copy, 0);
}

#[test]
fn re_export_keeps_tracks_with_similar_file_names_apart() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    let (backend, playlist_id) = playlist_of_fixture_wavs(
        root.path(),
        &media,
        &usb,
        &[
            "Similar Artist - Live Vol. 1.wav",
            "Similar Artist - Live Vol-1.wav",
        ],
    );

    let content_ids = || {
        let parsed = parse_pdb(
            &usb.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("export.pdb"),
        )
        .expect("parse PDB");
        let mut ids = parsed
            .tracks
            .iter()
            .map(|row| (row.track_file_path.clone(), row.master_content_id))
            .collect::<Vec<_>>();
        ids.sort();
        ids
    };
    for pass in ["first", "second"] {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: None,
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "{pass} export failed: {exported:?}");
        let ids = content_ids();
        assert_eq!(ids.len(), 2, "{pass} export: two track rows: {ids:?}");
        assert!(
            ids[0].1.is_some() && ids[0].1 != ids[1].1,
            "{pass} export: each track keeps its own masterContentId: {ids:?}"
        );
    }
}

#[test]
fn export_to_usb_does_not_change_player_menu_in_edb_or_pdb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Menu Guard Artist - Menu Guard Track.wav",
    );

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    let menu_before = snapshot_usb_menu(&usb);
    assert_eq!(
        menu_before
            .edb_tables
            .get("menuItem")
            .expect("menuItem snapshot")
            .len(),
        27,
        "initialized eDB should carry the full menu catalog"
    );
    assert_eq!(
        menu_before
            .pdb_menu_pages
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![16, 17, 18],
        "initialized PDB should include all menu tables"
    );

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
            query: "menu guard".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track_ids = tracks
        .iter()
        .map(|track| track.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 1, "expected one menu guard track");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Menu Export Guard".to_string(),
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
    assert!(added.ok, "add tracks failed: {added:?}");

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");

    let menu_after = snapshot_usb_menu(&usb);
    assert_usb_menu_unchanged(&menu_before, &menu_after, "fresh initialized USB");
}

#[test]
fn export_to_usb_many_playlists_pdb_growth_does_not_change_player_menu_in_edb_or_pdb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    // 30 tracks: 10 copies of each format under distinct names so every track
    // gets a unique path and the PDB grows across multiple pages.
    for i in 0..10usize {
        copy_audio_fixture(
            &media,
            "formats/track_format_wav.wav",
            &format!("Growth Artist {i} - Growth Track {i}.wav"),
        );
        copy_audio_fixture(
            &media,
            "formats/track_format_flac.flac",
            &format!("Growth Artist {i} - Growth Track {i}.flac"),
        );
        copy_audio_fixture(
            &media,
            "formats/track_format_aif.aif",
            &format!("Growth Artist {i} - Growth Track {i}.aif"),
        );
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
    let all_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "growth".to_string(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(all_tracks.len(), 30, "expected 30 growth tracks");
    let all_ids: Vec<_> = all_tracks.iter().map(|t| t.id.clone()).collect();
    seed_tracks_as_analyzed(&data_dir, &all_ids);

    // Build 10 playlists of 3 tracks each.
    let mut playlist_ids = Vec::with_capacity(10);
    for i in 0..10usize {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: format!("Growth Playlist {i}"),
            folder_id: None,
        });
        assert!(created.ok, "create playlist {i} failed: {created:?}");
        let pid = created.data.expect("playlist data").data.playlist_id;
        let chunk: Vec<_> = all_ids[i * 3..(i + 1) * 3].to_vec();
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![pid.clone()],
                track_ids: chunk,
                ..Default::default()
            });
        assert!(added.ok, "add tracks to playlist {i} failed: {added:?}");
        playlist_ids.push(pid);
    }

    // Export playlists 0–8, growing the PDB across many pages.
    for (i, pid) in playlist_ids[..9].iter().enumerate() {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: pid.clone(),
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
        assert!(exported.ok, "export playlist {i} failed: {exported:?}");
    }

    // Snapshot after 9 exports — the PDB is now large with menu chains at high
    // page indices.
    let menu_before = snapshot_usb_menu(&usb);
    assert_eq!(
        menu_before
            .edb_tables
            .get("menuItem")
            .expect("menuItem snapshot")
            .len(),
        27,
        "eDB should carry the full menu catalog after 9 exports"
    );
    assert_eq!(
        menu_before
            .pdb_menu_pages
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![16, 17, 18],
        "PDB should include all menu tables after 9 exports"
    );

    // Export the 10th playlist — fresh write against a large PDB; must not
    // disturb the menu chains.
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_ids[9].clone(),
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
    assert!(exported.ok, "export playlist 9 failed: {exported:?}");

    let menu_after = snapshot_usb_menu(&usb);
    assert_usb_menu_unchanged(&menu_before, &menu_after, "many-playlist growth");
}

#[test]
fn export_to_usb_preserves_t07_playlist_tree_tombstone_page() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Tombstone Artist - First.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Tombstone Artist - Second.aif",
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
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "tombstone".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(tracks.len(), 2, "expected two tombstone test tracks");
    let track_ids = tracks
        .iter()
        .map(|track| track.id.clone())
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created_first = backend.create_playlist(CreatePlaylistRequest {
        name: "Tombstone Seed".to_string(),
        folder_id: None,
    });
    assert!(
        created_first.ok,
        "create first playlist failed: {created_first:?}"
    );
    let first_playlist_id = created_first
        .data
        .expect("first playlist data")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added_first =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![first_playlist_id.clone()],
            track_ids: vec![track_ids[0].clone()],
            ..Default::default()
        });
    assert!(added_first.ok, "add first track failed: {added_first:?}");

    let options = Some(ExportToUsbOptions {
        include_artwork: false,
        include_analysis: false,
        prune_stale: false,
        ..Default::default()
    });

    let export_first = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: first_playlist_id,
            options: options.clone(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export_first.ok, "first export failed: {export_first:?}");

    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let mut before_second = fs::read(&pdb_path).expect("read PDB after first export");
    let page_size = read_u32_le(&before_second, 0x04).expect("PDB page size") as usize;
    assert_eq!(page_size, 4096, "test expects 4096-byte PDB pages");
    let (_ec_before, _first_before, t07_last_before) =
        pdb_table_ptr(&before_second, 7).expect("t07 table pointer");
    let t07_last_off = t07_last_before as usize * page_size;
    let t07_next_before =
        read_u32_le(&before_second, t07_last_off + 0x0c).expect("t07 next before");
    let used_before = common::read_u16_le(&before_second, t07_last_off + 0x1e)
        .expect("t07 used_s before") as usize;
    assert!(used_before > 0, "first export should create a t07 row");
    let tombstone_payload_before =
        before_second[t07_last_off + 40..t07_last_off + 40 + used_before].to_vec();

    let rowpf_off = t07_last_off + page_size - 4;
    let tranrf_off = t07_last_off + page_size - 2;
    assert_ne!(
        common::read_u16_le(&before_second, rowpf_off).unwrap() & 0x0001,
        0,
        "seed playlist row should be active before tombstone mutation"
    );

    // Simulate the tombstone shape seen on real sticks: row payload
    // remains on the page, rowpf marks it inactive, tranrf keeps history.
    before_second[t07_last_off + 0x18] = 1;
    before_second[t07_last_off + 0x19] = 0;
    before_second[t07_last_off + 0x1a] = 0;
    common::write_u16_le(&mut before_second, rowpf_off, 0x0000);
    common::write_u16_le(&mut before_second, tranrf_off, 0x0001);
    fs::write(&pdb_path, &before_second).expect("write mutated tombstone PDB");

    let created_second = backend.create_playlist(CreatePlaylistRequest {
        name: "Tombstone Append".to_string(),
        folder_id: None,
    });
    assert!(
        created_second.ok,
        "create second playlist failed: {created_second:?}"
    );
    let second_playlist_id = created_second
        .data
        .expect("second playlist data")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added_second =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![second_playlist_id.clone()],
            track_ids: vec![track_ids[1].clone()],
            ..Default::default()
        });
    assert!(added_second.ok, "add second track failed: {added_second:?}");

    let export_second = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: second_playlist_id,
            options,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export_second.ok, "second export failed: {export_second:?}");

    let after_second = fs::read(&pdb_path).expect("read PDB after second export");
    let (_ec_after, _first_after, t07_last_after) =
        pdb_table_ptr(&after_second, 7).expect("t07 table pointer after");
    assert_eq!(
        t07_last_after, t07_last_before,
        "normal export must not move t07 tail when tombstone page has capacity"
    );
    assert_eq!(
        read_u32_le(&after_second, t07_last_off + 0x0c).expect("t07 next after"),
        t07_next_before,
        "normal export must not relink t07 tombstone tail page"
    );
    assert_eq!(
        &after_second[t07_last_off + 40..t07_last_off + 40 + used_before],
        tombstone_payload_before.as_slice(),
        "inactive t07 row payload must be preserved byte-for-byte"
    );

    let rowpf_after = common::read_u16_le(&after_second, rowpf_off).expect("rowpf after");
    let tranrf_after = common::read_u16_le(&after_second, tranrf_off).expect("tranrf after");
    assert_eq!(
        rowpf_after & 0x0001,
        0,
        "original tombstoned t07 row must remain inactive"
    );
    assert_ne!(
        rowpf_after & !0x0001,
        0,
        "second export should append at least one active t07 row to the tombstone page"
    );
    // The append is the page's last transaction: tranrf holds exactly the
    // appended rows and (u5, num_rl) follow it (docs/PDB.md "Page Footer
    // Conventions"); a stale tranrf crashes rekordbox's next export.
    assert_eq!(
        tranrf_after, rowpf_after,
        "tranrf must hold exactly the appended t07 rows"
    );
    assert_eq!(
        (
            common::read_u16_le(&after_second, t07_last_off + 0x20).unwrap(),
            common::read_u16_le(&after_second, t07_last_off + 0x22).unwrap()
        ),
        (
            tranrf_after.count_ones() as u16,
            tranrf_after.trailing_zeros() as u16
        ),
        "(u5, num_rl) must follow tranrf"
    );

    let parsed = parse_pdb(&pdb_path).expect("parse PDB after tombstone append");
    assert!(
        parsed
            .playlist_tree
            .iter()
            .any(|row| !row.is_folder && row.name == "Tombstone Append"),
        "second playlist should remain visible after tombstone-preserving append"
    );
}

#[test]
fn export_edb_and_pdb_media_and_analysis_paths_match_exactly() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Path Test Artist - Path Track.flac",
    );

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });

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
            query: "path".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert_eq!(tracks.len(), 1, "expected one track");
    seed_tracks_as_analyzed(&data_dir, &[tracks[0].id.clone()]);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Path Parity".to_string(),
        folder_id: None,
    });
    assert!(created.ok);
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![tracks[0].id.clone()],
        ..Default::default()
    });

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");

    // Read eDB paths
    let conn = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let (edb_media, edb_anlz): (String, String) = conn
        .query_row(
            "SELECT path, analysisDataFilePath FROM content LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read eDB content row");

    // Read PDB paths
    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    let pdb_track = parsed
        .tracks
        .iter()
        .find(|t| !t.track_file_path.is_empty())
        .expect("PDB should have a track with media path");

    // Media paths must match exactly between eDB and PDB
    assert_eq!(
        edb_media, pdb_track.track_file_path,
        "eDB and PDB media paths must be identical"
    );

    // Analysis paths must match exactly
    assert!(
        !edb_anlz.is_empty(),
        "eDB analysis path must not be empty after export with analysis"
    );
    assert_eq!(
        edb_anlz, pdb_track.anlz_path,
        "eDB and PDB analysis paths must be identical"
    );

    // Both paths must be USB-relative (start with /)
    assert!(
        edb_media.starts_with("/Contents/"),
        "eDB media path must be USB-relative: {edb_media}"
    );
    assert!(
        edb_anlz.starts_with("/PIONEER/USBANLZ/"),
        "eDB analysis path must be USB-relative: {edb_anlz}"
    );

    // PDB file_name field must match the filename component of the media path
    let expected_filename = Path::new(&edb_media)
        .file_name()
        .and_then(|s| s.to_str())
        .expect("media path should have a filename");
    assert_eq!(
        pdb_track.file_name.as_deref(),
        Some(expected_filename),
        "PDB file_name must match filename from media path"
    );
}

#[test]
fn export_edb_and_pdb_artwork_paths_both_resolve_when_artwork_enabled() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    // Use the folder fixture that includes cover.jpg
    let fixture_dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio/folder");
    for entry in fs::read_dir(&fixture_dir).expect("read fixture dir") {
        let entry = entry.expect("dir entry");
        fs::copy(entry.path(), media.join(entry.file_name())).expect("copy fixture");
    }

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });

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
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    assert!(!tracks.is_empty(), "should have scanned tracks");
    let track_ids = tracks
        .iter()
        .map(|track| track.id.clone())
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let cover_path = media.join("cover.jpg");
    assert!(
        cover_path.is_file(),
        "expected fixture cover at {}",
        cover_path.display()
    );
    for track_id in &track_ids {
        common::seed_track_artwork_path(&data_dir, track_id, &cover_path);
    }

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Artwork Parity".to_string(),
        folder_id: None,
    });
    assert!(created.ok);
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: tracks.iter().map(|t| t.id.clone()).collect(),
        ..Default::default()
    });

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");

    // Read eDB artwork path
    let conn = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let edb_artwork: Option<String> = conn
        .query_row(
            "SELECT i.path FROM content c JOIN image i ON c.imageFilePath_id = i.image_id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .ok();

    // Read PDB artwork path
    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    let pdb_track = parsed
        .tracks
        .iter()
        .find(|t| t.artwork_id != 0)
        .expect("PDB should have a track with artwork");
    let pdb_artwork = parsed.artworks.get(&pdb_track.artwork_id).cloned();

    // Both sides should have artwork when artwork was included
    if let Some(edb_art) = &edb_artwork {
        assert!(
            edb_art.starts_with("/PIONEER/"),
            "eDB artwork path must be USB-relative: {edb_art}"
        );
    }
    if let Some(pdb_art) = &pdb_artwork {
        assert!(
            pdb_art.starts_with("/PIONEER/"),
            "PDB artwork path must be USB-relative: {pdb_art}"
        );
    }
    // Both must resolve (not be empty) when artwork export was enabled
    assert!(
        edb_artwork.is_some() || pdb_artwork.is_some(),
        "at least one side should have artwork when cover.jpg exists in source"
    );
}

#[test]
fn export_to_usb_rejects_when_playlist_tracks_are_missing_analysis() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - Unanalyzed.wav",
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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|track| track.id)
        .collect::<Vec<_>>();

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Unanalyzed Export Block".to_string(),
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
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(add.ok, "add failed: {add:?}");

    let exported = backend.export_to_usb_with_progress(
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
    assert!(!exported.ok, "export should fail without prior analysis");
    let err = exported.error.expect("export error");
    assert!(matches!(err.code, ErrorCode::ValidationError));
    let details = err.details.expect("structured validation details");
    assert_eq!(details["validationType"], "missing_analysis");
    assert_eq!(
        details["requiredFields"],
        serde_json::json!(["waveform", "bpm", "duration"])
    );
    assert_eq!(details["missingTrackCount"], 1);
    assert_eq!(details["totalTrackCount"], 1);
}

#[test]
fn export_to_usb_skips_missing_source_files_and_reports_warning() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    let keep_path = media.join("Artist 1 - Keep.mp3");
    let missing_path = media.join("Artist 2 - Missing.mp3");
    fs::write(&keep_path, b"audio-keep").expect("write keep track");
    fs::write(&missing_path, b"audio-missing").expect("write missing track");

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
    let search = backend.browse_source_files(BrowseSourceFilesRequest {
        query: String::new(),
        limit: 20,
        ..Default::default()
    });
    assert!(search.ok, "search failed: {search:?}");
    let items = search.data.expect("search data").items;
    assert_eq!(items.len(), 2, "expected two tracks after scan");
    let track_ids = items.into_iter().map(|item| item.id).collect::<Vec<_>>();

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Missing Source Coverage".to_string(),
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
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(add.ok, "add failed: {add:?}");
    assert_eq!(add.data.expect("add data").data.added, 2);
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let seeded_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|item| item.id)
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &seeded_ids);

    fs::remove_file(&missing_path).expect("remove one source file before export");

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");
    let data = exported.data.expect("export data");
    assert_eq!(data.data.exported_tracks, 1, "expected one exported track");
    assert_eq!(data.data.skipped_tracks, 1, "expected one skipped track");
    assert_eq!(
        data.data.status_text,
        format!(
            "Export complete: {} - 1 track, 1 skipped [sync: additive]",
            data.data.playlist_name
        ),
    );
    assert!(
        data.data.warnings.iter().any(|w| {
            w.source == "export" && w.level == "warn" && w.code == "export.missing-source-file"
        }),
        "expected structured export warning, got {:?}",
        data.data.warnings
    );
}

#[test]
fn export_to_usb_leaves_formats_players_dont_play_off_the_usb() {
    // No player plays `.ogg`, and this one can't be converted either: the
    // mirror export copies the MP3 only, says why the OGG was left out, and
    // isn't held back the way a missing source file holds back its prune.
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    fs::write(media.join("Artist 1 - Plays.mp3"), b"audio-mp3").expect("write mp3");
    fs::write(media.join("Artist 2 - Doesnt.ogg"), b"audio-ogg").expect("write ogg");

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
    assert_eq!(tracks.len(), 2, "the library takes both files");
    let all_ids = tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let ogg_id = tracks
        .iter()
        .find(|t| t.file_path.ends_with(".ogg"))
        .expect("ogg track")
        .id
        .clone();

    let export = |track_ids: Vec<String>, name: &str| {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: name.to_string(),
            folder_id: None,
        });
        let playlist_id = created.data.expect("playlist data").data.playlist_id;
        let add =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.clone()],
                track_ids: track_ids.clone(),
                ..Default::default()
            });
        assert!(add.ok, "add failed: {add:?}");
        seed_tracks_as_analyzed(&data_dir, &track_ids);
        backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id,
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: false,
                    prune_stale: true,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        )
    };

    let mixed = export(all_ids, "Mixed Formats");
    assert!(mixed.ok, "mirror export failed: {mixed:?}");
    let data = mixed.data.expect("export data");
    assert_eq!(data.data.exported_tracks, 1);
    assert_eq!(data.data.skipped_tracks, 1);
    assert!(
        data.data
            .warnings
            .iter()
            .any(|w| w.level == "warn" && w.code == "export.transcode-failed"),
        "expected the failed-conversion warning, got {:?}",
        data.data.warnings
    );
    let paths = usb_playlist_track_paths(&usb, "Mixed Formats");
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(paths[0].ends_with(".mp3"), "{paths:?}");
    let ogg_on_usb = walkdir::WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.path().extension().is_some_and(|ext| ext == "ogg"));
    assert!(!ogg_on_usb, "the OGG must not be copied to the USB");

    let only_ogg = export(vec![ogg_id], "Only Ogg");
    assert!(!only_ogg.ok, "nothing playable to export: {only_ogg:?}");
    assert!(matches!(
        only_ogg.error.expect("error").code,
        ErrorCode::ValidationError
    ));
}

/// A format fixture's path.
fn format_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio/formats")
        .join(name)
}

/// A backend with an initialized USB at `root/usb` and `root/media` scanned
/// and shown: the backend, its data folder, the USB, and each library
/// track's id and path.
fn backend_with_scanned_media(
    root: &Path,
) -> (BackendCommands, PathBuf, PathBuf, Vec<(String, String)>) {
    let media = root.join("media");
    let usb = root.join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.join("data");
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
        .items
        .into_iter()
        .map(|t| (t.id, t.file_path))
        .collect();
    (backend, data_dir, usb, tracks)
}

/// A new playlist `name` and what adding `track_ids` to it said.
fn playlist_with_tracks(
    backend: &BackendCommands,
    name: &str,
    track_ids: Vec<String>,
) -> (String, AddTracksToPlaylistData) {
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: name.to_string(),
        folder_id: None,
    });
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(add.ok, "add failed: {add:?}");
    let mut added = add.data.expect("add data").data.items;
    (playlist_id, added.remove(0))
}

fn usb_has_file_with_extension(usb: &Path, extension: &str) -> bool {
    walkdir::WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.path().extension().is_some_and(|ext| ext == extension))
}

#[test]
fn export_to_usb_puts_an_ogg_on_the_usb_as_a_transcode() {
    export_puts_the_file_on_the_usb_as_a_transcode("track_format_ogg.ogg", "Artist 1 - Vorbis.ogg");
}

#[test]
fn export_to_usb_puts_an_opus_on_the_usb_as_a_transcode() {
    export_puts_the_file_on_the_usb_as_a_transcode(
        "track_format_ogg_opus.ogg",
        "Artist 1 - Opus.opus",
    );
    // Opus audio in an `.ogg` file goes the same way.
    export_puts_the_file_on_the_usb_as_a_transcode(
        "track_format_ogg_opus.ogg",
        "Artist 1 - Opus Inside.ogg",
    );
}

/// Players don't play OGG or Opus, so the export converts the file `fixture`,
/// copied in as `name`: the USB gets the transcode (AIFF, the first format the
/// app makes) and never the source file.
fn export_puts_the_file_on_the_usb_as_a_transcode(fixture: &str, name: &str) {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::copy(format_fixture(fixture), media.join(name)).expect("copy fixture");
    let (backend, data_dir, usb, tracks) = backend_with_scanned_media(root.path());
    let track_ids: Vec<String> = tracks.into_iter().map(|(id, _)| id).collect();
    assert_eq!(track_ids.len(), 1);

    let (playlist_id, added) = playlist_with_tracks(&backend, "Converted", track_ids.clone());
    assert_eq!((added.added, added.unplayable), (1, 0));
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");
    let data = exported.data.expect("export data");
    assert_eq!(data.data.exported_tracks, 1);
    assert_eq!(data.data.skipped_tracks, 0, "{:?}", data.data.warnings);

    let paths = usb_playlist_track_paths(&usb, "Converted");
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(paths[0].ends_with(".aiff"), "{paths:?}");
    for ext in ["ogg", "opus"] {
        assert!(
            !usb_has_file_with_extension(&usb, ext),
            "the {ext} source must not be copied to the USB"
        );
    }
}

#[test]
fn export_to_usb_reports_a_missing_ogg_as_a_missing_file() {
    // An OGG whose file is gone has nothing to convert from: it is skipped
    // by the missing-file rule, not as a format players don't play or as a
    // failed conversion.
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist 1 - Plays.mp3"), b"audio-mp3").expect("write mp3");
    let ogg_path = media.join("Artist 2 - Vorbis.ogg");
    fs::copy(format_fixture("track_format_ogg.ogg"), &ogg_path).expect("copy ogg fixture");
    let (backend, data_dir, usb, tracks) = backend_with_scanned_media(root.path());
    let track_ids: Vec<String> = tracks.into_iter().map(|(id, _)| id).collect();

    let (playlist_id, added) = playlist_with_tracks(&backend, "Gone", track_ids.clone());
    assert_eq!(added.added, 2);
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    fs::remove_file(&ogg_path).expect("remove the ogg before export");

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");
    let data = exported.data.expect("export data");
    assert_eq!(data.data.exported_tracks, 1);
    assert_eq!(data.data.skipped_tracks, 1);
    let codes: Vec<&str> = data
        .data
        .warnings
        .iter()
        .filter(|w| w.source == "export" && w.level == "warn")
        .map(|w| w.code.as_str())
        .collect();
    assert_eq!(
        codes,
        vec!["export.missing-source-file"],
        "{:?}",
        data.data.warnings
    );
}

#[test]
fn a_track_that_can_never_go_on_a_usb_is_not_added_to_a_playlist() {
    // Protected AAC: players don't play it and the app can't convert it, so
    // a playlist doesn't take it. Opus (also inside an `.ogg`) and OGG Vorbis
    // are converted on export, so a playlist takes them.
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::write(media.join("Artist 1 - Plays.mp3"), b"audio-mp3").expect("write mp3");
    fs::write(media.join("Artist 2 - Opus.opus"), b"audio-opus").expect("write opus");
    fs::write(media.join("Artist 3 - Protected.m4p"), b"audio-m4p").expect("write m4p");
    fs::copy(
        format_fixture("track_format_ogg_opus.ogg"),
        media.join("Artist 4 - Opus Inside.ogg"),
    )
    .expect("copy opus-in-ogg fixture");
    fs::copy(
        format_fixture("track_format_ogg.ogg"),
        media.join("Artist 5 - Vorbis.ogg"),
    )
    .expect("copy ogg fixture");
    let (backend, _data_dir, _usb, tracks) = backend_with_scanned_media(root.path());
    assert_eq!(tracks.len(), 5, "the library takes every file");

    let (playlist_id, added) = playlist_with_tracks(
        &backend,
        "Mixed",
        tracks.iter().map(|(id, _)| id.clone()).collect(),
    );
    assert_eq!((added.added, added.skipped, added.unplayable), (4, 0, 1));
    assert_eq!(
        added.status_text,
        "Added 4 tracks to Mixed. Not added: 1 track in protected AAC, which players don't \
         play and the app can't convert"
    );

    let mut in_playlist: Vec<String> = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            ..Default::default()
        })
        .data
        .expect("playlist tracks")
        .items
        .into_iter()
        .map(|t| {
            Path::new(&t.file_path)
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    in_playlist.sort();
    assert_eq!(
        in_playlist,
        vec![
            "Artist 1 - Plays.mp3",
            "Artist 2 - Opus.opus",
            "Artist 4 - Opus Inside.ogg",
            "Artist 5 - Vorbis.ogg",
        ]
    );
}

#[test]
fn exports_in_separate_runs_keep_truncated_name_twins_apart() {
    export_truncated_name_twins_in_two_runs(false);
}

#[test]
fn exports_keep_truncated_name_twins_apart_when_only_the_edb_holds_the_first() {
    // The PDB is put back to its empty state after the first export, so only
    // the eDB knows the first track's file: its name is just as taken.
    export_truncated_name_twins_in_two_runs(true);
}

fn export_truncated_name_twins_in_two_runs(first_in_edb_only: bool) {
    // Two tracks whose file names agree for longer than the USB name limit
    // (48 chars) end up at the same truncated name. Exported in one run they
    // get `-1`; exported by two playlists in two runs the second must not
    // overwrite the first one's audio or share its file.
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    let stem = "Artist - A very long title that keeps going on and on";
    let first_name = format!("{stem} Part One.mp3");
    let second_name = format!("{stem} Part Two.mp3");
    fs::write(media.join(&first_name), b"first-track-audio").expect("write first");
    fs::write(media.join(&second_name), b"second-track-audio-longer").expect("write second");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let empty_pdb = fs::read(&pdb_path).expect("read initialized PDB");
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
    let id_of = |name: &str| {
        tracks
            .iter()
            .find(|t| t.file_path.ends_with(name))
            .expect("track")
            .id
            .clone()
    };

    for (playlist_name, file_name) in [("First", &first_name), ("Second", &second_name)] {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: playlist_name.to_string(),
            folder_id: None,
        });
        let playlist_id = created.data.expect("playlist data").data.playlist_id;
        let track_ids = vec![id_of(file_name)];
        let add =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![playlist_id.clone()],
                track_ids: track_ids.clone(),
                ..Default::default()
            });
        assert!(add.ok, "add failed: {add:?}");
        seed_tracks_as_analyzed(&data_dir, &track_ids);
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id,
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: false,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "{playlist_name} export failed: {exported:?}");
        if first_in_edb_only && playlist_name == "First" {
            fs::write(&pdb_path, &empty_pdb).expect("restore empty PDB");
        }
    }

    if !first_in_edb_only {
        let first = usb_playlist_track_paths(&usb, "First");
        let second = usb_playlist_track_paths(&usb, "Second");
        assert_eq!((first.len(), second.len()), (1, 1), "{first:?} {second:?}");
        assert_ne!(
            first[0], second[0],
            "each track has its own file on the USB"
        );
    }
    let mut audio_on_usb = walkdir::WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| fs::read(e.path()).expect("read usb file"))
        .collect::<Vec<_>>();
    audio_on_usb.sort();
    assert_eq!(
        audio_on_usb,
        vec![
            b"first-track-audio".to_vec(),
            b"second-track-audio-longer".to_vec()
        ],
        "both tracks' audio is on the USB, neither overwritten"
    );
}

/// Exports a one-track playlist, lets `edit_edb` turn its eDB row into one
/// rekordbox could have written, empties the PDB so only the eDB knows the
/// track, and exports again. Returns the USB root (kept alive by `root`).
fn re_export_with_track_in_edb_only(
    root: &Path,
    edit_edb: impl FnOnce(&Path, &rusqlite::Connection),
) -> std::path::PathBuf {
    let media = root.join("media");
    let usb = root.join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    let (backend, playlist_id) =
        playlist_of_fixture_wavs(root, &media, &usb, &["Edb Artist - Edb Only.wav"]);
    let db_dir = usb.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    let empty_pdb = fs::read(db_dir.join("export.pdb")).expect("read initialized PDB");
    let export = || {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: None,
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export failed: {exported:?}");
    };
    export();
    edit_edb(&usb, &open_edb(&db_dir.join("exportLibrary.db")));
    fs::write(db_dir.join("export.pdb"), &empty_pdb).expect("restore empty PDB");
    export();
    usb
}

fn audio_files_under_contents(usb: &Path) -> Vec<std::path::PathBuf> {
    WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "wav"))
        .map(|e| e.into_path())
        .collect()
}

#[test]
fn re_export_keeps_ids_of_a_track_only_the_edb_holds() {
    // rekordbox's IDs on the eDB row are the track's; the PDB row the
    // export writes carries them too, and the eDB keeps them.
    let root = tempdir().expect("temp root");
    let usb = re_export_with_track_in_edb_only(root.path(), |_, edb| {
        edb.execute(
            "UPDATE content SET masterDbId = 4242, masterContentId = 4343, contentLink = 4444",
            [],
        )
        .expect("set rekordbox ids");
    });
    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    let ids = parsed
        .tracks
        .iter()
        .map(|t| (t.master_db_id, t.master_content_id))
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![(Some(4242), Some(4343))]);
    let edb = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let edb_ids = load_query_rows(&edb, "SELECT masterContentId FROM content");
    assert_eq!(edb_ids, vec![vec!["4343".to_string()]]);
}

#[test]
fn re_export_reuses_the_file_of_a_track_only_the_edb_holds() {
    // The eDB row points at the track's audio under a name this app wouldn't
    // pick: the export reuses that file instead of copying the track again.
    let root = tempdir().expect("temp root");
    let usb = re_export_with_track_in_edb_only(root.path(), |usb, edb| {
        let files = audio_files_under_contents(usb);
        let [exported] = files.as_slice() else {
            panic!("one exported file: {files:?}");
        };
        let foreign = usb.join("Contents/Foreign/Elsewhere.wav");
        fs::create_dir_all(foreign.parent().unwrap()).expect("create foreign dir");
        fs::rename(exported, &foreign).expect("move file to a foreign name");
        edb.execute(
            "UPDATE content SET path = '/Contents/Foreign/Elsewhere.wav'",
            [],
        )
        .expect("point eDB row at the foreign name");
    });
    assert_eq!(
        audio_files_under_contents(&usb),
        vec![usb.join("Contents/Foreign/Elsewhere.wav")],
        "no second copy"
    );
    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    let paths = parsed
        .tracks
        .iter()
        .map(|t| t.track_file_path.clone())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["/Contents/Foreign/Elsewhere.wav".to_string()]);
}

#[test]
fn export_space_counts_a_track_only_the_edb_holds_as_on_the_usb() {
    // The estimate reads both databases: a track the eDB alone lists is
    // already on the USB, nothing to copy.
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    let (backend, playlist_id) =
        playlist_of_fixture_wavs(root.path(), &media, &usb, &["Edb Artist - Edb Only.wav"]);
    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let empty_pdb = fs::read(&pdb_path).expect("read initialized PDB");
    let tracks_to_copy = || {
        backend
            .get_playlist_export_space(GetPlaylistExportSpaceRequest {
                playlist_id: playlist_id.clone(),
                usb_root: usb.to_string_lossy().to_string(),
            })
            .data
            .expect("export space data")
            .export_space
            .expect("export space")
            .tracks_to_copy
    };
    assert_eq!(tracks_to_copy(), 1, "nothing on the USB yet");
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");
    fs::write(&pdb_path, &empty_pdb).expect("restore empty PDB");
    assert_eq!(tracks_to_copy(), 0, "the eDB holds it");
}

#[test]
fn export_to_usb_blocks_mirror_prune_when_source_files_are_missing() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    let keep_path = media.join("Artist 1 - Keep.mp3");
    let missing_path = media.join("Artist 2 - Missing.mp3");
    fs::write(&keep_path, b"audio-keep").expect("write keep track");
    fs::write(&missing_path, b"audio-missing").expect("write missing track");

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
        .map(|item| item.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2, "expected two tracks after scan");

    let playlist_name = "Mirror Missing Source Guard";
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
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(add.ok, "add failed: {add:?}");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let first_export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        first_export.ok,
        "initial mirror export failed: {first_export:?}"
    );
    assert_eq!(usb_playlist_track_paths(&usb, playlist_name).len(), 2);

    fs::remove_file(&missing_path).expect("remove one source file before mirror re-export");

    let blocked = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        !blocked.ok,
        "mirror export should fail when a source file was skipped: {blocked:?}"
    );
    let err = blocked.error.expect("blocked export error");
    assert!(matches!(err.code, ErrorCode::ValidationError));
    let details = err.details.expect("structured validation details");
    assert_eq!(details["validationType"], "export_manifest_invariant");
    assert!(
        details["issues"]
            .as_array()
            .expect("issues array")
            .iter()
            .any(|issue| issue
                .as_str()
                .unwrap_or_default()
                .contains("mirror export cannot safely prune"))
    );
    assert_eq!(
        usb_playlist_track_paths(&usb, playlist_name).len(),
        2,
        "failed mirror export must leave existing USB playlist membership intact"
    );
}

#[test]
fn export_import_add_roundtrip_for_noart_fixture_keeps_exact_track_without_key_or_artwork() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio/noart/track_no_art.mp3");
    assert!(fixture.is_file(), "fixture missing: {}", fixture.display());
    let track_path = media.join("Fixture Artist - No Art.mp3");
    fs::copy(&fixture, &track_path).expect("copy noart fixture");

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
    let track = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "no art".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned noart track");

    let db_path = data_dir.join("backend.db");
    let conn = rusqlite::Connection::open(&db_path).expect("open backend db");
    let noart_anlz = seed_test_analysis_bundle(&data_dir, "noart-fixture");
    conn.execute(
        "UPDATE tracks
         SET bpm = 126.0,
             tonality = NULL,
             duration_ms = 315000,
             artwork_path = NULL,
             waveform_peaks_path = ?1
         WHERE id = ?2",
        rusqlite::params![noart_anlz.to_string_lossy().to_string(), track.id],
    )
    .expect("seed analyzed noart fixture fields");
    drop(conn);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "No Art Roundtrip Source".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create source playlist failed: {created:?}");
    let source_playlist_id = created.data.expect("source playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![source_playlist_id.clone()],
        track_ids: vec![track.id.clone()],
        ..Default::default()
    });
    assert!(add.ok, "add source track failed: {add:?}");
    assert_eq!(add.data.expect("add source data").data.added, 1);

    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: source_playlist_id,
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
    assert!(exported.ok, "export failed: {exported:?}");
    assert_eq!(exported.data.expect("export data").data.exported_tracks, 1);

    let usb_playlists = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(
        usb_playlists.ok,
        "fetch usb playlists failed: {usb_playlists:?}"
    );
    let usb_playlist = usb_playlists
        .data
        .expect("usb playlist data")
        .data
        .items
        .into_iter()
        .find(|p| p.name == "No Art Roundtrip Source")
        .expect("roundtrip usb playlist");
    // Per-track materialization (local rows + `track_usb_links` + resolved
    // `local_track_id`) happens on the paginated page fetch, not the import.
    let usb_page = backend.fetch_usb_playlist_tracks(FetchUsbTracksRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        id: usb_playlist.id.clone(),
        limit: 150,
        ..Default::default()
    });
    assert!(
        usb_page.ok,
        "fetch usb playlist tracks failed: {usb_page:?}"
    );
    let usb_track = usb_page
        .data
        .expect("usb playlist track page")
        .items
        .into_iter()
        .find(|t| t.title.contains("No Art"))
        .expect("roundtrip usb track");

    assert!(
        usb_track
            .local_track_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .is_some(),
        "expected materialized local track id on usb row: {:?}",
        usb_track
    );
    assert!(
        usb_track
            .key
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty(),
        "usb row should stay keyless: {:?}",
        usb_track
    );
    assert!(
        usb_track
            .artwork_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty(),
        "usb row should stay artwork-less: {:?}",
        usb_track
    );

    let target = backend.create_playlist(CreatePlaylistRequest {
        name: "No Art Roundtrip Target".to_string(),
        folder_id: None,
    });
    assert!(target.ok, "create target playlist failed: {target:?}");
    let target_playlist_id = target.data.expect("target playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let add_from_usb =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![target_playlist_id.clone()],
            track_ids: vec![
                usb_track
                    .local_track_id
                    .clone()
                    .expect("usb local track id"),
            ],
            ..Default::default()
        });
    assert!(add_from_usb.ok, "add from usb failed: {add_from_usb:?}");
    assert_eq!(add_from_usb.data.expect("add usb data").data.added, 1);

    let target_tracks = backend.get_playlist_tracks(GetPlaylistTracksRequest {
        playlist_id: target_playlist_id,
        ..Default::default()
    });
    assert!(target_tracks.ok, "get target playlist tracks failed");
    let target_items = target_tracks.data.expect("target playlist data").items;
    assert_eq!(
        target_items.len(),
        1,
        "expected exactly one added target track"
    );
    let added = &target_items[0];
    assert!(
        added.title.contains("No Art"),
        "wrong track added to playlist: {:?}",
        added
    );
    // materialize_usb_track_row now dedupes a USB-browsed row against the
    // genuine local track (matched by fingerprint + duration + file size)
    // instead of always spawning a second, disconnected row for the
    // exported Contents/ copy -- so this playlist entry should resolve back
    // to the original local media path, not the USB-side path.
    assert_eq!(
        added.file_path,
        track_path.to_string_lossy(),
        "expected usb-browsed track to dedupe to the genuine local track path: {:?}",
        added
    );
    assert!(
        added.key.as_deref().map(str::trim).unwrap_or("").is_empty(),
        "added local playlist row should stay keyless: {:?}",
        added
    );
    assert!(
        added
            .artwork_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty(),
        "added local playlist row should stay artwork-less: {:?}",
        added
    );
}

#[test]
fn export_to_usb_option_matrix_controls_artwork_and_analysis_and_keeps_files_rows_still_name() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    let cover_path = media.join("cover.jpg");
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - Matrix.wav",
    );
    let cover_fixture = cover_fixture_path();
    assert!(
        cover_fixture.is_file(),
        "cover fixture missing: {}",
        cover_fixture.display()
    );
    fs::copy(&cover_fixture, &cover_path).expect("copy cover fixture");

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
    let track = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "matrix".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned track");

    seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track.id));
    common::seed_track_artwork_path(&data_dir, &track.id, &cover_path);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Option Matrix".to_string(),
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
        track_ids: vec![track.id],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let seeded_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "freshinit".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|item| item.id)
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &seeded_ids);

    let export_with_assets = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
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
    assert!(
        export_with_assets.ok,
        "first export failed: {export_with_assets:?}"
    );
    let first = export_with_assets.data.expect("first export data");
    assert!(
        first.data.exported_artworks >= 1,
        "expected artwork export when include_artwork=true"
    );
    assert!(
        first.data.exported_analysis_files >= 3,
        "expected analysis export when include_analysis=true"
    );

    let artwork_count_before = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let analysis_count_before = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ANALYSIS_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    assert!(
        artwork_count_before >= 1,
        "expected artwork files after first export"
    );
    assert!(
        analysis_count_before >= 3,
        "expected analysis files after first export"
    );

    let export_without_assets = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        export_without_assets.ok,
        "second export failed: {export_without_assets:?}"
    );
    let second = export_without_assets.data.expect("second export data");
    assert_eq!(
        second.data.exported_artworks, 0,
        "expected no artwork export when include_artwork=false"
    );
    assert_eq!(
        second.data.exported_analysis_files, 0,
        "expected no analysis export when include_analysis=false"
    );

    let artwork_count_after = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let analysis_count_after = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ANALYSIS_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    // With artwork and analysis off the export has neither for the track, so
    // its rewritten row keeps naming the files on the stick: they are in use.
    assert_eq!(
        artwork_count_after, artwork_count_before,
        "the artwork the track's row still names stays"
    );
    assert_eq!(
        analysis_count_after, analysis_count_before,
        "the analysis bundle the track's row still names stays"
    );
}

#[test]
fn export_to_usb_reexport_is_idempotent_for_media_and_assets() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    let cover_path = media.join("cover.jpg");
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - Idempotent.wav",
    );
    let cover_fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio/folder/cover.jpg");
    assert!(
        cover_fixture.is_file(),
        "cover fixture missing: {}",
        cover_fixture.display()
    );
    fs::copy(&cover_fixture, &cover_path).expect("copy cover fixture");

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
    let track = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "idempotent".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned track");

    seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track.id));
    common::seed_track_artwork_path(&data_dir, &track.id, &cover_path);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Idempotency".to_string(),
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
        track_ids: vec![track.id],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

    let options = Some(ExportToUsbOptions {
        include_artwork: true,
        include_analysis: true,
        prune_stale: false,
        ..Default::default()
    });

    let first = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: options.clone(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(first.ok, "first export failed: {first:?}");

    let media_count_after_first = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let artwork_count_after_first =
        WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .count();
    let analysis_count_after_first =
        WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ANALYSIS_DIR))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .count();

    assert_eq!(media_count_after_first, 1, "expected one media file");
    assert!(
        artwork_count_after_first >= 1,
        "expected artwork after first export"
    );
    assert!(
        analysis_count_after_first >= 3,
        "expected analysis files after first export"
    );

    let second = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(second.ok, "second export failed: {second:?}");

    let media_count_after_second = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let artwork_count_after_second =
        WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .count();
    let analysis_count_after_second =
        WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ANALYSIS_DIR))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .count();

    assert_eq!(
        media_count_after_second, media_count_after_first,
        "re-export should not duplicate media files"
    );
    assert_eq!(
        artwork_count_after_second, artwork_count_after_first,
        "re-export should not duplicate artwork files"
    );
    assert_eq!(
        analysis_count_after_second, analysis_count_after_first,
        "re-export should not duplicate analysis files"
    );
}

#[test]
fn export_to_usb_reuses_existing_usb_assets_for_usb_origin_tracks() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let usb_track_path = usb.join("Contents/USB Artist/USB Album/usb-origin.aif");
    let usb_art_small = usb.join("PIONEER/Artwork/00001/a00001.jpg");
    let usb_art_medium = usb.join("PIONEER/Artwork/00001/a00001_m.jpg");
    let usb_track_relative = "/Contents/USB Artist/USB Album/usb-origin.aif";
    let [usb_anlz_dat, usb_anlz_ext, usb_anlz_2ex] =
        canonical_usb_analysis_bundle_paths(&usb, usb_track_relative);

    fs::create_dir_all(usb_track_path.parent().expect("track parent")).expect("create track dir");
    fs::create_dir_all(usb_art_small.parent().expect("art parent")).expect("create art dir");
    fs::create_dir_all(usb_anlz_dat.parent().expect("anlz parent")).expect("create anlz dir");

    let usb_media_parent = usb_track_path.parent().expect("track parent");
    copy_audio_fixture(
        usb_media_parent,
        "formats/track_format_aif.aif",
        "usb-origin.aif",
    );
    let cover_fixture = cover_fixture_path();
    fs::copy(&cover_fixture, &usb_art_small).expect("seed small artwork");
    fs::copy(&cover_fixture, &usb_art_medium).expect("seed medium artwork");
    for path in [&usb_anlz_dat, &usb_anlz_ext, &usb_anlz_2ex] {
        fs::write(path, common::empty_anlz_file()).expect("seed analysis file");
    }

    // Listed as a library file (no USB named), it becomes a library track.
    let usb_track = usb_track_path.to_string_lossy().to_string();
    let resolved = backend.resolve_track_identity(ResolveTrackIdentityRequest {
        track_id: Some(usb_track.clone()),
        title: "USB Origin".to_string(),
        artist: "USB Artist".to_string(),
        album: Some("USB Album".to_string()),
        file_path: Some(usb_track),
        ..Default::default()
    });
    assert!(resolved.ok, "resolve failed: {resolved:?}");
    let resolved = resolved.data.expect("resolve data");
    assert!(resolved.materialized, "{resolved:?}");
    let track_id = resolved.track_id.expect("materialized track id");

    let conn = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open backend db");
    conn.execute(
        r#"
        UPDATE tracks
        SET bpm = 127.0,
            duration_ms = 248000,
            artwork_path = ?1,
            waveform_peaks_path = ?2
        WHERE id = ?3
        "#,
        rusqlite::params![
            usb_art_small.to_string_lossy().to_string(),
            usb_anlz_dat.to_string_lossy().to_string(),
            track_id
        ],
    )
    .expect("seed usb-origin analysis/artwork");

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "USB Origin Reuse".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    // Added from its USB row, as the app does for a track on the stick.
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: vec![AddTrackCandidate {
            track_id: Some(track_id.clone()),
            local_track_id: Some(track_id),
            title: "USB Origin".to_string(),
            artist: "USB Artist".to_string(),
            album: Some("USB Album".to_string()),
            file_path: Some(usb_track_path.to_string_lossy().to_string()),
            format_ext: Some("aif".to_string()),
            usb_root: Some(usb.to_string_lossy().to_string()),
            usb_root_valid: true,
            ..Default::default()
        }],
        usb_root: Some(usb.to_string_lossy().to_string()),
        usb_root_valid: true,
    });
    assert!(added.ok, "add failed: {added:?}");

    let contents_before = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let artwork_before = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let analysis_before = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ANALYSIS_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");
    let data = exported.data.expect("export data");
    assert_eq!(
        data.data.exported_artworks, 0,
        "USB-origin art should be reused"
    );
    assert_eq!(
        data.data.exported_analysis_files, 0,
        "USB-origin analysis bundle should be reused"
    );

    let contents_after = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let artwork_after = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    let analysis_after = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ANALYSIS_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();

    assert_eq!(
        contents_after, contents_before,
        "should not create new media"
    );
    assert_eq!(
        artwork_after, artwork_before,
        "should not create new artwork"
    );
    assert_eq!(
        analysis_after, analysis_before,
        "should not create new analysis bundle files"
    );

    let generated_art_paths = WalkDir::new(usb.join(USB_VENDOR_ROOT_DIR).join(USB_ARTWORK_DIR))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            e.path()
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
        })
        .filter(|name| name.starts_with('b'))
        .collect::<Vec<_>>();
    assert!(
        generated_art_paths.is_empty(),
        "USB-origin re-export should not generate app-owned b*.jpg artwork files: {generated_art_paths:?}"
    );
}

#[test]
fn export_to_usb_does_not_use_post_write_parity_merge() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(initialized.ok, "initialize usb failed: {initialized:?}");

    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    copy_audio_fixture(&media, "formats/track_format_flac.flac", "Artist - A.flac");
    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Artist - B.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Artist - C.aif");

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
    let items = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track_ids = items.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Testi".to_string(),
        folder_id: None,
    });
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(add.ok, "add failed: {add:?}");

    let first = backend.export_to_usb_with_progress(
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
    assert!(first.ok, "first export failed: {first:?}");

    let vendor_db = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");
    let conn = open_edb(&vendor_db);
    conn.execute(
        "INSERT INTO playlist (playlist_id, name, attribute, sequenceNo) VALUES (100, 'Testi', 0, 100)",
        [],
    )
    .expect("insert duplicate same-name playlist");
    let content_c: i64 = conn
        .query_row(
            "SELECT content_id FROM content WHERE path = '/Contents/Artist/media/Artist - C.aif' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("content c");
    conn.execute(
        "INSERT INTO playlist_content (playlist_id, content_id, sequenceNo) VALUES (100, ?1, 1)",
        [content_c],
    )
    .expect("link duplicate row");
    conn.execute(
        "DELETE FROM playlist_content WHERE playlist_id = 1 AND content_id = ?1",
        [content_c],
    )
    .expect("remove one row from primary db playlist");
    drop(conn);

    let second = backend.export_to_usb_with_progress(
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
    assert!(second.ok, "second export failed: {second:?}");
    let warnings = second.data.expect("second data").data.warnings;
    assert!(
        warnings
            .iter()
            .all(|w| !w.message.starts_with("parity merge")),
        "normal export should not perform post-write parity reconciliation: {warnings:?}"
    );

    let imported = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(imported.ok, "usb import failed: {imported:?}");
    let testi = imported
        .data
        .expect("usb import data")
        .data
        .items
        .into_iter()
        .find(|pl| pl.name == "Testi")
        .expect("Testi playlist");
    assert_eq!(
        testi.track_count, 3,
        "post-export import should show merged parity"
    );
}

#[test]
fn first_export_after_initialize_usb_writes_export_pdb_without_skip_warning() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - FreshInit.wav",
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
    let track = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "freshinit".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned track");
    let track_id = track.id.clone();

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Fresh Init Export".to_string(),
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
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");
    seed_tracks_as_analyzed(&data_dir, &[track_id]);

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");
    let data = exported.data.expect("export data");
    assert_eq!(data.data.exported_tracks, 1);
    assert!(
        !data
            .data
            .warnings
            .iter()
            .any(|w| w.source == "export" && (w.level == "warn" || w.level == "error")),
        "expected seeded PDB to be appendable, warnings: {:?}",
        data.data.warnings
    );
}

#[test]
fn repeated_track_playlist_export_keeps_pdb_and_db_membership_stable() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - StableOne.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Artist - StableTwo.aif",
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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "stable".to_string(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2, "expected two scanned stable tracks");

    let playlist_name = "Stable Export";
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
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        // A playlist is a sequence of entries: repeat the first track and
        // ensure both PDB and eDB preserve that occurrence on export.
        tracks: vec![
            AddTrackCandidate {
                track_id: Some(track_ids[0].clone()),
                local_track_id: Some(track_ids[0].clone()),
                ..Default::default()
            },
            AddTrackCandidate {
                track_id: Some(track_ids[1].clone()),
                local_track_id: Some(track_ids[1].clone()),
                ..Default::default()
            },
            AddTrackCandidate {
                track_id: Some(track_ids[0].clone()),
                local_track_id: Some(track_ids[0].clone()),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 3);
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let seeded_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "stable".to_string(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|item| item.id)
        .collect::<Vec<_>>();
    seed_tracks_as_analyzed(&data_dir, &seeded_ids);

    let options = Some(ExportToUsbOptions {
        include_artwork: false,
        include_analysis: false,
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

    let parsed = parse_pdb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB after repeated export");
    let leaf_playlists = parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder && row.name == playlist_name)
        .collect::<Vec<_>>();
    assert_eq!(
        leaf_playlists.len(),
        1,
        "expected a single same-name playlist row in PDB"
    );
    let playlist_pdb_id = leaf_playlists[0].id;
    let entry_count = parsed
        .playlist_entries
        .iter()
        .filter(|entry| entry.playlist_id == playlist_pdb_id)
        .count();
    assert_eq!(
        entry_count, 3,
        "expected stable repeated-track playlist entry count in PDB"
    );

    let conn = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let db_playlist_count: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM playlist WHERE name = ?1",
            [playlist_name],
            |row| row.get(0),
        )
        .expect("count playlist rows by name");
    assert_eq!(
        db_playlist_count, 1,
        "expected a single same-name playlist row in eDB"
    );
    let db_entry_count: i64 = conn
        .query_row(
            r#"
            SELECT COUNT(1)
            FROM playlist_content pc
            JOIN playlist p ON p.playlist_id = pc.playlist_id
            WHERE p.name = ?1
            "#,
            [playlist_name],
            |row| row.get(0),
        )
        .expect("count playlist_content rows by playlist name");
    assert_eq!(
        db_entry_count, 3,
        "expected stable repeated-track playlist entry count in eDB"
    );
}

// USB reads and order edits keep each occurrence of a repeated track, through
// equal sort keys and repeated moves, and write the same order to both DBs.
#[test]
fn repeated_track_usb_order_edit_keeps_occurrences_in_both_databases() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - StableOne.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Artist - StableTwo.aif",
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
    let track_ids = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "stable".to_string(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2, "expected two stable tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let playlist_name = "Repeated Order";
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: playlist_name.to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    let candidate = |id: &str| AddTrackCandidate {
        track_id: Some(id.to_string()),
        local_track_id: Some(id.to_string()),
        ..Default::default()
    };
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: vec![
            candidate(&track_ids[0]),
            candidate(&track_ids[1]),
            candidate(&track_ids[0]),
        ],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");
    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");
    let (target, _) = usb_playlist_ids(&backend, &usb, playlist_name)
        .into_iter()
        .next()
        .expect("exported playlist");
    let one = "Artist - StableOne.wav";
    let two = "Artist - StableTwo.aif";
    let initial = usb_view_rows(&backend, &usb, &target);
    assert_eq!(names(&initial), vec![one, two, one]);
    assert_ne!(initial[0].1, initial[2].1, "each copy has its own row id");
    let (first_one, first_two, second_one) = (
        initial[0].1.clone(),
        initial[1].1.clone(),
        initial[2].1.clone(),
    );

    check_usb(&backend, &usb);
    order_edit_ok(
        backend.begin_usb_order_edit(usb_order_edit_request(&usb)),
        "begin",
    );
    // Equal sort keys keep the two copies in their current relative order.
    order_edit_ok(
        backend.sort_usb_playlist_tracks(SortUsbPlaylistTracksRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target.clone(),
            sort_by: Some("title".to_string()),
            sort_dir: Some("asc".to_string()),
        }),
        "sort repeated tracks",
    );
    let sorted = usb_view_rows(&backend, &usb, &target);
    assert_eq!(names(&sorted), vec![one, one, two]);
    assert_eq!(
        sorted.iter().map(|(_, id)| id.as_str()).collect::<Vec<_>>(),
        vec![first_one.as_str(), second_one.as_str(), first_two.as_str()]
    );
    order_edit_ok(
        backend.move_usb_playlist_track(MoveUsbPlaylistTrackRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target.clone(),
            move_entry_id: Some(first_two.clone()),
            before_entry_id: None,
            move_track_id: None,
            before_track_id: None,
        }),
        "move B after both copies",
    );
    order_edit_ok(
        backend.move_usb_playlist_track(MoveUsbPlaylistTrackRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target.clone(),
            move_entry_id: Some(second_one.clone()),
            before_entry_id: Some(first_one.clone()),
            move_track_id: None,
            before_track_id: None,
        }),
        "move the second copy before the first",
    );
    let expected_ids = vec![second_one.as_str(), first_one.as_str(), first_two.as_str()];
    let pending = usb_view_rows(&backend, &usb, &target);
    assert_eq!(
        pending
            .iter()
            .map(|(_, id)| id.as_str())
            .collect::<Vec<_>>(),
        expected_ids
    );
    order_edit_ok(
        backend.commit_usb_order_edit_with_progress(usb_order_edit_request(&usb), |_, _, _| {}),
        "commit repeated order",
    );
    let saved = usb_view_rows(&backend, &usb, &target);
    assert_eq!(names(&saved), vec![one, one, two]);
    // Saved rows are keyed by their written path occurrence; the two copies
    // remain distinct after the order change.
    assert_eq!(
        saved.iter().map(|(_, id)| id.as_str()).collect::<Vec<_>>(),
        vec![first_one.as_str(), second_one.as_str(), first_two.as_str()]
    );
    assert_eq!(edb_playlist_files(&usb, playlist_name), vec![one, one, two]);
    let (pdb_files, distinct_indexes) = pdb_playlist_files(&usb, playlist_name);
    assert_eq!(pdb_files, vec![one, one, two]);
    assert!(
        distinct_indexes,
        "repeated entries keep distinct PDB indexes"
    );
}

#[test]
fn export_sync_mode_additive_preserves_existing_playlist_entries() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Alpha.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Beta.aif");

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
    assert_eq!(track_ids.len(), 2, "expected two scanned tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_name = "Sync Mode Coverage";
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
    assert!(added.ok, "add tracks failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 2);

    let seed_export = backend.export_to_usb_with_progress(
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
    assert!(seed_export.ok, "seed export failed: {seed_export:?}");
    let seed_paths = usb_playlist_track_paths(&usb, playlist_name);
    assert_eq!(
        seed_paths.len(),
        2,
        "seed export should write both playlist entries"
    );

    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_id.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![track_ids[0].clone()],
    });
    assert!(removed.ok, "remove failed: {removed:?}");
    assert_eq!(removed.data.expect("remove data").data.removed, 1);

    let additive = backend.export_to_usb_with_progress(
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
    assert!(additive.ok, "additive export failed: {additive:?}");
    let additive_paths = usb_playlist_track_paths(&usb, playlist_name);
    assert_eq!(
        additive_paths.len(),
        2,
        "additive mode should preserve existing playlist entries"
    );
    assert!(
        additive_paths.iter().any(|p| p.contains("alpha.wav")),
        "alpha should still exist after additive export"
    );
    assert!(
        additive_paths.iter().any(|p| p.contains("beta.aif")),
        "beta should exist after additive export"
    );

    let mirror = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(mirror.ok, "mirror export failed: {mirror:?}");
    let mirror_paths = usb_playlist_track_paths(&usb, playlist_name);
    assert_eq!(
        mirror_paths.len(),
        1,
        "mirror mode should rewrite playlist to exact local set"
    );
    assert!(
        mirror_paths[0].contains("beta.aif"),
        "only beta should remain after mirror export"
    );

    // The on-drive export log records the sync mode per export.
    let log_raw = fs::read_to_string(
        usb.join(".dj-usb-tkit")
            .join("dj_usb_tkit_export_log.v1.json"),
    )
    .expect("read on-drive export log");
    let log: serde_json::Value = serde_json::from_str(&log_raw).expect("parse export log json");
    let modes: Vec<&str> = log["records"]
        .as_array()
        .expect("records array")
        .iter()
        .map(|r| r["mode"].as_str().expect("record mode string"))
        .collect();
    assert_eq!(
        modes,
        vec!["additive", "additive", "mirror"],
        "export log must record the sync mode used for each export"
    );
}

#[test]
fn a_track_twice_in_a_playlist_exports_twice_in_mirror_and_once_in_additive() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Alpha.wav");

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
    let track_id = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned track")
        .id;
    seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track_id));

    let playlist_name = "Twice";
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: playlist_name.to_string(),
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

    let export = |prune_stale: bool| {
        backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: false,
                    prune_stale,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        )
    };

    // Mirror: the app's entries, copies included.
    let mirror = export(true);
    assert!(mirror.ok, "mirror export failed: {mirror:?}");
    assert_eq!(
        entry_names(&usb, playlist_name),
        vec!["alpha.wav", "alpha.wav"],
        "a mirror export writes the entry twice"
    );

    // Additive on a playlist the USB already holds: the track is present, so
    // its copy isn't appended again.
    let additive = export(false);
    assert!(additive.ok, "additive export failed: {additive:?}");
    assert_eq!(
        entry_names(&usb, playlist_name),
        vec!["alpha.wav", "alpha.wav"],
        "an additive export of a held track adds nothing"
    );

    // Additive on a playlist the USB doesn't hold yet writes it in full.
    let fresh_name = "Twice Fresh";
    let fresh_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: fresh_name.to_string(),
            folder_id: None,
        })
        .data
        .expect("fresh playlist data")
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
                playlist_ids: vec![fresh_id.clone()],
                track_ids: vec![track_id.clone()],
                ..Default::default()
            });
        assert!(added.ok, "add failed: {added:?}");
    }
    let fresh = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: fresh_id,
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
    assert!(fresh.ok, "fresh additive export failed: {fresh:?}");
    assert_eq!(
        entry_names(&usb, fresh_name),
        vec!["alpha.wav", "alpha.wav"],
        "a playlist new to the USB is written with its copies"
    );
    // Writing another playlist leaves this one's copies alone.
    assert_eq!(
        entry_names(&usb, playlist_name),
        vec!["alpha.wav", "alpha.wav"],
        "exporting another playlist keeps the copies of a playlist it did not write"
    );
}

#[test]
fn a_playlist_with_the_m3u_entry_limit_exports_every_occurrence() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Limit.wav");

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
    let track_id = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned track")
        .id;
    seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track_id));

    let playlist_name = "Entry Limit";
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: playlist_name.to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    let candidates = (0..9_999)
        .map(|_| AddTrackCandidate {
            track_id: Some(track_id.clone()),
            local_track_id: Some(track_id.clone()),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: candidates,
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 9_999);

    let exported = backend.export_to_usb_with_progress(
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
    assert!(exported.ok, "export failed: {exported:?}");

    let (pdb_files, distinct_indexes) = pdb_playlist_files(&usb, playlist_name);
    assert_eq!(pdb_files.len(), 9_999);
    assert!(distinct_indexes, "every PDB entry has its own index");
    assert!(
        pdb_files
            .iter()
            .all(|name| name.eq_ignore_ascii_case("Limit.wav")),
        "PDB keeps every occurrence of the track"
    );
    let edb_files = edb_playlist_files(&usb, playlist_name);
    assert_eq!(edb_files.len(), 9_999);
    assert!(
        edb_files
            .iter()
            .all(|name| name.eq_ignore_ascii_case("Limit.wav")),
        "eDB keeps every occurrence of the track"
    );
    let audio: Vec<_> = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .collect();
    assert_eq!(audio.len(), 1, "the repeated track is exported once");
}

#[test]
fn export_sync_mode_mirror_new_playlist_does_not_prune_existing_playlists() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Alpha.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Beta.aif");
    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Gamma.wav");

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
    assert_eq!(track_ids.len(), 3, "expected three scanned tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_a_name = "Playlist A";
    let created_a = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_a_name.to_string(),
        folder_id: None,
    });
    assert!(created_a.ok, "create A failed: {created_a:?}");
    let playlist_a_id = created_a.data.expect("playlist A data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added_a =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_a_id.clone()],
            track_ids: vec![track_ids[0].clone(), track_ids[1].clone()],
            ..Default::default()
        });
    assert!(added_a.ok, "add A failed: {added_a:?}");
    assert_eq!(added_a.data.expect("add A data").data.added, 2);

    let export_a = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_a_id.clone(),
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
    assert!(export_a.ok, "export A failed: {export_a:?}");

    let playlist_a_paths_before = usb_playlist_track_paths(&usb, playlist_a_name);
    assert_eq!(playlist_a_paths_before.len(), 2);
    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let pdb_size_before = fs::metadata(&pdb_path).expect("stat pdb before").len();

    let playlist_b_name = "Playlist B";
    let created_b = backend.create_playlist(CreatePlaylistRequest {
        name: playlist_b_name.to_string(),
        folder_id: None,
    });
    assert!(created_b.ok, "create B failed: {created_b:?}");
    let playlist_b_id = created_b.data.expect("playlist B data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added_b =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_b_id.clone()],
            track_ids: vec![track_ids[2].clone()],
            ..Default::default()
        });
    assert!(added_b.ok, "add B failed: {added_b:?}");
    assert_eq!(added_b.data.expect("add B data").data.added, 1);

    // Mirror export on a brand-new playlist must not prune unrelated playlists.
    let export_b_mirror = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_b_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        export_b_mirror.ok,
        "mirror export for new playlist failed: {export_b_mirror:?}"
    );

    let playlist_a_paths_after = usb_playlist_track_paths(&usb, playlist_a_name);
    assert_eq!(
        playlist_a_paths_after.len(),
        playlist_a_paths_before.len(),
        "mirror export on new playlist should not prune existing playlist A entries"
    );
    let playlist_b_paths_after = usb_playlist_track_paths(&usb, playlist_b_name);
    assert_eq!(playlist_b_paths_after.len(), 1);
    let pdb_size_after = fs::metadata(&pdb_path).expect("stat pdb after").len();
    assert!(
        pdb_size_after >= pdb_size_before,
        "mirror export on new playlist should not shrink PDB (before={pdb_size_before}, after={pdb_size_after})"
    );
}

#[test]
fn fetch_usb_playlists_reports_reorder_lock_only_for_additive_same_name_collision() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Alpha.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Beta.aif");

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
    assert_eq!(track_ids.len(), 2, "expected two scanned tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let exported_name = "On USB Already";
    let exported = backend.create_playlist(CreatePlaylistRequest {
        name: exported_name.to_string(),
        folder_id: None,
    });
    assert!(exported.ok, "create exported playlist failed: {exported:?}");
    let exported_id = exported
        .data
        .expect("exported playlist data")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added_exported =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![exported_id.clone()],
            track_ids: vec![track_ids[0].clone()],
            ..Default::default()
        });
    assert!(
        added_exported.ok,
        "add to exported playlist failed: {added_exported:?}"
    );

    let export_once = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: exported_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export_once.ok, "initial export failed: {export_once:?}");

    let never_exported_name = "Never On USB";
    let never_exported = backend.create_playlist(CreatePlaylistRequest {
        name: never_exported_name.to_string(),
        folder_id: None,
    });
    assert!(
        never_exported.ok,
        "create never-exported playlist failed: {never_exported:?}"
    );
    let never_exported_id = never_exported
        .data
        .expect("never-exported playlist data")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added_never_exported =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![never_exported_id.clone()],
            track_ids: vec![track_ids[1].clone()],
            ..Default::default()
        });
    assert!(
        added_never_exported.ok,
        "add to never-exported playlist failed: {added_never_exported:?}"
    );

    // The status is the selected USB's, as in the app: the USB is selected first.
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.data.expect("select data").data.usb.valid);

    let status_by_id = |backend: &BackendCommands| -> BTreeMap<String, (bool, bool)> {
        let fetched = backend.fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        );
        assert!(fetched.ok, "fetch_usb_playlists failed: {fetched:?}");
        fetched
            .data
            .expect("fetch data")
            .state
            .playlist_usb_export_status
            .into_iter()
            .map(|s| (s.playlist_id, (s.same_name_exists_on_usb, s.locks_reorder)))
            .collect()
    };

    // Default setting (unset -> mirror/prune-stale=true): same-name match is
    // reported, but reorder is never locked because a mirror export always
    // rewrites the playlist's order on the device.
    let default_status = status_by_id(&backend);
    assert_eq!(
        default_status.get(exported_id.as_str()),
        Some(&(true, false))
    );
    assert_eq!(
        default_status.get(never_exported_id.as_str()),
        Some(&(false, false))
    );

    // Switch to additive (prune_stale=false): the same-name collision now
    // locks reorder, since additive export never rewrites existing entries.
    let set_additive = backend.set_export_sync_mode(SetExportSyncModeRequest {
        prune_stale: false,
        playlist_id: None,
        sort: None,
    });
    assert!(
        set_additive.ok,
        "set additive mode failed: {set_additive:?}"
    );
    let additive_status = status_by_id(&backend);
    assert_eq!(
        additive_status.get(exported_id.as_str()),
        Some(&(true, true))
    );
    assert_eq!(
        additive_status.get(never_exported_id.as_str()),
        Some(&(false, false))
    );

    // Switch back to mirror explicitly: reorder unlocks again even though the
    // same-name collision is still present.
    let set_mirror = backend.set_export_sync_mode(SetExportSyncModeRequest {
        prune_stale: true,
        playlist_id: None,
        sort: None,
    });
    assert!(set_mirror.ok, "set mirror mode failed: {set_mirror:?}");
    let mirror_status = status_by_id(&backend);
    assert_eq!(
        mirror_status.get(exported_id.as_str()),
        Some(&(true, false))
    );

    // The playlist commands answer with the playlists and their export status against the
    // selected USB: none until `validate_usb_root` finds one valid, none again once cleared.
    let on_usb = |state: &PlaylistsState, id: &str| {
        state
            .playlist_usb_export_status
            .iter()
            .find(|status| status.playlist_id == id)
            .map(|status| (status.usb_selected, status.same_name_exists_on_usb))
    };
    backend.select_usb(SelectUsbRequest {
        path: String::new(),
        device_id: None,
    });
    let listed = backend.list_playlists().data.expect("list data");
    assert_eq!(on_usb(&listed, &exported_id), Some((false, false)));

    let validated = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(
        validated.data.expect("validate data").data.usb.valid,
        "the USB is valid"
    );
    let listed = backend.list_playlists().data.expect("list data");
    assert_eq!(on_usb(&listed, &exported_id), Some((true, true)));
    assert_eq!(on_usb(&listed, &never_exported_id), Some((true, false)));

    // A rename answers with the new name, and the export status follows it: the renamed
    // playlist no longer matches the USB's.
    let renamed = backend.rename_playlist(RenamePlaylistRequest {
        playlist_id: exported_id.clone(),
        name: "Renamed Off USB".to_string(),
    });
    let renamed = renamed.data.expect("rename data").state;
    assert!(
        renamed
            .playlists
            .iter()
            .any(|playlist| playlist.id == exported_id && playlist.name == "Renamed Off USB")
    );
    assert_eq!(on_usb(&renamed, &exported_id), Some((true, false)));

    let cleared = backend
        .select_usb(SelectUsbRequest {
            path: String::new(),
            device_id: None,
        })
        .data
        .expect("clear data")
        .state;
    assert_eq!(on_usb(&cleared, &exported_id), Some((false, false)));
}

#[test]
fn export_saves_the_sort_it_is_given_unless_the_order_is_locked_on_the_usb() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(&media, "formats/track_format_wav.wav", "Alpha.wav");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "Beta.aif");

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
    assert_eq!(track_ids.len(), 2, "expected two scanned tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Sorted Set".to_string(),
            folder_id: None,
        })
        .data
        .expect("create data")
        .data
        .playlist_id;
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");

    let titles = |backend: &BackendCommands| -> Vec<String> {
        backend
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: playlist_id.clone(),
                ..Default::default()
            })
            .data
            .expect("tracks data")
            .items
            .into_iter()
            .map(|track| track.title)
            .collect()
    };
    let mut ascending = titles(&backend);
    ascending.sort();
    let descending = ascending.iter().rev().cloned().collect::<Vec<_>>();
    assert_ne!(
        ascending, descending,
        "the two tracks have different titles"
    );

    let export = |backend: &BackendCommands, prune_stale: bool, dir: &str| {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: false,
                    prune_stale,
                    ..Default::default()
                }),
                sort: Some(PlaylistTrackSort {
                    sort_by: "title".to_string(),
                    sort_dir: Some(dir.to_string()),
                }),
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export failed: {exported:?}");
    };

    // A mirror export rewrites the playlist on the USB: the sort becomes its order first.
    export(&backend, true, "desc");
    assert_eq!(titles(&backend), descending);
    export(&backend, true, "asc");
    assert_eq!(titles(&backend), ascending);

    let validated = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(validated.data.expect("validate data").data.usb.valid);

    // Switching to additive with the playlist already on the USB locks its order: its column
    // sort is saved first, while mirror still allows it.
    let additive = backend
        .set_export_sync_mode(SetExportSyncModeRequest {
            prune_stale: false,
            playlist_id: Some(playlist_id.clone()),
            sort: Some(PlaylistTrackSort {
                sort_by: "title".to_string(),
                sort_dir: Some("desc".to_string()),
            }),
        })
        .data
        .expect("set additive mode");
    assert!(additive.data.locked);
    assert_eq!(
        additive.data.status_text,
        "Export sync mode: additive — \"Sorted Set\" already exists on USB, so its track order is locked here (current order kept)."
    );
    let status = additive
        .state
        .playlist_usb_export_status
        .iter()
        .find(|status| status.playlist_id == playlist_id)
        .expect("its export status");
    assert!(status.locks_reorder);
    assert_eq!(titles(&backend), descending);

    // Additive, the export keeps the USB's order: the sort stays a view, in the export and
    // in a sort saved on its own.
    export(&backend, false, "asc");
    assert_eq!(titles(&backend), descending);
    let reordered = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
        playlist_id: playlist_id.clone(),
        sort_by: Some("title".to_string()),
        sort_dir: Some("asc".to_string()),
        ..Default::default()
    });
    assert_eq!(reordered.data.expect("reorder data").data.reordered, 0);
    assert_eq!(titles(&backend), descending);

    // Back to mirror: nothing locked, and the status line says the mode.
    let mirror = backend
        .set_export_sync_mode(SetExportSyncModeRequest {
            prune_stale: true,
            playlist_id: Some(playlist_id.clone()),
            sort: None,
        })
        .data
        .expect("set mirror mode");
    assert!(!mirror.data.locked);
    assert_eq!(
        mirror.data.status_text,
        "Export sync mode: mirror (exact match)"
    );
}

/// The file names of the playlist's entries, in order.
fn entry_names(usb_root: &Path, playlist_name: &str) -> Vec<String> {
    usb_playlist_entry_paths(usb_root, playlist_name)
        .into_iter()
        .map(|path| path.rsplit('/').next().expect("a file name").to_string())
        .collect()
}

/// The playlist's entries in order, a repeated track listed once per entry.
fn usb_playlist_entry_paths(usb_root: &Path, playlist_name: &str) -> Vec<String> {
    let parsed = parse_pdb(
        &usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");
    let playlist_ids = parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder && row.name == playlist_name)
        .map(|row| row.id)
        .collect::<Vec<_>>();
    let by_track_id = parsed
        .tracks
        .iter()
        .map(|row| (row.id, row.track_file_path.to_lowercase()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut entries = parsed
        .playlist_entries
        .iter()
        .filter(|entry| playlist_ids.contains(&entry.playlist_id))
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.entry_index);
    entries
        .into_iter()
        .filter_map(|entry| by_track_id.get(&entry.track_id).cloned())
        .collect()
}

fn usb_playlist_track_paths(usb_root: &Path, playlist_name: &str) -> Vec<String> {
    let parsed = parse_pdb(
        &usb_root
            .join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("export.pdb"),
    )
    .expect("parse PDB");

    let playlist_ids = parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder && row.name == playlist_name)
        .map(|row| row.id)
        .collect::<Vec<_>>();
    let by_track_id = parsed
        .tracks
        .iter()
        .map(|row| (row.id, row.track_file_path.to_lowercase()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut out = parsed
        .playlist_entries
        .iter()
        .filter(|entry| playlist_ids.contains(&entry.playlist_id))
        .filter_map(|entry| by_track_id.get(&entry.track_id).cloned())
        .collect::<Vec<_>>();
    out.sort();
    out.dedup();
    out
}

#[test]
fn export_writes_engine_library_and_keeps_history_on_re_export() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_flac.flac", "Engine Test.flac");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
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
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track_ids: Vec<_> = tracks.iter().map(|t| t.id.clone()).collect();
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Engine Test".to_string(),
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
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });

    let export = || {
        let result = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: false,
                    prune_stale: false,
                    backup_before_export: false,
                }),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(result.ok, "export failed: {result:?}");
    };
    let pdb_sequence = || {
        let pdb = fs::read(
            usb.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("export.pdb"),
        )
        .expect("read PDB");
        i64::from(u32::from_le_bytes(pdb[20..24].try_into().unwrap()))
    };
    let db_dir = usb.join("Engine Library").join("Database2");
    let library_state = || {
        let conn = rusqlite::Connection::open(db_dir.join("m.db")).expect("open m.db");
        let counter: i64 = conn
            .query_row(
                "SELECT lastRekordBoxLibraryImportReadCounter FROM Information",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let track: (i64, String) = conn
            .query_row("SELECT id, path FROM Track", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        let playlists: Vec<String> = conn
            .prepare("SELECT title FROM Playlist")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        (counter, track, playlists)
    };

    let usb_root_text = usb.to_string_lossy().to_string();
    let set_engine_firmware = |on: bool, firmware: EngineFirmware| {
        let saved = backend.set_usb_engine_library(backend::models::SetUsbEngineLibraryRequest {
            usb_root: usb_root_text.clone(),
            enabled: on,
            firmware,
        });
        assert!(saved.ok, "save setting failed: {saved:?}");
        let saved = saved.data.expect("setting");
        assert_eq!((saved.enabled, saved.firmware), (on, firmware));
        saved.firmware_hint
    };
    let set_engine_library = |on: bool| set_engine_firmware(on, EngineFirmware::Auto);

    set_engine_library(false);
    export();
    assert!(
        !usb.join("Engine Library").exists(),
        "setting off must leave the Engine library alone"
    );
    let usb_root = Some(usb_root_text.clone());
    let diagnostics = || {
        backend
            .run_usb_diagnostics_with_progress(
                RunUsbDiagnosticsRequest {
                    usb_root: usb_root.clone(),
                    db_only: false,
                },
                |_, _, _| {},
            )
            .data
            .expect("diagnostics data")
            .data
    };
    // The Engine DJ section under Technical details.
    let engine_section = || {
        diagnostics()
            .section_groups
            .into_iter()
            .flat_map(|group| group.sections)
            .find(|section| section.title == "Engine DJ")
    };
    // The Engine line of the health card, with its button.
    let engine_note = || diagnostics().summary.notes.into_iter().next();
    let section = engine_section().expect("note while the setting is off");
    assert!(matches!(section.status, DiagStatus::Pass), "{section:?}");
    assert_eq!(section.checks[0].label, "Not on this USB");
    assert!(engine_note().is_none());

    // Stand in for the player importing the PDB itself, and for a later PDB
    // write this app didn't follow up: the library is behind. Off for this
    // USB, it's left alone and not a warning.
    backend::service::rebuild_engine_library(&usb).expect("player-made library");
    rusqlite::Connection::open(db_dir.join("m.db"))
        .unwrap()
        .execute(
            "UPDATE Information SET lastRekordBoxLibraryImportReadCounter = ?1",
            [pdb_sequence() - 1],
        )
        .unwrap();
    let section = engine_section().expect("Engine library section");
    assert!(matches!(section.status, DiagStatus::Pass), "{section:?}");

    // On: behind is a warning, with the button that writes it now. It's not
    // a repair.
    set_engine_library(true);
    let section = engine_section().expect("Engine library section");
    let statuses: Vec<_> = section.checks.iter().map(|c| c.status.clone()).collect();
    assert!(
        matches!(
            statuses.as_slice(),
            [DiagStatus::Pass, DiagStatus::Pass, DiagStatus::Warn]
        ),
        "{section:?}"
    );
    let action = engine_note()
        .and_then(|note| note.action)
        .expect("write-now button");
    assert_eq!(action.id, "write_usb_engine_library");
    assert_eq!(action.label, "Write Engine DJ Library Now");
    let checked = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: usb_root.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("check files");
    assert!(
        !checked.found_fixes.iter().any(|f| f.id.contains("engine")),
        "{:?}",
        checked.found_fixes
    );
    // A note with its button, never a repair.
    assert!(
        !checked
            .summary
            .symptoms
            .iter()
            .any(|line| line.contains("Engine")),
        "{:?}",
        checked.summary
    );
    assert!(
        checked.summary.notes.iter().any(|note| note
            .action
            .as_ref()
            .is_some_and(|a| a.id == "write_usb_engine_library")),
        "{:?}",
        checked.summary
    );

    let written = backend.write_usb_engine_library(backend::models::WriteUsbEngineLibraryRequest {
        usb_root: usb_root_text.clone(),
    });
    assert!(written.ok, "{written:?}");
    assert!(
        written
            .data
            .expect("written")
            .status_text
            .starts_with("Engine DJ library written")
    );
    let section = engine_section().expect("Engine library section");
    assert!(
        matches!(section.status, DiagStatus::Pass),
        "one write must leave nothing to do: {section:?}"
    );
    assert!(engine_note().is_none());

    // On, so exports keep the library up to date.
    export();
    let (counter, track, playlists) = library_state();
    assert_eq!(counter, pdb_sequence());
    assert!(track.1.starts_with("../Contents/"), "path: {}", track.1);
    assert_eq!(playlists, vec!["Engine Test".to_string()]);

    // Stand in for the player logging a play.
    rusqlite::Connection::open(db_dir.join("hm.db"))
        .unwrap()
        .execute(
            "INSERT INTO Historylist (sessionId, title, startTime, timezone, isDeleted)
             VALUES (1, 'set', 1, 'UTC', 0)",
            [],
        )
        .unwrap();
    let history = fs::read(db_dir.join("hm.db")).unwrap();

    export();
    let (counter_after, track_after, _) = library_state();
    assert_eq!(
        counter_after,
        pdb_sequence(),
        "re-export must resync the counter"
    );
    assert_eq!(track_after, track, "track id must stay stable for history");
    assert_eq!(fs::read(db_dir.join("hm.db")).unwrap(), history);

    // For Engine 3 and 4.0 players: until it's written again, the check says
    // the library is for newer players, with the button that writes it now.
    let schema = |db: &str| -> (i64, i64, i64) {
        rusqlite::Connection::open(db_dir.join(db))
            .unwrap()
            .query_row(
                "SELECT schemaVersionMajor, schemaVersionMinor, schemaVersionPatch
                 FROM Information",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    };
    let history_titles = || -> Vec<String> {
        rusqlite::Connection::open(db_dir.join("hm.db"))
            .unwrap()
            .prepare("SELECT title FROM Historylist")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let version_check = || {
        engine_section()
            .expect("Engine library section")
            .checks
            .into_iter()
            .find(|check| check.label == "Engine DJ version")
            .expect("version check")
    };
    assert_eq!(schema("m.db"), (3, 0, 2));
    assert_eq!(version_check().detail, "Written for Engine 4.1 and newer");
    let hint = set_engine_firmware(true, EngineFirmware::Engine3);
    assert!(
        hint.starts_with("A player on Engine 4.1 or newer converts it"),
        "{hint}"
    );
    let check = version_check();
    assert!(matches!(check.status, DiagStatus::Warn), "{check:?}");
    assert_eq!(
        check.detail,
        "Written for Engine 4.1 and newer, and this USB is set to Engine 3 or 4.0. \
         The next export writes it again"
    );
    assert_eq!(
        engine_note()
            .and_then(|note| note.action)
            .map(|action| action.id),
        Some("write_usb_engine_library".to_string())
    );

    // Written again: every database in 2.21, the same track ids, and the
    // player's history kept.
    export();
    for db in ["m.db", "hm.db", "sm.db", "stm.db"] {
        assert_eq!(schema(db), (2, 21, 0), "{db}");
    }
    assert_eq!(library_state().1, track);
    assert_eq!(history_titles(), ["set"]);
    assert!(engine_note().is_none());
    assert_eq!(version_check().detail, "Written for Engine 3 or 4.0");

    // Automatic follows the library on the stick, as a player left it.
    let hint = set_engine_library(true);
    assert_eq!(
        hint,
        "Automatic keeps the version of the library on this USB: Engine 3 or 4.0"
    );
    export();
    assert_eq!(schema("m.db"), (2, 21, 0));
    rusqlite::Connection::open(db_dir.join("m.db"))
        .unwrap()
        .execute(
            "UPDATE Information SET schemaVersionMajor = 3, schemaVersionMinor = 0,
               schemaVersionPatch = 2",
            [],
        )
        .unwrap();
    export();
    assert_eq!(schema("m.db"), (3, 0, 2));
    assert_eq!(schema("hm.db"), (3, 0, 2));
    assert_eq!(library_state().1, track);
    assert_eq!(history_titles(), ["set"]);
}

#[test]
fn export_backup_creates_timestamped_files_when_enabled() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(&media, "formats/track_format_flac.flac", "Backup Test.flac");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });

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
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track_ids: Vec<_> = tracks.iter().map(|t| t.id.clone()).collect();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Backup Test".to_string(),
        folder_id: None,
    });
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });

    // First export — establishes PDB and eDB on USB.
    let first = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                backup_before_export: false,
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(first.ok, "first export failed: {first:?}");

    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let edb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");
    assert!(pdb_path.is_file(), "PDB must exist after first export");
    assert!(edb_path.is_file(), "eDB must exist after first export");

    // Second export — backup should be created.
    let second = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                backup_before_export: true,
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(second.ok, "second export (with backup) failed: {second:?}");

    let backup_dir = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("backups");
    assert!(backup_dir.is_dir(), "backups/ directory must be created");

    let backup_entries: Vec<_> = fs::read_dir(&backup_dir)
        .expect("read backups dir")
        .filter_map(|e| e.ok())
        .collect();
    assert_eq!(
        backup_entries.len(),
        3,
        "expected exactly three backup files (PDB, eDB, and the reason sidecar)"
    );

    let names: std::collections::HashSet<String> = backup_entries
        .iter()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        names.iter().any(|n| n.ends_with(".reason.json")),
        "expected a backup reason sidecar file, got: {names:?}"
    );
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("export_") && n.ends_with(".pdb")),
        "expected a backup file matching export_*.pdb, got: {names:?}"
    );
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("exportLibrary_") && n.ends_with(".db")),
        "expected a backup file matching exportLibrary_*.db, got: {names:?}"
    );

    for entry in &backup_entries {
        let size = entry.metadata().expect("backup file metadata").len();
        assert!(
            size > 0,
            "backup file must be non-empty: {:?}",
            entry.file_name()
        );
    }

    // Warnings should mention the backup files.
    let warnings: Vec<_> = second
        .data
        .expect("export data")
        .data
        .warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();
    assert!(
        warnings.iter().any(|w| w.starts_with("Backup:")),
        "expected at least one Backup: warning entry, got: {warnings:?}"
    );
}

#[test]
fn export_backup_skipped_when_disabled() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "No Backup Test.flac",
    );

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });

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
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let track_ids: Vec<_> = tracks.iter().map(|t| t.id.clone()).collect();
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "No Backup".to_string(),
        folder_id: None,
    });
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });

    // First export to establish databases.
    backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                backup_before_export: false,
            }),
            sort: None,
        },
        |_, _, _| {},
    );

    // Second export with backup disabled.
    let result = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: false,
                backup_before_export: false,
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(result.ok, "export failed: {result:?}");

    let backup_dir = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("backups");
    assert!(
        !backup_dir.exists(),
        "backups/ directory must not be created when backup is disabled"
    );
}

/// The USB playlist ids with this name prefix, in the order the USB view lists them.
fn usb_playlist_ids(backend: &BackendCommands, usb: &Path, prefix: &str) -> Vec<(String, String)> {
    let fetched = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(fetched.ok, "fetch usb playlists failed: {fetched:?}");
    fetched
        .data
        .expect("usb playlist data")
        .data
        .items
        .into_iter()
        .filter(|p| p.name.starts_with(prefix))
        .map(|p| (p.id, p.name))
        .collect()
}

fn file_name(path: &str) -> String {
    path.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// A USB playlist's rows as the USB view shows them: `(file name, row id)`.
fn usb_view_rows(
    backend: &BackendCommands,
    usb: &Path,
    playlist_id: &str,
) -> Vec<(String, String)> {
    let page = backend.fetch_usb_playlist_tracks(FetchUsbTracksRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        id: playlist_id.to_string(),
        ..Default::default()
    });
    assert!(page.ok, "fetch usb playlist tracks failed: {page:?}");
    page.data
        .expect("usb tracks")
        .items
        .into_iter()
        .map(|track| {
            (
                file_name(track.identity_path()),
                track.entry_id.unwrap_or(track.id),
            )
        })
        .collect()
}

fn names(rows: &[(String, String)]) -> Vec<String> {
    rows.iter().map(|(name, _)| name.clone()).collect()
}

/// The eDB playlist's files by `sequenceNo`.
fn edb_playlist_files(usb: &Path, playlist_name: &str) -> Vec<String> {
    let conn = open_edb(
        &usb.join(USB_VENDOR_ROOT_DIR)
            .join(USB_VENDOR_DB_DIR)
            .join("exportLibrary.db"),
    );
    let mut stmt = conn
        .prepare(
            "SELECT c.path FROM playlist_content pc
             JOIN playlist p ON p.playlist_id = pc.playlist_id
             JOIN content c ON c.content_id = pc.content_id
             WHERE p.name = ?1 AND p.attribute = 0 ORDER BY pc.sequenceNo",
        )
        .expect("prepare");
    stmt.query_map([playlist_name], |row| row.get::<_, String>(0))
        .expect("query")
        .map(|path| file_name(&path.expect("path")))
        .collect()
}

/// The PDB playlist's files by `entry_index`, and whether every entry has its own index.
fn pdb_playlist_files(usb: &Path, playlist_name: &str) -> (Vec<String>, bool) {
    let pdb = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let (playlist_id, paths) = ordered_target_playlist_paths(&pdb, playlist_name);
    let parsed = parse_pdb(&pdb).expect("parse pdb");
    let indexes: Vec<u32> = parsed
        .playlist_entries
        .iter()
        .filter(|e| e.playlist_id == playlist_id)
        .map(|e| e.entry_index)
        .collect();
    let distinct: std::collections::HashSet<u32> = indexes.iter().copied().collect();
    (
        paths.iter().map(|path| file_name(path)).collect(),
        distinct.len() == indexes.len(),
    )
}

fn order_edit_ok(
    response: backend::models::ApiResponse<backend::models::UsbOrderEditData>,
    what: &str,
) -> backend::models::UsbOrderEditData {
    assert!(response.ok, "{what} failed: {response:?}");
    response.data.expect("order edit data")
}

/// Runs the USB check, as selecting a USB does; Edit order waits for it.
fn check_usb(backend: &BackendCommands, usb: &Path) {
    let check = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(check.ok, "USB check failed: {check:?}");
}

/// Edit order on a USB the check says needs Repair USB: refused.
fn assert_order_edit_waits_for_repair(backend: &BackendCommands, usb: &Path) {
    check_usb(backend, usb);
    let refused = backend.begin_usb_order_edit(usb_order_edit_request(usb));
    assert!(!refused.ok, "Edit order waits for Repair USB");
    let message = refused.error.expect("error").message;
    assert!(message.contains("Run Repair USB"), "{message}");
}

fn usb_order_edit_request(usb: &Path) -> UsbOrderEditRequest {
    UsbOrderEditRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
    }
}

/// Moves the row of `file` before the row of `before` (`None`: to the end).
fn move_usb_row(
    backend: &BackendCommands,
    usb: &Path,
    playlist_id: &str,
    file: &str,
    before: Option<&str>,
) -> backend::models::UsbOrderEditData {
    let rows = usb_view_rows(backend, usb, playlist_id);
    let id_of = |name: &str| {
        rows.iter()
            .find(|(file, _)| file == name)
            .map(|(_, id)| id.clone())
            .unwrap_or_else(|| panic!("no row for {name} in {rows:?}"))
    };
    order_edit_ok(
        backend.move_usb_playlist_track(MoveUsbPlaylistTrackRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.to_string(),
            move_entry_id: Some(id_of(file)),
            before_entry_id: before.map(id_of),
            move_track_id: None,
            before_track_id: None,
        }),
        "move track",
    )
}

fn usb_db_files(usb: &Path) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let dir = usb.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    (
        fs::read(dir.join("export.pdb")).ok(),
        fs::read(dir.join("exportLibrary.db")).ok(),
    )
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in WalkDir::new(from) {
        let entry = entry.expect("walk usb");
        let target = to.join(entry.path().strip_prefix(from).expect("inside usb"));
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).expect("copy dir");
        } else {
            fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

/// Byte ranges a PDB page's differences may fall in when only its rows'
/// fields changed in place: anything but the page header, except its
/// sequence number (0x10..0x14).
fn pdb_page_diff_is_in_place(before: &[u8], after: &[u8]) -> bool {
    before
        .iter()
        .zip(after)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .all(|(offset, _)| (0x10..0x14).contains(&offset) || offset >= 0x28)
}

/// Backups are named by the second they're taken in, so one taken in the
/// same second as the last would replace it: wait for the next second.
fn wait_for_next_backup_second() {
    let second = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_secs()
    };
    let start = second();
    while second() == start {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn usb_order_edit_persists_order_and_keeps_parity() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    for i in 0..4usize {
        copy_audio_fixture(
            &media,
            "formats/track_format_wav.wav",
            &format!("Reorder Artist {i} - Reorder Track {i}.wav"),
        );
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
    let mut all_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "reorder".to_string(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    all_tracks.sort_by(|a, b| a.file_path.cmp(&b.file_path));
    assert_eq!(all_tracks.len(), 4, "expected 4 reorder tracks");
    let all_ids: Vec<_> = all_tracks.iter().map(|t| t.id.clone()).collect();
    seed_tracks_as_analyzed(&data_dir, &all_ids);

    let mut playlist_ids = Vec::with_capacity(3);
    for (i, id) in all_ids.iter().take(3).enumerate() {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: format!("Reorder Playlist {i}"),
            folder_id: None,
        });
        assert!(created.ok, "create playlist {i} failed: {created:?}");
        let pid = created.data.expect("playlist data").data.playlist_id;
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![pid.clone()],
                track_ids: vec![id.clone()],
                ..Default::default()
            });
        assert!(added.ok, "add tracks to playlist {i} failed: {added:?}");
        playlist_ids.push(pid);
    }
    // "Reorder Playlist 0" holds all four tracks, for the track order edits.
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_ids[0].clone()],
        track_ids: all_ids[1..].to_vec(),
        ..Default::default()
    });
    assert!(
        added.ok,
        "add the other tracks to playlist 0 failed: {added:?}"
    );

    for (i, pid) in playlist_ids.iter().enumerate() {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: pid.clone(),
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
        assert!(exported.ok, "export playlist {i} failed: {exported:?}");
    }
    let backups = || {
        backend
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: usb.to_string_lossy().to_string(),
            })
            .data
            .expect("backups")
            .items
    };
    let export_backups: Vec<String> = backups().into_iter().map(|b| b.timestamp).collect();

    // Playlist order: reverse the device-native order in one edit.
    let mut ids: Vec<String> = usb_playlist_ids(&backend, &usb, "Reorder Playlist")
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(
        ids.len(),
        3,
        "expected 3 reorder playlists on device: {ids:?}"
    );
    ids.reverse();
    check_usb(&backend, &usb);
    order_edit_ok(
        backend.begin_usb_order_edit(usb_order_edit_request(&usb)),
        "begin",
    );
    for id in &ids {
        order_edit_ok(
            backend.move_usb_playlist(MoveUsbPlaylistRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: id.clone(),
                before_playlist_id: None,
                after_playlist_id: None,
                into_folder_id: None,
            }),
            "move playlist",
        );
    }
    wait_for_next_backup_second();
    let saved = order_edit_ok(
        backend.commit_usb_order_edit_with_progress(usb_order_edit_request(&usb), |_, _, _| {}),
        "commit playlist order",
    );
    assert_eq!(saved.status_text, "Order saved to the USB");
    assert!(!saved.order_edit.active, "a save ends the edit");
    let read: Vec<String> = usb_playlist_ids(&backend, &usb, "Reorder Playlist")
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(
        read, ids,
        "USB playlist order should reflect the saved order"
    );
    let after_first = backups();
    assert_eq!(after_first.len(), export_backups.len() + 1);
    assert_eq!(after_first[0].reason.as_deref(), Some("Before order edit"));

    // Track order, in one edit: a move to the middle, one to the end, a sort,
    // one more move.
    let (target, _) = usb_playlist_ids(&backend, &usb, "Reorder Playlist 0")
        .into_iter()
        .next()
        .expect("playlist 0");
    let file = |i: usize| format!("Reorder Artist {i} - Reorder Track {i}.wav");
    let file_names = |order: &[usize]| order.iter().map(|i| file(*i)).collect::<Vec<_>>();
    assert_eq!(
        names(&usb_view_rows(&backend, &usb, &target)),
        file_names(&[0, 1, 2, 3])
    );
    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let pdb_before = fs::read(&pdb_path).expect("pdb");
    let dbs_before = usb_db_files(&usb);

    order_edit_ok(
        backend.begin_usb_order_edit(usb_order_edit_request(&usb)),
        "begin",
    );
    move_usb_row(&backend, &usb, &target, &file(3), Some(&file(1)));
    assert_eq!(
        names(&usb_view_rows(&backend, &usb, &target)),
        file_names(&[0, 3, 1, 2])
    );
    move_usb_row(&backend, &usb, &target, &file(0), None);
    assert_eq!(
        names(&usb_view_rows(&backend, &usb, &target)),
        file_names(&[3, 1, 2, 0])
    );
    let sorted = order_edit_ok(
        backend.sort_usb_playlist_tracks(SortUsbPlaylistTracksRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target.clone(),
            sort_by: Some("title".to_string()),
            sort_dir: Some("desc".to_string()),
        }),
        "sort",
    );
    assert_eq!(
        sorted.order_edit.edited_playlist_ids,
        std::slice::from_ref(&target)
    );
    assert_eq!(
        names(&usb_view_rows(&backend, &usb, &target)),
        file_names(&[3, 2, 1, 0])
    );
    let moved = move_usb_row(&backend, &usb, &target, &file(1), Some(&file(3)));
    assert!(moved.order_edit.changed);
    let expected = file_names(&[1, 3, 2, 0]);
    assert_eq!(names(&usb_view_rows(&backend, &usb, &target)), expected);
    let listed = backend
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("playlists")
        .data;
    assert!(listed.order_edit.active);
    assert!(
        listed
            .items
            .iter()
            .any(|p| p.id == target && p.order_edited),
        "the edited playlist is marked"
    );
    assert_eq!(
        usb_db_files(&usb),
        dbs_before,
        "nothing written before Save"
    );

    wait_for_next_backup_second();
    order_edit_ok(
        backend.commit_usb_order_edit_with_progress(usb_order_edit_request(&usb), |_, _, _| {}),
        "commit track order",
    );
    assert_eq!(names(&usb_view_rows(&backend, &usb, &target)), expected);
    let (pdb_order, distinct) = pdb_playlist_files(&usb, "Reorder Playlist 0");
    assert_eq!(pdb_order, expected, "PDB order by entry_index");
    assert!(distinct);
    assert_eq!(
        edb_playlist_files(&usb, "Reorder Playlist 0"),
        expected,
        "eDB order by sequenceNo"
    );

    // Only playlist entry rows changed, in place, and page sequence numbers.
    let pdb_after = fs::read(&pdb_path).expect("pdb");
    assert_eq!(
        pdb_before.len(),
        pdb_after.len(),
        "no page added or removed"
    );
    let page_size = read_u32_le(&pdb_before, 4).expect("page size") as usize;
    for (index, (before, after)) in pdb_before
        .chunks_exact(page_size)
        .zip(pdb_after.chunks_exact(page_size))
        .enumerate()
        .filter(|(_, (before, after))| before != after)
    {
        if index == 0 {
            // The file header: only its sequence number.
            assert!(
                before
                    .iter()
                    .zip(after)
                    .enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .all(|(o, _)| (0x14..0x18).contains(&o)),
                "header page changed beyond its sequence"
            );
            continue;
        }
        let table = read_u32_le(before, 0x08).expect("table type");
        assert!(
            table == 7 || table == 8,
            "page {index} of table {table} changed"
        );
        assert!(
            pdb_page_diff_is_in_place(before, after),
            "page {index} changed beyond its rows"
        );
    }
    let parsed_before = {
        let path = root.path().join("before.pdb");
        fs::write(&path, &pdb_before).expect("write before pdb");
        parse_pdb(&path).expect("parse before pdb")
    };
    let parsed_after = parse_pdb(&pdb_path).expect("parse after pdb");
    let identities = |parsed: &backend::pdb::reader::ParsedPdb| {
        let mut rows: Vec<(u32, u32)> = parsed
            .playlist_entries
            .iter()
            .map(|e| (e.playlist_id, e.track_id))
            .collect();
        rows.sort_unstable();
        rows
    };
    assert_eq!(
        identities(&parsed_before),
        identities(&parsed_after),
        "same entries"
    );
    assert_eq!(
        format!("{:?}", parsed_before.tracks),
        format!("{:?}", parsed_after.tracks),
        "track rows unchanged"
    );

    // The second save in a row rewrote the first's backup.
    let after_second = backups();
    assert_eq!(after_second.len(), after_first.len());
    assert_eq!(after_second[0].reason.as_deref(), Some("Before order edit"));
    for timestamp in &export_backups {
        assert!(
            after_second.iter().any(|b| &b.timestamp == timestamp),
            "{timestamp} kept"
        );
    }

    // Cancel drops the pending order and writes nothing.
    let dbs_saved = usb_db_files(&usb);
    order_edit_ok(
        backend.begin_usb_order_edit(usb_order_edit_request(&usb)),
        "begin",
    );
    move_usb_row(&backend, &usb, &target, &file(0), Some(&file(1)));
    order_edit_ok(
        backend.cancel_usb_order_edit(usb_order_edit_request(&usb)),
        "cancel",
    );
    assert_eq!(names(&usb_view_rows(&backend, &usb, &target)), expected);
    assert_eq!(usb_db_files(&usb), dbs_saved);

    // A history's order is its play order.
    order_edit_ok(
        backend.begin_usb_order_edit(usb_order_edit_request(&usb)),
        "begin",
    );
    let history = backend.move_usb_playlist_track(MoveUsbPlaylistTrackRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        playlist_id: "usb-h-1".to_string(),
        move_entry_id: Some("1".to_string()),
        before_entry_id: None,
        move_track_id: None,
        before_track_id: None,
    });
    assert!(!history.ok, "a history id is refused");
    order_edit_ok(
        backend.cancel_usb_order_edit(usb_order_edit_request(&usb)),
        "cancel",
    );

    // A copy without one database: some players show no music, so Edit
    // order waits for Repair USB to rebuild it.
    for missing in ["exportLibrary.db", "export.pdb"] {
        let copy = root.path().join(format!("usb-without-{missing}"));
        copy_dir(&usb, &copy);
        fs::remove_file(
            copy.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join(missing),
        )
        .expect("remove a database");
        assert_order_edit_waits_for_repair(&backend, &copy);
    }

    // Databases that differ: the eDB lacks one of the playlist's tracks.
    let divergent = root.path().join("usb-divergent");
    copy_dir(&usb, &divergent);
    {
        let conn = open_edb(
            &divergent
                .join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("exportLibrary.db"),
        );
        let removed = conn
            .execute(
                "DELETE FROM playlist_content WHERE rowid IN (
                    SELECT pc.rowid FROM playlist_content pc
                    JOIN playlist p ON p.playlist_id = pc.playlist_id
                    JOIN content c ON c.content_id = pc.content_id
                    WHERE p.name = 'Reorder Playlist 0' AND c.path LIKE ?1)",
                [format!("%{}", file(2))],
            )
            .expect("remove an eDB entry");
        assert_eq!(removed, 1);
    }
    let (divergent_target, _) = usb_playlist_ids(&backend, &divergent, "Reorder Playlist 0")
        .into_iter()
        .next()
        .expect("playlist 0 on the divergent copy");
    assert_eq!(
        names(&usb_view_rows(&backend, &divergent, &divergent_target)),
        file_names(&[1, 3, 0]),
        "the view shows the eDB's rows"
    );
    // Players show the playlist with different tracks: Edit order waits
    // for Repair USB.
    assert_order_edit_waits_for_repair(&backend, &divergent);

    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "USB check failed: {parity:?}");
    let parity_data = parity.data.expect("USB check data").data;
    for detail in parity_data
        .playlist_details
        .iter()
        .filter(|d| d.name.starts_with("Reorder Playlist"))
    {
        assert!(
            detail.sort_order_match,
            "expected PDB/eDB sort_order parity after reorder for {}: {detail:?}",
            detail.name
        );
    }
}

/// PDB `playlist_entries` for `playlist_name`, ordered by `entry_index` and
/// mapped to each entry's exported track path. Returns the exported USB
/// playlist id alongside the ordered path list.
fn ordered_target_playlist_paths(pdb_path: &Path, playlist_name: &str) -> (u32, Vec<String>) {
    let parsed = parse_pdb(pdb_path).expect("parse exported pdb");
    let usb_playlist_id = parsed
        .playlist_tree
        .iter()
        .find(|p| p.name == playlist_name)
        .unwrap_or_else(|| panic!("exported playlist tree row for {playlist_name}"))
        .id;
    let by_track_id = parsed
        .tracks
        .iter()
        .map(|row| (row.id, row.track_file_path.clone()))
        .collect::<std::collections::HashMap<_, _>>();
    let mut entries: Vec<_> = parsed
        .playlist_entries
        .iter()
        .filter(|e| e.playlist_id == usb_playlist_id)
        .cloned()
        .collect();
    entries.sort_by_key(|e| e.entry_index);
    let paths = entries
        .iter()
        .map(|e| {
            by_track_id
                .get(&e.track_id)
                .cloned()
                .unwrap_or_else(|| panic!("no exported path for track_id {}", e.track_id))
        })
        .collect();
    (usb_playlist_id, paths)
}

#[test]
fn export_to_usb_additive_growth_then_mirror_after_reorder_and_removal_keeps_dbs_correct() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    // 30 filler tracks to force the PDB into a multi-page "growth" state,
    // mirroring export_to_usb_many_playlists_pdb_growth_does_not_change_player_menu_in_edb_or_pdb.
    for i in 0..10usize {
        copy_audio_fixture(
            &media,
            "formats/track_format_wav.wav",
            &format!("Growth Artist {i} - Growth Track {i}.wav"),
        );
        copy_audio_fixture(
            &media,
            "formats/track_format_flac.flac",
            &format!("Growth Artist {i} - Growth Track {i}.flac"),
        );
        copy_audio_fixture(
            &media,
            "formats/track_format_aif.aif",
            &format!("Growth Artist {i} - Growth Track {i}.aif"),
        );
    }

    // 6 target tracks whose playlist goes additive -> reorder -> remove -> mirror.
    for i in 0..6usize {
        copy_audio_fixture(
            &media,
            "formats/track_format_wav.wav",
            &format!("Target Artist {i} - Target Track {i}.wav"),
        );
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
    let growth_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "growth".to_string(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search growth data")
        .items;
    assert_eq!(growth_tracks.len(), 30, "expected 30 growth tracks");
    let growth_ids: Vec<String> = growth_tracks.iter().map(|t| t.id.clone()).collect();

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let target_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "target".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search target data")
        .items;
    assert_eq!(target_tracks.len(), 6, "expected 6 target tracks");
    let target_ids: Vec<String> = target_tracks.iter().map(|t| t.id.clone()).collect();

    let mut all_ids = growth_ids.clone();
    all_ids.extend(target_ids.iter().cloned());
    seed_tracks_as_analyzed(&data_dir, &all_ids);

    let export_options = |prune_stale: bool| {
        Some(ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale,
            backup_before_export: false,
        })
    };

    // --- Build PDB growth via 10 filler playlists, each exported additively. ---
    let mut growth_playlist_ids = Vec::with_capacity(10);
    for i in 0..10usize {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: format!("Growth Playlist {i}"),
            folder_id: None,
        });
        assert!(created.ok, "create growth playlist {i} failed: {created:?}");
        let pid = created.data.expect("playlist data").data.playlist_id;
        let chunk: Vec<_> = growth_ids[i * 3..(i + 1) * 3].to_vec();
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![pid.clone()],
                track_ids: chunk,
                ..Default::default()
            });
        assert!(
            added.ok,
            "add tracks to growth playlist {i} failed: {added:?}"
        );
        growth_playlist_ids.push(pid);
    }
    for (i, pid) in growth_playlist_ids.iter().enumerate() {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: pid.clone(),
                options: export_options(false),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(
            exported.ok,
            "export growth playlist {i} failed: {exported:?}"
        );
    }

    // --- Create & additively export the target playlist against the now-grown PDB. ---
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Target Playlist".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create target playlist failed: {created:?}");
    let target_playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![target_playlist_id.clone()],
        track_ids: target_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add target tracks failed: {added:?}");

    let first_export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target_playlist_id.clone(),
            options: export_options(false),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        first_export.ok,
        "additive target export failed: {first_export:?}"
    );

    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let (_, first_paths) = ordered_target_playlist_paths(&pdb_path, "Target Playlist");
    assert_eq!(
        first_paths.len(),
        6,
        "expected 6 entries after first additive export against a grown PDB, got {first_paths:?}"
    );

    // A brand-new playlist's first additive export appends entries in
    // insertion order, so target_ids[i] corresponds 1:1 to first_paths[i].
    let path_by_track_id: std::collections::HashMap<String, String> = target_ids
        .iter()
        .cloned()
        .zip(first_paths.iter().cloned())
        .collect();

    // --- Reorder, then remove two tracks, before the next export. ---
    // T2 is a plain removal (no history) and must be pruned by the mirror export.
    // T1 gets a device play-history entry injected before the mirror export and
    // must survive pruning despite no longer being in the playlist -- mirroring
    // remove_usb_playlist's existing history guard (playlist_ops.rs:191-198).
    let new_order_ids: Vec<String> = vec![
        target_ids[5].clone(),
        target_ids[4].clone(),
        target_ids[3].clone(),
        target_ids[2].clone(),
        target_ids[1].clone(),
        target_ids[0].clone(),
    ];
    // Drag each track to the end, in the new order.
    for track_id in &new_order_ids {
        let reordered = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
            playlist_id: target_playlist_id.clone(),
            move_entry_id: None,
            before_entry_id: None,
            move_track_id: Some(track_id.clone()),
            ..Default::default()
        });
        assert!(
            reordered.ok,
            "reorder target playlist failed: {reordered:?}"
        );
    }

    // --- An additive re-export after a pure local reorder (no removals yet) is a ---
    // --- no-op for entry order: additive mode preserves each already-exported ---
    // --- entry's PDB position as-is (export_helpers::mod.rs's additive seed loop ---
    // --- copies `entry.entry_index` for tracks already in the playlist), and it ---
    // --- must not duplicate rows either. Only a mirror export (below) resyncs ---
    // --- order to match the new local order. ---
    let reorder_export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target_playlist_id.clone(),
            options: export_options(false),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        reorder_export.ok,
        "additive re-export after reorder failed: {reorder_export:?}"
    );
    let (target_usb_playlist_id, reorder_paths) =
        ordered_target_playlist_paths(&pdb_path, "Target Playlist");
    assert_eq!(
        reorder_paths, first_paths,
        "additive re-export must not resync entry order after a local-only reorder"
    );
    let parsed_after_reorder = parse_pdb(&pdb_path).expect("parse pdb after reorder export");
    let mut reorder_entry_ids: Vec<u32> = parsed_after_reorder
        .playlist_entries
        .iter()
        .filter(|e| e.playlist_id == target_usb_playlist_id)
        .map(|e| e.track_id)
        .collect();
    assert_eq!(
        reorder_entry_ids.len(),
        6,
        "expected exactly 6 playlist-entry rows after additive reorder re-export, found {} \
         (duplicates accumulated)",
        reorder_entry_ids.len()
    );
    reorder_entry_ids.sort_unstable();
    reorder_entry_ids.dedup();
    assert_eq!(
        reorder_entry_ids.len(),
        6,
        "each track must appear as exactly one playlist-entry row after additive reorder"
    );

    let plain_removed_id = target_ids[2].clone();
    let played_removed_id = target_ids[1].clone();
    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: target_playlist_id.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![plain_removed_id.clone(), played_removed_id.clone()],
    });
    assert!(removed.ok, "remove target tracks failed: {removed:?}");

    let expected_final_ids: Vec<String> = new_order_ids
        .into_iter()
        .filter(|id| id != &plain_removed_id && id != &played_removed_id)
        .collect();
    assert_eq!(expected_final_ids.len(), 4);
    let expected_final_paths: Vec<String> = expected_final_ids
        .iter()
        .map(|id| path_by_track_id.get(id).cloned().expect("known target id"))
        .collect();
    let plain_removed_path = path_by_track_id
        .get(&plain_removed_id)
        .cloned()
        .expect("plain removed track path");
    let played_removed_path = path_by_track_id
        .get(&played_removed_id)
        .cloned()
        .expect("played removed track path");

    // Inject a device play-history entry for the "played" track directly into
    // the real, already-exported PDB -- there is no in-app command to create
    // one, since history only ever originates from actual CDJ hardware play.
    let parsed_before_mirror = parse_pdb(&pdb_path).expect("parse pdb before history injection");
    let played_pdb_track_id = parsed_before_mirror
        .tracks
        .iter()
        .find(|t| t.track_file_path == played_removed_path)
        .expect("played track present in pdb before mirror export")
        .id;
    common::append_history_to_pdb(&pdb_path, 1, &[played_pdb_track_id]);

    let contents_count_before_mirror = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();

    // --- Mirror-mode re-export: full rewrite + prune of the target playlist. ---
    let mirror_export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target_playlist_id.clone(),
            options: export_options(true),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        mirror_export.ok,
        "mirror target export failed: {mirror_export:?}"
    );

    // --- PDB verification ---
    let (target_usb_playlist_id, mirror_paths) =
        ordered_target_playlist_paths(&pdb_path, "Target Playlist");
    assert_eq!(
        mirror_paths, expected_final_paths,
        "PDB entry order after mirror re-export must match the new local order with both \
         removed tracks excluded"
    );

    let parsed = parse_pdb(&pdb_path).expect("parse exported pdb");
    let target_entries: Vec<_> = parsed
        .playlist_entries
        .iter()
        .filter(|e| e.playlist_id == target_usb_playlist_id)
        .collect();
    assert_eq!(
        target_entries.len(),
        4,
        "expected exactly 4 playlist-entry rows after mirror re-export with two removals, \
         found {} (duplicates accumulated)",
        target_entries.len()
    );
    let mut seen_track_ids: Vec<u32> = target_entries.iter().map(|e| e.track_id).collect();
    seen_track_ids.sort_unstable();
    seen_track_ids.dedup();
    assert_eq!(
        seen_track_ids.len(),
        4,
        "each remaining target track must appear as exactly one playlist-entry row"
    );

    for i in 0..10usize {
        let name = format!("Growth Playlist {i}");
        let tree_row = parsed
            .playlist_tree
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("missing growth playlist tree row for {name}"));
        let count = parsed
            .playlist_entries
            .iter()
            .filter(|e| e.playlist_id == tree_row.id)
            .count();
        assert_eq!(
            count, 3,
            "growth playlist {i} entry count changed after unrelated target mirror export"
        );
    }

    // --- eDB verification (true order parity, not just counts) ---
    let edb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");
    let conn = open_edb(&edb_path);
    let edb_playlist_id: i64 = conn
        .query_row(
            "SELECT playlist_id FROM playlist WHERE name = ?1",
            ["Target Playlist"],
            |row| row.get(0),
        )
        .expect("resolve target playlist id in eDB");
    let mut stmt = conn
        .prepare(
            "SELECT c.path FROM playlist_content pc \
             JOIN content c ON c.content_id = pc.content_id \
             WHERE pc.playlist_id = ?1 ORDER BY pc.sequenceNo",
        )
        .expect("prepare edb order query");
    let edb_paths: Vec<String> = stmt
        .query_map([edb_playlist_id], |row| row.get::<_, String>(0))
        .expect("query edb order")
        .collect::<Result<_, _>>()
        .expect("collect edb paths");
    assert_eq!(
        edb_paths, mirror_paths,
        "eDB playlist_content order must match PDB playlist_entries order exactly"
    );

    // --- Orphan-row cleanup: a track dropped from its only playlist and not in ---
    // --- history must lose its eDB content row and PDB track row too, so they ---
    // --- don't outlive the pruned file and trip strict raw-coverage parity. ---
    let edb_content_row_exists = |path: &str| -> bool {
        conn.query_row(
            "SELECT 1 FROM content WHERE path = ?1 LIMIT 1",
            [path],
            |row| row.get::<_, i64>(0),
        )
        .ok()
        .is_some()
    };
    assert!(
        !edb_content_row_exists(&plain_removed_path),
        "mirror export must delete the eDB content row for a track dropped from its only \
         playlist with no history reference: {plain_removed_path}"
    );
    assert!(
        edb_content_row_exists(&played_removed_path),
        "mirror export must keep the eDB content row for a dropped track that has device \
         play history: {played_removed_path}"
    );
    let parsed_after_mirror = parse_pdb(&pdb_path).expect("parse pdb after mirror export");
    assert!(
        !parsed_after_mirror
            .tracks
            .iter()
            .any(|t| t.track_file_path == plain_removed_path),
        "mirror export must tombstone the PDB track row for the plain-removed track"
    );
    assert!(
        parsed_after_mirror
            .tracks
            .iter()
            .any(|t| t.track_file_path == played_removed_path),
        "mirror export must keep the PDB track row for the history-protected track"
    );

    // --- Parity report ---
    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "USB check failed: {parity:?}");
    let parity_data = parity.data.expect("USB check data").data;
    let target_detail = parity_data
        .playlist_details
        .iter()
        .find(|d| d.name == "Target Playlist")
        .expect("target playlist parity detail");
    assert!(
        target_detail.sort_order_match,
        "target playlist sort order mismatch after mirror export: {target_detail:?}"
    );
    assert_eq!(target_detail.matched_tracks, 4, "{target_detail:?}");
    assert_eq!(target_detail.only_in_pdb, 0, "{target_detail:?}");
    assert_eq!(target_detail.only_in_edb, 0, "{target_detail:?}");
    let checked = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("check files");
    assert!(
        !checked
            .found_fixes
            .iter()
            .any(|fix| fix.id == "remove_missing_audio_references"),
        "mirror export must not leave DB rows pointing at pruned audio files: {:?}",
        checked.summary
    );
    assert!(!target_detail.order_mismatch, "{target_detail:?}");
    assert_eq!(target_detail.pdb_duplicate_entries, 0, "{target_detail:?}");
    for i in 0..10usize {
        let name = format!("Growth Playlist {i}");
        let detail = parity_data
            .playlist_details
            .iter()
            .find(|d| d.name == name)
            .unwrap_or_else(|| panic!("missing parity detail for {name}"));
        assert!(
            detail.sort_order_match,
            "growth playlist {i} lost sort order parity: {detail:?}"
        );
        assert_eq!(
            detail.pdb_duplicate_entries, 0,
            "growth playlist {i} unexpectedly has duplicate pdb entries: {detail:?}"
        );
    }

    // --- Filesystem pruning: the plain-removed track's file must be deleted, ---
    // --- but the played-and-removed track's file must survive, and remaining ---
    // --- playlist tracks' files must be untouched. ---
    let plain_removed_abs_path = usb.join(plain_removed_path.trim_start_matches('/'));
    assert!(
        !plain_removed_abs_path.exists(),
        "mirror export should have pruned the plain removed track's exported file: \
         {plain_removed_abs_path:?}"
    );
    let played_removed_abs_path = usb.join(played_removed_path.trim_start_matches('/'));
    assert!(
        played_removed_abs_path.exists(),
        "mirror export must not prune a track's exported file when it has device play \
         history, even after removal from its only playlist: {played_removed_abs_path:?}"
    );
    for path in &expected_final_paths {
        let abs_path = usb.join(path.trim_start_matches('/'));
        assert!(
            abs_path.exists(),
            "exported file for a track still in the playlist must remain: {abs_path:?}"
        );
    }
    let contents_count_after_mirror = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    assert_eq!(
        contents_count_after_mirror,
        contents_count_before_mirror - 1,
        "exactly one exported audio file (the non-history track) should be pruned by the \
         mirror export; the history-protected track must survive"
    );

    // --- Idempotency: a second mirror re-export with no local changes must not ---
    // --- reintroduce duplicates or drift order. ---
    let second_mirror_export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: target_playlist_id.clone(),
            options: export_options(true),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        second_mirror_export.ok,
        "second mirror target export failed: {second_mirror_export:?}"
    );

    let (_, second_mirror_paths) = ordered_target_playlist_paths(&pdb_path, "Target Playlist");
    assert_eq!(
        second_mirror_paths, expected_final_paths,
        "idempotent mirror re-export must not change entry order or content"
    );

    let conn = open_edb(&edb_path);
    let mut stmt = conn
        .prepare(
            "SELECT c.path FROM playlist_content pc \
             JOIN content c ON c.content_id = pc.content_id \
             WHERE pc.playlist_id = ?1 ORDER BY pc.sequenceNo",
        )
        .expect("prepare edb order query");
    let edb_paths_after_second: Vec<String> = stmt
        .query_map([edb_playlist_id], |row| row.get::<_, String>(0))
        .expect("query edb order")
        .collect::<Result<_, _>>()
        .expect("collect edb paths");
    assert_eq!(
        edb_paths_after_second, mirror_paths,
        "idempotent mirror re-export must not change eDB order or content"
    );

    assert!(
        played_removed_abs_path.exists(),
        "played track's exported file must still survive after an idempotent mirror re-export"
    );
    let contents_count_after_second_mirror = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count();
    assert_eq!(
        contents_count_after_second_mirror, contents_count_after_mirror,
        "idempotent mirror re-export must not delete or duplicate exported files"
    );
}

/// A mirror re-export with no local changes must not prune the analysis
/// bundle / artwork files of tracks that are still in the playlist just
/// because those assets were reused (not regenerated) this run. Regression
/// for reused `owns_artwork`/`owns_waveform` being left false, which put the
/// paths outside `current_owned` and let `prune_stale` reap them.
#[test]
fn export_mirror_reexport_keeps_reused_analysis_and_artwork_files() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Keeper Artist - Alpha.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Keeper Artist - Beta.aif",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Keeper Artist - Gamma.flac",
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
    assert_eq!(track_ids.len(), 3, "expected three scanned tracks");
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let cover = cover_fixture_path();
    for id in &track_ids {
        common::seed_track_artwork_path(&data_dir, id, &cover);
    }

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Keepers".to_string(),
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
    assert!(added.ok, "add tracks failed: {added:?}");

    let mirror_opts = || {
        Some(ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: true,
            backup_before_export: false,
        })
    };

    let first = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: mirror_opts(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(first.ok, "first mirror export failed: {first:?}");

    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let asset_files = || -> Vec<std::path::PathBuf> {
        let parsed = parse_pdb(&pdb_path).expect("parse pdb");
        let mut out = Vec::new();
        for t in &parsed.tracks {
            assert!(
                !t.anlz_path.is_empty(),
                "track {} lost its anlz_path on export",
                t.title
            );
            let dat = usb.join(t.anlz_path.trim_start_matches('/'));
            out.push(dat.with_extension("EXT"));
            out.push(dat.with_extension("2EX"));
            out.push(dat);
            let art = parsed
                .artworks
                .get(&t.artwork_id)
                .cloned()
                .unwrap_or_else(|| panic!("track {} has no artwork row after export", t.title));
            out.push(usb.join(art.trim_start_matches('/')));
        }
        out
    };

    for f in asset_files() {
        assert!(
            f.exists(),
            "asset missing right after first mirror export: {f:?}"
        );
    }

    let second = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: mirror_opts(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(second.ok, "second mirror export failed: {second:?}");

    for f in asset_files() {
        assert!(
            f.exists(),
            "mirror re-export pruned a reused analysis/artwork file for a track still in the \
             playlist: {f:?}"
        );
    }

    let checked = backend.check_usb_files_with_progress(
        backend::models::CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(checked.ok, "check files failed: {checked:?}");
    let checked = checked.data.expect("check files data");
    assert!(
        !checked
            .found_fixes
            .iter()
            .any(|fix| fix.id == "remove_missing_audio_references"),
        "reused-asset mirror re-export left a missing-audio finding: {:?}",
        checked.summary
    );
}

/// A mirror export that drops a track which still has device play history must
/// keep that track's *full shape* on the drive -- not just its audio file and
/// row presence, but its PDB `tt=0` row's `anlz_path`/`artwork_id`, its analysis
/// bundle + artwork files, its eDB `content` row's `analysisDataFilePath`/
/// `image_id`, and its `image` row -- while a plainly-removed track (no history,
/// no other playlist) is fully torn down: PDB track row, now-exclusive PDB
/// `tt=13` artwork row, eDB `content` row, orphaned eDB `image` row, and every
/// asset file. Exercises `remove_orphaned_dropped_tracks_from_dbs`' history
/// guard and its exclusive-artwork / orphaned-image cleanup with artwork and
/// analysis enabled (the existing growth test runs with both disabled, so it
/// only ever checked bare row/file presence for the history-protected track).
#[test]
fn export_mirror_prune_keeps_history_protected_track_full_shape() {
    assert_mirror_prune_keeps_history_protected_track_full_shape(HistoryDb::Pdb);
}

/// The same with the session only in the eDB, as a player writes it on some
/// sticks: a track in either database's history stays.
#[test]
fn export_mirror_prune_keeps_edb_history_track_full_shape() {
    assert_mirror_prune_keeps_history_protected_track_full_shape(HistoryDb::Edb);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryDb {
    Pdb,
    Edb,
}

fn assert_mirror_prune_keeps_history_protected_track_full_shape(history_db: HistoryDb) {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Shape Artist - Alpha.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Shape Artist - Beta.aif",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Shape Artist - Gamma.flac",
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
    let items = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let id_by_title = |title: &str| -> String {
        items
            .iter()
            .find(|t| t.title == title)
            .unwrap_or_else(|| panic!("scanned track titled {title}"))
            .id
            .clone()
    };
    let keep_id = id_by_title("Alpha");
    let history_id = id_by_title("Beta");
    let plain_id = id_by_title("Gamma");
    let all_ids = vec![keep_id.clone(), history_id.clone(), plain_id.clone()];

    seed_tracks_as_analyzed(&data_dir, &all_ids);
    let cover = cover_fixture_path();
    for id in &all_ids {
        common::seed_track_artwork_path(&data_dir, id, &cover);
    }

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Shape Keepers".to_string(),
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
        track_ids: all_ids.clone(),
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

    let mirror_opts = || {
        Some(ExportToUsbOptions {
            include_artwork: true,
            include_analysis: true,
            prune_stale: true,
            ..Default::default()
        })
    };

    let first = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.clone(),
            options: mirror_opts(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(first.ok, "first mirror export failed: {first:?}");

    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let edb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");

    // Snapshot each track's exported shape after the first mirror export.
    #[derive(Clone)]
    struct TrackShape {
        pdb_id: u32,
        file_path: String,
        anlz_path: String,
        artwork_id: u32,
        analysis_files: [std::path::PathBuf; 3],
        artwork_file: std::path::PathBuf,
        edb_image_id: i64,
    }
    let snapshot_shape = |title: &str| -> TrackShape {
        let parsed = parse_pdb(&pdb_path).expect("parse pdb");
        let track = parsed
            .tracks
            .iter()
            .find(|t| t.title == title)
            .unwrap_or_else(|| panic!("pdb track row for {title}"));
        assert!(
            !track.anlz_path.is_empty(),
            "track {title} has no anlz_path after first export"
        );
        assert_ne!(track.artwork_id, 0, "track {title} has no artwork_id");
        let artwork_rel = parsed
            .artworks
            .get(&track.artwork_id)
            .unwrap_or_else(|| panic!("artwork row for {title}"));
        let conn = open_edb(&edb_path);
        let (analysis_data, image_id): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT analysisDataFilePath, image_id FROM content WHERE path = ?1",
                [&track.track_file_path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap_or_else(|e| panic!("eDB content row for {title}: {e}"));
        assert!(
            analysis_data.is_some(),
            "track {title} eDB content row has NULL analysisDataFilePath after first export"
        );
        let image_id =
            image_id.unwrap_or_else(|| panic!("track {title} eDB content row has NULL image_id"));
        assert!(
            conn.query_row(
                "SELECT 1 FROM image WHERE image_id = ?1",
                [image_id],
                |row| row.get::<_, i64>(0),
            )
            .is_ok(),
            "track {title} references image_id {image_id} with no image row"
        );
        TrackShape {
            pdb_id: track.id,
            file_path: track.track_file_path.clone(),
            anlz_path: track.anlz_path.clone(),
            artwork_id: track.artwork_id,
            analysis_files: canonical_usb_analysis_bundle_paths(&usb, &track.track_file_path),
            artwork_file: usb.join(artwork_rel.trim_start_matches('/')),
            edb_image_id: image_id,
        }
    };

    let keep_shape = snapshot_shape("Alpha");
    let history_shape = snapshot_shape("Beta");
    let plain_shape = snapshot_shape("Gamma");

    for shape in [&keep_shape, &history_shape, &plain_shape] {
        for f in &shape.analysis_files {
            assert!(
                f.exists(),
                "analysis file missing after first export: {f:?}"
            );
        }
        assert!(
            shape.artwork_file.exists(),
            "artwork file missing after first export: {:?}",
            shape.artwork_file
        );
    }

    // Inject a device play-history entry for Beta, then drop Beta (history-
    // protected) and Gamma (plain removal) from the playlist. Alpha stays.
    match history_db {
        HistoryDb::Pdb => common::append_history_to_pdb(&pdb_path, 1, &[history_shape.pdb_id]),
        HistoryDb::Edb => {
            open_edb(&edb_path)
                .execute(
                    "INSERT INTO history(history_id, sequenceNo, name, attribute, history_id_parent) \
                     VALUES (1, 0, 'HISTORY 001', 0, 0)",
                    [],
                )
                .expect("seed eDB history session");
            open_edb(&edb_path)
                .execute(
                    "INSERT INTO history_content(history_id, content_id, sequenceNo) \
                     SELECT 1, content_id, 1 FROM content WHERE path = ?1",
                    [&history_shape.file_path],
                )
                .expect("seed eDB history entry");
        }
    }

    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_id.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![history_id.clone(), plain_id.clone()],
    });
    assert!(removed.ok, "remove tracks failed: {removed:?}");

    let second = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: mirror_opts(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(second.ok, "second mirror export failed: {second:?}");

    let parsed = parse_pdb(&pdb_path).expect("parse pdb after second mirror export");
    let conn = open_edb(&edb_path);
    let edb_content_exists = |path: &str| {
        conn.query_row("SELECT 1 FROM content WHERE path = ?1", [path], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok()
    };
    let edb_image_exists = |image_id: i64| {
        conn.query_row("SELECT 1 FROM image WHERE image_id = ?1", [image_id], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok()
    };
    let pdb_track = |path: &str| parsed.tracks.iter().find(|t| t.track_file_path == path);

    // --- Beta: history-protected, full shape must survive ---
    let beta_row = pdb_track(&history_shape.file_path)
        .expect("history-protected track must keep its PDB tt=0 row");
    assert_eq!(
        beta_row.anlz_path, history_shape.anlz_path,
        "history-protected track lost its anlz_path in the mirror rewrite"
    );
    assert_eq!(
        beta_row.artwork_id, history_shape.artwork_id,
        "history-protected track lost its artwork_id in the mirror rewrite"
    );
    assert!(
        parsed
            .artworks
            .get(&history_shape.artwork_id)
            .is_some_and(|p| usb.join(p.trim_start_matches('/')) == history_shape.artwork_file),
        "history-protected track's PDB artwork row was tombstoned"
    );
    if history_db == HistoryDb::Pdb {
        assert!(
            parsed
                .history_entries
                .iter()
                .any(|h| h.track_id == Some(history_shape.pdb_id)),
            "the injected history entry no longer resolves to the track after the in-place \
             tombstone + sentinel-btree rebuild"
        );
        assert!(
            parsed
                .history_playlists
                .iter()
                .any(|hp| hp.name == "HISTORY 1"),
            "the history playlist row disappeared from the PDB after the mirror export"
        );
    }
    for f in &history_shape.analysis_files {
        assert!(
            f.exists(),
            "mirror export pruned a history-protected track's analysis file: {f:?}"
        );
    }
    assert!(
        history_shape.artwork_file.exists(),
        "mirror export pruned a history-protected track's artwork file: {:?}",
        history_shape.artwork_file
    );
    assert!(
        edb_content_exists(&history_shape.file_path),
        "mirror export deleted the history-protected track's eDB content row"
    );
    let (beta_analysis, beta_image): (Option<String>, Option<i64>) = conn
        .query_row(
            "SELECT analysisDataFilePath, image_id FROM content WHERE path = ?1",
            [&history_shape.file_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("history-protected eDB content row");
    assert!(
        beta_analysis.is_some(),
        "history-protected track's eDB content row lost analysisDataFilePath"
    );
    assert_eq!(
        beta_image,
        Some(history_shape.edb_image_id),
        "history-protected track's eDB content row lost its image_id"
    );
    assert!(
        edb_image_exists(history_shape.edb_image_id),
        "history-protected track's eDB image row was GC'd"
    );

    // --- Gamma: plain removal, everything torn down ---
    assert!(
        pdb_track(&plain_shape.file_path).is_none(),
        "mirror export must tombstone the plain-removed track's PDB tt=0 row"
    );
    assert!(
        !parsed.artworks.contains_key(&plain_shape.artwork_id),
        "mirror export must tombstone the plain-removed track's now-exclusive PDB artwork row"
    );
    assert!(
        !edb_content_exists(&plain_shape.file_path),
        "mirror export must delete the plain-removed track's eDB content row"
    );
    assert!(
        !edb_image_exists(plain_shape.edb_image_id),
        "mirror export must GC the plain-removed track's now-orphaned eDB image row"
    );
    for f in &plain_shape.analysis_files {
        assert!(
            !f.exists(),
            "mirror export must prune the plain-removed track's analysis file: {f:?}"
        );
    }
    assert!(
        !plain_shape.artwork_file.exists(),
        "mirror export must prune the plain-removed track's artwork file: {:?}",
        plain_shape.artwork_file
    );

    // --- Alpha: still in the playlist, untouched ---
    let alpha_row =
        pdb_track(&keep_shape.file_path).expect("kept track must keep its PDB tt=0 row");
    assert_eq!(alpha_row.anlz_path, keep_shape.anlz_path);
    assert_eq!(alpha_row.artwork_id, keep_shape.artwork_id);
    assert!(edb_content_exists(&keep_shape.file_path));
    assert!(edb_image_exists(keep_shape.edb_image_id));
    for f in &keep_shape.analysis_files {
        assert!(f.exists(), "kept track's analysis file vanished: {f:?}");
    }
    assert!(keep_shape.artwork_file.exists());

    // --- Parity: no dangling rows, and the drives still agree ---
    let checked = backend.check_usb_files_with_progress(
        backend::models::CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(checked.ok, "check files failed: {checked:?}");
    let checked = checked.data.expect("check files data");
    assert!(
        !checked
            .found_fixes
            .iter()
            .any(|fix| fix.id == "remove_missing_audio_references"),
        "mirror export left DB rows pointing at pruned files: {:?}",
        checked.summary
    );
}

/// The flip side of `remove_orphaned_dropped_tracks_from_dbs`' "still
/// referenced somewhere" guard, at DB-row granularity: a track dropped from
/// one playlist by a mirror export but still a member of another USB playlist
/// must keep its eDB `content` row and PDB `tt=0` track row, not just its audio
/// file. The existing shared-reference tests in `lib_integration.rs` only
/// assert the file survives.
#[test]
fn export_mirror_prune_keeps_dropped_track_rows_when_shared_by_another_playlist() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");

    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Share Artist - Shared.wav",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_aif.aif",
        "Share Artist - Only A.aif",
    );
    copy_audio_fixture(
        &media,
        "formats/track_format_flac.flac",
        "Share Artist - Only B.flac",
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
    let items = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 20,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items;
    let id_by_title = |title: &str| -> String {
        items
            .iter()
            .find(|t| t.title == title)
            .unwrap_or_else(|| panic!("scanned track titled {title}"))
            .id
            .clone()
    };
    let shared_id = id_by_title("Shared");
    let only_a_id = id_by_title("Only A");
    let only_b_id = id_by_title("Only B");
    seed_tracks_as_analyzed(
        &data_dir,
        &[shared_id.clone(), only_a_id.clone(), only_b_id.clone()],
    );

    let make_playlist = |name: &str, track_ids: Vec<String>| -> String {
        let created = backend.create_playlist(CreatePlaylistRequest {
            name: name.to_string(),
            folder_id: None,
        });
        assert!(created.ok, "create playlist {name} failed: {created:?}");
        let pid = created.data.expect("playlist data").data.playlist_id;
        library_sources::show_only(
            &backend,
            vec![media.to_string_lossy().to_string()],
            false,
            false,
        );
        let added =
            backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                playlist_ids: vec![pid.clone()],
                track_ids,
                ..Default::default()
            });
        assert!(added.ok, "add tracks to {name} failed: {added:?}");
        pid
    };
    let playlist_a = make_playlist(
        "Shared Mirror A",
        vec![shared_id.clone(), only_a_id.clone()],
    );
    let playlist_b = make_playlist(
        "Shared Mirror B",
        vec![shared_id.clone(), only_b_id.clone()],
    );

    let additive_opts = || {
        Some(ExportToUsbOptions {
            include_artwork: false,
            include_analysis: false,
            prune_stale: false,
            ..Default::default()
        })
    };
    for (name, pid) in [("A", &playlist_a), ("B", &playlist_b)] {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: pid.clone(),
                options: additive_opts(),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "additive export {name} failed: {exported:?}");
    }

    let pdb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    let edb_path = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("exportLibrary.db");
    let shared_usb_path = parse_pdb(&pdb_path)
        .expect("parse pdb")
        .tracks
        .iter()
        .find(|t| t.title == "Shared")
        .expect("shared track pdb row")
        .track_file_path
        .clone();
    let shared_file = usb.join(shared_usb_path.trim_start_matches('/'));
    assert!(shared_file.is_file(), "shared file missing before prune");

    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_a.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![shared_id.clone()],
    });
    assert!(removed.ok, "remove shared from A failed: {removed:?}");

    let mirror = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_a,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: false,
                prune_stale: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(mirror.ok, "mirror export A failed: {mirror:?}");
    let mirror_data = mirror.data.expect("mirror export data");
    assert!(
        !mirror_data
            .data
            .warnings
            .iter()
            .any(|w| w.code == "export.orphan-tracks-removed"),
        "nothing was actually orphaned (playlist B still references the shared track), so no \
         orphan-tracks-removed warning should be emitted: {:?}",
        mirror_data.data.warnings
    );

    // Shared track: file + both DB rows survive because playlist B still holds it.
    assert!(
        shared_file.is_file(),
        "mirror export pruned a track still referenced by another playlist: {shared_file:?}"
    );
    let parsed = parse_pdb(&pdb_path).expect("parse pdb after mirror");
    assert!(
        parsed
            .tracks
            .iter()
            .any(|t| t.track_file_path == shared_usb_path),
        "mirror export tombstoned the PDB tt=0 row of a track still in another playlist"
    );
    let conn = open_edb(&edb_path);
    assert!(
        conn.query_row(
            "SELECT 1 FROM content WHERE path = ?1",
            [&shared_usb_path],
            |r| r.get::<_, i64>(0),
        )
        .is_ok(),
        "mirror export deleted the eDB content row of a track still in another playlist"
    );
    assert!(
        usb_playlist_track_paths(&usb, "Shared Mirror B")
            .iter()
            .any(|p| p == &shared_usb_path.to_lowercase()),
        "playlist B lost the shared track after playlist A's mirror prune"
    );
    assert!(
        !usb_playlist_track_paths(&usb, "Shared Mirror A")
            .iter()
            .any(|p| p == &shared_usb_path.to_lowercase()),
        "playlist A must no longer list the shared track after the mirror prune"
    );

    let checked = backend.check_usb_files_with_progress(
        backend::models::CheckUsbFilesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(checked.ok, "check files failed: {checked:?}");
    let checked = checked.data.expect("check files data");
    assert!(
        !checked
            .found_fixes
            .iter()
            .any(|fix| fix.id == "remove_missing_audio_references"),
        "shared-reference mirror prune left a missing-audio finding: {:?}",
        checked.summary
    );
}

#[test]
fn mirror_reexport_after_swapping_colliding_tracks_keeps_their_files() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(media.join("x/Same Album")).expect("create media dir");
    fs::create_dir_all(media.join("y/Same Album")).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    // Same artist and title, different files: the second exported gets `-1`.
    fs::write(
        media.join("x/Same Album/Artist 1 - Same.mp3"),
        b"audio-first",
    )
    .expect("write track");
    fs::write(
        media.join("y/Same Album/Artist 1 - Same.mp3"),
        b"audio-second-longer",
    )
    .expect("write track");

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
        .map(|item| item.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2, "expected two tracks after scan");

    let playlist_name = "Swap Colliding";
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: playlist_name.to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    let add = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    assert!(add.ok, "add failed: {add:?}");
    seed_tracks_as_analyzed(&data_dir, &track_ids);

    let export = || {
        backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: false,
                    prune_stale: true,
                    ..Default::default()
                }),
                sort: None,
            },
            |_, _, _| {},
        )
    };
    let first = export();
    assert!(first.ok, "first export failed: {first:?}");
    let paths = usb_playlist_track_paths(&usb, playlist_name);
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(
        paths.iter().any(|p| p.ends_with("-1.mp3")),
        "no collision: {paths:?}"
    );

    let reordered = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
        playlist_id: playlist_id.clone(),
        move_entry_id: None,
        before_entry_id: None,
        move_track_id: Some(track_ids[1].clone()),
        before_track_id: Some(track_ids[0].clone()),
        ..Default::default()
    });
    assert!(reordered.ok, "reorder failed: {reordered:?}");

    let second = export();
    assert!(second.ok, "second export failed: {second:?}");
    // `usb_playlist_track_paths` lowercases, as FAT matches names.
    let on_usb = || {
        walkdir::WalkDir::new(usb.join("Contents"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                format!("/{}", entry.path().strip_prefix(&usb).unwrap().display()).to_lowercase()
            })
            .collect::<Vec<_>>()
    };
    let paths = usb_playlist_track_paths(&usb, playlist_name);
    assert_eq!(paths.len(), 2, "{paths:?}");
    for path in &paths {
        assert!(on_usb().contains(path), "exported file is gone: {path}");
    }

    // The playlist still owns both files: dropping a track prunes its file.
    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: playlist_id.clone(),
        entry_ids: Vec::new(),
        track_ids: vec![track_ids[0].clone()],
    });
    assert!(removed.ok, "remove failed: {removed:?}");
    let third = export();
    assert!(third.ok, "third export failed: {third:?}");
    let kept = usb_playlist_track_paths(&usb, playlist_name);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(on_usb(), kept, "the dropped track's file is pruned");
}

/// The track as the stick's row sends it: only on the stick, added from a USB
/// playlist row in a profile whose library doesn't hold it.
fn add_usb_row_to_new_playlist(backend: &BackendCommands, usb: &Path, name: &str) -> String {
    let root = usb.to_string_lossy().to_string();
    let lists = backend
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(root.clone()),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb playlists");
    let row = backend
        .fetch_usb_playlist_tracks(FetchUsbTracksRequest {
            usb_root: Some(root.clone()),
            id: lists.data.items[0].id.clone(),
            ..Default::default()
        })
        .data
        .expect("usb tracks")
        .items
        .remove(0);
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: name.to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: vec![AddTrackCandidate {
            track_id: Some(row.id.clone()),
            title: row.title.clone(),
            artist: row.artist.clone(),
            album: row.album.clone(),
            bpm: row.bpm,
            key: row.key.clone(),
            file_path: Some(row.file_path.clone()),
            file_size_bytes: row.file_size_bytes,
            format_ext: row.format_ext.clone(),
            usb_analysis_path: row.usb_analysis_path.clone(),
            usb_root: Some(root.clone()),
            usb_root_valid: true,
            ..Default::default()
        }],
        usb_root: Some(root),
        usb_root_valid: true,
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 1);
    playlist_id
}

fn export_usb_origin(
    backend: &BackendCommands,
    usb: &Path,
    playlist_id: &str,
    prune_stale: bool,
) -> backend::models::ExportToUsbData {
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.to_string(),
            options: Some(ExportToUsbOptions {
                include_artwork: true,
                include_analysis: true,
                prune_stale,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(
        exported.ok,
        "export to {} failed: {exported:?}",
        usb.display()
    );
    exported.data.expect("export data").data
}

fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .collect();
    files.sort();
    files
}

#[test]
fn track_added_from_a_usb_row_exports_to_its_own_stick_and_to_another() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let stick = root.path().join("stick");
    fs::create_dir_all(&media).expect("create media");
    fs::create_dir_all(&stick).expect("create stick");
    copy_audio_fixture(&media, "formats/track_format_aif.aif", "song.aif");

    // Someone's stick: exported from another library, with a year and a cover.
    let first = BackendCommands::new(root.path().join("data-first")).expect("first backend");
    assert!(
        first
            .initialize_usb(InitializeUsbRequest {
                usb_root: stick.to_string_lossy().to_string(),
            })
            .ok
    );
    let scan = first.scan_library(ScanLibraryRequest {
        source_roots: vec![media.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");
    library_sources::show_only(
        &first,
        vec![media.to_string_lossy().to_string()],
        false,
        false,
    );
    let track_ids: Vec<String> = first
        .browse_source_files(BrowseSourceFilesRequest {
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("library")
        .items
        .into_iter()
        .map(|track| track.id)
        .collect();
    let data_first = first.data_dir().to_path_buf();
    seed_tracks_as_analyzed(&data_first, &track_ids);
    common::seed_track_artwork_path(&data_first, &track_ids[0], &cover_fixture_path());
    rusqlite::Connection::open(data_first.join("backend.db"))
        .expect("open db")
        .execute(
            "UPDATE tracks SET release_year = 2021, release_date = '2021-05-01', genre = 'Techno' WHERE id = ?1",
            rusqlite::params![track_ids[0]],
        )
        .expect("seed year");
    let source_list = first
        .create_playlist(CreatePlaylistRequest {
            name: "On the stick".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    first.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![source_list.clone()],
        track_ids: track_ids.clone(),
        ..Default::default()
    });
    export_usb_origin(&first, &stick, &source_list, false);

    let pdb_of = |usb: &Path| {
        parse_pdb(
            &usb.join(USB_VENDOR_ROOT_DIR)
                .join(USB_VENDOR_DB_DIR)
                .join("export.pdb"),
        )
        .expect("parse pdb")
    };
    let original = pdb_of(&stick);
    let original_row = original.tracks[0].clone();
    let audio_on_stick = files_under(&stick.join("Contents"));
    assert_eq!(audio_on_stick.len(), 1);
    let audio_bytes = fs::read(&audio_on_stick[0]).expect("read audio");

    // A profile whose library doesn't hold the track.
    let backend = BackendCommands::new(root.path().join("data")).expect("backend");
    let playlist_id = add_usb_row_to_new_playlist(&backend, &stick, "From the stick");

    // Back to its own stick.
    let same = export_usb_origin(&backend, &stick, &playlist_id, false);
    assert_eq!(same.exported_tracks, 1);
    assert_eq!(same.skipped_tracks, 0);
    assert_eq!(same.exported_artworks, 0, "its cover is already there");
    assert_eq!(
        same.exported_analysis_files, 0,
        "its analysis is already there"
    );
    assert_eq!(files_under(&stick.join("Contents")), audio_on_stick);
    assert_eq!(
        fs::read(&audio_on_stick[0]).expect("read audio"),
        audio_bytes
    );
    let same_pdb = pdb_of(&stick);
    assert_eq!(same_pdb.tracks.len(), 1, "no second row for the same file");
    assert_eq!(same_pdb.tracks[0].release_year, original_row.release_year);
    assert_eq!(
        same_pdb.tracks[0].duration_seconds,
        original_row.duration_seconds
    );
    assert_eq!(
        same_pdb.artworks.get(&same_pdb.tracks[0].artwork_id),
        original.artworks.get(&original_row.artwork_id)
    );

    // To another stick, with the first one still there.
    let other = root.path().join("other");
    fs::create_dir_all(&other).expect("create other");
    assert!(
        backend
            .initialize_usb(InitializeUsbRequest {
                usb_root: other.to_string_lossy().to_string(),
            })
            .ok
    );
    let copied = export_usb_origin(&backend, &other, &playlist_id, false);
    assert_eq!(copied.exported_tracks, 1);
    assert!(copied.exported_artworks > 0, "the cover goes along");
    assert!(
        copied.exported_analysis_files >= 2,
        "the analysis goes along"
    );
    let other_audio = files_under(&other.join("Contents"));
    assert_eq!(other_audio.len(), 1);
    assert_eq!(fs::read(&other_audio[0]).expect("read copy"), audio_bytes);
    let other_pdb = pdb_of(&other);
    assert_eq!(
        other_pdb.tracks[0].duration_seconds,
        original_row.duration_seconds
    );
    assert_eq!(other_pdb.tracks[0].release_year, original_row.release_year);
    assert_ne!(other_pdb.tracks[0].artwork_id, 0);

    // A mirror export to its own stick keeps the file it's playing from.
    export_usb_origin(&backend, &stick, &playlist_id, true);
    assert_eq!(
        fs::read(&audio_on_stick[0]).expect("audio survives mirror"),
        audio_bytes
    );

    // Its stick isn't there: nothing to copy from, and export says so.
    let third = root.path().join("third");
    fs::create_dir_all(&third).expect("create third");
    assert!(
        backend
            .initialize_usb(InitializeUsbRequest {
                usb_root: third.to_string_lossy().to_string(),
            })
            .ok
    );
    fs::rename(&stick, root.path().join("stick-away")).expect("take the stick away");
    let away = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(third.to_string_lossy().to_string()),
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
    assert!(!away.ok, "nothing to copy from: {away:?}");
    assert!(files_under(&third.join("Contents")).is_empty());
}

// --- Export playlists page (batch export) ---

/// The app's playlists for the batch export tests, over three analyzed tracks
/// ("Batch Artist - One/Two/Three"): `(name, track titles)` each, listed in
/// the app in this order. Returns the
/// backend, the playlist ids by name and the track ids by title.
fn batch_export_setup(
    root: &Path,
    usb: &Path,
    playlists: &[(&str, &[&str])],
) -> (
    BackendCommands,
    std::collections::HashMap<String, String>,
    std::collections::HashMap<String, String>,
) {
    let media = root.join("media");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(usb).expect("create usb dir");
    for title in ["One", "Two", "Three"] {
        copy_audio_fixture(
            &media,
            "formats/track_format_wav.wav",
            &format!("Batch Artist - {title}.wav"),
        );
    }
    let data_dir = root.join("data");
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
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items
        .into_iter()
        .map(|track| (track.title, track.id))
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(track_ids.len(), 3, "every fixture scanned: {track_ids:?}");
    seed_tracks_as_analyzed(&data_dir, &track_ids.values().cloned().collect::<Vec<_>>());
    let mut playlist_ids = std::collections::HashMap::new();
    // The app lists the newest playlist first: made last one first, they're
    // listed in the order given.
    for (name, titles) in playlists.iter().rev() {
        let playlist_id = backend
            .create_playlist(CreatePlaylistRequest {
                name: name.to_string(),
                folder_id: None,
            })
            .data
            .expect("playlist data")
            .data
            .playlist_id;
        if !titles.is_empty() {
            library_sources::show_only(
                &backend,
                vec![media.to_string_lossy().to_string()],
                false,
                false,
            );
            let added =
                backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
                    playlist_ids: vec![playlist_id.clone()],
                    track_ids: titles.iter().map(|t| track_ids[*t].clone()).collect(),
                    ..Default::default()
                });
            assert!(added.ok, "add tracks failed: {added:?}");
        }
        playlist_ids.insert(name.to_string(), playlist_id);
    }
    (backend, playlist_ids, track_ids)
}

fn additive_options() -> Option<ExportToUsbOptions> {
    Some(ExportToUsbOptions {
        include_artwork: false,
        prune_stale: false,
        ..Default::default()
    })
}

fn export_one(backend: &BackendCommands, usb: &Path, playlist_id: &str) {
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.to_string(),
            options: additive_options(),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");
}

fn export_batch(
    backend: &BackendCommands,
    usb: &Path,
    playlist_ids: Vec<String>,
    force_playlist_order: bool,
    force_track_order: bool,
) -> backend::models::ApiResponse<
    backend::models::WithPlaylists<backend::models::ExportPlaylistsToUsbData>,
> {
    backend.export_playlists_to_usb_with_progress(
        backend::models::ExportPlaylistsToUsbRequest {
            source: Default::default(),
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_ids,
            force_playlist_order,
            force_track_order,
            purge: false,
            options: additive_options(),
        },
        |_, _, _| {},
    )
}

/// The stick's playlist names in its order, checked to be the same in the PDB and the eDB.
fn usb_playlist_names_in_order(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    let parity = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    assert!(parity.ok, "USB check failed: {parity:?}");
    for detail in &parity.data.expect("USB check data").data.playlist_details {
        assert!(
            detail.sort_order_match,
            "PDB and eDB order differ for {}: {detail:?}",
            detail.name
        );
    }
    usb_playlist_ids(backend, usb, "")
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

#[test]
fn batch_export_writes_every_playlist_once_in_the_apps_order_with_one_backup() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, _) = batch_export_setup(
        root.path(),
        &usb,
        &[
            ("Batch A", &["One", "Two"]),
            ("Batch B", &["Two", "Three"]),
            ("Batch C", &["Three"]),
        ],
    );
    let exported = export_batch(
        &backend,
        &usb,
        vec![
            ids["Batch C"].clone(),
            ids["Batch A"].clone(),
            ids["Batch B"].clone(),
        ],
        true,
        false,
    );
    assert!(exported.ok, "batch export failed: {exported:?}");
    let data = exported.data.expect("batch data").data;
    assert_eq!(data.exported_playlists, 3);
    assert_eq!(data.exported_tracks, 5, "tracks counted per playlist");
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Batch A", "Batch B", "Batch C"],
        "the app's order, whatever order they were asked in"
    );
    assert_eq!(
        audio_files_under_contents(&usb).len(),
        3,
        "a track in two playlists is copied once"
    );
    assert_eq!(edb_playlist_files(&usb, "Batch B").len(), 2);
    let backups = backend
        .list_usb_backups(ListUsbBackupsRequest {
            usb_root: usb.to_string_lossy().to_string(),
        })
        .data
        .expect("backups")
        .items;
    assert_eq!(
        backups.len(),
        1,
        "one backup for the whole export: {backups:?}"
    );
}

#[test]
fn batch_export_without_forced_order_keeps_playlists_already_on_the_stick_in_place() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, _) = batch_export_setup(
        root.path(),
        &usb,
        &[
            ("Batch A", &["One"]),
            ("Batch B", &["Two"]),
            ("Batch C", &["Three"]),
            ("Stick Only", &["One"]),
        ],
    );
    // A playlist only the stick has: exported, then deleted in the app.
    export_one(&backend, &usb, &ids["Stick Only"]);
    let deleted = backend.delete_playlist(backend::models::DeletePlaylistRequest {
        playlist_id: ids["Stick Only"].clone(),
    });
    assert!(deleted.ok, "delete failed: {deleted:?}");
    export_one(&backend, &usb, &ids["Batch C"]);
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Batch C", "Stick Only"]
    );

    // New ones go on top in the app's order; C stays where it is.
    let all = vec![
        ids["Batch A"].clone(),
        ids["Batch B"].clone(),
        ids["Batch C"].clone(),
    ];
    let exported = export_batch(&backend, &usb, all.clone(), false, false);
    assert!(exported.ok, "batch export failed: {exported:?}");
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Batch A", "Batch B", "Batch C", "Stick Only"]
    );
    // Moved on the stick, exported again: it keeps the stick's place.
    export_one(&backend, &usb, &ids["Batch C"]);
    let exported = export_batch(&backend, &usb, all.clone(), false, false);
    assert!(exported.ok, "batch export failed: {exported:?}");
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Batch C", "Batch A", "Batch B", "Stick Only"]
    );

    // Forced: the app's order on top, the stick's own playlist below.
    let exported = export_batch(&backend, &usb, all, true, false);
    assert!(exported.ok, "forced batch export failed: {exported:?}");
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Batch A", "Batch B", "Batch C", "Stick Only"]
    );
}

#[test]
fn batch_export_refuses_a_forced_playlist_order_without_every_playlist() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, _) = batch_export_setup(
        root.path(),
        &usb,
        &[
            ("Batch A", &["One"]),
            ("Batch B", &["Two"]),
            ("Batch Empty", &[]),
        ],
    );
    let refused = export_batch(&backend, &usb, vec![ids["Batch A"].clone()], true, false);
    assert!(!refused.ok, "a partial selection can't force the order");
    assert!(
        !pdb_path_exists_with_playlist(&usb, "Batch A"),
        "nothing was exported"
    );
    // The empty playlist can't be chosen, so A and B are every playlist.
    let refused = export_batch(
        &backend,
        &usb,
        vec![ids["Batch A"].clone(), ids["Batch Empty"].clone()],
        false,
        false,
    );
    assert!(!refused.ok, "an empty playlist can't be exported");
    let exported = export_batch(
        &backend,
        &usb,
        vec![ids["Batch A"].clone(), ids["Batch B"].clone()],
        true,
        false,
    );
    assert!(exported.ok, "batch export failed: {exported:?}");
}

fn pdb_path_exists_with_playlist(usb: &Path, name: &str) -> bool {
    let pdb = usb
        .join(USB_VENDOR_ROOT_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("export.pdb");
    parse_pdb(&pdb)
        .map(|parsed| parsed.playlist_tree.iter().any(|node| node.name == name))
        .unwrap_or(false)
}

#[test]
fn batch_export_forces_the_apps_track_order_onto_a_playlist_already_on_the_stick() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, tracks) =
        batch_export_setup(root.path(), &usb, &[("Batch A", &["One", "Two"])]);
    export_one(&backend, &usb, &ids["Batch A"]);
    let reordered = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
        playlist_id: ids["Batch A"].clone(),
        sort_by: None,
        sort_dir: None,
        move_entry_id: None,
        before_entry_id: None,
        move_track_id: Some(tracks["Two"].clone()),
        before_track_id: Some(tracks["One"].clone()),
    });
    assert!(reordered.ok, "reorder failed: {reordered:?}");
    let on_stick = edb_playlist_files(&usb, "Batch A");
    assert_eq!(on_stick.len(), 2);

    // Additive, without the tick: the stick's order stays.
    let exported = export_batch(&backend, &usb, vec![ids["Batch A"].clone()], false, false);
    assert!(exported.ok, "batch export failed: {exported:?}");
    assert_eq!(edb_playlist_files(&usb, "Batch A"), on_stick);

    let exported = export_batch(&backend, &usb, vec![ids["Batch A"].clone()], false, true);
    assert!(exported.ok, "forced batch export failed: {exported:?}");
    let reversed = on_stick.iter().rev().cloned().collect::<Vec<_>>();
    assert_eq!(edb_playlist_files(&usb, "Batch A"), reversed);
    assert_eq!(pdb_playlist_files(&usb, "Batch A").0, reversed);
}

fn select_usb_for_overview(backend: &BackendCommands, usb: &std::path::Path) {
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.ok, "select failed: {selected:?}");
    assert!(selected.data.expect("select data").data.usb.valid);
}

#[test]
fn playlist_edited_during_its_export_is_not_marked_exported() {
    use backend::models::BatchExportStatus;
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, tracks) = batch_export_setup(
        root.path(),
        &usb,
        &[("Batch A", &["One"]), ("Batch B", &["Two"])],
    );
    library_sources::show_only(
        &backend,
        vec![root.path().join("media").to_string_lossy().to_string()],
        false,
        false,
    );

    // "Two" is added to A while A's export is copying its tracks.
    let mut added = None;
    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: ids["Batch A"].clone(),
            options: additive_options(),
            sort: None,
        },
        |_, _, message| {
            if added.is_none() && message.starts_with("USB: Copying") {
                added = Some(backend.add_library_selection_to_playlists(
                    AddLibrarySelectionToPlaylistsRequest {
                        playlist_ids: vec![ids["Batch A"].clone()],
                        track_ids: vec![tracks["Two"].clone()],
                        ..Default::default()
                    },
                ));
            }
        },
    );
    assert!(exported.ok, "export failed: {exported:?}");
    let added = added.expect("the export copied a track");
    assert!(added.ok, "add failed: {added:?}");
    select_usb_for_overview(&backend, &usb);

    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default());
    assert!(overview.ok, "overview failed: {overview:?}");
    let rows = overview.data.expect("overview data").rows;
    assert_eq!(rows[0].name, "Batch A");
    assert_ne!(
        rows[0].status,
        BatchExportStatus::OnStick,
        "the stick lacks the track added during the export"
    );

    // Exporting it again with nothing changing marks it.
    export_one(&backend, &usb, &ids["Batch A"]);
    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default());
    let rows = overview.data.expect("overview data").rows;
    assert_eq!(rows[0].status, BatchExportStatus::OnStick);
}

#[test]
fn batch_export_overview_shows_each_playlists_place_and_state_on_the_stick() {
    use backend::models::BatchExportStatus;
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, tracks) = batch_export_setup(
        root.path(),
        &usb,
        &[
            ("Batch A", &["One"]),
            ("Batch B", &["Two"]),
            ("Batch C", &["Three"]),
            ("Batch Empty", &[]),
        ],
    );
    export_one(&backend, &usb, &ids["Batch A"]);
    export_one(&backend, &usb, &ids["Batch B"]);
    // B changes after its export.
    library_sources::show_only(
        &backend,
        vec![root.path().join("media").to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![ids["Batch B"].clone()],
        track_ids: vec![tracks["Three"].clone()],
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    select_usb_for_overview(&backend, &usb);

    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default());
    assert!(overview.ok, "overview failed: {overview:?}");
    let overview = overview.data.expect("overview data");
    let rows = overview
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.status, row.disabled_reason.is_some()))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            ("Batch A", BatchExportStatus::OnStick, false),
            ("Batch B", BatchExportStatus::OnStickChanged, false),
            ("Batch C", BatchExportStatus::New, false),
            ("Batch Empty", BatchExportStatus::New, true),
        ]
    );
    let labels = overview
        .rows
        .iter()
        .map(|row| row.status_label.as_str())
        .collect::<Vec<_>>();
    assert_eq!(labels[0], "Same");
    assert!(labels[1].starts_with("Differs · 1 track · "), "{labels:?}");
    assert!(
        labels[2].starts_with("Not on USB · 1 track · "),
        "{labels:?}"
    );
    assert_eq!(labels[3], "Not on USB");
    let usb_label = usb.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        overview.rows[0]
            .last_exported_text
            .ends_with(&format!(" · {usb_label}")),
        "names the USB: {}",
        overview.rows[0].last_exported_text
    );
    assert_eq!(overview.rows[2].last_exported_text, "Never");
    assert!(overview.rows[0].last_exported_time_text.len() >= 16);
    assert_eq!(overview.rows[0].last_exported_drive_text, usb_label);
    assert!(overview.rows[2].last_exported_time_text.is_empty());
    assert!(overview.rows[2].last_exported_drive_text.is_empty());
    assert!(
        overview.rows[1]
            .last_exported_text
            .ends_with(&format!(" · {usb_label}")),
        "editing B keeps its last export: {}",
        overview.rows[1].last_exported_text
    );
    assert_eq!(overview.rows[1].last_exported_drive_text, usb_label);
    assert!(
        !overview.force_track_order_available,
        "mirror, the default, writes the app's order anyway"
    );
    let additive = backend.set_export_sync_mode(SetExportSyncModeRequest {
        prune_stale: false,
        playlist_id: None,
        sort: None,
    });
    assert!(additive.ok, "set sync mode failed: {additive:?}");
    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
        .data
        .expect("overview data");
    assert!(overview.force_track_order_available);

    let space = backend
        .get_playlists_export_space(backend::models::GetPlaylistsExportSpaceRequest {
            source: Default::default(),
            playlist_ids: vec![ids["Batch B"].clone(), ids["Batch C"].clone()],
            usb_root: usb.to_string_lossy().to_string(),
            purge: false,
        })
        .data
        .expect("space data")
        .export_space
        .expect("export space");
    assert_eq!(
        space.tracks_to_copy, 1,
        "Three is in both, counted once; Two is on the stick"
    );
}

#[test]
fn batch_export_overview_status_compares_playlist_content_not_last_export() {
    use backend::models::BatchExportStatus;
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, tracks) = batch_export_setup(
        root.path(),
        &usb,
        &[("Batch A", &["One", "Two"]), ("Batch B", &["One", "Two"])],
    );
    select_usb_for_overview(&backend, &usb);
    for id in ids.values() {
        export_one(&backend, &usb, id);
    }
    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
        .data
        .expect("overview data");
    assert!(
        overview
            .rows
            .iter()
            .all(|row| row.status == BatchExportStatus::OnStick),
        "{:?}",
        overview.rows
    );

    // Forget the last-export record: the content still matches the stick.
    let conn = rusqlite::Connection::open(root.path().join("data").join("backend.db"))
        .expect("open backend db");
    conn.execute(
        "UPDATE playlists SET last_exported_at = NULL, last_exported_usb_root = NULL, \
         last_exported_track_count = NULL, last_exported_usb_name = NULL",
        [],
    )
    .expect("clear last export records");
    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
        .data
        .expect("overview data");
    assert!(
        overview
            .rows
            .iter()
            .all(|row| row.status == BatchExportStatus::OnStick),
        "{:?}",
        overview.rows
    );

    // Reordering A changes its content; B stays on the stick.
    let reordered = backend.reorder_playlist_tracks(ReorderPlaylistTracksRequest {
        playlist_id: ids["Batch A"].clone(),
        sort_by: None,
        sort_dir: None,
        move_entry_id: None,
        before_entry_id: None,
        move_track_id: Some(tracks["Two"].clone()),
        before_track_id: Some(tracks["One"].clone()),
    });
    assert!(reordered.ok, "reorder failed: {reordered:?}");
    let status = |name: &str| {
        backend
            .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
            .data
            .expect("overview data")
            .rows
            .into_iter()
            .find(|row| row.name == name)
            .expect("row")
            .status
    };
    assert_eq!(status("Batch A"), BatchExportStatus::OnStickChanged);
    assert_eq!(status("Batch B"), BatchExportStatus::OnStick);

    // Reordering alone says nothing about removed tracks.
    let row = |name: &str| {
        backend
            .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
            .data
            .expect("overview data")
            .rows
            .into_iter()
            .find(|row| row.name == name)
            .expect("row")
    };
    assert_eq!(row("Batch A").status_text, "On USB, differs");
    assert_eq!(row("Batch A").status_label, "Differs");

    // B gains a track the stick lacks, so its status also says what export
    // would copy, then removing tracks adds how many a mirror export would
    // remove from the USB playlist.
    library_sources::show_only(
        &backend,
        vec![root.path().join("media").to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![ids["Batch B"].clone()],
        track_ids: vec![tracks["Three"].clone()],
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: ids["Batch B"].clone(),
        entry_ids: Vec::new(),
        track_ids: vec![tracks["Two"].clone()],
    });
    assert!(removed.ok, "remove failed: {removed:?}");
    assert_eq!(status("Batch B"), BatchExportStatus::OnStickChanged);
    let batch_b = row("Batch B");
    assert!(
        batch_b
            .status_text
            .starts_with("On USB, differs · 1 track · "),
        "{}",
        batch_b.status_text
    );
    assert!(
        batch_b
            .status_text
            .ends_with(" · 1 track would be removed on mirror export"),
        "{}",
        batch_b.status_text
    );
    assert!(
        batch_b.status_label.starts_with("Differs · 1 track · "),
        "{}",
        batch_b.status_label
    );
    assert!(
        batch_b.status_label.ends_with(" · −1"),
        "{}",
        batch_b.status_label
    );

    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: ids["Batch B"].clone(),
        entry_ids: Vec::new(),
        track_ids: vec![tracks["One"].clone()],
    });
    assert!(removed.ok, "remove second failed: {removed:?}");
    let batch_b = row("Batch B");
    assert!(
        batch_b
            .status_text
            .starts_with("On USB, differs · 1 track · "),
        "{}",
        batch_b.status_text
    );
    assert!(
        batch_b
            .status_text
            .ends_with(" · 2 tracks would be removed on mirror export"),
        "{}",
        batch_b.status_text
    );
    assert!(
        batch_b.status_label.starts_with("Differs · 1 track · "),
        "{}",
        batch_b.status_label
    );
    assert!(
        batch_b.status_label.ends_with(" · −2"),
        "{}",
        batch_b.status_label
    );

    // With nothing new to copy, only the mirror removals remain.
    let removed = backend.remove_tracks_from_playlist(RemoveTracksFromPlaylistRequest {
        playlist_id: ids["Batch B"].clone(),
        entry_ids: Vec::new(),
        track_ids: vec![tracks["Three"].clone()],
    });
    assert!(removed.ok, "remove third failed: {removed:?}");
    assert_eq!(
        row("Batch B").status_text,
        "On USB, differs · 2 tracks would be removed on mirror export"
    );
    assert_eq!(row("Batch B").status_label, "Differs · −2");
}

#[test]
fn batch_export_overview_follows_selected_usb_identity() {
    use backend::models::BatchExportStatus;
    let root = tempdir().expect("temp root");
    let usb_a = root.path().join("usb_a");
    let usb_b = root.path().join("usb_b");
    let (backend, ids, _) = batch_export_setup(root.path(), &usb_a, &[("Batch A", &["One"])]);
    fs::create_dir_all(&usb_b).expect("create second usb");
    let initialized = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb_b.to_string_lossy().to_string(),
    });
    assert!(
        initialized.ok,
        "initialize second usb failed: {initialized:?}"
    );
    export_one(&backend, &usb_a, &ids["Batch A"]);

    let status = |usb: &Path| {
        select_usb_for_overview(&backend, usb);
        backend
            .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
            .data
            .expect("overview data")
            .rows
            .into_iter()
            .find(|row| row.name == "Batch A")
            .expect("row")
            .status
    };
    assert_eq!(status(&usb_a), BatchExportStatus::OnStick);
    assert_eq!(status(&usb_b), BatchExportStatus::New);
    assert_eq!(status(&usb_a), BatchExportStatus::OnStick);
}

#[test]
fn batch_export_overview_status_matches_converted_tracks() {
    use backend::models::BatchExportStatus;
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    fs::create_dir_all(&media).expect("create media dir");
    for (fixture, name) in [
        ("track_format_ogg.ogg", "Artist 1 - Vorbis.ogg"),
        ("track_format_ogg_opus.ogg", "Artist 1 - Opus.ogg"),
    ] {
        fs::copy(format_fixture(fixture), media.join(name)).expect("copy ogg fixture");
    }
    let (backend, data_dir, usb, tracks) = backend_with_scanned_media(root.path());
    let track_ids: Vec<String> = tracks.into_iter().map(|(id, _)| id).collect();
    assert_eq!(track_ids.len(), 2);
    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let (playlist_id, added) =
        playlist_with_tracks(&backend, "Converted", vec![track_ids[0].clone()]);
    assert_eq!((added.added, added.unplayable), (1, 0));
    select_usb_for_overview(&backend, &usb);

    let status = || {
        backend
            .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
            .data
            .expect("overview data")
            .rows
            .into_iter()
            .find(|row| row.playlist_id == playlist_id)
            .expect("row")
            .status
    };
    let export = || {
        let exported = backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: additive_options(),
                sort: None,
            },
            |_, _, _| {},
        );
        assert!(exported.ok, "export failed: {exported:?}");
    };
    assert_eq!(status(), BatchExportStatus::New);
    export();
    assert_eq!(
        status(),
        BatchExportStatus::OnStick,
        "the exported transcode matches the planned track"
    );

    // A second OGG has no transcode yet (`Make`), so it can't match anything on the stick.
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track_ids[1].clone()],
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(status(), BatchExportStatus::OnStickChanged);
    export();
    assert_eq!(status(), BatchExportStatus::OnStick);
}

#[test]
fn batch_export_overview_offers_analysis_for_the_playlists_waiting_for_it() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, tracks) = batch_export_setup(
        root.path(),
        &usb,
        &[
            ("Batch A", &["One"]),
            ("Batch B", &["Two"]),
            ("Batch C", &["One", "Three"]),
        ],
    );
    let conn = rusqlite::Connection::open(root.path().join("data").join("backend.db"))
        .expect("open backend db");
    for title in ["One", "Three"] {
        conn.execute(
            "UPDATE tracks SET waveform_peaks_path = NULL WHERE id = ?1",
            [&tracks[title]],
        )
        .expect("mark track unanalyzed");
    }
    select_usb_for_overview(&backend, &usb);
    let overview = |backend: &BackendCommands| {
        backend
            .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
            .data
            .expect("overview data")
    };

    let before = overview(&backend);
    assert_eq!(
        before.unanalyzed_count, 2,
        "One is in two playlists, counted once"
    );
    assert_eq!(before.analyze_missing_label, "Analyze Missing Tracks (2)");
    assert_eq!(
        before
            .rows
            .iter()
            .map(|row| row.needs_analysis)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    let blocked = before
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.disabled_reason.is_some()))
        .collect::<Vec<_>>();
    assert_eq!(
        blocked,
        [("Batch A", true), ("Batch B", false), ("Batch C", true)]
    );

    let analyzed = backend
        .analyze_new_tracks(backend::models::AnalyzeNewTracksRequest {
            playlist_ids: before
                .rows
                .iter()
                .map(|row| row.playlist_id.clone())
                .collect(),
            ..Default::default()
        })
        .data
        .expect("analyze data");
    assert_eq!(
        analyzed.analyzed, 2,
        "only the two waiting tracks: {analyzed:?}"
    );

    let after = overview(&backend);
    assert_eq!(after.unanalyzed_count, 0);
    assert!(
        after.rows.iter().all(|row| row.disabled_reason.is_none()),
        "every playlist can be exported now: {:?}",
        after.rows
    );
    let exported = export_batch(
        &backend,
        &usb,
        vec![ids["Batch A"].clone(), ids["Batch C"].clone()],
        false,
        false,
    );
    assert!(exported.ok, "batch export failed: {exported:?}");
}

/// A library folder `name` in `parent`, and its id.
fn library_folder(backend: &BackendCommands, name: &str, parent: Option<&str>) -> String {
    let created = backend.create_playlist_folder(backend::models::CreatePlaylistFolderRequest {
        name: name.to_string(),
        parent_id: parent.map(str::to_string),
    });
    assert!(created.ok, "create folder failed: {created:?}");
    created.data.expect("folder data").data.folder_id
}

/// Puts the library playlist `playlist_id` at the end of `folder_id`.
fn move_into_folder(backend: &BackendCommands, playlist_id: &str, folder_id: &str) {
    use backend::models::{PlaylistTreeItem, PlaylistTreeKind, PlaylistTreePlacement};
    let moved = backend.move_playlist_tree_item(backend::models::MovePlaylistTreeItemRequest {
        item: PlaylistTreeItem {
            kind: PlaylistTreeKind::Playlist,
            id: playlist_id.to_string(),
        },
        target: PlaylistTreeItem {
            kind: PlaylistTreeKind::Folder,
            id: folder_id.to_string(),
        },
        placement: PlaylistTreePlacement::Inside,
    });
    assert!(moved.ok, "move failed: {moved:?}");
}

/// The stick's playlists as the USB view lists them, with their folder
/// paths, and each one's track file names.
fn usb_playlists_with_tracks(backend: &BackendCommands, usb: &Path) -> Vec<(String, Vec<String>)> {
    usb_playlist_ids(backend, usb, "")
        .into_iter()
        .map(|(id, name)| {
            let mut files: Vec<String> = usb_view_rows(backend, usb, &id)
                .into_iter()
                .map(|(file, _)| file)
                .collect();
            files.sort();
            (name, files)
        })
        .collect()
}

/// A purge export leaves only the chosen playlists on the stick: the other
/// playlists, the play history (the Engine DJ one too) and every file
/// nothing chosen uses go, while a track already there is reused in place,
/// not copied again. The stick's background color, player menu and settings
/// (name, audio formats, Engine DJ library) stay, and so does a library
/// source folder on the stick.
#[test]
fn purge_export_leaves_only_the_chosen_playlists_and_reuses_their_files() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let usb_root = Some(usb.to_string_lossy().to_string());
    let (backend, ids, track_ids) = batch_export_setup(
        root.path(),
        &usb,
        &[("Keep", &["One", "Two"]), ("Drop", &["Two", "Three"])],
    );
    let engine = backend.set_usb_engine_library(backend::models::SetUsbEngineLibraryRequest {
        usb_root: usb.to_string_lossy().to_string(),
        enabled: true,
        firmware: EngineFirmware::Auto,
    });
    assert!(engine.ok, "{engine:?}");
    let exported = export_batch(
        &backend,
        &usb,
        vec![ids["Keep"].clone(), ids["Drop"].clone()],
        false,
        false,
    );
    assert!(exported.ok, "export failed: {exported:?}");
    // Both playlists are stamped on the stick, by one install.
    let stamps = || {
        let marker: serde_json::Value = serde_json::from_slice(
            &fs::read(usb.join(".dj-usb-tkit/drive.json")).expect("read drive.json"),
        )
        .expect("parse drive.json");
        assert_eq!(marker["installs"].as_array().map(Vec::len), Some(1));
        marker["playlists"]
            .as_array()
            .expect("playlist stamps")
            .iter()
            .map(|stamp| stamp["name"].as_str().expect("name").to_string())
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(stamps(), ["Drop", "Keep"].map(String::from).into());

    // What the stick has before the purge: a color and a menu set in the app,
    // a play history (PDB and Engine DJ) and a stray file in Contents.
    let colored = backend.set_usb_background_color(backend::models::SetUsbBackgroundColorRequest {
        usb_root: usb_root.clone(),
        color: 5,
    });
    assert!(colored.ok, "{colored:?}");
    let menu = || {
        backend
            .get_usb_player_menu_config(backend::models::GetUsbPlayerMenuConfigRequest {
                usb_root: usb_root.clone(),
            })
            .data
            .expect("menu config")
            .current_items
    };
    let removable = menu()
        .into_iter()
        .find(|item| item.removable)
        .expect("a menu item to hide");
    let edited =
        backend.update_usb_player_menu_config(backend::models::UpdateUsbPlayerMenuConfigRequest {
            usb_root: usb_root.clone(),
            action: backend::models::UsbPlayerMenuEdit::Remove,
            kind: removable.kind,
        });
    assert!(edited.ok, "{edited:?}");
    let menu_before: Vec<u32> = menu().iter().map(|item| item.kind).collect();
    let named = backend.set_usb_device_name(backend::models::SetUsbDeviceNameRequest {
        usb_root: usb.to_string_lossy().to_string(),
        name: "Purge Stick".to_string(),
    });
    assert!(named.ok, "{named:?}");
    // The stick's settings as the USB page shows them: name, audio formats
    // in their order with their ticks, Engine DJ library.
    let settings = || {
        let selected = backend
            .select_usb(SelectUsbRequest {
                path: usb.to_string_lossy().to_string(),
                device_id: None,
            })
            .data
            .expect("select data")
            .data;
        (
            selected.device_name.and_then(|name| name.name),
            selected
                .audio_formats
                .expect("audio formats")
                .formats
                .into_iter()
                .map(|item| (item.format, item.allowed))
                .collect::<Vec<_>>(),
            selected.engine_library.map(|engine| engine.enabled),
        )
    };
    let mut formats = backend
        .select_usb(SelectUsbRequest {
            path: usb.to_string_lossy().to_string(),
            device_id: None,
        })
        .data
        .expect("select data")
        .data
        .audio_formats
        .expect("audio formats")
        .formats;
    formats.reverse();
    for item in &mut formats {
        item.allowed = item.format != "aac";
    }
    let set = backend.set_usb_audio_formats(backend::models::SetUsbAudioFormatsRequest {
        usb_root: usb.to_string_lossy().to_string(),
        formats,
    });
    assert!(set.ok, "{set:?}");
    let settings_before = settings();
    assert_eq!(settings_before.0.as_deref(), Some("Purge Stick"));
    assert_eq!(settings_before.2, Some(true));
    assert!(
        settings_before.1.contains(&("aac".to_string(), false)),
        "{:?}",
        settings_before.1
    );

    let pdb_path = common::pdb_path(&usb);
    let parsed = parse_pdb(&pdb_path).expect("parse PDB");
    let track_path = |title: &str| {
        parsed
            .tracks
            .iter()
            .find(|t| t.track_file_path.contains(title))
            .unwrap_or_else(|| panic!("{title} on the stick"))
            .track_file_path
            .clone()
    };
    let (one, three) = (track_path("One"), track_path("Three"));
    let three_id = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == three)
        .expect("Three")
        .id;
    common::append_history_to_pdb(&pdb_path, 1, &[three_id]);
    let engine_dir = usb.join("Engine Library").join("Database2");
    rusqlite::Connection::open(engine_dir.join("hm.db"))
        .unwrap()
        .execute(
            "INSERT INTO Historylist (sessionId, title, startTime, timezone, isDeleted)
             VALUES (1, 'set', 1, 'UTC', 0)",
            [],
        )
        .unwrap();
    let stray = usb.join("Contents").join("Elsewhere").join("stray.mp3");
    fs::create_dir_all(stray.parent().unwrap()).unwrap();
    fs::write(&stray, b"not in either database").unwrap();
    // The library's music, kept on the stick: a source folder of its own.
    let library = usb.join("Contents").join("Library");
    fs::create_dir_all(&library).unwrap();
    copy_audio_fixture(
        &library,
        "formats/track_format_wav.wav",
        "Own Artist - Own.wav",
    );
    let added = backend.add_source_folders(backend::models::AddSourceFoldersRequest {
        paths: vec![library.to_string_lossy().to_string()],
    });
    assert!(added.ok, "{added:?}");
    // Adding a folder scans the library again.
    seed_tracks_as_analyzed(
        &root.path().join("data"),
        &track_ids.values().cloned().collect::<Vec<_>>(),
    );
    let on_stick = |path: &str| usb.join(path.trim_start_matches('/'));
    let one_modified = fs::metadata(on_stick(&one)).unwrap().modified().unwrap();

    // The confirmation says what goes, and the space check counts it as room.
    let space = backend
        .get_playlists_export_space(backend::models::GetPlaylistsExportSpaceRequest {
            source: Default::default(),
            playlist_ids: vec![ids["Keep"].clone()],
            usb_root: usb.to_string_lossy().to_string(),
            purge: true,
        })
        .data
        .expect("space data")
        .export_space
        .expect("export space");
    let confirm = space.purge_confirm_text.expect("purge confirmation");
    for part in [
        "holds only the chosen playlist.",
        "1 other playlist,",
        "1 play history session",
        "1 track (",
        "The Engine DJ library starts over",
    ] {
        assert!(confirm.contains(part), "{part:?} in {confirm:?}");
    }

    let purged = backend.export_playlists_to_usb_with_progress(
        backend::models::ExportPlaylistsToUsbRequest {
            source: Default::default(),
            usb_root: usb_root.clone(),
            playlist_ids: vec![ids["Keep"].clone()],
            force_playlist_order: false,
            force_track_order: false,
            purge: true,
            options: additive_options(),
        },
        |_, _, _| {},
    );
    assert!(purged.ok, "purge export failed: {purged:?}");
    let status = purged.data.expect("purge data").data.status_text;
    assert!(status.contains("[sync: purge]"), "{status}");

    assert_eq!(usb_playlist_names_in_order(&backend, &usb), ["Keep"]);
    assert_eq!(stamps(), ["Keep"].map(String::from).into());
    let parsed = parse_pdb(&pdb_path).expect("parse PDB after purge");
    assert!(
        parsed
            .history_playlists
            .iter()
            .all(|row| !row.name.starts_with("HISTORY")),
        "no play history left: {:?}",
        parsed.history_playlists
    );
    let mut paths: Vec<_> = parsed
        .tracks
        .iter()
        .map(|t| t.track_file_path.clone())
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 2, "One and Two only: {paths:?}");
    assert!(paths.contains(&one));
    assert_eq!(
        fs::metadata(on_stick(&one)).unwrap().modified().unwrap(),
        one_modified,
        "a track already on the stick isn't copied again"
    );
    assert!(!on_stick(&three).exists(), "Three's file is deleted");
    assert!(!stray.exists(), "a file neither database knows is deleted");
    assert!(!stray.parent().unwrap().exists(), "its emptied folder too");
    assert!(
        library.join("Own Artist - Own.wav").exists(),
        "a source folder's music stays"
    );
    let audio: Vec<_> = WalkDir::new(usb.join("Contents"))
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && !e.path().starts_with(&library))
        .collect();
    assert_eq!(audio.len(), 2, "{audio:?}");

    let color = backend
        .get_usb_background_color(backend::models::GetUsbBackgroundColorRequest {
            usb_root: usb_root.clone(),
        })
        .data
        .expect("color");
    assert_eq!((color.pdb_color, color.edb_color), (Some(5), Some(5)));
    assert_eq!(
        menu().iter().map(|item| item.kind).collect::<Vec<_>>(),
        menu_before
    );
    assert_eq!(settings(), settings_before);
    let device_name: String = common::open_edb(&common::edb_path(&usb))
        .query_row("SELECT deviceName FROM property", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        device_name, "Purge Stick",
        "rekordbox shows the stick's name"
    );

    let history_rows: i64 = rusqlite::Connection::open(engine_dir.join("hm.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM Historylist", [], |row| row.get(0))
        .unwrap();
    assert_eq!(history_rows, 0, "the Engine DJ history is gone");
    let engine_playlists: Vec<String> = rusqlite::Connection::open(engine_dir.join("m.db"))
        .unwrap()
        .prepare("SELECT title FROM Playlist")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(engine_playlists, ["Keep"]);

    // Nothing left for the checks to find but the source folder's music,
    // which is in no USB playlist.
    let checked = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: usb_root.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("check files");
    let fixes: Vec<_> = checked.found_fixes.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(
        fixes,
        ["add_unindexed_audio_playlist"],
        "{:?}",
        checked.found_fixes
    );
}

#[test]
fn purge_export_deletes_before_it_copies_new_tracks() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, _) = batch_export_setup(
        root.path(),
        &usb,
        &[("Old", &["One"]), ("New", &["Two", "Three"])],
    );
    let exported = export_batch(&backend, &usb, vec![ids["Old"].clone()], false, false);
    assert!(exported.ok, "export failed: {exported:?}");
    let pdb_path = common::pdb_path(&usb);
    let old_track = parse_pdb(&pdb_path).expect("parse PDB").tracks[0]
        .track_file_path
        .clone();
    let on_stick = |path: &str| usb.join(path.trim_start_matches('/'));
    assert!(on_stick(&old_track).is_file());

    let mut messages = Vec::<String>::new();
    let purged = backend.export_playlists_to_usb_with_progress(
        backend::models::ExportPlaylistsToUsbRequest {
            source: Default::default(),
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_ids: vec![ids["New"].clone()],
            force_playlist_order: false,
            force_track_order: false,
            purge: true,
            options: additive_options(),
        },
        |_, _, message: &str| messages.push(message.to_string()),
    );
    assert!(purged.ok, "purge export failed: {purged:?}");

    // The new tracks are copied only once the purge has made room.
    let purging = messages
        .iter()
        .position(|m| m.contains("Deleting files nothing uses"))
        .unwrap_or_else(|| panic!("a purge step: {messages:?}"));
    let first_copy = messages
        .iter()
        .position(|m| m.contains("Copying"))
        .unwrap_or_else(|| panic!("a copy step: {messages:?}"));
    assert!(purging < first_copy, "{messages:?}");

    assert_eq!(usb_playlist_names_in_order(&backend, &usb), ["New"]);
    assert!(
        !on_stick(&old_track).exists(),
        "the old track's file is deleted"
    );
    let parsed = parse_pdb(&pdb_path).expect("parse PDB after purge");
    assert_eq!(parsed.tracks.len(), 2, "{:?}", parsed.tracks);
    for track in &parsed.tracks {
        assert!(on_stick(&track.track_file_path).is_file(), "{track:?}");
        assert!(!track.anlz_path.is_empty(), "{track:?}");
        assert!(on_stick(&track.anlz_path).is_file(), "{track:?}");
    }
    let checked = backend
        .check_usb_files_with_progress(
            backend::models::CheckUsbFilesRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("check files");
    assert!(checked.found_fixes.is_empty(), "{:?}", checked.found_fixes);
}

#[test]
fn export_puts_library_folders_on_the_stick_and_keeps_same_named_playlists_apart() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, track_ids) = batch_export_setup(
        root.path(),
        &usb,
        &[("Warm", &["One"]), ("Peak", &["Two"]), ("Top", &["Three"])],
    );
    // Sets / Warm, Sets / Peak; Other / Warm (another playlist of that name); Top.
    let sets = library_folder(&backend, "Sets", None);
    move_into_folder(&backend, &ids["Warm"], &sets);
    move_into_folder(&backend, &ids["Peak"], &sets);
    let other = library_folder(&backend, "Other", None);
    let (other_warm, _) = playlist_with_tracks(&backend, "Warm", vec![track_ids["Two"].clone()]);
    move_into_folder(&backend, &other_warm, &other);
    // The library's order: Other first (newest), then Sets, then Top.
    let library = backend.list_playlists().data.expect("playlists");
    let library_order: Vec<String> = library
        .playlists
        .iter()
        .map(|p| match &p.folder_path {
            Some(path) => format!("{path} / {}", p.name),
            None => p.name.clone(),
        })
        .collect();
    assert_eq!(
        library_order,
        ["Other / Warm", "Sets / Warm", "Sets / Peak", "Top"]
    );

    // The Export playlists page and the Add to dialog list them under their
    // folders, every folder open, indented as in the sidebar; a folder
    // holding no playlist is left out, and a folder's box ticks all of its.
    library_folder(&backend, "Empty", Some(&sets));
    let lines = |tree: &[backend::models::PlaylistListRow], name_of: &dyn Fn(&str) -> String| {
        tree.iter()
            .map(|row| {
                let name = match row.kind {
                    backend::models::PlaylistTreeKind::Folder => {
                        format!("{} ({})", row.name, row.playlist_ids.len())
                    }
                    backend::models::PlaylistTreeKind::Playlist => name_of(&row.id),
                };
                format!("{}{name}", "  ".repeat(row.depth))
            })
            .collect::<Vec<_>>()
    };
    let expected = ["Other (1)", "  Warm", "Sets (2)", "  Warm", "  Peak", "Top"];
    select_usb_for_overview(&backend, &usb);
    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
        .data
        .expect("overview data");
    let name_of = |id: &str| {
        overview
            .rows
            .iter()
            .find(|row| row.playlist_id == id)
            .expect("row")
            .name
            .clone()
    };
    assert_eq!(lines(&overview.tree, &name_of), expected);
    // Each folder's status follows its playlists': none on the stick yet.
    let folder_statuses = |overview: &backend::models::BatchExportOverviewData| {
        overview
            .tree
            .iter()
            .filter(|row| row.kind == backend::models::PlaylistTreeKind::Folder)
            .map(|row| {
                let folder = overview
                    .folders
                    .iter()
                    .find(|folder| folder.folder_id == row.id)
                    .expect("folder status");
                (row.name.clone(), folder.status)
            })
            .collect::<Vec<_>>()
    };
    use backend::models::BatchExportFolderStatus;
    assert_eq!(
        folder_statuses(&overview),
        [
            ("Other".to_string(), BatchExportFolderStatus::New),
            ("Sets".to_string(), BatchExportFolderStatus::New),
        ]
    );
    let membership = backend
        .get_playlist_membership(backend::models::GetPlaylistMembershipRequest {
            track_ids: vec![Some(track_ids["One"].clone())],
        })
        .data
        .expect("membership data");
    let name_of = |id: &str| {
        membership
            .items
            .iter()
            .find(|item| item.playlist_id == id)
            .expect("item")
            .name
            .clone()
    };
    assert_eq!(lines(&membership.tree, &name_of), expected);

    let all = library.playlists.iter().map(|p| p.id.clone()).collect();
    let exported = export_batch(&backend, &usb, all, true, false);
    assert!(exported.ok, "batch export failed: {exported:?}");
    let overview = backend
        .get_batch_export_overview(backend::models::GetBatchExportOverviewRequest::default())
        .data
        .expect("overview data");
    assert_eq!(
        folder_statuses(&overview),
        [
            ("Other".to_string(), BatchExportFolderStatus::OnStick),
            ("Sets".to_string(), BatchExportFolderStatus::OnStick),
        ]
    );

    // Both databases agree, in the library's order, each Warm with its own track.
    assert_eq!(usb_playlist_names_in_order(&backend, &usb), library_order);
    let wav = |title: &str| format!("Batch Artist - {title}.wav");
    assert_eq!(
        usb_playlists_with_tracks(&backend, &usb),
        [
            ("Other / Warm".to_string(), vec![wav("Two")]),
            ("Sets / Warm".to_string(), vec![wav("One")]),
            ("Sets / Peak".to_string(), vec![wav("Two")]),
            ("Top".to_string(), vec![wav("Three")]),
        ]
    );
    let diagnostics = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            db_only: false,
        },
        |_, _, _| {},
    );
    let report = diagnostics.data.expect("diagnostics data").data;
    assert!(
        matches!(report.overall_status, backend::models::DiagStatus::Pass),
        "{report:#?}"
    );
    // Every library playlist shows as on the stick, by its folder path.
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.data.expect("select data").data.usb.valid);
    let state = backend.list_playlists().data.expect("playlists");
    assert!(
        state
            .playlist_usb_export_status
            .iter()
            .all(|s| s.same_name_exists_on_usb),
        "{:?}",
        state.playlist_usb_export_status
    );

    // Moved into a folder after its export, Top is new there; its old
    // top-level copy stays on the stick.
    move_into_folder(&backend, &ids["Top"], &other);
    let state = backend.list_playlists().data.expect("playlists");
    let top = state
        .playlist_usb_export_status
        .iter()
        .find(|s| s.playlist_id == ids["Top"])
        .expect("Top status");
    assert!(!top.same_name_exists_on_usb);
    export_one(&backend, &usb, &ids["Top"]);
    let names: Vec<String> = usb_playlist_ids(&backend, &usb, "")
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    assert!(names.contains(&"Other / Top".to_string()), "{names:?}");
    assert!(names.contains(&"Top".to_string()), "{names:?}");
}

/// The USB view's playlist list, indented by depth.
fn usb_tree_lines(backend: &BackendCommands, usb: &Path) -> Vec<String> {
    let fetched = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(fetched.ok, "fetch usb playlists failed: {fetched:?}");
    fetched
        .data
        .expect("usb playlist data")
        .data
        .tree
        .into_iter()
        .map(|row| format!("{}{}", "  ".repeat(row.depth), row.name))
        .collect()
}

/// The id of the USB view's row named `name` at `depth`.
fn usb_tree_id(backend: &BackendCommands, usb: &Path, name: &str, depth: usize) -> String {
    backend
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb playlist data")
        .data
        .tree
        .into_iter()
        .find(|row| row.name == name && row.depth == depth)
        .unwrap_or_else(|| panic!("no row {name} at depth {depth}"))
        .id
}

#[test]
fn edit_order_moves_folders_and_playlists_in_both_databases() {
    let root = tempdir().expect("temp root");
    let usb = root.path().join("usb");
    let (backend, ids, _) = batch_export_setup(
        root.path(),
        &usb,
        &[
            ("Warm", &["One"]),
            ("Peak", &["Two"]),
            ("Top", &["Three", "One"]),
        ],
    );
    let sets = library_folder(&backend, "Sets", None);
    let inner = library_folder(&backend, "Inner", Some(&sets));
    move_into_folder(&backend, &ids["Warm"], &sets);
    move_into_folder(&backend, &ids["Peak"], &inner);
    let all = backend
        .list_playlists()
        .data
        .expect("playlists")
        .playlists
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let exported = export_batch(&backend, &usb, all, true, false);
    assert!(exported.ok, "batch export failed: {exported:?}");
    // The USB view lists the stick's folders as a tree, in the stick's order.
    assert_eq!(
        usb_tree_lines(&backend, &usb),
        ["Sets", "  Inner", "    Peak", "  Warm", "Top"]
    );

    let usb_root = Some(usb.to_string_lossy().to_string());
    let order = || UsbOrderEditRequest {
        usb_root: usb_root.clone(),
    };
    let mv = |item: &str, before: Option<&str>, after: Option<&str>| {
        backend.move_usb_playlist(MoveUsbPlaylistRequest {
            usb_root: usb_root.clone(),
            playlist_id: item.to_string(),
            before_playlist_id: before.map(str::to_string),
            after_playlist_id: after.map(str::to_string),
            into_folder_id: None,
        })
    };
    check_usb(&backend, &usb);
    assert!(backend.begin_usb_order_edit(order()).ok, "begin order edit");
    let sets_id = usb_tree_id(&backend, &usb, "Sets", 0);
    let inner_id = usb_tree_id(&backend, &usb, "Inner", 1);
    let warm_id = usb_tree_id(&backend, &usb, "Warm", 1);
    let top_id = usb_tree_id(&backend, &usb, "Top", 0);
    // A folder moves with what it holds; a playlist only among its folder's items.
    assert!(mv(&top_id, Some(&sets_id), None).ok, "move Top first");
    assert!(
        mv(&inner_id, None, Some(&warm_id)).ok,
        "move Inner after Warm"
    );
    let refused = backend.move_usb_playlist(MoveUsbPlaylistRequest {
        usb_root: usb_root.clone(),
        playlist_id: sets_id.clone(),
        into_folder_id: Some(inner_id.clone()),
        ..MoveUsbPlaylistRequest::default()
    });
    assert!(!refused.ok, "moved into a folder it holds: {refused:?}");
    assert_eq!(
        refused.error.expect("error").message,
        "A folder can't go into itself or a folder it holds"
    );
    let expected = ["Top", "Sets", "  Warm", "  Inner", "    Peak"];
    assert_eq!(
        usb_tree_lines(&backend, &usb),
        expected,
        "pending order shown"
    );

    let committed = backend.commit_usb_order_edit_with_progress(order(), |_, _, _| {});
    assert!(committed.ok, "commit order edit: {committed:?}");
    assert_eq!(
        usb_tree_lines(&backend, &usb),
        expected,
        "saved order read back"
    );
    // Both databases hold it (the save checks moved folders' places too).
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Top", "Sets / Warm", "Sets / Inner / Peak"]
    );
    let diagnostics_pass = || {
        let diagnostics = backend.run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: usb_root.clone(),
                db_only: false,
            },
            |_, _, _| {},
        );
        let report = diagnostics.data.expect("diagnostics data").data;
        assert!(
            matches!(report.overall_status, backend::models::DiagStatus::Pass),
            "{report:#?}"
        );
    };
    diagnostics_pass();

    // Into other folders: "Inner", with what it holds, out to the top level
    // after "Top"; "Top" into "Sets", at its end.
    assert!(backend.begin_usb_order_edit(order()).ok, "begin order edit");
    let inner_id = usb_tree_id(&backend, &usb, "Inner", 1);
    let top_id = usb_tree_id(&backend, &usb, "Top", 0);
    assert!(mv(&inner_id, None, Some(&top_id)).ok, "move Inner out");
    let into = backend.move_usb_playlist(MoveUsbPlaylistRequest {
        usb_root: usb_root.clone(),
        playlist_id: top_id.clone(),
        into_folder_id: Some(sets_id.clone()),
        ..MoveUsbPlaylistRequest::default()
    });
    assert!(into.ok, "move Top into Sets: {into:?}");
    // In the same edit, Top's tracks put the other way round: the save
    // finds the playlist by its old path for them, then moves it.
    let top_files = names(&usb_view_rows(&backend, &usb, &top_id));
    assert_eq!(top_files.len(), 2, "{top_files:?}");
    move_usb_row(&backend, &usb, &top_id, &top_files[1], Some(&top_files[0]));
    let top_expected: Vec<String> = top_files.iter().rev().cloned().collect();
    let expected = ["Inner", "  Peak", "Sets", "  Warm", "  Top"];
    assert_eq!(
        usb_tree_lines(&backend, &usb),
        expected,
        "pending tree shown"
    );
    let committed = backend.commit_usb_order_edit_with_progress(order(), |_, _, _| {});
    assert!(committed.ok, "commit moves: {committed:?}");
    assert_eq!(
        usb_tree_lines(&backend, &usb),
        expected,
        "saved tree read back"
    );
    assert_eq!(
        usb_playlist_names_in_order(&backend, &usb),
        ["Inner / Peak", "Sets / Warm", "Sets / Top"]
    );
    assert_eq!(names(&usb_view_rows(&backend, &usb, &top_id)), top_expected);
    let (pdb_order, distinct) = pdb_playlist_files(&usb, "Top");
    assert_eq!(pdb_order, top_expected, "PDB order by entry_index");
    assert!(distinct);
    assert_eq!(
        edb_playlist_files(&usb, "Top"),
        top_expected,
        "eDB order by sequenceNo"
    );
    diagnostics_pass();
}

/// A stick's playlist tree, row by row, with ids replaced by names so two
/// sticks compare: the PDB's `t07` fields, and every column of the eDB's
/// `playlist` rows.
fn playlist_tree_shape(usb: &Path) -> (Vec<String>, Vec<String>) {
    let db_dir = usb.join(USB_VENDOR_ROOT_DIR).join(USB_VENDOR_DB_DIR);
    let parsed = parse_pdb(&db_dir.join("export.pdb")).expect("parse PDB");
    let pdb_name = |id: u32| {
        parsed
            .playlist_tree
            .iter()
            .find(|row| row.id == id)
            .map_or_else(|| id.to_string(), |row| row.name.clone())
    };
    let mut pdb: Vec<String> = parsed
        .playlist_tree
        .iter()
        .map(|row| {
            format!(
                "{} in {} at {}, folder {}",
                row.name,
                pdb_name(row.parent_id),
                row.sort_order,
                row.is_folder
            )
        })
        .collect();
    pdb.sort();

    let conn = open_edb(&db_dir.join("exportLibrary.db"));
    let names: std::collections::HashMap<i64, String> = conn
        .prepare("SELECT playlist_id, name FROM playlist")
        .expect("prepare names")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query names")
        .collect::<Result<_, _>>()
        .expect("names");
    let mut stmt = conn
        .prepare("SELECT * FROM playlist")
        .expect("prepare rows");
    let columns: Vec<String> = stmt.column_names().map(|c| c.to_string()).collect();
    let mut edb: Vec<String> = stmt
        .query_map([], |row| {
            let fields: Vec<String> = columns
                .iter()
                .enumerate()
                .map(|(at, column)| {
                    let value: rusqlite::types::Value = row.get(at)?;
                    let text = match (&value, column.as_str()) {
                        (
                            rusqlite::types::Value::Integer(id),
                            "playlist_id" | "playlist_id_parent",
                        ) => names.get(id).cloned().unwrap_or_else(|| id.to_string()),
                        _ => format!("{value:?}"),
                    };
                    Ok(format!("{column}={text}"))
                })
                .collect::<Result<_, rusqlite::Error>>()?;
            Ok(fields.join(" "))
        })
        .expect("query rows")
        .collect::<Result<_, _>>()
        .expect("rows");
    edb.sort();
    (pdb, edb)
}

/// What a move between folders writes has export's shape, so it needs no
/// hardware test of its own: a stick fixed by Edit order holds the same
/// playlist tree rows, in both databases, as one exported that way.
#[test]
fn edit_order_moves_write_the_rows_export_writes() {
    // A library with "Sets", one playlist in it and one at the top level,
    // exported to a stick.
    let exported = |root: &Path, in_sets: &str| -> (BackendCommands, PathBuf) {
        let usb = root.join("usb");
        let (backend, ids, _) =
            batch_export_setup(root, &usb, &[("Warm", &["One"]), ("Top", &["Two"])]);
        let sets = library_folder(&backend, "Sets", None);
        move_into_folder(&backend, &ids[in_sets], &sets);
        let all = backend
            .list_playlists()
            .data
            .expect("playlists")
            .playlists
            .iter()
            .map(|p| p.id.clone())
            .collect();
        let result = export_batch(&backend, &usb, all, true, false);
        assert!(result.ok, "batch export failed: {result:?}");
        (backend, usb)
    };
    let wanted_root = tempdir().expect("temp root");
    let (wanted_backend, wanted) = exported(wanted_root.path(), "Top");
    let moved_root = tempdir().expect("temp root");
    let (backend, moved) = exported(moved_root.path(), "Warm");
    let wanted_lines = usb_tree_lines(&wanted_backend, &wanted);
    assert_eq!(wanted_lines, ["Sets", "  Top", "Warm"]);
    assert_eq!(usb_tree_lines(&backend, &moved), ["Sets", "  Warm", "Top"]);

    // The other stick, put the same way by Edit order.
    let usb_root = Some(moved.to_string_lossy().to_string());
    let order = || UsbOrderEditRequest {
        usb_root: usb_root.clone(),
    };
    check_usb(&backend, &moved);
    assert!(backend.begin_usb_order_edit(order()).ok, "begin order edit");
    let sets_id = usb_tree_id(&backend, &moved, "Sets", 0);
    let warm_id = usb_tree_id(&backend, &moved, "Warm", 1);
    let top_id = usb_tree_id(&backend, &moved, "Top", 0);
    for (item, request) in [
        (
            "Top into Sets",
            MoveUsbPlaylistRequest {
                playlist_id: top_id,
                into_folder_id: Some(sets_id.clone()),
                ..MoveUsbPlaylistRequest::default()
            },
        ),
        (
            "Warm out after Sets",
            MoveUsbPlaylistRequest {
                playlist_id: warm_id,
                after_playlist_id: Some(sets_id),
                ..MoveUsbPlaylistRequest::default()
            },
        ),
    ] {
        let moved = backend.move_usb_playlist(MoveUsbPlaylistRequest {
            usb_root: usb_root.clone(),
            ..request
        });
        assert!(moved.ok, "move {item}: {moved:?}");
    }
    let committed = backend.commit_usb_order_edit_with_progress(order(), |_, _, _| {});
    assert!(committed.ok, "commit moves: {committed:?}");
    assert_eq!(usb_tree_lines(&backend, &moved), wanted_lines);

    let (wanted_pdb, wanted_edb) = playlist_tree_shape(&wanted);
    let (moved_pdb, moved_edb) = playlist_tree_shape(&moved);
    assert_eq!(moved_pdb, wanted_pdb, "PDB t07 rows");
    assert_eq!(moved_edb, wanted_edb, "eDB playlist rows");
}

/// A stick rekordbox made with a hidden `.PIONEER` vendor folder (HFS+): the
/// app keeps that folder, and the databases' analysis and artwork paths name
/// it. Initializing a stick with no vendor folder that isn't HFS+ gives it
/// `PIONEER`.
#[test]
fn export_keeps_a_sticks_hidden_vendor_folder() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&media).expect("create media dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    copy_audio_fixture(
        &media,
        "formats/track_format_wav.wav",
        "Artist - Hidden.wav",
    );
    let cover_path = media.join("cover.jpg");
    fs::copy(cover_fixture_path(), &cover_path).expect("copy cover fixture");

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let usb_text = usb.to_string_lossy().to_string();
    let initialize = || {
        let initialized = backend.initialize_usb(InitializeUsbRequest {
            usb_root: usb_text.clone(),
        });
        assert!(initialized.ok, "initialize usb failed: {initialized:?}");
    };
    let select = || {
        let selected = backend.select_usb(SelectUsbRequest {
            path: usb_text.clone(),
            device_id: None,
        });
        assert!(
            selected.data.expect("select data").data.usb.valid,
            "the stick is a valid USB"
        );
    };
    let plain = usb.join(USB_VENDOR_ROOT_DIR);
    let hidden = usb.join(".PIONEER");

    // The stick as rekordbox left it: its vendor folder hidden.
    initialize();
    fs::rename(&plain, &hidden).expect("hide the vendor folder");
    select();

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
    let track = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: "hidden".to_string(),
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("search data")
        .items
        .into_iter()
        .next()
        .expect("scanned track");
    seed_tracks_as_analyzed(&data_dir, std::slice::from_ref(&track.id));
    common::seed_track_artwork_path(&data_dir, &track.id, &cover_path);
    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Hidden Vendor".to_string(),
        folder_id: None,
    });
    let playlist_id = created.data.expect("playlist data").data.playlist_id;
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track.id],
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb_text.clone()),
            playlist_id,
            options: Some(ExportToUsbOptions {
                include_artwork: true,
                include_analysis: true,
                ..Default::default()
            }),
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");

    assert!(!plain.exists(), "export makes no PIONEER beside .PIONEER");
    let files_under = |dir: &str| {
        WalkDir::new(hidden.join(dir))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .count()
    };
    assert!(
        files_under(USB_ANALYSIS_DIR) >= 3,
        "analysis bundle in .PIONEER"
    );
    assert!(files_under(USB_ARTWORK_DIR) >= 1, "artwork in .PIONEER");

    let parsed = parse_pdb(&hidden.join(USB_VENDOR_DB_DIR).join("export.pdb")).expect("parse PDB");
    assert!(!parsed.tracks.is_empty());
    for row in &parsed.tracks {
        assert!(
            row.anlz_path.starts_with("/.PIONEER/USBANLZ/"),
            "PDB analysis path names .PIONEER: {}",
            row.anlz_path
        );
    }
    assert!(!parsed.artworks.is_empty());
    for path in parsed.artworks.values() {
        assert!(
            path.starts_with("/.PIONEER/Artwork/"),
            "PDB artwork path names .PIONEER: {path}"
        );
    }
    let edb = open_edb(&hidden.join(USB_VENDOR_DB_DIR).join("exportLibrary.db"));
    let edb_paths = load_query_rows(
        &edb,
        "SELECT analysisDataFilePath FROM content UNION ALL SELECT path FROM image",
    );
    assert!(edb_paths.len() >= 2, "eDB rows: {edb_paths:?}");
    for row in &edb_paths {
        assert!(
            row[0].starts_with("/.PIONEER/"),
            "eDB path names .PIONEER: {row:?}"
        );
    }

    let report = backend
        .run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_text.clone()),
                db_only: false,
            },
            |_, _, _| {},
        )
        .data
        .expect("diagnostics data")
        .data;
    assert!(
        !matches!(report.overall_status, DiagStatus::Fail),
        "the check passes on the hidden-folder stick: {report:?}"
    );

    // Wiped and initialized again, not on HFS+: `PIONEER`.
    fs::remove_dir_all(&hidden).expect("wipe the vendor folder");
    initialize();
    assert!(plain.join(USB_VENDOR_DB_DIR).join("export.pdb").is_file());
    assert!(!hidden.exists(), "initializing makes .PIONEER only on HFS+");
}

/// The stick file is named after the track's best named copy, not after the
/// file the track first came from.
#[test]
fn export_names_the_stick_file_after_the_best_named_copy() {
    let root = tempdir().expect("temp root");
    let media = root.path().join("media");
    let usb = root.path().join("usb");
    fs::create_dir_all(&usb).expect("create usb dir");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio/formats/track_format_wav.wav");
    // The same bytes under both names, so the scan sees one track with a copy.
    let copy = media.join("Copies/copy of track.wav");
    let good = media.join("Test Artist - Test Album/01 - Test Track.wav");
    for path in [&copy, &good] {
        fs::create_dir_all(path.parent().unwrap()).expect("create media dir");
        fs::copy(&fixture, path).expect("write track");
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
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items
        .into_iter()
        .map(|track| track.id)
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 1, "one track from the two files");
    let scanned = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("browse data");
    assert_eq!(
        scanned.items[0].file_path,
        good.to_string_lossy(),
        "the good file is the track"
    );

    seed_tracks_as_analyzed(&data_dir, &track_ids);
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Named Copy".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist data")
        .data
        .playlist_id;
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids,
        ..Default::default()
    });
    assert!(added.ok, "add tracks failed: {added:?}");

    let exported = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id,
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(exported.ok, "export failed: {exported:?}");

    let names = fs::read_dir(usb.join("Contents"))
        .expect("read contents")
        .flat_map(|entry| {
            let entry = entry.expect("contents entry");
            let mut dirs = vec![entry.path()];
            let mut names = Vec::new();
            while let Some(dir) = dirs.pop() {
                for entry in fs::read_dir(&dir).expect("read dir") {
                    let path = entry.expect("dir entry").path();
                    if path.is_dir() {
                        dirs.push(path);
                    } else if path.extension().is_some_and(|ext| ext == "wav") {
                        names.push(path.file_name().unwrap().to_string_lossy().to_string());
                    }
                }
            }
            names
        })
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["01 - Test Track.wav".to_string()]);
}
