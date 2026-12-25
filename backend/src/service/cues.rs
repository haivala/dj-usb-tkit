//! Track cue points and beat-grid ("first beat") editing.
//!
//! This app targets CDJ playback directly (not Rekordbox), so a cue is just a
//! position + optional name + colour. A hot cue is written on save/export as
//! BOTH a memory point and a hot-cue pad (A–H); a track has at most 8.
//! Memory cues (`TrackCue::memory`) are memory points only, any number of
//! them, as rekordbox writes them to mark a track's structure.
//! On top of those, a track may carry one memory-only *playback-start* cue
//! (`TrackCue::playback_start`) at or before the first hot cue, so a CDJ's
//! auto-cue loads there (typically the first beat) rather than on cue A.
//!
//! Cues live in the local `track_cues` table. `get_track_detail` /
//! `save_track_analysis_edits` read and replace them; on save the cached ANLZ
//! bundle is rewritten so the local `.DAT`/`.EXT` carry the new cue list + beat
//! grid, and export/import plumb the same data onto the USB Rekordbox database
//! (see `anlz`, `service::export`).

use super::cue_sync::{CueChange, CueWrite};
use super::export_helpers::key_names_match;
use super::key_notation::{self, KeyNotation, key_notation_setting};
use super::track_matching::{content_fingerprint_key, pdb_track_fingerprint};
use super::transcode_export::transcode_offset_for_usb_file;
use super::usb::staging::{DbKind, SessionBackup, UsbDatabases};
use super::{
    BackendService, TRACK_COLS, apply_frontend_track_fields, local_cache_bundle_dat, now,
    row_to_track,
};
use crate::anlz::{
    AnlzAnalysisEdits, AnlzCue, apply_analysis_edits_to_anlz, read_cues_from_anlz,
    read_first_beat_from_anlz,
};
use crate::anlz::{pwv5_from_ext_bytes, read_pwv5_from_anlz};
use crate::atomic_write::atomic_write_bytes;
use crate::edb::{EdbCue, load_table_column_set, replace_edb_cues, set_hot_cue_auto_load};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging;
use crate::models::{
    GetTrackDetailRequest, GetUsbTrackDetailRequest, KeyOption, KeyOptionGroup,
    ResolvePlaybackSourceRequest, SaveTrackAnalysisEditsData, SaveTrackAnalysisEditsRequest,
    SaveUsbTrackAnalysisEditsData, SaveUsbTrackAnalysisEditsRequest, TrackCue, TrackCueInput,
    TrackDetail, UsbTrackAnalysisDetail,
};
use crate::pdb::file::pdb_page_size;
use crate::service::usb::root::{
    resolve_usb_root, resolve_usb_side_path, resolve_usb_side_path_text,
};
use base64::Engine as _;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use uuid::Uuid;

/// Highest number of hot cues a track can carry (one per CDJ hot-cue pad A–H).
pub const MAX_HOT_CUES: u8 = 8;

/// Import cue points + beat-grid anchor from an on-USB ANLZ bundle into the
/// local DB for a freshly materialised USB track — but only when the local
/// track has no cues yet (local edits always win over what's on the stick).
///
/// `dat_path` is the absolute filesystem path to the on-USB `ANLZ0000.DAT`;
/// the sibling `.EXT` (richer: colour + comment) is preferred when present.
/// The exported bundle carries each cue as a memory + hot pair, so entries are
/// deduped by position back into one `track_cues` row.
///
/// `media_path` is the stick's audio file the bundle belongs to: when it is
/// one of the track's transcodes, whose audio starts later, the times are
/// moved back onto the track's own timeline.
pub fn import_anlz_cues_for_track(
    tx: &rusqlite::Transaction<'_>,
    track_id: &str,
    dat_path: &Path,
    media_path: Option<&Path>,
) -> BackendResult<()> {
    if track_has_cues(tx, track_id)? {
        return Ok(());
    }
    let shift = match media_path {
        Some(media) => transcode_offset_for_usb_file(tx, track_id, media)?.unwrap_or(0),
        None => 0,
    };

    let bytes = read_bundle_cue_bytes(dat_path);
    if bytes.is_empty() {
        return Ok(());
    }

    let mut cues = collapse_anlz_cues(&bytes);
    if let Some(media) = media_path {
        super::cue_sync::remember_imported_cues(tx, media, &cues)?;
    }
    for cue in &mut cues {
        cue.position_ms = cue.position_ms.saturating_sub(shift);
    }
    replace_track_cues(tx, track_id, &cues, "usb")?;

    // Seed the beat-grid anchor when the local row doesn't have one.
    let local_first_beat: Option<i64> = tx
        .query_row(
            "SELECT first_beat_ms FROM tracks WHERE id = ?1",
            params![track_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if local_first_beat.is_none()
        && let Some(first_beat) = read_first_beat_from_anlz(&bytes)
    {
        tx.execute(
            "UPDATE tracks SET first_beat_ms = ?1 WHERE id = ?2 AND first_beat_ms IS NULL",
            params![i64::from(first_beat.saturating_sub(shift)), track_id],
        )?;
    }
    Ok(())
}

/// The bytes of an ANLZ bundle that carry its cues: the `.EXT` (colour and
/// comment) when there is one, else the `.DAT`, else nothing.
fn read_bundle_cue_bytes(dat_path: &Path) -> Vec<u8> {
    std::fs::read(dat_path.with_extension("EXT"))
        .or_else(|_| std::fs::read(dat_path))
        .unwrap_or_default()
}

/// True when the local track already carries cues -- imports never overwrite
/// them (local edits always win).
fn track_has_cues(conn: &Connection, track_id: &str) -> BackendResult<bool> {
    let existing: i64 = conn.query_row(
        "SELECT COUNT(1) FROM track_cues WHERE track_id = ?1",
        params![track_id],
        |row| row.get(0),
    )?;
    Ok(existing > 0)
}

/// Replace the track's `track_cues` rows with `cues`, `sort_order` = list
/// order, and record where the track's cues came from (`tracks.cue_source`:
/// `'rekordbox'`, `'mixxx'`, `'usb'`; the cue editor writes `'user'`, even
/// for an emptied list, so an import asks before filling it again).
pub(crate) fn replace_track_cues(
    conn: &Connection,
    track_id: &str,
    cues: &[TrackCue],
    source: &str,
) -> BackendResult<()> {
    let now = now();
    conn.execute(
        "DELETE FROM track_cues WHERE track_id = ?1",
        params![track_id],
    )?;
    conn.execute(
        "UPDATE tracks SET cue_source = ?1 WHERE id = ?2",
        params![source, track_id],
    )?;
    for (index, cue) in cues.iter().enumerate() {
        conn.execute(
            "INSERT INTO track_cues
               (id, track_id, position_ms, color_id, name, sort_order, is_playback_start,
                is_memory, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![
                cue.id,
                track_id,
                i64::from(cue.position_ms),
                cue.color_id.map(i64::from),
                cue.name,
                index as i64,
                cue.playback_start,
                cue.memory,
                now,
            ],
        )?;
    }
    Ok(())
}

/// Collapse the memory + hot-cue entries in an ANLZ bundle into one dedup-by-
/// position `TrackCue` list ordered by position, preferring a non-empty
/// comment / a valid palette colour. A position with a hot-cue pad is a hot
/// cue (its memory point is the pad's own; at most [`MAX_HOT_CUES`]); a
/// position with only a memory point is a memory cue, keeping its name and
/// colour, with no limit. Each returned cue gets a fresh synthetic id —
/// callers that persist it assign their own.
///
/// An unnamed, uncoloured memory-only entry that comes first, with any other
/// entry after it, is the playback-start cue this app writes; it comes back
/// first, flagged `playback_start`. A named or coloured one is a memory cue, so nothing the
/// player shows is lost.
pub fn collapse_anlz_cues(bytes: &[u8]) -> Vec<TrackCue> {
    #[derive(Default)]
    struct Collapsed {
        color_id: Option<u8>,
        name: Option<String>,
        has_hot: bool,
    }
    let mut by_position: BTreeMap<u32, Collapsed> = BTreeMap::new();
    for cue in read_cues_from_anlz(bytes) {
        let entry = by_position.entry(cue.position_ms).or_default();
        entry.has_hot |= cue.hot_cue != 0;
        if entry.color_id.is_none() {
            entry.color_id = anlz_cue_color_id(&cue);
        }
        if entry.name.is_none() {
            let trimmed = cue.comment.trim();
            if !trimmed.is_empty() {
                entry.name = Some(trimmed.to_string());
            }
        }
    }

    // The start cue needs another cue after it (`split_cues`).
    let more_than_one = by_position.len() > 1;
    let mut entries = by_position.into_iter().peekable();
    let mut out = Vec::new();
    if more_than_one
        && entries
            .peek()
            .is_some_and(|(_, c)| !c.has_hot && c.name.is_none() && c.color_id.is_none())
    {
        let (position_ms, _) = entries.next().expect("peeked");
        out.push(TrackCue {
            id: Uuid::now_v7().to_string(),
            position_ms,
            color_id: None,
            name: None,
            playback_start: true,
            memory: false,
        });
    }
    let mut hot_count = 0usize;
    for (position_ms, c) in entries {
        if c.has_hot {
            if hot_count == MAX_HOT_CUES as usize {
                continue;
            }
            hot_count += 1;
        }
        out.push(TrackCue {
            id: Uuid::now_v7().to_string(),
            position_ms,
            color_id: c.color_id,
            name: c.name,
            playback_start: false,
            memory: !c.has_hot,
        });
    }
    out
}

/// The local track whose content fingerprint (`content_fingerprint_key`:
/// recorded size, title, artist) matches the PDB row at the hint's media
/// path, when exactly one does.
fn local_track_id_by_usb_fingerprint(
    conn: &Connection,
    usb_root: &Path,
    req: &UsbLocalTrackHint<'_>,
) -> Option<String> {
    let parsed = crate::service::usb::cache::parse_staged_pdb(usb_root).ok()?;
    let row = pdb_track_by_media_path(&parsed, req.usb_media_path_raw).ok()?;
    let fingerprint = pdb_track_fingerprint(&parsed, row)?;
    let size = row.file_size_bytes.map(i64::from);
    // The track's own file, or one of its transcodes (same format and size).
    let transcode_format = crate::audio::format_ext_from_path(req.usb_media_path_raw)
        .as_deref()
        .and_then(crate::audio::TranscodeFormat::parse)
        .map(|format| format.as_str());
    let mut stmt = conn
        .prepare(
            "SELECT id, title, artist FROM tracks WHERE file_size_bytes = ?1
               OR id IN (SELECT track_id FROM track_transcodes
                         WHERE format = ?2 AND file_size_bytes = ?1)",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![size, transcode_format], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .ok()?;
    let mut matches = rows.filter_map(Result::ok).filter(|(_, title, artist)| {
        content_fingerprint_key(
            size,
            title.as_deref().unwrap_or(""),
            artist.as_deref().unwrap_or(""),
        )
        .as_ref()
            == Some(&fingerprint)
    });
    let (track_id, _, _) = matches.next()?;
    matches.next().is_none().then_some(track_id)
}

/// The PDB track row at a USB media path (exact, else ignoring ASCII case).
pub(super) fn pdb_track_by_media_path<'a>(
    parsed: &'a crate::pdb::reader::ParsedPdb,
    media_path: &str,
) -> BackendResult<&'a crate::pdb::reader::PdbTrackRow> {
    let media_path = media_path.trim();
    parsed
        .tracks
        .iter()
        .find(|t| t.track_file_path == media_path)
        .or_else(|| {
            parsed
                .tracks
                .iter()
                .find(|t| t.track_file_path.eq_ignore_ascii_case(media_path))
        })
        .ok_or_else(|| track_not_in_usb_database(media_path))
}

/// The error for editing a USB track that one of the stick's two databases
/// doesn't list: the edit would leave them disagreeing, so it is refused, and
/// the user is pointed at the repair that adds the missing rows.
pub(super) fn track_not_in_usb_database(media_path: &str) -> BackendError {
    BackendError::NotFound(tr::track_detail_cues_error_not_in_usb_database(
        media_path.trim(),
    ))
}

/// The staged PDB's bytes (`bytes`, parsed as `parsed`) with each given
/// track row's t00 tempo and/or key set. Tempo uses export's
/// `round(bpm*100)`; a key the PDB doesn't have yet gets one new t05 row,
/// matched with export's own rule (`key_names_match`). Returns the new bytes
/// to write, or `None` when nothing changes. Nothing is written here, so the
/// caller can block before touching the device.
pub(crate) fn build_pdb_tracks_patch(
    mut bytes: Vec<u8>,
    parsed: &crate::pdb::reader::ParsedPdb,
    rows: &[(&crate::pdb::reader::PdbTrackRow, Option<f64>, Option<&str>)],
) -> BackendResult<Option<Vec<u8>>> {
    let page_size = pdb_page_size(&bytes)?;
    // Keys this patch adds, so a second row with one reuses its new row.
    let mut new_keys = Vec::<(u32, String)>::new();
    let mut next_key_id = parsed.keys.keys().copied().max().unwrap_or(0) + 1;
    let mut mutations = Vec::<crate::pdb::writer::PdbTrackRowMutation>::new();
    for (row, bpm, key) in rows {
        let mut data = crate::pdb::encoding::PdbTrackRowData::from_reader_row(row);
        let mut changed_fields = Vec::<&'static str>::new();

        if let Some(bpm) = bpm
            && row.tempo_x100 != crate::pdb::encoding::tempo_x100(Some(*bpm))
        {
            data.bpm = Some(*bpm);
            changed_fields.push("tempo_x100");
        }

        if let Some(key) = key.and_then(crate::utils::non_blank) {
            let current = parsed.keys.get(&row.key_id);
            if !current.is_some_and(|name| key_names_match(name, key)) {
                let existing = parsed
                    .keys
                    .iter()
                    .filter(|(_, name)| key_names_match(name, key))
                    .map(|(id, _)| *id)
                    .min()
                    .or_else(|| {
                        new_keys
                            .iter()
                            .find(|(_, name)| key_names_match(name, key))
                            .map(|(id, _)| *id)
                    });
                data.key_id = existing.unwrap_or_else(|| {
                    let id = next_key_id;
                    next_key_id += 1;
                    new_keys.push((id, key.to_string()));
                    id
                });
                changed_fields.push("key_id");
            }
        }
        if !changed_fields.is_empty() {
            mutations.push(crate::pdb::writer::PdbTrackRowMutation {
                row: data,
                changed_fields,
            });
        }
    }

    if mutations.is_empty() {
        return Ok(None);
    }
    if !new_keys.is_empty() {
        let keys = new_keys
            .iter()
            .map(|(id, name)| (*id, name.as_str()))
            .collect::<Vec<_>>();
        crate::pdb::writer::append_keys_in_place(&mut bytes, &keys, page_size)?;
    }
    crate::pdb::writer::mutate_tracks_in_place(&mut bytes, &mutations, page_size)?;
    Ok(Some(bytes))
}

/// The stick's PDB, read and parsed, when it has one.
pub(super) fn read_usb_pdb(
    databases: &UsbDatabases,
) -> BackendResult<Option<(Vec<u8>, crate::pdb::reader::ParsedPdb)>> {
    let Some(path) = databases.pdb() else {
        return Ok(None);
    };
    let bytes = std::fs::read(path)?;
    let parsed = crate::pdb::reader::parse_pdb_bytes(&bytes)?;
    Ok(Some((bytes, parsed)))
}

/// Logs that a USB edit of `media_path` went only to the database the track
/// is in, for each database (`gaps`) the stick has but lacks it in. The
/// USB check finds the gap, and Repair USB adds the track.
pub(super) fn report_usb_database_gaps(media_path: &str, gaps: &[DbKind]) {
    for gap in gaps {
        logging::emit_text(
            logging::Level::Warn,
            "usb-edit",
            &tr::usb_warning_track_missing_from_database(media_path.trim(), gap.label()),
        );
    }
}

/// Read/rewrite an ANLZ `.DAT` bundle and its sibling `.EXT` in place with
/// `edits`, then `cues` applied (`.EXT` only when it exists). Shared by the
/// local analysis-cache regenerator and the USB-native save.
fn rewrite_anlz_bundle_files(
    dat_path: &Path,
    edits: &AnlzAnalysisEdits<'_>,
    cues: &CueChange,
) -> BackendResult<()> {
    let ext_path = dat_path.with_extension("EXT");
    let dat = std::fs::read(dat_path)?;
    atomic_write_bytes(
        dat_path,
        &cues.apply(apply_analysis_edits_to_anlz(&dat, edits)),
    )?;
    if ext_path.is_file() {
        let ext = std::fs::read(&ext_path)?;
        atomic_write_bytes(
            &ext_path,
            &cues.apply(apply_analysis_edits_to_anlz(&ext, edits)),
        )?;
    }
    Ok(())
}

/// A hot-cue colour: the palette index stored in `track_cues.color_id` plus the
/// RGB and Rekordbox "colour code" derived from it for the ANLZ `PCP2` entry and
/// the eDB `cue.colorTableIndex`.
#[derive(Debug, Clone, Copy)]
pub struct HotcuePaletteEntry {
    pub id: u8,
    pub rgb: (u8, u8, u8),
    pub color_code: u8,
}

/// The colours the track-detail modal offers for cues (verified on a CDJ).
pub const HOTCUE_PALETTE: &[HotcuePaletteEntry] = &[
    HotcuePaletteEntry {
        id: 1,
        rgb: (0xDE, 0x44, 0xCF),
        color_code: 1,
    }, // pink
    HotcuePaletteEntry {
        id: 2,
        rgb: (0xE1, 0x24, 0x24),
        color_code: 2,
    }, // red
    HotcuePaletteEntry {
        id: 3,
        rgb: (0xE9, 0x7A, 0x1E),
        color_code: 3,
    }, // orange
    HotcuePaletteEntry {
        id: 4,
        rgb: (0xE3, 0xC7, 0x1B),
        color_code: 4,
    }, // yellow
    HotcuePaletteEntry {
        id: 5,
        rgb: (0x4E, 0xB6, 0x48),
        color_code: 5,
    }, // green
    HotcuePaletteEntry {
        id: 6,
        rgb: (0x1F, 0xAD, 0xC4),
        color_code: 6,
    }, // aqua
    HotcuePaletteEntry {
        id: 7,
        rgb: (0x2A, 0x5B, 0xD8),
        color_code: 7,
    }, // blue
    HotcuePaletteEntry {
        id: 8,
        rgb: (0x8A, 0x3F, 0xD1),
        color_code: 8,
    }, // purple
];

/// Default cue colour index applied when the UI omits one.
pub const DEFAULT_HOTCUE_COLOR_ID: u8 = 5;

pub(crate) fn palette_entry(color_id: u8) -> Option<HotcuePaletteEntry> {
    HOTCUE_PALETTE.iter().copied().find(|e| e.id == color_id)
}

pub fn is_valid_color_id(color_id: u8) -> bool {
    palette_entry(color_id).is_some()
}

/// The palette id whose colour is closest (squared RGB distance) to a
/// `0xRRGGBB` value, for importing cue colours from other DJ software.
pub fn nearest_palette_color_id(rgb: u32) -> u8 {
    let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
    HOTCUE_PALETTE
        .iter()
        .min_by_key(|e| {
            let dr = i64::from(e.rgb.0) - i64::from(r);
            let dg = i64::from(e.rgb.1) - i64::from(g);
            let db = i64::from(e.rgb.2) - i64::from(b);
            dr * dr + dg * dg + db * db
        })
        .map(|e| e.id)
        .unwrap_or(DEFAULT_HOTCUE_COLOR_ID)
}

/// An ANLZ cue's palette colour: its `color_id` when it is one of ours, else
/// the palette colour nearest its RGB (a CDJ writes only the RGB), else none.
fn anlz_cue_color_id(cue: &AnlzCue) -> Option<u8> {
    if is_valid_color_id(cue.color_id) {
        return Some(cue.color_id);
    }
    let (r, g, b) = cue.color_rgb;
    (cue.color_rgb != (0, 0, 0)).then(|| nearest_palette_color_id(u32::from_be_bytes([0, r, g, b])))
}

/// A cue list as the cue editor gets it: every cue that can carry a colour has
/// one, exactly as a save would store it — a blank fills in with a colour
/// nothing else on the track uses, so the editor never shows two of a kind.
fn cues_for_editor(mut cues: Vec<TrackCue>) -> Vec<TrackCue> {
    fill_blank_cue_colours(&mut cues);
    cues
}

/// Give blank cue colours a palette colour nothing else in `cues` has, so no two
/// cues of a track share one; with all eight taken (more cues than colours) they
/// fall back to the default. Hot cues and memory cues both get one — only the
/// playback-start cue never carries a colour.
fn fill_blank_cue_colours(cues: &mut [TrackCue]) {
    let mut claimed: HashSet<u8> = cues.iter().filter_map(|c| c.color_id).collect();
    for cue in cues
        .iter_mut()
        .filter(|c| !c.playback_start && c.color_id.is_none())
    {
        cue.color_id = Some(
            HOTCUE_PALETTE
                .iter()
                .map(|entry| entry.id)
                .find(|id| claimed.insert(*id))
                .unwrap_or(DEFAULT_HOTCUE_COLOR_ID),
        );
    }
}

fn row_to_track_cue(row: &rusqlite::Row<'_>, base: usize) -> rusqlite::Result<TrackCue> {
    Ok(TrackCue {
        id: row.get(base)?,
        position_ms: row.get::<_, i64>(base + 1)?.max(0) as u32,
        color_id: row.get::<_, Option<i64>>(base + 2)?.map(|v| v as u8),
        name: row.get(base + 3)?,
        playback_start: row.get::<_, i64>(base + 4)? != 0,
        memory: row.get::<_, i64>(base + 5)? != 0,
    })
}

/// Read a track's cue list in stable render order.
pub fn load_track_cues(conn: &Connection, track_id: &str) -> BackendResult<Vec<TrackCue>> {
    let mut stmt = conn.prepare(
        "SELECT id, position_ms, color_id, name, is_playback_start, is_memory
           FROM track_cues WHERE track_id = ?1
          ORDER BY sort_order, position_ms",
    )?;
    let rows = stmt.query_map(params![track_id], |row| row_to_track_cue(row, 0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Batch-load cue lists for many tracks at once (one query), keyed by track id.
/// Tracks with no cues are absent from the map.
pub fn load_track_cues_bulk(
    conn: &Connection,
    track_ids: &[String],
) -> BackendResult<std::collections::HashMap<String, Vec<TrackCue>>> {
    let mut out: std::collections::HashMap<String, Vec<TrackCue>> =
        std::collections::HashMap::new();
    if track_ids.is_empty() {
        return Ok(out);
    }
    let placeholders = vec!["?"; track_ids.len()].join(", ");
    let sql = format!(
        "SELECT track_id, id, position_ms, color_id, name, is_playback_start, is_memory
           FROM track_cues WHERE track_id IN ({placeholders})
          ORDER BY track_id, sort_order, position_ms"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(track_ids.iter()), |row| {
        Ok((row.get::<_, String>(0)?, row_to_track_cue(row, 1)?))
    })?;
    for row in rows {
        let (track_id, cue) = row?;
        out.entry(track_id).or_default().push(cue);
    }
    Ok(out)
}

/// Cue list for a track as ANLZ encoder inputs.
pub fn anlz_cues_for_track(conn: &Connection, track_id: &str) -> BackendResult<Vec<AnlzCue>> {
    Ok(anlz_cues_from_track_cues(&load_track_cues(conn, track_id)?))
}

/// A cue list split by what each cue becomes on the device (see [`split_cues`]).
pub struct SplitCues<'a> {
    /// The memory-only playback-start cue, when it lies before the first hot cue.
    pub start: Option<&'a TrackCue>,
    /// Hot cues in position order, capped at [`MAX_HOT_CUES`].
    pub hot: Vec<&'a TrackCue>,
    /// Memory cues in position order, one per position.
    pub memory: Vec<&'a TrackCue>,
}

/// Split a cue list into the playback-start cue, the hot cues and the memory
/// cues. The start cue is dropped when there is no other cue (hot or memory)
/// or when it isn't before the first hot cue (at a hot cue's position, that
/// hot cue's own memory point already sits there); a memory cue is dropped at
/// a hot cue's or the start cue's position for the same reason.
pub fn split_cues(cues: &[TrackCue]) -> SplitCues<'_> {
    let mut hot: Vec<&TrackCue> = cues.iter().filter(|c| c.is_hot()).collect();
    hot.sort_by_key(|c| c.position_ms);
    hot.truncate(MAX_HOT_CUES as usize);
    let start = cues
        .iter()
        .find(|c| c.playback_start)
        .filter(|s| match hot.first() {
            Some(first) => s.position_ms < first.position_ms,
            None => cues
                .iter()
                .any(|c| c.memory && c.position_ms != s.position_ms),
        });
    let taken: HashSet<u32> = hot
        .iter()
        .chain(start.iter())
        .map(|c| c.position_ms)
        .collect();
    let mut memory: Vec<&TrackCue> = cues
        .iter()
        .filter(|c| c.memory && !taken.contains(&c.position_ms))
        .collect();
    memory.sort_by_key(|c| c.position_ms);
    memory.dedup_by_key(|c| c.position_ms);
    SplitCues { start, hot, memory }
}

/// Rewrites the eDB `cue` rows of `content_id` from the app's cue list; a
/// track with cues gets hot-cue auto load. The app owns the cues of the
/// tracks it exports: the rows it has are replaced. `content.cueUpdateCount`
/// is the caller's to set.
pub fn write_edb_cues_for_content(
    conn: &Connection,
    content_id: i64,
    cues: &[TrackCue],
    content_columns: &HashSet<String>,
) -> BackendResult<()> {
    if !crate::edb::table_exists(conn, "cue") {
        return Ok(());
    }
    replace_edb_cues(conn, content_id, &edb_cue_rows(cues))?;
    if !cues.is_empty() {
        set_hot_cue_auto_load(conn, content_id, content_columns)?;
    }
    Ok(())
}

/// The eDB `cue` rows of a cue list. Each hot cue is written twice: a
/// memory point (kind 0) and, for the first 8 by position, a hot-cue pad
/// (kind 1) carrying the colour; hot-slot order is the insert order. The
/// playback-start cue is a lone memory point, written first; each memory cue
/// is a lone memory point with its own colour, in position order among the
/// hot cues. Hot cues carry `colorTableIndex`; a hot cue's memory point and
/// the playback-start cue use `-1`; a memory cue its colour or `-1`, and its
/// name like a hot cue.
fn edb_cue_rows(cues: &[TrackCue]) -> Vec<EdbCue> {
    const MEMORY: (i64, i64) = (0, -1);
    let split = split_cues(cues);
    let color_index = |cue: &TrackCue| cue.color_id.map_or(-1, i64::from);
    let mut points: Vec<(&TrackCue, Vec<(i64, i64)>)> = split
        .memory
        .into_iter()
        .map(|cue| (cue, vec![(0, color_index(cue))]))
        .chain(
            split
                .hot
                .into_iter()
                .map(|cue| (cue, vec![MEMORY, (1, i64::from(cue.color_id.unwrap_or(0)))])),
        )
        .collect();
    points.sort_by_key(|(cue, _)| cue.position_ms);
    split
        .start
        .map(|cue| (cue, vec![MEMORY]))
        .into_iter()
        .chain(points)
        .flat_map(|(cue, kinds)| {
            kinds
                .into_iter()
                .map(move |(kind, color_table_index)| EdbCue {
                    kind,
                    color_table_index,
                    position_ms: cue.position_ms,
                    comment: cue.name.clone().unwrap_or_default(),
                })
        })
        .collect()
}

/// Expand each hot cue into a memory `AnlzCue` **and** a hot `AnlzCue`
/// (slot 1..=8 by position order); a memory cue becomes a lone memory
/// `AnlzCue` with its colour and name, and the playback-start cue a lone,
/// unnamed and uncoloured one. The `PCOB`/`PCO2` encoders split on `is_hot()`.
pub fn anlz_cues_from_track_cues(cues: &[TrackCue]) -> Vec<AnlzCue> {
    let split = split_cues(cues);
    let point = |cue: &TrackCue, hot_cue: u32| {
        let (color_id, color_rgb, color_code) = match cue.color_id.and_then(palette_entry) {
            Some(entry) => (entry.id, entry.rgb, entry.color_code),
            None => (0, (0, 0, 0), 0),
        };
        AnlzCue {
            position_ms: cue.position_ms,
            hot_cue,
            color_id,
            color_rgb,
            color_code,
            comment: cue.name.clone().unwrap_or_default(),
        }
    };

    let mut out = Vec::with_capacity(split.hot.len() * 2 + split.memory.len() + 1);
    if let Some(start) = split.start {
        out.push(AnlzCue {
            position_ms: start.position_ms,
            ..AnlzCue::default()
        });
    }
    out.extend(split.memory.iter().map(|cue| point(cue, 0)));
    for (i, cue) in split.hot.iter().enumerate() {
        out.push(point(cue, 0)); // memory point
        out.push(point(cue, (i + 1) as u32)); // hot-cue pad A..H
    }
    out
}

/// The musical keys the track-detail modal's key stepper offers, in standard
/// notation exactly as `stratum-dsp`'s `Key::name()` and the essentia runner
/// emit it (sharp-only, e.g. "C#" never "Db"): 12 majors then 12 minors.
/// The cue editor gets them from [`key_option_groups`] on the track detail.
pub const KEY_OPTIONS: &[&str] = &[
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B", "Cm", "C#m", "Dm", "D#m",
    "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm",
];

/// [`KEY_OPTIONS`] as the cue editor's picker shows them: majors, then minors.
/// Values stay classic (what a save sends); labels follow `notation`, and in
/// Camelot notation each group is in wheel order (1B, 2B, …).
fn key_option_groups(notation: KeyNotation) -> Vec<KeyOptionGroup> {
    let group = |label: &str, minor: bool| {
        let mut keys: Vec<&str> = KEY_OPTIONS
            .iter()
            .copied()
            .filter(|k| k.ends_with('m') == minor)
            .collect();
        if notation == KeyNotation::Camelot {
            keys.sort_by_key(|k| key_notation::key_sort_rank(k));
        }
        KeyOptionGroup {
            label: label.to_string(),
            keys: keys
                .into_iter()
                .map(|k| KeyOption {
                    value: k.to_string(),
                    label: key_notation::display_key(k, notation),
                })
                .collect(),
        }
    };
    vec![group("Major", false), group("Minor", true)]
}

/// Trim and validate a user-entered musical key against `KEY_OPTIONS`. Only
/// gates new *user* edits through the save endpoints — a track's stored key
/// (from essentia, which can emit flat spellings, or a legacy value) is never
/// re-validated by this.
fn normalize_key_input(key: &str) -> BackendResult<String> {
    let trimmed = key.trim();
    if !KEY_OPTIONS.contains(&trimmed) {
        return Err(BackendError::Validation(
            tr::track_detail_cues_error_unknown_key(trimmed),
        ));
    }
    Ok(trimmed.to_string())
}

/// Validate a cue-list edit. Hot cues are capped at [`MAX_HOT_CUES`]; memory
/// cues have no limit and an optional colour (no default). At most one
/// playback-start cue is allowed, it carries no name or colour, it is dropped
/// when there is no other cue (hot or memory), pulled back to the earliest hot
/// cue when it lies after it, and is returned first. A memory cue at a hot cue's or the
/// start cue's position is dropped: that cue's memory point already sits there.
/// Each cue gets a fresh id.
fn normalize_cues(
    inputs: &[TrackCueInput],
    duration_ms: Option<u64>,
) -> BackendResult<Vec<TrackCue>> {
    if inputs.iter().any(|c| c.playback_start && c.memory) {
        return Err(BackendError::Internal(
            "a cue can't be both a memory cue and the playback start".to_string(),
        ));
    }
    let hot_count = inputs
        .iter()
        .filter(|c| !c.playback_start && !c.memory)
        .count();
    if hot_count > MAX_HOT_CUES as usize {
        return Err(BackendError::Validation(
            tr::track_detail_cues_error_too_many(MAX_HOT_CUES),
        ));
    }
    if inputs.iter().filter(|c| c.playback_start).count() > 1 {
        return Err(BackendError::Internal(
            "at most one playback-start cue is allowed".to_string(),
        ));
    }
    let max_pos = duration_ms
        .filter(|d| *d > 0)
        .map(|d| (d - 1) as u32)
        .unwrap_or(u32::MAX);

    let mut out = Vec::with_capacity(inputs.len());
    for input in inputs {
        let name = input
            .name
            .as_deref()
            .and_then(crate::utils::non_blank)
            .map(str::to_string);
        if input.playback_start {
            out.push(TrackCue {
                id: Uuid::now_v7().to_string(),
                position_ms: input.position_ms.min(max_pos),
                color_id: None,
                name: None,
                playback_start: true,
                memory: false,
            });
            continue;
        }
        // A blank colour is filled at the end, hot cue or memory cue alike.
        let color_id = match input.color_id {
            Some(id) if is_valid_color_id(id) => Some(id),
            Some(id) => {
                return Err(BackendError::Internal(format!("unknown cue colorId {id}")));
            }
            None => None,
        };
        out.push(TrackCue {
            id: Uuid::now_v7().to_string(),
            position_ms: input.position_ms.min(max_pos),
            color_id,
            name,
            playback_start: false,
            memory: input.memory,
        });
    }

    let earliest_hot = out
        .iter()
        .filter(|c| !c.playback_start && !c.memory)
        .map(|c| c.position_ms)
        .min();
    if let Some(index) = out.iter().position(|c| c.playback_start) {
        let mut start = out.remove(index);
        if let Some(earliest_hot) = earliest_hot {
            start.position_ms = start.position_ms.min(earliest_hot);
        }
        // Kept while any other cue remains: a hot cue, or a memory cue that
        // isn't on the start cue's own spot (that one is dropped below).
        let keep = earliest_hot.is_some()
            || out
                .iter()
                .any(|c| c.memory && c.position_ms != start.position_ms);
        if keep {
            out.insert(0, start);
        }
    }

    // One memory point per position: a memory cue never sits on a hot cue's
    // or the start cue's own, nor on another memory cue's.
    let mut taken: HashSet<u32> = out
        .iter()
        .filter(|c| !c.memory)
        .map(|c| c.position_ms)
        .collect();
    out.retain(|c| !c.memory || taken.insert(c.position_ms));
    fill_blank_cue_colours(&mut out);
    Ok(out)
}

/// A validated analysis edit: the key in canonical spelling and the cue list
/// normalised (see [`normalize_cues`]).
struct ValidAnalysisEdits {
    key: Option<String>,
    cues: Option<Vec<TrackCue>>,
}

/// Validate a first-beat / BPM / key / cue-list edit against the track's
/// duration, before anything is written. Shared by the local and USB saves.
fn validate_analysis_edits(
    first_beat_ms: Option<u32>,
    duration_ms: Option<u64>,
    bpm: Option<f64>,
    key: Option<&str>,
    cues: Option<&[TrackCueInput]>,
) -> BackendResult<ValidAnalysisEdits> {
    if let Some(first_beat_ms) = first_beat_ms
        && let Some(dur) = duration_ms.filter(|d| *d > 0)
        && u64::from(first_beat_ms) >= dur
    {
        return Err(BackendError::Internal(
            "firstBeatMs must be less than the track duration".to_string(),
        ));
    }
    if let Some(bpm) = bpm
        && !(bpm > 0.0 && bpm <= 999.0)
    {
        return Err(BackendError::Validation(
            tr::track_detail_cues_error_bpm_range(),
        ));
    }
    Ok(ValidAnalysisEdits {
        key: key.map(normalize_key_input).transpose()?,
        cues: cues
            .map(|inputs| normalize_cues(inputs, duration_ms))
            .transpose()?,
    })
}

/// The requested memory-cue positions the device's cue list came back without,
/// in position order. Only memory cues are checked: they are what a deck edit
/// adds, and the device's own list is what is compared. `requested` is already
/// normalised (clamped to the track end by [`normalize_cues`]); a position
/// requested twice needs a written cue of its own.
fn missing_memory_cues(requested: &[TrackCue], written: &[TrackCue]) -> Vec<u32> {
    let mut wanted: Vec<u32> = requested
        .iter()
        .filter(|c| c.memory)
        .map(|c| c.position_ms)
        .collect();
    for cue in written.iter().filter(|c| c.memory) {
        if let Some(at) = wanted.iter().position(|p| *p == cue.position_ms) {
            wanted.remove(at);
        }
    }
    wanted.sort_unstable();
    wanted
}

/// The status line for a save that came back without some of its memory cues,
/// else `None` (the save sent no cues, or the device has them all).
fn cue_warning(requested: Option<&[TrackCue]>, written: &[TrackCue]) -> Option<String> {
    let missing = missing_memory_cues(requested?, written);
    if missing.is_empty() {
        return None;
    }
    let positions = missing
        .iter()
        .map(|ms| crate::utils::elapsed_text(u64::from(*ms)))
        .collect::<Vec<_>>()
        .join(", ");
    Some(tr::ui_track_detail_usb_cue_verification_failed(missing.len(), &positions).render())
}

/// Apply a first-beat / cue-list / bpm / key edit to the local master in
/// `tx`: write `tracks.first_beat_ms` and/or `tracks.bpm` and/or
/// `tracks.tonality` and/or replace `track_cues`, and — when any of these
/// changed — bump `tracks.updated_at` and reset the export markers of every
/// app playlist containing the track (a stale on-USB bundle is refreshed only
/// by a re-export). Shared by the local save and the USB-native save.
fn apply_local_analysis_edits_tx(
    tx: &rusqlite::Transaction<'_>,
    track_id: &str,
    first_beat_ms: Option<u32>,
    cues: Option<&[TrackCue]>,
    bpm: Option<f64>,
    key: Option<&str>,
    now: &str,
) -> BackendResult<()> {
    // The edits are baked into the ANLZ below as one constant grid, so a
    // grid's tempo range stops applying.
    if let Some(first_beat_ms) = first_beat_ms {
        tx.execute(
            "UPDATE tracks SET first_beat_ms = ?1, first_beat_ms_source = 'user',
                              bpm_min = NULL, bpm_max = NULL
             WHERE id = ?2",
            params![i64::from(first_beat_ms), track_id],
        )?;
    }

    if let Some(bpm) = bpm {
        tx.execute(
            "UPDATE tracks SET bpm = ?1, bpm_analyzer = 'user', bpm_min = NULL, bpm_max = NULL
             WHERE id = ?2",
            params![bpm, track_id],
        )?;
    }

    if let Some(key) = key {
        tx.execute(
            "UPDATE tracks SET tonality = ?1, tonality_source = 'user' WHERE id = ?2",
            params![key, track_id],
        )?;
    }

    if let Some(cues) = cues {
        replace_track_cues(tx, track_id, cues, "user")?;
    }

    if first_beat_ms.is_some() || cues.is_some() || bpm.is_some() || key.is_some() {
        mark_track_edited_tx(tx, track_id, now)?;
    }
    Ok(())
}

/// Stamp an edited track and mark every playlist containing it as not yet
/// exported.
pub(super) fn mark_track_edited_tx(
    tx: &rusqlite::Transaction<'_>,
    track_id: &str,
    now: &str,
) -> BackendResult<()> {
    tx.execute(
        "UPDATE tracks SET updated_at = ?1 WHERE id = ?2",
        params![now, track_id],
    )?;
    tx.execute(
        "UPDATE playlists
            SET updated_at = ?1,
                last_exported_at = NULL,
                last_exported_usb_root = NULL,
                last_exported_track_count = NULL,
                last_exported_usb_name = NULL
          WHERE id IN (SELECT playlist_id FROM playlist_tracks WHERE track_id = ?2)",
        params![now, track_id],
    )?;
    Ok(())
}

/// What identifies a USB row's library track for
/// [`BackendService::resolve_local_track_id_for_usb`].
pub(super) struct UsbLocalTrackHint<'a> {
    pub usb_media_path_raw: &'a str,
    pub local_track_id: Option<&'a str>,
    pub title: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub album: Option<&'a str>,
    pub bpm: Option<f64>,
}

impl<'a> UsbLocalTrackHint<'a> {
    fn of_analysis_edits(req: &'a SaveUsbTrackAnalysisEditsRequest) -> Self {
        Self {
            usb_media_path_raw: &req.usb_media_path_raw,
            local_track_id: req.local_track_id.as_deref(),
            title: req.title.as_deref(),
            artist: req.artist.as_deref(),
            album: req.album.as_deref(),
            bpm: req.bpm,
        }
    }
}

impl BackendService {
    /// Import a USB track's ANLZ cue points / beat-grid anchor into an
    /// already-existing local `tracks` row, if not already imported. Called
    /// from the add-to-playlist path for candidates that resolved to a real
    /// row without going through `materialize_usb_add_candidate` (e.g. a
    /// page-materialized row, or a genuine local copy). Cheap when already
    /// imported: one `COUNT(1)` and no file read.
    pub(crate) fn ensure_usb_analysis_imported(
        &self,
        track_id: &str,
        anlz_abs_path: &Path,
        media_path: Option<&Path>,
    ) -> BackendResult<()> {
        if track_id.trim().is_empty() || anlz_abs_path.as_os_str().is_empty() {
            return Ok(());
        }
        let mut conn = self.db.connect()?;
        let tx = conn.transaction()?;
        import_anlz_cues_for_track(&tx, track_id, anlz_abs_path, media_path)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_track_detail(&self, req: GetTrackDetailRequest) -> BackendResult<TrackDetail> {
        let track_id = req.track_id.trim();
        if track_id.is_empty() {
            return Err(BackendError::Internal("trackId is required".to_string()));
        }
        let conn = self.db.connect()?;

        let mut track = conn
            .prepare(&format!("SELECT {TRACK_COLS} FROM tracks WHERE id = ?1"))?
            .query_row(params![track_id], |row| row_to_track(row, true))
            .optional()?
            .ok_or_else(|| BackendError::NotFound(tr::error_track_not_found(track_id)))?;
        apply_frontend_track_fields(&conn, std::slice::from_mut(&mut track))?;

        let first_beat_ms: Option<u32> = conn
            .query_row(
                "SELECT first_beat_ms FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get::<_, Option<i64>>(0),
            )?
            .map(|v| v.max(0) as u32);

        let detail_waveform = track
            .waveform_peaks_path
            .as_deref()
            .map(Path::new)
            .and_then(read_pwv5_from_anlz)
            .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes));

        let cues = cues_for_editor(load_track_cues(&conn, track_id)?);
        let metadata = super::track_metadata::library_metadata(&conn, track_id)?;

        Ok(TrackDetail {
            track,
            first_beat_ms,
            cues,
            detail_waveform,
            key_options: key_option_groups(key_notation_setting(&conn)?),
            max_hot_cues: MAX_HOT_CUES,
            genre: metadata.genre,
            rating: metadata.rating,
            color_id: metadata.color_id,
            release_date: metadata.release_date,
            genre_options: super::track_metadata::genre_options(&conn, Vec::new())?,
        })
    }

    pub fn save_track_analysis_edits(
        &self,
        req: SaveTrackAnalysisEditsRequest,
    ) -> BackendResult<SaveTrackAnalysisEditsData> {
        self.ensure_no_data_migration()?;
        let track_id = req.track_id.trim().to_string();
        if track_id.is_empty() {
            return Err(BackendError::Internal("trackId is required".to_string()));
        }

        let mut conn = self.db.connect()?;

        let duration_ms: Option<u64> = conn
            .query_row(
                "SELECT duration_ms FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?
            .ok_or_else(|| BackendError::NotFound(tr::error_track_not_found(&track_id)))?
            .map(|v| v.max(0) as u64);

        let edits = validate_analysis_edits(
            req.first_beat_ms,
            duration_ms,
            req.bpm,
            req.key.as_deref(),
            req.cues.as_deref(),
        )?;

        let tx = conn.transaction()?;
        apply_local_analysis_edits_tx(
            &tx,
            &track_id,
            req.first_beat_ms,
            edits.cues.as_deref(),
            req.bpm,
            edits.key.as_deref(),
            &now(),
        )?;
        tx.commit()?;

        // Bake the edits into the cached local ANLZ bundle so the local
        // `.DAT`/`.EXT` already carry them (export then only injects the
        // USB-relative PPTH).
        let anlz_regenerated = self.regenerate_cached_anlz_or_log(&track_id);

        let conn = self.db.connect()?;
        let cue_count = load_track_cues(&conn, &track_id)?.len();
        let track = super::library::track_rows(&conn, std::slice::from_ref(&track_id))?
            .pop()
            .ok_or_else(|| BackendError::NotFound(tr::error_track_not_found(&track_id)))?;
        let status_text = if anlz_regenerated {
            tr::track_detail_cues_saved(cue_count).render()
        } else {
            tr::track_detail_cues_saved_no_cache(cue_count).render()
        };
        Ok(SaveTrackAnalysisEditsData { track, status_text })
    }

    /// Read cue points + beat-grid anchor + colour waveform straight off an
    /// on-USB ANLZ bundle, for the cue editor opened from a USB playlist /
    /// history row. No local `tracks` row need exist.
    pub fn get_usb_track_detail(
        &self,
        req: GetUsbTrackDetailRequest,
    ) -> BackendResult<UsbTrackAnalysisDetail> {
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        let raw = req.usb_analysis_path_raw.trim();
        if raw.is_empty() {
            return Err(BackendError::Internal(
                "usbAnalysisPathRaw is required".to_string(),
            ));
        }
        let dat_abs = resolve_usb_side_path(&usb_root, raw)
            .ok_or_else(|| BackendError::NotFound(tr::error_usb_analysis_path_not_found(raw)))?;
        let dat_path = dat_abs.as_path();
        // The `.EXT` carries the cues and the colour waveform; a bundle
        // without one has its cues in the `.DAT` and no colour waveform.
        let ext_bytes = std::fs::read(dat_path.with_extension("EXT")).ok();
        let dat_bytes;
        let bytes: &[u8] = match ext_bytes.as_deref() {
            Some(ext) => ext,
            None => {
                dat_bytes = std::fs::read(dat_path)
                    .map_err(|_| BackendError::NotFound(tr::error_usb_analysis_unreadable(raw)))?;
                &dat_bytes
            }
        };
        if bytes.is_empty() {
            return Err(BackendError::NotFound(tr::error_usb_analysis_empty(raw)));
        }

        // Genre, rating and colour come from the PDB row; a track the PDB lacks still
        // opens (its save is blocked later), just without them.
        let media_path = req
            .usb_media_path_raw
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        let (metadata, usb_genres) = if media_path.is_empty() {
            Default::default()
        } else {
            super::track_metadata::usb_metadata(&usb_root, media_path).unwrap_or_else(|err| {
                logging::debug(
                    "cues",
                    format!(
                        "could not read genre/rating/colour/release date for {media_path}: {err}",
                        err = err.english()
                    ),
                );
                Default::default()
            })
        };
        if !media_path.is_empty()
            && let Err(err) = self.pull_opened_track_cues(&usb_root, media_path)
        {
            logging::debug(
                "cues",
                format!(
                    "player cues of {media_path} not copied: {err}",
                    err = err.english()
                ),
            );
        }
        let notation = self.key_notation()?;
        Ok(UsbTrackAnalysisDetail {
            first_beat_ms: read_first_beat_from_anlz(bytes),
            cues: cues_for_editor(collapse_anlz_cues(bytes)),
            detail_waveform: ext_bytes
                .as_deref()
                .and_then(pwv5_from_ext_bytes)
                .map(|b| base64::engine::general_purpose::STANDARD.encode(b)),
            key_options: key_option_groups(notation),
            max_hot_cues: MAX_HOT_CUES,
            genre: metadata.genre,
            rating: metadata.rating,
            color_id: metadata.color_id,
            release_date: metadata.release_date,
            genre_options: super::track_metadata::genre_options(&*self.db.connect()?, usb_genres)?,
        })
    }

    /// Save a cue / beat-grid edit made from a USB view: write the on-device
    /// ANLZ + eDB **in place** (so a CDJ sees it without a re-export) and also
    /// write the resolved local master (so the two never diverge and export
    /// never has to merge two edit sets). The USB must be connected — a
    /// not-connected / missing-bundle / not-in-eDB state blocks the save with
    /// an error rather than a silent local-only downgrade.
    ///
    /// Reports each write phase (`USB_SAVE_STEPS` total) so the UI shows progress instead of hanging
    /// while the stick is written. Holds `usb_write_lock` for the whole save:
    /// run as a background job, two saves could otherwise interleave their
    /// read-modify-write of the same staged `export.pdb` and lose an edit.
    pub fn save_usb_track_analysis_edits_with_progress<F>(
        &self,
        req: SaveUsbTrackAnalysisEditsRequest,
        mut on_progress: F,
    ) -> BackendResult<SaveUsbTrackAnalysisEditsData>
    where
        F: crate::progress::ProgressFn,
    {
        const USB_SAVE_STEPS: usize = 5;
        let _usb_write_guard = self.lock_usb_writes();
        on_progress(
            0,
            USB_SAVE_STEPS,
            &tr::track_detail_cues_progress_checking_track().render(),
        );

        // 1. USB connected? A failure here is the "block the save" contract.
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;

        let raw = req.usb_analysis_path_raw.trim();
        if raw.is_empty() {
            return Err(BackendError::Internal(
                "usbAnalysisPathRaw is required".to_string(),
            ));
        }
        // 2. Absolute ANLZ path, must exist.
        let dat_abs = resolve_usb_side_path(&usb_root, raw)
            .ok_or_else(|| BackendError::NotFound(tr::error_usb_analysis_path_not_found(raw)))?;
        let dat_path = dat_abs.as_path();
        if !dat_path.is_file() {
            return Err(BackendError::NotFound(tr::error_usb_analysis_missing(raw)));
        }

        // 3. Validate + normalise the incoming edits.
        let edits = validate_analysis_edits(
            req.first_beat_ms,
            req.duration_ms,
            req.bpm,
            req.key.as_deref(),
            req.cues.as_deref(),
        )?;

        // 4. Locate the track in each database the stick has *before*
        //    writing anything, so a track in neither blocks cleanly. A track
        //    in only one of the two is written there, and the gap reported.
        let databases = UsbDatabases::of(&usb_root)?;
        let pdb = read_usb_pdb(&databases)?;
        let mut session = self.usb_write_session(
            &_usb_write_guard,
            &usb_root,
            SessionBackup::None,
            &mut Vec::new(),
        );
        if databases.edb().is_some() && session.edb()?.is_none() {
            return Err(BackendError::NotFound(tr::error_usb_edb_unreadable()));
        }
        let location = databases
            .locate_track(
                pdb.as_ref().map(|(_, parsed)| parsed),
                session.edb()?.map(|conn| &*conn),
                &req.usb_media_path_raw,
            )?
            .require(|| track_not_in_usb_database(&req.usb_media_path_raw))?;
        let content_id = location.edb_content_id;

        // A BPM edit re-grids the ANLZ and sets eDB `bpmx100`; the PDB tempo
        // (what older CDJs read) must follow or the three disagree until the
        // next export. Build the patch before writing anything.
        let pdb_patch = match (&pdb, location.pdb_row) {
            (Some((bytes, parsed)), Some(row)) => build_pdb_tracks_patch(
                bytes.clone(),
                parsed,
                &[(row, req.bpm, edits.key.as_deref())],
            )?,
            _ => None,
        };
        let gaps = location.gaps();

        // The cue list is written onto the device only when this is a cue
        // edit (an empty list clears). A BPM/key/first-beat-only save leaves
        // the device's cue chunks and eDB `cue` rows exactly as they are:
        // reading them back through the app's cue model would change cues it
        // can't represent (e.g. rekordbox memory cues).
        let new_cues = edits.cues.as_deref();

        // 5. ANLZ write, in place on the device.
        on_progress(
            1,
            USB_SAVE_STEPS,
            &tr::track_detail_cues_progress_writing_analysis_files().render(),
        );
        let anlz_cues = new_cues.map(anlz_cues_from_track_cues);
        let bytes_before = read_bundle_cue_bytes(dat_path);
        let cues_before = collapse_anlz_cues(&bytes_before);
        // Loops and pads set on a player stay, as in an app export.
        let cue_change = match new_cues {
            Some(cues) => CueWrite::of_edited(&cues_before).change(&bytes_before, cues),
            None => CueChange::Keep,
        };
        let whole_list = matches!(cue_change, CueChange::Replace);
        session.writes_analysis_files();
        rewrite_anlz_bundle_files(
            dat_path,
            &AnlzAnalysisEdits {
                bpm: req.bpm,
                duration_ms: req.duration_ms,
                first_beat_ms: req.first_beat_ms,
                cues: anlz_cues.as_deref().filter(|_| whole_list),
            },
            &cue_change,
        )?;

        // The cue list as it landed on the device (see step 8).
        let written_cues = collapse_anlz_cues(&read_bundle_cue_bytes(dat_path));

        // 5b. PDB tempo/key, in place on the device.
        on_progress(
            2,
            USB_SAVE_STEPS,
            &tr::track_detail_progress_writing_pdb().render(),
        );
        if let Some(bytes) = pdb_patch {
            session.write_pdb(&bytes)?;
        }

        on_progress(
            3,
            USB_SAVE_STEPS,
            &tr::track_detail_cues_progress_updating_library_track().render(),
        );
        // 6. Local master write (mandatory when a match is found) — before the
        //    eDB commit so a local failure aborts before the device diverges.
        let local_track_id = match self
            .resolve_local_track_id_for_usb(&usb_root, &UsbLocalTrackHint::of_analysis_edits(&req))
        {
            Some(track_id) => {
                let mut conn = self.db.connect()?;
                // The stick's file is one of the track's transcodes: its
                // audio starts later, so the track's own times are earlier.
                let shift = resolve_usb_side_path(&usb_root, &req.usb_media_path_raw)
                    .map(|media| transcode_offset_for_usb_file(&conn, &track_id, &media))
                    .transpose()?
                    .flatten()
                    .unwrap_or(0);
                let first_beat_ms = req.first_beat_ms.map(|ms| ms.saturating_sub(shift));
                let local_cues = new_cues.map(|cues| {
                    cues.iter()
                        .map(|cue| TrackCue {
                            position_ms: cue.position_ms.saturating_sub(shift),
                            ..cue.clone()
                        })
                        .collect::<Vec<_>>()
                });
                let tx = conn.transaction()?;
                apply_local_analysis_edits_tx(
                    &tx,
                    &track_id,
                    first_beat_ms,
                    local_cues.as_deref(),
                    req.bpm,
                    edits.key.as_deref(),
                    &now(),
                )?;
                tx.commit()?;
                self.regenerate_cached_anlz_or_log(&track_id);
                Some(track_id)
            }
            None => {
                logging::debug(
                    "cues",
                    format!(
                        "USB cue edit for {} matched no local track; device written, local master not",
                        req.usb_media_path_raw
                    ),
                );
                None
            }
        };

        // 7. eDB write + write-back to the device.
        on_progress(
            4,
            USB_SAVE_STEPS,
            &tr::track_detail_progress_writing_edb().render(),
        );
        if let Some(content_id) = content_id
            && let Some(edb_conn) = session.edb()?
        {
            let tx = edb_conn.transaction()?;
            let content_columns = load_table_column_set(&tx, "content")?;
            if let Some(cues) = new_cues {
                write_edb_cues_for_content(&tx, content_id, cues, &content_columns)?;
                let update = super::cue_sync::CueUpdate::between(&cues_before, &written_cues);
                crate::edb::add_cue_updates(
                    &tx,
                    content_id,
                    update.before,
                    update.edits,
                    &content_columns,
                )?;
            }
            if let Some(bpm) = req.bpm {
                crate::edb::set_content_bpm(&tx, content_id, bpm, &content_columns)?;
            }
            if let Some(key) = edits.key.as_deref() {
                crate::edb::set_content_key(&tx, content_id, key, &content_columns)?;
            }
            tx.commit()?;
        }
        session.commit()?;
        report_usb_database_gaps(&req.usb_media_path_raw, &gaps);
        // Cues and grid live in the ANLZ bundle, so this runs even when the
        // PDB was left alone. The response has no warnings; the log has them.
        self.refresh_engine_library(&usb_root);

        on_progress(
            USB_SAVE_STEPS,
            USB_SAVE_STEPS,
            &tr::job_save_usb_track_analysis_edits_completed().render(),
        );
        // 8. The edited rows, read back for the response, and the cue list as
        // it landed on the device: a write can succeed and still lose a cue
        // (a page the device refuses, a point it rounds away), so the memory
        // cues the edit sent are checked against what the device holds and a
        // loss is reported instead of a save that claims success.
        let cue_count = written_cues.len();
        // The app's own edit, not a player's: the library has these cues, or
        // none of them without a library track.
        if new_cues.is_some() {
            self.remember_usb_cues(
                &*self.db.connect()?,
                &usb_root,
                &req.usb_media_path_raw,
                &written_cues,
                local_track_id.is_none().then_some(&[]),
            )?;
        }
        let cue_warning = cue_warning(edits.cues.as_deref(), &written_cues);
        let track = self
            .usb_track_rows(&usb_root, std::slice::from_ref(&req.usb_media_path_raw))?
            .pop()
            .flatten();
        let local_track = match &local_track_id {
            Some(id) => {
                super::library::track_rows(&*self.db.connect()?, std::slice::from_ref(id))?.pop()
            }
            None => None,
        };
        Ok(SaveUsbTrackAnalysisEditsData {
            track,
            local_track,
            cues: written_cues,
            cue_warning,
            status_text: tr::track_detail_cues_saved_usb(cue_count).render(),
        })
    }

    /// Resolve the local `tracks` id a USB row maps to, in priority order:
    /// frontend hint → content fingerprint → `track_usb_links` →
    /// `resolve_playback_source` (fingerprint/title). Only the USB→local
    /// direction is ever needed.
    pub(super) fn resolve_local_track_id_for_usb(
        &self,
        usb_root: &Path,
        req: &UsbLocalTrackHint<'_>,
    ) -> Option<String> {
        let conn = self.db.connect().ok()?;

        // 1. Frontend hint — accept only when the row still exists.
        if let Some(hint) = req.local_track_id.and_then(crate::utils::non_blank) {
            let existing: Option<String> = conn
                .query_row("SELECT id FROM tracks WHERE id = ?1", params![hint], |r| {
                    r.get(0)
                })
                .optional()
                .ok()?;
            if existing.is_some() {
                return existing;
            }
        }

        // 2. The local track with the USB row's content fingerprint (size,
        // title, artist), when exactly one has it.
        if let Some(track_id) = local_track_id_by_usb_fingerprint(&conn, usb_root, req) {
            return Some(track_id);
        }

        // 3. Authoritative link row for this device + media path.
        let media_raw = req.usb_media_path_raw.trim();
        if !media_raw.is_empty() {
            let device_id =
                crate::service::usb::identity::usb_device_id_for_root(&conn, usb_root).ok()?;
            if let Some(device_id) = device_id {
                let resolved = resolve_usb_side_path_text(usb_root, media_raw);
                let link: Option<String> = conn
                    .query_row(
                        "SELECT track_id FROM track_usb_links
                           WHERE usb_device_id = ?1 AND usb_file_path IN (?2, ?3) LIMIT 1",
                        params![device_id, media_raw, resolved],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()?;
                if link.is_some() {
                    return link;
                }
            }
        }

        // 4. Fingerprint / title fallback.
        let title = req.title.unwrap_or_default().trim().to_string();
        let artist = req.artist.unwrap_or_default().trim().to_string();
        if title.is_empty() && artist.is_empty() {
            return None;
        }
        let resolved = self
            .resolve_playback_source(ResolvePlaybackSourceRequest {
                title,
                artist,
                album: req.album.map(str::to_string),
                bpm: req.bpm,
                file_path: Some(req.usb_media_path_raw.to_string()),
                file_size_bytes: None,
                track_id: None,
            })
            .ok()?;
        resolved
            .matched_by
            .is_match()
            .then_some(resolved.track_id)
            .flatten()
    }

    /// [`Self::regenerate_cached_anlz_analysis_edits`], with a filesystem
    /// failure logged, not fatal: the edits are persisted and get re-applied
    /// at the next analysis/export. True when the bundle was rewritten.
    pub(crate) fn regenerate_cached_anlz_or_log(&self, track_id: &str) -> bool {
        self.regenerate_cached_anlz_analysis_edits(track_id)
            .unwrap_or_else(|err| {
                logging::debug(
                    "cues",
                    format!(
                        "could not rewrite cached ANLZ for {track_id}: {err}",
                        err = err.english()
                    ),
                );
                false
            })
    }

    /// Rewrite the cached local ANLZ bundle (`.DAT`/`.EXT`) for a track so it
    /// carries the current `track_cues` + stored first beat.
    ///
    /// Returns `false` when the track has no analysis cache yet (nothing to
    /// rewrite), or when its bundle lives outside the app's cache: a rekordbox
    /// import points into rekordbox's own library, which must never be
    /// modified. Export re-applies the edits from the database either way.
    fn regenerate_cached_anlz_analysis_edits(&self, track_id: &str) -> BackendResult<bool> {
        let conn = self.db.connect()?;
        let row = conn
            .query_row(
                "SELECT waveform_peaks_path, bpm, duration_ms, first_beat_ms
                   FROM tracks WHERE id = ?1",
                params![track_id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<f64>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                    ))
                },
            )
            .optional()?;

        let Some((Some(dat_path), bpm, duration_ms, first_beat_ms)) = row else {
            return Ok(false);
        };
        let waveform_dir = crate::db::waveform_cache_dir(&self.db.data_dir());
        let Some(dat_path) = local_cache_bundle_dat(&waveform_dir, Path::new(dat_path.trim()))
        else {
            return Ok(false);
        };
        let dat_path = dat_path.as_path();
        if !dat_path.is_file() {
            return Ok(false);
        }

        let cues = anlz_cues_for_track(&conn, track_id)?;
        let edits = AnlzAnalysisEdits {
            bpm,
            duration_ms: duration_ms.map(|v| v.max(0) as u64),
            first_beat_ms: first_beat_ms.map(|v| v.max(0) as u32),
            cues: Some(&cues),
        };

        rewrite_anlz_bundle_files(dat_path, &edits, &CueChange::Replace)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(pos: u32, color: Option<u8>) -> TrackCueInput {
        TrackCueInput {
            position_ms: pos,
            color_id: color,
            name: None,
            playback_start: false,
            memory: false,
        }
    }

    fn named_input(pos: u32, color: Option<u8>, name: Option<&str>) -> TrackCueInput {
        TrackCueInput {
            position_ms: pos,
            color_id: color,
            name: name.map(str::to_string),
            playback_start: false,
            memory: false,
        }
    }

    fn cue(id: &str, pos: u32, color: Option<u8>) -> TrackCue {
        TrackCue {
            id: id.to_string(),
            position_ms: pos,
            color_id: color,
            name: None,
            playback_start: false,
            memory: false,
        }
    }

    fn cue_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE tracks (
              id TEXT PRIMARY KEY,
              first_beat_ms INTEGER,
              first_beat_ms_source TEXT,
              bpm REAL,
              bpm_min REAL,
              bpm_max REAL,
              bpm_analyzer TEXT,
              tonality TEXT,
              tonality_source TEXT,
              cue_source TEXT,
              updated_at TEXT
            );
            CREATE TABLE track_cues (
              id TEXT PRIMARY KEY,
              track_id TEXT NOT NULL,
              position_ms INTEGER NOT NULL,
              color_id INTEGER,
              name TEXT,
              sort_order INTEGER NOT NULL DEFAULT 0,
              is_playback_start INTEGER NOT NULL DEFAULT 0,
              is_memory INTEGER NOT NULL DEFAULT 0,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );
            CREATE TABLE playlists (
              id TEXT PRIMARY KEY,
              updated_at TEXT NOT NULL,
              last_exported_at TEXT,
              last_exported_usb_root TEXT,
              last_exported_track_count INTEGER,
              last_exported_usb_name TEXT
            );
            CREATE TABLE playlist_tracks (
              playlist_id TEXT NOT NULL,
              track_id TEXT NOT NULL
            );
            "#,
        )
        .unwrap();
        conn
    }

    #[test]
    fn normalize_clamps_position_to_duration() {
        let out = normalize_cues(&[input(999_999, None)], Some(10_000)).expect("ok");
        assert_eq!(out[0].position_ms, 9_999);
        // Blank colour on a lone cue: the first palette entry, nothing taken.
        assert_eq!(out[0].color_id, Some(1));
    }

    #[test]
    fn normalize_rejects_more_than_8_cues() {
        let inputs: Vec<_> = (0..9).map(|i| input(i * 1000, None)).collect();
        let err = normalize_cues(&inputs, Some(300_000)).expect_err("9 cues");
        assert!(err.english().contains("at most 8"));
    }

    #[test]
    fn normalize_rejects_unknown_color() {
        let err = normalize_cues(&[input(0, Some(99))], None).expect_err("bad color");
        assert!(err.english().contains("colorId"));
    }

    #[test]
    fn normalize_key_input_accepts_canonical_values() {
        assert_eq!(normalize_key_input("Am").expect("valid key"), "Am");
        assert_eq!(normalize_key_input("  F#  ").expect("trims"), "F#");
    }

    #[test]
    fn normalize_key_input_rejects_non_canonical_values() {
        assert!(
            normalize_key_input("Eb").is_err(),
            "flat spelling not in KEY_OPTIONS"
        );
        assert!(normalize_key_input("").is_err(), "empty key");
        assert!(
            normalize_key_input("8B").is_err(),
            "camelot notation not in KEY_OPTIONS"
        );
    }

    #[test]
    fn blank_cue_colours_fill_with_one_no_other_cue_has() {
        let cue = |color_id, playback_start, memory| TrackCue {
            id: String::new(),
            position_ms: 0,
            color_id,
            name: None,
            playback_start,
            memory,
        };
        let out = cues_for_editor(vec![
            cue(None, true, false),
            cue(None, false, false),
            cue(Some(2), false, false),
            cue(None, false, true),
            cue(Some(3), false, true),
        ]);
        // The blank hot cue takes the first free colour, the blank memory cue
        // the one after it; the playback-start cue has none either way.
        assert_eq!(
            out.iter().map(|c| c.color_id).collect::<Vec<_>>(),
            [None, Some(1), Some(2), Some(4), Some(3)]
        );
    }

    #[test]
    fn blank_cue_colours_fall_back_to_the_default_once_every_colour_is_taken() {
        let mut cues: Vec<TrackCue> = (1..=8)
            .map(|id| TrackCue {
                id: String::new(),
                position_ms: u32::from(id),
                color_id: Some(id),
                name: None,
                playback_start: false,
                memory: false,
            })
            .collect();
        cues.push(TrackCue {
            id: String::new(),
            position_ms: 9,
            color_id: None,
            name: None,
            playback_start: false,
            memory: false,
        });
        fill_blank_cue_colours(&mut cues);
        assert_eq!(cues[8].color_id, Some(DEFAULT_HOTCUE_COLOR_ID));
    }

    #[test]
    fn key_option_groups_are_the_majors_then_the_minors_in_key_options_order() {
        let groups = key_option_groups(KeyNotation::Classic);
        assert_eq!(
            groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
            ["Major", "Minor"]
        );
        assert_eq!(groups[0].keys.len(), 12);
        let values: Vec<&str> = groups
            .iter()
            .flat_map(|g| g.keys.iter().map(|k| k.value.as_str()))
            .collect();
        assert_eq!(values, KEY_OPTIONS);
        assert!(
            groups
                .iter()
                .flat_map(|g| &g.keys)
                .all(|k| k.label == k.value)
        );
    }

    #[test]
    fn camelot_key_option_groups_keep_classic_values_in_wheel_order() {
        let groups = key_option_groups(KeyNotation::Camelot);
        let pairs = |idx: usize| -> Vec<(String, String)> {
            groups[idx]
                .keys
                .iter()
                .map(|k| (k.value.clone(), k.label.clone()))
                .collect()
        };
        let major = pairs(0);
        assert_eq!(major[0], ("B".to_string(), "1B".to_string()));
        assert_eq!(major[7], ("C".to_string(), "8B".to_string()));
        assert_eq!(major.len(), 12);
        let minor = pairs(1);
        assert_eq!(minor[0], ("G#m".to_string(), "1A".to_string()));
        assert_eq!(minor[7], ("Am".to_string(), "8A".to_string()));
        // Every value still passes the save-side validation.
        for key in groups.iter().flat_map(|g| &g.keys) {
            assert!(normalize_key_input(&key.value).is_ok(), "{}", key.value);
        }
    }

    #[test]
    fn normalize_trims_names_keeps_valid_color_and_treats_zero_duration_as_unbounded() {
        let out = normalize_cues(
            &[
                named_input(u32::MAX, Some(8), Some("  Drop  ")),
                named_input(1234, None, Some("   ")),
            ],
            Some(0),
        )
        .expect("ok");

        assert_eq!(out[0].position_ms, u32::MAX);
        assert_eq!(out[0].color_id, Some(8));
        assert_eq!(out[0].name.as_deref(), Some("Drop"));
        // 8 is taken by the first cue, so the blank one takes the next free.
        assert_eq!(out[1].color_id, Some(1));
        assert_eq!(out[1].name, None);
    }

    #[test]
    fn normalize_gives_each_cue_a_fresh_id() {
        let cues = normalize_cues(
            &[
                named_input(2000, Some(3), Some("Build")),
                named_input(4000, None, None),
            ],
            None,
        )
        .expect("ok");

        assert_eq!(cues.len(), 2);
        assert!(!cues[0].id.is_empty());
        assert_ne!(cues[0].id, cues[1].id);
        assert_eq!(cues[0].position_ms, 2000);
        assert_eq!(cues[0].color_id, Some(3));
        assert_eq!(cues[0].name.as_deref(), Some("Build"));
    }

    #[test]
    fn anlz_cues_expands_each_point_to_memory_plus_hot() {
        let cues = vec![
            cue("c1", 3000, Some(2)),
            cue("c2", 1000, Some(5)),
            cue("c3", 8000, None),
        ];
        let anlz = anlz_cues_from_track_cues(&cues);
        assert_eq!(anlz.len(), 6);
        // Ordered by position; slots assigned 1,2,3.
        let hots: Vec<_> = anlz.iter().filter(|c| c.hot_cue != 0).collect();
        let mems: Vec<_> = anlz.iter().filter(|c| c.hot_cue == 0).collect();
        assert_eq!(hots.len(), 3);
        assert_eq!(mems.len(), 3);
        assert_eq!(hots[0].position_ms, 1000);
        assert_eq!(hots[0].hot_cue, 1);
        assert_eq!(hots[1].position_ms, 3000);
        assert_eq!(hots[1].hot_cue, 2);
        assert_eq!(hots[1].color_id, 2);
        assert!(mems.iter().any(|c| c.position_ms == 8000));
    }

    fn start_input(pos: u32) -> TrackCueInput {
        TrackCueInput {
            position_ms: pos,
            color_id: Some(3),
            name: Some("Start".to_string()),
            playback_start: true,
            memory: false,
        }
    }

    fn start_cue(pos: u32) -> TrackCue {
        TrackCue {
            playback_start: true,
            memory: false,
            ..cue("start", pos, None)
        }
    }

    #[test]
    fn normalize_puts_playback_start_first_without_colour_and_outside_the_cap() {
        let mut inputs: Vec<_> = (1..=8).map(|i| input(i * 1000, None)).collect();
        inputs.push(start_input(500));
        let out = normalize_cues(&inputs, None).expect("8 hot + start is allowed");
        assert_eq!(out.len(), 9);
        assert!(out[0].playback_start);
        assert_eq!(out[0].position_ms, 500);
        assert_eq!(out[0].color_id, None);
        assert_eq!(out[0].name, None, "the start cue is never named");
        assert!(out[1..].iter().all(|c| !c.playback_start));
    }

    #[test]
    fn normalize_pulls_playback_start_back_to_the_earliest_hot_cue() {
        let out = normalize_cues(
            &[input(4000, None), start_input(9000), input(2000, None)],
            None,
        )
        .expect("ok");
        assert!(out[0].playback_start);
        assert_eq!(out[0].position_ms, 2000);
    }

    #[test]
    fn normalize_drops_playback_start_without_hot_cues() {
        let out = normalize_cues(&[start_input(1000)], None).expect("ok");
        assert!(out.is_empty());
    }

    #[test]
    fn normalize_keeps_playback_start_with_only_memory_cues() {
        // Before or after the memory cue alike: only hot cues pull it back.
        let out = normalize_cues(
            &[start_input(5_000), memory_input(2_000, None, Some("Intro"))],
            None,
        )
        .expect("ok");
        assert_eq!(
            out.iter()
                .map(|c| (c.position_ms, c.playback_start, c.memory))
                .collect::<Vec<_>>(),
            [(5_000, true, false), (2_000, false, true)]
        );
        // On the same spot as a memory cue (and nothing else), the start
        // cue is the redundant one: the memory cue stays, the start goes.
        let out = normalize_cues(&[start_input(1_000), memory_input(1_000, None, None)], None)
            .expect("ok");
        assert_eq!(
            out.iter()
                .map(|c| (c.position_ms, c.playback_start, c.memory))
                .collect::<Vec<_>>(),
            [(1_000, false, true)]
        );
    }

    #[test]
    fn normalize_rejects_two_playback_start_cues() {
        let err = normalize_cues(&[input(4000, None), start_input(0), start_input(10)], None)
            .expect_err("two start cues");
        assert!(err.english().contains("playback-start"));
    }

    #[test]
    fn anlz_cues_writes_playback_start_as_a_lone_memory_point() {
        let anlz = anlz_cues_from_track_cues(&[
            cue("c1", 3000, Some(2)),
            start_cue(1000),
            cue("c2", 5000, Some(5)),
        ]);
        assert_eq!(anlz.len(), 5);
        let at_start: Vec<_> = anlz.iter().filter(|c| c.position_ms == 1000).collect();
        assert_eq!(at_start.len(), 1);
        assert_eq!(at_start[0].hot_cue, 0);
        assert_eq!(at_start[0].color_id, 0);
        // Hot slots count hot cues only.
        let hots: Vec<_> = anlz.iter().filter(|c| c.hot_cue != 0).collect();
        assert_eq!(
            hots.iter()
                .map(|c| (c.position_ms, c.hot_cue))
                .collect::<Vec<_>>(),
            [(3000, 1), (5000, 2)]
        );
    }

    #[test]
    fn anlz_cues_skips_playback_start_on_a_hot_cue_or_without_hot_cues() {
        let on_hot = anlz_cues_from_track_cues(&[cue("c1", 3000, Some(2)), start_cue(3000)]);
        assert_eq!(
            on_hot.len(),
            2,
            "the hot cue's memory point already sits there"
        );
        assert!(anlz_cues_from_track_cues(&[start_cue(1000)]).is_empty());
    }

    // A CDJ-2000NXS2 writes a hot cue's colour only as RGB, each pad its own
    // fixed colour (pads A-H on a real stick). They come back as the nearest
    // palette colour, not as no colour (green); C (lime) and E both are green.
    #[test]
    fn cdj_hot_cue_rgb_maps_to_nearest_palette_colour() {
        let pads: [(u8, u8, u8); 8] = [
            (0xff, 0x00, 0x17),
            (0x00, 0xc4, 0xff),
            (0x33, 0xff, 0x00),
            (0x4d, 0x00, 0xff),
            (0x00, 0xff, 0x30),
            (0xff, 0x5e, 0x00),
            (0x00, 0x00, 0xff),
            (0xff, 0xe8, 0x00),
        ];
        let mut cues: Vec<AnlzCue> = (1u32..)
            .zip(pads)
            .map(|(hot_cue, color_rgb)| AnlzCue {
                position_ms: hot_cue * 1_000,
                hot_cue,
                color_rgb,
                ..AnlzCue::default()
            })
            .collect();
        // A cue with no colour at all stays uncoloured.
        cues.push(AnlzCue {
            position_ms: 20_000,
            ..AnlzCue::default()
        });
        let collapsed = collapse_anlz_cues(&ext_with_cues(&cues));
        assert_eq!(
            collapsed.iter().map(|c| c.color_id).collect::<Vec<_>>(),
            // red, aqua, green, purple, green, orange, blue, yellow, none
            [
                Some(2),
                Some(6),
                Some(5),
                Some(8),
                Some(5),
                Some(3),
                Some(7),
                Some(4),
                None
            ]
        );
    }

    #[test]
    fn start_cue_with_only_memory_cues_is_written_and_read_back() {
        let anlz =
            anlz_cues_from_track_cues(&[start_cue(500), memory_cue(2_000, None, Some("Intro"))]);
        assert_eq!(
            anlz.iter()
                .map(|c| (c.position_ms, c.hot_cue, c.comment.as_str()))
                .collect::<Vec<_>>(),
            [(500, 0, ""), (2_000, 0, "Intro")]
        );
        let collapsed = collapse_anlz_cues(&ext_with_cues(&anlz));
        assert_eq!(
            collapsed
                .iter()
                .map(|c| (c.position_ms, c.playback_start, c.memory))
                .collect::<Vec<_>>(),
            [(500, true, false), (2_000, false, true)]
        );
        // A lone unnamed memory point is a memory cue, not a start cue.
        let lone = collapse_anlz_cues(&ext_with_cues(&anlz[..1]));
        assert!(lone[0].memory && !lone[0].playback_start);
    }

    fn memory_input(pos: u32, color: Option<u8>, name: Option<&str>) -> TrackCueInput {
        TrackCueInput {
            memory: true,
            ..named_input(pos, color, name)
        }
    }

    fn memory_cue(pos: u32, color: Option<u8>, name: Option<&str>) -> TrackCue {
        TrackCue {
            name: name.map(str::to_string),
            memory: true,
            ..cue(&format!("m{pos}"), pos, color)
        }
    }

    #[test]
    fn missing_memory_cues_counts_only_memory_cues_at_the_written_positions() {
        let requested = [
            memory_cue(1_000, None, None),
            memory_cue(2_000, None, None),
            memory_cue(2_000, None, None),
            cue("h", 3_000, Some(2)), // a hot cue: not checked
        ];
        let written = [memory_cue(1_000, None, None), memory_cue(2_000, None, None)];
        // A cue requested twice needs a written cue of its own; the hot cue
        // is not checked at all.
        assert_eq!(missing_memory_cues(&requested, &written), vec![2_000]);
        assert!(missing_memory_cues(&requested, &requested).is_empty());
        assert!(missing_memory_cues(&[], &written).is_empty());
        // The warning names where, in the editor's own position format.
        let warning = cue_warning(Some(&requested), &written).expect("warning");
        assert!(warning.contains("0:02.000"), "{warning}");
        assert!(cue_warning(None, &written).is_none());
        assert!(cue_warning(Some(&requested), &requested).is_none());
    }

    /// ANLZ `.EXT` bytes carrying `cues`, as an export writes them.
    fn ext_with_cues(cues: &[AnlzCue]) -> Vec<u8> {
        let plain = crate::anlz::build_anlz_ext_file(
            &crate::anlz::WaveformData::from_peaks(vec![128; 400]),
            "/Contents/x.mp3",
            Some(120.0),
            120_000,
            None,
            &[],
        );
        apply_analysis_edits_to_anlz(
            &plain,
            &AnlzAnalysisEdits {
                bpm: Some(120.0),
                duration_ms: Some(120_000),
                first_beat_ms: None,
                cues: Some(cues),
            },
        )
    }

    #[test]
    fn normalize_caps_hot_cues_and_colours_blanks_around_taken_ones() {
        let mut inputs: Vec<TrackCueInput> = (0..8).map(|i| input(1_000 * (i + 1), None)).collect();
        inputs.extend((0..20).map(|i| memory_input(20_000 + i * 100, None, None)));
        inputs.push(memory_input(50_000, Some(3), Some(" Outro ")));
        let out = normalize_cues(&inputs, None).expect("8 hot + 21 memory is allowed");
        assert_eq!(out.iter().filter(|c| c.memory).count(), 21);
        // Eight hot cues fill the palette around the memory cue's 3; with
        // colour 3 taken the eighth has none left and repeats the default.
        assert_eq!(
            out.iter()
                .filter(|c| !c.memory)
                .map(|c| c.color_id)
                .collect::<Vec<_>>(),
            [1, 2, 4, 5, 6, 7, 8, 5].map(Some)
        );
        // The palette is exhausted by then, so every blank memory cue repeats
        // the default too — memory cues are uncapped and can outnumber it.
        assert!(
            out.iter()
                .filter(|c| c.memory)
                .take(20)
                .all(|c| c.color_id == Some(DEFAULT_HOTCUE_COLOR_ID))
        );
        let outro = out.last().unwrap();
        assert_eq!(
            (outro.color_id, outro.name.as_deref()),
            (Some(3), Some("Outro"))
        );

        inputs.push(input(90_000, None));
        assert!(
            normalize_cues(&inputs, None).is_err(),
            "a 9th hot cue is rejected"
        );
    }

    #[test]
    fn normalize_rejects_bad_memory_cues_and_drops_one_on_another_cue() {
        assert!(normalize_cues(&[memory_input(1_000, Some(200), None)], None).is_err());
        let both = TrackCueInput {
            playback_start: true,
            ..memory_input(1_000, None, None)
        };
        assert!(normalize_cues(&[both], None).is_err());

        let out = normalize_cues(
            &[
                memory_input(5_000, Some(2), Some("On the hot cue")),
                input(5_000, None),
                start_input(1_000),
                memory_input(1_000, None, None),
                memory_input(9_000, None, Some("First")),
                memory_input(9_000, None, Some("Second")),
            ],
            None,
        )
        .expect("valid");
        let kept: Vec<_> = out
            .iter()
            .map(|c| (c.position_ms, c.playback_start, c.memory, c.name.as_deref()))
            .collect();
        assert_eq!(
            kept,
            [
                (1_000, true, false, None),
                (5_000, false, false, None),
                (9_000, false, true, Some("First")),
            ]
        );
    }

    #[test]
    fn anlz_cues_write_memory_cues_as_lone_memory_points_outside_the_hot_slots() {
        let anlz = anlz_cues_from_track_cues(&[
            memory_cue(2_000, Some(3), Some("Intro")),
            cue("c1", 3_000, Some(2)),
            memory_cue(3_000, None, None), // on a hot cue: dropped
            memory_cue(4_000, None, None),
            cue("c2", 5_000, Some(5)),
        ]);
        let summary: Vec<_> = anlz
            .iter()
            .map(|c| (c.position_ms, c.hot_cue, c.color_id, c.comment.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                (2_000, 0, 3, "Intro"),
                (4_000, 0, 0, ""),
                (3_000, 0, 2, ""),
                (3_000, 1, 2, ""),
                (5_000, 0, 5, ""),
                (5_000, 2, 5, ""),
            ]
        );
    }

    #[test]
    fn collapse_keeps_memory_cues_with_name_and_colour_and_no_limit() {
        // 8 hot cues and 12 memory cues, the earliest of them named: no start
        // cue is made from it, nothing is capped, nothing is merged.
        let mut cues: Vec<TrackCue> = (0..8)
            .map(|i| cue(&format!("h{i}"), 10_000 + i * 1_000, Some(2)))
            .collect();
        cues.push(memory_cue(1_000, None, Some("Intro")));
        cues.extend((0..11).map(|i| {
            memory_cue(
                30_000 + i * 1_000,
                if i % 2 == 0 { Some(4) } else { None },
                None,
            )
        }));
        let collapsed = collapse_anlz_cues(&ext_with_cues(&anlz_cues_from_track_cues(&cues)));

        assert_eq!(collapsed.len(), 20);
        assert!(collapsed.iter().all(|c| !c.playback_start));
        assert_eq!(collapsed.iter().filter(|c| c.is_hot()).count(), 8);
        assert_eq!(
            (
                collapsed[0].position_ms,
                collapsed[0].memory,
                collapsed[0].name.as_deref()
            ),
            (1_000, true, Some("Intro"))
        );
        let memory: Vec<_> = collapsed
            .iter()
            .filter(|c| c.memory)
            .skip(1)
            .map(|c| c.color_id)
            .collect();
        assert_eq!(memory.len(), 11);
        assert!(memory.iter().step_by(2).all(|c| *c == Some(4)));
        assert!(memory.iter().skip(1).step_by(2).all(Option::is_none));
    }

    #[test]
    fn collapse_round_trips_the_playback_start_cue() {
        let plain = crate::anlz::build_anlz_ext_file(
            &crate::anlz::WaveformData::from_peaks(vec![128; 400]),
            "/Contents/x.mp3",
            Some(120.0),
            120_000,
            None,
            &[],
        );
        let anlz = anlz_cues_from_track_cues(&[
            cue("c1", 3000, Some(2)),
            TrackCue {
                name: Some("Go".to_string()),
                ..start_cue(750)
            },
            cue("c2", 5000, Some(5)),
        ]);
        let bytes = apply_analysis_edits_to_anlz(
            &plain,
            &AnlzAnalysisEdits {
                bpm: Some(120.0),
                duration_ms: Some(120_000),
                first_beat_ms: None,
                cues: Some(&anlz),
            },
        );

        let collapsed = collapse_anlz_cues(&bytes);
        assert_eq!(
            collapsed
                .iter()
                .map(|c| (c.position_ms, c.playback_start))
                .collect::<Vec<_>>(),
            [(750, true), (3000, false), (5000, false)]
        );
        assert_eq!(collapsed[0].name, None);
        assert_eq!(collapsed[0].color_id, None);
        assert_eq!(collapsed[1].color_id, Some(2));
    }

    #[test]
    fn load_track_cues_reads_the_playback_start_flag() {
        let conn = cue_conn();
        conn.execute(
            "INSERT INTO track_cues
               (id, track_id, position_ms, color_id, name, sort_order, is_playback_start,
                created_at, updated_at)
             VALUES
               ('start', 'track-1', 500, NULL, NULL, 0, 1, 'old', 'old'),
               ('hot', 'track-1', 1000, 5, NULL, 1, 0, 'old', 'old')",
            [],
        )
        .unwrap();
        let cues = load_track_cues(&conn, "track-1").expect("cues");
        assert!(cues[0].playback_start);
        assert!(!cues[1].playback_start);
    }

    #[test]
    fn load_track_cues_orders_by_sort_order_then_position_and_clamps_negative_positions() {
        let conn = cue_conn();
        conn.execute(
            "INSERT INTO track_cues
               (id, track_id, position_ms, color_id, name, sort_order, created_at, updated_at)
             VALUES
               ('late', 'track-1', 9000, NULL, NULL, 2, 'old', 'old'),
               ('neg', 'track-1', -50, 4, 'Start', 1, 'old', 'old'),
               ('early', 'track-1', 1000, 5, 'Intro', 1, 'old', 'old')",
            [],
        )
        .unwrap();

        let cues = load_track_cues(&conn, "track-1").expect("cues");
        assert_eq!(
            cues.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["neg", "early", "late"]
        );
        assert_eq!(cues[0].position_ms, 0);
        assert_eq!(cues[0].color_id, Some(4));
        assert_eq!(cues[0].name.as_deref(), Some("Start"));
    }

    #[test]
    fn load_track_cues_bulk_groups_cues_by_track_and_skips_tracks_without_cues() {
        let conn = cue_conn();
        conn.execute(
            "INSERT INTO track_cues
               (id, track_id, position_ms, color_id, name, sort_order, created_at, updated_at)
             VALUES
               ('a2', 'track-a', 2000, 2, NULL, 2, 'old', 'old'),
               ('a1', 'track-a', 1000, 1, NULL, 1, 'old', 'old'),
               ('b1', 'track-b', 3000, NULL, 'Break', 1, 'old', 'old')",
            [],
        )
        .unwrap();

        let out = load_track_cues_bulk(
            &conn,
            &[
                "track-a".to_string(),
                "track-b".to_string(),
                "track-c".to_string(),
            ],
        )
        .expect("bulk cues");

        assert_eq!(
            out.get("track-a")
                .unwrap()
                .iter()
                .map(|cue| cue.id.as_str())
                .collect::<Vec<_>>(),
            ["a1", "a2"]
        );
        assert_eq!(
            out.get("track-b").unwrap()[0].name.as_deref(),
            Some("Break")
        );
        assert!(!out.contains_key("track-c"));
    }

    #[test]
    fn saving_a_bpm_or_a_first_beat_clears_the_tempo_range() {
        let mut conn = cue_conn();
        for id in ["by-bpm", "by-beat", "by-key"] {
            conn.execute(
                "INSERT INTO tracks (id, bpm, bpm_min, bpm_max, updated_at)
                 VALUES (?1, 129.5, 128, 131, 'old')",
                [id],
            )
            .unwrap();
        }
        let range = |conn: &Connection, id: &str| {
            conn.query_row(
                "SELECT bpm_min, bpm_max FROM tracks WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, Option<f64>>(0)?, row.get::<_, Option<f64>>(1)?)),
            )
            .unwrap()
        };

        let tx = conn.transaction().unwrap();
        apply_local_analysis_edits_tx(&tx, "by-bpm", None, None, Some(130.0), None, "new").unwrap();
        tx.commit().unwrap();
        // A key edit alone leaves the grid, and its range, alone.
        let tx = conn.transaction().unwrap();
        apply_local_analysis_edits_tx(&tx, "by-key", None, None, None, Some("Am"), "new").unwrap();
        tx.commit().unwrap();
        let tx = conn.transaction().unwrap();
        apply_local_analysis_edits_tx(&tx, "by-beat", Some(500), None, None, None, "new").unwrap();
        tx.commit().unwrap();

        assert_eq!(range(&conn, "by-bpm"), (None, None));
        assert_eq!(range(&conn, "by-beat"), (None, None));
        assert_eq!(range(&conn, "by-key"), (Some(128.0), Some(131.0)));
    }

    #[test]
    fn apply_local_analysis_edits_replaces_cues_and_invalidates_playlist_export_markers() {
        let mut conn = cue_conn();
        conn.execute(
            "INSERT INTO tracks (id, first_beat_ms, first_beat_ms_source, updated_at)
             VALUES ('track-1', NULL, NULL, 'old')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlists
               (id, updated_at, last_exported_at, last_exported_usb_root, last_exported_track_count,
                last_exported_usb_name)
             VALUES ('playlist-1', 'old', 'exported', '/usb', 3, 'Club Stick')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlist_tracks (playlist_id, track_id) VALUES ('playlist-1', 'track-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO track_cues
               (id, track_id, position_ms, color_id, name, sort_order, created_at, updated_at)
             VALUES ('old-cue', 'track-1', 10, 1, 'Old', 0, 'old', 'old')",
            [],
        )
        .unwrap();

        let normalized = normalize_cues(
            &[
                named_input(3000, Some(2), Some("Two")),
                named_input(1000, Some(1), Some("One")),
            ],
            Some(10_000),
        )
        .expect("normalized");
        let tx = conn.transaction().unwrap();
        apply_local_analysis_edits_tx(
            &tx,
            "track-1",
            Some(500),
            Some(&normalized),
            Some(128.3),
            Some("F#m"),
            "new",
        )
        .expect("apply edits");
        tx.commit().unwrap();

        let first_beat: (i64, String, String) = conn
            .query_row(
                "SELECT first_beat_ms, first_beat_ms_source, updated_at FROM tracks WHERE id = 'track-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(first_beat, (500, "user".to_string(), "new".to_string()));

        let bpm: (f64, String) = conn
            .query_row(
                "SELECT bpm, bpm_analyzer FROM tracks WHERE id = 'track-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(bpm, (128.3, "user".to_string()));

        let key: (String, String) = conn
            .query_row(
                "SELECT tonality, tonality_source FROM tracks WHERE id = 'track-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(key, ("F#m".to_string(), "user".to_string()));

        let cue_source: String = conn
            .query_row(
                "SELECT cue_source FROM tracks WHERE id = 'track-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            cue_source, "user",
            "an import asks before replacing edited cues"
        );

        let cues = load_track_cues(&conn, "track-1").expect("cues");
        assert_eq!(
            cues.iter()
                .map(|cue| cue.name.as_deref())
                .collect::<Vec<_>>(),
            [Some("Two"), Some("One")]
        );
        let playlist: (
            String,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<String>,
        ) = conn
            .query_row(
                "SELECT updated_at, last_exported_at, last_exported_usb_root, last_exported_track_count,
                        last_exported_usb_name
                   FROM playlists WHERE id = 'playlist-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        assert_eq!(playlist, ("new".to_string(), None, None, None, None));
    }

    #[test]
    fn apply_local_analysis_edits_with_no_changes_leaves_timestamps_untouched() {
        let mut conn = cue_conn();
        conn.execute(
            "INSERT INTO tracks (id, first_beat_ms, first_beat_ms_source, updated_at)
             VALUES ('track-1', NULL, NULL, 'old')",
            [],
        )
        .unwrap();

        let tx = conn.transaction().unwrap();
        apply_local_analysis_edits_tx(&tx, "track-1", None, None, None, None, "new").expect("noop");
        tx.commit().unwrap();

        let updated_at: String = conn
            .query_row(
                "SELECT updated_at FROM tracks WHERE id = 'track-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(updated_at, "old");
    }
}
