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
        let col_list = fields
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(", ");
        let placeholders = (1..=fields.len())
            .map(|n| format!("?{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        let values: Vec<Value> = fields.into_iter().map(|(_, v)| v).collect();
        conn.execute(
            &format!("INSERT INTO cue ({col_list}) VALUES ({placeholders})"),
            rusqlite::params_from_iter(values.iter()),
        )?;
    }
    Ok(())
}

/// Turns on hot-cue auto load for `content_id`, when `content` has the column.
pub fn set_hot_cue_auto_load(
    conn: &rusqlite::Connection,
    content_id: i64,
    content_columns: &HashSet<String>,
) -> EdbResult<()> {
    if content_columns.contains("isHotCueAutoLoadOn") {
        conn.execute(
            "UPDATE content SET isHotCueAutoLoadOn = 1 WHERE content_id = ?1",
            params![content_id],
        )?;
    }
    Ok(())
}
