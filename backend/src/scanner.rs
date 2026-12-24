use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::id3::v2::Id3v2Tag;
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mpeg::MpegFile;
use lofty::prelude::Accessor;
use lofty::probe::read_from_path;
use lofty::tag::{ItemKey, Tag};

use crate::audio::{AudioFormat, format_ext_of, recorded_format_ext};
use crate::audio::{WavFormatIssue, detect_wav_format_issue};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging::{self, Level};
use crate::track_formats::{is_apple_double, is_format_folder_name, is_library_extension};

/// What one read of a file's tags and audio properties gives.
#[derive(Default)]
struct EmbeddedMetadata {
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    track_number: Option<u32>,
    tonality: Option<String>,
    disc_number: Option<u32>,
    subtitle: Option<String>,
    comment: Option<String>,
    isrc: Option<String>,
    release_year: Option<u32>,
    release_date: Option<String>,
    recorded_date: Option<String>,
    genre: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScannedTrack {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub tonality: Option<String>,
    pub file_size_bytes: Option<i64>,
    /// Unix seconds.
    pub file_modified_at: Option<i64>,
    /// Unix seconds; None where the filesystem doesn't record a creation time.
    pub file_created_at: Option<i64>,
    pub format_ext: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub wav_extensible_kind: Option<WavFormatIssue>,
    pub disc_number: Option<u32>,
    pub subtitle: Option<String>,
    pub comment: Option<String>,
    pub isrc: Option<String>,
    pub release_year: Option<u32>,
    pub release_date: Option<String>,
    pub recorded_date: Option<String>,
    pub genre: Option<String>,
}

/// One audio file in a source folder: what a listing knows without opening it.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedAudioFile {
    pub path: PathBuf,
    pub len: u64,
    pub modified: Option<SystemTime>,
    /// Its bytes are only in the cloud ([`is_cloud_only`]): opening it would
    /// download it, so a listing never does.
    pub cloud_only: bool,
}

/// Whether the file's bytes are only in the cloud: on macOS, a placeholder
/// iCloud Drive's "Optimize Mac Storage" left (`SF_DATALESS`). Reading a
/// single byte of one makes macOS download the whole file; its metadata
/// (this flag, size, times) comes without a download.
#[cfg(target_os = "macos")]
fn is_cloud_only(metadata: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    metadata.st_flags() & SF_DATALESS != 0
}

/// Whether the file's bytes are only in the cloud: on Windows, an online-only
/// placeholder of a Cloud Files sync client (Dropbox, OneDrive, iCloud for
/// Windows), which Windows downloads when its data is read
/// (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`). Its attributes, size and times
/// come without a download.
#[cfg(windows)]
fn is_cloud_only(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    metadata.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0
}

/// Whether the file's bytes are only in the cloud: Linux sync clients keep
/// every file on disk.
#[cfg(not(any(target_os = "macos", windows)))]
fn is_cloud_only(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// The Event Log's note that `count` of `root`'s files are only in the cloud,
/// in the words of the platform's file manager.
#[cfg(not(windows))]
fn cloud_only_warning(count: usize, root: &str) -> crate::i18n::Text {
    tr::library_warning_cloud_only_files(count, root)
}

#[cfg(windows)]
fn cloud_only_warning(count: usize, root: &str) -> crate::i18n::Text {
    tr::library_warning_cloud_only_files_windows(count, root)
}

/// One step of reading the source folders for the library list, for the
/// progress bar. The desktop app's [`ListingSink`] turns them into job events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListingStep {
    Started,
    /// Walking the folders: audio files found so far.
    Listing {
        found: usize,
    },
    /// Reading the tags of files not in the library yet.
    ReadingTags {
        done: usize,
        total: usize,
    },
    /// Comparing a file not in the library with a library file of the same
    /// size, to tell a copy; counted with `ReadingTags`.
    Comparing {
        done: usize,
        total: usize,
    },
    Finished,
}

/// Receives a listing's steps: `(run id, step)`, the id the same for every
/// step of one listing.
pub type ListingSink = Arc<dyn Fn(&str, ListingStep) + Send + Sync>;

/// A listing's work only shows once it has taken this long, so the quick
/// listings of every page and every focus never flash a job.
const LISTING_SHOW_AFTER: Duration = Duration::from_millis(400);
/// Shown steps are at most this often.
const LISTING_STEP_EVERY: Duration = Duration::from_millis(100);

/// One listing's progress ([`ScanCache::progress`]): reports its steps to
/// the sink once the listing has run for [`LISTING_SHOW_AFTER`], and its end
/// when it's dropped.
pub struct ListingProgress {
    sink: Option<ListingSink>,
    run_id: String,
    started_at: Instant,
    last_step: Option<Instant>,
}

impl ListingProgress {
    /// A listing nobody is shown.
    pub fn silent() -> Self {
        Self::new(None)
    }

    fn new(sink: Option<ListingSink>) -> Self {
        Self {
            sink,
            run_id: uuid::Uuid::now_v7().to_string(),
            started_at: Instant::now(),
            last_step: None,
        }
    }

    pub fn step(&mut self, step: ListingStep) {
        let Some(sink) = &self.sink else { return };
        let now = Instant::now();
        match self.last_step {
            None if now.duration_since(self.started_at) < LISTING_SHOW_AFTER => return,
            None => sink(&self.run_id, ListingStep::Started),
            Some(last) if now.duration_since(last) < LISTING_STEP_EVERY => return,
            Some(_) => {}
        }
        self.last_step = Some(now);
        sink(&self.run_id, step);
    }
}

impl Drop for ListingProgress {
    fn drop(&mut self) {
        if let (Some(sink), Some(_)) = (&self.sink, self.last_step) {
            sink(&self.run_id, ListingStep::Finished);
        }
    }
}

/// Where a [`ScanCache`]'s listings report to, once the desktop app sets it.
#[derive(Default)]
struct ListingSinkSlot(OnceLock<ListingSink>);

impl std::fmt::Debug for ListingSinkSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.get().is_some() {
            "ListingSinkSlot(set)"
        } else {
            "ListingSinkSlot(unset)"
        })
    }
}

/// What the library view knows about the source folders, shared across
/// `browse_source_files` pages, select-all and the analysis baseline:
/// - each folder's file listing. A folder not listed yet starts from the
///   files the library already holds under it, and a background walk then
///   lists it, newest folder first, adding new files as it finds them and
///   dropping gone ones at its end. A library scan's walk is a listing too.
///   The window regaining focus looks for added and deleted files, by
///   folder dates (`check_for_changes`). A listing is dropped when `forget_listings`
///   names its folder (its removal, relocation or respelling);
/// - per-file tag reads, and whether two files hold the same bytes, reused
///   while the files' size and modification time are unchanged.
#[derive(Debug, Default)]
pub struct ScanCache {
    listings: Mutex<HashMap<String, Listing>>,
    entries: Mutex<HashMap<PathBuf, CachedScan>>,
    same_bytes: Mutex<HashMap<(PathBuf, PathBuf), CachedComparison>>,
    /// Each folder's count of cloud-only files last warned about, so a folder
    /// walked again warns only when its count changes.
    cloud_only_warned: Mutex<HashMap<String, usize>>,
    sink: ListingSinkSlot,
    changed_sink: ListingChangedSlot,
    /// Bumped by every `forget_listings`: a listing in progress can tell the
    /// source folders may have changed under it.
    generation: AtomicU64,
    /// Bumped by every change to `listings`: a list built from them is
    /// reused while it stays the same.
    version: AtomicU64,
    /// The background walk and focus check: one runs at a time.
    background: Mutex<BackgroundWork>,
    /// Tag reads kept between runs of the app (`TagStore`), when the cache
    /// was given a data folder; loaded into `entries` on first use.
    tag_store: Option<TagStore>,
    saved_reads_loaded: OnceLock<()>,
    /// Files read since the last `save_new_reads`.
    unsaved_reads: Mutex<Vec<PathBuf>>,
    /// Pairs compared since the last `save_new_reads`.
    unsaved_comparisons: Mutex<Vec<(PathBuf, PathBuf)>>,
}

/// One source folder's listing.
#[derive(Debug, Clone)]
struct Listing {
    /// Its audio files, sorted by path.
    files: Arc<Vec<ListedAudioFile>>,
    /// Every folder the walk went through; empty until one has.
    folders: Arc<FolderStamps>,
    /// Built from the library's rows, not walked yet: the background walk
    /// replaces it.
    provisional: bool,
}

/// A walked folder's date and whether it holds folders. Adding or deleting a
/// file or a folder changes the date of the folder it is in, and only that
/// one: a folder whose date stayed and that holds no folders has the same
/// files as before.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FolderStamp {
    modified: Option<SystemTime>,
    has_subfolders: bool,
}

type FolderStamps = HashMap<PathBuf, FolderStamp>;

/// Called when a listing changed: files found by the background walk or the
/// focus check, or gone at the walk's end or at the check.
pub type ListingChangedSink = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct ListingChangedSlot(Mutex<Option<ListingChangedSink>>);

impl std::fmt::Debug for ListingChangedSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ListingChangedSlot")
    }
}

/// What the background thread has to do, and whether it runs.
#[derive(Debug, Default)]
struct BackgroundWork {
    running: bool,
    walk: bool,
    check: bool,
}

/// How often the background walk adds the files it found so far.
const POST_ADDED_EVERY: Duration = Duration::from_secs(2);

type FileStamp = (u64, Option<SystemTime>);

#[derive(Debug, Clone, Copy)]
struct CachedComparison {
    stamps: (FileStamp, FileStamp),
    same: bool,
}

#[derive(Debug)]
struct CachedScan {
    len: u64,
    modified: Option<SystemTime>,
    track: ScannedTrack,
}

impl CachedScan {
    /// Whether this read is still `file`'s: same size and modification time.
    fn is_for(&self, file: &ListedAudioFile) -> bool {
        self.len == file.len && self.modified == file.modified
    }
}

impl ScanCache {
    /// A cache whose tag reads are kept in `data_dir` between runs, so a
    /// file not in the library is opened once, not at every start. Without
    /// a usable cache file it keeps them for this run only.
    pub fn with_saved_reads(data_dir: &Path) -> Self {
        let tag_store = match TagStore::open(&data_dir.join(TAG_STORE_FILE)) {
            Ok(store) => Some(store),
            Err(err) => {
                logging::debug(
                    "library-scan",
                    format!("tag cache unavailable, tags are read at every start: {err}"),
                );
                None
            }
        };
        Self {
            tag_store,
            ..Self::default()
        }
    }

    /// The reads and comparisons saved by earlier runs, into `entries` and
    /// `same_bytes`, once.
    fn load_saved_reads(&self) {
        self.saved_reads_loaded.get_or_init(|| {
            let Some(store) = &self.tag_store else { return };
            match store.load() {
                Ok(saved) => {
                    let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
                    for (path, scan) in saved {
                        entries.entry(path).or_insert(scan);
                    }
                }
                Err(err) => logging::debug(
                    "library-scan",
                    format!("saved tag reads could not be loaded: {err}"),
                ),
            }
            match store.load_comparisons() {
                Ok(saved) => {
                    let mut same_bytes = self.same_bytes.lock().unwrap_or_else(|e| e.into_inner());
                    for (pair, comparison) in saved {
                        same_bytes.entry(pair).or_insert(comparison);
                    }
                }
                Err(err) => logging::debug(
                    "library-scan",
                    format!("saved file comparisons could not be loaded: {err}"),
                ),
            }
        });
    }

    /// Saves the tag reads and file comparisons made since the last call,
    /// for the next run.
    pub fn save_new_reads(&self) {
        let Some(store) = &self.tag_store else { return };
        let pairs = std::mem::take(
            &mut *self
                .unsaved_comparisons
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        if !pairs.is_empty() {
            let rows = {
                let same_bytes = self.same_bytes.lock().unwrap_or_else(|e| e.into_inner());
                pairs
                    .iter()
                    .filter_map(|pair| ComparisonRow::new(pair, same_bytes.get(pair)?))
                    .collect::<Vec<_>>()
            };
            if let Err(err) = store.save_comparisons(&rows) {
                logging::debug(
                    "library-scan",
                    format!("file comparisons could not be saved: {err}"),
                );
            }
        }
        let paths =
            std::mem::take(&mut *self.unsaved_reads.lock().unwrap_or_else(|e| e.into_inner()));
        if paths.is_empty() {
            return;
        }
        let rows = {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            paths
                .iter()
                .filter_map(|path| Some((path.as_path(), entries.get(path)?)))
                .filter_map(|(path, scan)| TagStoreRow::new(path, scan))
                .collect::<Vec<_>>()
        };
        if let Err(err) = store.save(&rows) {
            logging::debug(
                "library-scan",
                format!("tag reads could not be saved: {err}"),
            );
        }
    }

    /// Drops the tag reads of `paths`, and the comparisons of a file not in
    /// the library among them, here and in the saved ones: a library scan
    /// took these files in, and their library rows hold the tags now (a copy
    /// is a recorded copy of a track).
    pub fn forget_reads<'a>(&self, paths: impl IntoIterator<Item = &'a Path>) {
        self.load_saved_reads();
        let paths = paths.into_iter().collect::<HashSet<_>>();
        if paths.is_empty() {
            return;
        }
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|path, _| !paths.contains(path.as_path()));
        self.unsaved_reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|path| !paths.contains(path.as_path()));
        self.same_bytes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(path, _), _| !paths.contains(path.as_path()));
        self.unsaved_comparisons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(path, _)| !paths.contains(path.as_path()));
        if let Some(store) = &self.tag_store
            && let Err(err) = store.forget(&paths)
        {
            logging::debug(
                "library-scan",
                format!("saved tag reads could not be dropped: {err}"),
            );
        }
    }

    /// The next listing starts over for `roots`. Other folders keep their
    /// listings: a folder's listing is the files under it, whatever other
    /// folders there are. Tag reads are kept: they're checked against each
    /// file's size and modification time.
    pub fn forget_listings(&self, roots: &[String]) {
        if roots.is_empty() {
            return;
        }
        let mut listings = self.listings.lock().unwrap_or_else(|e| e.into_inner());
        for root in roots {
            listings.remove(root);
        }
        drop(listings);
        self.version.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Changes with every change to the listings.
    pub fn listings_version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    /// Changes with every `forget_listings`.
    pub fn listings_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Where a listing change is told from now on: the desktop app reloads
    /// the library then.
    pub fn set_listing_changed_sink(&self, sink: ListingChangedSink) {
        *self
            .changed_sink
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }

    fn tell_listing_changed(&self) {
        let sink = self
            .changed_sink
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(sink) = sink {
            sink();
        }
    }

    /// Where listings report their progress from now on. Set once; the
    /// desktop app does it at startup.
    pub fn set_listing_sink(&self, sink: ListingSink) {
        let _ = self.sink.0.set(sink);
    }

    /// A new listing's progress, reported to the sink if one is set.
    pub fn progress(&self) -> ListingProgress {
        ListingProgress::new(self.sink.0.get().cloned())
    }

    /// The audio files under `source_roots`, without walking the disk. A
    /// folder not listed yet starts from `seed`, the files the library holds
    /// under it, and the background walk lists it.
    pub fn list_audio_files(
        self: &Arc<Self>,
        source_roots: &[String],
        mut seed: impl FnMut(&str) -> BackendResult<Vec<ListedAudioFile>>,
    ) -> BackendResult<Vec<ListedAudioFile>> {
        let mut files = Vec::new();
        let mut seeded = false;
        for root in source_roots {
            let cached = self
                .listings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(root)
                .map(|listing| Arc::clone(&listing.files));
            let listing = match cached {
                Some(listing) => listing,
                None => {
                    let mut known = seed(root)?;
                    known.sort_by(|a, b| a.path.cmp(&b.path));
                    let listing = Arc::new(known);
                    self.listings
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(
                            root.clone(),
                            Listing {
                                files: Arc::clone(&listing),
                                folders: Arc::default(),
                                provisional: true,
                            },
                        );
                    self.version.fetch_add(1, Ordering::SeqCst);
                    seeded = true;
                    listing
                }
            };
            files.extend(listing.iter().cloned());
        }
        if seeded {
            self.start_background(|work| work.walk = true);
        }
        Ok(files)
    }

    /// `root`'s files as its last walk found them, with what the focus
    /// checks added and dropped since; none before a walk has listed it.
    pub fn walked_files(&self, root: &str) -> Option<Arc<Vec<ListedAudioFile>>> {
        self.listings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(root)
            .filter(|listing| !listing.provisional)
            .map(|listing| Arc::clone(&listing.files))
    }

    /// Walks `roots` now and keeps the walks as their listings: a library
    /// scan's walk, so no background walk follows it.
    pub fn relist(
        &self,
        roots: &[String],
        progress: &mut ListingProgress,
    ) -> BackendResult<Vec<ListedAudioFile>> {
        let mut files = Vec::new();
        for root in roots {
            let walked = walk_listing(root, progress, files.len(), |_| {})?;
            self.warn_cloud_only(root, &walked.files);
            files.extend(walked.files.iter().cloned());
            self.listings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    root.clone(),
                    Listing {
                        files: Arc::new(walked.files),
                        folders: Arc::new(walked.folders),
                        provisional: false,
                    },
                );
        }
        self.version.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        Ok(files)
    }

    /// The window regained focus: looks for files added to the walked
    /// folders and deleted from them, in the background. Only the folders
    /// whose date changed, and those holding folders, are listed.
    pub fn check_for_changes(self: &Arc<Self>) {
        self.start_background(|work| work.check = true);
    }

    /// Asks the background thread for `work`, starting it if none runs.
    fn start_background(self: &Arc<Self>, work: impl FnOnce(&mut BackgroundWork)) {
        let mut state = self.background.lock().unwrap_or_else(|e| e.into_inner());
        work(&mut state);
        if state.running {
            return;
        }
        state.running = true;
        drop(state);
        let cache = Arc::clone(self);
        std::thread::spawn(move || cache.run_background());
    }

    /// The background thread: the walk before the check, until neither is
    /// asked for.
    fn run_background(&self) {
        loop {
            let walk = {
                let mut state = self.background.lock().unwrap_or_else(|e| e.into_inner());
                if std::mem::take(&mut state.walk) {
                    true
                } else if std::mem::take(&mut state.check) {
                    false
                } else {
                    state.running = false;
                    return;
                }
            };
            let result = if walk {
                self.walk_provisional_listings()
            } else {
                self.update_listings_by_dates()
            };
            if let Err(err) = result {
                logging::debug(
                    "library-scan",
                    format!("source folder listing failed: {}", err.english()),
                );
            }
        }
    }

    /// Walks the folders listed from the library's rows: the files found are
    /// added as the walk goes, and its end puts the walked listing in place.
    fn walk_provisional_listings(&self) -> BackendResult<()> {
        let roots = self
            .listings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, listing)| listing.provisional)
            .map(|(root, _)| root.clone())
            .collect::<Vec<_>>();
        let mut progress = self.progress();
        for root in roots {
            let mut last_post = Instant::now();
            let mut posted = 0;
            let walked = walk_listing(&root, &mut progress, 0, |found| {
                if last_post.elapsed() < POST_ADDED_EVERY {
                    return;
                }
                last_post = Instant::now();
                if self.add_to_provisional(&root, &found[posted..]) {
                    self.tell_listing_changed();
                }
                posted = found.len();
            })?;
            self.warn_cloud_only(&root, &walked.files);
            let mut listings = self.listings.lock().unwrap_or_else(|e| e.into_inner());
            // Forgotten or scanned meanwhile: this walk is not its listing.
            let Some(listing) = listings.get_mut(&root).filter(|l| l.provisional) else {
                continue;
            };
            let changed = *listing.files != walked.files;
            *listing = Listing {
                files: Arc::new(walked.files),
                folders: Arc::new(walked.folders),
                provisional: false,
            };
            drop(listings);
            if changed {
                self.version.fetch_add(1, Ordering::SeqCst);
                self.tell_listing_changed();
            }
        }
        Ok(())
    }

    /// Adds `found` files that `root`'s provisional listing lacks. True when
    /// one was added.
    fn add_to_provisional(&self, root: &str, found: &[ListedAudioFile]) -> bool {
        let mut listings = self.listings.lock().unwrap_or_else(|e| e.into_inner());
        let Some(listing) = listings.get_mut(root).filter(|l| l.provisional) else {
            return false;
        };
        if !add_new_files(listing, found.to_vec()) {
            return false;
        }
        drop(listings);
        self.version.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// The focus check over every walked listing (see
    /// `check_for_changes`).
    fn update_listings_by_dates(&self) -> BackendResult<()> {
        let walked = self
            .listings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, listing)| !listing.provisional)
            .map(|(root, listing)| (root.clone(), listing.clone()))
            .collect::<Vec<_>>();
        let mut changed = false;
        for (root, listing) in walked {
            let known = listing
                .files
                .iter()
                .map(|file| file.path.clone())
                .collect::<HashSet<_>>();
            let mut check = DateCheck {
                seen: &listing.folders,
                known: &known,
                folders: (*listing.folders).clone(),
                added: Vec::new(),
                read: HashSet::new(),
                present: HashSet::new(),
                linked: HashSet::new(),
            };
            let root_path = Path::new(&root);
            let Ok(metadata) = std::fs::metadata(root_path) else {
                continue;
            };
            check.folder(root_path, metadata.modified().ok())?;
            let gone = check.gone();
            let DateCheck {
                mut folders, added, ..
            } = check;
            // A folder back with its old date (from the trash) is new again.
            folders.retain(|folder, _| !is_under_any(folder, &gone));
            let mut listings = self.listings.lock().unwrap_or_else(|e| e.into_inner());
            // Changed meanwhile: the next check looks again.
            let Some(current) = listings
                .get_mut(&root)
                .filter(|current| Arc::ptr_eq(&current.files, &listing.files))
            else {
                continue;
            };
            current.folders = Arc::new(folders);
            changed |= drop_gone_files(current, &gone);
            changed |= add_new_files(current, added);
        }
        if changed {
            self.version.fetch_add(1, Ordering::SeqCst);
            self.tell_listing_changed();
        }
        Ok(())
    }

    /// Says in the Event Log how many of `root`'s files are only in the
    /// cloud, when that count is new for the folder.
    fn warn_cloud_only(&self, root: &str, listing: &[ListedAudioFile]) {
        let count = listing.iter().filter(|file| file.cloud_only).count();
        let previous = self
            .cloud_only_warned
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(root.to_string(), count);
        if count > 0 && previous != Some(count) {
            let _ = logging::log_text(
                Level::Warn,
                "library-scan",
                "scan.cloud-only-files",
                &cloud_only_warning(count, root),
            );
        }
    }

    /// Whether `scan` answers `file` without opening it: a cloud-only file,
    /// or one read before with the same size and modification time.
    pub fn is_scanned(&self, file: &ListedAudioFile) -> bool {
        if file.cloud_only {
            return true;
        }
        self.load_saved_reads();
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&file.path)
            .is_some_and(|hit| hit.is_for(file))
    }

    /// `scan_audio_file`, but a file whose size and modification time match
    /// its last read isn't opened again, and a cloud-only one is never
    /// opened: its row comes from its path ([`track_from_path`]).
    pub fn scan(&self, file: &ListedAudioFile) -> BackendResult<ScannedTrack> {
        if file.cloud_only {
            return Ok(track_from_path(&file.path, file.len, file.modified, None));
        }
        self.load_saved_reads();
        let lock = || self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = lock().get(&file.path)
            && hit.is_for(file)
        {
            return Ok(hit.track.clone());
        }
        let track = scan_audio_file(&file.path)?;
        lock().insert(
            file.path.clone(),
            CachedScan {
                len: file.len,
                modified: file.modified,
                track: track.clone(),
            },
        );
        self.unsaved_reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(file.path.clone());
        Ok(track)
    }

    /// `compare(a, b)`, remembered between runs while neither file's size
    /// or modification time changes: a copy of a library file is hidden on
    /// every listing, and reading both files at every start is what made it
    /// slow.
    pub fn same_bytes(
        &self,
        a: &ListedAudioFile,
        b: &ListedAudioFile,
        compare: impl FnOnce(&Path, &Path) -> bool,
    ) -> bool {
        self.load_saved_reads();
        let stamps = ((a.len, a.modified), (b.len, b.modified));
        let key = (a.path.clone(), b.path.clone());
        let lock = || self.same_bytes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = lock().get(&key)
            && hit.stamps == stamps
        {
            return hit.same;
        }
        let same = compare(&a.path, &b.path);
        lock().insert(key.clone(), CachedComparison { stamps, same });
        self.unsaved_comparisons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(key);
        same
    }
}

/// The tag reads kept between runs, in the data folder.
const TAG_STORE_FILE: &str = "library_tag_cache.sqlite";

/// A file of saved tag reads (`ScanCache::with_saved_reads`): each file's
/// `ScannedTrack` with the size and modification time it was read at. A
/// library scan reads the tags of these files again and drops them here
/// (`ScanCache::forget_reads`), as it does for files already in the library.
#[derive(Debug)]
struct TagStore {
    conn: Mutex<rusqlite::Connection>,
}

/// One saved read, as stored.
struct TagStoreRow {
    path: String,
    len: i64,
    modified_ns: Option<i64>,
    tags: String,
}

impl TagStoreRow {
    fn new(path: &Path, scan: &CachedScan) -> Option<Self> {
        Some(Self {
            path: path.to_str()?.to_string(),
            len: i64::try_from(scan.len).ok()?,
            modified_ns: scan.modified.and_then(system_time_ns),
            tags: Self::stored_tags(&scan.track)?,
        })
    }

    /// The read as stored: without its path (the row's key) and its empty
    /// fields, about half the size.
    fn stored_tags(track: &ScannedTrack) -> Option<String> {
        let mut value = serde_json::to_value(track).ok()?;
        let fields = value.as_object_mut()?;
        fields.remove("path");
        fields.retain(|_, field| !field.is_null());
        serde_json::to_string(&value).ok()
    }

    /// A stored read back, with its path.
    fn read_tags(path: &str, tags: &str) -> Option<ScannedTrack> {
        let mut value: serde_json::Value = serde_json::from_str(tags).ok()?;
        value
            .as_object_mut()?
            .insert("path".to_string(), serde_json::Value::from(path));
        serde_json::from_value(value).ok()
    }
}

/// One saved comparison, as stored: both files' paths, sizes and
/// modification times, and whether their bytes were the same.
struct ComparisonRow {
    path: String,
    other_path: String,
    len: i64,
    modified_ns: Option<i64>,
    other_len: i64,
    other_modified_ns: Option<i64>,
    same: bool,
}

impl ComparisonRow {
    fn new((path, other_path): &(PathBuf, PathBuf), comparison: &CachedComparison) -> Option<Self> {
        let ((len, modified), (other_len, other_modified)) = comparison.stamps;
        Some(Self {
            path: path.to_str()?.to_string(),
            other_path: other_path.to_str()?.to_string(),
            len: i64::try_from(len).ok()?,
            modified_ns: modified.and_then(system_time_ns),
            other_len: i64::try_from(other_len).ok()?,
            other_modified_ns: other_modified.and_then(system_time_ns),
            same: comparison.same,
        })
    }
}

/// A stored time back: nanoseconds since 1970.
fn time_from_ns(ns: Option<i64>) -> Option<SystemTime> {
    ns.and_then(|ns| u64::try_from(ns).ok())
        .map(|ns| UNIX_EPOCH + Duration::from_nanos(ns))
}

/// Nanoseconds since 1970, for a time that has them.
fn system_time_ns(time: SystemTime) -> Option<i64> {
    i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

impl TagStore {
    fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS file_tags (
              path TEXT PRIMARY KEY,
              len INTEGER NOT NULL,
              modified_ns INTEGER,
              tags TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS file_comparisons (
              path TEXT NOT NULL,
              other_path TEXT NOT NULL,
              len INTEGER NOT NULL,
              modified_ns INTEGER,
              other_len INTEGER NOT NULL,
              other_modified_ns INTEGER,
              same INTEGER NOT NULL,
              PRIMARY KEY (path, other_path)
            );
            "#,
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Every saved read; one that no longer parses is left out (read again).
    fn load(&self) -> rusqlite::Result<Vec<(PathBuf, CachedScan)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT path, len, modified_ns, tags FROM file_tags")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut saved = Vec::new();
        for row in rows {
            let (path, len, modified_ns, tags) = row?;
            let (Ok(len), Some(track)) = (u64::try_from(len), TagStoreRow::read_tags(&path, &tags))
            else {
                continue;
            };
            let modified = time_from_ns(modified_ns);
            saved.push((
                PathBuf::from(path),
                CachedScan {
                    len,
                    modified,
                    track,
                },
            ));
        }
        Ok(saved)
    }

    /// Every saved comparison; one with a size out of range is left out
    /// (compared again).
    fn load_comparisons(&self) -> rusqlite::Result<Vec<((PathBuf, PathBuf), CachedComparison)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT path, other_path, len, modified_ns, other_len, other_modified_ns, same \
             FROM file_comparisons",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, bool>(6)?,
            ))
        })?;
        let mut saved = Vec::new();
        for row in rows {
            let (path, other_path, len, modified_ns, other_len, other_modified_ns, same) = row?;
            let (Ok(len), Ok(other_len)) = (u64::try_from(len), u64::try_from(other_len)) else {
                continue;
            };
            saved.push((
                (PathBuf::from(path), PathBuf::from(other_path)),
                CachedComparison {
                    stamps: (
                        (len, time_from_ns(modified_ns)),
                        (other_len, time_from_ns(other_modified_ns)),
                    ),
                    same,
                },
            ));
        }
        Ok(saved)
    }

    /// Drops the saved reads of `paths`, and the comparisons of those not in
    /// the library.
    fn forget(&self, paths: &HashSet<&Path>) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        {
            let mut tags = tx.prepare("DELETE FROM file_tags WHERE path = ?1")?;
            let mut comparisons = tx.prepare("DELETE FROM file_comparisons WHERE path = ?1")?;
            for path in paths.iter().filter_map(|path| path.to_str()) {
                tags.execute([path])?;
                comparisons.execute([path])?;
            }
        }
        tx.commit()
    }

    fn save_comparisons(&self, rows: &[ComparisonRow]) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO file_comparisons \
                 (path, other_path, len, modified_ns, other_len, other_modified_ns, same) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for row in rows {
                stmt.execute(rusqlite::params![
                    row.path,
                    row.other_path,
                    row.len,
                    row.modified_ns,
                    row.other_len,
                    row.other_modified_ns,
                    row.same
                ])?;
            }
        }
        tx.commit()
    }

    fn save(&self, rows: &[TagStoreRow]) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO file_tags (path, len, modified_ns, tags) \
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for row in rows {
                stmt.execute(rusqlite::params![
                    row.path,
                    row.len,
                    row.modified_ns,
                    row.tags
                ])?;
            }
        }
        tx.commit()
    }
}

/// `found` files `listing` lacks, added in path order. True when one was.
fn add_new_files(listing: &mut Listing, found: Vec<ListedAudioFile>) -> bool {
    let known = listing
        .files
        .iter()
        .map(|file| file.path.as_path())
        .collect::<HashSet<_>>();
    let mut added = found
        .into_iter()
        .filter(|file| !known.contains(file.path.as_path()))
        .collect::<Vec<_>>();
    if added.is_empty() {
        return false;
    }
    added.dedup_by(|a, b| a.path == b.path);
    let mut files = (*listing.files).clone();
    files.extend(added);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.dedup_by(|a, b| a.path == b.path);
    listing.files = Arc::new(files);
    true
}

/// Drops `listing`'s files that are `gone` or in a folder that is. True when
/// one was.
fn drop_gone_files(listing: &mut Listing, gone: &HashSet<PathBuf>) -> bool {
    if !listing
        .files
        .iter()
        .any(|file| is_under_any(&file.path, gone))
    {
        return false;
    }
    let mut files = (*listing.files).clone();
    files.retain(|file| !is_under_any(&file.path, gone));
    listing.files = Arc::new(files);
    true
}

/// Whether `path` is one of `paths` or under one.
fn is_under_any(path: &Path, paths: &HashSet<PathBuf>) -> bool {
    !paths.is_empty() && path.ancestors().any(|above| paths.contains(above))
}

/// A source folder's walk: its audio files, sorted by path, and every folder
/// it went through.
#[derive(Debug, Default)]
struct WalkedListing {
    files: Vec<ListedAudioFile>,
    folders: FolderStamps,
}

/// Walks `root`, the newest folder first at every level, so the files added
/// last are found first; `on_folder` after each folder, with the files found
/// so far. A missing root lists nothing.
fn walk_listing(
    root: &str,
    progress: &mut ListingProgress,
    found_before: usize,
    mut on_folder: impl FnMut(&[ListedAudioFile]),
) -> BackendResult<WalkedListing> {
    let mut walked = WalkedListing::default();
    let root = Path::new(root);
    let Ok(metadata) = std::fs::metadata(root) else {
        return Ok(walked);
    };
    if !metadata.is_dir() {
        return Ok(walked);
    }
    let mut linked = HashSet::new();
    let mut pending = vec![(root.to_path_buf(), metadata.modified().ok())];
    while let Some((folder, modified)) = pending.pop() {
        let mut subfolders = Vec::new();
        // An unreadable folder has nothing in it.
        for entry in folder_entries(&folder, &mut linked)?.unwrap_or_default() {
            match entry {
                FolderEntry::Folder(path, modified) => subfolders.push((path, modified)),
                FolderEntry::Audio(file) => {
                    walked.files.push(file);
                    progress.step(ListingStep::Listing {
                        found: found_before + walked.files.len(),
                    });
                }
            }
        }
        walked.folders.insert(
            folder,
            FolderStamp {
                modified,
                has_subfolders: !subfolders.is_empty(),
            },
        );
        // Oldest first, so the newest is taken next.
        subfolders.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
        pending.extend(subfolders);
        on_folder(&walked.files);
    }
    walked.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(walked)
}

/// The focus check over one source folder.
struct DateCheck<'a> {
    /// The folders and dates of the last look.
    seen: &'a FolderStamps,
    /// The files listed so far.
    known: &'a HashSet<PathBuf>,
    /// `seen` with the dates this check saw.
    folders: FolderStamps,
    /// The files `known` lacks.
    added: Vec<ListedAudioFile>,
    /// The folders this check read, and the files and folders in them.
    read: HashSet<PathBuf>,
    present: HashSet<PathBuf>,
    /// The linked folders followed (see `folder_entries`).
    linked: HashSet<PathBuf>,
}

impl DateCheck<'_> {
    /// Looks into `folder`, dated `modified`. A subfolder the last look
    /// didn't see is walked whole; one whose date changed, or that holds
    /// folders, is looked into; any other has the files it had and is
    /// skipped. An unreadable folder stays as it was.
    fn folder(&mut self, folder: &Path, modified: Option<SystemTime>) -> BackendResult<()> {
        let Some(entries) = folder_entries(folder, &mut self.linked)? else {
            return Ok(());
        };
        let mut has_subfolders = false;
        for entry in entries {
            match entry {
                FolderEntry::Audio(file) => {
                    self.present.insert(file.path.clone());
                    if !self.known.contains(&file.path) {
                        self.added.push(file);
                    }
                }
                FolderEntry::Folder(path, modified) => {
                    has_subfolders = true;
                    self.present.insert(path.clone());
                    match self.seen.get(&path) {
                        None => {
                            let walked = walk_listing(
                                &path.to_string_lossy(),
                                &mut ListingProgress::silent(),
                                0,
                                |_| {},
                            )?;
                            self.added.extend(
                                walked
                                    .files
                                    .into_iter()
                                    .filter(|file| !self.known.contains(&file.path)),
                            );
                            self.folders.extend(walked.folders);
                        }
                        Some(stamp) if stamp.modified != modified || stamp.has_subfolders => {
                            self.folder(&path, modified)?;
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        self.read.insert(folder.to_path_buf());
        self.folders.insert(
            folder.to_path_buf(),
            FolderStamp {
                modified,
                has_subfolders,
            },
        );
        Ok(())
    }

    /// The known files and folders that weren't in a folder this check read.
    /// Each is looked up first: an entry can also be missing from the read
    /// because it couldn't be read, or a linked folder because another link
    /// to it was followed.
    fn gone(&self) -> HashSet<PathBuf> {
        self.known
            .iter()
            .chain(self.seen.keys())
            .filter(|path| {
                path.parent()
                    .is_some_and(|parent| self.read.contains(parent))
                    && !self.present.contains(*path)
                    && matches!(path.try_exists(), Ok(false))
            })
            .cloned()
            .collect()
    }
}

enum FolderEntry {
    /// A folder, with its date.
    Folder(PathBuf, Option<SystemTime>),
    Audio(ListedAudioFile),
}

/// `folder`'s audio files and folders, from one read of the folder: on
/// Windows that read gives each entry's size and dates, so a network folder
/// costs no request per file. A linked folder is followed once, and never
/// when it leads back above `folder` (`linked` holds the ones followed). None
/// for an unreadable folder; an entry gone since the read is left out.
fn folder_entries(
    folder: &Path,
    linked: &mut HashSet<PathBuf>,
) -> BackendResult<Option<Vec<FolderEntry>>> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    let mut here = None;
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let is_link = file_type.is_symlink();
        let metadata = if is_link {
            std::fs::metadata(&path)
        } else {
            entry.metadata()
        };
        let metadata = match metadata {
            Ok(metadata) => metadata,
            // A dangling link, or moved or deleted since the folder was read.
            Err(_) if is_link => continue,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(BackendError::Io(std::io::Error::new(
                    err.kind(),
                    format!("failed to read file metadata for {}: {err}", path.display()),
                )));
            }
        };
        if metadata.is_dir() {
            if is_link {
                let here = here.get_or_insert_with(|| {
                    std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
                });
                let Ok(target) = std::fs::canonicalize(&path) else {
                    continue;
                };
                if here.starts_with(&target) || !linked.insert(target) {
                    continue;
                }
            }
            entries.push(FolderEntry::Folder(path, metadata.modified().ok()));
        } else if metadata.is_file() && is_library_audio_file(&path) {
            entries.push(FolderEntry::Audio(ListedAudioFile {
                len: metadata.len(),
                modified: metadata.modified().ok(),
                cloud_only: is_cloud_only(&metadata),
                path,
            }));
        }
    }
    Ok(Some(entries))
}

impl ScannedTrack {
    /// The earlier of the file's creation and modification time. Unzipping
    /// keeps the archive's modification time but stamps creation as "now",
    /// while a later tag edit bumps modification, so the earlier one is the
    /// closest the file itself gets to a release date.
    pub fn file_timestamp(&self) -> Option<i64> {
        earliest_file_time(self.file_created_at, self.file_modified_at)
    }
}

/// The earlier of two optional Unix-second timestamps.
fn earliest_file_time(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A file timestamp as Unix seconds, or None when the OS doesn't provide it.
pub fn file_time_secs(time: std::io::Result<SystemTime>) -> Option<i64> {
    let dur = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(dur.as_secs()).ok()
}

/// Read tags and file facts for one audio file -- the per-file step of
/// `scan_audio_files`, also used to index audio already sitting on a USB.
pub fn scan_audio_file(path: &Path) -> BackendResult<ScannedTrack> {
    let metadata = read_file_metadata(path)?;
    let from_path = track_from_path(
        path,
        metadata.len(),
        metadata.modified().ok(),
        metadata.created().ok(),
    );
    let meta = read_embedded_metadata(path);

    Ok(ScannedTrack {
        title: meta.title.unwrap_or(from_path.title),
        artist: meta.artist.unwrap_or(from_path.artist),
        album: meta.album.or(from_path.album),
        track_number: meta.track_number.or(from_path.track_number),
        tonality: meta.tonality,
        sample_rate_hz: meta.sample_rate_hz,
        bit_depth: meta.bit_depth,
        bitrate_kbps: meta.bitrate_kbps,
        wav_extensible_kind: read_wav_extensible_kind(path),
        disc_number: meta.disc_number,
        subtitle: meta.subtitle,
        comment: meta.comment,
        isrc: meta.isrc,
        release_year: meta.release_year,
        release_date: meta.release_date,
        recorded_date: meta.recorded_date,
        genre: meta.genre,
        ..from_path
    })
}

/// What a file's path and metadata say without opening it: the name-based
/// artist, title, album and track number a file without tags gets.
fn track_from_path(
    path: &Path,
    len: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
) -> ScannedTrack {
    let (artist, title) = infer_artist_title(path);
    ScannedTrack {
        path: path.to_string_lossy().to_string(),
        title,
        artist,
        album: infer_album_from_path(path),
        track_number: infer_track_number_from_name(
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        ),
        tonality: None,
        file_size_bytes: i64::try_from(len).ok(),
        file_modified_at: modified.and_then(|time| file_time_secs(Ok(time))),
        file_created_at: created.and_then(|time| file_time_secs(Ok(time))),
        format_ext: recorded_format_ext(path),
        sample_rate_hz: None,
        bit_depth: None,
        bitrate_kbps: None,
        wav_extensible_kind: None,
        disc_number: None,
        subtitle: None,
        comment: None,
        isrc: None,
        release_year: None,
        release_date: None,
        recorded_date: None,
        genre: None,
    }
}

/// Detects a WAVE_FORMAT_EXTENSIBLE issue for `.wav`/`.wave` files only -
/// `lofty`'s properties don't expose the raw format tag, so this parses the
/// RIFF `fmt ` chunk directly. Other formats don't have this issue.
fn read_wav_extensible_kind(path: &Path) -> Option<WavFormatIssue> {
    if AudioFormat::of_path(path) != Some(AudioFormat::Wav) {
        return None;
    }
    detect_wav_format_issue(path)
}

fn infer_artist_title(path: &Path) -> (String, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Title");

    if let Some((artist, title)) = stem.split_once(" - ") {
        let artist = artist.trim();
        let title = title.trim();

        if !artist.is_empty() && !title.is_empty() {
            return (artist.to_string(), title.to_string());
        }
    }

    // No artist, as rekordbox leaves an untagged file: the track lists show
    // the placeholder in the user's language, export names the folder.
    (String::new(), stem.trim().to_string())
}

fn is_audio_path(path: &Path) -> bool {
    !is_apple_double(path) && format_ext_of(path).is_some_and(|ext| is_library_extension(&ext))
}

/// A file the library takes: a supported audio extension and not an MP4 video.
/// Shared by the folder scan and the external-library imports.
pub(crate) fn is_library_audio_file(path: &Path) -> bool {
    is_audio_path(path) && !is_video_file(path)
}

/// A `.mp4` that carries a video track (a downloaded clip, not an AAC audio
/// file) -- the library leaves those out.
fn is_video_file(path: &Path) -> bool {
    AudioFormat::of_path(path) == Some(AudioFormat::Mp4)
        && File::open(path).is_ok_and(|mut file| mp4_has_video_track(&mut file))
}

/// Walks the MP4 box tree (moov > trak > mdia > hdlr) looking for a track
/// whose handler type is `vide`. Only box headers and the few handler bytes
/// are read, so a large file costs a handful of small reads.
fn mp4_has_video_track<R: Read + Seek>(reader: &mut R) -> bool {
    let Ok(file_end) = reader.seek(SeekFrom::End(0)) else {
        return false;
    };
    let Some(moov) = find_mp4_box(reader, 0, file_end, b"moov") else {
        return false;
    };
    let mut pos = moov.0;
    while let Some((trak_start, trak_end)) = find_mp4_box(reader, pos, moov.1, b"trak") {
        pos = trak_end;
        let handler = find_mp4_box(reader, trak_start, trak_end, b"mdia")
            .and_then(|(start, end)| find_mp4_box(reader, start, end, b"hdlr"))
            .and_then(|(start, _)| {
                // hdlr payload: version/flags (4), pre_defined (4), handler_type (4).
                let mut handler = [0u8; 4];
                reader.seek(SeekFrom::Start(start + 8)).ok()?;
                reader.read_exact(&mut handler).ok()?;
                Some(handler)
            });
        if handler == Some(*b"vide") {
            return true;
        }
    }
    false
}

/// The payload range (start, end) of the first `kind` box among the sibling
/// boxes in `start..end`.
fn find_mp4_box<R: Read + Seek>(
    reader: &mut R,
    mut pos: u64,
    end: u64,
    kind: &[u8; 4],
) -> Option<(u64, u64)> {
    const MAX_SIBLINGS: usize = 4096;
    for _ in 0..MAX_SIBLINGS {
        if pos.checked_add(8)? > end {
            return None;
        }
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let mut header = [0u8; 8];
        reader.read_exact(&mut header).ok()?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let (payload_start, box_end) = match size32 {
            // Box runs to the end of its parent.
            0 => (pos + 8, end),
            // 64-bit size follows the type.
            1 => {
                let mut large = [0u8; 8];
                reader.read_exact(&mut large).ok()?;
                (pos + 16, pos.checked_add(u64::from_be_bytes(large))?)
            }
            size => (pos + 8, pos.checked_add(u64::from(size))?),
        };
        if box_end <= pos || box_end > end || payload_start > box_end {
            return None;
        }
        if &header[4..8] == kind {
            return Some((payload_start, box_end));
        }
        pos = box_end;
    }
    None
}

/// The text of an ID3v2 `TXXX` frame named "DATE" or "YEAR", which some
/// taggers write Vorbis-style. lofty leaves user frames with a four-character
/// name out of the tag it hands over, so this reads the file's ID3v2 tag
/// itself.
fn read_id3v2_user_date(path: &Path) -> Option<String> {
    let ext = format_ext_of(path)?;
    let mut file = File::open(path).ok()?;
    let options = ParseOptions::new().read_properties(false);
    let date = |tag: Option<&Id3v2Tag>| {
        let tag = tag?;
        ["DATE", "YEAR"]
            .into_iter()
            .find_map(|name| clean_tag_text(tag.get_user_text(name)))
    };
    match ext.as_str() {
        "mp3" => date(MpegFile::read_from(&mut file, options).ok()?.id3v2()),
        "aif" | "aiff" => date(AiffFile::read_from(&mut file, options).ok()?.id3v2()),
        "wav" => date(WavFile::read_from(&mut file, options).ok()?.id3v2()),
        _ => None,
    }
}

/// The file's tags and audio properties, from one parse of the file.
fn read_embedded_metadata(path: &Path) -> EmbeddedMetadata {
    let tagged = match read_from_path(path) {
        Ok(file) => file,
        Err(_) => return EmbeddedMetadata::default(),
    };
    let props = tagged.properties();
    let mut out = EmbeddedMetadata {
        sample_rate_hz: props.sample_rate(),
        bit_depth: props.bit_depth(),
        bitrate_kbps: props.audio_bitrate(),
        ..EmbeddedMetadata::default()
    };

    let tags = tagged.tags();
    if tags.is_empty() {
        return out;
    }

    for tag in tags {
        if out.title.is_none() {
            out.title = clean_tag_text(tag.title().as_deref());
        }
        if out.artist.is_none() {
            out.artist = clean_tag_text(tag.artist().as_deref());
        }
        if out.album.is_none() {
            out.album = clean_tag_text(tag.album().as_deref());
        }
        if out.track_number.is_none() {
            out.track_number = tag.track().filter(|v| *v > 0);
        }
        if out.tonality.is_none() {
            out.tonality = tag_item_text(tag, ItemKey::InitialKey);
        }
        if out.disc_number.is_none() {
            out.disc_number = tag.disk().filter(|v| *v > 0);
        }
        if out.subtitle.is_none() {
            out.subtitle = tag_item_text(tag, ItemKey::TrackSubtitle);
        }
        if out.comment.is_none() {
            out.comment = tag_item_text(tag, ItemKey::Comment);
        }
        if out.isrc.is_none() {
            out.isrc = tag_item_text(tag, ItemKey::Isrc);
        }
        if out.release_year.is_none() {
            out.release_year = tag_year(tag).or_else(|| {
                tag_item_text(tag, ItemKey::Year)
                    .as_deref()
                    .and_then(normalize_tag_date)
                    .and_then(|date| year_of_tag_date(&date))
            });
        }
        if out.release_date.is_none() {
            out.release_date = tag_date(tag, ItemKey::ReleaseDate)
                .or_else(|| tag_date(tag, ItemKey::OriginalReleaseDate));
        }
        if out.recorded_date.is_none() {
            out.recorded_date = tag_date(tag, ItemKey::RecordingDate);
        }
        if out.genre.is_none() {
            out.genre = clean_tag_text(tag.genre().as_deref());
        }
    }
    if out.release_date.is_none() && out.recorded_date.is_none() {
        out.recorded_date = read_id3v2_user_date(path)
            .as_deref()
            .and_then(normalize_tag_date);
    }
    // A date the year tag reader couldn't parse ("18.10.2009") still names
    // the year.
    if out.release_year.is_none() {
        out.release_year = [&out.release_date, &out.recorded_date]
            .into_iter()
            .flatten()
            .find_map(|date| year_of_tag_date(date));
    }

    out
}

fn infer_album_from_path(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let parent_name = parent
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(crate::utils::non_blank)?;

    if let Some(cleaned) = strip_format_suffix_from_album_name(parent_name) {
        return Some(cleaned);
    }

    if is_format_folder_name(parent_name) {
        let grandparent_name = parent
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .and_then(crate::utils::non_blank)?;
        return Some(grandparent_name.to_string());
    }

    Some(parent_name.to_string())
}

fn strip_format_suffix_from_album_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    let lowered = trimmed.to_ascii_lowercase();
    let suffixes = [
        " flacs", " mp3s", " flac", " mp3", " wav", " aiff", " aif", " m4a", " aac",
    ];

    for suffix in suffixes {
        if lowered.ends_with(suffix) {
            let cut = trimmed.len().saturating_sub(suffix.len());
            let candidate = trimmed[..cut].trim_end_matches([' ', '-', '_']).trim();
            if !candidate.is_empty() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

fn clean_tag_text(value: Option<&str>) -> Option<String> {
    value
        .and_then(crate::utils::non_blank)
        .map(ToString::to_string)
}

fn tag_item_text(tag: &Tag, key: ItemKey) -> Option<String> {
    clean_tag_text(tag.get_string(key))
}

/// The year tag (or, without one, the recording date) when it starts with four
/// digits after any leading whitespace, as lofty's own `year()` read it before
/// 0.25 replaced it with a date accessor that prefers the recording date.
fn tag_year(tag: &Tag) -> Option<u32> {
    let raw = tag
        .get_string(ItemKey::Year)
        .or_else(|| tag.get_string(ItemKey::RecordingDate))?
        .trim_start();
    let digits = raw.bytes().take_while(u8::is_ascii_digit).count();
    if digits < 4 {
        return None;
    }
    year_of_tag_date(raw)
}

/// A date tag as `YYYY-MM-DD`, `YYYY-MM` or `YYYY`, which is what export
/// expects ([`normalize_tag_date`]).
fn tag_date(tag: &Tag, key: ItemKey) -> Option<String> {
    tag_item_text(tag, key)
        .as_deref()
        .and_then(normalize_tag_date)
}

/// A date tag in the form export reads: a value starting with an ISO date
/// (`2009`, `2009-10`, `2009-10-18`, `2009-10-18T12:00`) is kept as it is;
/// `2009/10/18` and day-first dates (`18.10.2009`, `18-10-2009`) become
/// `2009-10-18`; `10.2009` becomes `2009-10`. A slash date with the year last
/// is month-first or day-first by convention, so unless one part is over 12
/// only its year is kept. Anything else with a single four-digit number
/// keeps just that year.
fn normalize_tag_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let iso_prefix = |s: &str| {
        let b = s.as_bytes();
        let digits =
            |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
        digits(0..4)
            && (b.len() == 4
                || (b[4] == b'-'
                    && digits(5..7)
                    && (b.len() == 7 || (b.get(7) == Some(&b'-') && digits(8..10)))))
    };
    if iso_prefix(raw) {
        return Some(raw.to_string());
    }
    let parts: Vec<&str> = raw
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .collect();
    let num = |s: &str| s.parse::<u32>().ok();
    let date = |y: u32, m: u32, d: u32| {
        chrono::NaiveDate::from_ymd_opt(i32::try_from(y).ok()?, m, d)
            .map(|date| date.format("%Y-%m-%d").to_string())
    };
    let year_only = |y: &str| Some(y.to_string());
    match parts.as_slice() {
        [y, m, d] if y.len() == 4 => date(num(y)?, num(m)?, num(d)?).or_else(|| year_only(y)),
        [a, b, y] if y.len() == 4 && a.len() <= 2 && b.len() <= 2 => {
            let (a, b, year) = (num(a)?, num(b)?, num(y)?);
            let day_first = !raw.contains('/') || a > 12;
            let month_first = raw.contains('/') && b > 12;
            if day_first {
                date(year, b, a).or_else(|| year_only(y))
            } else if month_first {
                date(year, a, b).or_else(|| year_only(y))
            } else {
                year_only(y)
            }
        }
        [m, y] if y.len() == 4 && m.len() <= 2 => match num(m)? {
            month @ 1..=12 => Some(format!("{y}-{month:02}")),
            _ => year_only(y),
        },
        _ => {
            let mut years = parts.iter().filter(|p| p.len() == 4);
            match (years.next(), years.next()) {
                (Some(y), None) => year_only(y),
                _ => None,
            }
        }
    }
}

fn year_of_tag_date(date: &str) -> Option<u32> {
    date.get(..4)?.parse::<u32>().ok().filter(|year| *year > 0)
}

fn read_file_metadata(path: &Path) -> BackendResult<std::fs::Metadata> {
    std::fs::metadata(path).map_err(|err| {
        BackendError::Io(std::io::Error::new(
            err.kind(),
            format!("failed to read file metadata for {}: {err}", path.display()),
        ))
    })
}

pub(crate) fn infer_track_number_from_name(name: &str) -> Option<u32> {
    let mut digits = String::new();
    for ch in name.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
            if digits.len() >= 3 {
                break;
            }
            continue;
        }
        if !digits.is_empty() {
            break;
        }
        if ch.is_ascii_whitespace() || ch == '-' || ch == '_' || ch == '.' {
            continue;
        }
        return None;
    }

    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok().filter(|v| *v > 0)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    fn mp4_trak(handler: &[u8; 4]) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(handler);
        hdlr.extend_from_slice(&[0u8; 12]);
        mp4_box(b"trak", &mp4_box(b"mdia", &mp4_box(b"hdlr", &hdlr)))
    }

    fn mp4_file(handlers: &[&[u8; 4]]) -> Vec<u8> {
        let traks = handlers
            .iter()
            .flat_map(|h| mp4_trak(h))
            .collect::<Vec<_>>();
        let mut out = mp4_box(b"ftyp", b"isom\0\0\0\0");
        out.extend(mp4_box(b"mdat", &[0u8; 64]));
        out.extend(mp4_box(b"moov", &traks));
        out
    }

    #[test]
    fn mp4_with_a_video_track_is_detected() {
        assert!(super::mp4_has_video_track(&mut Cursor::new(mp4_file(&[
            b"vide", b"soun"
        ]))));
        assert!(super::mp4_has_video_track(&mut Cursor::new(mp4_file(&[
            b"soun", b"vide"
        ]))));
    }

    #[test]
    fn audio_only_or_malformed_mp4_is_not_video() {
        assert!(!super::mp4_has_video_track(&mut Cursor::new(mp4_file(&[
            b"soun"
        ]))));
        assert!(!super::mp4_has_video_track(&mut Cursor::new(
            b"not an mp4 at all".to_vec()
        )));
        // A box claiming to run past the end of the file.
        let mut truncated = mp4_file(&[b"vide"]);
        truncated.truncate(truncated.len() - 10);
        assert!(!super::mp4_has_video_track(&mut Cursor::new(truncated)));
    }

    #[test]
    fn scan_leaves_out_mp4_videos_but_keeps_audio_mp4() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("clip.mp4"), mp4_file(&[b"vide", b"soun"])).unwrap();
        std::fs::write(dir.path().join("song.mp4"), mp4_file(&[b"soun"])).unwrap();
        let tracks = scan_audio_files(&[dir.path().to_string_lossy().to_string()]).expect("scan");
        let names = tracks
            .iter()
            .map(|t| {
                std::path::Path::new(&t.path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["song.mp4".to_string()]);
    }

    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// Walks `roots` and reads every audio file's tags, as a scan does for
    /// files new to the library.
    fn scan_audio_files(roots: &[String]) -> BackendResult<Vec<ScannedTrack>> {
        let mut tracks = Vec::new();
        for root in roots {
            for file in walk_listing(root, &mut ListingProgress::silent(), 0, |_| {})?.files {
                tracks.push(scan_audio_file(&file.path)?);
            }
        }
        Ok(tracks)
    }

    // --- infer_artist_title ---

    #[test]
    fn infer_artist_title_dash_separated() {
        let (artist, title) = infer_artist_title(Path::new("/music/DJ Lantern - Midnight.mp3"));
        assert_eq!(artist, "DJ Lantern");
        assert_eq!(title, "Midnight");
    }

    #[test]
    fn infer_artist_title_multiple_dashes_uses_first() {
        // split_once splits on the first " - " only
        let (artist, title) = infer_artist_title(Path::new("/music/Artist - Title - Remix.mp3"));
        assert_eq!(artist, "Artist");
        assert_eq!(title, "Title - Remix");
    }

    #[test]
    fn infer_artist_title_no_dash_fallback() {
        let (artist, title) = infer_artist_title(Path::new("/music/just_a_track.mp3"));
        assert_eq!(artist, "");
        assert_eq!(title, "just_a_track");
    }

    #[test]
    fn infer_artist_title_dash_but_empty_artist() {
        // " - Title" → split_once gives ("", "Title"), empty artist → fallback
        let (artist, title) = infer_artist_title(Path::new("/music/ - Title.mp3"));
        assert_eq!(artist, "");
        // Fallback uses the full stem trimmed
        assert_eq!(title, "- Title");
    }

    #[test]
    fn infer_artist_title_whitespace_around_dash() {
        let (artist, title) =
            infer_artist_title(Path::new("/music/  Demo Artist  -  Demo Title  .flac"));
        assert_eq!(artist, "Demo Artist");
        assert_eq!(title, "Demo Title");
    }

    // --- infer_track_number_from_name ---

    #[test]
    fn track_number_leading_digits() {
        assert_eq!(infer_track_number_from_name("01 Artist - Title"), Some(1));
        assert_eq!(infer_track_number_from_name("12 Track"), Some(12));
    }

    #[test]
    fn track_number_leading_zeros() {
        assert_eq!(infer_track_number_from_name("001 Track"), Some(1));
    }

    #[test]
    fn track_number_three_digit_cap() {
        // Stops collecting at 3 digits
        assert_eq!(infer_track_number_from_name("123456 Track"), Some(123));
    }

    #[test]
    fn track_number_no_digits() {
        assert_eq!(infer_track_number_from_name("Track Title"), None);
    }

    #[test]
    fn track_number_zero_returns_none() {
        // filter(|v| *v > 0) should reject 0
        assert_eq!(infer_track_number_from_name("00 Track"), None);
    }

    #[test]
    fn track_number_empty_string() {
        assert_eq!(infer_track_number_from_name(""), None);
    }

    #[test]
    fn track_number_digits_after_letters_rejected() {
        // Non-separator non-digit before any digits → None
        assert_eq!(infer_track_number_from_name("Track 01"), None);
    }

    #[test]
    fn track_number_with_separators_before_digits() {
        assert_eq!(infer_track_number_from_name("- 05 Track"), Some(5));
        assert_eq!(infer_track_number_from_name("_03_Track"), Some(3));
        assert_eq!(infer_track_number_from_name(".7 Track"), Some(7));
    }

    // --- infer_album_from_path ---

    #[test]
    fn album_from_parent_directory() {
        assert_eq!(
            infer_album_from_path(Path::new("/music/My Album/track.mp3")),
            Some("My Album".to_string())
        );
    }

    #[test]
    fn album_from_root_path() {
        // Root has no file_name component
        assert_eq!(infer_album_from_path(Path::new("/track.mp3")), None);
    }

    #[test]
    fn album_bare_filename() {
        // No parent directory context
        assert_eq!(infer_album_from_path(Path::new("track.mp3")), None);
    }

    #[test]
    fn album_strips_format_suffixes() {
        assert_eq!(
            infer_album_from_path(Path::new("/music/Compilation Disc B FLACs/track.flac")),
            Some("Compilation Disc B".to_string())
        );
        assert_eq!(
            infer_album_from_path(Path::new("/music/Compilation Disc B Mp3s/track.mp3")),
            Some("Compilation Disc B".to_string())
        );
    }

    #[test]
    fn album_uses_grandparent_for_format_only_folder() {
        assert_eq!(
            infer_album_from_path(Path::new("/music/Example Anthology/FLAC/track.flac")),
            Some("Example Anthology".to_string())
        );
    }

    // --- is_audio_path ---

    #[test]
    fn is_audio_all_supported_extensions() {
        for ext in [
            "mp3", "flac", "aif", "aiff", "wav", "wave", "aac", "m4a", "ogg", "opus", "mp4", "m4p",
        ] {
            let path = PathBuf::from(format!("/music/track.{ext}"));
            assert!(is_audio_path(&path), "expected {ext} to be audio");
        }
    }

    #[test]
    fn is_audio_case_insensitive() {
        assert!(is_audio_path(Path::new("/music/track.MP3")));
        assert!(is_audio_path(Path::new("/music/track.FlAc")));
        assert!(is_audio_path(Path::new("/music/track.WAV")));
    }

    #[test]
    fn is_audio_rejects_non_audio() {
        assert!(!is_audio_path(Path::new("/music/readme.txt")));
        assert!(!is_audio_path(Path::new("/music/cover.jpg")));
        assert!(!is_audio_path(Path::new("/music/data.pdf")));
        assert!(!is_audio_path(Path::new("/music/._track.flac")));
        assert!(!is_audio_path(Path::new("/music/._track.mp3")));
    }

    #[test]
    fn is_audio_no_extension() {
        assert!(!is_audio_path(Path::new("/music/track")));
    }

    // --- scan_audio_files ---

    #[test]
    fn scan_skips_missing_roots() {
        let result = scan_audio_files(&["/nonexistent/path/12345".to_string()]);
        assert!(result.is_ok());
        assert!(result.unwrap().is_empty());
    }

    #[test]
    fn scan_skips_non_audio_files() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("readme.txt"), "hello").unwrap();
        fs::write(dir.path().join("cover.jpg"), [0xFF, 0xD8]).unwrap();

        let result = scan_audio_files(&[dir.path().to_string_lossy().to_string()]).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn a_cloud_only_file_is_listed_from_its_path_without_opening_it() {
        // Opening one would download it: the file not existing proves it isn't.
        let file = ListedAudioFile {
            path: PathBuf::from("/music/Night Album/DJ Lantern - Midnight.mp3"),
            len: 4_000_000,
            modified: None,
            cloud_only: true,
        };
        let track = ScanCache::default().scan(&file).unwrap();
        assert_eq!(track.artist, "DJ Lantern");
        assert_eq!(track.title, "Midnight");
        assert_eq!(track.album.as_deref(), Some("Night Album"));
        assert_eq!(track.file_size_bytes, Some(4_000_000));
        assert_eq!(track.format_ext.as_deref(), Some("mp3"));
        assert_eq!(track.sample_rate_hz, None);
    }

    #[test]
    fn a_listing_shows_only_once_it_has_taken_a_while() {
        let steps = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&steps);
        let sink: ListingSink = Arc::new(move |_: &str, step| seen.lock().unwrap().push(step));

        // A quick listing: nothing, not even its end.
        {
            let mut quick = ListingProgress::new(Some(Arc::clone(&sink)));
            quick.step(ListingStep::Listing { found: 1 });
        }
        assert!(steps.lock().unwrap().is_empty());

        // A slow one: started, its step, and its end.
        {
            let mut slow = ListingProgress::new(Some(sink));
            slow.started_at -= LISTING_SHOW_AFTER;
            slow.step(ListingStep::ReadingTags { done: 0, total: 2 });
            // Too soon after the last shown step.
            slow.step(ListingStep::ReadingTags { done: 1, total: 2 });
        }
        assert_eq!(
            *steps.lock().unwrap(),
            vec![
                ListingStep::Started,
                ListingStep::ReadingTags { done: 0, total: 2 },
                ListingStep::Finished,
            ]
        );
    }

    #[test]
    fn read_file_metadata_reports_path_context() {
        let missing = Path::new("/definitely/not/here/track.mp3");
        let err = read_file_metadata(missing).expect_err("missing file should fail");
        let message = err.english();
        assert!(
            message.contains("failed to read file metadata for /definitely/not/here/track.mp3"),
            "error should include file path context, got: {message}"
        );
    }

    fn make_minimal_wav() -> Vec<u8> {
        let sample_rate: u32 = 44_100;
        let num_samples: u32 = 4_410; // ~100ms
        let data_len = num_samples * 2; // 16-bit mono
        let riff_len = 36 + data_len;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_len.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
        out.extend_from_slice(&2u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.resize(44 + data_len as usize, 0); // silence
        out
    }

    fn make_minimal_wav_extensible(sub_format_tag: u16) -> Vec<u8> {
        let sample_rate: u32 = 44_100;
        let num_samples: u32 = 4_410; // ~100ms
        let data_len = num_samples * 2; // 16-bit mono
        let fmt_len: u32 = 40;
        let riff_len = 12 + 8 + fmt_len + 8 + data_len - 8;
        let mut out = Vec::with_capacity(12 + 8 + fmt_len as usize + 8 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_len.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&fmt_len.to_le_bytes());
        out.extend_from_slice(&0xFFFEu16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
        out.extend_from_slice(&2u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        out.extend_from_slice(&16u16.to_le_bytes()); // validBitsPerSample
        out.extend_from_slice(&0x4u32.to_le_bytes()); // channel mask (front center)
        // SubFormat GUID: sub_format_tag as Data1's low word, then the
        // standard KSDATAFORMAT tail (...-0000-0010-8000-00AA00389B71).
        out.extend_from_slice(&sub_format_tag.to_le_bytes());
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x10, 0x00]);
        out.extend_from_slice(&[0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.resize(out.len() + data_len as usize, 0); // silence
        out
    }

    #[test]
    fn scan_detects_wav_extensible_kind() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("plain.wav"), make_minimal_wav()).unwrap();
        fs::write(
            dir.path().join("extensible_pcm.wav"),
            make_minimal_wav_extensible(1),
        )
        .unwrap();
        fs::write(
            dir.path().join("extensible_other.wav"),
            make_minimal_wav_extensible(0x0006),
        )
        .unwrap();

        let result = scan_audio_files(&[dir.path().to_string_lossy().to_string()]).unwrap();
        assert_eq!(result.len(), 3);

        let by_name = |name: &str| {
            result
                .iter()
                .find(|t| t.path.ends_with(name))
                .unwrap_or_else(|| panic!("missing scanned track {name}"))
        };

        assert_eq!(by_name("plain.wav").wav_extensible_kind, None);
        assert_eq!(
            by_name("extensible_pcm.wav").wav_extensible_kind,
            Some(WavFormatIssue::ExtensiblePcm)
        );
        assert_eq!(
            by_name("extensible_other.wav").wav_extensible_kind,
            Some(WavFormatIssue::ExtensibleOther)
        );
    }

    #[test]
    fn cached_scan_rereads_only_new_or_changed_files() {
        let dir = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        let path = dir.path().join("a.wav");
        fs::write(&path, make_minimal_wav_extensible(1)).unwrap();
        let cache = ScanCache::default();
        let kind = |tracks: &[ScannedTrack]| {
            tracks
                .iter()
                .find(|t| t.path.ends_with("a.wav"))
                .and_then(|t| t.wav_extensible_kind)
        };
        let scan_audio_files_cached = |roots: &[String], cache: &ScanCache| {
            cache.forget_listings(roots);
            cache
                .relist(roots, &mut ListingProgress::silent())?
                .iter()
                .map(|file| cache.scan(file))
                .collect::<BackendResult<Vec<_>>>()
        };
        let is_scanned = |cache: &ScanCache| {
            cache.forget_listings(&roots);
            cache
                .relist(&roots, &mut ListingProgress::silent())
                .unwrap()
                .iter()
                .map(|file| cache.is_scanned(file))
                .collect::<Vec<_>>()
        };
        assert_eq!(is_scanned(&cache), [false]);
        let first = scan_audio_files_cached(&roots, &cache).unwrap();
        assert_eq!(kind(&first), Some(WavFormatIssue::ExtensiblePcm));
        assert_eq!(is_scanned(&cache), [true]);

        // Same size and modification time: the cached result, file not reread.
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, make_minimal_wav_extensible(0x0006)).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let unchanged = scan_audio_files_cached(&roots, &cache).unwrap();
        assert_eq!(kind(&unchanged), Some(WavFormatIssue::ExtensiblePcm));

        // A newer modification time: read again. A new file: read.
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified + std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(is_scanned(&cache), [false]);
        fs::write(dir.path().join("b.wav"), make_minimal_wav()).unwrap();
        let changed = scan_audio_files_cached(&roots, &cache).unwrap();
        assert_eq!(kind(&changed), Some(WavFormatIssue::ExtensibleOther));
        assert_eq!(changed.len(), 2);
    }

    #[test]
    fn tag_reads_are_kept_for_the_next_run_until_the_file_changes() {
        let dir = tempdir().unwrap();
        let data = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        let path = dir.path().join("a.wav");
        fs::write(&path, make_minimal_wav_extensible(1)).unwrap();
        let listed = |cache: &ScanCache| {
            cache
                .relist(&roots, &mut ListingProgress::silent())
                .unwrap()
        };

        let first_run = ScanCache::with_saved_reads(data.path());
        let file = listed(&first_run).remove(0);
        assert!(!first_run.is_scanned(&file));
        let read = first_run.scan(&file).unwrap();
        first_run.save_new_reads();
        drop(first_run);

        // The next run has the read without opening the file.
        let next_run = ScanCache::with_saved_reads(data.path());
        let file = listed(&next_run).remove(0);
        assert!(next_run.is_scanned(&file));
        let saved = next_run.scan(&file).unwrap();
        assert_eq!(saved.title, read.title);
        assert_eq!(
            saved.wav_extensible_kind,
            Some(WavFormatIssue::ExtensiblePcm)
        );

        // A changed file is read again.
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified + Duration::from_secs(5))
            .unwrap();
        let changed_run = ScanCache::with_saved_reads(data.path());
        assert!(!changed_run.is_scanned(&listed(&changed_run)[0]));
        drop(changed_run);

        // A file a library scan took in is read from its library row: its
        // saved read is dropped, for this run and the next.
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let scanning_run = ScanCache::with_saved_reads(data.path());
        let file = listed(&scanning_run).remove(0);
        assert!(scanning_run.is_scanned(&file));
        scanning_run.forget_reads([path.as_path()]);
        assert!(!scanning_run.is_scanned(&file));
        drop(scanning_run);
        let after_scan = ScanCache::with_saved_reads(data.path());
        assert!(!after_scan.is_scanned(&listed(&after_scan)[0]));
    }

    #[test]
    fn file_comparisons_are_kept_for_the_next_run_until_a_file_changes() {
        let dir = tempdir().unwrap();
        let data = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        let kept = dir.path().join("a.wav");
        let copy = dir.path().join("b.wav");
        fs::write(&kept, make_minimal_wav()).unwrap();
        fs::write(&copy, make_minimal_wav()).unwrap();
        let listed = |cache: &ScanCache| {
            let mut files = cache
                .relist(&roots, &mut ListingProgress::silent())
                .unwrap()
                .to_vec();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            (files.remove(1), files.remove(0))
        };
        // Whether `same_bytes` compared the files, and its answer.
        let compare = |cache: &ScanCache| {
            let (copy, kept) = listed(cache);
            let mut compared = false;
            let same = cache.same_bytes(&copy, &kept, |a, b| {
                compared = true;
                fs::read(a).unwrap() == fs::read(b).unwrap()
            });
            (compared, same)
        };

        let first_run = ScanCache::with_saved_reads(data.path());
        assert_eq!(compare(&first_run), (true, true));
        first_run.save_new_reads();
        drop(first_run);

        // The next run knows the answer without opening either file.
        let next_run = ScanCache::with_saved_reads(data.path());
        assert_eq!(compare(&next_run), (false, true));
        drop(next_run);

        // A changed file is compared again.
        let modified = fs::metadata(&kept).unwrap().modified().unwrap();
        fs::File::options()
            .write(true)
            .open(&kept)
            .unwrap()
            .set_modified(modified + Duration::from_secs(5))
            .unwrap();
        let changed_run = ScanCache::with_saved_reads(data.path());
        assert_eq!(compare(&changed_run), (true, true));
        changed_run.save_new_reads();
        drop(changed_run);

        // A copy a library scan took in is a recorded copy of its track: its
        // comparisons are dropped, for this run and the next.
        let scanning_run = ScanCache::with_saved_reads(data.path());
        assert_eq!(compare(&scanning_run), (false, true));
        scanning_run.forget_reads([copy.as_path()]);
        assert_eq!(compare(&scanning_run), (true, true));
        drop(scanning_run);
        let after_scan = ScanCache::with_saved_reads(data.path());
        assert_eq!(compare(&after_scan), (true, true));
    }

    /// A cache that lists `roots` from `seed` and tells each change on the
    /// returned channel.
    fn watched_cache() -> (Arc<ScanCache>, std::sync::mpsc::Receiver<()>) {
        let cache = Arc::new(ScanCache::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        cache.set_listing_changed_sink(Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        }));
        (cache, rx)
    }

    fn listed_names(cache: &Arc<ScanCache>, roots: &[String]) -> Vec<String> {
        let mut names = cache
            .list_audio_files(roots, |_| panic!("the folder is listed already"))
            .unwrap()
            .iter()
            .map(|file| {
                file.path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// The files `cache` lists under `root`, from there, without a new walk.
    #[cfg(unix)]
    fn listed_paths(cache: &Arc<ScanCache>, root: &Path) -> Vec<String> {
        cache
            .list_audio_files(&[root.to_string_lossy().to_string()], |_| {
                panic!("listed already")
            })
            .unwrap()
            .iter()
            .map(|file| {
                file.path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    /// `path`'s modification time, set to `secs` after the epoch.
    #[cfg(unix)]
    fn set_date(path: &Path, secs: u64) {
        fs::File::open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn a_folder_starts_from_the_seed_and_the_background_walk_lists_it() {
        let dir = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        fs::write(dir.path().join("a.wav"), make_minimal_wav()).unwrap();
        fs::write(dir.path().join("b.wav"), make_minimal_wav()).unwrap();
        let (cache, changed) = watched_cache();
        let seeded = |name: &str| ListedAudioFile {
            path: dir.path().join(name),
            len: 1,
            modified: None,
            cloud_only: false,
        };

        // What the library holds: "a" and a file gone from the disk since.
        let first = cache
            .list_audio_files(&roots, |_| Ok(vec![seeded("gone.wav"), seeded("a.wav")]))
            .unwrap();
        let names = first
            .iter()
            .map(|file| {
                file.path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(names, ["a.wav", "gone.wav"]);

        // The walk's end: "b" found, the gone file dropped.
        changed
            .recv_timeout(Duration::from_secs(10))
            .expect("the walk changes the listing");
        assert_eq!(listed_names(&cache, &roots), ["a.wav", "b.wav"]);
    }

    #[test]
    fn a_library_scan_walk_is_the_listing() {
        let dir = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        fs::write(dir.path().join("a.wav"), make_minimal_wav()).unwrap();
        let cache = Arc::new(ScanCache::default());
        assert_eq!(
            cache
                .relist(&roots, &mut ListingProgress::silent())
                .unwrap()
                .len(),
            1
        );
        // Kept: a file added since isn't listed until a walk or check sees it.
        fs::write(dir.path().join("b.wav"), make_minimal_wav()).unwrap();
        assert_eq!(listed_names(&cache, &roots), ["a.wav"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_walk_takes_the_newest_folder_first() {
        let dir = tempdir().unwrap();
        for (name, date) in [
            ("Old Album", 1_000),
            ("New Album", 3_000),
            ("Mid Album", 2_000),
        ] {
            let folder = dir.path().join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("track.wav"), make_minimal_wav()).unwrap();
            set_date(&folder, date);
        }
        let mut order = Vec::new();
        let walked = walk_listing(
            &dir.path().to_string_lossy(),
            &mut ListingProgress::silent(),
            0,
            |found| {
                if let Some(last) = found.last()
                    && order.last() != Some(&last.path)
                {
                    order.push(last.path.clone());
                }
            },
        )
        .unwrap();
        let folders = order
            .iter()
            .map(|path| {
                path.parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(folders, ["New Album", "Mid Album", "Old Album"]);
        // The listing itself is in path order.
        assert!(
            walked
                .files
                .windows(2)
                .all(|pair| pair[0].path < pair[1].path)
        );
        assert!(!walked.folders[dir.path()].has_subfolders || walked.folders.len() == 4);
    }

    #[cfg(unix)]
    #[test]
    fn the_focus_check_adds_and_drops_files_by_folder_dates() {
        let dir = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        let album = |name: &str| {
            let folder = dir.path().join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("01.wav"), make_minimal_wav()).unwrap();
            set_date(&folder, 1_000);
            folder
        };
        let grown = album("Grown");
        let untouched = album("Untouched");
        let deleted = album("Deleted");
        let artist = dir.path().join("Artist");
        let deep = album("Artist/Deep");
        set_date(&artist, 1_000);
        set_date(dir.path(), 1_000);
        let (cache, changed) = watched_cache();
        cache
            .relist(&roots, &mut ListingProgress::silent())
            .unwrap();

        // A track added to an album (its date changes), a new album (the
        // root's date changes), a track added two levels down (only "Deep"'s
        // date changes: "Artist" holds folders, so it is looked into), and a
        // file and an album deleted.
        fs::write(grown.join("02.wav"), make_minimal_wav()).unwrap();
        fs::create_dir(dir.path().join("New")).unwrap();
        fs::write(dir.path().join("New/01.wav"), make_minimal_wav()).unwrap();
        fs::write(deep.join("02.wav"), make_minimal_wav()).unwrap();
        fs::remove_file(grown.join("01.wav")).unwrap();
        fs::remove_dir_all(&deleted).unwrap();
        // A file whose folder keeps its date and holds no folders: skipped.
        fs::write(untouched.join("02.wav"), make_minimal_wav()).unwrap();
        set_date(&untouched, 1_000);

        cache.check_for_changes();
        changed
            .recv_timeout(Duration::from_secs(10))
            .expect("the check changes the listing");
        let listed = listed_paths(&cache, dir.path());
        assert_eq!(
            listed,
            [
                "Artist/Deep/01.wav",
                "Artist/Deep/02.wav",
                "Grown/02.wav",
                "New/01.wav",
                "Untouched/01.wav",
            ]
        );

        // The album is back with its old date, as from the trash.
        fs::create_dir(&deleted).unwrap();
        fs::write(deleted.join("01.wav"), make_minimal_wav()).unwrap();
        set_date(&deleted, 1_000);
        cache.check_for_changes();
        changed
            .recv_timeout(Duration::from_secs(10))
            .expect("the check lists the album again");
        assert!(listed_paths(&cache, dir.path()).contains(&"Deleted/01.wav".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn the_focus_check_keeps_the_files_of_a_folder_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        let locked = dir.path().join("Locked");
        fs::create_dir_all(locked.join("Inner")).unwrap();
        fs::write(locked.join("01.wav"), make_minimal_wav()).unwrap();
        fs::write(locked.join("Inner/02.wav"), make_minimal_wav()).unwrap();
        fs::write(dir.path().join("deleted.wav"), make_minimal_wav()).unwrap();
        let (cache, changed) = watched_cache();
        cache
            .relist(&roots, &mut ListingProgress::silent())
            .unwrap();

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Tells when the check is done.
        fs::remove_file(dir.path().join("deleted.wav")).unwrap();
        cache.check_for_changes();
        let told = changed.recv_timeout(Duration::from_secs(10));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        told.expect("the check drops the deleted file");
        assert_eq!(
            listed_paths(&cache, dir.path()),
            ["Locked/01.wav", "Locked/Inner/02.wav"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_leading_back_up_is_not_followed() {
        let dir = tempdir().unwrap();
        let album = dir.path().join("Album");
        fs::create_dir(&album).unwrap();
        fs::write(album.join("01.wav"), make_minimal_wav()).unwrap();
        std::os::unix::fs::symlink(dir.path(), album.join("loop")).unwrap();
        let elsewhere = tempdir().unwrap();
        fs::write(elsewhere.path().join("02.wav"), make_minimal_wav()).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("linked")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), album.join("linked again")).unwrap();

        let walked = walk_listing(
            &dir.path().to_string_lossy(),
            &mut ListingProgress::silent(),
            0,
            |_| {},
        )
        .unwrap();
        // "Album" once, the linked folder once (by whichever link came first).
        assert_eq!(walked.files.len(), 2);
    }

    #[test]
    fn folder_listing_is_kept_until_forgotten() {
        let dir = tempdir().unwrap();
        let roots = [dir.path().to_string_lossy().to_string()];
        fs::write(dir.path().join("a.wav"), make_minimal_wav()).unwrap();
        let cache = Arc::new(ScanCache::default());
        cache
            .relist(&roots, &mut ListingProgress::silent())
            .unwrap();
        fs::write(dir.path().join("b.wav"), make_minimal_wav()).unwrap();
        assert_eq!(listed_names(&cache, &roots), ["a.wav"]);

        // Forgotten: the next listing starts from the seed again.
        cache.forget_listings(&roots);
        let mut seeded = false;
        cache
            .list_audio_files(&roots, |_| {
                seeded = true;
                Ok(Vec::new())
            })
            .unwrap();
        assert!(seeded);
    }

    #[test]
    fn forgetting_a_folder_keeps_the_other_folders_listings() {
        let kept = tempdir().unwrap();
        let forgotten = tempdir().unwrap();
        let kept_root = kept.path().to_string_lossy().to_string();
        let forgotten_root = forgotten.path().to_string_lossy().to_string();
        let roots = [kept_root.clone(), forgotten_root.clone()];
        fs::write(kept.path().join("a.wav"), make_minimal_wav()).unwrap();
        fs::write(forgotten.path().join("a.wav"), make_minimal_wav()).unwrap();
        let cache = Arc::new(ScanCache::default());
        cache
            .relist(&roots, &mut ListingProgress::silent())
            .unwrap();

        let generation = cache.listings_generation();
        cache.forget_listings(std::slice::from_ref(&forgotten_root));
        let mut seeded = Vec::new();
        let listed = cache
            .list_audio_files(&roots, |root| {
                seeded.push(root.to_string());
                Ok(Vec::new())
            })
            .unwrap();
        // Only the forgotten folder starts over.
        assert_eq!(seeded, [forgotten_root]);
        assert_eq!(listed.len(), 1);
        // A listing in progress still learns a folder was forgotten.
        assert_ne!(cache.listings_generation(), generation);

        // Naming no folder changes nothing.
        let version = cache.listings_version();
        cache.forget_listings(&[]);
        assert_eq!(cache.listings_version(), version);
    }

    #[test]
    fn earliest_file_time_prefers_the_earlier_known_timestamp() {
        use super::earliest_file_time;
        assert_eq!(earliest_file_time(Some(200), Some(100)), Some(100));
        assert_eq!(earliest_file_time(Some(100), Some(200)), Some(100));
        assert_eq!(earliest_file_time(None, Some(200)), Some(200));
        assert_eq!(earliest_file_time(Some(200), None), Some(200));
        assert_eq!(earliest_file_time(None, None), None);
    }

    #[test]
    fn scan_finds_audio_and_infers_metadata() {
        let dir = tempdir().unwrap();
        let album_dir = dir.path().join("My Album");
        fs::create_dir_all(&album_dir).unwrap();
        let track_path = album_dir.join("03 Artist - Title.wav");
        fs::write(&track_path, make_minimal_wav()).unwrap();

        let result = scan_audio_files(&[dir.path().to_string_lossy().to_string()]).unwrap();
        assert_eq!(result.len(), 1);
        let track = &result[0];
        // WAV has no embedded metadata, so fallbacks are used
        // infer_artist_title splits on " - ": "03 Artist - Title" → ("03 Artist", "Title")
        assert_eq!(track.artist, "03 Artist");
        assert_eq!(track.title, "Title");
        assert_eq!(track.album, Some("My Album".to_string()));
        assert!(track.file_size_bytes.unwrap() > 0);
        assert!(track.file_modified_at.is_some());
        assert_eq!(track.format_ext.as_deref(), Some("wav"));
    }

    #[test]
    fn date_in_four_letter_txxx_frame_gives_date_and_year() {
        use lofty::config::WriteOptions;
        use lofty::tag::TagExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("track.mp3");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/noart/track_no_art.mp3"),
            &path,
        )
        .expect("copy fixture");
        let mut tag = Id3v2Tag::new();
        tag.insert_user_text("DATE".into(), "9.10.2009".into());
        tag.save_to_path(&path, WriteOptions::default())
            .expect("write tag");

        let meta = read_embedded_metadata(&path);
        assert_eq!(meta.recorded_date.as_deref(), Some("2009-10-09"));
        assert_eq!(meta.release_year, Some(2009));
    }

    #[test]
    fn tag_dates_normalize_to_iso() {
        let cases = [
            ("2009", Some("2009")),
            ("2009-10", Some("2009-10")),
            (" 2009-10-18T12:00:00 ", Some("2009-10-18T12:00:00")),
            ("2009/10/18", Some("2009-10-18")),
            ("2009-1-2", Some("2009-01-02")),
            ("18.10.2009", Some("2009-10-18")),
            ("18.2.2009", Some("2009-02-18")),
            ("18-10-2009", Some("2009-10-18")),
            ("18/10/2009", Some("2009-10-18")),
            ("10/18/2009", Some("2009-10-18")),
            // Slash, both parts 12 or under: day or month first is unknown.
            ("05/06/2009", Some("2009")),
            ("31.2.2009", Some("2009")),
            ("10.2009", Some("2009-10")),
            ("Oct 18, 2009", Some("2009")),
            ("18.10.09", None),
            ("unknown", None),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize_tag_date(raw).as_deref(), expected, "{raw}");
        }
        assert_eq!(year_of_tag_date("2009-10-18"), Some(2009));
        assert_eq!(year_of_tag_date("0000"), None);
    }
}
