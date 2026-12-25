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
    load_track_cues, mark_track_edited_tx, replace_track_cues,
};
use super::diagnostics::usb_path_key;
use super::transcode_export::transcode_offset_for_usb_file;
use super::usb::display_files::{UnreadCues, UsbDisplaySource};
use super::usb::identity::usb_device_id_for_root;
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

/// Whether the stick's cue is what the library's cue `own` is there: the same
/// kind, or only the memory point of a hot cue that found no free pad.
fn covers(own: &SeenCue, on_stick: &SeenCue) -> bool {
    own.position_ms == on_stick.position_ms && (own.hot == on_stick.hot || own.hot)
}

/// The cues in an ANLZ file's bytes; `None` when it is damaged or has no cue
/// lists at all, which says nothing about the track's cues.
pub(crate) fn cues_in(bytes: &[u8]) -> Option<Vec<TrackCue>> {
    anlz_chunks(bytes)
        .any(|chunk| matches!(&chunk.tag, b"PCOB" | b"PCO2"))
        .then(|| collapse_anlz_cues(bytes))
}

/// The file of the bundle at `dat` that carries its cues.
pub(crate) fn cue_file(dat: &Path) -> Option<PathBuf> {
    [dat.with_extension("EXT"), dat.to_path_buf()]
        .into_iter()
        .find(|path| path.is_file())
}

/// The cues of the bundle at `dat`, read without the rest of its files. Read
/// each time they matter: a CDJ without a clock dates every write the same,
/// and a moved cue keeps the file's size.
fn read_stick_cues(dat: &Path) -> Option<Vec<TrackCue>> {
    crate::anlz::read_cue_chunks(&cue_file(dat)?)
        .as_deref()
        .and_then(cues_in)
}

/// What the library remembers of a USB track's cues.
#[derive(Default)]
struct Seen {
    cues: Vec<SeenCue>,
    /// The cues an export was about to write; empty once it was done.
    writing: Vec<SeenCue>,
}

impl Seen {
    /// The remembered cues, with those an export that stopped part way did
    /// get onto the stick.
    fn on_stick(&self, stick: &[TrackCue]) -> Vec<SeenCue> {
        let mut known = self.cues.clone();
        for cue in stick.iter().map(SeenCue::of) {
            let written = self
                .writing
                .iter()
                .any(|own| *own == cue || (own.hot && !cue.hot && covers(own, &cue)));
            if written && find(&known, &cue) != Some(&cue) {
                known.retain(|old| old.position_ms != cue.position_ms);
                known.push(cue);
            }
        }
        known
    }
}

fn load_seen(conn: &Connection, device: &str, key: &str) -> BackendResult<Option<Seen>> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT cues, writing FROM usb_track_cues
             WHERE usb_device_id = ?1 AND usb_file_key = ?2",
            params![device, key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(row.and_then(|(cues, writing)| {
        Some(Seen {
            cues: serde_json::from_str(&cues).ok()?,
            writing: writing
                .and_then(|list| serde_json::from_str(&list).ok())
                .unwrap_or_default(),
        })
    }))
}

fn to_json(cues: &[SeenCue]) -> BackendResult<String> {
    serde_json::to_string(cues).map_err(|err| crate::error::BackendError::Internal(err.to_string()))
}

fn save_seen(conn: &Connection, device: &str, key: &str, cues: &[SeenCue]) -> BackendResult<()> {
    conn.execute(
        "INSERT INTO usb_track_cues (usb_device_id, usb_file_key, cues) VALUES (?1, ?2, ?3)
         ON CONFLICT (usb_device_id, usb_file_key) DO UPDATE SET
           cues = excluded.cues, writing = NULL",
        params![device, key, to_json(cues)?],
    )?;
    Ok(())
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
    // First, so a cue moved on the player finds its pad free. A stick track
    // with no cue left may be a redrawn or damaged file: that never empties
    // the library's. A cue still there as the other kind is changed below.
    if !stick.is_empty() {
        for gone in seen.unwrap_or_default() {
            if !on_stick
                .iter()
                .any(|cue| cue.position_ms == gone.position_ms)
            {
                out.retain(|cue| !SeenCue::of(cue).is_at(gone));
            }
        }
    }
    for (cue, now_there) in stick.iter().zip(&on_stick) {
        let before = seen.and_then(|seen| find(seen, now_there));
        if before == Some(now_there) {
            continue;
        }
        let pads_left = out.iter().filter(|c| c.is_hot()).count() < MAX_HOT_CUES as usize;
        if let Some(own) = out.iter_mut().find(|c| c.position_ms == cue.position_ms) {
            if seen.is_some() {
                own.color_id = cue.color_id;
                own.name.clone_from(&cue.name);
                // The start cue has neither: with one it is a memory cue.
                if own.playback_start && (own.color_id.is_some() || own.name.is_some()) {
                    own.playback_start = false;
                    own.memory = true;
                }
            }
            let becomes_hot = cue.is_hot() && !own.is_hot() && pads_left;
            if becomes_hot || (own.is_hot() && !cue.is_hot() && seen.is_some()) {
                own.playback_start = false;
                own.memory = !cue.is_hot();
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
    /// For an edit of the stick's own list, whose cues are all known.
    pub(crate) fn of_edited(stick: &[TrackCue]) -> Self {
        Self {
            seen: stick.iter().map(SeenCue::of).collect(),
        }
    }

    /// What has to change in the bundle whose cue file is `bytes` for the
    /// track to have `library`'s cues.
    pub(crate) fn change(&self, bytes: &[u8], library: &[TrackCue]) -> CueChange {
        let Some(stick) = cues_in(bytes) else {
            return CueChange::Replace;
        };
        let stick: Vec<SeenCue> = stick.iter().map(SeenCue::of).collect();
        let wanted: Vec<SeenCue> = library.iter().map(SeenCue::of).collect();
        let is_wanted = |cue: &SeenCue| find(&wanted, cue) == Some(cue);
        let is_others = |cue: &SeenCue| {
            !wanted.iter().any(|own| covers(own, cue)) && find(&self.seen, cue).is_none()
        };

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

/// The key of the row that says a USB's eDB was read ([`seed_from_edb`]); no
/// file has it.
const SEEDED_KEY: &str = "";

/// For a USB exported to before the library remembered its cues: what the
/// app wrote then is still in the eDB's `cue` rows, which players leave
/// alone. Without it, a cue moved or deleted in the app since would come
/// back. Once per USB, for the tracks nothing is remembered of yet.
fn seed_from_edb(conn: &Connection, device: &str, usb_root: &Path) -> BackendResult<()> {
    if load_seen(conn, device, SEEDED_KEY)?.is_some() {
        return Ok(());
    }
    let databases = UsbDatabases::present(usb_root)?;
    let Some(edb) = databases.edb().and_then(crate::edb::open_edb_at) else {
        return Ok(());
    };
    let content = crate::edb::read_content_cues(&edb)?;
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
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
        tx.execute(
            "INSERT OR IGNORE INTO usb_track_cues (usb_device_id, usb_file_key, cues)
             VALUES (?1, ?2, ?3)",
            params![device, usb_path_key(&path), to_json(&cues)?],
        )?;
    }
    save_seen(&tx, device, SEEDED_KEY, &[])?;
    tx.commit()?;
    Ok(())
}

/// Remembers the cues a library track was just given from the USB file at
/// `media`: moved or deleted in the app, an export changes them there.
pub(crate) fn remember_imported_cues(
    conn: &Connection,
    media: &Path,
    cues: &[TrackCue],
) -> BackendResult<()> {
    let path = media.to_string_lossy();
    let root = super::usb::identity::all_usb_device_root_paths(conn)?
        .into_iter()
        .filter(|root| super::browse_path_matches_root(&path, root))
        .max_by_key(String::len);
    let Some(root) = root else { return Ok(()) };
    let Some(device) = usb_device_id_for_root(conn, Path::new(&root))? else {
        return Ok(());
    };
    let cues: Vec<SeenCue> = cues.iter().map(SeenCue::of).collect();
    save_seen(conn, &device, &usb_path_key(&path), &cues)
}

/// A library track's copy on a USB.
pub(crate) struct UsbCopy<'a> {
    pub track_id: &'a str,
    /// The audio file, on this machine.
    pub media: &'a Path,
    /// The audio file as the USB's databases name it.
    pub usb_path: &'a str,
    /// Its analysis bundle's `.DAT`.
    pub dat: &'a Path,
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
    /// Another USB's rows are no longer shown.
    pub(crate) fn queue_cue_reads(&self, usb_root: &Path, unread: Vec<UnreadCues>) {
        let mut state = self.service.cue_read_queue.lock();
        state.rows.retain(|row| {
            row.usb_root == usb_root && !unread.iter().any(|new| new.file == row.file)
        });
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
    /// track, stamped as edited at `stamp`. True when the library's cues
    /// changed. The caller holds the USB write lock.
    fn pull_track_cues(
        &self,
        conn: &Connection,
        device: &str,
        copy: &UsbCopy<'_>,
        stamp: &str,
    ) -> BackendResult<bool> {
        let UsbCopy {
            track_id,
            media,
            usb_path,
            dat,
        } = *copy;
        let key = &usb_path_key(usb_path);
        // Another track's bundle holds that track's cues.
        if !super::anlz_bundles::analysis_bundle_claimable(dat, key) {
            return Ok(false);
        }
        let Some(stick) = read_stick_cues(dat) else {
            return Ok(false);
        };
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let seen = load_seen(&tx, device, key)?.map(|seen| seen.on_stick(&stick));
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
            seen.iter()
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
            mark_track_edited_tx(&tx, track_id, stamp)?;
        }
        // A cue the library couldn't take (all eight pads used) isn't known:
        // an export leaves it on the stick.
        let merged = list(&merged);
        let known: Vec<SeenCue> = stick
            .iter()
            .zip(list(&stick_own))
            .filter(|(_, own)| {
                merged.iter().any(|cue| covers(cue, own))
                    || seen_own
                        .as_deref()
                        .is_some_and(|seen| find(seen, own).is_some())
            })
            .map(|(cue, _)| SeenCue::of(cue))
            .collect();
        save_seen(&tx, device, key, &known)?;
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
        let Some(_guard) = self.try_lock_usb_writes() else {
            return Ok(());
        };
        if self.ensure_no_data_migration().is_err() {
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
        let copy = UsbCopy {
            track_id: id,
            media: Path::new(&track.file_path),
            usb_path: media_path,
            dat: Path::new(analysis),
        };
        if self.pull_track_cues(&conn, &device, &copy, &now())? {
            self.regenerate_cached_anlz_or_log(id);
            logging::debug(
                "cues",
                format!("copied player cues of {media_path} to {id}"),
            );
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
        copy: &UsbCopy<'_>,
        stamp: &str,
    ) -> BackendResult<(Vec<TrackCue>, CueWrite)> {
        let mut write = CueWrite::default();
        if let Some(device) = own_device(conn, usb_root)? {
            seed_from_edb(conn, &device, usb_root)?;
            if self.pull_track_cues(conn, &device, copy, stamp)? {
                self.regenerate_cached_anlz_or_log(copy.track_id);
            }
        }
        if let Some(device) = usb_device_id_for_root(conn, usb_root)?
            && let Some(seen) = load_seen(conn, &device, &usb_path_key(copy.usb_path))?
        {
            write.seen = if seen.writing.is_empty() {
                seen.cues
            } else {
                seen.on_stick(&read_stick_cues(copy.dat).unwrap_or_default())
            };
        }
        let shift = transcode_offset_for_usb_file(conn, copy.track_id, copy.media)?.unwrap_or(0);
        let mut cues = load_track_cues(conn, copy.track_id)?;
        for cue in &mut cues {
            cue.position_ms = cue.position_ms.saturating_add(shift);
        }
        Ok((cues, write))
    }

    /// Before an export writes analysis files: notes the cues it is about to
    /// write, by exported path, so those of an export that stops part way
    /// aren't taken for a player's.
    pub(crate) fn note_cues_to_write<'a>(
        &self,
        conn: &Connection,
        usb_root: &Path,
        tracks: impl Iterator<Item = (&'a str, &'a [TrackCue])>,
    ) -> BackendResult<()> {
        if let Some(device) = own_device(conn, usb_root)? {
            seed_from_edb(conn, &device, usb_root)?;
        }
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let device = super::usb::identity::upsert_usb_device(&tx, usb_root, false, &now())?;
        for (path, cues) in tracks {
            let cues: Vec<SeenCue> = cues.iter().map(SeenCue::of).collect();
            tx.execute(
                "INSERT INTO usb_track_cues (usb_device_id, usb_file_key, cues, writing)
                 VALUES (?1, ?2, '[]', ?3)
                 ON CONFLICT (usb_device_id, usb_file_key) DO UPDATE SET
                   writing = excluded.writing",
                params![device, usb_path_key(path), to_json(&cues)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Remembers the cues a USB track has after the app wrote it (`written`).
    /// With `library` only the cues it holds: any other is the player's.
    /// Without it (another library's export, a cue edit that also went to the
    /// library track) all.
    pub(crate) fn remember_usb_cues(
        &self,
        conn: &Connection,
        usb_root: &Path,
        exported_path: &str,
        written: &[TrackCue],
        library: Option<&[TrackCue]>,
    ) -> BackendResult<()> {
        let Some(device) = usb_device_id_for_root(conn, usb_root)? else {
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
                    .is_none_or(|own| own.iter().any(|own| covers(own, cue)))
            })
            .collect();
        save_seen(conn, &device, &usb_path_key(exported_path), &known)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anlz::{AnlzAnalysisEdits, apply_analysis_edits_to_anlz};

    fn cue(position_ms: u32, hot: bool) -> TrackCue {
        TrackCue {
            id: String::new(),
            position_ms,
            color_id: None,
            name: None,
            playback_start: false,
            memory: !hot,
        }
    }

    fn seen(cues: &[TrackCue]) -> Vec<SeenCue> {
        cues.iter().map(SeenCue::of).collect()
    }

    /// An analysis file with these cues, written as the app does.
    fn file(cues: &[TrackCue]) -> Vec<u8> {
        let empty = crate::anlz::build_anlz_dat_file(
            &crate::anlz::WaveformData::from_peaks(vec![128; 10]),
            "",
            Some(120.0),
            30_000,
            None,
            &anlz_cues_from_track_cues(cues),
        );
        let edits = AnlzAnalysisEdits {
            bpm: None,
            duration_ms: None,
            first_beat_ms: None,
            cues: Some(&anlz_cues_from_track_cues(cues)),
        };
        apply_analysis_edits_to_anlz(&empty, &edits)
    }

    #[test]
    fn a_hot_cue_moved_on_the_player_fits_with_all_pads_used() {
        let library: Vec<TrackCue> = (1..=8).map(|n| cue(n * 1_000, true)).collect();
        let mut stick = library.clone();
        stick[2].position_ms = 3_500;
        let merged = with_player_changes(&library, Some(&seen(&library)), &stick);
        let positions: Vec<u32> = merged.iter().map(|cue| cue.position_ms).collect();
        assert_eq!(
            positions,
            [1_000, 2_000, 3_500, 4_000, 5_000, 6_000, 7_000, 8_000]
        );
    }

    #[test]
    fn a_start_cue_coloured_on_the_player_becomes_a_memory_cue() {
        let start = TrackCue {
            playback_start: true,
            memory: false,
            ..cue(0, false)
        };
        let library = [start, cue(2_000, true)];
        let mut stick = library.clone();
        stick[0] = TrackCue {
            color_id: Some(1),
            ..cue(0, false)
        };
        let merged = with_player_changes(&library, Some(&seen(&library)), &stick);
        assert!(merged[0].memory && !merged[0].playback_start);
        assert_eq!(merged[0].color_id, Some(1));
    }

    #[test]
    fn a_hot_cue_is_written_over_an_unknown_memory_cue_at_its_place() {
        let bytes = file(&[cue(1_000, false), cue(9_000, false)]);
        let library = [cue(1_000, true)];
        let change = CueWrite::default().change(&bytes, &library);
        let written = cues_in(&match change {
            CueChange::Replace => file(&library),
            other => other.apply(bytes),
        })
        .unwrap();
        let at = |ms| written.iter().find(|cue| cue.position_ms == ms);
        assert!(at(1_000).is_some_and(TrackCue::is_hot), "{written:?}");
        assert!(at(9_000).is_some(), "the unknown one stays");
    }
}
