//! The tracks a removed source folder took out of the library, kept for a
//! while: adding the folder again brings each one back as it was (analysis,
//! edits, cues, cover and its places in the playlists) instead of a new,
//! unanalyzed track. A month after the removal they go for good, with their
//! cached analysis files and covers.
//!
//! A track is kept as its rows, by column name, so a column added since its
//! removal is left at its default and one dropped since is left out.

use std::path::Path;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value as Json};

use crate::error::{BackendError, BackendResult};

/// How long a removed folder's tracks are kept.
pub(crate) const KEEP_DAYS: i64 = 30;

/// Takes `track_id` out of the library and keeps it: its row, its cues and
/// the playlists it was in (one entry each time it was in one).
pub(super) fn keep_removed_track(
    tx: &rusqlite::Transaction<'_>,
    track_id: &str,
    now: &str,
) -> BackendResult<()> {
    let Some(row) = rows_as_json(tx, "SELECT * FROM tracks WHERE id = ?1", track_id)?
        .into_iter()
        .next()
    else {
        return Ok(());
    };
    let cues = rows_as_json(
        tx,
        "SELECT * FROM track_cues WHERE track_id = ?1 ORDER BY sort_order, position_ms",
        track_id,
    )?;
    let playlist_ids = {
        let mut stmt = tx.prepare(
            "SELECT playlist_id FROM playlist_tracks WHERE track_id = ?1
              ORDER BY playlist_id, position",
        )?;
        stmt.query_map(params![track_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    tx.execute(
        "INSERT OR REPLACE INTO removed_tracks
           (id, file_path, file_size_bytes, file_modified_at, waveform_peaks_path,
            track_row, cues, playlist_ids, removed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            track_id,
            row.get("file_path").and_then(Json::as_str),
            row.get("file_size_bytes").and_then(Json::as_i64),
            row.get("file_modified_at").and_then(Json::as_i64),
            row.get("waveform_peaks_path").and_then(Json::as_str),
            Json::Object(row.clone()).to_string(),
            Json::Array(cues.into_iter().map(Json::Object).collect()).to_string(),
            serde_json::to_string(&playlist_ids).map_err(json_error)?,
            now,
        ],
    )?;
    tx.execute("DELETE FROM tracks WHERE id = ?1", params![track_id])?;
    Ok(())
}

/// Brings back each kept track whose file is among `files` (path, size,
/// date) unchanged; see [`bring_back_track`]. Returns how many came back.
pub(super) fn bring_back_tracks<'a>(
    tx: &rusqlite::Transaction<'_>,
    files: impl IntoIterator<Item = (&'a str, Option<i64>, Option<i64>)>,
    now: &str,
) -> BackendResult<usize> {
    let any_kept: bool =
        tx.query_row("SELECT EXISTS(SELECT 1 FROM removed_tracks)", [], |row| {
            row.get(0)
        })?;
    if !any_kept {
        return Ok(0);
    }
    let mut brought_back = 0;
    for (path, size, modified) in files {
        if bring_back_track(tx, path, size, modified, now)?.is_some() {
            brought_back += 1;
        }
    }
    Ok(brought_back)
}

/// The kept track whose file is `path`, at `size` bytes and dated `modified`
/// (Unix seconds), back in the library: the same file found again, with no
/// track of its own since. Its places go at the end of the playlists still
/// there. Returns its id.
fn bring_back_track(
    tx: &rusqlite::Transaction<'_>,
    path: &str,
    size: Option<i64>,
    modified: Option<i64>,
    now: &str,
) -> BackendResult<Option<String>> {
    let kept = tx
        .query_row(
            "SELECT id, track_row, cues, playlist_ids FROM removed_tracks
              WHERE file_path = ?1 AND file_size_bytes IS ?2 AND file_modified_at IS ?3
                AND NOT EXISTS (SELECT 1 FROM tracks WHERE file_path = ?1)
              ORDER BY removed_at DESC LIMIT 1",
            params![path, size, modified],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((id, track_row, cues, playlist_ids)) = kept else {
        return Ok(None);
    };
    tx.execute("DELETE FROM removed_tracks WHERE id = ?1", params![id])?;
    let Json::Object(track_row) = serde_json::from_str(&track_row).map_err(json_error)? else {
        return Ok(None);
    };
    insert_json_row(tx, "tracks", &track_row)?;
    if let Json::Array(cues) = serde_json::from_str(&cues).map_err(json_error)? {
        for cue in cues {
            if let Json::Object(cue) = cue {
                insert_json_row(tx, "track_cues", &cue)?;
            }
        }
    }
    let playlist_ids: Vec<String> = serde_json::from_str(&playlist_ids).map_err(json_error)?;
    let mut by_playlist = Vec::<(String, Vec<String>)>::new();
    for playlist_id in playlist_ids {
        match by_playlist.last_mut() {
            Some((last, ids)) if *last == playlist_id => ids.push(id.clone()),
            _ => by_playlist.push((playlist_id, vec![id.clone()])),
        }
    }
    for (playlist_id, ids) in by_playlist {
        super::playlists::append_to_playlist_end(tx, &playlist_id, &ids, now)?;
    }
    Ok(Some(id))
}

/// Deletes for good the tracks kept for longer than [`KEEP_DAYS`], with the
/// cached analysis files and covers nothing else uses. Returns how many went.
pub(super) fn forget_old_removed_tracks(
    tx: &rusqlite::Transaction<'_>,
    data_dir: &Path,
) -> BackendResult<usize> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(KEEP_DAYS)).to_rfc3339();
    let old = {
        let mut stmt =
            tx.prepare("SELECT id, waveform_peaks_path FROM removed_tracks WHERE removed_at < ?1")?;
        stmt.query_map(params![cutoff], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
    };
    if old.is_empty() {
        return Ok(0);
    }
    tx.execute(
        "DELETE FROM removed_tracks WHERE removed_at < ?1",
        params![cutoff],
    )?;
    super::library::forget_removed_tracks(tx, data_dir, &old)?;
    Ok(old.len())
}

fn json_error(err: serde_json::Error) -> BackendError {
    BackendError::Internal(format!("kept track data: {err}"))
}

/// The rows `sql` (one `?1` parameter) answers, each as its columns by name.
fn rows_as_json(
    conn: &rusqlite::Connection,
    sql: &str,
    param: &str,
) -> BackendResult<Vec<Map<String, Json>>> {
    let mut stmt = conn.prepare(sql)?;
    let names = stmt.column_names().map(str::to_string).collect::<Vec<_>>();
    let mut rows = stmt.query(params![param])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut object = Map::new();
        for (index, name) in names.iter().enumerate() {
            let value = match row.get_ref(index)? {
                ValueRef::Null | ValueRef::Blob(_) => Json::Null,
                ValueRef::Integer(n) => Json::from(n),
                ValueRef::Real(n) => {
                    serde_json::Number::from_f64(n).map_or(Json::Null, Json::Number)
                }
                ValueRef::Text(text) => Json::from(String::from_utf8_lossy(text).into_owned()),
            };
            object.insert(name.clone(), value);
        }
        out.push(object);
    }
    Ok(out)
}

/// Inserts `row` into `table`, by the columns the table has now.
fn insert_json_row(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    row: &Map<String, Json>,
) -> BackendResult<()> {
    let columns = {
        let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
        stmt.query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?
    };
    let (names, values): (Vec<&str>, Vec<Value>) = columns
        .iter()
        .filter_map(|column| {
            let value = match row.get(column)? {
                Json::Null => Value::Null,
                Json::Bool(flag) => Value::Integer(i64::from(*flag)),
                Json::Number(n) => n
                    .as_i64()
                    .map(Value::Integer)
                    .or_else(|| n.as_f64().map(Value::Real))?,
                Json::String(text) => Value::Text(text.clone()),
                _ => return None,
            };
            Some((column.as_str(), value))
        })
        .unzip();
    let placeholders = (1..=names.len())
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute(
        &format!(
            "INSERT INTO {table} ({}) VALUES ({placeholders})",
            names.join(", ")
        ),
        rusqlite::params_from_iter(values),
    )?;
    Ok(())
}
