//! PDB row layouts: where a row's ids and strings sit, and the DeviceSQL
//! strings themselves.
//!
//! The reader, the writers, the detectors and their repairs all read a row's
//! fields through this, so they agree on where each one is and how long it
//! is. The encoders that build rows are in `encoding`.

use crate::pdb::bytes::{read_u8_at, read_u16_le_at, read_u32_le_at, write_u16_le_at};
use crate::pdb::reader::PdbPlaylistEntryRow;

// ---------------------------------------------------------------------------
// Track rows (t00)
// ---------------------------------------------------------------------------

/// Row offset of a track row's id.
pub const TRACK_ID_AT: usize = 72;

/// A track row's id.
pub fn track_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, TRACK_ID_AT)
}

/// The fixed-width fields of a track row (`docs/PDB.md`), each by its name
/// and its bytes. The reader reads them, the encoder writes them
/// (`track_row_fields`) and the additive writer patches single ones by name.
/// The bytes no field names (36..40, 76..80, 86..88, 92..94) aren't known.
pub(crate) mod track_field {
    use std::ops::Range;

    pub(crate) const HEADER_FLAGS: Range<usize> = 0..4;
    pub(crate) const CONTENT_LINK: Range<usize> = 4..8;
    pub(crate) const SAMPLE_RATE_HZ: Range<usize> = 8..12;
    pub(crate) const COMPOSER_ID: Range<usize> = 12..16;
    pub(crate) const FILE_SIZE_BYTES: Range<usize> = 16..20;
    pub(crate) const MASTER_CONTENT_ID: Range<usize> = 20..24;
    pub(crate) const MASTER_DB_ID: Range<usize> = 24..28;
    pub(crate) const ARTWORK_ID: Range<usize> = 28..32;
    pub(crate) const KEY_ID: Range<usize> = 32..36;
    pub(crate) const LABEL_ID: Range<usize> = 40..44;
    pub(crate) const REMIXER_ID: Range<usize> = 44..48;
    pub(crate) const BITRATE_KBPS: Range<usize> = 48..52;
    pub(crate) const TRACK_NUMBER: Range<usize> = 52..56;
    pub(crate) const TEMPO_X100: Range<usize> = 56..60;
    pub(crate) const GENRE_ID: Range<usize> = 60..64;
    pub(crate) const ALBUM_ID: Range<usize> = 64..68;
    pub(crate) const ARTIST_ID: Range<usize> = 68..72;
    pub(crate) const ID: Range<usize> = super::TRACK_ID_AT..super::TRACK_ID_AT + 4;
    pub(crate) const RELEASE_YEAR: Range<usize> = 80..82;
    pub(crate) const BIT_DEPTH: Range<usize> = 82..84;
    /// Whole seconds, a u16.
    pub(crate) const DURATION_SECONDS: Range<usize> = 84..86;
    /// Track colour (0 = none, 1..=8 the rekordbox palette).
    pub(crate) const COLOR_ID: Range<usize> = 88..89;
    /// Star rating 0..=5.
    pub(crate) const RATING: Range<usize> = 89..90;
    pub(crate) const FILE_TYPE: Range<usize> = 90..92;

    /// Every field by name, in row order.
    pub(crate) const ALL: [(&str, Range<usize>); 24] = [
        ("header_flags", HEADER_FLAGS),
        ("content_link", CONTENT_LINK),
        ("sample_rate_hz", SAMPLE_RATE_HZ),
        ("composer_id", COMPOSER_ID),
        ("file_size_bytes", FILE_SIZE_BYTES),
        ("master_content_id", MASTER_CONTENT_ID),
        ("master_db_id", MASTER_DB_ID),
        ("artwork_id", ARTWORK_ID),
        ("key_id", KEY_ID),
        ("label_id", LABEL_ID),
        ("remixer_id", REMIXER_ID),
        ("bitrate_kbps", BITRATE_KBPS),
        ("track_number", TRACK_NUMBER),
        ("tempo_x100", TEMPO_X100),
        ("genre_id", GENRE_ID),
        ("album_id", ALBUM_ID),
        ("artist_id", ARTIST_ID),
        ("id", ID),
        ("release_year", RELEASE_YEAR),
        ("bit_depth", BIT_DEPTH),
        ("duration_seconds", DURATION_SECONDS),
        ("color_id", COLOR_ID),
        ("rating", RATING),
        ("file_type", FILE_TYPE),
    ];

    /// The bytes no field names.
    pub(crate) const UNKNOWN: [Range<usize>; 4] = [36..40, 76..80, 86..88, 92..94];

    /// A field's little-endian value, `None` when the row is too short.
    pub(crate) fn read(row: &[u8], at: Range<usize>) -> Option<u32> {
        let bytes = row.get(at)?;
        Some(
            bytes
                .iter()
                .rev()
                .fold(0u32, |value, &byte| (value << 8) | u32::from(byte)),
        )
    }
}

/// String slots in a track row.
pub const TRACK_STRING_SLOTS: usize = 21;
/// Row offset of a track row's string offset table: one u16 per slot, each
/// the row offset of that slot's string.
const TRACK_STRING_OFFSETS_AT: usize = 94;

/// What each track row string slot holds, by slot (`docs/PDB.md`, "Track
/// String Slots").
pub const TRACK_STRING_SLOT_LABELS: [&str; TRACK_STRING_SLOTS] = [
    "isrc",
    "lyricist",
    "unknown_string_2",
    "unknown_string_3",
    "unknown_string_4",
    "message",
    "publish_track_info",
    "autoload_hotcues",
    "unknown_string_5",
    "unknown_string_6",
    "date_added",
    "release_date",
    "mix_name",
    "unknown_string_7",
    "analysis_path",
    "usb_date_added",
    "comment",
    "title",
    "unknown_string_8",
    "filename",
    "track_file_path",
];

/// The row offset of a track row's string `slot`.
pub fn track_string_offset(row: &[u8], slot: usize) -> Option<usize> {
    if slot >= TRACK_STRING_SLOTS {
        return None;
    }
    read_u16_le_at(row, TRACK_STRING_OFFSETS_AT + 2 * slot).map(usize::from)
}

/// Every string slot's row offset in a track row, 0 for one the row is too
/// short to hold.
pub fn track_string_offsets(row: &[u8]) -> [u16; TRACK_STRING_SLOTS] {
    std::array::from_fn(|slot| track_string_offset(row, slot).map_or(0, |offset| offset as u16))
}

/// Set a track row's string `slot` to start at row offset `offset`. False
/// when the row is too short to hold the offset table.
pub fn set_track_string_offset(row: &mut [u8], slot: usize, offset: u16) -> bool {
    slot < TRACK_STRING_SLOTS && write_u16_le_at(row, TRACK_STRING_OFFSETS_AT + 2 * slot, offset)
}

/// The string slots of a track row whose long string
/// ([`long_string_misaligned`]) isn't 4-byte aligned.
pub fn misaligned_track_string_slots(row: &[u8]) -> impl Iterator<Item = usize> + '_ {
    (0..TRACK_STRING_SLOTS).filter(move |&slot| {
        track_string_offset(row, slot).is_some_and(|offset| long_string_misaligned(row, offset))
    })
}

// ---------------------------------------------------------------------------
// Row subtype and page-local index shift (t00, t02, t03)
// ---------------------------------------------------------------------------

/// Row offset of a track, artist or album row's subtype (a u16).
pub const SUBTYPE_AT: usize = 0;
/// Row offset of a track, artist or album row's page-local index shift (a
/// u16, 32 per row slot), which the page writer sets.
pub const INDEX_SHIFT_AT: usize = 2;

/// A row's subtype.
pub fn subtype(row: &[u8]) -> Option<u16> {
    read_u16_le_at(row, SUBTYPE_AT)
}

/// The track (t00) row subtype; it carries an index shift.
pub const TRACK_SUBTYPE: u16 = 0x24;

// ---------------------------------------------------------------------------
// Artist (t02) and album (t03) rows
// ---------------------------------------------------------------------------

/// The artist row subtype whose name offset is the byte at
/// [`ARTIST_NEAR_NAME_OFFSET_AT`] (the "near" variant).
pub const ARTIST_NEAR_SUBTYPE: u16 = 0x60;
/// The artist row subtype whose name offset is a u16 at
/// [`ARTIST_FAR_NAME_OFFSET_AT`] (the "far" variant), used when the name
/// would sit past 255 bytes into the row.
pub const ARTIST_FAR_SUBTYPE: u16 = 0x64;
/// Row offset of an artist row's id.
pub const ARTIST_ID_AT: usize = 4;
/// Row offset of the constant 3 every artist row carries.
pub const ARTIST_CONST_3_AT: usize = 8;
/// Row offset of a near artist row's name offset (a byte).
pub const ARTIST_NEAR_NAME_OFFSET_AT: usize = 9;
/// Row offset of a far artist row's name offset (a u16).
pub const ARTIST_FAR_NAME_OFFSET_AT: usize = 10;
/// Where rekordbox puts a short ASCII name in a near artist row: right
/// after the header. Engine DJ's `export.pdb` import reads it only there.
pub const ARTIST_SHORT_ASCII_NAME_AT: usize = 10;
/// Where a near artist row's long (4-byte header) name goes: the next
/// 4-byte aligned offset.
pub const ARTIST_LONG_NAME_AT: usize = 12;

/// An artist row's id.
pub fn artist_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, ARTIST_ID_AT)
}

/// The row offset of an artist row's name: a u16 at
/// [`ARTIST_FAR_NAME_OFFSET_AT`] in the far variant, else the byte at
/// [`ARTIST_NEAR_NAME_OFFSET_AT`].
pub fn artist_name_offset(row: &[u8]) -> Option<usize> {
    if subtype(row)? == ARTIST_FAR_SUBTYPE {
        read_u16_le_at(row, ARTIST_FAR_NAME_OFFSET_AT).map(usize::from)
    } else {
        read_u8_at(row, ARTIST_NEAR_NAME_OFFSET_AT).map(usize::from)
    }
}

/// The album row subtypes: near (name offset a byte) and far.
pub const ALBUM_NEAR_SUBTYPE: u16 = 0x80;
pub const ALBUM_FAR_SUBTYPE: u16 = 0x84;
/// Row offset of an album row's artist id.
pub const ALBUM_ARTIST_ID_AT: usize = 8;
/// Row offset of an album row's id.
pub const ALBUM_ID_AT: usize = 12;
/// Row offset of the constant 3 every album row carries.
pub const ALBUM_CONST_3_AT: usize = 20;
/// Row offset of a near album row's name offset (a byte).
pub const ALBUM_NAME_OFFSET_AT: usize = 21;
/// Where rekordbox puts a short ASCII album name.
pub const ALBUM_SHORT_ASCII_NAME_AT: usize = 22;
/// Where the writer puts a long (4-byte header) album name: the next
/// 4-byte aligned offset.
pub const ALBUM_LONG_NAME_AT: usize = 24;

/// An album row's id.
pub fn album_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, ALBUM_ID_AT)
}

/// The row offset of an album row's name: the byte at
/// [`ALBUM_NAME_OFFSET_AT`], else [`ALBUM_SHORT_ASCII_NAME_AT`]. Read from
/// the row rather than assumed: the writer puts a long name at
/// [`ALBUM_LONG_NAME_AT`] to keep it 4-byte aligned (see `encode_album_row`).
/// An album (t03) row's artist id.
pub fn album_artist_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, ALBUM_ARTIST_ID_AT)
}

pub fn album_name_offset(row: &[u8]) -> usize {
    read_u8_at(row, ALBUM_NAME_OFFSET_AT).map_or(ALBUM_SHORT_ASCII_NAME_AT, usize::from)
}

// ---------------------------------------------------------------------------
// Key rows (t05)
// ---------------------------------------------------------------------------

/// Row offset of a key row's id; the id is written again at
/// [`KEY_ID_COPY_AT`].
pub const KEY_ID_AT: usize = 0;
pub const KEY_ID_COPY_AT: usize = 4;
/// Row offset of a key row's name.
pub const KEY_NAME_AT: usize = 8;

// ---------------------------------------------------------------------------
// Id and name rows: genres (t01), labels (t04), artwork (t13), history
// playlists (t11, t17)
// ---------------------------------------------------------------------------

/// Row offset of an id-and-name row's id.
pub const NAMED_ID_AT: usize = 0;
/// Row offset of an id-and-name row's name (the path, for artwork).
pub const NAMED_NAME_AT: usize = 4;

// ---------------------------------------------------------------------------
// Colour rows (t06)
// ---------------------------------------------------------------------------

/// Row offset of a colour row's id as a byte; the u16 id follows at
/// [`COLOR_ID_AT`].
pub const COLOR_ID_BYTE_AT: usize = 4;
pub const COLOR_ID_AT: usize = 5;
/// Row offset of a colour row's name.
pub const COLOR_NAME_AT: usize = 8;

// ---------------------------------------------------------------------------
// DeviceSQL strings
// ---------------------------------------------------------------------------
//
// A string starts with a kind byte (docs/PDB.md, "Track String Slots"). An
// odd one is short ASCII: the kind is `len * 2 + 3`, followed by `len` bytes.
// `0x40` (ASCII) and `0x90` (UTF-16LE) are long strings: a u16 total length
// (header included) and a pad byte follow, then the text. No writer seen
// (rekordbox, players, Engine DJ) uses any other kind, so another kind byte
// is damage, not a string.

/// Long ASCII kind byte.
const LONG_ASCII: u8 = 0x40;
/// Long UTF-16LE kind byte.
const LONG_UTF16: u8 = 0x90;

/// Whether the string at `offset` is a long one (`0x40` ASCII or `0x90`
/// UTF-16), which has a 4-byte header.
pub fn is_long_string(row: &[u8], offset: usize) -> bool {
    matches!(row.get(offset), Some(&(LONG_ASCII | LONG_UTF16)))
}

/// Whether the string at `offset` is a long one that isn't 4-byte aligned.
/// MIPS-based players read its header as one word, and an unaligned one
/// froze them or gave a communication error while browsing.
pub fn long_string_misaligned(row: &[u8], offset: usize) -> bool {
    is_long_string(row, offset) && !offset.is_multiple_of(4)
}

/// The encoded length in bytes (kind byte and header included) of the
/// string at `offset`, when it is above 0 and fits in the row.
pub fn pdb_string_len(row: &[u8], offset: usize) -> Option<usize> {
    let kind = *row.get(offset)?;
    let len = match kind {
        _ if kind & 1 == 1 => usize::from(kind >> 1),
        LONG_ASCII | LONG_UTF16 => usize::from(read_u16_le_at(row, offset + 1)?),
        _ => return None,
    };
    (len > 0 && offset.checked_add(len)? <= row.len()).then_some(len)
}

/// The string at `offset` without its trailing NULs.
pub fn get_string_from_pdb(row: &[u8], offset: usize) -> Option<String> {
    raw_pdb_string(row, offset).map(|(value, _)| value.trim_end_matches('\0').to_string())
}

/// The string at `offset` with every NUL kept (a crashed rekordbox write can
/// leave NULs at its end too), and its encoded length in bytes. `None` for
/// an empty one.
pub fn raw_pdb_string(row: &[u8], offset: usize) -> Option<(String, usize)> {
    let len = pdb_string_len(row, offset)?;
    let kind = row[offset];
    if kind & 1 == 1 {
        let text = row
            .get(offset + 1..offset + len)
            .filter(|t| !t.is_empty())?;
        return Some((String::from_utf8_lossy(text).into_owned(), len));
    }
    let text = row.get(offset + 4..offset + len)?;
    let value = if kind == LONG_UTF16 {
        let units: Vec<u16> = text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        text.iter().map(|&b| b as char).collect::<String>()
    };
    Some((value, len))
}

// ---------------------------------------------------------------------------
// Artwork rows (t13)
// ---------------------------------------------------------------------------

/// An artwork row's id.
pub fn artwork_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, NAMED_ID_AT)
}

// ---------------------------------------------------------------------------
// Playlist tree rows (t07)
// ---------------------------------------------------------------------------

/// Row offsets of a playlist-tree row's fields.
pub const PLAYLIST_TREE_PARENT_AT: usize = 0;
pub const PLAYLIST_TREE_SORT_AT: usize = 8;
pub const PLAYLIST_TREE_ID_AT: usize = 12;
pub const PLAYLIST_TREE_FOLDER_AT: usize = 16;
pub const PLAYLIST_TREE_NAME_AT: usize = 20;

/// A playlist-tree row's fixed fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaylistTreeFields {
    pub parent_id: u32,
    pub sort_order: u32,
    pub id: u32,
    pub is_folder: bool,
}

pub fn playlist_tree_fields(row: &[u8]) -> Option<PlaylistTreeFields> {
    Some(PlaylistTreeFields {
        parent_id: read_u32_le_at(row, PLAYLIST_TREE_PARENT_AT)?,
        sort_order: read_u32_le_at(row, PLAYLIST_TREE_SORT_AT)?,
        id: read_u32_le_at(row, PLAYLIST_TREE_ID_AT)?,
        is_folder: read_u32_le_at(row, PLAYLIST_TREE_FOLDER_AT)? == 1,
    })
}

/// A playlist-tree row's name.
pub fn playlist_tree_name(row: &[u8]) -> Option<String> {
    get_string_from_pdb(row, PLAYLIST_TREE_NAME_AT)
}

/// A playlist-tree row's id.
pub fn playlist_tree_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, PLAYLIST_TREE_ID_AT)
}

// ---------------------------------------------------------------------------
// Playlist entries (t08) and history entries (t12, t18)
// ---------------------------------------------------------------------------

// ── Menu rows: t16 columns, t17 category menu (docs/PDB.md "Menu Catalog") ──

/// Column (t16) row offset of its id, the menu item id t17 rows name.
pub const COLUMN_ID_AT: usize = 0;
/// Column (t16) row offset of its kind (`128` GENRE, `132` PLAYLIST, ...).
pub const COLUMN_KIND_AT: usize = 2;
/// Column (t16) row offset of its label, a long UTF-16 string wrapped in
/// `U+FFFA`..`U+FFFB`.
pub const COLUMN_NAME_AT: usize = 4;

/// A column (t16) row's id.
pub fn column_id(row: &[u8]) -> Option<u16> {
    read_u16_le_at(row, COLUMN_ID_AT)
}

/// A column (t16) row's kind.
pub fn column_kind(row: &[u8]) -> Option<u16> {
    read_u16_le_at(row, COLUMN_KIND_AT)
}

/// A column (t16) row's name, without the `U+FFFA`/`U+FFFB` markers that
/// wrap rekordbox's localizable labels and without NULs at either end.
pub fn column_name(row: &[u8]) -> Option<String> {
    let (raw, _) = raw_pdb_string(row, COLUMN_NAME_AT)?;
    Some(
        raw.trim_matches(|c: char| c == '\u{fffa}' || c == '\u{fffb}' || c == '\u{0000}')
            .to_string(),
    )
}

/// Length of a category menu (t17) row.
pub const CATEGORY_ROW_LEN: usize = 8;
/// Category menu (t17) row offset of its menu item id (a t16 row id).
pub const CATEGORY_ITEM_AT: usize = 0;
/// Category menu (t17) row offset of the eDB `category_id`.
pub const CATEGORY_ID_AT: usize = 2;
/// Category menu (t17) row offset of rekordbox's fixed value ([`CATEGORY_CONSTANT`]).
pub const CATEGORY_CONSTANT_AT: usize = 4;
/// Category menu (t17) row offset of its flag ([`CATEGORY_SHOWN`] and the rest).
pub const CATEGORY_FLAG_AT: usize = 5;
/// Category menu (t17) row offset of its `sequenceNo`.
pub const CATEGORY_SEQUENCE_AT: usize = 6;
/// The value rekordbox writes at [`CATEGORY_CONSTANT_AT`].
pub const CATEGORY_CONSTANT: u8 = 0x63;
/// Category flag: shown.
pub const CATEGORY_SHOWN: u8 = 0;
/// Category flag: hidden.
pub const CATEGORY_HIDDEN: u8 = 1;
/// Category flag: shown, for MATCHING.
pub const CATEGORY_SHOWN_MATCHING: u8 = 2;

/// A category menu (t17) row's menu item id.
pub fn category_item(row: &[u8; CATEGORY_ROW_LEN]) -> u16 {
    u16::from_le_bytes([row[CATEGORY_ITEM_AT], row[CATEGORY_ITEM_AT + 1]])
}

/// A category menu (t17) row's `sequenceNo`.
pub fn category_sequence(row: &[u8; CATEGORY_ROW_LEN]) -> u16 {
    u16::from_le_bytes([row[CATEGORY_SEQUENCE_AT], row[CATEGORY_SEQUENCE_AT + 1]])
}

/// A category menu (t17) row's shown/hidden flag.
pub fn category_flag(row: &[u8; CATEGORY_ROW_LEN]) -> u8 {
    row[CATEGORY_FLAG_AT]
}

/// Give `row` the flag and `sequenceNo` of `from`: where the menu shows it.
pub fn set_category_placement(row: &mut [u8; CATEGORY_ROW_LEN], from: &[u8; CATEGORY_ROW_LEN]) {
    row[CATEGORY_FLAG_AT..].copy_from_slice(&from[CATEGORY_FLAG_AT..]);
}

/// Bytes in a playlist or history entry row.
pub const ENTRY_ROW_LEN: usize = 12;
/// Row offsets of a playlist entry's fields.
pub const PLAYLIST_ENTRY_INDEX_AT: usize = 0;
pub const PLAYLIST_ENTRY_TRACK_AT: usize = 4;
pub const PLAYLIST_ENTRY_PLAYLIST_AT: usize = 8;
/// Row offsets of a history entry's fields: the track comes first.
pub const HISTORY_ENTRY_TRACK_AT: usize = 0;
pub const HISTORY_ENTRY_PLAYLIST_AT: usize = 4;
pub const HISTORY_ENTRY_INDEX_AT: usize = 8;
/// Row offsets in an 8-byte history entry row (rekordbox's t18 seed rows),
/// which has no track.
pub const SHORT_HISTORY_ENTRY_PLAYLIST_AT: usize = 0;
pub const SHORT_HISTORY_ENTRY_INDEX_AT: usize = 4;

/// The id a packed history field holds: its low word, or the whole field when
/// the low word is 0. Players and rekordbox's seed rows pack ids into the high
/// word too; history ids and entry indexes are read with this.
pub fn packed_history_id(raw: u32) -> u32 {
    let low = raw & 0xFFFF;
    if low != 0 { low } else { raw }
}

/// The track a history entry names when its row has no track field (short
/// rows): the high word of the playlist field, else bytes 1..3 of the second
/// field.
pub fn history_track_id(playlist_field: u32, second_field: u32) -> Option<u32> {
    [
        (playlist_field >> 16) & 0xFFFF,
        (second_field >> 8) & 0xFFFF,
    ]
    .into_iter()
    .find(|&id| id != 0)
}

/// The history playlist a history entry belongs to: the first of the playlist
/// field's low word, its high word and bytes 1..3 of the second field that is
/// a `known_history_ids` id.
pub fn history_playlist_id(
    playlist_field: u32,
    second_field: u32,
    known_history_ids: &std::collections::HashSet<u32>,
) -> Option<u32> {
    [
        playlist_field & 0xFFFF,
        (playlist_field >> 16) & 0xFFFF,
        (second_field >> 8) & 0xFFFF,
    ]
    .into_iter()
    .find(|&candidate| candidate != 0 && known_history_ids.contains(&candidate))
}

/// A playlist entry row.
pub fn playlist_entry(row: &[u8]) -> Option<PdbPlaylistEntryRow> {
    Some(PdbPlaylistEntryRow {
        entry_index: read_u32_le_at(row, PLAYLIST_ENTRY_INDEX_AT)?,
        track_id: read_u32_le_at(row, PLAYLIST_ENTRY_TRACK_AT)?,
        playlist_id: read_u32_le_at(row, PLAYLIST_ENTRY_PLAYLIST_AT)?,
    })
}

/// A playlist entry row's track id.
pub fn playlist_entry_track_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, PLAYLIST_ENTRY_TRACK_AT)
}

/// A playlist entry row's playlist id.
pub fn playlist_entry_playlist_id(row: &[u8]) -> Option<u32> {
    read_u32_le_at(row, PLAYLIST_ENTRY_PLAYLIST_AT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column row with `name` as its raw string bytes.
    fn column_row(name: &[u8]) -> Vec<u8> {
        let mut row = vec![0u8; COLUMN_NAME_AT];
        row.extend_from_slice(name);
        row
    }

    #[test]
    fn column_name_round_trips_the_writers_row() {
        let row = crate::pdb::encoding::encode_column_row(1, 2, "GENRE");
        assert_eq!(column_name(&row).as_deref(), Some("GENRE"));
    }

    #[test]
    fn column_name_rejects_a_truncated_total_length() {
        assert_eq!(column_name(&column_row(&[0x90, 0x02, 0x00])), None);
    }

    #[test]
    fn column_name_drops_nul_padding_of_long_ascii() {
        let body = b"HELLO\0\0\0";
        let mut name = vec![0x40];
        name.extend_from_slice(&((4 + body.len()) as u16).to_le_bytes());
        name.push(0);
        name.extend_from_slice(body);
        assert_eq!(column_name(&column_row(&name)).as_deref(), Some("HELLO"));
    }

    #[test]
    fn column_name_decodes_short_ascii() {
        let mut name = vec![(2 * 2 + 3) as u8];
        name.extend_from_slice(b"OK");
        assert_eq!(column_name(&column_row(&name)).as_deref(), Some("OK"));
    }

    #[test]
    fn column_name_strips_the_localizable_label_markers() {
        let mut name = vec![0x90];
        let units: Vec<u16> = "\u{fffa}GENRE\u{fffb}".encode_utf16().collect();
        name.extend_from_slice(&((4 + units.len() * 2) as u16).to_le_bytes());
        name.push(0);
        for unit in units {
            name.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(column_name(&column_row(&name)).as_deref(), Some("GENRE"));
    }

    #[test]
    fn column_name_is_none_for_an_unknown_marker() {
        assert_eq!(column_name(&column_row(&[0x02, b'A', b'B'])), None);
    }

    #[test]
    fn short_ascii_length_counts_the_kind_byte() {
        // "OK": kind 2 * 2 + 3 = 7, then two bytes.
        let row = [7, b'O', b'K', 0xEE];
        assert_eq!(pdb_string_len(&row, 0), Some(3));
        assert_eq!(raw_pdb_string(&row, 0), Some(("OK".to_string(), 3)));
    }

    #[test]
    fn long_strings_and_their_alignment() {
        let mut row = vec![0u8; 4];
        row.extend_from_slice(&[0x90, 8, 0, 0, b'h', 0, b'i', 0]);
        assert_eq!(get_string_from_pdb(&row, 4).as_deref(), Some("hi"));
        assert_eq!(pdb_string_len(&row, 4), Some(8));
        assert!(!long_string_misaligned(&row, 4));
        let mut shifted = vec![0u8];
        shifted.extend_from_slice(&row);
        assert!(long_string_misaligned(&shifted, 5));
    }

    #[test]
    fn other_kinds_are_no_string() {
        // Kind 0x24, as a crashed rekordbox write left in a track's string slot.
        let row = [0x24, 6, 0, 0, b'h', b'i'];
        assert_eq!(pdb_string_len(&row, 0), None);
        assert_eq!(raw_pdb_string(&row, 0), None);
    }

    #[test]
    fn a_string_running_past_the_row_has_no_value() {
        let row = [0x90, 0xFF, 0, 0, b'h', 0];
        assert_eq!(pdb_string_len(&row, 0), None);
        assert_eq!(raw_pdb_string(&row, 0), None);
    }

    #[test]
    fn decode_track_id_from_high_word() {
        // Track ID 42 in high word of playlist field
        let raw_playlist = 42u32 << 16;
        assert_eq!(history_track_id(raw_playlist, 0), Some(42));
    }

    #[test]
    fn decode_track_id_from_second_field() {
        // High word of playlist is 0, falls back to second field
        let raw_second = 99u32 << 8;
        assert_eq!(history_track_id(0, raw_second), Some(99));
    }

    #[test]
    fn decode_track_id_both_zero() {
        assert_eq!(history_track_id(0, 0), None);
    }

    #[test]
    fn decode_track_id_prefers_playlist_high_word() {
        let raw_playlist = 10u32 << 16;
        let raw_second = 20u32 << 8;
        assert_eq!(history_track_id(raw_playlist, raw_second), Some(10));
    }

    #[test]
    fn decode_playlist_id_matches_known() {
        let mut known = std::collections::HashSet::new();
        known.insert(5u32);
        // Low word = 5
        assert_eq!(history_playlist_id(5, 0, &known), Some(5));
    }

    #[test]
    fn decode_playlist_id_tries_high_word() {
        let mut known = std::collections::HashSet::new();
        known.insert(7u32);
        let raw_playlist = 7u32 << 16;
        assert_eq!(history_playlist_id(raw_playlist, 0, &known), Some(7));
    }

    #[test]
    fn decode_playlist_id_tries_second_field() {
        let mut known = std::collections::HashSet::new();
        known.insert(12u32);
        let raw_second = 12u32 << 8;
        assert_eq!(history_playlist_id(0, raw_second, &known), Some(12));
    }

    #[test]
    fn decode_playlist_id_no_match() {
        let mut known = std::collections::HashSet::new();
        known.insert(99u32);
        assert_eq!(history_playlist_id(1, 2, &known), None);
    }

    #[test]
    fn decode_playlist_id_zero_not_matched() {
        let mut known = std::collections::HashSet::new();
        known.insert(0u32);
        // Zero candidates are skipped
        assert_eq!(history_playlist_id(0, 0, &known), None);
    }

    #[test]
    fn packed_history_id_uses_low_word_for_sort_key() {
        assert_eq!(packed_history_id(0x0005_0003), 3);
    }

    #[test]
    fn packed_history_id_falls_back_to_full_for_sort_key() {
        assert_eq!(packed_history_id(0x0005_0000), 0x0005_0000);
    }

    #[test]
    fn packed_history_id_uses_low_word() {
        assert_eq!(packed_history_id(0x0001_0042), 0x0042);
    }

    #[test]
    fn packed_history_id_low_zero_uses_full() {
        assert_eq!(packed_history_id(0x0001_0000), 0x0001_0000);
    }
}
