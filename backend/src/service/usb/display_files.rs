//! Where a USB track row's display files (waveform preview, artwork) are read
//! from.
//!
//! Reading them off the stick is what makes a USB playlist page slow on
//! Windows: Defender scans every file the app opens there, so each row costs
//! a scan of its `.EXT` analysis file and its artwork. Each file is taken from
//! the first of:
//!
//! 1. the library's own files, when the row matched a local track
//!    (`UsbTrack::local_track_id`) whose files are not on a USB stick;
//! 2. a local cache of earlier stick reads (`usb_read_cache.sqlite` in the
//!    app data dir), keyed by device, the file's path on the stick and its
//!    size + mtime -- a `stat` doesn't trigger a scan, opening the file does;
//! 3. the stick itself, storing the result in that cache.
//!
//! The number of cues in a row's analysis file is cached the same way, but
//! never read while the page loads (`service::cue_sync`).
//!
//! The same cache file remembers which audio files the seek data repair had
//! to skip (`SeekSkipMemory`).

use super::edb_library::EdbLibrary;
use super::identity::{UsbAudioFormats, read_usb_audio_formats};
use crate::anlz::SeekIndexSkip;
use crate::anlz::{load_waveform_preview_from_analysis_path, waveform_preview_candidates};
use crate::error::BackendResult;
use crate::logging;
use crate::models::UsbTrack;
use crate::service::cue_sync::{cue_file, cues_in};
use crate::service::diagnostics::usb_path_key;
use crate::service::{BackendService, browse_path_matches_root};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CACHE_FILE_NAME: &str = "usb_read_cache.sqlite";

/// A local track's own display files.
#[derive(Debug, Clone, Default)]
pub(crate) struct LibraryDisplayFiles {
    pub waveform_path: Option<String>,
    pub artwork_path: Option<String>,
}

/// How many display files of a page came from each source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DisplayReadCounts {
    pub library: usize,
    pub cache: usize,
    pub usb: usize,
}

impl DisplayReadCounts {
    pub(crate) fn add(&mut self, other: Self) {
        self.library += other.library;
        self.cache += other.cache;
        self.usb += other.usb;
    }
}

#[derive(Debug, Clone, Copy)]
enum FileKind {
    Waveform,
    Artwork,
    /// The number of cues in the analysis file, as decimal text.
    Cues,
}

impl FileKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waveform => "waveform",
            Self::Artwork => "artwork",
            Self::Cues => "cues",
        }
    }
}

/// A USB row whose cue lists haven't been read since its file last changed.
#[derive(Debug)]
pub(crate) struct UnreadCues {
    pub usb_root: PathBuf,
    /// `UsbTrack::usb_media_path`.
    pub media_path: String,
    device_key: String,
    /// The analysis file with its cues.
    pub file: PathBuf,
    /// The count its row shows meanwhile.
    pub shown: u32,
    /// The eDB tells of cue edits (`cueUpdateCount`).
    pub edited: bool,
}

struct ReadCache {
    conn: Connection,
    device_key: String,
}

pub(crate) struct UsbDisplaySource {
    usb_root: PathBuf,
    /// The stick's USB audio formats, read once per page load.
    formats: UsbAudioFormats,
    cache: Option<ReadCache>,
    /// Keyed by local track id.
    library: HashMap<String, LibraryDisplayFiles>,
}

impl ReadCache {
    /// Counts the cues of the row's analysis file, reading only its cue
    /// lists, and stores the count.
    fn read_cues(&self, row: &UnreadCues) -> Option<u32> {
        let sig = file_signature(&row.file)?;
        let count = crate::anlz::read_cue_chunks(&row.file)
            .as_deref()
            .and_then(cues_in)
            .map(|cues| cues.len() as u32);
        let usb_path = stick_path(&row.usb_root, &row.file);
        let data = count.map(|count| count.to_string().into_bytes());
        if let Err(err) = store_read(self, FileKind::Cues, &usb_path, &sig, data.as_deref()) {
            logging::debug(
                "usb-import",
                format!("USB read cache store failed for {usb_path}: {err}"),
            );
        }
        count
    }
}

fn decode_count(data: Vec<u8>) -> Option<u32> {
    String::from_utf8(data).ok()?.parse().ok()
}

impl UsbDisplaySource {
    /// Reads straight from the stick: no cache, no library files.
    #[cfg(test)]
    pub(crate) fn direct(usb_root: &Path) -> Self {
        Self {
            usb_root: usb_root.to_path_buf(),
            formats: read_usb_audio_formats(usb_root),
            cache: None,
            library: HashMap::new(),
        }
    }

    /// `device_key` identifies the stick across mounts (its `usb_devices`
    /// id). Without a usable cache file this falls back to reading the stick
    /// directly.
    pub(crate) fn new(
        data_dir: &Path,
        usb_root: &Path,
        device_key: String,
        library: HashMap<String, LibraryDisplayFiles>,
    ) -> Self {
        let cache = match open_cache(&data_dir.join(CACHE_FILE_NAME)) {
            Ok(conn) => Some(ReadCache { conn, device_key }),
            Err(err) => {
                logging::debug(
                    "usb-import",
                    format!("USB read cache unavailable, reading from the USB: {err}"),
                );
                None
            }
        };
        Self {
            usb_root: usb_root.to_path_buf(),
            formats: read_usb_audio_formats(usb_root),
            cache,
            library,
        }
    }

    pub(crate) fn formats(&self) -> &UsbAudioFormats {
        &self.formats
    }

    /// Lights the cue button of the rows with cues, no file opened: the count
    /// read from the row's analysis file while that is unchanged, else the
    /// eDB's. Returns the rows whose file is still to be read.
    pub(crate) fn mark_cues(
        &self,
        tracks: &mut [UsbTrack],
        edb: Option<&EdbLibrary>,
    ) -> Vec<UnreadCues> {
        let mut unread = Vec::new();
        for track in tracks {
            let Some(media_path) = track.usb_media_path.as_deref() else {
                continue;
            };
            let in_edb = edb
                .and_then(|edb| edb.cues.get(&usb_path_key(media_path)))
                .copied()
                .unwrap_or_default();
            let mut count = in_edb.count;
            if let Some(cache) = &self.cache
                && let Some(analysis) = track.usb_analysis_path.as_deref()
                && let Some((file, ..)) = cue_file(Path::new(analysis))
                && let Some(sig) = file_signature(&file)
            {
                let usb_path = stick_path(&self.usb_root, &file);
                match cached_read(cache, FileKind::Cues, &usb_path, &sig) {
                    // A file without readable cue lists says nothing.
                    Ok(Some(read)) => count = read.and_then(decode_count).unwrap_or(count),
                    _ => unread.push(UnreadCues {
                        usb_root: self.usb_root.clone(),
                        media_path: media_path.to_string(),
                        device_key: cache.device_key.clone(),
                        file,
                        shown: count,
                        edited: in_edb.edited,
                    }),
                }
            }
            track.edit_mark = crate::service::settings::edit_mark(count, false);
        }
        unread
    }

    /// Reads the row's cue lists off the USB into the cache.
    pub(crate) fn read_cues(&self, row: &UnreadCues) -> Option<u32> {
        self.cache.as_ref().and_then(|cache| cache.read_cues(row))
    }

    /// [`Self::read_cues`] for a row whose page is long loaded.
    pub(crate) fn read_queued(data_dir: &Path, row: &UnreadCues) -> Option<u32> {
        let conn = open_cache(&data_dir.join(CACHE_FILE_NAME)).ok()?;
        let device_key = row.device_key.clone();
        ReadCache { conn, device_key }.read_cues(row)
    }

    /// Fills a row's missing waveform preview / artwork data URL.
    pub(crate) fn fill(&self, track: &mut UsbTrack) -> DisplayReadCounts {
        let mut counts = DisplayReadCounts::default();
        let library = track
            .local_track_id
            .as_deref()
            .and_then(|id| self.library.get(id));

        if track.waveform_preview.is_none() {
            let from_library = library
                .and_then(|files| files.waveform_path.as_deref())
                .map(Path::new)
                .and_then(load_waveform_preview_from_analysis_path)
                .filter(|preview| !preview.is_empty());
            track.waveform_preview = if from_library.is_some() {
                counts.library += 1;
                from_library
            } else {
                track.usb_analysis_path.as_deref().and_then(|path| {
                    self.read_usb_file(FileKind::Waveform, Path::new(path), &mut counts)
                })
            };
        }

        if track.artwork_data_url.is_none() {
            let from_library = library
                .and_then(|files| files.artwork_path.as_deref())
                .map(Path::new)
                .and_then(artwork_path_to_data_url);
            track.artwork_data_url = if from_library.is_some() {
                counts.library += 1;
                from_library
            } else {
                track.artwork_path.as_deref().and_then(|path| {
                    self.read_usb_file(FileKind::Artwork, Path::new(path), &mut counts)
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                })
            };
        }
        counts
    }

    fn read_usb_file(
        &self,
        kind: FileKind,
        path: &Path,
        counts: &mut DisplayReadCounts,
    ) -> Option<Vec<u8>> {
        let read = || match kind {
            FileKind::Waveform => load_waveform_preview_from_analysis_path(path),
            FileKind::Artwork => artwork_path_to_data_url(path).map(String::into_bytes),
            FileKind::Cues => None,
        };
        let Some(cache) = &self.cache else {
            counts.usb += 1;
            return read();
        };
        let sig = match kind {
            FileKind::Waveform => waveform_signature(path),
            FileKind::Artwork | FileKind::Cues => file_signature(path),
        };
        // Nothing to stat -> nothing to read either.
        let sig = sig?;
        let usb_path = stick_path(&self.usb_root, path);
        match cached_read(cache, kind, &usb_path, &sig) {
            Ok(Some(data)) => {
                counts.cache += 1;
                return data;
            }
            Ok(None) => {}
            Err(err) => logging::debug(
                "usb-import",
                format!("USB read cache lookup failed for {usb_path}: {err}"),
            ),
        }
        counts.usb += 1;
        let data = read();
        // A file with nothing usable is cached too (as NULL), so it isn't
        // re-read on every visit.
        if let Err(err) = store_read(cache, kind, &usb_path, &sig, data.as_deref()) {
            logging::debug(
                "usb-import",
                format!("USB read cache store failed for {usb_path}: {err}"),
            );
        }
        data
    }
}

/// Keeps only library files that are not on a USB stick (`usb_roots`):
/// reading those would be just as slow as reading the stick being browsed.
pub(crate) fn library_files_off_usb(
    files: LibraryDisplayFiles,
    usb_roots: &[String],
) -> LibraryDisplayFiles {
    let off_usb = |path: Option<String>| {
        path.filter(|path| {
            !path.trim().is_empty()
                && !usb_roots
                    .iter()
                    .any(|root| browse_path_matches_root(path, root))
        })
    };
    LibraryDisplayFiles {
        waveform_path: off_usb(files.waveform_path),
        artwork_path: off_usb(files.artwork_path),
    }
}

fn open_cache(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        CREATE TABLE IF NOT EXISTS usb_file_reads (
          device_key TEXT NOT NULL,
          kind TEXT NOT NULL,
          usb_path TEXT NOT NULL,
          sig TEXT NOT NULL,
          data BLOB,
          PRIMARY KEY (device_key, kind, usb_path)
        );
        CREATE TABLE IF NOT EXISTS seek_data_skips (
          usb_path TEXT NOT NULL,
          sig TEXT NOT NULL,
          reason TEXT NOT NULL,
          PRIMARY KEY (usb_path, sig)
        );
        "#,
    )?;
    Ok(conn)
}

/// `Some(data)` on a hit (`data` is `None` for a file with nothing usable).
fn cached_read(
    cache: &ReadCache,
    kind: FileKind,
    usb_path: &str,
    sig: &str,
) -> rusqlite::Result<Option<Option<Vec<u8>>>> {
    cache
        .conn
        .query_row(
            "SELECT data FROM usb_file_reads
             WHERE device_key = ?1 AND kind = ?2 AND usb_path = ?3 AND sig = ?4",
            params![cache.device_key, kind.as_str(), usb_path, sig],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()
}

fn store_read(
    cache: &ReadCache,
    kind: FileKind,
    usb_path: &str,
    sig: &str,
    data: Option<&[u8]>,
) -> rusqlite::Result<()> {
    cache.conn.execute(
        "INSERT OR REPLACE INTO usb_file_reads (device_key, kind, usb_path, sig, data)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![cache.device_key, kind.as_str(), usb_path, sig, data],
    )?;
    Ok(())
}

/// Audio files the seek data repair had to skip (`SeekIndexSkip`), kept in
/// the same cache file. The repair preview reads no audio, so without this a
/// file skipped once would be offered again on every preview. Keyed by the
/// path on the stick and the file's size + mtime: a replaced file is tried
/// again. Without a usable cache file nothing is remembered.
pub(crate) struct SeekSkipMemory {
    conn: Option<Connection>,
    usb_root: PathBuf,
}

impl SeekSkipMemory {
    pub(crate) fn open(data_dir: &Path, usb_root: &Path) -> Self {
        let conn = open_cache(&data_dir.join(CACHE_FILE_NAME))
            .map_err(|err| {
                logging::debug(
                    "usb-repair",
                    format!("USB read cache unavailable, seek data skips not remembered: {err}"),
                );
            })
            .ok();
        Self {
            conn,
            usb_root: usb_root.to_path_buf(),
        }
    }

    /// Why the repair skipped `audio`, if it did and the file hasn't changed.
    pub(in crate::service) fn get(&self, audio: &Path) -> Option<SeekIndexSkip> {
        let conn = self.conn.as_ref()?;
        let sig = file_signature(audio)?;
        conn.query_row(
            "SELECT reason FROM seek_data_skips WHERE usb_path = ?1 AND sig = ?2",
            params![stick_path(&self.usb_root, audio), sig],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|code| SeekIndexSkip::from_code(&code))
    }

    pub(in crate::service) fn remember(&self, audio: &Path, skip: SeekIndexSkip) {
        let (Some(conn), Some(sig)) = (self.conn.as_ref(), file_signature(audio)) else {
            return;
        };
        let usb_path = stick_path(&self.usb_root, audio);
        if let Err(err) = conn.execute(
            "INSERT OR REPLACE INTO seek_data_skips (usb_path, sig, reason) VALUES (?1, ?2, ?3)",
            params![usb_path, sig, skip.code()],
        ) {
            logging::debug(
                "usb-repair",
                format!("Couldn't remember the seek data skip of {usb_path}: {err}"),
            );
        }
    }
}

/// `path` on the stick at `usb_root`, independent of where it is mounted
/// (`PIONEER/USBANLZ/…` or `.PIONEER/USBANLZ/…`, whichever the stick has;
/// `/` separators); a path outside it as it is.
pub(crate) fn stick_path(usb_root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(usb_root).unwrap_or(path);
    relative.to_string_lossy().replace('\\', "/")
}

fn file_signature(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(format!("{}:{mtime_ns}", meta.len()))
}

/// The preview can come from any of the `.EXT` / `.2EX` / `.DAT` siblings,
/// so the signature covers each one that exists.
fn waveform_signature(path: &Path) -> Option<String> {
    let parts: Vec<String> = waveform_preview_candidates(path)
        .iter()
        .filter_map(|candidate| {
            let sig = file_signature(candidate)?;
            let ext = candidate
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_uppercase())
                .unwrap_or_default();
            Some(format!("{ext}={sig}"))
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("|"))
}

impl BackendService {
    /// Where `page`'s display files are read from: the matched local tracks'
    /// own files, else the local cache of this stick's reads, else the stick.
    pub(super) fn build_usb_display_source(
        &self,
        conn: &rusqlite::Connection,
        usb_root: &Path,
        usb_device_id: Option<String>,
        page: &[UsbTrack],
    ) -> BackendResult<UsbDisplaySource> {
        let device_key = match usb_device_id {
            Some(id) => id,
            None => format!(
                "root:{}",
                crate::service::normalize_source_root_for_matching(&usb_root.to_string_lossy())
            ),
        };
        let mut usb_roots = crate::service::usb::identity::all_usb_device_root_paths(conn)?;
        usb_roots.push(usb_root.to_string_lossy().into_owned());

        let mut library = HashMap::new();
        let mut stmt = conn
            .prepare_cached("SELECT waveform_peaks_path, artwork_path FROM tracks WHERE id = ?1")?;
        for id in page
            .iter()
            .filter_map(|track| track.local_track_id.as_deref())
        {
            if library.contains_key(id) {
                continue;
            }
            let files = stmt
                .query_row(params![id], |row| {
                    Ok(LibraryDisplayFiles {
                        waveform_path: row.get(0)?,
                        artwork_path: row.get(1)?,
                    })
                })
                .optional()?;
            if let Some(files) = files {
                library.insert(id.to_string(), library_files_off_usb(files, &usb_roots));
            }
        }
        Ok(UsbDisplaySource::new(
            &self.db.data_dir(),
            usb_root,
            device_key,
            library,
        ))
    }
}

pub(crate) fn artwork_path_to_data_url(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let encoded = BASE64_STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{encoded}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track_with_artwork(path: &Path) -> UsbTrack {
        UsbTrack {
            id: "1".to_string(),
            title: "T".to_string(),
            artist: "A".to_string(),
            file_path: "/Contents/a.mp3".to_string(),
            artwork_path: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn stick_reads_are_served_from_the_cache_until_the_file_changes() {
        let data_dir = tempfile::tempdir().expect("data dir");
        let usb = tempfile::tempdir().expect("usb");
        let art = usb.path().join("art.jpg");
        std::fs::write(&art, [0xFF, 0xD8, 0xFF, 0xD9]).expect("write art");
        let source =
            || UsbDisplaySource::new(data_dir.path(), usb.path(), "dev".into(), HashMap::new());

        let mut first = track_with_artwork(&art);
        let counts = source().fill(&mut first);
        assert_eq!(counts.usb, 1);
        assert!(first.artwork_data_url.is_some());

        let mut second = track_with_artwork(&art);
        let counts = source().fill(&mut second);
        assert_eq!((counts.cache, counts.usb), (1, 0));
        assert_eq!(second.artwork_data_url, first.artwork_data_url);

        // A different stick with the same path doesn't share the entry.
        let mut other = track_with_artwork(&art);
        let counts =
            UsbDisplaySource::new(data_dir.path(), usb.path(), "dev2".into(), HashMap::new())
                .fill(&mut other);
        assert_eq!(counts.usb, 1);

        std::fs::write(&art, [0xFF, 0xD8, 0x00, 0xFF, 0xD9]).expect("rewrite art");
        let mut changed = track_with_artwork(&art);
        let counts = source().fill(&mut changed);
        assert_eq!(counts.usb, 1);
        assert_ne!(changed.artwork_data_url, first.artwork_data_url);
    }

    #[test]
    fn matched_local_track_supplies_its_own_artwork() {
        let data_dir = tempfile::tempdir().expect("data dir");
        let usb = tempfile::tempdir().expect("usb");
        let local_art = data_dir.path().join("local.png");
        std::fs::write(&local_art, b"\x89PNG local").expect("write local art");
        let usb_art = usb.path().join("art.jpg");
        std::fs::write(&usb_art, [0xFF, 0xD8, 0xFF, 0xD9]).expect("write usb art");

        let library = HashMap::from([(
            "local-1".to_string(),
            LibraryDisplayFiles {
                waveform_path: None,
                artwork_path: Some(local_art.to_string_lossy().into_owned()),
            },
        )]);
        let source = UsbDisplaySource::new(data_dir.path(), usb.path(), "dev".into(), library);

        let mut track = track_with_artwork(&usb_art);
        track.local_track_id = Some("local-1".to_string());
        let counts = source.fill(&mut track);
        assert_eq!((counts.library, counts.usb), (1, 0));
        assert!(
            track
                .artwork_data_url
                .as_deref()
                .is_some_and(|url| url.starts_with("data:image/png;"))
        );

        // An unmatched row still reads the stick.
        let mut unmatched = track_with_artwork(&usb_art);
        let counts = source.fill(&mut unmatched);
        assert_eq!((counts.library, counts.usb), (0, 1));
    }

    #[test]
    fn library_files_on_a_usb_stick_are_not_used() {
        let files = LibraryDisplayFiles {
            waveform_path: Some("/media/STICK/PIONEER/USBANLZ/P000/ANLZ0000.DAT".into()),
            artwork_path: Some("/home/me/.local/share/app/artwork/a.jpg".into()),
        };
        let kept = library_files_off_usb(files, &["/media/STICK".to_string()]);
        assert_eq!(kept.waveform_path, None);
        assert_eq!(
            kept.artwork_path.as_deref(),
            Some("/home/me/.local/share/app/artwork/a.jpg")
        );
    }

    #[test]
    fn artwork_path_to_data_url_encodes_jpeg() {
        let tmp = std::env::temp_dir().join("__test_artwork__.jpg");
        // Minimal JPEG: FFD8 header + FFD9 trailer
        std::fs::write(
            &tmp,
            [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x02, 0x00, 0x00, 0xFF, 0xD9],
        )
        .unwrap();
        let result = artwork_path_to_data_url(&tmp);
        assert!(result.is_some(), "should produce data URL for .jpg file");
        let url = result.unwrap();
        assert!(
            url.starts_with("data:image/jpeg;base64,"),
            "should have jpeg mime: {url}"
        );
        assert!(url.len() > 30, "should contain base64 data");
        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn artwork_path_to_data_url_encodes_png() {
        let tmp = std::env::temp_dir().join("__test_artwork_png__.png");
        // Minimal PNG-like bytes (just needs non-empty content + .png extension)
        std::fs::write(&tmp, b"\x89PNG\r\n\x1a\n fake png data").unwrap();
        let result = artwork_path_to_data_url(&tmp);
        assert!(result.is_some(), "should produce data URL for .png file");
        let url = result.unwrap();
        assert!(
            url.starts_with("data:image/png;base64,"),
            "should have png mime: {url}"
        );
        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn artwork_path_to_data_url_returns_none_for_unsupported_extension() {
        let tmp = std::env::temp_dir().join("__test_artwork_txt__.txt");
        std::fs::write(&tmp, b"not an image").unwrap();
        let result = artwork_path_to_data_url(&tmp);
        assert!(result.is_none(), "should return None for .txt file");
        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn artwork_path_to_data_url_returns_none_for_empty_file() {
        let tmp = std::env::temp_dir().join("__test_artwork_empty__.jpg");
        std::fs::write(&tmp, b"").unwrap();
        let result = artwork_path_to_data_url(&tmp);
        assert!(result.is_none(), "should return None for empty file");
        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn artwork_path_to_data_url_returns_none_for_missing_file() {
        let result =
            artwork_path_to_data_url(Path::new("/tmp/__nonexistent_artwork_test_file__.jpg"));
        assert!(result.is_none(), "should return None for missing file");
    }
}
