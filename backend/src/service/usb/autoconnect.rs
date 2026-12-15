//! USB autoconnect: read-only drive probing, the pure selection policy, and
//! reconciliation of `usb_devices.mounted` with what the OS has mounted.
//! The state machine and watcher/worker live here too; the frontend only
//! renders the backend-owned snapshot.

use super::identity::{self, slug};
use super::mounts;
use crate::error::BackendResult;
use crate::models::{
    SelectUsbData, UsbAutoconnectSelection, UsbDrive, UsbDriveListItem, UsbDrivesChangedPayload,
    WithPlaylists,
};
use crate::service::{BackendService, now};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The durable identity the policy compares: a named drive is matched by its
/// name slug (and must not be in conflict); an unnamed drive is matched by
/// its normalized mount path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub(crate) enum UsbIdentity {
    Name(String),
    Path(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SelectedUsb {
    pub root_path: Option<String>,
    pub identity: Option<UsbIdentity>,
    pub connected: bool,
    pub valid: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UsbAutoconnectAction {
    None,
    Select {
        root_path: String,
        device_id: Option<String>,
    },
    Reconnect {
        root_path: String,
        device_id: Option<String>,
    },
    MarkDisconnected,
}

/// Whether `root` looks like a DJ USB (rekordbox PIONEER/Contents, an Engine
/// Library, or this app's marker), without writing anything.
fn has_dj_layout(root: &Path) -> bool {
    root.join("PIONEER").join("Contents").is_dir()
        || root.join(".PIONEER").join("Contents").is_dir()
        || root.join("Contents").is_dir()
        || root.join("Engine Library").is_dir()
        || root.join(".dj-usb-tkit").join("drive.json").exists()
}

/// Read-only probe of one USB root. Never writes the marker, the database or
/// the staging cache: it only reads the marker name, resolves the known row
/// and checks the DJ layout.
pub(crate) fn probe_usb_drive(
    conn: &rusqlite::Connection,
    root: &Path,
    is_removable: bool,
) -> BackendResult<UsbDrive> {
    let (name, conflict, device_id) = identity::probe_drive_identity(conn, root)?;
    Ok(UsbDrive {
        root_path: root.to_string_lossy().into_owned(),
        device_id,
        name,
        known: false,
        has_dj_layout: has_dj_layout(root),
        is_removable,
        conflict,
    })
    .map(|mut drive| {
        drive.known = drive.device_id.is_some();
        drive
    })
}

/// The identity of a probed drive. A conflicting name is not an identity: the
/// drive counts as unnamed, matching the rest of the USB identity code.
pub(crate) fn drive_identity(drive: &UsbDrive) -> UsbIdentity {
    if let Some(name) = drive
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        && !drive.conflict
    {
        UsbIdentity::Name(slug(name))
    } else {
        UsbIdentity::Path(identity::root_key(Path::new(&drive.root_path)))
    }
}

fn drive_matches_identity(drive: &UsbDrive, identity: &UsbIdentity) -> bool {
    match identity {
        UsbIdentity::Name(wanted) => {
            !drive.conflict
                && drive
                    .name
                    .as_deref()
                    .is_some_and(|name| slug(name) == *wanted)
        }
        UsbIdentity::Path(wanted) => identity::root_key(Path::new(&drive.root_path)) == *wanted,
    }
}

fn eligible(drive: &UsbDrive) -> bool {
    drive.known || drive.has_dj_layout
}

fn unique_identity_match<'a>(
    drives: &'a [UsbDrive],
    identity: &UsbIdentity,
) -> Option<&'a UsbDrive> {
    let mut matches = drives
        .iter()
        .filter(|drive| drive_matches_identity(drive, identity));
    let first = matches.next()?;
    if matches.next().is_some() {
        None
    } else {
        Some(first)
    }
}

fn removed_selected(selected: &SelectedUsb, removed: &[UsbDrive]) -> bool {
    let Some(root) = selected.root_path.as_deref() else {
        return false;
    };
    let key = identity::root_key(Path::new(root));
    removed
        .iter()
        .any(|drive| identity::root_key(Path::new(&drive.root_path)) == key)
}

/// The autoconnect policy, pure over the previous snapshot and the diff.
///
/// Rules, in order:
/// 1. A non-empty selection (even invalid or disconnected) always blocks
///    automatic selection of another drive.
/// 2. A connected selection whose root disappeared reconnects only when the
///    same identity reappears exactly once in `added`; otherwise it is marked
///    disconnected. Adding other drives never replaces it.
/// 3. A disconnected selection reconnects when its identity appears exactly
///    once in `added`.
/// 4. With no selection, a single newly added eligible drive (known or DJ
///    layout) is selected; multiple added drives wait for the user.
pub(crate) fn decide_usb_autoconnect(
    selected: &SelectedUsb,
    added: &[UsbDrive],
    removed: &[UsbDrive],
) -> UsbAutoconnectAction {
    let has_selection = selected.root_path.is_some() || selected.identity.is_some();
    if !has_selection {
        let candidates: Vec<&UsbDrive> = added.iter().filter(|drive| eligible(drive)).collect();
        return match candidates.as_slice() {
            [drive] => UsbAutoconnectAction::Select {
                root_path: drive.root_path.clone(),
                device_id: drive.device_id.clone(),
            },
            _ => UsbAutoconnectAction::None,
        };
    }

    if selected.connected {
        if !removed_selected(selected, removed) {
            return UsbAutoconnectAction::None;
        }
        if let Some(identity) = &selected.identity
            && let Some(drive) = unique_identity_match(added, identity)
        {
            return UsbAutoconnectAction::Reconnect {
                root_path: drive.root_path.clone(),
                device_id: drive.device_id.clone(),
            };
        }
        return UsbAutoconnectAction::MarkDisconnected;
    }

    if let Some(identity) = &selected.identity
        && let Some(drive) = unique_identity_match(added, identity)
    {
        return UsbAutoconnectAction::Reconnect {
            root_path: drive.root_path.clone(),
            device_id: drive.device_id.clone(),
        };
    }
    UsbAutoconnectAction::None
}

/// Reconciles `usb_devices.mounted` with the OS mount list in one
/// transaction: every row is cleared first, then the named row for each
/// mounted marker name (when it isn't in conflict) or the unnamed row for
/// each mount path is marked mounted. Does not change `root_path`.
pub(crate) fn sync_usb_devices_mounted(
    conn: &rusqlite::Connection,
    mounted: &[PathBuf],
) -> BackendResult<()> {
    let tx = conn.unchecked_transaction()?;
    let timestamp = now();
    tx.execute(
        "UPDATE usb_devices SET mounted = 0, updated_at = ?1 WHERE mounted != 0",
        rusqlite::params![timestamp],
    )?;
    for root in mounted {
        let marker = identity::read_drive_name(root);
        let conflict = identity::marker_name_conflict(conn, root, marker.as_deref())?;
        if let Some(name) = marker.as_deref().filter(|_| !conflict) {
            tx.execute(
                "UPDATE usb_devices SET mounted = 1, updated_at = ?1
                 WHERE deleted_at IS NULL AND name_slug = ?2",
                rusqlite::params![now(), slug(name)],
            )?;
        } else {
            let key = identity::root_key(root);
            tx.execute(
                "UPDATE usb_devices SET mounted = 1, updated_at = ?1
                 WHERE deleted_at IS NULL AND name_slug IS NULL AND root_path_key = ?2",
                rusqlite::params![now(), key],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// The payload's selection block, from the backend-owned selection.
pub(crate) fn selection_payload(
    selected: &SelectedUsb,
    name: Option<&str>,
    device_id: Option<String>,
) -> UsbAutoconnectSelection {
    UsbAutoconnectSelection {
        root_path: selected.root_path.clone(),
        device_id,
        connected: selected.connected,
        valid: selected.valid,
        name: name.map(str::to_string),
    }
}

impl BackendService {
    /// Snapshot of currently mounted removable roots, probed read-only, and
    /// reconciliation of `usb_devices.mounted`.
    pub(crate) fn snapshot_mounted_drives(&self) -> BackendResult<Vec<UsbDrive>> {
        let roots = mounts::mounted_removable_roots();
        let conn = self.db.connect()?;
        sync_usb_devices_mounted(&conn, &roots)?;
        let mut drives = Vec::new();
        for root in roots {
            let removable = mounts::drive_is_removable(&root);
            match probe_usb_drive(&conn, &root, removable) {
                Ok(drive) => drives.push(drive),
                Err(err) => crate::logging::debug(
                    "usb-autoconnect",
                    format!("probing {} failed: {err:?}", root.display()),
                ),
            }
        }
        Ok(drives)
    }

    /// Known drives not currently mounted, as drives for the combined list.
    fn known_unmounted_drives(&self, mounted: &[UsbDrive]) -> BackendResult<Vec<UsbDrive>> {
        let items = self.list_usb_devices()?.items;
        let mounted_ids: std::collections::HashSet<String> = mounted
            .iter()
            .filter_map(|drive| drive.device_id.clone())
            .collect();
        let mounted_keys: std::collections::HashSet<String> = mounted
            .iter()
            .map(|drive| identity::root_key(Path::new(&drive.root_path)))
            .collect();
        let mut out = Vec::new();
        for item in items {
            if mounted_ids.contains(&item.id) {
                continue;
            }
            if mounted_keys.contains(&identity::root_key(Path::new(&item.root_path))) {
                continue;
            }
            if item.mounted {
                // The DB thought it was mounted but the OS snapshot doesn't
                // contain it; the mounted flag is reconciled separately.
            }
            out.push(UsbDrive {
                root_path: item.root_path,
                device_id: Some(item.id),
                name: item.label,
                known: true,
                has_dj_layout: false,
                is_removable: false,
                conflict: false,
            });
        }
        Ok(out)
    }

    /// The combined known + mounted chooser list. Mounted entries first, then
    /// known unmounted, then unknown mounted, stable by label/path.
    pub(crate) fn list_usb_drive_items(&self) -> BackendResult<Vec<UsbDriveListItem>> {
        let (mounted, known) = {
            let state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (state.mounted.clone(), state.drives.clone())
        };
        let summaries = self.list_usb_devices()?.items;
        let mounted_by_id: std::collections::HashMap<String, &UsbDrive> = mounted
            .iter()
            .filter_map(|drive| drive.device_id.clone().map(|id| (id, drive)))
            .collect();
        let mounted_keys: std::collections::HashSet<String> = mounted
            .iter()
            .map(|drive| identity::root_key(Path::new(&drive.root_path)))
            .collect();
        let mut items = Vec::<UsbDriveListItem>::new();
        let mut seen_ids = std::collections::HashSet::<String>::new();

        // Known rows, using the currently mounted path when the drive moved.
        for summary in &summaries {
            let live_root = mounted_by_id
                .get(&summary.id)
                .map(|drive| drive.root_path.clone())
                .unwrap_or_else(|| summary.root_path.clone());
            let is_mounted = summary.mounted
                || mounted_by_id.contains_key(&summary.id)
                || mounted_keys.contains(&identity::root_key(Path::new(&live_root)));
            seen_ids.insert(summary.id.clone());
            items.push(UsbDriveListItem {
                id: summary.id.clone(),
                root_path: live_root,
                label: summary.label.clone(),
                mounted: is_mounted,
                known: true,
                can_forget: true,
                last_seen_at: Some(summary.last_seen_at.clone()),
                missing: summary.missing,
                tooltip_text: summary.tooltip_text.clone(),
            });
        }

        // Unknown mounted drives.
        for drive in mounted {
            if drive
                .device_id
                .as_ref()
                .is_some_and(|id| seen_ids.contains(id))
            {
                continue;
            }
            let key = identity::root_key(Path::new(&drive.root_path));
            if items.iter().any(|item| {
                identity::root_key(Path::new(&item.root_path)) == key
                    || drive.device_id.as_ref().is_some_and(|id| item.id == *id)
            }) {
                continue;
            }
            let id = format!("mount:{key}");
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            items.push(UsbDriveListItem {
                id,
                root_path: drive.root_path.clone(),
                label: drive.name.clone(),
                mounted: true,
                known: false,
                can_forget: false,
                last_seen_at: None,
                missing: false,
                tooltip_text: drive.root_path.clone(),
            });
        }

        items.sort_by(|a, b| {
            b.mounted
                .cmp(&a.mounted)
                .then_with(|| b.known.cmp(&a.known))
                .then_with(|| {
                    a.label
                        .clone()
                        .unwrap_or_else(|| a.root_path.clone())
                        .cmp(&b.label.clone().unwrap_or_else(|| b.root_path.clone()))
                })
        });
        let _ = known;
        Ok(items)
    }
}

pub(crate) type UsbAutoconnectEmitter =
    std::sync::Arc<dyn Fn(UsbDrivesChangedPayload) + Send + Sync + 'static>;

#[derive(Default)]
pub(crate) struct UsbAutoconnectState {
    pub(crate) generation: u64,
    pub(crate) mounted: Vec<UsbDrive>,
    pub(crate) drives: Vec<UsbDrive>,
    pub(crate) selected: SelectedUsb,
    pub(crate) selected_name: Option<String>,
    pub(crate) selected_device_id: Option<String>,
    pub(crate) selection_data: Option<SelectUsbData>,
    pub(crate) status_note: Option<String>,
    pub(crate) pending: Option<UsbAutoconnectAction>,
    pub(crate) action_epoch: u64,
    pub(crate) startup_done: bool,
    pub(crate) started: bool,
    pub(crate) emitter: Option<UsbAutoconnectEmitter>,
}

impl std::fmt::Debug for UsbAutoconnectState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsbAutoconnectState")
            .field("generation", &self.generation)
            .field("mounted", &self.mounted)
            .field("selected", &self.selected)
            .field("pending", &self.pending)
            .field("startup_done", &self.startup_done)
            .field("started", &self.started)
            .finish()
    }
}

fn drive_key(drive: &UsbDrive) -> (UsbIdentity, String) {
    (
        drive_identity(drive),
        identity::root_key(Path::new(&drive.root_path)),
    )
}

fn diff_drives(old: &[UsbDrive], new: &[UsbDrive]) -> (Vec<UsbDrive>, Vec<UsbDrive>) {
    let old_keys: std::collections::HashSet<(UsbIdentity, String)> =
        old.iter().map(drive_key).collect();
    let new_keys: std::collections::HashSet<(UsbIdentity, String)> =
        new.iter().map(drive_key).collect();
    let added = new
        .iter()
        .filter(|drive| !old_keys.contains(&drive_key(drive)))
        .cloned()
        .collect();
    let removed = old
        .iter()
        .filter(|drive| !new_keys.contains(&drive_key(drive)))
        .cloned()
        .collect();
    (added, removed)
}

impl BackendService {
    fn load_saved_autoconnect_selection(&self) -> SelectedUsb {
        let saved = self
            .db
            .connect()
            .ok()
            .and_then(|conn| {
                crate::service::app_setting(&conn, crate::service::SETTING_UI_USB_ROOT).ok()
            })
            .flatten()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let Some(root) = saved else {
            return SelectedUsb::default();
        };
        let identity = self
            .db
            .connect()
            .ok()
            .and_then(|conn| {
                // Prefer a named known row at this path; otherwise the path
                // identity keeps reconnect from matching a different drive.
                let key = identity::root_key(Path::new(&root));
                conn.query_row(
                    "SELECT label FROM usb_devices
                     WHERE deleted_at IS NULL AND root_path_key = ?1
                     ORDER BY name_slug IS NULL, last_seen_at DESC LIMIT 1",
                    rusqlite::params![key],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .ok()
                .flatten()
                .flatten()
                .map(|name| UsbIdentity::Name(slug(&name)))
            })
            .unwrap_or_else(|| UsbIdentity::Path(identity::root_key(Path::new(&root))));
        SelectedUsb {
            root_path: Some(root),
            identity: Some(identity),
            connected: false,
            valid: false,
        }
    }

    /// Starts the platform watcher and the single autoconnect worker, loads
    /// the saved selection and takes the initial read-only snapshot.
    pub(crate) fn start_usb_autoconnect(
        &self,
        emitter: impl Fn(UsbDrivesChangedPayload) + Send + Sync + 'static,
    ) {
        let first = {
            let mut state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.started {
                state.emitter = Some(std::sync::Arc::new(emitter));
                false
            } else {
                state.emitter = Some(std::sync::Arc::new(emitter));
                state.started = true;
                true
            }
        };
        if !first {
            return;
        }
        let selected = self.load_saved_autoconnect_selection();
        {
            let mut state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.selected = selected;
        }
        // Initial snapshot: no event yet, the frontend hasn't subscribed.
        let _ = self.refresh_usb_drives_internal(true, false);
        self.spawn_usb_event_source();
        self.spawn_usb_autoconnect_worker();
    }

    fn spawn_usb_event_source(&self) {
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            use std::sync::mpsc;
            let service = self.clone();
            let (tx, rx) = mpsc::channel::<()>();
            #[cfg(target_os = "linux")]
            {
                spawn_linux_uevent_thread(tx.clone());
                spawn_udisks_thread(tx);
            }
            #[cfg(target_os = "macos")]
            spawn_macos_mount_observer(tx);
            #[cfg(target_os = "windows")]
            spawn_windows_device_watcher(tx);
            std::thread::Builder::new()
                .name("usb-autoconnect-watcher".to_string())
                .spawn(move || {
                    // Coalesce a burst of OS events into one snapshot, 200 ms
                    // after the last event.
                    while rx.recv().is_ok() {
                        while rx.try_recv().is_ok() {}
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        while rx.try_recv().is_ok() {}
                        if let Err(err) = service.refresh_usb_drives_internal(true, true) {
                            crate::logging::debug(
                                "usb-autoconnect",
                                format!("refresh after USB event failed: {err:?}"),
                            );
                        }
                    }
                })
                .ok();
        }
    }

    fn spawn_usb_autoconnect_worker(&self) {
        let service = self.clone();
        std::thread::Builder::new()
            .name("usb-autoconnect-worker".to_string())
            .spawn(move || {
                loop {
                    let (action, epoch) = {
                        let mut state = service
                            .usb_autoconnect
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        loop {
                            if state.startup_done
                                && let Some(action) = state.pending.take()
                            {
                                break (action, state.action_epoch);
                            }
                            state = service
                                .usb_autoconnect_wake
                                .wait(state)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                    };
                    if !service.process_usb_autoconnect_action(
                        action.clone(),
                        Some(epoch),
                        true,
                        true,
                    ) {
                        // Busy with an order edit or USB write: put the action
                        // back unless a newer snapshot superseded it.
                        let mut state = service
                            .usb_autoconnect
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if state.action_epoch == epoch && state.pending.is_none() {
                            state.pending = Some(action);
                        }
                        drop(
                            service
                                .usb_autoconnect_wake
                                .wait(state)
                                .unwrap_or_else(std::sync::PoisonError::into_inner),
                        );
                    }
                }
            })
            .ok();
    }

    /// The frontend calls this once after subscribing to
    /// `usb:drives-changed`. Runs startup reconciliation once and returns the
    /// current backend-owned state.
    pub(crate) fn usb_autoconnect_snapshot(&self) -> BackendResult<UsbDrivesChangedPayload> {
        let started = self
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .started;
        if !started {
            self.start_usb_autoconnect(|_| {});
        }
        let startup = !self
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .startup_done;
        if startup {
            self.reconcile_usb_autoconnect_at_startup();
        }
        self.build_usb_autoconnect_payload()
    }

    fn reconcile_usb_autoconnect_at_startup(&self) {
        let (selected, mounted) = {
            let state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (state.selected.clone(), state.mounted.clone())
        };
        let mut action = UsbAutoconnectAction::None;
        let mut validate_connected_root: Option<(String, UsbDrive)> = None;

        if let Some(root) = selected.root_path.as_deref() {
            let key = identity::root_key(Path::new(root));
            if let Some(drive) = mounted
                .iter()
                .find(|drive| identity::root_key(Path::new(&drive.root_path)) == key)
            {
                validate_connected_root = Some((root.to_string(), drive.clone()));
                {
                    let mut state = self
                        .usb_autoconnect
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.selected.identity = Some(drive_identity(drive));
                    state.selected.connected = true;
                    state.selected_device_id = drive.device_id.clone();
                    state.selected_name = drive.name.clone();
                }
            } else {
                {
                    let mut state = self
                        .usb_autoconnect
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.selected.connected = false;
                }
                action = decide_usb_autoconnect(
                    &SelectedUsb {
                        connected: true,
                        ..selected.clone()
                    },
                    &mounted,
                    &[UsbDrive {
                        root_path: root.to_string(),
                        ..UsbDrive {
                            root_path: String::new(),
                            device_id: None,
                            name: None,
                            known: false,
                            has_dj_layout: false,
                            is_removable: false,
                            conflict: false,
                        }
                    }],
                );
            }
        } else {
            action = decide_usb_autoconnect(&selected, &mounted, &[]);
        }

        if let Some((root, drive)) = validate_connected_root {
            let _ = self.auto_select_usb(&root, drive.device_id.as_deref(), false, None, false);
        }
        match action {
            UsbAutoconnectAction::None => {}
            UsbAutoconnectAction::MarkDisconnected => {
                let mut state = self
                    .usb_autoconnect
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.selected.connected = false;
                state.selected.valid = false;
                state.selection_data = None;
            }
            action => {
                let _ = self.process_usb_autoconnect_action(action, None, false, false);
            }
        }
        {
            let mut state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.startup_done = true;
        }
        self.notify_usb_autoconnect();
    }

    fn selection_data_with_playlists(
        &self,
        selection_data: Option<SelectUsbData>,
    ) -> BackendResult<Option<WithPlaylists<SelectUsbData>>> {
        match selection_data {
            Some(data) => Ok(Some(WithPlaylists {
                data,
                state: self.playlists_state()?,
            })),
            None => Ok(None),
        }
    }

    fn build_usb_autoconnect_payload(&self) -> BackendResult<UsbDrivesChangedPayload> {
        let drives = self.list_usb_drive_items()?;
        let (generation, mounted, selection, status_note, selection_data) = {
            let mut state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                state.generation,
                state.mounted.clone(),
                selection_payload(
                    &state.selected,
                    state.selected_name.as_deref(),
                    state.selected_device_id.clone(),
                ),
                state.status_note.clone(),
                // One-shot: the selection result belongs to the next payload
                // only, so later refreshes/snapshots don't re-run auto-diagnostics.
                state.selection_data.take(),
            )
        };
        let selection_data = self.selection_data_with_playlists(selection_data)?;
        Ok(UsbDrivesChangedPayload {
            generation,
            added: Vec::new(),
            removed: Vec::new(),
            mounted,
            drives,
            selection,
            status_note,
            selection_data,
        })
    }

    pub(crate) fn refresh_usb_drives(&self) -> BackendResult<UsbDrivesChangedPayload> {
        self.refresh_usb_drives_internal(true, true)
    }

    /// Wakes the autoconnect worker when a job or order edit released the USB.
    pub(crate) fn notify_usb_autoconnect(&self) {
        // Hold the state lock while notifying so a notification cannot slip
        // between the worker requeueing an action and entering `wait`.
        let _state = self
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.usb_autoconnect_wake.notify_all();
    }

    fn refresh_usb_drives_internal(
        &self,
        reconcile: bool,
        emit: bool,
    ) -> BackendResult<UsbDrivesChangedPayload> {
        let mounted = self.snapshot_mounted_drives()?;
        let known = self.known_unmounted_drives(&mounted)?;
        let mut drives = mounted.clone();
        drives.extend(known);
        let (added, removed, generation, selection, status_note, selection_data) = {
            let mut state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (added, removed) = diff_drives(&state.mounted, &mounted);
            let changed = !added.is_empty() || !removed.is_empty();
            if changed {
                state.generation = state.generation.saturating_add(1);
            }
            state.mounted = mounted.clone();
            state.drives = drives.clone();
            if reconcile && state.startup_done && changed {
                let action = decide_usb_autoconnect(&state.selected, &added, &removed);
                if action != UsbAutoconnectAction::None {
                    state.pending = Some(action);
                    state.action_epoch = state.action_epoch.saturating_add(1);
                } else if state.selected.connected && !added.is_empty() {
                    state.status_note =
                        Some(crate::i18n::tr::usb_autoconnect_other_drive().render());
                }
            }
            (
                added,
                removed,
                state.generation,
                selection_payload(
                    &state.selected,
                    state.selected_name.as_deref(),
                    state.selected_device_id.clone(),
                ),
                state.status_note.clone(),
                // One-shot, same as build_usb_autoconnect_payload.
                state.selection_data.take(),
            )
        };
        let items = self.list_usb_drive_items()?;
        let selection_data = self.selection_data_with_playlists(selection_data)?;
        let mut payload = UsbDrivesChangedPayload {
            generation,
            added,
            removed,
            mounted: mounted.clone(),
            drives: items,
            selection,
            status_note,
            selection_data,
        };
        if reconcile {
            self.notify_usb_autoconnect();
        }
        if emit {
            self.emit_usb_drives_changed(&payload);
        }
        // `payload` is also the return value; suppress unused-mut lint.
        payload.added.shrink_to_fit();
        Ok(payload)
    }

    pub(crate) fn emit_usb_drives_changed(&self, payload: &UsbDrivesChangedPayload) {
        let emitter = self
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .emitter
            .clone();
        if let Some(emitter) = emitter {
            emitter(payload.clone());
        }
    }

    fn process_usb_autoconnect_action(
        &self,
        action: UsbAutoconnectAction,
        epoch: Option<u64>,
        require_unlocked: bool,
        emit: bool,
    ) -> bool {
        if let Some(epoch) = epoch {
            let state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.action_epoch != epoch {
                return true;
            }
        }
        if require_unlocked && self.usb_order_edit_open() {
            return false;
        }
        match action {
            UsbAutoconnectAction::None => true,
            UsbAutoconnectAction::MarkDisconnected => {
                let mut state = self
                    .usb_autoconnect
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.selected.connected = false;
                state.selected.valid = false;
                state.selection_data = None;
                state.status_note = Some(crate::i18n::tr::usb_autoconnect_disconnected().render());
                drop(state);
                if let Ok(payload) = self.build_usb_autoconnect_payload() {
                    self.emit_usb_drives_changed(&payload);
                }
                true
            }
            UsbAutoconnectAction::Select {
                root_path,
                device_id,
            } => self.auto_select_usb(&root_path, device_id.as_deref(), false, epoch, emit),
            UsbAutoconnectAction::Reconnect {
                root_path,
                device_id,
            } => self.auto_select_usb(&root_path, device_id.as_deref(), true, epoch, emit),
        }
    }

    /// Automatic selection/reconnect. Acquires the selection lock and USB
    /// write lock, validates the candidate without switching an open order
    /// edit, and saves `ui_usb_root_v1` only on a valid selection. Returns
    /// false only when busy and the action should be retried.
    fn auto_select_usb(
        &self,
        root_path: &str,
        device_id: Option<&str>,
        reconnect: bool,
        epoch: Option<u64>,
        emit: bool,
    ) -> bool {
        let _selection_guard = self
            .usb_selection_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(epoch) = epoch {
            let state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.action_epoch != epoch {
                return true;
            }
        }
        if self.usb_order_edit_open() {
            return false;
        }
        // Re-probe before acting: the drive may have been unplugged or
        // replaced between the snapshot and the worker.
        let candidate = match self.db.connect().and_then(|conn| {
            probe_usb_drive(
                &conn,
                Path::new(root_path),
                mounts::drive_is_removable(Path::new(root_path)),
            )
        }) {
            Ok(drive) => drive,
            Err(_) => {
                self.mark_autoconnect_disconnected(None);
                return true;
            }
        };
        if reconnect {
            let wanted = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .selected
                .identity
                .clone();
            if let Some(wanted) = wanted
                && !drive_matches_identity(&candidate, &wanted)
            {
                self.mark_autoconnect_disconnected(None);
                return true;
            }
        }
        let Some(_write_guard) = self.try_lock_usb_writes() else {
            return false;
        };
        let usb = match self.check_usb_root(crate::models::ValidateUsbRootRequest {
            path: root_path.to_string(),
        }) {
            Ok(usb) => usb,
            Err(err) => {
                crate::logging::debug(
                    "usb-autoconnect",
                    format!("automatic validation failed: {}", err.english()),
                );
                self.mark_autoconnect_disconnected(Some(
                    crate::i18n::tr::usb_autoconnect_failed().render(),
                ));
                return true;
            }
        };
        let valid = usb.valid;
        let normalized = usb
            .normalized_root
            .clone()
            .unwrap_or_else(|| root_path.to_string());
        if valid {
            self.set_selected_usb_root(Some(PathBuf::from(&normalized)));
            if let Err(err) = self.save_usb_root_setting(Some(&normalized)) {
                crate::logging::debug(
                    "usb-autoconnect",
                    format!("saving the auto-selected root failed: {err:?}"),
                );
            }
        }
        let data = self.build_select_usb_data(usb);
        let (name, selected_device_id) = data
            .as_ref()
            .ok()
            .and_then(|data| data.device_name.as_ref().and_then(|name| name.name.clone()))
            .map(|name| (Some(name), device_id.map(str::to_string)))
            .unwrap_or((candidate.name.clone(), candidate.device_id.clone()));
        {
            let mut state = self
                .usb_autoconnect
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.selected = SelectedUsb {
                root_path: Some(normalized.clone()),
                identity: Some(drive_identity(&candidate)),
                connected: valid,
                valid,
            };
            state.selected_name = name;
            state.selected_device_id = selected_device_id;
            state.selection_data = data.ok();
            state.status_note = if valid {
                None
            } else {
                state
                    .selection_data
                    .as_ref()
                    .map(|data| data.usb.status_text.clone())
                    .filter(|text| !text.is_empty())
                    .or_else(|| Some(crate::i18n::tr::usb_autoconnect_disconnected().render()))
            };
        }
        if emit && let Ok(payload) = self.build_usb_autoconnect_payload() {
            self.emit_usb_drives_changed(&payload);
        }
        true
    }

    fn mark_autoconnect_disconnected(&self, reason: Option<String>) {
        let mut state = self
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.selected.connected = false;
        state.selected.valid = false;
        state.selection_data = None;
        state.status_note = Some(
            reason
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| crate::i18n::tr::usb_autoconnect_disconnected().render()),
        );
        drop(state);
        if let Ok(payload) = self.build_usb_autoconnect_payload() {
            self.emit_usb_drives_changed(&payload);
        }
    }

    /// Called by `select_usb` after a manual selection so autoconnect state
    /// mirrors it and pending automatic work is cleared.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_manual_usb_selection(
        &self,
        root: Option<String>,
        identity: Option<UsbIdentity>,
        connected: bool,
        valid: bool,
        name: Option<String>,
        device_id: Option<String>,
        selection_data: Option<SelectUsbData>,
        clear_pending: bool,
    ) {
        let mut state = self
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.selected = SelectedUsb {
            root_path: root,
            identity,
            connected,
            valid,
        };
        state.selected_name = name;
        state.selected_device_id = device_id;
        state.selection_data = selection_data;
        state.status_note = None;
        if clear_pending {
            state.pending = None;
            state.action_epoch = state.action_epoch.saturating_add(1);
        }
    }
}

#[cfg(target_os = "linux")]
fn spawn_linux_uevent_thread(tx: std::sync::mpsc::Sender<()>) {
    std::thread::Builder::new()
        .name("usb-uevent".to_string())
        .spawn(move || unsafe {
            let fd = libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
                libc::NETLINK_KOBJECT_UEVENT,
            );
            if fd < 0 {
                return;
            }
            let mut addr: libc::sockaddr_nl = std::mem::zeroed();
            addr.nl_family = libc::AF_NETLINK as u16;
            addr.nl_groups = 1;
            if libc::bind(
                fd,
                (&addr as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as u32,
            ) < 0
            {
                libc::close(fd);
                return;
            }
            let mut buf = [0u8; 4096];
            loop {
                let len = libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0);
                if len <= 0 {
                    continue;
                }
                let text = String::from_utf8_lossy(&buf[..len as usize]);
                if (text.contains("ACTION=add")
                    || text.contains("ACTION=remove")
                    || text.contains("ACTION=change"))
                    && text.contains("SUBSYSTEM=block")
                    && tx.send(()).is_err()
                {
                    break;
                }
            }
            libc::close(fd);
        })
        .ok();
}

#[cfg(target_os = "linux")]
fn spawn_udisks_thread(tx: std::sync::mpsc::Sender<()>) {
    // ObjectManager signals cover both InterfacesAdded (mount) and
    // InterfacesRemoved (unmount/eject without unplugging).
    let Ok(rule) = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.ObjectManager")
        .and_then(|builder| builder.path_namespace("/org/freedesktop/UDisks2"))
    else {
        return;
    };
    spawn_udisks_rule(tx.clone(), rule.build());

    // Filesystem PropertiesChanged catches MountPoints updates that do not
    // add or remove the interface.
    let Ok(rule) = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .and_then(|builder| builder.member("PropertiesChanged"))
        .and_then(|builder| builder.path_namespace("/org/freedesktop/UDisks2/block_devices"))
    else {
        return;
    };
    spawn_udisks_rule(tx, rule.build());
}

#[cfg(target_os = "linux")]
fn spawn_udisks_rule(tx: std::sync::mpsc::Sender<()>, rule: zbus::MatchRule<'static>) {
    std::thread::Builder::new()
        .name("usb-udisks".to_string())
        .spawn(move || {
            let Ok(conn) = zbus::blocking::Connection::system() else {
                return;
            };
            let Ok(iterator) =
                zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(8))
            else {
                return;
            };
            for message in iterator {
                if message.is_ok() && tx.send(()).is_err() {
                    break;
                }
            }
        })
        .ok();
}

#[cfg(target_os = "macos")]
fn spawn_macos_mount_observer(tx: std::sync::mpsc::Sender<()>) {
    use block2::RcBlock;
    use objc2_app_kit::{
        NSWorkspace, NSWorkspaceDidMountNotification, NSWorkspaceDidUnmountNotification,
    };
    use objc2_foundation::{NSNotification, NSOperationQueue};
    use std::ptr::NonNull;

    // AppKit notifications are observed on the main queue. Registering there
    // also makes this safe when start_usb_autoconnect runs off the main thread.
    let register = RcBlock::new(move || {
        let workspace = NSWorkspace::sharedWorkspace();
        let center = workspace.notificationCenter();
        let queue = NSOperationQueue::mainQueue();
        for name in unsafe {
            [
                NSWorkspaceDidMountNotification,
                NSWorkspaceDidUnmountNotification,
            ]
        } {
            let tx = tx.clone();
            let observer = RcBlock::new(move |_note: NonNull<NSNotification>| {
                let _ = tx.send(());
            });
            let token = unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    None,
                    Some(&queue),
                    &observer,
                )
            };
            // The observer stays registered for the life of the process.
            std::mem::forget(token);
        }
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&register) };
}

#[cfg(target_os = "windows")]
static WINDOWS_USB_WATCHER_TX: std::sync::OnceLock<std::sync::mpsc::Sender<()>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
unsafe extern "system" fn windows_usb_wnd_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, DefWindowProcW, WM_DEVICECHANGE,
    };
    unsafe {
        if msg == WM_DEVICECHANGE {
            let event = wparam as u32;
            if (event == DBT_DEVICEARRIVAL || event == DBT_DEVICEREMOVECOMPLETE)
                && let Some(tx) = WINDOWS_USB_WATCHER_TX.get()
            {
                let _ = tx.send(());
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(target_os = "windows")]
fn spawn_windows_device_watcher(tx: std::sync::mpsc::Sender<()>) {
    use windows_sys::Win32::System::Ioctl::{GUID_DEVINTERFACE_DISK, GUID_DEVINTERFACE_VOLUME};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DBT_DEVTYP_DEVICEINTERFACE, DEV_BROADCAST_DEVICEINTERFACE_W,
        DEVICE_NOTIFY_WINDOW_HANDLE, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
        RegisterClassExW, RegisterDeviceNotificationW, TranslateMessage,
        UnregisterDeviceNotification, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    };
    let _ = WINDOWS_USB_WATCHER_TX.set(tx);
    std::thread::Builder::new()
        .name("usb-device-watcher".to_string())
        .spawn(move || unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name: Vec<u16> = "dj_usb_tkit_device_watcher\0".encode_utf16().collect();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(windows_usb_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            if RegisterClassExW(&wc) == 0 {
                return;
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            let mut notifications = Vec::new();
            for guid in [GUID_DEVINTERFACE_VOLUME, GUID_DEVINTERFACE_DISK] {
                let filter = DEV_BROADCAST_DEVICEINTERFACE_W {
                    dbcc_size: std::mem::size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
                    dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE,
                    dbcc_reserved: 0,
                    dbcc_classguid: guid,
                    dbcc_name: [0],
                };
                let handle = RegisterDeviceNotificationW(
                    hwnd,
                    (&filter as *const DEV_BROADCAST_DEVICEINTERFACE_W).cast(),
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                );
                if !handle.is_null() {
                    notifications.push(handle);
                }
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for handle in notifications {
                UnregisterDeviceNotification(handle);
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(root: &str, name: Option<&str>, known: bool, layout: bool) -> UsbDrive {
        UsbDrive {
            root_path: root.to_string(),
            device_id: known.then(|| format!("id:{root}")),
            name: name.map(str::to_string),
            known,
            has_dj_layout: layout,
            is_removable: true,
            conflict: false,
        }
    }

    fn selected(root: &str, identity: Option<UsbIdentity>, connected: bool) -> SelectedUsb {
        SelectedUsb {
            root_path: Some(root.to_string()),
            identity,
            connected,
            valid: connected,
        }
    }

    #[test]
    fn selection_data_is_delivered_only_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = crate::service::BackendService::new(dir.path()).expect("service");
        service
            .usb_autoconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .selection_data = Some(crate::models::SelectUsbData {
            usb: crate::models::ValidateUsbRootData {
                valid: true,
                normalized_root: Some("/mnt/usb".into()),
                has_write_access: true,
                can_initialize: false,
                status_text: "ok".into(),
                init_hint_text: String::new(),
                warnings: Vec::new(),
            },
            audio_formats: None,
            engine_library: None,
            device_name: None,
            devices: Vec::new(),
            drives: Vec::new(),
        });
        let first = service
            .build_usb_autoconnect_payload()
            .expect("first payload");
        let second = service
            .build_usb_autoconnect_payload()
            .expect("second payload");
        assert!(first.selection_data.is_some());
        assert!(second.selection_data.is_none());
    }

    #[test]
    fn no_selection_selects_only_one_eligible_drive() {
        let known = drive("/mnt/a", None, true, false);
        let layout = drive("/mnt/b", None, false, true);
        let blank = drive("/mnt/c", None, false, false);

        assert_eq!(
            decide_usb_autoconnect(&SelectedUsb::default(), std::slice::from_ref(&known), &[]),
            UsbAutoconnectAction::Select {
                root_path: "/mnt/a".into(),
                device_id: Some("id:/mnt/a".into()),
            }
        );
        assert_eq!(
            decide_usb_autoconnect(&SelectedUsb::default(), std::slice::from_ref(&layout), &[]),
            UsbAutoconnectAction::Select {
                root_path: "/mnt/b".into(),
                device_id: None,
            }
        );
        assert_eq!(
            decide_usb_autoconnect(&SelectedUsb::default(), &[blank], &[]),
            UsbAutoconnectAction::None
        );
        assert_eq!(
            decide_usb_autoconnect(&SelectedUsb::default(), &[known, layout], &[]),
            UsbAutoconnectAction::None
        );
    }

    #[test]
    fn a_selection_blocks_auto_select_of_another_drive() {
        let other = drive("/mnt/other", None, true, true);
        let sel = selected(
            "/mnt/old",
            Some(UsbIdentity::Path("/mnt/old".into())),
            false,
        );
        assert_eq!(
            decide_usb_autoconnect(&sel, &[other], &[]),
            UsbAutoconnectAction::None
        );
    }

    #[test]
    fn disconnected_named_drive_reconnects_at_a_new_path() {
        let moved = drive("/mnt/new", Some("Club Stick"), true, true);
        let sel = selected(
            "/mnt/old",
            Some(UsbIdentity::Name(slug("Club Stick"))),
            false,
        );
        assert_eq!(
            decide_usb_autoconnect(&sel, &[moved], &[]),
            UsbAutoconnectAction::Reconnect {
                root_path: "/mnt/new".into(),
                device_id: Some("id:/mnt/new".into()),
            }
        );
    }

    #[test]
    fn disconnected_unnamed_drive_requires_the_same_path() {
        let moved = drive("/mnt/new", None, false, true);
        let sel = selected(
            "/mnt/old",
            Some(UsbIdentity::Path(identity::root_key(Path::new("/mnt/old")))),
            false,
        );
        assert_eq!(
            decide_usb_autoconnect(&sel, &[moved], &[]),
            UsbAutoconnectAction::None
        );
    }

    #[test]
    fn ambiguous_same_name_match_does_not_reconnect() {
        let a = drive("/mnt/a", Some("Club Stick"), true, true);
        let b = drive("/mnt/b", Some("Club Stick"), true, true);
        let sel = selected(
            "/mnt/old",
            Some(UsbIdentity::Name(slug("Club Stick"))),
            false,
        );
        assert_eq!(
            decide_usb_autoconnect(&sel, &[a, b], &[]),
            UsbAutoconnectAction::None
        );
    }

    #[test]
    fn connected_selected_removal_marks_disconnected_unless_same_identity_returns() {
        let old = drive("/mnt/old", Some("Stick"), true, true);
        let sel = selected("/mnt/old", Some(UsbIdentity::Name(slug("Stick"))), true);
        assert_eq!(
            decide_usb_autoconnect(&sel, &[], std::slice::from_ref(&old)),
            UsbAutoconnectAction::MarkDisconnected
        );
        let moved = drive("/mnt/new", Some("Stick"), true, true);
        assert_eq!(
            decide_usb_autoconnect(&sel, &[moved], &[old]),
            UsbAutoconnectAction::Reconnect {
                root_path: "/mnt/new".into(),
                device_id: Some("id:/mnt/new".into()),
            }
        );
    }

    #[test]
    fn diff_detects_move_and_replacement() {
        let old = drive("/mnt/a", Some("Stick"), true, true);
        let moved = drive("/mnt/b", Some("Stick"), true, true);
        let (added, removed) =
            diff_drives(std::slice::from_ref(&old), std::slice::from_ref(&moved));
        assert_eq!(added, vec![moved]);
        assert_eq!(removed, vec![old]);

        let replacement = drive("/mnt/a", Some("Other"), true, true);
        let (added, removed) = diff_drives(
            &[drive("/mnt/a", Some("Stick"), true, true)],
            std::slice::from_ref(&replacement),
        );
        assert_eq!(added, vec![replacement]);
        assert_eq!(removed.len(), 1);
    }
}
