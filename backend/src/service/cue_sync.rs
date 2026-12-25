//! Cues set on a player, between a USB and the library, and the cue counts of
//! USB rows.
//!
//! A CDJ writes the cues a DJ sets on it into the track's analysis files and
//! nowhere else. The library remembers the cues it last saw there
//! (`usb_track_cues`), so what changed since is the player's: it is copied
//! into the library track when the cue editor opens the USB track, and before
//! an app export. The export then adds the app's own cues and leaves the
//! others as they are ([`CueWrite`]). A rekordbox or Mixxx export writes that
//! library's cues over all of them.
//! See docs/USB_EXPORT.md ("Cues set on a player").
//!
//! A USB list only shows how many cues a track has. A page shows what is
//! known without reading the USB, and [`CueReadQueue`] then reads the files
//! that changed, in the background.

use super::cues::{
    MAX_HOT_CUES, anlz_cues_from_track_cues, collapse_anlz_cues, is_valid_color_id,
    load_track_cues, replace_track_cues,
};
use super::diagnostics::usb_path_key;
use super::transcode_export::transcode_offset_for_usb_file;
use super::usb::display_files::{UnreadCues, UsbDisplaySource};
use super::usb::identity::usb_device_id_for_root;
use super::usb::root::resolve_usb_side_path;
use super::usb::staging::{UsbDatabases, UsbDatabasesExt};
use super::{BackendService, now};
use crate::anlz::{AnlzCue, anlz_chunks, has_player_cue_layout, merge_cues_into_anlz};
use crate::error::BackendResult;
use crate::logging;
use crate::models::{TrackCue, UsbTrack, UsbTrackChanged};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A cue as a USB's analysis files hold it, at the USB file's own time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SeenCue {
    position_ms: u32,
    hot: bool,
    color_id: Option<u8>,
    name: Option<String>,
}

impl SeenCue {
    fn of(cue: &TrackCue) -> Self {
        Self {
            position_ms: cue.position_ms,
            hot: cue.is_hot(),
            color_id: cue.color_id.filter(|id| is_valid_color_id(*id)),
            name: cue
                .name
                .as_deref()
                .and_then(crate::utils::non_blank)
                .map(|name| name.trim().to_string()),
        }
    }

    fn is_at(&self, other: &Self) -> bool {
        self.position_ms == other.position_ms && self.hot == other.hot
    }
}

fn find<'a>(list: &'a [SeenCue], cue: &SeenCue) -> Option<&'a SeenCue> {
    list.iter().find(|other| other.is_at(cue))
}

/// The cues in an ANLZ file's bytes; `None` when it is damaged or has no cue
/// lists at all, which says nothing about the track's cues.
pub(crate) fn cues_in(bytes: &[u8]) -> Option<Vec<TrackCue>> {
    anlz_chunks(bytes)
        .any(|chunk| matches!(&chunk.tag, b"PCOB" | b"PCO2"))
        .then(|| collapse_anlz_cues(bytes))
}

/// The file of the bundle at `dat` that carries its cues, with its size and
/// modification time (Unix seconds).
pub(crate) fn cue_file(dat: &Path) -> Option<(PathBuf, i64, i64)> {
    [dat.with_extension("EXT"), dat.to_path_buf()]
        .into_iter()
        .find_map(|path| {
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let modified = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            Some((path, meta.len() as i64, modified))
        })
}

/// What the library remembers of a USB track's cues.
struct Seen {
    cues: Vec<SeenCue>,
    file: Option<(i64, i64)>,
}

fn load_seen(conn: &Connection, device: &str, key: &str) -> BackendResult<Option<Seen>> {
    let row: Option<(String, Option<i64>, Option<i64>)> = conn
        .query_row(
            "SELECT cues, file_size, file_modified_at FROM usb_track_cues
             WHERE usb_device_id = ?1 AND usb_file_key = ?2",
            params![device, key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(cues, size, modified)| {
        Some(Seen {
            cues: serde_json::from_str(&cues).ok()?,
            file: size.zip(modified),
        })
    }))
}

fn save_seen(
    conn: &Connection,
    device: &str,
    key: &str,
    cues: &[SeenCue],
    file: Option<(i64, i64)>,
) -> BackendResult<()> {
    let json = serde_json::to_string(cues)
        .map_err(|err| crate::error::BackendError::Internal(err.to_string()))?;
    conn.execute(
        "INSERT INTO usb_track_cues (usb_device_id, usb_file_key, cues, file_size, file_modified_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (usb_device_id, usb_file_key) DO UPDATE SET
           cues = excluded.cues, file_size = excluded.file_size,
           file_modified_at = excluded.file_modified_at",
        params![device, key, json, file.map(|f| f.0), file.map(|f| f.1)],
    )?;
    Ok(())
}

/// FAT keeps times to 2 seconds.
fn same_file(a: (i64, i64), b: (i64, i64)) -> bool {
    a.0 == b.0 && (a.1 - b.1).abs() <= 2
}

/// `library` with what the player changed since `seen` was on the stick,
/// both at the track's own time. The player wins on a cue both changed.
/// Without `seen` nothing counts as deleted.
fn with_player_changes(
    library: &[TrackCue],
    seen: Option<&[SeenCue]>,
    stick: &[TrackCue],
) -> Vec<TrackCue> {
    let mut out = library.to_vec();
    let on_stick: Vec<SeenCue> = stick.iter().map(SeenCue::of).collect();
    for (cue, now_there) in stick.iter().zip(&on_stick) {
        let before = seen.and_then(|seen| find(seen, now_there));
        if before == Some(now_there) {
            continue;
        }
        if let Some(own) = out.iter_mut().find(|c| c.position_ms == cue.position_ms) {
            if seen.is_some() {
                own.color_id = cue.color_id;
                own.name.clone_from(&cue.name);
                if own.is_hot() != cue.is_hot() {
                    own.playback_start = false;
                    own.memory = !cue.is_hot();
                }
            }
            continue;
        }
        // Deleted in the app, and only renamed or recoloured on the player.
        if before.is_some() {
            continue;
        }
        let hot = || out.iter().filter(|c| c.is_hot());
        if cue.is_hot() && hot().count() >= MAX_HOT_CUES as usize {
            continue;
        }
        let start = cue.playback_start
            && !out.iter().any(|c| c.playback_start)
            && hot().all(|c| cue.position_ms < c.position_ms);
        out.push(TrackCue {
            playback_start: start,
            memory: !cue.is_hot() && !start,
            ..cue.clone()
        });
    }
    // A stick track with no cue left may be a redrawn or damaged file: that
    // never empties the library's.
    if !stick.is_empty() {
        for gone in seen.unwrap_or_default() {
            if find(&on_stick, gone).is_none() {
                out.retain(|cue| !SeenCue::of(cue).is_at(gone));
            }
        }
    }
    out.sort_by_key(|cue| (!cue.playback_start, cue.position_ms));
    out
}

/// How an app export writes a track's cues into the bundle the stick has:
/// the cues the library knows from there (`seen`) follow the library, any
/// other stays.
#[derive(Debug, Clone, Default)]
pub(crate) struct CueWrite {
    seen: Vec<SeenCue>,
}

/// The change to a bundle's cue lists, the same for each of its files.
pub(crate) enum CueChange {
    /// The lists are as they should be.
    Keep,
    /// Write the library's list whole: nothing in the file would be lost.
    Replace,
    Merge {
        removed: HashSet<u32>,
        added: Vec<AnlzCue>,
    },
}

impl CueChange {
    pub(crate) fn apply(&self, bytes: Vec<u8>) -> Vec<u8> {
        match self {
            Self::Merge { removed, added } => merge_cues_into_anlz(&bytes, removed, added),
            Self::Keep | Self::Replace => bytes,
        }
    }
}

impl CueWrite {
    /// What has to change in the bundle whose cue file is `bytes` for the
    /// track to have `library`'s cues.
    pub(crate) fn change(&self, bytes: &[u8], library: &[TrackCue]) -> CueChange {
        let Some(stick) = cues_in(bytes) else {
            return CueChange::Replace;
        };
        let stick: Vec<SeenCue> = stick.iter().map(SeenCue::of).collect();
        let wanted: Vec<SeenCue> = library.iter().map(SeenCue::of).collect();
        let is_wanted = |cue: &SeenCue| find(&wanted, cue) == Some(cue);
        let is_others =
            |cue: &SeenCue| find(&wanted, cue).is_none() && find(&self.seen, cue).is_none();

        let others = stick.iter().any(is_others);
        let to_write = anlz_cues_from_track_cues(library);
        // The positions the app's list writes that the stick lacks or has
        // otherwise. A cue the list writes nothing for (a start marker at cue
        // A) is not missing.
        let missing: HashSet<u32> = to_write
            .iter()
            .map(|cue| cue.position_ms)
            .filter(|position| {
                !stick
                    .iter()
                    .any(|cue| cue.position_ms == *position && (is_wanted(cue) || is_others(cue)))
            })
            .collect();
        let removed: HashSet<u32> = stick
            .iter()
            .filter(|cue| !is_wanted(cue) && !is_others(cue))
            .map(|cue| cue.position_ms)
            .collect();
        if missing.is_empty() && removed.is_empty() {
            return CueChange::Keep;
        }
        if !others && !has_player_cue_layout(bytes) {
            return CueChange::Replace;
        }

        // Pads: a replaced cue keeps its own, a new one takes the first free.
        let pads: BTreeMap<u32, u32> = crate::anlz::read_cues_from_anlz(bytes)
            .iter()
            .filter(|cue| cue.hot_cue != 0)
            .map(|cue| (cue.position_ms, cue.hot_cue))
            .collect();
        let mut taken: HashSet<u32> = pads
            .iter()
            .filter(|(position, _)| !removed.contains(position) || missing.contains(position))
            .map(|(_, pad)| *pad)
            .collect();
        let mut added = Vec::new();
        for cue in to_write
            .iter()
            .filter(|cue| missing.contains(&cue.position_ms))
        {
            if cue.hot_cue == 0 {
                added.push(cue.clone());
                continue;
            }
            let pad = pads
                .get(&cue.position_ms)
                .copied()
                .or_else(|| (1..=u32::from(MAX_HOT_CUES)).find(|pad| !taken.contains(pad)));
            // All eight pads in use: it goes as its memory point only.
            let Some(pad) = pad else { continue };
            taken.insert(pad);
            added.push(AnlzCue {
                hot_cue: pad,
                ..cue.clone()
            });
        }
        CueChange::Merge { removed, added }
    }
}

/// The USB, when this library has exported to it: only its own USBs feed
/// cues back, never another DJ's that happens to hold the same songs.
fn own_device(conn: &Connection, usb_root: &Path) -> BackendResult<Option<String>> {
    let Some(device) = usb_device_id_for_root(conn, usb_root)? else {
        return Ok(None);
    };
    let exported: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM usb_device_exports WHERE usb_device_id = ?1)",
        params![device],
        |row| row.get(0),
    )?;
    Ok(exported.then_some(device))
}

/// For a USB exported to before the library remembered its cues: what the
/// app wrote then is still in the eDB's `cue` rows, which players leave
/// alone. Without it, a cue moved or deleted in the app since would come back.
fn seed_from_edb(conn: &Connection, device: &str, usb_root: &Path) -> BackendResult<()> {
    let known = || {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM usb_track_cues WHERE usb_device_id = ?1)",
            params![device],
            |row| row.get::<_, bool>(0),
        )
    };
    if known()? {
        return Ok(());
    }
    let databases = UsbDatabases::present(usb_root)?;
    let Some(edb) = databases.edb().and_then(crate::edb::open_edb_at) else {
        return Ok(());
    };
    let content = crate::edb::read_content_cues(&edb)?;
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if known()? {
        return Ok(());
    }
    for (path, rows) in content {
        let mut by_position: BTreeMap<u32, SeenCue> = BTreeMap::new();
        for row in rows {
            let cue = by_position
                .entry(row.position_ms)
                .or_insert_with(|| SeenCue {
                    position_ms: row.position_ms,
                    hot: false,
                    color_id: None,
                    name: None,
                });
            cue.hot |= row.kind != 0;
            cue.color_id = cue.color_id.or_else(|| {
                u8::try_from(row.color_table_index)
                    .ok()
                    .filter(|id| is_valid_color_id(*id))
            });
            if cue.name.is_none() {
                cue.name = crate::utils::non_blank(&row.comment).map(|n| n.trim().to_string());
            }
        }
        let cues: Vec<SeenCue> = by_position.into_values().collect();
        save_seen(&tx, device, &usb_path_key(&path), &cues, None)?;
    }
    tx.commit()?;
    Ok(())
}

/// The cues of an analysis bundle before and after an export wrote it.
#[derive(Debug)]
pub(crate) struct BundleCues {
    before: Vec<TrackCue>,
    pub(crate) now: Vec<TrackCue>,
}

impl BundleCues {
    /// `None` when the written bundle has no cue lists.
    pub(crate) fn new(before: Option<Vec<TrackCue>>, now: Option<Vec<TrackCue>>) -> Option<Self> {
        Some(Self {
            before: before.unwrap_or_default(),
            now: now?,
        })
    }

    /// A later write of the same bundle.
    pub(crate) fn then(&mut self, later: Self) {
        self.now = later.now;
    }

    pub(crate) fn update(&self) -> CueUpdate {
        CueUpdate::between(&self.before, &self.now)
    }
}

/// What a write adds to a track's `cueUpdateCount`, rekordbox's tally of cue
/// edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CueUpdate {
    /// Cues there before, the tally's start for a track without one.
    pub(crate) before: usize,
    /// Cues added plus cues removed. A moved cue is both; a new name or
    /// colour is neither.
    pub(crate) edits: usize,
}

impl CueUpdate {
    pub(crate) fn between(before: &[TrackCue], now: &[TrackCue]) -> Self {
        let list = |cues: &[TrackCue]| cues.iter().map(SeenCue::of).collect::<Vec<_>>();
        let (old, new) = (list(before), list(now));
        let missing_in = |from: &[SeenCue], other: &[SeenCue]| {
            from.iter().filter(|cue| find(other, cue).is_none()).count()
        };
        Self {
            before: old.len(),
            edits: missing_in(&new, &old) + missing_in(&old, &new),
        }
    }
}

/// Receives the rows of a USB track whose cues changed.
pub type UsbTrackChangedSink = Arc<dyn Fn(UsbTrackChanged) + Send + Sync>;

#[derive(Default)]
struct QueueState {
    rows: VecDeque<UnreadCues>,
    /// Pages being loaded now.
    loading: usize,
    running: bool,
    changed_sink: Option<UsbTrackChangedSink>,
}

/// The rows of loaded USB pages whose cue lists wait to be read from the USB
/// in the background: one at a time, and never while a page loads.
#[derive(Default)]
pub(crate) struct CueReadQueue(Mutex<QueueState>);

impl std::fmt::Debug for CueReadQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CueReadQueue").finish_non_exhaustive()
    }
}

impl CueReadQueue {
    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A page of USB rows being loaded. Dropping it lets the queue go on.
pub(crate) struct UsbPageLoad {
    service: BackendService,
}

impl UsbPageLoad {
    /// Queues the loaded page's unread rows, ahead of an earlier page's.
    pub(crate) fn queue_cue_reads(&self, unread: Vec<UnreadCues>) {
        let mut state = self.service.cue_read_queue.lock();
        state
            .rows
            .retain(|row| !unread.iter().any(|new| new.file == row.file));
        for row in unread.into_iter().rev() {
            state.rows.push_front(row);
        }
    }
}

impl Drop for UsbPageLoad {
    fn drop(&mut self) {
        let mut state = self.service.cue_read_queue.lock();
        state.loading -= 1;
        if state.loading == 0 && !state.running && !state.rows.is_empty() {
            state.running = true;
            let service = self.service.clone();
            std::thread::spawn(move || service.run_cue_read_queue());
        }
    }
}

impl BackendService {
    /// Copies what a player changed in a USB track's cues into its library
    /// track. True when the library's cues changed.
    fn pull_track_cues(
        &self,
        conn: &Connection,
        device: &str,
        track_id: &str,
        media: &Path,
        key: &str,
        dat: &Path,
    ) -> BackendResult<bool> {
        let Some((path, size, modified)) = cue_file(dat) else {
            return Ok(false);
        };
        let is_read = |seen: &Option<Seen>| {
            seen.as_ref()
                .and_then(|seen| seen.file)
                .is_some_and(|file| same_file(file, (size, modified)))
        };
        if is_read(&load_seen(conn, device, key)?) {
            return Ok(false);
        }
        let Some(stick) = std::fs::read(&path).ok().as_deref().and_then(cues_in) else {
            return Ok(false);
        };
        // An export may have written the file, and what it wrote, meanwhile.
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let seen = load_seen(&tx, device, key)?;
        if is_read(&seen) || cue_file(dat).is_none_or(|now| (now.1, now.2) != (size, modified)) {
            return Ok(false);
        }
        // A transcode's audio starts later than the track's own.
        let shift = transcode_offset_for_usb_file(conn, track_id, media)?.unwrap_or(0);
        let own_time = |position: u32| position.saturating_sub(shift);
        let stick_own: Vec<TrackCue> = stick
            .iter()
            .map(|cue| TrackCue {
                position_ms: own_time(cue.position_ms),
                ..cue.clone()
            })
            .collect();
        let seen_own: Option<Vec<SeenCue>> = seen.as_ref().map(|seen| {
            seen.cues
                .iter()
                .map(|cue| SeenCue {
                    position_ms: own_time(cue.position_ms),
                    ..cue.clone()
                })
                .collect()
        });

        let library = load_track_cues(&tx, track_id)?;
        let merged = with_player_changes(&library, seen_own.as_deref(), &stick_own);
        let list = |cues: &[TrackCue]| cues.iter().map(SeenCue::of).collect::<Vec<_>>();
        let changed = list(&merged) != list(&library);
        if changed {
            let source: Option<String> = tx.query_row(
                "SELECT cue_source FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get(0),
            )?;
            replace_track_cues(&tx, track_id, &merged, source.as_deref().unwrap_or("usb"))?;
            tx.execute(
                "UPDATE tracks SET updated_at = ?1 WHERE id = ?2",
                params![now(), track_id],
            )?;
        }
        // A cue the library couldn't take (all eight pads used) isn't known:
        // an export leaves it on the stick.
        let merged = list(&merged);
        let known: Vec<SeenCue> = stick
            .iter()
            .zip(list(&stick_own))
            .filter(|(_, own)| {
                find(&merged, own).is_some()
                    || seen_own
                        .as_deref()
                        .is_some_and(|seen| find(seen, own).is_some())
            })
            .map(|(cue, _)| SeenCue::of(cue))
            .collect();
        save_seen(&tx, device, key, &known, Some((size, modified)))?;
        tx.commit()?;
        Ok(changed)
    }

    pub fn set_usb_track_changed_sink(&self, sink: UsbTrackChangedSink) {
        self.cue_read_queue.lock().changed_sink = Some(sink);
    }

    /// Sends the UI a USB track's row, and its library track's when that
    /// changed too.
    fn tell_usb_track_changed(
        &self,
        usb_root: &Path,
        media_path: &str,
        track_id: Option<&str>,
    ) -> BackendResult<()> {
        let Some(sink) = self.cue_read_queue.lock().changed_sink.clone() else {
            return Ok(());
        };
        let track = self
            .usb_track_rows(usb_root, &[media_path.to_string()])?
            .pop()
            .flatten();
        let local_track = match track_id {
            Some(id) => super::library::track_rows(&*self.db.connect()?, &[id.to_string()])?.pop(),
            None => None,
        };
        sink(UsbTrackChanged { track, local_track });
        Ok(())
    }

    /// Shows the page's cue counts: from the local cache of what was read off
    /// the USB while the file is unchanged, else from the staged eDB. Returns
    /// the rows whose file is still to be read, likeliest to have cues the
    /// page doesn't show first.
    pub(crate) fn mark_usb_cues(
        &self,
        files: &UsbDisplaySource,
        usb_root: &Path,
        tracks: &mut [UsbTrack],
    ) -> Vec<UnreadCues> {
        let edb = self.staged_edb(usb_root, None, &mut Vec::new());
        let mut unread = files.mark_cues(tracks, edb.as_deref());
        unread.sort_by_key(|row| match (row.shown, row.edited) {
            (0, true) => 0,
            (0, false) => 1,
            _ => 2,
        });
        unread
    }

    /// [`Self::mark_usb_cues`] for a few rows: files that changed are read
    /// right away.
    pub(crate) fn mark_usb_cues_now(
        &self,
        files: &UsbDisplaySource,
        usb_root: &Path,
        tracks: &mut [UsbTrack],
    ) {
        let unread = self.mark_usb_cues(files, usb_root, tracks);
        if unread.is_empty() {
            return;
        }
        for row in &unread {
            files.read_cues(row);
        }
        self.mark_usb_cues(files, usb_root, tracks);
    }

    /// Marks a page of USB rows as loading: the background reads leave the
    /// stick to it.
    pub(crate) fn usb_page_load(&self) -> UsbPageLoad {
        self.cue_read_queue.lock().loading += 1;
        UsbPageLoad {
            service: self.clone(),
        }
    }

    /// Works through the queued rows, until it is empty or a page loads.
    fn run_cue_read_queue(&self) {
        loop {
            let row = {
                let mut state = self.cue_read_queue.lock();
                let row = match state.loading {
                    0 => state.rows.pop_front(),
                    _ => None,
                };
                state.running = row.is_some();
                row
            };
            let Some(row) = row else { return };
            if let Err(err) = self.read_queued_cues(&row) {
                logging::debug(
                    "cues",
                    format!(
                        "cues of {} not read: {err}",
                        row.media_path,
                        err = err.english()
                    ),
                );
            }
        }
    }

    /// Reads one USB row's cue lists and updates the row when it shows
    /// another count. An unreadable file leaves the row as it is.
    fn read_queued_cues(&self, row: &UnreadCues) -> BackendResult<()> {
        // While an export or repair rewrites the files, leave them.
        if self.try_lock_usb_writes().is_none() {
            return Ok(());
        }
        let count = UsbDisplaySource::read_queued(&self.db.data_dir(), row);
        if count.is_some_and(|count| count != row.shown) {
            self.tell_usb_track_changed(&row.usb_root, &row.media_path, None)?;
        }
        Ok(())
    }

    /// When the cue editor opens a USB track: copies the cues set on a player
    /// into its library track, on a USB this library exports to.
    pub(crate) fn pull_opened_track_cues(
        &self,
        usb_root: &Path,
        media_path: &str,
    ) -> BackendResult<()> {
        // An export takes the cues in itself.
        if self.try_lock_usb_writes().is_none() || self.ensure_no_data_migration().is_err() {
            return Ok(());
        }
        let conn = self.db.connect()?;
        let Some(device) = own_device(&conn, usb_root)? else {
            return Ok(());
        };
        let Some(track) = self
            .usb_track_rows(usb_root, &[media_path.to_string()])?
            .pop()
            .flatten()
        else {
            return Ok(());
        };
        let (Some(id), Some(analysis)) = (&track.local_track_id, &track.usb_analysis_path) else {
            return Ok(());
        };
        seed_from_edb(&conn, &device, usb_root)?;
        let key = usb_path_key(media_path);
        let media = Path::new(&track.file_path);
        if self.pull_track_cues(&conn, &device, id, media, &key, Path::new(analysis))? {
            self.regenerate_cached_anlz_or_log(id);
            logging::debug("cues", format!("copied player cues of {key} to {id}"));
            self.tell_usb_track_changed(usb_root, media_path, Some(id))?;
        }
        Ok(())
    }

    /// Before an app export writes a track's cues: takes in what a player
    /// changed on the stick since. Answers the track's cues as its file on
    /// the stick times them, and how to write them.
    pub(crate) fn pull_cues_for_export(
        &self,
        conn: &Connection,
        usb_root: &Path,
        track_id: &str,
        exported_file: &Path,
        exported_path: &str,
        analysis: &str,
    ) -> BackendResult<Option<(Vec<TrackCue>, CueWrite)>> {
        let Some(dat) = resolve_usb_side_path(usb_root, analysis) else {
            return Ok(None);
        };
        let key = usb_path_key(exported_path);
        let mut write = CueWrite::default();
        if let Some(device) = own_device(conn, usb_root)? {
            seed_from_edb(conn, &device, usb_root)?;
            if self.pull_track_cues(conn, &device, track_id, exported_file, &key, &dat)? {
                self.regenerate_cached_anlz_or_log(track_id);
            }
            write.seen = load_seen(conn, &device, &key)?
                .map(|seen| seen.cues)
                .unwrap_or_default();
        }
        let shift = transcode_offset_for_usb_file(conn, track_id, exported_file)?.unwrap_or(0);
        let mut cues = load_track_cues(conn, track_id)?;
        for cue in &mut cues {
            cue.position_ms = cue.position_ms.saturating_add(shift);
        }
        Ok(Some((cues, write)))
    }

    /// Remembers the cues a USB track has after the app wrote it (`written`,
    /// so the file isn't read again). With
    /// `library` (an app export) only the cues it holds: any other is the
    /// player's. Without it (another library's export, a USB edit) all.
    pub(crate) fn remember_usb_cues(
        &self,
        conn: &Connection,
        usb_root: &Path,
        exported_path: &str,
        analysis: &str,
        written: &[TrackCue],
        library: Option<&[TrackCue]>,
    ) -> BackendResult<()> {
        let Some(device) = usb_device_id_for_root(conn, usb_root)? else {
            return Ok(());
        };
        let Some((_, size, modified)) =
            resolve_usb_side_path(usb_root, analysis).and_then(|dat| cue_file(&dat))
        else {
            return Ok(());
        };
        let library: Option<Vec<SeenCue>> =
            library.map(|cues| cues.iter().map(SeenCue::of).collect());
        let known: Vec<SeenCue> = written
            .iter()
            .map(SeenCue::of)
            .filter(|cue| {
                library
                    .as_deref()
                    .is_none_or(|own| find(own, cue).is_some())
            })
            .collect();
        save_seen(
            conn,
            &device,
            &usb_path_key(exported_path),
            &known,
            Some((size, modified)),
        )
    }
}
