//! Dropbox folders on this computer, for rekordbox track paths stored
//! relative to the Dropbox folder. A library shared between computers with
//! Cloud Library Sync keeps some tracks as `/Music/Track.mp3`, and each
//! computer puts its own Dropbox folder in front.

use std::path::{Path, PathBuf};

/// Where the Dropbox desktop app writes `info.json`, which names each linked
/// account's Dropbox folder: `~/.dropbox` on macOS and Linux, `%APPDATA%` or
/// `%LOCALAPPDATA%` on Windows.
fn dropbox_info_json_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".dropbox/info.json"));
    }
    for key in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(dir) = std::env::var_os(key) {
            candidates.push(PathBuf::from(dir).join("Dropbox").join("info.json"));
        }
    }
    candidates
}

/// The Dropbox folders named in `info_files` (the `path` of the `personal`
/// and `business` accounts), keeping only folders that exist, once each.
/// Missing or unreadable files name none.
fn dropbox_roots_from(info_files: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for file in info_files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let Ok(info) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        for account in ["personal", "business"] {
            let Some(path) = info[account]["path"].as_str() else {
                continue;
            };
            let root = PathBuf::from(path);
            if root.is_dir() && !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    roots
}

/// This computer's Dropbox folders, as the Dropbox app records them.
pub(crate) fn dropbox_roots() -> Vec<PathBuf> {
    dropbox_roots_from(&dropbox_info_json_candidates())
}

/// The file a `/`-rooted rekordbox path names under one of `roots`, when the
/// path isn't a file as stored: the first root holding it. `None` when the
/// path is a file already, has a drive letter, or no root holds it.
pub(crate) fn resolve_in_dropbox(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    if roots.is_empty() {
        return None;
    }
    let raw = path.to_str()?;
    if !raw.starts_with(['/', '\\']) || path.is_file() {
        return None;
    }
    let parts: Vec<&str> = raw.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    roots
        .iter()
        .map(|root| parts.iter().fold(root.clone(), |dir, part| dir.join(part)))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_info(dir: &Path, json: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let file = dir.join("info.json");
        fs::write(&file, json).unwrap();
        file
    }

    #[test]
    fn dropbox_roots_read_personal_and_business_folders_that_exist() {
        let tmp = tempfile::tempdir().unwrap();
        let personal = tmp.path().join("Dropbox");
        let business = tmp.path().join("Dropbox (Team)");
        fs::create_dir_all(&personal).unwrap();
        fs::create_dir_all(&business).unwrap();
        let json = serde_json::json!({
            "personal": {"path": personal, "host": 1, "is_team": false, "subscription_type": "Basic"},
            "business": {"path": business, "host": 2, "is_team": true, "subscription_type": "Business"},
        });
        let info = write_info(&tmp.path().join(".dropbox"), &json.to_string());
        // A second file naming the same folder, a missing file and a broken one add nothing.
        let again = write_info(
            &tmp.path().join("again"),
            &serde_json::json!({"personal": {"path": personal}}).to_string(),
        );
        let broken = write_info(&tmp.path().join("broken"), "{not json");
        let gone = write_info(
            &tmp.path().join("gone"),
            &serde_json::json!({"personal": {"path": tmp.path().join("nowhere")}}).to_string(),
        );
        let missing = tmp.path().join("missing/info.json");

        let roots = dropbox_roots_from(&[info, again, broken, gone, missing]);
        assert_eq!(roots, vec![personal, business]);
    }

    #[test]
    fn resolve_in_dropbox_finds_a_root_relative_path_under_the_root_holding_it() {
        let tmp = tempfile::tempdir().unwrap();
        let personal = tmp.path().join("Dropbox");
        let business = tmp.path().join("Dropbox (Team)");
        let track = business.join("Music Collection/Crate/Track.mp3");
        fs::create_dir_all(track.parent().unwrap()).unwrap();
        fs::create_dir_all(&personal).unwrap();
        fs::write(&track, b"audio").unwrap();
        let roots = vec![personal, business];

        let stored = Path::new("/Music Collection/Crate/Track.mp3");
        assert_eq!(resolve_in_dropbox(stored, &roots), Some(track.clone()));
        assert_eq!(
            resolve_in_dropbox(Path::new("\\Music Collection\\Crate\\Track.mp3"), &roots),
            Some(track.clone())
        );
        // A path that is a file as stored, one no root holds, a drive path
        // and no Dropbox at all stay as they are.
        assert_eq!(resolve_in_dropbox(&track, &roots), None);
        assert_eq!(
            resolve_in_dropbox(Path::new("/Music Collection/Other.mp3"), &roots),
            None
        );
        assert_eq!(
            resolve_in_dropbox(Path::new("C:/Music Collection/Crate/Track.mp3"), &roots),
            None
        );
        assert_eq!(resolve_in_dropbox(stored, &[]), None);
    }
}
