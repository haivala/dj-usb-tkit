//! PDB writer.
//!
//! Two ways of producing a USB `export.pdb`:
//!
//! - [`write_pdb`] builds a complete file from an in-memory [`PdbData`] with no
//!   template dependency, following the Deep Symmetry specification.
//! - The additive path ([`try_write_pdb_additive_in_place`] and friends)
//!   edits an existing file in place — appending rows, patching or
//!   tombstoning existing ones — so pages rekordbox or a player already wrote
//!   (menu templates, history, transaction state) are kept as they are.
//!
//! Page footer byte layout lives in [`crate::pdb::page`]; this module decides
//! which per-table conventions to stamp into it.
//!
//! - `model`: `PdbData`, its row types and the standard tables.
//! - `fresh`: row encoding, page building and whole-file assembly.
//! - `inplace`: in-place row deletion and repair passes.
//! - `additive`: the additive in-place writer.
//! - `rows`: page/row primitives shared by the in-place paths.

#[cfg(test)]
use std::path::Path;

use crate::error::{BackendError, BackendResult};
use crate::pdb;
use crate::pdb::convention::*;
use crate::pdb::encoding::{
    PdbTrackRowData, apply_page_local_index_shift, encode_album_row, encode_artist_row,
    encode_artwork_row, encode_color_row, encode_genre_row, encode_history_entry_row,
    encode_key_row, encode_label_row, encode_playlist_entry_row, encode_playlist_tree_row,
    encode_track_row, track_row_fields, track_string_slots,
};
use crate::pdb::file::{
    collect_chain as collect_chain_pages, page_offset, set_table_ptr_fields, table_ptr_fields,
};
use crate::pdb::page::{HEAP_START, align4, footer_size};
use crate::pdb::sentinel::*;
use crate::pdb::t19::*;
use crate::service::export_helpers::sanitize_metadata;
use crate::utils::{read_u16_le_at, read_u32_le_at, write_u32_le_at};

mod additive;
mod fresh;
mod inplace;
mod model;
mod rows;

#[cfg(test)]
mod additive_tests;
#[cfg(test)]
pub(crate) mod writer_tests;

pub(crate) use additive::*;
pub use fresh::*;
pub(crate) use inplace::*;
pub use model::*;
pub(crate) use rows::*;

// ── Constants ────────────────────────────────────────────────────────────────
