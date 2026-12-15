//! What the operating system says about the drive a path is on: which
//! mount covers it, whether that is a USB device, and the volume label to
//! suggest as the drive's name. Linux reads `/proc/mounts` and udev's
//! `/dev/disk` links; Windows and macOS ask `sysinfo`.

use std::path::Path;
use std::path::PathBuf;

/// Best-effort guess at a name for `usb_root`, drawn from the OS's own
/// filesystem label -- only offered when the root is actually on a
/// removable USB device (never suggested for an arbitrary local directory).
/// The user still confirms/edits it; a failed guess just means an empty
/// field, never an error.
#[cfg(target_os = "linux")]
pub(crate) fn suggest_drive_name(usb_root: &Path) -> Option<String> {
    let canon = std::fs::canonicalize(usb_root).ok()?;
    let device = linux_mount_for_path(&canon)?.source;
    if !linux_device_is_usb(&device) {
        return None;
    }
    linux_fs_label_for_device(&device)
}

/// Windows/macOS: delegate to `sysinfo`'s disk enumeration (backed by
/// `GetVolumeInformationW`/`GetDriveTypeW` on Windows, DiskArbitration on
/// macOS) rather than hand-rolling the equivalent FFI ourselves -- unlike
/// the Linux path above (plain files under `/proc` and `/dev`, easy to get
/// right and to unit test), the Windows/macOS APIs are binary FFI that
/// can't be exercised or verified from this Linux-only dev environment, so
/// reusing an established, widely-used crate is the safer bet.
#[cfg(not(target_os = "linux"))]
pub(crate) fn suggest_drive_name(usb_root: &Path) -> Option<String> {
    let canon = std::fs::canonicalize(usb_root).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;

    // Same "longest matching mount point wins" rule as the Linux path.
    let disk = disks
        .iter()
        .fold(None, |best: Option<&sysinfo::Disk>, disk| {
            let mount = disk.mount_point();
            if !canon.starts_with(mount) {
                return best;
            }
            match best {
                Some(b) if b.mount_point().as_os_str().len() >= mount.as_os_str().len() => best,
                _ => Some(disk),
            }
        })?;

    if !disk.is_removable() {
        return None;
    }
    let name = disk.name().to_string_lossy().trim().to_string();
    if name.is_empty() { None } else { Some(name) }
}

/// All removable USB mount points currently mounted, as root paths. Linux
/// reads `/proc/mounts` and checks `/dev/disk/by-id`; Windows/macOS use
/// `sysinfo`'s removable disk list.
#[cfg(target_os = "linux")]
pub(crate) fn mounted_removable_roots() -> Vec<PathBuf> {
    let Ok(content) = std::fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for line in content.lines() {
        let mut fields = line.split_whitespace();
        let (Some(fs_spec), Some(fs_file)) = (fields.next(), fields.next()) else {
            continue;
        };
        let source = PathBuf::from(linux_unescape_mount_field(fs_spec));
        if !linux_device_is_usb(&source) {
            continue;
        }
        let mount_point = PathBuf::from(linux_unescape_mount_field(fs_file));
        if mount_point.is_dir() && !roots.contains(&mount_point) {
            roots.push(mount_point);
        }
    }
    roots
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn mounted_removable_roots() -> Vec<PathBuf> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = disks
        .iter()
        .filter(|disk| disk.is_removable())
        .map(|disk| disk.mount_point().to_path_buf())
        .collect();
    roots.sort();
    roots.dedup();
    roots
}

/// Whether `root` is on a removable USB device right now.
pub(crate) fn drive_is_removable(root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        linux_mount_for_path(root).is_some_and(|mount| linux_device_is_usb(&mount.source))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let Ok(canon) = std::fs::canonicalize(root) else {
            return false;
        };
        let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
            return false;
        };
        disks
            .iter()
            .filter(|disk| disk.is_removable() && canon.starts_with(disk.mount_point()))
            .max_by_key(|disk| disk.mount_point().as_os_str().len())
            .is_some()
    }
}

#[cfg(target_os = "linux")]
fn linux_unescape_mount_field(raw: &str) -> String {
    // /proc/mounts octal-escapes space/tab/newline/backslash in its fields
    // (see proc(5)) -- undo that so paths compare correctly.
    raw.replace("\\134", "\\")
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
}

/// A `/proc/mounts` entry: what is mounted where, as which filesystem.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinuxMount {
    /// The mount source, e.g. `/dev/sdb1`.
    pub(crate) source: PathBuf,
    pub(crate) mount_point: PathBuf,
    /// The filesystem type as the kernel names it (`vfat`, `exfat`, `fuseblk`, ...).
    pub(crate) fs_type: String,
}

/// The `/proc/mounts` entry covering `path`: the one whose mount point is the
/// longest matching prefix of `path`, the same "most specific mount wins" rule
/// `df`/`lsblk` use.
#[cfg(target_os = "linux")]
pub(crate) fn linux_mount_for_path(path: &Path) -> Option<LinuxMount> {
    let content = std::fs::read_to_string("/proc/mounts").ok()?;
    linux_mount_from_mounts_content(&content, path)
}

#[cfg(target_os = "linux")]
fn linux_mount_from_mounts_content(content: &str, path: &Path) -> Option<LinuxMount> {
    let mut best: Option<LinuxMount> = None;
    for line in content.lines() {
        let mut fields = line.split_whitespace();
        let (Some(fs_spec), Some(fs_file), Some(fs_vfstype)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let mount_point = PathBuf::from(linux_unescape_mount_field(fs_file));
        if !path.starts_with(&mount_point) {
            continue;
        }
        let is_longer = best.as_ref().is_none_or(|current| {
            mount_point.as_os_str().len() > current.mount_point.as_os_str().len()
        });
        if is_longer {
            best = Some(LinuxMount {
                source: PathBuf::from(linux_unescape_mount_field(fs_spec)),
                mount_point,
                fs_type: fs_vfstype.to_string(),
            });
        }
    }
    best
}

/// Whether `device` is backed by USB (has a `usb-*` entry under
/// `/dev/disk/by-id/` resolving to it), the technique `sysinfo`'s own
/// `Disk::is_removable()` uses on Linux. Read directly because the callers
/// already have the device from `/proc/mounts`, which `sysinfo`'s disk list
/// doesn't hand out with the filesystem type they need.
#[cfg(target_os = "linux")]
pub(crate) fn linux_device_is_usb(device: &Path) -> bool {
    let Ok(device_canon) = device.canonicalize() else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir("/dev/disk/by-id/") else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("usb-"))
            && entry.path().canonicalize().is_ok_and(|p| p == device_canon)
    })
}

/// Reads the filesystem label for `device` via `/dev/disk/by-label/`
/// (populated by udev from the partition's own volume label).
#[cfg(target_os = "linux")]
fn linux_fs_label_for_device(device: &Path) -> Option<String> {
    let device_canon = device.canonicalize().ok()?;
    let entries = std::fs::read_dir("/dev/disk/by-label/").ok()?;
    for entry in entries.flatten() {
        let Ok(target) = entry.path().canonicalize() else {
            continue;
        };
        if target != device_canon {
            continue;
        }
        let raw = entry.file_name().to_string_lossy().to_string();
        let label = linux_unescape_udev_label(&raw);
        let trimmed = label.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// udev encodes non-alphanumeric bytes in `by-label` symlink names as
/// `\xHH` hex escapes; undo that to recover the real label text.
#[cfg(target_os = "linux")]
fn linux_unescape_udev_label(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && bytes.get(i + 1) == Some(&b'x')
            && i + 3 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 4])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_mount_from_mounts_content_picks_longest_matching_mount_point() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\n\
             /dev/sdb1 /media/user/CLUBSTICK vfat rw 0 0\n\
             tmpfs /tmp tmpfs rw 0 0\n";
        let path = std::path::Path::new("/media/user/CLUBSTICK/PIONEER/rekordbox");
        assert_eq!(
            linux_mount_from_mounts_content(mounts, path),
            Some(LinuxMount {
                source: PathBuf::from("/dev/sdb1"),
                mount_point: PathBuf::from("/media/user/CLUBSTICK"),
                fs_type: "vfat".to_string(),
            })
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_mount_from_mounts_content_unescapes_octal_sequences() {
        let mounts = "/dev/sdb1 /media/user/My\\040Stick vfat rw 0 0\n";
        let path = std::path::Path::new("/media/user/My Stick/PIONEER");
        assert_eq!(
            linux_mount_from_mounts_content(mounts, path).map(|m| m.source),
            Some(PathBuf::from("/dev/sdb1"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_mount_from_mounts_content_returns_none_when_no_mount_covers_path() {
        let mounts = "/dev/sda1 /home ext4 rw 0 0\n";
        let path = std::path::Path::new("/media/user/CLUBSTICK");
        assert_eq!(linux_mount_from_mounts_content(mounts, path), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_unescape_udev_label_decodes_hex_escapes() {
        assert_eq!(linux_unescape_udev_label("CLUB\\x20STICK"), "CLUB STICK");
        assert_eq!(linux_unescape_udev_label("PLAIN"), "PLAIN");
        assert_eq!(linux_unescape_udev_label("trailing\\x2"), "trailing\\x2");
    }
}
