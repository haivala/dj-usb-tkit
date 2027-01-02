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
    /// Track rows whose date slots were normalized.
    pub(super) normalized_dates: usize,
    /// eDB content rows whose releaseDate was normalized.
    pub(super) normalized_edb_dates: usize,
    /// Track paths affected by any of the above.
    pub(super) affected_tracks: usize,
}

impl PdbTrackRowRepair {
    pub(super) fn is_empty(&self) -> bool {
        self.duplicate_rows == 0
            && self.reassigned_ids == 0
            && self.orphan_rows == 0
            && self.normalized_dates == 0
            && self.normalized_edb_dates == 0
    }
}

struct TrackSlot {
    page: usize,
    slot: usize,
    row_start: usize,
    row_len: usize,
    key: String,
    alias_key: String,
    id: u32,
}

struct TrackRowPlan {
    remove_slots: Vec<(usize, usize)>,
    patches: Vec<(usize, u32)>,
    row_patches: Vec<(usize, Vec<u8>)>,
    entry_remaps: Vec<(u32, u32)>,
    appended_rows: Vec<Vec<u8>>,
    repair: PdbTrackRowRepair,
}

/// Detect whether [`apply_pdb_track_row_repair`] would change anything.
pub(super) fn detect_pdb_track_row_repair(
    bytes: &[u8],
    edb_rows: &HashMap<i64, EdbContentFields>,
) -> PdbTrackRowRepair {
    let mut repair = plan_pdb_track_row_repair(bytes, edb_rows)
        .map(|plan| plan.repair)
        .unwrap_or_default();
    repair.normalized_edb_dates = edb_release_date_rows_to_normalize(edb_rows);
    if repair.affected_tracks == 0 {
        repair.affected_tracks = repair.normalized_edb_dates;
    }
    repair
}

fn edb_release_date_rows_to_normalize(edb_rows: &HashMap<i64, EdbContentFields>) -> usize {
    edb_rows
        .values()
        .filter(|row| {
            let Some(raw) = row.release_date.as_deref() else {
                return false;
            };
            crate::service::export_helpers::normalize_export_date(Some(raw))
                .is_some_and(|normalized| normalized != raw)
        })
        .count()
}

/// Trim eDB `releaseDate` values to the same 10 characters the PDB writer
/// keeps, so strict parity's note comparison sees matching values after its
/// PDB write.
pub(super) fn normalize_edb_release_dates(
    usb_root: &Path,
    edb_conn: Option<&mut rusqlite::Connection>,
) -> BackendResult<usize> {
    let Some(mut handle) = EdbRw::shared_or_open(edb_conn, usb_root) else {
        return Ok(0);
    };
    let tx = handle.conn().transaction()?;
    let rows = {
        let mut stmt = tx.prepare("SELECT content_id, releaseDate FROM content")?;
        let mapped = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        mapped.filter_map(Result::ok).collect::<Vec<_>>()
    };
    let mut updated = 0;
    for (content_id, raw) in rows {
        let Some(raw) = raw else {
            continue;
        };
        let Some(normalized) = crate::service::export_helpers::normalize_export_date(Some(&raw))
        else {
            continue;
        };
        if normalized == raw {
            continue;
        }
        let values = [("releaseDate", rusqlite::types::Value::Text(normalized))];
        updated += crate::edb::update_content_values(&tx, content_id, &values)?;
    }
    tx.commit()?;
    Ok(updated)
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
    for (at, row) in &plan.row_patches {
        if let Some(dst) = out.get_mut(*at..*at + row.len()) {
            dst.copy_from_slice(row);
        }
    }
    for (at, id) in &plan.patches {
        let id_at = at + crate::pdb::row::TRACK_ID_AT;
        if let Some(dst) = out.get_mut(id_at..id_at + 4) {
            dst.copy_from_slice(&id.to_le_bytes());
        }
    }
    if !plan.entry_remaps.is_empty() {
        let page_size = crate::pdb::file::file_page_size(&out).unwrap_or(0);
        let mut entry_patches = Vec::<(usize, u32)>::new();
        for (page_idx, page) in crate::pdb::page::data_pages(&out) {
            if crate::pdb::page::table_type(page) != Some(crate::pdb::table::PLAYLIST_ENTRIES) {
                continue;
            }
            for slot in crate::pdb::page::row_slots(page) {
                if !slot.present {
                    continue;
                }
                let range = slot.range();
                let row = &page[range.clone()];
                let Some(old) = crate::pdb::row::playlist_entry_track_id(row) else {
                    continue;
                };
                let Some(&(_, new)) = plan.entry_remaps.iter().find(|(from, _)| *from == old)
                else {
                    continue;
                };
                let at = page_idx as usize * page_size
                    + range.start
                    + crate::pdb::row::PLAYLIST_ENTRY_TRACK_AT;
                entry_patches.push((at, new));
            }
        }
        for (at, new) in entry_patches {
            if let Some(dst) = out.get_mut(at..at + 4) {
                dst.copy_from_slice(&new.to_le_bytes());
            }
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
        let key = crate::service::diagnostics::normalize_path_for_strict_presence_match(path);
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
            let alias_key =
                crate::service::diagnostics::normalize_path_for_strict_presence_match(&path);
            slots.push(TrackSlot {
                page: page_idx as usize,
                slot: slot.footer.index,
                row_start: page_idx as usize * page_size + range.start,
                row_len: range.len(),
                key,
                alias_key,
                id,
            });
        }
    }
    if slots.is_empty() {
        return None;
    }

    let mut by_key = HashMap::<String, Vec<usize>>::new();
    for (idx, slot) in slots.iter().enumerate() {
        let key = if slot.alias_key.is_empty() {
            format!("\0empty{idx}")
        } else {
            slot.alias_key.clone()
        };
        by_key.entry(key).or_default().push(idx);
    }

    // Deterministic group order: earliest row in the file first.
    let mut groups = by_key.into_iter().collect::<Vec<_>>();
    groups.sort_by_key(|(_, indices)| indices[0]);

    let chain_pages = crate::pdb::file::table_ptr_fields(bytes, crate::pdb::table::TRACKS)
        .and_then(|(_, first, last)| crate::pdb::file::collect_chain(bytes, page_size, first, last))
        .map(|pages| pages.into_iter().collect::<HashSet<u32>>())
        .unwrap_or_default();
    let can_move = page_size == crate::pdb::convention::PAGE_SIZE && !chain_pages.is_empty();
    let on_chain = |i: usize| chain_pages.contains(&(slots[i].page as u32));

    let mut canonical_by_group = HashMap::<String, usize>::new();
    for (key, indices) in &groups {
        let edb_id = edb_by_path.get(key).copied();
        let canonical_idx = indices
            .iter()
            .copied()
            .find(|&i| slots[i].key == *key && on_chain(i) && Some(slots[i].id) == edb_id)
            .or_else(|| {
                indices
                    .iter()
                    .copied()
                    .find(|&i| slots[i].key == *key && on_chain(i))
            })
            .or_else(|| {
                indices
                    .iter()
                    .copied()
                    .find(|&i| slots[i].key == *key && Some(slots[i].id) == edb_id)
            })
            .or_else(|| indices.iter().copied().find(|&i| on_chain(i)))
            .or_else(|| {
                indices
                    .iter()
                    .copied()
                    .find(|&i| Some(slots[i].id) == edb_id)
            })
            .unwrap_or(indices[0]);
        canonical_by_group.insert(key.clone(), canonical_idx);
    }

    let mut current_counts = HashMap::<u32, usize>::new();
    for (key, _) in &groups {
        let id = slots[canonical_by_group[key]].id;
        *current_counts.entry(id).or_default() += 1;
    }

    let mut used_ids = HashSet::<u32>::new();
    let mut next_id = slots
        .iter()
        .map(|slot| slot.id)
        .chain(edb_rows.keys().filter_map(|id| u32::try_from(*id).ok()))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut desired_by_group = HashMap::<String, u32>::new();
    // Only colliding rows need a new id. Resolve them first, preferring the
    // eDB content id for that path so it is reserved before another path can
    // keep an id that happens to match it. A unique PDB id that merely differs
    // from the eDB content id is left alone: strict parity pairs rows by path.
    for (key, _) in &groups {
        let current = slots[canonical_by_group[key]].id;
        if current_counts[&current] > 1
            && let Some(&id) = edb_by_path.get(key)
            && used_ids.insert(id)
        {
            desired_by_group.insert(key.clone(), id);
        }
    }
    for (key, _) in &groups {
        if desired_by_group.contains_key(key) {
            continue;
        }
        let current = slots[canonical_by_group[key]].id;
        let id = if !used_ids.contains(&current) {
            current
        } else if let Some(&id) = edb_by_path.get(key)
            && !used_ids.contains(&id)
        {
            id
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

    let kept_ids = desired_by_group.values().copied().collect::<HashSet<u32>>();
    let mut entry_remaps = Vec::<(u32, u32)>::new();
    for (key, indices) in &groups {
        let desired = desired_by_group[key];
        for &idx in indices {
            let old = slots[idx].id;
            if old != desired && !kept_ids.contains(&old) && !entry_remaps.contains(&(old, desired))
            {
                entry_remaps.push((old, desired));
            }
        }
    }

    let mut plan = TrackRowPlan {
        remove_slots: Vec::new(),
        patches: Vec::new(),
        row_patches: Vec::new(),
        entry_remaps,
        appended_rows: Vec::new(),
        repair: PdbTrackRowRepair::default(),
    };

    for (key, indices) in &groups {
        let desired = desired_by_group[key];
        let canonical_idx = canonical_by_group[key];
        let canonical = &slots[canonical_idx];
        let mut changed = false;

        if on_chain(canonical_idx) {
            let row = &bytes[canonical.row_start..canonical.row_start + canonical.row_len];
            let mut patched = row.to_vec();
            if normalize_track_row_dates(&mut patched) {
                plan.row_patches.push((canonical.row_start, patched));
                plan.repair.normalized_dates += 1;
                changed = true;
            }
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
            if normalize_track_row_dates(&mut moved) {
                plan.repair.normalized_dates += 1;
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
            let row = &bytes[canonical.row_start..canonical.row_start + canonical.row_len];
            let mut patched = row.to_vec();
            if normalize_track_row_dates(&mut patched) {
                plan.row_patches.push((canonical.row_start, patched));
                plan.repair.normalized_dates += 1;
                changed = true;
            }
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

/// Trim a track row's date slots to the 10 characters the export writers
/// keep (the same rule as `edb::write::normalize_export_date`). The strings
/// stay at their offsets; only the shorter encoding and the unused tail are
/// rewritten, so the row length and every other slot stay valid.
fn normalize_track_row_dates(row: &mut [u8]) -> bool {
    let mut changed = false;
    for slot in [10usize, 11, 15] {
        let Some(offset) = crate::pdb::row::track_string_offset(row, slot) else {
            continue;
        };
        if offset == 0 || offset >= row.len() {
            continue;
        }
        let Some((raw, old_len)) = crate::pdb::row::raw_pdb_string(row, offset) else {
            continue;
        };
        let value = raw.trim_end_matches('\0');
        let Some(normalized) = crate::service::export_helpers::normalize_export_date(Some(value))
        else {
            continue;
        };
        if normalized == value {
            continue;
        }
        let encoded = crate::pdb::encoding::encode_pdb_string(&normalized);
        if encoded.len() > old_len {
            continue;
        }
        row[offset..offset + encoded.len()].copy_from_slice(&encoded);
        row[offset + encoded.len()..offset + old_len].fill(0);
        changed = true;
    }
    changed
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
    fn leaves_unique_ids_alone_when_they_differ_from_edb_content_ids() {
        let mut data = PdbData::empty();
        data.colors = crate::pdb::writer::standard_colors();
        data.columns_raw_rows = crate::pdb::writer::standard_columns_raw();
        data.tracks = vec![track(1, "/Contents/A.mp3"), track(2, "/Contents/B.mp3")];
        let bytes = crate::pdb::writer::write_pdb(&data).expect("write PDB");
        let edb_rows = HashMap::from([
            (
                2,
                EdbContentFields {
                    content_id: 2,
                    path: Some("/Contents/A.mp3".to_string()),
                    ..Default::default()
                },
            ),
            (
                1,
                EdbContentFields {
                    content_id: 1,
                    path: Some("/Contents/B.mp3".to_string()),
                    ..Default::default()
                },
            ),
        ]);

        let repair = detect_pdb_track_row_repair(&bytes, &edb_rows);
        assert!(repair.is_empty(), "{repair:?}");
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

    #[test]
    fn trims_overlong_release_dates_to_the_export_length() {
        let mut data = PdbData::empty();
        data.colors = crate::pdb::writer::standard_colors();
        data.columns_raw_rows = crate::pdb::writer::standard_columns_raw();
        let mut row = track(1, "/Contents/A.mp3");
        row.release_date = Some("wWw.MiD.aZ-01-01".to_string());
        data.tracks = vec![row];
        let bytes = crate::pdb::writer::write_pdb(&data).expect("write PDB");
        let mut edb_rows = HashMap::new();
        edb_rows.insert(
            1,
            EdbContentFields {
                content_id: 1,
                path: Some("/Contents/A.mp3".to_string()),
                release_date: Some("wWw.MiD.aZ-01-01".to_string()),
                ..Default::default()
            },
        );

        assert_eq!(
            detect_pdb_track_row_repair(&bytes, &edb_rows).normalized_edb_dates,
            1
        );
        let (normalized, repair) =
            apply_pdb_track_row_repair(&bytes, &edb_rows).expect("normalize");
        assert_eq!(repair.normalized_dates, 1);
        let parsed = crate::pdb::reader::parse_pdb_bytes(&normalized).expect("parse normalized");
        assert_eq!(parsed.tracks[0].release_date.as_deref(), Some("wWw.MiD.aZ"));
        let normalized_again =
            apply_pdb_track_row_repair(&normalized, &edb_rows).expect("normalize again");
        assert!(normalized_again.1.is_empty());
        assert_eq!(normalized_again.0, normalized);
    }
}
