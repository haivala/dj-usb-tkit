/// dump_pdb_page_headers <pdb>
///
/// Structural summary of every page in a PDB — table type, key header fields,
/// sentinel B-tree entries, data page footer shape. Used to diff two PDBs at
/// the shape level without noise from content differences.
///
/// Usage:
///   cargo run --features dev-tools --manifest-path backend/Cargo.toml \
///       --bin dump_pdb_page_headers -- <usb_root_or_pdb>
///
/// Diff two PDBs structurally:
///   diff <(./dump_pdb_page_headers A.pdb) <(./dump_pdb_page_headers B.pdb)
use std::env;
use std::fs;
use std::path::Path;

use backend::pdb;
use backend::pdb::page::{INDEX_PAGE_FLAGS, page_index};

fn main() {
    let args: Vec<_> = env::args().collect();
    if args.len() != 2 {
        eprintln!(
            "usage: cargo run --features dev-tools --manifest-path backend/Cargo.toml \\\n\
             --bin dump_pdb_page_headers -- <usb_root_or_pdb>"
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
        eprintln!("invalid PDB: no page size, or too small");
        std::process::exit(1);
    };
    let total_pages = bytes.len() / page_size;
    let num_tables = pdb::file::table_count(&bytes);
    let next_unused = pdb::file::next_unused_page(&bytes).unwrap_or(0);
    let seqdb = pdb::file::seqdb(&bytes).unwrap_or(0);

    println!("pdb={}", pdb_path.display());
    println!(
        "pages={total_pages} page_size={page_size} num_tables={num_tables} next_unused={next_unused} seqdb={seqdb}"
    );
    println!();

    // Page 0: the file header's table pointers.
    for (i, pointer) in pdb::file::table_pointers(&bytes) {
        let tt = pointer.table_type;
        println!(
            "table[{i:02}] tt={tt:2}({}) first={} last={} empty_candidate={}",
            pdb::table::name(tt),
            pointer.first_page,
            pointer.last_page,
            pointer.empty_candidate
        );
    }
    println!();

    // Written pages (a header page index other than 0), damaged ones included.
    let written =
        || pdb::page::pages(&bytes).filter(|(_, page)| page_index(page).unwrap_or(0) != 0);

    // Count data pages per table type for stale B-tree detection.
    let mut data_pages_per_tt: std::collections::HashMap<u32, usize> =
        std::collections::HashMap::new();
    for (_, page) in written() {
        if pdb::page::page_flags(page) == INDEX_PAGE_FLAGS
            || pdb::page::used_size(page).unwrap_or(0) == 0
        {
            continue;
        }
        let tt = pdb::page::table_type(page).unwrap_or(9999);
        *data_pages_per_tt.entry(tt).or_insert(0) += 1;
    }

    // Pages 1..N
    for (i, page) in pdb::page::pages(&bytes) {
        if page_index(page).unwrap_or(0) == 0 {
            println!("page[{i:3}]  (blank/unused)");
            continue;
        }
        let tt = pdb::page::table_type(page).unwrap_or(0);
        let next = pdb::page::next_page(page).unwrap_or(0);
        let seq = pdb::page::seqpage(page).unwrap_or(0);
        let [nrs, u3, _] = pdb::page::slot_count_bytes(page).unwrap_or_default();
        let flags = pdb::page::page_flags(page);
        let free_s = pdb::page::free_size(page).unwrap_or(0);
        let used_s = pdb::page::used_size(page).unwrap_or(0);
        let (u5, num_rl) = pdb::page::read_transaction_header(page);
        let (u6, u7) = pdb::page::reserved_fields(page);

        if flags == INDEX_PAGE_FLAGS {
            let dup_next = pdb::sentinel::next_page_copy(page).unwrap_or(0);
            let ne = pdb::sentinel::entry_count(page).unwrap_or(0);
            let fe = pdb::sentinel::free_head(page).unwrap_or(0);
            // Determine if B-tree is stale: has entries but doesn't cover all data pages.
            let actual = *data_pages_per_tt.get(&tt).unwrap_or(&0);
            let mut stale = ne > 0 && actual > ne as usize;
            let mut entry_strs: Vec<String> = Vec::new();
            for slot in 0..ne as usize {
                let ev = pdb::sentinel::btree_slot(page, slot).unwrap_or(0xffff_ffff);
                if ev == pdb::sentinel::SENTINEL_EMPTY_ENTRY {
                    stale = true;
                    entry_strs.push(format!("s{slot}=EMPTY"));
                } else {
                    let pi = ev / 8;
                    let valid = pdb::file::page(&bytes, page_size, pi).is_some_and(|target| {
                        pdb::page::table_type(target).unwrap_or(9999) == tt
                            && pdb::page::page_flags(target) != INDEX_PAGE_FLAGS
                    });
                    if !valid {
                        stale = true;
                    }
                    entry_strs.push(format!("s{slot}=0x{ev:04x}(p{pi})"));
                }
            }
            let stale_tag = if stale { " [STALE]" } else { "" };
            let entries_str = if entry_strs.is_empty() {
                String::new()
            } else {
                format!(" entries=[{}]", entry_strs.join(", "))
            };
            println!(
                "page[{i:3}]  sentinel  tt={tt:2}({}) next={next} seq={seq} \
                 dup_next=0x{dup_next:08x} ne={ne} fe=0x{fe:04x} u7={u7}{stale_tag}{entries_str}",
                pdb::table::name(tt)
            );
        } else {
            // Data page
            let page_type = match flags {
                pdb::page::ACTIVE_PAGE_FLAGS => "data(track)",
                pdb::page::SEALED_PAGE_FLAGS => "data",
                0x44 => "data(deleted)",
                0x54 => "data(track,del)",
                _ => "data(?)",
            };
            // Count active rows from rowpf (first group only for brevity)
            let row_slots = if num_rl == pdb::page::PLACEHOLDER_FIELD {
                nrs as usize
            } else {
                (nrs as usize).max(num_rl as usize)
            };
            let mut rowpf_active = 0u32;
            let mut tranrf_bits = 0u32;
            for group in pdb::page::footer_groups(page_size, row_slots) {
                rowpf_active += (group.rowpf(page) & group.mask()).count_ones();
                tranrf_bits += (group.tranrf(page) & group.mask()).count_ones();
            }
            println!(
                "page[{i:3}]  {page_type}  tt={tt:2}({}) next={next} seq={seq} \
                 nrs={nrs} u3=0x{u3:02x} flags=0x{flags:02x} free={free_s} used={used_s} \
                 u5={u5} num_rl={num_rl} u6={u6} u7={u7} \
                 rowpf_active={rowpf_active} tranrf_bits={tranrf_bits}",
                pdb::table::name(tt)
            );
        }
    }
}
