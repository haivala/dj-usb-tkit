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
    ExportManifest, ExportTrackData, collect_manifest_referenced_paths, exported_media_target_path,
    is_safe_export_owned_path, normalize_owned_export_path, track_row_files, usb_path_key,
    usb_relative_path,
};
use super::track_matching::{ContentFingerprint, content_fingerprint_key};
use super::usb::root::{canonicalize_or_self, resolve_usb_side_path};
use super::usb::staging::{self, DbKind, UsbDatabases, UsbDatabasesExt};
use super::usb::track_facts::{UsbTrackFact, UsbTrackFacts};
use super::usb::vendor_compat::{USB_CONTENTS_DIR, USB_CONTENTS_PREFIX, VendorDir};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging;
use crate::models::WarningEntry;
use crate::pdb::reader::ParsedPdb;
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
    /// The files of those tracks: audio, analysis bundles and artwork,
    /// each once, by their size on disk. Files a kept track or a library
    /// source folder holds are not counted.
    pub(crate) bytes: u64,
}

/// The library's source folders that hold part of the stick, or the whole
/// of it: the purge deletes nothing in them.
#[derive(Debug, Default)]
pub(crate) struct SourceFoldersOnStick {
    /// The stick's root, resolved on disk once.
    stick: PathBuf,
    roots: Vec<PathBuf>,
}

impl SourceFoldersOnStick {
    pub(crate) fn read(conn: &rusqlite::Connection, usb_root: &Path) -> BackendResult<Self> {
        let stick = canonicalize_or_self(usb_root.to_path_buf());
        let roots = super::source_roots::LibrarySources::load(conn)?
            .roots
            .iter()
            .map(|root| canonicalize_or_self(PathBuf::from(root)))
            .filter(|root| root.starts_with(&stick) || stick.starts_with(root))
            .collect();
        Ok(Self { stick, roots })
    }

    /// Whether `path` (resolved on the stick) is in one of them.
    fn hold(&self, path: &Path) -> bool {
        self.roots.iter().any(|root| path.starts_with(root))
    }

    /// [`Self::hold`] for a path a database stores, without a disk lookup
    /// per path: resolved by name, a path on the stick placed under the
    /// stick's resolved root.
    fn hold_stored(&self, usb_root: &Path, stored: &str) -> bool {
        if self.roots.is_empty() {
            return false;
        }
        let Some(path) = super::usb::root::resolve_usb_side_path_lexical(usb_root, stored) else {
            return false;
        };
        match path.strip_prefix(usb_root) {
            Ok(rel) => self.hold(&self.stick.join(rel)),
            Err(_) => self.hold(&path),
        }
    }
}

/// The stick's tracks an export of some tracks keeps: each one's content
/// fingerprint, the path the export would give it, and its own file (for a
/// track played from this stick) — the rules the export itself reuses a file
/// by.
pub(crate) struct KeptTracks {
    fingerprints: HashSet<ContentFingerprint>,
    /// `usb_path_key`s.
    paths: HashSet<String>,
}

impl KeptTracks {
    pub(crate) fn of(usb_root: &Path, tracks: &[ExportTrackData]) -> Self {
        let media_root = usb_root.join(USB_CONTENTS_DIR);
        let mut fingerprints = HashSet::new();
        let mut paths = HashSet::new();
        for track in tracks {
            fingerprints.extend(content_fingerprint_key(
                track.file_size_bytes,
                &track.title,
                &track.artist,
            ));
            let source = Path::new(&track.file_path);
            let target = exported_media_target_path(
                &media_root,
                source,
                &track.artist,
                track.album.as_deref(),
                &track.title,
                &crate::track_formats::export_extension(source),
            );
            for path in [target.as_path(), source] {
                paths.extend(usb_relative_path(usb_root, path).map(|rel| usb_path_key(&rel)));
            }
        }
        Self {
            fingerprints,
            paths,
        }
    }

    fn holds(&self, key: &str, fact: &UsbTrackFact) -> bool {
        self.paths.contains(key)
            || fact
                .fingerprint
                .as_ref()
                .is_some_and(|fingerprint| self.fingerprints.contains(fingerprint))
    }

    /// Every file the kept tracks' rows in `facts` name, as `usb_path_key`s.
    pub(crate) fn files(&self, usb_root: &Path, facts: &UsbTrackFacts) -> HashSet<String> {
        facts
            .by_path
            .iter()
            .filter(|(key, fact)| self.holds(key, fact))
            .flat_map(|(_, fact)| fact.files.paths())
            .filter_map(|path| file_key(usb_root, &path))
            .chain(self.paths.iter().cloned())
            .collect()
    }
}

/// The key two rows' files are compared by, however their paths are written.
pub(crate) fn file_key(usb_root: &Path, path: &str) -> Option<String> {
    normalize_owned_export_path(usb_root, path).map(|path| usb_path_key(&path))
}

/// The stick's tracks no chosen track matches ([`KeptTracks`]), and what
/// their files take on the stick: what the purge deletes. A track in a
/// source folder stays, and so does a file a kept track also names.
pub(crate) fn tracks_purged(
    usb_root: &Path,
    facts: &UsbTrackFacts,
    tracks: &[ExportTrackData],
    sources: &SourceFoldersOnStick,
) -> (usize, u64) {
    let chosen = KeptTracks::of(usb_root, tracks);
    let (kept, dropped): (Vec<_>, Vec<_>) = facts.by_path.iter().partition(|(key, fact)| {
        chosen.holds(key, fact) || sources.hold_stored(usb_root, &fact.path)
    });
    let mut kept_files = chosen.paths.clone();
    kept_files.extend(
        kept.iter()
            .flat_map(|(_, fact)| fact.files.paths())
            .filter_map(|path| file_key(usb_root, &path)),
    );
    let files = dropped
        .iter()
        .flat_map(|(_, fact)| fact.files.paths())
        .filter(|path| {
            file_key(usb_root, path).is_some_and(|key| !kept_files.contains(&key))
                && !sources.hold_stored(usb_root, path)
        })
        .collect::<Vec<_>>();
    (dropped.len(), files_size_on_stick(usb_root, &files))
}

/// What deleting `paths` frees on the stick: each file once, by its size on
/// disk in whole clusters. A missing file, or one outside the folders an
/// export may delete from, frees nothing.
pub(crate) fn files_size_on_stick(usb_root: &Path, paths: &[String]) -> u64 {
    let cluster = super::usb::root::cluster_size(usb_root);
    let mut seen = HashSet::new();
    paths
        .iter()
        .filter_map(|path| normalize_owned_export_path(usb_root, path))
        .filter(|path| is_safe_export_owned_path(usb_root, path) && seen.insert(usb_path_key(path)))
        .filter_map(|path| {
            let file = super::usb::root::resolve_usb_side_path_lexical(usb_root, &path)?;
            let meta = std::fs::metadata(file).ok().filter(|meta| meta.is_file())?;
            Some(cluster_round_up(meta.len(), cluster))
        })
        .sum()
}

/// `bytes` rounded up to whole clusters; unchanged for an unknown (zero)
/// cluster size.
pub(crate) fn cluster_round_up(bytes: u64, cluster_size: u64) -> u64 {
    if cluster_size == 0 {
        bytes
    } else {
        bytes.div_ceil(cluster_size).saturating_mul(cluster_size)
    }
}

impl BackendService {
    /// What a purge export of `chosen` (each list's name and folders; their
    /// tracks: `tracks`) deletes from the stick, from its staged databases.
    pub(crate) fn purge_summary(
        &self,
        usb_root: &Path,
        chosen: &[(String, Option<String>)],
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
            .filter(|(name, folder_path)| names.contains(name, folder_path.as_deref()))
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
    if enginedb::engine_db_dir(usb_root).is_dir() {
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
        Some(path) => crate::pdb::t19::t19_background_color(&std::fs::read(path)?),
        None => None,
    };
    let crate::edb::EdbProperty {
        device_name,
        created_date,
        background_color: edb_color,
    } = match session.edb()? {
        Some(conn) => crate::edb::read_property(conn),
        None => None,
    }
    .unwrap_or_default();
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
        .unwrap_or_else(crate::utils::local_today);
    session.recreate_database(DbKind::Pdb, &created_date)?;
    session.recreate_database(DbKind::Edb, &created_date)?;
    if let Some(conn) = session.edb()? {
        if let Some(name) = &identity.device_name {
            crate::edb::set_device_name(conn, name)?;
        }
        if let Some(color) = identity.background_color {
            crate::edb::set_background_color(conn, color)?;
        }
    }
    if let Some(color) = identity.background_color
        && let Some(path) = session.pdb_path()?
    {
        let mut bytes = std::fs::read(&path)?;
        if crate::pdb::t19::set_t19_background_color(&mut bytes, color)? {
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

/// Every file any row of the stick's databases, as staged, names (`track_row_files` of
/// each track row, both sizes of each artwork row, linked to a track or
/// not), as `usb_path_key`s. Every row counts, held by a playlist or
/// not, so no row is left naming a deleted file.
fn files_in_use(usb_root: &Path) -> BackendResult<HashSet<String>> {
    let mut rows = Vec::<Vec<String>>::new();
    let databases = UsbDatabases::present(usb_root)?;
    if let Some(pdb) = databases.pdb() {
        let parsed: ParsedPdb = crate::pdb::reader::parse_pdb(pdb)?;
        rows.extend(parsed.tracks.iter().map(|track| {
            track_row_files(
                Some(&track.track_file_path),
                Some(&track.anlz_path),
                parsed.artworks.get(&track.artwork_id).map(String::as_str),
            )
        }));
        rows.extend(
            parsed
                .artworks
                .values()
                .map(|artwork| track_row_files(None, None, Some(artwork))),
        );
    }
    if let Some(conn) = databases.as_ref().and_then(UsbDatabases::open_edb_writable) {
        rows.extend(crate::edb::read_content_files(&conn)?.into_iter().map(
            |(_, path, analysis, artwork)| {
                track_row_files(path.as_deref(), analysis.as_deref(), artwork.as_deref())
            },
        ));
        for image in crate::edb::read_image_paths(&conn)? {
            rows.push(track_row_files(None, None, Some(&image)));
        }
    }
    Ok(rows
        .iter()
        .flatten()
        .map(|path| usb_path_key(path.trim()))
        .collect())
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
/// export's `manifests` point at isn't one the databases do: the staged
/// databases aren't the ones this export wrote.
pub(crate) fn delete_unused_files(
    usb_root: &Path,
    manifests: &[&ExportManifest],
    sources: &SourceFoldersOnStick,
) -> BackendResult<PurgedFiles> {
    let in_use = files_in_use(usb_root)?;
    if let Some(missing) = manifests
        .iter()
        .flat_map(|manifest| collect_manifest_referenced_paths(usb_root, manifest))
        .find(|path| !in_use.contains(&usb_path_key(path)))
    {
        return Err(BackendError::Internal(format!(
            "purge deleted nothing: the USB's databases don't point at {missing}, which the export wrote"
        )));
    }
    let mut purged = PurgedFiles::default();
    for (folder, keep_top_level) in [
        (USB_CONTENTS_PREFIX.to_string(), false),
        (VendorDir::of(usb_root).analysis_prefix(), true),
        (VendorDir::of(usb_root).artwork_prefix(), true),
    ] {
        let Some(root) = resolve_usb_side_path(usb_root, &folder).filter(|path| path.is_dir())
        else {
            continue;
        };
        if !root.starts_with(usb_root) {
            continue;
        }
        for entry in WalkDir::new(&root).min_depth(1).follow_links(false) {
            let entry = entry.map_err(|err| BackendError::Internal(err.to_string()))?;
            if entry.file_type().is_dir() {
                continue;
            }
            if (keep_top_level && entry.depth() == 1) || sources.hold(entry.path()) {
                continue;
            }
            let Some(relative) = usb_relative_path(usb_root, entry.path()) else {
                continue;
            };
            if in_use.contains(&usb_path_key(&relative)) {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            std::fs::remove_file(entry.path())?;
            purged.files += 1;
            purged.bytes += size;
        }
        super::usb::stick_files::remove_empty_dirs_below(&root);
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
    let dir = enginedb::engine_db_dir(usb_root);
    if dir.is_dir() && enginedb::remove_library_and_history(&dir)? {
        logging::debug(
            "export",
            "purge deleted the Engine DJ library and its history",
        );
    }
    Ok(())
}
