use super::*;

pub fn table_exists(conn: &rusqlite::Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT COUNT(1) FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |row| row.get::<_, i64>(0),
    )
    .ok()
    .unwrap_or(0)
        > 0
}

/// The columns of the eDB's `content` table, read once, so a read works
/// across eDB schema versions.
pub(super) struct ContentColumns(Vec<String>);

impl ContentColumns {
    pub(super) fn of(conn: &rusqlite::Connection) -> Self {
        Self(load_table_columns(conn, "content").unwrap_or_default())
    }

    /// `c.<column>` when the table has `column`, else `NULL`.
    pub(super) fn or_null(&self, column: &str) -> String {
        column_or_null(&self.0, "c", column)
    }

    /// The artwork reference: `imageFilePath_id`, else (older eDBs)
    /// `image_id`.
    pub(super) fn image(&self) -> String {
        match self.or_null("imageFilePath_id").as_str() {
            "NULL" => self.or_null("image_id"),
            found => found.to_string(),
        }
    }
}

/// `c.<column>` when the eDB's `content` table has `column`, else `NULL`, so
/// a read works across eDB schema versions.
pub(super) fn content_column_or_null(conn: &rusqlite::Connection, column: &str) -> String {
    ContentColumns::of(conn).or_null(column)
}

/// `c.<column>` of the `content` table's artwork reference
/// (`imageFilePath_id`, else older eDBs' `image_id`), or `NULL` when the eDB
/// has no such column or no `image` table.
pub(super) fn content_image_column(conn: &rusqlite::Connection) -> String {
    if table_exists(conn, "image") {
        ContentColumns::of(conn).image()
    } else {
        "NULL".to_string()
    }
}

/// The select expression for a `content c` row's artwork path and the join
/// it needs ([`content_image_column`]): `img.path` with a join on `image`,
/// or `NULL` and no join.
pub(super) fn content_image_select(conn: &rusqlite::Connection) -> (String, String) {
    match content_image_column(conn).as_str() {
        "NULL" => ("NULL".to_string(), String::new()),
        image_fk => (
            "img.path".to_string(),
            format!("LEFT JOIN image img ON img.image_id = {image_fk}"),
        ),
    }
}

/// `<alias>.<column>` when `columns` (a table's, from [`load_table_columns`])
/// has `column`, else `NULL`: the one way a read selects a column some
/// schema versions lack (eDB, Mixxx).
pub fn column_or_null(columns: &[String], alias: &str, column: &str) -> String {
    if columns.iter().any(|c| c == column) {
        format!("{alias}.{column}")
    } else {
        "NULL".to_string()
    }
}

pub fn load_table_columns(conn: &rusqlite::Connection, table: &str) -> EdbResult<Vec<String>> {
    let ident = table.replace('"', "\"\"");
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{ident}\")"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut out = Vec::<String>::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// The names of the eDB's own tables (not SQLite's), sorted.
pub fn table_names(conn: &rusqlite::Connection) -> EdbResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' \
         ORDER BY name",
    )?;
    let names = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(names.collect::<Result<Vec<_>, _>>()?)
}

/// Whether the eDB's `playlist` table has folders (a `playlist_id_parent`
/// column); without it every playlist is at the top level.
pub fn has_playlist_folders(conn: &rusqlite::Connection) -> EdbResult<bool> {
    Ok(load_table_columns(conn, "playlist")?
        .iter()
        .any(|c| c == "playlist_id_parent"))
}

/// [`load_table_columns`] as a set, for column checks.
pub fn load_table_column_set(
    conn: &rusqlite::Connection,
    table: &str,
) -> EdbResult<HashSet<String>> {
    Ok(load_table_columns(conn, table)?.into_iter().collect())
}

pub(crate) fn initialize_fullshape_edb(db_path: &Path, created_date: &str) -> EdbResult<()> {
    let conn = create_edb_at(db_path)?;
    conn.execute_batch(EDB_SCHEMA)?;
    seed_edb_defaults(&conn, created_date)?;
    Ok(())
}

pub(crate) const EDB_SCHEMA: &str = r#"
CREATE TABLE album(album_id integer primary key, name varchar, artist_id integer, image_id integer, isComplation integer, nameForSearch varchar);
CREATE TABLE artist(artist_id integer primary key, name varchar, nameForSearch varchar);
CREATE TABLE category(category_id integer primary key, menuItem_id integer, sequenceNo integer, isVisible integer);
CREATE TABLE color(color_id integer primary key, name varchar);
CREATE TABLE content(content_id integer primary key, title varchar, titleForSearch varchar, subtitle varchar, bpmx100 integer, length integer, trackNo integer, discNo integer, artist_id_artist integer, artist_id_remixer integer, artist_id_originalArtist integer, artist_id_composer integer, artist_id_lyricist integer, album_id integer, genre_id integer, label_id integer, key_id integer, color_id integer, image_id integer, djComment varchar, rating integer, releaseYear integer, releaseDate varchar, dateCreated varchar, dateAdded varchar, path varchar, fileName varchar, fileSize integer, fileType integer, bitrate integer, bitDepth integer, samplingRate integer, isrc varchar, djPlayCount integer, isHotCueAutoLoadOn integer, isKuvoDeliverStatusOn integer, kuvoDeliveryComment varchar, masterDbId integer, masterContentId integer, analysisDataFilePath varchar, analysedBits integer, contentLink integer, hasModified integer, cueUpdateCount integer, analysisDataUpdateCount integer, informationUpdateCount integer);
CREATE TABLE cue(cue_id integer primary key, content_id integer, kind integer, colorTableIndex integer, cueComment varchar, isActiveLoop integer, beatLoopNumerator integer, beatLoopDenominator integer, inUsec integer, outUsec integer, in150FramePerSec integer, out150FramePerSec integer, inMpegFrameNumber integer, outMpegFrameNumber integer, inMpegAbs integer, outMpegAbs integer, inDecodingStartFramePosition integer, outDecodingStartFramePosition integer, inFileOffsetInBlock integer, OutFileOffsetInBlock integer, inNumberOfSampleInBlock integer, outNumberOfSampleInBlock integer);
CREATE TABLE genre(genre_id integer primary key, name varchar);
CREATE TABLE history(history_id integer primary key, sequenceNo integer, name varchar, attribute integer, history_id_parent integer);
CREATE TABLE history_content(history_id integer, content_id integer, sequenceNo integer);
CREATE TABLE hotCueBankList(hotCueBankList_id integer primary key, sequenceNo integer, name varchar, image_id integer, attribute integer, hotCueBankList_id_parent integer);
CREATE TABLE hotCueBankList_cue(hotCueBankList_id integer, cue_id integer, sequenceNo integer);
CREATE TABLE image(image_id integer primary key, path varchar);
CREATE TABLE key(key_id integer primary key, name varchar);
CREATE TABLE label(label_id integer primary key, name varchar);
CREATE TABLE menuItem(menuItem_id integer primary key, kind integer, name varchar);
CREATE TABLE myTag(myTag_id integer primary key, sequenceNo integer, name varchar, attribute integer, myTag_id_parent integer);
CREATE TABLE myTag_content(myTag_id integer, content_id integer);
CREATE TABLE playlist(playlist_id integer primary key, sequenceNo integer, name varchar, image_id integer, attribute integer, playlist_id_parent integer);
CREATE TABLE playlist_content(playlist_id integer, content_id integer, sequenceNo integer);
CREATE TABLE property(deviceName varchar, dbVersion varchar, numberOfContents integer, createdDate varchar, backGroundColorType integer, myTagMasterDBID integer);
CREATE TABLE recommendedLike(content_id_1 integer, content_id_2 integer, rating integer, createdDate integer);
CREATE TABLE sort(sort_id integer primary key, menuItem_id integer, sequenceNo integer, isVisible integer, isSelectedAsSubColumn integer);
CREATE INDEX index_hotCueBankList_cue_hotCueBankList_id on hotCueBankList_cue(hotCueBankList_id);
CREATE INDEX index_myTag_content_content_id on myTag_content(content_id);
CREATE INDEX index_myTag_content_myTag_id on myTag_content(myTag_id);
CREATE INDEX index_playlist_content_playlist_id on playlist_content(playlist_id);
"#;

fn seed_edb_defaults(conn: &rusqlite::Connection, created_date: &str) -> EdbResult<()> {
    // property
    conn.execute(
        "INSERT INTO property (deviceName, dbVersion, numberOfContents, createdDate, backGroundColorType, myTagMasterDBID) VALUES ('', ?1, 0, ?2, ?3, 969967066)",
        rusqlite::params![
            crate::pdb::t19::EDB_DB_VERSION,
            created_date,
            crate::pdb::t19::INIT_BACKGROUND_COLOR
        ],
    )?;

    // color (8 standard player colors)
    let colors = [
        (1, "Pink"),
        (2, "Red"),
        (3, "Orange"),
        (4, "Yellow"),
        (5, "Green"),
        (6, "Aqua"),
        (7, "Blue"),
        (8, "Purple"),
    ];
    for (id, name) in &colors {
        conn.execute(
            "INSERT INTO color (color_id, name) VALUES (?1, ?2)",
            rusqlite::params![id, name],
        )?;
    }

    // menuItem/category/sort defaults must match the working reference export baseline.
    // Freshly initialized USBs rely on these tables before any additive export can
    // preserve reference rows from an existing device database.
    let menu_items: [(i32, i32, &str); 27] = [
        (1, 128, "\u{FFFA}GENRE\u{FFFB}"),
        (2, 129, "\u{FFFA}ARTIST\u{FFFB}"),
        (3, 130, "\u{FFFA}ALBUM\u{FFFB}"),
        (4, 131, "\u{FFFA}TRACK\u{FFFB}"),
        (5, 133, "\u{FFFA}BPM\u{FFFB}"),
        (6, 134, "\u{FFFA}RATING\u{FFFB}"),
        (7, 135, "\u{FFFA}YEAR\u{FFFB}"),
        (8, 136, "\u{FFFA}REMIXER\u{FFFB}"),
        (9, 137, "\u{FFFA}LABEL\u{FFFB}"),
        (10, 138, "\u{FFFA}ORIGINAL ARTIST\u{FFFB}"),
        (11, 139, "\u{FFFA}KEY\u{FFFB}"),
        (12, 141, "\u{FFFA}CUE\u{FFFB}"),
        (13, 142, "\u{FFFA}COLOR\u{FFFB}"),
        (14, 146, "\u{FFFA}TIME\u{FFFB}"),
        (15, 147, "\u{FFFA}BITRATE\u{FFFB}"),
        (16, 148, "\u{FFFA}FILE NAME\u{FFFB}"),
        (17, 132, "\u{FFFA}PLAYLIST\u{FFFB}"),
        (18, 152, "\u{FFFA}HOT CUE BANK\u{FFFB}"),
        (19, 149, "\u{FFFA}HISTORY\u{FFFB}"),
        (20, 145, "\u{FFFA}SEARCH\u{FFFB}"),
        (21, 150, "\u{FFFA}COMMENTS\u{FFFB}"),
        (22, 140, "\u{FFFA}DATE ADDED\u{FFFB}"),
        (23, 151, "\u{FFFA}DJ PLAY COUNT\u{FFFB}"),
        (24, 144, "\u{FFFA}FOLDER\u{FFFB}"),
        (25, 161, "\u{FFFA}DEFAULT\u{FFFB}"),
        (26, 162, "\u{FFFA}ALPHABET\u{FFFB}"),
        (27, 170, "\u{FFFA}MATCHING\u{FFFB}"),
    ];
    for (id, kind, name) in &menu_items {
        conn.execute(
            "INSERT INTO menuItem (menuItem_id, kind, name) VALUES (?1, ?2, ?3)",
            rusqlite::params![id, kind, name],
        )?;
    }

    // category seed mirrors PDB t16 (the master menu source) and matches the
    // Default visible set: ARTIST, ALBUM, TRACK, KEY, PLAYLIST, HISTORY,
    // SEARCH, MATCHING, FOLDER, DATE ADDED. eDB.menuItem keeps the full 27
    // catalog so the Menu Editor can promote a hidden kind back to visible
    // (which patches PDB t16 + eDB.category atomically). The 5 menuItems
    // observed without a category row in vendor exports (CUE, COMMENTS, DJ PLAY COUNT,
    // DEFAULT, ALPHABET) are intentionally omitted here to keep the eDB
    // shape byte-comparable to vendor exports.
    let category_rows: [(i32, i32, i32, i32); 22] = [
        (1, 1, 0, 0),    // GENRE
        (2, 2, 1, 1),    // ARTIST
        (3, 3, 2, 1),    // ALBUM
        (4, 4, 3, 1),    // TRACK
        (5, 17, 5, 1),   // PLAYLIST
        (6, 5, 0, 0),    // BPM
        (7, 6, 0, 0),    // RATING
        (8, 7, 0, 0),    // YEAR
        (9, 8, 0, 0),    // REMIXER
        (10, 9, 0, 0),   // LABEL
        (11, 10, 0, 0),  // ORIGINAL ARTIST
        (12, 11, 4, 1),  // KEY
        (15, 13, 0, 0),  // COLOR
        (17, 24, 9, 1),  // FOLDER
        (18, 20, 7, 1),  // SEARCH
        (19, 14, 0, 0),  // TIME
        (20, 15, 0, 0),  // BITRATE
        (21, 16, 0, 0),  // FILE NAME
        (22, 19, 6, 1),  // HISTORY
        (23, 18, 0, 0),  // HOT CUE BANK
        (26, 27, 8, 1),  // MATCHING
        (27, 22, 10, 1), // DATE ADDED
    ];
    for (id, mi, seq, vis) in &category_rows {
        conn.execute(
            "INSERT INTO category (category_id, menuItem_id, sequenceNo, isVisible) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![id, mi, seq, vis],
        )?;
    }

    // sort (17 rows)
    let sorts: [(i32, i32, i32, i32, i32); 17] = [
        (0, 25, 1, 1, 0),
        (1, 26, 2, 1, 0),
        (2, 2, 3, 1, 0),
        (3, 3, 4, 1, 0),
        (4, 5, 5, 1, 0),
        (5, 6, 6, 1, 0),
        (6, 1, 0, 0, 0),
        (7, 21, 0, 0, 0),
        (8, 14, 0, 0, 0),
        (9, 8, 0, 0, 0),
        (10, 9, 0, 0, 0),
        (11, 10, 0, 0, 0),
        (12, 11, 7, 1, 0),
        (13, 15, 0, 0, 0),
        (15, 13, 0, 0, 0),
        (16, 23, 0, 0, 0),
        (17, 22, 0, 0, 0),
    ];
    for (id, mi, seq, vis, sel) in &sorts {
        conn.execute("INSERT INTO sort (sort_id, menuItem_id, sequenceNo, isVisible, isSelectedAsSubColumn) VALUES (?1, ?2, ?3, ?4, ?5)", rusqlite::params![id, mi, seq, vis, sel])?;
    }

    // myTag (28 rows — 4 top-level groups + children)
    let my_tags: [(i64, i32, &str, i32, i64); 28] = [
        (1, 1, "Genre", 1, 0),
        (2, 2, "Components", 1, 0),
        (3, 3, "Situation", 1, 0),
        (4, 4, "Untitled Column", 1, 0),
        (302295111, 1, "Acid House", 0, 1),
        (550969514, 2, "Deep House", 0, 1),
        (674668498, 3, "Techno", 0, 1),
        (886498498, 4, "Nu Disco", 0, 1),
        (986312498, 5, "Electro House", 0, 1),
        (1001102498, 6, "Bass Music", 0, 1),
        (1133242498, 7, "Trap", 0, 1),
        (268245111, 1, "Synth", 0, 2),
        (468969514, 2, "Vocal", 0, 2),
        (574668498, 3, "Beat", 0, 2),
        (786498498, 4, "Sub Bass", 0, 2),
        (886312498, 5, "Percussion", 0, 2),
        (901102498, 6, "Piano", 0, 2),
        (1033242498, 7, "Dark", 0, 2),
        (1133242499, 8, "Upper", 0, 2),
        (202295111, 1, "Main Floor", 0, 3),
        (350969514, 2, "Second Floor", 0, 3),
        (474668498, 3, "Lounge", 0, 3),
        (686498498, 4, "Mid Night", 0, 3),
        (786312498, 5, "Morning", 0, 3),
        (801102498, 6, "Build up", 0, 3),
        (933242498, 7, "Peak Time", 0, 3),
        (1033242499, 8, "Build down", 0, 3),
        (168245111, 1, "My Comment", 0, 4),
    ];
    for (id, seq, name, attr, parent) in &my_tags {
        conn.execute("INSERT INTO myTag (myTag_id, sequenceNo, name, attribute, myTag_id_parent) VALUES (?1, ?2, ?3, ?4, ?5)", rusqlite::params![id, seq, name, attr, parent])?;
    }

    Ok(())
}
