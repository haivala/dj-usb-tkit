//! The file header: the page size and each table's pointer (its row count
//! and first and last page), and walking a table's page chain
//! (`docs/PDB.md`, "File Header").

use std::collections::HashSet;

use crate::error::{BackendError, BackendResult};
use crate::utils::{read_u32_le_at, write_u32_le_at};

/// Header offset of the page size.
const PAGE_SIZE_AT: usize = 4;
/// Header offset of the number of table pointers.
const TABLE_COUNT_AT: usize = 8;
/// Header offset of the first page no table holds yet.
const NEXT_UNUSED_PAGE_AT: usize = 0x0c;
/// Header offset of the compatibility field (`docs/PDB.md`, "File header
/// 0x10 compatibility field").
const COMPATIBILITY_AT: usize = 0x10;
/// Header offset of `seqdb`, which must stay above every page's `seqpage`.
const SEQDB_AT: usize = 0x14;
/// Header offset of the first table pointer.
const TABLE_POINTERS_AT: usize = 0x1c;
/// Bytes per table pointer.
const TABLE_POINTER_LEN: usize = 16;

/// A table's pointer in the file header: its type, the page it grows into
/// next (`empty_candidate`), and its first and last page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TablePointer {
    pub table_type: u32,
    pub empty_candidate: u32,
    pub first_page: u32,
    pub last_page: u32,
}

/// How many table pointers the header lists (0 when it can't be read).
pub fn table_count(bytes: &[u8]) -> usize {
    read_u32_le_at(bytes, TABLE_COUNT_AT).unwrap_or(0) as usize
}

/// The header's first page no table holds yet.
pub fn next_unused_page(bytes: &[u8]) -> Option<u32> {
    read_u32_le_at(bytes, NEXT_UNUSED_PAGE_AT)
}

pub fn set_next_unused_page(bytes: &mut [u8], page: u32) -> bool {
    write_u32_le_at(bytes, NEXT_UNUSED_PAGE_AT, page)
}

pub fn set_page_size(bytes: &mut [u8], page_size: u32) -> bool {
    write_u32_le_at(bytes, PAGE_SIZE_AT, page_size)
}

pub fn set_table_count(bytes: &mut [u8], count: u32) -> bool {
    write_u32_le_at(bytes, TABLE_COUNT_AT, count)
}

/// The header's compatibility field.
pub fn compatibility(bytes: &[u8]) -> Option<u32> {
    read_u32_le_at(bytes, COMPATIBILITY_AT)
}

pub fn set_compatibility(bytes: &mut [u8], value: u32) -> bool {
    write_u32_le_at(bytes, COMPATIBILITY_AT, value)
}

/// The header's `seqdb`.
pub fn seqdb(bytes: &[u8]) -> Option<u32> {
    read_u32_le_at(bytes, SEQDB_AT)
}

pub fn set_seqdb(bytes: &mut [u8], seqdb: u32) -> bool {
    write_u32_le_at(bytes, SEQDB_AT, seqdb)
}

/// The table pointer at `position` in the header, `None` past the end of
/// `bytes`.
pub fn table_pointer(bytes: &[u8], position: usize) -> Option<TablePointer> {
    let at = TABLE_POINTERS_AT + position * TABLE_POINTER_LEN;
    Some(TablePointer {
        table_type: read_u32_le_at(bytes, at)?,
        empty_candidate: read_u32_le_at(bytes, at + 4)?,
        first_page: read_u32_le_at(bytes, at + 8)?,
        last_page: read_u32_le_at(bytes, at + 12)?,
    })
}

/// Write `pointer` at `position` in the header. False when it doesn't fit.
pub fn set_table_pointer(bytes: &mut [u8], position: usize, pointer: &TablePointer) -> bool {
    let at = TABLE_POINTERS_AT + position * TABLE_POINTER_LEN;
    let Some(slot) = bytes.get_mut(at..at + TABLE_POINTER_LEN) else {
        return false;
    };
    for (field, value) in [
        pointer.table_type,
        pointer.empty_candidate,
        pointer.first_page,
        pointer.last_page,
    ]
    .into_iter()
    .enumerate()
    {
        slot[field * 4..field * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    true
}

/// The header's table pointers with their positions, up to the first one
/// past the end of `bytes`.
pub fn table_pointers(bytes: &[u8]) -> impl Iterator<Item = (usize, TablePointer)> + '_ {
    (0..table_count(bytes))
        .map_while(move |position| Some((position, table_pointer(bytes, position)?)))
}

/// The pointer that names `table_type`, with its position.
pub fn find_table_pointer(bytes: &[u8], table_type: u32) -> Option<(usize, TablePointer)> {
    table_pointers(bytes).find(|(_, pointer)| pointer.table_type == table_type)
}

/// The page size from a PDB file header; an error when the header is too
/// short to hold one or holds 0. The pages themselves are read by
/// [`crate::pdb::page::pages`], which leaves out what doesn't fit it.
pub fn pdb_page_size(bytes: &[u8]) -> BackendResult<usize> {
    match read_u32_le_at(bytes, PAGE_SIZE_AT) {
        None => Err(BackendError::Internal(
            "PDB too small to read page size".into(),
        )),
        Some(0) => Err(BackendError::Internal(
            "invalid PDB header: page size is zero".into(),
        )),
        Some(size) => Ok(size as usize),
    }
}

/// The page size in a PDB file's header, when it isn't 0 and the file holds
/// the header page and at least one more.
pub fn file_page_size(bytes: &[u8]) -> Option<usize> {
    let size = usize::try_from(read_u32_le_at(bytes, PAGE_SIZE_AT)?).ok()?;
    (size > 0 && bytes.len() >= size.checked_mul(2)?).then_some(size)
}

/// Byte offset of `page_index` inside a PDB blob with the given `page_size`.
pub fn page_offset(page_index: u32, page_size: usize) -> Option<usize> {
    (page_index as usize).checked_mul(page_size)
}

/// Page `index` of a PDB with `page_size`-byte pages, `None` when the file
/// doesn't hold all of it.
pub fn page(bytes: &[u8], page_size: usize, index: u32) -> Option<&[u8]> {
    let off = page_offset(index, page_size)?;
    bytes.get(off..off.checked_add(page_size)?)
}

/// [`page`], writable.
pub fn page_mut(bytes: &mut [u8], page_size: usize, index: u32) -> Option<&mut [u8]> {
    let off = page_offset(index, page_size)?;
    bytes.get_mut(off..off.checked_add(page_size)?)
}

/// `(empty_candidate, first_page, last_page)` of `table_type`'s pointer,
/// which sits at position `table_type` (every writer lists the tables in
/// type order).
pub fn table_ptr_fields(bytes: &[u8], table_type: u32) -> Option<(u32, u32, u32)> {
    let pointer = table_pointer(bytes, table_type as usize)?;
    Some((
        pointer.empty_candidate,
        pointer.first_page,
        pointer.last_page,
    ))
}

/// Set `(empty_candidate, first_page, last_page)` of `table_type`'s pointer
/// (at position `table_type`), keeping its type.
pub fn set_table_ptr_fields(
    bytes: &mut [u8],
    table_type: u32,
    ec: u32,
    first: u32,
    last: u32,
) -> bool {
    let position = table_type as usize;
    let Some(pointer) = table_pointer(bytes, position) else {
        return false;
    };
    let pointer = TablePointer {
        empty_candidate: ec,
        first_page: first,
        last_page: last,
        ..pointer
    };
    set_table_pointer(bytes, position, &pointer)
}

/// Walk a PDB page chain from `first` to `last` (strict).
///
/// Returns `None` on cycle, out-of-bounds, or broken next-pointer.
pub fn collect_chain(bytes: &[u8], page_size: usize, first: u32, last: u32) -> Option<Vec<u32>> {
    let total_pages = bytes.len() / page_size;
    if first == 0 || first as usize >= total_pages || last as usize >= total_pages {
        return None;
    }
    let mut out = Vec::<u32>::new();
    let mut seen = HashSet::<u32>::new();
    let mut current = first;
    for _ in 0..=total_pages {
        if !seen.insert(current) {
            return None;
        }
        out.push(current);
        if current == last {
            return Some(out);
        }
        let off = page_offset(current, page_size)?;
        let next = read_u32_le_at(bytes, off + crate::pdb::page::NEXT_PAGE_AT)?;
        if next == 0 || next as usize >= total_pages {
            return None;
        }
        current = next;
    }
    None
}

/// The data pages of `table_type`'s chain that hold live rows (the ones
/// `rowpf` marks present), and those rows in chain order. Empty without the
/// table or with only its index page; `None` when its chain is broken.
pub fn chain_live_rows(
    bytes: &[u8],
    page_size: usize,
    table_type: u32,
) -> Option<(Vec<u32>, Vec<Vec<u8>>)> {
    let Some((_ec, first, last)) = table_ptr_fields(bytes, table_type) else {
        return Some((Vec::new(), Vec::new()));
    };
    let chain = collect_chain(bytes, page_size, first, last)?;
    let mut pages = Vec::new();
    let mut rows = Vec::new();
    for page_idx in chain.into_iter().skip(1) {
        let Some(page) = page_offset(page_idx, page_size)
            .and_then(|off| bytes.get(off..off.checked_add(page_size)?))
        else {
            continue;
        };
        let page_rows = super::page::present_rows(page);
        if !page_rows.is_empty() {
            pages.push(page_idx);
            rows.extend(page_rows);
        }
    }
    Some((pages, rows))
}

/// Walk a PDB page chain from `first` to `last` (lenient).
///
/// Returns whatever pages were collected before the first error or cycle,
/// never fails.
pub fn collect_chain_lenient(bytes: &[u8], page_size: usize, first: u32, last: u32) -> Vec<u32> {
    let max_page = match (bytes.len() / page_size).checked_sub(1) {
        Some(m) => m as u32,
        None => return Vec::new(),
    };
    if first == 0 || first > max_page || last > max_page {
        return Vec::new();
    }
    let mut out = Vec::<u32>::new();
    let mut seen = HashSet::<u32>::new();
    let mut cur = first;
    for _ in 0..=max_page {
        if !seen.insert(cur) {
            break;
        }
        out.push(cur);
        if cur == last {
            break;
        }
        let Some(off) = page_offset(cur, page_size) else {
            break;
        };
        let Some(next) = read_u32_le_at(bytes, off + crate::pdb::page::NEXT_PAGE_AT) else {
            break;
        };
        if next == 0 || next > max_page {
            break;
        }
        cur = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_offset_basic() {
        assert_eq!(page_offset(0, 4096), Some(0));
        assert_eq!(page_offset(1, 4096), Some(4096));
        assert_eq!(page_offset(2, 4096), Some(8192));
    }

    #[test]
    fn table_ptr_fields_roundtrip() {
        // Build a minimal PDB header: table_type 0 starts at offset 0x1c
        let mut buf = vec![0u8; 0x1c + 16];
        let ec: u32 = 5;
        let first: u32 = 1;
        let last: u32 = 3;
        assert!(set_table_ptr_fields(&mut buf, 0, ec, first, last));
        assert_eq!(table_ptr_fields(&buf, 0), Some((5, 1, 3)));
    }

    #[test]
    fn collect_chain_single_page() {
        let page_size = 32usize;
        // 3 pages: page 0 = header, page 1 = only data page (first==last)
        let buf = vec![0u8; page_size * 3];
        // page 1 next-pointer at offset 0x0c within the page — doesn't matter
        let result = collect_chain(&buf, page_size, 1, 1);
        assert_eq!(result, Some(vec![1]));
    }

    #[test]
    fn collect_chain_two_pages() {
        let page_size = 32usize;
        let mut buf = vec![0u8; page_size * 4];
        // page 1 -> page 2: write next-pointer at page1_offset + 0x0c
        let p1_off = page_size; // page 1
        buf[p1_off + 0x0c..p1_off + 0x10].copy_from_slice(&2u32.to_le_bytes());
        let result = collect_chain(&buf, page_size, 1, 2);
        assert_eq!(result, Some(vec![1, 2]));
    }

    #[test]
    fn collect_chain_rejects_cycle() {
        let page_size = 32usize;
        let mut buf = vec![0u8; page_size * 4];
        // page 1 -> page 2 -> page 1 (cycle), last=3 so never reached
        let p1 = page_size;
        buf[p1 + 0x0c..p1 + 0x10].copy_from_slice(&2u32.to_le_bytes());
        let p2 = page_size * 2;
        buf[p2 + 0x0c..p2 + 0x10].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(collect_chain(&buf, page_size, 1, 3), None);
    }

    #[test]
    fn collect_chain_rejects_page_zero_start() {
        let buf = vec![0u8; 4096 * 4];
        assert_eq!(collect_chain(&buf, 4096, 0, 2), None);
    }

    #[test]
    fn collect_chain_lenient_returns_partial() {
        let page_size = 32usize;
        let buf = vec![0u8; page_size * 4];
        // page 1 -> broken (next=0)
        let result = collect_chain_lenient(&buf, page_size, 1, 3);
        // should get page 1 at minimum
        assert_eq!(result, vec![1]);
    }
}
