//! Page/row primitives shared by the in-place paths: rewriting a
//! variable-row page, track-row string slot patches and reading a PDB's
//! playlist entries.

use super::*;

pub(crate) fn patch_track_row_slot_bytes_if_len_matches(
    row: &mut [u8],
    slot_index: usize,
    desired: &[u8],
) -> bool {
    if row.len() < 136 {
        return false;
    }
    let Some(slot_start) = pdb::row::track_string_offset(row, slot_index) else {
        return false;
    };
    let slot_end = if slot_index + 1 < pdb::row::TRACK_STRING_SLOTS {
        let Some(next) = pdb::row::track_string_offset(row, slot_index + 1) else {
            return false;
        };
        next
    } else {
        row.len()
    };
    if slot_start >= slot_end || slot_end > row.len() {
        return false;
    }
    let Some(dst) = row.get_mut(slot_start..slot_end) else {
        return false;
    };
    if dst.len() != desired.len() {
        return false;
    }
    dst.copy_from_slice(desired);
    true
}
/// The live playlist entries on `page`.
fn parse_t08_entries_from_page(page: &[u8]) -> Vec<PdbPlaylistEntryRow> {
    if !pdb::page::is_data_page(page) {
        return Vec::new();
    }
    pdb::page::present_rows(page)
        .iter()
        .filter_map(|row| pdb::row::playlist_entry(row))
        .collect()
}

pub(crate) fn collect_t08_entry_keys(bytes: &[u8], page_size: usize) -> Vec<PdbPlaylistEntryRow> {
    let Some((_ec, first, last)) = table_ptr_fields(bytes, pdb::table::PLAYLIST_ENTRIES) else {
        return Vec::new();
    };
    let chain = collect_chain_pages(bytes, page_size, first, last).unwrap_or_default();
    let mut out = Vec::new();
    for &page_idx in chain.iter().skip(1) {
        let Some(off) = page_offset(page_idx, page_size) else {
            continue;
        };
        let Some(page) = bytes.get(off..off + page_size) else {
            continue;
        };
        out.extend(parse_t08_entries_from_page(page));
    }
    out
}

/// Whether every heap offset, `used_s` and `free_s` on a page of `page_size`
/// bytes fits the u16 fields that hold them. The in-place writers take the
/// page size from the file header, so they check this before casting.
pub(super) fn page_size_fits_u16_fields(page_size: usize) -> bool {
    page_size <= usize::from(u16::MAX)
}

pub(crate) fn rewrite_variable_page_rows_in_place(
    bytes: &mut [u8],
    page_index: u32,
    rows: &[Vec<u8>],
    page_size: usize,
) -> bool {
    if !page_size_fits_u16_fields(page_size) {
        return false;
    }
    let Some(off) = page_offset(page_index, page_size) else {
        return false;
    };
    let Some(page) = bytes.get_mut(off..off + page_size) else {
        return false;
    };
    let mut payload = Vec::<u8>::new();
    let mut row_offsets = Vec::<u16>::with_capacity(rows.len());
    for row in rows {
        if row.is_empty() {
            continue;
        }
        if payload.len() > u16::MAX as usize {
            return false;
        }
        row_offsets.push(payload.len() as u16);
        payload.extend_from_slice(row);
        payload.resize(align4(payload.len()), 0);
    }
    let used_s = payload.len();
    let footer_size = footer_size(row_offsets.len());
    if HEAP_START + used_s + footer_size > page_size {
        return false;
    }

    pdb::page::write_slot_counts(page, row_offsets.len(), row_offsets.len());
    let free_s = page_size.saturating_sub(HEAP_START + used_s + footer_size);
    pdb::page::set_heap_sizes(page, used_s as u16, free_s as u16);
    // Every slot's tranrf bit is set below, so the transaction rule gives
    // `(trc, 0)`: the shape t06/t07/t16/t17/t18 keep. Callers writing a
    // `u5 = 1` table restamp it (`apply_page_footer_convention`).
    pdb::page::write_transaction_header(page, row_offsets.len() as u16, 0);

    if page_size > HEAP_START {
        page[HEAP_START..].fill(0u8);
    }
    if !payload.is_empty() {
        page[HEAP_START..HEAP_START + payload.len()].copy_from_slice(&payload);
    }
    pdb::page::write_footer_all_present(page, &row_offsets);
    true
}

/// Put all of `rows` on the first of a chain's `data_pages`, in order, and
/// empty the others, keeping the chain as it is. An error when the rows don't
/// fit one page or a page can't be rewritten.
pub(crate) fn replace_chain_rows(
    bytes: &mut [u8],
    page_size: usize,
    data_pages: &[u32],
    rows: &[Vec<u8>],
) -> BackendResult<()> {
    let Some((&first, later)) = data_pages.split_first() else {
        return Ok(());
    };
    if !rewrite_variable_page_rows_in_place(bytes, first, rows, page_size) {
        return Err(BackendError::Internal(format!(
            "PDB chain rewrite failed: {} rows do not fit on page {first}",
            rows.len()
        )));
    }
    for &page_idx in later {
        if !rewrite_variable_page_rows_in_place(bytes, page_idx, &[], page_size) {
            return Err(BackendError::Internal(format!(
                "PDB chain rewrite failed: could not empty page {page_idx}"
            )));
        }
    }
    Ok(())
}
