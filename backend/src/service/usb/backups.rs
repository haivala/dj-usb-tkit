//! USB database backups: the timestamped PDB/eDB copies every change to a
//! stick starts with, and where they are kept. The newest backup always
//! stays on the USB (so at least one restore point travels with the drive to
//! any computer); older ones are archived to this computer's cache for the
//! drive (`usb::staging::backups_dir_for`) so they stop using space on the
//! stick. A user-set retention count (`SETTING_UI_BACKUP_RETENTION_COUNT`)
//! caps the combined count, pruning the oldest cached backups first.
//!
//! Archiving needs a named drive (`usb::identity`): an unnamed drive has no
//! stable cache folder, so its backups all stay on the USB.
//!
//! Also backs the "Backups" panel: list, restore, delete.

use super::root::resolve_usb_root;
use super::staging::{DbKind, SessionBackup};
use super::vendor_compat::{vendor_db_dir, vendor_edb_path, vendor_pdb_path};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::models::{
    DeleteUsbBackupData, DeleteUsbBackupRequest, ListUsbBackupsData, ListUsbBackupsRequest,
    RestoreUsbBackupData, RestoreUsbBackupRequest, UsbBackupEntry, UsbBackupFile, WarningEntry,
};
use crate::service::{
    BackendService, DEFAULT_BACKUP_RETENTION_COUNT, SETTING_UI_BACKUP_RETENTION_COUNT,
};
use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The files of one backup: each database's copy is `{stem}_{timestamp}.{ext}`,
/// the timestamp shared by the pair and fixed-width (`%Y-%m-%d_%H-%M-%S`), so
/// name order is time order.
const BACKUP_FILES: [(DbKind, &str, &str); 2] = [
    (DbKind::Pdb, "export", "pdb"),
    (DbKind::Edb, "exportLibrary", "db"),
];

fn backup_file_name(stem: &str, timestamp: &str, ext: &str) -> String {
    format!("{stem}_{timestamp}.{ext}")
}

/// Sidecar recording why a backup was taken (e.g. "Before export"), written
/// next to its database copies under the same timestamp.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct BackupReason {
    pub reason: String,
    /// Playlist count on the drive at backup time, or `None` for backups
    /// predating this field. See `backup_usb_databases_with_retention` for
    /// how this is resolved (fresh parse vs. carried forward).
    #[serde(default)]
    pub playlist_count: Option<usize>,
}

fn backup_reason_path(backup_dir: &Path, timestamp: &str) -> PathBuf {
    backup_dir.join(format!("{timestamp}.reason.json"))
}

/// A database file being copied into a backup, as `backup_usb_databases`
/// reports it: a slow USB stick can take minutes on one.
pub(crate) struct BackupCopy {
    /// The database: "PDB" or "eDB".
    pub database: &'static str,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub mb_per_s: Option<f64>,
}

fn usb_backups_dir(usb_root: &Path) -> PathBuf {
    vendor_db_dir(usb_root).join("backups")
}

fn cache_backups_dir(usb_root: &Path) -> Option<PathBuf> {
    crate::service::usb::staging::backups_dir_for(usb_root)
}

/// Where `usb_root`'s backups are kept: on the USB, then in this computer's
/// cache for the drive (a named drive only), each with its location label.
fn backup_dirs(usb_root: &Path) -> Vec<(PathBuf, &'static str)> {
    let mut dirs = vec![(usb_backups_dir(usb_root), "usb")];
    dirs.extend(cache_backups_dir(usb_root).map(|dir| (dir, "cache")));
    dirs
}

/// Copies the USB's databases into its backups folder under one new
/// timestamp, with the reason sidecar. Each copy and failure is logged
/// (Event Log and file) and returned for the command's warnings.
fn backup_usb_databases(
    usb_root: &Path,
    reason: &str,
    playlist_count: Option<usize>,
    on_copy: &mut dyn FnMut(BackupCopy),
) -> Vec<WarningEntry> {
    use crate::logging::{self, Level};
    let warn = |code: &str, text: crate::i18n::Text| {
        logging::log_text(Level::Warn, "usb-backups", code, &text)
    };
    let timestamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    let backup_dir = usb_backups_dir(usb_root);
    let mut notes = Vec::new();

    if let Err(e) = std::fs::create_dir_all(&backup_dir) {
        notes.push(warn(
            "usb.backup.folder-failed",
            tr::backups_warning_folder_failed(e),
        ));
        return notes;
    }

    // Each database the stick has, copied from the USB itself.
    let databases = crate::service::usb::staging::UsbDatabases::present(usb_root)
        .ok()
        .flatten();
    let mut any_copied = false;
    for (kind, stem, ext) in BACKUP_FILES {
        if !databases.as_ref().is_some_and(|dbs| dbs.has(kind)) {
            continue;
        }
        let src = match kind {
            DbKind::Pdb => vendor_pdb_path(usb_root),
            DbKind::Edb => vendor_edb_path(usb_root),
        };
        let dest = backup_dir.join(backup_file_name(stem, &timestamp, ext));
        match copy_reporting(&src, &dest, &mut |done_bytes, total_bytes, mb_per_s| {
            on_copy(BackupCopy {
                database: kind.label(),
                done_bytes,
                total_bytes,
                mb_per_s,
            })
        }) {
            Ok(_) => {
                any_copied = true;
                notes.push(logging::log_text(
                    Level::Info,
                    "usb-backups",
                    "usb.backup.written",
                    &tr::backups_note_written(
                        dest.file_name().unwrap_or_default().to_string_lossy(),
                    ),
                ));
            }
            Err(e) => notes.push(warn(
                "usb.backup.copy-failed",
                tr::backups_warning_copy_failed(kind.label(), e),
            )),
        }
    }

    if any_copied {
        let marker = BackupReason {
            reason: reason.to_string(),
            playlist_count,
        };
        if let Ok(encoded) = serde_json::to_string(&marker)
            && let Err(e) = std::fs::write(backup_reason_path(&backup_dir, &timestamp), encoded)
        {
            logging::debug("usb-backups", format!("Backup reason not recorded: {e}"));
        }
    }
    notes
}

/// `std::fs::copy` in 1 MiB chunks, reporting (bytes copied, file size, MB/s
/// once measured) at the start, about twice a second and at the end.
fn copy_reporting(
    src: &Path,
    dest: &Path,
    on_progress: &mut dyn FnMut(u64, u64, Option<f64>),
) -> std::io::Result<u64> {
    let mut input = std::fs::File::open(src)?;
    let total = input.metadata().map(|m| m.len()).unwrap_or(0);
    let mut output = std::fs::File::create(dest)?;
    let mut meter = crate::progress::SpeedMeter::new();
    let mut done = 0u64;
    on_progress(0, total, None);
    crate::progress::copy_counting(&mut input, &mut output, &mut |bytes| {
        done += bytes;
        if meter.bytes(bytes) {
            on_progress(done, total.max(done), meter.mb_per_s());
        }
    })?;
    on_progress(done, total.max(done), meter.mb_per_s());
    Ok(done)
}

/// The files directly in `dir`: name and path.
fn files_in(dir: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
}

/// The `stem`/`ext` backup copies in `dir`, oldest first: each one's
/// timestamp and path.
fn list_stem_files(dir: &Path, stem: &str, ext: &str) -> Vec<(String, PathBuf)> {
    let prefix = format!("{stem}_");
    let suffix = format!(".{ext}");
    let mut files: Vec<_> = files_in(dir)
        .filter_map(|(name, path)| {
            let timestamp = name.strip_prefix(&prefix)?.strip_suffix(&suffix)?;
            Some((timestamp.to_string(), path))
        })
        .collect();
    files.sort_by(|a, b| a.1.cmp(&b.1));
    files
}

/// The PDB backups of `usb_root`, on the stick and in the cache, newest first.
pub(crate) fn backup_pdb_files(usb_root: &Path) -> Vec<PathBuf> {
    let (_, stem, ext) = BACKUP_FILES[0];
    let mut files: Vec<PathBuf> = backup_dirs(usb_root)
        .iter()
        .flat_map(|(dir, _)| list_stem_files(dir, stem, ext))
        .map(|(_, path)| path)
        .collect();
    // Same fixed-width timestamped names in both folders.
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    files
}

/// Timestamps with a `{timestamp}.reason.json` sidecar present in `dir`.
fn list_reason_timestamps(dir: &Path) -> Vec<String> {
    files_in(dir)
        .filter_map(|(name, _)| name.strip_suffix(".reason.json").map(str::to_string))
        .collect()
}

/// Whether any PDB/eDB copy for `timestamp` still exists in `dir`.
fn any_stem_file_for_timestamp(dir: &Path, timestamp: &str) -> bool {
    BACKUP_FILES
        .iter()
        .any(|(_, stem, ext)| dir.join(backup_file_name(stem, timestamp, ext)).is_file())
}

/// Reads the sidecar marker recorded for `timestamp`, checking the USB dir
/// first, then the cache dir. Missing or unparsable sidecars (backups made
/// before this feature existed, or on a best-effort write failure) yield
/// `None` rather than an error.
fn read_backup_marker(dirs: &[(PathBuf, &str)], timestamp: &str) -> Option<BackupReason> {
    dirs.iter().find_map(|(dir, _)| {
        let bytes = std::fs::read(backup_reason_path(dir, timestamp)).ok()?;
        serde_json::from_slice::<BackupReason>(&bytes).ok()
    })
}

/// The playlist count recorded on the most recent existing backup for
/// `usb_root` (across both the USB and cache dirs), or `None` if there
/// isn't one yet (first-ever backup, or every prior sidecar predates this
/// field). Used to carry the count forward for backups whose triggering
/// action can't have changed it -- see call sites of
/// `backup_usb_databases_with_retention`.
fn most_recent_backup_playlist_count(usb_root: &Path) -> Option<usize> {
    let dirs = backup_dirs(usb_root);
    let mut timestamps: Vec<String> = dirs
        .iter()
        .flat_map(|(dir, _)| list_reason_timestamps(dir))
        .collect();
    timestamps.sort();
    timestamps.dedup();

    timestamps
        .into_iter()
        .rev()
        .find_map(|timestamp| read_backup_marker(&dirs, &timestamp).and_then(|m| m.playlist_count))
}

/// Best-effort rename, falling back to copy + remove when the source and
/// destination are on different filesystems (USB -> internal HDD).
pub(in crate::service) fn move_file(src: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest)?;
    std::fs::remove_file(src)
}

/// Splits USB-side snapshots (keep newest, archive the rest to the HDD
/// cache when a cache dir is available) then prunes the combined USB+cache
/// count for each stem down to `retention_count`, oldest cache-side entries
/// first. What it moved or pruned, and any failure, goes to the log file only
/// (nothing for the user to do). Best-effort
/// throughout: a stat/move/delete failure is noted, never propagated as a
/// hard error -- this runs after the backup copy itself already succeeded
/// or failed, and must never turn a successful backup into a failed one.
fn reconcile_backups(usb_root: &Path, retention_count: u32, protect_timestamp: Option<&str>) {
    let retention_count = retention_count.max(1) as usize;
    let usb_dir = usb_backups_dir(usb_root);
    let cache_dir = cache_backups_dir(usb_root);
    let note = |message: String| crate::logging::debug("usb-backups", message);

    for (_, stem, ext) in BACKUP_FILES {
        let mut usb_files: Vec<PathBuf> = list_stem_files(&usb_dir, stem, ext)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        let newest = usb_files.pop();

        if let Some(cache_dir) = &cache_dir {
            let mut archived = 0usize;
            for old in usb_files {
                let dest = cache_dir.join(old.file_name().unwrap_or_default());
                match move_file(&old, &dest) {
                    Ok(()) => archived += 1,
                    Err(e) => note(format!(
                        "Backup archive failed for {}: {e}",
                        old.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
            }
            if archived > 0 {
                note(format!(
                    "Archived older {stem} backups to local cache: {archived}"
                ));
            }
        }
        // No cache dir (drive not yet named): leave older USB snapshots in
        // place untouched -- nothing to prune against yet either.
        let Some(cache_dir) = &cache_dir else {
            continue;
        };

        let mut combined: Vec<PathBuf> = list_stem_files(cache_dir, stem, ext)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        // The single USB-side survivor always counts as the newest and is
        // never pruned; only cache-side entries are candidates for deletion.
        let total = combined.len() + newest.is_some() as usize;
        if total > retention_count {
            let overflow = total - retention_count;
            combined.sort();
            // Never prune the snapshot a restore is currently reading from --
            // if it's among the oldest, skip it and prune the next-oldest
            // instead, even if that leaves the drive one entry over
            // `retention_count` until the next reconcile.
            let prunable = combined.into_iter().filter(|path| {
                protect_timestamp
                    .map(|ts| {
                        !path
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().contains(ts))
                    })
                    .unwrap_or(true)
            });
            let mut pruned = 0usize;
            for path in prunable.take(overflow) {
                match std::fs::remove_file(&path) {
                    Ok(()) => pruned += 1,
                    Err(e) => note(format!(
                        "Backup prune failed for {}: {e}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
            }
            if pruned > 0 {
                note(format!(
                    "Pruned old {stem} backups beyond retention limit: {pruned}"
                ));
            }
        }
    }

    // Reason sidecars are timestamp-keyed (covering the whole PDB+eDB pair),
    // not stem-keyed, so they're reconciled in their own pass once both
    // stems above have settled into their final locations: a sidecar
    // follows its pair to the cache dir once neither stem file is left on
    // the USB, and is deleted once no stem file for its timestamp remains
    // anywhere at all.
    if let Some(cache_dir) = &cache_dir {
        for timestamp in list_reason_timestamps(&usb_dir) {
            if !any_stem_file_for_timestamp(&usb_dir, &timestamp) {
                let src = backup_reason_path(&usb_dir, &timestamp);
                let dest = backup_reason_path(cache_dir, &timestamp);
                let _ = move_file(&src, &dest);
            }
        }
        for timestamp in list_reason_timestamps(cache_dir) {
            if !any_stem_file_for_timestamp(&usb_dir, &timestamp)
                && !any_stem_file_for_timestamp(cache_dir, &timestamp)
            {
                let _ = std::fs::remove_file(backup_reason_path(cache_dir, &timestamp));
            }
        }
    }
}

fn read_backup_retention_count(conn: &rusqlite::Connection) -> u32 {
    crate::service::app_setting(conn, SETTING_UI_BACKUP_RETENTION_COUNT)
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or(DEFAULT_BACKUP_RETENTION_COUNT)
}

/// What a backup holds, eDB first, for its dialogs and status lines. PDB and
/// eDB are always backed up together, but one file can be missing.
fn backup_files_label(kinds: impl Iterator<Item = DbKind> + Clone) -> String {
    let has = |kind: DbKind| kinds.clone().any(|k| k == kind);
    match (has(DbKind::Edb), has(DbKind::Pdb)) {
        (true, true) => tr::backups_files_both(),
        (true, false) => tr::backups_files_edb(),
        (false, true) => tr::backups_files_pdb(),
        (false, false) => tr::backups_files_none(),
    }
    .render()
}

/// Why a backup was taken, as the list shows it. The sidecar keeps the English
/// reason the operation passed (`backup_usb_databases_with_retention`); one not
/// listed here shows as it is.
fn backup_reason_text(reason: &str) -> String {
    match reason {
        "Before export" => tr::backups_reason_export(),
        "Before export (mirror)" => tr::backups_reason_export_mirror(),
        "Before export (additive)" => tr::backups_reason_export_additive(),
        "Before playlist reorder" => tr::backups_reason_playlist_reorder(),
        "Before order edit" => tr::backups_reason_order_edit(),
        "Before playlist removal" => tr::backups_reason_playlist_removal(),
        "Before menu update" => tr::backups_reason_menu_update(),
        "Before background color change" => tr::backups_reason_background_color(),
        "Before repair" => tr::backups_reason_repair(),
        "Before restore" => tr::backups_reason_restore(),
        other => return other.to_string(),
    }
    .render()
}

/// "2.5 MB · On USB · 4 playlists". Older backups have no playlist count.
fn backup_detail_text(size_bytes: u64, location: &str, playlist_count: Option<usize>) -> String {
    let location = if location == "usb" {
        tr::backups_on_usb()
    } else {
        tr::backups_on_computer()
    };
    let mut parts = vec![
        crate::utils::byte_size_precise(size_bytes).render(),
        location.render(),
    ];
    if let Some(count) = playlist_count {
        parts.push(tr::backups_playlists(count).render());
    }
    parts.join(" · ")
}

/// A backup timestamp ("%Y-%m-%d_%H-%M-%S") as "2020-01-02 03:04:05".
fn backup_time_text(timestamp: &str) -> String {
    match timestamp.split_once('_') {
        Some((date, time)) => format!("{date} {}", time.replace('-', ":")),
        None => timestamp.to_string(),
    }
}

/// The backups (one per timestamp) in the cache-side `dir`.
pub(crate) fn snapshot_count(dir: &Path) -> usize {
    entries_by_timestamp(&[(dir.to_path_buf(), "cache")]).len()
}

/// The backups in `dirs`, newest first. PDB and eDB are always backed up
/// together under one timestamp (`backup_usb_databases`), so a backup is one
/// entry covering both files. `reconcile_backups` archives and prunes each
/// file on its own, but on the same schedule, so a pair normally shares a
/// location; an entry is "usb" while either half is still on the USB.
fn entries_by_timestamp(dirs: &[(PathBuf, &str)]) -> Vec<UsbBackupEntry> {
    type Found<'a> = (DbKind, UsbBackupFile, &'a str);
    let mut by_timestamp: BTreeMap<String, Vec<Found<'_>>> = BTreeMap::new();
    for (dir, location) in dirs {
        for (kind, stem, ext) in BACKUP_FILES {
            for (timestamp, path) in list_stem_files(dir, stem, ext) {
                let filename = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                by_timestamp.entry(timestamp).or_default().push((
                    kind,
                    UsbBackupFile {
                        stem: stem.to_string(),
                        filename,
                        size_bytes,
                    },
                    location,
                ));
            }
        }
    }

    let mut items: Vec<UsbBackupEntry> = by_timestamp
        .into_iter()
        .map(|(timestamp, entries)| {
            let size_bytes = entries.iter().map(|(_, f, _)| f.size_bytes).sum();
            let location = if entries.iter().any(|(_, _, loc)| *loc == "usb") {
                "usb"
            } else {
                "cache"
            };
            let marker = read_backup_marker(dirs, &timestamp);
            let reason = marker.as_ref().map(|m| m.reason.clone());
            let playlist_count = marker.and_then(|m| m.playlist_count);
            let label = backup_files_label(entries.iter().map(|(kind, _, _)| *kind));
            let files: Vec<UsbBackupFile> = entries.into_iter().map(|(_, f, _)| f).collect();
            let time_text = backup_time_text(&timestamp);
            UsbBackupEntry {
                reason_text: reason
                    .as_deref()
                    .filter(|reason| !reason.is_empty())
                    .map_or_else(|| "—".to_string(), backup_reason_text),
                detail_text: backup_detail_text(size_bytes, location, playlist_count),
                restore_confirm_text: tr::backups_restore_confirm(&label, &time_text).render(),
                delete_confirm_text: tr::backups_delete_confirm(&label).render(),
                time_text,
                timestamp,
                location: location.to_string(),
                size_bytes,
                files,
                reason,
                playlist_count,
            }
        })
        .collect();
    items.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    items
}

/// Every backup file (PDB and/or eDB) of `timestamp`, on the USB first, then
/// in the cache: after pruning a pair's two files may not share a location.
fn files_for_timestamp(usb_root: &Path, timestamp: &str) -> Vec<(DbKind, PathBuf)> {
    let mut out = Vec::new();
    for (dir, _) in backup_dirs(usb_root) {
        for (kind, stem, ext) in BACKUP_FILES {
            let candidate = dir.join(backup_file_name(stem, timestamp, ext));
            if candidate.is_file() {
                out.push((kind, candidate));
            }
        }
    }
    out
}

/// Removes `timestamp`'s reason sidecar wherever it is (a backup older than
/// sidecars has none).
fn remove_backup_reason(usb_root: &Path, timestamp: &str) {
    for (dir, _) in backup_dirs(usb_root) {
        let _ = std::fs::remove_file(backup_reason_path(&dir, timestamp));
    }
}

impl BackendService {
    /// Takes a fresh timestamped backup of `usb_root`'s databases
    /// (`backup_usb_databases`), then archives and prunes per this module's
    /// retention. Every command that changes a USB starts with this.
    /// `playlist_count`: `Some(n)` when the caller has already computed a
    /// fresh count (its own operation could change how many playlists exist
    /// on the drive); `None` when the caller's operation can't change that
    /// count, in which case it's carried forward from the most recent
    /// existing backup instead of re-parsing the PDB for no reason.
    pub(crate) fn backup_usb_databases_with_retention(
        &self,
        usb_root: &Path,
        reason: &str,
        playlist_count: Option<usize>,
        on_copy: &mut dyn FnMut(BackupCopy),
    ) -> Vec<WarningEntry> {
        self.backup_usb_databases_with_retention_protecting(
            usb_root,
            reason,
            playlist_count,
            None,
            on_copy,
        )
    }

    /// Like `backup_usb_databases_with_retention`, but when the stick's newest
    /// backup was taken for the same `reason`, the new backup takes its place
    /// instead of being added, so repeated saves of one kind (the order edit)
    /// don't push other backups out of retention. Only the newest backup is
    /// checked. The old one is removed only once the new one is written.
    pub(crate) fn backup_usb_databases_replacing_same_reason(
        &self,
        usb_root: &Path,
        reason: &str,
        on_copy: &mut dyn FnMut(BackupCopy),
    ) -> Vec<WarningEntry> {
        let dirs = backup_dirs(usb_root);
        let newest_timestamp = |dirs: &[(PathBuf, &str)]| {
            entries_by_timestamp(dirs)
                .into_iter()
                .next()
                .map(|entry| (entry.timestamp, entry.reason))
        };
        let replaced = newest_timestamp(&dirs)
            .filter(|(_, newest_reason)| newest_reason.as_deref() == Some(reason))
            .map(|(timestamp, _)| timestamp);
        let playlist_count = most_recent_backup_playlist_count(usb_root);
        let notes = backup_usb_databases(usb_root, reason, playlist_count, on_copy);
        if let Some(old) = replaced
            && newest_timestamp(&dirs).is_some_and(|(new, _)| new != old)
        {
            // Taken in the same second, the new backup already overwrote the old one's files.
            for (_, path) in files_for_timestamp(usb_root, &old) {
                let _ = std::fs::remove_file(path);
            }
            remove_backup_reason(usb_root, &old);
        }
        reconcile_backups(usb_root, self.backup_retention_count(), None);
        notes
    }

    /// Same as `backup_usb_databases_with_retention`, but `protect_timestamp`
    /// (a backup's snapshot timestamp) is exempted from this reconcile's
    /// pruning pass. Used by `restore_usb_backup` so the very snapshot being
    /// restored from can't be deleted out from under it by the pre-restore
    /// backup of the current live state.
    fn backup_usb_databases_with_retention_protecting(
        &self,
        usb_root: &Path,
        reason: &str,
        playlist_count: Option<usize>,
        protect_timestamp: Option<&str>,
        on_copy: &mut dyn FnMut(BackupCopy),
    ) -> Vec<WarningEntry> {
        let playlist_count = playlist_count.or_else(|| most_recent_backup_playlist_count(usb_root));
        let notes = backup_usb_databases(usb_root, reason, playlist_count, on_copy);
        reconcile_backups(usb_root, self.backup_retention_count(), protect_timestamp);
        notes
    }

    /// The retention setting, its default when unreadable.
    fn backup_retention_count(&self) -> u32 {
        self.db
            .connect()
            .ok()
            .map(|conn| read_backup_retention_count(&conn))
            .unwrap_or(DEFAULT_BACKUP_RETENTION_COUNT)
    }

    pub fn list_usb_backups(
        &self,
        req: ListUsbBackupsRequest,
    ) -> BackendResult<ListUsbBackupsData> {
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        let items = entries_by_timestamp(&backup_dirs(&usb_root));
        Ok(ListUsbBackupsData {
            summary_text: tr::backups_summary(items.len()).render(),
            empty_text: tr::backups_empty().render(),
            items,
        })
    }

    pub fn restore_usb_backup(
        &self,
        req: RestoreUsbBackupRequest,
    ) -> BackendResult<RestoreUsbBackupData> {
        let _usb_write_guard = self.lock_usb_writes();
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        if files_for_timestamp(&usb_root, &req.timestamp).is_empty() {
            return Err(BackendError::NotFound(tr::backups_error_not_found(
                &req.timestamp,
            )));
        }

        // Preserve the current live state as its own backup before
        // overwriting it, same as every other mutating USB command. The
        // snapshot we're restoring from is protected from this reconcile's
        // pruning pass so it can't be deleted before the copy below reads it.
        self.backup_usb_databases_with_retention_protecting(
            &usb_root,
            "Before restore",
            None,
            Some(&req.timestamp),
            &mut |_| {},
        );

        // Re-resolve the restore target's file locations *after* the
        // reconcile above: taking the pre-restore backup can itself archive
        // the very snapshot being restored from (usb -> cache, if it's no
        // longer the newest for its stem), so paths captured before
        // reconcile could point at files that just moved out from under
        // this call.
        let files = files_for_timestamp(&usb_root, &req.timestamp);
        if files.is_empty() {
            return Err(BackendError::NotFound(tr::backups_error_not_found(
                &req.timestamp,
            )));
        }

        // Each restored file replaces its database's staged copy (staged
        // again from the stick first), and the session writes them back.
        let mut session = self.usb_write_session(
            &_usb_write_guard,
            &usb_root,
            SessionBackup::None,
            &mut Vec::new(),
        );
        // The backup holds what an earlier version wrote: the stamp stays as
        // that version left it, so a stick restored to its pre-upgrade state
        // is upgraded again.
        session.skip_stamp();
        for (kind, snapshot) in &files {
            session.replace_database(*kind, snapshot)?;
        }
        session.commit()?;
        // Other databases: Edit order waits for the check of them.
        self.forget_order_edit_gate();

        // The response has no warnings; the log has them.
        self.refresh_engine_library(&usb_root);

        let restored_label = backup_files_label(files.iter().map(|(kind, _)| *kind));
        Ok(RestoreUsbBackupData {
            restored: true,
            status_text: tr::backups_restored(&restored_label).render(),
            backups: self.list_usb_backups(ListUsbBackupsRequest {
                usb_root: req.usb_root,
            })?,
        })
    }

    pub fn delete_usb_backup(
        &self,
        req: DeleteUsbBackupRequest,
    ) -> BackendResult<DeleteUsbBackupData> {
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        let files = files_for_timestamp(&usb_root, &req.timestamp);
        if files.is_empty() {
            return Err(BackendError::NotFound(tr::backups_error_not_found(
                &req.timestamp,
            )));
        }
        let label = backup_files_label(files.iter().map(|(kind, _)| *kind));
        for (_, snapshot) in &files {
            std::fs::remove_file(snapshot)?;
        }
        remove_backup_reason(&usb_root, &req.timestamp);
        Ok(DeleteUsbBackupData {
            deleted: true,
            status_text: tr::backups_deleted(&label).render(),
            backups: self.list_usb_backups(ListUsbBackupsRequest {
                usb_root: req.usb_root,
            })?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// The backup copies in `dir`, oldest first.
    fn stem_paths(dir: &Path, stem: &str, ext: &str) -> Vec<PathBuf> {
        list_stem_files(dir, stem, ext)
            .into_iter()
            .map(|(_, path)| path)
            .collect()
    }

    fn test_service() -> (tempfile::TempDir, BackendService) {
        let dir = tempdir().expect("service data dir");
        let service = BackendService::new(dir.path()).expect("backend service");
        (dir, service)
    }

    fn touch_backup(dir: &Path, stem: &str, ext: &str, ts: &str, content: &[u8]) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(format!("{stem}_{ts}.{ext}"));
        std::fs::write(&path, content).unwrap();
        path
    }

    fn touch_reason(dir: &Path, ts: &str, reason: &str, playlist_count: Option<usize>) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = backup_reason_path(dir, ts);
        let encoded = serde_json::to_string(&BackupReason {
            reason: reason.to_string(),
            playlist_count,
        })
        .unwrap();
        std::fs::write(&path, encoded).unwrap();
        path
    }

    fn name_drive(usb_root: &Path, name: &str) {
        crate::service::usb::identity::write_drive_name(usb_root, name).unwrap();
    }

    #[test]
    fn reconcile_keeps_newest_on_usb_and_archives_older_when_named() {
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Club Stick");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"old1",
        );
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-02_00-00-00",
            b"old2",
        );
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-03_00-00-00",
            b"newest",
        );

        reconcile_backups(usb_root, 10, None);

        let remaining_usb = stem_paths(&backups_dir, "export", "pdb");
        assert_eq!(remaining_usb.len(), 1);
        assert_eq!(std::fs::read(&remaining_usb[0]).unwrap(), b"newest");

        let cache_dir = cache_backups_dir(usb_root).expect("cache dir for named drive");
        let archived = stem_paths(&cache_dir, "export", "pdb");
        assert_eq!(archived.len(), 2);
    }

    #[test]
    fn reconcile_leaves_everything_on_usb_when_unnamed() {
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"old1",
        );
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-02_00-00-00",
            b"newest",
        );

        reconcile_backups(usb_root, 10, None);

        let remaining = stem_paths(&backups_dir, "export", "pdb");
        assert_eq!(
            remaining.len(),
            2,
            "unnamed drive must not archive anything"
        );
    }

    #[test]
    fn reconcile_prunes_oldest_beyond_retention() {
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Club Stick");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let backups_dir = usb_backups_dir(usb_root);
        for i in 1..=5 {
            touch_backup(
                &backups_dir,
                "export",
                "pdb",
                &format!("2020-01-0{i}_00-00-00"),
                format!("v{i}").as_bytes(),
            );
        }

        reconcile_backups(usb_root, 2, None);

        let remaining_usb = stem_paths(&backups_dir, "export", "pdb");
        assert_eq!(remaining_usb.len(), 1);
        assert_eq!(std::fs::read(&remaining_usb[0]).unwrap(), b"v5");

        let cache_dir = cache_backups_dir(usb_root).unwrap();
        let archived = stem_paths(&cache_dir, "export", "pdb");
        assert_eq!(
            archived.len(),
            1,
            "combined USB(1)+cache should cap at retention_count=2"
        );
        assert_eq!(
            std::fs::read(&archived[0]).unwrap(),
            b"v4",
            "must keep the second-newest, prune the rest"
        );
    }

    #[test]
    fn list_usb_backups_merges_usb_and_cache_locations() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Club Stick");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        touch_backup(
            &usb_backups_dir(usb_root),
            "export",
            "pdb",
            "2020-01-02_00-00-00",
            b"newest",
        );
        let cache_dir = cache_backups_dir(usb_root).expect("cache dir");
        touch_backup(&cache_dir, "export", "pdb", "2020-01-01_00-00-00", b"older");

        let result = service
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
            })
            .expect("list backups");
        assert_eq!(result.items.len(), 2);
        assert!(
            result.items.iter().any(|i| i.location == "usb"
                && i.files.iter().any(|f| f.filename.contains("2020-01-02")))
        );
        assert!(
            result.items.iter().any(|i| i.location == "cache"
                && i.files.iter().any(|f| f.filename.contains("2020-01-01")))
        );
    }

    #[test]
    fn list_usb_backups_bundles_pdb_and_edb_sharing_a_timestamp() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(&backups_dir, "export", "pdb", "2020-01-01_00-00-00", b"pdb");
        touch_backup(
            &backups_dir,
            "exportLibrary",
            "db",
            "2020-01-01_00-00-00",
            b"edb",
        );

        let result = service
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
            })
            .expect("list backups");

        assert_eq!(
            result.items.len(),
            1,
            "PDB+eDB from one event must bundle into a single entry"
        );
        let entry = &result.items[0];
        assert_eq!(entry.timestamp, "2020-01-01_00-00-00");
        assert_eq!(entry.size_bytes, 6);
        assert_eq!(entry.files.len(), 2);
        assert!(entry.files.iter().any(|f| f.stem == "export"));
        assert!(entry.files.iter().any(|f| f.stem == "exportLibrary"));
        assert_eq!(
            entry.reason, None,
            "no sidecar written -- legacy backup has no recorded reason"
        );
    }

    #[test]
    fn list_usb_backups_surfaces_reason_from_sidecar() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(&backups_dir, "export", "pdb", "2020-01-01_00-00-00", b"pdb");
        touch_backup(
            &backups_dir,
            "exportLibrary",
            "db",
            "2020-01-01_00-00-00",
            b"edb",
        );
        touch_reason(&backups_dir, "2020-01-01_00-00-00", "Before export", None);

        let result = service
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
            })
            .expect("list backups");

        assert_eq!(result.items[0].reason.as_deref(), Some("Before export"));
    }

    #[test]
    fn list_usb_backups_surfaces_playlist_count_from_sidecar() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(&backups_dir, "export", "pdb", "2020-01-01_00-00-00", b"pdb");
        touch_reason(
            &backups_dir,
            "2020-01-01_00-00-00",
            "Before export",
            Some(12),
        );

        let result = service
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
            })
            .expect("list backups");

        assert_eq!(result.items[0].playlist_count, Some(12));
    }

    #[test]
    fn most_recent_backup_playlist_count_returns_none_without_a_prior_backup() {
        let usb = tempdir().unwrap();
        assert_eq!(most_recent_backup_playlist_count(usb.path()), None);
    }

    #[test]
    fn most_recent_backup_playlist_count_returns_the_newest_recorded_count() {
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        touch_reason(
            &backups_dir,
            "2020-01-01_00-00-00",
            "Before export",
            Some(3),
        );
        touch_reason(
            &backups_dir,
            "2020-01-02_00-00-00",
            "Before playlist removal",
            Some(5),
        );

        assert_eq!(
            most_recent_backup_playlist_count(usb_root),
            Some(5),
            "must use the newest backup's count, not an older one"
        );
    }

    #[test]
    fn most_recent_backup_playlist_count_checks_both_usb_and_cache_dirs() {
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Playlist Count Test");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let cache_dir = cache_backups_dir(usb_root).expect("cache dir for named drive");
        touch_reason(
            &cache_dir,
            "2020-01-01_00-00-00",
            "Before playlist reorder",
            Some(9),
        );

        assert_eq!(most_recent_backup_playlist_count(usb_root), Some(9));
    }

    #[test]
    fn backup_usb_databases_with_retention_carries_forward_previous_playlist_count_when_none_given()
    {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let live_pdb = vendor_pdb_path(usb_root);
        std::fs::create_dir_all(live_pdb.parent().unwrap()).unwrap();
        std::fs::write(&live_pdb, b"pdb-live").unwrap();

        let backups_dir = usb_backups_dir(usb_root);
        touch_reason(
            &backups_dir,
            "2020-01-01_00-00-00",
            "Before export",
            Some(4),
        );

        service.backup_usb_databases_with_retention(
            usb_root,
            "Before playlist reorder",
            None,
            &mut |_| {},
        );

        let result = service
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
            })
            .expect("list backups");
        let new_entry = result
            .items
            .iter()
            .find(|e| e.reason.as_deref() == Some("Before playlist reorder"))
            .expect("new backup present");
        assert_eq!(
            new_entry.playlist_count,
            Some(4),
            "an operation that can't change the playlist count must carry forward the previous backup's count"
        );
    }

    #[test]
    fn backup_detail_text_shows_size_location_and_playlists() {
        assert_eq!(backup_detail_text(512, "usb", None), "512 B · On USB");
        assert_eq!(
            backup_detail_text(1536, "cache", Some(1)),
            "1.5 KB · On this computer · 1 playlist"
        );
        assert_eq!(
            backup_detail_text(2_621_440, "usb", Some(4)),
            "2.5 MB · On USB · 4 playlists"
        );
    }

    #[test]
    fn backup_entries_and_delete_send_their_text() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        std::fs::create_dir_all(&backups_dir).unwrap();
        let both = "2020-01-02_03-04-05";
        touch_backup(&backups_dir, "export", "pdb", both, b"pdb");
        touch_backup(&backups_dir, "exportLibrary", "db", both, b"edb");
        let one = "2020-01-03_03-04-05";
        touch_backup(&backups_dir, "export", "pdb", one, b"pdb");
        let root = usb_root.to_string_lossy().to_string();

        let listed = service
            .list_usb_backups(ListUsbBackupsRequest {
                usb_root: root.clone(),
            })
            .expect("list");
        assert_eq!(listed.summary_text, "2 backups");
        let items = listed.items;
        let entry = items.iter().find(|item| item.timestamp == both).unwrap();
        assert_eq!(entry.time_text, "2020-01-02 03:04:05");
        assert_eq!(entry.reason_text, "—");
        assert_eq!(entry.detail_text, "6 B · On USB");
        assert_eq!(
            entry.restore_confirm_text,
            "Restore eDB and PDB from the backup taken at 2020-01-02 03:04:05? The current files will themselves be backed up first."
        );
        assert_eq!(
            entry.delete_confirm_text,
            "Delete this eDB and PDB backup permanently?"
        );
        let entry = items.iter().find(|item| item.timestamp == one).unwrap();
        assert_eq!(
            entry.delete_confirm_text,
            "Delete this PDB backup permanently?"
        );

        let deleted = service
            .delete_usb_backup(DeleteUsbBackupRequest {
                usb_root: root,
                timestamp: both.to_string(),
            })
            .expect("delete");
        assert_eq!(deleted.status_text, "Deleted eDB and PDB backup");
    }

    #[test]
    fn failed_backup_restore_leaves_both_databases_unchanged() {
        let cache = tempdir().unwrap();
        let _staging =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let pdb = vendor_pdb_path(usb.path());
        let edb = vendor_edb_path(usb.path());
        std::fs::create_dir_all(pdb.parent().unwrap()).unwrap();
        std::fs::write(&pdb, b"current pdb").unwrap();
        std::fs::write(&edb, b"current edb").unwrap();
        let backups = usb_backups_dir(usb.path());
        touch_backup(
            &backups,
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"previous pdb",
        );
        touch_backup(
            &backups,
            "exportLibrary",
            "db",
            "2020-01-01_00-00-00",
            b"previous edb",
        );
        let blocker =
            crate::service::usb::staging::write_back_temp_path_for_test(usb.path(), DbKind::Edb);
        std::fs::create_dir_all(&blocker).unwrap();
        service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb.path().to_string_lossy().into_owned(),
                timestamp: "2020-01-01_00-00-00".into(),
            })
            .expect_err("failed second write must undo the first");
        assert_eq!(std::fs::read(pdb).unwrap(), b"current pdb");
        assert_eq!(std::fs::read(edb).unwrap(), b"current edb");
    }

    #[test]
    fn restore_usb_backup_overwrites_both_live_files_and_backs_up_current_state_first() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let live_pdb = vendor_pdb_path(usb_root);
        let live_edb = vendor_edb_path(usb_root);
        std::fs::create_dir_all(live_pdb.parent().unwrap()).unwrap();
        std::fs::write(&live_pdb, b"pdb-live-v2").unwrap();
        std::fs::write(&live_edb, b"edb-live-v2").unwrap();

        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"pdb-live-v1",
        );
        touch_backup(
            &backups_dir,
            "exportLibrary",
            "db",
            "2020-01-01_00-00-00",
            b"edb-live-v1",
        );

        let result = service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("restore");
        assert!(result.restored);
        assert_eq!(result.status_text, "Restored eDB and PDB from backup");
        assert_eq!(std::fs::read(&live_pdb).unwrap(), b"pdb-live-v1");
        assert_eq!(std::fs::read(&live_edb).unwrap(), b"edb-live-v1");

        // The pre-restore live state must itself have been backed up, for both files.
        let remaining_pdb = stem_paths(&backups_dir, "export", "pdb");
        assert!(
            remaining_pdb.iter().any(|p| std::fs::read(p)
                .map(|b| b == b"pdb-live-v2")
                .unwrap_or(false)),
            "restore must back up the current live PDB before overwriting it"
        );
        let remaining_edb = stem_paths(&backups_dir, "exportLibrary", "db");
        assert!(
            remaining_edb.iter().any(|p| std::fs::read(p)
                .map(|b| b == b"edb-live-v2")
                .unwrap_or(false)),
            "restore must back up the current live eDB before overwriting it"
        );
    }

    /// The backup holds what an earlier version wrote, so the restore must
    /// leave the app-version stamp as it was: a stick restored to its
    /// pre-upgrade state gets upgraded again.
    #[test]
    fn restore_usb_backup_leaves_the_app_version_stamp_alone() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let live_pdb = vendor_pdb_path(usb_root);
        std::fs::create_dir_all(live_pdb.parent().unwrap()).unwrap();
        std::fs::write(&live_pdb, b"pdb-live").unwrap();
        let marker = usb_root.join(".dj-usb-tkit/drive.json");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, r#"{"app_version":"0.6.4"}"#).unwrap();

        touch_backup(
            &usb_backups_dir(usb_root),
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"pdb-before-the-upgrade",
        );

        service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("restore");
        assert_eq!(std::fs::read(&live_pdb).unwrap(), b"pdb-before-the-upgrade");
        let stamped: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
        assert_eq!(stamped["app_version"], "0.6.4");
    }

    /// Regression test: `restore_usb_backup` used to write straight to the
    /// live USB path without touching the local HDD staging cache, so a
    /// drive already `VERIFIED_THIS_CONNECT` (from a normal connect earlier
    /// in the session) kept serving the *pre-restore* staged copy to every
    /// passive read afterwards, no matter how many times the caller retried.
    #[test]
    fn restore_usb_backup_re_stages_local_cache_so_reads_see_restored_content() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Restore Stage Test");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let live_pdb = vendor_pdb_path(usb_root);
        std::fs::create_dir_all(live_pdb.parent().unwrap()).unwrap();
        std::fs::write(&live_pdb, b"pre-restore-content").unwrap();

        // Simulate a normal connect: stages the pre-restore content locally
        // and marks the drive verified, exactly like `validate_usb_root`
        // does for a real session.
        crate::service::usb::staging::stage_pdb_on_connect(usb_root).expect("stage on connect");

        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"restored-content",
        );

        let result = service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("restore");
        assert!(result.restored);

        // A passive read (what `fetch_usb_playlists` actually calls) must
        // see the restored content, not whatever was staged before restore.
        let staged_path =
            crate::service::usb::staging::stage_pdb(usb_root).expect("stage after restore");
        assert_eq!(
            std::fs::read(&staged_path).unwrap(),
            b"restored-content",
            "passive reads must see the restored content, not the stale pre-restore staged copy"
        );
    }

    #[test]
    fn restore_usb_backup_returns_the_backups_list() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Restore Status Test");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));
        let live_pdb = vendor_pdb_path(usb_root);
        std::fs::create_dir_all(live_pdb.parent().unwrap()).unwrap();
        std::fs::write(&live_pdb, b"live").unwrap();
        touch_backup(
            &usb_backups_dir(usb_root),
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"restored",
        );
        let result = service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("restore");

        // The restored snapshot and the "Before restore" backup it took.
        assert_eq!(result.backups.items.len(), 2);
        assert_eq!(result.backups.summary_text, "2 backups");
        assert!(
            result
                .backups
                .items
                .iter()
                .any(|item| item.reason_text == "Before restore")
        );
    }

    /// Regression test: at retention_count=1, the pre-restore backup of the
    /// current live state used to be able to bump the restore target's own
    /// snapshot out of the retention window and prune it, right before the
    /// copy step tried to read it. The target must survive its own restore.
    #[test]
    fn restore_usb_backup_survives_pruning_its_own_snapshot_at_low_retention() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Club Stick");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        service
            .set_frontend_setting(crate::models::SetFrontendSettingRequest {
                key: SETTING_UI_BACKUP_RETENTION_COUNT.to_string(),
                value: Some("1".to_string()),
            })
            .expect("set retention count");

        let live_pdb = vendor_pdb_path(usb_root);
        let live_edb = vendor_edb_path(usb_root);
        std::fs::create_dir_all(live_pdb.parent().unwrap()).unwrap();
        std::fs::write(&live_pdb, b"pdb-live").unwrap();
        std::fs::write(&live_edb, b"edb-live").unwrap();

        // The restore target already sits alone in the cache (e.g. archived
        // by an earlier reconcile), so it's the oldest -- and only -- entry
        // pruning would consider once the fresh pre-restore backup displaces
        // it as "newest".
        let cache_dir = cache_backups_dir(usb_root).expect("cache dir for named drive");
        touch_backup(
            &cache_dir,
            "export",
            "pdb",
            "2020-01-01_00-00-00",
            b"pdb-target",
        );
        touch_backup(
            &cache_dir,
            "exportLibrary",
            "db",
            "2020-01-01_00-00-00",
            b"edb-target",
        );

        let result = service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("restore must not fail even though it would otherwise prune its own source");
        assert!(result.restored);
        assert_eq!(std::fs::read(&live_pdb).unwrap(), b"pdb-target");
        assert_eq!(std::fs::read(&live_edb).unwrap(), b"edb-target");
    }

    #[test]
    fn restore_usb_backup_errors_when_snapshot_missing() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let err = service
            .restore_usb_backup(RestoreUsbBackupRequest {
                usb_root: usb.path().to_string_lossy().to_string(),
                timestamp: "1999-01-01_00-00-00".to_string(),
            })
            .expect_err("missing snapshot must error");
        assert!(matches!(err, BackendError::NotFound(_)));
    }

    #[test]
    fn delete_usb_backup_removes_both_files() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        let pdb_snapshot =
            touch_backup(&backups_dir, "export", "pdb", "2020-01-01_00-00-00", b"pdb");
        let edb_snapshot = touch_backup(
            &backups_dir,
            "exportLibrary",
            "db",
            "2020-01-01_00-00-00",
            b"edb",
        );

        let result = service
            .delete_usb_backup(DeleteUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("delete");
        assert!(result.deleted);
        assert!(
            result.backups.items.is_empty(),
            "the list comes back without it"
        );
        assert!(!pdb_snapshot.is_file());
        assert!(!edb_snapshot.is_file());

        let err = service
            .delete_usb_backup(DeleteUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect_err("deleting again must error");
        assert!(matches!(err, BackendError::NotFound(_)));
    }

    #[test]
    fn delete_usb_backup_removes_reason_sidecar() {
        let (_dir, service) = test_service();
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(&backups_dir, "export", "pdb", "2020-01-01_00-00-00", b"pdb");
        let sidecar = touch_reason(&backups_dir, "2020-01-01_00-00-00", "Before export", None);

        service
            .delete_usb_backup(DeleteUsbBackupRequest {
                usb_root: usb_root.to_string_lossy().to_string(),
                timestamp: "2020-01-01_00-00-00".to_string(),
            })
            .expect("delete");

        assert!(!sidecar.is_file());
    }

    #[test]
    fn reconcile_moves_reason_sidecar_alongside_archived_pair() {
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Club Stick");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let backups_dir = usb_backups_dir(usb_root);
        touch_backup(&backups_dir, "export", "pdb", "2020-01-01_00-00-00", b"old");
        touch_reason(&backups_dir, "2020-01-01_00-00-00", "Before export", None);
        touch_backup(
            &backups_dir,
            "export",
            "pdb",
            "2020-01-02_00-00-00",
            b"newest",
        );
        touch_reason(
            &backups_dir,
            "2020-01-02_00-00-00",
            "Before playlist reorder",
            None,
        );

        reconcile_backups(usb_root, 10, None);

        let cache_dir = cache_backups_dir(usb_root).expect("cache dir for named drive");
        assert!(
            backup_reason_path(&cache_dir, "2020-01-01_00-00-00").is_file(),
            "sidecar for the archived (older) pair must follow it to the cache dir"
        );
        assert!(
            !backup_reason_path(&backups_dir, "2020-01-01_00-00-00").is_file(),
            "sidecar must not be left behind on the USB once its pair has fully moved"
        );
        assert!(
            backup_reason_path(&backups_dir, "2020-01-02_00-00-00").is_file(),
            "sidecar for the pair kept on the USB (newest) must stay put"
        );
    }

    #[test]
    fn reconcile_prunes_reason_sidecar_when_pair_fully_pruned() {
        let usb = tempdir().unwrap();
        let cache = tempdir().unwrap();
        let usb_root = usb.path();
        name_drive(usb_root, "Club Stick");
        let _guard =
            crate::service::usb::staging::set_cache_root_for_test(Some(cache.path().to_path_buf()));

        let backups_dir = usb_backups_dir(usb_root);
        for i in 1..=3 {
            let ts = format!("2020-01-0{i}_00-00-00");
            touch_backup(
                &backups_dir,
                "export",
                "pdb",
                &ts,
                format!("v{i}").as_bytes(),
            );
            touch_reason(&backups_dir, &ts, "Before export", None);
        }

        reconcile_backups(usb_root, 1, None);

        let cache_dir = cache_backups_dir(usb_root).expect("cache dir for named drive");
        assert!(
            !backup_reason_path(&cache_dir, "2020-01-01_00-00-00").is_file(),
            "sidecar for a fully-pruned pair must be deleted, not orphaned in the cache dir"
        );
        assert!(
            backup_reason_path(&backups_dir, "2020-01-03_00-00-00").is_file(),
            "sidecar for the surviving newest pair must remain"
        );
    }

    #[test]
    fn backup_usb_databases_writes_reason_sidecar_alongside_copied_files() {
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        std::fs::create_dir_all(vendor_db_dir(usb_root)).unwrap();
        std::fs::write(vendor_pdb_path(usb_root), b"pdb").unwrap();
        std::fs::write(vendor_edb_path(usb_root), b"edb").unwrap();

        backup_usb_databases(usb_root, "Before export", Some(7), &mut |_| {});

        let backup_dir = usb_backups_dir(usb_root);
        let sidecars: Vec<_> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".reason.json"))
            .collect();
        assert_eq!(
            sidecars.len(),
            1,
            "exactly one reason sidecar per backup event"
        );

        let bytes = std::fs::read(sidecars[0].path()).unwrap();
        let marker: BackupReason = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(marker.reason, "Before export");
        assert_eq!(marker.playlist_count, Some(7));
    }

    #[test]
    fn backup_usb_databases_reads_back_a_missing_playlist_count_as_none() {
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        std::fs::create_dir_all(vendor_db_dir(usb_root)).unwrap();
        std::fs::write(vendor_pdb_path(usb_root), b"pdb").unwrap();

        backup_usb_databases(usb_root, "Before playlist reorder", None, &mut |_| {});

        let backup_dir = usb_backups_dir(usb_root);
        let sidecar = std::fs::read_dir(&backup_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().ends_with(".reason.json"))
            .expect("sidecar written");
        let bytes = std::fs::read(sidecar.path()).unwrap();
        let marker: BackupReason = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(marker.playlist_count, None);
    }

    #[test]
    fn backup_reason_deserializes_a_legacy_sidecar_missing_the_playlist_count_field() {
        let marker: BackupReason = serde_json::from_str(r#"{"reason":"Before export"}"#).unwrap();
        assert_eq!(marker.reason, "Before export");
        assert_eq!(marker.playlist_count, None);
    }

    #[test]
    fn backup_usb_databases_skips_sidecar_when_nothing_copied() {
        let usb = tempdir().unwrap();
        let usb_root = usb.path();
        // No live PDB/eDB present -- nothing to back up, so no sidecar either.
        backup_usb_databases(usb_root, "Before export", Some(3), &mut |_| {});

        let backup_dir = usb_backups_dir(usb_root);
        let sidecar_count = std::fs::read_dir(&backup_dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".reason.json"))
            .count();
        assert_eq!(sidecar_count, 0);
    }
}
