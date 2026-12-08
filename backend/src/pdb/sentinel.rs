//! Index (sentinel) pages: the first page of every table chain. Building
//! one, and the B-tree that lists its table's active data pages.

use crate::pdb;
use crate::pdb::bytes::{read_u16_le_at, read_u32_le_at, write_u16_le_at, write_u32_le_at};
use crate::pdb::convention::PAGE_SIZE;
use crate::pdb::page::INDEX_PAGE_FLAGS;

// Sentinel/index page magic values
pub(crate) const SENTINEL_UNKNOWNA: u16 = 0x1fff;
pub(crate) const SENTINEL_UNKNOWNB: u16 = 0x1fff;
pub(crate) const SENTINEL_MAGIC_03EC: u16 = 0x03ec;
pub const SENTINEL_MAGIC_03FFFFFF: u32 = 0x03ff_ffff;
pub(crate) const SENTINEL_FIRST_EMPTY: u16 = 0x1fff;
pub const SENTINEL_EMPTY_ENTRY: u32 = 0x1fff_fff8;
pub(crate) const SENTINEL_TAIL_ZERO_BYTES: usize = 20;

/// Index page offset of the first `0x1fff` header field ([`SENTINEL_UNKNOWNA`]).
pub const UNKNOWN_A_AT: usize = 0x20;
/// Index page offset of the second `0x1fff` header field ([`SENTINEL_UNKNOWNB`]).
pub const UNKNOWN_B_AT: usize = 0x22;
/// Index page offset of the `0x03ec` header field.
pub const MAGIC_03EC_AT: usize = 0x24;
/// Index page offset of the copy of the page index.
pub const PAGE_INDEX_COPY_AT: usize = 0x28;
/// Index page offset of the copy of `next_page`: [`SENTINEL_MAGIC_03FFFFFF`]
/// while the table is empty.
pub const NEXT_PAGE_COPY_AT: usize = 0x2c;
/// Index page offset of the second [`SENTINEL_MAGIC_03FFFFFF`].
pub const MAGIC_03FFFFFF_AT: usize = 0x30;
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
/// An index page's B-tree entry count.
pub fn entry_count(page: &[u8]) -> Option<u16> {
    read_u16_le_at(page, ENTRY_COUNT_AT)
}

/// An index page's copy of its next-page field ([`SENTINEL_MAGIC_03FFFFFF`]
/// while the table has no data).
pub fn next_page_copy(page: &[u8]) -> Option<u32> {
    read_u32_le_at(page, NEXT_PAGE_COPY_AT)
}

/// An index page's B-tree free-list head.
pub fn free_head(page: &[u8]) -> Option<u16> {
    read_u16_le_at(page, FREE_HEAD_AT)
}

/// B-tree entry `slot` of an index page as stored, free slots
/// ([`SENTINEL_EMPTY_ENTRY`]) included.
pub fn btree_slot(page: &[u8], slot: usize) -> Option<u32> {
    read_u32_le_at(page, ENTRIES_AT + slot * 4)
}

/// An index page's B-tree write pointer.
pub fn write_pointer(page: &[u8]) -> Option<u16> {
    read_u16_le_at(page, WRITE_POINTER_AT)
}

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

    // Common header: no rows, so slot counts and heap sizes stay 0.
    pdb::page::set_page_index(&mut page, page_index);
    pdb::page::set_table_type(&mut page, table_type);
    pdb::page::set_next_page(&mut page, next_page);
    pdb::page::set_seqpage(&mut page, 1);
    pdb::page::set_page_flags(&mut page, INDEX_PAGE_FLAGS);

    // Index header; the write pointer and entry count stay 0.
    write_u16_le_at(&mut page, UNKNOWN_A_AT, SENTINEL_UNKNOWNA);
    write_u16_le_at(&mut page, UNKNOWN_B_AT, SENTINEL_UNKNOWNB);
    write_u16_le_at(&mut page, MAGIC_03EC_AT, SENTINEL_MAGIC_03EC);
    write_u32_le_at(&mut page, PAGE_INDEX_COPY_AT, page_index);
    // Reference exports keep the magic instead of next_page while empty.
    let next_copy = if has_data {
        next_page
    } else {
        SENTINEL_MAGIC_03FFFFFF
    };
    write_u32_le_at(&mut page, NEXT_PAGE_COPY_AT, next_copy);
    write_u32_le_at(&mut page, MAGIC_03FFFFFF_AT, SENTINEL_MAGIC_03FFFFFF);
    write_u16_le_at(&mut page, FREE_HEAD_AT, SENTINEL_FIRST_EMPTY);

    // Every B-tree entry starts empty, up to a small zero tail.
    let end = PAGE_SIZE - SENTINEL_TAIL_ZERO_BYTES;
    for entry in page[ENTRIES_AT..end].as_chunks_mut::<4>().0 {
        *entry = SENTINEL_EMPTY_ENTRY.to_le_bytes();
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
        if !write_sentinel_btree(bytes, page_size, sent_idx, &active) {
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

/// Point the sentinel page `page_index` at the `active` data pages (sorted
/// page indexes): entries `page * 8`, the rest empty. A B-tree that already
/// indexes exactly these pages stays as it is: rekordbox keeps its own entry
/// order and free slots, and rewriting them changes a valid page for nothing.
/// Returns whether anything was written.
pub(crate) fn write_sentinel_btree(
    bytes: &mut [u8],
    page_size: usize,
    page_index: u32,
    active: &[u32],
) -> bool {
    let Some(sent_off) = super::file::page_offset(page_index, page_size) else {
        return false;
    };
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
    indexed != active && fill_sentinel_btree(bytes, page_size, page_index, active)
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
    page_size: usize,
    page_index: u32,
    active: &[u32],
) -> bool {
    let Some(sent_off) = super::file::page_offset(page_index, page_size) else {
        return false;
    };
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
