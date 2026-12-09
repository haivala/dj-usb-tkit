//! ANLZ files built and changed: new `.DAT`, `.EXT` and `.2EX` files from
//! a waveform, beat grid and cues, and edits to existing ones.
//!
//! Reference: ANLZ export analysis notes from Deep Symmetry.
//!
//! File structure (matching reference exports):
//! - .DAT: PPTH + PVBR + PQTZ + PWAV(400) + PWV2(100) + PCOB(hot) + PCOB(mem)
//! - .EXT: PPTH + PWV3(detail) + PCOB(hot) + PCOB(mem) + PCO2(hot) + PCO2(mem) + PWV5(color detail) + PWV4(color preview 1200)
//! - .2EX: PPTH + PWV7(3-band detail) + PWV6(3-band preview 1200) + PWVC

use super::*;

// ===========================================================================
// PMAI file header (28 bytes)
// ===========================================================================
//
// Offset  Field       Size  Value
// 0-3     magic       4     "PMAI"
// 4-7     len_header  4     0x0000001C (28)
// 8-11    len_file    4     total file length (updated by append_anlz_chunk)
// 12-15   unknown     4     0x00000001
// 16-19   unknown     4     0x00010000
// 20-23   unknown     4     0x00010000
// 24-27   unknown     4     0x00000000

/// The 28-byte header; on its own, an ANLZ file with no chunks that walks
/// cleanly.
pub fn build_anlz_file_header() -> Vec<u8> {
    let mut out = vec![0u8; 28];
    out[0..4].copy_from_slice(b"PMAI");
    out[4..8].copy_from_slice(&0x0000001Cu32.to_be_bytes());
    out[8..12].copy_from_slice(&28u32.to_be_bytes()); // updated by append_anlz_chunk
    out[12..16].copy_from_slice(&0x00000001u32.to_be_bytes());
    out[16..20].copy_from_slice(&0x00010000u32.to_be_bytes());
    out[20..24].copy_from_slice(&0x00010000u32.to_be_bytes());
    out[24..28].copy_from_slice(&0x00000000u32.to_be_bytes());
    out
}

// ===========================================================================
// Chunk envelope
// ===========================================================================
//
// Every chunk starts with:
//   0-3:  fourcc      (4-byte tag)
//   4-7:  len_header  (header length including tag/len fields)
//   8-11: len_tag     (total tag length = header + payload)
//   12+:  header-specific content + payload

/// One chunk (or a cue list's entry, which has the same envelope) with its
/// tag and both lengths.
pub(super) fn anlz_chunk(tag: &[u8; 4], header: &[u8], payload: &[u8]) -> Vec<u8> {
    let total_len = (12 + header.len() + payload.len()) as u32;
    let header_len = (12 + header.len()) as u32;
    let mut chunk = Vec::with_capacity(total_len as usize);
    chunk.extend_from_slice(tag);
    chunk.extend_from_slice(&header_len.to_be_bytes());
    chunk.extend_from_slice(&total_len.to_be_bytes());
    chunk.extend_from_slice(header);
    chunk.extend_from_slice(payload);
    chunk
}

/// Sets the file length in the `PMAI` header (bytes 8..12) to `file`'s.
pub(super) fn set_file_len(file: &mut [u8]) {
    let file_len = file.len() as u32;
    file[8..12].copy_from_slice(&file_len.to_be_bytes());
}

/// Appends a whole chunk to `file` and updates the file length.
pub(super) fn append_chunk_bytes(file: &mut Vec<u8>, chunk: &[u8]) {
    file.extend_from_slice(chunk);
    set_file_len(file);
}

pub(super) fn append_anlz_chunk(file: &mut Vec<u8>, tag: &[u8; 4], header: &[u8], payload: &[u8]) {
    append_chunk_bytes(file, &anlz_chunk(tag, header, payload));
}

// ===========================================================================
// PPTH — track path (UTF-16BE)
// ===========================================================================
//
// len_header = 0x10 (16)
// Offset 12-15: len_path (4 bytes, length of path data)
// Offset 16+:   path in UTF-16BE with trailing NUL

/// The `PPTH` chunk naming `path`; `None` for an empty path (the library's
/// own bundles have none).
pub(super) fn ppth_chunk(path: &str) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let payload: Vec<u8> = path
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_be_bytes)
        .collect();
    let header = (payload.len() as u32).to_be_bytes();
    Some(anlz_chunk(b"PPTH", &header, &payload))
}

pub(super) fn append_ppth_chunk(file: &mut Vec<u8>, path: &str) {
    if let Some(chunk) = ppth_chunk(path) {
        append_chunk_bytes(file, &chunk);
    }
}

pub(super) fn read_u32_be_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Ensure an existing ANLZ file has exactly one leading PPTH chunk for the
/// exported USB-relative track path.
///
/// Local analysis cache files are deliberately generated without a PPTH path.
/// On export, older players still expect the path embedded in the analysis
/// file, encoded as UTF-16BE just like DJ-software-authored bundles.
pub fn ensure_ppth_chunk(data: &[u8], track_path: &str) -> Vec<u8> {
    if track_path.is_empty() || data.len() < 28 || data.get(0..4) != Some(b"PMAI") {
        return data.to_vec();
    }
    let Some(ppth_chunk) = ppth_chunk(track_path) else {
        return data.to_vec();
    };

    let mut out = Vec::with_capacity(data.len() + ppth_chunk.len());
    out.extend_from_slice(&data[..28]);
    out.extend_from_slice(&ppth_chunk);

    let mut chunks = anlz_chunks(data);
    for chunk in chunks.by_ref() {
        if &chunk.tag != b"PPTH" {
            out.extend_from_slice(&data[chunk.range]);
        }
    }
    // A damaged tail is kept as it is.
    out.extend_from_slice(&data[chunks.end()..]);

    set_file_len(&mut out);
    out
}

/// Post-analysis edits to fold into an already-generated ANLZ file.
///
/// `None` fields leave the corresponding chunks untouched; the walk in
/// [`apply_analysis_edits_to_anlz`] only rebuilds chunk types that already
/// exist in the source file, and never touches `PSSI`, waveform, or `PPTH`.
pub struct AnlzAnalysisEdits<'a> {
    /// `Some` ⇒ rebuild `PQTZ`/`PQT2` with this tempo, even with no explicit
    /// `first_beat_ms` (the existing anchor already in the file is reused —
    /// see `apply_analysis_edits_to_anlz`).
    pub bpm: Option<f64>,
    /// The grid is only rebuilt when this is known: its length is the beat count.
    pub duration_ms: Option<u64>,
    /// `Some` ⇒ rebuild `PQTZ`/`PQT2` with this beat-grid anchor (only when
    /// `bpm` and `duration_ms` are known too).
    pub first_beat_ms: Option<u32>,
    /// `Some` ⇒ rebuild `PCOB`/`PCO2` from this cue list (full replace).
    pub cues: Option<&'a [AnlzCue]>,
}

/// Rewrite the beat-grid (`PQTZ`/`PQT2`) and/or cue (`PCOB`/`PCO2`) chunks of an
/// existing `PMAI` file in place, preserving every other chunk and its order.
///
/// Mirrors [`ensure_ppth_chunk`]'s chunk walk. `PSSI` phrase data is copied
/// verbatim — this app never writes one (it doesn't analyze phrases), so any
/// `PSSI` present came from rekordbox.
///
/// The beat grid is rebuilt only when `edits.bpm` and `edits.duration_ms` are
/// known: with an explicit
/// `edits.first_beat_ms`, or with no explicit anchor — in that second case the
/// anchor already embedded in `data` is reused, so a bpm-only correction (a
/// track re-analyzed to the right tempo but with no confident first-beat, or
/// no cue/first-beat edit at all) still lands on disk instead of silently
/// leaving a stale/default beat grid in place.
pub fn apply_analysis_edits_to_anlz(data: &[u8], edits: &AnlzAnalysisEdits<'_>) -> Vec<u8> {
    if data.len() < 28 || data.get(0..4) != Some(b"PMAI") {
        return data.to_vec();
    }
    // The grid is only rebuilt with a known tempo and length; without them
    // the existing grid chunks are kept as they are.
    let grid = edits
        .duration_ms
        .filter(|_| edits.bpm.is_some_and(|b| b > 0.0))
        .and_then(|duration_ms| {
            let anchor_ms = edits
                .first_beat_ms
                .or_else(|| read_first_beat_from_anlz(data))?;
            let first_beat_ms = normalize_first_beat_ms(anchor_ms, edits.bpm);
            BeatGrid::from_tempo(edits.bpm, duration_ms, first_beat_ms)
        });
    if grid.is_none() && edits.cues.is_none() {
        return data.to_vec();
    }

    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[..28]);

    let mut chunks = anlz_chunks(data);
    for chunk in chunks.by_ref() {
        let cue_list = || Some((edits.cues?, read_u32_be_at(data, chunk.range.start + 12)?));
        let replacement = match &chunk.tag {
            b"PQTZ" => grid.as_ref().map(pqtz_chunk),
            b"PQT2" => grid.as_ref().and_then(pqt2_chunk),
            b"PCOB" => cue_list().map(|(cues, cue_type)| pcob_chunk(cue_type, cues)),
            b"PCO2" => cue_list().map(|(cues, cue_type)| pco2_chunk(cue_type, cues)),
            _ => None,
        };
        out.extend_from_slice(replacement.as_deref().unwrap_or(&data[chunk.range]));
    }
    // A damaged tail is kept as it is.
    out.extend_from_slice(&data[chunks.end()..]);

    set_file_len(&mut out);
    out
}

/// The track path in an ANLZ file's `PPTH` chunk, if it has one.
pub fn ppth_path_from_anlz(data: &[u8]) -> Option<String> {
    let chunk = anlz_chunks(data).find(|chunk| &chunk.tag == b"PPTH")?;
    let payload = &data[chunk.body];
    if !payload.len().is_multiple_of(2) {
        return None;
    }
    let mut units = payload
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_be_bytes(*chunk))
        .collect::<Vec<_>>();
    if units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16(&units).ok()
}

pub fn build_anlz_dat_file(
    waveform: &WaveformData,
    track_path: &str,
    bpm: Option<f64>,
    duration_ms: u64,
    first_beat_ms_override: Option<u32>,
    cues: &[AnlzCue],
) -> Vec<u8> {
    let mut file = build_anlz_file_header();
    let grid = new_bundle_grid(waveform, bpm, duration_ms, first_beat_ms_override);

    // 1. PPTH
    append_ppth_chunk(&mut file, track_path);

    // 2. PVBR — MP3 seek index, left empty (see append_pvbr_chunk)
    append_pvbr_chunk(&mut file);

    // 3. PQTZ — beat grid
    if let Some(grid) = &grid {
        append_chunk_bytes(&mut file, &pqtz_chunk(grid));
    }

    // 4. PWAV — 400-entry waveform preview (absolute scaling, full 5-bit headroom)
    {
        let count = 400usize;
        let header = preview_header(count);
        let levels = peaks_to_absolute_levels(&waveform.peaks, count, waveform.peak_level, 31);
        let to_height = |energy: &[u8]| -> Vec<u8> {
            resample_energy(energy, count)
                .into_iter()
                .map(|v| ((v as f32) * 31.0 / 127.0).round().clamp(0.0, 31.0) as u8)
                .collect()
        };
        let low_preview = to_height(&waveform.low_energy);
        let mid_preview = to_height(&waveform.mid_energy);
        let freq_bands = bands_to_levels(&waveform.bands, count);
        let payload: Vec<u8> = levels
            .iter()
            .zip(low_preview.iter())
            .zip(mid_preview.iter())
            .zip(freq_bands.iter())
            .map(|(((&height, &low), &mid), &band)| {
                let blended = ((height as f32 * PWAV_BLEND_PEAK_WEIGHT)
                    + (low as f32 * PWAV_BLEND_LOW_WEIGHT)
                    + (mid as f32 * PWAV_BLEND_MID_WEIGHT))
                    / PWAV_BLEND_DENOM;
                let h = ((blended.clamp(0.0, 31.0) / 31.0).powf(PWAV_BLEND_GAMMA) * 31.0)
                    .round()
                    .mul_add(PWAV_OUTPUT_GAIN, PWAV_OUTPUT_OFFSET)
                    .clamp(0.0, PWAV_OUTPUT_CAP) as u8;
                (band << 5) | (h & 0x1F)
            })
            .collect();
        append_anlz_chunk(&mut file, b"PWAV", &header, &payload);
    }

    // 5. PWV2 — 100-entry tiny waveform preview (absolute scaling, cap 15)
    {
        let count = 100usize;
        let payload = peaks_to_absolute_levels(&waveform.peaks, count, waveform.peak_level, 15);
        append_anlz_chunk(&mut file, b"PWV2", &preview_header(count), &payload);
    }

    // 6. PCOB — hot cue list (type=1)
    append_chunk_bytes(&mut file, &pcob_chunk(1, cues));

    // 7. PCOB — memory point list (type=0)
    append_chunk_bytes(&mut file, &pcob_chunk(0, cues));

    file
}

// ===========================================================================
// .EXT — PPTH + PWV3 + PCOB(hot) + PCOB(mem) + PCO2(hot) + PCO2(mem) + PQT2 + PWV5 + PWV4
// ===========================================================================
//
// PWV3: detail waveform, 1 byte per entry
//   len_header = 0x18 (24)
//   Offset 12-15: len_entry_bytes (u32, = 1)
//   Offset 16-19: len_entries (u32)
//   Offset 20-23: unknown (u32, observed 0x00960000)
//   Each byte: bits 5-7 = whiteness (reference: always 7), bits 0-4 = height (0-31)
//   Entry count = duration_seconds × 150
//
// PWV5: color detail waveform, 2 bytes per entry (BE u16)
//   len_header = 0x18 (24)
//   Offset 12-15: len_entry_bytes (u32, = 2)
//   Offset 16-19: len_entries (u32)
//   Offset 20-23: unknown (u32, observed 0x00960305)
//   Bit layout: R(3) | G(3) | B(3) | Height(5) | unused(2)
//   Entry count = same as PWV3
//
// PWV4: color preview waveform, 6 bytes per entry
//   len_header = 0x18 (24)
//   Offset 12-15: len_entry_bytes (u32, = 6)
//   Offset 16-19: len_entries (u32, = 1200)
//   Offset 20-23: unknown (u32, observed 0x00000000)

pub fn build_anlz_ext_file(
    waveform: &WaveformData,
    track_path: &str,
    bpm: Option<f64>,
    duration_ms: u64,
    first_beat_ms_override: Option<u32>,
    cues: &[AnlzCue],
) -> Vec<u8> {
    let mut file = build_anlz_file_header();
    let grid = new_bundle_grid(waveform, bpm, duration_ms, first_beat_ms_override);

    let detail_count = detail_entry_count(duration_ms);
    let detail_header = |entry_bytes: u32, unknown: u32| {
        [entry_bytes, detail_count, unknown]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect::<Vec<u8>>()
    };
    let levels = peaks_to_levels(&waveform.peaks, detail_count as usize);

    // 1. PPTH
    append_ppth_chunk(&mut file, track_path);

    // 2. PWV3 — mono detail waveform (1 byte per entry)
    {
        let freq_bands = bands_to_levels(&waveform.bands, detail_count as usize);
        let payload: Vec<u8> = levels
            .iter()
            .zip(freq_bands.iter())
            .map(|(&height, &band)| (band << 5) | (height & 0x1F))
            .collect();
        append_anlz_chunk(&mut file, b"PWV3", &detail_header(1, 0x00960000), &payload);
    }

    // 3-6. PCOB hot and memory lists, then PCO2 (extended) the same
    for chunk in [
        pcob_chunk(1, cues),
        pcob_chunk(0, cues),
        pco2_chunk(1, cues),
        pco2_chunk(0, cues),
    ] {
        append_chunk_bytes(&mut file, &chunk);
    }

    // 7. PQT2 — extended beat grid
    if let Some(chunk) = grid.as_ref().and_then(pqt2_chunk) {
        append_chunk_bytes(&mut file, &chunk);
    }

    // 8. PWV5 — color detail waveform (2 bytes per entry)
    {
        let lows = resample_energy(&waveform.low_energy, detail_count as usize);
        let mids = resample_energy(&waveform.mid_energy, detail_count as usize);
        let highs = resample_energy(&waveform.high_energy, detail_count as usize);
        let mut payload = Vec::<u8>::with_capacity((detail_count * 2) as usize);
        for (((&height, &low), &mid), &high) in levels
            .iter()
            .zip(lows.iter())
            .zip(mids.iter())
            .zip(highs.iter())
        {
            let low_half = u16::from(low) / 2;
            let mid_contrast = u16::from(mid).saturating_sub(low_half);
            let high_contrast = u16::from(high).saturating_sub(low_half);
            let r3 = u16::from((u16::from(low) / 8).saturating_sub(3).min(7) as u8);
            let g3 = u16::from(((mid_contrast / 12) + 3).min(7) as u8);
            let b3 = u16::from(((high_contrast / 4) + 5).min(7) as u8);
            let h5 = u16::from((((u16::from(height) * 22) / 25).saturating_sub(4)).min(31) as u8);
            let packed: u16 = (r3 << 13) | (g3 << 10) | (b3 << 7) | (h5 << 2);
            payload.extend_from_slice(&packed.to_be_bytes());
        }
        append_anlz_chunk(&mut file, b"PWV5", &detail_header(2, 0x00960305), &payload);
    }

    // 9. PWV4 — color preview waveform (6 bytes per entry, 1200 entries)
    // NXS2-style six-lane preview payload (per dysentery#9):
    //   d0 = absolute amplitude (0-127)
    //   d1 = luminance boost factor (colors *= d1/127); reference profile: d0+d1 ≈ 255
    //   d2 = inverse intensity for blue/mono waveform (0-127)
    //   d3 = red channel / low frequency (0-127)
    //   d4 = green channel / mid frequency (0-127)
    //   d5 = blue channel + front waveform height (0-127)
    {
        let mut header = Vec::<u8>::new();
        header.extend_from_slice(&6u32.to_be_bytes()); // len_entry_bytes
        header.extend_from_slice(&(PREVIEW_1200_ENTRIES as u32).to_be_bytes());
        header.extend_from_slice(&0u32.to_be_bytes());
        append_anlz_chunk(&mut file, b"PWV4", &header, &pwv4_payload(waveform));
    }

    file
}

// ===========================================================================
// .2EX — PPTH + PWV7 + PWV6 + PWVC
// ===========================================================================
//
// PWV7: 3-band detail waveform, 3 bytes per entry
//   len_header = 0x18 (24)
//   Offset 12-15: len_entry_bytes (u32, = 3)
//   Offset 16-19: len_entries (u32)
//   Offset 20-23: unknown (u32, observed 0x00960000)
//   Each entry: [mid_height, high_height, low_height]
//   Entry count = duration_seconds × 150
//
// PWV6: 3-band preview waveform, 3 bytes per entry
//   len_header = 0x14 (20)
//   Offset 12-15: len_entry_bytes (u32, = 3)
//   Offset 16-19: len_entries (u32, = 1200)
//   Each entry: [mid_height, high_height, low_height]
//   Display: stacked vertically — lows (dark blue) + mids (amber) + highs (white)

pub fn build_anlz_2ex_file(waveform: &WaveformData, track_path: &str, duration_ms: u64) -> Vec<u8> {
    let mut file = build_anlz_file_header();

    let detail_count = detail_entry_count(duration_ms);

    // 1. PPTH
    append_ppth_chunk(&mut file, track_path);

    // 2. PWV7 — 3-band detail waveform (3 bytes per entry)
    //    Lane order: [mid, high, low]
    {
        let mids = resample_energy(&waveform.mid_energy, detail_count as usize);
        let highs = resample_energy(&waveform.high_energy, detail_count as usize);
        let lows = resample_energy(&waveform.low_energy, detail_count as usize);
        let mut header = Vec::<u8>::new();
        header.extend_from_slice(&3u32.to_be_bytes()); // len_entry_bytes
        header.extend_from_slice(&detail_count.to_be_bytes());
        header.extend_from_slice(&0x00960000u32.to_be_bytes());
        let mut payload = Vec::<u8>::with_capacity((detail_count * 3) as usize);
        for i in 0..detail_count as usize {
            let low = (((u16::from(lows[i]) * 5) + u16::from(mids[i])) / 8 + 3).min(127) as u8;
            let mid = (((u16::from(mids[i]) * 10) + u16::from(highs[i])) / 16 + 3).min(127) as u8;
            let high = (((u16::from(highs[i]) * 5) / 4) + (u16::from(lows[i]) / 8))
                .saturating_sub(u16::from(mids[i]) / 8 + 13)
                .min(127) as u8;
            payload.extend_from_slice(&[mid, high, low]);
        }
        append_anlz_chunk(&mut file, b"PWV7", &header, &payload);
    }

    // 3. PWV6 — 3-band preview waveform (3 bytes per entry, 1200 entries)
    //    Lane order: [mid, high, low]
    //    Note: PWV6 has len_header=0x14 (20), no unknown field at offset 20-23
    {
        let preview_count = PREVIEW_1200_ENTRIES;
        let mids = resample_energy(&waveform.mid_energy, preview_count);
        let highs = resample_energy(&waveform.high_energy, preview_count);
        let lows = resample_energy(&waveform.low_energy, preview_count);
        let mut header = Vec::<u8>::new();
        header.extend_from_slice(&3u32.to_be_bytes()); // len_entry_bytes
        header.extend_from_slice(&(preview_count as u32).to_be_bytes());
        // No unknown field — header is only 8 bytes (total header_len = 20)
        let mut payload = Vec::<u8>::with_capacity(preview_count * 3);
        for i in 0..preview_count {
            let low = (u16::from(lows[i]) / 2).saturating_sub(1).min(127) as u8;
            let mid = (((u16::from(mids[i]) * 11) + u16::from(highs[i])) / 32)
                .saturating_add(4)
                .min(127) as u8;
            let high = ((u16::from(highs[i]) * 3) / 4).saturating_sub(1).min(127) as u8;
            payload.extend_from_slice(&[mid, high, low]);
        }
        append_anlz_chunk(&mut file, b"PWV6", &header, &payload);
    }

    // 4. PWVC — waveform color settings
    append_pwvc_chunk(&mut file);

    file
}
