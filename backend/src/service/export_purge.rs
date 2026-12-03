//! Purge export: afterwards the stick holds only the chosen playlists.
//!
//! Both databases start over empty, as `initialize_usb` makes them, keeping
//! what the stick itself is: its name, the day it was made, its background
//! color and its player menu. The export then writes the chosen playlists
//! into them, reusing every track, analysis bundle and artwork file already
//! on the stick, so nothing is copied again. Once both databases are on the
//! stick, every file in its music, analysis and artwork folders that neither
//! database points at is deleted, and the Engine DJ library starts over
//! without its play history. A file in a library source folder on the stick
//! is never deleted, nor counted as deleted: it is the library's music.

use super::BackendService;
use super::export_helpers::{
    ExportManifest, ExportTrackData, analysis_bundle_path_variants,
    canonicalize_track_path_identity, collect_manifest_referenced_paths,
    exported_media_target_path, usb_relative_path,
};
use super::track_matching::{ContentFingerprint, content_fingerprint_key};
use super::usb::cache::usb_track_size_key;
use super::usb::root::{canonicalize_or_self, resolve_usb_side_path};
use super::usb::staging::{self, DbKind, UsbDatabases, UsbDatabasesExt};
use super::usb::track_facts::UsbTrackFacts;
use super::usb::vendor_compat::{
    USB_ANALYSIS_DIR, USB_ARTWORK_DIR, USB_CONTENTS_DIR, USB_VENDOR_ROOT_DIR,
};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging;
use crate::models::{Playlist, WarningEntry};
use crate::pdb_reader::ParsedPdb;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// What a purge export deletes from the stick, for its confirmation.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PurgeSummary {
    /// Playlists on the stick that aren't among the chosen ones.
    pub(crate) other_playlists: usize,
    pub(crate) history_sessions: usize,
    /// Tracks on the stick no chosen playlist has.
    pub(crate) tracks: usize,
    /// Their audio, by the sizes the databases recorded.
    pub(crate) bytes: u64,
}

/// The library's source folders that hold part of the stick, or the whole
/// of it: the purge deletes nothing in them.
#[derive(Debug, Default)]
pub(crate) struct SourceFoldersOnStick(Vec<PathBuf>);

impl SourceFoldersOnStick {
    pub(crate) fn read(conn: &rusqlite::Connection, usb_root: &Path) -> BackendResult<Self> {
        let stick = canonicalize_or_self(usb_root.to_path_buf());
        Ok(Self(
            super::source_roots::LibrarySources::load(conn)?
                .roots
                .iter()
                .map(|root| canonicalize_or_self(PathBuf::from(root)))
                .filter(|root| root.starts_with(&stick) || stick.starts_with(root))
                .collect(),
        ))
    }

    /// Whether `path` (resolved on the stick) is in one of them.
    fn hold(&self, path: &Path) -> bool {
        self.0.iter().any(|root| path.starts_with(root))
    }
}

/// The stick's tracks no chosen track matches, and their recorded audio
/// size: what the purge deletes. A chosen track keeps the stick's track with
/// its content fingerprint, or the one at the path the export would give it
/// (or its own file, for a track played from this stick): the rules the
/// export itself reuses a file by. A track in a source folder stays.
pub(crate) fn tracks_purged(
    usb_root: &Path,
    facts: &UsbTrackFacts,
    tracks: &[ExportTrackData],
    sources: &SourceFoldersOnStick,
) -> (usize, u64) {
    let media_root = usb_root.join(USB_CONTENTS_DIR);
    let mut fingerprints = HashSet::<ContentFingerprint>::new();
    let mut paths = HashSet::<String>::new();
    for track in tracks {
        if let Some(fingerprint) =
            content_fingerprint_key(track.file_size_bytes, &track.title, &track.artist)
        {
            fingerprints.insert(fingerprint);
        }
        let source = Path::new(&track.file_path);
        let target = exported_media_target_path(
            &media_root,
            source,
            &track.artist,
            track.album.as_deref(),
            &track.title,
            &crate::audio_format::export_extension(source),
        );
        for path in [target.as_path(), source] {
            if let Some(relative) = usb_relative_path(usb_root, path) {
                paths.insert(canonicalize_track_path_identity(&relative));
            }
        }
    }
    facts
        .by_path
        .iter()
        .filter(|(key, fact)| {
            !paths.contains(*key)
                && fact
                    .fingerprint
                    .as_ref()
                    .is_none_or(|fingerprint| !fingerprints.contains(fingerprint))
                && resolve_usb_side_path(usb_root, &fact.path)
                    .is_none_or(|path| !sources.hold(&path))
        })
        .fold((0, 0), |(count, bytes), (_, fact)| {
            (count + 1, bytes + u64::from(fact.size.unwrap_or(0)))
        })
}

impl BackendService {
    /// What a purge export of `chosen` (their tracks: `tracks`) deletes from
    /// the stick, from its staged databases.
    pub(crate) fn purge_summary(
        &self,
        usb_root: &Path,
        chosen: &[&Playlist],
        tracks: &[ExportTrackData],
    ) -> BackendResult<PurgeSummary> {
        let databases = UsbDatabases::present(usb_root)?;
        let staged = databases
            .pdb()
            .map(|path| self.parsed_staged_pdb(path))
            .transpose()?;
        let parsed = staged.as_deref().map(|staged| &*staged.parsed);
        let edb = databases
            .as_ref()
            .and_then(|databases| databases.open_edb(&mut Vec::new()));
        let facts = UsbTrackFacts::read(parsed, edb.as_ref());
        let sources = SourceFoldersOnStick::read(&*self.db.connect()?, usb_root)?;
        let (tracks, bytes) = tracks_purged(usb_root, &facts, tracks, &sources);
        let names = self.usb_playlist_names(usb_root);
        let chosen_on_stick = chosen
            .iter()
            .filter(|playlist| names.contains(&playlist.name, playlist.folder_path.as_deref()))
            .count();
        Ok(PurgeSummary {
            other_playlists: names.len().saturating_sub(chosen_on_stick),
            history_sessions: super::usb::history::history_session_count(parsed, edb.as_ref()),
            tracks,
            bytes,
        })
    }
}

/// The confirmation before a purge export of `chosen` playlists to the stick
/// named `usb_name`.
pub(crate) fn purge_confirm_text(
    usb_root: &Path,
    usb_name: &str,
    chosen: usize,
    summary: &PurgeSummary,
) -> String {
    let mut text = tr::export_purge_confirm(
        usb_name,
        chosen,
        summary.other_playlists,
        summary.history_sessions,
        summary.tracks,
        crate::utils::byte_size(summary.bytes),
    )
    .render();
    if crate::engine_db::engine_db_dir(usb_root).is_dir() {
        text.push(' ');
        text.push_str(&tr::export_purge_confirm_engine().render());
    }
    text
}

/// What the stick itself is, carried over into the empty databases.
struct StickIdentity {
    created_date: Option<String>,
    device_name: Option<String>,
    background_color: Option<u8>,
    menu_kinds: Option<Vec<u32>>,
}

fn read_stick_identity(session: &mut staging::UsbWriteSession<'_>) -> BackendResult<StickIdentity> {
    // Read through its own connection, before the session opens one.
    let menu_kinds = super::repair::shown_player_menu_kinds(session.usb_root());
    let pdb_color = match session.pdb_path()? {
        Some(path) => {
            let bytes = std::fs::read(path)?;
            let page_size = crate::utils::read_u32_le_at(&bytes, 4).unwrap_or(0) as usize;
            crate::pdb_writer::t19_background_color(&bytes, page_size)
        }
        None => None,
    };
    let property = match session.edb()? {
        Some(conn) => conn
            .query_row(
                "SELECT deviceName, createdDate, backGroundColorType FROM property LIMIT 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                },
            )
            .ok(),
        None => None,
    };
    let (device_name, created_date, edb_color) = property.unwrap_or_default();
    Ok(StickIdentity {
        created_date: created_date.filter(|date| !date.trim().is_empty()),
        device_name: device_name.filter(|name| !name.trim().is_empty()),
        background_color: edb_color
            .and_then(|color| u8::try_from(color).ok())
            .or(pdb_color),
        menu_kinds,
    })
}

/// Puts empty databases in place of the stick's two in `session`, keeping
/// the stick's name, the day it was made, its background color and its
/// player menu. The export writes into them next; nothing reaches the stick
/// before the session's commit.
pub(crate) fn start_from_empty_databases(
    session: &mut staging::UsbWriteSession<'_>,
    warnings: &mut Vec<WarningEntry>,
) -> BackendResult<()> {
    let identity = read_stick_identity(session)?;
    let created_date = identity
        .created_date
        .clone()
        .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    session.recreate_database(DbKind::Pdb, &created_date)?;
    session.recreate_database(DbKind::Edb, &created_date)?;
    if let Some(conn) = session.edb()? {
        if let Some(name) = &identity.device_name {
            conn.execute("UPDATE property SET deviceName = ?1", [name])?;
        }
        if let Some(color) = identity.background_color {
            conn.execute(
                "UPDATE property SET backGroundColorType = ?1",
                [i64::from(color)],
            )?;
        }
    }
    if let Some(color) = identity.background_color
        && let Some(path) = session.pdb_path()?
    {
        let mut bytes = std::fs::read(&path)?;
        let page_size = crate::utils::read_u32_le_at(&bytes, 4).unwrap_or(0) as usize;
        if crate::pdb_writer::set_t19_background_color(&mut bytes, page_size, color)? {
            session.write_pdb(&bytes)?;
        }
    }
    if let Some(kinds) = &identity.menu_kinds {
        super::repair::write_player_menu_kinds_in(session, kinds, warnings)?;
    }
    logging::debug(
        "export",
        "purge: both databases start over empty, the stick's name, color and menu kept",
    );
    Ok(())
}

/// Every file the stick's databases point at (tracks, their analysis
/// bundles, their artwork with its `_m` size), as `usb_track_size_key`s.
fn files_in_use(usb_root: &Path) -> BackendResult<HashSet<String>> {
    let mut in_use = HashSet::new();
    let mut add = |path: &str| {
        let path = path.trim();
        if !path.is_empty() {
            in_use.insert(usb_track_size_key(path));
        }
    };
    let databases = UsbDatabases::present(usb_root)?;
    if let Some(pdb) = databases.pdb() {
        let parsed: ParsedPdb = crate::pdb_reader::parse_pdb(pdb)?;
        for track in &parsed.tracks {
            add(&track.track_file_path);
            for variant in analysis_bundle_path_variants(&track.anlz_path) {
                add(&variant);
            }
        }
        for artwork in parsed.artworks.values() {
            add(artwork);
            add(&medium_artwork(artwork));
        }
    }
    if let Some(conn) = databases.as_ref().and_then(UsbDatabases::open_edb_writable) {
        let mut paths = Vec::<String>::new();
        for sql in [
            "SELECT path FROM content WHERE path IS NOT NULL",
            "SELECT analysisDataFilePath FROM content WHERE analysisDataFilePath IS NOT NULL",
            "SELECT path FROM image WHERE path IS NOT NULL",
        ] {
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                paths.push(row?);
            }
        }
        for path in &paths {
            for variant in analysis_bundle_path_variants(path) {
                add(&variant);
            }
            add(&medium_artwork(path));
        }
    }
    Ok(in_use)
}

/// An artwork file's medium size, which the players read beside it.
fn medium_artwork(path: &str) -> String {
    path.replace(".jpg", "_m.jpg").replace(".png", "_m.png")
}

/// What [`delete_unused_files`] deleted.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PurgedFiles {
    pub(crate) files: usize,
    pub(crate) bytes: u64,
}

/// Deletes every file in the stick's `Contents`, `PIONEER/USBANLZ` and
/// `PIONEER/Artwork` folders that neither database points at, then the
/// folders left empty. Files directly in `USBANLZ` or `Artwork` (rekordbox's
/// own, like `USBMNG.DAT`) and files in a library source folder stay. Refuses to delete anything when a file the
/// export's `manifests` point at isn't one the databases do: the databases
/// on the stick aren't the ones this export wrote.
pub(crate) fn delete_unused_files(
    usb_root: &Path,
    manifests: &[&ExportManifest],
    sources: &SourceFoldersOnStick,
) -> BackendResult<PurgedFiles> {
    let in_use = files_in_use(usb_root)?;
    if let Some(missing) = manifests
        .iter()
        .flat_map(|manifest| collect_manifest_referenced_paths(usb_root, manifest))
        .find(|path| !in_use.contains(&usb_track_size_key(path)))
    {
        return Err(BackendError::Internal(format!(
            "purge deleted nothing: the USB's databases don't point at {missing}, which the export wrote"
        )));
    }
    let mut purged = PurgedFiles::default();
    for (folder, keep_top_level) in [
        (format!("/{USB_CONTENTS_DIR}/"), false),
        (format!("/{USB_VENDOR_ROOT_DIR}/{USB_ANALYSIS_DIR}/"), true),
        (format!("/{USB_VENDOR_ROOT_DIR}/{USB_ARTWORK_DIR}/"), true),
    ] {
        let Some(root) = resolve_usb_side_path(usb_root, &folder).filter(|path| path.is_dir())
        else {
            continue;
        };
        if !root.starts_with(usb_root) {
            continue;
        }
        let mut emptied = Vec::<PathBuf>::new();
        for entry in WalkDir::new(&root).min_depth(1).follow_links(false) {
            let entry = entry.map_err(|err| BackendError::Internal(err.to_string()))?;
            if entry.file_type().is_dir() {
                emptied.push(entry.into_path());
                continue;
            }
            if (keep_top_level && entry.depth() == 1) || sources.hold(entry.path()) {
                continue;
            }
            let Some(relative) = usb_relative_path(usb_root, entry.path()) else {
                continue;
            };
            if in_use.contains(&usb_track_size_key(&relative)) {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            std::fs::remove_file(entry.path())?;
            purged.files += 1;
            purged.bytes += size;
        }
        // Deepest first, so a folder whose folders were all emptied goes too.
        emptied.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
        for dir in emptied {
            let _ = std::fs::remove_dir(dir);
        }
    }
    logging::debug(
        "export",
        format!(
            "purge deleted {} ({})",
            crate::utils::counted(purged.files, "unused file", "unused files"),
            crate::utils::byte_size(purged.bytes).render()
        ),
    );
    Ok(purged)
}

/// Deletes the Engine DJ library and its play history, when the stick has
/// one; the export writes a new library after this when the stick's Engine
/// DJ setting is on.
pub(crate) fn forget_engine_history(usb_root: &Path) -> BackendResult<()> {
    let dir = crate::engine_db::engine_db_dir(usb_root);
    if dir.is_dir() && crate::engine_db::remove_library_and_history(&dir)? {
        logging::debug(
            "export",
            "purge deleted the Engine DJ library and its history",
        );
    }
    Ok(())
}

impl BackendService {
    /// Forgets which files the playlists not in `kept` owned on this stick:
    /// the purge deleted them with their playlists.
    pub(crate) fn forget_purged_owned_files(
        &self,
        usb_root: &Path,
        kept: &[String],
    ) -> BackendResult<()> {
        let prefix = super::export_helpers::export_owned_files_setting_key(usb_root, "");
        let kept = kept
            .iter()
            .map(|id| super::export_helpers::export_owned_files_setting_key(usb_root, id))
            .collect::<HashSet<_>>();
        let conn = self.db.connect()?;
        let keys = {
            let mut stmt =
                conn.prepare("SELECT key FROM app_settings WHERE substr(key, 1, length(?1)) = ?1")?;
            stmt.query_map([&prefix], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?
        };
        for key in keys.iter().filter(|key| !kept.contains(*key)) {
            conn.execute("DELETE FROM app_settings WHERE key = ?1", [key])?;
        }
        Ok(())
    }
}
