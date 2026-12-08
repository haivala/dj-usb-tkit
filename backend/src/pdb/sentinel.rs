//! Index (sentinel) pages: the first page of every table chain. Building
//! one, and the B-tree that lists its table's active data pages.

use crate::pdb;
use crate::pdb::convention::PAGE_SIZE;
use crate::pdb::page::INDEX_PAGE_FLAGS;
use crate::utils::{read_u32_le_at, write_u16_le_at};

// Sentinel/index page magic values
pub(crate) const SENTINEL_UNKNOWNA: u16 = 0x1fff;
pub(crate) const SENTINEL_UNKNOWNB: u16 = 0x1fff;
pub(crate) const SENTINEL_MAGIC_03EC: u16 = 0x03ec;
pub(crate) const SENTINEL_MAGIC_03FFFFFF: u32 = 0x03ff_ffff;
pub(crate) const SENTINEL_FIRST_EMPTY: u16 = 0x1fff;
pub(crate) const SENTINEL_EMPTY_ENTRY: u32 = 0x1fff_fff8;
pub(crate) const SENTINEL_TAIL_ZERO_BYTES: usize = 20;

/// Index page offset of the B-tree's write pointer (`u7`, `next_offset`).
pub const WRITE_POINTER_AT: usize = 0x26;
/// Index page offset of the B-tree's entry count (`ne`).
pub const ENTRY_COUNT_AT: usize = 0x38;
/// Index page offset of the B-tree's free-list head.
pub const FREE_HEAD_AT: usize = 0x3a;
/// Index page offset of the first B-tree entry (`page_index * 8`).
pub const ENTRIES_AT: usize = 0x3c;

/// The used B-tree entries of an index page (`page`, a whole page), in
/// slot order: rekordbox keeps free slots ([`SENTINEL_EMPTY_ENTRY`]) between
/// its entries, so these are not always the first `ne` slots.
pub fn btree_entries(page: &[u8]) -> impl Iterator<Item = u32> + '_ {
    page.len()
        .checked_sub(SENTINEL_TAIL_ZERO_BYTES)
        .filter(|&end| end >= ENTRIES_AT)
        .map_or(&[][..], |end| &page[ENTRIES_AT..end])
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&entry| u32::from_le_bytes(entry))
        .filter(|&entry| entry != SENTINEL_EMPTY_ENTRY)
}

/// Build a sentinel/index page.
/// `has_data`: if false, next_page_dup at 0x2c is set to magic 0x03FFFFFF
/// (matches reference-export behavior for empty tables).
pub(crate) fn build_sentinel_page(
    page_index: u32,
    table_type: u32,
    next_page: u32,
    has_data: bool,
) -> Vec<u8> {
    let mut page = vec![0u8; PAGE_SIZE];

    // Common header (0x00-0x1f)
    page[0x04..0x08].copy_from_slice(&page_index.to_le_bytes());
    page[0x08..0x0c].copy_from_slice(&table_type.to_le_bytes());
    page[0x0c..0x10].copy_from_slice(&next_page.to_le_bytes());
    page[0x10..0x14].copy_from_slice(&1u32.to_le_bytes()); // seqpage = 1
    // 0x18-0x1a: num_row_offsets=0, num_rows=0 → all zero
    page[0x1b] = INDEX_PAGE_FLAGS;
    // 0x1c-0x1d: free_size = 0
    // 0x1e-0x1f: used_size = 0

    // Index page extended header (0x20+)
    page[0x20..0x22].copy_from_slice(&SENTINEL_UNKNOWNA.to_le_bytes());
    page[0x22..0x24].copy_from_slice(&SENTINEL_UNKNOWNB.to_le_bytes());
    page[0x24..0x26].copy_from_slice(&SENTINEL_MAGIC_03EC.to_le_bytes());
    // 0x26-0x27: next_offset = 0
    page[0x28..0x2c].copy_from_slice(&page_index.to_le_bytes()); // redundant page_index
    if has_data {
        page[0x2c..0x30].copy_from_slice(&next_page.to_le_bytes()); // redundant next_page
    } else {
        // Reference exports use magic at 0x2c instead of next_page
        page[0x2c..0x30].copy_from_slice(&SENTINEL_MAGIC_03FFFFFF.to_le_bytes());
    }
    page[0x30..0x34].copy_from_slice(&SENTINEL_MAGIC_03FFFFFF.to_le_bytes());
    // 0x34-0x37: zeros
    // 0x38-0x39: num_entries = 0
    page[0x3a..0x3c].copy_from_slice(&SENTINEL_FIRST_EMPTY.to_le_bytes());
    page[0x3c..0x40].copy_from_slice(&SENTINEL_EMPTY_ENTRY.to_le_bytes());

    // Initialized sentinels carry repeated empty-entry markers
    // through the page footer area, with a small trailing zero tail.
    let mut off = 0x40usize;
    while off + 4 <= PAGE_SIZE - SENTINEL_TAIL_ZERO_BYTES {
        page[off..off + 4].copy_from_slice(&SENTINEL_EMPTY_ENTRY.to_le_bytes());
        off += 4;
    }

    page
}

/// Rebuild sentinel B-tree entries for all tables in-memory.
///
/// For tt=0 and tt=19: the B-tree indexes all pages with flags=0x34.
/// Single-page chains have one 0x34 page (the sole data page); multi-page
/// chains have no 0x34 pages (all pages are 0x24), so the sentinel is left
/// as-is (preserving the SENTINEL_EMPTY_ENTRY entry written by the original exporter).
pub(crate) fn rebuild_sentinel_btrees_inplace(bytes: &mut [u8]) {
    rebuild_sentinel_btrees_for_tables(bytes, &[0, 19]);
}

/// [`rebuild_sentinel_btrees_inplace`] for only the listed tables, which
/// must use 0x34 for active pages (tt=0, tt=19).
pub(crate) fn rebuild_sentinel_btrees_for_tables(bytes: &mut [u8], tables: &[u32]) {
    let Some(page_size) = pdb::file::file_page_size(bytes) else {
        return;
    };
    let sentinels: Vec<(u32, u32)> = pdb::page::index_pages(bytes)
        .filter_map(|(index, page)| Some((index, pdb::page::table_type(page)?)))
        .filter(|(_, tt)| tables.contains(tt))
        .collect();

    for (sent_idx, tt) in sentinels {
        let sent_off = sent_idx as usize * page_size;
        let active = pdb::page::active_data_pages(bytes, tt);
        if active.is_empty() {
            continue; // nothing to write — leave sentinel as-is
        }
        if !write_sentinel_btree(bytes, sent_off, page_size, &active) {
            continue;
        }

        // Update sentinel seq to current max data-page seq + 1.
        // All accepted reference exports have non-1 seq on updated sentinels
        // (e.g. tt=0 seq=31, tt=19 seq=15 vs seq=1 on un-updated sentinels).
        // A sentinel with seq=1 while data pages have higher seqs indicates the
        // B-tree was never refreshed, which detected as corruption.
        let max_seq = pdb::page::pages(bytes)
            .filter(|(_, page)| {
                !pdb::page::is_index_page(page) && read_u32_le_at(page, 4).unwrap_or(0) != 0
            })
            .filter_map(|(_, page)| read_u32_le_at(page, 0x10))
            .max()
            .unwrap_or(1);
        let sentinel_seq = max_seq.saturating_add(1);
        bytes[sent_off + 0x10..sent_off + 0x14].copy_from_slice(&sentinel_seq.to_le_bytes());
    }
}

/// Point the sentinel page at `sent_off` at the `active` data pages (sorted
/// page indexes): entries `page * 8`, the rest empty. A B-tree that already
/// indexes exactly these pages stays as it is: rekordbox keeps its own entry
/// order and free slots, and rewriting them changes a valid page for nothing.
/// Returns whether anything was written.
pub(crate) fn write_sentinel_btree(
    bytes: &mut [u8],
    sent_off: usize,
    page_size: usize,
    active: &[u32],
) -> bool {
    let Some(entries) = sentinel_entry_area(bytes, sent_off, page_size) else {
        return false;
    };
    let mut indexed: Vec<u32> = bytes[entries]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&entry| u32::from_le_bytes(entry))
        .filter(|&entry| entry != SENTINEL_EMPTY_ENTRY)
        .map(|entry| entry / 8)
        .collect();
    indexed.sort_unstable();
    indexed != active && fill_sentinel_btree(bytes, sent_off, page_size, active)
}

/// The byte range of the sentinel page at `sent_off` that holds its B-tree
/// entries, when the page is in `bytes`.
fn sentinel_entry_area(
    bytes: &[u8],
    sent_off: usize,
    page_size: usize,
) -> Option<std::ops::Range<usize>> {
    page_size
        .checked_sub(SENTINEL_TAIL_ZERO_BYTES)
        .map(|end| sent_off + end)
        .filter(|&end| end <= bytes.len() && end >= sent_off + ENTRIES_AT)
        .map(|end| sent_off + ENTRIES_AT..end)
}

/// [`write_sentinel_btree`] whatever the B-tree holds now, so `ne`, the
/// free-list head and `u7` are rewritten too. The stale-B-tree repair uses
/// this: the entries may be right while those fields aren't.
pub(crate) fn fill_sentinel_btree(
    bytes: &mut [u8],
    sent_off: usize,
    page_size: usize,
    active: &[u32],
) -> bool {
    let Some(entries) = sentinel_entry_area(bytes, sent_off, page_size) else {
        return false;
    };
    let fill_end = entries.end;
    let mut cursor = entries.start;
    for &page_idx in active {
        if cursor + 4 > fill_end {
            break;
        }
        bytes[cursor..cursor + 4].copy_from_slice(&(page_idx * 8).to_le_bytes());
        cursor += 4;
    }
    while cursor + 4 <= fill_end {
        bytes[cursor..cursor + 4].copy_from_slice(&SENTINEL_EMPTY_ENTRY.to_le_bytes());
        cursor += 4;
    }
    let ne = active.len().min(0x1FFF) as u16;
    write_u16_le_at(bytes, sent_off + ENTRY_COUNT_AT, ne);
    write_u16_le_at(bytes, sent_off + FREE_HEAD_AT, SENTINEL_FIRST_EMPTY);
    write_u16_le_at(bytes, sent_off + WRITE_POINTER_AT, ne);
    true
}
