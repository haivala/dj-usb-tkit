//! Topology-locked additive writer: brings an existing `export.pdb` up to date
//! with a `PdbData` in place. Rows are appended to existing table chains (fresh
//! pages only when they run out), changed track rows are patched or relocated,
//! and pages the diff doesn't touch are left byte-for-byte as they were.

use super::*;

/// Maximum encoded row length that can fit on any single page after 4-byte heap
/// alignment, the 40-byte page header, and the minimum 6-byte single-row footer
/// (`[ofs0][rowpf][tranrf]`). Rows larger than this cannot be placed anywhere
/// (existing or fresh) and must be rejected up-front.
pub(crate) const MAX_ROW_LEN: usize = (PAGE_SIZE - HEAP_START - 6) & !3;

/// Outcome of appending a batch of rows to a single table's chain.
#[derive(Debug, Clone, Default)]
pub(crate) struct AppendOutcome {
    /// Number of existing data pages that absorbed at least one row.
    pub pages_reused: usize,
    /// Number of fresh data pages appended at the file tail.
    pub pages_appended: usize,
    /// `last_page` after the operation (== before, when no fresh pages
    /// were appended; advances by `pages_appended` otherwise).
    pub new_last_page: u32,
}

pub(super) fn page_has_transaction_tombstones(page: &[u8], page_size: usize) -> bool {
    if page.len() < page_size || page_size < HEAP_START {
        return false;
    }
    let used_s = pdb::page::used_size(page).unwrap_or(0);
    if used_s == 0 {
        return false;
    }
    let row_slots = pdb::page::read_slot_counts(page).map_or(0, |(slots, _)| slots);
    pdb::page::footer_groups(page_size, row_slots)
        .any(|group| group.tranrf(page) & !group.rowpf(page) & group.mask() != 0)
}

pub(super) struct PageFooterState {
    pub(super) offsets: Vec<usize>,
    pub(super) rowpf_by_group: Vec<u16>,
    pub(super) tranrf_by_group: Vec<u16>,
}

pub(super) fn read_page_footer_state(page: &[u8], page_size: usize) -> Option<PageFooterState> {
    if page.len() < page_size || page_size < HEAP_START {
        return None;
    }
    let used_s = pdb::page::used_size(page).unwrap_or(0) as usize;
    if used_s == 0 {
        return None;
    }
    let row_slots = pdb::page::read_slot_counts(page).map_or(0, |(slots, _)| slots);
    if row_slots == 0 || !pdb::page::footer_fits(page_size, row_slots) {
        return None;
    }

    let page = &page[..page_size];
    let mut offsets = Vec::<usize>::with_capacity(row_slots);
    let mut rowpf_by_group = Vec::<u16>::with_capacity(row_slots.div_ceil(pdb::page::GROUP_SLOTS));
    let mut tranrf_by_group = Vec::<u16>::with_capacity(row_slots.div_ceil(pdb::page::GROUP_SLOTS));
    for group in pdb::page::footer_groups(page_size, row_slots) {
        rowpf_by_group.push(group.rowpf(page));
        tranrf_by_group.push(group.tranrf(page));
        offsets.extend((0..group.len).map(|j| group.row_offset(page, j)));
    }

    if offsets.iter().any(|offset| *offset > used_s) {
        return None;
    }
    if offsets.windows(2).any(|pair| pair[0] > pair[1]) {
        return None;
    }

    Some(PageFooterState {
        offsets,
        rowpf_by_group,
        tranrf_by_group,
    })
}

fn append_rows_to_existing_page_preserving_footer_state(
    bytes: &mut [u8],
    table_type: u32,
    page_idx: u32,
    rows: &[Vec<u8>],
    page_size: usize,
) -> PdbResult<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    // tt=19 (history_runtime) carries a whole-page "runtime profile" (exactly
    // one active row) rather than per-row presence bits. OR-ing an appended
    // row's bit into an existing page's footer here would mark every history
    // row active — the exact shape the tt=19 footer-corruption fix removed.
    // Growth of tt=19 must only ever go through
    // `synthesize_t19_runtime_rows_in_place`, never this generic path.
    debug_assert_ne!(
        table_type,
        pdb::table::HISTORY,
        "tt=19 must not grow through the generic append path"
    );
    if !page_size_fits_u16_fields(page_size) {
        return Err(PdbError::Invalid(format!(
            "additive append: page size {page_size} too large for u16 page header fields"
        )));
    }
    let off = page_offset(page_idx, page_size).ok_or_else(|| {
        PdbError::Invalid(format!(
            "additive append: page {page_idx} for table {table_type} out of bounds"
        ))
    })?;
    let page_snapshot = bytes
        .get(off..off + page_size)
        .ok_or_else(|| {
            PdbError::Invalid(format!(
                "additive append: page {page_idx} for table {table_type} out of bounds"
            ))
        })?
        .to_vec();
    let Some(mut footer) = read_page_footer_state(&page_snapshot, page_size) else {
        return Ok(0);
    };
    let mut used_s = pdb::page::used_size(&page_snapshot).unwrap_or(0) as usize;
    let mut new_used_s = used_s;
    let mut absorbed = 0usize;

    while absorbed < rows.len() {
        let row = &rows[absorbed];
        let start = align4(new_used_s);
        let end = start.saturating_add(row.len());
        let aligned_end = align4(end);
        let new_row_count = footer
            .offsets
            .len()
            .saturating_add(absorbed)
            .saturating_add(1);
        let new_footer = footer_size(new_row_count);
        if HEAP_START + aligned_end + new_footer > page_size || new_row_count > MAX_ROWS_PER_PAGE {
            break;
        }
        new_used_s = aligned_end;
        absorbed += 1;
    }

    if absorbed == 0 {
        return Ok(0);
    }

    let page = bytes.get_mut(off..off + page_size).ok_or_else(|| {
        PdbError::Invalid(format!(
            "additive append: page {page_idx} for table {table_type} disappeared"
        ))
    })?;
    let mut appended = Vec::with_capacity(absorbed);
    for row in rows.iter().take(absorbed) {
        let start = align4(used_s);
        if start > used_s {
            page[HEAP_START + used_s..HEAP_START + start].fill(0);
        }
        let slot = footer.offsets.len();
        appended.push(slot);
        let mut row_bytes = row.clone();
        apply_page_local_index_shift(table_type, &mut row_bytes, slot);
        let end = start + row_bytes.len();
        page[HEAP_START + start..HEAP_START + end].copy_from_slice(&row_bytes);
        let aligned_end = align4(end);
        if aligned_end > end {
            page[HEAP_START + end..HEAP_START + aligned_end].fill(0);
        }

        footer.offsets.push(start);
        let group = slot / pdb::page::GROUP_SLOTS;
        let bit = slot % pdb::page::GROUP_SLOTS;
        while footer.rowpf_by_group.len() <= group {
            footer.rowpf_by_group.push(0);
            footer.tranrf_by_group.push(0);
        }
        let bit_mask = 1u16 << bit;
        footer.rowpf_by_group[group] |= bit_mask;
        used_s = aligned_end;
    }

    let row_count = footer.offsets.len();
    let active_count: usize = pdb::page::footer_groups(page_size, row_count)
        .map(|group| (footer.rowpf_by_group[group.index] & group.mask()).count_ones() as usize)
        .sum();
    pdb::page::write_slot_counts(page, row_count, active_count);

    // Keep existing page_flags. Pages must not be resealed or normalized
    // during additive export.

    let footer_size = footer_size(row_count);
    let footer_start = page_size - footer_size;
    if HEAP_START + used_s <= footer_start {
        page[HEAP_START + used_s..footer_start].fill(0);
    }
    let free_s = page_size.saturating_sub(HEAP_START + used_s + footer_size);
    pdb::page::set_heap_sizes(page, used_s as u16, free_s as u16);

    let offsets: Vec<u16> = footer.offsets.iter().map(|&offset| offset as u16).collect();
    pdb::page::write_footer(page, &offsets, |group| {
        (
            footer.rowpf_by_group[group.index],
            footer.tranrf_by_group[group.index],
        )
    });
    // The appended rows are the page's last transaction, as when rekordbox
    // adds rows; the previous write's bits go. `(trc, 0)` tables mark every
    // appended slot, the others only the last one, each table's own
    // convention (`data_page_footer_fields`, docs/PDB.md "Page Footer
    // Conventions").
    let transaction = if data_page_footer_fields(table_type, row_count as u16).0 == 1 {
        &appended[appended.len() - 1..]
    } else {
        &appended[..]
    };
    pdb::page::write_transaction(page, row_count, transaction);

    Ok(absorbed)
}

fn append_rows_to_t07_tombstone_pages_in_place(
    bytes: &mut [u8],
    rows: &[Vec<u8>],
    page_size: usize,
) -> PdbResult<(usize, usize)> {
    if rows.is_empty() {
        return Ok((0, 0));
    }
    let (_ec, first, last) = table_ptr_fields(bytes, pdb::table::PLAYLIST_TREE)
        .ok_or_else(|| PdbError::Invalid("t07 tombstone append: table pointer missing".into()))?;
    let chain = collect_chain_pages(bytes, page_size, first, last).ok_or_else(|| {
        PdbError::Invalid(format!(
            "t07 tombstone append: chain unreachable from first={first} last={last}"
        ))
    })?;
    append_rows_to_existing_pages(
        bytes,
        pdb::table::PLAYLIST_TREE,
        &chain,
        rows,
        page_size,
        true,
    )
}

/// Appends rows from the front of `rows` to the chain's data pages (after
/// its sentinel at `chain[0]`), in chain order, as far as they have room:
/// to the pages with transaction tombstones when `tombstone_pages`, else to
/// the pages without. Returns how many pages took rows, and how many rows
/// they took.
fn append_rows_to_existing_pages(
    bytes: &mut [u8],
    table_type: u32,
    chain: &[u32],
    rows: &[Vec<u8>],
    page_size: usize,
    tombstone_pages: bool,
) -> PdbResult<(usize, usize)> {
    let mut pages_reused = 0usize;
    let mut cursor = 0usize;
    for &page_idx in chain.iter().skip(1) {
        if cursor >= rows.len() {
            break;
        }
        let Some(off) = page_offset(page_idx, page_size) else {
            continue;
        };
        let page = bytes.get(off..off + page_size).ok_or_else(|| {
            PdbError::Invalid(format!(
                "additive append: page {page_idx} for table {table_type} out of bounds"
            ))
        })?;
        if page_has_transaction_tombstones(page, page_size) != tombstone_pages {
            continue;
        }
        let absorbed = append_rows_to_existing_page_preserving_footer_state(
            bytes,
            table_type,
            page_idx,
            &rows[cursor..],
            page_size,
        )?;
        if absorbed > 0 {
            pages_reused += 1;
            cursor += absorbed;
        }
    }
    Ok((pages_reused, cursor))
}

/// Append `new_rows` to an existing table's chain in place, mutating
/// `bytes` directly.
///
/// Walks the chain from `first` to `last` (skipping the sentinel/index
/// page at `first` itself), absorbing rows into existing pages with free
/// heap space first. When existing capacity runs out, appends fresh pages
/// at the file tail and links them to the chain.
///
/// On success returns an `AppendOutcome` describing how the chain grew.
/// Returns `Err(PdbError::Invalid)` only when a single row's
/// encoded length exceeds `MAX_ROW_LEN` (which would be unfittable on any
/// page); the caller should reject such rows before invoking this
/// function.
pub(crate) fn append_rows_to_chain_in_place(
    bytes: &mut Vec<u8>,
    table_type: u32,
    new_rows: &[Vec<u8>],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    append_rows_to_chain(bytes, table_type, new_rows, page_size, true)
}

/// Whether [`append_rows_to_chain`] fills free space on the chain's existing
/// pages before it adds fresh ones.
const FRESH_PAGES_ONLY: bool = false;

fn append_rows_to_chain(
    bytes: &mut Vec<u8>,
    table_type: u32,
    new_rows: &[Vec<u8>],
    page_size: usize,
    fill_existing_pages: bool,
) -> PdbResult<AppendOutcome> {
    if page_size != PAGE_SIZE {
        return Err(PdbError::Invalid(format!(
            "additive append requires page_size {PAGE_SIZE}, got {page_size}"
        )));
    }
    // Up-front capacity gate: a single row > MAX_ROW_LEN cannot go on
    // any page, fresh or existing. Rejecting here keeps the in-place
    // path total — once we start writing, we never have to abort.
    for (idx, row) in new_rows.iter().enumerate() {
        if row.len() > MAX_ROW_LEN {
            return Err(PdbError::Invalid(format!(
                "additive append: row {idx} for table {table_type} exceeds page capacity \
                 ({} bytes; max {MAX_ROW_LEN})",
                row.len()
            )));
        }
    }
    let (old_ec, first, last) = table_ptr_fields(bytes, table_type).ok_or_else(|| {
        PdbError::Invalid(format!(
            "additive append: table {table_type} pointer missing from header"
        ))
    })?;
    if new_rows.is_empty() {
        return Ok(AppendOutcome {
            pages_reused: 0,
            pages_appended: 0,
            new_last_page: last,
        });
    }
    let chain = collect_chain_pages(bytes, page_size, first, last).ok_or_else(|| {
        PdbError::Invalid(format!(
            "additive append: table {table_type} chain unreachable from first={first} last={last}"
        ))
    })?;

    let (pages_reused, placed) = if fill_existing_pages {
        append_rows_to_existing_pages(bytes, table_type, &chain, new_rows, page_size, false)?
    } else {
        (0, 0)
    };
    let fresh = append_rows_to_fresh_pages(
        bytes,
        &ChainEnd {
            table_type,
            chain: &chain,
            empty_candidate: old_ec,
            last,
        },
        new_rows,
        placed,
        page_size,
    )?;
    if fresh.pages_appended > 0 {
        seal_old_tail_page(bytes, &chain, last, page_size);
    }
    finish_chain_growth(bytes, table_type, (old_ec, first, last), &fresh, page_size)?;
    Ok(AppendOutcome {
        pages_reused: pages_reused + usize::from(fresh.reused_empty_candidate.is_some()),
        pages_appended: fresh.pages_appended,
        new_last_page: fresh.last_page,
    })
}

/// A table's chain as [`append_rows_to_chain`] found it.
struct ChainEnd<'a> {
    table_type: u32,
    /// From the sentinel to `last`.
    chain: &'a [u32],
    empty_candidate: u32,
    last: u32,
}

/// What [`append_rows_to_fresh_pages`] added to a chain.
struct FreshPages {
    /// The table's blank empty-candidate page, when it took the first rows.
    reused_empty_candidate: Option<u32>,
    pages_appended: usize,
    /// The chain's last page now.
    last_page: u32,
}

/// Puts `rows[placed..]` on new pages linked after the chain's last page:
/// first the table's blank empty-candidate page, when the chain is only its
/// sentinel, then pages at the end of the file.
fn append_rows_to_fresh_pages(
    bytes: &mut Vec<u8>,
    end: &ChainEnd<'_>,
    rows: &[Vec<u8>],
    placed: usize,
    page_size: usize,
) -> PdbResult<FreshPages> {
    let ChainEnd {
        table_type,
        chain,
        empty_candidate: old_ec,
        last,
    } = *end;
    let first = chain[0];
    let total_pages_before = bytes.len() / page_size;
    let mut reusable_empty_candidate = if chain.len() == 1
        && old_ec != first
        && (old_ec as usize) < total_pages_before
        && page_offset(old_ec, page_size)
            .and_then(|off| bytes.get(off..off + page_size))
            .map(|page| page.iter().all(|b| *b == 0))
            .unwrap_or(false)
    {
        Some(old_ec)
    } else {
        None
    };
    let mut fresh = FreshPages {
        reused_empty_candidate: None,
        pages_appended: 0,
        last_page: last,
    };
    let mut cursor = placed;
    while cursor < rows.len() {
        let (new_idx, appended_physical_page) = if let Some(idx) = reusable_empty_candidate.take() {
            fresh.reused_empty_candidate = Some(idx);
            (idx, false)
        } else {
            // Allocate at max(physical_end, next_unused) so we don't overwrite
            // a page that another table's ec pointer is already pointing to.
            // next_unused in the header is incremented as each dict/artwork table
            // claims its virtual ec page; if we naively allocated at bytes.len()/page_size
            // we'd land in the middle of that reserved range and create a conflict.
            let physical_end = (bytes.len() / page_size) as u32;
            let next_u = pdb::file::next_unused_page(bytes).unwrap_or(physical_end);
            let idx = physical_end.max(next_u);
            let needed = (idx as usize + 1) * page_size;
            if bytes.len() < needed {
                bytes.resize(needed, 0u8);
            }
            (idx, true)
        };

        // Fit as many rows on this fresh page as possible.
        let mut fitted: Vec<Vec<u8>> = Vec::new();
        let mut local_used = 0usize;
        while cursor < rows.len() {
            let candidate = &rows[cursor];
            let aligned = align4(candidate.len());
            let new_count = fitted.len() + 1;
            let new_used = local_used + aligned;
            let new_footer = footer_size(new_count);
            if HEAP_START + new_used + new_footer > page_size || new_count > MAX_ROWS_PER_PAGE {
                break;
            }
            fitted.push(candidate.clone());
            local_used = new_used;
            cursor += 1;
        }

        // Defensive: the up-front MAX_ROW_LEN check guarantees at least
        // one row fits on a fresh page. If for some reason none did,
        // abort rather than loop forever.
        if fitted.is_empty() {
            return Err(PdbError::Invalid(format!(
                "additive append: failed to place row {cursor} on a fresh page \
                 for table {table_type}"
            )));
        }

        for (slot, row) in fitted.iter_mut().enumerate() {
            apply_page_local_index_shift(table_type, row, slot);
        }

        // Initialize the fresh page header BEFORE writing rows so that
        // rewrite_variable_page_rows_in_place sees a recognizable page.
        // The chain always holds its sentinel, so a fresh page is never the
        // only one: it is sealed (0x24), as reference exporters write every
        // page of a multi-page chain.
        let new_off = (new_idx as usize) * page_size;
        // seq must be strictly greater than every existing data-page seq
        // so the new page is unambiguously the most-recent commit.
        let seq = max_seqpage_in_file(bytes, page_size)
            .saturating_add(1)
            .max(2);
        let new_page = &mut bytes[new_off..new_off + page_size];
        pdb::page::set_page_index(new_page, new_idx);
        pdb::page::set_table_type(new_page, table_type);
        pdb::page::set_next_page(new_page, 0);
        pdb::page::set_seqpage(new_page, seq);
        pdb::page::set_page_flags(new_page, pdb::page::SEALED_PAGE_FLAGS);

        let ok = rewrite_variable_page_rows_in_place(bytes, new_idx, &fitted, page_size);
        if !ok {
            return Err(PdbError::Invalid(format!(
                "additive append: rewrite_variable_page_rows_in_place rejected \
                 fresh page {new_idx} for table {table_type}"
            )));
        }
        // Apply the per-table footer convention over the all-bits footer
        // `rewrite_variable_page_rows_in_place` wrote. tt=19 never grows
        // through here (see `synthesize_t19_runtime_rows_in_place`), so only
        // its u5/num_rl are stamped, not the runtime-profile bits.
        let page = &mut bytes[new_off..new_off + page_size];
        if table_type == pdb::table::HISTORY {
            let (u5, num_rl) = data_page_footer_fields(pdb::table::HISTORY, fitted.len() as u16);
            pdb::page::write_transaction_header(page, u5, num_rl);
        } else {
            apply_page_footer_convention(page, table_type, fitted.len());
        }

        // Link the previous tail to this fresh page.
        let prev_tail = fresh.last_page;
        if let Some(prev_off) = page_offset(prev_tail, page_size) {
            let _ = write_u32_le_at(bytes, prev_off + pdb::page::NEXT_PAGE_AT, new_idx);
            // When the previous tail is the sentinel (first page), also
            // update its copy of next_page. Sentinel pages written
            // for empty tables keep magic 0x03FFFFFF there; the first
            // real data-page append must flip it to the actual next_page
            // so firmware knows the table is populated.
            if prev_tail == first {
                let _ =
                    write_u32_le_at(bytes, prev_off + pdb::sentinel::NEXT_PAGE_COPY_AT, new_idx);
            }
        }

        if appended_physical_page {
            fresh.pages_appended += 1;
        }
        fresh.last_page = new_idx;
    }
    Ok(fresh)
}

/// When an append added pages at the end of the file, the chain's old tail
/// data page `last` is sealed (flags=0x24) if it was still active (0x34):
/// reference exports have 0x24 on every page of a multi-page tt=0 chain.
/// Fresh pages are written sealed; a chain that was only its sentinel has no
/// data page to seal.
fn seal_old_tail_page(bytes: &mut [u8], chain: &[u32], last: u32, page_size: usize) {
    if chain.len() < 2 {
        return;
    }
    if let Some(off) = page_offset(last, page_size)
        && bytes.get(off + pdb::page::FLAGS_AT).copied() == Some(pdb::page::ACTIVE_PAGE_FLAGS)
    {
        bytes[off + pdb::page::FLAGS_AT] = pdb::page::SEALED_PAGE_FLAGS;
    }
}

/// Finishes an append in the file header and the sentinel: the table
/// pointer, the sentinel's B-tree, `next_unused_page` and `seqdb`.
fn finish_chain_growth(
    bytes: &mut [u8],
    table_type: u32,
    (old_ec, first, last): (u32, u32, u32),
    fresh: &FreshPages,
    page_size: usize,
) -> PdbResult<()> {
    // `first` is unchanged (topology-lock invariant). If the chain did not
    // grow, keep the old empty-candidate and tail next_page rather than
    // normalizing them.
    let new_last = fresh.last_page;
    let total_pages = (bytes.len() / page_size) as u32;
    let chain_grew = new_last != last;
    let new_ec = if !chain_grew {
        old_ec
    } else if fresh.reused_empty_candidate.is_some() {
        pdb::file::next_unused_page(bytes)
            .unwrap_or(0)
            .max(total_pages)
    } else {
        new_last.saturating_add(1)
    };

    if chain_grew && let Some(last_off) = page_offset(new_last, page_size) {
        let _ = write_u32_le_at(bytes, last_off + pdb::page::NEXT_PAGE_AT, new_ec);
    }

    if !set_table_ptr_fields(bytes, table_type, new_ec, first, new_last) {
        return Err(PdbError::Invalid(format!(
            "additive append: set_table_ptr_fields rejected table {table_type}"
        )));
    }

    // Update the sentinel page's B-tree index to reflect the current data pages.
    // Entry format: page_index * 8 (sector address, 512-byte sectors).
    // DJ software validates that the B-tree covers all active data pages; for
    // multi-page tables an empty B-tree causes DJ software to reject as corrupted.
    //
    // Scan all pages by table type rather than following next_page chain pointers.
    // Chain pointers in old pages may be stale (pointing to pages repurposed for a
    // different table), so scanning by tt gives the definitive set of live pages.
    if let Some(sent_off) = page_offset(first, page_size) {
        // B-tree contains ONLY active (flags=0x34) pages. Settled/sealed pages
        // (0x24) are navigated via next_page chain pointers. Reference format:
        // one B-tree entry per table, pointing to the current write head.
        let sentinel_tt = read_u32_le_at(bytes, sent_off + 8).unwrap_or(9999);
        let data_pages = pdb::page::active_data_pages(bytes, sentinel_tt);
        write_sentinel_btree(bytes, page_size, first, &data_pages);
    }

    // Bump the header's next unused page so it remains strictly greater
    // than every empty_candidate in the file.
    let nextu = pdb::file::next_unused_page(bytes)
        .unwrap_or(0)
        .max(total_pages)
        .max(new_ec.saturating_add(1));
    pdb::file::set_next_unused_page(bytes, nextu);

    // Bump seqdb so it remains strictly greater than every seqpage in the
    // file.
    let max_seq = max_seqpage_in_file(bytes, page_size);
    let seqdb = pdb::file::seqdb(bytes)
        .unwrap_or(0)
        .max(max_seq.saturating_add(1));
    pdb::file::set_seqdb(bytes, seqdb);
    Ok(())
}

// ── Diff classifier ─────────────────────────────────────────────────────────
//
// Decides whether the transition from an existing on-disk PDB to a new
// in-memory PdbData can be represented without rebuilding table topology.
// Accepted operations are row appends, target-playlist t08 removals, and
// bounded t00 metadata mutations. Any other shape is surfaced as an additive
// decline; production export treats that as a hard validation error.
//
// "Purely additive" means:
//
// - Every track id present in the existing PDB is also present in the
//   new PdbData. (Deletion would require row removal.)
// - Existing t00 rows may mutate known scalar fields and mapped string slots.
//   Same-size rows are patched directly; length-changing rows tombstone the old
//   active row and append a replacement with the same track id.
// - Every existing artist / album / genre / label / key / artwork id is
//   still present and its string is byte-identical.
// - Every existing playlist_tree id is still present with identical
//   parent_id / is_folder / name. `sort_order` may be patched in place
//   because the DJ software moves freshly exported playlists to the front of their
//   sibling list without rewriting the whole table.
// - t08 playlist_entries are represented as target-playlist removals plus
//   appended rows.
// - PDB menu tables t16/t17/t18 are never edited by normal export.

#[derive(Debug, Default)]
pub(crate) struct PdbAdditiveDiff {
    pub new_tracks: Vec<PdbTrackRowData>,
    pub mutated_tracks: Vec<PdbTrackRowMutation>,
    pub new_artists: Vec<(u32, String)>,
    pub new_albums: Vec<(u32, String, u32)>,
    pub new_genres: Vec<(u32, String)>,
    pub new_labels: Vec<(u32, String)>,
    pub new_keys: Vec<(u32, String)>,
    pub new_artwork: Vec<(u32, String)>,
    pub playlist_tree_sort_order_patches: Vec<PdbPlaylistTreeSortOrderPatch>,
    pub new_playlist_tree: Vec<(u32, u32, u32, bool, String)>,
    /// Desired final t08 entries; passed through to the existing in-place
    /// patch helpers, which figure out what to add and where.
    pub desired_t08_entries: Vec<PdbPlaylistEntryRow>,
    /// Desired t08 entries with no row on disk to become: the ones the
    /// export appends. A track a playlist holds twice has one row per copy,
    /// so a copy beyond what the disk holds is a new row here.
    pub appended_t08_entries: Vec<PdbPlaylistEntryRow>,
    /// t08 entries whose `(playlist_id, track_id)` identity is no longer
    /// desired at all — to be removed in-place. Does NOT include entries
    /// that are still desired but at a different `entry_index`; those are
    /// `repositioned_t08_entries` instead, so a position change is never a
    /// remove+add pair. A track a playlist holds more than once is the
    /// exception: its rows are removed and appended instead, because a patch
    /// by `(playlist_id, track_id)` can't tell the copies apart. Non-empty when mirror-mode export shrinks an
    /// existing playlist, or an additive export drops a track from it.
    pub removed_t08_entries: Vec<PdbPlaylistEntryRow>,
    /// Existing `(playlist_id, track_id)` entries whose desired
    /// `entry_index` differs from what's currently on disk — patched in
    /// place via `patch_t08_entry_indices_in_place` rather than deleted and
    /// re-added, so a playlist whose track order changes can never
    /// accumulate duplicate rows across repeated exports.
    /// `(playlist_id, track_id, new_entry_index)`.
    pub repositioned_t08_entries: Vec<(u32, u32, u32)>,
    /// tt=19 does not match the export's track count or the eDB's
    /// `property` row yet, so its page is rewritten for them (see
    /// [`t19_sync_target`]).
    pub sync_t19_ring: Option<(usize, T19Property)>,
}

/// What a diff does to t08 rows: removed, repositioned, appended.
type T08EntryDiff = (
    Vec<PdbPlaylistEntryRow>,
    Vec<(u32, u32, u32)>,
    Vec<PdbPlaylistEntryRow>,
);

#[derive(Debug, Clone)]
pub(crate) struct PdbTrackRowMutation {
    pub row: PdbTrackRowData,
    pub changed_fields: Vec<&'static str>,
}

/// A `t07` row's place: its sort order among its folder's items and, when
/// it moves to another folder, that folder's id (0: the top level).
#[derive(Debug, Clone)]
pub(crate) struct PdbPlaylistTreeSortOrderPatch {
    pub id: u32,
    pub sort_order: u32,
    pub parent_id: Option<u32>,
}

/// Reason a diff was rejected as non-additive. Returned for diagnostics
/// only — callers that don't care can collapse to `Option<diff>`.
#[derive(Debug, Clone)]
pub(crate) enum NonAdditiveReason {
    TrackIdRemoved(u32),
    DictionaryStringMutated {
        table: &'static str,
        id: u32,
        old: String,
        new: String,
    },
    DictionaryIdRemoved {
        table: &'static str,
        id: u32,
    },
    PlaylistTreeRowMutated {
        id: u32,
    },
    PlaylistTreeIdRemoved {
        id: u32,
    },
    Unparseable(String),
}

impl std::fmt::Display for NonAdditiveReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TrackIdRemoved(id) => write!(f, "track id {id} would be removed"),
            Self::DictionaryStringMutated {
                table,
                id,
                old,
                new,
            } => write!(f, "{table} id {id} renamed: {old:?} -> {new:?}"),
            Self::DictionaryIdRemoved { table, id } => {
                write!(f, "{table} id {id} would be removed")
            }
            Self::PlaylistTreeRowMutated { id } => {
                write!(f, "playlist_tree id {id} mutated (parent/folder/name)")
            }
            Self::PlaylistTreeIdRemoved { id } => {
                write!(f, "playlist_tree id {id} would be removed")
            }
            Self::Unparseable(msg) => write!(f, "PDB unparseable: {msg}"),
        }
    }
}

/// Classify the existing-vs-new transition. Returns `Ok(diff)` when the
/// transition is purely additive, `Err(reason)` otherwise. Callers map
/// `Err` to `None` under `auto`, or surface it under `locked`.
pub(crate) fn compute_additive_diff(
    existing_bytes: &[u8],
    new_data: &PdbData,
    desired_t08_entries: Vec<PdbPlaylistEntryRow>,
) -> Result<PdbAdditiveDiff, NonAdditiveReason> {
    let parsed = crate::pdb::reader::parse_pdb_bytes(existing_bytes)
        .map_err(|e| NonAdditiveReason::Unparseable(e.to_string()))?;

    // Older players take the song count from tt=19, not t00: 0 songs while
    // its page is still the init template (one sealed row, flags=0x24,
    // u5=1), otherwise the newest row id of its ring (see `t19_ring_rows`).
    // rekordbox's own exports keep that id at the track count. So any
    // export with tracks rewrites a template-state page or an app-written
    // ring whose newest id, name, color or version is off (a ring keeps its
    // date) -- including one onto a PDB that already has tracks, so a USB an
    // older build left at 0 songs (or "1 track") recovers on its next
    // export. A page a player has added rows to is left alone.
    let sync_t19_ring = t19_sync_target(
        existing_bytes,
        pdb::file::pdb_page_size(existing_bytes).unwrap_or(0),
        new_data.tracks.len(),
        new_data.t19_property.as_ref(),
    );

    // ── Tracks ──────────────────────────────────────────────────────
    let new_track_ids: std::collections::HashSet<u32> =
        new_data.tracks.iter().map(|t| t.id).collect();
    for existing in &parsed.tracks {
        if !new_track_ids.contains(&existing.id) {
            return Err(NonAdditiveReason::TrackIdRemoved(existing.id));
        }
    }

    // For every existing track id, collect bounded row mutations. The
    // apply step patches known scalar offsets and same-length string slots
    // directly in t00, preserving the page footer and any inactive rows.
    let new_tracks_by_id: std::collections::HashMap<u32, &PdbTrackRowData> =
        new_data.tracks.iter().map(|t| (t.id, t)).collect();
    let mut mutated_tracks = Vec::<PdbTrackRowMutation>::new();
    for existing in &parsed.tracks {
        if let Some(new_row) = new_tracks_by_id.get(&existing.id) {
            let mut changed_fields = Vec::<&'static str>::new();
            if existing.artist_id != new_row.artist_id {
                changed_fields.push("artist_id");
            }
            if existing.album_id != new_row.album_id {
                changed_fields.push("album_id");
            }
            if existing.artwork_id != new_row.artwork_id {
                changed_fields.push("artwork_id");
            }
            if existing.key_id != new_row.key_id {
                changed_fields.push("key_id");
            }
            if existing.genre_id != new_row.genre_id {
                changed_fields.push("genre_id");
            }
            if existing.composer_id != new_row.composer_id {
                changed_fields.push("composer_id");
            }
            if existing.label_id != new_row.label_id {
                changed_fields.push("label_id");
            }
            if existing.remixer_id != new_row.remixer_id {
                changed_fields.push("remixer_id");
            }
            if existing.content_link.unwrap_or(0) != new_row.content_link.unwrap_or(0) {
                changed_fields.push("content_link");
            }
            if existing.sample_rate_hz.unwrap_or(0) != new_row.sample_rate_hz.unwrap_or(0) {
                changed_fields.push("sample_rate_hz");
            }
            if existing.file_size_bytes.unwrap_or(0) != new_row.file_size_bytes.unwrap_or(0) {
                changed_fields.push("file_size_bytes");
            }
            if existing.master_content_id.unwrap_or(0) != new_row.master_content_id.unwrap_or(0) {
                changed_fields.push("master_content_id");
            }
            if existing.master_db_id.unwrap_or(0) != new_row.master_db_id.unwrap_or(0) {
                changed_fields.push("master_db_id");
            }
            if existing.bitrate_kbps.unwrap_or(0) != new_row.bitrate_kbps.unwrap_or(0) {
                changed_fields.push("bitrate_kbps");
            }
            if existing.track_number != new_row.track_number.unwrap_or(0) {
                changed_fields.push("track_number");
            }
            if existing.tempo_x100 != pdb::encoding::tempo_x100(new_row.bpm) {
                changed_fields.push("tempo_x100");
            }
            if existing.release_year.unwrap_or(0) != new_row.release_year.unwrap_or(0) {
                changed_fields.push("release_year");
            }
            if existing.bit_depth.unwrap_or(0) != new_row.bit_depth.unwrap_or(0) {
                changed_fields.push("bit_depth");
            }
            let new_duration_seconds = new_row.duration_seconds.unwrap_or(0).min(u16::MAX as u32);
            if existing.duration_seconds.unwrap_or(0) != new_duration_seconds {
                changed_fields.push("duration_seconds");
            }
            if existing.file_type.unwrap_or(0) != new_row.file_type.unwrap_or(0) {
                changed_fields.push("file_type");
            }
            if existing.color_id != new_row.color_id.unwrap_or(0) {
                changed_fields.push("color_id");
            }
            if existing.rating != new_row.rating.unwrap_or(0).min(5) {
                changed_fields.push("rating");
            }
            let new_title = sanitize_metadata(&new_row.title);
            if existing.title != new_title.as_ref() {
                changed_fields.push("title");
            }
            if existing.anlz_path != new_row.anlz_path {
                changed_fields.push("anlz_path");
            }
            if existing.track_file_path != new_row.file_path {
                changed_fields.push("file_path");
            }
            if existing.isrc.as_deref().unwrap_or("") != new_row.isrc.as_deref().unwrap_or("") {
                changed_fields.push("isrc");
            }
            if existing.date_added.as_deref().unwrap_or("")
                != new_row.date_added.as_deref().unwrap_or("")
            {
                changed_fields.push("date_added");
            }
            if existing.analyze_date.as_deref().unwrap_or("")
                != new_row
                    .analyze_date
                    .as_deref()
                    .or(new_row.date_added.as_deref())
                    .unwrap_or("")
            {
                changed_fields.push("analyze_date");
            }
            if existing.release_date.as_deref().unwrap_or("")
                != new_row.release_date.as_deref().unwrap_or("")
            {
                changed_fields.push("release_date");
            }
            let new_dj_comment = sanitize_metadata(new_row.dj_comment.as_deref().unwrap_or(""));
            if existing.dj_comment.as_deref().unwrap_or("") != new_dj_comment.as_ref() {
                changed_fields.push("dj_comment");
            }
            let new_file_name =
                sanitize_metadata(new_row.file_name.as_deref().unwrap_or(&new_row.file_path));
            if existing.file_name.as_deref().unwrap_or("") != new_file_name.as_ref() {
                changed_fields.push("file_name");
            }
            let existing_publish = existing
                .publish_track_info
                .as_deref()
                .is_some_and(crate::pdb::encoding::track_flag_on);
            if existing_publish != new_row.publish_track_info_on.unwrap_or(false) {
                changed_fields.push("publish_track_info_on");
            }
            let existing_autoload = existing
                .autoload_hotcues
                .as_deref()
                .is_some_and(crate::pdb::encoding::track_flag_on);
            if existing_autoload != new_row.autoload_hotcues_on.unwrap_or(false) {
                changed_fields.push("autoload_hotcues_on");
            }
            if !changed_fields.is_empty() {
                mutated_tracks.push(PdbTrackRowMutation {
                    row: (**new_row).clone(),
                    changed_fields,
                });
            }
        }
    }

    let existing_track_ids: std::collections::HashSet<u32> =
        parsed.tracks.iter().map(|t| t.id).collect();
    let new_tracks: Vec<PdbTrackRowData> = new_data
        .tracks
        .iter()
        .filter(|t| !existing_track_ids.contains(&t.id))
        .cloned()
        .collect();

    // ── Dictionary tables (genres, labels, keys, artists, artworks) ─
    fn check_dict_map(
        table: &'static str,
        existing: &std::collections::HashMap<u32, String>,
        new: impl Iterator<Item = (u32, String)>,
    ) -> Result<Vec<(u32, String)>, NonAdditiveReason> {
        let new_pairs: Vec<(u32, String)> = new.collect();
        let new_map: std::collections::HashMap<u32, &str> =
            new_pairs.iter().map(|(id, n)| (*id, n.as_str())).collect();
        for (id, existing_name) in existing {
            match new_map.get(id) {
                None => return Err(NonAdditiveReason::DictionaryIdRemoved { table, id: *id }),
                Some(new_name) if *new_name != existing_name.as_str() => {
                    return Err(NonAdditiveReason::DictionaryStringMutated {
                        table,
                        id: *id,
                        old: existing_name.clone(),
                        new: new_name.to_string(),
                    });
                }
                _ => {}
            }
        }
        let added: Vec<(u32, String)> = new_pairs
            .into_iter()
            .filter(|(id, _)| !existing.contains_key(id))
            .collect();
        Ok(added)
    }

    let new_artists = check_dict_map(
        "artists",
        &parsed.artists,
        new_data.artists.iter().map(|r| (r.id, r.name.clone())),
    )?;
    let new_genres = check_dict_map(
        "genres",
        &parsed.genres,
        new_data.genres.iter().map(|r| (r.id, r.name.clone())),
    )?;
    let new_labels = check_dict_map(
        "labels",
        &parsed.labels,
        new_data.labels.iter().map(|r| (r.id, r.name.clone())),
    )?;
    let new_keys = check_dict_map(
        "keys",
        &parsed.keys,
        new_data.keys.iter().map(|r| (r.id, r.name.clone())),
    )?;
    let new_artwork = check_dict_map(
        "artwork",
        &parsed.artworks,
        new_data.artwork.iter().map(|r| (r.id, r.path.clone())),
    )?;

    // ── Albums ───────────────────────────────────────────────────────
    // Checked by name only: the reader doesn't keep an existing album's
    // artist id. A new album takes its artist id from `new_data`.
    check_dict_map(
        "albums",
        &parsed.albums,
        new_data.albums.iter().map(|r| (r.id, r.name.clone())),
    )?;
    let new_albums: Vec<(u32, String, u32)> = new_data
        .albums
        .iter()
        .filter(|r| !parsed.albums.contains_key(&r.id))
        .map(|r| (r.id, r.name.clone(), r.artist_id))
        .collect();

    // ── Playlist tree ────────────────────────────────────────────────
    let existing_pt: std::collections::HashMap<u32, &crate::pdb::reader::PdbPlaylistTreeRow> =
        parsed.playlist_tree.iter().map(|r| (r.id, r)).collect();
    for new_row in &new_data.playlist_tree {
        if let Some(existing) = existing_pt.get(&new_row.id) {
            // Existing playlist identity must remain stable. Only sort_order
            // is allowed to change, because that is a fixed-width field and
            // Used to put the exported playlist first.
            if existing.parent_id != new_row.parent_id
                || existing.is_folder != new_row.is_folder
                || existing.name != new_row.name
            {
                return Err(NonAdditiveReason::PlaylistTreeRowMutated { id: new_row.id });
            }
        }
    }
    let new_pt_ids: std::collections::HashSet<u32> =
        new_data.playlist_tree.iter().map(|r| r.id).collect();
    for existing in &parsed.playlist_tree {
        if !new_pt_ids.contains(&existing.id) {
            return Err(NonAdditiveReason::PlaylistTreeIdRemoved { id: existing.id });
        }
    }
    let new_playlist_tree: Vec<(u32, u32, u32, bool, String)> = new_data
        .playlist_tree
        .iter()
        .filter(|r| !existing_pt.contains_key(&r.id))
        .map(|r| (r.id, r.parent_id, r.sort_order, r.is_folder, r.name.clone()))
        .collect();
    let playlist_tree_sort_order_patches: Vec<PdbPlaylistTreeSortOrderPatch> = new_data
        .playlist_tree
        .iter()
        .filter_map(|new_row| {
            let existing = existing_pt.get(&new_row.id)?;
            (existing.sort_order != new_row.sort_order).then_some(PdbPlaylistTreeSortOrderPatch {
                id: new_row.id,
                sort_order: new_row.sort_order,
                parent_id: None,
            })
        })
        .collect();

    // ── t08 deletion + reposition check ─────────────────────────────
    //
    // `desired_t08_entries` describes the FINAL desired set for every
    // playlist it has entries for (an export passes one playlist, the
    // strict parity repair all it merges). An existing entry is matched against it by
    // `(playlist_id, track_id)` identity only -- `entry_index` is a
    // position, not part of identity (see `PdbPlaylistEntryRow`'s doc comment and
    // `patch_t08_entry_indices_in_place`). This keeps a track whose order
    // changed from ever being computed as a remove+add pair: it is either
    // unchanged, or its position is patched in place, never both removed
    // and re-added.
    let (removed_t08_entries, repositioned_t08_entries, appended_t08_entries): T08EntryDiff =
        if !desired_t08_entries.is_empty() {
            let target_playlist_ids: std::collections::HashSet<u32> =
                desired_t08_entries.iter().map(|k| k.playlist_id).collect();
            // A track a playlist holds more than once has several rows under one
            // identity, so rows are paired by occurrence: the n-th existing row of
            // an identity is matched to the n-th desired one. Extra existing rows
            // are removed, extra desired ones appended, and a matched pair is only
            // a reposition when its position differs.
            let mut desired_by_identity: std::collections::HashMap<(u32, u32), Vec<u32>> =
                std::collections::HashMap::new();
            for k in &desired_t08_entries {
                desired_by_identity
                    .entry((k.playlist_id, k.track_id))
                    .or_default()
                    .push(k.entry_index);
            }
            for indexes in desired_by_identity.values_mut() {
                indexes.sort_unstable();
            }
            let mut existing_by_identity: std::collections::HashMap<
                (u32, u32),
                Vec<PdbPlaylistEntryRow>,
            > = std::collections::HashMap::new();
            for k in collect_t08_entry_keys(existing_bytes, PAGE_SIZE) {
                if target_playlist_ids.contains(&k.playlist_id) {
                    existing_by_identity
                        .entry((k.playlist_id, k.track_id))
                        .or_default()
                        .push(k);
                }
            }
            let mut removed = Vec::new();
            let mut repositioned = Vec::new();
            let mut appended = Vec::new();
            for (key, mut rows) in existing_by_identity {
                rows.sort_by_key(|row| row.entry_index);
                let matched = rows.len();
                let desired = desired_by_identity.remove(&key).unwrap_or_default();
                for (position, row) in rows.into_iter().enumerate() {
                    match desired.get(position) {
                        None => removed.push(row),
                        Some(&new_entry_index) if new_entry_index != row.entry_index => {
                            repositioned.push((row.playlist_id, row.track_id, new_entry_index));
                        }
                        Some(_) => {}
                    }
                }
                for entry_index in desired.iter().skip(matched) {
                    appended.push(PdbPlaylistEntryRow {
                        entry_index: *entry_index,
                        track_id: key.1,
                        playlist_id: key.0,
                    });
                }
            }
            // Whatever is left was never on disk at all.
            for (key, indexes) in desired_by_identity {
                for entry_index in indexes {
                    appended.push(PdbPlaylistEntryRow {
                        entry_index,
                        track_id: key.1,
                        playlist_id: key.0,
                    });
                }
            }
            (removed, repositioned, appended)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };

    Ok(PdbAdditiveDiff {
        new_tracks,
        mutated_tracks,
        new_artists,
        new_albums,
        new_genres,
        new_labels,
        new_keys,
        new_artwork,
        playlist_tree_sort_order_patches,
        new_playlist_tree,
        desired_t08_entries,
        appended_t08_entries,
        removed_t08_entries,
        repositioned_t08_entries,
        sync_t19_ring,
    })
}

// ── In-place removal helpers ────────────────────────────────────────────────

/// Remove t08 playlist_entries in place.
///
/// Walks every data page in the t08 chain; for each page that contains a
/// row whose decoded key is in `victims`, rewrites the page without that
/// row. Chain structure (next_page pointers, sentinel page) is preserved.
/// `last_page` in the table pointer steps back when the tail data page(s)
/// become empty after removal.
pub(crate) fn remove_t08_entries_in_place(
    bytes: &mut [u8],
    page_size: usize,
    victims: &[PdbPlaylistEntryRow],
) -> PdbResult<()> {
    if victims.is_empty() {
        return Ok(());
    }
    let victim_set: std::collections::HashSet<PdbPlaylistEntryRow> =
        victims.iter().copied().collect();

    let (_ec, first, last) = table_ptr_fields(bytes, pdb::table::PLAYLIST_ENTRIES)
        .ok_or_else(|| PdbError::Invalid("remove_t08_entries: table 8 pointer missing".into()))?;
    let chain = collect_chain_pages(bytes, page_size, first, last)
        .ok_or_else(|| PdbError::Invalid("remove_t08_entries: t08 chain unreachable".into()))?;

    let mut any_changed = false;

    for &page_idx in chain.iter().skip(1) {
        let Some(off) = page_offset(page_idx, page_size) else {
            continue;
        };
        let page_view: Vec<u8> = match bytes.get(off..off + page_size) {
            Some(s) => s.to_vec(),
            None => continue,
        };
        let present = pdb::page::present_rows(&page_view);
        let kept: Vec<Vec<u8>> = present
            .iter()
            .filter(|row| {
                pdb::row::playlist_entry(row).is_none_or(|entry| !victim_set.contains(&entry))
            })
            .cloned()
            .collect();

        if kept.len() == present.len() {
            continue;
        }
        any_changed = true;

        let ok = rewrite_variable_page_rows_in_place(bytes, page_idx, &kept, page_size);
        if !ok {
            return Err(PdbError::Invalid(format!(
                "remove_t08_entries: rewrite failed for page {page_idx}"
            )));
        }
        // `rewrite_variable_page_rows_in_place` left `(u5, num_rl) = (trc,
        // trc-1)` and all-bits rowpf/tranrf in every footer group.  tt=8 is
        // a `u5=1` table, so re-stamp the full convention — not just
        // `(u5, num_rl)` — or a mirror-mode removal leaves every remaining
        // row falsely marked "active" in tranrf instead of just the last.
        if let Some(page) = bytes.get_mut(off..off + page_size) {
            apply_page_footer_convention(page, pdb::table::PLAYLIST_ENTRIES, kept.len());
        }
    }

    if !any_changed {
        return Ok(());
    }

    // Step last_page back past any tail pages that became empty.
    let new_last = chain
        .iter()
        .skip(1)
        .rev()
        .find(|&&page_idx| {
            page_offset(page_idx, page_size)
                .and_then(|off| bytes.get(off..off + page_size))
                .map(|p| !pdb::page::present_rows(p).is_empty())
                .unwrap_or(false)
        })
        .copied()
        .unwrap_or(first);

    if new_last != last {
        let new_ec = new_last.saturating_add(1);
        if !set_table_ptr_fields(bytes, pdb::table::PLAYLIST_ENTRIES, new_ec, first, new_last) {
            return Err(PdbError::Invalid(
                "remove_t08_entries: set_table_ptr_fields failed".into(),
            ));
        }
    }

    Ok(())
}

// ── In-place t00 row mutation helpers ────────────────────────────────────────

/// The t00 string slots the writer owns, by the field that fills them (see
/// [`track_string_slots`]). The others keep the bytes the row has.
const TRACK_STRING_FIELDS: [(&str, usize); 11] = [
    ("isrc", 0),
    ("publish_track_info_on", 6),
    ("autoload_hotcues_on", 7),
    ("date_added", 10),
    ("release_date", 11),
    ("anlz_path", 14),
    ("analyze_date", 15),
    ("dj_comment", 16),
    ("title", 17),
    ("file_name", 19),
    ("file_path", 20),
];

/// Patch the fixed-width fields of a t00 row that `fields` names
/// (`changed_fields`, by their [`pdb::row::track_field::ALL`] names) with
/// `desired`'s values, leaving every other byte as it is.
fn patch_changed_track_scalars(
    patched: &mut [u8],
    fields: &std::collections::HashSet<&'static str>,
    desired: &PdbTrackRowData,
) {
    let fresh = track_row_fields(desired);
    for (field, range) in pdb::row::track_field::ALL {
        if fields.contains(field) {
            patched[range.clone()].copy_from_slice(&fresh[range]);
        }
    }
}

/// A changed t00 row that no longer fits its slot, rebuilt from the row it
/// replaces: the fixed-width fields and string slots the change doesn't
/// touch keep their bytes (composer, label, original artist, the strings
/// the writer doesn't model, ...), and only the changed fields take the
/// encoder's bytes. The strings are laid out again with the encoder's
/// alignment. Falls back to a full encode only when the old row's string
/// table can't be read.
fn rebuild_track_row_preserving(row: &[u8], mutation: &PdbTrackRowMutation) -> PdbResult<Vec<u8>> {
    const STRING_START: usize = 136;
    let fresh = encode_track_row(&mutation.row)?;
    let fields: std::collections::HashSet<&'static str> =
        mutation.changed_fields.iter().copied().collect();
    let slot_bytes = |source: &[u8], slot: usize| -> Option<Vec<u8>> {
        let at = pdb::row::track_string_offset(source, slot)?;
        let len = pdb::row::pdb_string_len(source, at)?;
        source.get(at..at + len).map(<[u8]>::to_vec)
    };
    let mut slots = Vec::with_capacity(21);
    for slot in 0..21 {
        let changed = TRACK_STRING_FIELDS
            .iter()
            .any(|&(field, owned)| owned == slot && fields.contains(field));
        let bytes = if changed {
            slot_bytes(&fresh, slot)
        } else {
            slot_bytes(row, slot)
        };
        let Some(bytes) = bytes else {
            return Ok(fresh);
        };
        slots.push(bytes);
    }

    let mut out = row
        .get(..STRING_START)
        .map(<[u8]>::to_vec)
        .unwrap_or_else(|| fresh[..STRING_START].to_vec());
    patch_changed_track_scalars(&mut out, &fields, &mutation.row);
    for (index, bytes) in slots.iter().enumerate() {
        // Same alignment as the encoder: the path and any long string start
        // on a 4-byte boundary.
        if index == 20 || matches!(bytes.first(), Some(0x40 | 0x90)) {
            out.resize(out.len().next_multiple_of(4), 0);
        }
        let offset = u16::try_from(out.len()).map_err(|_| {
            PdbError::Invalid(format!(
                "track row too large for PDB encoding (id {})",
                mutation.row.id
            ))
        })?;
        pdb::row::set_track_string_offset(&mut out, index, offset);
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

/// `row` with the fields `mutation` changes patched in place, or `None`
/// when a changed string no longer fits its slot (or a slot is misaligned):
/// the row is then relocated ([`rebuild_track_row_preserving`]).
pub(super) fn build_same_size_track_row_patch(
    row: &[u8],
    mutation: &PdbTrackRowMutation,
) -> PdbResult<Option<Vec<u8>>> {
    if row.len() < 136 {
        return Err(PdbError::Invalid(format!(
            "PDB additive track mutation blocked: t00 row {} is too short ({})",
            mutation.row.id,
            row.len()
        )));
    }

    if pdb::row::misaligned_track_string_slots(row)
        .next()
        .is_some()
    {
        // Force the caller down the relocate path (full re-encode + tombstone + append) instead
        // of patching content back into the same misaligned slot bounds.
        return Ok(None);
    }

    let mut patched = row.to_vec();
    let fields: std::collections::HashSet<&'static str> =
        mutation.changed_fields.iter().copied().collect();
    patch_changed_track_scalars(&mut patched, &fields, &mutation.row);

    let strings = track_string_slots(&mutation.row);
    for (field, slot) in TRACK_STRING_FIELDS {
        if !fields.contains(field) {
            continue;
        }
        let mut desired = strings[slot].clone();
        if slot == 19 {
            // Slot 19 (filename) is followed by alignment padding to keep slot 20 (UTF-16
            // path) at a 4-byte aligned offset. Include that same padding in the desired
            // bytes so the same-size check passes.
            let start = pdb::row::track_string_offset(&patched, 19).unwrap_or(0);
            desired.resize((start + desired.len()).next_multiple_of(4) - start, 0);
        }
        if !patch_track_row_slot_bytes_if_len_matches(&mut patched, slot, &desired) {
            return Ok(None);
        }
    }
    Ok(Some(patched))
}

/// Tombstone a row's slot within its page (clear it from `rowpf`, decrement
/// the page's active-row count) and zero its id field so the vacated slot isn't left as a live
/// duplicate of whatever row replaces it elsewhere in the chain.
///
/// `id_field_offset` is the row-relative byte offset of the table's id field: `0x48` (72) for
/// tracks (t00), `4` for artists (t02), `12` for albums (t03).
fn mark_row_slot_inactive(
    bytes: &mut [u8],
    page_idx: u32,
    slot: pdb::page::RowSlot,
    id_field_offset: usize,
    page_size: usize,
) -> PdbResult<()> {
    let off = page_offset(page_idx, page_size).ok_or_else(|| {
        PdbError::Invalid(format!(
            "PDB additive track mutation blocked: page {page_idx} out of bounds"
        ))
    })?;
    let rowpf_off = off + slot.footer.group.rowpf_off;
    let rowpf = read_u16_le_at(bytes, rowpf_off).ok_or_else(|| {
        PdbError::Invalid("PDB additive track mutation blocked: rowpf missing".into())
    })?;
    if rowpf & slot.footer.bit == 0 {
        return Ok(());
    }
    let new_rowpf = rowpf & !slot.footer.bit;
    bytes[rowpf_off..rowpf_off + 2].copy_from_slice(&new_rowpf.to_le_bytes());
    // `tranrf` and `(u5, num_rl)` stay as they are: they describe the page's
    // last transaction and must keep matching each other (docs/PDB.md "Page
    // Footer Conventions"); adding the vacated slot to `tranrf` alone broke
    // that on rekordbox's pages.

    // Zero the id field in the row we're vacating. The replacement row carries the same id to a
    // new slot elsewhere in the chain, so leaving the old id in place here would make this
    // tombstoned slot a live duplicate of the new row's id (the export
    // tests check this with `detect_pdb_tombstoned_playlist_tree_ids`).
    let row_abs = off + HEAP_START + slot.start;
    if let Some(id_off) = row_abs.checked_add(id_field_offset)
        && id_off + 4 <= bytes.len()
    {
        bytes[id_off..id_off + 4].copy_from_slice(&0u32.to_le_bytes());
    }

    let page = &mut bytes[off..off + page_size];
    if let Some((num_row_offsets, num_rows)) = pdb::page::read_slot_counts(page) {
        pdb::page::write_slot_counts(page, num_row_offsets, num_rows.saturating_sub(1));
    }
    // Tombstone state is tracked only in the row footer bitmasks; page_flags
    // must not be changed here (see tombstone policy in remove_ids_from_pdb).
    Ok(())
}

// ── Shared steps of the in-place row writers below ──────────────────────────

/// The in-place row writers work on whole pages of the size players use.
/// `what` names the writer in the error.
fn require_whole_pages(bytes: &[u8], page_size: usize, what: &str) -> PdbResult<()> {
    if page_size != PAGE_SIZE || bytes.len() < page_size || !bytes.len().is_multiple_of(page_size) {
        return Err(PdbError::Invalid(format!(
            "{what} blocked: invalid page alignment"
        )));
    }
    Ok(())
}

/// A table's chain, data pages after its sentinel; `what` names the writer
/// and `table` the table in the errors.
fn require_chain(
    bytes: &[u8],
    page_size: usize,
    table_type: u32,
    what: &str,
    table: &str,
) -> PdbResult<Vec<u32>> {
    let (_ec, first, last) = table_ptr_fields(bytes, table_type)
        .ok_or_else(|| PdbError::Invalid(format!("{what} blocked: {table} pointer missing")))?;
    collect_chain_pages(bytes, page_size, first, last)
        .ok_or_else(|| PdbError::Invalid(format!("{what} blocked: {table} chain invalid")))
}

/// Every row `wanted` names was found (`found`); else an error naming the
/// missing ones.
fn require_all_found<V>(
    wanted: &std::collections::HashMap<u32, V>,
    found: &std::collections::HashSet<u32>,
    what: &str,
    table: &str,
) -> PdbResult<()> {
    if found.len() == wanted.len() {
        return Ok(());
    }
    let missing = wanted
        .keys()
        .filter(|id| !found.contains(id))
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(PdbError::Invalid(format!(
        "{what} incomplete: missing {table} row(s) {missing}"
    )))
}

/// The live rows of `pages` inside their page's used heap: the page, the
/// slot, and the row's start and length in the file.
fn live_heap_rows(
    bytes: &[u8],
    page_size: usize,
    pages: &[u32],
) -> Vec<(u32, pdb::page::RowSlot, usize, usize)> {
    let mut rows = Vec::new();
    for &page_idx in pages {
        let Some(off) = page_offset(page_idx, page_size) else {
            continue;
        };
        let Some(page) = bytes.get(off..off + page_size) else {
            continue;
        };
        let used = crate::pdb::page::used_size(page).unwrap_or(0) as usize;
        if used == 0 {
            continue;
        }
        let payload_len = used.min(page_size.saturating_sub(HEAP_START));
        for slot in pdb::page::row_slots(page) {
            if !slot.present || slot.end > payload_len || slot.start >= slot.end {
                continue;
            }
            rows.push((
                page_idx,
                slot,
                off + HEAP_START + slot.start,
                slot.end - slot.start,
            ));
        }
    }
    rows
}

/// Appends the rows the writer relocated to the table's chain; the page
/// they land on joins `pages`.
fn append_relocated_rows(
    bytes: &mut Vec<u8>,
    table_type: u32,
    rows: &[Vec<u8>],
    page_size: usize,
    pages: &mut std::collections::HashSet<u32>,
) -> PdbResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let outcome = append_rows_to_chain_in_place(bytes, table_type, rows, page_size)?;
    if outcome.pages_reused > 0 || outcome.pages_appended > 0 {
        pages.insert(outcome.new_last_page);
    }
    Ok(())
}

pub(crate) fn patch_playlist_tree_sort_orders_in_place(
    bytes: &mut [u8],
    patches: &[PdbPlaylistTreeSortOrderPatch],
    page_size: usize,
) -> PdbResult<usize> {
    if patches.is_empty() {
        return Ok(0);
    }
    const WHAT: &str = "PDB additive playlist-tree sort patch";
    require_whole_pages(bytes, page_size, WHAT)?;
    let desired_by_id: std::collections::HashMap<u32, &PdbPlaylistTreeSortOrderPatch> =
        patches.iter().map(|p| (p.id, p)).collect();
    let chain = require_chain(bytes, page_size, pdb::table::PLAYLIST_TREE, WHAT, "t07")?;

    let mut patched_ids = std::collections::HashSet::<u32>::new();
    let mut patched_pages = std::collections::HashSet::<u32>::new();
    for (page_idx, _, row_abs, row_len) in live_heap_rows(bytes, page_size, &chain[1..]) {
        if row_len < 20 {
            continue;
        }
        let Some(playlist_id) = read_u32_le_at(bytes, row_abs + 12) else {
            continue;
        };
        let Some(patch) = desired_by_id.get(&playlist_id) else {
            continue;
        };
        bytes[row_abs + 8..row_abs + 12].copy_from_slice(&patch.sort_order.to_le_bytes());
        if let Some(parent_id) = patch.parent_id {
            bytes[row_abs..row_abs + 4].copy_from_slice(&parent_id.to_le_bytes());
        }
        patched_ids.insert(playlist_id);
        patched_pages.insert(page_idx);
    }
    require_all_found(&desired_by_id, &patched_ids, WHAT, "t07")?;
    stamp_pages_seq(bytes, page_size, patched_pages);
    Ok(patched_ids.len())
}

pub(crate) fn mutate_tracks_in_place(
    bytes: &mut Vec<u8>,
    mutations: &[PdbTrackRowMutation],
    page_size: usize,
) -> PdbResult<usize> {
    if mutations.is_empty() {
        return Ok(0);
    }
    const WHAT: &str = "PDB additive track mutation";
    require_whole_pages(bytes, page_size, WHAT)?;
    let desired_by_id: std::collections::HashMap<u32, &PdbTrackRowMutation> =
        mutations.iter().map(|m| (m.row.id, m)).collect();
    let chain = require_chain(bytes, page_size, pdb::table::TRACKS, WHAT, "t00")?;

    let mut patched_ids = std::collections::HashSet::<u32>::new();
    let mut patched_pages = std::collections::HashSet::<u32>::new();
    let mut replacement_rows = Vec::<Vec<u8>>::new();
    for (page_idx, slot, row_abs, row_len) in live_heap_rows(bytes, page_size, &chain[1..]) {
        if row_len < 136 {
            continue;
        }
        let Some(track_id) = read_u32_le_at(bytes, row_abs + 72) else {
            continue;
        };
        let Some(mutation) = desired_by_id.get(&track_id).copied() else {
            continue;
        };
        let Some(row_view) = bytes.get(row_abs..row_abs + row_len) else {
            continue;
        };
        if let Some(patched_row) = build_same_size_track_row_patch(row_view, mutation)? {
            bytes[row_abs..row_abs + row_len].copy_from_slice(&patched_row);
        } else {
            let replacement = rebuild_track_row_preserving(row_view, mutation)?;
            if replacement.len() > MAX_ROW_LEN {
                return Err(PdbError::Invalid(format!(
                    "{WHAT} blocked: replacement t00 row {} exceeds page capacity ({} bytes; max {MAX_ROW_LEN})",
                    mutation.row.id,
                    replacement.len()
                )));
            }
            mark_row_slot_inactive(bytes, page_idx, slot, 0x48, page_size)?;
            replacement_rows.push(replacement);
        }
        patched_ids.insert(track_id);
        patched_pages.insert(page_idx);
    }
    require_all_found(&desired_by_id, &patched_ids, WHAT, "t00")?;
    append_relocated_rows(
        bytes,
        pdb::table::TRACKS,
        &replacement_rows,
        page_size,
        &mut patched_pages,
    )?;
    stamp_pages_seq(bytes, page_size, patched_pages);
    Ok(patched_ids.len())
}

/// Relocate existing dictionary-table (artists t02, albums t03) rows whose id matches one of
/// `rows`, replacing each with freshly-encoded bytes of a possibly different length. Unlike
/// `mutate_tracks_in_place`, there is no same-size in-place patch attempt: every current caller
/// (the string-alignment repair) always needs a full re-encode, since the row's content hasn't
/// changed — only its byte layout (the UTF-16 name slot moving to a 4-byte aligned offset).
///
/// `id_offset` is the row-relative byte offset of the table's id field (`4` for artists, `12`
/// for albums).
pub(crate) fn realign_dictionary_rows_in_place(
    bytes: &mut Vec<u8>,
    table_type: u32,
    id_offset: usize,
    rows: &[(u32, Vec<u8>)],
    page_size: usize,
) -> PdbResult<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    const WHAT: &str = "PDB dictionary row realignment";
    require_whole_pages(bytes, page_size, WHAT)?;
    let desired_by_id: std::collections::HashMap<u32, &Vec<u8>> =
        rows.iter().map(|(id, row)| (*id, row)).collect();
    let table = format!("table {table_type}");
    // Chain validity is still required below to append the relocated rows, but the *search* for
    // rows to relocate deliberately scans every physical page stamped with this table type,
    // exactly like `detect_pdb_string_misalignment` does -- not just pages reachable by walking
    // the first/last chain pointers. A page can hold a stale row that's still `present` (e.g.
    // left behind, orphaned from the live chain, by an earlier rewrite that only touched
    // currently-referenced rows) while `detect_pdb_string_misalignment`'s raw scan still finds
    // it; walking only the chain here would silently leave such rows unfixed while this function
    // still reports success.
    require_chain(bytes, page_size, table_type, WHAT, &table)?;

    let mut patched_ids = std::collections::HashSet::<u32>::new();
    let mut patched_pages = std::collections::HashSet::<u32>::new();
    let mut replacement_rows = Vec::<Vec<u8>>::new();
    let table_pages: Vec<u32> = pdb::page::data_pages(bytes)
        .filter(|(_, page)| pdb::page::table_type(page) == Some(table_type))
        .map(|(index, _)| index)
        .collect();
    for page_idx in table_pages {
        let Some(off) = page_offset(page_idx, page_size) else {
            continue;
        };
        let slots = pdb::page::row_slots(&bytes[off..off + page_size]);
        for slot in slots {
            if !slot.present {
                continue;
            }
            let row_abs = off + HEAP_START + slot.start;
            let row_len = slot.end - slot.start;
            if row_len < id_offset + 4 {
                continue;
            }
            let Some(id) = read_u32_le_at(bytes, row_abs + id_offset) else {
                continue;
            };
            let Some(replacement) = desired_by_id.get(&id).copied() else {
                continue;
            };
            if replacement.len() > MAX_ROW_LEN {
                return Err(PdbError::Invalid(format!(
                    "{WHAT} blocked: replacement table {table_type} row {id} exceeds page capacity ({} bytes; max {MAX_ROW_LEN})",
                    replacement.len()
                )));
            }
            mark_row_slot_inactive(bytes, page_idx, slot, id_offset, page_size)?;
            replacement_rows.push(replacement.clone());
            patched_ids.insert(id);
            patched_pages.insert(page_idx);
        }
    }
    require_all_found(&desired_by_id, &patched_ids, WHAT, &table)?;
    append_relocated_rows(
        bytes,
        table_type,
        &replacement_rows,
        page_size,
        &mut patched_pages,
    )?;
    stamp_pages_seq(bytes, page_size, patched_pages);
    Ok(patched_ids.len())
}

// ── Orchestrator ────────────────────────────────────────────────────────────

/// Apply a fully-classified additive diff to a copy of the existing PDB
/// bytes. Drives every per-table wrapper in foreign-key dependency order
/// so that newly-allocated dictionary IDs are present in the file before
/// the rows that reference them.
///
/// `t08` playlist_entries handling is split across three steps below:
/// removal (mirror mode), appending new entries via the unified
/// `append_rows_to_chain_in_place` path, and repositioning existing entries
/// whose `entry_index` changed in place.
///
/// On success returns the patched bytes; on failure returns the same
/// `PdbError::Invalid` variant the caller would see from the
/// legacy path so error messages match across both write modes.
pub(crate) fn apply_additive_diff(
    existing_bytes: &[u8],
    diff: &PdbAdditiveDiff,
    page_size: usize,
) -> PdbResult<Vec<u8>> {
    let mut out = existing_bytes.to_vec();

    // Order matters for the empty-candidate page numbers that older players
    // validate. Playlist-tree rows are independent of track/dictionary rows,
    // and reference exports assign tt=7 the first free tail candidate on first export.
    // Append tt=7 before metadata/track growth advances next_unused.
    patch_playlist_tree_sort_orders_in_place(
        &mut out,
        &diff.playlist_tree_sort_order_patches,
        page_size,
    )?;
    append_playlist_tree_in_place(&mut out, &diff.new_playlist_tree, page_size)?;

    // Dictionary tables before tracks, so foreign-key lookups resolve in the
    // final PDB. Playlist entries stay last because they reference both tracks
    // and playlists.
    append_genres_in_place(&mut out, &diff.new_genres, page_size)?;
    append_labels_in_place(&mut out, &diff.new_labels, page_size)?;
    append_keys_in_place(&mut out, &diff.new_keys, page_size)?;
    append_artists_in_place(&mut out, &diff.new_artists, page_size)?;
    append_albums_in_place(&mut out, &diff.new_albums, page_size)?;
    append_artwork_in_place(&mut out, &diff.new_artwork, page_size)?;

    append_tracks_in_place(&mut out, &diff.new_tracks, page_size)?;
    mutate_tracks_in_place(&mut out, &diff.mutated_tracks, page_size)?;

    // ── t08 playlist_entries: removal (mirror mode) ─────────────────
    remove_t08_entries_in_place(&mut out, page_size, &diff.removed_t08_entries)?;

    // ── t08 playlist_entries: append new entries ─────────────────────
    //
    // The entries in desired but not in the existing chain, through the
    // unified appender, which also handles the first-export case where t08
    // has no data pages yet.
    if !diff.appended_t08_entries.is_empty() {
        // The diff names the rows to append: an entry whose entry_index is
        // about to be patched in place below is not among them.
        let added_rows: Vec<Vec<u8>> = diff
            .appended_t08_entries
            .iter()
            .map(|k| {
                crate::pdb::encoding::encode_playlist_entry_row(
                    k.entry_index,
                    k.track_id,
                    k.playlist_id,
                )
            })
            .collect();
        if !added_rows.is_empty() {
            append_rows_to_chain_in_place(
                &mut out,
                pdb::table::PLAYLIST_ENTRIES,
                &added_rows,
                page_size,
            )?;
        }
    }

    // ── t08 playlist_entries: reposition existing entries in place ──────
    //
    // A track whose entry_index changed (e.g. the playlist was reordered)
    // but whose (playlist_id, track_id) identity is unchanged is patched
    // in place here rather than removed and re-added -- see
    // `patch_t08_entry_indices_in_place`'s doc comment for why that
    // matters.
    if !diff.repositioned_t08_entries.is_empty() {
        patch_t08_entry_indices_in_place(&mut out, &diff.repositioned_t08_entries, page_size);
    }

    if let Some((track_count, property)) = &diff.sync_t19_ring {
        sync_t19_ring_page(&mut out, page_size, *track_count, property)?;
    }

    Ok(out)
}

/// Convenience entry point used from the dispatch shim. Builds the diff,
/// applies it, validates, and returns the new bytes. A transition that
/// isn't additive is an error naming why: production export stops there,
/// because populated PDBs must not fall through to a fresh rebuild.
pub(crate) fn try_write_pdb_additive_in_place(
    existing_bytes: &[u8],
    new_data: &PdbData,
    desired_t08_entries: Vec<PdbPlaylistEntryRow>,
    page_size: usize,
) -> PdbResult<(Vec<u8>, AdditiveWriteSummary)> {
    let diff =
        compute_additive_diff(existing_bytes, new_data, desired_t08_entries).map_err(|reason| {
            PdbError::Invalid(format!(
                "PDB export blocked: topology-locked additive writer declined this change \
                 ({reason}); refusing unsafe fresh rebuild"
            ))
        })?;

    let summary = AdditiveWriteSummary {
        new_tracks: diff.new_tracks.len(),
        changed_tracks: diff.mutated_tracks.len(),
        new_playlist_tree: diff.new_playlist_tree.len(),
    };

    let mut bytes = apply_additive_diff(existing_bytes, &diff, page_size)?;
    if let Some(compatibility) = pdb::file::compatibility(existing_bytes) {
        pdb::file::set_compatibility(&mut bytes, compatibility);
    }

    // Rebuild sentinel B-trees for tt=0, tt=7, tt=19. The tt=19 (history_runtime)
    // B-tree is not updated by the regular append path, leaving ne=0. Every accepted
    // Reference exports — including single-page exports — have ne=1 for tt=19.
    // This call is idempotent: tt=0 and tt=7 sentinels are already correct.
    rebuild_sentinel_btrees_inplace(&mut bytes);

    // rebuild_sentinel_btrees_inplace raises sentinel seqpages to max_data_seqpage+1.
    // seqdb must be strictly GREATER than all seqpages (including sentinels), so
    // re-bump it here after the sentinels are updated.
    // .max(34) matches reference fresh-export values and is a no-op for existing
    // USBs that already have seqdb > 34.
    {
        let max_seq = max_seqpage_in_file(&bytes, PAGE_SIZE);
        let cur = crate::pdb::file::seqdb(&bytes).unwrap_or(0);
        let seqdb = cur.max(max_seq.saturating_add(1)).max(34);
        crate::pdb::file::set_seqdb(&mut bytes, seqdb);
    }

    fix_tt8_num_rl_conventions_inplace(&mut bytes);

    // Defense in depth: `repositioned_t08_entries` (above) prevents new t08
    // duplicates from being created, but this sweep also self-heals a USB
    // that already has duplicate (playlist_id, track_id) rows from before
    // that fix existed -- every additive export cleans them up a little
    // more, without requiring a manual repair action.
    // The expected counts keep a track the playlist holds twice.
    let mut expected: std::collections::HashMap<(u32, u32), usize> =
        std::collections::HashMap::new();
    for entry in &diff.desired_t08_entries {
        *expected
            .entry((entry.playlist_id, entry.track_id))
            .or_default() += 1;
    }
    remove_duplicate_playlist_entries_inplace(&mut bytes, &expected);

    // Do NOT pad to next_unused here. The blank ec pages come naturally from
    // the resize done in append_rows_to_chain_in_place when overflow is placed
    // at max(physical_end, next_unused) — pages between physical_end and the
    // overflow page are already zeroed by Vec::resize. Padding further to
    // next_unused would overshoot the expected file size; working reference
    // exports have next_unused > file_page_count.

    Ok((bytes, summary))
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AdditiveWriteSummary {
    pub new_tracks: usize,
    pub changed_tracks: usize,
    pub new_playlist_tree: usize,
}

// ── Per-table wrappers ──────────────────────────────────────────────────────
//
// Trivial typed entry points around `append_rows_to_chain_in_place`, one per
// table type the additive path handles. They exist to:
//
// 1. Centralize "row encoder per table type" so the dispatch caller doesn't
//    have to know each table's wire format.
// 2. Keep the topology-lock invariants (no chain truncation, `first`
//    immovable) provable from a small, table-shaped surface.
// 3. Give each table a focused unit test surface.

/// t01 genres: id + name string. Identical wire format to t04 labels.
pub(crate) fn append_genres_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, S)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, name)| encode_genre_row(*id, name.as_ref()))
        .collect();
    append_rows_to_chain_in_place(bytes, pdb::table::GENRES, &rows, page_size)
}

/// One play-history session, the way a CDJ writes it: a fresh `t11` page
/// with the session's row (id + name), then fresh `t12` pages with its
/// entries (track id, session id, entry index). Existing pages are never
/// filled. `entries` are (entry index, PDB track id); with none, only the
/// `t11` row is written. With `new_session` false the session's `t11` row is
/// already there and only its entries are added.
pub(crate) fn append_history_session_in_place(
    bytes: &mut Vec<u8>,
    session_id: u32,
    name: &str,
    new_session: bool,
    entries: &[(u32, u32)],
    page_size: usize,
) -> PdbResult<()> {
    if new_session {
        append_rows_to_chain(
            bytes,
            pdb::table::HISTORY_PLAYLISTS,
            &[encode_genre_row(session_id, name)],
            page_size,
            FRESH_PAGES_ONLY,
        )?;
    }
    let rows = entries
        .iter()
        .map(|&(entry_index, track_id)| {
            encode_history_entry_row(&PdbHistoryEntryRow {
                track_id: Some(track_id),
                playlist_id: session_id,
                entry_index,
                source_table: 12,
            })
        })
        .collect::<Vec<_>>();
    append_rows_to_chain(
        bytes,
        pdb::table::HISTORY_ENTRIES,
        &rows,
        page_size,
        FRESH_PAGES_ONLY,
    )?;
    Ok(())
}

/// t04 labels: id + name string.
pub(crate) fn append_labels_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, S)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, name)| encode_label_row(*id, name.as_ref()))
        .collect();
    append_rows_to_chain_in_place(bytes, pdb::table::LABELS, &rows, page_size)
}

/// t05 keys: id + duplicate id + name string.
pub(crate) fn append_keys_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, S)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, name)| encode_key_row(*id, name.as_ref()))
        .collect();
    append_rows_to_chain_in_place(bytes, pdb::table::KEYS, &rows, page_size)
}

/// t02 artists: subtype 0x0060 near variant + id + name.
pub(crate) fn append_artists_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, S)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    use crate::pdb::encoding::encode_artist_row;
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, name)| encode_artist_row(*id, name.as_ref()))
        .collect();
    append_rows_to_chain_in_place(bytes, pdb::table::ARTISTS, &rows, page_size)
}

/// t03 albums: subtype 0x0080 near variant + artist_id + id + name.
pub(crate) fn append_albums_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, S, u32)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    use crate::pdb::encoding::encode_album_row;
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, name, artist_id)| encode_album_row(*id, name.as_ref(), *artist_id))
        .collect();
    append_rows_to_chain_in_place(bytes, pdb::table::ALBUMS, &rows, page_size)
}

/// t13 artwork: id + path string.
pub(crate) fn append_artwork_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, S)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    use crate::pdb::encoding::encode_artwork_row;
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, path)| encode_artwork_row(*id, path.as_ref()))
        .collect();
    append_rows_to_chain_in_place(bytes, pdb::table::ARTWORK, &rows, page_size)
}

/// t00 tracks: variable-length string heap with 21 string slots plus a
/// fixed header (see `docs/PDB.md` "Track row fixed fields").
///
/// This is the riskiest in-place wrapper because rows are large
/// (typically 250-500 bytes; can reach ~3500 bytes when paths/comments
/// are long) and the encoded `header_flags_u32` must be preserved
/// across writes — that's handled inside `encode_track_row`
/// itself, so the wrapper is just a thin row-encoding pass.
pub(crate) fn append_tracks_in_place(
    bytes: &mut Vec<u8>,
    new: &[crate::pdb::encoding::PdbTrackRowData],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    use crate::pdb::encoding::encode_track_row;
    let mut rows = Vec::<Vec<u8>>::with_capacity(new.len());
    for track in new {
        rows.push(encode_track_row(track)?);
    }
    append_rows_to_chain_in_place(bytes, pdb::table::TRACKS, &rows, page_size)
}

/// t07 playlist_tree: parent_id + sort_order + id + is_folder + name.
/// Typically 0 or 1 new rows per additive export (one new playlist).
pub(crate) fn append_playlist_tree_in_place<S: AsRef<str>>(
    bytes: &mut Vec<u8>,
    new: &[(u32, u32, u32, bool, S)],
    page_size: usize,
) -> PdbResult<AppendOutcome> {
    use crate::pdb::encoding::encode_playlist_tree_row;
    let rows: Vec<Vec<u8>> = new
        .iter()
        .map(|(id, parent_id, sort_order, is_folder, name)| {
            encode_playlist_tree_row(*id, *parent_id, *sort_order, *is_folder, name.as_ref())
        })
        .collect();
    let (tombstone_pages_reused, consumed) =
        append_rows_to_t07_tombstone_pages_in_place(bytes, &rows, page_size)?;
    if consumed >= rows.len() {
        let (_ec, _first, last) =
            table_ptr_fields(bytes, pdb::table::PLAYLIST_TREE).ok_or_else(|| {
                PdbError::Invalid("t07 append: table pointer missing after tombstone append".into())
            })?;
        return Ok(AppendOutcome {
            pages_reused: tombstone_pages_reused,
            pages_appended: 0,
            new_last_page: last,
        });
    }

    let mut outcome = append_rows_to_chain_in_place(
        bytes,
        pdb::table::PLAYLIST_TREE,
        &rows[consumed..],
        page_size,
    )?;
    outcome.pages_reused += tombstone_pages_reused;
    Ok(outcome)
}
