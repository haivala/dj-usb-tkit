//! The stick's app-version stamp: which app version last wrote to it.
//!
//! It lives in `drive.json` beside the drive's name (`usb::identity`), so it
//! travels with the stick and survives being plugged into another computer.
//! Every successful app write sets it after the write's own commit, so a
//! stick pulled mid-write can lag but never lead. A write by an older app
//! sets it back, which is what tells a later version the stick has data an
//! older app wrote.
//!
//! From 1.0.0 on the stamp moves into the stick database; until then it is a
//! field of the marker file, and the reader is [`read`].

use std::path::Path;

/// The first version that reads the stamp as current and upgrades the sticks
/// of older versions. Only the tests use it until 1.0.0 does.
#[allow(dead_code)]
const FIRST_CURRENT: [u32; 3] = [1, 0, 0];

/// The version this build stamps: `env!("CARGO_PKG_VERSION")`.
pub(crate) fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Whether `version` names a stick an app version before 1.0.0 wrote: no
/// stamp (empty), a value that doesn't parse, a version below 1.0.0, or a
/// 1.0.0 prerelease. 1.0.0's write gate is its caller; until then only the
/// tests call it.
#[allow(dead_code)]
pub(crate) fn is_before_1_0_0(version: &str) -> bool {
    match crate::service::update_check::parse_semver(version) {
        None => true,
        Some(parsed) => {
            parsed < FIRST_CURRENT
                || (parsed == FIRST_CURRENT && crate::service::update_check::is_prerelease(version))
        }
    }
}

/// The stamp `root`'s marker carries, if it has one. 1.0.0's gate reads it;
/// until then only the tests do.
#[allow(dead_code)]
pub(crate) fn read(root: &Path) -> Option<String> {
    super::identity::read_app_version(root)
}

/// Records a successful app write to the stick at `root`. Called after the
/// write's own commit, never before it: a failed write leaves the old stamp.
pub(crate) fn record_app_write(root: &Path) -> std::io::Result<()> {
    super::identity::touch_marker(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn versions_before_1_0_0_are_recognized() {
        for old in ["", "0.1.0", "0.8.1", "v0.9.9", "1.0.0-beta.1", "nightly"] {
            assert!(is_before_1_0_0(old), "{old:?}");
        }
        for current in ["1.0.0", "v1.0.0", "1.0.1", "1.2.3+build"] {
            assert!(!is_before_1_0_0(current), "{current:?}");
        }
    }

    #[test]
    fn a_write_stamps_the_current_version() {
        let dir = tempdir().unwrap();
        record_app_write(dir.path()).unwrap();
        let stamped = read(dir.path()).expect("a stamp");
        assert_eq!(stamped, current());
        // The stamp names this build, so it's pre-1.0.0 exactly when the build is.
        assert_eq!(is_before_1_0_0(&stamped), is_before_1_0_0(current()));
    }

    #[test]
    fn a_stamp_keeps_the_other_marker_fields() {
        let dir = tempdir().unwrap();
        super::super::identity::write_drive_name(dir.path(), "Club Stick").unwrap();
        record_app_write(dir.path()).unwrap();
        assert_eq!(
            super::super::identity::read_drive_name(dir.path()).as_deref(),
            Some("Club Stick")
        );
    }
}
