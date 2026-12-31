//! Strict parity upgrade: collect both USB databases, merge them into the
//! export writers' input, and let the writers write both once.
//!
//! The repair reads and merges; it writes nothing itself. Every row it
//! changes goes through the export writers (`write_edb_playlists_in_tx`,
//! `build_pdb_for_playlists`), which write only what differs.
//!
//! When the USB has only one of the two databases, collecting first stages
//! the missing one as `initialize_usb` would create it, so the merge and
//! the writers rebuild it from the other.

use super::*;
use crate::service::export_helpers::{
    EdbContentFields, is_placeholder_date, read_edb_content_fields, usb_path_key,
};

#[derive(Debug, Default, Clone)]
pub(super) struct StrictParityUpgradeApplyResult {
    pub(super) merged_playlists: usize,
    pub(super) edb_playlists_written: usize,
    pub(super) duplicate_entries_removed: usize,
    /// Top-level eDB copies of playlists in folders, removed (see
    /// [`flattened_edb_copies`]).
    pub(super) flattened_copies_removed: usize,
    /// Rows removed for playlists merged into another of the same folder
    /// and name (ignoring case and punctuation), in both databases.
    pub(super) same_name_playlists_merged: usize,
    pub(super) edb_rows_inserted: usize,
    pub(super) edb_rows_updated: usize,
    pub(super) pdb_tracks_inserted: usize,
    pub(super) pdb_tracks_changed: usize,
    pub(super) pdb_playlists_inserted: usize,
    /// The database the collect phase created because the USB lacked it.
    pub(super) rebuilt_database: Option<staging::DbKind>,
    /// Play history sessions copied into the rebuilt database.
    pub(super) history_sessions_synced: usize,
    /// Played tracks copied into the rebuilt database.
    pub(super) played_tracks_copied: usize,
    /// Empty folders written into the database that lacked them
    /// (`folders_in_one_database`).
    pub(super) folders_added: usize,
}

/// The database to rebuild from the other: the one the stick lacks while
/// the other is there. `None` when it has both or neither.
pub(super) fn missing_database(usb_root: &std::path::Path) -> Option<staging::DbKind> {
    staging::UsbDatabases::present(usb_root)
        .ok()
        .flatten()
        .and_then(|databases| databases.missing())
}

/// Rebuilds the database the stick lacks from the one it has, in `session`:
/// the strict parity repair's rebuild, the one entry point every flow that
/// needs both databases takes. `None` when the stick has both (or neither).
/// The session writes it back on commit.
pub(crate) fn rebuild_missing_database(
    session: &mut staging::UsbWriteSession<'_>,
) -> BackendResult<Option<staging::DbKind>> {
    let Some(missing) = missing_database(session.usb_root()) else {
        return Ok(None);
    };
    // The merge also writes the database the stick has.
    session.will_write(match missing {
        staging::DbKind::Pdb => staging::DbKind::Edb,
        staging::DbKind::Edb => staging::DbKind::Pdb,
    })?;
    let usb_root = session.usb_root().to_path_buf();
    run_strict_parity_upgrade(&usb_root, None, Some(session), true)
        .map(|result| result.rebuilt_database)
}

pub(super) fn edb_track_analysis_key(track: &crate::models::UsbTrack) -> String {
    usb_path_key(track.usb_analysis_path_any().unwrap_or_default())
}

pub(crate) fn playlist_requires_strict_upgrade(detail: &UsbParityPlaylistDetail) -> bool {
    if std::env::var_os("DEBUG_PARITY").is_some() {
        eprintln!("DETAIL {:?}", detail);
    }
    !matches!(detail.status, DiagStatus::Pass)
        || detail.only_in_pdb > 0
        || detail.only_in_edb > 0
        || detail.order_mismatch
        || detail.path_mismatch_tracks > 0
        || detail.dictionary_id_issue_tracks > 0
        || detail.pdb_duplicate_entries > 0
        || detail.pdb_missing_core_metadata > 0
        || detail.artwork_mismatch_tracks > 0
        || detail.rating_colour_mismatch_tracks > 0
        // Notes don't fail parity, but the merge is what makes them agree.
        || detail.field_note_tracks > 0
        // Same-named playlists in one folder are merged into the first.
        || detail.same_name_copies > 0
        || !detail.playlist_in_both
        || !detail.sort_order_match
}

/// The order the repair merges playlists in, by path key
/// ([`PlaylistPath::key`]): the PDB's playlists by sort order, then those
/// only the eDB has, by the eDB's.
///
/// [`PlaylistPath::key`]: crate::usb_playlist_path::PlaylistPath::key
pub(super) fn strict_repair_ordered_playlist_keys(
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_playlists: Option<&HashMap<String, ExportDbPlaylist>>,
) -> Vec<String> {
    let tree = crate::usb_playlist_path::PlaylistTree::new(&parsed.playlist_tree);
    let mut pdb_leaves = parsed
        .playlist_tree
        .iter()
        .filter(|row| !row.is_folder)
        .collect::<Vec<_>>();
    pdb_leaves.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut edb = edb_playlists
        .map(|playlists| playlists.values().collect::<Vec<_>>())
        .unwrap_or_default();
    edb.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.playlist_id.cmp(&b.playlist_id))
            .then_with(|| a.path.display().cmp(&b.path.display()))
    });
    let mut seen = HashSet::<String>::new();
    pdb_leaves
        .into_iter()
        .map(|leaf| tree.path(leaf).key())
        .chain(edb.into_iter().map(|playlist| playlist.path.key()))
        .filter(|key| seen.insert(key.clone()))
        .collect()
}

/// The eDB's playlists (not folders): `(playlist_id, path key)`.
fn edb_playlist_keys(tx: &rusqlite::Transaction<'_>) -> BackendResult<Vec<(i64, String)>> {
    let rows = crate::edb::read_edb_playlist_tree(tx)?;
    let tree = crate::usb_playlist_path::PlaylistTree::new(&rows);
    Ok(rows
        .iter()
        .filter(|row| !row.is_folder)
        .map(|row| (i64::from(row.id), tree.path(row).key()))
        .collect())
}

/// Writes a USB playlist's track order to the eDB, in the caller's
/// transaction: each eDB playlist whose path key is in `names` gets its
/// own `playlist_content` rows put in `order` (`order_rows` with a caller-
/// supplied occurrence-specific key), renumbered from the playlist's lowest
/// `sequenceNo`. Matching by media path plus occurrence, not by a database
/// row id, lets one pending order order the eDB's rows and the PDB's alike,
/// including repeated tracks. Returns the rows updated.
pub(crate) fn write_edb_playlist_track_order(
    tx: &rusqlite::Transaction<'_>,
    names: &HashSet<String>,
    order_rows: impl Fn(&mut Vec<(i64, i64, String)>),
) -> BackendResult<usize> {
    if names.is_empty()
        || !table_exists(tx, "playlist")
        || !table_exists(tx, "playlist_content")
        || !table_exists(tx, "content")
    {
        return Ok(0);
    }
    let mut updated = 0usize;
    for (playlist_id, key) in edb_playlist_keys(tx)? {
        if !names.contains(&key) {
            continue;
        }
        // (rowid, sequenceNo, path), in the eDB's current order.
        let mut rows = crate::edb::read_playlist_entries(tx, playlist_id)?;
        let Some(base) = rows.iter().map(|(_, sequence, _)| *sequence).min() else {
            continue;
        };
        order_rows(&mut rows);
        for ((rowid, sequence, _), new_sequence) in rows.iter().zip(base..) {
            if *sequence != new_sequence {
                updated += crate::edb::set_playlist_entry_sequence(tx, *rowid, new_sequence)?;
            }
        }
    }
    Ok(updated)
}

/// What a strict-parity upgrade changed: one line for the repair outcome and the preview card.
pub(super) fn strict_parity_summary(result: &StrictParityUpgradeApplyResult) -> crate::i18n::Text {
    use crate::i18n::tr;
    let summary = tr::repair_strict_parity_summary(
        result.merged_playlists,
        result.edb_rows_inserted,
        result.edb_rows_updated,
        result.pdb_tracks_inserted,
        result.pdb_tracks_changed,
        result.pdb_playlists_inserted,
        result.duplicate_entries_removed,
    );
    let summary = match result.flattened_copies_removed {
        0 => summary,
        count => tr::repair_strict_parity_flattened_copies(count, summary),
    };
    let summary = match result.folders_added {
        0 => summary,
        count => tr::repair_strict_parity_folders_added(count, summary),
    };
    let summary = match result.same_name_playlists_merged {
        0 => summary,
        count => tr::repair_strict_parity_same_name_merged(count, summary),
    };
    let summary = match result.played_tracks_copied {
        0 => summary,
        count => tr::repair_strict_parity_played_tracks(count, summary),
    };
    let summary = match result.history_sessions_synced {
        0 => summary,
        count => tr::repair_strict_parity_history_synced(count, summary),
    };
    match result.rebuilt_database {
        Some(staging::DbKind::Pdb) => tr::repair_strict_parity_rebuilt_pdb(summary),
        Some(staging::DbKind::Edb) => tr::repair_strict_parity_rebuilt_edb(summary),
        None => summary,
    }
}

/// The eDB's top-level playlists that are flattened copies of PDB playlists
/// in folders, as earlier app versions' repair wrote them (it put every
/// playlist at the top level and merged same-named ones): an eDB playlist at
/// the top level that the PDB doesn't have there, while the PDB has
/// playlists of its name inside folders that the eDB doesn't have. Keyed by
/// path key; the PDB's playlists, in their folders, replace them.
// TODO(1.0.0): only earlier app versions wrote these; remove with the other
// old-writer repairs.
pub(super) fn flattened_edb_copies(
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_playlists: Option<&HashMap<String, ExportDbPlaylist>>,
) -> HashMap<String, String> {
    let Some(edb_playlists) = edb_playlists else {
        return HashMap::new();
    };
    let edb_keys: HashSet<String> = edb_playlists
        .values()
        .map(|playlist| playlist.path.key())
        .collect();
    let tree = crate::usb_playlist_path::PlaylistTree::new(&parsed.playlist_tree);
    let mut pdb_keys = HashSet::<String>::new();
    let mut names_only_in_pdb_folders = HashSet::<String>::new();
    for leaf in parsed.playlist_tree.iter().filter(|row| !row.is_folder) {
        let path = tree.path(leaf);
        let key = path.key();
        if !path.folders.is_empty() && !edb_keys.contains(&key) {
            names_only_in_pdb_folders
                .insert(crate::usb_playlist_path::playlist_path_key(&path.name));
        }
        pdb_keys.insert(key);
    }
    edb_playlists
        .values()
        .filter(|playlist| {
            playlist.path.folders.is_empty()
                && !pdb_keys.contains(&playlist.path.key())
                && names_only_in_pdb_folders.contains(&crate::usb_playlist_path::playlist_path_key(
                    &playlist.path.name,
                ))
        })
        .map(|playlist| (playlist.path.key(), playlist.path.name.clone()))
        .collect()
}

/// The first non-empty of the eDB's and the PDB's text.
fn merged_text(edb: Option<&str>, pdb: Option<&str>) -> Option<String> {
    [edb, pdb]
        .into_iter()
        .flatten()
        .find(|v| !v.trim().is_empty())
        .map(str::to_string)
}

/// The first of the eDB's and the PDB's number that is set (non-zero: 0
/// means "unknown" for these fields on both sides).
fn merged_number(edb: Option<i64>, pdb: Option<i64>) -> Option<i64> {
    [edb, pdb].into_iter().flatten().find(|v| *v > 0)
}

/// [`merged_number`], but a 0 either side holds stays 0 rather than
/// unknown: for a field whose eDB writer fills in a non-zero default for
/// unknown (`bitDepth`: 16), so a track rekordbox gave 0 keeps it in both
/// databases.
fn merged_number_keeping_zero(edb: Option<i64>, pdb: Option<i64>) -> Option<i64> {
    merged_number(edb, pdb).or_else(|| [edb, pdb].into_iter().flatten().find(|v| *v == 0))
}

/// A release date as `YYYY-MM-DD` when `raw` holds one: already in that
/// form, or with its digits run together (`20150316`, which rekordbox can
/// write as `20150316-01-01` -- and the PDB's 10-character field then cuts
/// to `20150316-0`).
fn normalized_release_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let valid = |y: &str, m: &str, d: &str| {
        chrono::NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
            .map(|date| date.format("%Y-%m-%d").to_string())
    };
    let digits =
        |r: std::ops::Range<usize>| raw.get(r).filter(|s| s.bytes().all(|b| b.is_ascii_digit()));
    if raw.get(4..5) == Some("-") && raw.get(7..8) == Some("-") {
        return valid(digits(0..4)?, digits(5..7)?, digits(8..10)?);
    }
    valid(digits(0..4)?, digits(4..6)?, digits(6..8)?)
}

/// The track's release date: the first of the eDB's and the PDB's that reads
/// as a date (normalized, see [`normalized_release_date`]), else the first
/// non-empty one as it is.
fn merged_release_date(edb: Option<&str>, pdb: Option<&str>) -> Option<String> {
    [edb, pdb]
        .into_iter()
        .flatten()
        .find_map(normalized_release_date)
        .or_else(|| merged_text(edb, pdb))
}

/// The name a track without a title on either side gets: its file name
/// without the extension.
fn title_from_path(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.trim().is_empty() => stem.to_string(),
        _ => name.to_string(),
    }
}

/// Every row the two databases hold for one audio file, newest first (eDB
/// by `content_id`, PDB by id). A USB exported from several rekordbox
/// libraries has a row per library for one file.
#[derive(Default)]
pub(super) struct FileRows<'a> {
    edb: Vec<&'a EdbContentFields>,
    pdb: Vec<&'a crate::pdb::reader::PdbTrackRow>,
}

/// [`FileRows`] of every audio file, by its exact path
/// (`exact_track_path_identity`); [`FilesByPath::get`] falls back to the
/// path ignoring case when no file has the exact one.
struct FilesByPath<'a> {
    exact: HashMap<String, FileRows<'a>>,
    /// `usb_path_key` key -> the exact paths under it.
    folded: HashMap<String, Vec<String>>,
}

impl<'a> FilesByPath<'a> {
    fn new(
        parsed: &'a crate::pdb::reader::ParsedPdb,
        edb_rows: &'a HashMap<i64, EdbContentFields>,
    ) -> Self {
        let mut exact = HashMap::<String, FileRows<'a>>::new();
        for row in edb_rows.values() {
            if let Some(path) = row.path.as_deref() {
                let key = crate::service::diagnostics::normalize_contents_path(path);
                if !key.is_empty() {
                    exact.entry(key).or_default().edb.push(row);
                }
            }
        }
        for track in &parsed.tracks {
            let key = crate::service::diagnostics::normalize_contents_path(&track.track_file_path);
            if !key.is_empty() {
                exact.entry(key).or_default().pdb.push(track);
            }
        }
        let mut folded = HashMap::<String, Vec<String>>::new();
        for (key, rows) in &mut exact {
            rows.edb.sort_by_key(|r| std::cmp::Reverse(r.content_id));
            rows.pdb.sort_by_key(|t| std::cmp::Reverse(t.id));
            folded
                .entry(usb_path_key(key))
                .or_default()
                .push(key.clone());
        }
        Self { exact, folded }
    }

    /// The rows of the file at `path`: the exact path's, else the one file
    /// whose path matches ignoring case (none when several do).
    fn get(&self, path: &str) -> Option<&FileRows<'a>> {
        self.exact
            .get(&crate::service::diagnostics::normalize_contents_path(path))
            .or_else(|| match self.folded.get(&usb_path_key(path))?.as_slice() {
                [only] => self.exact.get(only),
                _ => None,
            })
    }
}

/// One track as the repair hands it to the writers: per field, a non-empty
/// eDB value wins, else the PDB's. A side without a value never blanks the
/// other. Three fields are fixed up: a release date reads as `YYYY-MM-DD`
/// where it can ([`merged_release_date`]), a release year neither side has
/// comes from that date, and a track neither side names gets its file name
/// as its title. The release year and date never stay empty while another
/// row of the same audio file (`file`, newest first) has one. Nothing else
/// is derived, except two dates: the date added of a track
/// neither side has one for (today, the date the PDB writer would give a new
/// row; carried on the track so both writers store the same date in one
/// pass), and the creation date of a track whose eDB row has none (the audio
/// file's date on the USB, else its date added). A 1970-01-01 placeholder
/// date on either side counts as none ([`is_placeholder_date`]).
pub(super) fn merged_manifest_track(
    usb_root: &std::path::Path,
    edb: Option<&EdbContentFields>,
    pdb: Option<&crate::pdb::reader::PdbTrackRow>,
    file: Option<&FileRows<'_>>,
    parsed: &crate::pdb::reader::ParsedPdb,
    position: usize,
) -> ExportManifestTrack {
    fn pdb_name(map: &HashMap<u32, String>, id: Option<u32>) -> Option<&str> {
        id.filter(|id| *id != 0)
            .and_then(|id| map.get(&id))
            .map(String::as_str)
    }
    let e = |f: fn(&EdbContentFields) -> Option<&str>| edb.and_then(f);
    let en = |f: fn(&EdbContentFields) -> Option<i64>| edb.and_then(f);
    let p_text = |f: fn(&crate::pdb::reader::PdbTrackRow) -> Option<&str>| pdb.and_then(f);
    let p_num = |f: fn(&crate::pdb::reader::PdbTrackRow) -> Option<i64>| pdb.and_then(f);

    let exported_path = merged_text(
        e(|r| r.path.as_deref()),
        p_text(|t| Some(t.track_file_path.as_str())),
    )
    .unwrap_or_default();
    // The PDB's slot 15 holds rekordbox's dateAdded; the app writes the same
    // date to slot 10 too, which is all an older row may have.
    let date_added = merged_text(
        e(|r| r.date_added.as_deref()),
        p_text(|t| t.analyze_date.as_deref())
            .filter(|d| !is_placeholder_date(d))
            .or_else(|| p_text(|t| t.date_added.as_deref()).filter(|d| !is_placeholder_date(d))),
    )
    .or_else(|| Some(crate::utils::local_today()));
    let date_created = match edb.and_then(|row| row.date_created.clone()) {
        Some(date) => Some(date),
        None => {
            let on_usb = usb_root.join(exported_path.trim_start_matches('/'));
            std::fs::metadata(&on_usb)
                .and_then(|m| m.modified())
                .ok()
                .map(|t| {
                    chrono::DateTime::<chrono::Local>::from(t)
                        .format("%Y-%m-%d")
                        .to_string()
                })
                .or_else(|| date_added.clone())
        }
    };
    // The eDB's rating and colour win whenever it has the track (0 is a
    // rating); the PDB's only fill a track the eDB lacks.
    let rating = match edb {
        Some(row) => row.rating,
        None => pdb.map(|t| i64::from(t.rating)),
    }
    .and_then(|v| u32::try_from(v).ok());
    let color_id = match edb {
        Some(row) => row.color_id,
        None => pdb.map(|t| i64::from(t.color_id)),
    }
    .and_then(|v| u32::try_from(v).ok());
    let to_u32 = |v: Option<i64>| v.and_then(|v| u32::try_from(v).ok());
    let file_edb = file.map(|f| f.edb.as_slice()).unwrap_or_default();
    let file_pdb = file.map(|f| f.pdb.as_slice()).unwrap_or_default();
    let release_date = merged_release_date(
        e(|r| r.release_date.as_deref()),
        p_text(|t| t.release_date.as_deref()),
    )
    .or_else(|| {
        file_edb
            .iter()
            .map(|r| r.release_date.as_deref())
            .chain(file_pdb.iter().map(|t| t.release_date.as_deref()))
            .find_map(|d| merged_release_date(d, None))
    });
    let file_release_year = || {
        file_edb
            .iter()
            .map(|r| r.release_year)
            .chain(file_pdb.iter().map(|t| t.release_year.map(i64::from)))
            .find_map(|y| merged_number(y, None))
    };

    ExportManifestTrack {
        id: match (edb, pdb) {
            (Some(row), _) => format!("edb-{}", row.content_id),
            (None, Some(t)) => format!("pdb-{}", t.id),
            (None, None) => format!("merged-{position}"),
        },
        master_db_id: merged_number(
            en(|r| r.master_db_id),
            p_num(|t| t.master_db_id.map(i64::from)),
        ),
        master_content_id: merged_number(
            en(|r| r.master_content_id),
            p_num(|t| t.master_content_id.map(i64::from)),
        ),
        content_link: merged_number(
            en(|r| r.content_link),
            p_num(|t| t.content_link.map(i64::from)),
        ),
        position,
        track_number: to_u32(merged_number(
            en(|r| r.track_no),
            p_num(|t| Some(i64::from(t.track_number))),
        )),
        title: merged_text(
            e(|r| r.title.as_deref()),
            p_text(|t| Some(t.title.as_str())),
        )
        .unwrap_or_else(|| title_from_path(&exported_path)),
        artist: merged_text(
            e(|r| r.artist.as_deref()),
            pdb_name(&parsed.artists, pdb.map(|t| t.artist_id)),
        )
        .unwrap_or_default(),
        album: merged_text(
            e(|r| r.album.as_deref()),
            pdb_name(&parsed.albums, pdb.map(|t| t.album_id)),
        ),
        bpm: merged_number(en(|r| r.bpmx100), p_num(|t| Some(i64::from(t.tempo_x100))))
            .map(|v| v as f64 / 100.0),
        key: merged_text(
            e(|r| r.key.as_deref()),
            pdb_name(&parsed.keys, pdb.map(|t| t.key_id)),
        ),
        source_path: exported_path.clone(),
        exported_path,
        file_timestamp_at: None,
        file_size_bytes: merged_number(
            en(|r| r.file_size),
            p_num(|t| t.file_size_bytes.map(i64::from)),
        ),
        sample_rate_hz: to_u32(merged_number(
            en(|r| r.sampling_rate),
            p_num(|t| t.sample_rate_hz.map(i64::from)),
        )),
        // The PDB always holds a bit depth; its reader gives 0 as none.
        bit_depth: merged_number_keeping_zero(
            en(|r| r.bit_depth),
            p_num(|t| Some(i64::from(t.bit_depth.unwrap_or(0)))),
        )
        .and_then(|v| u8::try_from(v).ok()),
        bitrate_kbps: to_u32(merged_number(
            en(|r| r.bitrate),
            p_num(|t| t.bitrate_kbps.map(i64::from)),
        )),
        disc_number: to_u32(merged_number(en(|r| r.disc_no), None)),
        subtitle: None,
        comment: merged_text(
            e(|r| r.comment.as_deref()),
            p_text(|t| t.dj_comment.as_deref()),
        ),
        title_for_search: None,
        kuvo_delivery_comment: None,
        dj_play_count: None,
        rating,
        color_id,
        artist_id_lyricist: None,
        artist_id_original_artist: None,
        artist_id_remixer: None,
        artist_id_composer: None,
        genre_id: None,
        genre: merged_text(
            e(|r| r.genre.as_deref()),
            pdb_name(&parsed.genres, pdb.map(|t| t.genre_id)),
        ),
        label_id: None,
        isrc: merged_text(e(|r| r.isrc.as_deref()), p_text(|t| t.isrc.as_deref())),
        release_year: to_u32(merged_number(
            en(|r| r.release_year),
            p_num(|t| t.release_year.map(i64::from)),
        ))
        .or_else(|| to_u32(file_release_year()))
        .or_else(|| {
            release_date
                .as_deref()
                .and_then(normalized_release_date)
                .and_then(|d| d[..4].parse().ok())
        }),
        release_date,
        recorded_date: None,
        file_type: merged_number(en(|r| r.file_type), p_num(|t| t.file_type.map(i64::from))),
        owns_exported_media: false,
        owns_artwork: false,
        owns_waveform: false,
        artwork_path: merged_text(
            e(|r| r.artwork_path.as_deref()),
            pdb_name(&parsed.artworks, pdb.map(|t| t.artwork_id)),
        ),
        waveform_path: merged_text(
            e(|r| r.analysis_path.as_deref()),
            p_text(|t| Some(t.anlz_path.as_str())),
        ),
        duration_ms: merged_number(
            en(|r| r.length),
            p_num(|t| t.duration_seconds.map(i64::from)),
        )
        .and_then(|secs| u64::try_from(secs).ok())
        .map(|secs| secs * 1000),
        first_beat_ms: None,
        cues: Vec::new(),
        date_added,
        date_created,
        label: merged_text(
            e(|r| r.label.as_deref()),
            pdb_name(&parsed.labels, pdb.map(|t| t.label_id)),
        ),
        remixer: merged_text(
            e(|r| r.remixer.as_deref()),
            pdb_name(&parsed.artists, pdb.map(|t| t.remixer_id)),
        ),
        composer: merged_text(
            e(|r| r.composer.as_deref()),
            pdb_name(&parsed.artists, pdb.map(|t| t.composer_id)),
        ),
        from_library: false,
        pdb_track_id: pdb.map(|t| t.id),
        edb_content_id: edb.map(|row| row.content_id),
    }
}

/// A playlist the repair merged: its PDB identity, its folders and its
/// members in order (the eDB's first, then members only the PDB has).
pub(super) struct MergedPlaylist {
    /// Its own name, without folders.
    pub(super) name: String,
    /// The PDB playlist row it is written into, when the PDB has it.
    pdb_row_id: Option<u32>,
    playlist_id: u32,
    sort_order: u32,
    /// The folders it sits in, outermost first: the PDB's, or the eDB's
    /// for a playlist only the eDB has.
    folders: Vec<crate::pdb::reader::PdbPlaylistTreeRow>,
    pub(super) tracks: Vec<ExportManifestTrack>,
    /// Playlists of the same folder and name (ignoring case and
    /// punctuation) merged into this one, removed after the write: PDB
    /// playlist ids and eDB playlist ids.
    absorbed_pdb: Vec<u32>,
    absorbed_edb: Vec<i64>,
}

/// Merge both databases' playlists (all of them, or those whose path key is
/// in `target_keys`), matched by path ([`PlaylistPath::key`]) so same-named
/// playlists in different folders stay apart: membership is the union,
/// PDB-only members are kept, and PDB playlist ids, sort orders and folders
/// are preserved. `edb_tree` is the eDB's playlist tree, for the folders of
/// a playlist only the eDB has.
///
/// [`PlaylistPath::key`]: crate::usb_playlist_path::PlaylistPath::key
pub(super) fn merge_strict_parity_playlists(
    usb_root: &std::path::Path,
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_playlists: Option<&HashMap<String, ExportDbPlaylist>>,
    edb_tree: &[crate::pdb::reader::PdbPlaylistTreeRow],
    edb_rows: &HashMap<i64, EdbContentFields>,
    target_keys: Option<&HashSet<String>>,
    flattened: &HashMap<String, String>,
) -> Vec<MergedPlaylist> {
    let artist_name = |t: &crate::pdb::reader::PdbTrackRow| {
        parsed
            .artists
            .get(&t.artist_id)
            .map(String::as_str)
            .unwrap_or("")
    };
    let pdb_identity = |t: &crate::pdb::reader::PdbTrackRow| pdb_track_identity_key(parsed, t);
    // One file can have several active PDB rows (rekordbox writes a second
    // row when a file is imported again, e.g. with a trailing space before
    // the extension, or a ` - Kopya` duplicate).  Playlist entries must all
    // resolve to the same canonical row: the spelling without the trailing
    // space alias wins, else the newest row.
    let pdb_row_preference = |t: &crate::pdb::reader::PdbTrackRow| {
        let raw = crate::service::diagnostics::normalize_contents_path(&t.track_file_path);
        let canonical = crate::service::diagnostics::normalize_path_for_strict_presence_match(
            &t.track_file_path,
        );
        (raw == canonical, t.id)
    };
    let mut pdb_track_by_key: HashMap<String, &crate::pdb::reader::PdbTrackRow> = HashMap::new();
    for t in &parsed.tracks {
        let key = pdb_identity(t);
        match pdb_track_by_key.get(&key).copied() {
            Some(best) if pdb_row_preference(best) >= pdb_row_preference(t) => {}
            _ => {
                pdb_track_by_key.insert(key, t);
            }
        }
    }
    fn canonical_pdb_row<'p>(
        map: &HashMap<String, &'p crate::pdb::reader::PdbTrackRow>,
        key: &str,
        fallback: &'p crate::pdb::reader::PdbTrackRow,
    ) -> &'p crate::pdb::reader::PdbTrackRow {
        // Rows with the same exact path are kept apart: a stick exported
        // from several rekordbox libraries has one row per library, each
        // with its own analysis file.  Only the trailing-space filename
        // alias is folded into the spelling without it.
        let raw = crate::service::diagnostics::normalize_contents_path(&fallback.track_file_path);
        let canonical = crate::service::diagnostics::normalize_path_for_strict_presence_match(
            &fallback.track_file_path,
        );
        if raw == canonical {
            fallback
        } else {
            map.get(key).copied().unwrap_or(fallback)
        }
    }
    let pdb_track_by_analysis: HashMap<String, &crate::pdb::reader::PdbTrackRow> = parsed
        .tracks
        .iter()
        .filter_map(|t| {
            let key = usb_path_key(&t.anlz_path);
            (!key.is_empty()).then_some((key, t))
        })
        .collect();
    // Tracks with an empty path, by title and artist, for an eDB track
    // whose path key finds nothing. A track with neither has no such key:
    // all of them would meet at `meta:|`, as Check USB's keys never do.
    let pdb_track_by_meta: HashMap<String, &crate::pdb::reader::PdbTrackRow> = parsed
        .tracks
        .iter()
        .filter(|t| t.track_file_path.trim().is_empty())
        .map(|t| (build_meta_key(&t.title, artist_name(t)), t))
        .filter(|(key, _)| key != crate::service::diagnostics::EMPTY_META_KEY)
        .collect();
    let pdb_track_by_id: HashMap<u32, &crate::pdb::reader::PdbTrackRow> =
        parsed.tracks.iter().map(|t| (t.id, t)).collect();
    let file_rows = FilesByPath::new(parsed, edb_rows);

    struct PdbPlaylistInfo {
        playlist_id: u32,
        sort_order: u32,
        name: String,
        folders: Vec<crate::pdb::reader::PdbPlaylistTreeRow>,
        entries: Vec<crate::pdb::reader::PdbPlaylistEntryRow>,
    }
    let pdb_tree = crate::usb_playlist_path::PlaylistTree::new(&parsed.playlist_tree);
    // Several playlists of one name in one folder: the first in the folder's
    // order is kept, and the others are merged into it.
    let mut pdb_playlists_by_key: HashMap<String, Vec<PdbPlaylistInfo>> = HashMap::new();
    for leaf in parsed.playlist_tree.iter().filter(|r| !r.is_folder) {
        let mut entries: Vec<_> = parsed
            .playlist_entries
            .iter()
            .filter(|e| e.playlist_id == leaf.id)
            .cloned()
            .collect();
        entries.sort_by_key(|e| e.entry_index);
        let candidate = PdbPlaylistInfo {
            playlist_id: leaf.id,
            sort_order: leaf.sort_order,
            name: leaf.name.clone(),
            folders: pdb_tree.folder_rows(leaf.parent_id),
            entries,
        };
        pdb_playlists_by_key
            .entry(pdb_tree.path(leaf).key())
            .or_default()
            .push(candidate);
    }
    for same in pdb_playlists_by_key.values_mut() {
        same.sort_by_key(|p| (p.sort_order, p.playlist_id));
    }
    let mut edb_by_key: HashMap<String, Vec<&ExportDbPlaylist>> = HashMap::new();
    for playlist in edb_playlists.into_iter().flat_map(|p| p.values()) {
        edb_by_key
            .entry(playlist.path.key())
            .or_default()
            .push(playlist);
    }
    for same in edb_by_key.values_mut() {
        same.sort_by_key(|p| (p.sort_order, p.playlist_id));
    }
    let edb_tree_index = crate::usb_playlist_path::PlaylistTree::new(edb_tree);
    let edb_folders_of = |playlist: &ExportDbPlaylist| {
        edb_tree
            .iter()
            .find(|row| !row.is_folder && i64::from(row.id) == playlist.playlist_id)
            .map(|row| edb_tree_index.folder_rows(row.parent_id))
            .unwrap_or_default()
    };

    let pdb_tree_ids: HashSet<u32> = parsed.playlist_tree.iter().map(|r| r.id).collect();
    let mut next_playlist_id = pdb_tree_ids.iter().max().copied().unwrap_or(0) + 1;
    let mut next_sort_order = parsed
        .playlist_tree
        .iter()
        .map(|r| r.sort_order)
        .max()
        .unwrap_or(0)
        + 1;
    let has_existing_pdb_order = parsed.playlist_tree.iter().any(|r| !r.is_folder);
    let mut used_playlist_ids = pdb_tree_ids.clone();
    let mut merged = Vec::<MergedPlaylist>::new();

    for key in &strict_repair_ordered_playlist_keys(parsed, edb_playlists) {
        if target_keys.is_some_and(|targets| !targets.contains(key)) {
            continue;
        }
        if flattened.contains_key(key) {
            continue;
        }
        let edb_same = edb_by_key.get(key).map(Vec::as_slice).unwrap_or_default();
        let pdb_same = pdb_playlists_by_key
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let edb_pl = edb_same.first().copied();
        let pdb_pl = pdb_same.first();
        let (pdb_row_id, playlist_id, sort_order, name, folders) = match (edb_pl, pdb_pl) {
            // PDB ids, sort orders and folders are kept: the PDB order is
            // what players show, and eDB and PDB orders may legitimately
            // differ.
            (_, Some(pdb)) => (
                Some(pdb.playlist_id),
                pdb.playlist_id,
                pdb.sort_order,
                pdb.name.clone(),
                pdb.folders.clone(),
            ),
            (Some(edb), None) => {
                let id = u32::try_from(edb.playlist_id)
                    .ok()
                    .filter(|id| *id != 0 && !used_playlist_ids.contains(id))
                    .unwrap_or_else(|| {
                        while used_playlist_ids.contains(&next_playlist_id) {
                            next_playlist_id += 1;
                        }
                        next_playlist_id
                    });
                used_playlist_ids.insert(id);
                let sort = match u32::try_from(edb.sort_order) {
                    Ok(sort) if !has_existing_pdb_order => sort,
                    _ => {
                        next_sort_order += 1;
                        next_sort_order - 1
                    }
                };
                (None, id, sort, edb.path.name.clone(), edb_folders_of(edb))
            }
            (None, None) => continue,
        };

        let mut tracks = Vec::<ExportManifestTrack>::new();
        // A playlist may list a track more than once. The eDB's count per
        // track is the intent: its occurrences are all kept, and PDB rows
        // beyond them are the surplus a repair removes.
        let mut edb_counts = HashMap::<String, usize>::new();
        for edb_track in edb_same.iter().flat_map(|pl| pl.tracks.iter()) {
            *edb_counts
                .entry(edb_track_identity_key(edb_track))
                .or_default() += 1;
        }
        // PDB rows already paired with an eDB occurrence, by PDB identity.
        let mut paired = HashMap::<String, usize>::new();
        // eDB members first, in the eDB's order: the kept playlist's, then
        // the ones merged into it.
        for edb_track in edb_same.iter().flat_map(|pl| pl.tracks.iter()) {
            let ident = edb_track_identity_key(edb_track);
            // The PDB track: the newest row of the same file (exact path
            // first; ids never pair rows across the databases, rekordbox
            // numbers each on its own); then by path identity, analysis
            // path, and title and artist for a PDB track without a path.
            // Of several rows of the file (a stick exported from several
            // rekordbox libraries has one per library), the one with this
            // row's analysis file is the same version; else the newest.
            let analysis = edb_track_analysis_key(edb_track);
            let same_file = file_rows.get(edb_track.identity_path()).and_then(|f| {
                f.pdb
                    .iter()
                    .copied()
                    .find(|t| !analysis.is_empty() && usb_path_key(&t.anlz_path) == analysis)
                    .or_else(|| f.pdb.first().copied())
            });
            let pdb_track = same_file
                .or_else(|| pdb_track_by_key.get(&ident).copied())
                .or_else(|| {
                    (!analysis.is_empty())
                        .then(|| pdb_track_by_analysis.get(&analysis).copied())
                        .flatten()
                })
                .or_else(|| {
                    pdb_track_by_meta
                        .get(&build_meta_key(&edb_track.title, &edb_track.artist))
                        .copied()
                })
                .map(|t| canonical_pdb_row(&pdb_track_by_key, &pdb_identity(t), t));
            if let Some(pt) = pdb_track {
                *paired.entry(pdb_identity(pt)).or_default() += 1;
            }
            let edb_row = edb_track
                .id
                .parse::<i64>()
                .ok()
                .and_then(|id| edb_rows.get(&id));
            let file = edb_row
                .and_then(|r| r.path.as_deref())
                .or(pdb_track.map(|t| t.track_file_path.as_str()))
                .and_then(|path| file_rows.get(path));
            tracks.push(merged_manifest_track(
                usb_root,
                edb_row,
                pdb_track,
                file,
                parsed,
                tracks.len() + 1,
            ));
        }
        // Then members only the PDB has: device-side membership is never
        // pruned because one side is sparser.
        for entry in pdb_same.iter().flat_map(|pl| pl.entries.iter()) {
            let Some(pdb_track) = pdb_track_by_id.get(&entry.track_id).copied() else {
                continue;
            };
            let pdb_track =
                canonical_pdb_row(&pdb_track_by_key, &pdb_identity(pdb_track), pdb_track);
            // The eDB lists the track: its occurrences are the intent, and
            // extra PDB rows for it are the stale duplicates the repair drops.
            let ident = pdb_identity(pdb_track);
            if paired.contains_key(&ident) {
                continue;
            }
            // A PDB-only member pairs with its file's eDB row of the same
            // version (the same analysis file), else the newest.
            let file = file_rows.get(&pdb_track.track_file_path);
            let analysis = usb_path_key(&pdb_track.anlz_path);
            let edb_row = file.and_then(|f| {
                f.edb
                    .iter()
                    .copied()
                    .find(|r| {
                        !analysis.is_empty()
                            && r.analysis_path.as_deref().map(usb_path_key)
                                == Some(analysis.clone())
                    })
                    .or_else(|| f.edb.first().copied())
            });
            tracks.push(merged_manifest_track(
                usb_root,
                edb_row,
                Some(pdb_track),
                file,
                parsed,
                tracks.len() + 1,
            ));
        }

        merged.push(MergedPlaylist {
            name,
            pdb_row_id,
            playlist_id,
            sort_order,
            folders,
            tracks,
            absorbed_pdb: pdb_same.iter().skip(1).map(|p| p.playlist_id).collect(),
            absorbed_edb: edb_same.iter().skip(1).map(|p| p.playlist_id).collect(),
        });
    }
    merged
}

impl BackendService {
    /// Collect both databases, merge them, and write the result once
    /// through the export writers (see the module doc).
    pub(super) fn apply_strict_parity_upgrade(
        &self,
        usb_root: &std::path::Path,
        target_playlist_names: Option<&HashSet<String>>,
        session: &mut staging::UsbWriteSession<'_>,
    ) -> BackendResult<StrictParityUpgradeApplyResult> {
        run_strict_parity_upgrade(usb_root, target_playlist_names, Some(session), true)
    }
}

/// The strict parity upgrade, applied (`write`, in `session`) or as a
/// preview: the same collect, merge and writers, with the eDB transaction
/// rolled back and the PDB bytes dropped, so a preview's counts are what an
/// apply writes.
/// All or nothing: the eDB is written in one transaction, the PDB built in
/// memory, then the staged PDB written and the transaction committed. Any
/// failure before the commit rolls the eDB back and leaves the staged PDB
/// as it was; a failed commit puts the staged PDB's old bytes back. The
/// session writes both staged databases back to the USB once at its end.
///
/// A database missing from the USB (see [`missing_database`]) is created in
/// the session as `initialize_usb` creates it, every playlist of the other
/// merged into it and the other's play history copied to it; that is
/// applied only, never previewed. A failed
/// rebuild drops the created database again.
pub(super) fn run_strict_parity_upgrade(
    usb_root: &std::path::Path,
    target_playlist_names: Option<&HashSet<String>>,
    session: Option<&mut staging::UsbWriteSession<'_>>,
    write: bool,
) -> BackendResult<StrictParityUpgradeApplyResult> {
    let Some(kind) = missing_database(usb_root) else {
        let edb_conn = match session {
            Some(session) => session.edb()?,
            None => None,
        };
        return collect_merge_write(usb_root, target_playlist_names, edb_conn, write);
    };
    let Some(session) = session.filter(|_| write) else {
        return Err(BackendError::Internal(
            "strict parity upgrade: a missing database is rebuilt only when applied".to_string(),
        ));
    };
    let created_date = crate::utils::local_today();
    session.create_database(kind, &created_date)?;
    let result = match session.edb() {
        Ok(edb_conn) => collect_merge_write(usb_root, None, edb_conn, true),
        Err(err) => Err(err),
    }
    // The playlists are in both databases now, so every played track that
    // is in one links by path.
    .and_then(|result| {
        let synced = history::sync_play_history_in_session(usb_root, session)?;
        Ok(StrictParityUpgradeApplyResult {
            played_tracks_copied: synced.tracks,
            history_sessions_synced: synced.sessions,
            ..result
        })
    });
    match result {
        Ok(result) => Ok(StrictParityUpgradeApplyResult {
            rebuilt_database: Some(kind),
            ..result
        }),
        Err(err) => {
            session.drop_created_database(kind);
            Err(err)
        }
    }
}

/// Gives every eDB playlist and folder the PDB has (same path) the PDB's
/// sort order, before the eDB's folders are numbered 0..n. The writers set it
/// only on the playlists the upgrade rewrites; the other playlists in those
/// folders kept their own eDB numbers, and the two numberings together gave
/// a folder an order neither database has, failing the next parity check.
/// A playlist only the eDB has keeps its number: the upgrade writes each of
/// those into the PDB with the same one.
fn align_edb_order_to_pdb(
    tx: &rusqlite::Transaction<'_>,
    pdb_tree_rows: &[crate::pdb::reader::PdbPlaylistTreeRow],
) -> BackendResult<()> {
    let pdb_tree = crate::usb_playlist_path::PlaylistTree::new(pdb_tree_rows);
    let mut pdb_sort = HashMap::<(bool, String), u32>::new();
    for row in pdb_tree_rows {
        // Same path twice: the lower sort order, as the merge picks it.
        pdb_sort
            .entry((row.is_folder, pdb_tree.path(row).key()))
            .and_modify(|sort| *sort = (*sort).min(row.sort_order))
            .or_insert(row.sort_order);
    }
    let edb_rows = crate::edb::read_edb_playlist_tree(tx)?;
    let edb_tree = crate::usb_playlist_path::PlaylistTree::new(&edb_rows);
    for row in &edb_rows {
        let Some(&sort) = pdb_sort.get(&(row.is_folder, edb_tree.path(row).key())) else {
            continue;
        };
        if sort != row.sort_order {
            crate::edb::set_playlist_place(tx, i64::from(row.id), i64::from(sort), None)?;
        }
    }
    Ok(())
}

/// The played tracks only one database has ([`unshared_played_tracks`]) as
/// the writers take them, merged like a playlist's tracks: (the PDB's, for
/// the eDB; the eDB's, for the PDB). A history session is a playlist of its
/// own, so its tracks go through the same merge as a playlist's.
///
/// [`unshared_played_tracks`]: crate::service::usb::history::unshared_played_tracks
pub(super) fn played_tracks_to_copy(
    usb_root: &std::path::Path,
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_rows: &HashMap<i64, EdbContentFields>,
    played: &crate::service::usb::history::UnsharedPlayedTracks,
) -> (Vec<ExportManifestTrack>, Vec<ExportManifestTrack>) {
    let file_rows = FilesByPath::new(parsed, edb_rows);
    let pdb_by_id = parsed
        .tracks
        .iter()
        .map(|t| (t.id, t))
        .collect::<HashMap<_, _>>();
    let to_edb = played
        .pdb
        .iter()
        .filter_map(|id| pdb_by_id.get(id).copied())
        .enumerate()
        .map(|(i, track)| {
            let file = file_rows.get(&track.track_file_path);
            merged_manifest_track(usb_root, None, Some(track), file, parsed, i + 1)
        })
        .collect();
    let to_pdb = played
        .edb
        .iter()
        .filter_map(|id| edb_rows.get(id))
        .enumerate()
        .map(|(i, row)| {
            let file = row.path.as_deref().and_then(|p| file_rows.get(p));
            merged_manifest_track(usb_root, Some(row), None, file, parsed, i + 1)
        })
        .collect();
    (to_edb, to_pdb)
}

fn collect_merge_write(
    usb_root: &std::path::Path,
    target_playlist_names: Option<&HashSet<String>>,
    edb_conn: Option<&mut rusqlite::Connection>,
    write: bool,
) -> BackendResult<StrictParityUpgradeApplyResult> {
    let mut result = StrictParityUpgradeApplyResult::default();
    let pdb_path = staging::required_pdb(usb_root)?;
    let pdb_bytes = std::fs::read(&pdb_path)?;

    // ── Collect ───────────────────────────────────────────────────────
    let Some(mut handle) = EdbRw::shared_or_open(edb_conn, usb_root) else {
        return Err(BackendError::Internal(
            "strict parity upgrade: unable to open the eDB".to_string(),
        ));
    };
    let conn = handle.conn();
    // The eDB as this repair has changed it so far: read from the connection, not the cache.
    let edb_playlists = read_edb(
        conn,
        usb_root,
        EdbRead {
            playlists: true,
            resolve_paths: true,
            ..EdbRead::default()
        },
    )
    .map(|library| library.playlists)
    .filter(|playlists| !playlists.is_empty());
    let edb_rows = read_edb_content_fields(conn)?;
    let normalized_pdb_bytes = normalize_pdb_track_rows(&pdb_bytes, &edb_rows)?;
    let parsed = crate::pdb::reader::parse_pdb_bytes(&normalized_pdb_bytes)?;
    let edb_tree = crate::edb::read_edb_playlist_tree(conn)?;
    // Without a parent column the eDB has no folders to have flattened.
    let flattened = if crate::edb::has_playlist_folders(conn)? {
        flattened_edb_copies(&parsed, edb_playlists.as_ref())
    } else {
        HashMap::new()
    };

    // ── Merge ─────────────────────────────────────────────────────────
    let merged = merge_strict_parity_playlists(
        usb_root,
        &parsed,
        edb_playlists.as_ref(),
        &edb_tree,
        &edb_rows,
        target_playlist_names,
        &flattened,
    );
    result.merged_playlists = merged.len();
    if std::env::var_os("DEBUG_PARITY").is_some() {
        for m in &merged {
            eprintln!(
                "MERGED {:?} tracks={} targets={:?}",
                m.name,
                m.tracks.len(),
                target_playlist_names
            );
        }
    }
    // An empty folder only one database has needs the write even with no
    // playlist to merge: the folder loops below put it in the other.
    result.folders_added =
        crate::service::diagnostics::folders_in_one_database(&parsed.playlist_tree, &edb_tree)
            .len();
    if merged.is_empty() && flattened.is_empty() && result.folders_added == 0 {
        return Ok(result);
    }
    let inputs: Vec<(ExportPlaylistData, ExportManifest)> = merged
        .iter()
        .map(|mpl| {
            let playlist = ExportPlaylistData {
                id: crate::service::usb::ids::pdb_playlist_view_id(mpl.playlist_id),
                name: mpl.name.clone(),
                tracks: Vec::new(),
            };
            let manifest = ExportManifest {
                generated_at: chrono::Utc::now().to_rfc3339(),
                playlist_id: playlist.id.clone(),
                playlist_name: mpl.name.clone(),
                usb_root: usb_root.to_string_lossy().to_string(),
                options: crate::models::ExportToUsbOptions {
                    include_artwork: true,
                    include_analysis: true,
                    prune_stale: false,
                    ..Default::default()
                },
                exported_tracks: mpl.tracks.len(),
                skipped_tracks: 0,
                warnings: Vec::new(),
                tracks: mpl.tracks.clone(),
            };
            (playlist, manifest)
        })
        .collect();
    let identities: Vec<crate::service::export_helpers::EdbPlaylistIdentity> = merged
        .iter()
        .map(|mpl| crate::service::export_helpers::EdbPlaylistIdentity {
            playlist_id: i64::from(mpl.playlist_id),
            sequence_no: i64::from(mpl.sort_order),
            folders: mpl.folders.clone(),
        })
        .collect();
    let edb_writes: Vec<EdbPlaylistWrite<'_>> = inputs
        .iter()
        .zip(&identities)
        .map(|((playlist, manifest), identity)| EdbPlaylistWrite {
            playlist,
            manifest,
            mirror_playlist_entries: true,
            identity: Some(identity),
            placement: PlaylistPlacement::AsGiven,
            folders: None,
        })
        .collect();
    let pdb_writes: Vec<PdbPlaylistWrite<'_>> = merged
        .iter()
        .zip(&inputs)
        .map(|(mpl, (playlist, manifest))| PdbPlaylistWrite {
            playlist,
            manifest,
            mirror_playlist_entries: true,
            row_id: mpl.pdb_row_id,
            playlist_id: Some(mpl.playlist_id),
            sort_order: Some(mpl.sort_order),
            placement: PlaylistPlacement::AsGiven,
            folders: Some(&mpl.folders),
            tracks_only: false,
        })
        .collect();

    // ── Write once, all or nothing ────────────────────────────────────
    let tx = conn.transaction()?;
    // The flattened copies go; the PDB's playlists in folders replace them.
    for name in flattened.values() {
        result.flattened_copies_removed += crate::edb::delete_top_level_playlists_named(&tx, name)?;
    }
    // Every PDB folder in the eDB, empty ones too.
    let pdb_tree = crate::usb_playlist_path::PlaylistTree::new(&parsed.playlist_tree);
    for folder in parsed.playlist_tree.iter().filter(|row| row.is_folder) {
        crate::edb::ensure_edb_folder_path(
            &tx,
            &pdb_tree.folder_path(folder),
            crate::edb::PlaylistPlacement::AsGiven,
        )?;
    }
    let edb_results = write_edb_playlists_in_tx(&tx, &edb_writes)?;
    // Playlists merged into another of their folder go.
    for id in merged.iter().flat_map(|m| m.absorbed_edb.iter()) {
        result.same_name_playlists_merged += crate::edb::delete_edb_playlist(&tx, *id)?;
    }
    // The writers take the PDB's sort orders; the eDB numbers each folder
    // 0..n, as rekordbox does. The order stays the PDB's.
    align_edb_order_to_pdb(&tx, &parsed.playlist_tree)?;
    crate::edb::renumber_edb_playlist_siblings(&tx)?;
    let t19_property = t19_property_from_conn(&tx);
    // Every eDB folder in the PDB, empty ones too.
    let edb_tree_index = crate::usb_playlist_path::PlaylistTree::new(&edb_tree);
    let edb_folder_paths = edb_tree
        .iter()
        .filter(|row| row.is_folder)
        .map(|folder| edb_tree_index.folder_path(folder))
        .collect::<Vec<_>>();
    let mut build = build_pdb_for_playlists_with_existing(
        usb_root,
        &pdb_writes,
        t19_property,
        true,
        &edb_folder_paths,
        Some(&normalized_pdb_bytes),
    )?;
    let absorbed_pdb = merged
        .iter()
        .flat_map(|m| m.absorbed_pdb.iter().copied())
        .collect::<HashSet<_>>();
    if !absorbed_pdb.is_empty() {
        crate::pdb::writer::remove_rows_inplace(
            &mut build.bytes,
            pdb::table::PLAYLIST_ENTRIES,
            &absorbed_pdb,
            crate::pdb::row::playlist_entry_playlist_id,
        );
        result.same_name_playlists_merged += crate::pdb::writer::remove_rows_inplace(
            &mut build.bytes,
            pdb::table::PLAYLIST_TREE,
            &absorbed_pdb,
            crate::pdb::row::playlist_tree_id,
        );
        crate::pdb::sentinel::rebuild_sentinel_btrees_inplace(&mut build.bytes);
    }

    result.edb_playlists_written = edb_results.len();
    result.edb_rows_inserted = edb_results.iter().map(|r| r.inserted_content).sum();
    result.edb_rows_updated = edb_results.iter().map(|r| r.updated_content).sum();
    result.pdb_tracks_inserted = build.inserted_tracks;
    result.pdb_tracks_changed = build.changed_tracks;
    result.pdb_playlists_inserted = build.inserted_playlists;
    result.duplicate_entries_removed = build.duplicate_entries_removed;

    if !write {
        // Dropping the transaction rolls the eDB back.
        return Ok(result);
    }
    std::fs::write(&pdb_path, &build.bytes)?;
    if let Err(err) = tx.commit() {
        if let Err(restore_err) = std::fs::write(&pdb_path, &build.before) {
            logging::debug(
                "usb-repair",
                format!(
                    "strict parity upgrade: eDB commit failed ({err}) and the staged PDB could not \
                     be put back ({restore_err}): {}",
                    pdb_path.display()
                ),
            );
        }
        return Err(err.into());
    }
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    let _ = conn.execute_batch("PRAGMA journal_mode=WAL;");
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_dates_normalize_where_they_read_as_a_date() {
        assert_eq!(
            normalized_release_date("2015-03-16").as_deref(),
            Some("2015-03-16")
        );
        // rekordbox's run-together form, and the PDB's 10-character cut of it.
        assert_eq!(
            normalized_release_date("20150316-01-01").as_deref(),
            Some("2015-03-16")
        );
        assert_eq!(
            normalized_release_date("20150316-0").as_deref(),
            Some("2015-03-16")
        );
        assert_eq!(normalized_release_date("2015"), None);
        assert_eq!(normalized_release_date("2015-13-40"), None);
        // The first side that reads as a date wins; else the first non-empty.
        assert_eq!(
            merged_release_date(Some("20150316-01-01"), Some("20150316-0")).as_deref(),
            Some("2015-03-16")
        );
        assert_eq!(
            merged_release_date(Some("2015"), Some("2016-01-02")).as_deref(),
            Some("2016-01-02")
        );
        assert_eq!(
            merged_release_date(Some("2015"), None).as_deref(),
            Some("2015")
        );
    }

    #[test]
    fn a_track_without_a_title_is_named_after_its_file() {
        assert_eq!(
            title_from_path("/Contents/A/B/Some Track (Mix).mp3"),
            "Some Track (Mix)"
        );
        assert_eq!(
            title_from_path("/Contents/A/B/no extension"),
            "no extension"
        );
        assert_eq!(title_from_path("/Contents/A/.mp3"), ".mp3");
    }
}
