use backend::pdb;
use backend::pdb::file::{collect_chain, table_ptr_fields};

fn parse_t08_rows_with_pages(bytes: &[u8]) -> Vec<(u32, u32, u32, u32)> {
    let Some(page_size) = pdb::file::file_page_size(bytes) else {
        return Vec::new();
    };
    let Some((_ec, first, last)) = table_ptr_fields(bytes, pdb::table::PLAYLIST_ENTRIES) else {
        return Vec::new();
    };
    let chain = collect_chain(bytes, page_size, first, last).unwrap_or_default();
    let mut out = Vec::<(u32, u32, u32, u32)>::new();
    for page_idx in chain.into_iter().skip(1) {
        let Some(page) = pdb::file::page(bytes, page_size, page_idx) else {
            continue;
        };
        for row in pdb::page::present_rows(page) {
            let Some(entry) = pdb::row::playlist_entry(&row) else {
                continue;
            };
            out.push((
                page_idx,
                entry.playlist_id,
                entry.entry_index,
                entry.track_id,
            ));
        }
    }
    out.sort_by_key(|(page, playlist, entry, _track)| (*playlist, *entry, *page));
    out
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path_arg) = args.next() else {
        eprintln!("usage: dump_t08_rows <pdb_or_usb_root>");
        std::process::exit(2);
    };
    let path = backend::service::usb::vendor_compat::pdb_file_at(std::path::Path::new(&path_arg));
    let bytes = match std::fs::read(&path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("read failed: {e}");
            std::process::exit(1);
        }
    };
    println!("pdb={}", path.display());
    for (page, playlist_id, entry_index, track_id) in parse_t08_rows_with_pages(&bytes) {
        println!(
            "row|page={}|playlist_id={}|entry_index={}|track_id={}",
            page, playlist_id, entry_index, track_id
        );
    }
}
