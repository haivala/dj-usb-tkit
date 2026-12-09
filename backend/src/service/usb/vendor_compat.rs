use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

pub const USB_VENDOR_ROOT_DIR: &str = "PIONEER";
/// The vendor folder on a stick rekordbox made with it hidden; see [`VendorDir`].
pub(crate) const USB_HIDDEN_VENDOR_ROOT_DIR: &str = ".PIONEER";
pub const USB_VENDOR_DB_DIR: &str = "rekordbox";
pub const USB_VENDOR_DB_DIR_LOWER: &str = "rekordbox";
pub(crate) const DESKTOP_VENDOR_DIR: &str = "Pioneer";
pub const USB_CONTENTS_DIR: &str = "Contents";
pub const USB_ANALYSIS_DIR: &str = "USBANLZ";
pub const USB_ARTWORK_DIR: &str = "Artwork";

pub(crate) const USB_CONTENTS_PREFIX: &str = "/Contents/";

pub(crate) const REKORDBOX_DB_ENV_KEY: &str = "DJUSBTKIT_REKORDBOX_DB_PATH";
/// Pre-rename name of [`REKORDBOX_DB_ENV_KEY`], still honoured.
pub(crate) const LEGACY_REKORDBOX_DB_ENV_KEY: &str = "DJUSBTKIT_MASTER_DB_PATH";
pub(crate) const USB_ROOT_ENV_KEY: &str = "DJUSBTKIT_USB_ROOT";

/// The PDB's file name in the vendor database folder.
pub(crate) const PDB_FILE_NAME: &str = "export.pdb";
/// The eDB's file name in the vendor database folder.
pub(crate) const EDB_FILE_NAME: &str = "exportLibrary.db";

/// A stick's vendor folder: `.PIONEER` on an HFS+ (Mac-formatted) stick, as
/// rekordbox on a Mac makes it, `PIONEER` on every other. rekordbox on Windows
/// reads only `PIONEER`. The analysis and artwork paths in the stick's
/// databases name the folder the stick has. A stick keeps the folder it has;
/// one with neither or both gets the one its filesystem calls for
/// ([`VendorDir::refresh`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum VendorDir {
    #[default]
    Plain,
    Hidden,
}

impl VendorDir {
    pub(crate) const ALL: [Self; 2] = [Self::Plain, Self::Hidden];

    /// The vendor folder of the stick at `usb_root`, as decided on connect
    /// ([`VendorDir::refresh`]), else on first use.
    pub(crate) fn of(usb_root: &Path) -> Self {
        *VENDOR_DIRS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(usb_root.to_path_buf())
            .or_insert_with(|| Self::on_stick(usb_root))
    }

    /// Decides the vendor folder of the stick at `usb_root` afresh: on
    /// connect, as another stick may be mounted at the same path, and before
    /// initializing.
    pub(crate) fn refresh(usb_root: &Path) -> Self {
        let dir = Self::on_stick(usb_root);
        VENDOR_DIRS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(usb_root.to_path_buf(), dir);
        dir
    }

    fn on_stick(usb_root: &Path) -> Self {
        Self::decide(
            usb_root.join(USB_VENDOR_ROOT_DIR).is_dir(),
            usb_root.join(USB_HIDDEN_VENDOR_ROOT_DIR).is_dir(),
            || {
                super::layout::read_drive_layout(usb_root)
                    .is_some_and(|layout| layout.fs == super::layout::FsKind::HfsPlus)
            },
        )
    }

    /// The folder the stick has when it has exactly one; else `.PIONEER` on
    /// HFS+ and `PIONEER` on any other filesystem.
    fn decide(has_plain: bool, has_hidden: bool, is_hfs_plus: impl FnOnce() -> bool) -> Self {
        match (has_plain, has_hidden) {
            (true, false) => Self::Plain,
            (false, true) => Self::Hidden,
            _ if is_hfs_plus() => Self::Hidden,
            _ => Self::Plain,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Plain => USB_VENDOR_ROOT_DIR,
            Self::Hidden => USB_HIDDEN_VENDOR_ROOT_DIR,
        }
    }

    /// The folder a path component names, case aside: players' file
    /// systems (FAT32, exFAT, HFS+) ignore case.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|dir| dir.name().eq_ignore_ascii_case(name))
    }

    /// `/PIONEER/Artwork/` or `/.PIONEER/Artwork/`, as the databases start
    /// an artwork path.
    pub(crate) fn artwork_prefix(self) -> String {
        format!("/{}/{USB_ARTWORK_DIR}/", self.name())
    }

    /// `/PIONEER/USBANLZ/` or `/.PIONEER/USBANLZ/`, as the databases start
    /// an analysis path.
    pub(crate) fn analysis_prefix(self) -> String {
        format!("/{}/{USB_ANALYSIS_DIR}/", self.name())
    }
}

/// Each stick's vendor folder, by mount path. A lookup, so code that builds a
/// vendor path per track doesn't touch the stick.
static VENDOR_DIRS: LazyLock<Mutex<HashMap<PathBuf, VendorDir>>> = LazyLock::new(Default::default);

/// Whether a database path (`/PIONEER/…`, `.PIONEER/…`) starts in either
/// vendor folder: a path on a stick, not on this computer.
pub(crate) fn names_vendor_dir(path: &str) -> bool {
    path.trim_start_matches('/')
        .split_once('/')
        .is_some_and(|(first, _)| VendorDir::from_name(first).is_some())
}

/// Whether a path (`/PIONEER/…`, `.PIONEER/…`, `/Contents/…`, `Contents/…`)
/// starts in a vendor folder or `Contents`: a path on a stick, not on this
/// computer.
pub(crate) fn names_stick_dir(path: &str) -> bool {
    names_vendor_dir(path)
        || path
            .trim_start_matches('/')
            .starts_with(&USB_CONTENTS_PREFIX[1..])
}

/// The stick's vendor folder (see [`VendorDir`]).
pub(crate) fn vendor_root_dir(usb_root: &Path) -> PathBuf {
    usb_root.join(VendorDir::of(usb_root).name())
}

pub(crate) fn vendor_db_dir(usb_root: &Path) -> PathBuf {
    vendor_root_dir(usb_root).join(USB_VENDOR_DB_DIR)
}

pub(crate) fn vendor_pdb_path(usb_root: &Path) -> PathBuf {
    vendor_db_dir(usb_root).join(PDB_FILE_NAME)
}

/// The PDB a dev tool was pointed at: `input` itself when it is a file, else
/// the PDB of the stick whose root `input` is.
pub fn pdb_file_at(input: &Path) -> PathBuf {
    if input.is_file() {
        return input.to_path_buf();
    }
    vendor_pdb_path(input)
}

pub(crate) fn desktop_master_db_rel_path() -> PathBuf {
    PathBuf::from(DESKTOP_VENDOR_DIR)
        .join(USB_VENDOR_DB_DIR)
        .join("master.db")
}

pub fn vendor_edb_path(usb_root: &Path) -> PathBuf {
    vendor_db_dir(usb_root).join(EDB_FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_dir_is_the_sticks_own_else_by_filesystem() {
        let never = || -> bool { panic!("a stick with one vendor folder keeps it") };
        assert_eq!(VendorDir::decide(true, false, never), VendorDir::Plain);
        assert_eq!(VendorDir::decide(false, true, never), VendorDir::Hidden);
        for (plain, hidden) in [(false, false), (true, true)] {
            assert_eq!(VendorDir::decide(plain, hidden, || true), VendorDir::Hidden);
            assert_eq!(VendorDir::decide(plain, hidden, || false), VendorDir::Plain);
        }
    }
}
