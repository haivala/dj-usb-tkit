//! Cue points: `PCOB`/`PCPT` (basic) and `PCO2`/`PCP2` (with colour and
//! comment), built and read.

use super::*;

// ===========================================================================
// Cue points — PCOB/PCPT (basic) and PCO2/PCP2 (extended, with colour + comment)
// ===========================================================================
//
// PCOB header (len_header = 0x18 / 24):
//   abs 12-15: type          (0 = memory points, 1 = hot cues)
//   abs 16-17: unknown       (0)
//   abs 18-19: len_cues      (entry count)
//   abs 20-23: memory_count  (real Rekordbox always writes 0xFFFFFFFF for
//                             the hot list, regardless of entry count;
//                             for the memory list it writes `count - 1`
//                             when non-empty, 0xFFFFFFFF when empty — the
//                             `count - 1` case is confirmed only from a
//                             single real 1-entry sample)
//   abs 24+  : PCPT entries
//
// PCPT entry (len_header = 0x1C / 28, len_entry = 0x38 / 56, fixed):
//   abs 12-15: hot_cue      (0 = memory; 1 = hot A, 2 = B, …)
//   abs 16-19: status       (always 0, memory and hot alike)
//   abs 20-23: unknown1     (0x00010000, observed constant)
//   abs 24-25: order_first  (memory: 1-based ordinal; hot: 0xFFFF)
//   abs 26-27: order_last   (same as order_first)
//   abs 28   : type         (1 = point)
//   abs 29-31: reserved     (0x0003E8, observed constant, same value PCP2
//                            carries at abs 17-19)
//   abs 32-35: time         (ms)
//   abs 36-39: loop_time    (0xFFFFFFFF, no loop)
//   abs 40-55: padding
//
// PCO2 header (len_header = 0x14 / 20):
//   abs 12-15: type
//   abs 16-17: len_cues
//   abs 18-19: unknown (0)
//   abs 20+  : PCP2 entries
//
// PCP2 entry (len_header = 0x10 / 16, len_entry variable):
//   abs 12-15: hot_cue
//   abs 16   : type (1 = point)
//   abs 17-19: reserved (0x0003E8, observed constant)
//   abs 20-23: time (ms)
//   abs 24-27: loop_time (0xFFFFFFFF)
//   abs 28   : color_id (palette index; 0 when uncoloured)
//   abs 29   : reserved (observed constant `1` on every real sample, all
//              with color_id 0; not cross-checked against a non-zero color)
//   abs 30-35: padding
//   abs 36-37: loop_numerator (0)
//   abs 38-39: loop_denominator (0)
//   abs 40-43: len_comment  ((utf16_units + 1) * 2, or 0)
//   abs 44…  : comment (UTF-16BE, NUL-terminated)
//   then     : color_code, color_red, color_green, color_blue (u8 each)
//   then     : zero padding to a 4-byte multiple

/// A cue point ready for ANLZ encoding. `hot_cue` is 0 for a memory point or the
/// 1-based pad slot (1 = A … 8 = H) for a hot cue.
#[derive(Debug, Clone, Default)]
pub struct AnlzCue {
    pub position_ms: u32,
    pub hot_cue: u32,
    pub color_id: u8,
    pub color_rgb: (u8, u8, u8),
    pub color_code: u8,
    pub comment: String,
}

impl AnlzCue {
    fn is_hot(&self) -> bool {
        self.hot_cue != 0
    }
}

/// Cues of one list type (hot when `hot` is true, memory otherwise), ordered the
/// way Rekordbox writes them: hot cues by pad slot, memory points by time.
fn cues_for_type(cues: &[AnlzCue], hot: bool) -> Vec<&AnlzCue> {
    let mut out: Vec<&AnlzCue> = cues.iter().filter(|c| c.is_hot() == hot).collect();
    if hot {
        out.sort_by_key(|c| c.hot_cue);
    } else {
        out.sort_by_key(|c| c.position_ms);
    }
    out
}

pub(super) fn pcpt_entry(cue: &AnlzCue, hot: bool, ordinal: u16) -> Vec<u8> {
    let mut header = Vec::with_capacity(16);
    header.extend_from_slice(&cue.hot_cue.to_be_bytes()); // hot_cue
    header.extend_from_slice(&0u32.to_be_bytes()); // status (always 0, hot and memory alike)
    header.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // unknown1
    let order = if hot { 0xFFFFu16 } else { ordinal };
    header.extend_from_slice(&order.to_be_bytes()); // order_first
    header.extend_from_slice(&order.to_be_bytes()); // order_last

    let mut payload = vec![0u8; 28];
    payload[0] = 1; // type = point
    payload[1..4].copy_from_slice(&[0x00, 0x03, 0xe8]); // reserved (observed constant, 1000)
    payload[4..8].copy_from_slice(&cue.position_ms.to_be_bytes());
    payload[8..12].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes()); // loop_time

    anlz_chunk(b"PCPT", &header, &payload)
}

pub(super) fn pcp2_entry(cue: &AnlzCue) -> Vec<u8> {
    let header = cue.hot_cue.to_be_bytes().to_vec(); // hot_cue

    let comment_utf16: Vec<u16> = cue.comment.encode_utf16().collect();
    let len_comment = if comment_utf16.is_empty() {
        0u32
    } else {
        ((comment_utf16.len() + 1) * 2) as u32
    };

    let mut payload = vec![0u8; 28]; // abs 16..44 fixed portion
    payload[0] = 1; // type = point (abs 16)
    payload[1..4].copy_from_slice(&[0x00, 0x03, 0xe8]); // reserved (observed constant, 1000; abs 17)
    payload[4..8].copy_from_slice(&cue.position_ms.to_be_bytes()); // time (abs 20)
    payload[8..12].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes()); // loop_time (abs 24)
    payload[12] = cue.color_id; // color_id (abs 28)
    // abs 29: observed constant `1` on every real sample (all with color_id
    // 0); not cross-checked against a genuine non-zero-color entry.
    payload[13] = 1;
    // payload[20..22] loop_numerator (abs 36), payload[22..24] loop_denominator
    // (abs 38) stay zero.
    payload[24..28].copy_from_slice(&len_comment.to_be_bytes()); // len_comment (abs 40)

    for unit in &comment_utf16 {
        payload.extend_from_slice(&unit.to_be_bytes());
    }
    if !comment_utf16.is_empty() {
        payload.extend_from_slice(&0u16.to_be_bytes()); // NUL terminator
    }

    payload.push(cue.color_code);
    payload.push(cue.color_rgb.0);
    payload.push(cue.color_rgb.1);
    payload.push(cue.color_rgb.2);

    while !(payload.len() + 16).is_multiple_of(4) {
        payload.push(0);
    }

    anlz_chunk(b"PCP2", &header, &payload)
}

/// Decode every cue point from an ANLZ file (`.DAT` or `.EXT`).
///
/// Prefers the extended `PCO2`/`PCP2` chunks (colour + comment); falls back to
/// `PCOB`/`PCPT` (position + hot slot only) for older bundles that lack `PCO2`.
/// Used on USB re-import so cues the app itself exported survive round-trips.
pub fn read_cues_from_anlz(data: &[u8]) -> Vec<AnlzCue> {
    let mut from_pco2: Vec<AnlzCue> = Vec::new();
    let mut from_pcob: Vec<AnlzCue> = Vec::new();

    for chunk in anlz_chunks(data) {
        if &chunk.tag == b"PCO2" || &chunk.tag == b"PCOB" {
            let body = &data[chunk.body];
            for entry in chunk_entries(body) {
                let bytes = &body[entry.range];
                if &entry.tag == b"PCP2" {
                    if let Some(cue) = parse_pcp2_entry(bytes) {
                        from_pco2.push(cue);
                    }
                } else if &entry.tag == b"PCPT"
                    && let Some(cue) = parse_pcpt_entry(bytes)
                {
                    from_pcob.push(cue);
                }
            }
        }
    }

    if !from_pco2.is_empty() {
        from_pco2
    } else {
        from_pcob
    }
}

pub(super) fn parse_pcpt_entry(entry: &[u8]) -> Option<AnlzCue> {
    // abs 12-15 hot_cue, abs 32-35 time
    let hot_cue = read_u32_be_at(entry, 12)?;
    let position_ms = read_u32_be_at(entry, 32)?;
    Some(AnlzCue {
        position_ms,
        hot_cue,
        ..AnlzCue::default()
    })
}

pub(super) fn parse_pcp2_entry(entry: &[u8]) -> Option<AnlzCue> {
    // abs 12-15 hot_cue, abs 20-23 time, abs 28 color_id, abs 40-43 len_comment
    let hot_cue = read_u32_be_at(entry, 12)?;
    let position_ms = read_u32_be_at(entry, 20)?;
    let color_id = entry.get(28).copied().unwrap_or(0);
    let len_comment = read_u32_be_at(entry, 40).map_or(0, |v| v as usize);
    let mut comment = String::new();
    if len_comment >= 2 && 44 + len_comment <= entry.len() {
        let units: Vec<u16> = entry[44..44 + len_comment]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        comment = String::from_utf16_lossy(&units);
    }
    // After the comment: color_code, then RGB. A CDJ-2000NXS2 writes a hot
    // cue's colour only there, with color_id and color_code 0.
    let (color_code, color_rgb) = match entry.get(44 + len_comment..48 + len_comment) {
        Some(&[code, r, g, b]) => (code, (r, g, b)),
        _ => (0, (0, 0, 0)),
    };
    Some(AnlzCue {
        position_ms,
        hot_cue,
        color_id,
        color_rgb,
        color_code,
        comment,
    })
}

pub(super) fn pcob_chunk(cue_type: u32, cues: &[AnlzCue]) -> Vec<u8> {
    let hot = cue_type == 1;
    let entries = cues_for_type(cues, hot);

    let mut header = vec![0u8; 12];
    header[0..4].copy_from_slice(&cue_type.to_be_bytes()); // type
    if entries.is_empty() {
        // Preserve the historical empty-placeholder bytes exactly.
        header[8..12].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes()); // memory_count
        return anlz_chunk(b"PCOB", &header, &[]);
    }
    let count = entries.len() as u32;
    header[6..8].copy_from_slice(&(count as u16).to_be_bytes()); // len_cues
    // memory_count: real Rekordbox always writes the 0xFFFFFFFF sentinel for
    // the hot list, regardless of count (confirmed on 2-8 hot entries across
    // real reference files). For the memory list, the one real sample we
    // have (a single entry) writes `count - 1`; unconfirmed beyond 1 entry.
    let memory_count = if hot { 0xFFFF_FFFFu32 } else { count - 1 };
    header[8..12].copy_from_slice(&memory_count.to_be_bytes());

    let payload: Vec<u8> = entries
        .iter()
        .enumerate()
        .flat_map(|(i, cue)| pcpt_entry(cue, hot, (i + 1) as u16))
        .collect();
    anlz_chunk(b"PCOB", &header, &payload)
}

pub(super) fn pco2_chunk(cue_type: u32, cues: &[AnlzCue]) -> Vec<u8> {
    let entries = cues_for_type(cues, cue_type == 1);

    let mut header = vec![0u8; 8];
    header[0..4].copy_from_slice(&cue_type.to_be_bytes()); // type
    header[4..6].copy_from_slice(&(entries.len() as u16).to_be_bytes()); // len_cues
    let payload: Vec<u8> = entries.iter().flat_map(|cue| pcp2_entry(cue)).collect();
    anlz_chunk(b"PCO2", &header, &payload)
}

/// Whether an ANLZ file's cue entries hold something a rewrite from the
/// app's cue list would lose: a loop, or hot cues on other pads than A, B, C…
/// in position order.
pub fn has_player_cue_layout(data: &[u8]) -> bool {
    let is_loop = anlz_chunks(data).any(|chunk| {
        let kind_at = match &chunk.tag {
            b"PCOB" => 28,
            b"PCO2" => 16,
            _ => return false,
        };
        let body = &data[chunk.body];
        chunk_entries(body).any(|entry| body[entry.range].get(kind_at) == Some(&2))
    });
    let mut hot: Vec<(u32, u32)> = read_cues_from_anlz(data)
        .iter()
        .filter(|cue| cue.is_hot())
        .map(|cue| (cue.position_ms, cue.hot_cue))
        .collect();
    hot.sort_unstable();
    is_loop || hot.iter().zip(1..).any(|((_, pad), slot)| *pad != slot)
}

/// Takes the cues at the positions in `removed` out of an ANLZ file and puts
/// `added` in. Every other entry stays byte for byte, with its pad and loop;
/// one put back at its position on its pad keeps its loop.
pub fn merge_cues_into_anlz(
    data: &[u8],
    removed: &std::collections::HashSet<u32>,
    added: &[AnlzCue],
) -> Vec<u8> {
    if !has_anlz_header(data) || (removed.is_empty() && added.is_empty()) {
        return data.to_vec();
    }
    let mut out = data[..28].to_vec();
    let mut chunks = anlz_chunks(data);
    for chunk in chunks.by_ref() {
        let extended = match &chunk.tag {
            b"PCOB" => false,
            b"PCO2" => true,
            _ => {
                out.extend_from_slice(&data[chunk.range]);
                continue;
            }
        };
        let mut header = data[chunk.range.start + 12..chunk.body.start].to_vec();
        let hot = read_u32_be_at(&header, 0) == Some(1);
        let body = &data[chunk.body];
        // (pad, position, entry)
        let mut replaced: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        let mut entries: Vec<(u32, u32, Vec<u8>)> = chunk_entries(body)
            .filter_map(|entry| {
                let bytes = &body[entry.range];
                let cue = if extended {
                    parse_pcp2_entry(bytes)?
                } else {
                    parse_pcpt_entry(bytes)?
                };
                let entry = (cue.hot_cue, cue.position_ms, bytes.to_vec());
                if removed.contains(&cue.position_ms) {
                    replaced.push(entry);
                    return None;
                }
                Some(entry)
            })
            .collect();
        entries.extend(cues_for_type(added, hot).into_iter().map(|cue| {
            let mut bytes = if extended {
                pcp2_entry(cue)
            } else {
                pcpt_entry(cue, hot, 0)
            };
            // Only renamed or recoloured: a loop stays one (its type, end
            // and beat size).
            if let Some((_, _, old)) = replaced
                .iter()
                .find(|(pad, at, _)| (*pad, *at) == (cue.hot_cue, cue.position_ms))
            {
                let fields: &[std::ops::Range<usize>] = if extended {
                    &[16..20, 24..28, 36..40]
                } else {
                    &[28..32, 36..56]
                };
                for field in fields {
                    if let Some(kept) = old.get(field.clone()) {
                        bytes[field.clone()].copy_from_slice(kept);
                    }
                }
            }
            (cue.hot_cue, cue.position_ms, bytes)
        }));
        entries.sort_by_key(|(pad, position, _)| (*pad, *position));

        let count = entries.len() as u16;
        let count_at = if extended { 4 } else { 6 };
        if let Some(field) = header.get_mut(count_at..count_at + 2) {
            field.copy_from_slice(&count.to_be_bytes());
        }
        if !extended {
            // As `pcob_chunk` writes them: the memory list's last index, and
            // each memory point's 1-based place in it.
            let last = match count {
                0 => u32::MAX,
                _ if hot => u32::MAX,
                count => u32::from(count) - 1,
            };
            if let Some(field) = header.get_mut(8..12) {
                field.copy_from_slice(&last.to_be_bytes());
            }
            if !hot {
                for ((_, _, bytes), ordinal) in entries.iter_mut().zip(1u16..) {
                    bytes[24..26].copy_from_slice(&ordinal.to_be_bytes());
                    bytes[26..28].copy_from_slice(&ordinal.to_be_bytes());
                }
            }
        }
        let payload = entries
            .into_iter()
            .flat_map(|(_, _, bytes)| bytes)
            .collect::<Vec<u8>>();
        out.extend_from_slice(&anlz_chunk(&chunk.tag, &header, &payload));
    }
    out.extend_from_slice(&data[chunks.end()..]);
    set_file_len(&mut out);
    out
}

#[cfg(test)]
mod merge_tests {
    use super::*;
    use std::collections::HashSet;

    /// A file with one memory and one hot list of each kind, holding `cues`.
    fn file(cues: &[AnlzCue]) -> Vec<u8> {
        let mut out = build_anlz_file_header();
        for hot in [1, 0] {
            out.extend(pcob_chunk(hot, cues));
            out.extend(pco2_chunk(hot, cues));
        }
        set_file_len(&mut out);
        out
    }

    fn cue(position_ms: u32, hot_cue: u32) -> AnlzCue {
        AnlzCue {
            position_ms,
            hot_cue,
            ..Default::default()
        }
    }

    #[test]
    fn a_merge_keeps_a_players_loop_and_equals_a_whole_write_otherwise() {
        let before = [cue(1_000, 0), cue(1_000, 1), cue(9_000, 0)];
        let after = [cue(1_000, 0), cue(1_000, 1), cue(5_000, 0), cue(5_000, 2)];
        let merged = merge_cues_into_anlz(
            &file(&before),
            &HashSet::from([9_000]),
            &[cue(5_000, 0), cue(5_000, 2)],
        );
        assert_eq!(merged, file(&after), "counts, order and ordinals");
        assert!(!has_player_cue_layout(&merged));

        // Hot cue A becomes a loop, as a player writes one.
        let mut looped = file(&before);
        let entry = looped
            .windows(4)
            .position(|tag| tag == b"PCP2")
            .expect("hot PCP2");
        looped[entry + 16] = 2;
        looped[entry + 24..entry + 28].copy_from_slice(&3_000u32.to_be_bytes());
        let loop_entry = looped[entry..entry + 48].to_vec();
        assert!(has_player_cue_layout(&looped));
        let merged = merge_cues_into_anlz(&looped, &HashSet::new(), &[cue(5_000, 2)]);
        assert!(
            merged.windows(48).any(|bytes| bytes == loop_entry),
            "the loop is left as it is"
        );

        // Renamed in the app, it is still a loop.
        let renamed = AnlzCue {
            comment: "Loop".to_string(),
            ..cue(1_000, 1)
        };
        let merged =
            merge_cues_into_anlz(&looped, &HashSet::from([1_000]), &[cue(1_000, 0), renamed]);
        let entry = merged
            .windows(4)
            .position(|tag| tag == b"PCP2")
            .expect("hot PCP2");
        assert_eq!(merged[entry + 16], 2);
        assert_eq!(merged[entry + 24..entry + 28], 3_000u32.to_be_bytes());
        assert!(
            read_cues_from_anlz(&merged)
                .iter()
                .any(|cue| cue.comment == "Loop")
        );
    }
}
