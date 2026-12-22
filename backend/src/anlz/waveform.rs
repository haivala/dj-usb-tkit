//! Waveforms: the data a bundle's waveforms are drawn from, the preview
//! and detail chunks' levels, and a bundle's waveforms carried to another
//! file (transcodes).

use super::*;

/// Waveform data with both amplitude peaks (0-100) and frequency bands (0-5) per bin.
///
/// Frequency band encoding:
///   0 = sub-bass, 1 = bass, 2 = low-mid, 3 = mid, 4 = high-mid, 5 = treble
#[derive(Debug, Clone)]
pub struct WaveformData {
    /// Amplitude peaks per bin, scaled 0-100 (per-track normalized).
    pub peaks: Vec<u8>,
    /// Dominant frequency band per bin, 0-5.
    pub bands: Vec<u8>,
    /// Per-bin low-frequency energy (0-127), shared-reference scaled.
    /// All 3 bands use the same p95 reference so relative balance is preserved.
    /// Used by PWAV and by BPM/key detection.
    pub low_energy: Vec<u8>,
    /// Per-bin mid-frequency energy (0-127), shared-reference scaled.
    pub mid_energy: Vec<u8>,
    /// Per-bin high-frequency energy (0-127), shared-reference scaled.
    pub high_energy: Vec<u8>,
    /// Per-bin low-frequency energy (0-127), independently scaled to full range.
    /// Each band uses its own p95 reference so it fills 0-127.
    /// Used by PWV4 (color preview) where each lane needs full dynamic range.
    pub low_energy_full: Vec<u8>,
    /// Per-bin mid-frequency energy (0-127), independently scaled to full range.
    pub mid_energy_full: Vec<u8>,
    /// Per-bin high-frequency energy (0-127), independently scaled to full range.
    pub high_energy_full: Vec<u8>,
    /// Absolute peak level (the max bin level before normalization).
    /// Used by preview writers (PWAV, PWV2, PWV4) for absolute scaling.
    /// The mono detail writer (PWV3) uses per-track normalized peaks.
    pub peak_level: f32,
    /// What PWV5, PWV6 and PWV7 are drawn from.
    pub three_band: ThreeBandLevels,
}

impl WaveformData {
    pub fn empty() -> Self {
        Self {
            peaks: Vec::new(),
            bands: Vec::new(),
            low_energy: Vec::new(),
            mid_energy: Vec::new(),
            high_energy: Vec::new(),
            low_energy_full: Vec::new(),
            mid_energy_full: Vec::new(),
            high_energy_full: Vec::new(),
            peak_level: 0.0,
            three_band: ThreeBandLevels::default(),
        }
    }

    /// Test fixture: WaveformData from amplitude-only peaks (mid band=3), with
    /// 3-band data derived from the single amplitude using a mid-dominant split.
    #[cfg(test)]
    pub fn from_peaks(peaks: Vec<u8>) -> Self {
        let len = peaks.len();
        // Synthesize plausible 3-band data: most energy in mid, some in high, less in low
        let low_energy: Vec<u8> = peaks
            .iter()
            .map(|&p| ((p as u16 * 40) / 100).min(127) as u8)
            .collect();
        let mid_energy: Vec<u8> = peaks
            .iter()
            .map(|&p| ((p as u16 * 100) / 100).min(127) as u8)
            .collect();
        let high_energy: Vec<u8> = peaks
            .iter()
            .map(|&p| ((p as u16 * 50) / 100).min(127) as u8)
            .collect();
        // For synthetic data, shared and full-range are the same
        let low_energy_full = low_energy.clone();
        let mid_energy_full = mid_energy.clone();
        let high_energy_full = high_energy.clone();
        Self {
            peaks,
            bands: vec![3u8; len],
            low_energy,
            mid_energy,
            high_energy,
            low_energy_full,
            mid_energy_full,
            high_energy_full,
            peak_level: 1.0, // synthetic data assumes normalized
            three_band: ThreeBandLevels::default(),
        }
    }
}

/// Waveform chunks: drawn from the audio, so a transcode's come from its own
/// file.
pub(super) const WAVEFORM_TAGS: [&[u8; 4]; 8] = [
    b"PWAV", b"PWV2", b"PWV3", b"PWV4", b"PWV5", b"PWV6", b"PWV7", b"PWVC",
];
/// Seek index chunks: they describe one file's bytes.
const SEEK_TAGS: [&[u8; 4]; 2] = [b"PVBR", b"PVB2"];

/// One file of a transcode's analysis bundle (`.DAT`, `.EXT` or `.2EX`): the
/// track's own `track_file` with the waveforms and seek index of the
/// transcode's `transcode_file`, and every beat moved `shift_ms` later (the
/// transcode's audio starts that much later). Everything else (cues, song
/// structure, `PPTH`) is kept as the track has it; export applies the cues.
/// `None` when either file doesn't walk cleanly.
pub fn transcode_bundle_file(
    track_file: &[u8],
    transcode_file: &[u8],
    shift_ms: u32,
) -> Option<Vec<u8>> {
    // The waveforms are the transcode's own ([`with_waveform_chunks`]).
    let track_file = with_waveform_chunks(track_file, transcode_file)?;
    let track_chunks = anlz_chunk_ranges(&track_file)?;
    let transcode_chunks = anlz_chunk_ranges(transcode_file)?;
    let transcode_seek: Vec<&[u8]> = transcode_chunks
        .iter()
        .filter(|(tag, _)| SEEK_TAGS.contains(&tag))
        .map(|(_, range)| &transcode_file[range.clone()])
        .collect();
    let track_has_seek = track_chunks.iter().any(|(tag, _)| SEEK_TAGS.contains(&tag));

    let mut out = track_file[..28].to_vec();
    let mut seek_written = false;
    for (index, (tag, range)) in track_chunks.iter().enumerate() {
        let chunk = &track_file[range.clone()];
        if SEEK_TAGS.contains(&tag) {
            if !seek_written {
                transcode_seek.iter().for_each(|c| out.extend_from_slice(c));
                seek_written = true;
            }
        } else if tag == b"PQTZ" {
            out.extend_from_slice(&shifted_pqtz(chunk, shift_ms)?);
        } else if tag == b"PQT2" {
            out.extend_from_slice(&shifted_pqt2(chunk, shift_ms)?);
        } else {
            out.extend_from_slice(chunk);
        }
        // A track file without a seek index (rekordbox writes it after PPTH)
        // still gets the transcode's.
        if index == 0 && !track_has_seek {
            transcode_seek.iter().for_each(|c| out.extend_from_slice(c));
        }
    }
    set_file_len(&mut out);
    Some(out)
}

/// `file` with its waveform chunks replaced by `source`'s chunks of the same
/// tag; every other chunk (beat grid, cues, `PPTH`, seek index, and whatever
/// a player wrote) is kept byte for byte, and a waveform `source` lacks stays
/// as it was. `None` when either file doesn't walk cleanly.
pub(super) fn with_waveform_chunks(file: &[u8], source: &[u8]) -> Option<Vec<u8>> {
    let chunks = anlz_chunk_ranges(file)?;
    let source_chunks = anlz_chunk_ranges(source)?;
    let mut out = file[..28].to_vec();
    for (tag, range) in chunks {
        let replacement = WAVEFORM_TAGS
            .contains(&&tag)
            .then(|| source_chunks.iter().find(|(t, _)| *t == tag))
            .flatten()
            .map(|(_, r)| &source[r.clone()]);
        out.extend_from_slice(replacement.unwrap_or(&file[range]));
    }
    set_file_len(&mut out);
    Some(out)
}

/// The waveform chunks of a bundle's `.DAT`, `.EXT` and `.2EX` (whichever
/// read), to put into the same files of another bundle: the library's onto
/// a stick's (export, the USB repair), or a freshly drawn one's.
pub struct BundleWaveforms([Option<Vec<u8>>; 3]);

impl BundleWaveforms {
    /// The bundle `path` names any member of.
    pub fn read(path: &Path) -> Self {
        Self(ANLZ_BUNDLE_EXTENSIONS.map(|ext| std::fs::read(path.with_extension(ext)).ok()))
    }

    /// `waveform`, laid out as the bundle writer lays it out.
    pub fn drawn(waveform: &WaveformData, duration_ms: u64) -> Self {
        Self([
            Some(build_anlz_dat_file(
                waveform,
                "",
                None,
                duration_ms,
                None,
                &[],
            )),
            Some(build_anlz_ext_file(
                waveform,
                "",
                None,
                duration_ms,
                None,
                &[],
            )),
            Some(build_anlz_2ex_file(waveform, "", duration_ms)),
        ])
    }

    /// `bytes` (file `index` of a bundle: 0 `.DAT`, 1 `.EXT`, 2 `.2EX`) with
    /// these waveforms; as it is when there are none for it or either file
    /// doesn't walk ([`with_waveform_chunks`]).
    pub fn apply(&self, index: usize, bytes: Vec<u8>) -> Vec<u8> {
        self.0[index]
            .as_deref()
            .and_then(|source| with_waveform_chunks(&bytes, source))
            .unwrap_or(bytes)
    }

    /// Puts these waveforms into the bundle at `dat`, keeping everything else
    /// in it; a missing file is skipped. Returns whether a file changed.
    pub fn copy_into(&self, dat: &Path) -> AnlzResult<bool> {
        let mut changed = false;
        let bundle = AnlzBundlePaths::from_dat(dat.to_path_buf());
        for (index, file) in bundle.files().into_iter().enumerate() {
            let Ok(bytes) = std::fs::read(file) else {
                continue;
            };
            let patched = self.apply(index, bytes.clone());
            if patched != bytes {
                atomic_write_bytes(file, &patched)?;
                changed = true;
            }
        }
        Ok(changed)
    }
}

/// The waveform chunks of ANLZ bytes, in file order.
#[cfg(test)]
pub(super) fn waveform_chunks(data: &[u8]) -> Vec<&[u8]> {
    super::anlz_chunks(data)
        .filter(|chunk| WAVEFORM_TAGS.contains(&&chunk.tag))
        .map(|chunk| &data[chunk.range])
        .collect()
}

/// Detail entries past `bins` a `PWV3` needs before
/// [`pwv3_stretched_from_bins`] can tell: each is a bucket holding two
/// entries, and a waveform drawn per entry has about even odds of two equal
/// neighbours, so this many all equal never happens by chance.
const STRETCHED_PWV3_MIN_REPEATS: usize = 256;

/// Whether an `.EXT`'s `PWV3` is a waveform of `bins` bins stretched to its
/// detail length: each entry the same as the first one of its bin
/// (`peaks_to_levels` / `bands_to_levels` pick bin `i * bins / count`), as
/// the USB repairs up to 0.6.6 drew them. rekordbox and this app's analysis
/// draw every entry from its own stretch of audio, so theirs never are.
/// `None` without a `PWV3`, or with too few entries to tell (a track under
/// about 18 s).
pub fn pwv3_stretched_from_bins(ext: &[u8], bins: usize) -> Option<bool> {
    let body = super::anlz_chunks(ext)
        .find(|chunk| &chunk.tag == b"PWV3")
        .map(|chunk| &ext[chunk.range])?;
    let count = read_u32_be_at(body, 16)? as usize;
    let header_len = read_u32_be_at(body, 4)? as usize;
    let entries = body.get(header_len..header_len.checked_add(count)?)?;
    if bins == 0 || count < bins + STRETCHED_PWV3_MIN_REPEATS {
        return None;
    }
    let mut bin_start = 0usize;
    let mut changes = 0usize;
    for (i, value) in entries.iter().enumerate() {
        let bin = i * bins / count;
        if i == 0 || (i - 1) * bins / count != bin {
            if i > 0 && *value != entries[bin_start] {
                changes += 1;
            }
            bin_start = i;
        } else if *value != entries[bin_start] {
            return Some(false);
        }
    }
    // A waveform that hardly changes from bin to bin (silence) is constant
    // over its bins whoever drew it: not told apart.
    (changes >= STRETCHED_PWV3_MIN_CHANGES).then_some(true)
}

/// Bin-to-bin changes a `PWV3` needs before [`pwv3_stretched_from_bins`]
/// counts it as drawn from bins: a near-constant one says nothing.
const STRETCHED_PWV3_MIN_CHANGES: usize = 64;

// ===========================================================================
// PWVC — waveform color settings
// ===========================================================================
//
// len_header = 0x0E (14)
// Content observed: 00 00 00 50 00 5f 00 64 (8 bytes at offsets 12-19)
// Possibly: unknown(2) + 3 × u16 color thresholds

pub(super) fn append_pwvc_chunk(file: &mut Vec<u8>) {
    // 14 - 12 = 2 bytes header content, + 6 bytes payload
    let header: [u8; 2] = [0x00, 0x00];
    let payload: [u8; 6] = [0x00, 0x50, 0x00, 0x5F, 0x00, 0x64];
    append_anlz_chunk(file, b"PWVC", &header, &payload);
}

// ===========================================================================
// Resampling helpers
// ===========================================================================

/// Entries of rekordbox's colour previews, `PWV4` and `PWV6`.
pub(super) const PREVIEW_1200_ENTRIES: usize = 1200;

/// The `PWV4` payload the `.EXT` writer writes for `waveform`: 1,200 entries
/// of six lanes. Also what the track tables' waveform is read from, so the
/// one drawn during analysis is the one the file holds.
pub fn pwv4_payload(waveform: &WaveformData) -> Vec<u8> {
    let preview_count = PREVIEW_1200_ENTRIES;
    let preview_levels =
        peaks_to_absolute_levels(&waveform.peaks, preview_count, waveform.peak_level, 127);
    // Use independently-scaled full-range band data for PWV4.
    // Each band fills 0-127 using its own p95 reference (set in analysis stage).
    let lows = resample_energy(&waveform.low_energy_full, preview_count);
    let mids = resample_energy(&waveform.mid_energy_full, preview_count);
    let highs = resample_energy(&waveform.high_energy_full, preview_count);
    let mut payload = Vec::<u8>::with_capacity(preview_count * 6);
    for i in 0..preview_count {
        let b0 = preview_levels[i];
        // d1: luminance boost — inverse of amplitude, floor 128 (reference pattern)
        let b1 = if b0 == 0 {
            0u8
        } else {
            255u8.saturating_sub(b0).max(128)
        };
        let b2 =
            (((u16::from(lows[i]) + u16::from(mids[i])) * 3 / 4).saturating_sub(12)).min(127) as u8;
        let b3 = lows[i];
        let b4 = mids[i];
        let b5 = highs[i];
        payload.extend_from_slice(&[b0, b1, b2, b3, b4, b5]);
    }
    payload
}

/// Resample peaks (0-100) to height values (0-31) at target count.
pub(super) fn peaks_to_levels(peaks: &[u8], count: usize) -> Vec<u8> {
    if peaks.is_empty() || count == 0 {
        return vec![0u8; count];
    }
    (0..count)
        .map(|i| ((u16::from(nearest(peaks, i, count)) * 31) / 100) as u8)
        .collect::<Vec<_>>()
}

/// Resample peaks to absolute heights (0..=max_height) at target count.
/// Uses only audio-derived absolute peak level per window, no extra gain.
pub(super) fn peaks_to_absolute_levels(
    peaks: &[u8],
    count: usize,
    peak_level: f32,
    max_height: u8,
) -> Vec<u8> {
    if peaks.is_empty() || count == 0 {
        return vec![0u8; count];
    }
    (0..count)
        .map(|i| {
            let (start, end) = resample_window(i, peaks.len(), count);
            let max_abs = peaks[start..end]
                .iter()
                .map(|&v| (v as f32 / 100.0) * peak_level)
                .fold(0.0f32, |acc, v| acc.max(v));
            (max_abs * max_height as f32)
                .round()
                .clamp(0.0, max_height as f32) as u8
        })
        .collect::<Vec<_>>()
}

/// Resample frequency bands to target count (nearest-neighbor), 0-5. The
/// band is the "whiteness" of a `PWAV` / `PWV3` entry (bits 5-7): bass less
/// white, treble whiter, as reference data has it.
pub(super) fn bands_to_levels(bands: &[u8], count: usize) -> Vec<u8> {
    if bands.is_empty() || count == 0 {
        return vec![3u8; count]; // default mid band
    }
    (0..count)
        .map(|i| nearest(bands, i, count).min(5))
        .collect::<Vec<_>>()
}

/// Entry `i` of `count` resampled from non-empty `src` by nearest neighbour.
fn nearest(src: &[u8], i: usize, count: usize) -> u8 {
    src[(i * src.len() / count).min(src.len() - 1)]
}

/// The source entries `[start, end)` that entry `i` of `count` covers when
/// `src_len` entries (at least one) are resampled: never empty.
pub(super) fn resample_window(i: usize, src_len: usize, count: usize) -> (usize, usize) {
    let start = i * src_len / count;
    let mut end = ((i + 1) * src_len) / count;
    if end <= start {
        end = (start + 1).min(src_len);
    }
    (start.min(src_len.saturating_sub(1)), end.min(src_len))
}

/// Resample 3-band energy values (0-127) to target count using transient-preserving
/// window aggregation (upper percentile + max), avoiding nearest-neighbor flattening.
pub(super) fn resample_energy(energy: &[u8], count: usize) -> Vec<u8> {
    if energy.is_empty() || count == 0 {
        return vec![0u8; count];
    }
    (0..count)
        .map(|i| {
            let (start, end) = resample_window(i, energy.len(), count);
            let mut window: Vec<u8> = energy[start..end].to_vec();
            window.sort_unstable();
            let max_v = *window.last().unwrap_or(&0);
            let p85_idx = ((window.len().saturating_sub(1)) as f32 * 0.85).round() as usize;
            let p85 = window[p85_idx.min(window.len().saturating_sub(1))];
            (((u16::from(max_v) * 3) + (u16::from(p85) * 2)) / 5).min(127) as u8
        })
        .collect()
}

/// Compute detail entry count from duration.
///
/// `duration_ms` here is the raw, encoder-delay/padding-*unstripped* duration
/// from `detect_track_duration_ms` (Symphonia `n_frames * samples_per_frame /
/// sample_rate` — the MP3 header's declared frame count, not the gapless-
/// trimmed playable length ffmpeg/mutagen would report). Reference RB exports
/// were verified to use exactly `ceil(that_raw_duration_seconds * 150) + 4`
/// entries — a fixed 4-entry tail pad on top of the raw duration, not a
/// rounding artifact. Using a gapless-trimmed duration instead reproduces
/// deltas of 10-140+ entries per track rather than a flat +4; see
/// `docs/WAVEFORMS.md` "Why + 4" for the full derivation.
pub(super) fn detail_entry_count(duration_ms: u64) -> u32 {
    let duration_secs = duration_ms as f64 / 1000.0;
    ((duration_secs * 150.0).ceil() as u32)
        .saturating_add(4)
        .max(400)
}

// ===========================================================================
// .DAT — PPTH + PVBR + PQTZ + PWAV + PWV2 + PCOB(hot) + PCOB(mem)
// ===========================================================================
//
// PWAV: 400 entries, 1 byte each
//   len_header = 0x14 (20)
//   Offset 12-15: len_preview (u32, = 400)
//   Offset 16-19: unknown (u32, 0x00010000)
//   Each byte: bits 5-7 = whiteness (0-7), bits 0-4 = height (0-31)
//
// PWV2: 100 entries, 1 byte each
//   len_header = 0x14 (20)
//   Offset 12-15: len_preview (u32, = 100)
//   Offset 16-19: unknown (u32, 0x00010000)
//   Each byte: bits 0-3 = height (0-15), bits 4-7 = 0

/// PWAV preview blend weights (normalized by PWAV_BLEND_DENOM):
/// fuse amplitude envelope with low/mid energy envelope for reference-export shape.
pub(super) const PWAV_BLEND_PEAK_WEIGHT: f32 = 1.0;
pub(super) const PWAV_BLEND_LOW_WEIGHT: f32 = 1.2;
pub(super) const PWAV_BLEND_MID_WEIGHT: f32 = 0.6;
pub(super) const PWAV_BLEND_DENOM: f32 =
    PWAV_BLEND_PEAK_WEIGHT + PWAV_BLEND_LOW_WEIGHT + PWAV_BLEND_MID_WEIGHT;
pub(super) const PWAV_BLEND_GAMMA: f32 = 0.85;
pub(super) const PWAV_OUTPUT_GAIN: f32 = 0.85;
/// Reference export profile: max height = 25, mean ≈ 18.4 (not full 31-range).
pub(super) const PWAV_OUTPUT_CAP: f32 = 25.0;

/// The `PWAV` / `PWV2` header: entry count, then 0x00010000 as reference
/// exports have it.
pub(super) fn preview_header(count: usize) -> Vec<u8> {
    [count as u32, 0x0001_0000]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect()
}
