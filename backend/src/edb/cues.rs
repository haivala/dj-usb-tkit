use super::*;

/// One eDB `cue` row: a memory point (`kind` 0) or a hot-cue pad (`kind` 1)
/// at `position_ms`, its `colorTableIndex` (`-1` for none) and comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdbCue {
    pub kind: i64,
    pub color_table_index: i64,
    pub position_ms: u32,
    pub comment: String,
}

/// Every track's path with its `cue` rows, a track without cues included.
/// Empty without a `cue` table.
pub fn read_content_cues(conn: &rusqlite::Connection) -> EdbResult<Vec<(String, Vec<EdbCue>)>> {
    if !table_exists(conn, "cue") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT content.content_id, content.path, cue.kind, cue.colorTableIndex,
                cue.inUsec / 1000, cue.cueComment
           FROM content LEFT JOIN cue ON cue.content_id = content.content_id
          WHERE content.path IS NOT NULL
          ORDER BY content.content_id, cue.cue_id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out: Vec<(String, Vec<EdbCue>)> = Vec::new();
    let mut last_id = None;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if last_id != Some(id) {
            last_id = Some(id);
            out.push((row.get(1)?, Vec::new()));
        }
        let position = row
            .get::<_, Option<i64>>(4)?
            .and_then(|ms| u32::try_from(ms).ok());
        if let (Some(kind), Some(position_ms), Some((_, cues))) =
            (row.get::<_, Option<i64>>(2)?, position, out.last_mut())
        {
            cues.push(EdbCue {
                kind,
                color_table_index: row.get::<_, Option<i64>>(3)?.unwrap_or(-1),
                position_ms,
                comment: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            });
        }
    }
    Ok(out)
}

/// What the eDB tells of a track's cues without its analysis file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EdbCueInfo {
    /// Its cues in the `cue` table, a hot cue's memory point and pad as one.
    /// rekordbox may leave that table empty.
    pub count: u32,
    /// Its `cueUpdateCount` is above 0: cues were edited at some point.
    pub edited: bool,
}

/// [`EdbCueInfo`] by path, for the tracks that have any.
pub fn read_content_cue_info(conn: &rusqlite::Connection) -> EdbResult<Vec<(String, EdbCueInfo)>> {
    let edited = if load_table_column_set(conn, "content")?.contains("cueUpdateCount") {
        "COALESCE(CAST(content.cueUpdateCount AS INTEGER), 0) > 0"
    } else {
        "0"
    };
    // Counted in one pass over `cue`, which has no index on its track.
    let (join, count) = if !table_exists(conn, "cue") {
        ("", "0")
    } else {
        (
            "LEFT JOIN (SELECT content_id, COUNT(DISTINCT inUsec) AS n FROM cue GROUP BY content_id)
               AS counted ON counted.content_id = content.content_id",
            "COALESCE(counted.n, 0)",
        )
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT content.path, {count}, {edited} FROM content {join}
          WHERE content.path IS NOT NULL AND ({count} > 0 OR {edited})"
    ))?;
    let rows = stmt.query_map([], |row| {
        let info = EdbCueInfo {
            count: row.get(1)?,
            edited: row.get(2)?,
        };
        Ok((row.get(0)?, info))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Replaces `content_id`'s `cue` rows with `cues`, in their order. Precise
/// decoder seek anchors (`inMpegFrameNumber`, block offsets, …) are left
/// out: the player recomputes them from `inUsec` and the analysis file.
/// Nothing happens without a `cue` table.
pub fn replace_edb_cues(
    conn: &rusqlite::Connection,
    content_id: i64,
    cues: &[EdbCue],
) -> EdbResult<()> {
    if !table_exists(conn, "cue") {
        return Ok(());
    }
    conn.execute("DELETE FROM cue WHERE content_id = ?1", params![content_id])?;
    if cues.is_empty() {
        return Ok(());
    }
    let cue_columns = load_table_column_set(conn, "cue")?;
    let first_id = next_numeric_id(conn, "cue", "cue_id")?;
    for (cue_id, cue) in (first_id..).zip(cues) {
        let in_usec = i64::from(cue.position_ms) * 1000;
        let in_frames_150 = ((f64::from(cue.position_ms) * 150.0) / 1000.0).round() as i64;
        let mut fields: Vec<(&str, Value)> = vec![
            ("cue_id", cue_id.into()),
            ("content_id", content_id.into()),
            ("kind", cue.kind.into()),
            ("colorTableIndex", cue.color_table_index.into()),
            ("cueComment", cue.comment.clone().into()),
            ("isActiveLoop", 0i64.into()),
            ("beatLoopNumerator", 0i64.into()),
            ("beatLoopDenominator", 0i64.into()),
            ("inUsec", in_usec.into()),
            ("outUsec", (-1i64).into()),
            ("in150FramePerSec", in_frames_150.into()),
            ("out150FramePerSec", (-1i64).into()),
        ];
        // Only the columns this eDB's `cue` table has.
        fields.retain(|(name, _)| cue_columns.contains(*name));
        insert_row(conn, "cue", &fields)?;
    }
    Ok(())
}
