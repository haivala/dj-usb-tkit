//! tt=19 (history runtime): the device property rows rekordbox keeps as a
//! ring, their footer profile, and syncing and reading them in place.

use crate::error::{BackendError, BackendResult};
use crate::pdb;
use crate::pdb::convention::{
    PAGE_SIZE, apply_page_footer_convention, max_seqpage_in_file, page_flags_for_table,
};
use crate::pdb::encoding::encode_pdb_string;
use crate::pdb::file::{collect_chain as collect_chain_pages, page_offset, table_ptr_fields};
use crate::pdb::page::{HEAP_START, align4, footer_size};
use crate::pdb::sentinel::rebuild_sentinel_btrees_for_tables;
use crate::pdb::writer::rewrite_variable_page_rows_in_place;
use crate::utils::{read_u16_le_at, read_u32_le_at, write_u16_le_at, write_u32_le_at};

/// Write a tt=19 page's row-slot counts as rekordbox does: `rows` slots,
/// one of them live (`nrs = rows`, `u3 = 0x20`), whatever the footer says.
pub(crate) fn write_t19_slot_counts(page: &mut [u8], rows: usize) {
    pdb::page::write_slot_counts(page, rows, 1);
}

/// Fixed width of a tt=19 (history_runtime) row.
pub(crate) const T19_ROW_LEN: usize = 40;

/// The version string every tt=19 row the app writes carries. It is the
/// app's constant, not copied from the eDB: rekordbox 7 writes `10000` to the
/// eDB's `dbVersion` ([`EDB_DB_VERSION`]) while its t19 rows keep `"1000"`,
/// and `"1000"` is what players were validated against.
pub(crate) const T19_DB_VERSION: &str = "1000";

/// The `dbVersion` `initialize_usb` gives the eDB's `property` row, as
/// rekordbox 7 initializes a USB (rekordbox 6 wrote `1000`). Players don't
/// read it: a CDJ-2000NXS2 never opens the eDB (`docs/eDB.md`).
pub(crate) const EDB_DB_VERSION: &str = "10000";

/// The background color `initialize_usb` gives both databases: purple
/// (rekordbox's own init writes 0, the default).
pub(crate) const INIT_BACKGROUND_COLOR: u8 = 8;

/// The single tt=19 row of an empty-device template, with the date of the
/// rekordbox-initialized USB it was copied from. `initialize_usb` seeds the
/// same row with its own date ([`t19_template_row`]).
pub(crate) const T19_TEMPLATE_ROW: [u8; T19_ROW_LEN] = [
    0x80, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x17, 0x32, 0x30, 0x32,
    0x36, 0x2d, 0x30, 0x33, 0x2d, 0x30, 0x36, 0x19, 0x1e, 0x0b, 0x31, 0x30, 0x30, 0x30, 0x03, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Row slots of an unnamed tt=19 ring: 96 rows of 40 bytes plus their 6
/// footer groups fill a 4096-byte page exactly (rekordbox's full ring has
/// `free_size=0`). A named ring has longer rows and fewer slots (see
/// [`t19_ring_rows`]).
#[cfg(test)]
pub(crate) const T19_RING_SLOTS: usize = 96;

/// Offset of the date string in a tt=19 row, after the slot/id words and
/// a flags word whose byte 9 is the background color.
pub(crate) const T19_DATE_OFFSET: usize = 12;

/// What a tt=19 row carries: a date, a version string, the device name and
/// byte 9 (the background color). The name and color follow the eDB's
/// `deviceName` and `backGroundColorType`; the version is always
/// [`T19_DB_VERSION`]. The date is the eDB's `createdDate` on a fresh ring
/// (rekordbox stamps both on init), and an existing ring keeps its own:
/// rekordbox doesn't rewrite it. Players compare the two databases and give
/// communication errors when the name, color or song count disagree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct T19Property {
    pub created_date: String,
    pub db_version: String,
    /// `None` for an unnamed USB (`deviceName` empty).
    pub device_name: Option<String>,
    /// Player background color; `0` is the default (blue highlight), `1`
    /// pink and `5` green on a CDJ-2000NXS and CDJ-2000NXS2.
    pub background_color: u8,
}

impl T19Property {
    /// The property a tt=19 row carries (`None` if it isn't one).
    pub(crate) fn from_row(row: &[u8]) -> Option<Self> {
        // Bytes a PDB string takes: short ones carry it in their kind byte,
        // long ones in the u16 after it.
        let string_len = |at: usize| match *row.get(at)? {
            kind if kind & 1 == 1 => Some(usize::from(kind >> 1)),
            _ => read_u16_le_at(row, at + 1).map(usize::from),
        };
        let created_date = pdb::row::get_string_from_pdb(row, T19_DATE_OFFSET)?;
        // The two bytes after the date are the row offsets of the version
        // and name strings (see `t19_slot_row`).
        let offsets = T19_DATE_OFFSET + string_len(T19_DATE_OFFSET)?;
        let version_at = usize::from(*row.get(offsets)?);
        let name_at = usize::from(*row.get(offsets + 1)?);
        let version_end = version_at + string_len(version_at)?;
        if version_at != offsets + 2 || (name_at != version_end && name_at != align4(version_end)) {
            return None;
        }
        let db_version = pdb::row::get_string_from_pdb(row, version_at)?;
        // `get_string_from_pdb` has no value for the empty string (`03`).
        let device_name = match *row.get(name_at)? {
            0x03 => String::new(),
            _ => pdb::row::get_string_from_pdb(row, name_at)?,
        };
        Some(Self {
            created_date,
            db_version,
            device_name: (!device_name.is_empty()).then_some(device_name),
            background_color: *row.get(9)?,
        })
    }

    /// The property in a tt=19 template row, unnamed and with color 0.
    pub(crate) fn from_template_row(row0: &[u8]) -> Option<Self> {
        Self::from_row(row0).map(|prop| Self {
            device_name: None,
            background_color: 0,
            ..prop
        })
    }
}

/// One tt=19 row for `slot`/`id`: bytes `0..4` = `0x0280 + slot *
/// 0x0020_0000`, `4..8` = the id, byte 9 the background color, then the
/// date as a PDB string, two bytes holding the row offsets of the version
/// and name strings (`19 1e`), the version and the name. A name that is a
/// long string (UTF-16, so any non-ASCII name) starts on a 4-byte boundary
/// after zero padding (`19 20`), like other long string headers players
/// read. Then at least 4 zero bytes up to a 4-byte boundary, and at least
/// 40 bytes in all. Slot 0 is the template row: no name, color 0 (both as
/// rekordbox writes it). That gives rekordbox's 40-byte rows unnamed, 56
/// for a 7-character non-ASCII name, 140 for 50 `ä` and 200 for 80, and
/// the 48 for
/// `"APECAR_red"` and 52 for `"Chiphead 256GB"` seen on other USBs.
/// rekordbox switches to another row shape (`0x0284`, u16 offsets) only
/// for far longer names than the app allows.
fn t19_slot_row(prop: &T19Property, slot: usize, id: u32) -> Vec<u8> {
    let mut row = vec![0u8; T19_DATE_OFFSET];
    let val = 0x0000_0280u32 + (slot as u32) * 0x0020_0000;
    row[0..4].copy_from_slice(&val.to_le_bytes());
    row[4..8].copy_from_slice(&id.to_le_bytes());
    let name = if slot == 0 {
        ""
    } else {
        row[9] = prop.background_color;
        prop.device_name.as_deref().unwrap_or("")
    };
    row.extend_from_slice(&encode_pdb_string(&prop.created_date));
    let version = encode_pdb_string(&prop.db_version);
    let name = encode_pdb_string(name);
    let version_at = row.len() + 2;
    let mut name_at = version_at + version.len();
    // Short strings have an odd kind byte; long ones get aligned.
    if name[0] & 1 == 0 {
        name_at = align4(name_at);
    }
    // The date and version strings are a few bytes, so both offsets fit.
    row.extend_from_slice(&[version_at as u8, name_at as u8]);
    row.extend_from_slice(&version);
    row.resize(name_at, 0);
    row.extend_from_slice(&name);
    row.resize(align4(row.len() + 4).max(T19_ROW_LEN), 0);
    row
}

/// The single tt=19 row `initialize_usb` seeds: [`T19_TEMPLATE_ROW`] with
/// `created_date`, the date the eDB's `property.createdDate` gets, and byte 9
/// [`INIT_BACKGROUND_COLOR`]. rekordbox's own init stamps both with the day it
/// initializes the USB. Players read the color from this row while it is the
/// only one; the first export's ring takes the eDB's color and slot 0 goes
/// back to color 0.
pub(crate) fn t19_template_row(created_date: &str) -> Vec<u8> {
    let prop = T19Property {
        created_date: created_date.to_string(),
        db_version: T19_DB_VERSION.to_string(),
        device_name: None,
        background_color: 0,
    };
    let mut row = t19_slot_row(&prop, 0, 0);
    row[9] = INIT_BACKGROUND_COLOR;
    row
}

/// Most rows a tt=19 page holds when slot 0 is `row0_len` bytes and every
/// other row `row_len`.
fn t19_ring_capacity(row0_len: usize, row_len: usize) -> usize {
    (1..=0x1fff)
        .take_while(|&n| HEAP_START + row0_len + (n - 1) * row_len + footer_size(n) <= PAGE_SIZE)
        .last()
        .unwrap_or(1)
}

/// The tt=19 rows rekordbox leaves for `prop` (the eDB's `property` row)
/// once its newest row id is `newest`. Older players read the newest id as
/// the USB's song count, so the writers pass the PDB's track count.
///
/// The page is a ring: slot `s` holds the row [`t19_slot_row`] builds for
/// it. Ids `0..=newest` fill slots `0..` in order until the page is full;
/// after that each new id overwrites one of two slots by parity: slot
/// `id % 2` when every row is alike, slot `1 + id % 2` when slot 0 differs
/// (named or colored; the template row in slot 0 is kept). Matches
/// rekordbox's own 1-track (`0..=1`) and 2-track (`0..=2`) exports, its
/// wrapped unnamed 96-slot ring (slots 0/1 = ids 228/229, slots 2..95 = ids
/// 2..95) and its wrapped named 80-slot ring of 48-byte rows (slot 0 = id 0,
/// slots 1/2 = ids 332/331).
pub(crate) fn t19_ring_rows(prop: &T19Property, newest: u32) -> Vec<Vec<u8>> {
    let row0 = t19_slot_row(prop, 0, 0);
    let row1 = t19_slot_row(prop, 1, 0);
    let capacity = t19_ring_capacity(row0.len(), row1.len());
    let wrap_base = usize::from(row0[8..] != row1[8..]);
    let slot_count = (newest as usize).saturating_add(1).min(capacity);
    (0..slot_count)
        .map(|slot| {
            let mut id = slot as u32;
            if let Some(parity) = slot.checked_sub(wrap_base).filter(|&p| p < 2) {
                let wrapped = if newest % 2 == parity as u32 {
                    newest
                } else {
                    newest - 1
                };
                if wrapped as usize >= capacity {
                    id = wrapped;
                }
            }
            t19_slot_row(prop, slot, id)
        })
        .collect()
}

/// tt=19's data page (`chain[1]`, after the sentinel) when it is the only
/// one. `initialize_usb` and rekordbox's own init leave one; only rekordbox
/// adds more, when a renamed USB's longer row no longer fits: it retires the
/// full page and goes on in a new one, whose single sealed row looks like
/// template state. Such a chain is rekordbox's, and the ring code here
/// neither reads nor writes it.
fn t19_only_data_page(bytes: &[u8], page_size: usize) -> Option<u32> {
    let (_ec, first, last) = table_ptr_fields(bytes, pdb::table::HISTORY)?;
    match collect_chain_pages(bytes, page_size, first, last)?[..] {
        [_sentinel, page] => Some(page),
        _ => None,
    }
}

/// True when tt=19's only data page is still the untouched init template:
/// one sealed row (`nrs=1`, flags `0x24`, `u5=1`, group-0 `rowpf=0x0001`).
/// Both rekordbox's own empty-device template and the one
/// `initialize_usb` writes have this shape. Older players count 0 songs
/// while the page stays like this, whatever t00 holds. Any other shape (a page
/// rekordbox or a player has already advanced) is not template state.
pub(crate) fn t19_is_template_state(bytes: &[u8], page_size: usize) -> bool {
    if page_size < HEAP_START {
        return false;
    }
    let Some(page_idx) = t19_only_data_page(bytes, page_size) else {
        return false;
    };
    let Some(off) = page_offset(page_idx, page_size) else {
        return false;
    };
    let Some(page) = bytes.get(off..off + page_size) else {
        return false;
    };
    if pdb::page::read_slot_counts(page).map(|(nro, _)| nro) != Some(1)
        || pdb::page::page_flags(page) != pdb::page::SEALED_PAGE_FLAGS
        || pdb::page::read_transaction_header(page).0 != 1
    {
        return false;
    }
    pdb::page::footer_groups(page_size, 1)
        .next()
        .is_some_and(|group| group.rowpf(page) == 0x0001)
}

/// Rows of tt=19's only data page in slot order, each running to the next
/// row's offset (the last one to the heap's used size).
fn t19_page_rows(bytes: &[u8], page_size: usize) -> Option<(u32, Vec<Vec<u8>>)> {
    let page_idx = t19_only_data_page(bytes, page_size)?;
    let off = page_offset(page_idx, page_size)?;
    let page = bytes.get(off..off + page_size)?;
    let (nrs, _) = pdb::page::read_slot_counts(page)?;
    if !pdb::page::footer_fits(page_size, nrs) {
        return None;
    }
    let offsets: Vec<usize> = pdb::page::footer_groups(page_size, nrs)
        .flat_map(|group| (0..group.len).map(move |j| group.row_offset(page, j)))
        .collect();
    let used = pdb::page::used_size(page)? as usize;
    let rows = offsets
        .iter()
        .map(|&start| {
            let end = offsets
                .iter()
                .copied()
                .filter(|&other| other > start)
                .min()
                .unwrap_or(used);
            page.get(HEAP_START + start..HEAP_START + end)
                .map(<[u8]>::to_vec)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((page_idx, rows))
}

/// The newest row id and property of a tt=19 page that holds exactly the
/// ring [`t19_ring_rows`] builds for the property its rows carry: a page
/// this app or rekordbox has written. `None` for a page a player has added
/// rows to: a CDJ copies the newest id into the rows it adds, which breaks
/// the ring.
fn t19_ring_state(bytes: &[u8], page_size: usize) -> Option<(u32, T19Property)> {
    let (_, rows) = t19_page_rows(bytes, page_size)?;
    let newest = rows.iter().map(|row| read_u32_le_at(row, 4)).max()??;
    let prop = T19Property::from_row(rows.get(1).or(rows.first())?)?;
    (rows == t19_ring_rows(&prop, newest)).then_some((newest, prop))
}

/// What tt=19 needs rewriting to for a PDB holding `track_count` tracks
/// whose eDB has `property`, as the `(track_count, property)` to pass to
/// [`sync_t19_ring_page`]; `None` when it needs nothing. Players compare
/// t19 with the eDB's `property` row and the track count and give
/// communication errors when they disagree; older ones also show the newest
/// id as the song count (0 songs on the template, "1 track" on the 2-row
/// page an older build wrote). The page is rewritten while still in template
/// state (see [`t19_is_template_state`]), or while it is a ring (see
/// [`t19_ring_state`]) whose newest id is not the track count or whose
/// name or version is not `property`'s. A ring keeps its own date and
/// background color: rekordbox doesn't rewrite the date in existing rows,
/// and it keeps the PDB's color apart from the eDB's (only
/// [`set_t19_background_color`] changes it). Only a template-state page
/// takes `property`'s date and color. Without an eDB (`property` `None`) the page
/// keeps the property it has. A page a player has added rows to is never
/// rewritten, nor is a t19 with more than one data page (see
/// [`t19_only_data_page`]).
pub(crate) fn t19_sync_target(
    bytes: &[u8],
    page_size: usize,
    track_count: usize,
    property: Option<&T19Property>,
) -> Option<(usize, T19Property)> {
    if track_count == 0 || page_size != PAGE_SIZE {
        return None;
    }
    if t19_is_template_state(bytes, page_size) {
        let prop = match property {
            Some(prop) => prop.clone(),
            None => {
                let (_, rows) = t19_page_rows(bytes, page_size)?;
                T19Property::from_template_row(rows.first()?)?
            }
        };
        return Some((track_count, prop));
    }
    let (newest, current) = t19_ring_state(bytes, page_size)?;
    let prop = property.map_or_else(
        || current.clone(),
        |prop| T19Property {
            created_date: current.created_date.clone(),
            background_color: current.background_color,
            ..prop.clone()
        },
    );
    (newest as usize != track_count || prop != current).then_some((track_count, prop))
}

/// Rewrite tt=19's only data page as the ring rekordbox keeps for
/// `track_count` tracks and `property` (see [`t19_ring_rows`]), turning the
/// page active (flags `0x34`, `u5=2`). Unnamed with one track this is
/// byte-for-byte what rekordbox wrote on a 1-track reference export apart
/// from seq. Only for a page [`t19_sync_target`] accepts. The tt=19
/// sentinel's B-tree then indexes the active page, as rekordbox's does.
/// Touches no other page.
pub(crate) fn sync_t19_ring_page(
    bytes: &mut [u8],
    page_size: usize,
    track_count: usize,
    property: &T19Property,
) -> BackendResult<()> {
    if page_size != PAGE_SIZE {
        return Err(BackendError::Internal(format!(
            "t19 sync requires page_size {PAGE_SIZE}, got {page_size}"
        )));
    }
    // KNOWN GAP: a tt=19 with no data page yet (chain is just the sentinel)
    // would need a page allocated, which this in-place `&mut [u8]` writer
    // cannot do. Not reachable in production: the `initialize_usb` template
    // always pre-seeds one tt=19 data page (`seed_rb_initialized_history_shape`
    // in usb/initialize.rs). Tests must mirror that pre-seeded page.
    let page_idx = t19_only_data_page(bytes, page_size).ok_or_else(|| {
        BackendError::Internal("t19 sync: table 19 has no single data page".into())
    })?;
    let newest = u32::try_from(track_count)
        .map_err(|_| BackendError::Internal("t19 sync: track count overflows u32".into()))?;
    let rows = t19_ring_rows(property, newest);
    let off = page_offset(page_idx, page_size).ok_or_else(|| {
        BackendError::Internal(format!("t19 sync: page {page_idx} out of bounds"))
    })?;

    if !rewrite_variable_page_rows_in_place(bytes, page_idx, &rows, page_size) {
        return Err(BackendError::Internal(format!(
            "t19 sync: rows do not fit on page {page_idx}"
        )));
    }

    let seq = max_seqpage_in_file(bytes, page_size)
        .saturating_add(1)
        .max(2);
    if let Some(page) = bytes.get_mut(off..off + page_size) {
        pdb::page::set_seqpage(page, seq);
        write_t19_slot_counts(page, rows.len());
        pdb::page::set_page_flags(page, page_flags_for_table(pdb::table::HISTORY));
        apply_page_footer_convention(page, pdb::table::HISTORY, rows.len());
    }
    rebuild_sentinel_btrees_for_tables(bytes, &[19]);

    // seqdb must stay above every seqpage, the rebuilt sentinel's included.
    let seqdb = read_u32_le_at(bytes, 0x14)
        .unwrap_or(0)
        .max(max_seqpage_in_file(bytes, page_size).saturating_add(1));
    let _ = write_u32_le_at(bytes, 0x14, seqdb);

    Ok(())
}

/// One row of tt=19's live page: where it starts in the file, whether its
/// `rowpf` bit is set, and its id.
struct T19LiveRow {
    at: usize,
    present: bool,
    id: u32,
}

/// The rows of tt=19's live page: the last page of its chain, the one
/// rekordbox and the players write to (rekordbox retires a full page and
/// goes on in a new one). `None` without a data page, or when its footer or
/// rows don't fit the page.
fn t19_live_rows(bytes: &[u8], page_size: usize) -> Option<Vec<T19LiveRow>> {
    let (_ec, first, last) = table_ptr_fields(bytes, pdb::table::HISTORY)?;
    let chain = collect_chain_pages(bytes, page_size, first, last)?;
    let &page_idx = chain.get(1..)?.last()?;
    let off = page_offset(page_idx, page_size)?;
    let page = bytes.get(off..off + page_size)?;
    let (nrs, _) = pdb::page::read_slot_counts(page)?;
    if nrs == 0 || !pdb::page::footer_fits(page_size, nrs) {
        return None;
    }
    pdb::page::row_slots(page)
        .into_iter()
        .map(|slot| {
            // The id (bytes 4..8) and the color (byte 9) lie in the row.
            let row = &page[slot.range()];
            (row.len() >= 10).then_some(())?;
            Some(T19LiveRow {
                at: off + slot.range().start,
                present: slot.present,
                id: read_u32_le_at(row, 4)?,
            })
        })
        .collect()
}

/// The player background color the PDB holds: byte 9 of the newest row on
/// tt=19's live page. rekordbox writes a new color into one row and sets
/// only that row's `rowpf` bit (a reference USB: slot 1 aqua, slot 0 still 0), so
/// the newest row is the highest id among the rows whose bit is set (the
/// last such slot on a tie), or among all rows when none is. `None` without
/// a tt=19 data page.
pub(crate) fn t19_background_color(bytes: &[u8], page_size: usize) -> Option<u8> {
    let rows = t19_live_rows(bytes, page_size)?;
    let newest = |present_only: bool| {
        rows.iter()
            .filter(|row| row.present || !present_only)
            .max_by_key(|row| row.id)
    };
    let row = newest(true).or_else(|| newest(false))?;
    bytes.get(row.at + 9).copied()
}

/// Write `color` as the PDB's player background color, in place on tt=19's
/// live page. A ring (see [`t19_ring_state`]) is rewritten as the ring for
/// its own newest id with the new color, so it stays a ring that exports
/// keep at the track count. Any other page (rekordbox's after a color
/// change or rename, the init template, rows a player added) gets byte 9
/// of every row set and nothing else changed: no footer, seq, row layout or
/// chain, so whichever row a player reads carries the color. Returns
/// whether anything changed; an error without a tt=19 data page.
pub(crate) fn set_t19_background_color(
    bytes: &mut [u8],
    page_size: usize,
    color: u8,
) -> BackendResult<bool> {
    if page_size != PAGE_SIZE {
        return Err(BackendError::Internal(format!(
            "t19 color requires page_size {PAGE_SIZE}, got {page_size}"
        )));
    }
    // A ring's slot 0 is the colorless template row, so a ring holding only
    // that row (newest id 0) can't carry a color; it is patched instead.
    if !t19_is_template_state(bytes, page_size)
        && let Some((newest, prop)) = t19_ring_state(bytes, page_size)
        && newest > 0
    {
        if prop.background_color == color {
            return Ok(false);
        }
        let prop = T19Property {
            background_color: color,
            ..prop
        };
        sync_t19_ring_page(bytes, page_size, newest as usize, &prop)?;
        return Ok(true);
    }
    let rows = t19_live_rows(bytes, page_size).ok_or_else(|| {
        BackendError::Internal("the PDB has no history (t19) page to hold the color".into())
    })?;
    let mut changed = false;
    for row in rows {
        if bytes[row.at + 9] != color {
            bytes[row.at + 9] = color;
            changed = true;
        }
    }
    Ok(changed)
}

/// Write the tt=19 (history_runtime) "runtime profile" rowpf/tranrf footer
/// and `num_rl` for a page holding `row_count` rows, into a full page buffer.
///
/// tt=19 is a ring of row slots (see [`t19_ring_rows`]): every row carries a
/// sequence id at bytes `4..8`, and only the newest row (and the one before
/// it) is "active"/current -- every other row is committed history. rowpf
/// marks the newest row's slot, tranrf that slot plus the previous id's slot,
/// and `num_rl` is the lower of the two slots. Until the ring wraps the newest
/// row is the last slot; once it wraps it can sit anywhere. This holds across
/// ALL footer groups: verified against real rekordbox's own tt=19 output
/// (growing 2- and 3-row pages, a reference export of 88 rows across 6
/// groups, and full wrapped 80- and 96-slot rings), which always has exactly
/// one rowpf bit and at most two tranrf bits set globally.
/// `write_footer_all_present` defaults every group's rowpf/tranrf to "all
/// rows active", which is correct for ordinary tables but wrong here for any
/// group -- this overwrites every group's rowpf/tranrf accordingly.
///
/// Both call sites of this used to only handle the single-group case,
/// `row_count <= 16`; a page with more than 16 history rows silently kept
/// every row falsely marked simultaneously active once history rows
/// accumulated past one footer group (a real-world case: a drive from a
/// corruption report already had 75 history rows across 5 groups, all
/// falsely marked active).
pub(crate) fn write_t19_runtime_footer_groups(page: &mut [u8], row_count: usize) {
    if row_count == 0 {
        return;
    }
    let (active, previous) = t19_active_slots(page, row_count);
    let num_rl = previous.map_or(0, |prev| prev.min(active)) as u16;
    write_u16_le_at(page, pdb::page::NUM_RL_AT, num_rl);
    for group in pdb::page::footer_groups(page.len(), row_count) {
        let bit = |slot: usize| {
            if group.contains_slot(slot) {
                1u16 << (slot - group.first_slot)
            } else {
                0
            }
        };
        let rowpf = bit(active);
        group.set_rowpf(page, rowpf);
        group.set_tranrf(page, rowpf | previous.map_or(0, bit));
    }
}

/// Slots of the newest tt=19 row and of the row whose id precedes it, read
/// from the row ids at bytes `4..8`. Falls back to the last two slots when
/// a row cannot be read.
fn t19_active_slots(page: &[u8], row_count: usize) -> (usize, Option<usize>) {
    let last = row_count - 1;
    let fallback = (last, last.checked_sub(1));
    let ids: Option<Vec<u32>> = pdb::page::footer_groups(page.len(), row_count)
        .flat_map(|group| (0..group.len).map(move |j| (group, j)))
        .map(|(group, j)| read_u32_le_at(page, HEAP_START + group.row_offset(page, j) + 4))
        .collect();
    let Some(ids) = ids.filter(|ids| ids.len() == row_count) else {
        return fallback;
    };
    // Ties keep the later slot, so equal ids behave like a growing ring.
    let Some((active, &newest)) = ids.iter().enumerate().max_by_key(|&(slot, id)| (id, slot))
    else {
        return fallback;
    };
    // Without a row one id older (e.g. equal ids), the slot before stands in.
    let previous = newest
        .checked_sub(1)
        .and_then(|id| ids.iter().rposition(|&other| other == id))
        .or_else(|| active.checked_sub(1));
    (active, previous)
}
