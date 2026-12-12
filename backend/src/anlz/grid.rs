//! Beat grids: `PQTZ` (`.DAT`) and `PQT2` (`.EXT`) built, read, moved
//! and upgraded, and the first beat estimated from a waveform.

use super::*;

// PQT2 — extended beat grid (`.EXT`), as rekordbox writes it (checked against
// 1525 rekordbox bundles):
//
// len_header = 0x38 (56)
// Offset 12-15: 0
// Offset 16-19: 0x01000002
// Offset 20-23: 0
// Offset 24-31: first beat (beat_number u16, tempo u16, time_ms u32), as in PQTZ
// Offset 32-39: last beat, same layout
// Offset 40-43: beat count (= PQTZ's)
// Offset 44-47: checksum: Σ of beat_number + tempo + time_ms over every PQTZ beat
// Offset 48-55: 0
// Offset 56+:   one u16 per beat: the beat time's microseconds (0-999); PQTZ
//               holds the floored milliseconds of the same time.
//
// Before 0.3.7 the app wrote the checksum as 0 and `(i % 4, 0)` as the body.

/// The `PQT2` chunk of `grid`; `None` for a grid without beats.
pub(super) fn pqt2_chunk(grid: &BeatGrid) -> Option<Vec<u8>> {
    let beats: Vec<GridBeat> = grid.beats().collect();
    let (first, last) = (beats.first()?, beats.last()?);
    let mut header = Vec::<u8>::with_capacity(44);
    header.extend_from_slice(&0u32.to_be_bytes());
    header.extend_from_slice(&0x01000002u32.to_be_bytes());
    header.extend_from_slice(&0u32.to_be_bytes());
    for beat in [first, last] {
        header.extend_from_slice(&beat.entry());
    }
    header.extend_from_slice(&grid.num_beats.to_be_bytes());
    header.extend_from_slice(&beat_grid_checksum(beats.iter().map(GridBeat::fields)).to_be_bytes());
    header.extend_from_slice(&[0u8; 8]);

    let payload: Vec<u8> = beats
        .iter()
        .flat_map(|beat| beat.micros.to_be_bytes())
        .collect();
    Some(anlz_chunk(b"PQT2", &header, &payload))
}

/// A constant-tempo beat grid: the one source of the `PQTZ` and `PQT2`
/// chunks, so the two always describe the same beats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatGrid {
    /// Position in the bar (1-4) of the first beat.
    pub(super) first_beat_number: u16,
    pub(super) tempo_x100: u16,
    pub(super) first_us: u64,
    pub(super) interval_us: f64,
    pub(super) num_beats: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GridBeat {
    number: u16,
    tempo_x100: u16,
    time_ms: u32,
    /// The microseconds below `time_ms` (0-999).
    micros: u16,
}

impl GridBeat {
    /// (beat number, tempo, time ms), as [`pqtz_beats`] reads them.
    fn fields(&self) -> (u16, u16, u32) {
        (self.number, self.tempo_x100, self.time_ms)
    }

    /// The 8-byte `PQTZ` entry (also `PQT2`'s first/last beat).
    fn entry(&self) -> [u8; 8] {
        let mut entry = [0u8; 8];
        entry[0..2].copy_from_slice(&self.number.to_be_bytes());
        entry[2..4].copy_from_slice(&self.tempo_x100.to_be_bytes());
        entry[4..8].copy_from_slice(&self.time_ms.to_be_bytes());
        entry
    }
}

impl BeatGrid {
    /// The grid analysis and export write; `None` without a known tempo
    /// (never a made-up grid).
    pub(super) fn from_tempo(
        bpm: Option<f64>,
        duration_ms: u64,
        first_beat_ms: u32,
    ) -> Option<Self> {
        let bpm = bpm.filter(|b| *b > 0.0)?;
        let interval_ms = 60_000.0 / bpm;
        let num_beats = compute_num_beats(duration_ms as f64, interval_ms, first_beat_ms);
        (num_beats > 0).then_some(Self {
            first_beat_number: 1,
            tempo_x100: (bpm * 100.0).round() as u16,
            first_us: u64::from(first_beat_ms) * 1000,
            interval_us: interval_ms * 1000.0,
            num_beats,
        })
    }

    fn beats(&self) -> impl Iterator<Item = GridBeat> + '_ {
        (0..self.num_beats).map(move |i| {
            let time_us = self.first_us + (f64::from(i) * self.interval_us).round() as u64;
            GridBeat {
                number: ((u32::from(self.first_beat_number) - 1 + i) % 4 + 1) as u16,
                tempo_x100: self.tempo_x100,
                time_ms: (time_us / 1000) as u32,
                micros: (time_us % 1000) as u16,
            }
        })
    }
}

/// `PQT2`'s checksum: the sum of every beat's number, tempo and time.
fn beat_grid_checksum(beats: impl IntoIterator<Item = (u16, u16, u32)>) -> u32 {
    beats.into_iter().fold(0u32, |sum, (number, tempo, time)| {
        sum.wrapping_add(u32::from(number))
            .wrapping_add(u32::from(tempo))
            .wrapping_add(time)
    })
}

/// The `PQTZ` beats of a `.DAT` as (beat_number, tempo, time_ms).
pub fn pqtz_beats(dat: &[u8]) -> Option<Vec<(u16, u16, u32)>> {
    let (_, range) = anlz_chunk_ranges(dat)?
        .into_iter()
        .find(|(tag, range)| tag == b"PQTZ" && range.len() >= 24)?;
    let header_len = read_u32_be_at(dat, range.start + 4)? as usize;
    let body = dat.get(range.start + header_len..range.end)?;
    Some(body.as_chunks::<8>().0.iter().map(grid_entry).collect())
}

/// One 8-byte beat entry, as `PQTZ` lists them and `PQT2`'s header holds its
/// first and last beat: (beat_number, tempo, time_ms).
fn grid_entry(e: &[u8; 8]) -> (u16, u16, u32) {
    (
        u16::from_be_bytes([e[0], e[1]]),
        u16::from_be_bytes([e[2], e[3]]),
        u32::from_be_bytes([e[4], e[5], e[6], e[7]]),
    )
}

/// Whether an `.EXT`'s `PQT2` checksum matches its `.DAT`'s `PQTZ` beats;
/// `None` when either chunk is missing or a file doesn't walk cleanly.
/// rekordbox's own bundles always match.
pub(super) fn pqt2_checksum_ok(dat: &[u8], ext: &[u8]) -> Option<bool> {
    let beats = pqtz_beats(dat)?;
    let (_, range) = anlz_chunk_ranges(ext)?
        .into_iter()
        .find(|(tag, range)| tag == b"PQT2" && range.len() >= 56)?;
    Some(read_u32_be_at(ext, range.start + 44)? == beat_grid_checksum(beats))
}

/// The constant-tempo grid a `.DAT`'s `PQTZ` describes, to rewrite it (and
/// `PQT2`) in rekordbox's format. `None` unless every beat has the same
/// tempo, the beat numbers cycle through the bar, and every beat lies within
/// 1 ms of the regenerated one -- a grid this app could have written.
pub(super) fn beat_grid_from_pqtz(dat: &[u8]) -> Option<BeatGrid> {
    let beats = pqtz_beats(dat)?;
    let &(first_number, tempo_x100, first_ms) = beats.first()?;
    let &(_, _, last_ms) = beats.last()?;
    if tempo_x100 == 0 || !(1..=4).contains(&first_number) {
        return None;
    }
    let base = BeatGrid {
        first_beat_number: first_number,
        tempo_x100,
        first_us: u64::from(first_ms) * 1000,
        interval_us: 6_000_000_000.0 / f64::from(tempo_x100),
        num_beats: u32::try_from(beats.len()).ok()?,
    };
    let fits = |grid: &BeatGrid| {
        grid.beats()
            .zip(&beats)
            .all(|(new, &(number, tempo, time))| {
                new.number == number && new.tempo_x100 == tempo && new.time_ms.abs_diff(time) <= 1
            })
    };
    // The tempo field is rounded to 0.01 BPM; when the beats don't follow it
    // exactly, keep their own spacing instead.
    let measured = (beats.len() > 1).then(|| BeatGrid {
        interval_us: f64::from(last_ms - first_ms) * 1000.0 / (beats.len() - 1) as f64,
        ..base
    });
    [Some(base), measured].into_iter().flatten().find(fits)
}

/// What [`upgrade_bundle_beat_grid`] did with a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridUpgrade {
    Rewritten,
    /// Already in rekordbox's format (or no beat grid at all).
    AlreadyCurrent,
    /// In the old format, but not one constant-tempo grid this app could have
    /// written; left as it is.
    NotRebuildable,
}

/// Rewrite a bundle's `PQTZ` (`.DAT`) and `PQT2` (sibling `.EXT`) in
/// rekordbox's format when either is in the pre-0.3.7 one, from the grid the
/// `.DAT` already holds. Safe to call again: a current bundle is left alone.
/// Shared by the USB repair "Fix Beat Grid" and the cache migration.
pub fn upgrade_bundle_beat_grid(dat_path: &Path) -> AnlzResult<GridUpgrade> {
    let dat = std::fs::read(dat_path)?;
    let ext_path = dat_path.with_extension("EXT");
    let ext = match std::fs::read(&ext_path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    let old_format = has_misplaced_pqtz_header(&dat)
        || ext
            .as_ref()
            .is_some_and(|ext| pqt2_checksum_ok(&dat, ext) == Some(false));
    if !old_format {
        return Ok(GridUpgrade::AlreadyCurrent);
    }
    let Some(grid) = beat_grid_from_pqtz(&dat) else {
        return Ok(GridUpgrade::NotRebuildable);
    };
    if let Some(patched) = with_beat_grid(&dat, &grid) {
        atomic_write_bytes(dat_path, &patched)?;
    }
    if let Some(ext) = ext
        && let Some(patched) = with_beat_grid(&ext, &grid)
    {
        atomic_write_bytes(&ext_path, &patched)?;
    }
    Ok(GridUpgrade::Rewritten)
}

/// `data` with its `PQTZ` and `PQT2` (whichever it has) rebuilt from `grid`;
/// every other chunk is kept byte for byte. `None` when the file doesn't walk
/// cleanly or has neither chunk.
pub(super) fn with_beat_grid(data: &[u8], grid: &BeatGrid) -> Option<Vec<u8>> {
    let chunks = anlz_chunk_ranges(data)?;
    if !chunks
        .iter()
        .any(|(tag, _)| tag == b"PQTZ" || tag == b"PQT2")
    {
        return None;
    }
    let mut out = data[..28].to_vec();
    for (tag, range) in chunks {
        match &tag {
            b"PQTZ" => out.extend_from_slice(&pqtz_chunk(grid)),
            b"PQT2" => out.extend(pqt2_chunk(grid).unwrap_or_default()),
            _ => out.extend_from_slice(&data[range]),
        }
    }
    set_file_len(&mut out);
    Some(out)
}

/// A `PQTZ` chunk with every beat `shift_ms` later.
pub(super) fn shifted_pqtz(chunk: &[u8], shift_ms: u32) -> Option<Vec<u8>> {
    let mut out = chunk.to_vec();
    let header_len = read_u32_be_at(chunk, 4)? as usize;
    let mut pos = header_len;
    while pos + 8 <= out.len() {
        let time = read_u32_be_at(&out, pos + 4)?.checked_add(shift_ms)?;
        out[pos + 4..pos + 8].copy_from_slice(&time.to_be_bytes());
        pos += 8;
    }
    Some(out)
}

/// A `PQT2` chunk with every beat `shift_ms` later: its first and last beat
/// times and the checksum (which sums every beat time) move; the per-beat
/// microseconds don't.
pub(super) fn shifted_pqt2(chunk: &[u8], shift_ms: u32) -> Option<Vec<u8>> {
    if chunk.len() < 56 {
        return Some(chunk.to_vec());
    }
    let mut out = chunk.to_vec();
    for at in [28, 36] {
        let time = read_u32_be_at(&out, at)?.checked_add(shift_ms)?;
        out[at..at + 4].copy_from_slice(&time.to_be_bytes());
    }
    let beats = read_u32_be_at(&out, 40)?;
    let checksum = read_u32_be_at(&out, 44)?.wrapping_add(beats.wrapping_mul(shift_ms));
    out[44..48].copy_from_slice(&checksum.to_be_bytes());
    Some(out)
}

pub(super) fn normalize_first_beat_ms(first_beat_ms: u32, bpm: Option<f64>) -> u32 {
    let Some(bpm_val) = bpm.filter(|b| *b > 0.0) else {
        return first_beat_ms;
    };
    let interval_ms = 60_000.0 / bpm_val;
    if !interval_ms.is_finite() || interval_ms <= 1.0 {
        return 0;
    }
    let wrapped = (first_beat_ms as f64) % interval_ms;
    wrapped.round().max(0.0) as u32
}

// ===========================================================================
// PQTZ — beat grid
// ===========================================================================
//
// len_header = 0x18 (24)
// Offset 12-15: unknown1 (4 bytes, 0)
// Offset 16-19: unknown2 (4 bytes, 0x00080000 in every rekordbox export)
// Offset 20-23: len_beats (4 bytes)
// Offset 24+:   beat entries (8 bytes each)
//
// Before 0.3.7 the app wrote unknown2 two bytes early (offsets 14-17). The
// USB repair "Fix Beat Grid" rewrites such grids on the stick
// ([`with_beat_grid`]).
//
// Beat entry:
//   0-1: beat_number (u16, 1-4 position in measure)
//   2-3: tempo       (u16, BPM × 100)
//   4-7: time        (u32, milliseconds)

pub(super) const PQTZ_UNKNOWN2: u32 = 0x0008_0000;
/// Chunk bytes 12-19 as the app wrote them before 0.3.7 (unknown2 two bytes
/// early).
pub(super) const PQTZ_HEADER_MISPLACED: [u8; 8] = [0, 0, 0, 0x08, 0, 0, 0, 0];

/// Whether a `.DAT`'s `PQTZ` header has the pre-0.3.7 misplaced layout.
/// Works on [`read_anlz_chunks`]'s result too, which keeps `PQTZ` whole.
pub fn has_misplaced_pqtz_header(dat: &[u8]) -> bool {
    anlz_chunks(dat)
        .find(|chunk| &chunk.tag == b"PQTZ")
        .is_some_and(|chunk| {
            chunk.body.start - chunk.range.start == 24
                && dat.get(chunk.range.start + 12..chunk.range.start + 20)
                    == Some(&PQTZ_HEADER_MISPLACED[..])
        })
}

pub(super) fn pqtz_chunk(grid: &BeatGrid) -> Vec<u8> {
    // Header content: 12 bytes (offsets 12-23 in chunk)
    let mut header = vec![0u8; 12];
    // [0..4] = unknown1 = 0
    header[4..8].copy_from_slice(&PQTZ_UNKNOWN2.to_be_bytes());
    header[8..12].copy_from_slice(&grid.num_beats.to_be_bytes());

    let payload: Vec<u8> = grid.beats().flat_map(|beat| beat.entry()).collect();
    anlz_chunk(b"PQTZ", &header, &payload)
}

/// The grid a new bundle gets: from `first_beat_ms`, else from one estimated
/// from the waveform; `None` without a tempo.
pub(super) fn new_bundle_grid(
    waveform: &WaveformData,
    bpm: Option<f64>,
    duration_ms: u64,
    first_beat_ms: Option<u32>,
) -> Option<BeatGrid> {
    let raw = first_beat_ms.unwrap_or_else(|| estimate_first_beat_ms(waveform, bpm, duration_ms));
    BeatGrid::from_tempo(bpm, duration_ms, normalize_first_beat_ms(raw, bpm))
}

pub(super) fn estimate_first_beat_ms(
    waveform: &WaveformData,
    bpm: Option<f64>,
    duration_ms: u64,
) -> u32 {
    let Some(bpm_val) = bpm.filter(|b| *b > 0.0) else {
        return 0;
    };
    let dur_ms = duration_ms as f64;
    if waveform.peaks.is_empty() || dur_ms <= 0.0 {
        return 0;
    }
    let interval = 60_000.0 / bpm_val;
    if interval <= 1.0 {
        return 0;
    }
    let bins = waveform.peaks.len();
    let step = (interval / 96.0).max(1.0);
    let tol = interval * 0.22;
    // The amplitude, and each band drawn over the same bins.
    let series: Vec<Vec<f64>> = [
        &waveform.peaks,
        &waveform.low_energy,
        &waveform.mid_energy,
        &waveform.high_energy,
    ]
    .into_iter()
    .filter(|values| values.len() == bins)
    .map(|values| values.iter().map(|&v| v as f64).collect())
    .collect();

    // Each series weighs by its spread.
    let salience = |series: &[f64]| -> f64 {
        let mean = series.iter().sum::<f64>() / series.len() as f64;
        let var = series
            .iter()
            .map(|v| {
                let d = *v - mean;
                d * d
            })
            .sum::<f64>()
            / series.len() as f64;
        var.sqrt()
    };

    let mut weights: Vec<(&[f64], f64)> = series
        .iter()
        .map(|values| (values.as_slice(), salience(values)))
        .collect();
    let total_w = weights.iter().map(|(_, w)| *w).sum::<f64>().max(1.0);
    for (_, w) in &mut weights {
        *w /= total_w;
    }

    let mut scored = Vec::<(f64, f64)>::new();
    let mut best_score = f64::MIN;
    let mut phase = 0.0f64;
    while phase < interval {
        let mut combined = 0.0f64;
        for (series, weight) in &weights {
            let mut score = 0.0f64;
            for (i, amp) in series.iter().enumerate() {
                if *amp <= 0.0 {
                    continue;
                }
                let t = (i as f64 * dur_ms) / bins as f64;
                let mut m = (t - phase) % interval;
                if m < 0.0 {
                    m += interval;
                }
                let dist = m.min(interval - m);
                if dist <= tol {
                    let proximity = 1.0 - (dist / tol);
                    score += amp * proximity;
                }
            }
            combined += score * *weight;
        }
        if combined > best_score {
            best_score = combined;
        }
        scored.push((phase, combined));
        phase += step;
    }
    // Bias to the earliest near-optimal phase so we do not pick a later
    // equivalent beat (phases are scored in rising order).
    let near_best = best_score * 0.98;
    let min_first_phase = (interval * 0.08).max(step);
    let near_best_phases: Vec<f64> = scored
        .iter()
        .filter(|(_, score)| *score >= near_best)
        .map(|(phase, _)| *phase)
        .collect();
    let mut chosen = near_best_phases
        .iter()
        .find(|phase| **phase >= min_first_phase)
        .or_else(|| near_best_phases.iter().find(|phase| **phase > 0.0))
        .copied()
        .unwrap_or(0.0);
    if chosen > 0.0 && chosen < interval {
        chosen = chosen.min(interval - chosen);
    }
    chosen.round().max(0.0) as u32
}

pub(super) fn compute_num_beats(
    duration_ms: f64,
    beat_interval_ms: f64,
    first_beat_ms: u32,
) -> u32 {
    if beat_interval_ms <= 0.0 || duration_ms <= 0.0 {
        return 1;
    }
    let first = first_beat_ms as f64;
    let base = if duration_ms > first {
        ((duration_ms - first) / beat_interval_ms).floor() as u32 + 1
    } else {
        1
    };
    // Reference-style behavior: when phase lands very early in the beat period, include
    // one trailing beat marker at the end of the grid.
    if first_beat_ms > 0 && first <= beat_interval_ms * 0.20 {
        base.saturating_add(1)
    } else {
        base
    }
}

/// Read the beat-grid anchor (time of the first beat, ms) from an ANLZ file's
/// `PQTZ` (or `PQT2`) chunk. Used on USB re-import to seed `tracks.first_beat_ms`.
pub fn read_first_beat_from_anlz(data: &[u8]) -> Option<u32> {
    first_grid_beat(data).map(|(_, time_ms)| time_ms)
}

/// The lowest and highest tempo (BPM) of an `.EXT`/`.DAT`'s `PQTZ` when the
/// tempo changes within the track, as rekordbox's dynamic grids have it.
/// `None` for a constant grid, no grid, or a change too small to show (under
/// 0.01 BPM), where `bpm` alone describes the track.
pub fn bpm_range_from_anlz(data: &[u8]) -> Option<(f64, f64)> {
    let tempos: Vec<f64> = pqtz_beats(data)?
        .into_iter()
        .map(|(_, tempo, _)| f64::from(tempo) / 100.0)
        .filter(|tempo| *tempo > 0.0)
        .collect();
    if tempos.len() < 2 {
        return None;
    }
    let (min, max) = (
        tempos.iter().copied().fold(f64::MAX, f64::min),
        tempos.iter().copied().fold(f64::MIN, f64::max),
    );
    (max - min >= 0.01).then_some((min, max))
}

/// The first beat's (tempo × 100, time ms) in the file's first `PQTZ` (its
/// first entry) or `PQT2` (the first beat in its header, chunk offsets
/// 24..32), whichever has one first.
fn first_grid_beat(data: &[u8]) -> Option<(u16, u32)> {
    anlz_chunks(data).find_map(|chunk| {
        let entry = match &chunk.tag {
            b"PQTZ" => data[chunk.body].get(..8)?,
            // A header too short for the first beat would have it read from
            // the payload.
            b"PQT2" => data[chunk.range.start..chunk.body.start].get(24..32)?,
            _ => return None,
        };
        let (_, tempo_x100, time_ms) = grid_entry(entry.try_into().ok()?);
        Some((tempo_x100, time_ms))
    })
}

/// Read the beat-grid tempo (BPM × 100) actually baked into an ANLZ `PQTZ`
/// (or `PQT2`) chunk. Used by diagnostics to detect a bundle whose beat grid
/// has drifted from the track's PDB `tempo_x100` (e.g. a stale/default grid
/// left behind by an earlier degenerate analysis or repair pass — see
/// `docs/DIAGNOSTICS_REPAIRS.md`).
pub fn read_beatgrid_tempo_from_anlz(data: &[u8]) -> Option<u16> {
    first_grid_beat(data).map(|(tempo_x100, _)| tempo_x100)
}
