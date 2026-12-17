//! eDB coverage helpers: indexed paths, strict raw coverage, ratings, history rows.

use super::*;

/// Audio paths the eDB `content` table indexes, as written (`path`, or
/// `FolderPath` + `FileNameL` in older schemas). Match them with
/// `usb_path_key`.
pub(crate) fn collect_edb_audio_paths(conn: &rusqlite::Connection) -> Vec<String> {
    crate::edb::read_content_audio_paths(conn).unwrap_or_else(|err| {
        logging::debug(
            "usb-diagnostics",
            format!("eDB content path query failed: {err}"),
        );
        Vec::new()
    })
}

/// Playlist tracks whose star rating or colour differs between the eDB and
/// their PDB row (bytes 89/88), counted once per track.
#[derive(Debug, Default, Clone)]
pub(crate) struct RatingColourParity {
    pub(super) mismatched_tracks: usize,
    pub(super) rating_mismatches: usize,
    pub(super) colour_mismatches: usize,
    /// `usb_path_key`s of the mismatched tracks.
    pub(super) mismatched_paths: HashSet<String>,
}

pub(super) fn compare_rating_colour(
    conn: &rusqlite::Connection,
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_playlists: &HashMap<String, ExportDbPlaylist>,
) -> RatingColourParity {
    let pdb_by_path = parsed
        .tracks
        .iter()
        .map(|t| (usb_path_key(&t.track_file_path), (t.rating, t.color_id)))
        .collect::<HashMap<_, _>>();
    let playlist_paths = edb_playlists
        .values()
        .flat_map(|playlist| playlist.tracks.iter())
        .map(|track| usb_path_key(track.identity_path()))
        .collect::<HashSet<_>>();
    let mut out = RatingColourParity::default();
    for (path, edb) in crate::edb::read_rating_colour_by_path(conn) {
        let key = usb_path_key(&path);
        if !playlist_paths.contains(&key) {
            continue;
        }
        let Some(&(pdb_rating, pdb_colour)) = pdb_by_path.get(&key) else {
            continue; // a track missing from the PDB is the membership check's
        };
        let rating_differs = edb.rating != pdb_rating;
        let colour_differs = edb.color_id != pdb_colour;
        out.rating_mismatches += usize::from(rating_differs);
        out.colour_mismatches += usize::from(colour_differs);
        if rating_differs || colour_differs {
            out.mismatched_tracks += 1;
            out.mismatched_paths.insert(key);
        }
    }
    out
}

/// Playlist tracks whose other synced fields (`note_field_differences`)
/// differ between the eDB and their PDB row. Reported as notes only.
#[derive(Debug, Default, Clone)]
pub(crate) struct FieldNoteParity {
    pub(super) mismatched_tracks: usize,
    /// Tracks per differing field.
    pub(super) by_field: std::collections::BTreeMap<&'static str, usize>,
    /// `usb_path_key`s of the mismatched tracks.
    pub(super) mismatched_paths: HashSet<String>,
}

pub(super) fn compare_note_fields(
    conn: &rusqlite::Connection,
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_playlists: &HashMap<String, ExportDbPlaylist>,
) -> FieldNoteParity {
    // A file can have a PDB row per rekordbox library, or per version of
    // the file written to one path: an eDB row compares with the PDB row of
    // the same version (the same analysis file), else the newest. Ids never
    // pair rows across the databases: rekordbox numbers each on its own.
    let mut pdb_by_path = HashMap::<String, Vec<&crate::pdb::reader::PdbTrackRow>>::new();
    for t in &parsed.tracks {
        pdb_by_path
            .entry(usb_path_key(&t.track_file_path))
            .or_default()
            .push(t);
    }
    for rows in pdb_by_path.values_mut() {
        rows.sort_by_key(|t| std::cmp::Reverse(t.id));
    }

    let playlist_paths = edb_playlists
        .values()
        .flat_map(|playlist| playlist.tracks.iter())
        .map(|track| usb_path_key(track.identity_path()))
        .collect::<HashSet<_>>();
    let mut out = FieldNoteParity::default();
    let rows = crate::service::export_helpers::read_edb_content_fields(conn).unwrap_or_default();
    for edb in rows.values() {
        let Some(path) = edb.path.as_deref() else {
            continue;
        };
        let key = usb_path_key(path);
        if !playlist_paths.contains(&key) {
            continue;
        }
        let Some(pdb_rows) = pdb_by_path.get(&key) else {
            continue; // a track missing from the PDB is the membership check's
        };
        let analysis = edb.analysis_path.as_deref().map(usb_path_key);
        let Some(pdb) = pdb_rows
            .iter()
            .copied()
            .find(|t| {
                analysis
                    .as_deref()
                    .is_some_and(|a| !a.is_empty() && usb_path_key(&t.anlz_path) == a)
            })
            .or_else(|| pdb_rows.first().copied())
        else {
            continue;
        };
        let fields =
            crate::service::export_helpers::field_table::note_field_differences(edb, pdb, parsed);
        if fields.is_empty() {
            continue;
        }
        for field in fields {
            *out.by_field.entry(field).or_default() += 1;
        }
        if out.mismatched_paths.insert(key) {
            out.mismatched_tracks += 1;
        }
    }
    out
}

/// Count PDB history playlists/entries that look like real rekordbox-recorded
/// sessions, excluding the blank template/seed rows every fresh or
/// never-played export ships in t17/t18 (see `is_named_history_playlist`).
pub(super) fn count_named_history_rows(
    playlists: &[crate::pdb::reader::PdbHistoryPlaylistRow],
    entries: &[crate::pdb::reader::PdbHistoryEntryRow],
) -> (usize, usize) {
    let named_history_ids = playlists
        .iter()
        .filter(|row| is_named_history_playlist(&row.name))
        .map(|row| row.id)
        .collect::<HashSet<_>>();
    let hp = named_history_ids.len();
    let he = entries
        .iter()
        .filter(|row| named_history_ids.contains(&row.playlist_id))
        .count();
    (hp, he)
}
