//! The stick's export stamps: which installs of the app exported to it, and
//! when each of its playlists was last exported. They sit in `drive.json`
//! (`usb::identity`), so another computer sees them; the library's own record
//! covers only the exports made on this one.
//!
//! What the PDB and eDB hold (tracks, their order, cues) is not repeated
//! here. The export log beside `drive.json` is still written and read; the
//! stamps take its place at 1.0.0.

use super::identity::{read_export_stamps, update_export_stamps};
use super::playlist_tree::moved_playlist_paths;
use super::playlist_tree::{PendingTree, UsbTreeNode};
use crate::models::Playlist;
use crate::service::export::{UsbPlaylistNames, normalize_playlist_name_for_compare};
use crate::service::{BackendService, SETTING_EXPORT_MASTER_DB_ID};
use crate::usb_playlist_path::{PATH_SEPARATOR, PlaylistPath};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// One install of the app (one data directory) that exported to the stick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct InstallStamp {
    /// The `masterDbId` it gives the rows it adds to the PDB and eDB.
    pub(crate) master_db_id: i64,
    #[serde(default)]
    pub(crate) app_version: String,
    /// Its newest export's time, the same string its library remembers for
    /// the drive (`usb_devices.last_export_at`).
    pub(crate) last_export: String,
}

/// The last export of one of the stick's playlists, from any computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PlaylistStamp {
    /// The folders it is in on the stick, outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) folders: Vec<String>,
    pub(crate) name: String,
    pub(crate) exported_at: String,
    #[serde(default)]
    pub(crate) app_version: String,
    /// The install that exported it ([`InstallStamp::master_db_id`]).
    pub(crate) master_db_id: i64,
    pub(crate) tracks: usize,
}

impl PlaylistStamp {
    fn path(&self) -> PlaylistPath {
        PlaylistPath {
            folders: self.folders.clone(),
            name: self.name.clone(),
        }
    }
}

/// Both lists, as `drive.json` holds them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ExportStamps {
    pub(crate) installs: Vec<InstallStamp>,
    pub(crate) playlists: Vec<PlaylistStamp>,
}

/// A playlist just written to the stick, as the library names it.
pub(crate) struct ExportedPlaylistStamp {
    /// Its library folders; empty at the top level, where the export writes
    /// into a playlist of that name in any of the stick's folders.
    pub(crate) folders: Vec<String>,
    pub(crate) name: String,
    pub(crate) exported_at: String,
    pub(crate) tracks: usize,
}

/// A path as the export pairs playlists by it.
fn pairing_key(path: &PlaylistPath) -> String {
    normalize_playlist_name_for_compare(&path.display())
}

impl ExportStamps {
    /// The last export `master_db_id` made to this stick.
    pub(crate) fn last_export_of(&self, master_db_id: i64) -> Option<&str> {
        self.installs
            .iter()
            .find(|install| install.master_db_id == master_db_id)
            .map(|install| install.last_export.as_str())
    }

    fn set_install(&mut self, master_db_id: i64, last_export: &str) {
        self.installs
            .retain(|install| install.master_db_id != master_db_id);
        self.installs.push(InstallStamp {
            master_db_id,
            app_version: super::app_version::current().to_string(),
            last_export: last_export.to_string(),
        });
    }

    /// `playlist`'s stamp, at the path it has on the stick.
    fn set_playlist(
        &mut self,
        playlist: &ExportedPlaylistStamp,
        master_db_id: i64,
        on_stick: &[PlaylistPath],
    ) {
        let path = path_on_stick(playlist, on_stick);
        let key = pairing_key(&path);
        self.playlists
            .retain(|stamp| pairing_key(&stamp.path()) != key);
        self.playlists.push(PlaylistStamp {
            folders: path.folders,
            name: path.name,
            exported_at: playlist.exported_at.clone(),
            app_version: super::app_version::current().to_string(),
            master_db_id,
            tracks: playlist.tracks,
        });
    }

    /// Drops the stamps of playlists the stick no longer has. Compared by
    /// their canonical path, as the two databases' playlists are.
    fn keep_only(&mut self, on_stick: &[PlaylistPath]) {
        let keys: HashSet<String> = on_stick.iter().map(PlaylistPath::key).collect();
        self.playlists
            .retain(|stamp| keys.contains(&stamp.path().key()));
    }

    /// Gives the stamps of moved playlists their new path.
    fn move_playlists(&mut self, moves: &[(PlaylistPath, PlaylistPath)]) {
        for stamp in &mut self.playlists {
            let key = stamp.path().key();
            if let Some((_, to)) = moves.iter().find(|(from, _)| from.key() == key) {
                stamp.folders.clone_from(&to.folders);
            }
        }
    }

    /// The stamp of the library playlist `name` in `folder_path`, paired as
    /// [`UsbPlaylistNames::contains`] pairs it: one at the top level by its
    /// name in any folder (its newest export), else by the whole path.
    fn of_library_playlist(&self, name: &str, folder_path: Option<&str>) -> Option<&PlaylistStamp> {
        let folder_path = folder_path.filter(|path| !path.is_empty());
        let key = normalize_playlist_name_for_compare(&match folder_path {
            Some(folders) => format!("{folders}{PATH_SEPARATOR}{name}"),
            None => name.to_string(),
        });
        self.playlists
            .iter()
            .filter(|stamp| match folder_path {
                Some(_) => pairing_key(&stamp.path()) == key,
                None => normalize_playlist_name_for_compare(&stamp.name) == key,
            })
            .max_by_key(|stamp| time_of(&stamp.exported_at))
    }
}

/// Where the export put `playlist`: its library folders, or for one at the
/// top level the stick's playlist of that name, at the top level first.
fn path_on_stick(playlist: &ExportedPlaylistStamp, on_stick: &[PlaylistPath]) -> PlaylistPath {
    let exported = PlaylistPath {
        folders: playlist.folders.clone(),
        name: playlist.name.clone(),
    };
    if !exported.folders.is_empty() {
        return exported;
    }
    let key = exported.key();
    on_stick
        .iter()
        .filter(|path| PlaylistPath::key(&name_only(path)) == key)
        .min_by_key(|path| path.folders.len())
        .map(|path| PlaylistPath {
            folders: path.folders.clone(),
            name: exported.name.clone(),
        })
        .unwrap_or(exported)
}

fn name_only(path: &PlaylistPath) -> PlaylistPath {
    PlaylistPath {
        folders: Vec::new(),
        name: path.name.clone(),
    }
}

fn time_of(rfc3339: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(rfc3339.trim()).ok()
}

/// This install's `masterDbId`, when it has exported or repaired anything.
pub(crate) fn own_master_db_id(
    conn: &rusqlite::Connection,
) -> crate::error::BackendResult<Option<i64>> {
    Ok(
        crate::service::app_setting(conn, SETTING_EXPORT_MASTER_DB_ID)?
            .and_then(|id| id.parse().ok()),
    )
}

/// `playlists` with the last export each one's copy on the stick got on
/// another computer, where that is newer than this computer's own record.
/// This install's own stamps don't count: its record says more (an edit of a
/// track's cues clears it).
pub(crate) fn with_exports_from_other_computers(
    playlists: &[Playlist],
    usb_root: &Path,
    on_stick: &UsbPlaylistNames,
    own_master_db_id: Option<i64>,
) -> Vec<Playlist> {
    let mut stamps = read_export_stamps(usb_root);
    stamps
        .playlists
        .retain(|stamp| Some(stamp.master_db_id) != own_master_db_id);
    let usb_name = super::identity::drive_name(usb_root);
    playlists
        .iter()
        .map(|playlist| {
            let mut playlist = playlist.clone();
            let folder_path = playlist.folder_path.as_deref();
            let newer = on_stick
                .contains(&playlist.name, folder_path)
                .then(|| stamps.of_library_playlist(&playlist.name, folder_path))
                .flatten()
                .filter(|stamp| {
                    time_of(&stamp.exported_at)
                        > playlist.last_exported_at.as_deref().and_then(time_of)
                });
            if let Some(stamp) = newer {
                playlist.last_exported_at = Some(stamp.exported_at.clone());
                playlist.last_exported_usb_root = Some(usb_root.to_string_lossy().into_owned());
                playlist.last_exported_usb_name.clone_from(&usb_name);
                playlist.last_exported_track_count = Some(stamp.tracks);
            }
            playlist
        })
        .collect()
}

impl BackendService {
    /// Stamps `exported` on the stick, in one write, and drops the stamps of
    /// playlists that are gone. `last_export` is the export's time for this
    /// install, `None` when a repair wrote the playlist. Call it after the
    /// databases' commit, never before it.
    pub(crate) fn stamp_exported_playlists(
        &self,
        usb_root: &Path,
        master_db_id: i64,
        exported: &[ExportedPlaylistStamp],
        last_export: Option<&str>,
    ) -> std::io::Result<()> {
        let on_stick = self.usb_playlist_paths(usb_root);
        update_export_stamps(usb_root, |stamps| {
            for playlist in exported {
                stamps.set_playlist(
                    playlist,
                    master_db_id,
                    on_stick.as_deref().unwrap_or_default(),
                );
            }
            if let Some(on_stick) = &on_stick {
                stamps.keep_only(on_stick);
            }
            if let Some(last_export) = last_export {
                stamps.set_install(master_db_id, last_export);
            }
        })
    }

    /// Stamps a playlist a repair wrote. It is no export of this install's:
    /// the library remembers no such time for the drive.
    pub(crate) fn stamp_repaired_playlist(&self, usb_root: &Path, playlist: ExportedPlaylistStamp) {
        let own = self.db.connect().and_then(|conn| own_master_db_id(&conn));
        if let Ok(Some(master_db_id)) = own {
            log_failure(self.stamp_exported_playlists(usb_root, master_db_id, &[playlist], None));
        }
    }

    /// Drops the stamps of playlists the stick no longer has, after one was
    /// removed.
    pub(crate) fn drop_stale_playlist_stamps(&self, usb_root: &Path) {
        if let Some(on_stick) = self.usb_playlist_paths(usb_root) {
            log_failure(update_export_stamps(usb_root, |stamps| {
                stamps.keep_only(&on_stick);
            }));
        }
    }

    /// Moves the stamps of the playlists an order edit put in another folder,
    /// themselves or with the folder they are in.
    pub(crate) fn move_playlist_stamps(
        &self,
        usb_root: &Path,
        nodes: &[UsbTreeNode],
        pending: &PendingTree,
    ) {
        let moves = moved_playlist_paths(nodes, pending);
        if !moves.is_empty() {
            log_failure(update_export_stamps(usb_root, |stamps| {
                stamps.move_playlists(&moves);
            }));
        }
    }
}

/// A stamp that can't be written is not a failed write: the databases are on
/// the stick, and the next export writes it again.
pub(crate) fn log_failure(result: std::io::Result<()>) {
    if let Err(err) = result {
        crate::logging::emit(
            crate::logging::Level::Warn,
            "usb-stamps",
            &format!("the USB was written, but its export stamps could not be: {err}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(folders: &[&str], name: &str) -> PlaylistPath {
        PlaylistPath {
            folders: folders.iter().map(ToString::to_string).collect(),
            name: name.to_string(),
        }
    }

    fn exported(folders: &[&str], name: &str, at: &str) -> ExportedPlaylistStamp {
        ExportedPlaylistStamp {
            folders: folders.iter().map(ToString::to_string).collect(),
            name: name.to_string(),
            exported_at: at.to_string(),
            tracks: 3,
        }
    }

    #[test]
    fn each_install_and_playlist_keeps_one_stamp() {
        let on_stick = [path(&[], "Warmup"), path(&["Sets"], "Peak")];
        let mut stamps = ExportStamps::default();
        for (install, at) in [
            (1, "2026-12-01T10:00:00+02:00"),
            (2, "2026-12-02T10:00:00+02:00"),
            (1, "2026-12-03T10:00:00+02:00"),
        ] {
            stamps.set_playlist(&exported(&[], "Warmup", at), install, &on_stick);
            stamps.set_install(install, at);
        }
        assert_eq!(stamps.playlists.len(), 1);
        assert_eq!(stamps.playlists[0].master_db_id, 1);
        assert_eq!(stamps.installs.len(), 2);
        assert_eq!(stamps.last_export_of(1), Some("2026-12-03T10:00:00+02:00"));
        assert_eq!(stamps.last_export_of(2), Some("2026-12-02T10:00:00+02:00"));
        assert_eq!(stamps.last_export_of(3), None);

        // A top-level playlist is stamped where the export wrote it.
        stamps.set_playlist(
            &exported(&[], "Peak", "2026-12-04T10:00:00+02:00"),
            1,
            &on_stick,
        );
        assert_eq!(stamps.playlists[1].folders, ["Sets"]);
        assert!(stamps.of_library_playlist("peak", None).is_some());
        assert!(stamps.of_library_playlist("Peak", Some("Sets")).is_some());
        assert!(stamps.of_library_playlist("Peak", Some("Other")).is_none());

        stamps.keep_only(&on_stick[..1]);
        assert_eq!(stamps.playlists.len(), 1);
        assert_eq!(stamps.playlists[0].name, "Warmup");
    }
}
