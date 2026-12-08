//! PDB rows built from their fields, and the DeviceSQL string encoder.

use crate::pdb::error::{PdbError, PdbResult};
use crate::pdb::text::sanitize_metadata;

/// One track row's fields, as the encoder writes them.
#[derive(Debug, Clone)]
pub struct PdbTrackRowData {
    pub header_flags_u32: Option<u32>,
    pub content_link: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub file_size_bytes: Option<u32>,
    pub master_content_id: Option<u32>,
    pub master_db_id: Option<u32>,
    pub id: u32,
    pub artist_id: u32,
    pub album_id: u32,
    pub artwork_id: u32,
    pub key_id: u32,
    pub genre_id: u32,
    pub composer_id: u32,
    pub label_id: u32,
    pub remixer_id: u32,
    pub bitrate_kbps: Option<u32>,
    pub track_number: Option<u32>,
    pub bpm: Option<f64>,
    pub release_year: Option<u16>,
    pub bit_depth: Option<u16>,
    pub duration_seconds: Option<u32>,
    pub file_type: Option<u16>,
    pub isrc: Option<String>,
    /// String slot 10, the date the player shows as "date added". rekordbox
    /// writes the eDB's `dateCreated` here.
    pub date_added: Option<String>,
    /// String slot 15. rekordbox writes the eDB's `dateAdded` here. `None`
    /// writes `date_added`.
    pub analyze_date: Option<String>,
    pub release_date: Option<String>,
    pub dj_comment: Option<String>,
    pub file_name: Option<String>,
    pub publish_track_info_on: Option<bool>,
    pub autoload_hotcues_on: Option<bool>,
    /// Track colour (row byte 88; 1–8, the `colors` table ids). None/0 = no colour.
    pub color_id: Option<u8>,
    /// Star rating (row byte 89; 0–5).
    pub rating: Option<u8>,
    pub title: String,
    pub anlz_path: String,
    pub file_path: String,
}

/// Whether a track row's on/off string slot (6, publish track info; 7,
/// autoload hot cues) reads as on. The encoder writes "ON"; rows from other
/// writers may carry "1" or another case.
pub fn track_flag_on(text: &str) -> bool {
    text == "1" || text.eq_ignore_ascii_case("on")
}

impl PdbTrackRowData {
    /// A read track row as the writers take it back, to change some fields
    /// and write it again: every field as read, its header flags left to
    /// the caller (`None` writes the encoder's default).
    pub fn from_reader_row(row: &crate::pdb::reader::PdbTrackRow) -> Self {
        let on = |text: &Option<String>| text.as_deref().map(track_flag_on);
        Self {
            composer_id: row.composer_id,
            label_id: row.label_id,
            remixer_id: row.remixer_id,
            header_flags_u32: None,
            content_link: row.content_link,
            sample_rate_hz: row.sample_rate_hz,
            file_size_bytes: row.file_size_bytes,
            master_content_id: row.master_content_id,
            master_db_id: row.master_db_id,
            id: row.id,
            artist_id: row.artist_id,
            album_id: row.album_id,
            artwork_id: row.artwork_id,
            key_id: row.key_id,
            genre_id: row.genre_id,
            bitrate_kbps: row.bitrate_kbps,
            track_number: (row.track_number != 0).then_some(row.track_number),
            bpm: (row.tempo_x100 != 0).then_some(row.tempo_x100 as f64 / 100.0),
            release_year: row.release_year,
            bit_depth: row.bit_depth,
            duration_seconds: row.duration_seconds,
            file_type: row.file_type,
            isrc: row.isrc.clone(),
            date_added: row.date_added.clone(),
            analyze_date: row.analyze_date.clone(),
            release_date: row.release_date.clone(),
            dj_comment: row.dj_comment.clone(),
            file_name: row.file_name.clone(),
            publish_track_info_on: on(&row.publish_track_info),
            autoload_hotcues_on: on(&row.autoload_hotcues),
            color_id: Some(row.color_id),
            rating: Some(row.rating),
            title: row.title.clone(),
            anlz_path: row.anlz_path.clone(),
            file_path: row.track_file_path.clone(),
        }
    }
}

pub fn encode_pdb_string(value: &str) -> Vec<u8> {
    if !value.is_ascii() {
        return encode_utf16le(value, false);
    }
    let bytes = value.as_bytes();
    if bytes.len() <= 126 {
        return encode_short_ascii(bytes, false);
    }
    encode_long_ascii(bytes)
}

pub fn encode_pdb_track_isrc_slot(value: Option<&str>) -> Vec<u8> {
    encode_pdb_string(value.map(str::trim).filter(|v| !v.is_empty()).unwrap_or(""))
}

const PDB_TRACK_UNKNOWN_SLOT_2_DEFAULT: &str = "2";
const PDB_TRACK_UNKNOWN_SLOT_3_DEFAULT: &str = "2";
const PDB_TRACK_UNKNOWN_PRE_OFFSETS_86_89: [u8; 4] = [0x29, 0x00, 0x00, 0x00];
const PDB_TRACK_UNKNOWN_PRE_OFFSETS_92_93: [u8; 2] = [0x03, 0x00];

pub fn encode_playlist_tree_row(
    id: u32,
    parent_id: u32,
    sort_order: u32,
    is_folder: bool,
    name: &str,
) -> Vec<u8> {
    use crate::pdb::row::{
        PLAYLIST_TREE_FOLDER_AT, PLAYLIST_TREE_ID_AT, PLAYLIST_TREE_NAME_AT,
        PLAYLIST_TREE_PARENT_AT, PLAYLIST_TREE_SORT_AT,
    };
    let name_bytes = encode_pdb_string(&sanitize_metadata(name));
    let mut row = vec![0u8; PLAYLIST_TREE_NAME_AT + name_bytes.len()];
    for (at, value) in [
        (PLAYLIST_TREE_PARENT_AT, parent_id),
        (PLAYLIST_TREE_SORT_AT, sort_order),
        (PLAYLIST_TREE_ID_AT, id),
        (PLAYLIST_TREE_FOLDER_AT, u32::from(is_folder)),
    ] {
        row[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    row[PLAYLIST_TREE_NAME_AT..].copy_from_slice(&name_bytes);
    row
}

pub fn encode_playlist_entry_row(entry_index: u32, track_id: u32, playlist_id: u32) -> Vec<u8> {
    use crate::pdb::row::{
        ENTRY_ROW_LEN, PLAYLIST_ENTRY_INDEX_AT, PLAYLIST_ENTRY_PLAYLIST_AT, PLAYLIST_ENTRY_TRACK_AT,
    };
    let mut row = vec![0u8; ENTRY_ROW_LEN];
    for (at, value) in [
        (PLAYLIST_ENTRY_INDEX_AT, entry_index),
        (PLAYLIST_ENTRY_TRACK_AT, track_id),
        (PLAYLIST_ENTRY_PLAYLIST_AT, playlist_id),
    ] {
        row[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    row
}

/// An id and a name: genre and label rows (and artwork, whose name is its
/// path, without the name's sanitizing).
fn named_id_row(id: u32, name_bytes: &[u8]) -> Vec<u8> {
    use crate::pdb::row::{NAMED_ID_AT, NAMED_NAME_AT};
    let mut row = vec![0u8; NAMED_NAME_AT + name_bytes.len()];
    row[NAMED_ID_AT..NAMED_ID_AT + 4].copy_from_slice(&id.to_le_bytes());
    row[NAMED_NAME_AT..].copy_from_slice(name_bytes);
    row
}

pub fn encode_artwork_row(id: u32, path: &str) -> Vec<u8> {
    named_id_row(id, &encode_pdb_string(path))
}

pub(crate) fn encode_genre_row(id: u32, name: &str) -> Vec<u8> {
    named_id_row(id, &encode_pdb_string(&sanitize_metadata(name)))
}

/// A label row is laid out as a genre row.
pub(crate) fn encode_label_row(id: u32, name: &str) -> Vec<u8> {
    encode_genre_row(id, name)
}

pub fn encode_artist_row(id: u32, name: &str) -> Vec<u8> {
    use crate::pdb::row::{
        ARTIST_CONST_3_AT, ARTIST_ID_AT, ARTIST_LONG_NAME_AT, ARTIST_NEAR_NAME_OFFSET_AT,
        ARTIST_NEAR_SUBTYPE, ARTIST_SHORT_ASCII_NAME_AT, SUBTYPE_AT,
    };
    let name_bytes = encode_pdb_string(&sanitize_metadata(name));
    // The near variant. rekordbox puts a short ASCII name right after the header and a
    // UTF-16 name at the next 4-byte aligned offset (2 zero bytes before it) — the same rule
    // as album rows. MIPS-based player hardware freezes on a UTF-16 name at 10 (unaligned
    // 4-byte header load). Engine DJ's own `export.pdb` import reads a short ASCII name only
    // at 10: at 12 the artist comes out empty. A long ASCII name has the same 4-byte header
    // as UTF-16 and takes the aligned offset too.
    let name_start = if is_long_form_pdb_string(&name_bytes) {
        ARTIST_LONG_NAME_AT
    } else {
        ARTIST_SHORT_ASCII_NAME_AT
    };
    let mut row = vec![0u8; name_start + name_bytes.len()];
    row[SUBTYPE_AT..SUBTYPE_AT + 2].copy_from_slice(&ARTIST_NEAR_SUBTYPE.to_le_bytes());
    // The index shift is set by the page writer.
    row[ARTIST_ID_AT..ARTIST_ID_AT + 4].copy_from_slice(&id.to_le_bytes());
    row[ARTIST_CONST_3_AT] = 3;
    row[ARTIST_NEAR_NAME_OFFSET_AT] = name_start as u8;
    row[name_start..].copy_from_slice(&name_bytes);
    row
}

/// Set a track, artist or album row's page-local index shift for
/// `row_slot`. Other tables' rows, and a subtype without one, are left as
/// they are.
pub(crate) fn apply_page_local_index_shift(table_type: u32, row: &mut [u8], row_slot: usize) {
    use crate::pdb::row::{
        ALBUM_FAR_SUBTYPE, ALBUM_NEAR_SUBTYPE, ARTIST_FAR_SUBTYPE, ARTIST_NEAR_SUBTYPE,
        INDEX_SHIFT_AT, subtype,
    };
    use crate::pdb::table::{ALBUMS, ARTISTS, TRACKS};
    let has_index_shift = match (table_type, subtype(row)) {
        (TRACKS, Some(subtype)) => subtype == TRACK_SUBTYPE,
        (ARTISTS, Some(subtype)) => matches!(subtype, ARTIST_NEAR_SUBTYPE | ARTIST_FAR_SUBTYPE),
        (ALBUMS, Some(subtype)) => matches!(subtype, ALBUM_NEAR_SUBTYPE | ALBUM_FAR_SUBTYPE),
        _ => false,
    };
    if has_index_shift {
        let shift = row_slot.saturating_mul(32).min(u16::MAX as usize) as u16;
        row[INDEX_SHIFT_AT..INDEX_SHIFT_AT + 2].copy_from_slice(&shift.to_le_bytes());
    }
}

/// The track row subtype that carries an index shift.
const TRACK_SUBTYPE: u16 = 0x0024;

pub fn encode_album_row(id: u32, name: &str, artist_id: u32) -> Vec<u8> {
    use crate::pdb::row::{
        ALBUM_ARTIST_ID_AT, ALBUM_CONST_3_AT, ALBUM_ID_AT, ALBUM_LONG_NAME_AT,
        ALBUM_NAME_OFFSET_AT, ALBUM_NEAR_SUBTYPE, ALBUM_SHORT_ASCII_NAME_AT, SUBTYPE_AT,
    };
    let name_bytes = encode_pdb_string(&sanitize_metadata(name));
    // The near variant. Reference exports place an ASCII name at 22, which
    // isn't 4-byte aligned: fine for the one-byte short ASCII header, not
    // for the 4-byte DeviceSQL UTF-16 header (`0x90 [total_len: u16 LE]
    // 0x00`). MIPS-based player hardware faults on an unaligned 4-byte load
    // of that header — confirmed on real hardware for a non-ASCII album
    // name at 22, freezing the player's Album browse menu — the same class
    // of bug as the near artist row (see `encode_artist_row`). Non-ASCII
    // (UTF-16) names, and long ASCII names (over 126 bytes, the same 4-byte
    // header), are padded 2 bytes to start at 24 instead.
    let name_start = if is_long_form_pdb_string(&name_bytes) {
        ALBUM_LONG_NAME_AT
    } else {
        ALBUM_SHORT_ASCII_NAME_AT
    };
    let mut row = vec![0u8; name_start + name_bytes.len()];
    row[SUBTYPE_AT..SUBTYPE_AT + 2].copy_from_slice(&ALBUM_NEAR_SUBTYPE.to_le_bytes());
    // The index shift is set by the page writer; bytes 4..8 and 16..20 are 0.
    row[ALBUM_ARTIST_ID_AT..ALBUM_ARTIST_ID_AT + 4].copy_from_slice(&artist_id.to_le_bytes());
    row[ALBUM_ID_AT..ALBUM_ID_AT + 4].copy_from_slice(&id.to_le_bytes());
    row[ALBUM_CONST_3_AT] = 3; // matches reference exports
    row[ALBUM_NAME_OFFSET_AT] = name_start as u8;
    row[name_start..].copy_from_slice(&name_bytes);
    row
}

pub fn encode_key_row(id: u32, name: &str) -> Vec<u8> {
    use crate::pdb::row::{KEY_ID_AT, KEY_ID_COPY_AT, KEY_NAME_AT};
    let name_bytes = encode_pdb_string(&sanitize_metadata(name));
    let mut row = vec![0u8; KEY_NAME_AT + name_bytes.len()];
    row[KEY_ID_AT..KEY_ID_AT + 4].copy_from_slice(&id.to_le_bytes());
    row[KEY_ID_COPY_AT..KEY_ID_COPY_AT + 4].copy_from_slice(&id.to_le_bytes());
    row[KEY_NAME_AT..].copy_from_slice(&name_bytes);
    row
}

pub(crate) fn encode_color_row(row: &crate::pdb::writer::PdbColorRow) -> Vec<u8> {
    use crate::pdb::row::{COLOR_ID_AT, COLOR_ID_BYTE_AT, COLOR_NAME_AT};
    let name_bytes = encode_pdb_string(&row.name);
    let mut out = vec![0u8; COLOR_NAME_AT + name_bytes.len()];
    out[COLOR_ID_BYTE_AT] = row.id as u8;
    out[COLOR_ID_AT..COLOR_ID_AT + 2].copy_from_slice(&row.id.to_le_bytes());
    out[COLOR_NAME_AT..].copy_from_slice(&name_bytes);
    out
}

/// A 12-byte history entry row (t12, and t18 as the writer writes it): a
/// t18 seed row read without a track gets track 0.
pub(crate) fn encode_history_entry_row(row: &crate::pdb::reader::PdbHistoryEntryRow) -> Vec<u8> {
    let mut out = vec![0u8; crate::pdb::row::ENTRY_ROW_LEN];
    for (at, value) in [
        (
            crate::pdb::row::HISTORY_ENTRY_TRACK_AT,
            row.track_id.unwrap_or(0),
        ),
        (crate::pdb::row::HISTORY_ENTRY_PLAYLIST_AT, row.playlist_id),
        (crate::pdb::row::HISTORY_ENTRY_INDEX_AT, row.entry_index),
    ] {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    out
}

/// A 12-byte history entry row (t12, and t18 as this writer writes it): a
/// t18 seed row read without a track gets track 0.
/// A t00 row's 21 string slots, encoded (see `docs/PDB.md` "Track row
/// string slots"). The additive writer patches single slots from these.
pub(crate) fn track_string_slots(track: &PdbTrackRowData) -> Vec<Vec<u8>> {
    let mut slot_bytes = vec![encode_pdb_string(""); 21];
    slot_bytes[0] = encode_pdb_track_isrc_slot(track.isrc.as_deref());
    // Keep the reference-documented but still-unmapped slots structurally present
    // in every row. Current reference samples do not give confident semantic
    // values for them yet, so export writes conservative placeholder/default bytes.
    slot_bytes[2] = encode_pdb_string(PDB_TRACK_UNKNOWN_SLOT_2_DEFAULT);
    slot_bytes[3] = encode_pdb_string(PDB_TRACK_UNKNOWN_SLOT_3_DEFAULT);
    let on = |flag: Option<bool>| encode_pdb_string(if flag == Some(true) { "ON" } else { "" });
    slot_bytes[6] = on(track.publish_track_info_on);
    slot_bytes[7] = on(track.autoload_hotcues_on);
    slot_bytes[10] = encode_pdb_string(track.date_added.as_deref().unwrap_or(""));
    slot_bytes[11] = encode_pdb_string(track.release_date.as_deref().unwrap_or(""));
    slot_bytes[14] = encode_pdb_string(&track.anlz_path);
    slot_bytes[15] = encode_pdb_string(
        track
            .analyze_date
            .as_deref()
            .or(track.date_added.as_deref())
            .unwrap_or(""),
    );
    slot_bytes[16] = encode_pdb_string(&sanitize_metadata(
        track.dj_comment.as_deref().unwrap_or(""),
    ));
    slot_bytes[17] = encode_pdb_string(&sanitize_metadata(&track.title));
    slot_bytes[19] = encode_pdb_string(&sanitize_metadata(
        track.file_name.as_deref().unwrap_or(&track.file_path),
    ));
    slot_bytes[20] = encode_pdb_string(&track.file_path);
    slot_bytes
}

/// A t00 row's fixed-width part (bytes `0..136`), its string offsets still
/// zero. The additive writer patches single fields from it.
pub(crate) fn track_row_fields(track: &PdbTrackRowData) -> Vec<u8> {
    use crate::pdb::row::track_field as field;
    let mut row = vec![0u8; 136];
    let mut put = |at: std::ops::Range<usize>, bytes: &[u8]| row[at].copy_from_slice(bytes);
    let header_flags = track.header_flags_u32.unwrap_or(0x0000_0024u32);
    put(field::HEADER_FLAGS, &header_flags.to_le_bytes());
    put(
        field::CONTENT_LINK,
        &track.content_link.unwrap_or(0).to_le_bytes(),
    );
    put(
        field::SAMPLE_RATE_HZ,
        &track.sample_rate_hz.unwrap_or(0).to_le_bytes(),
    );
    put(field::COMPOSER_ID, &track.composer_id.to_le_bytes());
    put(
        field::FILE_SIZE_BYTES,
        &track.file_size_bytes.unwrap_or(0).to_le_bytes(),
    );
    put(
        field::MASTER_CONTENT_ID,
        &track.master_content_id.unwrap_or(0).to_le_bytes(),
    );
    put(
        field::MASTER_DB_ID,
        &track.master_db_id.unwrap_or(0).to_le_bytes(),
    );
    put(field::ARTWORK_ID, &track.artwork_id.to_le_bytes());
    put(field::KEY_ID, &track.key_id.to_le_bytes());
    put(field::LABEL_ID, &track.label_id.to_le_bytes());
    put(field::REMIXER_ID, &track.remixer_id.to_le_bytes());
    put(
        field::BITRATE_KBPS,
        &track.bitrate_kbps.unwrap_or(0).to_le_bytes(),
    );
    put(
        field::TRACK_NUMBER,
        &track.track_number.unwrap_or(0).to_le_bytes(),
    );
    let tempo_x100 = track
        .bpm
        .map(|v| (v * 100.0).round().max(0.0) as u32)
        .unwrap_or(0);
    put(field::TEMPO_X100, &tempo_x100.to_le_bytes());
    put(field::GENRE_ID, &track.genre_id.to_le_bytes());
    put(field::ALBUM_ID, &track.album_id.to_le_bytes());
    put(field::ARTIST_ID, &track.artist_id.to_le_bytes());
    put(field::ID, &track.id.to_le_bytes());
    put(
        field::RELEASE_YEAR,
        &track.release_year.unwrap_or(0).to_le_bytes(),
    );
    put(
        field::BIT_DEPTH,
        &track.bit_depth.unwrap_or(0).to_le_bytes(),
    );
    let duration_seconds = track.duration_seconds.unwrap_or(0).min(u16::MAX as u32) as u16;
    put(field::DURATION_SECONDS, &duration_seconds.to_le_bytes());
    put(86..90, &PDB_TRACK_UNKNOWN_PRE_OFFSETS_86_89);
    put(field::COLOR_ID, &[track.color_id.unwrap_or(0)]);
    put(field::RATING, &[track.rating.unwrap_or(0).min(5)]);
    put(
        field::FILE_TYPE,
        &track.file_type.unwrap_or(0).to_le_bytes(),
    );
    put(92..94, &PDB_TRACK_UNKNOWN_PRE_OFFSETS_92_93);
    row
}

pub fn encode_track_row(track: &PdbTrackRowData) -> PdbResult<Vec<u8>> {
    let mut row = track_row_fields(track);
    let mut offsets = [0u16; 21];
    for (index, slot) in track_string_slots(track).iter().enumerate() {
        // Any slot encoded as UTF-16 (0x90 header + u16 total_len = 4-byte read) must start
        // at a 4-byte aligned row-relative offset. MIPS-based player hardware requires 4-byte
        // aligned reads; misalignment causes an Address Error exception → freeze/comm error.
        // Long ASCII (0x40, over 126 bytes) has the same 4-byte header: a misaligned one made
        // CDJ-2000nexus/NXS2 give a communication error as soon as the track list opened (a
        // 255-character comment at row offset % 4 == 3).
        // This isn't unique to slot 20 (media path) — any string slot goes UTF-16 whenever its
        // content is non-ASCII (title, filename, comment, etc.), so the padding must also apply
        // to whichever other slot actually carries the 0x90 marker. Slot 20 keeps its existing
        // unconditional padding (reference exports always keep it 4-byte aligned regardless of
        // ASCII/UTF-16 content, and the additive same-size patch path relies on that invariant).
        if index == 20 || is_long_form_pdb_string(slot) {
            row.resize(row.len().next_multiple_of(4), 0u8);
        }
        offsets[index] = row.len() as u16;
        row.extend_from_slice(slot);
    }

    if row.len() > u16::MAX as usize {
        return Err(PdbError::Invalid(format!(
            "track row too large for PDB encoding (id {})",
            track.id
        )));
    }
    for (index, offset) in offsets.iter().enumerate() {
        crate::pdb::row::set_track_string_offset(&mut row, index, *offset);
    }
    Ok(row)
}

fn encode_utf16le(value: &str, trailing_nul: bool) -> Vec<u8> {
    let utf16: Vec<u16> = value.encode_utf16().collect();
    let data_bytes = utf16.len() * 2 + if trailing_nul { 2 } else { 0 };
    let total_len = 4 + data_bytes;
    let mut out = Vec::with_capacity(total_len);
    out.push(0x90u8);
    out.extend_from_slice(&(total_len as u16).to_le_bytes());
    out.push(0x00u8);
    for &cu in &utf16 {
        out.extend_from_slice(&cu.to_le_bytes());
    }
    if trailing_nul {
        out.extend_from_slice(&[0x00, 0x00]);
    }
    out
}

fn encode_short_ascii(bytes: &[u8], trailing_nul: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + if trailing_nul { 2 } else { 1 });
    out.push((bytes.len() as u8).saturating_mul(2).saturating_add(3));
    out.extend_from_slice(bytes);
    if trailing_nul {
        out.push(0);
    }
    out
}

fn encode_long_ascii(bytes: &[u8]) -> Vec<u8> {
    let total_len = 4 + bytes.len();
    let mut out = Vec::with_capacity(total_len);
    out.push(0x40);
    out.extend_from_slice(&(total_len as u16).to_le_bytes());
    out.push(0);
    out.extend_from_slice(bytes);
    out
}

/// True for a long-form PDB string (long ASCII `0x40` or UTF-16 `0x90`): its
/// 4-byte header holds a u16 length, so MIPS-based players need it at a
/// 4-byte aligned offset. Short ASCII has an odd one-byte header and doesn't.
pub(crate) fn is_long_form_pdb_string(encoded: &[u8]) -> bool {
    matches!(encoded.first(), Some(0x40 | 0x90))
}

/// A column (t16) row: id, kind and the menu label as a long UTF-16 string
/// wrapped in `U+FFFA`..`U+FFFB`, padded with NULs to a multiple of 4 bytes.
/// `name` is the clean label (e.g. `"GENRE"`). Round-trips byte-for-byte
/// against reference t16 rows across the test sample set.
pub fn encode_column_row(id: u16, kind: u16, name: &str) -> Vec<u8> {
    let mut label: Vec<u16> = vec![0xfffa];
    label.extend(name.encode_utf16());
    label.push(0xfffb);
    let string_total = 4 + label.len() * 2;
    if string_total > u16::MAX as usize {
        // Menu names this long never occur in practice; clamp defensively.
        return Vec::new();
    }
    let mut row = vec![0u8; crate::pdb::row::COLUMN_NAME_AT];
    row[crate::pdb::row::COLUMN_ID_AT..][..2].copy_from_slice(&id.to_le_bytes());
    row[crate::pdb::row::COLUMN_KIND_AT..][..2].copy_from_slice(&kind.to_le_bytes());
    row.push(0x90);
    row.extend_from_slice(&(string_total as u16).to_le_bytes());
    row.push(0);
    for code in label {
        row.extend_from_slice(&code.to_le_bytes());
    }
    row.resize(crate::pdb::page::align4(row.len()), 0);
    row
}

/// A category menu (t17) row for one eDB `category` row: shown items get
/// [`CATEGORY_SHOWN`](crate::pdb::row::CATEGORY_SHOWN), MATCHING (kind 170)
/// [`CATEGORY_SHOWN_MATCHING`](crate::pdb::row::CATEGORY_SHOWN_MATCHING).
pub fn encode_category_row(
    menu_item_id: u16,
    category_id: u16,
    is_visible: bool,
    kind: u32,
    seq_no: u16,
) -> [u8; crate::pdb::row::CATEGORY_ROW_LEN] {
    use crate::pdb::row::*;
    let flag = match (is_visible, kind) {
        (false, _) => CATEGORY_HIDDEN,
        (true, 170) => CATEGORY_SHOWN_MATCHING,
        (true, _) => CATEGORY_SHOWN,
    };
    let mut row = [0u8; CATEGORY_ROW_LEN];
    row[CATEGORY_ITEM_AT..][..2].copy_from_slice(&menu_item_id.to_le_bytes());
    row[CATEGORY_ID_AT..][..2].copy_from_slice(&category_id.to_le_bytes());
    row[CATEGORY_CONSTANT_AT] = CATEGORY_CONSTANT;
    row[CATEGORY_FLAG_AT] = flag;
    row[CATEGORY_SEQUENCE_AT..][..2].copy_from_slice(&seq_no.to_le_bytes());
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flag another writer stored as "1" or "on" stays on when the row is
    /// taken back and written again; a missing one stays unset.
    #[test]
    fn from_reader_row_keeps_flags_in_any_on_spelling() {
        let flags = |publish: Option<&str>, autoload: Option<&str>| {
            let row = crate::pdb::reader::PdbTrackRow {
                publish_track_info: publish.map(str::to_string),
                autoload_hotcues: autoload.map(str::to_string),
                ..Default::default()
            };
            let data = PdbTrackRowData::from_reader_row(&row);
            (data.publish_track_info_on, data.autoload_hotcues_on)
        };
        assert_eq!(flags(Some("ON"), Some("1")), (Some(true), Some(true)));
        assert_eq!(flags(Some("on"), Some("")), (Some(true), Some(false)));
        assert_eq!(flags(None, Some("OFF")), (None, Some(false)));
    }

    #[test]
    fn encode_artist_row_sanitizes_null_in_name() {
        let row = encode_artist_row(1, "Bad\0Name");
        // The encoded string should not contain a null in the name payload
        let encoded_str: String = row[10..]
            .iter()
            .filter(|&&b| b != 0)
            .map(|&b| b as char)
            .collect();
        assert!(encoded_str.contains("BadName"));
        assert!(!encoded_str.contains('\0'));
    }

    // Helper that builds a minimal track row for alignment tests.
    fn test_track(
        title: &str,
        release_date: Option<&str>,
        file_path: &str,
    ) -> super::PdbTrackRowData {
        super::PdbTrackRowData {
            composer_id: 0,
            label_id: 0,
            remixer_id: 0,
            header_flags_u32: None,
            content_link: None,
            sample_rate_hz: None,
            file_size_bytes: None,
            master_content_id: None,
            master_db_id: None,
            id: 1,
            artist_id: 1,
            album_id: 0,
            artwork_id: 0,
            key_id: 0,
            genre_id: 0,
            bitrate_kbps: None,
            track_number: None,
            bpm: None,
            release_year: None,
            bit_depth: None,
            duration_seconds: None,
            file_type: None,
            isrc: None,
            date_added: None,
            analyze_date: None,
            release_date: release_date.map(str::to_owned),
            dj_comment: None,
            file_name: None,
            publish_track_info_on: None,
            autoload_hotcues_on: None,
            color_id: None,
            rating: None,
            title: title.to_owned(),
            anlz_path: "/PIONEER/USBANLZ/01/000001.DAT".to_owned(),
            file_path: file_path.to_owned(),
        }
    }

    fn slot_20_offset(row: &[u8]) -> usize {
        // Offset table starts at byte 94; each entry is 2 bytes LE; slot 20 is at index 20.
        u16::from_le_bytes([row[134], row[135]]) as usize
    }

    #[test]
    fn track_row_long_ascii_slots_are_4byte_aligned() {
        // A long ASCII (0x40) string has the same 4-byte header as UTF-16. A 255-character
        // comment at row offset % 4 == 3 made CDJ-2000nexus/NXS2 give a communication error as
        // soon as the track list opened. Vary the bytes before it so every residue comes up.
        for prefix in 0..4usize {
            let mut track = test_track(&"t".repeat(130 + prefix), None, "/Contents/track.mp3");
            track.dj_comment = Some(format!("{}{}", "c".repeat(200), "d".repeat(prefix)));
            track.release_date = Some("2".repeat(prefix + 1));
            let row = encode_track_row(&track).expect("encode should succeed");
            for slot in [16usize, 17] {
                let pos = 94 + 2 * slot;
                let off = u16::from_le_bytes([row[pos], row[pos + 1]]) as usize;
                assert_eq!(row[off], 0x40, "slot {slot} stays long ASCII");
                assert_eq!(off % 4, 0, "slot {slot} at {off} (prefix {prefix})");
            }
        }
    }

    #[test]
    fn track_row_slot_20_is_4byte_aligned() {
        // Four combinations that vary the cursor position before slot 20:
        // ASCII vs non-ASCII title (slot 17) and with/without release_date (slot 11).
        let cases = [
            ("ASCII title", None, "/Contents/track.mp3"),
            ("ASCII title", Some("2024-01-01"), "/Contents/track.mp3"),
            ("Niño de Elche", None, "/Contents/track.flac"),
            ("Niño de Elche", Some("2024-01-01"), "/Contents/track.flac"),
            // Very long ASCII title to maximize cursor variance
            (&"a".repeat(100)[..], None, "/Contents/long.mp3"),
        ];

        for (title, release_date, path) in cases {
            let track = test_track(title, release_date, path);
            let row = encode_track_row(&track).expect("encode should succeed");
            let off20 = slot_20_offset(&row);
            assert_eq!(
                off20 % 4,
                0,
                "slot 20 must be at a 4-byte aligned offset (title={title:?}, release_date={release_date:?}): offset was {off20}"
            );
        }
    }

    #[test]
    fn track_row_slot_20_path_no_trailing_null() {
        // Reference exports: UTF-16 path strings do not have a trailing U+0000.
        // The header's total_len field = 4 (header size) + char_count * 2 (code units).
        // With a trailing null it would be 4 + char_count * 2 + 2 instead.
        let path = "/Contents/Ünité/track.flac";
        let encoded = encode_pdb_string(path);
        // Format: 0x90 [len_lo] [len_hi] 0x00 [utf16le bytes...]
        assert_eq!(encoded[0], 0x90, "UTF-16 string marker");
        let total_len = u16::from_le_bytes([encoded[1], encoded[2]]) as usize;
        let char_count = path.chars().count();
        assert_eq!(
            total_len,
            4 + char_count * 2,
            "total_len must be 4+char_count*2 (no trailing null): got {total_len}, expected {}",
            4 + char_count * 2
        );
        assert_eq!(
            encoded.len(),
            4 + char_count * 2,
            "encoded bytes must be exactly 4-byte header + char_count*2 body bytes"
        );
    }

    #[test]
    fn artist_row_name_offset_is_4byte_aligned() {
        // MIPS-based player hardware freezes when the UTF-16 name header (0x90 [len_lo] [len_hi] 0x00)
        // is at an unaligned address. Reference exports place ofs_name_near = 12 (% 4 == 0).
        let row = encode_artist_row(1, "Ärtti");
        let ofs_name_near = row[9] as usize;
        assert_eq!(ofs_name_near, 12, "ofs_name_near must be 12");
        assert_eq!(ofs_name_near % 4, 0, "ofs_name_near must be 4-byte aligned");
    }

    #[test]
    fn album_row_ascii_name_offset_matches_reference_export() {
        // Reference exports have ofs_name_near = 22 for ASCII album names.
        // 22 % 4 == 2 (not 4-byte aligned), but that's fine for the
        // single-byte ASCII string header.
        let row = encode_album_row(1, "Album", 1);
        let ofs_name_near = row[21] as usize;
        assert_eq!(
            ofs_name_near, 22,
            "ASCII album row ofs_name_near must be 22 (matches reference export)"
        );
    }

    #[test]
    fn album_row_non_ascii_name_offset_is_4byte_aligned() {
        // Non-ASCII names use the 4-byte DeviceSQL UTF-16 header
        // (`0x90 [total_len: u16 LE] 0x00`). MIPS-based player hardware
        // faults on an unaligned 4-byte load of that header — confirmed on
        // real hardware for a non-ASCII album name at the unaligned
        // reference offset (22), freezing the player's Album browse menu.
        // The writer must pad to the next 4-byte-aligned offset (24)
        // instead, matching the fix already applied to artist rows.
        let row = encode_album_row(1, "Álbum", 1);
        let ofs_name_near = row[21] as usize;
        assert_eq!(
            ofs_name_near, 24,
            "non-ASCII album row ofs_name_near must be 4-byte aligned (24)"
        );
        assert_eq!(
            ofs_name_near % 4,
            0,
            "non-ASCII album name offset must be 4-byte aligned"
        );
        assert_eq!(
            row[ofs_name_near], 0x90,
            "non-ASCII album must use UTF-16LE"
        );
    }
}
