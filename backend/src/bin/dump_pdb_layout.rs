use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;

use backend::pdb;

#[derive(Debug, Default)]
struct TableLayoutStats {
    pages: usize,
    pages_with_rows: usize,
    empty_pages: usize,
    sentinel_8191_pages: usize,
    nrs_wrapping_pages: usize,
    max_rows_on_page: usize,
}

fn main() {
    let args = env::args().collect::<Vec<_>>();
    if args.len() != 2 {
        eprintln!("usage: cargo run --bin dump_pdb_layout -- <usb_root_or_pdb_path>");
        std::process::exit(2);
    }

    let input = Path::new(&args[1]);
    let pdb_path = backend::service::usb::vendor_compat::pdb_file_at(input);
    let bytes = match fs::read(&pdb_path) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("failed to read {}: {err}", pdb_path.display());
            std::process::exit(1);
        }
    };

    let Some(len_page) = pdb::file::file_page_size(&bytes) else {
        eprintln!("invalid PDB: no page size, or no page after the header");
        std::process::exit(1);
    };

    let mut by_type = BTreeMap::<u32, TableLayoutStats>::new();
    let mut total_pages = 0usize;
    let mut total_sentinel = 0usize;
    let mut total_nrs_wrap = 0usize;

    for (_, page) in pdb::page::pages(&bytes) {
        total_pages += 1;
        let table_type = pdb::page::table_type(page).unwrap_or(0);
        let [nrs, _, _] = pdb::page::slot_count_bytes(page).unwrap_or_default();
        let (_, num_rl) = pdb::page::read_transaction_header(page);
        let rows = pdb::page::read_slot_counts(page).map_or(0, |(slots, _)| slots);

        let stats = by_type.entry(table_type).or_default();
        stats.pages += 1;
        if rows == 0 {
            stats.empty_pages += 1;
        } else {
            stats.pages_with_rows += 1;
        }
        stats.max_rows_on_page = stats.max_rows_on_page.max(rows);

        if num_rl == pdb::page::PLACEHOLDER_FIELD {
            stats.sentinel_8191_pages += 1;
            total_sentinel += 1;
        }
        if rows > nrs as usize {
            stats.nrs_wrapping_pages += 1;
            total_nrs_wrap += 1;
        }
    }

    println!("pdb_path={}", pdb_path.display());
    println!("len_page={}", len_page);
    println!("total_pages={}", total_pages);
    println!("pages_with_num_rl_8191={}", total_sentinel);
    println!("nrs_wrapping_pages={}", total_nrs_wrap);
    println!("tables={}", by_type.len());
    println!("header_num_tables={}", pdb::file::table_count(&bytes));
    for (i, pointer) in pdb::file::table_pointers(&bytes) {
        // Verify empty_candidate == last_page.next_page (invariant from debug log)
        let last_next = pdb::file::page(&bytes, len_page, pointer.last_page)
            .and_then(pdb::page::next_page)
            .unwrap_or(u32::MAX);
        let ec_ok = pointer.empty_candidate == last_next;
        println!(
            "table_ptr[{}] type={} ({}) first={} last={} empty_candidate={}{ec_note}",
            i,
            pointer.table_type,
            pdb::table::name(pointer.table_type),
            pointer.first_page,
            pointer.last_page,
            pointer.empty_candidate,
            ec_note = if ec_ok { "" } else { " MISMATCH(last.next)" },
        );
    }

    for (table_type, stats) in by_type {
        println!(
            "table_type={} ({}) pages={} rows_pages={} empty_pages={} sentinel_8191={} nrs_wrap={} max_rows={}",
            table_type,
            pdb::table::name(table_type),
            stats.pages,
            stats.pages_with_rows,
            stats.empty_pages,
            stats.sentinel_8191_pages,
            stats.nrs_wrapping_pages,
            stats.max_rows_on_page
        );
    }

    for (page_idx, page) in pdb::page::pages(&bytes) {
        let table_type = pdb::page::table_type(page).unwrap_or(0);
        let [nrs, u3, pf] = pdb::page::slot_count_bytes(page).unwrap_or_default();
        let (u5, num_rl) = pdb::page::read_transaction_header(page);
        println!(
            "page[{}] idx={} tt={} ({}) next={} seq={} nrs={} u3={} pf={} u4={} free_s={} used_s={} u5={} num_rl={}",
            page_idx,
            pdb::page::page_index(page).unwrap_or(0),
            table_type,
            pdb::table::name(table_type),
            pdb::page::next_page(page).unwrap_or(0),
            pdb::page::seqpage(page).unwrap_or(0),
            nrs,
            u3,
            pf,
            pdb::page::page_flags(page),
            pdb::page::free_size(page).unwrap_or(0),
            pdb::page::used_size(page).unwrap_or(0),
            u5,
            num_rl
        );
    }
}
