//! The PDB (`export.pdb`, DeviceSQL): everything that knows its file format.
//! `docs/PDB.md` describes the format; what goes on a stick is decided in
//! `service` (export, repair), which reads and writes through this module.
//!
//! - `file`: the file header: page size, table pointers, page chains.
//! - `table`: the table types.
//! - `page`: a page's header, footer and rows.
//! - `row`: where each row kind keeps its fields, and the DeviceSQL strings.
//! - `encoding`: rows built from their fields.
//! - `reader`: a whole file parsed into tables.
//! - `writer`: a whole file written, or an existing one edited in place.
//! - `text`: what CDJ hardware can show in a text field.
//! - `bytes`, `error`: bounds-checked byte access, and this module's errors.
//!
//! It uses nothing from the rest of the app, so it can become its own crate.

pub mod bytes;
pub mod convention;
pub mod encoding;
pub mod error;
pub mod file;
pub mod page;
pub mod reader;
pub mod row;
pub mod sentinel;
pub mod t19;
pub mod table;
pub mod text;
pub mod writer;

#[cfg(test)]
mod boundary_tests {
    /// The path prefix searched for, built so this file doesn't match it.
    const CRATE_PATH: &str = concat!("crate", "::");

    /// Every crate path in code (not comments) under `src/pdb` that leaves
    /// this module.
    fn app_paths(dir: &std::path::Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("read src/pdb") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                app_paths(&path, out);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            for (number, line) in text.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let mut rest = line;
                while let Some(at) = rest.find(CRATE_PATH) {
                    rest = &rest[at + CRATE_PATH.len()..];
                    if !rest.starts_with("pdb") {
                        out.push(format!(
                            "{}:{}: {}",
                            path.display(),
                            number + 1,
                            line.trim()
                        ));
                    }
                }
            }
        }
    }

    #[test]
    fn pdb_uses_nothing_from_the_rest_of_the_app() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pdb");
        let mut found = Vec::new();
        app_paths(&dir, &mut found);
        assert!(
            found.is_empty(),
            "`pdb` is kept ready to become its own crate: it may use std, itself and \
             its own dependencies, never the rest of the app. Move what it needs \
             into `pdb`, or leave the decision to the caller:\n{}",
            found.join("\n")
        );
    }
}
