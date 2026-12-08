//! The rules a written page follows beyond its layout (`docs/PDB.md`, "Page
//! Footer Conventions"): page flags and footer fields per table, the
//! transaction rule check, the rows-per-page cap and the `seqdb`/`seqpage`
//! order. The writers stamp them, the write gate and the repairs check them.

use crate::pdb;
use crate::pdb::bytes::{read_u32_le_at, write_u32_le_at};
use crate::pdb::file::page_offset;
use crate::pdb::page::{ACTIVE_PAGE_FLAGS, SEALED_PAGE_FLAGS};
use crate::pdb::t19::write_t19_runtime_footer_groups;

/// The page size of every PDB the app writes, as rekordbox writes it.
pub const PAGE_SIZE: usize = 4096;

// `nrs` (the page-local row-slot count at offset 0x18) is a single byte and
// wraps silently past 255. Our own reader tolerates that wraparound (see
// docs/PDB.md "Page Footer Conventions"), but real player parsers are not
// verified to -- the writer must never rely on it. A page must never hold
// more than 255 rows regardless of remaining byte capacity, even for tables
// with small rows (e.g. tt=8 playlist_entries, 12 bytes/row) where a large
// enough playlist could otherwise pack 300+ rows on a single 4096-byte page.
pub const MAX_ROWS_PER_PAGE: usize = 255;

/// Determine page_flags for a given table type.
pub(crate) fn page_flags_for_table(table_type: u32) -> u8 {
    match table_type {
        // 0x34: tables where the DJ software marks the last/active page with the transaction flag.
        // tt=0 (tracks) and tt=19 (history_runtime) use 0x34.
        // tt=7 (playlist_tree) uses 0x24 — reference exports confirmed 0x24 on playlist_tree
        // pages; using 0x34 here caused DJ software to reject the PDB as corrupted.
        0 | 19 => ACTIVE_PAGE_FLAGS,
        _ => SEALED_PAGE_FLAGS,
    }
}

/// Conformant `(u5, num_rl)` pair for a data page.
///
/// player firmware validates these per-table conventions; pages with values
/// matching only our internal reader's tolerant fallback (e.g. `num_rl=0`
/// with the real count in `nrs`) are rejected at mount time with a
/// "communication error". See `docs/PDB.md` "Per-table page-header
/// conventions" for the source-of-truth table.
pub fn data_page_footer_fields(table_type: u32, trc: u16) -> (u16, u16) {
    if trc == 0 {
        return (0, 0);
    }
    match table_type {
        0 | 1 | 2 | 3 | 4 | 5 | 8 | 13 => (1, trc.saturating_sub(1)),
        6 | 7 | 16 | 17 | 18 => (trc, 0),
        19 => {
            let num_rl = if trc > 1 { trc.saturating_sub(2) } else { 0 };
            (2, num_rl)
        }
        _ => (1, trc.saturating_sub(1)),
    }
}

/// Single source of truth for a data page's footer-convention fields: `u5`
/// (0x20), `num_rl` (0x22), and the per-16-row-group `tranrf` bitmasks.
///
/// `pdb::page::write_footer_all_present` and
/// `rewrite_variable_page_rows_in_place` both leave a page with all-bits `rowpf`/`tranrf` in every group — correct only
/// for `(trc, 0)`-convention tables (t06/t07/t16/t17/t18). Every other
/// in-place rewrite must call this afterward so the page's shape matches
/// what [`build_data_page`] (the from-scratch writer) would emit for the
/// same row set. See docs/PDB.md "Page Footer Conventions" and "Row Footer".
///
/// `row_count` is the page's active row-slot count (`trc`). `page` must be a
/// full page slice. For `tt=19` this assumes the page holds the
/// table's one live history row (see [`write_t19_runtime_footer_groups`]).
pub(crate) fn apply_page_footer_convention(page: &mut [u8], table_type: u32, row_count: usize) {
    if page.len() < pdb::page::NUM_RL_AT + 2 {
        return;
    }
    if row_count == 0 {
        pdb::page::write_transaction_header(page, 0, 0);
        return;
    }

    let trc = row_count as u16;
    let (u5, num_rl) = data_page_footer_fields(table_type, trc);
    pdb::page::write_transaction_header(page, u5, num_rl);

    if table_type == pdb::table::HISTORY {
        // tt=19 "runtime profile": exactly one active row, in the last group.
        write_t19_runtime_footer_groups(page, row_count);
        return;
    }

    // `(trc, 0)` tables (t06/t07/t16/t17/t18) keep `tranrf == rowpf ==
    // all-bits`, which is exactly what the row-index footer writer already
    // wrote — nothing left to do.
    if u5 != 1 {
        return;
    }

    // `u5 == 1` tables: `tranrf` carries a single bit — the page's last row
    // slot (`num_rl`), in the group that holds it. Every other group's
    // `tranrf` is 0.
    pdb::page::write_single_slot_tranrf(page, row_count, num_rl as usize);
}

/// Tables whose freshly written page footer uses the `(1, trc - 1)`
/// tombstone-style convention (see docs/PDB.md "Page Footer Conventions").
/// `t06`, `t07`, `t16`, `t17`, `t18` use `(trc, 0)` instead, and `trc` (the
/// row-slot count) never changes when a row is merely tombstoned, so those
/// tables must keep their existing `u5`/`num_rl`/`tranrf` footer values as-is.
pub(crate) fn table_uses_tombstone_footer_convention(table_type: u32) -> bool {
    {
        use crate::pdb::table::*;
        matches!(
            table_type,
            TRACKS | GENRES | ARTISTS | ALBUMS | LABELS | KEYS | PLAYLIST_ENTRIES | ARTWORK
        )
    }
}

pub(crate) fn max_seqpage_in_file(bytes: &[u8], page_size: usize) -> u32 {
    if bytes.len() < page_size || !bytes.len().is_multiple_of(page_size) {
        return 0;
    }
    let max_page = (bytes.len() / page_size).saturating_sub(1) as u32;
    let mut out = 0u32;
    for page_idx in 1..=max_page {
        let Some(off) = page_offset(page_idx, page_size) else {
            continue;
        };
        out = out.max(read_u32_le_at(bytes, off + pdb::page::SEQPAGE_AT).unwrap_or(0));
    }
    out
}

/// Give the changed `pages` new sequence numbers, in page order, above every
/// page's, and keep `seqdb` above them all.
pub(crate) fn stamp_pages_seq(
    bytes: &mut [u8],
    page_size: usize,
    pages: impl IntoIterator<Item = u32>,
) {
    let mut pages: Vec<u32> = pages.into_iter().collect();
    if pages.is_empty() {
        return;
    }
    let mut next_seq = max_seqpage_in_file(bytes, page_size)
        .saturating_add(1)
        .max(2);
    pages.sort_unstable();
    for page_idx in pages {
        if let Some(off) = page_offset(page_idx, page_size) {
            let _ = write_u32_le_at(bytes, off + pdb::page::SEQPAGE_AT, next_seq);
            next_seq = next_seq.saturating_add(1);
        }
    }
    let seqdb = pdb::file::seqdb(bytes)
        .unwrap_or(0)
        .max(next_seq)
        .max(max_seqpage_in_file(bytes, page_size).saturating_add(1));
    pdb::file::set_seqdb(bytes, seqdb);
}

/// A data page whose `(u5, num_rl)` breaks the transaction rule.
#[derive(Debug, Clone)]
pub struct PdbPageConventionMismatch {
    /// The page's position in the file.
    pub page_index: u32,
    pub table_type: u32,
    /// Row slots on the page.
    pub trc: u16,
    pub observed_u5: u16,
    pub observed_num_rl: u16,
    pub expected_u5: u16,
    pub expected_num_rl: u16,
}

impl std::fmt::Display for PdbPageConventionMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "page[{}] tt={} trc={}: u5={} num_rl={} (expected u5={} num_rl={})",
            self.page_index,
            self.table_type,
            self.trc,
            self.observed_u5,
            self.observed_num_rl,
            self.expected_u5,
            self.expected_num_rl,
        )
    }
}

/// Every data page whose `(u5, num_rl)` breaks the transaction rule: the
/// count of its `tranrf` bits and the lowest of them, or rekordbox's
/// placeholder pair (see `docs/PDB.md`, "Page Footer Conventions"). Every
/// page rekordbox writes follows it, and rekordbox 6 crashes on a page that
/// doesn't: the footer repair fixes these pages, and no write may add one
/// (`pdb_write_problems`).
///
/// Only data pages ([`pdb::page::is_data_page`]) are checked, and of those
/// not the ones whose footer would run into the row heap (the footer repairs
/// leave those alone).
pub fn validate_pdb_page_conventions(bytes: &[u8]) -> Vec<PdbPageConventionMismatch> {
    use crate::pdb;

    let mut mismatches = Vec::new();
    for (index, page) in pdb::page::data_pages(bytes) {
        let Some((slots, _)) = pdb::page::read_slot_counts(page) else {
            continue;
        };
        if slots == 0
            || !pdb::page::footer_clear_of_heap(page, slots)
            || pdb::page::transaction_consistent(page, slots)
        {
            continue;
        }
        let groups: Vec<_> = pdb::page::footer_groups(page.len(), slots).collect();
        let tranrf: Vec<u16> = groups.iter().map(|g| g.tranrf(page)).collect();
        let (expected_u5, expected_num_rl) = pdb::page::transaction_fields(&groups, &tranrf)
            .unwrap_or((pdb::page::PLACEHOLDER_FIELD, pdb::page::PLACEHOLDER_FIELD));
        let (observed_u5, observed_num_rl) = pdb::page::read_transaction_header(page);
        mismatches.push(PdbPageConventionMismatch {
            page_index: index,
            table_type: pdb::page::table_type(page).unwrap_or(0),
            trc: slots as u16,
            observed_u5,
            observed_num_rl,
            expected_u5,
            expected_num_rl,
        });
    }
    mismatches
}
