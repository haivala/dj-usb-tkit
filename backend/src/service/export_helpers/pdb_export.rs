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
    use crate::pdb_writer::{
        PdbAlbumRow, PdbArtistRow, PdbArtworkRow, PdbData, PdbKeyRow, PdbPlaylistEntryRow,
        PdbPlaylistTreeRow,
    };

    let databases = crate::service::usb::staging::UsbDatabases::present(usb_root)?;
    let pdb_path = databases.as_ref().and_then(|dbs| dbs.pdb());
    let profile = PdbLayoutProfile::from_env();

    // ── Load existing PDB data (for additive mode) ──────────────────────
    let existing = pdb_path.map(parse_pdb).transpose()?;
    // A repeated track id takes its last row's flags.
    let existing_header_flags_by_track_id = existing
        .iter()
        .flat_map(|parsed| &parsed.tracks)
        .map(|track| (track.id, track.header_flags))
        .collect::<HashMap<u32, u32>>();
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
    let existing_pdb_bytes_before = if let Some(pdb_path) = pdb_path {
        std::fs::read(pdb_path).ok()
    } else {
        None
    };

    // ── Dictionary dedup maps ───────────────────────────────────────────
    let mut artist_id_by_name = HashMap::<String, u32>::new();
    let mut album_id_by_name = HashMap::<String, u32>::new();
    let mut key_id_by_name = HashMap::<String, u32>::new();
    let mut genre_id_by_name = HashMap::<String, u32>::new();
    let mut label_id_by_name = HashMap::<String, u32>::new();
    let mut artwork_id_by_path = HashMap::<String, u32>::new();
    let mut track_id_by_path = HashMap::<String, u32>::new();
    let mut track_index_by_id = HashMap::<u32, usize>::new();

    let mut all_artists = Vec::<PdbArtistRow>::new();
    let mut all_albums = Vec::<PdbAlbumRow>::new();
    let mut all_keys = Vec::<PdbKeyRow>::new();
    let mut all_genres = Vec::<crate::pdb_writer::PdbDictRow>::new();
    let mut all_labels = Vec::<crate::pdb_writer::PdbDictRow>::new();
    let mut all_artwork = Vec::<PdbArtworkRow>::new();
    let mut all_tracks = Vec::<PdbTrackRowData>::new();
    let mut all_playlist_tree = Vec::<PdbPlaylistTreeRow>::new();
    let mut all_playlist_entries = Vec::<PdbPlaylistEntryRow>::new();

    let mut next_artist_id = 1u32;
    let mut next_album_id = 1u32;
    let mut next_key_id = 1u32;
    let mut next_genre_id = 1u32;
    let mut next_label_id = 1u32;
    let mut next_artwork_id = 1u32;
    let mut next_track_id = 1u32;
    let mut next_playlist_id = 1u32;
    let mut next_sort_order = 1u32;
    let mut desired_manifest_track_rows = HashMap::<u32, PdbTrackRowData>::new();

    // ── Seed from existing PDB ──────────────────────────────────────────
    if let Some(ref parsed) = existing {
        for (id, name) in sorted_by_id(&parsed.artists) {
            let key = dictionary_name_key(name);
            artist_id_by_name.entry(key).or_insert(*id);
            all_artists.push(PdbArtistRow {
                id: *id,
                name: name.clone(),
            });
            next_artist_id = next_artist_id.max(id + 1);
        }
        for (id, name) in sorted_by_id(&parsed.albums) {
            let key = dictionary_name_key(name);
            album_id_by_name.entry(key).or_insert(*id);
            all_albums.push(PdbAlbumRow {
                id: *id,
                name: name.clone(),
                artist_id: 0, // parser doesn't store album artist_id
            });
            next_album_id = next_album_id.max(id + 1);
        }
        for (id, name) in sorted_by_id(&parsed.keys) {
            let key = normalize_pdb_key_name(name);
            key_id_by_name.entry(key).or_insert(*id);
            all_keys.push(PdbKeyRow {
                id: *id,
                name: name.clone(),
            });
            next_key_id = next_key_id.max(id + 1);
        }
        for (id, name) in sorted_by_id(&parsed.genres) {
            let key = dictionary_name_key(name);
            genre_id_by_name.entry(key).or_insert(*id);
            all_genres.push(crate::pdb_writer::PdbDictRow {
                id: *id,
                name: name.clone(),
            });
            next_genre_id = next_genre_id.max(id + 1);
        }
        for (id, name) in sorted_by_id(&parsed.labels) {
            label_id_by_name
                .entry(dictionary_name_key(name))
                .or_insert(*id);
            all_labels.push(crate::pdb_writer::PdbDictRow {
                id: *id,
                name: name.clone(),
            });
            next_label_id = next_label_id.max(id + 1);
        }
        for (id, path) in sorted_by_id(&parsed.artworks) {
            let key = canonicalize_artwork_path_lookup(path);
            artwork_id_by_path.entry(key).or_insert(*id);
            all_artwork.push(PdbArtworkRow {
                id: *id,
                path: path.clone(),
            });
            next_artwork_id = next_artwork_id.max(id + 1);
        }
        for track in &parsed.tracks {
            let path_key = canonicalize_track_path_identity(&track.track_file_path);
            if !path_key.is_empty() {
                track_id_by_path.insert(path_key, track.id);
            }
            track_index_by_id.insert(track.id, all_tracks.len());
            all_tracks.push(PdbTrackRowData {
                composer_id: track.composer_id,
                label_id: track.label_id,
                remixer_id: track.remixer_id,
                header_flags_u32: existing_header_flags_by_track_id.get(&track.id).copied(),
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
                publish_track_info_on: track
                    .publish_track_info
                    .as_deref()
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("on")),
                autoload_hotcues_on: track
                    .autoload_hotcues
                    .as_deref()
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("on")),
                color_id: Some(track.color_id),
                rating: Some(track.rating),
                title: track.title.clone(),
                anlz_path: track.anlz_path.clone(),
                file_path: track.track_file_path.clone(),
            });
            next_artist_id = next_artist_id.max(track.artist_id.saturating_add(1));
            next_album_id = next_album_id.max(track.album_id.saturating_add(1));
            next_key_id = next_key_id.max(track.key_id.saturating_add(1));
            next_genre_id = next_genre_id.max(track.genre_id.saturating_add(1));
            next_artwork_id = next_artwork_id.max(track.artwork_id.saturating_add(1));
            next_track_id = next_track_id.max(track.id + 1);
        }

        // Seed playlist tree and entries preserving legacy rows as-is. Some
        // real exports carry duplicate names/IDs in ways that should not be
        // normalized during additive export writes.
        for row in &parsed.playlist_tree {
            all_playlist_tree.push(row.clone());
            next_playlist_id = next_playlist_id.max(row.id + 1);
            next_sort_order = next_sort_order.max(row.sort_order + 1);
        }
        for entry in &parsed.playlist_entries {
            all_playlist_entries.push(PdbPlaylistEntryRow {
                entry_index: entry.entry_index,
                track_id: entry.track_id,
                playlist_id: entry.playlist_id,
            });
        }
    }

    let mut edb_key_by_path = HashMap::<String, String>::new();
    let mut edb_artist_by_path = HashMap::<String, String>::new();
    let mut edb_album_by_path = HashMap::<String, String>::new();
    let mut edb_artwork_by_path = HashMap::<String, String>::new();
    let mut edb_identity_by_path =
        HashMap::<String, (Option<u32>, Option<u32>, Option<u32>, Option<u16>)>::new();
    {
        if let Some(conn) = databases.as_ref().and_then(|dbs| dbs.open_edb_writable())
            && table_exists(&conn, "content")
        {
            let has_key_table = table_exists(&conn, "key");
            let has_artist_table = table_exists(&conn, "artist");
            let has_album_table = table_exists(&conn, "album");
            let has_image_table = table_exists(&conn, "image");

            let image_fk_col = if has_image_table
                    && conn
                        .query_row(
                            "SELECT COUNT(1) FROM pragma_table_info('content') WHERE name = 'imageFilePath_id'",
                            [],
                            |row| row.get::<_, i64>(0),
                        )
                        .ok()
                        .unwrap_or(0)
                        > 0
                {
                    Some("c.imageFilePath_id")
                } else if has_image_table
                    && conn
                        .query_row(
                            "SELECT COUNT(1) FROM pragma_table_info('content') WHERE name = 'image_id'",
                            [],
                            |row| row.get::<_, i64>(0),
                        )
                        .ok()
                        .unwrap_or(0)
                        > 0
                {
                    Some("c.image_id")
                } else {
                    None
                };

            let key_select = if has_key_table { "k.name" } else { "NULL" };
            let key_join = if has_key_table {
                "LEFT JOIN \"key\" k ON k.key_id = c.key_id"
            } else {
                ""
            };
            let artist_select = if has_artist_table { "ar.name" } else { "NULL" };
            let artist_join = if has_artist_table {
                "LEFT JOIN artist ar ON ar.artist_id = c.artist_id_artist"
            } else {
                ""
            };
            let album_select = if has_album_table { "al.name" } else { "NULL" };
            let album_join = if has_album_table {
                "LEFT JOIN album al ON al.album_id = c.album_id"
            } else {
                ""
            };
            let image_select = if image_fk_col.is_some() {
                "img.path"
            } else {
                "NULL"
            };
            let image_join = if let Some(fk_col) = image_fk_col {
                format!("LEFT JOIN image img ON img.image_id = {fk_col}")
            } else {
                String::new()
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

            if let Ok(mut stmt) = conn.prepare(&sql)
                && let Ok(rows) = stmt.query_map([], |row| {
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
                })
            {
                for row in rows.flatten() {
                    let key = canonicalize_track_path_identity(&row.0);
                    if key.is_empty() {
                        continue;
                    }
                    if let Some(name) = row.1
                        && !name.trim().is_empty()
                    {
                        edb_key_by_path.insert(key.clone(), name);
                    }
                    if let Some(name) = row.2
                        && !name.trim().is_empty()
                    {
                        edb_artist_by_path.insert(key.clone(), name);
                    }
                    if let Some(name) = row.3
                        && !name.trim().is_empty()
                    {
                        edb_album_by_path.insert(key.clone(), name);
                    }
                    if let Some(path) = row.4 {
                        let normalized = repair_utf8_mojibake(path.trim()).replace('\\', "/");
                        if !normalized.is_empty() {
                            edb_artwork_by_path.insert(key.clone(), normalized);
                        }
                    }
                    edb_identity_by_path.insert(
                        key,
                        (
                            row.5.and_then(|v| u32::try_from(v).ok()),
                            row.6.and_then(|v| u32::try_from(v).ok()),
                            row.7.and_then(|v| u32::try_from(v).ok()),
                            row.8.and_then(|v| u16::try_from(v).ok()),
                        ),
                    );
                }
            }
        }
    }

    // Each dictionary's names by id, as the existing PDB has them.
    let names_of = |pick: fn(&crate::pdb_reader::ParsedPdb) -> &HashMap<u32, String>| {
        existing.as_ref().map(pick).cloned().unwrap_or_default()
    };
    let artist_names = names_of(|p| &p.artists);
    let album_names = names_of(|p| &p.albums);
    let key_names = names_of(|p| &p.keys);
    let genre_names = names_of(|p| &p.genres);
    let label_names = names_of(|p| &p.labels);
    let artwork_paths = names_of(|p| &p.artworks);

    // Dictionary id for a name, adding a row for a new one.
    fn dict_id_for<R>(
        name: &str,
        id_by_name: &mut HashMap<String, u32>,
        rows: &mut Vec<R>,
        next_id: &mut u32,
        make_row: impl FnOnce(u32, String) -> R,
    ) -> u32 {
        *id_by_name
            .entry(dictionary_name_key(name))
            .or_insert_with(|| {
                let id = *next_id;
                *next_id += 1;
                rows.push(make_row(id, name.to_string()));
                id
            })
    }
    let artist_row = |id, name| PdbArtistRow { id, name };
    let label_row = |id, name| crate::pdb_writer::PdbDictRow { id, name };
    let named = |value: &Option<String>| -> Option<String> {
        value.clone().filter(|v| !v.trim().is_empty())
    };

    // Folders the PDB must have, empty ones too (the repair passes the
    // eDB's, outermost first).
    for path in folder_paths {
        ensure_pdb_folder_path(
            &mut all_playlist_tree,
            path,
            &mut next_playlist_id,
            PlaylistPlacement::AsGiven,
        );
    }
    let mut written_playlist_ids = HashSet::<u32>::new();
    for write in writes {
        let PdbPlaylistWrite {
            playlist,
            manifest,
            mirror_playlist_entries,
            row_id,
            playlist_id: override_playlist_id,
            sort_order: override_sort_order,
            placement,
            folders,
            tracks_only,
        } = *write;
        let export_date_added = normalize_export_date(Some(&manifest.generated_at))
            .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());

        // A history session's tracks: track rows only, no playlist row or
        // entries (the history tables hold the session).
        let (
            playlist_pdb_id,
            existing_playlist_pdb_id,
            existing_playlist_track_ids,
            mut next_entry_index,
        ) = if tracks_only {
            (0, None, HashSet::new(), 1u32)
        } else {
            // The folder the playlist goes in: the eDB's tree for the repair, the
            // library's folder path for an export. None (a top-level library
            // playlist): matched by name in any folder, a new one at the top.
            let parent_id = folders.map(|folders| {
                ensure_pdb_folder_path(
                    &mut all_playlist_tree,
                    folders,
                    &mut next_playlist_id,
                    placement,
                )
            });
            // The playlist's existing row: the one asked for by id, else the
            // same-named one (in its folder, for the repair) with the lowest
            // sort order.
            let by_id = row_id.filter(|id| {
                all_playlist_tree
                    .iter()
                    .any(|row| row.id == *id && !row.is_folder)
            });
            let same_name_ids: HashSet<u32> = match by_id {
                Some(id) => HashSet::from([id]),
                None => all_playlist_tree
                    .iter()
                    .filter(|row| {
                        !row.is_folder
                            && row.name == playlist.name
                            && parent_id.is_none_or(|parent| row.parent_id == parent)
                    })
                    .map(|row| row.id)
                    .collect(),
            };
            let existing_playlist_pdb_id = by_id.or_else(|| {
                all_playlist_tree
                    .iter()
                    .filter(|row| same_name_ids.contains(&row.id))
                    .min_by_key(|row| row.sort_order)
                    .map(|row| row.id)
            });
            let mut next_entry_index = 1u32;
            if mirror_playlist_entries {
                // Rebuilt from the manifest below.
                all_playlist_entries.retain(|e| !same_name_ids.contains(&e.playlist_id));
            } else if let Some(id) = existing_playlist_pdb_id {
                // Keep existing entries for this playlist (additive)
                next_entry_index = all_playlist_entries
                    .iter()
                    .filter(|e| e.playlist_id == id)
                    .map(|e| e.entry_index + 1)
                    .max()
                    .unwrap_or(1);
            }

            // ── Ensure playlist exists in tree ──────────────────────────────────
            let playlist_pdb_id = if let Some(existing_id) = existing_playlist_pdb_id {
                // Preserve the existing row identity. Its fixed-width sort_order is
                // adjusted after this block for "exported playlist first"
                // behavior without rewriting the t07 row body.
                existing_id
            } else {
                let requested_id = override_playlist_id.unwrap_or(next_playlist_id);
                let id = if all_playlist_tree.iter().any(|row| row.id == requested_id) {
                    next_playlist_id
                } else {
                    requested_id
                };
                let so = override_sort_order.unwrap_or(next_sort_order);
                all_playlist_tree.push(PdbPlaylistTreeRow {
                    id,
                    parent_id: parent_id.unwrap_or(0),
                    sort_order: so,
                    is_folder: false,
                    name: playlist.name.clone(),
                });
                next_playlist_id = next_playlist_id.max(id + 1);
                next_sort_order = next_sort_order.max(so + 1);
                id
            };
            if placement.moves_to_front(existing_playlist_pdb_id.is_some()) {
                move_playlist_tree_row_to_front(&mut all_playlist_tree, playlist_pdb_id);
            }
            written_playlist_ids.insert(playlist_pdb_id);

            // ── Existing playlist track IDs for dedup ───────────────────────────
            let existing_playlist_track_ids: HashSet<u32> = if existing_playlist_pdb_id.is_some() {
                all_playlist_entries
                    .iter()
                    .filter(|e| e.playlist_id == playlist_pdb_id)
                    .map(|e| e.track_id)
                    .collect()
            } else {
                HashSet::new()
            };
            (
                playlist_pdb_id,
                existing_playlist_pdb_id,
                existing_playlist_track_ids,
                next_entry_index,
            )
        };

        // ── Process manifest tracks ─────────────────────────────────────────
        for (idx, track) in manifest.tracks.iter().enumerate() {
            // A track from the library gets the export's derived dates; one the
            // repair carries over from the USB keeps exactly the dates it has.
            let (release_year, release_date) = if track.from_library {
                (
                    resolve_track_release_year_for_export(track),
                    resolve_track_release_date_for_export(track),
                )
            } else {
                (
                    track.release_year.and_then(|y| u16::try_from(y).ok()),
                    normalize_export_date(track.release_date.as_deref()),
                )
            };
            let date_added = normalize_export_date(track.date_added.as_deref());
            // exported_path is already USB-relative (set by export.rs manifest builder)
            let file_path = track.exported_path.clone();
            let path_key = canonicalize_track_path_identity(&file_path);

            let hinted_track_id = track
                .pdb_track_id
                .filter(|id| track_index_by_id.contains_key(id));
            let pdb_track_id = if let Some(existing) =
                hinted_track_id.or_else(|| track_id_by_path.get(&path_key).copied())
            {
                // Update existing track metadata for exported members in all modes.
                if let Some(existing_track) = track_index_by_id
                    .get(&existing)
                    .copied()
                    .and_then(|idx| all_tracks.get_mut(idx))
                {
                    let edb_identity = edb_identity_by_path.get(&path_key).copied();
                    // Update dictionary references — resolve fresh IDs from manifest data
                    let resolved_artist_name = if !track.artist.trim().is_empty() {
                        Some(track.artist.as_str())
                    } else {
                        edb_artist_by_path.get(&path_key).map(String::as_str)
                    };
                    if let Some(artist_name) = resolved_artist_name {
                        let artist_key = dictionary_name_key(artist_name);
                        let aid = if let Some(id) =
                            still_named(existing_track.artist_id, &artist_names, |n| {
                                dictionary_name_key(n) == artist_key
                            }) {
                            id
                        } else if let Some(id) = artist_id_by_name.get(&artist_key).copied() {
                            id
                        } else {
                            let new_id = next_artist_id;
                            next_artist_id += 1;
                            artist_id_by_name.insert(artist_key, new_id);
                            all_artists.push(PdbArtistRow {
                                id: new_id,
                                name: artist_name.to_string(),
                            });
                            new_id
                        };
                        existing_track.artist_id = aid;
                    }
                    if let Some(album) = track
                        .album
                        .as_deref()
                        .filter(|v| !v.trim().is_empty())
                        .or_else(|| edb_album_by_path.get(&path_key).map(String::as_str))
                    {
                        let album_key = dictionary_name_key(album);
                        let aid = if let Some(id) =
                            still_named(existing_track.album_id, &album_names, |n| {
                                dictionary_name_key(n) == album_key
                            }) {
                            id
                        } else if let Some(id) = album_id_by_name.get(&album_key).copied() {
                            id
                        } else {
                            let new_id = next_album_id;
                            next_album_id += 1;
                            album_id_by_name.insert(album_key, new_id);
                            all_albums.push(PdbAlbumRow {
                                id: new_id,
                                name: album.to_string(),
                                artist_id: existing_track.artist_id,
                            });
                            new_id
                        };
                        existing_track.album_id = aid;
                    }
                    let resolved_key_name = track
                        .key
                        .as_deref()
                        .filter(|v| !v.trim().is_empty())
                        .map(|v| v.to_string())
                        .or_else(|| edb_key_by_path.get(&path_key).cloned());
                    if let Some(key_name) = resolved_key_name.as_deref() {
                        let key_lookup = normalize_pdb_key_name(key_name);
                        let kid = if let Some(id) =
                            still_named(existing_track.key_id, &key_names, |n| {
                                key_names_match(n, key_name)
                            }) {
                            id
                        } else if let Some(id) = resolve_key_id_by_name(&key_id_by_name, key_name) {
                            id
                        } else {
                            let new_id = next_key_id;
                            next_key_id += 1;
                            key_id_by_name.insert(key_lookup, new_id);
                            all_keys.push(PdbKeyRow {
                                id: new_id,
                                name: key_name.to_string(),
                            });
                            new_id
                        };
                        existing_track.key_id = kid;
                    }
                    if let Some(genre_name) =
                        track.genre.as_deref().filter(|v| !v.trim().is_empty())
                    {
                        let genre_key = dictionary_name_key(genre_name);
                        let gid = if let Some(id) =
                            still_named(existing_track.genre_id, &genre_names, |n| {
                                dictionary_name_key(n) == genre_key
                            }) {
                            id
                        } else if let Some(id) = genre_id_by_name.get(&genre_key).copied() {
                            id
                        } else {
                            let new_id = next_genre_id;
                            next_genre_id += 1;
                            genre_id_by_name.insert(genre_key, new_id);
                            all_genres.push(crate::pdb_writer::PdbDictRow {
                                id: new_id,
                                name: genre_name.to_string(),
                            });
                            new_id
                        };
                        existing_track.genre_id = gid;
                    }
                    if let Some(art_path) = track
                        .artwork_path
                        .as_deref()
                        .filter(|v| !v.trim().is_empty())
                        .map(|p| p.to_string())
                        .or_else(|| edb_artwork_by_path.get(&path_key).cloned())
                    {
                        let relative = to_usb_relative_path(usb_root, &art_path)
                            .unwrap_or_else(|| art_path.to_string());
                        let artwork_key = canonicalize_artwork_path_lookup(&relative);
                        // Parity needs artwork to resolve on both sides, not the
                        // same file: a track not exported from the library
                        // keeps the artwork its row already has.
                        let aid = if let Some(id) =
                            still_named(existing_track.artwork_id, &artwork_paths, |p| {
                                !track.from_library
                                    || canonicalize_artwork_path_lookup(p) == artwork_key
                            }) {
                            id
                        } else if let Some(id) = artwork_id_by_path.get(&artwork_key).copied() {
                            id
                        } else {
                            let new_id = next_artwork_id;
                            next_artwork_id += 1;
                            artwork_id_by_path.insert(artwork_key, new_id);
                            all_artwork.push(PdbArtworkRow {
                                id: new_id,
                                path: relative,
                            });
                            new_id
                        };
                        existing_track.artwork_id = aid;
                    }
                    // Update identity fields from manifest (only set for our library tracks)
                    existing_track.master_db_id = edb_identity
                        .and_then(|(_, _, mdb, _)| mdb)
                        .or_else(|| track.master_db_id.and_then(|v| u32::try_from(v).ok()))
                        .or(existing_track.master_db_id);
                    existing_track.master_content_id = edb_identity
                        .and_then(|(_, mci, _, _)| mci)
                        .or_else(|| track.master_content_id.and_then(|v| u32::try_from(v).ok()))
                        .or(existing_track.master_content_id);
                    existing_track.content_link = edb_identity
                        .and_then(|(cl, _, _, _)| cl)
                        .or_else(|| track.content_link.and_then(|v| u32::try_from(v).ok()))
                        .or(existing_track.content_link);
                    // Update scalar metadata from manifest
                    if let Some(ms) = track.duration_ms {
                        existing_track.duration_seconds = Some(duration_ms_to_seconds(ms) as u32);
                    }
                    existing_track.bit_depth = edb_identity
                        .and_then(|(_, _, _, bd)| bd)
                        .or_else(|| track.bit_depth.map(u16::from))
                        .or(existing_track.bit_depth);
                    if let Some(bpm) = track.bpm {
                        existing_track.bpm = Some(bpm);
                    }
                    if let Some(tn) = track.track_number {
                        existing_track.track_number = Some(tn);
                    }
                    // Same rule as the eDB row (`update_existing_content_row`).
                    if let Some(color_id) = track.color_id.and_then(|v| u8::try_from(v).ok()) {
                        existing_track.color_id = Some(color_id);
                    }
                    if let Some(rating) = track.rating.and_then(|v| u8::try_from(v).ok()) {
                        existing_track.rating = Some(rating);
                    }
                    // These were previously never refreshed on an update, so a
                    // re-exported track that got re-encoded/replaced (different
                    // size, bitrate, sample rate) at the same path kept the
                    // *original* insert's stale values forever, even though
                    // duration/title/anlz_path above were refreshing correctly
                    // -- a real PDB-vs-actual-file mismatch, not just a
                    // collision-specific symptom.
                    if let Some(size) = track.file_size_bytes.and_then(|v| u32::try_from(v).ok()) {
                        existing_track.file_size_bytes = Some(size);
                    }
                    if let Some(sr) = track.sample_rate_hz {
                        existing_track.sample_rate_hz = Some(sr);
                    }
                    if let Some(br) = track.bitrate_kbps {
                        existing_track.bitrate_kbps = Some(br);
                    }
                    if let Some(ft) = track.file_type.and_then(|v| u16::try_from(v).ok()) {
                        existing_track.file_type = Some(ft);
                    }
                    if let Some(ry) = release_year {
                        existing_track.release_year = Some(ry);
                    }
                    if let Some(ref rd) = release_date {
                        existing_track.release_date = Some(rd.clone());
                    }
                    if let Some(ref isrc) = track.isrc {
                        existing_track.isrc = Some(isrc.clone());
                    }
                    if let Some(comment) = named(&track.comment) {
                        existing_track.dj_comment = Some(comment);
                    }
                    if let Some(ref date) = date_added {
                        if track.from_library {
                            existing_track.date_added = Some(date.clone());
                            existing_track.analyze_date = Some(date.clone());
                        } else {
                            // A track carried over from the USB. rekordbox writes the
                            // USB date to slot 15 and the collection date to slot
                            // 10, the app the USB date to both: a row already
                            // holding the date in either slot keeps both, and
                            // slot 10 follows only on a row in the app's shape.
                            let holds = |d: &Option<String>| d.as_deref() == Some(date.as_str());
                            if !holds(&existing_track.date_added)
                                && !holds(&existing_track.analyze_date)
                            {
                                let app_shape = existing_track.analyze_date.is_none()
                                    || existing_track.analyze_date == existing_track.date_added;
                                if app_shape
                                    || existing_track
                                        .date_added
                                        .as_deref()
                                        .is_none_or(is_placeholder_date)
                                {
                                    existing_track.date_added = Some(date.clone());
                                }
                                existing_track.analyze_date = Some(date.clone());
                            }
                        }
                    }
                    if let Some(name) = named(&track.label) {
                        let key = dictionary_name_key(&name);
                        existing_track.label_id =
                            still_named(existing_track.label_id, &label_names, |n| {
                                dictionary_name_key(n) == key
                            })
                            .unwrap_or_else(|| {
                                dict_id_for(
                                    &name,
                                    &mut label_id_by_name,
                                    &mut all_labels,
                                    &mut next_label_id,
                                    label_row,
                                )
                            });
                    }
                    if let Some(name) = named(&track.remixer) {
                        let key = dictionary_name_key(&name);
                        existing_track.remixer_id =
                            still_named(existing_track.remixer_id, &artist_names, |n| {
                                dictionary_name_key(n) == key
                            })
                            .unwrap_or_else(|| {
                                dict_id_for(
                                    &name,
                                    &mut artist_id_by_name,
                                    &mut all_artists,
                                    &mut next_artist_id,
                                    artist_row,
                                )
                            });
                    }
                    if let Some(name) = named(&track.composer) {
                        let key = dictionary_name_key(&name);
                        existing_track.composer_id =
                            still_named(existing_track.composer_id, &artist_names, |n| {
                                dictionary_name_key(n) == key
                            })
                            .unwrap_or_else(|| {
                                dict_id_for(
                                    &name,
                                    &mut artist_id_by_name,
                                    &mut all_artists,
                                    &mut next_artist_id,
                                    artist_row,
                                )
                            });
                    }
                    if let Some(ref wp) = track.waveform_path {
                        existing_track.anlz_path =
                            to_usb_relative_path(usb_root, wp).unwrap_or_else(|| wp.clone());
                    }
                    existing_track.title = track.title.clone();
                    existing_track.file_name = Some(content_file_name(&file_path));
                    existing_track.file_path = file_path.clone();
                }
                existing
            } else {
                // Resolve dictionary IDs
                let resolved_artist_name = if !track.artist.trim().is_empty() {
                    Some(track.artist.as_str())
                } else {
                    edb_artist_by_path.get(&path_key).map(String::as_str)
                };
                let artist_id = if let Some(artist_name) = resolved_artist_name {
                    let artist_key = dictionary_name_key(artist_name);
                    if let Some(existing) = artist_id_by_name.get(&artist_key).copied() {
                        existing
                    } else {
                        let new_id = next_artist_id;
                        next_artist_id += 1;
                        artist_id_by_name.insert(artist_key, new_id);
                        all_artists.push(PdbArtistRow {
                            id: new_id,
                            name: artist_name.to_string(),
                        });
                        new_id
                    }
                } else {
                    0
                };
                let album_id = track
                    .album
                    .as_deref()
                    .filter(|v| !v.trim().is_empty())
                    .or_else(|| edb_album_by_path.get(&path_key).map(String::as_str))
                    .map(|album| {
                        let album_key = dictionary_name_key(album);
                        if let Some(existing) = album_id_by_name.get(&album_key).copied() {
                            existing
                        } else {
                            let new_id = next_album_id;
                            next_album_id += 1;
                            album_id_by_name.insert(album_key, new_id);
                            all_albums.push(PdbAlbumRow {
                                id: new_id,
                                name: album.to_string(),
                                artist_id,
                            });
                            new_id
                        }
                    })
                    .unwrap_or(0);
                let key_id = track
                    .key
                    .as_deref()
                    .filter(|v| !v.trim().is_empty())
                    .map(|v| v.to_string())
                    .or_else(|| edb_key_by_path.get(&path_key).cloned())
                    .map(|key_name| {
                        let key_lookup = normalize_pdb_key_name(&key_name);
                        if let Some(existing) = resolve_key_id_by_name(&key_id_by_name, &key_name) {
                            existing
                        } else {
                            let new_id = next_key_id;
                            next_key_id += 1;
                            key_id_by_name.insert(key_lookup, new_id);
                            all_keys.push(PdbKeyRow {
                                id: new_id,
                                name: key_name.to_string(),
                            });
                            new_id
                        }
                    })
                    .unwrap_or(0);
                let genre_id = track
                    .genre
                    .as_deref()
                    .filter(|v| !v.trim().is_empty())
                    .map(|genre_name| {
                        let genre_key = dictionary_name_key(genre_name);
                        if let Some(existing) = genre_id_by_name.get(&genre_key).copied() {
                            existing
                        } else {
                            let new_id = next_genre_id;
                            next_genre_id += 1;
                            genre_id_by_name.insert(genre_key, new_id);
                            all_genres.push(crate::pdb_writer::PdbDictRow {
                                id: new_id,
                                name: genre_name.to_string(),
                            });
                            new_id
                        }
                    })
                    .unwrap_or(0);
                let artwork_id = track
                    .artwork_path
                    .as_deref()
                    .filter(|v| !v.trim().is_empty())
                    .map(|art_path| art_path.to_string())
                    .or_else(|| edb_artwork_by_path.get(&path_key).cloned())
                    .map(|art_path| {
                        let relative = to_usb_relative_path(usb_root, &art_path)
                            .unwrap_or_else(|| art_path.to_string());
                        let artwork_key = canonicalize_artwork_path_lookup(&relative);
                        if let Some(existing) = artwork_id_by_path.get(&artwork_key).copied() {
                            existing
                        } else {
                            let new_id = next_artwork_id;
                            next_artwork_id += 1;
                            artwork_id_by_path.insert(artwork_key, new_id);
                            all_artwork.push(PdbArtworkRow {
                                id: new_id,
                                path: relative,
                            });
                            new_id
                        }
                    })
                    .unwrap_or(0);

                let mut dict_id = |name: Option<String>, labels: bool| -> u32 {
                    match (name, labels) {
                        (None, _) => 0,
                        (Some(name), true) => dict_id_for(
                            &name,
                            &mut label_id_by_name,
                            &mut all_labels,
                            &mut next_label_id,
                            label_row,
                        ),
                        (Some(name), false) => dict_id_for(
                            &name,
                            &mut artist_id_by_name,
                            &mut all_artists,
                            &mut next_artist_id,
                            artist_row,
                        ),
                    }
                };
                let label_id = dict_id(named(&track.label), true);
                let remixer_id = dict_id(named(&track.remixer), false);
                let composer_id = dict_id(named(&track.composer), false);
                let track_id = next_track_id;
                next_track_id += 1;
                // waveform_path is already USB-relative (set by export.rs manifest builder)
                let anlz_path = track.waveform_path.clone().unwrap_or_default();
                let edb_identity = edb_identity_by_path.get(&path_key).copied();
                all_tracks.push(PdbTrackRowData {
                    composer_id,
                    label_id,
                    remixer_id,
                    // Bytes 2..4 are the page-local index_shift and are assigned
                    // when the row is placed into its final PDB page.
                    header_flags_u32: Some(0x0000_0024),
                    content_link: edb_identity
                        .and_then(|(cl, _, _, _)| cl)
                        .or_else(|| track.content_link.and_then(|v| u32::try_from(v).ok())),
                    sample_rate_hz: track.sample_rate_hz,
                    file_size_bytes: track.file_size_bytes.and_then(|v| u32::try_from(v).ok()),
                    master_content_id: edb_identity
                        .and_then(|(_, mci, _, _)| mci)
                        .or_else(|| track.master_content_id.and_then(|v| u32::try_from(v).ok())),
                    master_db_id: edb_identity
                        .and_then(|(_, _, mdb, _)| mdb)
                        .or_else(|| track.master_db_id.and_then(|v| u32::try_from(v).ok())),
                    id: track_id,
                    artist_id,
                    album_id,
                    artwork_id,
                    key_id,
                    genre_id,
                    bitrate_kbps: track.bitrate_kbps,
                    track_number: track.track_number,
                    bpm: track.bpm,
                    release_year,
                    bit_depth: edb_identity
                        .and_then(|(_, _, _, bd)| bd)
                        .or_else(|| track.bit_depth.map(u16::from)),
                    duration_seconds: track
                        .duration_ms
                        .map(|ms| duration_ms_to_seconds(ms) as u32),
                    file_type: track.file_type.and_then(|v| u16::try_from(v).ok()),
                    isrc: track.isrc.clone(),
                    // A track carried over from the USB onto a stick in
                    // rekordbox's shape gets its collection date in slot 10;
                    // otherwise both slots hold the date it reached the USB.
                    date_added: (!track.from_library && pdb_keeps_collection_dates)
                        .then(|| normalize_export_date(track.date_created.as_deref()))
                        .flatten()
                        .or_else(|| date_added.clone())
                        .or_else(|| Some(export_date_added.clone())),
                    analyze_date: date_added
                        .clone()
                        .or_else(|| Some(export_date_added.clone())),
                    release_date: release_date.clone(),
                    dj_comment: track.comment.clone(),
                    file_name: Some(content_file_name(&track.exported_path)),
                    publish_track_info_on: Some(true),
                    autoload_hotcues_on: Some(true),
                    color_id: track.color_id.and_then(|v| u8::try_from(v).ok()),
                    rating: track.rating.and_then(|v| u8::try_from(v).ok()),
                    title: track.title.clone(),
                    anlz_path,
                    file_path: file_path.clone(),
                });
                track_index_by_id.insert(track_id, all_tracks.len() - 1);
                track_id_by_path.insert(path_key, track_id);
                track_id
            };

            if let Some(track_row) = track_index_by_id
                .get(&pdb_track_id)
                .and_then(|&idx| all_tracks.get(idx))
            {
                desired_manifest_track_rows.insert(pdb_track_id, track_row.clone());
            }

            // Add playlist entry
            if tracks_only {
                continue;
            }
            if !mirror_playlist_entries
                && existing_playlist_pdb_id.is_some()
                && existing_playlist_track_ids.contains(&pdb_track_id)
            {
                continue;
            }
            let entry_index = if mirror_playlist_entries {
                (idx as u32) + 1
            } else {
                let current = next_entry_index;
                next_entry_index += 1;
                current
            };
            all_playlist_entries.push(PdbPlaylistEntryRow {
                entry_index,
                track_id: pdb_track_id,
                playlist_id: playlist_pdb_id,
            });
        }
    }

    // ── Build PdbData and write ─────────────────────────────────────────
    let pdb_data = PdbData {
        tracks: all_tracks,
        artists: all_artists,
        albums: all_albums,
        genres: all_genres,
        labels: all_labels,
        keys: all_keys,
        colors: crate::pdb_writer::standard_colors(),
        artwork: all_artwork,
        playlist_tree: all_playlist_tree,
        playlist_entries: all_playlist_entries,
        // PDB t16 (the player menu definition) is preserved byte-stable from the
        // source stick when one exists. Earlier we overwrote it with our
        // 10-row default which broke newer-player acceptance for sticks that
        // started with the standard 27-row t16. Only on a true
        // fresh init (no existing PDB on disk) do we fall back to the
        // default. User-driven menu edits go through the Menu Editor
        // which patches t16 in place — those edits also survive here.
        columns_raw_rows: existing_pdb_bytes_before
            .as_deref()
            .and_then(preserve_existing_t16_rows)
            .unwrap_or_else(crate::pdb_writer::standard_columns_raw),
        history_playlists: if let Some(ref parsed) = existing {
            parsed
                .history_playlists
                .iter()
                .filter(|h| h.source_table == 17)
                .map(|h| crate::pdb_writer::PdbDictRow {
                    id: h.id,
                    name: h.name.clone(),
                })
                .collect()
        } else {
            Vec::new()
        },
        history_entries: if let Some(ref parsed) = existing {
            parsed
                .history_entries
                .iter()
                .filter(|h| h.source_table == 18)
                .cloned()
                .collect()
        } else {
            Vec::new()
        },
        // The PDB writers derive t19's runtime rows from these; see
        // `t19_ring_rows`.
        history_raw_rows: existing
            .as_ref()
            .map(|parsed| parsed.history_raw_rows_bytes.clone())
            .unwrap_or_default(),
        t19_property,
        profile,
    };

    // Topology-locked additive dispatch.
    //
    // Any existing PDB, including the initialize_usb template, must be patched
    // in place. Rebuilding and reshaping populated PDBs has produced player hardware
    // freezes and player "database corrupted" failures on real hardware.
    let pdb_write_mode = std::env::var("EXPORTER_PDB_WRITE_MODE")
        .ok()
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_else(|| "auto".to_string());
    if let Some(before) = existing_pdb_bytes_before.as_deref() {
        if pdb_write_mode == "fresh" {
            return Err(BackendError::Internal(
                "PDB export blocked: EXPORTER_PDB_WRITE_MODE=fresh is unsafe for existing PDBs"
                    .into(),
            ));
        }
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
        match crate::pdb_writer::try_write_pdb_additive_in_place(
            before,
            &pdb_data,
            desired_t08,
            4096,
        )? {
            Some((mut additive_bytes, summary)) => {
                let duplicate_entries_removed = if remove_duplicate_entries {
                    crate::pdb_writer::remove_duplicate_playlist_entries_inplace(
                        &mut additive_bytes,
                    )
                } else {
                    0
                };
                validate_topology_locked_export_bytes(before, &additive_bytes)?;
                return Ok(PdbBuild {
                    before: before.to_vec(),
                    bytes: additive_bytes,
                    inserted_tracks: summary.new_tracks,
                    changed_tracks: summary.changed_tracks,
                    inserted_playlists: summary.new_playlist_tree,
                    duplicate_entries_removed,
                });
            }
            None => {
                return Err(BackendError::Internal(
                    "PDB export blocked: topology-locked additive writer declined this change; \
                     refusing unsafe fresh rebuild"
                        .into(),
                ));
            }
        }
    }

    // No existing PDB on disk. initialize_usb must be called before export_to_usb.
    // The topology-locked additive writer is the only supported export path.
    //
    // This line is only reached if a caller skips initialize_usb entirely; all
    // production and test paths call initialize_usb first.
    Err(BackendError::Internal(
        "PDB export requires an initialized USB: call initialize_usb before export_to_usb".into(),
    ))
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
