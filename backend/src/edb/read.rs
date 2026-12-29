use super::*;

/// The eDB in the parsed PDB's shape, for the readers that work on a parsed
/// PDB when the stick has only the eDB: one track row per `content` row
/// (its `content_id` as the track id) with the fields both share, the
/// names (keys, artists, albums, genres, labels) and artwork, the playlists
/// with their entries, and the histories as t11/t12 rows.
pub fn edb_as_parsed_pdb(conn: &rusqlite::Connection) -> EdbResult<crate::pdb::reader::ParsedPdb> {
    use crate::pdb::reader::{ParsedPdb, PdbPlaylistEntryRow, PdbTrackRow};
    let id = row_id;
    let mut parsed = ParsedPdb::default();
    if table_exists(conn, "content") {
        let columns = ContentColumns::of(conn);
        let image_fk = columns.image();
        let col = |name: &str| columns.or_null(name);
        let sql = format!(
            "SELECT c.content_id, c.path, {}, {}, {}, {}, {}, {}, {}, {image_fk}, \
             {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {} \
             FROM content c ORDER BY c.content_id",
            col("analysisDataFilePath"),
            col("bpmx100"),
            col("key_id"),
            col("masterDbId"),
            col("length"),
            col("fileSize"),
            col("title"),
            col("artist_id_artist"),
            col("album_id"),
            col("genre_id"),
            col("label_id"),
            col("artist_id_composer"),
            col("artist_id_remixer"),
            col("color_id"),
            col("rating"),
            col("releaseYear"),
            col("dateAdded"),
            col("djComment"),
            col("bitrate"),
            col("samplingRate"),
            col("bitDepth"),
        );
        let mut stmt = conn.prepare(&sql)?;
        let opt_u32 = |v: Option<i64>| v.and_then(|v| u32::try_from(v).ok());
        let text = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
        parsed.tracks = stmt
            .query_map([], |row| {
                Ok(PdbTrackRow {
                    id: id(row.get(0)?),
                    track_file_path: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    anlz_path: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    tempo_x100: id(row.get(3)?),
                    key_id: id(row.get(4)?),
                    master_db_id: opt_u32(row.get(5)?),
                    duration_seconds: opt_u32(row.get(6)?),
                    file_size_bytes: opt_u32(row.get(7)?),
                    title: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                    artwork_id: id(row.get(9)?),
                    artist_id: id(row.get(10)?),
                    album_id: id(row.get(11)?),
                    genre_id: id(row.get(12)?),
                    label_id: id(row.get(13)?),
                    composer_id: id(row.get(14)?),
                    remixer_id: id(row.get(15)?),
                    color_id: u8::try_from(row.get::<_, Option<i64>>(16)?.unwrap_or(0))
                        .unwrap_or(0),
                    rating: u8::try_from(row.get::<_, Option<i64>>(17)?.unwrap_or(0).clamp(0, 5))
                        .unwrap_or(0),
                    release_year: row
                        .get::<_, Option<i64>>(18)?
                        .and_then(|v| u16::try_from(v).ok())
                        .filter(|y| *y > 0),
                    date_added: text(row.get(19)?),
                    dj_comment: text(row.get(20)?),
                    bitrate_kbps: opt_u32(row.get(21)?),
                    sample_rate_hz: opt_u32(row.get(22)?),
                    bit_depth: row
                        .get::<_, Option<i64>>(23)?
                        .and_then(|v| u16::try_from(v).ok()),
                    ..PdbTrackRow::default()
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }
    let id_names = |sql: &str| -> EdbResult<HashMap<u32, String>> {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| {
            Ok((
                id(row.get(0)?),
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    for (table, map) in [
        ("key", &mut parsed.keys),
        ("artist", &mut parsed.artists),
        ("album", &mut parsed.albums),
        ("genre", &mut parsed.genres),
        ("label", &mut parsed.labels),
    ] {
        if table_exists(conn, table) {
            *map = id_names(&format!("SELECT {table}_id, name FROM \"{table}\""))?;
        }
    }
    if table_exists(conn, "image") {
        parsed.artworks = id_names("SELECT image_id, path FROM image")?;
    }
    if table_exists(conn, "playlist") {
        parsed.playlist_tree = read_edb_playlist_tree(conn)?;
    }
    if table_exists(conn, "playlist_content") {
        let mut stmt = conn.prepare(
            "SELECT playlist_id, content_id, COALESCE(sequenceNo, 0) FROM playlist_content",
        )?;
        parsed.playlist_entries = stmt
            .query_map([], |row| {
                Ok(PdbPlaylistEntryRow {
                    playlist_id: id(row.get(0)?),
                    track_id: id(row.get(1)?),
                    entry_index: id(row.get(2)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }
    (parsed.history_playlists, parsed.history_entries) = read_edb_history(conn)?;
    Ok(parsed)
}

/// The eDB's `history` / `history_content` rows in the PDB's history shape
/// (t11/t12). Entry track IDs are eDB `content_id`s.
pub fn read_edb_history(
    conn: &rusqlite::Connection,
) -> EdbResult<(
    Vec<crate::pdb::reader::PdbHistoryPlaylistRow>,
    Vec<crate::pdb::reader::PdbHistoryEntryRow>,
)> {
    use crate::pdb::reader::{PdbHistoryEntryRow, PdbHistoryPlaylistRow};
    let id = row_id;
    let mut playlists = Vec::new();
    let mut entries = Vec::new();
    if table_exists(conn, "history") {
        let mut stmt = conn.prepare(
            "SELECT history_id, COALESCE(name, '') FROM history \
             ORDER BY COALESCE(sequenceNo, 0), history_id",
        )?;
        playlists = stmt
            .query_map([], |row| {
                Ok(PdbHistoryPlaylistRow {
                    id: id(row.get(0)?),
                    name: row.get(1)?,
                    source_table: 11,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }
    if table_exists(conn, "history_content") {
        let mut stmt = conn.prepare(
            "SELECT history_id, content_id, COALESCE(sequenceNo, 0) FROM history_content",
        )?;
        entries = stmt
            .query_map([], |row| {
                Ok(PdbHistoryEntryRow {
                    track_id: row
                        .get::<_, Option<i64>>(1)?
                        .and_then(|v| u32::try_from(v).ok()),
                    playlist_id: id(row.get(0)?),
                    entry_index: id(row.get(2)?),
                    source_table: 12,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }
    Ok((playlists, entries))
}

/// `(select, join)` for a name looked up in `table`, when the eDB has it;
/// `("NULL", "")` otherwise.
fn join_if_table(
    conn: &rusqlite::Connection,
    table: &str,
    select: &'static str,
    join: &'static str,
) -> (&'static str, &'static str) {
    if table_exists(conn, table) {
        (select, join)
    } else {
        ("NULL", "")
    }
}

/// A row id in the parsed PDB's shape: 0 for none, or one out of range.
pub(super) fn row_id(value: Option<i64>) -> u32 {
    value.and_then(|v| u32::try_from(v).ok()).unwrap_or(0)
}

/// A `releaseYear` value as a track's year: none for 0 (no year).
fn edb_release_year(value: Option<i64>) -> Option<u32> {
    value
        .and_then(|year| u32::try_from(year).ok())
        .filter(|year| *year > 0)
}

// -----------------------------------------------------------------------------
// eDB read
// -----------------------------------------------------------------------------

/// The eDB's `playlist` table, folders (`attribute = 1`) and playlists, in
/// the PDB's playlist tree shape, by `sequenceNo`: the one reader of the
/// eDB's tree.
pub fn read_edb_playlist_tree(
    conn: &rusqlite::Connection,
) -> EdbResult<Vec<crate::pdb::reader::PdbPlaylistTreeRow>> {
    let parent = if has_playlist_folders(conn)? {
        "COALESCE(playlist_id_parent, 0)"
    } else {
        "0"
    };
    let id = row_id;
    let mut stmt = conn.prepare(&format!(
        "SELECT playlist_id, {parent}, COALESCE(sequenceNo, 0), COALESCE(attribute, 0), \
         COALESCE(name, '') FROM playlist ORDER BY sequenceNo ASC"
    ))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(crate::pdb::reader::PdbPlaylistTreeRow {
                id: id(row.get(0)?),
                parent_id: id(row.get(1)?),
                sort_order: id(row.get(2)?),
                is_folder: row.get::<_, i64>(3)? == 1,
                name: row.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The eDB content ids in a play history; none without `history_content`.
pub fn edb_history_content_ids(conn: &rusqlite::Connection) -> EdbResult<HashSet<i64>> {
    if !table_exists(conn, "history_content") {
        return Ok(HashSet::new());
    }
    let mut stmt = conn.prepare("SELECT DISTINCT content_id FROM history_content")?;
    let ids = stmt.query_map([], |row| row.get::<_, i64>(0))?;
    Ok(ids.flatten().collect())
}

/// The eDB's played tracks as (content id, path), in history order; none
/// without `history_content` or `content`.
pub fn edb_history_content_paths(conn: &rusqlite::Connection) -> EdbResult<Vec<(i64, String)>> {
    if !table_exists(conn, "history_content") || !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT hc.content_id, c.path FROM history_content hc \
         JOIN content c ON c.content_id = hc.content_id WHERE c.path IS NOT NULL \
         ORDER BY hc.history_id, hc.sequenceNo",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// One `content` row as the eDB stores it, the fields a track list shows:
/// names looked up, paths as stored, a missing column read as `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EdbContentRow {
    pub content_id: u32,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub bpmx100: Option<i64>,
    pub key: Option<String>,
    pub path: Option<String>,
    pub image_path: Option<String>,
    pub analysis_path: Option<String>,
    pub length_seconds: Option<i64>,
    pub track_number: Option<u32>,
    pub release_year: Option<u32>,
    pub file_size: Option<i64>,
    /// As stored.
    pub rating: Option<i64>,
    /// As stored.
    pub color_id: Option<i64>,
    /// Trimmed; `None` when blank.
    pub date_created: Option<String>,
    /// `content.samplingRate`, in Hz.
    pub sample_rate_hz: Option<u32>,
    /// `content.bitDepth`, in bits.
    pub bit_depth: Option<u8>,
}

/// Every `content` row with an id above 0, as an [`EdbContentRow`].
pub fn read_edb_content_rows(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbContentRow>> {
    let columns = ContentColumns::of(conn);
    let length_expr = columns.or_null("length");
    let track_no_expr = columns.or_null("trackNo");
    let release_year_expr = columns.or_null("releaseYear");
    let file_size_expr = columns.or_null("fileSize");
    let date_created_expr = columns.or_null("dateCreated");
    let rating_expr = columns.or_null("rating");
    let color_expr = columns.or_null("color_id");
    let sampling_rate_expr = columns.or_null("samplingRate");
    let bit_depth_expr = columns.or_null("bitDepth");
    let (image_select, image_join) = content_image_select(conn);
    let sql = format!(
        r#"
        SELECT
          c.content_id,
          c.title,
          ar.name AS artist_name,
          al.name AS album_name,
          c.bpmx100,
          k.name AS key_name,
          c.path,
          {image_select} AS image_path,
          c.analysisDataFilePath,
          {length_expr} AS length_seconds,
          {track_no_expr} AS track_no,
          {release_year_expr} AS release_year,
          CAST({file_size_expr} AS INTEGER) AS file_size,
          {date_created_expr} AS date_created,
          CAST({rating_expr} AS INTEGER) AS rating,
          CAST({color_expr} AS INTEGER) AS color_id,
          CAST({sampling_rate_expr} AS INTEGER) AS sampling_rate,
          CAST({bit_depth_expr} AS INTEGER) AS bit_depth
        FROM content c
        LEFT JOIN artist ar ON ar.artist_id = c.artist_id_artist
        LEFT JOIN album al ON al.album_id = c.album_id
        LEFT JOIN "key" k ON k.key_id = c.key_id
        {image_join}
        "#
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbContentRow {
            content_id: u32::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
            title: row.get(1)?,
            artist: row.get(2)?,
            album: row.get(3)?,
            bpmx100: row.get(4)?,
            key: row.get(5)?,
            path: row.get(6)?,
            image_path: row.get(7)?,
            analysis_path: row.get(8)?,
            length_seconds: row.get(9)?,
            track_number: row
                .get::<_, Option<i64>>(10)?
                .and_then(|value| u32::try_from(value).ok()),
            release_year: edb_release_year(row.get(11)?),
            file_size: row.get(12)?,
            date_created: row
                .get::<_, Option<String>>(13)?
                .map(|date| date.trim().to_string())
                .filter(|date| !date.is_empty()),
            rating: row.get(14)?,
            color_id: row.get(15)?,
            sample_rate_hz: row
                .get::<_, Option<i64>>(16)?
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0),
            bit_depth: row
                .get::<_, Option<i64>>(17)?
                .and_then(|value| u8::try_from(value).ok())
                .filter(|value| *value > 0),
        })
    })?;
    // A row that doesn't map (a text where a number belongs) is left out.
    Ok(rows.flatten().filter(|row| row.content_id > 0).collect())
}

/// Every playlist's `content_id`s, by `playlist_id`, in `sequenceNo` order.
pub fn read_edb_playlist_content(conn: &rusqlite::Connection) -> EdbResult<HashMap<i64, Vec<i64>>> {
    let mut stmt = conn.prepare(
        "SELECT playlist_id, content_id FROM playlist_content ORDER BY playlist_id, sequenceNo ASC",
    )?;
    let mut out = HashMap::<i64, Vec<i64>>::new();
    for (playlist_id, content_id) in stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
        .flatten()
    {
        out.entry(playlist_id).or_default().push(content_id);
    }
    Ok(out)
}

/// Every `content` row's id and path, for the rows that have one; a row
/// whose path isn't text is left out.
pub fn read_content_paths(conn: &rusqlite::Connection) -> EdbResult<Vec<(i64, String)>> {
    let mut stmt = conn.prepare("SELECT content_id, path FROM content WHERE path IS NOT NULL")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    Ok(rows.flatten().collect())
}

/// Each `content` row's path and analysis file path, both trimmed, for the
/// rows that have both.
pub fn read_content_analysis_paths(
    conn: &rusqlite::Connection,
) -> EdbResult<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT path, analysisDataFilePath FROM content \
         WHERE path IS NOT NULL AND analysisDataFilePath IS NOT NULL AND analysisDataFilePath != ''",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    Ok(rows
        .flatten()
        .map(|(path, analysis)| (path.trim().to_string(), analysis.trim().to_string()))
        .filter(|(path, analysis)| !path.is_empty() && !analysis.is_empty())
        .collect())
}

/// The audio paths `content` holds, as written, each once: `path`, or
/// `FolderPath` + `FileNameL` in older schemas. Empty without a `content`
/// table or either kind of path column.
pub fn read_content_audio_paths(conn: &rusqlite::Connection) -> EdbResult<Vec<String>> {
    if !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let columns = load_table_columns(conn, "content")?;
    let has = |name: &str| columns.iter().any(|column| column == name);
    if has("path") {
        let mut stmt = conn.prepare("SELECT DISTINCT COALESCE(c.path, '') FROM content c")?;
        let rows = stmt.query_map([], |row| Ok(row.get::<_, String>(0).unwrap_or_default()))?;
        return Ok(rows
            .flatten()
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
            .collect());
    }
    if has("FolderPath") && has("FileNameL") {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT COALESCE(c.FolderPath, ''), COALESCE(c.FileNameL, '') FROM content c",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0).unwrap_or_default(),
                row.get::<_, String>(1).unwrap_or_default(),
            ))
        })?;
        return Ok(rows
            .flatten()
            .filter_map(|(folder, file)| {
                let (folder, file) = (folder.trim(), file.trim());
                (!folder.is_empty() && !file.is_empty())
                    .then(|| format!("{}/{}", folder.trim_end_matches('/'), file))
            })
            .collect());
    }
    Ok(Vec::new())
}

/// The names of the `playlist` rows (playlists and folders) that have one;
/// none without the table.
pub fn read_playlist_names(conn: &rusqlite::Connection) -> EdbResult<Vec<String>> {
    if !table_exists(conn, "playlist") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT name FROM playlist WHERE name IS NOT NULL")?;
    let names = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(names.flatten().collect())
}

/// A `content` row's tempo, key and analysis file, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct EdbBpmKey {
    pub content_id: i64,
    pub path: String,
    pub bpmx100: Option<i64>,
    pub key: Option<String>,
    pub analysis_path: Option<String>,
}

/// Every `content` row with a path, as an [`EdbBpmKey`]; the key's name is
/// none without a `key` table, the analysis path none without its column.
pub fn read_content_bpm_keys(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbBpmKey>> {
    let (key_name, key_join) = join_if_table(
        conn,
        "key",
        "k.name",
        r#"LEFT JOIN "key" k ON k.key_id = c.key_id"#,
    );
    let analysis = content_column_or_null(conn, "analysisDataFilePath");
    let mut stmt = conn.prepare(&format!(
        "SELECT c.content_id, c.path, c.bpmx100, {key_name}, {analysis} FROM content c \
         {key_join} WHERE c.path IS NOT NULL"
    ))?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbBpmKey {
            content_id: row.get(0)?,
            path: row.get(1)?,
            bpmx100: row.get(2)?,
            key: row.get(3)?,
            analysis_path: row.get(4)?,
        })
    })?;
    Ok(rows.flatten().collect())
}

/// How many rows `table` holds; `None` when it can't be counted (no such
/// table).
pub fn table_row_count(conn: &rusqlite::Connection, table: &str) -> Option<usize> {
    conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
        row.get::<_, i64>(0)
    })
    .ok()
    .map(|n| n.max(0) as usize)
}

/// A `content` row's id, size, title and artist name, the fields a track's
/// content fingerprint is made of, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbContentIdentity {
    pub content_id: Option<i64>,
    pub path: Option<String>,
    pub file_size: Option<i64>,
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// Every `content` row as an [`EdbContentIdentity`]. Columns a schema lacks
/// read as NULL; a schema without `path` (or without the table) gives no
/// rows. A row that can't be read is skipped.
pub fn read_content_identities(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbContentIdentity>> {
    if !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let columns = load_table_columns(conn, "content")?;
    let has = |name: &str| columns.iter().any(|column| column == name);
    if !has("path") {
        return Ok(Vec::new());
    }
    let column = |name: &str| column_or_null(&columns, "c", name);
    let (artist, artist_join) = if has("artist_id_artist") && table_exists(conn, "artist") {
        (
            "ar.name",
            "LEFT JOIN artist ar ON ar.artist_id = c.artist_id_artist",
        )
    } else {
        ("NULL", "")
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {}, c.path, CAST({} AS INTEGER), {}, {artist} FROM content c {artist_join}",
        column("content_id"),
        column("fileSize"),
        column("title"),
    ))?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbContentIdentity {
            content_id: row.get(0)?,
            path: row.get(1)?,
            file_size: row.get(2)?,
            title: row.get(3)?,
            artist: row.get(4)?,
        })
    })?;
    Ok(rows.flatten().collect())
}

/// A `content` row's fields that tell two rows of one track apart, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbContentTwinFacts {
    pub content_id: i64,
    pub path: String,
    pub title: Option<String>,
    pub file_size: Option<i64>,
    pub length: Option<i64>,
    pub master_db_id: Option<i64>,
    pub master_content_id: Option<i64>,
}

/// Every `content` row with a path, as [`EdbContentTwinFacts`]; none
/// without a `content` table.
pub fn read_content_twin_facts(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbContentTwinFacts>> {
    if !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT content_id, path, title, fileSize, length, masterDbId, masterContentId \
         FROM content WHERE path IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbContentTwinFacts {
            content_id: row.get(0)?,
            path: row.get(1)?,
            title: row.get(2)?,
            file_size: row.get(3)?,
            length: row.get(4)?,
            master_db_id: row.get(5)?,
            master_content_id: row.get(6)?,
        })
    })?;
    Ok(rows.flatten().collect())
}

/// A `content` row's names, artwork and ids an export carries into the
/// PDB for a track the stick already has, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbContentLinks {
    pub path: String,
    pub key: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub image_path: Option<String>,
    pub content_link: Option<i64>,
    pub master_content_id: Option<i64>,
    pub master_db_id: Option<i64>,
    pub bit_depth: Option<i64>,
}

/// Every `content` row with a non-blank path, as [`EdbContentLinks`]; a
/// name is none without its table. None without a `content` table.
pub fn read_content_links(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbContentLinks>> {
    if !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let joined = |table, select, join| join_if_table(conn, table, select, join);
    let (key_select, key_join) = joined(
        "key",
        "k.name",
        "LEFT JOIN \"key\" k ON k.key_id = c.key_id",
    );
    let (artist_select, artist_join) = joined(
        "artist",
        "ar.name",
        "LEFT JOIN artist ar ON ar.artist_id = c.artist_id_artist",
    );
    let (album_select, album_join) = joined(
        "album",
        "al.name",
        "LEFT JOIN album al ON al.album_id = c.album_id",
    );
    let (image_select, image_join) = content_image_select(conn);
    let mut stmt = conn.prepare(&format!(
        "SELECT c.path, {key_select}, {artist_select}, {album_select}, {image_select}, \
         CAST(c.contentLink AS INTEGER), CAST(c.masterContentId AS INTEGER), \
         CAST(c.masterDbId AS INTEGER), CAST(c.bitDepth AS INTEGER) \
         FROM content c {key_join} {artist_join} {album_join} {image_join} \
         WHERE c.path IS NOT NULL AND TRIM(c.path) != ''"
    ))?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbContentLinks {
            path: row.get(0)?,
            key: row.get(1)?,
            artist: row.get(2)?,
            album: row.get(3)?,
            image_path: row.get(4)?,
            content_link: row.get(5)?,
            master_content_id: row.get(6)?,
            master_db_id: row.get(7)?,
            bit_depth: row.get(8)?,
        })
    })?;
    Ok(rows.flatten().collect())
}

/// A `content` row's id, audio path, analysis path and artwork path.
pub type EdbContentFiles = (i64, Option<String>, Option<String>, Option<String>);

/// Every `content` row's files, the artwork from `image` through
/// `imageFilePath_id`, else older eDBs' `image_id`. None without a
/// `content` table.
pub fn read_content_files(conn: &rusqlite::Connection) -> EdbResult<Vec<EdbContentFiles>> {
    if !table_exists(conn, "content") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&content_files_query(conn))?;
    let rows = stmt.query_map([], content_files_row)?;
    Ok(rows.flatten().collect())
}

/// The first `content` row at `path`, as [`read_content_files`] reads it.
pub fn content_files_at_path(
    conn: &rusqlite::Connection,
    path: &str,
) -> EdbResult<Option<EdbContentFiles>> {
    Ok(conn
        .query_row(
            &format!("{} WHERE c.path = ?1 LIMIT 1", content_files_query(conn)),
            params![path],
            content_files_row,
        )
        .optional()?)
}

/// The query [`read_content_files`] runs, without a filter.
fn content_files_query(conn: &rusqlite::Connection) -> String {
    let path = content_column_or_null(conn, "path");
    let analysis = content_column_or_null(conn, "analysisDataFilePath");
    let (image, join) = content_image_select(conn);
    format!("SELECT c.content_id, {path}, {analysis}, {image} FROM content c {join}")
}

fn content_files_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EdbContentFiles> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

/// The `image` rows' paths; none without the table.
pub fn read_image_paths(conn: &rusqlite::Connection) -> EdbResult<Vec<String>> {
    read_texts(conn, "image", "path")
}

/// `table`'s non-NULL `column` values; none without the table.
fn read_texts(conn: &rusqlite::Connection, table: &str, column: &str) -> EdbResult<Vec<String>> {
    if !table_exists(conn, table) {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!(
        r#"SELECT "{column}" FROM "{table}" WHERE "{column}" IS NOT NULL"#
    ))?;
    let values = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(values.collect::<Result<Vec<_>, _>>()?)
}

/// The playlists (not folders): each one's id and name.
pub fn read_playlist_ids_and_names(conn: &rusqlite::Connection) -> EdbResult<Vec<(i64, String)>> {
    let mut stmt = conn.prepare("SELECT playlist_id, name FROM playlist WHERE attribute = 0")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    Ok(rows.flatten().collect())
}

/// Every `playlist_content` row as `(playlist_id, content_id)`.
pub fn read_playlist_content_pairs(conn: &rusqlite::Connection) -> EdbResult<Vec<(i64, i64)>> {
    let mut stmt = conn.prepare("SELECT playlist_id, content_id FROM playlist_content")?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.flatten().collect())
}

/// Whether the playlist `playlist_id` holds the track `content_id`.
pub fn playlist_has_content(
    conn: &rusqlite::Connection,
    playlist_id: i64,
    content_id: i64,
) -> EdbResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM playlist_content WHERE playlist_id = ?1 AND content_id = ?2 LIMIT 1",
            params![playlist_id, content_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

/// The playlist `playlist_id`'s entries in order: each one's `rowid`,
/// `sequenceNo` (0 for none) and track path (empty for none).
pub fn read_playlist_entries(
    conn: &rusqlite::Connection,
    playlist_id: i64,
) -> EdbResult<Vec<(i64, i64, String)>> {
    let mut stmt = conn.prepare(
        "SELECT pc.rowid, COALESCE(pc.sequenceNo, 0), COALESCE(c.path, '') \
         FROM playlist_content pc LEFT JOIN content c ON c.content_id = pc.content_id \
         WHERE pc.playlist_id = ?1 ORDER BY pc.sequenceNo, pc.rowid",
    )?;
    let rows = stmt.query_map(params![playlist_id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The playlist `playlist_id`'s `content_id`s in stored order.
pub fn read_playlist_content_ids(
    conn: &rusqlite::Connection,
    playlist_id: i64,
) -> EdbResult<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT pc.content_id FROM playlist_content pc \
         WHERE pc.playlist_id = ?1 ORDER BY pc.sequenceNo, pc.rowid",
    )?;
    let rows = stmt.query_map(params![playlist_id], |row| row.get(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The `genre` rows' names; none without the table.
pub fn read_genre_names(conn: &rusqlite::Connection) -> EdbResult<Vec<String>> {
    read_texts(conn, "genre", "name")
}

/// A `content` row's path, analysis file and tempo, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbAnalysisTempo {
    pub path: Option<String>,
    pub analysis_path: String,
    pub bpmx100: Option<i64>,
}

/// Each `content` row with an analysis file, as an [`EdbAnalysisTempo`].
pub fn read_content_analysis_tempos(
    conn: &rusqlite::Connection,
) -> EdbResult<Vec<EdbAnalysisTempo>> {
    let mut stmt = conn.prepare(
        "SELECT path, analysisDataFilePath, bpmx100 FROM content \
         WHERE analysisDataFilePath IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(EdbAnalysisTempo {
            path: row.get(0)?,
            analysis_path: row.get(1)?,
            bpmx100: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The `sequenceNo` of the playlist `playlist_id`; 0 for none.
pub fn playlist_sequence_no(conn: &rusqlite::Connection, playlist_id: i64) -> i64 {
    conn.query_row(
        "SELECT COALESCE(sequenceNo, 0) FROM playlist WHERE playlist_id = ?1",
        params![playlist_id],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

/// The playlist `playlist_id`'s entries: each one's `content_id` and the
/// track's path.
pub fn read_playlist_content_paths(
    conn: &rusqlite::Connection,
    playlist_id: i64,
) -> EdbResult<Vec<(i64, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT pc.content_id, c.path FROM playlist_content pc \
         JOIN content c ON c.content_id = pc.content_id WHERE pc.playlist_id = ?1",
    )?;
    let rows = stmt.query_map(params![playlist_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The highest entry `sequenceNo` of the playlist `playlist_id`; 0 for
/// none.
pub fn max_playlist_entry_sequence(conn: &rusqlite::Connection, playlist_id: i64) -> i64 {
    conn.query_row(
        "SELECT COALESCE(MAX(sequenceNo), 0) FROM playlist_content WHERE playlist_id = ?1",
        params![playlist_id],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

/// The name of the `playlist` row `playlist_id`; `None` without one, or a
/// row without a name.
pub fn playlist_name(conn: &rusqlite::Connection, playlist_id: i64) -> EdbResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT name FROM playlist WHERE playlist_id = ?1",
            params![playlist_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// How many entries the playlist `playlist_id` has.
pub fn playlist_entry_count(conn: &rusqlite::Connection, playlist_id: i64) -> EdbResult<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM playlist_content WHERE playlist_id = ?1",
        params![playlist_id],
        |row| row.get(0),
    )?)
}

/// One eDB track's star rating and colour, as the PDB track row carries them
/// (bytes 89 and 88): rating 0–5, colour 0 (none) or a `color` row id 1–8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdbRatingColour {
    pub rating: u8,
    pub color_id: u8,
}

/// `content.path` → rating and colour for every eDB track with a path. A
/// schema without either column reads as 0 for it.
pub fn read_rating_colour_by_path(conn: &rusqlite::Connection) -> HashMap<String, EdbRatingColour> {
    if !table_exists(conn, "content") {
        return HashMap::new();
    }
    let columns = load_table_columns(conn, "content").unwrap_or_default();
    let column_or_zero = |name: &str| {
        if columns.iter().any(|c| c == name) {
            format!("COALESCE({name}, 0)")
        } else {
            "0".to_string()
        }
    };
    let sql = format!(
        "SELECT path, {}, {} FROM content WHERE path IS NOT NULL AND trim(path) <> ''",
        column_or_zero("rating"),
        column_or_zero("color_id"),
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return HashMap::new();
    };
    let byte = |v: i64| u8::try_from(v).unwrap_or(0);
    stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            EdbRatingColour {
                rating: byte(row.get::<_, i64>(1)?),
                color_id: byte(row.get::<_, i64>(2)?),
            },
        ))
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}
