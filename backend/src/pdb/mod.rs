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
//! It uses nothing from the rest of the app, so it can become its own crate
//! (`module_boundaries` checks).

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
