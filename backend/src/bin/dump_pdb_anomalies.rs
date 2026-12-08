/// Scan a PDB for known structural anomalies that cause player rejection.
///
/// Checks:
///   - seqdb > max(seqpage) across all data pages
///   - empty_candidate == last_page.next for every table pointer
///   - data pages with u5=0x1FFF (sentinel on non-empty page)
///   - data pages with wrong page_flags (0x24 vs 0x34 per table type)
///   - tt=16/17/18 pages with wrong (1, nrs-1) u5/num_rl shape instead of (nrs, 0)
///   - sentinel pages with stale B-tree index entries (num_entries > 0)
///   - per-page footer rowpf/tranrf for tt=0 (tracks) pages
///
/// Usage:
///   cargo run --features dev-tools --manifest-path backend/Cargo.toml \
///       --bin dump_pdb_anomalies -- <usb_root_or_pdb>
use std::env;
use std::fs;
use std::path::Path;

use backend::pdb;
use backend::pdb::page::{
    ACTIVE_PAGE_FLAGS, INDEX_PAGE_FLAGS, PLACEHOLDER_FIELD, SEALED_PAGE_FLAGS, page_flags,
    page_index, read_transaction_header, table_type, used_size,
};

fn main() {
    let args: Vec<_> = env::args().collect();
    if args.len() != 2 {
        eprintln!(
            "usage: cargo run --features dev-tools --manifest-path backend/Cargo.toml \\\n\
             --bin dump_pdb_anomalies -- <usb_root_or_pdb>"
        );
        std::process::exit(2);
    }
    let input = Path::new(&args[1]);
    let pdb_path = backend::service::usb::vendor_compat::pdb_file_at(input);
    let bytes = match fs::read(&pdb_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("cannot read {}: {e}", pdb_path.display());
            std::process::exit(1);
        }
    };

    let Some(page_size) = pdb::file::file_page_size(&bytes) else {
        eprintln!("invalid PDB: no page size, or file too small");
        std::process::exit(1);
    };
    let total_pages = bytes.len() / page_size;
    let num_tables = pdb::file::table_count(&bytes);
    let seqdb = pdb::file::seqdb(&bytes).unwrap_or(0);
    let next_unused = pdb::file::next_unused_page(&bytes).unwrap_or(0);

    println!("pdb: {}", pdb_path.display());
    println!("pages={total_pages}  page_size={page_size}  num_tables={num_tables}");
    println!("seqdb={seqdb}  next_unused={next_unused}");
    println!();

    // Written pages (a header page index other than 0), damaged ones included.
    let written =
        || pdb::page::pages(&bytes).filter(|(_, page)| page_index(page).unwrap_or(0) != 0);
    // Written pages that hold rows and aren't index pages.
    let data_with_rows = || {
        written().filter(|(_, page)| {
            used_size(page).unwrap_or(0) != 0 && page_flags(page) != INDEX_PAGE_FLAGS
        })
    };
    let seq_of = |page: &[u8]| pdb::page::seqpage(page).unwrap_or(0);
    let slot_byte = |page: &[u8]| pdb::page::slot_count_bytes(page).map_or(0, |b| b[0]);

    // ── seqdb constraint ──────────────────────────────────────────────────
    let max_seqpage = written().map(|(_, page)| seq_of(page)).max().unwrap_or(0);
    let seqdb_ok = seqdb > max_seqpage;
    println!(
        "seqdb constraint: seqdb={seqdb} max(seqpage)={max_seqpage}  {}",
        if seqdb_ok {
            "OK"
        } else {
            "FAIL — seqdb must be > max(seqpage)"
        }
    );
    println!();

    // ── empty_candidate == last_page.next ─────────────────────────────────
    println!("Table pointer empty_candidate vs last_page.next:");
    let mut ec_ok_all = true;
    for (_, pointer) in pdb::file::table_pointers(&bytes) {
        let tt = pointer.table_type;
        let ec = pointer.empty_candidate;
        let last_page = pointer.last_page;
        let last_next = pdb::file::page(&bytes, page_size, last_page)
            .and_then(pdb::page::next_page)
            .unwrap_or(u32::MAX);
        let ok = ec == last_next;
        if !ok {
            ec_ok_all = false;
        }
        println!(
            "  t{tt:02}  empty_candidate={ec}  last({last_page}).next={last_next}  {}",
            if ok { "OK" } else { "MISMATCH" }
        );
    }
    if ec_ok_all {
        println!("  all OK");
    }
    println!();

    // ── per-page anomaly scan ─────────────────────────────────────────────
    println!("Per-page anomalies (non-empty data pages only):");
    let mut found_any = false;

    for (i, page) in data_with_rows() {
        let tt = table_type(page).unwrap_or(0);
        let flags = page_flags(page);
        let nrs = slot_byte(page);
        let (u5, num_rl) = read_transaction_header(page);

        // Valid page_flags for data pages: 0x24 (normal/sealed) or 0x34
        // (transaction-class). Large reference exports can contain multiple 0x34
        // pages in the same table.
        let flag_bad = flags != SEALED_PAGE_FLAGS && flags != ACTIVE_PAGE_FLAGS;
        let u5_bad = u5 == PLACEHOLDER_FIELD && flags != ACTIVE_PAGE_FLAGS;
        let rl_bad = num_rl != PLACEHOLDER_FIELD
            && nrs > 0
            && num_rl as usize >= nrs as usize
            // tt=8 playlist-entry pages can exceed 255 rows. In that case
            // nrs wraps but num_rl keeps the real row index.
            && tt != pdb::table::PLAYLIST_ENTRIES;
        // tt=16/17/18: correct shape is (nrs, 0); detect old-bug pattern (1, nrs-1).
        let history_shape_bad = matches!(
            tt,
            pdb::table::COLUMNS | pdb::table::CATEGORY_MENU | pdb::table::SORT_MENU
        ) && nrs > 1
            && u5 == 1
            && num_rl == (nrs as u16).saturating_sub(1);

        if flag_bad || u5_bad || rl_bad || history_shape_bad {
            found_any = true;
            println!("  page[{i}] tt={tt} flags={flags:#04x} u5={u5} num_rl={num_rl} nrs={nrs}");
            if flag_bad {
                println!("    ANOMALY: page_flags={flags:#04x} not a valid data page flag");
            }
            if u5_bad {
                println!("    ANOMALY: u5=0x1FFF (sentinel) on non-empty data page");
            }
            if rl_bad {
                println!("    ANOMALY: num_rl={num_rl} >= nrs={nrs} (out of range)");
            }
            if history_shape_bad {
                println!(
                    "    ANOMALY: tt={tt} u5=1 num_rl={num_rl} — wrong (1,nrs-1) shape; expected (nrs={nrs},0)"
                );
            }
        }
    }
    // rekordbox's active (0x34) tt=0 pages sit wherever its last write left
    // them (docs/PDB.md): no page-flag position rule is checked here.
    if !found_any {
        println!("  none");
    }
    println!();

    // ── sentinel page stale B-tree check ─────────────────────────────────
    // B-tree entries must match the ACTIVE (flags=0x34) pages for that table.
    // Sealed (0x24) pages are navigated via next_page chain and are not indexed.
    println!("Sentinel B-tree index check:");
    // Count active (0x34) pages and all data pages per table type.
    let mut data_pages_per_tt: std::collections::HashMap<u32, usize> =
        std::collections::HashMap::new();
    let mut active_per_tt: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for (_, page) in data_with_rows() {
        let tt = table_type(page).unwrap_or(9999);
        *data_pages_per_tt.entry(tt).or_insert(0) += 1;
        if page_flags(page) == ACTIVE_PAGE_FLAGS {
            *active_per_tt.entry(tt).or_insert(0) += 1;
        }
    }
    let mut sentinel_btree_ok = true;
    for (i, page) in written().filter(|(_, page)| page_flags(page) == INDEX_PAGE_FLAGS) {
        let ne = pdb::sentinel::entry_count(page).unwrap_or(0);
        let u7 = pdb::sentinel::write_pointer(page).unwrap_or(0);
        let tt = table_type(page).unwrap_or(0);
        // B-tree indexes transaction-class (0x34) pages only. Large reference exports
        // may contain empty or duplicate slots, so do not require an exact
        // `ne == active_pages` count here.
        let actual_dp = *data_pages_per_tt.get(&tt).unwrap_or(&0);
        let active_dp = *active_per_tt.get(&tt).unwrap_or(&0);
        if ne == 0 && u7 == 0 && actual_dp == 0 {
            continue;
        }
        let fe = pdb::sentinel::free_head(page).unwrap_or(0);

        let mut stale = ne == 0 && active_dp > 0; // any transaction page but no index
        let mut entries: Vec<String> = Vec::new();
        for slot in 0..ne as usize {
            let Some(v) = pdb::sentinel::btree_slot(page, slot) else {
                continue;
            };
            if v == pdb::sentinel::SENTINEL_EMPTY_ENTRY {
                entries.push(format!("slot{slot}=EMPTY"));
            } else {
                let pi = v / 8;
                let valid = pdb::file::page(&bytes, page_size, pi).is_some_and(|target| {
                    table_type(target).unwrap_or(9999) == tt
                        && page_flags(target) != INDEX_PAGE_FLAGS
                });
                if !valid {
                    stale = true;
                }
                entries.push(format!(
                    "slot{slot}=0x{v:04x}(p{pi}{})",
                    if valid { "" } else { "?INVALID" }
                ));
            }
        }
        if stale {
            sentinel_btree_ok = false;
            println!(
                "  page[{i}] tt={tt} ne={ne} u7={u7} active_pages={active_dp} all_pages={actual_dp} fe=0x{fe:04x} \
                 entries=[{}]  ANOMALY: stale B-tree/write-pointer (DJ software rejects as corrupted)",
                entries.join(", ")
            );
        }
    }
    if sentinel_btree_ok {
        println!("  all OK");
    }
    println!();

    // ── sentinel page 0x2c field check ───────────────────────────────────
    println!("Sentinel 0x2c (redundant next_page) check:");
    let mut sentinel_ok_all = true;
    for (i, page) in written().filter(|(_, page)| {
        used_size(page).unwrap_or(0) == 0 && page_flags(page) == INDEX_PAGE_FLAGS
    }) {
        let idx = page_index(page).unwrap_or(0);
        let tt = table_type(page).unwrap_or(0);
        let next_page = pdb::page::next_page(page).unwrap_or(0);
        let dup_np = pdb::sentinel::next_page_copy(page).unwrap_or(0);
        let is_magic = dup_np == pdb::sentinel::SENTINEL_MAGIC_03FFFFFF;
        // heuristic: if next points to the immediately-following page and
        // that page has nrs>0, the table has data.
        let has_data = next_page != idx.saturating_add(1)
            || pdb::file::page(&bytes, page_size, next_page)
                .is_some_and(|next| slot_byte(next) > 0);
        if has_data && is_magic {
            sentinel_ok_all = false;
            println!(
                "  page[{i}] tt={tt} next_page={next_page} 0x2c={dup_np:#010x} \
                 ANOMALY: has-data sentinel still carries magic (should be {next_page})"
            );
        }
    }
    if sentinel_ok_all {
        println!("  all OK");
    }
    println!();

    // ── per-page footer rowpf/tranrf (all data pages) ────────────────────
    println!("Data page footer rowpf/tranrf (all tables):");
    for (i, page) in written().filter(|(_, page)| used_size(page).unwrap_or(0) != 0) {
        let tt = table_type(page).unwrap_or(0);
        let nrs = slot_byte(page) as usize;
        let row_slots = pdb::page::read_slot_counts(page).map_or(0, |(slots, _)| slots);
        if row_slots == 0 {
            continue;
        }

        if !pdb::page::footer_fits(page_size, row_slots) {
            println!("  page[{i}] nrs={nrs} row_slots={row_slots}  footer parse failed");
            continue;
        }
        let groups: Vec<_> = pdb::page::footer_groups(page_size, row_slots).collect();
        let rowpf_groups: Vec<u16> = groups.iter().map(|group| group.rowpf(page)).collect();
        let tranrf_groups: Vec<u16> = groups.iter().map(|group| group.tranrf(page)).collect();

        let rowpf_str: Vec<String> = rowpf_groups.iter().map(|v| format!("{v:#06x}")).collect();
        let tranrf_str: Vec<String> = tranrf_groups.iter().map(|v| format!("{v:#06x}")).collect();

        // Zero tranrf on normal data pages with active rows is a rejection
        // trigger. Working large exports can carry tranrf=0 on transaction
        // pages with sentinel-style u5/num_rl=8191, so do not flag those.
        let has_active = rowpf_groups.iter().any(|&v| v != 0);
        let tranrf_all_zero = tranrf_groups.iter().all(|&v| v == 0);
        let (u5, _) = read_transaction_header(page);
        let tranrf_zero_anomaly = has_active
            && tranrf_all_zero
            && !(page_flags(page) == ACTIVE_PAGE_FLAGS && u5 == PLACEHOLDER_FIELD);

        let note = if tranrf_zero_anomaly {
            " ANOMALY: tranrf=0 with active rows — player rejects"
        } else {
            ""
        };
        println!(
            "  page[{i}] tt={tt} nrs={nrs} row_slots={row_slots}  \
             rowpf=[{}]  tranrf=[{}]{note}",
            rowpf_str.join(","),
            tranrf_str.join(","),
        );
    }

    // ── ec / data-page conflict check ────────────────────────────────────────
    // Detects cases where one table's empty_candidate pointer targets the same
    // physical page as another table's data. This happens when the additive
    // writer appends an overflow page at bytes.len()/page_size without checking
    // that next_unused has already reserved that slot for another table's ec.
    // DJ software rejects the resulting PDB as "database corrupted".
    println!();
    println!("ec / data-page conflict check:");
    // Build map: page_index -> table_type for all non-sentinel data pages.
    let data_page_owner: std::collections::HashMap<u32, u32> = data_with_rows()
        .map(|(_, page)| (page_index(page).unwrap_or(0), table_type(page).unwrap_or(0)))
        .collect();
    let mut conflicts_found = false;
    for (_, pointer) in pdb::file::table_pointers(&bytes) {
        let (tt, ec) = (pointer.table_type, pointer.empty_candidate);
        if pointer.first_page == pointer.last_page {
            continue; // empty table — ec points to blank baseline slot
        }
        if let Some(&owner_tt) = data_page_owner.get(&ec)
            && owner_tt != tt
        {
            println!(
                "  CONFLICT: tt={tt} ec={ec} points to data page owned by tt={owner_tt}  \
                     ANOMALY: DJ software rejects as corrupted"
            );
            conflicts_found = true;
        }
    }
    if !conflicts_found {
        println!("  none");
    }
}
