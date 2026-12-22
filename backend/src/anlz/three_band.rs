//! The 3-band waveforms (`PWV7` detail, `PWV6` preview) and the RGB detail
//! waveform (`PWV5`). Their curves and colours started from rekordbox's; the
//! evening-out of `PWV6` between tracks is our own choice. How the numbers were found is in
//! `docs/WAVEFORMS.md`, "3-band waveforms" and "RGB detail waveform".

/// Entries a second in a detail waveform.
pub const DETAIL_ENTRIES_PER_SECOND: u32 = 150;

/// A track's 3-band levels, one per detail entry from the start of the audio.
/// Each list holds the low, mid and high band, in the order the chunks store
/// them. Levels are absolute (1.0 is full scale), not scaled per track.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreeBandLevels {
    /// The band's loudest sample in each entry.
    pub peak: [Vec<f32>; 3],
    /// The band's RMS in each entry.
    pub rms: [Vec<f32>; 3],
    /// The loudest sample in each entry, all bands together.
    pub full_peak: Vec<f32>,
}

impl ThreeBandLevels {
    /// What `PWV6` multiplies a band's RMS by: mids and highs are evened out
    /// between tracks by how strong the band is in this track (its 75th
    /// percentile), so a dull track's hi-hats still show. Bass and the overall
    /// height keep the real level.
    fn preview_band_gain(&self, band: usize) -> f32 {
        let Some(&(exponent, at_one)) = PREVIEW_BALANCE.get(band.wrapping_sub(1)) else {
            return 1.0;
        };
        let mut rms = self.rms[band].clone();
        if rms.is_empty() {
            return 1.0;
        }
        let at = (rms.len() - 1) * 3 / 4;
        let (_, &mut typical, _) = rms.select_nth_unstable_by(at, f32::total_cmp);
        if typical <= 0.0 {
            return 1.0;
        }
        (at_one * typical.powf(exponent)).clamp(0.25, 4.0)
    }
}

/// How `PWV6` evens out the mid and high band: the gain is
/// `factor * typical ^ exponent`, as `(exponent, factor)`.
const PREVIEW_BALANCE: [(f32, f32); 2] = [(-0.37, 0.589), (-0.59, 0.257)];

/// Points of a level-to-height curve, joined by straight lines; the last
/// point's height is the curve's ceiling.
type Curve = &'static [(f32, f32)];

/// How much of a band's height is left one detail entry later (low, mid, high).
const DETAIL_DECAY: [f32; 3] = [0.96, 0.91, 0.84];

const DETAIL_CURVES: [Curve; 3] = [
    &[
        (0.0, 0.0),
        (0.12, 8.0),
        (0.4, 28.4),
        (1.0, 72.7),
        (1.36, 97.6),
        (1.47, 102.0),
    ],
    &[
        (0.0, 0.0),
        (0.13, 10.0),
        (0.35, 28.2),
        (0.6, 47.0),
        (0.9, 68.0),
        (1.1, 81.5),
        (1.26, 91.0),
        (1.43, 97.2),
        (1.6, 101.5),
    ],
    &[
        (0.0, 0.0),
        (0.05, 0.3),
        (0.11, 1.3),
        (0.18, 3.8),
        (0.28, 8.9),
        (0.39, 15.7),
        (0.51, 25.3),
        (0.62, 35.0),
        (0.74, 44.9),
        (0.97, 64.1),
        (1.2, 80.3),
        (1.43, 93.0),
        (1.6, 100.0),
        (1.83, 104.8),
    ],
];

/// `PWV6` curves. Mid and high take levels after `preview_band_gain`.
const PREVIEW_CURVES: [Curve; 3] = [
    &[
        (0.0, 0.0),
        (0.054, 5.9),
        (0.093, 9.9),
        (0.2, 19.0),
        (0.32, 28.7),
        (0.49, 39.4),
        (0.66, 50.0),
        (0.93, 64.0),
        (1.17, 77.0),
        (1.3, 84.0),
    ],
    &[
        (0.0, 0.0),
        (0.0158, 2.0),
        (0.0389, 6.0),
        (0.0829, 11.0),
        (0.1097, 14.0),
        (0.1345, 18.0),
        (0.1591, 20.0),
        (0.1843, 23.0),
        (0.2124, 27.0),
        (0.2469, 32.0),
        (0.3014, 37.0),
        (0.3481, 42.0),
        (0.4085, 50.0),
        (0.4775, 59.0),
        (0.8441, 76.0),
    ],
    &[
        (0.0, 0.0),
        (0.0021, 0.0),
        (0.0101, 2.0),
        (0.0223, 5.0),
        (0.0348, 9.0),
        (0.05, 12.0),
        (0.0659, 16.0),
        (0.0835, 20.0),
        (0.1031, 25.0),
        (0.1269, 32.0),
        (0.1686, 40.0),
        (0.2078, 47.0),
        (0.2571, 57.0),
        (0.3194, 68.0),
        (0.5892, 99.0),
    ],
];

/// Detail entries each preview window starts ahead of its share of the track.
const PREVIEW_LEAD: usize = 8;

fn height(curve: Curve, level: f32) -> u8 {
    let above = curve.partition_point(|&(at, _)| at <= level);
    let height = match (above.checked_sub(1).map(|i| curve[i]), curve.get(above)) {
        (Some((x0, y0)), Some(&(x1, y1))) => y0 + (y1 - y0) * (level - x0) / (x1 - x0),
        (Some((_, ceiling)), None) => ceiling,
        (None, _) => 0.0,
    };
    height.round().clamp(0.0, 127.0) as u8
}

fn interleave([low, mid, high]: [Vec<u8>; 3]) -> Vec<u8> {
    low.into_iter()
        .zip(mid)
        .zip(high)
        .flat_map(|((low, mid), high)| [low, mid, high])
        .collect()
}

/// `PWV7`'s payload: `count` entries of `[low, mid, high]`. A band jumps to
/// each new peak and falls off exponentially; entries past the audio are empty.
pub(super) fn detail_payload(levels: &ThreeBandLevels, count: usize) -> Vec<u8> {
    interleave(std::array::from_fn(|band| {
        let mut held = 0.0f32;
        let mut lane = levels.peak[band]
            .iter()
            .take(count)
            .map(|&peak| {
                held = peak.max(held * DETAIL_DECAY[band]);
                height(DETAIL_CURVES[band], held)
            })
            .collect::<Vec<_>>();
        lane.resize(count, 0);
        lane
    }))
}

/// `PWV6`'s payload: `count` entries of `[low, mid, high]`, each the mean RMS
/// of its share of the track's `detail_count` detail entries, mids and highs
/// evened out between tracks.
pub(super) fn preview_payload(
    levels: &ThreeBandLevels,
    detail_count: usize,
    count: usize,
) -> Vec<u8> {
    let edge = |i: usize| (i * detail_count / count).saturating_sub(PREVIEW_LEAD);
    interleave(std::array::from_fn(|band| {
        let rms = &levels.rms[band];
        let gain = levels.preview_band_gain(band);
        (0..count)
            .map(|i| {
                let start = edge(i);
                let end = edge(i + 1).max(start + 1);
                let sum: f32 = rms.iter().skip(start).take(end - start).sum();
                height(PREVIEW_CURVES[band], gain * sum / (end - start) as f32)
            })
            .collect()
    }))
}

/// How strongly each band (low, mid, high) colours `PWV5`: the factor and
/// exponent its level is weighted with.
const COLOR_WEIGHTS: [(f32, f32); 3] = [(1.0, 1.513), (1.538, 1.44), (0.96, 1.086)];
/// The mids' share of green and of blue. rekordbox draws them teal, with green
/// short of full, where bass is pure red and treble pure blue.
const MID_GREEN: f32 = 0.717;
const MID_BLUE: f32 = 0.328;

/// `PWV5`'s payload: `count` big-endian entries of red, green and blue (3 bits
/// each), height (5 bits) and 2 unused bits. Colours are relative to the
/// strongest band, whatever its level; the height is the square of the peak.
pub(super) fn color_detail_payload(levels: &ThreeBandLevels, count: usize) -> Vec<u8> {
    (0..count)
        .flat_map(|i| {
            let peak = levels.full_peak.get(i).copied().unwrap_or(0.0);
            let height = (15.5 * peak * peak).round().min(31.0) as u16;
            let weighted: [f32; 3] = std::array::from_fn(|band| {
                // Averaged with the entry before and after.
                let near = levels.peak[band].iter().skip(i.saturating_sub(1));
                let sum: f32 = near.take(if i == 0 { 2 } else { 3 }).sum();
                let (factor, exponent) = COLOR_WEIGHTS[band];
                factor * (sum / 3.0).powf(exponent)
            });
            let strongest = weighted.into_iter().fold(0.0f32, f32::max);
            let [low, mid, high] = weighted;
            let [red, green, blue] = [low, mid * MID_GREEN, high + mid * MID_BLUE].map(|v| {
                if strongest > 0.0 {
                    (v / strongest * 7.0).round().min(7.0) as u16
                } else {
                    0
                }
            });
            (red << 13 | green << 10 | blue << 7 | height << 2).to_be_bytes()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `entries` entries with the same level in each band.
    fn steady([low, mid, high]: [f32; 3], entries: usize) -> ThreeBandLevels {
        let lanes = [low, mid, high].map(|level| vec![level; entries]);
        ThreeBandLevels {
            peak: lanes.clone(),
            rms: lanes,
            full_peak: vec![low.max(mid).max(high); entries],
        }
    }

    #[test]
    fn preview_evens_out_mids_and_highs_between_tracks() {
        let lane = |levels: [f32; 3], band: usize| {
            let payload = preview_payload(&steady(levels, 2000), 2000, 4);
            payload[3 + band]
        };
        let (dull, bright) = ([0.3, 0.3, 0.04], [0.3, 0.3, 0.4]);
        assert_eq!(lane(dull, 0), lane(bright, 0), "bass is as measured");
        let raw = |level: f32| height(PREVIEW_CURVES[2], level);
        assert!(lane(dull, 2) > raw(0.04), "dull highs are raised");
        assert!(lane(bright, 2) < raw(0.4), "bright highs are lowered");
        assert!(
            lane(dull, 2) < lane(bright, 2),
            "but stay below brighter ones"
        );
        assert_eq!(preview_payload(&steady([0.0; 3], 10), 10, 2), [0; 6]);
    }

    #[test]
    fn curves_rise_and_stay_in_range() {
        for curve in DETAIL_CURVES.into_iter().chain(PREVIEW_CURVES) {
            assert!(
                curve
                    .windows(2)
                    .all(|p| p[0].0 < p[1].0 && p[0].1 <= p[1].1)
            );
            assert_eq!(height(curve, 0.0), 0);
            let (_, ceiling) = curve[curve.len() - 1];
            assert_eq!(height(curve, 50.0), ceiling.round() as u8);
            assert!(ceiling < 127.0, "loud audio must not clip flat at 127");
        }
        assert_eq!(height(DETAIL_CURVES[0], 0.4), 28);
        assert_eq!(
            height(DETAIL_CURVES[0], 0.7),
            51,
            "halfway between two points"
        );
    }

    #[test]
    fn each_band_is_drawn_in_its_own_lane_low_mid_high() {
        for band in 0..3 {
            let mut levels = [0.0; 3];
            levels[band] = 0.6;
            let levels = steady(levels, 2400);
            for payload in [
                detail_payload(&levels, 2400),
                preview_payload(&levels, 2400, 1200),
            ] {
                let entry = &payload[300..303];
                assert!(entry[band] > 30, "band {band}: {entry:?}");
                assert_eq!(entry.iter().filter(|&&v| v > 0).count(), 1, "{entry:?}");
            }
        }
    }

    #[test]
    fn a_hit_jumps_up_and_falls_off_slowest_in_the_bass() {
        let mut levels = steady([0.0; 3], 60);
        for lane in &mut levels.peak {
            lane[10] = 1.0;
        }
        let payload = detail_payload(&levels, 60);
        let entry = |i: usize| [payload[i * 3], payload[i * 3 + 1], payload[i * 3 + 2]];
        assert_eq!(entry(9), [0, 0, 0]);
        assert_eq!(entry(10), [73, 75, 66]);
        let [low, mid, high] = entry(20);
        assert!(low > mid && mid > high, "{low} {mid} {high}");
        assert!((11..60).all(|i| (0..3).all(|b| entry(i)[b] <= entry(i - 1)[b])));
    }

    #[test]
    fn detail_colour_follows_the_strongest_band() {
        let entry = |levels: [f32; 3]| {
            let payload = color_detail_payload(&steady(levels, 10), 10);
            let v = u16::from_be_bytes([payload[10], payload[11]]);
            assert_eq!(v & 3, 0, "unused bits");
            [v >> 13, v >> 10 & 7, v >> 7 & 7, v >> 2 & 31]
        };
        assert_eq!(entry([1.0, 0.0, 0.0]), [7, 0, 0, 16], "bass is red");
        assert_eq!(entry([0.0, 1.0, 0.0]), [0, 5, 2, 16], "mids are teal");
        assert_eq!(entry([0.0, 0.0, 1.0]), [0, 0, 7, 16], "treble is blue");
        assert_eq!(entry([0.5, 0.0, 0.0]), [7, 0, 0, 4], "quiet bass is as red");
        assert_eq!(entry([1.5, 0.0, 0.0])[3], 31, "height is capped");
        assert_eq!(entry([0.0; 3]), [0; 4]);
        let padded = color_detail_payload(&steady([0.5; 3], 10), 14);
        assert_eq!(padded.len(), 28);
        assert_eq!(padded[22..], [0; 6]);
    }

    #[test]
    fn silence_and_entries_past_the_audio_are_empty() {
        assert_eq!(detail_payload(&steady([0.0; 3], 100), 100), vec![0; 300]);
        assert_eq!(
            preview_payload(&steady([0.0; 3], 100), 100, 1200),
            vec![0; 3600]
        );
        let payload = detail_payload(&steady([0.5; 3], 100), 104);
        assert_eq!(payload.len(), 104 * 3);
        assert_eq!(payload[300..], [0; 12]);
        assert_eq!(
            preview_payload(&ThreeBandLevels::default(), 400, 1200),
            vec![0; 3600]
        );
    }
}
