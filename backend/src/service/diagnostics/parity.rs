//! The eDB↔PDB parity comparison.

use super::*;
use crate::i18n::{Num, tr};

/// Report-wide counts summed over the per-playlist parity details.
pub(super) struct ParityTotals {
    pub(super) fail_playlists: usize,
    pub(super) total_only_in_pdb: usize,
    pub(super) total_only_in_edb: usize,
    pub(super) entry_order_mismatches: usize,
    pub(super) sort_order_mismatches: usize,
    pub(super) order_mismatches: usize,
    pub(super) total_duplicate_entries: usize,
    pub(super) total_pdb_missing_core_metadata: usize,
    pub(super) total_edb_missing_core_metadata: usize,
    pub(super) total_artwork_mismatches: usize,
    pub(super) total_path_mismatches: usize,
    pub(super) total_dictionary_id_issues: usize,
    pub(super) playlists_not_in_both: usize,
}

impl ParityTotals {
    pub(super) fn from_details(details: &[UsbParityPlaylistDetail]) -> Self {
        let fail_playlists = details
            .iter()
            .filter(|d| matches!(d.status, DiagStatus::Fail))
            .count();
        let total_only_in_pdb: usize = details.iter().map(|d| d.only_in_pdb).sum();
        let total_only_in_edb: usize = details.iter().map(|d| d.only_in_edb).sum();
        let entry_order_mismatches = details.iter().filter(|d| d.order_mismatch).count();
        let sort_order_mismatches = details
            .iter()
            .filter(|d| d.pdb_sort_order.is_some() && d.edb_sort_order.is_some())
            .filter(|d| !d.sort_order_match)
            .count();
        let order_mismatches = entry_order_mismatches + sort_order_mismatches;
        let total_duplicate_entries: usize = details.iter().map(|d| d.pdb_duplicate_entries).sum();
        let total_pdb_missing_core_metadata: usize =
            details.iter().map(|d| d.pdb_missing_core_metadata).sum();
        let total_edb_missing_core_metadata: usize =
            details.iter().map(|d| d.edb_missing_core_metadata).sum();
        let total_artwork_mismatches: usize =
            details.iter().map(|d| d.artwork_mismatch_tracks).sum();
        let total_path_mismatches: usize = details.iter().map(|d| d.path_mismatch_tracks).sum();
        let total_dictionary_id_issues: usize =
            details.iter().map(|d| d.dictionary_id_issue_tracks).sum();
        let playlists_not_in_both = details.iter().filter(|d| !d.playlist_in_both).count();
        Self {
            fail_playlists,
            total_only_in_pdb,
            total_only_in_edb,
            entry_order_mismatches,
            sort_order_mismatches,
            order_mismatches,
            total_duplicate_entries,
            total_pdb_missing_core_metadata,
            total_edb_missing_core_metadata,
            total_artwork_mismatches,
            total_path_mismatches,
            total_dictionary_id_issues,
            playlists_not_in_both,
        }
    }
}

pub(crate) fn build_usb_parity_comparison(
    parsed: &crate::pdb::reader::ParsedPdb,
    edb_playlists: &HashMap<String, ExportDbPlaylist>,
    rating_colour: &RatingColourParity,
    field_notes: &FieldNoteParity,
) -> (
    Vec<DiagCheck>,
    Vec<DiagSummaryRow>,
    Vec<UsbParityPlaylistDetail>,
    DiagStatus,
) {
    #[derive(Clone)]
    struct PdbPlaylistTrackDetail {
        title: String,
        artist: String,
        album: Option<String>,
        key_name: Option<String>,
        track_number: Option<u32>,
        tempo_x100: Option<u32>,
        duration_seconds: Option<u32>,
        analysis_path: String,
        media_path: String,
        artwork_path: Option<String>,
        artist_id: u32,
        album_id: u32,
        key_id: u32,
        artwork_id: u32,
    }

    #[derive(Clone)]
    struct PdbPlaylistInfo {
        playlist_id: u32,
        sort_order: u32,
        track_keys: Vec<String>,
        track_details_by_key: HashMap<String, PdbPlaylistTrackDetail>,
        /// Maps identity_key → meta_key for secondary cross-DB matching.
        meta_by_track_key: HashMap<String, String>,
        /// Maps identity_key → normalized analysis-path key.
        analysis_by_track_key: HashMap<String, String>,
        /// Entries, and those whose track row exists (resolution).
        entries: usize,
        resolved_entries: usize,
    }

    #[derive(Clone)]
    struct EdbPlaylistInfo {
        playlist_id: Option<u32>,
        sort_order: Option<u32>,
        track_keys: Vec<String>,
        track_details_by_key: HashMap<String, UsbTrack>,
        /// Maps identity_key → meta_key for secondary cross-DB matching.
        meta_by_track_key: HashMap<String, String>,
        /// Maps identity_key → normalized analysis-path key.
        analysis_by_track_key: HashMap<String, String>,
    }

    /// How many times each track key appears.
    fn track_counts(keys: &[String]) -> HashMap<&str, usize> {
        let mut counts = HashMap::new();
        for key in keys {
            *counts.entry(key.as_str()).or_default() += 1;
        }
        counts
    }

    fn normalized_optional_str(value: Option<&str>) -> String {
        value
            .and_then(crate::utils::non_blank)
            .unwrap_or_default()
            .to_string()
    }

    fn normalized_artist_for_gate(value: &str) -> String {
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown artist") {
            "Unknown artist".to_string()
        } else {
            trimmed.to_string()
        }
    }

    fn sample_track_label(shared_key: &str, pdb_detail: &PdbPlaylistTrackDetail) -> String {
        let title = pdb_detail.title.trim();
        if !title.is_empty() {
            title.to_string()
        } else {
            shared_key.to_string()
        }
    }

    /// Records a track's secondary match keys (title+artist, analysis path)
    /// under its identity key, when it has them.
    fn add_cross_keys(
        key: &str,
        title: &str,
        artist: &str,
        analysis_path: &str,
        meta_by_track_key: &mut HashMap<String, String>,
        analysis_by_track_key: &mut HashMap<String, String>,
    ) {
        let meta = build_meta_key(title, artist);
        if meta != super::paths::EMPTY_META_KEY {
            meta_by_track_key.insert(key.to_string(), meta);
        }
        let analysis = usb_path_key(analysis_path);
        if !analysis.is_empty() {
            analysis_by_track_key.insert(key.to_string(), analysis);
        }
    }

    /// The core fields one database lacks: title, analysis and media path
    /// always; bpm, duration, album and key when the other database has
    /// them. Pairs are (this database, the other).
    fn core_gaps(
        title: &str,
        analysis: &str,
        media: &str,
        tempo: (Option<u32>, Option<u32>),
        duration: (Option<u32>, Option<u32>),
        album: (&str, &str),
        key_name: (&str, &str),
    ) -> Vec<&'static str> {
        let lacks = |(mine, other): (&str, &str)| mine.is_empty() && !other.is_empty();
        [
            ("title", title.is_empty()),
            ("bpm", tempo.0.is_none() && tempo.1.is_some()),
            ("duration", duration.0.is_none() && duration.1.is_some()),
            ("analysisPath", analysis.is_empty()),
            ("mediaPath", media.is_empty()),
            ("album", lacks(album)),
            ("key", lacks(key_name)),
        ]
        .into_iter()
        .filter_map(|(field, missing)| missing.then_some(field))
        .collect()
    }

    let track_key_by_id = parsed
        .tracks
        .iter()
        .map(|t| (t.id, pdb_track_identity_key(parsed, t)))
        .collect::<HashMap<_, _>>();

    let pdb_track_detail_by_id = parsed
        .tracks
        .iter()
        .map(|t| {
            let artist = parsed
                .artists
                .get(&t.artist_id)
                .cloned()
                .unwrap_or_default();
            let detail = PdbPlaylistTrackDetail {
                title: t.title.clone(),
                artist,
                album: parsed.albums.get(&t.album_id).cloned(),
                key_name: parsed.keys.get(&t.key_id).cloned(),
                track_number: (t.track_number > 0).then_some(t.track_number),
                tempo_x100: (t.tempo_x100 > 0).then_some(t.tempo_x100),
                duration_seconds: t.duration_seconds,
                analysis_path: t.anlz_path.clone(),
                media_path: t.track_file_path.clone(),
                artwork_path: parsed.artworks.get(&t.artwork_id).cloned(),
                artist_id: t.artist_id,
                album_id: t.album_id,
                key_id: t.key_id,
                artwork_id: t.artwork_id,
            };
            (t.id, detail)
        })
        .collect::<HashMap<_, _>>();

    let mut pdb_info_by_playlist = HashMap::<String, PdbPlaylistInfo>::new();
    let mut leaves = parsed
        .playlist_tree
        .iter()
        .filter(|n| !n.is_folder)
        .cloned()
        .collect::<Vec<_>>();
    leaves.sort_by_key(|n| n.sort_order);
    // Playlists are matched across the databases by their path, so
    // same-named playlists in different folders stay apart.
    let tree = crate::usb_playlist_path::PlaylistTree::new(&parsed.playlist_tree);
    let leaf_paths = leaves
        .iter()
        .map(|leaf| tree.path(leaf))
        .collect::<Vec<_>>();
    // Playlists per folder-and-name key, in both databases together.
    let mut same_name_count = HashMap::<String, usize>::new();
    for (leaf, leaf_path) in leaves.iter().zip(&leaf_paths) {
        let mut rows = parsed
            .playlist_entries
            .iter()
            .filter(|e| e.playlist_id == leaf.id)
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by_key(|e| e.entry_index);

        let mut track_keys = Vec::<String>::new();
        let mut track_details_by_key = HashMap::<String, PdbPlaylistTrackDetail>::new();
        let mut meta_by_track_key = HashMap::<String, String>::new();
        let mut analysis_by_track_key = HashMap::<String, String>::new();
        for row in &rows {
            let key = track_key_by_id
                .get(&row.track_id)
                .cloned()
                .unwrap_or_else(|| format!("id:{}", row.track_id));
            track_keys.push(key.clone());
            if let Some(detail) = pdb_track_detail_by_id.get(&row.track_id).cloned() {
                add_cross_keys(
                    &key,
                    &detail.title,
                    &detail.artist,
                    &detail.analysis_path,
                    &mut meta_by_track_key,
                    &mut analysis_by_track_key,
                );
                track_details_by_key.entry(key).or_insert(detail);
            }
        }

        let resolved_entries = rows
            .iter()
            .filter(|row| pdb_track_detail_by_id.contains_key(&row.track_id))
            .count();
        // Several playlists of one name in one folder: the first in the
        // folder's order stands for them (the repair merges the rest into it).
        let key = leaf_path.key();
        *same_name_count.entry(key.clone()).or_default() += 1;
        if pdb_info_by_playlist
            .get(&key)
            .is_some_and(|kept| (kept.sort_order, kept.playlist_id) <= (leaf.sort_order, leaf.id))
        {
            continue;
        }
        pdb_info_by_playlist.insert(
            key,
            PdbPlaylistInfo {
                playlist_id: leaf.id,
                sort_order: leaf.sort_order,
                track_keys,
                track_details_by_key,
                meta_by_track_key,
                analysis_by_track_key,
                entries: rows.len(),
                resolved_entries,
            },
        );
    }

    let mut edb_info_by_playlist = HashMap::<String, EdbPlaylistInfo>::new();
    let mut edb_ranks = HashMap::<String, (i64, i64)>::new();
    for playlist in edb_playlists.values() {
        let mut track_keys = Vec::<String>::new();
        let mut track_details_by_key = HashMap::<String, UsbTrack>::new();
        let mut meta_by_track_key = HashMap::<String, String>::new();
        let mut analysis_by_track_key = HashMap::<String, String>::new();
        for track in &playlist.tracks {
            let key = edb_track_identity_key(track);
            add_cross_keys(
                &key,
                &track.title,
                &track.artist,
                track.usb_analysis_path_any().unwrap_or_default(),
                &mut meta_by_track_key,
                &mut analysis_by_track_key,
            );
            track_keys.push(key.clone());
            track_details_by_key
                .entry(key)
                .or_insert_with(|| track.clone());
        }

        let key = playlist.path.key();
        *same_name_count.entry(key.clone()).or_default() += 1;
        let rank = (playlist.sort_order, playlist.playlist_id);
        if edb_ranks.get(&key).is_some_and(|kept| *kept <= rank) {
            continue;
        }
        edb_ranks.insert(key.clone(), rank);
        edb_info_by_playlist.insert(
            key,
            EdbPlaylistInfo {
                playlist_id: u32::try_from(playlist.playlist_id).ok(),
                sort_order: u32::try_from(playlist.sort_order).ok(),
                track_keys,
                track_details_by_key,
                meta_by_track_key,
                analysis_by_track_key,
            },
        );
    }

    let mut all_keys = HashSet::<String>::new();
    for key in pdb_info_by_playlist.keys() {
        all_keys.insert(key.clone());
    }
    for key in edb_info_by_playlist.keys() {
        all_keys.insert(key.clone());
    }

    // Where each playlist both databases have sits in the player's list: its
    // position among those playlists in its folder (the PDB's parent), by
    // each database's own sort value. rekordbox numbers playlists and sort
    // values separately per database, so only the order has to agree.
    let parent_by_key: HashMap<String, u32> = leaves
        .iter()
        .zip(&leaf_paths)
        .map(|(leaf, path)| (path.key(), leaf.parent_id))
        .collect();
    let shown_position = |sort_of: &dyn Fn(&str) -> Option<(u32, u32)>| {
        let mut by_folder = HashMap::<u32, Vec<(u32, u32, &str)>>::new();
        for key in &all_keys {
            if !(pdb_info_by_playlist.contains_key(key) && edb_info_by_playlist.contains_key(key)) {
                continue;
            }
            if let Some((sort, id)) = sort_of(key) {
                let parent = parent_by_key.get(key).copied().unwrap_or(0);
                by_folder
                    .entry(parent)
                    .or_default()
                    .push((sort, id, key.as_str()));
            }
        }
        let mut position = HashMap::<String, usize>::new();
        for rows in by_folder.values_mut() {
            rows.sort();
            for (at, (_, _, key)) in rows.iter().enumerate() {
                position.insert((*key).to_string(), at);
            }
        }
        position
    };
    let pdb_position = shown_position(&|key| {
        pdb_info_by_playlist
            .get(key)
            .map(|info| (info.sort_order, info.playlist_id))
    });
    let edb_position = shown_position(&|key| {
        edb_info_by_playlist
            .get(key)
            .and_then(|info| Some((info.sort_order?, info.playlist_id.unwrap_or(0))))
    });

    let mut details = Vec::<UsbParityPlaylistDetail>::new();
    for key in all_keys.iter().cloned() {
        let pdb_name = leaf_paths
            .iter()
            .find(|path| path.key() == key)
            .map(crate::usb_playlist_path::PlaylistPath::display);
        let edb_name = edb_playlists
            .values()
            .find(|playlist| playlist.path.key() == key)
            .map(|playlist| playlist.path.display());

        let display = pdb_name
            .clone()
            .or(edb_name.clone())
            .unwrap_or_else(|| key.clone());

        let pdb_info = pdb_info_by_playlist.get(&key);
        let edb_info = edb_info_by_playlist.get(&key);

        let pdb_unique_list =
            unique_preserve_order(pdb_info.map_or(&[][..], |info| &info.track_keys));
        let edb_unique_list =
            unique_preserve_order(edb_info.map_or(&[][..], |info| &info.track_keys));

        let pdb_set = pdb_unique_list.iter().cloned().collect::<HashSet<_>>();
        let edb_set = edb_unique_list.iter().cloned().collect::<HashSet<_>>();

        // Secondary cross-matching of the tracks only one side's identity key
        // has: first by analysis path, then by title+artist (a `meta:` key, or
        // the track's meta key when it has a path). A matched pair counts as
        // one shared track and compares under one canonical key.
        let pdb_meta_map = pdb_info.map(|i| &i.meta_by_track_key);
        let edb_meta_map = edb_info.map(|i| &i.meta_by_track_key);
        let pdb_analysis_map = pdb_info.map(|i| &i.analysis_by_track_key);
        let edb_analysis_map = edb_info.map(|i| &i.analysis_by_track_key);
        let meta_of = |key: &String, map: Option<&HashMap<String, String>>| {
            if key.starts_with("meta:") {
                Some(key.clone())
            } else {
                map.and_then(|m| m.get(key)).cloned()
            }
        };

        let mut matched_pdb = HashSet::<String>::new();
        let mut matched_edb = HashSet::<String>::new();
        let mut cross_match_pairs = Vec::<(String, String)>::new();
        let mut pdb_key_canonical = HashMap::<String, String>::new();
        let mut edb_key_canonical = HashMap::<String, String>::new();

        // In playlist order, so a report reads the same every run.
        let pdb_only = pdb_unique_list
            .iter()
            .filter(|k| !edb_set.contains(*k))
            .collect::<Vec<_>>();
        let edb_only = edb_unique_list
            .iter()
            .filter(|k| !pdb_set.contains(*k))
            .collect::<Vec<_>>();

        let mut consumed_analysis = HashSet::<String>::new();
        for &pdb_key in &pdb_only {
            let Some(pdb_analysis) = pdb_analysis_map.and_then(|m| m.get(pdb_key)).cloned() else {
                continue;
            };
            if consumed_analysis.contains(&pdb_analysis) {
                continue;
            }
            let edb_match = edb_only.iter().copied().find(|edb_k| {
                !matched_edb.contains(*edb_k)
                    && edb_analysis_map.and_then(|m| m.get(*edb_k)) == Some(&pdb_analysis)
            });
            if let Some(edb_key) = edb_match {
                matched_pdb.insert(pdb_key.clone());
                matched_edb.insert(edb_key.clone());
                cross_match_pairs.push((pdb_key.clone(), edb_key.clone()));
                pdb_key_canonical.insert(pdb_key.clone(), pdb_analysis.clone());
                edb_key_canonical.insert(edb_key.clone(), pdb_analysis.clone());
                consumed_analysis.insert(pdb_analysis);
            }
        }

        let mut consumed_meta = HashSet::<String>::new();
        for &pdb_key in &pdb_only {
            if matched_pdb.contains(pdb_key) {
                continue;
            }
            let Some(meta) = meta_of(pdb_key, pdb_meta_map) else {
                continue;
            };
            if consumed_meta.contains(&meta) {
                continue;
            }
            let edb_match = edb_only.iter().copied().find(|edb_k| {
                !matched_edb.contains(*edb_k)
                    && meta_of(edb_k, edb_meta_map).as_ref() == Some(&meta)
            });
            if let Some(edb_key) = edb_match {
                matched_pdb.insert(pdb_key.clone());
                matched_edb.insert(edb_key.clone());
                cross_match_pairs.push((pdb_key.clone(), edb_key.clone()));
                pdb_key_canonical.insert(pdb_key.clone(), meta.clone());
                edb_key_canonical.insert(edb_key.clone(), meta.clone());
                consumed_meta.insert(meta);
            }
        }

        let cross_extra = matched_pdb.len();
        let cross_matched: HashSet<String> = matched_pdb
            .iter()
            .chain(matched_edb.iter())
            .cloned()
            .collect();
        let matched_tracks = pdb_set.intersection(&edb_set).count() + cross_extra;
        let only_in_pdb = pdb_set
            .difference(&edb_set)
            .count()
            .saturating_sub(cross_extra);
        let only_in_edb = edb_set
            .difference(&pdb_set)
            .count()
            .saturating_sub(cross_extra);
        let pdb_common_order: Vec<String> = pdb_unique_list
            .iter()
            .filter(|k| edb_set.contains(*k) || cross_matched.contains(*k))
            .map(|k| {
                pdb_key_canonical
                    .get(k)
                    .cloned()
                    .unwrap_or_else(|| k.clone())
            })
            .collect();
        let edb_common_order: Vec<String> = edb_unique_list
            .iter()
            .filter(|k| pdb_set.contains(*k) || cross_matched.contains(*k))
            .map(|k| {
                edb_key_canonical
                    .get(k)
                    .cloned()
                    .unwrap_or_else(|| k.clone())
            })
            .collect();
        let order_mismatch = pdb_common_order != edb_common_order;

        let sample_only_in_pdb = pdb_unique_list
            .iter()
            .filter(|item| !edb_set.contains(*item) && !cross_matched.contains(*item))
            .take(3)
            .cloned()
            .collect::<Vec<_>>();
        let sample_only_in_edb = edb_unique_list
            .iter()
            .filter(|item| !pdb_set.contains(*item) && !cross_matched.contains(*item))
            .take(3)
            .cloned()
            .collect::<Vec<_>>();

        let mut sample_metadata_mismatches = Vec::<String>::new();
        let mut pdb_missing_core_metadata = 0usize;
        let mut edb_missing_core_metadata = 0usize;
        let mut artwork_mismatch_tracks = 0usize;
        let mut rating_colour_mismatch_tracks = 0usize;
        let mut field_note_tracks = 0usize;
        let mut path_mismatch_tracks = 0usize;
        let mut dictionary_id_issue_tracks = 0usize;

        // Shared tracks in the PDB playlist's order.
        let partner = cross_match_pairs.into_iter().collect::<HashMap<_, _>>();
        let shared_pairs = pdb_unique_list
            .iter()
            .filter_map(|key| {
                if edb_set.contains(key) {
                    Some((key.clone(), key.clone()))
                } else {
                    partner
                        .get(key)
                        .map(|edb_key| (key.clone(), edb_key.clone()))
                }
            })
            .collect::<Vec<_>>();

        for (pdb_track_key, edb_track_key) in shared_pairs {
            let pdb_detail =
                pdb_info.and_then(|info| info.track_details_by_key.get(&pdb_track_key));
            let edb_detail =
                edb_info.and_then(|info| info.track_details_by_key.get(&edb_track_key));

            let Some(pdb_detail) = pdb_detail else {
                continue;
            };
            let Some(edb_detail) = edb_detail else {
                continue;
            };
            let edb_media_path = edb_detail
                .usb_media_path
                .as_deref()
                .unwrap_or(&edb_detail.file_path);
            let edb_analysis_path = edb_detail.usb_analysis_path_any();

            let pdb_title = pdb_detail.title.trim().to_string();
            let edb_title = edb_detail.title.trim().to_string();
            let edb_artist_raw = edb_detail.artist.trim().to_string();
            let pdb_artist = normalized_artist_for_gate(&pdb_detail.artist);
            let edb_artist = normalized_artist_for_gate(&edb_detail.artist);
            let pdb_album = normalized_optional_str(pdb_detail.album.as_deref());
            let edb_album = normalized_optional_str(edb_detail.album.as_deref());
            let pdb_key_name = normalized_optional_str(pdb_detail.key_name.as_deref());
            let edb_key_name = normalized_optional_str(edb_detail.key.as_deref());
            let pdb_artwork = normalized_optional_str(pdb_detail.artwork_path.as_deref());
            let edb_artwork = normalized_optional_str(edb_detail.artwork_path.as_deref());

            let edb_bpm_x100 = edb_detail
                .bpm
                .filter(|v| *v > 0.0)
                .map(|v| crate::pdb::encoding::tempo_x100(Some(v)));
            let edb_duration_seconds = edb_detail.duration_ms.map(|v| (v / 1000) as u32);

            let pdb_gaps = core_gaps(
                &pdb_title,
                pdb_detail.analysis_path.trim(),
                pdb_detail.media_path.trim(),
                (pdb_detail.tempo_x100, edb_bpm_x100),
                (pdb_detail.duration_seconds, edb_duration_seconds),
                (&pdb_album, &edb_album),
                (&pdb_key_name, &edb_key_name),
            );
            let edb_gaps = core_gaps(
                &edb_title,
                normalized_optional_str(edb_analysis_path).as_str(),
                edb_media_path.trim(),
                (edb_bpm_x100, pdb_detail.tempo_x100),
                (edb_duration_seconds, pdb_detail.duration_seconds),
                (&edb_album, &pdb_album),
                (&edb_key_name, &pdb_key_name),
            );
            let pdb_missing_required = !pdb_gaps.is_empty();
            let edb_missing_required = !edb_gaps.is_empty();
            if pdb_missing_required {
                pdb_missing_core_metadata += 1;
            }
            if edb_missing_required {
                edb_missing_core_metadata += 1;
            }

            let edb_artist_requires_dict = !edb_artist_raw.is_empty()
                && !edb_artist_raw.eq_ignore_ascii_case("unknown artist");
            let artist_id_unresolved = edb_artist_requires_dict
                && (pdb_detail.artist_id == 0
                    || !parsed.artists.contains_key(&pdb_detail.artist_id));
            let album_id_unresolved = !edb_album.is_empty()
                && (pdb_detail.album_id == 0 || !parsed.albums.contains_key(&pdb_detail.album_id));
            let key_id_unresolved = !edb_key_name.is_empty()
                && (pdb_detail.key_id == 0 || !parsed.keys.contains_key(&pdb_detail.key_id));
            let artwork_id_unresolved = !edb_artwork.is_empty()
                && (pdb_detail.artwork_id == 0
                    || !parsed.artworks.contains_key(&pdb_detail.artwork_id));
            let has_dictionary_id_issue = artist_id_unresolved
                || album_id_unresolved
                || key_id_unresolved
                || artwork_id_unresolved;
            if has_dictionary_id_issue {
                dictionary_id_issue_tracks += 1;
            }

            let media_path_mismatch =
                usb_path_key(&pdb_detail.media_path) != usb_path_key(edb_media_path);
            let analysis_path_mismatch = usb_path_key(&pdb_detail.analysis_path)
                != usb_path_key(edb_analysis_path.unwrap_or(""));
            if media_path_mismatch || analysis_path_mismatch {
                path_mismatch_tracks += 1;
            }

            let pdb_has_artwork = !pdb_artwork.is_empty();
            let edb_has_artwork = !edb_artwork.is_empty();
            let artwork_mismatch = pdb_has_artwork != edb_has_artwork;
            if artwork_mismatch {
                artwork_mismatch_tracks += 1;
            }
            let path_key = usb_path_key(edb_media_path);
            if rating_colour.mismatched_paths.contains(&path_key) {
                rating_colour_mismatch_tracks += 1;
            }
            if field_notes.mismatched_paths.contains(&path_key) {
                field_note_tracks += 1;
            }

            let mut mismatches = Vec::<String>::new();
            if pdb_title != edb_title {
                mismatches.push("title".to_string());
            }
            // Artist and album names are PDB dictionary rows, matched by
            // `dictionary_name_key`: names differing only in case or
            // punctuation share one row, so the PDB can't hold both.
            let dict_key = crate::service::usb::text::dictionary_name_key;
            if dict_key(&pdb_artist) != dict_key(&edb_artist) {
                mismatches.push("artist".to_string());
            }
            if dict_key(&pdb_album) != dict_key(&edb_album) {
                mismatches.push("album".to_string());
            }
            // Players show their own key notation whatever the databases hold.
            let same_key = pdb_key_name == edb_key_name
                || crate::service::key_notation::same_key_any_notation(
                    &pdb_key_name,
                    &edb_key_name,
                );
            if !same_key {
                mismatches.push("key".to_string());
            }
            // The PDB stores "no track number" as 0, which reads as `None`;
            // rekordbox writes 0 to the eDB for the same.
            if pdb_detail.track_number != edb_detail.track_number.filter(|n| *n > 0) {
                mismatches.push("trackNumber".to_string());
            }
            if pdb_detail.tempo_x100 != edb_bpm_x100 {
                mismatches.push("tempoX100".to_string());
            }
            if pdb_detail.duration_seconds != edb_duration_seconds {
                mismatches.push("durationSeconds".to_string());
            }
            if analysis_path_mismatch {
                mismatches.push("analysisPath".to_string());
            }
            if media_path_mismatch {
                mismatches.push("mediaPath".to_string());
            }
            if artwork_mismatch {
                if pdb_has_artwork && !edb_has_artwork {
                    mismatches.push("artworkMissingEdb".to_string());
                } else {
                    mismatches.push("artworkMissingPdb".to_string());
                }
            }
            if artist_id_unresolved {
                mismatches.push("artistDictId".to_string());
            }
            if album_id_unresolved {
                mismatches.push("albumDictId".to_string());
            }
            if key_id_unresolved {
                mismatches.push("keyDictId".to_string());
            }
            if artwork_id_unresolved {
                mismatches.push("artworkDictId".to_string());
            }
            if pdb_missing_required {
                mismatches.push(format!("pdbMissing({})", pdb_gaps.join("+")));
            }
            if edb_missing_required {
                mismatches.push(format!("edbMissing({})", edb_gaps.join("+")));
            }

            if !mismatches.is_empty() {
                let entry = format!(
                    "{} [{}]",
                    sample_track_label(&pdb_track_key, pdb_detail),
                    mismatches.join(", ")
                );
                // Prioritize gap/dict entries over pure artwork mismatches
                let is_gap = pdb_missing_required
                    || edb_missing_required
                    || artist_id_unresolved
                    || album_id_unresolved
                    || key_id_unresolved
                    || artwork_id_unresolved;
                if is_gap {
                    sample_metadata_mismatches.insert(0, entry);
                } else if sample_metadata_mismatches.len() < 5 {
                    sample_metadata_mismatches.push(entry);
                }
                if sample_metadata_mismatches.len() > 10 {
                    sample_metadata_mismatches.truncate(10);
                }
            }
        }

        // A playlist may list a track more than once on purpose, so a repeat
        // is only a stale duplicate when the PDB has more rows for that track
        // than the eDB: the app writes the eDB the same list, and the repair
        // takes its counts from there.
        let pdb_duplicate_entries = match (pdb_info, edb_info) {
            (Some(pdb), Some(edb)) => {
                let edb_counts = track_counts(&edb.track_keys);
                track_counts(&pdb.track_keys)
                    .iter()
                    .filter_map(|(key, pdb_count)| {
                        edb_counts
                            .get(key)
                            .map(|edb_count| pdb_count.saturating_sub(*edb_count))
                    })
                    .sum()
            }
            _ => 0,
        };
        // Both databases have the playlist. Its id may differ: rekordbox
        // numbers each database's playlists separately.
        let playlist_in_both = pdb_info.is_some() && edb_info.is_some();
        let sort_order_match = match (pdb_position.get(&key), edb_position.get(&key)) {
            (Some(pdb), Some(edb)) => pdb == edb,
            _ => false,
        };

        let structural_pass = only_in_pdb == 0
            && only_in_edb == 0
            && !order_mismatch
            && pdb_duplicate_entries == 0
            && path_mismatch_tracks == 0
            && dictionary_id_issue_tracks == 0
            && sort_order_match;

        let same_name_copies = same_name_count
            .get(&key)
            .copied()
            .unwrap_or(0)
            .saturating_sub(usize::from(pdb_info.is_some()) + usize::from(edb_info.is_some()));
        let pdb_entries = pdb_info.map_or(0, |info| info.entries);
        let resolved_pdb_entries = pdb_info.map_or(0, |info| info.resolved_entries);
        let status = if !structural_pass || resolved_pdb_entries < pdb_entries {
            DiagStatus::Fail
        } else if pdb_missing_core_metadata > 0
            || edb_missing_core_metadata > 0
            || same_name_copies > 0
        {
            DiagStatus::Warn
        } else {
            DiagStatus::Pass
        };

        let larger_side = pdb_unique_list.len().max(edb_unique_list.len());
        let matched_text = match (matched_tracks * 100).checked_div(larger_side) {
            Some(percent) => {
                tr::diagnostics_matched_percent(matched_tracks, percent.min(100)).render()
            }
            None => matched_tracks.to_string(),
        };
        details.push(UsbParityPlaylistDetail {
            name: display,
            pdb_tracks: pdb_unique_list.len(),
            edb_tracks: edb_unique_list.len(),
            matched_tracks,
            only_in_pdb,
            only_in_edb,
            order_mismatch,
            parent_match: None,
            pdb_playlist_id: pdb_info.map(|info| info.playlist_id),
            edb_playlist_id: edb_info.and_then(|info| info.playlist_id),
            pdb_sort_order: pdb_info.map(|info| info.sort_order),
            edb_sort_order: edb_info.and_then(|info| info.sort_order),
            pdb_duplicate_entries,
            edb_missing_core_metadata,
            pdb_missing_core_metadata,
            artwork_mismatch_tracks,
            rating_colour_mismatch_tracks,
            field_note_tracks,
            same_name_copies,
            path_mismatch_tracks,
            dictionary_id_issue_tracks,
            playlist_in_both,
            sort_order_match,
            sample_only_in_pdb,
            sample_only_in_edb,
            sample_metadata_mismatches,
            pdb_entries,
            resolved_pdb_entries,
            status,
            matched_text,
        });
    }
    // Keep strict parity playlist details in playlist order, not alphabetical:
    // 1) prefer PDB sort order when present (device-facing ordering source)
    // 2) fallback to eDB sort order for eDB-only playlists
    // 3) stable tie-breakers
    let bucket = |d: &UsbParityPlaylistDetail| match (d.pdb_sort_order, d.edb_sort_order) {
        (Some(_), _) => 0u8,
        (None, Some(_)) => 1,
        (None, None) => 2,
    };
    details.sort_by(|a, b| {
        bucket(a)
            .cmp(&bucket(b))
            .then_with(|| {
                a.pdb_sort_order
                    .unwrap_or(u32::MAX)
                    .cmp(&b.pdb_sort_order.unwrap_or(u32::MAX))
            })
            .then_with(|| {
                a.edb_sort_order
                    .unwrap_or(u32::MAX)
                    .cmp(&b.edb_sort_order.unwrap_or(u32::MAX))
            })
            .then_with(|| {
                a.pdb_playlist_id
                    .unwrap_or(u32::MAX)
                    .cmp(&b.pdb_playlist_id.unwrap_or(u32::MAX))
            })
            .then_with(|| {
                a.edb_playlist_id
                    .unwrap_or(u32::MAX)
                    .cmp(&b.edb_playlist_id.unwrap_or(u32::MAX))
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    let ParityTotals {
        fail_playlists,
        total_only_in_pdb,
        total_only_in_edb,
        entry_order_mismatches,
        sort_order_mismatches,
        order_mismatches,
        total_duplicate_entries,
        total_pdb_missing_core_metadata,
        total_edb_missing_core_metadata,
        total_artwork_mismatches,
        total_path_mismatches,
        total_dictionary_id_issues,
        playlists_not_in_both,
    } = ParityTotals::from_details(&details);

    let mut checks = Vec::<DiagCheck>::new();
    let row = |label: &str, count: usize, bad: DiagStatus| DiagSummaryRow {
        label: label.to_string(),
        status: DiagStatus::pass_or(count == 0, bad),
        count,
    };
    // Backend-only (CLI tools), so their labels stay English.
    let summary_rows = vec![
        row("Failing playlists", fail_playlists, DiagStatus::Fail),
        row(
            "Membership only-in-PDB",
            total_only_in_pdb,
            DiagStatus::Fail,
        ),
        row(
            "Membership only-in-eDB",
            total_only_in_edb,
            DiagStatus::Fail,
        ),
        row("Order mismatches", order_mismatches, DiagStatus::Fail),
        row(
            "Duplicate PDB entries",
            total_duplicate_entries,
            DiagStatus::Fail,
        ),
        row(
            "PDB metadata gaps",
            total_pdb_missing_core_metadata,
            DiagStatus::Warn,
        ),
        row(
            "eDB source gaps",
            total_edb_missing_core_metadata,
            DiagStatus::Warn,
        ),
        row("Path mismatches", total_path_mismatches, DiagStatus::Fail),
        row(
            "Artwork presence mismatches",
            total_artwork_mismatches,
            DiagStatus::Warn,
        ),
        row(
            "Unresolved PDB dictionary ids",
            total_dictionary_id_issues,
            DiagStatus::Fail,
        ),
        row(
            "Rating/colour mismatches",
            rating_colour.mismatched_tracks,
            DiagStatus::Warn,
        ),
        // A note: other synced fields that differ never fail parity.
        DiagSummaryRow {
            label: if field_notes.by_field.is_empty() {
                "Other track field differences (note)".to_string()
            } else {
                format!(
                    "Other track field differences (note: {})",
                    field_notes
                        .by_field
                        .iter()
                        .map(|(field, n)| format!("{field} {n}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            },
            status: DiagStatus::Pass,
            count: field_notes.mismatched_tracks,
        },
    ];
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_identity(),
        DiagStatus::pass_or(playlists_not_in_both == 0, DiagStatus::Fail),
        tr::diagnostics_check_parity_identity_detail(playlists_not_in_both),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_membership(),
        DiagStatus::pass_or(
            total_only_in_pdb == 0 && total_only_in_edb == 0,
            DiagStatus::Fail,
        ),
        tr::diagnostics_check_parity_membership_detail(total_only_in_pdb, total_only_in_edb),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_ordering(),
        DiagStatus::pass_or(order_mismatches == 0, DiagStatus::Fail),
        tr::diagnostics_check_parity_ordering_detail(entry_order_mismatches, sort_order_mismatches),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_duplicates(),
        DiagStatus::pass_or(total_duplicate_entries == 0, DiagStatus::Fail),
        tr::diagnostics_check_parity_duplicates_detail(total_duplicate_entries),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_pdb_metadata(),
        DiagStatus::pass_or(total_pdb_missing_core_metadata == 0, DiagStatus::Warn),
        tr::diagnostics_check_parity_pdb_metadata_detail(total_pdb_missing_core_metadata),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_paths(),
        DiagStatus::pass_or(total_path_mismatches == 0, DiagStatus::Fail),
        tr::diagnostics_check_parity_paths_detail(total_path_mismatches),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_artwork(),
        DiagStatus::pass_or(total_artwork_mismatches == 0, DiagStatus::Warn),
        tr::diagnostics_check_parity_artwork_detail(total_artwork_mismatches),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_dictionary(),
        DiagStatus::pass_or(total_dictionary_id_issues == 0, DiagStatus::Fail),
        tr::diagnostics_check_parity_dictionary_detail(total_dictionary_id_issues),
    ));
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_edb_metadata(),
        DiagStatus::pass_or(total_edb_missing_core_metadata == 0, DiagStatus::Warn),
        tr::diagnostics_check_parity_edb_metadata_detail(total_edb_missing_core_metadata),
    ));
    checks.extend(playlist_resolution_checks(&details));
    // Minor (a rating or colour differs), so it doesn't count toward the overall status.
    // A playlist's own status also counts: same-named copies have no check.
    let overall = DiagStatus::worst_of(
        &checks
            .iter()
            .map(|c| &c.status)
            .chain(details.iter().map(|d| &d.status))
            .collect::<Vec<_>>(),
    );
    checks.push(DiagCheck::new(
        tr::diagnostics_check_parity_rating_colour(),
        DiagStatus::pass_or(rating_colour.mismatched_tracks == 0, DiagStatus::Warn),
        tr::diagnostics_check_parity_rating_colour_detail(
            rating_colour.mismatched_tracks,
            rating_colour.rating_mismatches,
            rating_colour.colour_mismatches,
        ),
    ));

    (checks, summary_rows, details, overall)
}

/// Resolution: PDB playlist entries whose track row exists. A PDB-only
/// check, so it also runs when there is no eDB to compare with.
pub(crate) fn playlist_resolution_checks(details: &[UsbParityPlaylistDetail]) -> Vec<DiagCheck> {
    let total: usize = details.iter().map(|d| d.pdb_entries).sum();
    let resolved: usize = details.iter().map(|d| d.resolved_pdb_entries).sum();
    let unresolved = details
        .iter()
        .filter(|d| d.resolved_pdb_entries < d.pdb_entries)
        .count();
    let rate = if total > 0 {
        resolved as f64 / total as f64
    } else {
        1.0
    };
    let mut checks = vec![DiagCheck::new(
        tr::diagnostics_check_overall_resolution(),
        DiagStatus::pass_or(unresolved == 0, DiagStatus::Fail),
        tr::diagnostics_check_overall_resolution_detail(
            resolved,
            total,
            Num::fixed(rate * 100.0, 1),
            details
                .iter()
                .filter(|d| d.pdb_playlist_id.is_some())
                .count(),
        ),
    )];
    // The window says how many; the Event Log names each playlist
    // (`playlist_comparison_warnings`).
    if unresolved > 0 {
        checks.push(
            DiagCheck::new(
                tr::diagnostics_check_unresolved_playlists(),
                DiagStatus::Fail,
                tr::diagnostics_check_unresolved_playlists_detail(unresolved),
            )
            .with_link("event-log"),
        );
    }
    checks
}

/// The Event Log lines naming each playlist the comparison flags as missing
/// from one database or holding entries whose track is missing.
pub(crate) fn playlist_comparison_warnings(
    details: &[UsbParityPlaylistDetail],
    compared: bool,
) -> Vec<WarningEntry> {
    details
        .iter()
        .filter_map(|d| {
            let text = if compared && d.pdb_playlist_id.is_none() {
                tr::diagnostics_warning_playlist_edb_only(&d.name, d.edb_tracks)
            } else if d.resolved_pdb_entries < d.pdb_entries {
                tr::diagnostics_warning_playlist_unresolved(
                    &d.name,
                    d.resolved_pdb_entries,
                    d.pdb_entries,
                    Num::fixed(
                        d.resolved_pdb_entries as f64 * 100.0 / d.pdb_entries as f64,
                        1,
                    ),
                )
            } else {
                return None;
            };
            Some(logging::log_text(
                Level::Warn,
                "usb-diagnostics",
                "usb.diagnostics.playlist-resolution",
                &text,
            ))
        })
        .collect()
}

/// An empty folder only one of the two databases has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderInOneDatabase {
    /// Its path, as shown ("Style A / Opening").
    pub(crate) name: String,
    /// The PDB has it (else the eDB).
    pub(crate) in_pdb: bool,
}

/// The empty folders only one database has, matched by path like the
/// playlists (`PlaylistPath::key`). A folder with a playlist anywhere below
/// it isn't one: when only one database has it, its playlists are already
/// missing on some players, so counting the folder too would report one
/// problem twice. Players reading the other database don't show these, and
/// an order edit can't move anything into them. The check reports them and
/// the strict parity repair writes each into the other database, so both use
/// this one detector.
pub(crate) fn folders_in_one_database(
    pdb_tree: &[crate::pdb::reader::PdbPlaylistTreeRow],
    edb_tree: &[crate::pdb::reader::PdbPlaylistTreeRow],
) -> Vec<FolderInOneDatabase> {
    /// Every folder by path key: its shown path, and whether it is empty
    /// (no playlist anywhere below it).
    fn folders(rows: &[crate::pdb::reader::PdbPlaylistTreeRow]) -> HashMap<String, (String, bool)> {
        let tree = crate::usb_playlist_path::PlaylistTree::new(rows);
        let by_id = rows
            .iter()
            .filter(|row| row.is_folder)
            .map(|row| (row.id, row))
            .collect::<HashMap<_, _>>();
        let mut holding = HashSet::<u32>::new();
        for playlist in rows.iter().filter(|row| !row.is_folder) {
            let mut parent = playlist.parent_id;
            // A damaged tree can loop; a folder already marked ends the walk.
            while let Some(folder) = by_id.get(&parent) {
                if !holding.insert(folder.id) {
                    break;
                }
                parent = folder.parent_id;
            }
        }
        rows.iter()
            .filter(|row| row.is_folder)
            .map(|row| {
                let path = tree.path(row);
                (path.key(), (path.display(), !holding.contains(&row.id)))
            })
            .collect()
    }
    let pdb = folders(pdb_tree);
    let edb = folders(edb_tree);
    let only = |ours: &HashMap<String, (String, bool)>,
                theirs: &HashMap<String, (String, bool)>,
                in_pdb| {
        ours.iter()
            .filter(|(key, (_, empty))| *empty && !theirs.contains_key(*key))
            .map(|(_, (name, _))| FolderInOneDatabase {
                name: name.clone(),
                in_pdb,
            })
            .collect::<Vec<_>>()
    };
    let mut found = only(&pdb, &edb, true);
    found.extend(only(&edb, &pdb, false));
    found.sort_by(|a, b| (&a.name, !a.in_pdb).cmp(&(&b.name, !b.in_pdb)));
    found
}

/// Technical details' line for [`folders_in_one_database`].
pub(crate) fn folder_parity_check(folders: &[FolderInOneDatabase]) -> DiagCheck {
    DiagCheck::new(
        tr::diagnostics_check_parity_folders(),
        DiagStatus::pass_or(folders.is_empty(), DiagStatus::Fail),
        tr::diagnostics_check_parity_folders_detail(folders.len()),
    )
}

/// The Event Log's line for each folder only one database has.
pub(crate) fn folder_parity_warnings(folders: &[FolderInOneDatabase]) -> Vec<WarningEntry> {
    folders
        .iter()
        .map(|folder| {
            let text = if folder.in_pdb {
                tr::diagnostics_warning_folder_pdb_only(&folder.name)
            } else {
                tr::diagnostics_warning_folder_edb_only(&folder.name)
            };
            logging::log_text(
                Level::Warn,
                "usb-diagnostics",
                "usb.diagnostics.playlist-resolution",
                &text,
            )
        })
        .collect()
}
