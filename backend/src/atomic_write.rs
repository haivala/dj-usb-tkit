//! Writing a file in one step: the bytes go to a temporary file beside it,
//! which then replaces it, so a reader never sees half a file.
//! [`copy_synced`] is for such a temporary file on a USB stick, whose bytes
//! must be on the stick before it replaces anything.

use std::path::Path;
use uuid::Uuid;

/// Writes `bytes` to `path`, creating its folder, through a temporary file
/// in the same folder renamed over it.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing parent directory")
    })?;
    std::fs::create_dir_all(parent)?;
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("tmp"),
        Uuid::now_v7()
    );
    let tmp_path = parent.join(tmp_name);
    std::fs::write(&tmp_path, bytes)?;
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Copies `from` to `to` and waits until the bytes are on the drive, so a
/// rename of `to` can't reach a stick before its content does. Slow on a busy
/// stick: for the databases, not for every file of an export.
pub fn copy_synced(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::copy(from, to)?;
    // Windows flushes only through a handle opened for writing.
    std::fs::OpenOptions::new().write(true).open(to)?.sync_all()
}
