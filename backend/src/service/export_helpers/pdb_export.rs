//! Writing the export PDB: full rewrites, previews, playlist rewrites and the
//! byte-level checks that guard them.

use super::*;
use crate::service::usb::staging::UsbWriteSession;

/// Read PDB t16 row bytes from an existing PDB on disk, in their on-disk
/// order. Returns `None` when the input bytes are not a valid PDB image or
/// contain no t16 rows; callers should then fall back to the default seed.
pub(super) fn preserve_existing_t16_rows(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    load_pdb_t16_rows_from_bytes(bytes)
}

/// Verify that `table_type`'s chain underwent, at most, a pure tail append
/// between `before` and `after`: new pages chained after the existing last
/// page, with every pre-existing page remaining at its same position in the
/// chain. Content on existing pages may legitimately change (e.g. sibling
/// sort_order patches, or a table nothing in this codebase writes to but
/// that reference exporters/hardware populate independently, such as legacy
/// history fallback tables) — only reordering, relocation, or a broken chain
/// is rejected. Pushes a description onto `issues` when the check fails;
/// does nothing when either side is missing a table pointer.
pub(super) fn validate_table_pure_append_or_unchanged(
    before: &[u8],
    after: &[u8],
    table_type: u32,
    page_size: usize,
    issues: &mut Vec<String>,
) {
    let (
        Some((_ec_before, before_first, before_last)),
        Some((_ec_after, _first_after, after_last)),
    ) = (
        table_ptr_fields(before, table_type),
        table_ptr_fields(after, table_type),
    )
    else {
        return;
    };

    if before_last == after_last {
        // Tail didn't move: its next_page must not have changed either, so
        // nothing was silently appended past a stale tail pointer.
        if let Some(last_off) = page_offset(before_last, page_size) {
            let before_next = before
                .get(last_off + 0x0c..last_off + 0x10)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_le_bytes);
            let after_next = after
                .get(last_off + 0x0c..last_off + 0x10)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_le_bytes);
            if before_next != after_next {
                issues.push(format!(
                    "t{table_type:02} tail next_page changed {:?}->{:?}",
                    before_next, after_next
                ));
            }
        }
    } else {
        // Tail moved: only acceptable as a pure append. The old chain's
        // page-index sequence must be an exact, unmoved prefix of the new
        // chain — content on those pages may legitimately change, but their
        // identity and order in the chain may not.
        let is_pure_append = match (
            collect_chain_pages(before, page_size, before_first, before_last),
            collect_chain_pages(after, page_size, before_first, after_last),
        ) {
            (Some(old_chain), Some(new_chain)) => {
                new_chain.len() > old_chain.len() && new_chain[..old_chain.len()] == old_chain[..]
            }
            _ => false,
        };
        if !is_pure_append {
            issues.push(format!(
                "t{table_type:02} last_page changed {before_last}->{after_last} (not a pure tail append)"
            ));
        }
    }
}

pub(super) fn validate_topology_locked_export_bytes(
    before: &[u8],
    after: &[u8],
) -> BackendResult<()> {
    const PAGE_SIZE: usize = 4096;
    const CRITICAL_FIRST_PAGE_TABLES: &[u32] = &[0, 7, 8, 11, 12, 16, 17, 18, 19];
    const MENU_TABLES: &[u32] = &[16, 17, 18];
    // Tables nothing in this codebase writes rows into. Reference exporters
    // and/or hardware are known to populate some of these independently
    // (e.g. legacy history fallback tables) as they're used over time, so a
    // tail-append is tolerated the same way t07 growth is — but their chain
    // must never be reordered or relocated, which previously went completely
    // unchecked (only first_page was verified).
    const UNWRITTEN_APPEND_ONLY_TABLES: &[u32] = &[9, 10, 11, 12, 14, 15];

    if before.len() < PAGE_SIZE
        || after.len() < PAGE_SIZE
        || !before.len().is_multiple_of(PAGE_SIZE)
        || !after.len().is_multiple_of(PAGE_SIZE)
    {
        return Err(BackendError::Internal(
            "PDB export blocked: non page-aligned PDB candidate".into(),
        ));
    }

    let mut issues = Vec::<String>::new();
    for &table_type in CRITICAL_FIRST_PAGE_TABLES {
        if let (
            Some((_before_ec, before_first, _before_last)),
            Some((_after_ec, after_first, _after_last)),
        ) = (
            table_ptr_fields(before, table_type),
            table_ptr_fields(after, table_type),
        ) && before_first != after_first
        {
            issues.push(format!(
                "t{table_type:02} first_page changed {before_first}->{after_first}"
            ));
        }
    }

    // t07 (playlist_tree) growth: this is how reference exporters themselves
    // grow playlist_tree once the existing tail page runs out of room, and
    // multi-page t07 chains are known to work on hardware. Blanket-rejecting
    // any last_page move made it impossible to add a new playlist to a USB
    // once t07 outgrew its initial page.
    validate_table_pure_append_or_unchanged(before, after, 7, PAGE_SIZE, &mut issues);

    for &table_type in UNWRITTEN_APPEND_ONLY_TABLES {
        validate_table_pure_append_or_unchanged(before, after, table_type, PAGE_SIZE, &mut issues);
    }

    for &table_type in MENU_TABLES {
        let Some(before_ptr) = table_ptr_fields(before, table_type) else {
            continue;
        };
        let Some(after_ptr) = table_ptr_fields(after, table_type) else {
            issues.push(format!("t{table_type:02} menu table disappeared"));
            continue;
        };
        if before_ptr != after_ptr {
            issues.push(format!(
                "t{table_type:02} menu pointer changed {:?}->{:?}",
                before_ptr, after_ptr
            ));
            continue;
        }
        let (_ec, first, last) = before_ptr;
        let Some(chain) = collect_chain_pages(before, PAGE_SIZE, first, last) else {
            issues.push(format!("t{table_type:02} before menu chain is invalid"));
            continue;
        };
        for page_idx in chain {
            let Some(off) = page_offset(page_idx, PAGE_SIZE) else {
                issues.push(format!(
                    "t{table_type:02} page {page_idx} has invalid offset"
                ));
                continue;
            };
            let Some(before_page) = before.get(off..off + PAGE_SIZE) else {
                issues.push(format!("t{table_type:02} page {page_idx} missing before"));
                continue;
            };
            let Some(after_page) = after.get(off..off + PAGE_SIZE) else {
                issues.push(format!("t{table_type:02} page {page_idx} missing after"));
                continue;
            };
            if before_page != after_page {
                issues.push(format!("t{table_type:02} menu page {page_idx} changed"));
            }
        }
    }

    match crate::pdb_reader::parse_pdb_bytes(after) {
        Ok(parsed) => {
            let mut seen = HashSet::<u32>::new();
            for row in parsed.playlist_tree.iter().filter(|row| !row.is_folder) {
                if !seen.insert(row.id) {
                    issues.push(format!("duplicate active playlist_tree id {}", row.id));
                }
            }
        }
        Err(err) => issues.push(format!(
            "candidate PDB no longer parses: {err}",
            err = err.english()
        )),
    }

    if issues.is_empty() {
        Ok(())
    } else {
        Err(BackendError::Internal(format!(
            "PDB export blocked: topology-locked additive guard failed ({})",
            issues.join(" | ")
        )))
    }
}

/// The t19 property for this USB (see [`crate::pdb_writer::T19Property`]):
/// the eDB's `deviceName`, `backGroundColorType` and `createdDate`, with the
/// app's [`crate::pdb_writer::T19_DB_VERSION`] rather than the eDB's
/// `dbVersion`. `None` when the USB has no readable eDB.
pub(crate) fn edb_t19_property(usb_root: &Path) -> Option<crate::pdb_writer::T19Property> {
    let conn = crate::service::usb::staging::UsbDatabases::present(usb_root)
        .ok()
        .flatten()?
        .open_edb_writable()?;
    t19_property_from_conn(&conn)
}

/// [`edb_t19_property`] read through an open connection, so a writer can
/// read the property its own uncommitted transaction has written.
pub(crate) fn t19_property_from_conn(
    conn: &rusqlite::Connection,
) -> Option<crate::pdb_writer::T19Property> {
    conn.query_row(
        "SELECT COALESCE(deviceName, ''), createdDate, \
         COALESCE(backGroundColorType, 0) FROM property LIMIT 1",
        [],
        |row| {
            let name: String = row.get(0)?;
            Ok(crate::pdb_writer::T19Property {
                created_date: row.get(1)?,
                db_version: crate::pdb_writer::T19_DB_VERSION.to_string(),
                device_name: (!name.is_empty()).then_some(name),
                background_color: u8::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
            })
        },
    )
    .ok()
}

/// Write PDB export data.
///
/// Existing PDBs are written through the topology-locked additive path only.
/// A full rebuild is allowed only when there is no PDB on disk yet; falling
/// back to a rebuilt blob for a populated USB is a known player database corruption class.
pub fn write_pdb(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
    mirror_playlist_entries: bool,
    edb_playlist_id: Option<u32>,
    edb_sort_order: Option<u32>,
) -> BackendResult<WriteExportPdbResult> {
    let mut session = UsbWriteSession::without_service(usb_root);
    let result = write_pdb_in(
        &mut session,
        playlist,
        manifest,
        mirror_playlist_entries,
        edb_playlist_id,
        edb_sort_order,
    )?;
    session.commit()?;
    Ok(result)
}

/// [`write_pdb`] in `session`, written back to the USB at once.
pub fn write_pdb_in(
    session: &mut UsbWriteSession<'_>,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
    mirror_playlist_entries: bool,
    edb_playlist_id: Option<u32>,
    edb_sort_order: Option<u32>,
) -> BackendResult<WriteExportPdbResult> {
    let usb_root = session.usb_root().to_path_buf();
    write_pdb_fresh_with_overrides(
        &usb_root,
        playlist,
        manifest,
        mirror_playlist_entries,
        edb_playlist_id,
        edb_sort_order,
        Some(session),
    )
}

pub fn preview_pdb(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
    mirror_playlist_entries: bool,
    edb_playlist_id: Option<u32>,
    edb_sort_order: Option<u32>,
) -> BackendResult<WriteExportPdbResult> {
    write_pdb_fresh_with_overrides(
        usb_root,
        playlist,
        manifest,
        mirror_playlist_entries,
        edb_playlist_id,
        edb_sort_order,
        None,
    )
}

pub(super) fn normalize_pdb_key_name(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

pub(super) fn move_playlist_tree_row_to_front(
    rows: &mut [crate::pdb_writer::PdbPlaylistTreeRow],
    target_id: u32,
) {
    let Some(target_idx) = rows.iter().position(|row| row.id == target_id) else {
        return;
    };
    let parent_id = rows[target_idx].parent_id;
    let mut siblings: Vec<(usize, u32, u32)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.parent_id == parent_id)
        .map(|(idx, row)| (idx, row.sort_order, row.id))
        .collect();
    siblings.sort_by_key(|(_, sort_order, id)| (*sort_order, *id));

    let mut ordered = Vec::<usize>::with_capacity(siblings.len());
    ordered.push(target_idx);
    ordered.extend(
        siblings
            .into_iter()
            .map(|(idx, _, _)| idx)
            .filter(|idx| *idx != target_idx),
    );
    for (sort_order, idx) in ordered.into_iter().enumerate() {
        rows[idx].sort_order = sort_order as u32;
    }
}

pub(super) fn parse_key_pitch_mode(value: &str) -> Option<(u8, bool)> {
    let mut s = value.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let is_minor = if s.ends_with("minor") {
        s.truncate(s.len().saturating_sub(5));
        true
    } else if s.ends_with("min") {
        s.truncate(s.len().saturating_sub(3));
        true
    } else if s.ends_with('m') {
        s.truncate(s.len().saturating_sub(1));
        true
    } else if s.ends_with("major") {
        s.truncate(s.len().saturating_sub(5));
        false
    } else if s.ends_with("maj") {
        s.truncate(s.len().saturating_sub(3));
        false
    } else {
        false
    };
    let root = s.trim();
    let pitch = match root {
        "c" => 0,
        "c#" | "db" => 1,
        "d" => 2,
        "d#" | "eb" => 3,
        "e" => 4,
        "f" => 5,
        "f#" | "gb" => 6,
        "g" => 7,
        "g#" | "ab" => 8,
        "a" => 9,
        "a#" | "bb" => 10,
        "b" => 11,
        _ => return None,
    };
    Some((pitch, is_minor))
}

pub(super) fn key_lookup_variants(value: &str) -> Vec<String> {
    let exact = normalize_pdb_key_name(value);
    if let Some((pitch, minor)) = parse_key_pitch_mode(value) {
        let (sharp, flat) = match pitch {
            0 => ("c", "c"),
            1 => ("c#", "db"),
            2 => ("d", "d"),
            3 => ("d#", "eb"),
            4 => ("e", "e"),
            5 => ("f", "f"),
            6 => ("f#", "gb"),
            7 => ("g", "g"),
            8 => ("g#", "ab"),
            9 => ("a", "a"),
            10 => ("a#", "bb"),
            11 => ("b", "b"),
            _ => ("", ""),
        };
        let suffix = if minor { "m" } else { "" };
        let mut out = vec![exact];
        out.push(format!("{sharp}{suffix}"));
        out.push(format!("{flat}{suffix}"));
        out.sort();
        out.dedup();
        out
    } else {
        vec![exact]
    }
}

/// Whether two key names denote the same key, by the same rule export uses
/// to reuse a PDB key row (case-insensitive, sharp/flat spellings equal).
pub(crate) fn key_names_match(a: &str, b: &str) -> bool {
    let b_variants = key_lookup_variants(b);
    key_lookup_variants(a)
        .iter()
        .any(|v| !v.is_empty() && b_variants.contains(v))
}

/// A map's entries in id order, so the lowest id wins a name collision.
fn sorted_by_id(map: &HashMap<u32, String>) -> Vec<(&u32, &String)> {
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_key(|(id, _)| **id);
    entries
}

/// `current` when its dictionary row already names the wanted value: an
/// existing track keeps its row, rather than moving to another row that
/// differs only in case or punctuation.
fn still_named(
    current: u32,
    names: &HashMap<u32, String>,
    same: impl Fn(&str) -> bool,
) -> Option<u32> {
    (current != 0)
        .then(|| names.get(&current))
        .flatten()
        .filter(|name| same(name))
        .map(|_| current)
}

pub(super) fn resolve_key_id_by_name(
    key_id_by_name: &HashMap<String, u32>,
    key_name: &str,
) -> Option<u32> {
    key_lookup_variants(key_name)
        .into_iter()
        .find_map(|k| key_id_by_name.get(&k).copied())
}

pub(super) fn write_pdb_fresh_with_overrides(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
    mirror_playlist_entries: bool,
    override_playlist_id: Option<u32>,
    override_sort_order: Option<u32>,
    session: Option<&mut UsbWriteSession<'_>>,
) -> BackendResult<WriteExportPdbResult> {
    write_pdb_playlists(
        usb_root,
        &[PdbPlaylistWrite {
            playlist,
            manifest,
            mirror_playlist_entries,
            row_id: None,
            playlist_id: override_playlist_id,
            sort_order: override_sort_order,
            placement: PlaylistPlacement::MoveToFront,
            folders: None,
            tracks_only: false,
        }],
        session,
    )
}

/// Writes every one of `writes` into the session's staged PDB, in their
/// order, written back to the USB at once.
pub(crate) fn write_pdb_playlists_in(
    session: &mut UsbWriteSession<'_>,
    writes: &[PdbPlaylistWrite<'_>],
) -> BackendResult<WriteExportPdbResult> {
    let usb_root = session.usb_root().to_path_buf();
    write_pdb_playlists(&usb_root, writes, Some(session))
}

fn write_pdb_playlists(
    usb_root: &Path,
    writes: &[PdbPlaylistWrite<'_>],
    session: Option<&mut UsbWriteSession<'_>>,
) -> BackendResult<WriteExportPdbResult> {
    if std::env::var("PDB_WRITE_MODE")
        .ok()
        .map(|v| v.eq_ignore_ascii_case("skip"))
        .unwrap_or(false)
    {
        return Ok(WriteExportPdbResult {
            inserted_tracks: 0,
            inserted_playlists: 0,
            topology_issues: Vec::new(),
            writer_warnings: Vec::new(),
        });
    }
    let build = build_pdb_for_playlists(
        usb_root,
        writes,
        // The eDB export runs first, so this is the property it just wrote.
        edb_t19_property(usb_root),
        false,
        &[],
    )?;
    if let Some(session) = session {
        session.write_pdb(&build.bytes)?;
    }
    Ok(WriteExportPdbResult {
        inserted_tracks: build.inserted_tracks,
        inserted_playlists: build.inserted_playlists,
        topology_issues: Vec::new(),
        writer_warnings: Vec::new(),
    })
}

/// One playlist for [`build_pdb_for_playlists`].
pub(crate) struct PdbPlaylistWrite<'a> {
    pub playlist: &'a ExportPlaylistData,
    pub manifest: &'a ExportManifest,
    /// The playlist's entries become exactly the manifest's tracks, in its
    /// order; otherwise new tracks are appended to the entries it has.
    pub mirror_playlist_entries: bool,
    /// The existing PDB playlist row to write into (the repair knows it).
    /// Without one the row is matched by name.
    pub row_id: Option<u32>,
    /// The id a new playlist row gets, when free.
    pub playlist_id: Option<u32>,
    /// Sort order for a new playlist row.
    pub sort_order: Option<u32>,
    /// Where the playlist goes in the playlist list: first, as an export
    /// does by default; the repair keeps every playlist's order.
    pub placement: PlaylistPlacement,
    /// The folders the playlist sits in, outermost first, as the repair
    /// takes them from the eDB's tree: a row found by name is looked for
    /// only there, and a new row goes there (folders created where missing).
    /// `None` (an export): found by name anywhere, new rows at the top.
    pub folders: Option<&'a [crate::pdb_reader::PdbPlaylistTreeRow]>,
    /// The manifest's tracks are written as track rows only, in no
    /// playlist: the played tracks of a history session the PDB lacks.
    pub tracks_only: bool,
}

/// The PDB folder at `folders` (outermost first, from the eDB's tree) in
/// `tree`, created where missing: each is found by name under its parent,
/// else added with its own id when that is free (`next_id` otherwise) and
/// its own sort order. Each folder is moved first in its parent when
/// `placement` moves a playlist there (new, or found), as the eDB side does.
/// Returns the innermost folder's id, or 0 (the top level) for none.
fn ensure_pdb_folder_path(
    tree: &mut Vec<crate::pdb_writer::PdbPlaylistTreeRow>,
    folders: &[crate::pdb_reader::PdbPlaylistTreeRow],
    next_id: &mut u32,
    placement: PlaylistPlacement,
) -> u32 {
    let mut parent = 0u32;
    for folder in folders {
        let key = canonicalize_playlist_name(&folder.name);
        if let Some(existing) = tree
            .iter()
            .filter(|row| {
                row.is_folder
                    && row.parent_id == parent
                    && canonicalize_playlist_name(&row.name) == key
            })
            .min_by_key(|row| (row.sort_order, row.id))
        {
            let id = existing.id;
            if placement.moves_to_front(true) {
                move_playlist_tree_row_to_front(tree, id);
            }
            parent = id;
            continue;
        }
        let id = if folder.id == 0 || tree.iter().any(|row| row.id == folder.id) {
            *next_id
        } else {
            folder.id
        };
        tree.push(crate::pdb_writer::PdbPlaylistTreeRow {
            id,
            parent_id: parent,
            sort_order: folder.sort_order,
            is_folder: true,
            name: folder.name.clone(),
        });
        *next_id = (*next_id).max(id + 1);
        if placement.moves_to_front(false) {
            move_playlist_tree_row_to_front(tree, id);
        }
        parent = id;
    }
    parent
}

/// A PDB [`build_pdb_for_playlists`] built in memory, not yet written.
pub(crate) struct PdbBuild {
    /// The staged PDB it was built from.
    pub before: Vec<u8>,
    pub bytes: Vec<u8>,
    pub inserted_tracks: usize,
    pub changed_tracks: usize,
    pub inserted_playlists: usize,
    pub duplicate_entries_removed: usize,
}

/// One PDB dictionary table (artists, albums, keys, genres, labels or
/// artwork) as a build fills it: its rows, each name's id under a lookup
/// key, and the next free id. `seeded` holds the existing PDB's names by id.
struct Dictionary<R> {
    rows: Vec<R>,
    id_by_key: HashMap<String, u32>,
    seeded: HashMap<u32, String>,
    next_id: u32,
}

impl<R> Dictionary<R> {
    /// The existing PDB's rows, in id order, so the lowest id wins a lookup
    /// key two names share.
    fn seeded(
        names: &HashMap<u32, String>,
        key_of: impl Fn(&str) -> String,
        make_row: impl Fn(u32, String) -> R,
    ) -> Self {
        let mut dictionary = Self {
            rows: Vec::with_capacity(names.len()),
            id_by_key: HashMap::new(),
            seeded: names.clone(),
            next_id: 1,
        };
        for (&id, name) in sorted_by_id(names) {
            dictionary.id_by_key.entry(key_of(name)).or_insert(id);
            dictionary.rows.push(make_row(id, name.clone()));
            dictionary.next_id = dictionary.next_id.max(id + 1);
        }
        dictionary
    }

    /// Keeps new ids above one a track row already points at.
    fn reserve(&mut self, id: u32) {
        self.next_id = self.next_id.max(id.saturating_add(1));
    }

    /// `current`, when the existing PDB's row by that id passes `same`.
    fn kept(&self, current: u32, same: impl Fn(&str) -> bool) -> Option<u32> {
        still_named(current, &self.seeded, same)
    }

    /// A new row under `key`, with the next free id.
    fn add(&mut self, key: String, make_row: impl FnOnce(u32) -> R) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.id_by_key.insert(key, id);
        self.rows.push(make_row(id));
        id
    }

    /// The id for `name`, matched by `dictionary_name_key`: `current` when
    /// its existing row already names it, else the id under its key, else a
    /// new row made by `make_row`.
    fn name_id(
        &mut self,
        current: u32,
        name: &str,
        make_row: impl FnOnce(u32, String) -> R,
    ) -> u32 {
        let key = dictionary_name_key(name);
        self.kept(current, |n| dictionary_name_key(n) == key)
            .unwrap_or_else(|| self.id_for(key, |id| make_row(id, name.to_string())))
    }

    /// The id under `key`, a new row made by `make_row` when there is none.
    fn id_for(&mut self, key: String, make_row: impl FnOnce(u32) -> R) -> u32 {
        match self.id_by_key.get(&key) {
            Some(&id) => id,
            None => self.add(key, make_row),
        }
    }
}

/// What the eDB's `content` row for a path says, for a manifest track that
/// lacks it: names, and the identity fields the PDB row takes from the eDB.
#[derive(Default)]
struct EdbContentFacts {
    key: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    artwork: Option<String>,
    content_link: Option<u32>,
    master_content_id: Option<u32>,
    master_db_id: Option<u32>,
    bit_depth: Option<u16>,
}

/// [`EdbContentFacts`] by `canonicalize_track_path_identity` of each
/// `content` row's path. Empty without a readable eDB. A later row for the
/// same path takes over its names only where it has one, its identity always.
fn read_edb_content_facts(
    databases: Option<&crate::service::usb::staging::UsbDatabases>,
) -> HashMap<String, EdbContentFacts> {
    let mut facts = HashMap::<String, EdbContentFacts>::new();
    let Some(conn) = databases.and_then(|dbs| dbs.open_edb_writable()) else {
        return facts;
    };
    if !table_exists(&conn, "content") {
        return facts;
    }
    let has_key_table = table_exists(&conn, "key");
    let has_artist_table = table_exists(&conn, "artist");
    let has_album_table = table_exists(&conn, "album");
    let has_image_table = table_exists(&conn, "image");
    let content_has_column = |column: &str| {
        conn.query_row(
            "SELECT COUNT(1) FROM pragma_table_info('content') WHERE name = ?1",
            [column],
            |row| row.get::<_, i64>(0),
        )
        .ok()
        .unwrap_or(0)
            > 0
    };
    let image_fk_col = if has_image_table && content_has_column("imageFilePath_id") {
        Some("c.imageFilePath_id")
    } else if has_image_table && content_has_column("image_id") {
        Some("c.image_id")
    } else {
        None
    };

    let (key_select, key_join) = if has_key_table {
        ("k.name", "LEFT JOIN \"key\" k ON k.key_id = c.key_id")
    } else {
        ("NULL", "")
    };
    let (artist_select, artist_join) = if has_artist_table {
        (
            "ar.name",
            "LEFT JOIN artist ar ON ar.artist_id = c.artist_id_artist",
        )
    } else {
        ("NULL", "")
    };
    let (album_select, album_join) = if has_album_table {
        ("al.name", "LEFT JOIN album al ON al.album_id = c.album_id")
    } else {
        ("NULL", "")
    };
    let (image_select, image_join) = match image_fk_col {
        Some(fk_col) => (
            "img.path",
            format!("LEFT JOIN image img ON img.image_id = {fk_col}"),
        ),
        None => ("NULL", String::new()),
    };
    let sql = format!(
        r#"
            SELECT
              c.path,
              {key_select},
              {artist_select},
              {album_select},
              {image_select},
              CAST(c.contentLink AS INTEGER),
              CAST(c.masterContentId AS INTEGER),
              CAST(c.masterDbId AS INTEGER),
              CAST(c.bitDepth AS INTEGER)
            FROM content c
            {key_join}
            {artist_join}
            {album_join}
            {image_join}
            WHERE c.path IS NOT NULL AND TRIM(c.path) != ''
            "#,
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return facts;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<i64>>(5)?,
            row.get::<_, Option<i64>>(6)?,
            row.get::<_, Option<i64>>(7)?,
            row.get::<_, Option<i64>>(8)?,
        ))
    }) else {
        return facts;
    };
    let name = |value: Option<String>| value.filter(|name| !name.trim().is_empty());
    for (
        path,
        key,
        artist,
        album,
        image,
        content_link,
        master_content_id,
        master_db_id,
        bit_depth,
    ) in rows.flatten()
    {
        let path_key = canonicalize_track_path_identity(&path);
        if path_key.is_empty() {
            continue;
        }
        let entry = facts.entry(path_key).or_default();
        if let Some(key) = name(key) {
            entry.key = Some(key);
        }
        if let Some(artist) = name(artist) {
            entry.artist = Some(artist);
        }
        if let Some(album) = name(album) {
            entry.album = Some(album);
        }
        if let Some(image) = image {
            let normalized = repair_utf8_mojibake(image.trim()).replace('\\', "/");
            if !normalized.is_empty() {
                entry.artwork = Some(normalized);
            }
        }
        entry.content_link = content_link.and_then(|v| u32::try_from(v).ok());
        entry.master_content_id = master_content_id.and_then(|v| u32::try_from(v).ok());
        entry.master_db_id = master_db_id.and_then(|v| u32::try_from(v).ok());
        entry.bit_depth = bit_depth.and_then(|v| u16::try_from(v).ok());
    }
    facts
}

/// The PDB's dictionary tables as a build fills them.
struct Dictionaries {
    artists: Dictionary<crate::pdb_writer::PdbArtistRow>,
    albums: Dictionary<crate::pdb_writer::PdbAlbumRow>,
    keys: Dictionary<crate::pdb_writer::PdbKeyRow>,
    genres: Dictionary<crate::pdb_writer::PdbDictRow>,
    labels: Dictionary<crate::pdb_writer::PdbDictRow>,
    artwork: Dictionary<crate::pdb_writer::PdbArtworkRow>,
}

/// The PDB rows a [`build_pdb_for_playlists`] builds: the existing PDB's,
/// plus what the writes add or change.
struct PdbRows {
    dictionaries: Dictionaries,
    tracks: Vec<PdbTrackRowData>,
    track_id_by_path: HashMap<String, u32>,
    track_index_by_id: HashMap<u32, usize>,
    next_track_id: u32,
    playlist_tree: Vec<crate::pdb_writer::PdbPlaylistTreeRow>,
    playlist_entries: Vec<crate::pdb_writer::PdbPlaylistEntryRow>,
    next_playlist_id: u32,
    next_sort_order: u32,
}

/// Where a write's tracks go in the playlist tree.
struct PlaylistTarget {
    /// The playlist row; 0 for a write of track rows only.
    id: u32,
    /// Whether the row was already in the PDB.
    existed: bool,
    /// The tracks it already lists, skipped when entries are appended.
    track_ids: HashSet<u32>,
    next_entry_index: u32,
}

impl PdbRows {
    /// The existing PDB's rows as they are: legacy playlist rows (duplicate
    /// names or ids, as some real exports carry) are not normalized.
    fn seeded(existing: Option<&crate::pdb_reader::ParsedPdb>) -> Self {
        use crate::pdb_writer::{
            PdbAlbumRow, PdbArtistRow, PdbArtworkRow, PdbDictRow, PdbKeyRow, PdbPlaylistEntryRow,
        };
        let no_names = HashMap::new();
        let names = |pick: fn(&crate::pdb_reader::ParsedPdb) -> &HashMap<u32, String>| {
            existing.map(pick).unwrap_or(&no_names)
        };
        let dictionaries = Dictionaries {
            artists: Dictionary::seeded(names(|p| &p.artists), dictionary_name_key, |id, name| {
                PdbArtistRow { id, name }
            }),
            // The parser doesn't keep an album's artist id.
            albums: Dictionary::seeded(names(|p| &p.albums), dictionary_name_key, |id, name| {
                PdbAlbumRow {
                    id,
                    name,
                    artist_id: 0,
                }
            }),
            keys: Dictionary::seeded(names(|p| &p.keys), normalize_pdb_key_name, |id, name| {
                PdbKeyRow { id, name }
            }),
            genres: Dictionary::seeded(names(|p| &p.genres), dictionary_name_key, |id, name| {
                PdbDictRow { id, name }
            }),
            labels: Dictionary::seeded(names(|p| &p.labels), dictionary_name_key, |id, name| {
                PdbDictRow { id, name }
            }),
            artwork: Dictionary::seeded(
                names(|p| &p.artworks),
                canonicalize_artwork_path_lookup,
                |id, path| PdbArtworkRow { id, path },
            ),
        };
        let mut rows = Self {
            dictionaries,
            tracks: Vec::new(),
            track_id_by_path: HashMap::new(),
            track_index_by_id: HashMap::new(),
            next_track_id: 1,
            playlist_tree: Vec::new(),
            playlist_entries: Vec::new(),
            next_playlist_id: 1,
            next_sort_order: 1,
        };
        let Some(parsed) = existing else {
            return rows;
        };
        // A repeated track id takes its last row's flags.
        let header_flags_by_track_id = parsed
            .tracks
            .iter()
            .map(|track| (track.id, track.header_flags))
            .collect::<HashMap<u32, u32>>();
        for track in &parsed.tracks {
            let path_key = canonicalize_track_path_identity(&track.track_file_path);
            if !path_key.is_empty() {
                rows.track_id_by_path.insert(path_key, track.id);
            }
            rows.track_index_by_id.insert(track.id, rows.tracks.len());
            rows.tracks.push(existing_track_row(
                track,
                header_flags_by_track_id.get(&track.id).copied(),
            ));
            let dictionaries = &mut rows.dictionaries;
            dictionaries.artists.reserve(track.artist_id);
            dictionaries.albums.reserve(track.album_id);
            dictionaries.keys.reserve(track.key_id);
            dictionaries.genres.reserve(track.genre_id);
            dictionaries.artwork.reserve(track.artwork_id);
            rows.next_track_id = rows.next_track_id.max(track.id + 1);
        }
        for row in &parsed.playlist_tree {
            rows.playlist_tree.push(row.clone());
            rows.next_playlist_id = rows.next_playlist_id.max(row.id + 1);
            rows.next_sort_order = rows.next_sort_order.max(row.sort_order + 1);
        }
        rows.playlist_entries = parsed
            .playlist_entries
            .iter()
            .map(|entry| PdbPlaylistEntryRow {
                entry_index: entry.entry_index,
                track_id: entry.track_id,
                playlist_id: entry.playlist_id,
            })
            .collect();
        rows
    }

    /// The playlist row `write` goes into: the one asked for by id, else the
    /// same-named one (in its folder, for the repair) with the lowest sort
    /// order, else a new one. Mirrored entries are dropped here, to be
    /// rebuilt from the manifest.
    fn playlist_target(&mut self, write: &PdbPlaylistWrite<'_>) -> PlaylistTarget {
        if write.tracks_only {
            // A history session's tracks: track rows only, no playlist row
            // or entries (the history tables hold the session).
            return PlaylistTarget {
                id: 0,
                existed: false,
                track_ids: HashSet::new(),
                next_entry_index: 1,
            };
        }
        // The folder the playlist goes in: the eDB's tree for the repair, the
        // library's folder path for an export. None (a top-level library
        // playlist): matched by name in any folder, a new one at the top.
        let parent_id = write.folders.map(|folders| {
            ensure_pdb_folder_path(
                &mut self.playlist_tree,
                folders,
                &mut self.next_playlist_id,
                write.placement,
            )
        });
        let by_id = write.row_id.filter(|id| {
            self.playlist_tree
                .iter()
                .any(|row| row.id == *id && !row.is_folder)
        });
        let same_name_ids: HashSet<u32> = match by_id {
            Some(id) => HashSet::from([id]),
            None => self
                .playlist_tree
                .iter()
                .filter(|row| {
                    !row.is_folder
                        && row.name == write.playlist.name
                        && parent_id.is_none_or(|parent| row.parent_id == parent)
                })
                .map(|row| row.id)
                .collect(),
        };
        let existing_id = by_id.or_else(|| {
            self.playlist_tree
                .iter()
                .filter(|row| same_name_ids.contains(&row.id))
                .min_by_key(|row| row.sort_order)
                .map(|row| row.id)
        });
        let mut next_entry_index = 1u32;
        if write.mirror_playlist_entries {
            self.playlist_entries
                .retain(|e| !same_name_ids.contains(&e.playlist_id));
        } else if let Some(id) = existing_id {
            // Appended after the entries the playlist has.
            next_entry_index = self
                .playlist_entries
                .iter()
                .filter(|e| e.playlist_id == id)
                .map(|e| e.entry_index + 1)
                .max()
                .unwrap_or(1);
        }

        // An existing row keeps its identity; only its fixed-width sort
        // order moves for "exported playlist first", without rewriting the
        // t07 row body.
        let id = existing_id.unwrap_or_else(|| {
            let requested_id = write.playlist_id.unwrap_or(self.next_playlist_id);
            let id = if self.playlist_tree.iter().any(|row| row.id == requested_id) {
                self.next_playlist_id
            } else {
                requested_id
            };
            let sort_order = write.sort_order.unwrap_or(self.next_sort_order);
            self.playlist_tree
                .push(crate::pdb_writer::PdbPlaylistTreeRow {
                    id,
                    parent_id: parent_id.unwrap_or(0),
                    sort_order,
                    is_folder: false,
                    name: write.playlist.name.clone(),
                });
            self.next_playlist_id = self.next_playlist_id.max(id + 1);
            self.next_sort_order = self.next_sort_order.max(sort_order + 1);
            id
        });
        if write.placement.moves_to_front(existing_id.is_some()) {
            move_playlist_tree_row_to_front(&mut self.playlist_tree, id);
        }
        let track_ids = if existing_id.is_some() {
            self.playlist_entries
                .iter()
                .filter(|e| e.playlist_id == id)
                .map(|e| e.track_id)
                .collect()
        } else {
            HashSet::new()
        };
        PlaylistTarget {
            id,
            existed: existing_id.is_some(),
            track_ids,
            next_entry_index,
        }
    }
}

impl Dictionaries {
    /// Points `row` at the dictionary rows naming `track`'s artist, album,
    /// key, genre, artwork, label, remixer and composer (the eDB's artist,
    /// album, key or artwork where the manifest has none), adding rows for
    /// new names. A value the track lacks leaves the row's id as it is; an
    /// id whose existing row already names the value stays (see
    /// `still_named`), so a new row, with every id 0, only ever looks up.
    fn assign_ids(
        &mut self,
        row: &mut PdbTrackRowData,
        track: &ExportManifestTrack,
        edb: Option<&EdbContentFacts>,
        usb_root: &Path,
    ) {
        use crate::pdb_writer::{PdbAlbumRow, PdbArtistRow, PdbArtworkRow, PdbDictRow, PdbKeyRow};
        fn given(value: Option<&str>) -> Option<&str> {
            value.filter(|v| !v.trim().is_empty())
        }
        let from_edb = |pick: fn(&EdbContentFacts) -> &Option<String>| {
            edb.and_then(|facts| pick(facts).as_deref())
        };
        let artist_row = |id, name| PdbArtistRow { id, name };
        let dict_row = |id, name| PdbDictRow { id, name };
        if let Some(name) = given(Some(track.artist.as_str())).or_else(|| from_edb(|f| &f.artist)) {
            row.artist_id = self.artists.name_id(row.artist_id, name, artist_row);
        }
        if let Some(name) = given(track.album.as_deref()).or_else(|| from_edb(|f| &f.album)) {
            let artist_id = row.artist_id;
            row.album_id = self
                .albums
                .name_id(row.album_id, name, |id, name| PdbAlbumRow {
                    id,
                    name,
                    artist_id,
                });
        }
        if let Some(name) = given(track.key.as_deref()).or_else(|| from_edb(|f| &f.key)) {
            row.key_id = self
                .keys
                .kept(row.key_id, |n| key_names_match(n, name))
                .or_else(|| resolve_key_id_by_name(&self.keys.id_by_key, name))
                .unwrap_or_else(|| {
                    self.keys.add(normalize_pdb_key_name(name), |id| PdbKeyRow {
                        id,
                        name: name.to_string(),
                    })
                });
        }
        if let Some(name) = given(track.genre.as_deref()) {
            row.genre_id = self.genres.name_id(row.genre_id, name, dict_row);
        }
        if let Some(art_path) =
            given(track.artwork_path.as_deref()).or_else(|| from_edb(|f| &f.artwork))
        {
            let relative =
                to_usb_relative_path(usb_root, art_path).unwrap_or_else(|| art_path.to_string());
            let key = canonicalize_artwork_path_lookup(&relative);
            // Parity needs artwork to resolve on both sides, not the same
            // file: a track not exported from the library keeps the artwork
            // its row already has.
            row.artwork_id = self
                .artwork
                .kept(row.artwork_id, |p| {
                    !track.from_library || canonicalize_artwork_path_lookup(p) == key
                })
                .unwrap_or_else(|| {
                    self.artwork
                        .id_for(key.clone(), |id| PdbArtworkRow { id, path: relative })
                });
        }
        if let Some(name) = given(track.label.as_deref()) {
            row.label_id = self.labels.name_id(row.label_id, name, dict_row);
        }
        if let Some(name) = given(track.remixer.as_deref()) {
            row.remixer_id = self.artists.name_id(row.remixer_id, name, artist_row);
        }
        if let Some(name) = given(track.composer.as_deref()) {
            row.composer_id = self.artists.name_id(row.composer_id, name, artist_row);
        }
    }
}

/// An existing PDB track row as the writer takes it back.
fn existing_track_row(
    track: &crate::pdb_reader::PdbTrackRow,
    header_flags_u32: Option<u32>,
) -> PdbTrackRowData {
    let on = |value: &Option<String>| {
        value
            .as_deref()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("on"))
    };
    PdbTrackRowData {
        composer_id: track.composer_id,
        label_id: track.label_id,
        remixer_id: track.remixer_id,
        header_flags_u32,
        content_link: track.content_link,
        sample_rate_hz: track.sample_rate_hz,
        file_size_bytes: track.file_size_bytes,
        master_content_id: track.master_content_id,
        master_db_id: track.master_db_id,
        id: track.id,
        artist_id: track.artist_id,
        album_id: track.album_id,
        artwork_id: track.artwork_id,
        key_id: track.key_id,
        genre_id: track.genre_id,
        bitrate_kbps: track.bitrate_kbps,
        track_number: Some(track.track_number),
        bpm: track.tempo_x100.checked_sub(0).map(|t| t as f64 / 100.0),
        release_year: track.release_year,
        bit_depth: track.bit_depth,
        duration_seconds: track.duration_seconds,
        file_type: track.file_type,
        isrc: track.isrc.clone(),
        date_added: track.date_added.clone(),
        analyze_date: track.analyze_date.clone(),
        release_date: track.release_date.clone(),
        dj_comment: track.dj_comment.clone(),
        file_name: track.file_name.clone(),
        publish_track_info_on: on(&track.publish_track_info),
        autoload_hotcues_on: on(&track.autoload_hotcues),
        color_id: Some(track.color_id),
        rating: Some(track.rating),
        title: track.title.clone(),
        anlz_path: track.anlz_path.clone(),
        file_path: track.track_file_path.clone(),
    }
}

/// A manifest track's release year and date: the export's derived ones for
/// a track from the library, exactly its own for one the repair carries
/// over from the USB.
fn manifest_release(track: &ExportManifestTrack) -> (Option<u16>, Option<String>) {
    if track.from_library {
        (
            resolve_track_release_year_for_export(track),
            resolve_track_release_date_for_export(track),
        )
    } else {
        (
            track.release_year.and_then(|y| u16::try_from(y).ok()),
            normalize_export_date(track.release_date.as_deref()),
        )
    }
}

/// Brings an existing track row up to date with its manifest track (the
/// dictionary ids aside): identity from the eDB first, then the manifest,
/// else as it was; the manifest's scalar values where it has them.
fn update_track_row(
    row: &mut PdbTrackRowData,
    track: &ExportManifestTrack,
    edb: Option<&EdbContentFacts>,
    usb_root: &Path,
) {
    let (release_year, release_date) = manifest_release(track);
    let date_added = normalize_export_date(track.date_added.as_deref());
    let from_manifest = |value: Option<i64>| value.and_then(|v| u32::try_from(v).ok());
    row.master_db_id = edb
        .and_then(|f| f.master_db_id)
        .or_else(|| from_manifest(track.master_db_id))
        .or(row.master_db_id);
    row.master_content_id = edb
        .and_then(|f| f.master_content_id)
        .or_else(|| from_manifest(track.master_content_id))
        .or(row.master_content_id);
    row.content_link = edb
        .and_then(|f| f.content_link)
        .or_else(|| from_manifest(track.content_link))
        .or(row.content_link);
    if let Some(ms) = track.duration_ms {
        row.duration_seconds = Some(duration_ms_to_seconds(ms) as u32);
    }
    row.bit_depth = edb
        .and_then(|f| f.bit_depth)
        .or_else(|| track.bit_depth.map(u16::from))
        .or(row.bit_depth);
    if let Some(bpm) = track.bpm {
        row.bpm = Some(bpm);
    }
    if let Some(number) = track.track_number {
        row.track_number = Some(number);
    }
    // Same rule as the eDB row (`update_existing_content_row`).
    if let Some(color_id) = track.color_id.and_then(|v| u8::try_from(v).ok()) {
        row.color_id = Some(color_id);
    }
    if let Some(rating) = track.rating.and_then(|v| u8::try_from(v).ok()) {
        row.rating = Some(rating);
    }
    // A file re-encoded or replaced at the same path has a new size,
    // bitrate and sample rate.
    if let Some(size) = track.file_size_bytes.and_then(|v| u32::try_from(v).ok()) {
        row.file_size_bytes = Some(size);
    }
    if let Some(rate) = track.sample_rate_hz {
        row.sample_rate_hz = Some(rate);
    }
    if let Some(bitrate) = track.bitrate_kbps {
        row.bitrate_kbps = Some(bitrate);
    }
    if let Some(file_type) = track.file_type.and_then(|v| u16::try_from(v).ok()) {
        row.file_type = Some(file_type);
    }
    if let Some(year) = release_year {
        row.release_year = Some(year);
    }
    if let Some(date) = release_date {
        row.release_date = Some(date);
    }
    if let Some(isrc) = &track.isrc {
        row.isrc = Some(isrc.clone());
    }
    if let Some(comment) = track.comment.clone().filter(|v| !v.trim().is_empty()) {
        row.dj_comment = Some(comment);
    }
    if let Some(date) = date_added {
        if track.from_library {
            row.date_added = Some(date.clone());
            row.analyze_date = Some(date);
        } else {
            // A track carried over from the USB. rekordbox writes the USB
            // date to slot 15 and the collection date to slot 10, the app
            // the USB date to both: a row already holding the date in either
            // slot keeps both, and slot 10 follows only on a row in the
            // app's shape.
            let holds = |d: &Option<String>| d.as_deref() == Some(date.as_str());
            if !holds(&row.date_added) && !holds(&row.analyze_date) {
                let app_shape = row.analyze_date.is_none() || row.analyze_date == row.date_added;
                if app_shape || row.date_added.as_deref().is_none_or(is_placeholder_date) {
                    row.date_added = Some(date.clone());
                }
                row.analyze_date = Some(date);
            }
        }
    }
    if let Some(waveform_path) = &track.waveform_path {
        row.anlz_path =
            to_usb_relative_path(usb_root, waveform_path).unwrap_or_else(|| waveform_path.clone());
    }
    row.title = track.title.clone();
    row.file_name = Some(content_file_name(&track.exported_path));
    row.file_path = track.exported_path.clone();
}

/// A new track row for a manifest track, its dictionary ids still 0.
/// `export_date` stands in for a date the track lacks; `collection_dates`
/// says the stick is in rekordbox's shape (see `build_pdb_for_playlists`).
fn new_track_row(
    id: u32,
    track: &ExportManifestTrack,
    edb: Option<&EdbContentFacts>,
    export_date: &str,
    collection_dates: bool,
) -> PdbTrackRowData {
    let (release_year, release_date) = manifest_release(track);
    let date_added = normalize_export_date(track.date_added.as_deref());
    let from_manifest = |value: Option<i64>| value.and_then(|v| u32::try_from(v).ok());
    PdbTrackRowData {
        composer_id: 0,
        label_id: 0,
        remixer_id: 0,
        // Bytes 2..4 are the page-local index_shift and are assigned when
        // the row is placed into its final PDB page.
        header_flags_u32: Some(0x0000_0024),
        content_link: edb
            .and_then(|f| f.content_link)
            .or_else(|| from_manifest(track.content_link)),
        sample_rate_hz: track.sample_rate_hz,
        file_size_bytes: track.file_size_bytes.and_then(|v| u32::try_from(v).ok()),
        master_content_id: edb
            .and_then(|f| f.master_content_id)
            .or_else(|| from_manifest(track.master_content_id)),
        master_db_id: edb
            .and_then(|f| f.master_db_id)
            .or_else(|| from_manifest(track.master_db_id)),
        id,
        artist_id: 0,
        album_id: 0,
        artwork_id: 0,
        key_id: 0,
        genre_id: 0,
        bitrate_kbps: track.bitrate_kbps,
        track_number: track.track_number,
        bpm: track.bpm,
        release_year,
        bit_depth: edb
            .and_then(|f| f.bit_depth)
            .or_else(|| track.bit_depth.map(u16::from)),
        duration_seconds: track
            .duration_ms
            .map(|ms| duration_ms_to_seconds(ms) as u32),
        file_type: track.file_type.and_then(|v| u16::try_from(v).ok()),
        isrc: track.isrc.clone(),
        // A track carried over from the USB onto a stick in rekordbox's
        // shape gets its collection date in slot 10; otherwise both slots
        // hold the date it reached the USB.
        date_added: (!track.from_library && collection_dates)
            .then(|| normalize_export_date(track.date_created.as_deref()))
            .flatten()
            .or_else(|| date_added.clone())
            .or_else(|| Some(export_date.to_string())),
        analyze_date: date_added.or_else(|| Some(export_date.to_string())),
        release_date,
        dj_comment: track.comment.clone(),
        file_name: Some(content_file_name(&track.exported_path)),
        publish_track_info_on: Some(true),
        autoload_hotcues_on: Some(true),
        color_id: track.color_id.and_then(|v| u8::try_from(v).ok()),
        rating: track.rating.and_then(|v| u8::try_from(v).ok()),
        title: track.title.clone(),
        // Already USB-relative (set by the export's manifest builder).
        anlz_path: track.waveform_path.clone().unwrap_or_default(),
        file_path: track.exported_path.clone(),
    }
}

/// Build the PDB that results from writing every one of `writes` into the
/// staged PDB, in memory, through the topology-locked additive writer: one
/// seed, one diff, one set of in-place patches. Nothing is written; the
/// caller decides where the bytes go (the USB now, only the staged copy, or
/// nowhere for a preview). `t19_property` is the eDB property tt=19 follows.
/// `remove_duplicate_entries` also drops every repeated `(playlist, track)`
/// playlist entry but the first, across the whole PDB (stale copies left on
/// shared tt=8 pages by older writes), as the strict parity repair needs.
/// `folder_paths` are folders the PDB must have, empty ones too, each
/// outermost first (the repair passes the eDB's; an export, none).
pub(crate) fn build_pdb_for_playlists(
    usb_root: &Path,
    writes: &[PdbPlaylistWrite<'_>],
    t19_property: Option<crate::pdb_writer::T19Property>,
    remove_duplicate_entries: bool,
    folder_paths: &[Vec<crate::pdb_reader::PdbPlaylistTreeRow>],
) -> BackendResult<PdbBuild> {
    use crate::pdb_writer::{PdbData, PdbPlaylistEntryRow};

    let databases = crate::service::usb::staging::UsbDatabases::present(usb_root)?;
    let pdb_path = databases.as_ref().and_then(|dbs| dbs.pdb());
    let existing = pdb_path.map(parse_pdb).transpose()?;
    // No existing PDB: initialize_usb was skipped. The topology-locked
    // additive writer is the only supported path.
    let Some(before) = pdb_path.and_then(|path| std::fs::read(path).ok()) else {
        return Err(BackendError::Internal(
            "PDB export requires an initialized USB: call initialize_usb before export_to_usb"
                .into(),
        ));
    };
    // rekordbox keeps two dates on a track row: the day the track joined its
    // collection (slot 10, the eDB's dateCreated) and the day it reached the
    // USB (slot 15, the eDB's dateAdded). The app writes the USB date to
    // both. A row whose two dates differ shows the stick is in rekordbox's
    // shape; otherwise a new row follows the app's.
    let pdb_keeps_collection_dates =
        existing
            .iter()
            .flat_map(|parsed| &parsed.tracks)
            .any(|track| match (&track.date_added, &track.analyze_date) {
                (Some(collection), Some(usb)) => {
                    collection != usb
                        && !is_placeholder_date(collection)
                        && !is_placeholder_date(usb)
                }
                _ => false,
            });

    let mut rows = PdbRows::seeded(existing.as_ref());
    let edb_facts = read_edb_content_facts(databases.as_ref());
    for path in folder_paths {
        ensure_pdb_folder_path(
            &mut rows.playlist_tree,
            path,
            &mut rows.next_playlist_id,
            PlaylistPlacement::AsGiven,
        );
    }
    let mut desired_manifest_track_rows = HashMap::<u32, PdbTrackRowData>::new();
    let mut written_playlist_ids = HashSet::<u32>::new();
    for write in writes {
        let export_date = normalize_export_date(Some(&write.manifest.generated_at))
            .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
        let mut target = rows.playlist_target(write);
        if !write.tracks_only {
            written_playlist_ids.insert(target.id);
        }

        for (idx, track) in write.manifest.tracks.iter().enumerate() {
            // Already USB-relative (set by the export's manifest builder).
            let path_key = canonicalize_track_path_identity(&track.exported_path);
            let edb = edb_facts.get(&path_key);
            let known_id = track
                .pdb_track_id
                .filter(|id| rows.track_index_by_id.contains_key(id))
                .or_else(|| rows.track_id_by_path.get(&path_key).copied());
            let pdb_track_id = if let Some(id) = known_id {
                // Every exported member's existing row is brought up to date.
                if let Some(&index) = rows.track_index_by_id.get(&id) {
                    let row = &mut rows.tracks[index];
                    rows.dictionaries.assign_ids(row, track, edb, usb_root);
                    update_track_row(row, track, edb, usb_root);
                }
                id
            } else {
                let id = rows.next_track_id;
                rows.next_track_id += 1;
                let mut row =
                    new_track_row(id, track, edb, &export_date, pdb_keeps_collection_dates);
                rows.dictionaries.assign_ids(&mut row, track, edb, usb_root);
                rows.track_index_by_id.insert(id, rows.tracks.len());
                rows.tracks.push(row);
                rows.track_id_by_path.insert(path_key, id);
                id
            };
            if let Some(row) = rows
                .track_index_by_id
                .get(&pdb_track_id)
                .and_then(|&index| rows.tracks.get(index))
            {
                desired_manifest_track_rows.insert(pdb_track_id, row.clone());
            }

            if write.tracks_only
                || (!write.mirror_playlist_entries
                    && target.existed
                    && target.track_ids.contains(&pdb_track_id))
            {
                continue;
            }
            let entry_index = if write.mirror_playlist_entries {
                (idx as u32) + 1
            } else {
                target.next_entry_index += 1;
                target.next_entry_index - 1
            };
            rows.playlist_entries.push(PdbPlaylistEntryRow {
                entry_index,
                track_id: pdb_track_id,
                playlist_id: target.id,
            });
        }
    }

    let pdb_data = PdbData {
        tracks: rows.tracks,
        artists: rows.dictionaries.artists.rows,
        albums: rows.dictionaries.albums.rows,
        genres: rows.dictionaries.genres.rows,
        labels: rows.dictionaries.labels.rows,
        keys: rows.dictionaries.keys.rows,
        colors: crate::pdb_writer::standard_colors(),
        artwork: rows.dictionaries.artwork.rows,
        playlist_tree: rows.playlist_tree,
        playlist_entries: rows.playlist_entries,
        // PDB t16 (the player menu definition) stays byte-stable from the
        // stick: overwriting it with our 10-row default broke newer players
        // on sticks that started with the standard 27-row t16. Menu Editor
        // edits patch t16 in place, so they survive here too.
        columns_raw_rows: preserve_existing_t16_rows(&before)
            .unwrap_or_else(crate::pdb_writer::standard_columns_raw),
        history_playlists: existing
            .iter()
            .flat_map(|parsed| &parsed.history_playlists)
            .filter(|h| h.source_table == 17)
            .map(|h| crate::pdb_writer::PdbDictRow {
                id: h.id,
                name: h.name.clone(),
            })
            .collect(),
        history_entries: existing
            .iter()
            .flat_map(|parsed| &parsed.history_entries)
            .filter(|h| h.source_table == 18)
            .cloned()
            .collect(),
        // The PDB writers derive t19's runtime rows from these; see
        // `t19_ring_rows`.
        history_raw_rows: existing
            .as_ref()
            .map(|parsed| parsed.history_raw_rows_bytes.clone())
            .unwrap_or_default(),
        t19_property,
    };

    // Any existing PDB, including the initialize_usb template, is patched in
    // place: rebuilding and reshaping populated PDBs has frozen players and
    // made them report a corrupted database on real hardware.
    let desired_t08: Vec<PdbPlaylistEntryRow> = pdb_data
        .playlist_entries
        .iter()
        .filter(|e| written_playlist_ids.contains(&e.playlist_id))
        .map(|e| PdbPlaylistEntryRow {
            entry_index: e.entry_index,
            track_id: e.track_id,
            playlist_id: e.playlist_id,
        })
        .collect();
    let Some((mut bytes, summary)) =
        crate::pdb_writer::try_write_pdb_additive_in_place(&before, &pdb_data, desired_t08, 4096)?
    else {
        return Err(BackendError::Internal(
            "PDB export blocked: topology-locked additive writer declined this change; \
             refusing unsafe fresh rebuild"
                .into(),
        ));
    };
    let duplicate_entries_removed = if remove_duplicate_entries {
        crate::pdb_writer::remove_duplicate_playlist_entries_inplace(&mut bytes)
    } else {
        0
    };
    validate_topology_locked_export_bytes(&before, &bytes)?;
    Ok(PdbBuild {
        before,
        bytes,
        inserted_tracks: summary.new_tracks,
        changed_tracks: summary.changed_tracks,
        inserted_playlists: summary.new_playlist_tree,
        duplicate_entries_removed,
    })
}

/// Rewrite a single playlist in the PDB using the ground-up writer.
/// Delegates to `write_pdb()` with `mirror_playlist_entries=true`.
/// Overrides the playlist's PDB id and sort_order to match eDB values.
#[cfg(test)]
pub fn rewrite_pdb_playlist_from_manifest(
    usb_root: &Path,
    playlist: &ExportPlaylistData,
    manifest: &ExportManifest,
    playlist_pdb_id: u32,
    sort_order: u32,
) -> BackendResult<WriteExportPdbResult> {
    let mut session = UsbWriteSession::without_service(usb_root);
    let result = write_pdb_fresh_with_overrides(
        usb_root,
        playlist,
        manifest,
        true,
        Some(playlist_pdb_id),
        Some(sort_order),
        Some(&mut session),
    )?;
    session.commit()?;
    Ok(result)
}
