use super::*;
use crate::blobs::*;

/// `bytes` as lowercase hex, as the device dumps below are written. Not
/// `pdb::bytes::hex`: this module stands alone.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
use std::io::Read;

fn q_uncompress(blob: &[u8]) -> Vec<u8> {
    let len = u32::from_be_bytes(blob[..4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&blob[4..])
        .read_to_end(&mut out)
        .unwrap();
    assert_eq!(out.len(), len);
    out
}

// An unset pad as a Mixstream Pro writes it: no label, offset -1.0, no colour.
const EMPTY_PAD: &str = "00bff000000000000000000000";

#[test]
fn empty_quick_cues_match_device() {
    let raw = q_uncompress(&encode_quick_cues(&[], None));
    let expected = format!(
        "0000000000000008{}bff000000000000000bff0000000000000",
        EMPTY_PAD.repeat(8)
    );
    assert_eq!(raw.len(), 129);
    assert_eq!(hex(&raw), expected);
}

#[test]
fn quick_cues_match_device_two_cue_track() {
    // "Dare to Jazz" on the Mixstream: pads 1 and 2, no main cue.
    let cue = |label: &str, offset: f64, argb: [u8; 4]| {
        Some(EngineCue {
            label: label.into(),
            sample_offset: offset,
            argb,
        })
    };
    let raw = q_uncompress(&encode_quick_cues(
        &[
            cue("Cue 1", 354035.0, [0xff, 0xde, 0x44, 0xcf]),
            cue("Cue 2", 1346594.0, [0xff, 0xe1, 0x25, 0x25]),
        ],
        None,
    ));
    let pad = |label: &str, offset: f64, argb: &str| {
        format!(
            "{:02x}{}{}{argb}",
            label.len(),
            hex(label.as_bytes()),
            hex(&offset.to_be_bytes())
        )
    };
    let expected = format!(
        "0000000000000008{}{}{}bff000000000000000bff0000000000000",
        pad("Cue 1", 354035.0, "ffde44cf"),
        pad("Cue 2", 1346594.0, "ffe12525"),
        EMPTY_PAD.repeat(6)
    );
    assert_eq!(hex(&raw), expected);
}

#[test]
fn empty_loops_match_device() {
    let slot = "00000000000000f0bf000000000000f0bf000000000000";
    assert_eq!(
        hex(&encode_empty_loops()),
        format!("0800000000000000{}", slot.repeat(8))
    );
}

#[test]
fn engine_key_follows_circle_of_fifths() {
    assert_eq!(engine_key_from_camelot(8, false), Some(0)); // C
    assert_eq!(engine_key_from_camelot(8, true), Some(1)); // Am
    assert_eq!(engine_key_from_camelot(9, false), Some(2)); // G
    assert_eq!(engine_key_from_camelot(7, true), Some(23)); // Dm
    assert_eq!(engine_key_from_camelot(7, false), Some(22)); // F
    assert_eq!(engine_key_from_camelot(1, true), Some(11)); // G#m
    assert_eq!(engine_key_from_camelot(13, true), None);
}

#[test]
fn label_is_cut_at_char_boundary() {
    let mut out = Vec::new();
    push_label(&mut out, &"ä".repeat(200));
    assert_eq!(out[0], 254);
    assert!(std::str::from_utf8(&out[1..]).is_ok());
}

#[test]
fn beat_data_layout() {
    let grid = [
        GridMarker {
            sample_offset: -100.0,
            beat_number: -1,
            beats_until_next: 10,
        },
        GridMarker {
            sample_offset: 5000.0,
            beat_number: 9,
            beats_until_next: 0,
        },
    ];
    let raw = q_uncompress(&encode_beat_data(
        SchemaVersion::V3_0_2,
        44100.0,
        6000,
        &grid,
    ));
    assert_eq!(raw.len(), 17 + 2 * (8 + 2 * 24));
    assert_eq!(&raw[..8], &44100.0f64.to_be_bytes());
    assert_eq!(&raw[8..16], &6000.0f64.to_be_bytes());
    assert_eq!(raw[16], 1);
    assert_eq!(&raw[17..25], &2i64.to_be_bytes());
    assert_eq!(&raw[25..33], &(-100.0f64).to_le_bytes());
    assert_eq!(&raw[33..41], &(-1i64).to_le_bytes());
    assert_eq!(&raw[41..45], &10i32.to_le_bytes());
    assert_eq!(&raw[73..81], &2i64.to_be_bytes());
}

fn sample_library() -> EngineLibrary {
    let track = |id: i64, path: &str| EngineTrack {
        id,
        path: path.into(),
        filename: path.rsplit('/').next().unwrap().into(),
        title: Some(format!("T{id}")),
        hot_cues: vec![None; HOT_CUE_SLOTS],
        ..EngineTrack::default()
    };
    EngineLibrary {
        db_uuid: "11111111-2222-3333-4444-555555555555".into(),
        pdb_sequence: Some(1476),
        track_id_floor: 1,
        tracks: vec![
            track(3, "../Contents/c.mp3"),
            track(1, "../Contents/a.mp3"),
            track(2, "../Contents/b.mp3"),
        ],
        playlists: vec![
            EnginePlaylist {
                id: 1,
                parent_id: 0,
                title: "Folder".into(),
                track_ids: vec![],
            },
            EnginePlaylist {
                id: 2,
                parent_id: 1,
                title: "Inner".into(),
                track_ids: vec![3, 1, 2, 3],
            },
            EnginePlaylist {
                id: 3,
                parent_id: 0,
                title: "Second".into(),
                track_ids: vec![2],
            },
            EnginePlaylist {
                id: 4,
                parent_id: 1,
                title: "Inner 2".into(),
                track_ids: vec![1, 2],
            },
        ],
        album_art: vec![EngineAlbumArt {
            id: 1,
            ..EngineAlbumArt::default()
        }],
        ..EngineLibrary::default()
    }
}

fn list_order(conn: &Connection, list_id: i64) -> Vec<i64> {
    // The first entity is the one no other entity points to.
    let mut order = Vec::new();
    let mut current: Option<i64> = conn
        .query_row(
            "SELECT id FROM PlaylistEntity e WHERE listId = ?1 AND id NOT IN
                   (SELECT nextEntityId FROM PlaylistEntity WHERE listId = ?1)",
            params![list_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    while let Some(id) = current {
        let (track, next): (i64, i64) = conn
            .query_row(
                "SELECT trackId, nextEntityId FROM PlaylistEntity WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        order.push(track);
        current = (next != 0).then_some(next);
    }
    order
}

#[test]
fn playlist_writer_folds_repeats_until_engine_format_supports_them() {
    let dir = tempfile::tempdir().unwrap();
    let db_dir = dir.path().join("Database2");
    let mut library = sample_library();
    library.playlists = vec![EnginePlaylist {
        id: 1,
        parent_id: 0,
        title: "Repeats".into(),
        track_ids: vec![1, 2, 1],
    }];
    write_engine_m_db(&db_dir, &library).unwrap();

    let conn = Connection::open(db_dir.join("m.db")).unwrap();
    assert_eq!(list_order(&conn, 1), [1, 2]);
    let err = conn
        .execute(
            "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, membershipReference)
             VALUES (1, 1, ?1, 0, 0)",
            params![library.db_uuid],
        )
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(
            "UNIQUE constraint failed: PlaylistEntity.listId, PlaylistEntity.databaseUuid, PlaylistEntity.trackId"
        ),
        "{err}"
    );
}

#[test]
fn writes_library_with_linked_lists() {
    for schema in SchemaVersion::SUPPORTED {
        writes_library_with_linked_lists_as(schema);
    }
}

fn writes_library_with_linked_lists_as(schema: SchemaVersion) {
    let dir = tempfile::tempdir().unwrap();
    let db_dir = dir.path().join("Database2");
    let library = EngineLibrary {
        schema,
        ..sample_library()
    };
    write_engine_m_db(&db_dir, &library).unwrap();
    ensure_aux_dbs(&db_dir, &library.db_uuid, schema).unwrap();
    assert_eq!(
        read_schema_version(&db_dir.join("m.db")),
        Some(schema.number())
    );

    let conn = Connection::open(db_dir.join("m.db")).unwrap();
    let ok: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(user_version, schema.user_version());
    let counter: i64 = conn
        .query_row(
            "SELECT lastRekordBoxLibraryImportReadCounter FROM Information",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(counter, 1476);

    // Siblings chain first-to-last through `nextListId`, as the device
    // writes them (its `PlaylistPath` view numbers them back to front).
    let siblings = |parent: i64| -> Vec<String> {
        let mut out = Vec::new();
        let mut current: Option<i64> = conn
            .query_row(
                "SELECT id FROM Playlist WHERE parentListId = ?1 AND id NOT IN
                       (SELECT nextListId FROM Playlist WHERE parentListId = ?1)",
                params![parent],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        while let Some(id) = current {
            let (title, next): (String, i64) = conn
                .query_row(
                    "SELECT title, nextListId FROM Playlist WHERE id = ?1",
                    params![id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            out.push(title);
            current = (next != 0).then_some(next);
        }
        out
    };
    assert_eq!(siblings(0), ["Folder", "Second"]);
    assert_eq!(siblings(1), ["Inner", "Inner 2"]);
    let path: String = conn
        .query_row("SELECT path FROM PlaylistPath WHERE id = 4", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(path, "Folder;Inner 2;");
    assert_eq!(list_order(&conn, 2), [3, 1, 2]);
    assert_eq!(list_order(&conn, 4), [1, 2]);
    assert_eq!(list_order(&conn, 3), [2]);

    let origin: (String, i64) = conn
        .query_row(
            "SELECT originDatabaseUuid, originTrackId FROM Track WHERE id = 3",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(origin, (library.db_uuid.clone(), 3));
    let perf: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM PerformanceData WHERE quickCues IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(perf, 3);

    for name in ["hm.db", "sm.db", "stm.db"] {
        assert!(
            compatible_db_uuid(&db_dir.join(name), schema).is_some(),
            "{name}"
        );
    }
    assert!(
        db_dir
            .join(ENGINE_OVERVIEW_DIR)
            .join(&library.db_uuid)
            .is_dir()
    );
}

#[test]
fn rebuild_keeps_ids_uuid_and_aux_dbs() {
    for schema in SchemaVersion::SUPPORTED {
        rebuild_keeps_ids_uuid_and_aux_dbs_as(schema);
    }
}

fn rebuild_keeps_ids_uuid_and_aux_dbs_as(schema: SchemaVersion) {
    let dir = tempfile::tempdir().unwrap();
    let db_dir = dir.path().join("Database2");
    let mut library = EngineLibrary {
        schema,
        ..sample_library()
    };
    write_engine_m_db(&db_dir, &library).unwrap();
    ensure_aux_dbs(&db_dir, &library.db_uuid, schema).unwrap();
    let hm_uuid = compatible_db_uuid(&db_dir.join("hm.db"), schema).unwrap();
    // A stale journal next to the old file must not be replayed onto the new one.
    std::fs::write(db_dir.join("m.db-journal"), b"").unwrap();

    let previous = read_previous_library(&db_dir.join("m.db")).unwrap();
    assert_eq!(previous.db_uuid, library.db_uuid);
    assert_eq!(previous.track_seq, 3);
    assert_eq!(previous.track_ids_by_path["../Contents/b.mp3"], 2);

    // Drop track 3, add a new one: it gets id 4, not the freed 3.
    library.tracks.retain(|t| t.id != 3);
    library
        .playlists
        .iter_mut()
        .for_each(|p| p.track_ids.retain(|id| *id != 3));
    library.track_id_floor = previous.track_seq + 1;
    library.tracks.push(EngineTrack {
        id: 4,
        path: "../Contents/d.mp3".into(),
        filename: "d.mp3".into(),
        hot_cues: vec![None; HOT_CUE_SLOTS],
        ..EngineTrack::default()
    });
    write_engine_m_db(&db_dir, &library).unwrap();
    ensure_aux_dbs(&db_dir, &library.db_uuid, schema).unwrap();

    assert!(!db_dir.join("m.db-journal").exists());
    assert_eq!(
        compatible_db_uuid(&db_dir.join("hm.db"), schema).unwrap(),
        hm_uuid
    );
    let conn = Connection::open(db_dir.join("m.db")).unwrap();
    let ids: Vec<i64> = conn
        .prepare("SELECT id FROM Track ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids, [1, 2, 4]);
    // The schema itself refuses a recycled id.
    let recycled = conn.execute(
        "INSERT INTO Track (id, path) VALUES (3, '../Contents/x.mp3')",
        [],
    );
    assert!(recycled.is_err());
}

#[test]
fn schema_version_is_made_from_its_number() {
    assert_eq!(SchemaVersion::new(2, 21, 0), Some(SchemaVersion::V2_21_0));
    assert_eq!(SchemaVersion::new(3, 0, 2), Some(SchemaVersion::V3_0_2));
    assert_eq!(SchemaVersion::new(3, 0, 1), None);
    assert_eq!(SchemaVersion::V2_21_0.to_string(), "2.21.0");
    assert_eq!(SchemaVersion::default(), SchemaVersion::LATEST);
    // The newest one not newer than the library: its players read it.
    assert_eq!(
        SchemaVersion::for_existing(2, 21, 2),
        SchemaVersion::V2_21_0
    );
    assert_eq!(SchemaVersion::for_existing(3, 0, 0), SchemaVersion::V2_21_0);
    assert_eq!(SchemaVersion::for_existing(3, 0, 2), SchemaVersion::V3_0_2);
    assert_eq!(SchemaVersion::for_existing(3, 1, 0), SchemaVersion::V3_0_2);
    assert_eq!(
        SchemaVersion::for_existing(2, 18, 0),
        SchemaVersion::V2_21_0
    );
}

fn analyzed_library(schema: SchemaVersion) -> EngineLibrary {
    let mut library = EngineLibrary {
        schema,
        ..sample_library()
    };
    let track = &mut library.tracks[0];
    track.sample_rate = Some(44100.0);
    track.sample_count = Some(441_000);
    track.key = Some(3);
    track.grid = vec![
        GridMarker {
            sample_offset: 0.0,
            beat_number: 0,
            beats_until_next: 20,
        },
        GridMarker {
            sample_offset: 441_000.0,
            beat_number: 20,
            beats_until_next: 0,
        },
    ];
    track.overview = Some(vec![[1, 2, 3]; OVERVIEW_ENTRIES]);
    library
}

/// The uncompressed blobs of track `id`, read through `PerformanceData`
/// (a table in 3.x, a view over `Track` in 2.x).
fn performance_blobs(conn: &Connection, id: i64) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    conn.query_row(
        "SELECT trackData, overviewWaveFormData, beatData FROM PerformanceData
         WHERE trackId = ?1",
        params![id],
        |row| {
            Ok((
                q_uncompress(&row.get::<_, Vec<u8>>(0)?),
                q_uncompress(&row.get::<_, Vec<u8>>(1)?),
                q_uncompress(&row.get::<_, Vec<u8>>(2)?),
            ))
        },
    )
    .unwrap()
}

#[test]
fn blobs_have_each_versions_device_layout() {
    for (schema, track_len, overview_len, beat_extra) in [
        (SchemaVersion::V2_21_0, 44, 3099, 9),
        (SchemaVersion::V3_0_2, 68, 3091, 0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let library = analyzed_library(schema);
        let id = library.tracks[0].id;
        write_engine_m_db(dir.path(), &library).unwrap();
        let conn = Connection::open(dir.path().join("m.db")).unwrap();
        let (track, overview, beat) = performance_blobs(&conn, id);

        assert_eq!(track.len(), track_len, "{schema}");
        assert_eq!(&track[16..20], &3i32.to_be_bytes(), "{schema}: key");
        assert!(track[44..].iter().all(|b| *b == 0), "{schema}");

        assert_eq!(overview.len(), overview_len, "{schema}");
        assert_eq!(&overview[..8], &1024i64.to_be_bytes(), "{schema}");
        let per_entry_at = if schema.is_v2() {
            assert_eq!(&overview[8..16], &1024i64.to_be_bytes(), "{schema}");
            16
        } else {
            8
        };
        assert_eq!(
            &overview[per_entry_at..per_entry_at + 8],
            &(441_000.0f64 / 1024.0).to_be_bytes(),
            "{schema}"
        );
        assert_eq!(&overview[overview.len() - 3..], &[1, 2, 3], "{schema}");

        assert_eq!(beat.len(), 17 + 2 * (8 + 2 * 24) + beat_extra, "{schema}");
        if schema.is_v2() {
            // The blobs are `Track` columns; the view only shows them.
            let in_track: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM Track WHERE trackData IS NOT NULL",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(in_track, 1);
        }
        let analyzed: Vec<i64> = conn
            .prepare("SELECT isAnalyzed FROM Track ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        // Track 3 is the analyzed one.
        assert_eq!(analyzed, [0, 0, 1], "{schema}");
    }
}

#[test]
fn previous_library_is_read_from_either_version() {
    for schema in SchemaVersion::SUPPORTED {
        let dir = tempfile::tempdir().unwrap();
        let library = EngineLibrary {
            schema,
            ..sample_library()
        };
        write_engine_m_db(dir.path(), &library).unwrap();
        let previous = read_previous_library(&dir.path().join("m.db")).unwrap();
        assert_eq!(previous.db_uuid, library.db_uuid, "{schema}");
        assert_eq!(previous.track_seq, 3, "{schema}");
        assert_eq!(
            read_pdb_import_counter(&dir.path().join("m.db")),
            Some(1476),
            "{schema}"
        );
    }
}

/// One history session in `hm.db`: a played track with its blobs, a list
/// and the list's entry.
fn add_history(hm: &Path) {
    let conn = Connection::open(hm).unwrap();
    conn.execute(
        "INSERT INTO Track (id, path, title, originDatabaseUuid, originTrackId)
         VALUES (5, '../Contents/a.mp3', 'Played', 'library-uuid', 1)",
        [],
    )
    .unwrap();
    let blob = encode_track_data(SchemaVersion::LATEST, 44100.0, 441_000, Some(3));
    conn.execute(
        "UPDATE PerformanceData SET trackData = ?1, isAnalyzed = 1 WHERE trackId = 5",
        params![blob],
    )
    .unwrap_or_else(|_| {
        // 3.x: `isAnalyzed` is a `Track` column only.
        conn.execute(
            "UPDATE PerformanceData SET trackData = ?1 WHERE trackId = 5",
            params![blob],
        )
        .unwrap()
    });
    conn.execute(
        "INSERT INTO Historylist (id, sessionId, title, startTime, originDriveName,
           originDatabaseUuid, originListId, isDeleted, editTime)
         VALUES (2, 'session', 'Friday', 1700000000, 'Player', 'hm-uuid', 2, 0, 1700000000)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO HistorylistEntity (id, listId, trackId, startTime)
         VALUES (7, 2, 5, 1700000100)",
        [],
    )
    .unwrap();
}

fn history(hm: &Path) -> (String, i64, Vec<u8>, (String, i64, i64)) {
    let conn = Connection::open(hm).unwrap();
    let title: String = conn
        .query_row("SELECT title FROM Track WHERE id = 5", [], |row| row.get(0))
        .unwrap();
    let start: i64 = conn
        .query_row(
            "SELECT startTime FROM HistorylistEntity WHERE id = 7 AND listId = 2 AND trackId = 5",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let track_data: Vec<u8> = conn
        .query_row(
            "SELECT trackData FROM PerformanceData WHERE trackId = 5",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let list = conn
        .query_row(
            "SELECT title, startTime, editTime FROM Historylist WHERE id = 2",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    (title, start, track_data, list)
}

#[test]
fn a_version_switch_converts_the_history_and_keeps_its_uuid() {
    for (from, to) in [
        (SchemaVersion::V3_0_2, SchemaVersion::V2_21_0),
        (SchemaVersion::V2_21_0, SchemaVersion::V3_0_2),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db_dir = dir.path();
        ensure_aux_dbs(db_dir, "library-uuid", from).unwrap();
        let hm = db_dir.join("hm.db");
        add_history(&hm);
        let before = history(&hm);
        let uuids: Vec<String> = ["hm.db", "sm.db", "stm.db"]
            .iter()
            .map(|name| compatible_db_uuid(&db_dir.join(name), from).unwrap())
            .collect();

        ensure_aux_dbs(db_dir, "library-uuid", to).unwrap();
        assert_eq!(history(&hm), before, "{from} to {to}");
        for (name, uuid) in ["hm.db", "sm.db", "stm.db"].iter().zip(&uuids) {
            assert_eq!(
                compatible_db_uuid(&db_dir.join(name), to).as_ref(),
                Some(uuid),
                "{from} to {to}: {name}"
            );
        }
        let conn = Connection::open(&hm).unwrap();
        let user_version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(user_version, to.user_version());
        let ok: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
        // The new version's triggers are in place: a new track gets its
        // `PerformanceData` row (3.x) or view row (2.x).
        conn.execute("INSERT INTO Track (path) VALUES ('../Contents/b.mp3')", [])
            .unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM PerformanceData", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 2, "{from} to {to}");
        drop(conn);

        // And back, with nothing lost on the way.
        ensure_aux_dbs(db_dir, "library-uuid", from).unwrap();
        let (title, start, track_data, list) = history(&hm);
        assert_eq!(
            (title, start, track_data),
            (before.0.clone(), before.1, before.2.clone())
        );
        assert_eq!(list, before.3);
    }
}
