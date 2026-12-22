//! The database files: reading what a rebuild keeps, writing `m.db`, the
//! other databases the player expects, and removing a library.

use super::*;
use crate::blobs::*;

/// The library database, in [`engine_db_dir`].
const M_DB: &str = "m.db";

pub fn engine_db_dir(usb_root: &Path) -> PathBuf {
    usb_root.join(ENGINE_LIBRARY_DIR).join(ENGINE_DB_DIR)
}

/// The USB's library database (`Database2/m.db`).
pub fn engine_m_db_path(usb_root: &Path) -> PathBuf {
    engine_db_dir(usb_root).join(M_DB)
}

/// An existing database file, opened read-only; `None` when there is none
/// or it can't be opened.
fn open_existing(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

pub(crate) fn close_db(conn: Connection) -> EngineResult<()> {
    conn.close().map_err(|(_, err)| EngineError::from(err))
}

/// Read what a rebuild keeps from an existing `m.db`, of either schema
/// version; `None` when there is none or it isn't a 2.x or 3.x library.
pub fn read_previous_library(m_db: &Path) -> Option<PreviousLibrary> {
    let conn = open_existing(m_db)?;
    let (db_uuid, major, current_played_indicator): (String, i64, Option<i64>) = conn
        .query_row(
            "SELECT uuid, schemaVersionMajor, currentPlayedIndiciator FROM Information LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok()?;
    if !(2..=3).contains(&major) || db_uuid.is_empty() {
        return None;
    }
    let track_seq = conn
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'Track'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .ok()?
        .unwrap_or(0);
    let mut previous = PreviousLibrary {
        db_uuid,
        current_played_indicator,
        track_seq,
        ..PreviousLibrary::default()
    };
    let mut stmt = conn
        .prepare("SELECT id, path, isPlayed, timeLastPlayed, playedIndicator FROM Track")
        .ok()?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                PlayedState {
                    is_played: row.get(2)?,
                    time_last_played: row.get(3)?,
                    played_indicator: row.get(4)?,
                },
            ))
        })
        .ok()?;
    for (id, path, played) in rows.flatten() {
        let Some(path) = path else { continue };
        previous.track_seq = previous.track_seq.max(id);
        previous.track_ids_by_path.insert(path.clone(), id);
        previous.played_by_path.insert(path, played);
    }
    Some(previous)
}

/// The `export.pdb` sequence an existing `m.db` was written for (or the player
/// last imported); `None` when there is no readable library or no import yet.
pub fn read_pdb_import_counter(m_db: &Path) -> Option<i64> {
    open_existing(m_db)?
        .query_row(
            "SELECT lastRekordBoxLibraryImportReadCounter FROM Information LIMIT 1",
            [],
            |row| row.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
}

/// An existing database's schema version (`Information`), as a player or
/// this crate wrote it; `None` when there is no readable database.
pub fn read_schema_version(db: &Path) -> Option<(i64, i64, i64)> {
    open_existing(db)?
        .query_row(
            "SELECT schemaVersionMajor, schemaVersionMinor, schemaVersionPatch
             FROM Information LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok()
}

/// Write `library` as `<dir>/m.db`, replacing any existing one. The database
/// is built next to it and renamed into place, so a failed write leaves the old
/// library intact.
pub fn write_engine_m_db(dir: &Path, library: &EngineLibrary) -> EngineResult<()> {
    std::fs::create_dir_all(dir)?;
    // Built on the local disk and copied over whole: SQLite's many small
    // writes and journal syncs take minutes on a USB stick.
    let local = local_db_path("m");
    let built = build_m_db(&local, library);
    let copied = built.and_then(|()| copy_db(&local, &dir.join(M_DB)));
    remove_db_files(&local)?;
    copied
}

/// A new database file's path in the temporary folder.
fn local_db_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("engine-{name}-{}.db", uuid::Uuid::new_v4()))
}

pub(crate) fn build_m_db(path: &Path, library: &EngineLibrary) -> EngineResult<()> {
    let mut conn = create_db(path, library.schema, library.schema.m_schema())?;
    let tx = conn.transaction()?;
    insert_information(
        &tx,
        library.schema,
        &library.db_uuid,
        library.current_played_indicator,
        library.pdb_sequence.map(i64::from),
    )?;
    insert_album_art(&tx, &library.album_art)?;
    insert_tracks(&tx, library)?;
    insert_playlists(&tx, library)?;
    tx.commit()?;
    close_db(conn)
}

/// Put the database built at `local` in place of `target`: copied next to
/// it, its bytes synced to the drive, then renamed over it.
pub(crate) fn copy_db(local: &Path, target: &Path) -> EngineResult<()> {
    let mut tmp_name = target.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    remove_db_files(&tmp)?;
    std::fs::copy(local, &tmp)?;
    // Before the rename, so it can't reach the drive ahead of the bytes.
    // Windows flushes only through a handle opened for writing.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp)?
        .sync_all()?;
    // A leftover journal would be replayed onto the new file.
    remove_db_files(target)?;
    std::fs::rename(&tmp, target)?;
    Ok(())
}

/// Make `hm.db`, `sm.db` and `stm.db` `schema`, with the `OverviewData/<uuid>`
/// folders the player keeps per database. One already at `schema` is left
/// alone; one at the other version is converted, keeping its rows (the play
/// history) and uuid; a missing or unreadable one is created empty.
pub fn ensure_aux_dbs(dir: &Path, m_db_uuid: &str, schema: SchemaVersion) -> EngineResult<()> {
    std::fs::create_dir_all(dir)?;
    let mut overview_uuids = vec![m_db_uuid.to_string()];
    for (name, ddl, overview) in [
        ("hm.db", schema.hm_schema(), true),
        ("sm.db", schema.stm_schema(), false),
        ("stm.db", schema.stm_schema(), true),
    ] {
        let path = dir.join(name);
        let uuid = match compatible_db_uuid(&path, schema) {
            Some(uuid) => uuid,
            None => match db_uuid(&path).filter(|_| {
                read_schema_version(&path).is_some_and(|number| (2..=3).contains(&number.0))
            }) {
                Some(uuid) => {
                    convert_db(&path, schema, ddl)?;
                    uuid
                }
                None => {
                    let uuid = uuid::Uuid::new_v4().to_string();
                    remove_db_files(&path)?;
                    let conn = create_db(&path, schema, ddl)?;
                    insert_information(&conn, schema, &uuid, None, None)?;
                    close_db(conn)?;
                    uuid
                }
            },
        };
        if overview {
            overview_uuids.push(uuid);
        }
    }
    for uuid in overview_uuids {
        std::fs::create_dir_all(dir.join(ENGINE_OVERVIEW_DIR).join(uuid))?;
    }
    Ok(())
}

/// Delete the library (`m.db`) and the player's play history (`hm.db`), with
/// their `OverviewData/<uuid>` folders: the next write starts a new library
/// with no tracks marked played and an empty history. What a purge export
/// leaves. Returns whether there was anything to delete.
pub fn remove_library_and_history(dir: &Path) -> EngineResult<bool> {
    let mut removed = false;
    for name in [M_DB, "hm.db"] {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        if let Some(uuid) = db_uuid(&path) {
            let overview = dir.join(ENGINE_OVERVIEW_DIR).join(uuid);
            if overview.is_dir() {
                std::fs::remove_dir_all(&overview)?;
            }
        }
        remove_db_files(&path)?;
        removed = true;
    }
    Ok(removed)
}

/// A database's `Information.uuid`, whatever its schema version.
pub(crate) fn db_uuid(path: &Path) -> Option<String> {
    open_existing(path)?
        .query_row("SELECT uuid FROM Information LIMIT 1", [], |row| {
            row.get::<_, String>(0)
        })
        .ok()
        .filter(|uuid| !uuid.is_empty() && !uuid.contains(['/', '\\', '.']))
}

/// Rewrite the database at `path` as `schema` (DDL `ddl`), every row of the
/// old one in the tables both versions have, in the columns both have.
/// Built in the temporary folder, then put in place whole.
fn convert_db(path: &Path, schema: SchemaVersion, ddl: &str) -> EngineResult<()> {
    let local = local_db_path("convert");
    let converted = build_converted_db(path, &local, schema, ddl);
    let copied = converted.and_then(|()| copy_db(&local, path));
    remove_db_files(&local)?;
    copied
}

fn build_converted_db(
    old: &Path,
    local: &Path,
    schema: SchemaVersion,
    ddl: &str,
) -> EngineResult<()> {
    // The schema's statements, in order, from a scratch copy of it. Tables
    // are made first and filled before the triggers exist: the new schema's
    // triggers would add rows (3.0.2 makes a `PerformanceData` row per track)
    // and change timestamps the old rows already carry.
    let scratch = Connection::open_in_memory()?;
    scratch.execute_batch(ddl)?;
    let mut statements = Vec::<(String, String, String)>::new();
    {
        let mut stmt = scratch.prepare(
            "SELECT type, name, sql FROM sqlite_master
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid",
        )?;
        for row in stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))? {
            statements.push(row?);
        }
    }
    let mut conn = Connection::open(local)?;
    conn.execute_batch(&format!(
        "PRAGMA page_size = 4096; PRAGMA journal_mode = DELETE; PRAGMA user_version = {};",
        schema.user_version()
    ))?;
    conn.execute("ATTACH DATABASE ?1 AS old", params![old.to_string_lossy()])?;
    let tx = conn.transaction()?;
    let tables: Vec<&String> = statements
        .iter()
        .filter(|(kind, _, _)| kind == "table")
        .map(|(_, name, sql)| tx.execute_batch(sql).map(|()| name))
        .collect::<Result<_, _>>()?;
    for table in tables {
        let shared: Vec<String> = table_columns(&tx, "old", table)?
            .into_iter()
            .filter(|column| {
                table_columns(&tx, "main", table).is_ok_and(|new| new.contains(column))
            })
            .collect();
        if shared.is_empty() {
            continue;
        }
        let columns = shared
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        tx.execute(
            &format!(
                "INSERT INTO main.\"{table}\" ({columns}) SELECT {columns} FROM old.\"{table}\""
            ),
            [],
        )?;
    }
    if schema.is_v2() && !table_columns(&tx, "old", "PerformanceData")?.is_empty() {
        // From 3.x: the blobs move from the `PerformanceData` table into `Track`.
        // (`isAnalyzed` is a `Track` column in both.)
        let blobs = [
            "trackData",
            "overviewWaveFormData",
            "beatData",
            "quickCues",
            "loops",
            "thirdPartySourceId",
            "activeOnLoadLoops",
        ];
        let set = blobs
            .iter()
            .map(|column| format!("{column} = p.{column}"))
            .collect::<Vec<_>>()
            .join(", ");
        tx.execute(
            &format!(
                "UPDATE main.Track SET {set} FROM old.PerformanceData p WHERE p.trackId = Track.id"
            ),
            [],
        )?;
    }
    let (major, minor, patch) = schema.number();
    tx.execute(
        "UPDATE main.Information SET schemaVersionMajor = ?1, schemaVersionMinor = ?2,
           schemaVersionPatch = ?3",
        params![major, minor, patch],
    )?;
    for (kind, _, sql) in &statements {
        if kind != "table" {
            tx.execute_batch(sql)?;
        }
    }
    tx.commit()?;
    conn.execute("DETACH DATABASE old", [])?;
    close_db(conn)
}

/// The columns of `table` in the attached database `db`; empty when there
/// is no such table or view.
fn table_columns(conn: &Connection, db: &str, table: &str) -> EngineResult<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA {db}.table_info(\"{table}\")"))?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<_, _>>()?;
    Ok(columns)
}

pub(crate) fn compatible_db_uuid(path: &Path, schema: SchemaVersion) -> Option<String> {
    let conn = open_existing(path)?;
    let (uuid, version): (String, (i64, i64, i64)) = conn
        .query_row(
            "SELECT uuid, schemaVersionMajor, schemaVersionMinor, schemaVersionPatch
             FROM Information LIMIT 1",
            [],
            |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?))),
        )
        .ok()?;
    (version == schema.number() && !uuid.is_empty()).then_some(uuid)
}

pub(crate) fn remove_db_files(db: &Path) -> EngineResult<()> {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::remove_file(PathBuf::from(name)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn create_db(path: &Path, schema: SchemaVersion, ddl: &str) -> EngineResult<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(&format!(
        "PRAGMA page_size = 4096; PRAGMA journal_mode = DELETE; PRAGMA user_version = {};",
        schema.user_version()
    ))?;
    conn.execute_batch(ddl)?;
    Ok(conn)
}

pub(crate) fn insert_information(
    conn: &Connection,
    schema: SchemaVersion,
    uuid: &str,
    current_played_indicator: Option<i64>,
    pdb_sequence: Option<i64>,
) -> EngineResult<()> {
    let indicator =
        current_played_indicator.unwrap_or_else(|| uuid::Uuid::new_v4().as_u64_pair().0 as i64);
    conn.execute(
        "INSERT INTO Information (id, uuid, schemaVersionMajor, schemaVersionMinor,
           schemaVersionPatch, currentPlayedIndiciator, lastRekordBoxLibraryImportReadCounter)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            uuid,
            schema.number().0,
            schema.number().1,
            schema.number().2,
            indicator,
            pdb_sequence
        ],
    )?;
    Ok(())
}

pub(crate) fn insert_album_art(conn: &Connection, art: &[EngineAlbumArt]) -> EngineResult<()> {
    let mut stmt = conn.prepare("INSERT INTO AlbumArt (id, hash, albumArt) VALUES (?1, ?2, ?3)")?;
    let mut sorted: Vec<&EngineAlbumArt> = art.iter().collect();
    sorted.sort_by_key(|a| a.id);
    for a in sorted {
        stmt.execute(params![a.id, a.hash, a.image])?;
    }
    Ok(())
}

pub(crate) fn insert_tracks(conn: &Connection, library: &EngineLibrary) -> EngineResult<()> {
    let mut tracks: Vec<&EngineTrack> = library.tracks.iter().collect();
    // The schema rejects an id at or below the highest one so far.
    tracks.sort_by_key(|t| t.id);
    let mut insert = conn.prepare(
        "INSERT INTO Track (id, length, bpm, year, path, filename, bitrate, bpmAnalyzed,
           albumArtId, fileBytes, title, artist, album, genre, comment, label, composer,
           remixer, key, rating, timeLastPlayed, isPlayed, fileType, isAnalyzed, dateCreated,
           dateAdded, isAvailable, isMetadataOfPackedTrackChanged,
           isPerfomanceDataOfPackedTrackChanged, playedIndicator, isMetadataImported,
           pdbImportKey, isBeatGridLocked, originDatabaseUuid, originTrackId, streamingFlags,
           explicitLyrics)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
           ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?25, 1, 0, 0, ?26, 1, ?27, 0, ?28, ?1, 0, 0)",
    )?;
    // Through the `PerformanceData` view's triggers in 2.x, into the rows
    // the `Track` insert trigger made in 3.x.
    let mut performance = conn.prepare(
        "UPDATE PerformanceData SET trackData = ?2, overviewWaveFormData = ?3, beatData = ?4,
           quickCues = ?5, loops = ?6, thirdPartySourceId = 1, activeOnLoadLoops = 0
         WHERE trackId = ?1",
    )?;
    let loops = encode_empty_loops();
    for t in tracks {
        let played = t.played.clone().unwrap_or_default();
        insert.execute(params![
            t.id,
            t.length_seconds,
            t.bpm.map(|b| b.round() as i64),
            t.year,
            t.path,
            t.filename,
            t.bitrate_kbps,
            t.bpm,
            t.album_art_id,
            t.file_bytes,
            t.title,
            t.artist,
            t.album,
            t.genre,
            t.comment,
            t.label,
            t.composer,
            t.remixer,
            t.key.map(i64::from),
            t.rating,
            played.time_last_played,
            played.is_played.unwrap_or(0),
            t.file_type,
            t.is_analyzed(),
            t.date_added,
            played.played_indicator,
            library.pdb_sequence.map(i64::from),
            library.db_uuid,
        ])?;
        let (track_data, overview, beat_data) = match (t.sample_rate, t.sample_count) {
            (Some(rate), Some(count)) if t.is_analyzed() => (
                Some(encode_track_data(library.schema, rate, count, t.key)),
                t.overview
                    .as_deref()
                    .map(|o| encode_overview(library.schema, count, o)),
                Some(encode_beat_data(library.schema, rate, count, &t.grid)),
            ),
            _ => (None, None, None),
        };
        performance.execute(params![
            t.id,
            track_data,
            overview,
            beat_data,
            encode_quick_cues(&t.hot_cues, t.main_cue),
            loops,
        ])?;
    }
    let max_id = library.tracks.iter().map(|t| t.id).max().unwrap_or(0);
    let seq = max_id.max(library.track_id_floor - 1);
    // Keep the previous library's high-water mark so a later track never gets
    // the id of one deleted here.
    if seq > 0
        && conn.execute(
            "UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'Track'",
            params![seq],
        )? == 0
    {
        conn.execute(
            "INSERT INTO sqlite_sequence (name, seq) VALUES ('Track', ?1)",
            params![seq],
        )?;
    }
    Ok(())
}

pub(crate) fn insert_playlists(conn: &Connection, library: &EngineLibrary) -> EngineResult<()> {
    // Siblings form a linked list through `nextListId` (0 = last).
    let mut next_sibling: HashMap<i64, i64> = HashMap::new();
    let mut last_by_parent: HashMap<i64, i64> = HashMap::new();
    for list in &library.playlists {
        if let Some(prev) = last_by_parent.insert(list.parent_id, list.id) {
            next_sibling.insert(prev, list.id);
        }
    }
    let mut insert_list = conn.prepare(
        "INSERT INTO Playlist (id, title, parentListId, isPersisted, nextListId, lastEditTime,
           isExplicitlyExported)
         VALUES (?1, ?2, ?3, 1, ?4, strftime('%Y-%m-%d %H:%M:%S', 'now'), 1)",
    )?;
    let mut insert_entity = conn.prepare(
        "INSERT INTO PlaylistEntity (id, listId, trackId, databaseUuid, nextEntityId,
           membershipReference)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
    )?;
    let mut entity_id = 0i64;
    for list in &library.playlists {
        insert_list.execute(params![
            list.id,
            list.title,
            list.parent_id,
            next_sibling.get(&list.id).copied().unwrap_or(0)
        ])?;
        // A track appears once per list (`C_NAME_UNIQUE_FOR_LIST`).
        let mut seen = HashSet::new();
        let tracks: Vec<i64> = list
            .track_ids
            .iter()
            .copied()
            .filter(|id| seen.insert(*id))
            .collect();
        let first = entity_id + 1;
        for (index, track_id) in tracks.iter().enumerate() {
            entity_id += 1;
            let next = if index + 1 < tracks.len() {
                first + index as i64 + 1
            } else {
                0
            };
            insert_entity.execute(params![entity_id, list.id, track_id, library.db_uuid, next])?;
        }
    }
    Ok(())
}
