//! Track-row normalization: duplicate rows for the same path, track ids
//! shared by different paths, and canonical rows left on orphaned t00 pages.
//!
//! This runs before strict parity. The mirror write and the additive writer
//! address tracks by id on the live table chain, so they need one live row
//! per path with a unique id. An orphaned canonical row is moved onto the
//! chain through the existing append writer, keeping its id so old playlist
//! entries that still point at it stay valid.

use super::*;
use crate::service::export_helpers::EdbContentFields;

/// What the track-row normalization changes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct PdbTrackRowRepair {
    /// Duplicate rows for the same path that are tombstoned.
    pub(super) duplicate_rows: usize,
    /// Canonical rows given a different id (collision or eDB content id).
    pub(super) reassigned_ids: usize,
    /// Canonical rows moved from an orphaned page onto the live chain.
    pub(super) orphan_rows: usize,
    /// Track paths affected by any of the above.
    pub(super) affected_tracks: usize,
}

impl PdbTrackRowRepair {
    pub(super) fn is_empty(&self) -> bool {
        self.duplicate_rows == 0 && self.reassigned_ids == 0 && self.orphan_rows == 0
    }
}

struct TrackSlot {
    page: usize,
    slot: usize,
    row_start: usize,
    row_len: usize,
    key: String,
    id: u32,
}

struct TrackRowPlan {
    remove_slots: Vec<(usize, usize)>,
    patches: Vec<(usize, u32)>,
    appended_rows: Vec<Vec<u8>>,
    repair: PdbTrackRowRepair,
}

/// Detect whether [`apply_pdb_track_row_repair`] would change anything.
pub(super) fn detect_pdb_track_row_repair(
    bytes: &[u8],
    edb_rows: &HashMap<i64, EdbContentFields>,
) -> PdbTrackRowRepair {
    plan_pdb_track_row_repair(bytes, edb_rows)
        .map(|plan| plan.repair)
        .unwrap_or_default()
}

/// Normalize the PDB track rows. Returns the PDB bytes and what changed.
pub(super) fn apply_pdb_track_row_repair(
    bytes: &[u8],
    edb_rows: &HashMap<i64, EdbContentFields>,
) -> BackendResult<(Vec<u8>, PdbTrackRowRepair)> {
    let Some(plan) = plan_pdb_track_row_repair(bytes, edb_rows) else {
        return Ok((bytes.to_vec(), PdbTrackRowRepair::default()));
    };
    if plan.repair.is_empty() {
        return Ok((bytes.to_vec(), plan.repair));
    }
    let mut out = bytes.to_vec();
    for (at, id) in &plan.patches {
        let id_at = at + crate::pdb::row::TRACK_ID_AT;
        if let Some(dst) = out.get_mut(id_at..id_at + 4) {
            dst.copy_from_slice(&id.to_le_bytes());
        }
    }
    let removed = crate::pdb::writer::remove_row_slots_inplace(
        &mut out,
        crate::pdb::table::TRACKS,
        &plan.remove_slots,
    );
    if removed != plan.remove_slots.len() {
        logging::debug(
            "usb-repair",
            format!(
                "track-row repair: tombstoned {removed} of {} duplicate/orphan rows",
                plan.remove_slots.len()
            ),
        );
    }
    if !plan.appended_rows.is_empty() {
        let page_size = crate::pdb::file::file_page_size(&out).unwrap_or(0);
        crate::pdb::writer::append_rows_to_chain_in_place(
            &mut out,
            crate::pdb::table::TRACKS,
            &plan.appended_rows,
            page_size,
        )
        .map_err(|err| {
            BackendError::Internal(format!(
                "track-row repair: could not move orphaned track rows onto the live chain: {err}"
            ))
        })?;
    }
    Ok((out, plan.repair))
}

/// Compatibility wrapper for the strict-parity collector, which also runs
/// standalone in tests and for a missing database.
pub(super) fn normalize_pdb_track_rows(
    bytes: &[u8],
    edb_rows: &HashMap<i64, EdbContentFields>,
) -> BackendResult<Vec<u8>> {
    apply_pdb_track_row_repair(bytes, edb_rows).map(|(bytes, _)| bytes)
}

fn plan_pdb_track_row_repair(
    bytes: &[u8],
    edb_rows: &HashMap<i64, EdbContentFields>,
) -> Option<TrackRowPlan> {
    let page_size = crate::pdb::file::file_page_size(bytes)?;

    let mut edb_by_path = HashMap::<String, u32>::new();
    for (&content_id, row) in edb_rows {
        let Some(path) = row.path.as_deref() else {
            continue;
        };
        let key = crate::service::diagnostics::normalize_contents_path(path);
        if !key.is_empty() {
            edb_by_path.insert(key, content_id as u32);
        }
    }

    let mut slots = Vec::<TrackSlot>::new();
    for (page_idx, page) in crate::pdb::page::data_pages(bytes) {
        if crate::pdb::page::table_type(page) != Some(crate::pdb::table::TRACKS) {
            continue;
        }
        for slot in crate::pdb::page::row_slots(page) {
            if !slot.present {
                continue;
            }
            let range = slot.range();
            let row = &page[range.clone()];
            let Some(id) = crate::pdb::row::track_id(row) else {
                continue;
            };
            let path = crate::pdb::row::track_string_offset(row, 20)
                .and_then(|offset| crate::pdb::row::get_string_from_pdb(row, offset))
                .unwrap_or_default();
            let key = crate::service::diagnostics::normalize_contents_path(&path);
            slots.push(TrackSlot {
                page: page_idx as usize,
                slot: slot.footer.index,
                row_start: page_idx as usize * page_size + range.start,
                row_len: range.len(),
                key,
                id,
            });
        }
    }
    if slots.is_empty() {
        return None;
    }

    let mut by_key = HashMap::<String, Vec<usize>>::new();
    for (idx, slot) in slots.iter().enumerate() {
        let key = if slot.key.is_empty() {
            format!("\0empty{idx}")
        } else {
            slot.key.clone()
        };
        by_key.entry(key).or_default().push(idx);
    }

    // Deterministic group order: earliest row in the file first.
    let mut groups = by_key.into_iter().collect::<Vec<_>>();
    groups.sort_by_key(|(_, indices)| indices[0]);

    let mut used_ids = HashSet::<u32>::new();
    let mut next_id = slots
        .iter()
        .map(|slot| slot.id)
        .chain(edb_rows.keys().filter_map(|id| u32::try_from(*id).ok()))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut desired_by_group = HashMap::<String, u32>::new();
    // eDB-matched paths first: their content_id is the id the rest of the
    // databases already use.
    for (key, _) in &groups {
        if key.starts_with("\0empty") {
            continue;
        }
        if let Some(&id) = edb_by_path.get(key) {
            desired_by_group.insert(key.clone(), id);
            used_ids.insert(id);
        }
    }
    for (key, indices) in &groups {
        if desired_by_group.contains_key(key) {
            continue;
        }
        let current = slots[indices[0]].id;
        let id = if !used_ids.contains(&current) {
            current
        } else {
            let mut candidate = next_id;
            while used_ids.contains(&candidate) {
                candidate = candidate.saturating_add(1);
            }
            next_id = candidate.saturating_add(1);
            candidate
        };
        used_ids.insert(id);
        desired_by_group.insert(key.clone(), id);
    }

    let chain_pages = crate::pdb::file::table_ptr_fields(bytes, crate::pdb::table::TRACKS)
        .and_then(|(_, first, last)| crate::pdb::file::collect_chain(bytes, page_size, first, last))
        .map(|pages| pages.into_iter().collect::<HashSet<u32>>())
        .unwrap_or_default();
    let can_move = page_size == crate::pdb::convention::PAGE_SIZE && !chain_pages.is_empty();
    let on_chain = |i: usize| chain_pages.contains(&(slots[i].page as u32));

    let mut plan = TrackRowPlan {
        remove_slots: Vec::new(),
        patches: Vec::new(),
        appended_rows: Vec::new(),
        repair: PdbTrackRowRepair::default(),
    };

    for (key, indices) in &groups {
        let desired = desired_by_group[key];
        let canonical_idx = indices
            .iter()
            .copied()
            .find(|&i| on_chain(i) && slots[i].id == desired)
            .or_else(|| indices.iter().copied().find(|&i| on_chain(i)))
            .or_else(|| indices.iter().copied().find(|&i| slots[i].id == desired))
            .or_else(|| indices.first().copied());
        let Some(canonical_idx) = canonical_idx else {
            continue;
        };
        let canonical = &slots[canonical_idx];
        let mut changed = false;

        if on_chain(canonical_idx) {
            if canonical.id != desired {
                plan.patches.push((canonical.row_start, desired));
                plan.repair.reassigned_ids += 1;
                changed = true;
            }
            for &idx in indices {
                if idx != canonical_idx {
                    plan.remove_slots.push((slots[idx].page, slots[idx].slot));
                    plan.repair.duplicate_rows += 1;
                    changed = true;
                }
            }
        } else if can_move {
            let row = &bytes[canonical.row_start..canonical.row_start + canonical.row_len];
            let mut moved = row.to_vec();
            let id_at = crate::pdb::row::TRACK_ID_AT;
            if let Some(dst) = moved.get_mut(id_at..id_at + 4) {
                dst.copy_from_slice(&desired.to_le_bytes());
            }
            if canonical.id != desired {
                plan.repair.reassigned_ids += 1;
            }
            plan.appended_rows.push(moved);
            plan.remove_slots.push((canonical.page, canonical.slot));
            plan.repair.orphan_rows += 1;
            changed = true;
            for &idx in indices {
                if idx != canonical_idx {
                    plan.remove_slots.push((slots[idx].page, slots[idx].slot));
                    plan.repair.duplicate_rows += 1;
                }
            }
        } else {
            // No usable chain to append to: normalize ids in place and leave
            // the canonical row where it is.
            if canonical.id != desired {
                plan.patches.push((canonical.row_start, desired));
                plan.repair.reassigned_ids += 1;
                changed = true;
            }
            for &idx in indices {
                if idx != canonical_idx {
                    plan.remove_slots.push((slots[idx].page, slots[idx].slot));
                    plan.repair.duplicate_rows += 1;
                    changed = true;
                }
            }
        }
        if changed {
            plan.repair.affected_tracks += 1;
        }
    }
    Some(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edb::EdbContentFields;
    use crate::pdb::encoding::PdbTrackRowData;
    use crate::pdb::writer::PdbData;

    fn track(id: u32, path: &str) -> PdbTrackRowData {
        PdbTrackRowData {
            composer_id: 0,
            label_id: 0,
            remixer_id: 0,
            header_flags_u32: None,
            id,
            artist_id: 0,
            album_id: 0,
            artwork_id: 0,
            key_id: 0,
            genre_id: 0,
            title: path.to_string(),
            anlz_path: String::new(),
            file_path: path.to_string(),
            content_link: None,
            sample_rate_hz: None,
            file_size_bytes: None,
            master_content_id: None,
            master_db_id: None,
            bitrate_kbps: None,
            track_number: None,
            bpm: None,
            release_year: None,
            bit_depth: None,
            duration_seconds: Some(180),
            file_type: None,
            isrc: None,
            date_added: None,
            analyze_date: None,
            release_date: None,
            dj_comment: None,
            file_name: None,
            publish_track_info_on: None,
            autoload_hotcues_on: None,
            color_id: None,
            rating: None,
        }
    }

    #[test]
    fn collapses_duplicate_rows_and_resolves_colliding_track_ids() {
        let mut data = PdbData::empty();
        data.colors = crate::pdb::writer::standard_colors();
        data.columns_raw_rows = crate::pdb::writer::standard_columns_raw();
        data.tracks = vec![
            track(5, "/Contents/A.mp3"),
            track(5, "/Contents/A.mp3"),
            track(5, "/Contents/B.mp3"),
            track(5, "/Contents/C.mp3"),
            track(5, "/Contents/C.mp3"),
            track(10, "/Contents/D.mp3"),
        ];
        let bytes = crate::pdb::writer::write_pdb(&data).expect("write PDB");
        let edb_rows = HashMap::from([
            (
                10,
                EdbContentFields {
                    content_id: 10,
                    path: Some("/Contents/A.mp3".to_string()),
                    ..Default::default()
                },
            ),
            (
                20,
                EdbContentFields {
                    content_id: 20,
                    path: Some("/Contents/B.mp3".to_string()),
                    ..Default::default()
                },
            ),
        ]);

        let (normalized, repair) =
            apply_pdb_track_row_repair(&bytes, &edb_rows).expect("normalize");
        assert!(repair.duplicate_rows > 0);
        let parsed = crate::pdb::reader::parse_pdb_bytes(&normalized).expect("parse normalized");
        let mut by_path = parsed
            .tracks
            .iter()
            .map(|t| (t.track_file_path.clone(), t.id))
            .collect::<Vec<_>>();
        by_path.sort_by(|a, b| a.0.cmp(&b.0));

        assert_eq!(
            by_path,
            vec![
                ("/Contents/A.mp3".to_string(), 10),
                ("/Contents/B.mp3".to_string(), 20),
                ("/Contents/C.mp3".to_string(), 5),
                ("/Contents/D.mp3".to_string(), 21),
            ]
        );
        let normalized_again =
            apply_pdb_track_row_repair(&normalized, &edb_rows).expect("normalize again");
        assert!(normalized_again.1.is_empty());
        assert_eq!(normalized_again.0, normalized);
    }
}
