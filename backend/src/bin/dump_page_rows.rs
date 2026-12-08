use backend::pdb;

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        eprintln!("usage: cargo run --bin dump_page_rows -- <pdb_or_usb_root> <page_idx>");
        std::process::exit(2);
    }
    let path = &args[0];
    let page_idx: u32 = args[1].parse().unwrap_or(0);
    let pdb_path = backend::service::usb::vendor_compat::pdb_file_at(std::path::Path::new(path));
    let pdb = match std::fs::read(&pdb_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("failed to read {}: {e}", pdb_path.display());
            std::process::exit(1);
        }
    };

    let Some(page) = pdb::file::file_page_size(&pdb)
        .and_then(|page_size| pdb::file::page(&pdb, page_size, page_idx))
    else {
        eprintln!("page out of range");
        std::process::exit(1);
    };

    let [nrs, u3, _] = pdb::page::slot_count_bytes(page).unwrap_or_default();
    let (u5, num_rl) = pdb::page::read_transaction_header(page);
    let group0 = pdb::page::footer_groups(page.len(), pdb::page::GROUP_SLOTS).next();
    println!(
        "page={} tt={} next={} seq={} nrs={} u3={} u5={} num_rl={} rowpf0=0x{:04x} tranrf0=0x{:04x}",
        page_idx,
        pdb::page::table_type(page).unwrap_or(0),
        pdb::page::next_page(page).unwrap_or(0),
        pdb::page::seqpage(page).unwrap_or(0),
        nrs,
        u3,
        u5,
        num_rl,
        group0.map_or(0, |group| group.rowpf(page)),
        group0.map_or(0, |group| group.tranrf(page)),
    );

    for slot in pdb::page::row_slots(page) {
        let (start, end) = (slot.start, slot.end);
        let row = &page[slot.range()];
        let fields = pdb::row::playlist_tree_fields(row);
        let name = pdb::row::playlist_tree_name(row).unwrap_or_default();
        let s = slot.footer;
        println!(
            "row={} present={} len={} off=[{}..{}] bit=0x{:04x} rowpf=0x{:04x} tranrf=0x{:04x} id={} sort={} parent={} folder={} name={}",
            s.index,
            s.present,
            row.len(),
            start,
            end,
            s.bit,
            s.group.rowpf(page),
            s.group.tranrf(page),
            fields.map_or(0, |f| f.id),
            fields.map_or(0, |f| f.sort_order),
            fields.map_or(0, |f| f.parent_id),
            fields.map_or(0, |f| u32::from(f.is_folder)),
            name
        );
    }
}
