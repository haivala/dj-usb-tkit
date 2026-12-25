mod common;
mod library_sources;

use common::pdb_path;

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use backend::anlz::{
    AnlzAnalysisEdits, AnlzCue, anlz_chunk_payload, apply_analysis_edits_to_anlz,
    read_beatgrid_tempo_from_anlz, read_cues_from_anlz, read_first_beat_from_anlz,
};
use backend::commands::BackendCommands;
use backend::models::{
    AddLibrarySelectionToPlaylistsRequest, AddSourceFoldersRequest, AddTrackCandidate,
    AddTrackCandidatesToPlaylistsRequest, AnalyzeNewTracksRequest, BrowseSourceFilesRequest,
    CreatePlaylistRequest, DiagStatus, ExportToUsbOptions, ExportToUsbRequest,
    FetchUsbHistoriesRequest, FetchUsbPlaylistsRequest, FetchUsbTracksRequest,
    GetPlaylistExportSpaceRequest, GetPlaylistTracksRequest, GetTrackDetailRequest,
    GetUsbTrackDetailRequest, GetUsbTracksMetadataSummaryRequest, InitializeUsbRequest,
    InspectUsbTrackRequest, RemoveUsbPlaylistRequest, RunUsbDiagnosticsRequest,
    SaveTrackAnalysisEditsRequest, SaveTrackMetadataEditsRequest, SaveUsbTrackAnalysisEditsRequest,
    SaveUsbTrackMetadataEditsRequest, ScanLibraryRequest, SelectUsbRequest,
    SetFrontendSettingRequest, SetUsbAudioFormatsRequest, TrackCueInput, UsbMetadataEditTrack,
    UsbTrack,
};
use backend::pdb::reader::parse_pdb;

fn find_files_named(dir: &Path, name: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            find_files_named(&path, name, out);
        } else if path.file_name().and_then(|s| s.to_str()) == Some(name) {
            out.push(path);
        }
    }
}
use tempfile::tempdir;

#[test]
fn user_like_flow_imports_sources_analyzes_and_adds_from_library_usb_and_history() {
    let root = tempdir().expect("temp root");
    let source_a = root.path().join("source-a");
    let source_b = root.path().join("source-b");
    let usb = root.path().join("usb");
    fs::create_dir_all(&source_a).expect("create source-a");
    fs::create_dir_all(&source_b).expect("create source-b");
    fs::create_dir_all(&usb).expect("create usb root");

    write_test_pulsed_key_wav(&source_a.join("Artist - A120.wav"), 120.0, 20_000);
    write_test_pulsed_key_wav(&source_a.join("Artist - B128.wav"), 128.0, 20_000);
    write_test_pulsed_key_wav(&source_b.join("Artist - C132.wav"), 132.0, 20_000);
    write_test_pulsed_key_wav(&source_b.join("Artist - D136.wav"), 136.0, 20_000);

    let data_dir = root.path().join("data");
    let backend = BackendCommands::new(&data_dir).expect("create backend");

    // As in the app: adding the folders to the library indexes them.
    let added = backend.add_source_folders(AddSourceFoldersRequest {
        paths: vec![
            source_a.to_string_lossy().to_string(),
            source_b.to_string_lossy().to_string(),
        ],
    });
    assert!(added.ok, "add source folders failed: {added:?}");
    let scan_all_data = added
        .data
        .expect("add source folders data")
        .scan
        .expect("the added folders' scan");
    assert_eq!(scan_all_data.indexed, 4, "expected 4 indexed tracks");
    // Scanning one folder (as adding a folder does) still counts what a Scan
    // Library analysis would pick: the whole library as shown.
    backend
        .scan_library(ScanLibraryRequest {
            source_roots: vec![source_a.to_string_lossy().to_string()],
            incremental: false,
        })
        .data
        .expect("scan source-a data");

    // Remove just the file, not the whole source-b directory: the scanner
    // deliberately treats a vanished source ROOT as "not found" rather than
    // pruning (protects against unmounted drives being mistaken for deleted
    // media), so a genuine per-file removal is the only way to exercise
    // pruning here — see scan_missing_source_root_reports_not_found_without_pruning_tracks
    // in scan_incremental_functional.rs for the other half of that contract.
    fs::remove_file(source_b.join("Artist - C132.wav")).expect("remove source-b track file");
    let scan_remove_source_b = backend.scan_library(ScanLibraryRequest {
        source_roots: Vec::new(),
        incremental: false,
    });
    assert!(
        scan_remove_source_b.ok,
        "scan remove source-b failed: {scan_remove_source_b:?}"
    );
    let remove_data = scan_remove_source_b.data.expect("scan remove data");
    assert!(
        remove_data.removed >= 1,
        "expected at least one removed track after deleting the source-b file"
    );

    let remaining_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("remaining tracks data")
        .items;
    assert_eq!(remaining_tracks.len(), 3, "expected three remaining tracks");
    let remaining_ids = remaining_tracks
        .iter()
        .map(|t| t.id.clone())
        .collect::<Vec<_>>();

    let analyzed = backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: remaining_ids.clone(),
        ..Default::default()
    });
    assert!(analyzed.ok, "analyze failed: {analyzed:?}");
    let analyzed_data = analyzed.data.expect("analyze data");
    assert_eq!(analyzed_data.analyzed, 3, "expected 3 analyzed tracks");
    assert_eq!(analyzed_data.failed, 0, "analysis should not fail");

    library_sources::show_only(
        &backend,
        vec![
            source_a.to_string_lossy().to_string(),
            source_b.to_string_lossy().to_string(),
        ],
        false,
        false,
    );
    let analyzed_tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("tracks after analysis")
        .items;
    assert!(
        analyzed_tracks.iter().all(|t| {
            t.waveform_peaks_path
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .is_some()
        }),
        "expected waveform paths for all analyzed tracks"
    );
    assert!(
        analyzed_tracks
            .iter()
            .all(|t| t.bpm.is_some() && t.key.is_some()),
        "expected bpm and key for all analyzed tracks"
    );

    // A re-scan now reports every scanned track as analyzed -- the scan-status
    // count and `Track::analysis_ready` agree.
    backend
        .scan_library(ScanLibraryRequest {
            source_roots: Vec::new(),
            incremental: false,
        })
        .data
        .expect("rescan data");

    let init_usb = backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    assert!(init_usb.ok, "initialize usb failed: {init_usb:?}");

    let source_playlist = backend.create_playlist(CreatePlaylistRequest {
        name: "Flow Source Playlist".to_string(),
        folder_id: None,
    });
    assert!(source_playlist.ok, "create source playlist failed");
    let source_playlist_id = source_playlist
        .data
        .expect("source playlist data")
        .data
        .playlist_id;

    library_sources::show_only(
        &backend,
        vec![
            source_a.to_string_lossy().to_string(),
            source_b.to_string_lossy().to_string(),
        ],
        false,
        false,
    );
    let add_source_tracks =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![source_playlist_id.clone()],
            track_ids: remaining_ids.clone(),
            ..Default::default()
        });
    assert!(add_source_tracks.ok, "add source tracks failed");
    assert_eq!(
        add_source_tracks.data.expect("add source data").data.added,
        3
    );

    // Playlist-scoped "Analyze Missing": every track in this playlist is already
    // analyzed, so backend auto-selection scoped to the playlist finds nothing
    // (rather than falling through to a DB-wide auto-select).
    let scoped_analyze = backend
        .analyze_new_tracks(AnalyzeNewTracksRequest {
            playlist_ids: vec![source_playlist_id.clone()],
            ..Default::default()
        })
        .data
        .expect("scoped analyze data");
    assert_eq!(scoped_analyze.analyzed, 0);
    assert_eq!(scoped_analyze.failed, 0);

    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: source_playlist_id,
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
    assert_eq!(export.data.expect("export data").data.exported_tracks, 3);

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse exported pdb");
    let history_track_ids = parsed
        .tracks
        .iter()
        .take(2)
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(history_track_ids.len(), 2, "need two exported track ids");
    common::append_history_to_pdb(&pdb_path(&usb), 1, &history_track_ids);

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
    let usb_playlists_data = usb_playlists.data.expect("usb playlist data");
    // The header's track figure is the sum of per-playlist counts.
    let playlist_count = usb_playlists_data.data.items.len();
    let track_total = usb_playlists_data
        .data
        .items
        .iter()
        .map(|p| p.track_count)
        .sum::<usize>();
    let summary = format!(
        "{}, {}",
        backend::utils::counted(playlist_count, "playlist", "playlists"),
        backend::utils::counted(track_total, "track", "tracks"),
    );
    assert_eq!(usb_playlists_data.data.summary_text, summary);
    // The UI reads tracks in pages: the list response doesn't carry them.
    let first = &usb_playlists_data.data.items[0];
    let sent = serde_json::to_value(first).expect("serialize usb playlist");
    assert_eq!(sent["trackCount"], first.track_count);
    assert!(sent.get("tracks").is_none());
    assert_eq!(
        first.selected_text,
        format!(
            "USB playlist selected: {} ({})",
            first.name,
            backend::utils::counted(first.track_count, "track", "tracks")
        ),
    );
    assert_eq!(
        first.remove_confirm_text,
        format!("Remove USB playlist \"{}\" from the stick?", first.name),
    );
    assert_eq!(
        usb_playlists_data.data.done_text,
        format!("Done — {summary}")
    );
    assert_eq!(
        usb_playlists_data.data.status_text,
        format!("USB playlists loaded: {playlist_count}"),
    );
    let usb_items = usb_playlists_data.data.items;
    let usb_playlist = usb_items
        .iter()
        .find(|p| p.name == "Flow Source Playlist" && !p.tracks.is_empty())
        .unwrap_or_else(|| panic!("expected exported USB playlist in {:?}", usb_items));
    // Local-row materialization + `local_track_id` now happen on the paginated
    // page fetch, not the bare import.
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
    let usb_row = usb_page
        .data
        .expect("usb playlist track page")
        .items
        .into_iter()
        .find(|t| t.local_track_id.is_some())
        .expect("expected local_track_id from usb playlist page materialization");
    let usb_local_track_id = usb_row.local_track_id.clone().expect("usb local id");

    let usb_histories = backend.fetch_usb_histories_with_progress(
        FetchUsbHistoriesRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(
        usb_histories.ok,
        "fetch usb histories failed: {usb_histories:?}"
    );
    let history_items = usb_histories.data.expect("usb history data").items;
    assert!(
        !history_items.is_empty(),
        "expected at least one injected history playlist"
    );
    let mut history_row = None;
    for history in &history_items {
        let page = backend.fetch_usb_history_tracks(FetchUsbTracksRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            id: history.id.clone(),
            limit: 150,
            ..Default::default()
        });
        assert!(page.ok, "fetch usb history tracks failed: {page:?}");
        history_row = page
            .data
            .expect("usb history track page")
            .items
            .into_iter()
            .find(|t| {
                t.local_track_id
                    .as_ref()
                    .is_some_and(|id| id != &usb_local_track_id)
            });
        if history_row.is_some() {
            break;
        }
    }
    let history_row = history_row.unwrap_or_else(|| {
        panic!(
            "expected distinct history local track id: {:?}",
            history_items
        )
    });
    let history_local_track_id = history_row
        .local_track_id
        .clone()
        .expect("history local id");
    let library_track_id = remaining_ids
        .iter()
        .find(|id| *id != &usb_local_track_id && *id != &history_local_track_id)
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "expected a library-only track id distinct from USB/history ids: remaining={:?}, usb={:?}, history={:?}",
                remaining_ids, usb_local_track_id, history_local_track_id
            )
        });

    let target_playlist = backend.create_playlist(CreatePlaylistRequest {
        name: "Flow Target Playlist".to_string(),
        folder_id: None,
    });
    assert!(target_playlist.ok, "create target playlist failed");
    let target_playlist_id = target_playlist
        .data
        .expect("target playlist data")
        .data
        .playlist_id;

    library_sources::show_only(
        &backend,
        vec![
            source_a.to_string_lossy().to_string(),
            source_b.to_string_lossy().to_string(),
        ],
        false,
        false,
    );
    let add_from_library =
        backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![target_playlist_id.clone()],
            track_ids: vec![library_track_id.clone()],
            ..Default::default()
        });
    assert!(add_from_library.ok, "add from library failed");
    assert_eq!(
        add_from_library.data.expect("add library data").data.added,
        1
    );

    // A USB playlist or history row's "+" sends the row itself, as the app's
    // `toAddTrackCandidatePayload` builds it.
    let usb_root = usb.to_string_lossy().to_string();
    let add_usb_row = |row: &UsbTrack| {
        backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
            playlist_ids: vec![target_playlist_id.clone()],
            tracks: vec![AddTrackCandidate {
                track_id: Some(row.id.clone()),
                local_track_id: row.local_track_id.clone(),
                title: row.title.clone(),
                artist: row.artist.clone(),
                album: row.album.clone(),
                bpm: row.bpm.filter(|bpm| *bpm > 0.0),
                file_path: Some(row.file_path.clone()),
                file_size_bytes: row.file_size_bytes,
                track_number: row.track_number,
                key: row.key.clone(),
                format_ext: row.format_ext.clone(),
                usb_analysis_path: row.usb_analysis_path.clone(),
                usb_root: Some(usb_root.clone()),
                usb_root_valid: true,
                ..Default::default()
            }],
            usb_root: Some(usb_root.clone()),
            usb_root_valid: true,
        })
    };
    let add_from_usb = add_usb_row(&usb_row);
    assert!(add_from_usb.ok, "add from usb failed: {add_from_usb:?}");
    assert_eq!(add_from_usb.data.expect("add usb data").data.added, 1);

    let add_from_history = add_usb_row(&history_row);
    assert!(add_from_history.ok, "add from history failed");
    assert_eq!(
        add_from_history.data.expect("add history data").data.added,
        1
    );

    let target_tracks = backend.get_playlist_tracks(GetPlaylistTracksRequest {
        playlist_id: target_playlist_id,
        ..Default::default()
    });
    assert!(target_tracks.ok, "get target playlist tracks failed");
    let target_items = target_tracks.data.expect("target tracks data").items;
    assert_eq!(
        target_items.len(),
        3,
        "expected 3 tracks in target playlist"
    );
    let id_set = target_items.into_iter().map(|t| t.id).collect::<Vec<_>>();
    assert!(id_set.iter().any(|id| id == &library_track_id));
    assert!(id_set.iter().any(|id| id == &usb_local_track_id));
    assert!(id_set.iter().any(|id| id == &history_local_track_id));

    let reloaded_tracks = [&usb_local_track_id, &history_local_track_id].map(|id| {
        backend
            .get_track_detail(GetTrackDetailRequest {
                track_id: id.clone(),
            })
            .data
            .expect("reloaded imported track")
            .track
    });
    for track in reloaded_tracks {
        assert!(
            track.duration_ms.unwrap_or(0) > 0,
            "imported USB/history track should retain duration: {:?}",
            track
        );
        assert!(
            track
                .waveform_peaks_path
                .as_deref()
                .map(|p| !p.trim().is_empty())
                .unwrap_or(false),
            "imported USB/history track should retain waveform path: {:?}",
            track
        );
    }
}

/// An imported (or user-set) BPM / key survives the track's first analysis --
/// in the DB and in the analysis file's beat grid -- and a reanalysis resets
/// it to the app's detection, as does a forced reanalysis of a track that
/// was never analyzed.
#[test]
fn first_analysis_keeps_imported_bpm_and_key_and_reanalysis_resets_them() {
    let root = tempdir().expect("temp root");
    let source = root.path().join("source");
    let data_dir = root.path().join("data");
    fs::create_dir_all(&source).expect("create source");
    write_test_pulsed_key_wav(&source.join("Artist - Kept.wav"), 120.0, 20_000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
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
        .expect("search tracks")
        .items[0]
        .id
        .clone();

    // As a Mixxx import leaves it: a DJ-corrected BPM and key, no waveform yet.
    let db = || rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    db().execute(
        "UPDATE tracks SET bpm = 140.0, bpm_analyzer = 'mixxx', tonality = 'Dm',
                tonality_source = 'mixxx', waveform_peaks_path = NULL
         WHERE id = ?1",
        [&track_id],
    )
    .expect("mark imported values");
    let row = || -> (f64, Option<String>, String, String) {
        db().query_row(
            "SELECT bpm, bpm_analyzer, tonality, waveform_peaks_path FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("track row")
    };
    let analyze = || {
        let result = backend.analyze_new_tracks(AnalyzeNewTracksRequest {
            track_ids: vec![track_id.clone()],
            ..Default::default()
        });
        assert!(result.ok, "analyze failed: {result:?}");
        assert_eq!(result.data.expect("analyze data").analyzed, 1);
    };

    analyze();
    let (bpm, analyzer, key, dat) = row();
    assert_eq!(bpm, 140.0);
    assert_eq!(analyzer.as_deref(), Some("mixxx"));
    assert_eq!(key, "Dm");
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&fs::read(&dat).expect("read ANLZ")),
        Some(14_000),
        "the beat grid follows the kept BPM"
    );

    // The track now has its waveform: analyzing it again resets BPM and key
    // to the app's detection (not exact on this synthetic file, so only
    // "replaced, and the grid agrees").
    analyze();
    let (bpm, analyzer, _key, dat) = row();
    assert_ne!(bpm, 140.0, "reanalysis replaces the kept BPM");
    assert_ne!(analyzer.as_deref(), Some("mixxx"));
    assert!(analyzer.is_some());
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&fs::read(&dat).expect("read ANLZ")),
        Some((bpm * 100.0).round() as u16),
        "the beat grid follows the detected BPM"
    );

    // The selection bar's Reanalyze resets even a first analysis.
    db().execute(
        "UPDATE tracks SET bpm = 140.0, bpm_analyzer = 'mixxx', tonality = 'Dm',
                tonality_source = 'mixxx', waveform_peaks_path = NULL
         WHERE id = ?1",
        [&track_id],
    )
    .expect("mark imported values again");
    let forced = backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        reanalyze: true,
        ..Default::default()
    });
    assert!(forced.ok, "forced reanalysis failed: {forced:?}");
    let (bpm, analyzer, _key, _dat) = row();
    assert_ne!(bpm, 140.0, "a forced reanalysis replaces the imported BPM");
    assert_ne!(analyzer.as_deref(), Some("mixxx"));
}

fn write_test_pulsed_key_wav(path: &Path, bpm: f32, duration_ms: u32) {
    let sample_rate: u32 = 44_100;
    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let samples = (sample_rate as u64 * duration_ms as u64 / 1000) as usize;
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let data_len = samples * channels as usize * bytes_per_sample;
    let byte_rate = sample_rate * channels as u32 * bytes_per_sample as u32;
    let block_align = channels * bits_per_sample / 8;
    let riff_len = 36 + data_len as u32;

    let mut out = Vec::<u8>::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());

    let beat_period = (60.0 / bpm.max(1.0)) * sample_rate as f32;
    let pulse_len = (0.12 * sample_rate as f32) as usize;
    let freqs = [220.0f32, 261.63f32, 329.63f32];
    for i in 0..samples {
        let beat_index = (i as f32 / beat_period).floor();
        let beat_start = beat_index * beat_period;
        let beat_pos = i as f32 - beat_start;
        let mut s = 0.0f32;
        if beat_pos >= 0.0 && (beat_pos as usize) < pulse_len {
            let env = 1.0 - (beat_pos / pulse_len as f32);
            let t = i as f32 / sample_rate as f32;
            for &f in &freqs {
                s += (2.0f32 * std::f32::consts::PI * f * t).sin() * env;
            }
            s *= 0.12;
        }
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }

    fs::write(path, out).expect("write pulsed wav");
}

#[test]
fn analyze_local_track_waveform_preview_comes_from_anlz_roundtrip() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    fs::create_dir_all(&source).expect("create source dir");

    let wav = source.join("roundtrip_test.wav");
    write_test_pulsed_key_wav(&wav, 128.0, 8000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");

    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let tracks = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search tracks")
        .items;
    assert_eq!(tracks.len(), 1, "expected exactly 1 scanned track");
    let track_id = tracks[0].id.clone();

    let analyze = backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    assert!(analyze.ok, "analyze failed: {analyze:?}");
    let analyze_data = analyze.data.expect("analyze data");
    assert_eq!(analyze_data.analyzed, 1);
    assert_eq!(analyze_data.failed, 0);

    // The row with its preview -- this reads waveform from ANLZ file on disk
    let track = &backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("track detail")
        .track;

    let waveform_path = track
        .waveform_peaks_path
        .as_deref()
        .expect("waveform_peaks_path must be set after analysis");
    assert!(
        Path::new(waveform_path).exists(),
        "ANLZ .DAT file must exist on disk: {waveform_path}"
    );

    let preview = track
        .waveform_preview
        .as_ref()
        .expect("waveform_preview must be Some after analysis");
    assert!(!preview.is_empty(), "waveform preview must have data");
    assert!(
        preview.iter().any(|&v| v > 0),
        "waveform preview must have at least one non-zero value"
    );

    // Analysis measured the whole track's loudness; the FMT tooltip gives it.
    let tooltip = track.format_compat.tooltip.as_deref().unwrap_or("");
    assert!(
        tooltip.contains(" LUFS · peak ") && tooltip.ends_with(" dBFS"),
        "FMT tooltip: {tooltip}"
    );
    let (lufs, peak): (f64, f64) = rusqlite::Connection::open(data_dir.join("backend.db"))
        .expect("open db")
        .query_row(
            "SELECT loudness_lufs, peak_dbfs FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("loudness stored");
    assert!(
        (-40.0..0.0).contains(&lufs) && lufs < peak && peak <= 0.0,
        "{lufs} / {peak}"
    );
}

#[test]
fn save_track_analysis_edits_bakes_cues_and_first_beat_into_cached_anlz() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    fs::create_dir_all(&source).expect("create source dir");

    let wav = source.join("cue_bake.wav");
    write_test_pulsed_key_wav(&wav, 128.0, 12_000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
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
        .expect("search")
        .items[0]
        .id
        .clone();

    let analyze = backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    assert_eq!(analyze.data.expect("analyze").analyzed, 1);

    let dat_path = backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("track detail")
        .track
        .waveform_peaks_path
        .clone()
        .expect("waveform path");
    let ext_path = Path::new(&dat_path).with_extension("EXT");

    // Freshly analysed cache carries no cues.
    assert!(read_cues_from_anlz(&fs::read(&dat_path).unwrap()).is_empty());
    let pqtz_before = fs::read(&dat_path).unwrap();

    let save = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: Some(210),
        bpm: None,
        key: None,
        cues: Some(vec![
            TrackCueInput {
                position_ms: 1_500,
                color_id: None,
                name: Some("Intro".to_string()),
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 4_000,
                color_id: Some(2),
                name: Some("Drop".to_string()),
                playback_start: false,
                memory: false,
            },
        ]),
    });
    assert!(save.ok, "save failed: {save:?}");
    let save = save.data.expect("save data");
    // Not "… (analysis cache not updated)": the cache was rewritten.
    assert_eq!(save.status_text, "Saved 2 cues");

    for path in [Path::new(&dat_path), ext_path.as_path()] {
        let bytes = fs::read(path).expect("read cached anlz");
        let cues = read_cues_from_anlz(&bytes);
        // Each cue point is written as a memory + a hot entry; hot slots follow
        // position order (1500 → A, 4000 → B).
        assert_eq!(cues.len(), 4, "{path:?} should carry memory + hot per cue");
        assert!(
            cues.iter()
                .any(|c| c.hot_cue == 1 && c.position_ms == 1_500)
        );
        assert!(
            cues.iter()
                .any(|c| c.hot_cue == 0 && c.position_ms == 1_500)
        );
        assert!(
            cues.iter()
                .any(|c| c.hot_cue == 2 && c.position_ms == 4_000)
        );
        assert!(
            cues.iter()
                .any(|c| c.hot_cue == 0 && c.position_ms == 4_000)
        );
    }

    // Beat grid in the .DAT actually changed.
    assert_ne!(fs::read(&dat_path).unwrap(), pqtz_before);

    // And it survives a fresh get_track_detail.
    let detail = backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("detail");
    assert_eq!(detail.first_beat_ms, Some(210));
    assert_eq!(detail.cues.len(), 2);
    let detail_b64 = detail
        .detail_waveform
        .expect("detail modal should get the PWV5 colour waveform");
    // base64 of the raw PWV5 payload: ~150 entries/sec × 2 bytes for a 12 s
    // track ⇒ several KB of bytes ⇒ several thousand base64 chars. This is the
    // full detail chunk, not a downsampled preview.
    assert!(
        detail_b64.len() > 3000 && detail_b64.chars().all(|c| c.is_ascii_graphic()),
        "detailWaveform should be a large base64 string (got {} chars)",
        detail_b64.len()
    );
}

#[test]
fn export_to_usb_writes_cues_into_anlz_and_edb() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    let usb = root.path().join("usb");
    fs::create_dir_all(&source).expect("create source dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    write_test_pulsed_key_wav(&source.join("cue_export.wav"), 128.0, 16_000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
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
        .expect("search")
        .items[0]
        .id
        .clone();
    backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });

    let save = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: Some(180),
        bpm: None,
        key: None,
        cues: Some(vec![
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: Some("Verse".to_string()),
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(3),
                name: Some("Drop".to_string()),
                playback_start: false,
                memory: false,
            },
        ]),
    });
    assert!(save.ok, "save failed: {save:?}");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Cue Export".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });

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

    // The exported .EXT under PIONEER/USBANLZ carries memory + hot per cue.
    let mut ext_files = Vec::new();
    find_files_named(
        &usb.join("PIONEER").join("USBANLZ"),
        "ANLZ0000.EXT",
        &mut ext_files,
    );
    assert_eq!(ext_files.len(), 1, "expected one exported .EXT");
    let cues = read_cues_from_anlz(&fs::read(&ext_files[0]).unwrap());
    assert_eq!(cues.len(), 4);
    assert!(
        cues.iter()
            .any(|c| c.hot_cue == 2 && c.position_ms == 6_000 && c.comment == "Drop")
    );
    assert!(
        cues.iter()
            .any(|c| c.hot_cue == 0 && c.position_ms == 6_000)
    );
    assert!(
        cues.iter()
            .any(|c| c.hot_cue == 1 && c.position_ms == 2_000)
    );

    // And the exported eDB has matching `cue` rows (2 per cue point).
    let edb_path = usb
        .join("PIONEER")
        .join("rekordbox")
        .join("exportLibrary.db");
    let conn = backend::edb::open_edb_rw_at(&edb_path).expect("open edb");
    let cue_count: i64 = conn
        .query_row("SELECT COUNT(1) FROM cue", [], |row| row.get(0))
        .expect("count cue rows");
    assert_eq!(cue_count, 4, "eDB should have memory + hot rows per cue");
    let hot_in_usec: i64 = conn
        .query_row(
            "SELECT inUsec FROM cue WHERE kind = 1 ORDER BY inUsec DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("hot cue row");
    assert_eq!(hot_in_usec, 6_000_000);
    let cue_update_count: Option<i64> = conn
        .query_row("SELECT cueUpdateCount FROM content LIMIT 1", [], |row| {
            row.get(0)
        })
        .expect("cueUpdateCount");
    assert_eq!(
        cue_update_count,
        Some(2),
        "a new row counts each cue as added once"
    );
    drop(conn);

    // Re-import the exported stick into a clean library, then add the track to
    // a local playlist -- the ANLZ cue / first-beat import now happens on the
    // add-to-playlist path (not the bare USB import).
    let fresh_data_dir = root.path().join("data2");
    let fresh = BackendCommands::new(&fresh_data_dir).expect("fresh backend");
    let imported = fresh.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
        },
        |_, _, _| {},
    );
    assert!(imported.ok, "fetch usb playlists failed: {imported:?}");
    let imported_playlist = imported
        .data
        .expect("imported usb playlists")
        .data
        .items
        .into_iter()
        .find(|p| !p.tracks.is_empty())
        .expect("a non-empty imported usb playlist");
    let imported_page = fresh.fetch_usb_playlist_tracks(FetchUsbTracksRequest {
        usb_root: Some(usb.to_string_lossy().to_string()),
        id: imported_playlist.id.clone(),
        limit: 150,
        ..Default::default()
    });
    assert!(
        imported_page.ok,
        "fetch imported usb playlist tracks failed: {imported_page:?}"
    );
    let imported_usb_track = imported_page
        .data
        .expect("imported usb page")
        .items
        .into_iter()
        .find(|t| !t.title.starts_with("Unknown"))
        .expect("a resolved imported usb track");
    let fresh_playlist_id = fresh
        .create_playlist(CreatePlaylistRequest {
            name: "Cue Reimport".to_string(),
            folder_id: None,
        })
        .data
        .expect("fresh playlist")
        .data
        .playlist_id;
    let add_reimported =
        fresh.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
            playlist_ids: vec![fresh_playlist_id],
            tracks: vec![AddTrackCandidate {
                track_id: Some(imported_usb_track.id.clone()),
                local_track_id: imported_usb_track.local_track_id.clone(),
                title: imported_usb_track.title.clone(),
                artist: imported_usb_track.artist.clone(),
                file_path: Some(imported_usb_track.file_path.clone()),
                file_size_bytes: imported_usb_track.file_size_bytes,
                usb_root: Some(usb.to_string_lossy().to_string()),
                usb_analysis_path: imported_usb_track.usb_analysis_path.clone(),
                ..Default::default()
            }],
            usb_root: Some(usb.to_string_lossy().to_string()),
            usb_root_valid: true,
        });
    assert!(
        add_reimported.ok,
        "add reimported failed: {add_reimported:?}"
    );
    assert_eq!(
        add_reimported.data.expect("add reimported data").data.added,
        1
    );

    let fresh_db = rusqlite::Connection::open(fresh_data_dir.join("backend.db")).expect("open db2");
    let (imported_track_id, imported_first_beat): (String, Option<i64>) = fresh_db
        .query_row(
            "SELECT id, first_beat_ms FROM tracks WHERE title NOT LIKE 'Unknown%' LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("imported track");
    assert_eq!(
        imported_first_beat,
        Some(180),
        "first beat should be imported"
    );
    let imported_cue_count: i64 = fresh_db
        .query_row(
            "SELECT COUNT(1) FROM track_cues WHERE track_id = ?1",
            [&imported_track_id],
            |row| row.get(0),
        )
        .expect("imported cue count");
    assert_eq!(
        imported_cue_count, 2,
        "memory + hot pairs collapse back to one cue point per position"
    );
    let positions: Vec<i64> = fresh_db
        .prepare("SELECT position_ms FROM track_cues WHERE track_id = ?1 ORDER BY position_ms")
        .expect("prepare")
        .query_map([&imported_track_id], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("collect");
    assert_eq!(positions, vec![2_000, 6_000]);
}

/// A track repeated in a playlist (A, B, A) and shared by a second playlist
/// is one exported USB track with one cue set and one link per occurrence,
/// through additive re-export, mirror export and a batch export.
#[test]
fn repeated_playlist_occurrences_share_exported_track_and_cues() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    let usb = root.path().join("usb");
    fs::create_dir_all(&source).expect("create source dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    write_test_pulsed_key_wav(&source.join("a.wav"), 128.0, 16_000);
    write_test_pulsed_key_wav(&source.join("b.wav"), 132.0, 16_000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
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
        .expect("search")
        .items;
    let a_id = items
        .iter()
        .find(|t| t.file_path.ends_with("a.wav"))
        .expect("a")
        .id
        .clone();
    let b_id = items
        .iter()
        .find(|t| t.file_path.ends_with("b.wav"))
        .expect("b")
        .id
        .clone();
    backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![a_id.clone(), b_id.clone()],
        ..Default::default()
    });
    let save = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: a_id.clone(),
        first_beat_ms: Some(180),
        bpm: None,
        key: None,
        cues: Some(vec![
            TrackCueInput {
                position_ms: 1_000,
                color_id: None,
                name: Some("Start".to_string()),
                playback_start: true,
                memory: false,
            },
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: Some("Memory".to_string()),
                playback_start: false,
                memory: true,
            },
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(3),
                name: Some("Hot".to_string()),
                playback_start: false,
                memory: false,
            },
        ]),
    });
    assert!(save.ok, "save failed: {save:?}");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Repeats".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let add = |track_ids: Vec<String>| {
        backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
            playlist_ids: vec![playlist_id.clone()],
            tracks: track_ids
                .into_iter()
                .map(|id| AddTrackCandidate {
                    track_id: Some(id.clone()),
                    local_track_id: Some(id),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        })
    };
    assert!(add(vec![a_id.clone()]).ok);
    assert!(add(vec![b_id.clone()]).ok);
    assert!(add(vec![a_id.clone()]).ok);

    let export = |prune_stale: bool| {
        backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: Some(ExportToUsbOptions {
                    include_artwork: false,
                    include_analysis: true,
                    prune_stale,
                    backup_before_export: false,
                }),
                sort: None,
            },
            |_, _, _| {},
        )
    };
    let check = |expected_links: i64| {
        let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
        let wav_tracks = parsed
            .tracks
            .iter()
            .filter(|t| t.track_file_path.ends_with(".wav"))
            .count();
        assert_eq!(wav_tracks, 2, "one PDB track row per distinct track");
        let playlist = parsed
            .playlist_tree
            .iter()
            .find(|p| !p.is_folder && p.name == "Repeats")
            .expect("Repeats playlist");
        let mut entries: Vec<(u32, &str)> = parsed
            .playlist_entries
            .iter()
            .filter(|e| e.playlist_id == playlist.id)
            .filter_map(|e| {
                parsed
                    .tracks
                    .iter()
                    .find(|t| t.id == e.track_id)
                    .map(|t| (e.entry_index, t.track_file_path.as_str()))
            })
            .collect();
        entries.sort_by_key(|(index, _)| *index);
        let entries: Vec<&str> = entries.into_iter().map(|(_, path)| path).collect();
        assert_eq!(entries.len(), expected_links as usize, "{entries:?}");
        assert!(
            entries[0].ends_with("a.wav")
                && entries[1].ends_with("b.wav")
                && entries[2].ends_with("a.wav"),
            "playlist order must stay A,B,A: {entries:?}"
        );

        let conn = open_usb_edb(&usb);
        let content: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM content WHERE path LIKE '%.wav'",
                [],
                |row| row.get(0),
            )
            .expect("count content");
        assert_eq!(content, 2, "one eDB content row per distinct track");
        let links: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM playlist_content pc JOIN playlist p ON p.playlist_id = pc.playlist_id WHERE p.name = 'Repeats'",
                [],
                |row| row.get(0),
            )
            .expect("count links");
        assert_eq!(links, expected_links, "one eDB link per occurrence");
        let cue_rows: i64 = conn
            .query_row("SELECT COUNT(1) FROM cue", [], |row| row.get(0))
            .expect("count cues");
        let cue_positions: i64 = conn
            .query_row("SELECT COUNT(DISTINCT inUsec) FROM cue", [], |row| {
                row.get(0)
            })
            .expect("count cue positions");
        assert_eq!(
            cue_rows, 4,
            "one cue set (start + memory cue + hot memory/hot pair), not cleared by the second A"
        );
        assert_eq!(cue_positions, 3);
        drop(conn);

        let mut ext_files = Vec::new();
        find_files_named(
            &usb.join("PIONEER").join("USBANLZ"),
            "ANLZ0000.EXT",
            &mut ext_files,
        );
        assert_eq!(ext_files.len(), 2, "one analysis bundle per distinct track");
        let cue_points: usize = ext_files
            .iter()
            .map(|path| read_cues_from_anlz(&fs::read(path).unwrap()).len())
            .sum();
        assert_eq!(cue_points, 4, "one ANLZ cue set shared by both A links");
    };

    let first = export(false);
    assert!(first.ok, "first export failed: {first:?}");
    assert_eq!(
        first.data.expect("export data").data.exported_tracks,
        3,
        "all three occurrences are exported"
    );
    check(3);

    let additive = export(false);
    assert!(additive.ok, "additive re-export failed: {additive:?}");
    check(3);

    let mirror = export(true);
    assert!(mirror.ok, "mirror export failed: {mirror:?}");
    check(3);

    let second_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Repeats Second".to_string(),
            folder_id: None,
        })
        .data
        .expect("second playlist")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![second_id.clone()],
        tracks: vec![AddTrackCandidate {
            track_id: Some(a_id.clone()),
            local_track_id: Some(a_id),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(added.ok, "add to second failed: {added:?}");
    let batch = backend.export_playlists_to_usb_with_progress(
        backend::models::ExportPlaylistsToUsbRequest {
            source: Default::default(),
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_ids: vec![playlist_id.clone(), second_id.clone()],
            force_playlist_order: false,
            force_track_order: false,
            purge: false,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: true,
                prune_stale: false,
                backup_before_export: false,
            }),
        },
        |_, _, _| {},
    );
    assert!(batch.ok, "batch export failed: {batch:?}");
    check(3);
    let forced = backend.export_playlists_to_usb_with_progress(
        backend::models::ExportPlaylistsToUsbRequest {
            source: Default::default(),
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_ids: vec![playlist_id, second_id],
            force_playlist_order: false,
            force_track_order: true,
            purge: false,
            options: Some(ExportToUsbOptions {
                include_artwork: false,
                include_analysis: true,
                prune_stale: false,
                backup_before_export: false,
            }),
        },
        |_, _, _| {},
    );
    assert!(forced.ok, "force-track-order export failed: {forced:?}");
    check(3);
    let conn = open_usb_edb(&usb);
    let second_links: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM playlist_content pc JOIN playlist p ON p.playlist_id = pc.playlist_id WHERE p.name = 'Repeats Second'",
            [],
            |row| row.get(0),
        )
        .expect("count second links");
    assert_eq!(second_links, 1);
    let cues: i64 = conn
        .query_row("SELECT COUNT(1) FROM cue", [], |row| row.get(0))
        .expect("count cues after batch");
    assert_eq!(cues, 4, "the shared track keeps its one cue set");
}

/// A memory cue's colour reaches the device like a hot cue's: the ANLZ `.EXT`
/// carries it, and the eDB's `colorTableIndex` too. A blank hot cue in the same
/// save gets a colour nothing else on the track has, so no two cues share one.
#[test]
fn memory_cue_colours_reach_the_anlz_and_edb_and_blanks_dodge_them() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    let usb = root.path().join("usb");
    fs::create_dir_all(&source).expect("create source dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    write_test_pulsed_key_wav(&source.join("cue_colour.wav"), 128.0, 16_000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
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
        .expect("search")
        .items[0]
        .id
        .clone();
    backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });

    let save = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: Some(180),
        bpm: None,
        key: None,
        cues: Some(vec![
            // A coloured memory cue, and a hot cue left blank on purpose.
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(6),
                name: Some("Break".to_string()),
                playback_start: false,
                memory: true,
            },
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: Some("Intro".to_string()),
                playback_start: false,
                memory: false,
            },
        ]),
    });
    assert!(save.ok, "save failed: {save:?}");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Cue Colour".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });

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

    let mut ext_files = Vec::new();
    find_files_named(
        &usb.join("PIONEER").join("USBANLZ"),
        "ANLZ0000.EXT",
        &mut ext_files,
    );
    assert_eq!(ext_files.len(), 1, "expected one exported .EXT");
    let cues = read_cues_from_anlz(&fs::read(&ext_files[0]).unwrap());
    let memory = cues
        .iter()
        .find(|c| c.hot_cue == 0 && c.position_ms == 6_000)
        .expect("the memory point");
    assert_eq!(
        (memory.position_ms, memory.color_id, memory.comment.as_str()),
        (6_000, 6, "Break")
    );
    let hot = cues.iter().find(|c| c.hot_cue == 1).expect("the hot point");
    assert_eq!(
        hot.color_id, 1,
        "the blank hot cue takes the first free colour"
    );
    assert_ne!(hot.color_id, memory.color_id, "no two cues share a colour");

    // The eDB carries the same: the memory row is colour 6, the hot row 1.
    let edb_path = usb
        .join("PIONEER")
        .join("rekordbox")
        .join("exportLibrary.db");
    let conn = backend::edb::open_edb_rw_at(&edb_path).expect("open edb");
    let rows: Vec<(i64, i64)> = conn
        .prepare("SELECT kind, colorTableIndex FROM cue ORDER BY inUsec")
        .expect("prepare")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("collect");
    // A hot cue writes its hot row plus a bare memory row (no colour, -1); the
    // memory cue writes its one row with the colour it was given.
    assert_eq!(rows, vec![(0, -1), (1, 1), (0, 6)]);
}

/// A USB-only track that is added to a local playlist *without ever being
/// page-viewed* (so it has no `localTrackId`) must still be materialized on
/// demand -- created/linked and its ANLZ cues + beat grid imported -- via
/// `materialize_usb_add_candidate`, not silently dropped.
#[test]
fn add_never_viewed_usb_track_materializes_row_and_imports_anlz_cues() {
    let root = tempdir().expect("temp root");
    let (_backend, _data_dir, usb, _track_id, _playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: Some("Verse".into()),
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(3),
                name: Some("Drop".into()),
                playback_start: false,
                memory: false,
            },
        ],
    );

    // Fresh library: import the stick's playlist list only (no page fetch, so
    // nothing is materialized), then add straight from that payload.
    let fresh_data_dir = root.path().join("data_fresh");
    let fresh = BackendCommands::new(&fresh_data_dir).expect("fresh backend");
    let usb_track = fresh
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb playlists")
        .data
        .items
        .into_iter()
        .flat_map(|p| p.tracks)
        .find(|t| !t.title.starts_with("Unknown"))
        .expect("a resolved usb track");
    assert!(
        usb_track.local_track_id.is_none(),
        "bare import must not materialize a local id"
    );

    let playlist_id = fresh
        .create_playlist(CreatePlaylistRequest {
            name: "Never Viewed".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    let added = fresh.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: vec![AddTrackCandidate {
            track_id: Some(usb_track.id.clone()),
            title: usb_track.title.clone(),
            artist: usb_track.artist.clone(),
            file_path: Some(usb_track.file_path.clone()),
            file_size_bytes: usb_track.file_size_bytes,
            usb_analysis_path: usb_track.usb_analysis_path.clone(),
            ..Default::default()
        }],
        usb_root: Some(usb.to_string_lossy().to_string()),
        usb_root_valid: true,
    });
    assert!(added.ok, "add candidate failed: {added:?}");
    let added = added.data.expect("add data");
    assert_eq!(
        added.data.added, 1,
        "never-viewed usb track should still be added"
    );
    assert_eq!(
        added.data.resolutions[0].resolved_by,
        backend::models::ResolvedBy::UsbMaterialized
    );
    let materialized_id = added.data.resolutions[0]
        .track_id
        .clone()
        .expect("materialized local id");

    let fresh_db =
        rusqlite::Connection::open(fresh_data_dir.join("backend.db")).expect("open fresh db");
    let first_beat: Option<i64> = fresh_db
        .query_row(
            "SELECT first_beat_ms FROM tracks WHERE id = ?1",
            [&materialized_id],
            |row| row.get(0),
        )
        .expect("materialized track row");
    assert_eq!(first_beat, Some(200), "beat grid anchor imported on add");
    let cue_positions: Vec<i64> = fresh_db
        .prepare("SELECT position_ms FROM track_cues WHERE track_id = ?1 ORDER BY position_ms")
        .expect("prepare")
        .query_map([&materialized_id], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("collect");
    assert_eq!(
        cue_positions,
        vec![2_000, 6_000],
        "hot cues imported on add"
    );

    let link_count: i64 = fresh_db
        .query_row(
            "SELECT COUNT(1) FROM track_usb_links WHERE track_id = ?1",
            [&materialized_id],
            |row| row.get(0),
        )
        .expect("count links");
    assert_eq!(link_count, 1, "device copy recorded in track_usb_links");
}

/// Scan + analyse a single track, bake local cues into it, then export it to a
/// USB playlist. Returns `(backend, data_dir, usb, track_id, playlist_id)`.
fn export_one_track_with_cues(
    root: &Path,
    initial_cues: Vec<TrackCueInput>,
) -> (BackendCommands, PathBuf, PathBuf, String, String) {
    export_one_track_with_cues_to(root, initial_cues, &[])
}

/// [`export_one_track_with_cues`] onto a stick whose USB audio formats leave
/// `unticked` unticked.
fn export_one_track_with_cues_to(
    root: &Path,
    initial_cues: Vec<TrackCueInput>,
    unticked: &[&str],
) -> (BackendCommands, PathBuf, PathBuf, String, String) {
    let data_dir = root.join("data");
    let source = root.join("source");
    let usb = root.join("usb");
    fs::create_dir_all(&source).expect("create source dir");
    fs::create_dir_all(&usb).expect("create usb dir");
    write_test_pulsed_key_wav(&source.join("usb_cue_edit.wav"), 128.0, 16_000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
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
        .expect("search")
        .items[0]
        .id
        .clone();
    backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    let save = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: Some(200),
        bpm: None,
        key: None,
        cues: Some(initial_cues),
    });
    assert!(save.ok, "local save failed: {save:?}");

    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb.to_string_lossy().to_string(),
    });
    if !unticked.is_empty() {
        let mut formats = backend
            .select_usb(SelectUsbRequest {
                path: usb.to_string_lossy().to_string(),
                device_id: None,
            })
            .data
            .expect("select data")
            .data
            .audio_formats
            .expect("usb formats")
            .formats;
        for item in &mut formats {
            item.allowed = !unticked.contains(&item.format.as_str());
        }
        let set = backend.set_usb_audio_formats(SetUsbAudioFormatsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            formats,
        });
        assert!(set.ok, "set formats failed: {set:?}");
    }
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "USB Cue Edit".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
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
    assert!(export.ok, "export failed: {export:?}");

    (backend, data_dir, usb, track_id, playlist_id)
}

fn only_exported_ext(usb: &Path) -> PathBuf {
    let mut ext_files = Vec::new();
    find_files_named(
        &usb.join("PIONEER").join("USBANLZ"),
        "ANLZ0000.EXT",
        &mut ext_files,
    );
    assert_eq!(ext_files.len(), 1, "expected exactly one exported .EXT");
    ext_files.pop().unwrap()
}

/// The stick's cues for `usb_track`, as the USB cue editor reads them.
fn usb_editor_cues(
    backend: &BackendCommands,
    usb: &Path,
    usb_track: &backend::models::UsbTrack,
) -> Vec<backend::models::TrackCue> {
    backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: usb_track.usb_analysis_path_raw.clone().unwrap(),
            usb_media_path_raw: None,
        })
        .data
        .expect("usb detail")
        .cues
}

fn open_usb_edb(usb: &Path) -> rusqlite::Connection {
    backend::edb::open_edb_rw_at(
        &usb.join("PIONEER")
            .join("rekordbox")
            .join("exportLibrary.db"),
    )
    .expect("open edb")
}

fn first_usb_playlist_track(backend: &BackendCommands, usb: &Path) -> backend::models::UsbTrack {
    backend
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("fetch usb playlists")
        .data
        .items
        .into_iter()
        .flat_map(|p| p.tracks)
        .find(|t| !t.title.starts_with("Unknown"))
        .expect("a resolved usb playlist track")
}

#[test]
fn save_usb_track_analysis_edits_writes_device_and_local_master() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: Some("A".into()),
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(3),
                name: Some("B".into()),
                playback_start: false,
                memory: false,
            },
        ],
    );

    let usb_track = first_usb_playlist_track(&backend, &usb);
    let analysis_raw = usb_track
        .usb_analysis_path_raw
        .clone()
        .expect("usb analysis path raw");
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");

    // get_usb_track_detail round-trips the exported cues.
    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw.clone(),
            usb_media_path_raw: None,
        })
        .data
        .expect("usb detail");
    assert_eq!(detail.cues.len(), 2);
    assert!(detail.detail_waveform.is_some());
    // The editor's hot-cue slots are the save's limit.
    assert_eq!(detail.max_hot_cues, 8);
    assert_eq!(
        detail
            .key_options
            .iter()
            .map(|g| g.keys.len())
            .sum::<usize>(),
        24
    );

    // Now edit the cue list from the USB view: one cue, moved.
    let saved = backend
        .save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: analysis_raw.clone(),
                usb_media_path_raw: media_raw.clone(),
                bpm: usb_track.bpm,
                key: None,
                duration_ms: usb_track.duration_ms,
                first_beat_ms: None,
                cues: Some(vec![TrackCueInput {
                    position_ms: 3_500,
                    color_id: Some(5),
                    name: Some("Moved".into()),
                    playback_start: false,
                    memory: false,
                }]),
                local_track_id: usb_track.local_track_id.clone(),
                title: Some(usb_track.title.clone()),
                artist: Some(usb_track.artist.clone()),
                album: usb_track.album.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb save");
    assert!(saved.local_track.is_some(), "{saved:?}");
    assert_eq!(saved.status_text, "Saved 1 cue to USB");

    // On-device ANLZ carries the new cue (memory + hot).
    let device_cues = read_cues_from_anlz(&fs::read(only_exported_ext(&usb)).unwrap());
    assert_eq!(device_cues.len(), 2);
    assert!(device_cues.iter().all(|c| c.position_ms == 3_500));

    // On-device eDB `cue` rows match (2 per cue point).
    let edb = open_usb_edb(&usb);
    let edb_cue_count: i64 = edb
        .query_row("SELECT COUNT(1) FROM cue", [], |r| r.get(0))
        .expect("count cue");
    assert_eq!(edb_cue_count, 2);
    let edb_in_usec: i64 = edb
        .query_row("SELECT inUsec FROM cue WHERE kind = 1 LIMIT 1", [], |r| {
            r.get(0)
        })
        .expect("hot cue");
    assert_eq!(edb_in_usec, 3_500_000);
    drop(edb);

    // Local master matches.
    let local_db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let local_positions: Vec<i64> = local_db
        .prepare("SELECT position_ms FROM track_cues WHERE track_id = ?1 ORDER BY position_ms")
        .unwrap()
        .query_map([&track_id], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(local_positions, vec![3_500]);

    // The containing app playlist's export markers were reset.
    let last_exported_at: Option<String> = local_db
        .query_row(
            "SELECT last_exported_at FROM playlists WHERE id = ?1",
            [&playlist_id],
            |r| r.get(0),
        )
        .expect("playlist row");
    assert!(
        last_exported_at.is_none(),
        "export markers should be cleared"
    );

    // get_usb_track_detail round-trips the new cue.
    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw,
            usb_media_path_raw: None,
        })
        .data
        .expect("usb detail 2");
    assert_eq!(detail.cues.len(), 1);
    assert_eq!(detail.cues[0].position_ms, 3_500);
}

/// A stick whose USB audio formats leave out the track's WAV gets an MP3
/// transcode, made by the export itself: the MP3 is what the databases list,
/// its cues and first beat sit `offset_ms` later (the MP3's audio starts that
/// much later), and a cue edited on the USB row comes back to the library
/// track minus that offset.
#[test]
fn export_converts_a_track_the_stick_cant_play_and_keeps_its_timing() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, _playlist_id) = export_one_track_with_cues_to(
        root.path(),
        vec![TrackCueInput {
            position_ms: 2_000,
            color_id: None,
            name: Some("A".into()),
            playback_start: false,
            memory: false,
        }],
        &["flac", "alac", "aiff", "wav"],
    );

    let local_db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let (mp3_path, mp3_size, offset_ms): (String, i64, f64) = local_db
        .query_row(
            "SELECT file_path, file_size_bytes, offset_ms FROM track_transcodes
             WHERE track_id = ?1 AND format = 'mp3'",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("the export made an MP3 transcode");
    assert!(Path::new(&mp3_path).is_file());
    let shift = offset_ms.round() as u32;
    assert!(shift > 20, "MP3 offset {offset_ms}");

    let mut on_stick: Vec<String> = Vec::new();
    collect_files(&usb.join("Contents"), &mut on_stick);
    assert_eq!(on_stick.len(), 1, "{on_stick:?}");
    assert!(on_stick[0].ends_with(".mp3"), "{on_stick:?}");

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    assert_eq!(parsed.tracks.len(), 1);
    assert_eq!(parsed.tracks[0].file_type, Some(1));
    assert_eq!(
        parsed.tracks[0].file_size_bytes.map(i64::from),
        Some(mp3_size)
    );

    let ext = fs::read(only_exported_ext(&usb)).unwrap();
    let cues = read_cues_from_anlz(&ext);
    assert!(!cues.is_empty());
    assert!(
        cues.iter().all(|c| c.position_ms == 2_000 + shift),
        "{cues:?}"
    );
    assert_eq!(read_first_beat_from_anlz(&ext), Some(200 + shift));

    // Edited on the stick: the USB keeps the value, the library track gets
    // it on its own timeline.
    // The stick's row is recognised as the library track by the
    // transcode's size.
    let usb_playlist = backend
        .fetch_usb_playlists_with_progress(
            FetchUsbPlaylistsRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb playlists")
        .data
        .items
        .pop()
        .expect("usb playlist");
    let page = backend
        .fetch_usb_playlist_tracks(FetchUsbTracksRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            id: usb_playlist.id,
            limit: 10,
            ..Default::default()
        })
        .data
        .expect("usb playlist page");
    assert_eq!(
        page.items[0].local_track_id.as_deref(),
        Some(track_id.as_str())
    );

    let usb_track = first_usb_playlist_track(&backend, &usb);
    let saved = backend
        .save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: usb_track.usb_analysis_path_raw.clone().unwrap(),
                usb_media_path_raw: usb_track.usb_media_path.clone().unwrap(),
                bpm: usb_track.bpm,
                key: None,
                duration_ms: usb_track.duration_ms,
                first_beat_ms: None,
                cues: Some(vec![TrackCueInput {
                    position_ms: 3_500,
                    color_id: None,
                    name: None,
                    playback_start: false,
                    memory: false,
                }]),
                // As the frontend sends it: no hint, so the stick's file has to
                // be recognised as the track's transcode.
                local_track_id: None,
                title: Some(usb_track.title.clone()),
                artist: Some(usb_track.artist.clone()),
                album: usb_track.album.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb save");
    assert_eq!(
        saved.local_track.map(|t| t.id).as_deref(),
        Some(track_id.as_str())
    );
    assert_eq!(
        usb_editor_cues(&backend, &usb, &usb_track)[0].position_ms,
        3_500
    );
    let local_positions: Vec<i64> = local_db
        .prepare("SELECT position_ms FROM track_cues WHERE track_id = ?1")
        .unwrap()
        .query_map([&track_id], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(local_positions, vec![3_500 - i64::from(shift)]);
}

/// A track already on the stick in its own format (WAV) is exported again
/// after the stick's USB audio formats drop that format: the MP3 transcode is
/// added as a USB track of its own, with its own masterContentId, and the
/// WAV stays, in the playlist too (an additive export keeps what's there and
/// never deletes a track). The same playlist can hold the track both ways.
#[test]
fn re_export_as_a_transcode_keeps_the_tracks_old_file_on_the_stick() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, playlist_id) =
        export_one_track_with_cues_to(root.path(), Vec::new(), &[]);
    let usb_text = usb.to_string_lossy().to_string();
    // What the app playlist's FMT column shows for the stick.
    let export_file = || {
        let items = backend
            .get_playlist_tracks(GetPlaylistTracksRequest {
                playlist_id: playlist_id.clone(),
                usb_root: Some(usb_text.clone()),
                ..Default::default()
            })
            .data
            .expect("playlist tracks")
            .items;
        assert_eq!(items.len(), 1);
        items.into_iter().next().unwrap()
    };
    // Every format ticked: the WAV goes as itself.
    assert_eq!(export_file().export_file, None);

    let mut formats = backend
        .select_usb(SelectUsbRequest {
            path: usb_text.clone(),
            device_id: None,
        })
        .data
        .expect("select data")
        .data
        .audio_formats
        .expect("usb formats")
        .formats;
    for item in &mut formats {
        item.allowed = !["flac", "alac", "aiff", "wav"].contains(&item.format.as_str());
    }
    let set = backend.set_usb_audio_formats(SetUsbAudioFormatsRequest {
        usb_root: usb_text.clone(),
        formats,
    });
    assert!(set.ok, "set formats failed: {set:?}");
    let convert = export_file().export_file.expect("goes as an MP3");
    assert_eq!(convert.kind, "convert");
    assert_eq!(convert.badge, "MP3");
    assert!(
        convert
            .tooltip
            .starts_with("Converted to MP3 320 on export — source: WAV · "),
        "{}",
        convert.tooltip
    );
    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb_text.clone()),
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
    assert!(export.ok, "re-export failed: {export:?}");
    // The export made the MP3: it goes as that transcode now.
    let track = export_file();
    let transcode = track.export_file.expect("goes as its MP3");
    assert_eq!(transcode.kind, "transcode");
    assert_eq!(transcode.badge, "MP3");
    assert!(
        transcode.tooltip.starts_with("MP3 320 transcode · ")
            && transcode
                .tooltip
                .contains(", exported to this USB — source: WAV · "),
        "{}",
        transcode.tooltip
    );
    assert_eq!(track.transcodes.len(), 1);
    assert!(track.transcodes[0].exported);

    let mut on_stick: Vec<String> = Vec::new();
    collect_files(&usb.join("Contents"), &mut on_stick);
    on_stick.sort();
    assert_eq!(on_stick.len(), 2, "{on_stick:?}");
    assert!(on_stick.iter().any(|p| p.ends_with(".wav")), "{on_stick:?}");
    assert!(on_stick.iter().any(|p| p.ends_with(".mp3")), "{on_stick:?}");

    // PDB: both tracks, both in the playlist, the WAV first.
    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    let mut paths: Vec<&str> = parsed
        .tracks
        .iter()
        .map(|t| t.track_file_path.as_str())
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(paths[0].ends_with(".mp3") && paths[1].ends_with(".wav"));
    let entry_paths: Vec<&str> = parsed
        .playlist_entries
        .iter()
        .filter_map(|e| parsed.tracks.iter().find(|t| t.id == e.track_id))
        .map(|t| t.track_file_path.as_str())
        .collect();
    assert_eq!(entry_paths.len(), 2, "{entry_paths:?}");
    assert!(entry_paths[0].ends_with(".wav"), "{entry_paths:?}");
    assert!(entry_paths[1].ends_with(".mp3"), "{entry_paths:?}");
    let ids: Vec<Option<u32>> = parsed.tracks.iter().map(|t| t.master_content_id).collect();
    assert!(ids.iter().all(Option::is_some), "{ids:?}");
    assert_ne!(ids[0], ids[1], "two rows share a masterContentId: {ids:?}");

    // eDB: the same.
    let edb = open_usb_edb(&usb);
    let mut content: Vec<String> = edb
        .prepare("SELECT path FROM content")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    content.sort();
    assert_eq!(content.len(), 2, "{content:?}");
    let edb_ids: Vec<Option<i64>> = edb
        .prepare("SELECT masterContentId FROM content ORDER BY path")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_ne!(edb_ids[0], edb_ids[1], "eDB: {edb_ids:?}");
    let listed: Vec<String> = edb
        .prepare(
            "SELECT c.path FROM playlist_content pc
             JOIN content c ON c.content_id = pc.content_id
             ORDER BY pc.sequenceNo",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed[0].ends_with(".wav"), "{listed:?}");
    assert!(listed[1].ends_with(".mp3"), "{listed:?}");
}

fn collect_files(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.push(path.to_string_lossy().to_string());
        }
    }
}

/// A BPM/key edit saved straight onto the USB must land everywhere a player
/// or the app reads it: PDB t00 tempo + key (older CDJs), eDB `bpmx100` +
/// key, the ANLZ beat grid, and the local library track -- otherwise they
/// disagree until the next export.
#[test]
fn save_usb_track_analysis_edits_bpm_and_key_keep_pdb_edb_anlz_and_library_in_sync() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    // Camelot is display-only: the responses carry "1A", the device and the
    // library keep the classic "G#m".
    assert!(
        backend
            .set_frontend_setting(SetFrontendSettingRequest {
                key: "ui_key_notation_v1".to_string(),
                value: Some("camelot".to_string()),
            })
            .ok
    );
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    assert_ne!(usb_track.bpm, Some(137.25), "pick a BPM that differs");
    let before = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    assert!(
        !before.keys.values().any(|k| k.eq_ignore_ascii_case("G#m")),
        "pick a key the stick doesn't have yet, to cover the new key row"
    );

    let mut steps = Vec::<(usize, usize, String)>::new();
    let request = SaveUsbTrackAnalysisEditsRequest {
        usb_root: usb.to_string_lossy().to_string(),
        usb_analysis_path_raw: usb_track
            .usb_analysis_path_raw
            .clone()
            .expect("usb analysis path raw"),
        usb_media_path_raw: media_raw.clone(),
        bpm: Some(137.25),
        key: Some("G#m".to_string()),
        duration_ms: usb_track.duration_ms,
        first_beat_ms: None,
        cues: None,
        // No hint: the backend resolves the library track itself and says which.
        local_track_id: None,
        title: Some(usb_track.title.clone()),
        artist: Some(usb_track.artist.clone()),
        album: usb_track.album.clone(),
    };
    let saved = backend.save_usb_track_analysis_edits_with_progress(request, |c, t, m| {
        steps.push((c, t, m.to_string()))
    });
    assert!(saved.ok, "usb save failed: {saved:?}");
    let saved = saved.data.expect("usb save data");
    // The edited rows come back whole, as the track tables show them: the
    // stick's row read back from the stick, and the library track's.
    let stick_row = saved.track.as_ref().expect("saved stick row");
    assert_eq!(
        stick_row.usb_media_path.as_deref(),
        Some(media_raw.as_str())
    );
    assert_eq!(
        (
            stick_row.bpm,
            stick_row.key.as_deref(),
            stick_row.key_display.as_deref()
        ),
        (Some(137.25), Some("G#m"), Some("1A"))
    );
    let library_row = saved.local_track.as_ref().expect("saved library row");
    assert_eq!(library_row.id, track_id);
    assert_eq!(
        (
            library_row.bpm,
            library_row.key.as_deref(),
            library_row.key_display.as_deref()
        ),
        (Some(137.25), Some("G#m"), Some("1A"))
    );
    // Each write phase is reported, so the UI shows progress instead of hanging.
    assert_eq!(
        steps,
        [
            (0, 5, "USB: Checking track"),
            (1, 5, "USB: Writing analysis files"),
            (2, 5, "USB: Writing PDB"),
            (3, 5, "Updating library track"),
            (4, 5, "USB: Writing eDB"),
            (5, 5, "USB: Cue edits saved"),
        ]
        .map(|(c, t, m)| (c, t, m.to_string()))
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    let pdb_row = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == media_raw)
        .expect("pdb track row");
    let (edb_bpmx100, edb_key): (i64, String) = open_usb_edb(&usb)
        .query_row(
            r#"SELECT c.bpmx100, k.name FROM content c JOIN "key" k ON k.key_id = c.key_id
               WHERE c.path = ?1"#,
            [&media_raw],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("edb bpm/key");
    let anlz_tempo = read_beatgrid_tempo_from_anlz(&fs::read(only_exported_ext(&usb)).unwrap());
    let (local_bpm, local_key): (f64, String) =
        rusqlite::Connection::open(data_dir.join("backend.db"))
            .expect("open db")
            .query_row(
                "SELECT bpm, tonality FROM tracks WHERE id = ?1",
                [&track_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("local track");

    assert_eq!(pdb_row.tempo_x100, 13_725);
    assert_eq!(
        parsed.keys.get(&pdb_row.key_id).map(String::as_str),
        Some("G#m")
    );
    assert_eq!(edb_bpmx100, 13_725);
    assert_eq!(edb_key, "G#m");
    assert_eq!(anlz_tempo, Some(13_725));
    assert_eq!(local_bpm, 137.25);
    assert_eq!(local_key, "G#m");
}

/// A cue-only edit from a USB view (the deck's memory points) leaves the
/// stick's beat grid, tempo, key and PDB exactly as they were: the save sends
/// no BPM, key or first beat, so nothing rebuilds the grid or rewrites the
/// database. The response carries the cue list read back off the device, so a
/// caller can verify the write, and the device has the memory cue.
#[test]
fn steam_deck_memory_cue_only_save_preserves_device_grid_and_key() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, _playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![TrackCueInput {
            position_ms: 2_000,
            color_id: Some(2),
            name: Some("A".into()),
            playback_start: false,
            memory: false,
        }],
    );
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    let ext = only_exported_ext(&usb);
    let dat = ext.with_extension("DAT");
    let pdb_before = fs::read(pdb_path(&usb)).expect("read pdb");
    let dat_before = fs::read(&dat).expect("read dat");
    let ext_before = fs::read(&ext).expect("read ext");
    let edb_before: (i64, String) = open_usb_edb(&usb)
        .query_row(
            r#"SELECT c.bpmx100, k.name FROM content c JOIN "key" k ON k.key_id = c.key_id
               WHERE c.path = ?1"#,
            [&media_raw],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("edb bpm/key before");
    let local_db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let local_before: (f64, String) = local_db
        .query_row(
            "SELECT bpm, tonality FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("local track before");

    let saved = backend
        .save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: usb_track
                    .usb_analysis_path_raw
                    .clone()
                    .expect("usb analysis path raw"),
                usb_media_path_raw: media_raw.clone(),
                bpm: None,
                key: None,
                duration_ms: usb_track.duration_ms,
                first_beat_ms: None,
                cues: Some(vec![TrackCueInput {
                    position_ms: 12_000,
                    color_id: None,
                    name: None,
                    playback_start: false,
                    memory: true,
                }]),
                local_track_id: usb_track.local_track_id.clone(),
                title: Some(usb_track.title.clone()),
                artist: Some(usb_track.artist.clone()),
                album: usb_track.album.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb save");

    // The save reports no lost cue: what was sent is on the device.
    assert_eq!(saved.cue_warning, None, "{saved:?}");
    assert_eq!(saved.cues.len(), 1);
    assert!(saved.cues[0].memory);
    assert_eq!(saved.cues[0].position_ms, 12_000);

    // The device has it, as a memory point (no hot-cue pad).
    let device_cues = read_cues_from_anlz(&fs::read(&ext).expect("read ext after"));
    assert_eq!(device_cues.len(), 1);
    assert_eq!(device_cues[0].hot_cue, 0);
    assert_eq!(device_cues[0].position_ms, 12_000);

    // Both beat-grid chunks are byte for byte what they were.
    let dat_after = fs::read(&dat).expect("read dat after");
    let ext_after = fs::read(&ext).expect("read ext after");
    assert_eq!(
        anlz_chunk_payload(&dat_after, b"PQTZ"),
        anlz_chunk_payload(&dat_before, b"PQTZ")
    );
    assert_eq!(
        anlz_chunk_payload(&ext_after, b"PQT2"),
        anlz_chunk_payload(&ext_before, b"PQT2")
    );
    assert_eq!(
        read_beatgrid_tempo_from_anlz(&ext_after),
        read_beatgrid_tempo_from_anlz(&ext_before)
    );

    // The PDB is untouched, and the tempo / key of the eDB and the library
    // are as they were.
    assert_eq!(
        fs::read(pdb_path(&usb)).expect("read pdb after"),
        pdb_before
    );
    let edb_after: (i64, String) = open_usb_edb(&usb)
        .query_row(
            r#"SELECT c.bpmx100, k.name FROM content c JOIN "key" k ON k.key_id = c.key_id
               WHERE c.path = ?1"#,
            [&media_raw],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("edb bpm/key after");
    assert_eq!(edb_after, edb_before);
    let local_after: (f64, String) = local_db
        .query_row(
            "SELECT bpm, tonality FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("local track after");
    assert_eq!(local_after, local_before);
}

/// A genre / rating / colour / release date edit made from a USB view reaches the PDB,
/// the eDB and the library track, and nothing else: the analysis bundle and
/// the library's BPM / key / first beat are left exactly as they were. A
/// year alone completes to a full date on the stick; a full date is kept as
/// it is, through a rescan and a re-export.
#[test]
fn save_usb_track_metadata_edits_writes_only_genre_rating_colour_and_release_date() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    let analysis_raw = usb_track
        .usb_analysis_path_raw
        .clone()
        .expect("usb analysis path raw");
    let ext_before = fs::read(only_exported_ext(&usb)).expect("read ext");
    let library_analysis = |conn: &rusqlite::Connection| {
        conn.query_row(
            "SELECT bpm, bpm_analyzer, tonality, tonality_source, first_beat_ms, first_beat_ms_source
               FROM tracks WHERE id = ?1",
            [&track_id],
            |r| {
                Ok((
                    r.get::<_, Option<f64>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .expect("library analysis fields")
    };
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let analysis_before = library_analysis(&db);

    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw.clone(),
            usb_media_path_raw: Some(media_raw.clone()),
        })
        .data
        .expect("usb detail");
    assert_eq!(
        (detail.genre.as_deref(), detail.rating, detail.color_id),
        (None, 0, 0)
    );

    let edit_track = UsbMetadataEditTrack {
        usb_media_path_raw: media_raw.clone(),
        local_track_id: None,
        title: Some(usb_track.title.clone()),
        artist: Some(usb_track.artist.clone()),
        album: usb_track.album.clone(),
    };
    let saved = backend.save_usb_track_metadata_edits_with_progress(
        SaveUsbTrackMetadataEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            tracks: vec![edit_track.clone()],
            genre: Some("  Glitch Polka ".to_string()),
            rating: Some(4),
            color_id: Some(5),
            release_date: Some("2016".to_string()),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "usb metadata save failed: {saved:?}");
    let saved = saved.data.expect("usb metadata save data");
    assert_eq!(
        saved.items[0].local_track_id.as_deref(),
        Some(track_id.as_str())
    );
    assert_eq!(
        (saved.items[0].year, saved.items[0].release_date.as_deref()),
        (Some(2016), Some("2016-01-01"))
    );
    // The edited rows come back whole: the stick's and the library track's.
    assert_eq!(
        saved
            .tracks
            .iter()
            .map(|t| (t.usb_media_path.as_deref(), t.year, t.rating, t.color_id))
            .collect::<Vec<_>>(),
        [(Some(media_raw.as_str()), Some(2016), 4, 5)]
    );
    assert_eq!(
        saved
            .local_tracks
            .iter()
            .map(|t| (t.id.as_str(), t.year, t.rating, t.color_id))
            .collect::<Vec<_>>(),
        [(track_id.as_str(), Some(2016), 4, 5)]
    );

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    let pdb_row = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == media_raw)
        .expect("pdb track row");
    assert_eq!(
        parsed.genres.get(&pdb_row.genre_id).map(String::as_str),
        Some("Glitch Polka")
    );
    assert_eq!((pdb_row.rating, pdb_row.color_id), (4, 5));
    let pdb_year_date = || {
        let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
        let row = parsed
            .tracks
            .iter()
            .find(|t| t.track_file_path == media_raw)
            .expect("pdb track row");
        (row.release_year, row.release_date.clone())
    };
    let edb_year_date = || -> (i64, Option<String>) {
        open_usb_edb(&usb)
            .query_row(
                "SELECT releaseYear, releaseDate FROM content WHERE path = ?1",
                [&media_raw],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("edb year/date")
    };
    // The export dated the track from the file (this year), which contradicts
    // the edited year.
    assert_eq!(
        pdb_year_date(),
        (Some(2016), Some("2016-01-01".to_string()))
    );
    assert_eq!(edb_year_date(), (2016, Some("2016-01-01".to_string())));
    let library_date = || -> (Option<u32>, Option<String>, Option<String>) {
        db.query_row(
            "SELECT release_year, release_date, release_date_source FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("library release date")
    };
    // The library keeps the year as entered; export completes it.
    assert_eq!(
        library_date(),
        (
            Some(2016),
            Some("2016".to_string()),
            Some("user".to_string())
        )
    );
    let edb_genre_rating_colour = || -> (Option<String>, i64, i64) {
        open_usb_edb(&usb)
            .query_row(
                "SELECT g.name, c.rating, c.color_id FROM content c LEFT JOIN genre g ON g.genre_id = c.genre_id
                  WHERE c.path = ?1",
                [&media_raw],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("edb genre/rating/colour")
    };
    assert_eq!(
        edb_genre_rating_colour(),
        (Some("Glitch Polka".to_string()), 4, 5)
    );
    type LibraryTags = (Option<String>, Option<String>, Option<i64>, Option<i64>);
    let library_genre_rating_colour = || -> LibraryTags {
        db.query_row(
            "SELECT genre, genre_source, rating, color_id FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("library genre/rating/colour")
    };
    assert_eq!(
        library_genre_rating_colour(),
        (
            Some("Glitch Polka".to_string()),
            Some("user".to_string()),
            Some(4),
            Some(5)
        )
    );
    assert_eq!(fs::read(only_exported_ext(&usb)).unwrap(), ext_before);
    assert_eq!(library_analysis(&db), analysis_before);

    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw,
            usb_media_path_raw: Some(media_raw.clone()),
        })
        .data
        .expect("usb detail after save");
    assert_eq!(
        (
            detail.genre.as_deref(),
            detail.rating,
            detail.color_id,
            detail.release_date.as_deref()
        ),
        (Some("Glitch Polka"), 4, 5, Some("2016-01-01"))
    );
    assert!(detail.genre_options.iter().any(|g| g == "Glitch Polka"));

    // A full date is written as it is, and leaves the genre and rating alone.
    let saved = backend.save_usb_track_metadata_edits_with_progress(
        SaveUsbTrackMetadataEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            tracks: vec![edit_track],
            release_date: Some("2016-5-3".to_string()),
            ..Default::default()
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "usb release date save failed: {saved:?}");
    let full_date = (Some(2016), Some("2016-05-03".to_string()));
    assert_eq!(pdb_year_date(), full_date);
    assert_eq!(edb_year_date(), (2016, Some("2016-05-03".to_string())));
    let user_date = (
        Some(2016),
        Some("2016-05-03".to_string()),
        Some("user".to_string()),
    );
    assert_eq!(library_date(), user_date);
    assert_eq!(
        edb_genre_rating_colour(),
        (Some("Glitch Polka".to_string()), 4, 5)
    );

    // A rescan of the changed file keeps the edited genre and release date
    // over its (empty) tags.
    let source = root.path().join("source");
    fs::File::options()
        .write(true)
        .open(source.join("usb_cue_edit.wav"))
        .and_then(|f| {
            f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(120))
        })
        .expect("touch source file");
    backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    assert_eq!(
        library_genre_rating_colour(),
        (
            Some("Glitch Polka".to_string()),
            Some("user".to_string()),
            Some(4),
            Some(5)
        )
    );
    assert_eq!(library_date(), user_date);

    // A re-export keeps the genre and release date in both databases.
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
    assert!(export.ok, "re-export failed: {export:?}");
    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    let pdb_row = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == media_raw)
        .expect("pdb track row");
    assert_eq!(
        parsed.genres.get(&pdb_row.genre_id).map(String::as_str),
        Some("Glitch Polka")
    );
    assert_eq!((pdb_row.rating, pdb_row.color_id), (4, 5));
    assert_eq!(
        edb_genre_rating_colour(),
        (Some("Glitch Polka".to_string()), 4, 5)
    );
    assert_eq!(pdb_year_date(), full_date);
    assert_eq!(edb_year_date(), (2016, Some("2016-05-03".to_string())));
}

/// The library save changes only the genre, rating and release date; clearing
/// the genre and the date keeps them cleared. The editor gets the date export
/// writes: a year alone completes from the file timestamp (this year here,
/// so 1 January).
#[test]
fn save_track_metadata_edits_leaves_analysis_alone() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, _usb, track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let analysis = || -> (Option<f64>, Option<String>, Option<String>, Option<i64>) {
        db.query_row(
            "SELECT bpm, bpm_analyzer, tonality_source, first_beat_ms FROM tracks WHERE id = ?1",
            [&track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("analysis fields")
    };
    let before = analysis();

    let saved = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![track_id.clone()],
        genre: Some("Doom Swing".to_string()),
        rating: Some(2),
        color_id: Some(3),
        release_date: Some("1994".to_string()),
    });
    assert!(saved.ok, "metadata save failed: {saved:?}");
    let saved = saved.data.expect("metadata save data");
    assert_eq!(saved.status_text, "Saved track details for 1 track");
    // The saved track's whole row, for the track tables.
    assert_eq!(
        saved
            .tracks
            .iter()
            .map(|t| (t.id.as_str(), t.year))
            .collect::<Vec<_>>(),
        [(track_id.as_str(), Some(1994))]
    );
    let saved = &saved.items[0];
    assert_eq!(
        (
            saved.genre.as_deref(),
            saved.rating,
            saved.color_id,
            saved.year,
            saved.release_date.as_deref()
        ),
        (Some("Doom Swing"), 2, 3, Some(1994), Some("1994-01-01"))
    );
    assert_eq!(analysis(), before);

    let detail = backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("detail");
    assert_eq!(
        (
            detail.genre.as_deref(),
            detail.rating,
            detail.color_id,
            detail.release_date.as_deref()
        ),
        (Some("Doom Swing"), 2, 3, Some("1994-01-01"))
    );
    assert!(detail.genre_options.iter().any(|g| g == "Doom Swing"));

    let full = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![track_id.clone()],
        release_date: Some("1994-03-07".to_string()),
        ..Default::default()
    });
    let full = full.data.expect("full date").items.remove(0);
    assert_eq!(
        (full.year, full.release_date.as_deref()),
        (Some(1994), Some("1994-03-07"))
    );

    let cleared = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![track_id.clone()],
        genre: Some(" ".to_string()),
        rating: None,
        color_id: Some(0),
        release_date: Some(String::new()),
    });
    let cleared = cleared.data.expect("cleared").items.remove(0);
    assert_eq!(
        (
            cleared.genre,
            cleared.rating,
            cleared.color_id,
            cleared.year
        ),
        (None, 2, 0, None)
    );
    // Export still dates it, from the file timestamp alone.
    assert!(
        cleared
            .release_date
            .is_some_and(|d| d.len() == 10 && !d.starts_with("1994"))
    );

    let too_high = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![track_id.clone()],
        rating: Some(6),
        ..Default::default()
    });
    assert!(!too_high.ok, "rating 6 must be rejected");
    let no_such_colour = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
        track_ids: vec![track_id.clone()],
        color_id: Some(9),
        ..Default::default()
    });
    assert!(!no_such_colour.ok, "colour 9 must be rejected");

    for bad in ["999", "1994-02-30"] {
        let rejected = backend.save_track_metadata_edits(SaveTrackMetadataEditsRequest {
            track_ids: vec![track_id.clone()],
            release_date: Some(bad.to_string()),
            ..Default::default()
        });
        assert!(!rejected.ok, "release date {bad} must be rejected");
    }
}

/// Turn the app-exported bundle on `usb` into one shaped like a rekordbox
/// export the app's cue model can't represent: more than 8 memory-only cues
/// (some named and coloured), one sharing a hot cue's position, and a lone
/// hot cue on pad C. The eDB gets matching `cue` rows.
fn add_rekordbox_style_cues(usb: &Path, media_raw: &str) {
    let memory = |position_ms: u32, color_id: u8, comment: &str| AnlzCue {
        position_ms,
        hot_cue: 0,
        color_id,
        comment: comment.to_string(),
        ..Default::default()
    };
    let mut cues: Vec<AnlzCue> = (0..10u32)
        .map(|i| match i % 3 {
            0 => memory(1_000 + i * 1_000, 0, ""),
            1 => memory(1_000 + i * 1_000, 3, &format!("Section {i}")),
            _ => memory(1_000 + i * 1_000, 0, &format!("Note {i}")),
        })
        .collect();
    cues.push(memory(12_500, 0, ""));
    cues.push(AnlzCue {
        position_ms: 12_500,
        hot_cue: 3,
        color_id: 5,
        comment: "Drop".to_string(),
        ..Default::default()
    });
    let edits = AnlzAnalysisEdits {
        bpm: None,
        duration_ms: None,
        first_beat_ms: None,
        cues: Some(&cues),
    };
    let ext = only_exported_ext(usb);
    for path in [ext.with_extension("DAT"), ext] {
        let bytes = fs::read(&path).expect("read bundle");
        fs::write(&path, apply_analysis_edits_to_anlz(&bytes, &edits)).expect("write bundle");
    }

    let edb = open_usb_edb(usb);
    let content_id: i64 = edb
        .query_row(
            "SELECT content_id FROM content WHERE path = ?1",
            [media_raw],
            |r| r.get(0),
        )
        .expect("content row");
    edb.execute("DELETE FROM cue WHERE content_id = ?1", [content_id])
        .expect("clear cue rows");
    for (i, cue) in cues.iter().enumerate() {
        let (kind, color) = if cue.hot_cue == 0 {
            (
                0,
                if cue.color_id == 0 {
                    -1
                } else {
                    i64::from(cue.color_id)
                },
            )
        } else {
            (3, i64::from(cue.color_id))
        };
        edb.execute(
            "INSERT INTO cue (cue_id, content_id, kind, colorTableIndex, cueComment, inUsec, outUsec)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, -1)",
            rusqlite::params![
                9_000 + i as i64,
                content_id,
                kind,
                color,
                cue.comment,
                i64::from(cue.position_ms) * 1000
            ],
        )
        .expect("insert cue row");
    }
}

/// Every `PCOB`/`PCO2` chunk of an ANLZ file, raw and in file order.
/// The ANLZ sections tagged one of `tags`, whole, in file order.
fn anlz_chunks(bytes: &[u8], tags: &[&[u8; 4]]) -> Vec<Vec<u8>> {
    let be32 = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    let mut pos = be32(4);
    while pos + 12 <= bytes.len() {
        let len = be32(pos + 8);
        if tags.iter().any(|tag| &bytes[pos..pos + 4] == *tag) {
            out.push(bytes[pos..pos + len].to_vec());
        }
        pos += len.max(12);
    }
    out
}

fn cue_chunks(bytes: &[u8]) -> Vec<Vec<u8>> {
    anlz_chunks(bytes, &[b"PCOB", b"PCO2"])
}

fn grid_chunks(bytes: &[u8]) -> Vec<Vec<u8>> {
    anlz_chunks(bytes, &[b"PQTZ", b"PQT2"])
}

fn edb_cue_rows(usb: &Path, media_raw: &str) -> Vec<Vec<rusqlite::types::Value>> {
    let edb = open_usb_edb(usb);
    let mut stmt = edb
        .prepare(
            "SELECT cue.* FROM cue JOIN content ON content.content_id = cue.content_id
             WHERE content.path = ?1 ORDER BY cue.cue_id",
        )
        .expect("prepare");
    let columns = stmt.column_count();
    stmt.query_map([media_raw], |r| {
        (0..columns)
            .map(|i| r.get(i))
            .collect::<Result<Vec<_>, _>>()
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

/// A save that changes only BPM, key or first beat must not touch the cues on
/// the stick: rekordbox memory cues the app can't represent stay exactly as
/// rekordbox wrote them, in both analysis files and the eDB.
#[test]
fn usb_save_without_cue_edit_leaves_device_cues_untouched() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    add_rekordbox_style_cues(&usb, &media_raw);

    let ext = only_exported_ext(&usb);
    let dat = ext.with_extension("DAT");
    let dat_before = cue_chunks(&fs::read(&dat).unwrap());
    let ext_before = cue_chunks(&fs::read(&ext).unwrap());
    let rows_before = edb_cue_rows(&usb, &media_raw);
    assert!(!dat_before.is_empty() && !ext_before.is_empty());
    assert_eq!(rows_before.len(), 12);
    assert_eq!(
        read_cues_from_anlz(&fs::read(&ext).unwrap())
            .iter()
            .filter(|c| c.hot_cue == 0)
            .count(),
        11,
        "the stick starts with 11 memory-only entries"
    );
    assert_ne!(usb_track.bpm, Some(131.5), "pick a BPM that differs");

    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: usb_track
                .usb_analysis_path_raw
                .clone()
                .expect("usb analysis path raw"),
            usb_media_path_raw: media_raw.clone(),
            bpm: Some(131.5),
            key: Some("Am".to_string()),
            duration_ms: usb_track.duration_ms,
            first_beat_ms: Some(300),
            cues: None,
            local_track_id: None,
            title: Some(usb_track.title.clone()),
            artist: Some(usb_track.artist.clone()),
            album: usb_track.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "usb save failed: {saved:?}");

    let ext_bytes = fs::read(&ext).unwrap();
    let dat_bytes = fs::read(&dat).unwrap();
    // The grid did change...
    assert_eq!(read_beatgrid_tempo_from_anlz(&ext_bytes), Some(13_150));
    assert_eq!(read_beatgrid_tempo_from_anlz(&dat_bytes), Some(13_150));
    assert_eq!(read_first_beat_from_anlz(&ext_bytes), Some(300));
    // ...and the cues did not.
    assert_eq!(cue_chunks(&dat_bytes), dat_before);
    assert_eq!(cue_chunks(&ext_bytes), ext_before);
    assert_eq!(edb_cue_rows(&usb, &media_raw), rows_before);
}

/// A cue-only save (no BPM, first beat or key) must not touch the stick's
/// beat grid, tempo or key: a rekordbox grid stays byte for byte in both
/// analysis files, the PDB is not rewritten, and the eDB keeps its tempo and key.
#[test]
fn usb_cue_only_save_leaves_device_grid_tempo_and_key_untouched() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");

    let ext = only_exported_ext(&usb);
    let dat = ext.with_extension("DAT");
    let grids_before = [
        grid_chunks(&fs::read(&dat).unwrap()),
        grid_chunks(&fs::read(&ext).unwrap()),
    ];
    assert!(
        grids_before.iter().all(|g| !g.is_empty()),
        "the stick has a beat grid"
    );
    let pdb_before = fs::read(pdb_path(&usb)).unwrap();
    let tempo_and_key = || -> (Option<i64>, Option<i64>) {
        open_usb_edb(&usb)
            .query_row(
                "SELECT bpmx100, key_id FROM content WHERE path = ?1",
                [&media_raw],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("content row")
    };
    let edb_before = tempo_and_key();

    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: usb_track
                .usb_analysis_path_raw
                .clone()
                .expect("usb analysis path raw"),
            usb_media_path_raw: media_raw.clone(),
            bpm: None,
            key: None,
            duration_ms: usb_track.duration_ms,
            first_beat_ms: None,
            cues: Some(vec![TrackCueInput {
                position_ms: 6_000,
                color_id: None,
                name: Some("Drop".into()),
                playback_start: false,
                memory: true,
            }]),
            local_track_id: usb_track.local_track_id.clone(),
            title: Some(usb_track.title.clone()),
            artist: Some(usb_track.artist.clone()),
            album: usb_track.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "usb save failed: {saved:?}");

    let ext_bytes = fs::read(&ext).unwrap();
    // The cue landed...
    assert_eq!(
        read_cues_from_anlz(&ext_bytes)
            .iter()
            .map(|c| c.position_ms)
            .collect::<Vec<_>>(),
        vec![6_000]
    );
    // ...and the grid, tempo and key did not move.
    assert_eq!(
        [
            grid_chunks(&fs::read(&dat).unwrap()),
            grid_chunks(&ext_bytes)
        ],
        grids_before
    );
    assert_eq!(
        fs::read(pdb_path(&usb)).unwrap(),
        pdb_before,
        "PDB not rewritten"
    );
    assert_eq!(tempo_and_key(), edb_before);
}

/// Each cue as (position, 'S' start / 'H' hot / 'M' memory, colour, name).
fn cue_summary(cues: &[backend::models::TrackCue]) -> Vec<(u32, char, Option<u8>, Option<String>)> {
    cues.iter()
        .map(|c| {
            let kind = if c.playback_start {
                'S'
            } else if c.memory {
                'M'
            } else {
                'H'
            };
            (c.position_ms, kind, c.color_id, c.name.clone())
        })
        .collect()
}

/// The memory-only entries of an ANLZ file (no hot entry at their position),
/// as (position, colour id, comment).
fn lone_memory_points(bytes: &[u8]) -> Vec<(u32, u8, String)> {
    let cues = read_cues_from_anlz(bytes);
    let hot: std::collections::HashSet<u32> = cues
        .iter()
        .filter(|c| c.hot_cue != 0)
        .map(|c| c.position_ms)
        .collect();
    let mut out: Vec<_> = cues
        .iter()
        .filter(|c| c.hot_cue == 0 && !hot.contains(&c.position_ms))
        .map(|c| (c.position_ms, c.color_id, c.comment.clone()))
        .collect();
    out.sort();
    out
}

/// rekordbox memory cues on a stick come back from it as memory cues, with
/// their names and colours, not as hot cues.
#[test]
fn usb_track_detail_reads_rekordbox_memory_cues_as_memory_cues() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    add_rekordbox_style_cues(&usb, &media_raw);

    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: usb_track.usb_analysis_path_raw.clone().expect("raw"),
            usb_media_path_raw: None,
        })
        .data
        .expect("usb detail");
    let some = |s: &str| Some(s.to_string());
    assert_eq!(
        cue_summary(&detail.cues),
        vec![
            // The leading unnamed, uncoloured memory point is the start cue.
            (1_000, 'S', None, None),
            (2_000, 'M', Some(3), some("Section 1")),
            // Blank colours fill in with the first free ones, so the editor
            // never shows two cues of a colour; 3 is already taken twice.
            (3_000, 'M', Some(1), some("Note 2")),
            (4_000, 'M', Some(2), None),
            (5_000, 'M', Some(3), some("Section 4")),
            (6_000, 'M', Some(4), some("Note 5")),
            (7_000, 'M', Some(6), None),
            (8_000, 'M', Some(3), some("Section 7")),
            (9_000, 'M', Some(7), some("Note 8")),
            (10_000, 'M', Some(8), None),
            // The memory point on the hot cue is the hot cue's own.
            (12_500, 'H', Some(5), some("Drop")),
        ]
    );
}

/// Editing memory cues from a USB row: the stick, the eDB and the library all
/// get them, and a re-export to a fresh stick carries them over.
#[test]
fn usb_memory_cue_edits_reach_the_stick_the_library_and_a_re_export() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    let analysis_raw = usb_track.usb_analysis_path_raw.clone().expect("raw");
    add_rekordbox_style_cues(&usb, &media_raw);

    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw.clone(),
            usb_media_path_raw: None,
        })
        .data
        .expect("usb detail");
    // Rename 2 s, recolour 3 s, delete 4 s, add 14 s (the track is 16 s);
    // keep the rest.
    let mut cues: Vec<TrackCueInput> = detail
        .cues
        .iter()
        .filter(|c| c.position_ms != 4_000)
        .map(|c| TrackCueInput {
            position_ms: c.position_ms,
            color_id: match c.position_ms {
                3_000 => Some(6),
                _ => c.color_id,
            },
            name: match c.position_ms {
                2_000 => Some("Intro".to_string()),
                _ => c.name.clone(),
            },
            playback_start: c.playback_start,
            memory: c.memory,
        })
        .collect();
    cues.push(TrackCueInput {
        position_ms: 14_000,
        color_id: None,
        name: Some("Outro".to_string()),
        playback_start: false,
        memory: true,
    });
    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw,
            usb_media_path_raw: media_raw.clone(),
            bpm: None,
            key: None,
            duration_ms: usb_track.duration_ms,
            first_beat_ms: None,
            cues: Some(cues),
            local_track_id: None,
            title: Some(usb_track.title.clone()),
            artist: Some(usb_track.artist.clone()),
            album: usb_track.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "usb save failed: {saved:?}");
    let saved = saved.data.expect("save data");
    assert_eq!(
        saved.local_track.map(|t| t.id).as_deref(),
        Some(track_id.as_str())
    );

    let s = |v: &str| v.to_string();
    let expected_memory = vec![
        (1_000, 0, s("")), // the start cue
        (2_000, 3, s("Intro")),
        // The blank memory cues take the colours nothing else uses, 1 and 2
        // included; with all eight taken the rest repeat the default.
        (3_000, 6, s("Note 2")),
        (5_000, 3, s("Section 4")),
        (6_000, 4, s("Note 5")),
        (7_000, 6, s("")),
        (8_000, 3, s("Section 7")),
        (9_000, 7, s("Note 8")),
        (10_000, 8, s("")),
        (14_000, 1, s("Outro")),
    ];
    // Both analysis files on the stick: lone memory points with their colour
    // and name (the .DAT's PCOB has neither, only positions).
    let ext = only_exported_ext(&usb);
    assert_eq!(
        lone_memory_points(&fs::read(&ext).unwrap()),
        expected_memory
    );
    assert_eq!(
        lone_memory_points(&fs::read(ext.with_extension("DAT")).unwrap())
            .into_iter()
            .map(|(p, _, _)| p)
            .collect::<Vec<_>>(),
        expected_memory
            .iter()
            .map(|(p, _, _)| *p)
            .collect::<Vec<_>>()
    );

    // eDB: one kind-0 row per memory cue with its colour (or -1) and name,
    // plus the start cue's and the hot cue's memory point, and its pad.
    let edb_rows: Vec<(i64, i64, i64, String)> = open_usb_edb(&usb)
        .prepare(
            "SELECT cue.inUsec / 1000, cue.kind, cue.colorTableIndex, cue.cueComment
             FROM cue JOIN content ON content.content_id = cue.content_id
             WHERE content.path = ?1 ORDER BY cue.inUsec, cue.kind",
        )
        .unwrap()
        .query_map([&media_raw], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut expected_rows: Vec<(i64, i64, i64, String)> = expected_memory
        .iter()
        .map(|(p, c, n)| {
            (
                i64::from(*p),
                0,
                if *c == 0 { -1 } else { i64::from(*c) },
                n.clone(),
            )
        })
        .collect();
    expected_rows.push((12_500, 0, -1, s("Drop")));
    expected_rows.push((12_500, 1, 5, s("Drop")));
    expected_rows.sort();
    assert_eq!(edb_rows, expected_rows);

    // The library has the same cues.
    // (position, is_playback_start, is_memory, color_id, name)
    type LocalCue = (i64, bool, bool, Option<i64>, Option<String>);
    let local: Vec<LocalCue> = rusqlite::Connection::open(data_dir.join("backend.db"))
        .unwrap()
        .prepare(
            "SELECT position_ms, is_playback_start, is_memory, color_id, name
                 FROM track_cues WHERE track_id = ?1 ORDER BY position_ms",
        )
        .unwrap()
        .query_map([&track_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(local.len(), 11);
    assert_eq!(local[0], (1_000, true, false, None, None));
    assert_eq!(local[1], (2_000, false, true, Some(3), Some(s("Intro"))));
    assert_eq!(local[9], (12_500, false, false, Some(5), Some(s("Drop"))));
    // Blank memory cues are stored coloured too, here the last free colour.
    assert_eq!(local[10], (14_000, false, true, Some(1), Some(s("Outro"))));

    // A re-export to a fresh stick carries them over.
    let usb2 = root.path().join("usb2");
    fs::create_dir_all(&usb2).expect("create usb2");
    backend.initialize_usb(InitializeUsbRequest {
        usb_root: usb2.to_string_lossy().to_string(),
    });
    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb2.to_string_lossy().to_string()),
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
    assert!(export.ok, "re-export failed: {export:?}");
    assert_eq!(
        lone_memory_points(&fs::read(only_exported_ext(&usb2)).unwrap()),
        expected_memory
    );
}

/// Saves run as background jobs, so two can overlap. Each read-modify-writes
/// the same staged `export.pdb`; without serialization one edit would be lost.
#[test]
fn concurrent_usb_saves_both_land_in_export_pdb() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let media_raw = usb_track.usb_media_path.clone().expect("usb media path");
    let request = |bpm: Option<f64>, key: Option<&str>| SaveUsbTrackAnalysisEditsRequest {
        usb_root: usb.to_string_lossy().to_string(),
        usb_analysis_path_raw: usb_track
            .usb_analysis_path_raw
            .clone()
            .expect("usb analysis path raw"),
        usb_media_path_raw: media_raw.clone(),
        bpm,
        key: key.map(str::to_string),
        duration_ms: usb_track.duration_ms,
        first_beat_ms: None,
        cues: None,
        local_track_id: None,
        title: None,
        artist: None,
        album: None,
    };

    let bpm_save = {
        let backend = backend.clone();
        let req = request(Some(133.33), None);
        std::thread::spawn(move || {
            backend.save_usb_track_analysis_edits_with_progress(req, |_, _, _| {})
        })
    };
    let key_save = {
        let backend = backend.clone();
        let req = request(None, Some("D#m"));
        std::thread::spawn(move || {
            backend.save_usb_track_analysis_edits_with_progress(req, |_, _, _| {})
        })
    };
    for handle in [bpm_save, key_save] {
        let res = handle.join().expect("save thread");
        assert!(res.ok, "usb save failed: {res:?}");
    }

    let parsed = parse_pdb(&pdb_path(&usb)).expect("parse pdb");
    let row = parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == media_raw)
        .expect("pdb track row");
    assert_eq!(row.tempo_x100, 13_333);
    assert_eq!(
        parsed.keys.get(&row.key_id).map(String::as_str),
        Some("D#m")
    );
}

#[test]
fn save_usb_track_analysis_edits_blocks_when_usb_not_connected() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![TrackCueInput {
            position_ms: 2_000,
            color_id: None,
            name: None,
            playback_start: false,
            memory: false,
        }],
    );
    let usb_track = first_usb_playlist_track(&backend, &usb);

    let blocked = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: root
                .path()
                .join("no-such-usb")
                .to_string_lossy()
                .to_string(),
            usb_analysis_path_raw: usb_track.usb_analysis_path_raw.clone().unwrap(),
            usb_media_path_raw: usb_track.usb_media_path.clone().unwrap(),
            bpm: usb_track.bpm,
            key: None,
            duration_ms: usb_track.duration_ms,
            first_beat_ms: None,
            cues: Some(vec![TrackCueInput {
                position_ms: 1_000,
                color_id: None,
                name: None,
                playback_start: false,
                memory: false,
            }]),
            local_track_id: usb_track.local_track_id.clone(),
            title: None,
            artist: None,
            album: None,
        },
        |_, _, _| {},
    );
    assert!(
        !blocked.ok,
        "save must be blocked when the USB is not connected"
    );
}

#[test]
fn usb_save_of_a_track_missing_from_a_database_saves_where_it_is() {
    // A track in only one of the two databases is saved there; the other
    // database is left alone for the parity repair. A track in neither is
    // refused, the error says where the fix is, and nothing changes.
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![TrackCueInput {
            position_ms: 2_000,
            color_id: None,
            name: None,
            playback_start: false,
            memory: false,
        }],
    );
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let blank_usb = root.path().join("blank_usb");
    fs::create_dir_all(&blank_usb).expect("create blank usb dir");
    backend.initialize_usb(InitializeUsbRequest {
        usb_root: blank_usb.to_string_lossy().to_string(),
    });
    let save = |position_ms: u32| {
        backend.save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: usb_track.usb_analysis_path_raw.clone().unwrap(),
                usb_media_path_raw: usb_track.usb_media_path.clone().unwrap(),
                bpm: usb_track.bpm,
                key: usb_track.key.clone(),
                duration_ms: usb_track.duration_ms,
                first_beat_ms: None,
                cues: Some(vec![TrackCueInput {
                    position_ms,
                    color_id: None,
                    name: None,
                    playback_start: false,
                    memory: false,
                }]),
                local_track_id: usb_track.local_track_id.clone(),
                title: None,
                artist: None,
                album: None,
            },
            |_, _, _| {},
        )
    };
    let ext = only_exported_ext(&usb);
    let assert_saved_without = |which: &str, position_ms: u32, missing: &Path, blank: &Path| {
        let ext_before = fs::read(&ext).expect("read ext");
        let saved = save(position_ms);
        assert!(saved.ok, "{which}: save must go through: {:?}", saved.error);
        assert_ne!(fs::read(&ext).unwrap(), ext_before, "{which}: ANLZ written");
        assert_eq!(
            fs::read(missing).unwrap(),
            fs::read(blank).unwrap(),
            "{which}: the database without the track is untouched"
        );
    };

    let exported_pdb = fs::read(pdb_path(&usb)).expect("read PDB");
    fs::copy(pdb_path(&blank_usb), pdb_path(&usb)).expect("empty the PDB");
    assert_saved_without(
        "not in the PDB",
        1_000,
        &pdb_path(&usb),
        &pdb_path(&blank_usb),
    );

    fs::write(pdb_path(&usb), &exported_pdb).expect("restore the PDB");
    fs::copy(common::edb_path(&blank_usb), common::edb_path(&usb)).expect("empty the eDB");
    assert_saved_without(
        "not in the eDB",
        3_000,
        &common::edb_path(&usb),
        &common::edb_path(&blank_usb),
    );

    fs::copy(pdb_path(&blank_usb), pdb_path(&usb)).expect("empty the PDB too");
    let ext_before = fs::read(&ext).expect("read ext");
    let blocked = save(5_000);
    assert!(!blocked.ok, "in neither database: save must be blocked");
    let message = blocked.error.expect("error").message;
    assert!(
        message.contains("isn't in the USB's player database") && message.contains("Repair USB"),
        "{message}"
    );
    assert_eq!(fs::read(&ext).unwrap(), ext_before, "ANLZ untouched");
}

#[test]
fn save_usb_track_analysis_edits_empty_list_clears_device_and_local() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, _playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: None,
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(3),
                name: None,
                playback_start: false,
                memory: false,
            },
        ],
    );
    let usb_track = first_usb_playlist_track(&backend, &usb);

    let saved = backend
        .save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: usb_track.usb_analysis_path_raw.clone().unwrap(),
                usb_media_path_raw: usb_track.usb_media_path.clone().unwrap(),
                bpm: usb_track.bpm,
                key: None,
                duration_ms: usb_track.duration_ms,
                first_beat_ms: None,
                cues: Some(vec![]),
                local_track_id: usb_track.local_track_id.clone(),
                title: Some(usb_track.title.clone()),
                artist: Some(usb_track.artist.clone()),
                album: usb_track.album.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb save");
    assert!(saved.local_track.is_some());
    assert!(usb_editor_cues(&backend, &usb, &usb_track).is_empty());

    assert!(
        read_cues_from_anlz(&fs::read(only_exported_ext(&usb)).unwrap()).is_empty(),
        "device ANLZ cues should be cleared"
    );
    let edb = open_usb_edb(&usb);
    let edb_cue_count: i64 = edb
        .query_row("SELECT COUNT(1) FROM cue", [], |r| r.get(0))
        .expect("count cue");
    assert_eq!(edb_cue_count, 0);
    drop(edb);

    let local_db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let local_cue_count: i64 = local_db
        .query_row(
            "SELECT COUNT(1) FROM track_cues WHERE track_id = ?1",
            [&track_id],
            |r| r.get(0),
        )
        .expect("count local cues");
    assert_eq!(local_cue_count, 0);
}

#[test]
fn playback_start_cue_is_a_memory_point_only_and_round_trips_local_and_usb() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, _playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![
            TrackCueInput {
                position_ms: 4_000,
                color_id: Some(3),
                name: None,
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 200,
                color_id: None,
                name: None,
                playback_start: true,
                memory: false,
            },
        ],
    );

    // Local master keeps it, first.
    let local = backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("local detail");
    assert_eq!(
        local
            .cues
            .iter()
            .map(|c| (c.position_ms, c.playback_start))
            .collect::<Vec<_>>(),
        [(200, true), (4_000, false)]
    );
    // Both flags are sent when false too: the editor draws a cue by them.
    let sent = serde_json::to_value(&local.cues).expect("serialize cues");
    assert_eq!(sent[1]["playbackStart"], false);
    assert_eq!(sent[1]["memory"], false);

    // Export: two memory points, one hot-cue pad.
    let edb = open_usb_edb(&usb);
    let kind_count = |kind: i64| -> i64 {
        edb.query_row("SELECT COUNT(1) FROM cue WHERE kind = ?1", [kind], |r| {
            r.get(0)
        })
        .expect("count cue")
    };
    assert_eq!(kind_count(0), 2);
    assert_eq!(kind_count(1), 1);
    drop(edb);
    let ext_cues = read_cues_from_anlz(&fs::read(only_exported_ext(&usb)).unwrap());
    assert!(
        ext_cues
            .iter()
            .all(|c| c.position_ms != 200 || c.hot_cue == 0)
    );

    // The USB editor reads it back as the playback-start cue.
    let usb_track = first_usb_playlist_track(&backend, &usb);
    let analysis_raw = usb_track.usb_analysis_path_raw.clone().unwrap();
    let detail = backend
        .get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: analysis_raw.clone(),
            usb_media_path_raw: None,
        })
        .data
        .expect("usb detail");
    assert_eq!(
        detail
            .cues
            .iter()
            .map(|c| (c.position_ms, c.playback_start))
            .collect::<Vec<_>>(),
        [(200, true), (4_000, false)]
    );

    // A USB-side save that drags it past the hot cue pulls it back to the hot cue.
    let saved = backend
        .save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: analysis_raw,
                usb_media_path_raw: usb_track.usb_media_path.clone().unwrap(),
                bpm: usb_track.bpm,
                key: None,
                duration_ms: usb_track.duration_ms,
                first_beat_ms: None,
                cues: Some(vec![
                    TrackCueInput {
                        position_ms: 9_000,
                        color_id: None,
                        name: None,
                        playback_start: true,
                        memory: false,
                    },
                    TrackCueInput {
                        position_ms: 4_000,
                        color_id: Some(3),
                        name: None,
                        playback_start: false,
                        memory: false,
                    },
                ]),
                local_track_id: usb_track.local_track_id.clone(),
                title: Some(usb_track.title.clone()),
                artist: Some(usb_track.artist.clone()),
                album: usb_track.album.clone(),
            },
            |_, _, _| {},
        )
        .data
        .expect("usb save");
    assert!(saved.local_track.is_some());
    // On the device it now coincides with the hot cue's own memory point, so
    // only that pair is written (and read back)…
    assert_eq!(
        usb_editor_cues(&backend, &usb, &usb_track)
            .iter()
            .map(|c| (c.position_ms, c.playback_start))
            .collect::<Vec<_>>(),
        [(4_000, false)]
    );
    // …while the local master keeps the start cue, clamped.
    let local = backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.clone(),
        })
        .data
        .expect("local detail 2");
    assert_eq!(
        local
            .cues
            .iter()
            .map(|c| (c.position_ms, c.playback_start))
            .collect::<Vec<_>>(),
        [(4_000, true), (4_000, false)]
    );
    let local_db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let local_start: i64 = local_db
        .query_row(
            "SELECT COUNT(1) FROM track_cues WHERE track_id = ?1 AND is_playback_start = 1",
            [&track_id],
            |r| r.get(0),
        )
        .expect("count local start cues");
    assert_eq!(local_start, 1);
}

#[test]
fn re_export_reconciles_on_usb_bundle_to_edited_local_master() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, track_id, playlist_id) = export_one_track_with_cues(
        root.path(),
        vec![
            TrackCueInput {
                position_ms: 2_000,
                color_id: None,
                name: None,
                playback_start: false,
                memory: false,
            },
            TrackCueInput {
                position_ms: 6_000,
                color_id: Some(3),
                name: None,
                playback_start: false,
                memory: false,
            },
        ],
    );

    let re_export = |backend: &BackendCommands| {
        let out = backend.export_to_usb_with_progress(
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
        assert!(out.ok, "re-export failed: {out:?}");
    };

    // Edit the LOCAL master: drop to one cue, then re-export.
    backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: None,
        bpm: None,
        key: None,
        cues: Some(vec![TrackCueInput {
            position_ms: 2_000,
            color_id: None,
            name: None,
            playback_start: false,
            memory: false,
        }]),
    });
    re_export(&backend);
    let device_cues = read_cues_from_anlz(&fs::read(only_exported_ext(&usb)).unwrap());
    assert_eq!(device_cues.len(), 2, "one cue point => memory + hot");
    assert!(device_cues.iter().all(|c| c.position_ms == 2_000));
    let edb = open_usb_edb(&usb);
    assert_eq!(
        edb.query_row::<i64, _, _>("SELECT COUNT(1) FROM cue", [], |r| r.get(0))
            .unwrap(),
        2
    );
    drop(edb);

    // Edit again: clear all cues, re-export, assert device ends empty too.
    backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.clone(),
        first_beat_ms: None,
        bpm: None,
        key: None,
        cues: Some(vec![]),
    });
    re_export(&backend);
    assert!(
        read_cues_from_anlz(&fs::read(only_exported_ext(&usb)).unwrap()).is_empty(),
        "cleared local cues must clear the on-USB ANLZ on re-export"
    );
    let edb = open_usb_edb(&usb);
    assert_eq!(
        edb.query_row::<i64, _, _>("SELECT COUNT(1) FROM cue", [], |r| r.get(0))
            .unwrap(),
        0
    );
}

#[test]
fn startup_hydration_reopen_keeps_waveform_bpm_key_and_length_without_reanalysis_side_effects() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    fs::create_dir_all(&source).expect("create source dir");

    let wav = source.join("startup_hydration.wav");
    write_test_pulsed_key_wav(&wav, 126.0, 9000);

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    let scan = backend.scan_library(ScanLibraryRequest {
        source_roots: vec![source.to_string_lossy().to_string()],
        incremental: false,
    });
    assert!(scan.ok, "scan failed: {scan:?}");

    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let scanned = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search tracks")
        .items;
    assert_eq!(scanned.len(), 1, "expected exactly 1 scanned track");
    let track_id = scanned[0].id.clone();

    let analyze = backend.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    assert!(analyze.ok, "analyze failed: {analyze:?}");
    let analyze_data = analyze.data.expect("analyze data");
    assert_eq!(analyze_data.analyzed, 1);
    assert_eq!(analyze_data.failed, 0);

    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let before = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search tracks after analyze")
        .items
        .into_iter()
        .find(|t| t.id == track_id)
        .expect("track exists after analyze");
    assert!(before.bpm.is_some(), "bpm should exist after analyze");
    assert!(
        before
            .key
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .is_some(),
        "key should exist after analyze"
    );
    assert!(
        before.duration_ms.unwrap_or(0) > 0,
        "duration should exist after analyze"
    );
    assert!(
        before
            .waveform_peaks_path
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .is_some(),
        "waveform path should exist after analyze"
    );

    let before_updated_at = before.updated_at.clone();
    let before_waveform_path = before.waveform_peaks_path.clone();
    let before_bpm = before.bpm;
    let before_key = before.key.clone();
    let before_duration = before.duration_ms;

    drop(backend);

    let reopened = BackendCommands::new(&data_dir).expect("reopen backend");
    library_sources::show_only(
        &reopened,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let after = reopened
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("search tracks after reopen")
        .items
        .into_iter()
        .find(|t| t.id == track_id)
        .expect("track exists after reopen");
    // The library page carries the row's waveform, read from the analyzed DAT.
    let preview = after
        .waveform_preview
        .as_ref()
        .expect("browse page must carry the waveform preview");
    assert!(
        preview.iter().any(|&v| v > 0),
        "waveform preview should contain non-zero bins"
    );

    assert_eq!(
        after.waveform_peaks_path, before_waveform_path,
        "startup hydration must not rewrite waveform path"
    );
    assert_eq!(
        after.bpm, before_bpm,
        "startup hydration must not rewrite bpm"
    );
    assert_eq!(
        after.key, before_key,
        "startup hydration must not rewrite key"
    );
    assert_eq!(
        after.duration_ms, before_duration,
        "startup hydration must not rewrite duration"
    );
    assert_eq!(
        after.updated_at, before_updated_at,
        "startup hydration must not mutate updated_at (no reanalysis side effects)"
    );
}

#[test]
fn browse_only_track_is_indexed_when_added_without_scan_or_analysis() {
    let root = tempdir().expect("temp root");
    let data_dir = root.path().join("data");
    let source = root.path().join("source");
    fs::create_dir_all(&source).expect("create source dir");

    let backend = BackendCommands::new(&data_dir).expect("create backend");
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    // A file that reaches the folder after it was added (and indexed) is
    // listed by its path once the window regains focus, but not indexed.
    let mp3 = source.join("Artist One - Track One - 01 Track One.mp3");
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/noart/track_no_art.mp3"),
        &mp3,
    )
    .expect("copy fixture track");
    library_sources::refresh_after_outside_change(&backend);
    let browsed = backend
        .browse_source_files(BrowseSourceFilesRequest {
            query: String::new(),
            limit: 50,
            ..Default::default()
        })
        .data
        .expect("browse data")
        .items;
    assert_eq!(browsed.len(), 1, "expected one browsed track");
    let browsed_track = &browsed[0];
    assert_eq!(
        browsed_track.id,
        mp3.to_string_lossy().to_string(),
        "browse-only row should use file path before materialization"
    );

    let browsed_id = browsed_track.id.clone();

    let created = backend.create_playlist(CreatePlaylistRequest {
        name: "Browse Only".to_string(),
        folder_id: None,
    });
    assert!(created.ok, "create failed: {created:?}");
    let playlist_id = created.data.expect("playlist data").data.playlist_id;

    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let added = backend.add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        // Its path id: adding it indexes it, as the app does.
        track_ids: vec![browsed_id.clone()],
        ..Default::default()
    });
    assert!(added.ok, "add failed: {added:?}");
    assert_eq!(added.data.expect("add data").data.added, 1);

    let playlist_tracks = backend
        .get_playlist_tracks(GetPlaylistTracksRequest {
            playlist_id,
            ..Default::default()
        })
        .data
        .expect("playlist tracks")
        .items;
    assert_eq!(playlist_tracks.len(), 1, "expected added browse-only track");
    assert_ne!(
        playlist_tracks[0].id, browsed_id,
        "the added track is indexed under its own id"
    );
    assert_eq!(
        playlist_tracks[0].file_path,
        mp3.to_string_lossy().to_string()
    );
}

/// A playlist add writes its result to the Event Log itself: the status line
/// it answers with, as an info entry under `playlist_add.result`.
#[test]
fn a_playlist_add_logs_its_result_in_the_event_log() {
    thread_local! {
        static ADD_LINES: std::cell::RefCell<Vec<(String, String)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    backend::logging::set_sink(Box::new(|line| {
        if line.code == "playlist_add.result" {
            ADD_LINES.with(|lines| {
                lines
                    .borrow_mut()
                    .push((line.level.as_str().to_string(), line.message.to_string()))
            });
        }
    }));

    let root = tempdir().expect("temp root");
    let source = root.path().join("source");
    fs::create_dir_all(&source).expect("create source");
    write_test_pulsed_key_wav(&source.join("Artist - Log.wav"), 120.0, 5_000);
    let backend = BackendCommands::new(root.path().join("data")).expect("create backend");
    library_sources::show_only(
        &backend,
        vec![source.to_string_lossy().to_string()],
        false,
        false,
    );
    let playlist_id = backend
        .create_playlist(CreatePlaylistRequest {
            name: "Logged".to_string(),
            folder_id: None,
        })
        .data
        .expect("create playlist")
        .data
        .playlist_id;

    let added = backend
        .add_library_selection_to_playlists(AddLibrarySelectionToPlaylistsRequest {
            playlist_ids: vec![playlist_id],
            all_matching: true,
            ..Default::default()
        })
        .data
        .expect("add");
    assert_eq!(added.data.added, 1);
    assert_eq!(
        ADD_LINES.with(|lines| lines.borrow().clone()),
        vec![("info".to_string(), added.data.status_text.clone())]
    );
}

// ── A stick with only the PDB or only the eDB ─────────────────────────────
// Built through export (both databases), then one database file deleted:
// what a real one-database stick looks like (it simply lacks the file).

#[derive(Clone, Copy, Debug, PartialEq)]
enum OnlyDb {
    Pdb,
    Edb,
}

impl OnlyDb {
    fn dropped(self, usb: &Path) -> PathBuf {
        match self {
            OnlyDb::Pdb => common::edb_path(usb),
            OnlyDb::Edb => pdb_path(usb),
        }
    }
}

/// One exported track on a stick left with only `keep`, re-staged as on
/// connect. On an eDB-only stick the track also has a history session.
fn one_database_stick(
    root: &Path,
    keep: OnlyDb,
) -> (BackendCommands, PathBuf, PathBuf, String, String) {
    let (backend, data_dir, usb, track_id, playlist_id) =
        export_one_track_with_cues(root, Vec::new());
    if keep == OnlyDb::Edb {
        let conn = open_usb_edb(&usb);
        conn.execute_batch(
            "INSERT INTO history (history_id, sequenceNo, name, attribute, history_id_parent)
               VALUES (1, 1, 'HISTORY 001', 0, 0);
             INSERT INTO history_content (history_id, content_id, sequenceNo)
               SELECT 1, content_id, 1 FROM content;",
        )
        .expect("seed eDB history");
    }
    fs::remove_file(keep.dropped(&usb)).expect("delete one database");
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.ok, "select failed: {selected:?}");
    (backend, data_dir, usb, track_id, playlist_id)
}

fn assert_one_database_stick_reads_and_edits(keep: OnlyDb) {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, playlist_id) = one_database_stick(root.path(), keep);
    let usb_root = usb.to_string_lossy().to_string();

    // Playlists, histories, inspect.
    let track = first_usb_playlist_track(&backend, &usb);
    let histories = backend
        .fetch_usb_histories_with_progress(
            FetchUsbHistoriesRequest {
                usb_root: Some(usb_root.clone()),
            },
            |_, _, _| {},
        )
        .data
        .unwrap_or_else(|| panic!("{keep:?}: histories"));
    if keep == OnlyDb::Edb {
        assert_eq!(
            histories
                .items
                .iter()
                .map(|h| (h.name.as_str(), h.track_count))
                .collect::<Vec<_>>(),
            [("HISTORY 001", 1)],
            "eDB histories are listed without a PDB"
        );
    }
    let inspected = backend.inspect_usb_track(InspectUsbTrackRequest {
        usb_root: Some(usb_root.clone()),
        track_id: track.id.clone(),
        file_path: track.usb_media_path.clone(),
        title: Some(track.title.clone()),
        artist: Some(track.artist.clone()),
    });
    assert!(inspected.ok, "{keep:?}: inspect failed: {inspected:?}");

    // Cue, BPM and key save.
    let media_raw = track.usb_media_path.clone().expect("media path");
    let ext = only_exported_ext(&usb);
    let ext_before = fs::read(&ext).expect("read ext");
    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb_root.clone(),
            usb_analysis_path_raw: track.usb_analysis_path_raw.clone().unwrap(),
            usb_media_path_raw: media_raw.clone(),
            bpm: Some(126.0),
            key: Some("G#m".to_string()),
            duration_ms: track.duration_ms,
            first_beat_ms: None,
            cues: Some(vec![TrackCueInput {
                position_ms: 1_500,
                color_id: None,
                name: None,
                playback_start: false,
                memory: false,
            }]),
            local_track_id: track.local_track_id.clone(),
            title: None,
            artist: None,
            album: None,
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "{keep:?}: cue/BPM/key save failed: {saved:?}");
    assert_ne!(
        fs::read(&ext).unwrap(),
        ext_before,
        "{keep:?}: ANLZ written"
    );
    let reread = first_usb_playlist_track(&backend, &usb);
    assert_eq!(
        (reread.bpm, reread.key.as_deref()),
        (Some(126.0), Some("G#m")),
        "{keep:?}: BPM/key read back from the one database"
    );

    // Metadata summary and save.
    let summary = |paths: Vec<String>| {
        backend
            .get_usb_tracks_metadata_summary(GetUsbTracksMetadataSummaryRequest {
                usb_root: usb_root.clone(),
                usb_media_paths_raw: paths,
            })
            .data
            .unwrap_or_else(|| panic!("{keep:?}: metadata summary"))
    };
    assert_eq!(summary(vec![media_raw.clone()]).count, 1);
    let saved = backend.save_usb_track_metadata_edits_with_progress(
        SaveUsbTrackMetadataEditsRequest {
            usb_root: usb_root.clone(),
            tracks: vec![UsbMetadataEditTrack {
                usb_media_path_raw: media_raw.clone(),
                local_track_id: None,
                title: Some(track.title.clone()),
                artist: Some(track.artist.clone()),
                album: track.album.clone(),
            }],
            genre: Some("Glitch Polka".to_string()),
            rating: Some(4),
            color_id: Some(5),
            release_date: Some("2016".to_string()),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "{keep:?}: metadata save failed: {saved:?}");
    let after = summary(vec![media_raw.clone()]);
    assert_eq!(
        (
            after.genre.value.as_deref(),
            after.rating.value,
            after.color_id.value
        ),
        (Some("Glitch Polka"), Some(4), Some(5)),
        "{keep:?}: metadata read back"
    );

    // The export estimate says the missing database comes with the export.
    let space = backend
        .get_playlist_export_space(GetPlaylistExportSpaceRequest {
            playlist_id,
            usb_root: usb_root.clone(),
        })
        .data
        .unwrap_or_else(|| panic!("{keep:?}: export space"))
        .export_space
        .unwrap_or_else(|| panic!("{keep:?}: an estimate without the other database"));
    assert!(
        space.summary_text.contains("export creates it"),
        "{keep:?}: {}",
        space.summary_text
    );
    assert!(
        !keep.dropped(&usb).exists(),
        "{keep:?}: nothing created yet"
    );

    // The check names the missing database instead of failing.
    let checked = backend
        .run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_root.clone()),
                db_only: false,
            },
            |_, _, _| {},
        )
        .data
        .unwrap_or_else(|| panic!("{keep:?}: USB check failed"))
        .data;
    assert!(
        checked.summary.show_repair
            && checked
                .summary
                .symptoms
                .iter()
                .any(|line| line.contains("one of the two player databases is missing")),
        "{keep:?}: {:?}",
        checked.summary
    );
}

#[test]
fn a_pdb_only_stick_reads_and_edits() {
    assert_one_database_stick_reads_and_edits(OnlyDb::Pdb);
}

#[test]
fn an_edb_only_stick_reads_and_edits() {
    assert_one_database_stick_reads_and_edits(OnlyDb::Edb);
}

fn assert_export_onto_one_database_stick_writes_both(keep: OnlyDb) {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, playlist_id) = one_database_stick(root.path(), keep);
    let usb_root = usb.to_string_lossy().to_string();
    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb_root.clone()),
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
    assert!(export.ok, "{keep:?}: export failed: {export:?}");
    assert!(
        pdb_path(&usb).is_file() && common::edb_path(&usb).is_file(),
        "{keep:?}: both databases after the export"
    );
    let parity = backend
        .run_usb_diagnostics_with_progress(
            RunUsbDiagnosticsRequest {
                usb_root: Some(usb_root),
                db_only: false,
            },
            |_, _, _| {},
        )
        .data
        .unwrap_or_else(|| panic!("{keep:?}: USB check"))
        .data;
    for detail in &parity.playlist_details {
        assert!(
            matches!(detail.status, DiagStatus::Pass),
            "{keep:?}: {detail:?}"
        );
        assert_eq!((detail.pdb_tracks, detail.edb_tracks), (1, 1), "{keep:?}");
    }
    assert!(!parity.playlist_details.is_empty(), "{keep:?}");
    if keep == OnlyDb::Edb {
        // The rebuilt PDB gets the eDB's history with its playlists.
        let histories = backend
            .fetch_usb_histories_with_progress(
                FetchUsbHistoriesRequest {
                    usb_root: Some(usb.to_string_lossy().to_string()),
                },
                |_, _, _| {},
            )
            .data
            .expect("histories");
        assert_eq!(
            histories
                .items
                .iter()
                .map(|h| (h.name.as_str(), h.track_count, h.in_both))
                .collect::<Vec<_>>(),
            [("HISTORY 001", 1, true)]
        );
    }
}

#[test]
fn export_onto_a_pdb_only_stick_writes_both_databases() {
    assert_export_onto_one_database_stick_writes_both(OnlyDb::Pdb);
}

#[test]
fn export_onto_an_edb_only_stick_writes_both_databases() {
    assert_export_onto_one_database_stick_writes_both(OnlyDb::Edb);
}

fn engine_m_db(usb: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(usb.join("Engine Library").join("Database2").join("m.db"))
        .expect("open m.db")
}

#[test]
fn engine_db_export_reads_whichever_database_the_stick_has() {
    for keep in [OnlyDb::Pdb, OnlyDb::Edb] {
        let root = tempdir().expect("temp root");
        let (_backend, _data_dir, usb, _track_id, _playlist_id) =
            one_database_stick(root.path(), keep);
        let summary = backend::service::rebuild_engine_library(&usb)
            .unwrap_or_else(|err| panic!("{keep:?}: engine export failed: {err:?}"));
        assert_eq!((summary.tracks, summary.playlists), (1, 1), "{keep:?}");
        assert!(
            !keep.dropped(&usb).exists(),
            "{keep:?}: the missing database is not created"
        );
        let counter = engine_m_db(&usb)
            .query_row(
                "SELECT lastRekordBoxLibraryImportReadCounter FROM Information",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )
            .expect("read counter");
        assert_eq!(
            counter.is_some(),
            keep == OnlyDb::Pdb,
            "{keep:?}: the PDB's sequence only when there is a PDB"
        );
    }
}

#[test]
fn engine_db_export_merges_the_pdb_and_the_edb() {
    let root = tempdir().expect("temp root");
    let (_backend, _data_dir, usb, _track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    // A track and a playlist only the eDB has; the track is also added to
    // the exported playlist, in the eDB only.
    open_usb_edb(&usb)
        .execute_batch(
            "INSERT INTO content (content_id, title, path) VALUES
               (9001, 'Only In The eDB', '/Contents/Fixture Artist/edb_only.wav');
             INSERT INTO playlist (playlist_id, sequenceNo, name, attribute, playlist_id_parent)
               VALUES (9001, 99, 'eDB List', 0, 0);
             INSERT INTO playlist_content (playlist_id, content_id, sequenceNo)
               VALUES (9001, 9001, 1);
             INSERT INTO playlist_content (playlist_id, content_id, sequenceNo)
               SELECT playlist_id, 9001, 99 FROM playlist WHERE name = 'USB Cue Edit';",
        )
        .expect("add eDB-only rows");

    let summary = backend::service::rebuild_engine_library(&usb).expect("engine export");
    assert_eq!((summary.tracks, summary.playlists), (2, 2));
    let conn = engine_m_db(&usb);
    let list_titles = |playlist: &str| {
        let mut stmt = conn
            .prepare(
                "SELECT t.title FROM PlaylistEntity e
                   JOIN Playlist p ON p.id = e.listId JOIN Track t ON t.id = e.trackId
                  WHERE p.title = ?1 ORDER BY t.title",
            )
            .expect("prepare");
        stmt.query_map([playlist], |row| row.get::<_, String>(0))
            .expect("query")
            .collect::<Result<Vec<_>, _>>()
            .expect("titles")
    };
    assert_eq!(list_titles("eDB List"), ["Only In The eDB"]);
    let exported = list_titles("USB Cue Edit");
    assert_eq!(exported.len(), 2, "{exported:?}");
    assert!(exported.contains(&"Only In The eDB".to_string()));
}

/// On a stick with both databases, a track only the eDB's play history holds
/// (a session the player wrote to the eDB alone) stays when its playlist is
/// removed: the audio, the PDB row and the eDB row the history points at.
#[test]
fn removing_a_playlist_keeps_a_track_only_the_edb_history_holds() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        export_one_track_with_cues(root.path(), Vec::new());
    open_usb_edb(&usb)
        .execute_batch(
            "INSERT INTO history (history_id, sequenceNo, name, attribute, history_id_parent)
               VALUES (1, 1, 'HISTORY 001', 0, 0);
             INSERT INTO history_content (history_id, content_id, sequenceNo)
               SELECT 1, content_id, 1 FROM content;",
        )
        .expect("seed eDB history");
    let selected = backend.select_usb(SelectUsbRequest {
        path: usb.to_string_lossy().to_string(),
        device_id: None,
    });
    assert!(selected.ok, "select failed: {selected:?}");
    assert!(
        parse_pdb(&pdb_path(&usb))
            .expect("parse PDB")
            .history_entries
            .iter()
            .all(|row| row.source_table != 12),
        "the PDB has no history of its own"
    );
    let track = first_usb_playlist_track(&backend, &usb);
    let media = track.usb_media_path.clone().expect("media path");
    let ext = only_exported_ext(&usb);

    let removed = backend.remove_usb_playlist_with_progress(
        RemoveUsbPlaylistRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: None,
            playlist_name: "USB Cue Edit".to_string(),
        },
        |_, _, _| {},
    );
    assert!(removed.ok, "removal failed: {removed:?}");
    let data = removed.data.expect("data");
    assert_eq!((data.tracks_removed, data.tracks_kept_shared), (0, 1));
    assert!(usb.join(media.trim_start_matches('/')).is_file());
    assert!(ext.is_file(), "its analysis stays");
    assert_eq!(
        parse_pdb(&pdb_path(&usb)).expect("parse PDB").tracks.len(),
        1
    );
    let (content, dangling): (i64, i64) = open_usb_edb(&usb)
        .query_row(
            "SELECT (SELECT COUNT(*) FROM content), \
             (SELECT COUNT(*) FROM history_content hc \
              WHERE NOT EXISTS (SELECT 1 FROM content c WHERE c.content_id = hc.content_id))",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("count content");
    assert_eq!((content, dangling), (1, 0));
}

#[test]
fn removing_a_playlist_from_an_edb_only_stick_removes_its_own_tracks() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        one_database_stick(root.path(), OnlyDb::Edb);
    let track = first_usb_playlist_track(&backend, &usb);
    let audio = usb.join(
        track
            .usb_media_path
            .as_deref()
            .expect("media path")
            .trim_start_matches('/'),
    );
    let remove = |name: &str| {
        backend.remove_usb_playlist_with_progress(
            RemoveUsbPlaylistRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: None,
                playlist_name: name.to_string(),
            },
            |_, _, _| {},
        )
    };
    let content_rows = || {
        open_usb_edb(&usb)
            .query_row("SELECT COUNT(*) FROM content", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("count content")
    };

    // The history session holds the track: it stays.
    let kept = remove("USB Cue Edit");
    assert!(kept.ok, "removal failed: {kept:?}");
    assert_eq!(kept.data.expect("data").tracks_kept_shared, 1);
    assert!(audio.is_file(), "a history track's audio stays");
    assert_eq!(content_rows(), 1);
    assert!(!pdb_path(&usb).exists(), "removal creates no PDB");

    // Without the history, it is the playlist's own track: it goes.
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, _track_id, _playlist_id) =
        one_database_stick(root.path(), OnlyDb::Edb);
    open_usb_edb(&usb)
        .execute_batch("DELETE FROM history_content; DELETE FROM history;")
        .expect("drop the history");
    let ext = only_exported_ext(&usb);
    let removed = backend.remove_usb_playlist_with_progress(
        RemoveUsbPlaylistRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: None,
            playlist_name: "USB Cue Edit".to_string(),
        },
        |_, _, _| {},
    );
    assert!(removed.ok, "removal failed: {removed:?}");
    assert_eq!(removed.data.expect("data").tracks_removed, 1);
    let audio = usb.join(
        track
            .usb_media_path
            .as_deref()
            .expect("media path")
            .trim_start_matches('/'),
    );
    assert!(!audio.exists(), "the playlist's own audio is removed");
    assert!(!ext.exists(), "its analysis is removed");
    assert_eq!(
        open_usb_edb(&usb)
            .query_row("SELECT COUNT(*) FROM content", [], |row| row
                .get::<_, i64>(0))
            .expect("count content"),
        0
    );
}

/// Adds a hot cue to the exported bundle as a CDJ-2000NXS2 does: a memory
/// point and a pad entry in the `.DAT` and the `.EXT`, both databases
/// untouched.
fn add_hot_cue_on_player(usb: &Path, position_ms: u32, pad: u32) {
    let ext = only_exported_ext(usb);
    let mut cues = read_cues_from_anlz(&fs::read(&ext).expect("read ext"));
    for hot_cue in [0, pad] {
        cues.push(AnlzCue {
            position_ms,
            hot_cue,
            ..Default::default()
        });
    }
    let edits = AnlzAnalysisEdits {
        bpm: None,
        duration_ms: None,
        first_beat_ms: None,
        cues: Some(&cues),
    };
    for path in [ext.with_extension("DAT"), ext] {
        let bytes = fs::read(&path).expect("read bundle");
        fs::write(&path, apply_analysis_edits_to_anlz(&bytes, &edits)).expect("write bundle");
    }
}

/// The hot cue positions the stick's `.EXT` holds.
fn stick_hot_cues(usb: &Path) -> Vec<u32> {
    let mut hot: Vec<u32> = read_cues_from_anlz(&fs::read(only_exported_ext(usb)).unwrap())
        .iter()
        .filter(|cue| cue.hot_cue != 0)
        .map(|cue| cue.position_ms)
        .collect();
    hot.sort_unstable();
    hot
}

fn hot(position_ms: u32) -> TrackCueInput {
    TrackCueInput {
        position_ms,
        color_id: None,
        name: None,
        playback_start: false,
        memory: false,
    }
}

fn export_again(backend: &BackendCommands, usb: &Path, playlist_id: &str) {
    let export = backend.export_to_usb_with_progress(
        ExportToUsbRequest {
            usb_root: Some(usb.to_string_lossy().to_string()),
            playlist_id: playlist_id.to_string(),
            options: None,
            sort: None,
        },
        |_, _, _| {},
    );
    assert!(export.ok, "export failed: {export:?}");
}

fn library_cues(backend: &BackendCommands, track_id: &str) -> Vec<u32> {
    backend
        .get_track_detail(GetTrackDetailRequest {
            track_id: track_id.to_string(),
        })
        .data
        .expect("track detail")
        .cues
        .iter()
        .map(|cue| cue.position_ms)
        .collect()
}

fn save_library_cues(backend: &BackendCommands, track_id: &str, cues: Vec<TrackCueInput>) {
    let saved = backend.save_track_analysis_edits(SaveTrackAnalysisEditsRequest {
        track_id: track_id.to_string(),
        first_beat_ms: Some(200),
        bpm: None,
        key: None,
        cues: Some(cues),
    });
    assert!(saved.ok, "save failed: {saved:?}");
}

/// Position and pad of each hot cue in the stick's `.EXT`.
fn stick_pads(usb: &Path) -> Vec<(u32, u32)> {
    let mut pads: Vec<_> = read_cues_from_anlz(&fs::read(only_exported_ext(usb)).unwrap())
        .iter()
        .filter(|cue| cue.hot_cue != 0)
        .map(|cue| (cue.position_ms, cue.hot_cue))
        .collect();
    pads.sort_unstable();
    pads
}

#[test]
fn cues_set_on_a_player_join_the_library_and_stay_on_the_stick() {
    let root = tempdir().expect("temp root");
    let (backend, _data_dir, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), vec![hot(6_000)]);
    // Pad B before pad A: an order the library doesn't have.
    add_hot_cue_on_player(&usb, 2_000, 2);
    let players = cue_chunks(&fs::read(only_exported_ext(&usb)).unwrap());

    export_again(&backend, &usb, &playlist_id);
    assert_eq!(library_cues(&backend, &track_id), [2_000, 6_000]);
    assert_eq!(
        cue_chunks(&fs::read(only_exported_ext(&usb)).unwrap()),
        players,
        "the stick's cue lists are left as the player wrote them"
    );

    // An app cue takes the free pad; the player's keep theirs.
    save_library_cues(
        &backend,
        &track_id,
        vec![hot(2_000), hot(4_000), hot(6_000)],
    );
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(stick_pads(&usb), [(2_000, 2), (4_000, 3), (6_000, 1)]);

    // Deleted in the app, it goes from the stick and doesn't come back.
    save_library_cues(&backend, &track_id, vec![hot(4_000), hot(6_000)]);
    export_again(&backend, &usb, &playlist_id);
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(stick_hot_cues(&usb), [4_000, 6_000]);
    assert_eq!(library_cues(&backend, &track_id), [4_000, 6_000]);
}

/// The first row of the page the UI shows of the stick's first playlist.
fn first_page_row(backend: &BackendCommands, usb: &Path) -> backend::models::UsbTrack {
    let usb_root = Some(usb.to_string_lossy().to_string());
    let lists = backend.fetch_usb_playlists_with_progress(
        FetchUsbPlaylistsRequest {
            usb_root: usb_root.clone(),
        },
        |_, _, _| {},
    );
    let page = backend.fetch_usb_playlist_tracks(FetchUsbTracksRequest {
        usb_root,
        id: lists.data.expect("usb playlists").data.items.remove(0).id,
        limit: 50,
        ..Default::default()
    });
    page.data.expect("page").items.remove(0)
}

fn row_cues(row: &backend::models::UsbTrack) -> Option<String> {
    row.edit_mark.as_ref().map(|mark| mark.count_text.clone())
}

type ChangedRows = std::sync::mpsc::Receiver<backend::models::UsbTrackChanged>;

/// The rows the backend sends when a USB track's cues turn out to differ.
fn changed_usb_rows(backend: &BackendCommands) -> ChangedRows {
    let (sender, changed) = std::sync::mpsc::channel();
    backend.set_usb_track_changed_sink(std::sync::Arc::new(move |rows| {
        let _ = sender.send(rows);
    }));
    changed
}

fn next_changed(changed: &ChangedRows) -> backend::models::UsbTrackChanged {
    changed
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the changed row is sent")
}

#[test]
fn usb_rows_show_cues_from_the_edb_then_from_the_file() {
    let root = tempdir().expect("temp root");
    let (_, _, usb, _, _) = export_one_track_with_cues(root.path(), vec![hot(2_000), hot(6_000)]);
    add_hot_cue_on_player(&usb, 8_000, 3);

    // Another library, which has none of the USB's tracks.
    let other = BackendCommands::new(root.path().join("other")).expect("other library");
    let changed = changed_usb_rows(&other);
    assert_eq!(
        row_cues(&first_page_row(&other, &usb)).as_deref(),
        Some("2")
    );
    let rows = next_changed(&changed);
    assert_eq!(row_cues(&rows.track.unwrap()).as_deref(), Some("3"));
    assert!(rows.local_track.is_none());
    assert_eq!(
        row_cues(&first_page_row(&other, &usb)).as_deref(),
        Some("3")
    );

    // rekordbox leaves the `cue` table empty: only the file has them.
    open_usb_edb(&usb).execute("DELETE FROM cue", []).unwrap();
    let third = BackendCommands::new(root.path().join("third")).expect("third library");
    let changed = changed_usb_rows(&third);
    assert_eq!(row_cues(&first_page_row(&third, &usb)), None);
    let rows = next_changed(&changed);
    assert_eq!(row_cues(&rows.track.unwrap()).as_deref(), Some("3"));

    // Fewer cues in the file than shown count too.
    let ext = only_exported_ext(&usb);
    let edits = AnlzAnalysisEdits {
        bpm: None,
        duration_ms: None,
        first_beat_ms: None,
        cues: Some(&[]),
    };
    let bytes = fs::read(&ext).unwrap();
    fs::write(&ext, apply_analysis_edits_to_anlz(&bytes, &edits)).unwrap();
    first_page_row(&third, &usb);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(row_cues(&first_page_row(&third, &usb)), None);
}

#[test]
fn opening_the_cue_editor_copies_the_players_changes_to_the_library() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), vec![hot(2_000), hot(6_000)]);
    // As an export by an earlier version: only the eDB says what it wrote.
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    db.execute("DELETE FROM usb_track_cues", []).unwrap();
    // Moved in the app since: must not come back beside the moved one.
    save_library_cues(&backend, &track_id, vec![hot(2_500), hot(6_000)]);
    add_hot_cue_on_player(&usb, 8_000, 3);

    let row = first_page_row(&backend, &usb);
    assert_eq!(library_cues(&backend, &track_id), [2_500, 6_000]);
    let open_editor = || {
        let detail = backend.get_usb_track_detail(GetUsbTrackDetailRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: row.usb_analysis_path_raw.clone().unwrap(),
            usb_media_path_raw: row.usb_media_path.clone(),
        });
        assert!(detail.ok, "{detail:?}");
    };
    let changed = changed_usb_rows(&backend);
    open_editor();
    assert_eq!(library_cues(&backend, &track_id), [2_500, 6_000, 8_000]);
    // The page's own read may have sent the USB row alone first.
    let rows = std::iter::repeat_with(|| next_changed(&changed))
        .find(|rows| rows.local_track.is_some())
        .unwrap();
    let mark = rows.local_track.unwrap().edit_mark;
    assert_eq!(mark.map(|mark| mark.count_text).as_deref(), Some("3"));

    // Every cue gone from the file never empties the library.
    let ext = only_exported_ext(&usb);
    let edits = AnlzAnalysisEdits {
        bpm: None,
        duration_ms: None,
        first_beat_ms: None,
        cues: Some(&[]),
    };
    let bytes = fs::read(&ext).unwrap();
    fs::write(&ext, apply_analysis_edits_to_anlz(&bytes, &edits)).unwrap();
    open_editor();
    assert_eq!(library_cues(&backend, &track_id), [2_500, 6_000, 8_000]);
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(stick_hot_cues(&usb), [2_500, 6_000, 8_000]);
}

#[test]
fn cue_update_count_tallies_every_cue_edit_written_to_the_usb() {
    let root = tempdir().expect("temp root");
    let (backend, _, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), vec![hot(2_000), hot(6_000)]);
    let tally = || -> i64 {
        open_usb_edb(&usb)
            .query_row("SELECT cueUpdateCount FROM content", [], |r| r.get(0))
            .expect("cueUpdateCount")
    };
    assert_eq!(tally(), 2, "each cue added once");
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(tally(), 2, "nothing changed");

    // One moved: removed and added.
    save_library_cues(&backend, &track_id, vec![hot(2_500), hot(6_000)]);
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(tally(), 4);

    // The USB cue editor, clearing all.
    let row = first_usb_playlist_track(&backend, &usb);
    let save = |cues: Vec<TrackCueInput>| {
        let saved = backend.save_usb_track_analysis_edits_with_progress(
            SaveUsbTrackAnalysisEditsRequest {
                usb_root: usb.to_string_lossy().to_string(),
                usb_analysis_path_raw: row.usb_analysis_path_raw.clone().unwrap(),
                usb_media_path_raw: row.usb_media_path.clone().unwrap(),
                bpm: row.bpm,
                key: None,
                duration_ms: row.duration_ms,
                first_beat_ms: None,
                cues: Some(cues),
                local_track_id: row.local_track_id.clone(),
                title: Some(row.title.clone()),
                artist: Some(row.artist.clone()),
                album: row.album.clone(),
            },
            |_, _, _| {},
        );
        assert!(saved.ok, "{saved:?}");
        row_cues(&saved.data.unwrap().track.unwrap())
    };
    assert_eq!(save(Vec::new()), None);
    assert_eq!(tally(), 6);
    assert_eq!(save(vec![hot(3_000)]).as_deref(), Some("1"), "lit at once");
    assert_eq!(tally(), 7);

    // An older export left it empty: it starts at the cues there were.
    open_usb_edb(&usb)
        .execute("UPDATE content SET cueUpdateCount = NULL", [])
        .unwrap();
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(tally(), 1);
}

/// Opens the stick's track in the cue editor, as the UI does.
fn open_usb_cue_editor(backend: &BackendCommands, usb: &Path) {
    let row = first_page_row(backend, usb);
    let detail = backend.get_usb_track_detail(GetUsbTrackDetailRequest {
        usb_root: usb.to_string_lossy().to_string(),
        usb_analysis_path_raw: row.usb_analysis_path_raw.clone().unwrap(),
        usb_media_path_raw: row.usb_media_path.clone(),
    });
    assert!(detail.ok, "{detail:?}");
}

/// Rewrites the exported `.DAT` and `.EXT` as a CDJ without a clock does:
/// always dated the same.
fn rewrite_bundle_on_player(usb: &Path, change: impl Fn(Vec<u8>) -> Vec<u8>) {
    let ext = only_exported_ext(usb);
    for path in [ext.with_extension("DAT"), ext] {
        fs::write(&path, change(fs::read(&path).unwrap())).unwrap();
        let player_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_704_067_200);
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(player_time).unwrap();
    }
}

fn move_cue(bytes: Vec<u8>, from: u32, to: u32) -> Vec<u8> {
    let mut out = bytes;
    for at in 0..out.len() - 40 {
        let time_at = match &out[at..at + 4] {
            b"PCPT" => at + 32,
            b"PCP2" => at + 20,
            _ => continue,
        };
        if out[time_at..time_at + 4] == from.to_be_bytes() {
            out[time_at..time_at + 4].copy_from_slice(&to.to_be_bytes());
        }
    }
    out
}

#[test]
fn a_second_change_on_a_player_without_a_clock_is_seen() {
    let root = tempdir().expect("temp root");
    let (backend, _, usb, track_id, _) = export_one_track_with_cues(root.path(), vec![hot(2_000)]);
    add_hot_cue_on_player(&usb, 8_000, 2);
    rewrite_bundle_on_player(&usb, |bytes| bytes);
    open_usb_cue_editor(&backend, &usb);
    assert_eq!(library_cues(&backend, &track_id), [2_000, 8_000]);
    // Moved at the next gig: same size, same date.
    rewrite_bundle_on_player(&usb, |bytes| move_cue(bytes, 8_000, 9_000));
    open_usb_cue_editor(&backend, &usb);
    assert_eq!(library_cues(&backend, &track_id), [2_000, 9_000]);
}

#[test]
fn a_cue_deleted_in_the_app_stays_deleted_after_an_upgrade() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), vec![hot(2_000), hot(6_000)]);
    // 0.9.0 remembered nothing; this version has written another track since.
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    db.execute(
        "UPDATE usb_track_cues SET usb_file_key = '/contents/other.mp3'",
        [],
    )
    .unwrap();
    save_library_cues(&backend, &track_id, vec![hot(6_000)]);
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(library_cues(&backend, &track_id), [6_000]);
    assert_eq!(stick_hot_cues(&usb), [6_000]);
}

#[test]
fn a_cue_imported_from_a_usb_and_moved_leaves_no_copy_there() {
    let root = tempdir().expect("temp root");
    let (_, _, usb, _, _) = export_one_track_with_cues(root.path(), vec![hot(2_000)]);
    let other = BackendCommands::new(root.path().join("other")).expect("other library");
    let row = first_usb_playlist_track(&other, &usb);
    let playlist_id = other
        .create_playlist(CreatePlaylistRequest {
            name: "USB Cue Edit".to_string(),
            folder_id: None,
        })
        .data
        .expect("playlist")
        .data
        .playlist_id;
    let added = other.add_track_candidates_to_playlists(AddTrackCandidatesToPlaylistsRequest {
        playlist_ids: vec![playlist_id.clone()],
        tracks: vec![AddTrackCandidate {
            track_id: Some(row.id.clone()),
            title: row.title.clone(),
            artist: row.artist.clone(),
            file_path: Some(row.file_path.clone()),
            file_size_bytes: row.file_size_bytes,
            usb_analysis_path: row.usb_analysis_path.clone(),
            ..Default::default()
        }],
        usb_root: Some(usb.to_string_lossy().to_string()),
        usb_root_valid: true,
    });
    let track_id = added.data.expect("added").data.resolutions[0]
        .track_id
        .clone()
        .expect("library id");
    assert_eq!(library_cues(&other, &track_id), [2_000]);
    other.analyze_new_tracks(AnalyzeNewTracksRequest {
        track_ids: vec![track_id.clone()],
        ..Default::default()
    });
    save_library_cues(&other, &track_id, vec![hot(3_000)]);
    export_again(&other, &usb, &playlist_id);
    assert_eq!(stick_hot_cues(&usb), [3_000]);
    export_again(&other, &usb, &playlist_id);
    assert_eq!(library_cues(&other, &track_id), [3_000]);
}

#[test]
fn a_cue_written_by_a_failed_export_is_the_apps_own() {
    let root = tempdir().expect("temp root");
    let (backend, _, usb, track_id, playlist_id) =
        export_one_track_with_cues(root.path(), vec![hot(2_000)]);
    save_library_cues(&backend, &track_id, vec![hot(2_000), hot(5_000)]);
    // It stops between the analysis files and the databases.
    let ext = only_exported_ext(&usb);
    let export = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        backend.export_to_usb_with_progress(
            ExportToUsbRequest {
                usb_root: Some(usb.to_string_lossy().to_string()),
                playlist_id: playlist_id.clone(),
                options: None,
                sort: None,
            },
            |_, _, _| {
                let written = read_cues_from_anlz(&fs::read(&ext).unwrap());
                let stop = written.iter().any(|cue| cue.position_ms == 5_000);
                assert!(!stop, "the stick is pulled out");
            },
        )
    }));
    assert!(export.is_err(), "the export was to stop");
    assert_eq!(stick_hot_cues(&usb), [2_000, 5_000]);
    save_library_cues(&backend, &track_id, vec![hot(2_000)]);
    export_again(&backend, &usb, &playlist_id);
    assert_eq!(library_cues(&backend, &track_id), [2_000]);
    assert_eq!(stick_hot_cues(&usb), [2_000]);
}

#[test]
fn a_tempo_save_on_the_usb_leaves_cues_the_library_lacks() {
    let root = tempdir().expect("temp root");
    let first: Vec<_> = (1..=7).map(|n| hot(n * 1_000)).collect();
    let (backend, _, usb, track_id, playlist_id) = export_one_track_with_cues(root.path(), first);
    // The library's eighth and the player's: no room for the player's.
    let eight: Vec<_> = (1..=8).map(|n| hot(n * 1_000)).collect();
    save_library_cues(&backend, &track_id, eight);
    add_hot_cue_on_player(&usb, 9_000, 8);
    open_usb_cue_editor(&backend, &usb);
    let row = first_page_row(&backend, &usb);
    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: row.usb_analysis_path_raw.clone().unwrap(),
            usb_media_path_raw: row.usb_media_path.clone().unwrap(),
            bpm: Some(127.0),
            key: None,
            duration_ms: row.duration_ms,
            first_beat_ms: None,
            cues: None,
            local_track_id: row.local_track_id.clone(),
            title: Some(row.title.clone()),
            artist: Some(row.artist.clone()),
            album: row.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "{saved:?}");
    export_again(&backend, &usb, &playlist_id);
    assert!(
        stick_pads(&usb).contains(&(9_000, 8)),
        "{:?}",
        stick_pads(&usb)
    );
}

#[test]
fn another_tracks_analysis_bundle_changes_no_library_cues() {
    let root = tempdir().expect("temp root");
    let (backend, _, usb, track_id, _) = export_one_track_with_cues(root.path(), vec![hot(2_000)]);
    rewrite_bundle_on_player(&usb, |bytes| {
        let bytes = backend::anlz::ensure_ppth_chunk(&bytes, "/Contents/Other/other.mp3");
        move_cue(bytes, 2_000, 7_000)
    });
    open_usb_cue_editor(&backend, &usb);
    assert_eq!(library_cues(&backend, &track_id), [2_000]);
}

#[test]
fn cues_copied_from_a_player_unmark_the_playlists_export() {
    let root = tempdir().expect("temp root");
    let (backend, data_dir, usb, _, playlist_id) =
        export_one_track_with_cues(root.path(), vec![hot(2_000)]);
    let db = rusqlite::Connection::open(data_dir.join("backend.db")).expect("open db");
    let exported = || -> bool {
        db.query_row(
            "SELECT last_exported_at IS NOT NULL FROM playlists WHERE id = ?1",
            [&playlist_id],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert!(exported());
    add_hot_cue_on_player(&usb, 8_000, 2);
    open_usb_cue_editor(&backend, &usb);
    assert!(!exported(), "another USB may lack the new cue");
    // Copied by the export itself, the playlist it writes is exported.
    add_hot_cue_on_player(&usb, 9_000, 3);
    export_again(&backend, &usb, &playlist_id);
    assert!(exported());
}

#[test]
fn a_cue_save_on_the_usb_leaves_the_players_loop() {
    let root = tempdir().expect("temp root");
    let (backend, _, usb, _, _) =
        export_one_track_with_cues(root.path(), vec![hot(2_000), hot(6_000)]);
    // The assumed shape of a loop: type 2 with an end time.
    rewrite_bundle_on_player(&usb, |mut bytes| {
        for at in 0..bytes.len() - 48 {
            let (kind, time) = match &bytes[at..at + 4] {
                b"PCPT" => (at + 28, at + 32),
                b"PCP2" => (at + 16, at + 20),
                _ => continue,
            };
            if bytes[time..time + 4] == 2_000u32.to_be_bytes() {
                bytes[kind] = 2;
                bytes[time + 4..time + 8].copy_from_slice(&3_000u32.to_be_bytes());
            }
        }
        bytes
    });
    let loops = || -> Vec<Vec<u8>> {
        let ext = only_exported_ext(&usb);
        [ext.with_extension("DAT"), ext]
            .iter()
            .flat_map(|path| {
                let bytes = fs::read(path).unwrap();
                bytes
                    .windows(48)
                    .filter(|entry| match &entry[..4] {
                        b"PCPT" => entry[28] == 2,
                        b"PCP2" => entry[16] == 2,
                        _ => false,
                    })
                    .map(<[u8]>::to_vec)
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let before = loops();
    assert!(!before.is_empty());

    let row = first_page_row(&backend, &usb);
    let saved = backend.save_usb_track_analysis_edits_with_progress(
        SaveUsbTrackAnalysisEditsRequest {
            usb_root: usb.to_string_lossy().to_string(),
            usb_analysis_path_raw: row.usb_analysis_path_raw.clone().unwrap(),
            usb_media_path_raw: row.usb_media_path.clone().unwrap(),
            bpm: row.bpm,
            key: None,
            duration_ms: row.duration_ms,
            first_beat_ms: None,
            cues: Some(vec![hot(2_000), hot(9_000)]),
            local_track_id: row.local_track_id.clone(),
            title: Some(row.title.clone()),
            artist: Some(row.artist.clone()),
            album: row.album.clone(),
        },
        |_, _, _| {},
    );
    assert!(saved.ok, "{saved:?}");
    assert_eq!(stick_hot_cues(&usb), [2_000, 9_000]);
    assert_eq!(loops(), before);
}
