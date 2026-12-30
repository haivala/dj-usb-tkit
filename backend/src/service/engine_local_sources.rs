//! The app's media library as a local source for the Engine DJ library.
//!
//! A USB exported by the app already has every track in the media library;
//! its analysis bundle and artwork live on the local disk. Reading those
//! instead of the stick's per-track ANLZ/artwork files removes thousands of
//! small USB reads from the Engine export. Rows the library cannot match
//! (or whose local files are missing) still fall back to the USB.

use crate::error::BackendResult;
use crate::pdb::reader::{ParsedPdb, PdbTrackRow};
use crate::service::track_matching::{
    ContentFingerprint, content_fingerprint_key, pdb_track_fingerprint,
};
use crate::service::transcode::{transcode_bundle_dir, transcode_export_bundle};
use crate::service::usb::export_stamps::own_master_db_id;
use crate::service::usb::stick_files::usable_library_bundle;
use crate::service::usb::vendor_compat::names_stick_dir;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct AnalysisFiles {
    pub(crate) dat: PathBuf,
    pub(crate) ext: PathBuf,
}

#[derive(Debug, Clone)]
pub(crate) struct LocalEngineSource {
    pub(crate) analysis: Option<AnalysisFiles>,
    pub(crate) artwork: Option<PathBuf>,
}

struct LocalTrack {
    id: String,
    file_path: String,
    file_name: String,
    duration_ms: Option<i64>,
    analysis: Option<AnalysisFiles>,
    artwork: Option<PathBuf>,
}

impl LocalTrack {
    fn source(&self) -> LocalEngineSource {
        LocalEngineSource {
            analysis: self.analysis.clone(),
            artwork: self.artwork.clone(),
        }
    }
}

#[derive(Default)]
pub(crate) struct EngineLocalSources {
    tracks: Vec<LocalTrack>,
    by_id: HashMap<String, usize>,
    by_fingerprint: HashMap<ContentFingerprint, Vec<usize>>,
    by_file_name: HashMap<String, Vec<usize>>,
    /// masterContentId -> `track_export_identity` key (`<id>` or
    /// `<id>:<format>`).
    by_export_identity: HashMap<u32, String>,
    /// (track id, format) -> the transcode's export bundle.
    by_transcode: HashMap<(String, String), AnalysisFiles>,
    app_master_db_id: Option<u32>,
}

impl EngineLocalSources {
    pub(crate) fn load(conn: &rusqlite::Connection, data_dir: &Path) -> BackendResult<Self> {
        let mut index = Self {
            app_master_db_id: own_master_db_id(conn)?.and_then(|id| u32::try_from(id).ok()),
            ..Self::default()
        };

        let mut stmt = conn.prepare(
            "SELECT id, file_path, file_size_bytes, title, artist, duration_ms, \
             waveform_peaks_path, artwork_path FROM tracks",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })?;
        for row in rows {
            let (id, file_path, size, title, artist, duration_ms, waveform, artwork) = row?;
            let at = index.tracks.len();
            let file_name = Path::new(&file_path)
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            index.by_id.insert(id.clone(), at);
            if let Some(fingerprint) = content_fingerprint_key(size, &title, &artist) {
                index
                    .by_fingerprint
                    .entry(fingerprint)
                    .or_default()
                    .push(at);
            }
            if !file_name.is_empty() {
                index
                    .by_file_name
                    .entry(file_name.clone())
                    .or_default()
                    .push(at);
            }
            index.tracks.push(LocalTrack {
                id,
                file_path,
                file_name,
                duration_ms,
                analysis: waveform
                    .as_deref()
                    .and_then(|path| analysis_from_path(data_dir, path)),
                artwork: artwork
                    .as_deref()
                    .and_then(|path| local_file(data_dir, path)),
            });
        }

        let mut stmt =
            conn.prepare("SELECT track_id, master_content_id FROM track_export_identity")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (key, id) = row?;
            if let Ok(id) = u32::try_from(id) {
                index.by_export_identity.insert(id, key);
            }
        }

        let mut stmt = conn.prepare("SELECT track_id, format, file_path FROM track_transcodes")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (track_id, format, file_path) = row?;
            let dir = transcode_bundle_dir(data_dir, Path::new(&file_path));
            let paths = transcode_export_bundle(&dir);
            if paths.dat_path.is_file() {
                index.by_transcode.insert(
                    (track_id, format),
                    AnalysisFiles {
                        dat: paths.dat_path,
                        ext: paths.ext_path,
                    },
                );
            }
        }
        Ok(index)
    }

    /// The local library track behind a PDB row, when there is one. Identity
    /// through the app's export link first, then the content fingerprint and
    /// length, then a unique file name and length; nothing looser, so another
    /// version's waveform is never written for good.
    pub(crate) fn find(&self, parsed: &ParsedPdb, row: &PdbTrackRow) -> Option<LocalEngineSource> {
        if let Some(app_master_db_id) = self.app_master_db_id
            && row.master_db_id == Some(app_master_db_id)
            && let Some(key) = row
                .master_content_id
                .and_then(|id| self.by_export_identity.get(&id))
        {
            let (id, format) = match key.split_once(':') {
                Some((id, format)) => (id, Some(format)),
                None => (key.as_str(), None),
            };
            if let Some(&at) = self.by_id.get(id) {
                let track = &self.tracks[at];
                if let Some(format) = format {
                    let analysis = self
                        .by_transcode
                        .get(&(track.id.clone(), format.to_string()))
                        .cloned();
                    return Some(LocalEngineSource {
                        analysis,
                        artwork: track.artwork.clone(),
                    });
                }
                let source = track.source();
                if source.analysis.is_some() || source.artwork.is_some() {
                    return Some(source);
                }
            }
        }

        let seconds = row.duration_seconds.filter(|s| *s > 0).map(i64::from);
        let same_length = |track: &LocalTrack| {
            seconds.is_some_and(|seconds| {
                track
                    .duration_ms
                    .is_some_and(|ms| (ms / 1000 - seconds).abs() <= 1)
            })
        };

        if let Some(fingerprint) = pdb_track_fingerprint(parsed, row)
            && let Some(candidates) = self.by_fingerprint.get(&fingerprint)
        {
            let mut same = candidates
                .iter()
                .map(|&at| &self.tracks[at])
                .filter(|track| same_length(track));
            if let Some(track) = same.next()
                && same.next().is_none()
            {
                let source = track.source();
                if source.analysis.is_some() || source.artwork.is_some() {
                    return Some(source);
                }
            }
        }

        let file_name = Path::new(row.track_file_path.trim())
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())?;
        let candidates = self.by_file_name.get(&file_name)?;
        let mut same = candidates
            .iter()
            .map(|&at| &self.tracks[at])
            .filter(|track| same_length(track));
        let track = same.next()?;
        if same.next().is_some() {
            return None;
        }
        let source = track.source();
        (source.analysis.is_some() || source.artwork.is_some()).then_some(source)
    }

    /// The local track's file path, used only in tests and diagnostics.
    #[allow(dead_code)]
    pub(crate) fn track_file_path(&self, id: &str) -> Option<&str> {
        self.by_id
            .get(id)
            .map(|&at| self.tracks[at].file_path.as_str())
    }

    /// The local track's file name, used only in tests and diagnostics.
    #[allow(dead_code)]
    pub(crate) fn track_file_name(&self, id: &str) -> Option<&str> {
        self.by_id
            .get(id)
            .map(|&at| self.tracks[at].file_name.as_str())
    }
}

fn local_file(data_dir: &Path, raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() || names_stick_dir(raw) {
        return None;
    }
    let path = Path::new(raw);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
    };
    path.is_file().then_some(path)
}

fn analysis_from_path(data_dir: &Path, raw: &str) -> Option<AnalysisFiles> {
    if names_stick_dir(raw) {
        return None;
    }
    let usable = usable_library_bundle(Some(raw))?;
    let path = Path::new(usable);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
    };
    let dat = path.with_extension("DAT");
    if !dat.is_file() {
        return None;
    }
    Some(AnalysisFiles {
        ext: dat.with_extension("EXT"),
        dat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::reader::PdbTrackRow;

    fn test_row() -> PdbTrackRow {
        PdbTrackRow {
            id: 1,
            master_db_id: Some(42),
            master_content_id: Some(777),
            track_file_path: "/Contents/a.mp3".to_string(),
            duration_seconds: Some(60),
            title: "Song".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn finds_the_local_track_through_the_app_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut anlz = vec![0u8; 28];
        anlz[..4].copy_from_slice(b"PMAI");
        let dat = dir.path().join("a.DAT");
        let ext = dir.path().join("a.EXT");
        let art = dir.path().join("a.jpg");
        std::fs::write(&dat, &anlz).unwrap();
        std::fs::write(&ext, &anlz).unwrap();
        std::fs::write(&art, b"not decoded here").unwrap();

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT, updated_at TEXT);
            CREATE TABLE tracks (
                id TEXT, file_path TEXT, file_size_bytes INTEGER, title TEXT, artist TEXT,
                duration_ms INTEGER, waveform_peaks_path TEXT, artwork_path TEXT
            );
            CREATE TABLE track_export_identity (track_id TEXT, master_content_id INTEGER);
            CREATE TABLE track_transcodes (track_id TEXT, format TEXT, file_path TEXT);
            INSERT INTO app_settings VALUES ('export_master_db_id_v1', '42', 'now');
            "#,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tracks VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                "t1",
                "/music/a.mp3",
                1234,
                "Song",
                "Artist",
                60000,
                dat.to_string_lossy(),
                art.to_string_lossy(),
            ],
        )
        .unwrap();
        conn.execute("INSERT INTO track_export_identity VALUES ('t1', 777)", [])
            .unwrap();

        let index = EngineLocalSources::load(&conn, dir.path()).unwrap();
        let source = index.find(&ParsedPdb::default(), &test_row()).unwrap();
        let analysis = source.analysis.unwrap();
        assert_eq!(analysis.dat, dat);
        assert_eq!(analysis.ext, ext);
        assert_eq!(source.artwork.as_deref(), Some(art.as_path()));
    }

    #[test]
    fn falls_back_to_the_content_fingerprint_without_an_export_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut anlz = vec![0u8; 28];
        anlz[..4].copy_from_slice(b"PMAI");
        let dat = dir.path().join("a.DAT");
        std::fs::write(&dat, &anlz).unwrap();
        std::fs::write(dir.path().join("a.EXT"), &anlz).unwrap();

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT, updated_at TEXT);
            CREATE TABLE tracks (
                id TEXT, file_path TEXT, file_size_bytes INTEGER, title TEXT, artist TEXT,
                duration_ms INTEGER, waveform_peaks_path TEXT, artwork_path TEXT
            );
            CREATE TABLE track_export_identity (track_id TEXT, master_content_id INTEGER);
            CREATE TABLE track_transcodes (track_id TEXT, format TEXT, file_path TEXT);
            "#,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tracks VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
            rusqlite::params![
                "t1",
                "/music/a.mp3",
                1234,
                "Song",
                "Artist",
                60000,
                dat.to_string_lossy(),
            ],
        )
        .unwrap();

        let index = EngineLocalSources::load(&conn, dir.path()).unwrap();
        let row = PdbTrackRow {
            id: 1,
            file_size_bytes: Some(1234),
            duration_seconds: Some(60),
            title: "Song".to_string(),
            ..Default::default()
        };
        let parsed = ParsedPdb {
            artists: HashMap::from([(1, "Artist".to_string())]),
            ..Default::default()
        };
        let row = PdbTrackRow {
            artist_id: 1,
            ..row
        };
        assert!(index.find(&parsed, &row).is_some());
    }

    #[test]
    fn analysis_path_is_normalized_to_dat() {
        let dir = tempfile::tempdir().unwrap();
        let mut anlz = vec![0u8; 28];
        anlz[..4].copy_from_slice(b"PMAI");
        let ext = dir.path().join("TRACK.EXT");
        std::fs::write(&ext, &anlz).unwrap();
        let dat = dir.path().join("TRACK.DAT");
        std::fs::write(&dat, &anlz).unwrap();
        let files = analysis_from_path(dir.path(), ext.to_str().unwrap()).unwrap();
        assert_eq!(files.dat, dat);
        assert_eq!(files.ext, ext);
    }
}
