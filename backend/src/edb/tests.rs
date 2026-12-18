use super::{
    PlaylistPlacement, move_content_entries, replace_export_playlist_row_with_identity,
    upsert_export_playlist_row_placed,
};
use tempfile::tempdir;

#[test]
fn upsert_export_playlist_row_moves_existing_playlist_to_front() {
    let temp = tempdir().expect("tempdir");
    let db_path = temp.path().join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          playlist_id_parent INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO playlist (playlist_id, name, attribute, playlist_id_parent, sequenceNo) VALUES
          (1, 'Old First', 0, 0, 0),
          (2, 'Exported', 0, 0, 1),
          (3, 'Child', 0, 99, 0),
          (4, 'Folder', 1, 0, 2);
        "#,
    )
    .expect("seed playlists");

    let playlist_name = "Exported";
    let playlist_id = upsert_export_playlist_row_placed(
        &conn,
        playlist_name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .expect("upsert existing playlist");
    assert_eq!(playlist_id, 2);

    let rows = conn
        .prepare(
            "SELECT playlist_id, sequenceNo FROM playlist WHERE attribute = 0 ORDER BY playlist_id",
        )
        .expect("prepare query")
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .expect("query rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect rows");
    assert_eq!(
        rows,
        vec![(1, 1), (2, 0), (3, 0)],
        "target root playlist should move first without shifting other parents"
    );
}

#[test]
fn replace_export_playlist_row_with_identity_relocates_folder_collider() {
    // Regression test: a target playlist_id that happens to already be
    // occupied by a FOLDER row (attribute != 0) must still be detected
    // and relocated. The old query/update pair scoped both the collision
    // check and the reassignment to `attribute = 0`, so a folder sitting
    // on the target id went completely undetected — the subsequent
    // INSERT then hit "UNIQUE constraint failed: playlist.playlist_id".
    let temp = tempdir().expect("tempdir");
    let db_path = temp.path().join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          playlist_id_parent INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO playlist (playlist_id, name, attribute, playlist_id_parent, sequenceNo) VALUES
          (5, 'Some Folder', 1, 0, 0);
        "#,
    )
    .expect("seed a folder occupying the target id");

    let playlist_name = "Top40";
    let playlist_id = replace_export_playlist_row_with_identity(&conn, playlist_name, 5, 0, &[])
        .expect("must relocate the folder collider instead of failing the UNIQUE constraint");
    assert_eq!(playlist_id, 5);

    let new_row: (String, i64) = conn
        .query_row(
            "SELECT name, attribute FROM playlist WHERE playlist_id = 5",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("target id now holds the new playlist row");
    assert_eq!(new_row, ("Top40".to_string(), 0));

    let folder_row: (String, i64) = conn
        .query_row(
            "SELECT name, attribute FROM playlist WHERE name = 'Some Folder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("folder must have been relocated, not lost");
    assert_eq!(
        folder_row.1, 1,
        "relocated row must keep its folder attribute"
    );
}

#[test]
fn upsert_export_playlist_row_reruns_produce_stable_contiguous_sequence() {
    // Regression test: a naive "increment every other sibling by 1" front-move
    // (the old implementation) stays correct for one sibling, but diverges
    // from the PDB side's fresh contiguous renumbering as soon as a sibling
    // sorts after the target, and drifts further on every repeated run. The
    // PDB writer (`move_playlist_tree_row_to_front`) always recomputes a
    // tight 0..N-1 sequence from current relative order, so eDB must match
    // that exactly (same values, not just same relative order) or strict
    // parity's "Playlist ordering parity" check fails for every sibling.
    let temp = tempdir().expect("tempdir");
    let db_path = temp.path().join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          playlist_id_parent INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO playlist (playlist_id, name, attribute, playlist_id_parent, sequenceNo) VALUES
          (1, 'A0', 0, 0, 0),
          (2, 'A1', 0, 0, 1),
          (3, 'Target', 0, 0, 2),
          (4, 'A2', 0, 0, 3),
          (5, 'A3', 0, 0, 4);
        "#,
    )
    .expect("seed playlists");

    let playlist_name = "Target";

    let expected_after_one_run = vec![(1, 1), (2, 2), (3, 0), (4, 3), (5, 4)];
    for _ in 0..2 {
        let playlist_id = upsert_export_playlist_row_placed(
            &conn,
            playlist_name,
            PlaylistPlacement::MoveToFront,
            None,
        )
        .expect("upsert existing playlist");
        assert_eq!(playlist_id, 3);
        let rows = conn
            .prepare(
                "SELECT playlist_id, sequenceNo FROM playlist WHERE attribute = 0 ORDER BY playlist_id",
            )
            .expect("prepare query")
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
            .expect("query rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect rows");
        assert_eq!(
            rows, expected_after_one_run,
            "sequenceNo must be a fresh contiguous 0..N-1 sequence (matching PDB's \
             recomputed sort_order) on every run, not an unconditional +1 to every \
             other sibling"
        );
    }
}

#[test]
fn upsert_export_playlist_row_sanitizes_metadata_name() {
    let temp = tempdir().expect("tempdir");
    let db_path = temp.path().join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE playlist (
          playlist_id INTEGER PRIMARY KEY,
          name TEXT,
          attribute INTEGER,
          sequenceNo INTEGER
        );
        CREATE TABLE playlist_content (
          playlist_id INTEGER,
          content_id INTEGER,
          sequenceNo INTEGER
        );
        "#,
    )
    .expect("create playlist table");

    let playlist_name = "Bad\0Name";
    let playlist_id = upsert_export_playlist_row_placed(
        &conn,
        playlist_name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .expect("upsert playlist");
    assert_eq!(playlist_id, 1);

    let name = conn
        .query_row(
            "SELECT name FROM playlist WHERE playlist_id = 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .expect("load playlist name");
    assert_eq!(name, "BadName");
}

#[test]
fn new_export_playlist_row_leaves_image_null_like_rekordbox() {
    let temp = tempdir().expect("tempdir");
    let db_path = temp.path().join("exportLibrary.db");
    let conn = rusqlite::Connection::open(&db_path).expect("create sqlite db");
    conn.execute_batch(
        r#"
        CREATE TABLE playlist(playlist_id integer primary key, sequenceNo integer,
            name varchar, image_id integer, attribute integer, playlist_id_parent integer);
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        -- A template row with an image a new playlist must not inherit.
        INSERT INTO playlist VALUES (1, 0, 'Old', 7, 0, 0);
        "#,
    )
    .expect("seed playlists");

    let playlist_name = "New";
    let playlist_id = upsert_export_playlist_row_placed(
        &conn,
        playlist_name,
        PlaylistPlacement::MoveToFront,
        None,
    )
    .expect("upsert playlist");

    let row = conn
        .query_row(
            "SELECT image_id, attribute, playlist_id_parent FROM playlist WHERE playlist_id = ?1",
            [playlist_id],
            |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        )
        .expect("load playlist row");
    // rekordbox 6 and 7: image NULL, attribute and parent 0.
    assert_eq!(row, (None, Some(0), Some(0)));
}

#[test]
fn encrypted_edb_opens_with_its_derived_key_read_only_and_read_write() {
    let temp = tempdir().expect("tempdir");
    let db_path = temp.path().join("exportLibrary.db");
    super::initialize_fullshape_edb(&db_path, "2026-01-01").expect("create eDB");
    let salt = super::edb_salt(&db_path).expect("an encrypted eDB has a salt");

    let ro = super::open_edb_at(&db_path).expect("read-only open");
    // Only an open with the derived key adds it.
    let memo = super::EDB_KEY_BY_SALT.get().expect("memo");
    assert!(memo.lock().unwrap().contains_key(&salt));
    let tables = |conn: &rusqlite::Connection| -> i64 {
        conn.query_row("SELECT COUNT(1) FROM sqlite_master", [], |r| r.get(0))
            .unwrap()
    };
    let rw = super::open_edb_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("read-write open");
    assert_eq!(tables(&ro), tables(&rw));
    rw.execute("UPDATE property SET deviceName = 'STICK'", [])
        .expect("write through the derived key");
    drop(rw);
    drop(ro);
    let again = super::open_edb_at(&db_path).expect("reopen after a write");
    let name: String = again
        .query_row("SELECT deviceName FROM property", [], |r| r.get(0))
        .unwrap();
    assert_eq!(name, "STICK");
}

#[test]
fn move_content_entries_keeps_every_playlist_occurrence() {
    let conn = rusqlite::Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(
        r#"
        CREATE TABLE playlist_content (playlist_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        CREATE TABLE history_content (history_id INTEGER, content_id INTEGER, sequenceNo INTEGER);
        INSERT INTO playlist_content VALUES (1, 501, 1), (1, 502, 2), (2, 501, 1);
        INSERT INTO history_content VALUES (10, 501, 1);
        "#,
    )
    .expect("seed tables");

    let moved = move_content_entries(&conn, 501, 502).expect("move entries");
    assert_eq!(moved, 3);

    let mut playlist = conn
        .prepare("SELECT playlist_id, content_id, sequenceNo FROM playlist_content ORDER BY playlist_id, sequenceNo")
        .unwrap()
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    playlist.sort_unstable();
    assert_eq!(playlist, vec![(1, 502, 1), (1, 502, 2), (2, 502, 1)]);

    let history: Vec<_> = conn
        .prepare("SELECT history_id, content_id, sequenceNo FROM history_content")
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(history, vec![(10, 502, 1)]);
}
