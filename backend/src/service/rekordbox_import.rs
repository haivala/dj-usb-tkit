//! Rekordbox desktop library import: tracks and playlists from `master.db`.
//!
//! Tracks are upserted into the local `tracks` table flagged
//! `rekordbox_db_source`, pointing at the desktop library's own ANLZ files for
//! waveforms. A playlist or history session imports as a new local playlist,
//! importing its tracks the same way.

use super::cues::{DEFAULT_HOTCUE_COLOR_ID, MAX_HOT_CUES, is_valid_color_id};
use super::dropbox_paths::{dropbox_roots, resolve_in_dropbox};
use super::external_import::{
    ExternalSource, SourceArtwork, SourceExtras, SourceTrack, external_db_path,
};
use super::wine_paths::{translate_wine_path, wine_prefix_of};
use super::{
    BackendService, annotate_imported_playlists, rekordbox_db_analysis_file_candidates,
    resolve_rekordbox_db_resource_path,
};
use crate::anlz::{bpm_range_from_anlz, read_first_beat_from_anlz};
use crate::edb::table_exists;
use crate::error::{BackendError, BackendResult};
use crate::i18n::{Text, tr};
use crate::logging::{self, Level};
use crate::models::{
    ApplyExternalTrackDataData, ApplyExternalTrackDataRequest, DetectExternalDbData,
    ExternalLibrary, ExternalPlaylistKind, ExternalPlaylistSummary, ImportExternalPlaylistData,
    ImportExternalPlaylistRequest, ListExternalPlaylistsData, ListExternalPlaylistsRequest,
    PlaylistListRow, PlaylistTreeKind, ScanLibraryData, ScanRekordboxDbRequest, TrackCue,
    WarningEntry,
};
use crate::service::usb::vendor_compat::{
    LEGACY_REKORDBOX_DB_ENV_KEY, REKORDBOX_DB_ENV_KEY, desktop_master_db_rel_path,
};
use crate::utils::non_blank;
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

// `djmdPlaylist.Attribute` / `djmdHistory.Attribute`: a list of tracks (as
// opposed to a folder, 1, or a smart playlist, 4, whose tracks rekordbox
// computes and never stores).
const RB_ATTRIBUTE_LIST: i64 = 0;
/// `playlists.import_source` prefix of playlists imported from rekordbox.
const REKORDBOX_LIBRARY: &str = "rekordbox";
// `ParentID` of a top-level playlist / history folder.
const RB_ROOT_PARENT: &str = "root";

/// Resolve the `master.db` to use (explicit path, else auto-detect) and open
/// it read-only with the desktop library key.
pub(crate) fn open_rekordbox_db(path: Option<&str>) -> BackendResult<(PathBuf, Connection)> {
    let master_path =
        external_db_path(path, external_rekordbox_db_candidates).map_err(|missing| {
            BackendError::Validation(match missing {
                Some(path) => tr::library_error_rekordbox_not_found_at(path.display()),
                None => tr::library_error_rekordbox_not_found(),
            })
        })?;

    // Open read-only with SQLCipher key
    let conn = Connection::open_with_flags(&master_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| BackendError::Validation(tr::library_error_rekordbox_open(e)))?;
    crate::edb::unlock_master_db(&conn)
        .map_err(|e| BackendError::Validation(tr::library_error_rekordbox_key(e)))?;

    // Verify we can read the schema
    if !table_exists(&conn, "djmdContent") {
        return Err(BackendError::Validation(
            tr::library_error_rekordbox_tables(),
        ));
    }
    Ok((master_path, conn))
}

struct RbTrack {
    content_id: String,
    file_path: PathBuf,
    title: String,
    artist: String,
    album: String,
    bpm: Option<f64>,
    tonality: Option<String>,
    duration_ms: Option<i64>,
    anlz_path: Option<String>,
    image_path: Option<String>,
    genre: Option<String>,
}

fn load_rekordbox_db_tracks(conn: &Connection, master_path: &Path) -> BackendResult<Vec<RbTrack>> {
    // Query all non-deleted tracks with available metadata.
    // FolderPath is the full file path (despite the name).
    // BPM is stored as centiBPM integer (12600 = 126.00 BPM).
    // Key is a FK into djmdKey; ScaleName holds the human-readable name.
    // AnalysisDataPath and ImagePath are desktop library virtual paths on Windows
    // (/PIONEER/...) and resolve under the share directory.
    // Genre is a FK into djmdGenre; read it only where the schema has both.
    // Under Wine, FolderPath is a Windows path into the prefix's drives.
    // With Cloud Library Sync, FolderPath can be relative to the Dropbox
    // folder (`/Music/Track.mp3`): rekordbox puts this computer's Dropbox
    // folder in front, and so does the import when the path isn't a file.
    let wine_prefix = wine_prefix_of(master_path);
    let dropbox_roots = dropbox_roots();
    let has_genre = table_exists(conn, "djmdGenre")
        && crate::edb::load_table_columns(conn, "djmdContent")?
            .iter()
            .any(|c| c == "GenreID");
    let (genre_col, genre_join) = if has_genre {
        ("g.Name", "LEFT JOIN djmdGenre g ON g.ID = c.GenreID")
    } else {
        ("NULL", "")
    };
    let mut stmt = conn
        .prepare(&format!(
            r#"
        SELECT
          c.FolderPath,
          c.Title,
          COALESCE(ar.Name, c.SrcArtistName, '') AS Artist,
          COALESCE(al.Name, '')                   AS Album,
          c.BPM,
          k.ScaleName,
          c.Length,
          c.AnalysisDataPath,
          c.ImagePath,
          CAST(c.ID AS TEXT),
          {genre_col}
        FROM djmdContent c
        LEFT JOIN djmdArtist  ar ON ar.ID = c.ArtistID
        LEFT JOIN djmdAlbum   al ON al.ID = c.AlbumID
        LEFT JOIN djmdKey     k  ON k.ID  = c.KeyID
        {genre_join}
        WHERE IFNULL(c.rb_local_deleted, 0) = 0
          AND c.FolderPath IS NOT NULL
        "#,
        ))
        .map_err(|e| BackendError::Validation(tr::library_error_rekordbox_query(e)))?;

    let tracks = stmt
        .query_map([], |row| {
            Ok(RbTrack {
                file_path: PathBuf::from(row.get::<_, String>(0)?),
                title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                artist: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                album: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                // 0 = not analyzed in rekordbox: unknown, not 0 BPM.
                bpm: row
                    .get::<_, Option<i64>>(4)?
                    .filter(|b| *b > 0)
                    .map(|b| b as f64 / 100.0),
                tonality: row.get::<_, Option<String>>(5)?,
                duration_ms: row.get::<_, Option<i64>>(6)?.map(|s| s * 1000),
                anlz_path: row.get::<_, Option<String>>(7)?,
                image_path: row.get::<_, Option<String>>(8)?,
                content_id: row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                genre: row
                    .get::<_, Option<String>>(10)?
                    .as_deref()
                    .and_then(non_blank)
                    .map(str::to_string),
            })
        })
        .map_err(|e| BackendError::Validation(tr::library_error_rekordbox_row(e)))?
        .filter_map(|r| r.ok())
        .filter(|t| !t.file_path.to_string_lossy().trim().is_empty())
        .map(|mut t| {
            if let Some(path) = wine_prefix.and_then(|p| translate_wine_path(p, &t.file_path)) {
                t.file_path = path;
            } else if let Some(path) = resolve_in_dropbox(&t.file_path, &dropbox_roots) {
                t.file_path = path;
            }
            t
        })
        .collect();
    Ok(tracks)
}

/// One row of `djmdPlaylist` / `djmdHistory`.
struct RbListNode {
    id: String,
    name: String,
    seq: i64,
    attribute: i64,
    parent_id: String,
    date_created: String,
}

/// Where each kind of list lives in `master.db`.
struct RbListTables {
    lists: &'static str,
    entries: &'static str,
    entry_list_col: &'static str,
    date_created: &'static str,
}

const RB_PLAYLIST_TABLES: RbListTables = RbListTables {
    lists: "djmdPlaylist",
    entries: "djmdSongPlaylist",
    entry_list_col: "PlaylistID",
    date_created: "NULL",
};
const RB_HISTORY_TABLES: RbListTables = RbListTables {
    lists: "djmdHistory",
    entries: "djmdSongHistory",
    entry_list_col: "HistoryID",
    date_created: "DateCreated",
};

fn rb_tables(kind: ExternalPlaylistKind) -> BackendResult<&'static RbListTables> {
    match kind {
        ExternalPlaylistKind::Playlist => Ok(&RB_PLAYLIST_TABLES),
        ExternalPlaylistKind::History => Ok(&RB_HISTORY_TABLES),
        ExternalPlaylistKind::Crate => Err(BackendError::Internal(
            "rekordbox has no crates".to_string(),
        )),
    }
}

fn load_rb_list_nodes(
    conn: &Connection,
    tables: &RbListTables,
) -> BackendResult<HashMap<String, RbListNode>> {
    if !table_exists(conn, tables.lists) {
        return Ok(HashMap::new());
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT CAST(ID AS TEXT), Name, IFNULL(Seq, 0), IFNULL(Attribute, 0),
                IFNULL(CAST(ParentID AS TEXT), ''), IFNULL({date}, '')
         FROM {lists} WHERE IFNULL(rb_local_deleted, 0) = 0",
        date = tables.date_created,
        lists = tables.lists,
    ))?;
    let rows = stmt.query_map([], |row| {
        Ok(RbListNode {
            id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
            name: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            seq: row.get(2)?,
            attribute: row.get(3)?,
            parent_id: row.get(4)?,
            date_created: row.get(5)?,
        })
    })?;
    Ok(rows
        .filter_map(|r| r.ok())
        .map(|node| (node.id.clone(), node))
        .collect())
}

/// Folder names from the top down to `node` (inclusive), plus each level's
/// `Seq` for sorting in rekordbox's tree order. Stops at a missing parent or a
/// cycle.
fn rb_node_path<'a>(
    nodes: &'a HashMap<String, RbListNode>,
    node: &'a RbListNode,
) -> Vec<&'a RbListNode> {
    let mut path = vec![node];
    let mut seen: HashSet<&str> = HashSet::from([node.id.as_str()]);
    let mut current = node;
    while current.parent_id != RB_ROOT_PARENT {
        let Some(parent) = nodes.get(&current.parent_id) else {
            break;
        };
        if !seen.insert(parent.id.as_str()) {
            break;
        }
        path.push(parent);
        current = parent;
    }
    path.reverse();
    path
}

/// Non-deleted entry counts and total durations (ms) per list id, counting
/// only entries whose track is still in the library.
fn rb_entry_counts(
    conn: &Connection,
    tables: &RbListTables,
) -> BackendResult<HashMap<String, (usize, u64)>> {
    if !table_exists(conn, tables.entries) {
        return Ok(HashMap::new());
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT CAST(e.{list_col} AS TEXT), COUNT(*),
                COALESCE(SUM(CASE WHEN c.Length > 0 THEN c.Length ELSE 0 END), 0)
         FROM {entries} e JOIN djmdContent c ON c.ID = e.ContentID
         WHERE IFNULL(e.rb_local_deleted, 0) = 0 AND IFNULL(c.rb_local_deleted, 0) = 0
         GROUP BY e.{list_col}",
        list_col = tables.entry_list_col,
        entries = tables.entries,
    ))?;
    let rows = stmt.query_map([], |row| {
        let seconds = row.get::<_, i64>(2)?.max(0) as u64;
        Ok((
            row.get::<_, Option<String>>(0)?.unwrap_or_default(),
            (
                row.get::<_, i64>(1)?.max(0) as usize,
                seconds.saturating_mul(1000),
            ),
        ))
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// The import dialog's tree of rekordbox playlists `lists` (each its path
/// from the top, in tree order): each folder above a listed playlist, then
/// what it holds. A folder's box ticks its playlists at any depth.
fn rb_playlist_tree(lists: &[(Vec<&RbListNode>, usize, u64)]) -> Vec<PlaylistListRow> {
    let mut rows: Vec<PlaylistListRow> = Vec::new();
    // The folders the last playlist was in, outermost first: each one's id
    // and its row.
    let mut open: Vec<(&str, usize)> = Vec::new();
    for (path, _, _) in lists {
        let (node, folders) = path.split_last().expect("path holds the node itself");
        let kept = open
            .iter()
            .zip(folders)
            .take_while(|((id, _), folder)| *id == folder.id)
            .count();
        open.truncate(kept);
        for (depth, folder) in folders.iter().enumerate().skip(kept) {
            rows.push(PlaylistListRow {
                kind: PlaylistTreeKind::Folder,
                id: folder.id.clone(),
                depth,
                name: folder.name.trim().to_string(),
                playlist_ids: Vec::new(),
            });
            open.push((&folder.id, rows.len() - 1));
        }
        for (_, row) in &open {
            rows[*row].playlist_ids.push(node.id.clone());
        }
        rows.push(PlaylistListRow {
            kind: PlaylistTreeKind::Playlist,
            id: node.id.clone(),
            depth: folders.len(),
            name: String::new(),
            playlist_ids: Vec::new(),
        });
    }
    rows
}

/// The rekordbox playlists (tree order) and history sessions (newest first)
/// that have tracks, with the playlists' tree (`rb_playlist_tree`). Folders
/// and smart playlists aren't items -- rekordbox stores no track list for
/// either.
pub(crate) fn list_rekordbox_playlists_from(
    conn: &Connection,
) -> BackendResult<(Vec<ExternalPlaylistSummary>, Vec<PlaylistListRow>)> {
    let mut items = Vec::new();
    let mut tree = Vec::new();
    for (kind, tables) in [
        (ExternalPlaylistKind::Playlist, &RB_PLAYLIST_TABLES),
        (ExternalPlaylistKind::History, &RB_HISTORY_TABLES),
    ] {
        let nodes = load_rb_list_nodes(conn, tables)?;
        let counts = rb_entry_counts(conn, tables)?;
        let mut lists: Vec<(Vec<&RbListNode>, usize, u64)> = nodes
            .values()
            .filter(|node| node.attribute == RB_ATTRIBUTE_LIST)
            .filter_map(|node| {
                let (count, duration_ms) = counts.get(&node.id).copied().filter(|(n, _)| *n > 0)?;
                Some((rb_node_path(&nodes, node), count, duration_ms))
            })
            .collect();
        if kind == ExternalPlaylistKind::History {
            lists.sort_by(|(a, _, _), (b, _, _)| {
                let (a, b) = (a.last().unwrap(), b.last().unwrap());
                b.date_created
                    .cmp(&a.date_created)
                    .then_with(|| b.id.cmp(&a.id))
            });
        } else {
            lists.sort_by(|(a, _, _), (b, _, _)| {
                let key = |path: &Vec<&RbListNode>| {
                    path.iter()
                        .map(|n| (n.seq, n.id.clone()))
                        .collect::<Vec<_>>()
                };
                key(a).cmp(&key(b))
            });
            tree = rb_playlist_tree(&lists);
        }
        // A playlist's folders are rows of the tree; history folders are just
        // year / month numbers, and the session name already carries the date.
        items.extend(lists.into_iter().map(|(path, count, duration_ms)| {
            let node = path.last().expect("path holds the node itself");
            ExternalPlaylistSummary {
                existing_playlist: None,
                note_text: String::new(),
                id: node.id.clone(),
                name: node.name.trim().to_string(),
                kind,
                track_count: count,
                duration_ms,
            }
        }));
    }
    Ok((items, tree))
}

/// One rekordbox playlist or history session by id: its name, track count
/// and total duration (0 when it has no tracks). `None` when no such list
/// exists.
pub(crate) fn rekordbox_playlist_count_by_id(
    conn: &Connection,
    kind: ExternalPlaylistKind,
    id: &str,
) -> BackendResult<Option<(String, usize, u64)>> {
    let tables = match kind {
        ExternalPlaylistKind::Playlist => &RB_PLAYLIST_TABLES,
        ExternalPlaylistKind::History => &RB_HISTORY_TABLES,
        ExternalPlaylistKind::Crate => return Ok(None),
    };
    let nodes = load_rb_list_nodes(conn, tables)?;
    let Some(node) = nodes
        .get(id)
        .filter(|node| node.attribute == RB_ATTRIBUTE_LIST)
    else {
        return Ok(None);
    };
    let counts = rb_entry_counts(conn, tables)?;
    let (count, duration_ms) = counts.get(id).copied().unwrap_or((0, 0));
    Ok(Some((node.name.trim().to_string(), count, duration_ms)))
}

/// A playlist's / history session's name, its folders (outermost first; a
/// history's year / month folders are left out, as the dialog leaves them),
/// and its content ids in play order.
fn load_rb_list_entries(
    conn: &Connection,
    kind: ExternalPlaylistKind,
    id: &str,
) -> BackendResult<(String, Vec<String>, Vec<String>)> {
    let tables = rb_tables(kind)?;
    let nodes = load_rb_list_nodes(conn, tables)?;
    let node = nodes
        .get(id)
        .filter(|n| n.attribute == RB_ATTRIBUTE_LIST)
        .ok_or_else(|| {
            BackendError::NotFound(tr::library_error_rekordbox_playlist_not_found(id))
        })?;
    let mut stmt = conn.prepare(&format!(
        "SELECT CAST(ContentID AS TEXT) FROM {entries}
         WHERE CAST({list_col} AS TEXT) = ?1 AND IFNULL(rb_local_deleted, 0) = 0
         ORDER BY TrackNo, ID",
        entries = tables.entries,
        list_col = tables.entry_list_col,
    ))?;
    let ids = stmt
        .query_map(params![id], |row| row.get::<_, Option<String>>(0))?
        .filter_map(|r| r.ok().flatten())
        .collect();
    let folders = match kind {
        ExternalPlaylistKind::History => Vec::new(),
        _ => {
            let path = rb_node_path(&nodes, node);
            path[..path.len() - 1]
                .iter()
                .map(|folder| folder.name.trim().to_string())
                .collect()
        }
    };
    Ok((node.name.clone(), folders, ids))
}

/// One row of `djmdCue`.
#[derive(Debug, Clone)]
pub(crate) struct RbCue {
    pub kind: i64,
    pub in_msec: i64,
    pub color_table_index: Option<i64>,
    pub comment: Option<String>,
}

// `djmdCue.Kind`: 0 is a memory cue; hot-cue pads A-H are 1, 2, 3, 5, 6, 7,
// 8, 9 (rekordbox skips 4).
const RB_CUE_KIND_MEMORY: i64 = 0;

fn rb_is_hot_cue(kind: i64) -> bool {
    matches!(kind, 1..=3 | 5..=9)
}

/// Convert a track's rekordbox cues into this app's cue list, in position
/// order with the playback-start cue first:
///
/// - Every hot cue (and hot loop, at its start) becomes a hot cue, up to
///   [`MAX_HOT_CUES`].
/// - The earliest memory cue becomes the playback-start cue -- where a CDJ's
///   auto-cue loads the track -- when it lies before the first hot cue (with
///   no hot cues, when another memory cue follows) and has no name or colour
///   (the start cue carries neither).
/// - Every other memory cue becomes a memory cue with its name and colour;
///   one at a hot cue's position is dropped (that hot cue keeps its memory
///   point on export).
pub(crate) fn rekordbox_cues_to_track_cues(cues: &[RbCue]) -> Vec<TrackCue> {
    let to_cue = |c: &RbCue| {
        let memory = c.kind == RB_CUE_KIND_MEMORY;
        // The app writes its palette id as the USB `cue.colorTableIndex`;
        // read it back the same way. An unset (or outside the palette) hot
        // cue gets the default colour; a memory cue stays uncoloured.
        let color_id = c
            .color_table_index
            .and_then(|i| u8::try_from(i).ok())
            .filter(|i| is_valid_color_id(*i))
            .or((!memory).then_some(DEFAULT_HOTCUE_COLOR_ID));
        TrackCue {
            id: Uuid::now_v7().to_string(),
            position_ms: u32::try_from(c.in_msec).unwrap_or(u32::MAX),
            color_id,
            name: c.comment.as_deref().and_then(non_blank).map(str::to_string),
            playback_start: false,
            memory,
        }
    };
    let sorted = |memory: bool| {
        let mut out: Vec<TrackCue> = cues
            .iter()
            .filter(|c| c.in_msec >= 0)
            .filter(|c| {
                if memory {
                    c.kind == RB_CUE_KIND_MEMORY
                } else {
                    rb_is_hot_cue(c.kind)
                }
            })
            .map(to_cue)
            .collect();
        out.sort_by_key(|c| c.position_ms);
        out.dedup_by_key(|c| c.position_ms);
        out
    };

    let mut hot = sorted(false);
    hot.truncate(MAX_HOT_CUES as usize);
    let mut memory = sorted(true);

    // The start cue needs another cue after it: a hot cue, or with none,
    // another memory cue (the same rule `split_cues` applies on export).
    let first_hot = hot.first().map(|c| c.position_ms);
    let has_start = memory.first().is_some_and(|first| {
        first_hot.map_or(memory.len() > 1, |hot| first.position_ms < hot)
            && first.name.is_none()
            && first.color_id.is_none()
    });
    let start = has_start.then(|| memory.remove(0));

    let hot_positions: HashSet<u32> = hot.iter().map(|c| c.position_ms).collect();
    memory.retain(|c| !hot_positions.contains(&c.position_ms));
    let mut points = hot;
    points.extend(memory);
    points.sort_by_key(|c| c.position_ms);

    let mut out = Vec::with_capacity(points.len() + 1);
    if let Some(start) = start {
        out.push(TrackCue {
            playback_start: true,
            memory: false,
            ..start
        });
    }
    out.extend(points);
    out
}

fn load_rb_cues(conn: &Connection, content_id: &str) -> BackendResult<Vec<RbCue>> {
    let mut stmt = conn.prepare_cached(
        "SELECT IFNULL(Kind, 0), IFNULL(InMsec, -1), ColorTableIndex, Comment FROM djmdCue
         WHERE CAST(ContentID AS TEXT) = ?1 AND IFNULL(rb_local_deleted, 0) = 0",
    )?;
    let rows = stmt.query_map(params![content_id], |row| {
        Ok(RbCue {
            kind: row.get(0)?,
            in_msec: row.get(1)?,
            color_table_index: row.get(2)?,
            comment: row.get(3)?,
        })
    })?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

/// rekordbox's `master.db` as an [`ExternalSource`]: tracks point at the
/// desktop library's own ANLZ files for waveforms and its grid's first beat.
struct RekordboxSource<'a> {
    master: &'a Connection,
    master_path: PathBuf,
    has_cue_table: bool,
    anlz_null: usize,
    anlz_miss: usize,
    anlz_ok: usize,
    artwork_null: usize,
    sample_anlz: Option<String>,
    sample_img: Option<String>,
}

impl<'a> RekordboxSource<'a> {
    fn new(master: &'a Connection, master_path: PathBuf) -> Self {
        Self {
            master,
            master_path,
            has_cue_table: table_exists(master, "djmdCue"),
            anlz_null: 0,
            anlz_miss: 0,
            anlz_ok: 0,
            artwork_null: 0,
            sample_anlz: None,
            sample_img: None,
        }
    }

    /// The track's cues in `djmdCue`.
    fn load_cues(&self, t: &RbTrack) -> BackendResult<Vec<TrackCue>> {
        if !self.has_cue_table || t.content_id.is_empty() {
            return Ok(Vec::new());
        }
        Ok(rekordbox_cues_to_track_cues(&load_rb_cues(
            self.master,
            &t.content_id,
        )?))
    }

    /// Waveform: store the original ANLZ path in place - no copy, no conversion.
    /// PWV4 bytes are extracted later when the track is loaded for display.
    fn resolve_anlz(&mut self, t: &RbTrack, warnings: &mut Vec<WarningEntry>) -> Option<PathBuf> {
        let Some(anlz_rel) = t.anlz_path.as_deref().and_then(non_blank) else {
            self.anlz_null += 1;
            return None;
        };
        if self.sample_anlz.is_none() {
            self.sample_anlz = Some(anlz_rel.to_string());
        }
        let resolved = rekordbox_db_analysis_file_candidates(&self.master_path, anlz_rel)
            .into_iter()
            .find(|p| p.is_file());
        if let Some(anlz_abs) = resolved {
            self.anlz_ok += 1;
            Some(anlz_abs)
        } else {
            self.anlz_miss += 1;
            warnings.push(Self::log(
                Level::Warn,
                "anlz-not-found",
                &tr::scan_warning_analysis_not_found(anlz_rel),
            ));
            None
        }
    }

    /// Artwork from djmdContent.ImagePath.
    fn artwork(&mut self, t: &RbTrack, warnings: &mut Vec<WarningEntry>) -> SourceArtwork {
        let Some(img_rel) = t.image_path.as_deref().and_then(non_blank) else {
            self.artwork_null += 1;
            return SourceArtwork::None;
        };
        if self.sample_img.is_none() {
            self.sample_img = Some(img_rel.to_string());
        }
        match resolve_rekordbox_db_resource_path(&self.master_path, img_rel, |p| p.is_file()) {
            Some(src) => SourceArtwork::File(src),
            None => {
                warnings.push(Self::log(
                    Level::Warn,
                    "artwork-not-found",
                    &tr::scan_warning_artwork_not_found(img_rel),
                ));
                SourceArtwork::Missing
            }
        }
    }
}

impl ExternalSource for RekordboxSource<'_> {
    type Track = RbTrack;
    type Id = String;
    const LIBRARY: &'static str = REKORDBOX_LIBRARY;
    const NAME: &'static str = "rekordbox";
    const KIND: ExternalLibrary = ExternalLibrary::Rekordbox;
    const SOURCE_FLAG: &'static str = "rekordbox_db_source";
    const LOG_SOURCE: &'static str = "scan-rekordbox-db";
    const CODE_PREFIX: &'static str = "scan.rekordbox-db";

    fn id(t: &RbTrack) -> String {
        t.content_id.clone()
    }

    fn track(t: &RbTrack) -> SourceTrack<'_> {
        SourceTrack {
            file_path: &t.file_path,
            title: &t.title,
            artist: &t.artist,
            album: &t.album,
            genre: t.genre.as_deref(),
            bpm: t.bpm,
            key: t.tonality.as_deref(),
            duration_ms: t.duration_ms,
        }
    }

    fn extras(
        &mut self,
        t: &RbTrack,
        warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<SourceExtras> {
        let anlz_abs = self.resolve_anlz(t, warnings);
        // rekordbox's tracks aren't analyzed locally, so its own beat grid is
        // the only source of the cue editor's grid anchor -- and of the tempo
        // range of a grid that changes tempo within the track.
        let (first_beat_ms, bpm_range) = anlz_abs
            .as_deref()
            .and_then(read_rekordbox_grid)
            .unwrap_or((None, None));
        let first_beat_ms = first_beat_ms.map(i64::from);
        let waveform_path = anlz_abs
            .as_deref()
            .and_then(Path::to_str)
            .map(str::to_string);
        let artwork = self.artwork(t, warnings);
        Ok(SourceExtras {
            first_beat_ms,
            bpm_min: bpm_range.map(|(min, _)| min),
            bpm_max: bpm_range.map(|(_, max)| max),
            waveform_path,
            sample_rate: None,
            artwork,
            cues: self.load_cues(t)?,
        })
    }

    fn cues_imported_note(count: usize) -> Text {
        tr::scan_note_cues_imported(count)
    }

    fn artwork_missing_note(count: usize) -> Text {
        tr::scan_warning_artwork_missing(count)
    }

    fn done_status(indexed: usize, updated: usize, not_found: usize) -> Text {
        match not_found {
            0 => tr::library_import_done_rekordbox(indexed, updated),
            count => tr::library_import_done_rekordbox_not_found(indexed, updated, count),
        }
    }

    fn summary(&self, artwork_ok: usize, warnings: &mut Vec<WarningEntry>) {
        if self.anlz_miss > 0 {
            warnings.push(Self::log(
                Level::Warn,
                "anlz-miss-summary",
                &tr::scan_warning_analysis_missing(self.anlz_miss),
            ));
        }
        // What the importer resolved: for a bug report, not the user.
        logging::debug(
            Self::LOG_SOURCE,
            format!(
                "AnalysisDataPath sample: {:?}, ImagePath sample: {:?}; ANLZ paths: {} resolved, \
                 {} tracks without one; artwork: {} copied, {} tracks without one",
                self.sample_anlz,
                self.sample_img,
                self.anlz_ok,
                self.anlz_null,
                artwork_ok,
                self.artwork_null
            ),
        );
    }
}

impl BackendService {
    pub fn detect_external_rekordbox_db(&self) -> BackendResult<DetectExternalDbData> {
        self.detect_external_db(
            external_rekordbox_db_candidates,
            RekordboxSource::SOURCE_FLAG,
        )
    }

    pub fn scan_rekordbox_db(&self, req: ScanRekordboxDbRequest) -> BackendResult<ScanLibraryData> {
        let (master_path, conn) = open_rekordbox_db(req.path.as_deref())?;
        let tracks = load_rekordbox_db_tracks(&conn, &master_path)?;
        self.import_external_library(
            RekordboxSource::new(&conn, master_path),
            &tracks,
            req.path.as_deref(),
        )
    }

    pub fn list_rekordbox_playlists(
        &self,
        req: ListExternalPlaylistsRequest,
    ) -> BackendResult<ListExternalPlaylistsData> {
        let (_, conn) = open_rekordbox_db(req.path.as_deref())?;
        let (mut items, tree) = list_rekordbox_playlists_from(&conn)?;
        let local = self.db.connect()?;
        annotate_imported_playlists(&local, REKORDBOX_LIBRARY, &mut items)?;
        Ok(ListExternalPlaylistsData { items, tree })
    }

    /// Import one rekordbox playlist or history session as a new local
    /// playlist (see [`BackendService::import_external_playlist`]).
    pub fn import_rekordbox_playlist(
        &self,
        req: ImportExternalPlaylistRequest,
    ) -> BackendResult<ImportExternalPlaylistData> {
        let (master_path, conn) = open_rekordbox_db(req.path.as_deref())?;
        let (name, folders, entry_ids) = load_rb_list_entries(&conn, req.kind, req.id.trim())?;
        let tracks = load_rekordbox_db_tracks(&conn, &master_path)?;
        self.import_external_playlist(
            RekordboxSource::new(&conn, master_path),
            &req,
            &name,
            &folders,
            &entry_ids,
            tracks,
        )
    }

    /// The conflict dialog's "Use rekordbox's".
    pub(crate) fn apply_rekordbox_track_data(
        &self,
        req: &ApplyExternalTrackDataRequest,
    ) -> BackendResult<ApplyExternalTrackDataData> {
        let (master_path, conn) = open_rekordbox_db(req.path.as_deref())?;
        let tracks = load_rekordbox_db_tracks(&conn, &master_path)?;
        self.reimport_external_tracks(RekordboxSource::new(&conn, master_path), &tracks, req)
    }
}

/// A `djmdContent` row as the export reads it (see
/// `export_library::RekordboxLibrary`): what the stick gets for the track,
/// straight from rekordbox, never from the app's library.
pub(crate) struct RbExportTrack {
    pub content_id: String,
    pub file_path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub duration_ms: Option<u64>,
    pub file_size_bytes: Option<i64>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub comment: Option<String>,
    pub subtitle: Option<String>,
    pub isrc: Option<String>,
    pub release_year: Option<u32>,
    pub release_date: Option<String>,
    pub color_id: Option<u32>,
    pub dj_play_count: Option<u32>,
    pub anlz_path: Option<String>,
    pub image_path: Option<String>,
}

/// Every track of `master.db` the export can read, by `djmdContent.ID`.
/// Older libraries lack some columns; they read as NULL.
pub(crate) fn load_rekordbox_export_tracks(
    conn: &Connection,
    master_path: &Path,
) -> BackendResult<HashMap<String, RbExportTrack>> {
    use crate::edb::{column_or_null, load_table_columns};
    let wine_prefix = wine_prefix_of(master_path);
    let dropbox_roots = dropbox_roots();
    let cols = load_table_columns(conn, "djmdContent")?;
    let col = |name: &str| column_or_null(&cols, "c", name);
    let (genre_col, genre_join) =
        if table_exists(conn, "djmdGenre") && cols.iter().any(|c| c == "GenreID") {
            ("g.Name", "LEFT JOIN djmdGenre g ON g.ID = c.GenreID")
        } else {
            ("NULL", "")
        };
    let sql = format!(
        r#"
        SELECT CAST(c.ID AS TEXT), c.FolderPath, c.Title,
               COALESCE(ar.Name, c.SrcArtistName, ''), al.Name, {genre_col},
               c.BPM, k.ScaleName, c.Length, {file_size}, {track_no}, {disc_no},
               {sample_rate}, {bit_depth}, {bit_rate}, {comment}, {subtitle}, {isrc},
               {release_year}, {release_date}, {color}, {play_count},
               c.AnalysisDataPath, c.ImagePath
        FROM djmdContent c
        LEFT JOIN djmdArtist ar ON ar.ID = c.ArtistID
        LEFT JOIN djmdAlbum  al ON al.ID = c.AlbumID
        LEFT JOIN djmdKey    k  ON k.ID  = c.KeyID
        {genre_join}
        WHERE IFNULL(c.rb_local_deleted, 0) = 0 AND c.FolderPath IS NOT NULL
        "#,
        file_size = col("FileSize"),
        track_no = col("TrackNo"),
        disc_no = col("DiscNo"),
        sample_rate = col("SampleRate"),
        bit_depth = col("BitDepth"),
        bit_rate = col("BitRate"),
        comment = col("Commnt"),
        subtitle = col("Subtitle"),
        isrc = col("ISRC"),
        release_year = col("ReleaseYear"),
        release_date = col("ReleaseDate"),
        color = col("ColorID"),
        play_count = col("DJPlayCount"),
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| BackendError::Validation(tr::library_error_rekordbox_query(e)))?;
    let text = |value: Option<String>| value.as_deref().and_then(non_blank).map(str::to_string);
    let positive = |value: Option<i64>| value.filter(|v| *v > 0);
    let rows = stmt
        .query_map([], |row| {
            Ok(RbExportTrack {
                content_id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                file_path: PathBuf::from(row.get::<_, String>(1)?),
                title: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                artist: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                album: text(row.get(4)?),
                genre: text(row.get(5)?),
                // centiBPM; 0 = not analyzed in rekordbox.
                bpm: positive(row.get(6)?).map(|b| b as f64 / 100.0),
                key: text(row.get(7)?),
                duration_ms: positive(row.get(8)?).map(|s| s as u64 * 1000),
                file_size_bytes: positive(row.get(9)?),
                track_number: positive(row.get(10)?).and_then(|v| u32::try_from(v).ok()),
                disc_number: positive(row.get(11)?).and_then(|v| u32::try_from(v).ok()),
                sample_rate_hz: positive(row.get(12)?).and_then(|v| u32::try_from(v).ok()),
                bit_depth: positive(row.get(13)?).and_then(|v| u8::try_from(v).ok()),
                bitrate_kbps: positive(row.get(14)?).and_then(|v| u32::try_from(v).ok()),
                comment: text(row.get(15)?),
                subtitle: text(row.get(16)?),
                isrc: text(row.get(17)?),
                release_year: positive(row.get(18)?).and_then(|v| u32::try_from(v).ok()),
                release_date: text(row.get(19)?),
                color_id: positive(row.get(20)?).and_then(|v| u32::try_from(v).ok()),
                dj_play_count: positive(row.get(21)?).and_then(|v| u32::try_from(v).ok()),
                anlz_path: text(row.get(22)?),
                image_path: text(row.get(23)?),
            })
        })
        .map_err(|e| BackendError::Validation(tr::library_error_rekordbox_row(e)))?;
    let mut tracks = HashMap::new();
    for track in rows.filter_map(|r| r.ok()) {
        if track.file_path.to_string_lossy().trim().is_empty() || track.content_id.is_empty() {
            continue;
        }
        let mut track = track;
        if let Some(path) = wine_prefix.and_then(|p| translate_wine_path(p, &track.file_path)) {
            track.file_path = path;
        } else if let Some(path) = resolve_in_dropbox(&track.file_path, &dropbox_roots) {
            track.file_path = path;
        }
        tracks.insert(track.content_id.clone(), track);
    }
    Ok(tracks)
}

/// One rekordbox list as the Export playlists page shows it: its kind and
/// id, name, folders (outermost first; none for a history session) and
/// content ids in play order.
pub(crate) struct RbExportList {
    pub kind: ExternalPlaylistKind,
    pub id: String,
    pub name: String,
    pub folders: Vec<String>,
    pub content_ids: Vec<String>,
}

/// Every rekordbox playlist (tree order) and history session (newest
/// first) with tracks, and the playlists' tree (`rb_playlist_tree`, ids as
/// rekordbox has them).
pub(crate) fn list_rekordbox_export_lists(
    conn: &Connection,
) -> BackendResult<(Vec<RbExportList>, Vec<PlaylistListRow>)> {
    let (items, tree) = list_rekordbox_playlists_from(conn)?;
    let mut lists = Vec::with_capacity(items.len());
    for item in items {
        let (name, folders, content_ids) = load_rb_list_entries(conn, item.kind, &item.id)?;
        lists.push(RbExportList {
            kind: item.kind,
            id: item.id,
            name: name.trim().to_string(),
            folders,
            content_ids,
        });
    }
    Ok((lists, tree))
}

/// One rekordbox list by kind and id (see [`list_rekordbox_export_lists`]).
pub(crate) fn load_rekordbox_export_list(
    conn: &Connection,
    kind: ExternalPlaylistKind,
    id: &str,
) -> BackendResult<RbExportList> {
    let (name, folders, content_ids) = load_rb_list_entries(conn, kind, id)?;
    Ok(RbExportList {
        kind,
        id: id.to_string(),
        name: name.trim().to_string(),
        folders,
        content_ids,
    })
}

/// rekordbox's own database id (`djmdProperty.DBID`), which its USB export
/// writes as each track's `masterDbId`; `None` when the library has none.
pub(crate) fn rekordbox_db_id(conn: &Connection) -> Option<i64> {
    if !table_exists(conn, "djmdProperty") {
        return None;
    }
    conn.query_row("SELECT DBID FROM djmdProperty LIMIT 1", [], |row| {
        row.get::<_, Option<String>>(0)
    })
    .ok()
    .flatten()
    .and_then(|id| id.trim().parse::<i64>().ok())
    .filter(|id| *id > 0)
}

/// A rekordbox track's analysis file (the `.EXT` first, as the import
/// stores it), its first beat, and its artwork file, as they are in
/// rekordbox's `share` folder; and its cues from `djmdCue`.
pub(crate) struct RbExportExtras {
    pub analysis_path: Option<PathBuf>,
    pub first_beat_ms: Option<u32>,
    pub artwork_path: Option<PathBuf>,
    pub cues: Vec<TrackCue>,
}

pub(crate) fn rekordbox_export_extras(
    conn: &Connection,
    master_path: &Path,
    track: &RbExportTrack,
) -> BackendResult<RbExportExtras> {
    let analysis_path = track.anlz_path.as_deref().and_then(|rel| {
        rekordbox_db_analysis_file_candidates(master_path, rel)
            .into_iter()
            .find(|p| p.is_file())
    });
    let first_beat_ms = analysis_path
        .as_deref()
        .and_then(read_rekordbox_grid)
        .and_then(|(first_beat, _)| first_beat);
    let artwork_path = track
        .image_path
        .as_deref()
        .and_then(|rel| resolve_rekordbox_db_resource_path(master_path, rel, |p| p.is_file()));
    let cues = if table_exists(conn, "djmdCue") {
        rekordbox_cues_to_track_cues(&load_rb_cues(conn, &track.content_id)?)
    } else {
        Vec::new()
    };
    Ok(RbExportExtras {
        analysis_path,
        first_beat_ms,
        artwork_path,
        cues,
    })
}

/// A grid read: the first beat, and the tempo range of a grid that changes
/// tempo within the track.
type RekordboxGrid = (Option<u32>, Option<(f64, f64)>);

/// First beat and, for a grid that changes tempo within the track, its
/// lowest and highest tempo, for a resolved ANLZ path. The grid (`PQTZ`) lives
/// in the `.DAT` file, while the stored path usually points at the `.EXT`
/// (preferred for its colour waveform), so read the `.DAT` first.
fn read_rekordbox_grid(path: &Path) -> Option<RekordboxGrid> {
    [path.with_extension("DAT"), path.to_path_buf()]
        .iter()
        .find_map(|p| {
            let data = std::fs::read(p).ok()?;
            let first_beat = read_first_beat_from_anlz(&data)?;
            Some((Some(first_beat), bpm_range_from_anlz(&data)))
        })
}

pub(crate) fn external_rekordbox_db_candidates() -> Vec<PathBuf> {
    // The env overrides first.
    let mut candidates: Vec<PathBuf> = [REKORDBOX_DB_ENV_KEY, LEGACY_REKORDBOX_DB_ENV_KEY]
        .into_iter()
        .filter_map(crate::utils::env_path)
        .collect();

    // HOME-based paths (macOS)
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        // macOS: desktop library uses "Pioneer DJ" (with space) as the application directory
        candidates.push(
            home.join("Library/Application Support")
                .join("Pioneer DJ/rekordbox/master.db"),
        );
        // macOS fallback: older installs may use "Pioneer"
        candidates.push(
            home.join("Library/Application Support")
                .join(desktop_master_db_rel_path()),
        );
        // macOS: current rekordbox installs store the db directly under Library,
        // without "Application Support"
        candidates.push(home.join("Library").join(desktop_master_db_rel_path()));
    }

    // Windows APPDATA
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push(PathBuf::from(appdata).join(desktop_master_db_rel_path()));
    }

    // Windows USERPROFILE fallback
    if let Ok(userprofile) = std::env::var("USERPROFILE") {
        candidates.push(
            PathBuf::from(userprofile)
                .join("AppData/Roaming")
                .join(desktop_master_db_rel_path()),
        );
    }

    // rekordbox installed under Wine
    #[cfg(target_os = "linux")]
    candidates.extend(crate::service::wine_paths::wine_rekordbox_db_candidates());

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    fn rb_node(id: &str, name: &str) -> RbListNode {
        RbListNode {
            id: id.into(),
            name: name.into(),
            seq: 0,
            attribute: 0,
            parent_id: String::new(),
            date_created: String::new(),
        }
    }

    #[test]
    fn the_playlist_tree_opens_each_folder_once_and_ticks_its_playlists_at_any_depth() {
        let (sets, club, warmup, solo) = (
            rb_node("f1", " Sets "),
            rb_node("f2", "Club"),
            rb_node("f3", "Warmup"),
            rb_node("p0", "Solo"),
        );
        let (a, b, c, d) = (
            rb_node("p1", "A"),
            rb_node("p2", "B"),
            rb_node("p3", "C"),
            rb_node("p4", "D"),
        );
        let lists = vec![
            (vec![&sets, &club, &a], 1, 0),
            (vec![&sets, &club, &b], 1, 0),
            (vec![&sets, &c], 1, 0),
            (vec![&warmup, &d], 1, 0),
            (vec![&solo], 1, 0),
        ];
        let rows: Vec<_> = rb_playlist_tree(&lists)
            .into_iter()
            .map(|row| (row.kind, row.id, row.depth, row.name, row.playlist_ids))
            .collect();
        let folder = |id: &str, depth, name: &str, ids: &[&str]| {
            (
                PlaylistTreeKind::Folder,
                id.to_string(),
                depth,
                name.to_string(),
                ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            )
        };
        let playlist = |id: &str, depth| {
            (
                PlaylistTreeKind::Playlist,
                id.to_string(),
                depth,
                String::new(),
                Vec::new(),
            )
        };
        assert_eq!(
            rows,
            vec![
                folder("f1", 0, "Sets", &["p1", "p2", "p3"]),
                folder("f2", 1, "Club", &["p1", "p2"]),
                playlist("p1", 2),
                playlist("p2", 2),
                playlist("p3", 1),
                folder("f3", 0, "Warmup", &["p4"]),
                playlist("p4", 1),
                playlist("p0", 0),
            ]
        );
    }

    fn rb_cue(kind: i64, in_msec: i64) -> RbCue {
        RbCue {
            kind,
            in_msec,
            color_table_index: None,
            comment: None,
        }
    }

    /// A `.DAT`/`.EXT` pair at `dir`, its grid's tempo changing halfway.
    fn write_variable_grid_bundle(dir: &Path) -> (PathBuf, PathBuf) {
        use crate::anlz::{WaveformData, anlz_chunks, build_anlz_dat_file, build_anlz_ext_file};
        let waveform = WaveformData::from_peaks(vec![128; 400]);
        let dat = build_anlz_dat_file(&waveform, "", Some(128.0), 200_000, Some(125), &[]);
        let ext = build_anlz_ext_file(&waveform, "", Some(128.0), 200_000, Some(125), &[]);
        // Raise the tempo of the grid's second half to 130.00 BPM.
        let mut dat = dat;
        let range = anlz_chunks(&dat)
            .find(|chunk| &chunk.tag == b"PQTZ")
            .expect("PQTZ")
            .range;
        let body = range.start
            + u32::from_be_bytes(dat[range.start + 4..range.start + 8].try_into().unwrap())
                as usize;
        for beat in (range.end - body) / 8 / 2..(range.end - body) / 8 {
            dat[body + beat * 8 + 2..body + beat * 8 + 4].copy_from_slice(&13_000u16.to_be_bytes());
        }
        let ext_path = dir.join("track.ANLZ.EXT");
        std::fs::write(ext_path.with_extension("DAT"), &dat).unwrap();
        std::fs::write(&ext_path, &ext).unwrap();
        (ext_path.with_extension("DAT"), ext_path)
    }

    #[test]
    fn a_resolved_anlz_path_gives_its_first_beat_and_a_changing_tempo_range() {
        let dir = tempfile::tempdir().unwrap();
        let (_dat, ext) = write_variable_grid_bundle(dir.path());
        // The stored path points at the `.EXT`, the grid is in the `.DAT`.
        assert_eq!(
            read_rekordbox_grid(&ext),
            Some((Some(125), Some((128.0, 130.0))))
        );
    }

    #[test]
    fn a_path_without_an_anlz_has_no_grid() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("track.ANLZ.EXT");
        assert_eq!(read_rekordbox_grid(&missing), None);
    }

    #[test]
    fn rekordbox_hot_cue_kinds_skip_four() {
        let hot: Vec<i64> = (0..=10).filter(|k| rb_is_hot_cue(*k)).collect();
        assert_eq!(hot, vec![1, 2, 3, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn rekordbox_cues_map_hot_cues_and_leading_memory_cue() {
        // A layout seen in a real rekordbox library: one memory cue, then pads A-H.
        let mut cues = vec![rb_cue(0, 53)];
        for (i, kind) in [1, 2, 3, 5, 6, 7, 8, 9].into_iter().enumerate() {
            cues.push(rb_cue(kind, 54_911 + i as i64 * 1000));
        }
        let out = rekordbox_cues_to_track_cues(&cues);
        assert_eq!(out.len(), 9);
        assert!(out[0].playback_start);
        assert_eq!(out[0].position_ms, 53);
        assert!(out[1..].iter().all(TrackCue::is_hot));
        assert_eq!(out[1].position_ms, 54_911);
        assert_eq!(out[8].position_ms, 61_911);
    }

    /// Each cue as (position, 'S' start / 'H' hot / 'M' memory).
    fn summary(cues: &[TrackCue]) -> Vec<(u32, char)> {
        cues.iter()
            .map(|c| {
                let kind = if c.playback_start {
                    'S'
                } else if c.memory {
                    'M'
                } else {
                    'H'
                };
                (c.position_ms, kind)
            })
            .collect()
    }

    #[test]
    fn rekordbox_memory_cues_stay_memory_cues_after_the_start() {
        let cues = vec![
            rb_cue(0, 5_000),
            rb_cue(1, 10_000),
            rb_cue(0, 20_000),
            rb_cue(0, 30_000),
        ];
        assert_eq!(
            summary(&rekordbox_cues_to_track_cues(&cues)),
            vec![(5_000, 'S'), (10_000, 'H'), (20_000, 'M'), (30_000, 'M')]
        );
    }

    #[test]
    fn rekordbox_memory_cues_have_no_limit_and_keep_name_and_colour() {
        // 8 hot cues and 12 memory cues: every one is kept.
        let mut cues: Vec<RbCue> = [1, 2, 3, 5, 6, 7, 8, 9]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| rb_cue(kind, 10_000 + i as i64 * 1_000))
            .collect();
        cues.extend((0..12).map(|i| rb_cue(0, 40_000 + i * 1_000)));
        cues.push(RbCue {
            kind: 0,
            in_msec: 60_000,
            color_table_index: Some(3),
            comment: Some("Outro".to_string()),
        });
        let out = rekordbox_cues_to_track_cues(&cues);
        assert_eq!(out.iter().filter(|c| c.is_hot()).count(), 8);
        assert_eq!(out.iter().filter(|c| c.memory).count(), 13);
        let outro = out.last().unwrap();
        assert_eq!(
            (
                outro.position_ms,
                outro.memory,
                outro.color_id,
                outro.name.as_deref()
            ),
            (60_000, true, Some(3), Some("Outro"))
        );
        // An uncoloured memory cue stays uncoloured (no default colour).
        assert_eq!(out[8].color_id, None);
    }

    #[test]
    fn rekordbox_named_or_coloured_leading_memory_cue_is_a_memory_cue() {
        let named = RbCue {
            kind: 0,
            in_msec: 1_000,
            color_table_index: None,
            comment: Some("Intro".to_string()),
        };
        let coloured = RbCue {
            color_table_index: Some(2),
            comment: None,
            ..named.clone()
        };
        for leading in [named, coloured] {
            let out = rekordbox_cues_to_track_cues(&[leading, rb_cue(1, 10_000)]);
            assert_eq!(summary(&out), vec![(1_000, 'M'), (10_000, 'H')]);
        }
    }

    #[test]
    fn rekordbox_memory_only_track_gets_a_start_and_memory_cues() {
        // The first unnamed, uncoloured memory cue is the start; a lone one
        // has nothing after it, so it stays a memory cue.
        let cues: Vec<RbCue> = (0..12).map(|i| rb_cue(0, 1_000 + i * 1_000)).collect();
        let out = rekordbox_cues_to_track_cues(&cues);
        assert_eq!(out.len(), 12);
        assert!(out[0].playback_start);
        assert!(out[1..].iter().all(|c| c.memory));
        assert_eq!(
            summary(&rekordbox_cues_to_track_cues(&[rb_cue(0, 1_000)])),
            vec![(1_000, 'M')]
        );
    }

    #[test]
    fn rekordbox_memory_cue_after_first_hot_cue_is_no_start() {
        // No memory cue before the hot cue: nothing becomes the start, and a
        // memory cue on a hot cue's position is dropped (the hot cue keeps
        // its memory point).
        let cues = vec![rb_cue(0, 20_000), rb_cue(1, 10_000), rb_cue(0, 10_000)];
        assert_eq!(
            summary(&rekordbox_cues_to_track_cues(&cues)),
            vec![(10_000, 'H'), (20_000, 'M')]
        );
    }

    fn env_var_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    #[test]
    fn detect_external_rekordbox_db_env_override_nonexistent() {
        let _guard = env_var_lock().lock().expect("env var lock");
        // Point to a path that doesn't exist — should return found: false
        unsafe {
            std::env::set_var(
                "DJUSBTKIT_REKORDBOX_DB_PATH",
                "/tmp/__nonexistent_external_rekordbox_db_test__",
            )
        };
        let result = external_db_path(None, external_rekordbox_db_candidates);
        unsafe { std::env::remove_var("DJUSBTKIT_REKORDBOX_DB_PATH") };
        assert_eq!(result, Err(None));
    }

    #[test]
    fn detect_external_rekordbox_db_env_override_existing_file() {
        let _guard = env_var_lock().lock().expect("env var lock");
        let tmp = std::env::temp_dir().join("__test_external_master.db");
        std::fs::write(&tmp, b"fake").unwrap();
        unsafe { std::env::set_var("DJUSBTKIT_REKORDBOX_DB_PATH", tmp.to_str().unwrap()) };
        let result = external_db_path(None, external_rekordbox_db_candidates);
        unsafe { std::env::remove_var("DJUSBTKIT_REKORDBOX_DB_PATH") };
        std::fs::remove_file(&tmp).ok();
        assert_eq!(result, Ok(tmp));
    }

    #[test]
    fn external_rekordbox_db_candidates_includes_env_override() {
        let _guard = env_var_lock().lock().expect("env var lock");
        unsafe { std::env::set_var("DJUSBTKIT_REKORDBOX_DB_PATH", "/custom/path/master.db") };
        let candidates = external_rekordbox_db_candidates();
        unsafe { std::env::remove_var("DJUSBTKIT_REKORDBOX_DB_PATH") };
        assert!(
            candidates
                .iter()
                .any(|p| p.to_str() == Some("/custom/path/master.db"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn external_rekordbox_db_candidates_includes_wineprefix() {
        let _guard = env_var_lock().lock().expect("env var lock");
        let prefix = tempfile::tempdir().expect("prefix");
        std::fs::create_dir_all(prefix.path().join("drive_c/users/dj")).expect("user dir");
        unsafe { std::env::set_var("WINEPREFIX", prefix.path()) };
        let candidates = external_rekordbox_db_candidates();
        unsafe { std::env::remove_var("WINEPREFIX") };
        let expected = prefix
            .path()
            .join("drive_c/users/dj/AppData/Roaming/Pioneer/rekordbox/master.db");
        assert!(candidates.contains(&expected), "{candidates:?}");
    }

    #[test]
    fn external_rekordbox_db_candidates_honours_legacy_env_override() {
        let _guard = env_var_lock().lock().expect("env var lock");
        unsafe { std::env::set_var("DJUSBTKIT_MASTER_DB_PATH", "/legacy/path/master.db") };
        let candidates = external_rekordbox_db_candidates();
        unsafe { std::env::remove_var("DJUSBTKIT_MASTER_DB_PATH") };
        assert!(
            candidates
                .iter()
                .any(|p| p.to_str() == Some("/legacy/path/master.db"))
        );
    }

    #[test]
    fn external_rekordbox_db_candidates_includes_macos_library_pioneer_path() {
        let _guard = env_var_lock().lock().expect("env var lock");
        let home = std::env::var("HOME").expect("HOME must be set for this test");
        let candidates = external_rekordbox_db_candidates();
        let expected = PathBuf::from(home).join("Library/Pioneer/rekordbox/master.db");
        assert!(candidates.contains(&expected));
    }
}
