//! The blobs in `Track` and `PerformanceData`: Qt-compressed track, beat,
//! overview, cue and loop data, and the key numbering.

use super::*;

/// Qt's `qCompress`: u32 BE uncompressed length, then a zlib stream.
fn q_compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2 + 16);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut encoder = ZlibEncoder::new(out, Compression::default());
    encoder
        .write_all(data)
        .expect("writing into a Vec cannot fail");
    encoder.finish().expect("writing into a Vec cannot fail")
}

/// `trackData`: the sample rate and count, the key, then the low, mid and
/// high average loudness; a 3.x player adds 24 zero bytes.
pub(crate) fn encode_track_data(
    schema: SchemaVersion,
    sample_rate: f64,
    sample_count: i64,
    key: Option<u8>,
) -> Vec<u8> {
    let mut raw = Vec::with_capacity(68);
    raw.extend_from_slice(&sample_rate.to_be_bytes());
    raw.extend_from_slice(&sample_count.to_be_bytes());
    raw.extend_from_slice(&i32::from(key.unwrap_or(0)).to_be_bytes());
    // Loudness 0..1 per band; nothing we analyze maps onto it.
    for _ in 0..3 {
        raw.extend_from_slice(&0.5f64.to_be_bytes());
    }
    if !schema.is_v2() {
        raw.extend_from_slice(&[0; 24]);
    }
    q_compress(&raw)
}

/// `beatData`: the same grid as default and adjusted grid. Header fields are
/// big-endian, the markers little-endian; a 2.x player adds 9 zero bytes.
pub(crate) fn encode_beat_data(
    schema: SchemaVersion,
    sample_rate: f64,
    sample_count: i64,
    grid: &[GridMarker],
) -> Vec<u8> {
    let mut raw = Vec::with_capacity(17 + 2 * (8 + grid.len() * 24));
    raw.extend_from_slice(&sample_rate.to_be_bytes());
    raw.extend_from_slice(&(sample_count as f64).to_be_bytes());
    raw.push(1); // is beatgrid set
    for _ in 0..2 {
        raw.extend_from_slice(&(grid.len() as i64).to_be_bytes());
        for marker in grid {
            raw.extend_from_slice(&marker.sample_offset.to_le_bytes());
            raw.extend_from_slice(&marker.beat_number.to_le_bytes());
            raw.extend_from_slice(&marker.beats_until_next.to_le_bytes());
            raw.extend_from_slice(&0i32.to_le_bytes());
        }
    }
    if schema.is_v2() {
        raw.extend_from_slice(&[0; 9]);
    }
    q_compress(&raw)
}

/// `overviewWaveFormData`: the entry count, samples per entry, then
/// [`OVERVIEW_ENTRIES`] (low, mid, high) entries and the per-band maximum. A
/// 2.x player writes the count twice.
pub(crate) fn encode_overview(
    schema: SchemaVersion,
    sample_count: i64,
    entries: &[[u8; 3]],
) -> Vec<u8> {
    let mut raw = Vec::with_capacity(24 + (entries.len() + 1) * 3);
    raw.extend_from_slice(&(entries.len() as i64).to_be_bytes());
    if schema.is_v2() {
        raw.extend_from_slice(&(entries.len() as i64).to_be_bytes());
    }
    let per_entry = if entries.is_empty() {
        0.0
    } else {
        sample_count as f64 / entries.len() as f64
    };
    raw.extend_from_slice(&per_entry.to_be_bytes());
    let mut max = [0u8; 3];
    for entry in entries {
        raw.extend_from_slice(entry);
        for (band, value) in max.iter_mut().zip(entry) {
            *band = (*band).max(*value);
        }
    }
    raw.extend_from_slice(&max);
    q_compress(&raw)
}

/// `quickCues`, the same in both versions: [`HOT_CUE_SLOTS`] pads (unset = offset -1),
/// then the main cue.
pub(crate) fn encode_quick_cues(cues: &[Option<EngineCue>], main_cue: Option<f64>) -> Vec<u8> {
    let mut raw = Vec::with_capacity(160);
    raw.extend_from_slice(&(HOT_CUE_SLOTS as i64).to_be_bytes());
    for slot in 0..HOT_CUE_SLOTS {
        match cues.get(slot).and_then(Option::as_ref) {
            Some(cue) => {
                push_label(&mut raw, &cue.label);
                raw.extend_from_slice(&cue.sample_offset.to_be_bytes());
                raw.extend_from_slice(&cue.argb);
            }
            None => {
                raw.push(0);
                raw.extend_from_slice(&(-1.0f64).to_be_bytes());
                raw.extend_from_slice(&[0; 4]);
            }
        }
    }
    let main = main_cue.unwrap_or(-1.0);
    raw.extend_from_slice(&main.to_be_bytes()); // adjusted
    raw.push(0); // is adjusted
    raw.extend_from_slice(&main.to_be_bytes()); // default
    q_compress(&raw)
}

/// `loops`, the same in both versions: not compressed, little-endian. Always the empty
/// [`LOOP_SLOTS`] slots (the ANLZ we write carries no loops).
pub(crate) fn encode_empty_loops() -> Vec<u8> {
    let mut raw = Vec::with_capacity(8 + LOOP_SLOTS * 23);
    raw.extend_from_slice(&(LOOP_SLOTS as i64).to_le_bytes());
    for _ in 0..LOOP_SLOTS {
        raw.push(0); // label length
        raw.extend_from_slice(&(-1.0f64).to_le_bytes());
        raw.extend_from_slice(&(-1.0f64).to_le_bytes());
        raw.extend_from_slice(&[0, 0]); // start / end set
        raw.extend_from_slice(&[0; 4]); // colour
    }
    raw
}

/// A u8-length-prefixed UTF-8 label, cut at a char boundary to fit.
pub(crate) fn push_label(out: &mut Vec<u8>, label: &str) {
    let mut end = label.len().min(255);
    while !label.is_char_boundary(end) {
        end -= 1;
    }
    out.push(end as u8);
    out.extend_from_slice(&label.as_bytes()[..end]);
}

/// `Track.key`: 0 = C, 1 = Am, then on round the circle of fifths (major
/// even, relative minor odd). Takes a Camelot position (`8B` = C).
pub fn engine_key_from_camelot(number: u8, minor: bool) -> Option<u8> {
    (1..=12)
        .contains(&number)
        .then(|| (number + 4) % 12 * 2 + u8::from(minor))
}
