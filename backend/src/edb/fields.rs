//! A `content` row's values with the names its ids point at, as the
//! strict-parity repair and the history sync carry them over.

use super::*;

/// A `content` row's values the repair carries over, with the names its
/// dictionary ids point at. Missing or empty values are `None`.
#[derive(Debug, Default, Clone)]
pub struct EdbContentFields {
    pub content_id: i64,
    pub path: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub label: Option<String>,
    pub key: Option<String>,
    pub remixer: Option<String>,
    pub composer: Option<String>,
    pub artwork_path: Option<String>,
    pub analysis_path: Option<String>,
    pub comment: Option<String>,
    pub isrc: Option<String>,
    pub date_added: Option<String>,
    pub date_created: Option<String>,
    pub release_date: Option<String>,
    pub bpmx100: Option<i64>,
    pub length: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub rating: Option<i64>,
    pub color_id: Option<i64>,
    pub release_year: Option<i64>,
    pub bitrate: Option<i64>,
    pub sampling_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub file_size: Option<i64>,
    pub file_type: Option<i64>,
    pub master_db_id: Option<i64>,
    pub master_content_id: Option<i64>,
    pub content_link: Option<i64>,
}

/// Every eDB `content` row's [`EdbContentFields`], by `content_id`. Reads
/// raw values: nothing is substituted for a missing one, and a placeholder
/// date ([`is_placeholder_date`]) reads as missing.
pub fn read_edb_content_fields(
    conn: &rusqlite::Connection,
) -> EdbResult<HashMap<i64, EdbContentFields>> {
    use rusqlite::types::Value;
    if !table_exists(conn, "content") {
        return Ok(HashMap::new());
    }
    let columns = load_table_columns(conn, "content")?;
    let col = |name: &str| column_or_null(&columns, "c", name);
    let mut joins = Vec::<String>::new();
    // The name in `table` the `fk` column points at.
    let mut name_of = |table: &str, alias: &str, fk: &str| match col(fk).as_str() {
        "NULL" => "NULL".to_string(),
        _ if !table_exists(conn, table) => "NULL".to_string(),
        fk => {
            joins.push(format!(
                "LEFT JOIN \"{table}\" {alias} ON {alias}.{table}_id = {fk}"
            ));
            format!("{alias}.name")
        }
    };
    let artist = name_of("artist", "ar", "artist_id_artist");
    let remixer = name_of("artist", "rx", "artist_id_remixer");
    let composer = name_of("artist", "cp", "artist_id_composer");
    let album = name_of("album", "al", "album_id");
    let genre = name_of("genre", "ge", "genre_id");
    let label = name_of("label", "lb", "label_id");
    let key = name_of("key", "ky", "key_id");
    let (artwork, image_join) = content_image_select(conn);
    if !image_join.is_empty() {
        joins.push(image_join);
    }
    let sql = format!(
        "SELECT c.content_id, {}, {}, {artist}, {album}, {genre}, {label}, {key}, {remixer}, \
         {composer}, {artwork}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, \
         {}, {}, {}, {}, {} FROM content c {}",
        col("path"),
        col("title"),
        col("analysisDataFilePath"),
        col("djComment"),
        col("isrc"),
        col("dateAdded"),
        col("dateCreated"),
        col("releaseDate"),
        col("bpmx100"),
        col("length"),
        col("trackNo"),
        col("discNo"),
        col("rating"),
        col("color_id"),
        col("releaseYear"),
        col("bitrate"),
        col("samplingRate"),
        col("bitDepth"),
        col("fileSize"),
        col("fileType"),
        col("masterDbId"),
        col("masterContentId"),
        col("contentLink"),
        joins.join(" "),
    );
    let text = |v: Value| match v {
        Value::Text(t) => Some(t).filter(|t| !t.trim().is_empty()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Real(f) => Some(f.to_string()),
        _ => None,
    };
    let int = |v: Value| match v {
        Value::Integer(i) => Some(i),
        Value::Real(f) => Some(f as i64),
        Value::Text(t) => t.trim().parse::<i64>().ok(),
        _ => None,
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        let v = |i: usize| row.get::<_, Value>(i);
        Ok(EdbContentFields {
            content_id: row.get(0)?,
            path: text(v(1)?),
            title: text(v(2)?),
            artist: text(v(3)?),
            album: text(v(4)?),
            genre: text(v(5)?),
            label: text(v(6)?),
            key: text(v(7)?),
            remixer: text(v(8)?),
            composer: text(v(9)?),
            artwork_path: text(v(10)?),
            analysis_path: text(v(11)?),
            comment: text(v(12)?),
            isrc: text(v(13)?),
            date_added: text(v(14)?).filter(|d| !is_placeholder_date(d)),
            date_created: text(v(15)?).filter(|d| !is_placeholder_date(d)),
            release_date: text(v(16)?),
            bpmx100: int(v(17)?),
            length: int(v(18)?),
            track_no: int(v(19)?),
            disc_no: int(v(20)?),
            rating: int(v(21)?),
            color_id: int(v(22)?),
            release_year: int(v(23)?),
            bitrate: int(v(24)?),
            sampling_rate: int(v(25)?),
            bit_depth: int(v(26)?),
            file_size: int(v(27)?),
            file_type: int(v(28)?),
            master_db_id: int(v(29)?),
            master_content_id: int(v(30)?),
            content_link: int(v(31)?),
        })
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let row = row?;
        out.insert(row.content_id, row);
    }
    Ok(out)
}
