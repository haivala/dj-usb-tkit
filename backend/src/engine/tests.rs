use super::*;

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
    let raw = q_uncompress(&encode_beat_data(44100.0, 6000, &grid));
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
    let dir = tempfile::tempdir().unwrap();
    let db_dir = dir.path().join("Database2");
    let library = sample_library();
    write_engine_m_db(&db_dir, &library).unwrap();
    ensure_aux_dbs(&db_dir, &library.db_uuid).unwrap();

    let conn = Connection::open(db_dir.join("m.db")).unwrap();
    let ok: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(user_version, USER_VERSION);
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
        assert!(compatible_db_uuid(&db_dir.join(name)).is_some(), "{name}");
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
    let dir = tempfile::tempdir().unwrap();
    let db_dir = dir.path().join("Database2");
    let mut library = sample_library();
    write_engine_m_db(&db_dir, &library).unwrap();
    ensure_aux_dbs(&db_dir, &library.db_uuid).unwrap();
    let hm_uuid = compatible_db_uuid(&db_dir.join("hm.db")).unwrap();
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
    ensure_aux_dbs(&db_dir, &library.db_uuid).unwrap();

    assert!(!db_dir.join("m.db-journal").exists());
    assert_eq!(compatible_db_uuid(&db_dir.join("hm.db")).unwrap(), hm_uuid);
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
