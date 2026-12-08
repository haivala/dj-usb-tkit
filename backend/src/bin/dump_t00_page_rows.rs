use std::env;

use backend::pdb;

fn main() {
    let args = env::args().collect::<Vec<_>>();
    if args.len() != 3 {
        eprintln!("usage: cargo run --bin dump_t00_page_rows -- <pdb_or_usb_root> <page_idx>");
        std::process::exit(2);
    }
    let pdb = backend::service::usb::vendor_compat::pdb_file_at(std::path::Path::new(&args[1]));
    let page_idx: u32 = match args[2].parse() {
        Ok(v) => v,
        Err(_) => {
            eprintln!("page_idx must be a non-negative integer");
            std::process::exit(2);
        }
    };
    let bytes = match std::fs::read(&pdb) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("failed to read {}: {err}", pdb.display());
            std::process::exit(1);
        }
    };
    let Some(page) = pdb::file::file_page_size(&bytes)
        .and_then(|page_size| pdb::file::page(&bytes, page_size, page_idx))
    else {
        eprintln!("page_idx out of range for {}", pdb.display());
        std::process::exit(1);
    };

    let [nrs, _, _] = pdb::page::slot_count_bytes(page).unwrap_or_default();
    let (u5, num_rl) = pdb::page::read_transaction_header(page);
    let group0 = pdb::page::footer_groups(page.len(), pdb::page::GROUP_SLOTS).next();
    println!(
        "page={} nrs={} used_s={} u5={} num_rl={} rowpf0=0x{:04x} tranrf0=0x{:04x}",
        page_idx,
        nrs,
        pdb::page::used_size(page).unwrap_or(0),
        u5,
        num_rl,
        group0.map_or(0, |group| group.rowpf(page)),
        group0.map_or(0, |group| group.tranrf(page)),
    );

    for s in pdb::page::row_slots(page) {
        let row = &page[s.range()];
        println!(
            "row={} present={} len={} track_id={} rowpf=0x{:04x} tranrf=0x{:04x} bit=0x{:04x}",
            s.footer.index,
            s.footer.present,
            row.len(),
            pdb::row::track_id(row).unwrap_or(0),
            s.footer.group.rowpf(page),
            s.footer.group.tranrf(page),
            s.footer.bit
        );
    }
}
