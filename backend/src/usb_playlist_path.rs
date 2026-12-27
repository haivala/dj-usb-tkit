//! A playlist's path in a USB database's folder tree, the shape the PDB
//! (t07 rows) and the eDB (its `playlist` table) are both read into, so
//! their playlists can be matched by path.

use std::collections::HashMap;

use crate::pdb::reader::PdbPlaylistTreeRow;

/// Between folder names, and before the playlist's name, in a written-out
/// path ("Sets / Friday / Warmup"): the USB's paths and the library's folder
/// paths are compared as these strings.
pub const PATH_SEPARATOR: &str = " / ";

/// Where a playlist sits in its database's folder tree: the names of the
/// folders above it, outermost first, then its own. Playlists in different
/// folders may share a name; their paths tell them apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistPath {
    pub folders: Vec<String>,
    pub name: String,
}

impl PlaylistPath {
    /// A playlist at the top of the tree.
    #[cfg(test)]
    pub(crate) fn top_level(name: impl Into<String>) -> Self {
        Self {
            folders: Vec::new(),
            name: name.into(),
        }
    }

    /// "Folder / Sub / Name"; just the name at the top level.
    pub fn display(&self) -> String {
        let mut parts = self.folders.clone();
        parts.push(self.name.clone());
        parts.join(PATH_SEPARATOR)
    }

    /// The key the two databases' playlists are matched by, and by which two
    /// playlists in one folder count as the same name: each folder name and
    /// the name with case, surrounding spaces and repeated spaces ignored,
    /// joined by [`PATH_SEPARATOR`]. A top-level playlist's key is its
    /// name's. Punctuation counts, as it does for rekordbox: `[CD 2]` and
    /// `CD2` are two playlists, and so are `AB / C` and `A / BC`.
    pub fn key(&self) -> String {
        playlist_path_key(&self.display())
    }
}

/// [`PlaylistPath::key`] of a path written out as [`PlaylistPath::display`]
/// writes it (a parity row's name, a USB view's display name), or of one
/// folder or playlist name: lowercased, control characters dropped,
/// whitespace runs one space, and trimmed. Each name of a path comes out as
/// it would on its own, since names are trimmed and the separator is spaced.
pub fn playlist_path_key(display: &str) -> String {
    display
        .chars()
        .filter(|c| !c.is_control())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A database's playlist tree (PDB t07 rows, or the eDB's `playlist` table
/// read into the same shape), indexed by id.
pub struct PlaylistTree<'a> {
    by_id: HashMap<u32, &'a PdbPlaylistTreeRow>,
}

impl<'a> PlaylistTree<'a> {
    pub fn new(rows: &'a [PdbPlaylistTreeRow]) -> Self {
        Self {
            by_id: rows.iter().map(|row| (row.id, row)).collect(),
        }
    }

    /// The folders from the top of the tree down to `parent_id`, outermost
    /// first. A parent the tree lacks, or a loop, ends the chain there.
    pub fn folders(&self, parent_id: u32) -> Vec<&'a PdbPlaylistTreeRow> {
        let mut chain = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut at = parent_id;
        while at != 0 && seen.insert(at) {
            let Some(row) = self.by_id.get(&at).copied().filter(|row| row.is_folder) else {
                break;
            };
            chain.push(row);
            at = row.parent_id;
        }
        chain.reverse();
        chain
    }

    /// [`Self::folders`], as owned rows.
    pub fn folder_rows(&self, parent_id: u32) -> Vec<PdbPlaylistTreeRow> {
        self.folders(parent_id).into_iter().cloned().collect()
    }

    /// `folder` with the folders it sits in, outermost first.
    pub fn folder_path(&self, folder: &PdbPlaylistTreeRow) -> Vec<PdbPlaylistTreeRow> {
        let mut path = self.folder_rows(folder.parent_id);
        path.push(folder.clone());
        path
    }

    /// `row`'s path in the tree.
    pub fn path(&self, row: &PdbPlaylistTreeRow) -> PlaylistPath {
        PlaylistPath {
            folders: self
                .folders(row.parent_id)
                .into_iter()
                .map(|folder| folder.name.clone())
                .collect(),
            name: row.name.clone(),
        }
    }
}
