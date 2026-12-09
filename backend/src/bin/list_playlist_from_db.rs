use backend::cli_support::fail;
use std::env;
use std::path::{Path, PathBuf};

use backend::commands::BackendCommands;
use backend::pdb::reader::parse_pdb;

fn usage() -> ! {
    eprintln!(
        "usage: cargo run --bin list_playlist_from_db -- <app|edb|pdb> <data_dir|backend.db|usb_root|exportLibrary.db|export.pdb>"
    );
    std::process::exit(2);
}

fn resolve_app_data_dir(input: &Path) -> PathBuf {
    if input
        .file_name()
        .and_then(|v| v.to_str())
        .map(|v| v.eq_ignore_ascii_case("backend.db"))
        .unwrap_or(false)
    {
        return input
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| fail("backend.db path must have a parent directory"));
    }
    input.to_path_buf()
}

fn resolve_edb_path(input: &Path) -> PathBuf {
    if input
        .file_name()
        .and_then(|v| v.to_str())
        .map(|v| v.eq_ignore_ascii_case("exportlibrary.db"))
        .unwrap_or(false)
    {
        return input.to_path_buf();
    }
    input
        .join("PIONEER")
        .join("rekordbox")
        .join("exportLibrary.db")
}

fn list_app_playlists(input: &Path) {
    let data_dir = resolve_app_data_dir(input);
    let backend = BackendCommands::new(&data_dir)
        .unwrap_or_else(|err| fail(format!("failed to initialize backend: {}", err.message)));
    let list = backend.list_playlists();
    if !list.ok {
        fail(format!(
            "list_playlists failed: {}",
            list.error
                .as_ref()
                .map(|e| e.message.as_str())
                .unwrap_or("unknown error")
        ));
    }
    let data = list
        .data
        .unwrap_or_else(|| fail("missing list_playlists data"));
    for p in data.playlists {
        println!("playlist|db=app|id={}|name={}", p.id, p.name);
    }
}

fn list_edb_playlists(input: &Path) {
    let edb_path = resolve_edb_path(input);
    if !edb_path.is_file() {
        fail(format!("eDB not found: {}", edb_path.display()));
    }
    let conn = backend::edb::open_rekordbox_db_for_tools(&edb_path)
        .unwrap_or_else(|err| fail(format!("open eDB failed: {err}")));

    let rows = backend::edb::read_edb_playlist_tree(&conn)
        .unwrap_or_else(|err| fail(format!("read eDB playlists failed: {err}")));
    for row in rows {
        println!(
            "playlist|db=edb|id={}|name={}|parent_id={}|sort_order={}|is_folder={}",
            row.id, row.name, row.parent_id, row.sort_order, row.is_folder
        );
    }
}

fn list_pdb_playlists(input: &Path) {
    let pdb_path = backend::service::usb::vendor_compat::pdb_file_at(input);
    if !pdb_path.is_file() {
        fail(format!("PDB not found: {}", pdb_path.display()));
    }
    let parsed = parse_pdb(&pdb_path)
        .unwrap_or_else(|err| fail(format!("failed to parse {}: {}", pdb_path.display(), err)));
    for row in parsed.playlist_tree {
        println!(
            "playlist|db=pdb|id={}|name={}|parent_id={}|sort_order={}|is_folder={}",
            row.id, row.name, row.parent_id, row.sort_order, row.is_folder
        );
    }
}

fn main() {
    let args = env::args().collect::<Vec<_>>();
    if args.len() != 3 {
        usage();
    }

    let db_type = args[1].trim().to_ascii_lowercase();
    let input = PathBuf::from(&args[2]);

    match db_type.as_str() {
        "app" => list_app_playlists(&input),
        "edb" => list_edb_playlists(&input),
        "pdb" => list_pdb_playlists(&input),
        _ => usage(),
    }
}
