//! The ids the USB view gives a stick's playlists and play histories: built
//! when the stick is read, parsed back when a request names one.

/// A playlist the PDB holds, by its PDB playlist id.
pub(crate) fn pdb_playlist_view_id(pdb_id: u32) -> String {
    format!("usb-pl-{pdb_id}")
}

/// A playlist only the eDB holds, by its path key.
pub(crate) fn edb_only_playlist_view_id(path_key: &str) -> String {
    format!("usb-pl-name-{path_key}")
}

/// A play history, by its number.
pub(crate) fn history_view_id(number: impl std::fmt::Display) -> String {
    format!("usb-h-{number}")
}

/// The PDB playlist id of [`pdb_playlist_view_id`]'s id.
pub(crate) fn pdb_playlist_id_of(view_id: &str) -> Option<u32> {
    view_id.strip_prefix("usb-pl-")?.parse().ok()
}

/// The path key of [`edb_only_playlist_view_id`]'s id.
pub(crate) fn edb_only_playlist_key_of(view_id: &str) -> Option<&str> {
    view_id.strip_prefix("usb-pl-name-")
}

/// Whether the id is a play history's ([`history_view_id`]).
pub(crate) fn is_history_view_id(view_id: &str) -> bool {
    view_id.starts_with("usb-h-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_read_back_as_built() {
        assert_eq!(pdb_playlist_id_of(&pdb_playlist_view_id(42)), Some(42));
        assert_eq!(
            pdb_playlist_id_of(&pdb_playlist_view_id(u32::MAX)),
            Some(u32::MAX)
        );
        let edb_only = edb_only_playlist_view_id("warm up");
        assert_eq!(edb_only_playlist_key_of(&edb_only), Some("warm up"));
        assert_eq!(pdb_playlist_id_of(&edb_only), None);
        assert!(is_history_view_id(&history_view_id(3)));
        assert!(!is_history_view_id(&pdb_playlist_view_id(3)));
        for bad in ["", "42", "pl-42", "usb-pl-", "usb-pl-abc"] {
            assert_eq!(pdb_playlist_id_of(bad), None, "{bad:?}");
        }
    }
}
