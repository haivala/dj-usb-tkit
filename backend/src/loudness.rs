//! A track's integrated loudness (ITU-R BS.1770-5) and sample peak, measured
//! as the decode streams past, so analysis never holds the whole track.
//!
//! Each channel goes through the K-weighting filters (a high shelf, then a
//! high pass). The weighted signal's mean square is summed over the channels
//! per 100 ms; four of those make a 400 ms gating block (75 % overlap). Blocks
//! under -70 LUFS are left out, then blocks more than 10 LU under the
//! remaining blocks' loudness, and the integrated loudness is that of the
//! blocks left. Every channel weighs 1.0: right for mono and stereo, which is
//! what DJ files are; surround channels would need BS.1770's other weights.
//! The peak is the largest sample, not the true (inter-sample) peak.

/// A finished measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Loudness {
    /// Integrated loudness, LUFS.
    pub(crate) lufs: f64,
    /// Sample peak, dBFS.
    pub(crate) peak_dbfs: f64,
}

/// Loudness of a block whose channel-summed mean square is `z`.
fn block_lufs(z: f64) -> f64 {
    -0.691 + 10.0 * z.log10()
}

const ABSOLUTE_GATE_LUFS: f64 = -70.0;
const RELATIVE_GATE_LU: f64 = -10.0;
/// 100 ms sub-blocks per 400 ms gating block.
const SUB_BLOCKS_PER_BLOCK: usize = 4;

/// One biquad, direct form I, in f64.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn process(&mut self, x0: f64) -> f64 {
        let y0 = self.b[0] * x0 + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x0, self.x[0]];
        self.y = [y0, self.y[0]];
        y0
    }
}

/// BS.1770's two K-weighting stages for `rate`, from their analog
/// prototypes (the coefficients the standard lists for 48 kHz come out of
/// these at 48 kHz), so any sample rate is weighted the same way.
fn k_weighting(rate: f64) -> [Biquad; 2] {
    // Stage 1: the head's high shelf, about +4 dB above 1.5 kHz.
    let f0 = 1_681.974_450_955_533;
    let gain_db = 3.999_843_853_973_347;
    let q = 0.707_175_236_955_419_6;
    let k = (std::f64::consts::PI * f0 / rate).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        ..Biquad::default()
    };
    // Stage 2: the RLB high pass at about 38 Hz.
    let f0 = 38.135_470_876_024_44;
    let q = 0.500_327_037_323_877_3;
    let k = (std::f64::consts::PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad {
        b: [1.0, -2.0, 1.0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        ..Biquad::default()
    };
    [shelf, high_pass]
}

/// Measures interleaved frames as they come (`push_frame`); `finish` gives
/// the result. A change of sample rate or channel count mid-stream starts the
/// measurement over.
#[derive(Debug, Default)]
pub(crate) struct LoudnessMeter {
    rate: u32,
    filters: Vec<[Biquad; 2]>,
    sub_block_len: usize,
    /// Frames and channel-summed weighted square sum of the sub-block being
    /// filled.
    in_sub_block: usize,
    sub_block_sum: f64,
    /// Each finished sub-block's mean square, channel-summed.
    sub_blocks: Vec<f64>,
    peak: f32,
}

impl LoudnessMeter {
    fn start(&mut self, rate: u32, channels: usize) {
        *self = Self {
            rate,
            filters: vec![k_weighting(f64::from(rate)); channels],
            sub_block_len: (rate as usize).div_ceil(10).max(1),
            ..Self::default()
        };
    }

    /// One frame: a sample per channel, -1.0..1.0.
    pub(crate) fn push_frame(&mut self, frame: &[f32], rate: u32) {
        if frame.is_empty() || rate == 0 {
            return;
        }
        if rate != self.rate || frame.len() != self.filters.len() {
            self.start(rate, frame.len());
        }
        for (sample, [shelf, high_pass]) in frame.iter().zip(&mut self.filters) {
            self.peak = self.peak.max(sample.abs());
            let weighted = high_pass.process(shelf.process(f64::from(*sample)));
            self.sub_block_sum += weighted * weighted;
        }
        self.in_sub_block += 1;
        if self.in_sub_block == self.sub_block_len {
            self.sub_blocks
                .push(self.sub_block_sum / self.sub_block_len as f64);
            self.in_sub_block = 0;
            self.sub_block_sum = 0.0;
        }
    }

    /// The integrated loudness and peak; `None` for audio shorter than one
    /// gating block, or with no block above the absolute gate (silence).
    pub(crate) fn finish(&self) -> Option<Loudness> {
        let blocks: Vec<f64> = self
            .sub_blocks
            .windows(SUB_BLOCKS_PER_BLOCK)
            .map(|w| w.iter().sum::<f64>() / SUB_BLOCKS_PER_BLOCK as f64)
            .filter(|&z| z > 0.0 && block_lufs(z) > ABSOLUTE_GATE_LUFS)
            .collect();
        if blocks.is_empty() || self.peak <= 0.0 {
            return None;
        }
        let mean = |zs: &mut dyn Iterator<Item = f64>| {
            let (sum, n) = zs.fold((0.0, 0usize), |(s, n), z| (s + z, n + 1));
            (n > 0).then(|| sum / n as f64)
        };
        let relative_gate = block_lufs(mean(&mut blocks.iter().copied())?) + RELATIVE_GATE_LU;
        let gated = mean(
            &mut blocks
                .iter()
                .copied()
                .filter(|&z| block_lufs(z) > relative_gate),
        )?;
        Some(Loudness {
            lufs: block_lufs(gated),
            peak_dbfs: 20.0 * f64::from(self.peak).log10(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `secs` of a `freq` Hz sine at `dbfs`, on each of `channels` channels.
    fn measure_sine(rate: u32, channels: usize, freq: f64, dbfs: f64, secs: f64) -> Loudness {
        let amplitude = 10f64.powf(dbfs / 20.0);
        let mut meter = LoudnessMeter::default();
        let frames = (secs * f64::from(rate)) as usize;
        for i in 0..frames {
            let t = i as f64 / f64::from(rate);
            let s = (amplitude * (std::f64::consts::TAU * freq * t).sin()) as f32;
            meter.push_frame(&vec![s; channels], rate);
        }
        meter.finish().expect("a measurement")
    }

    #[test]
    fn the_48_khz_filters_are_the_ones_the_standard_lists() {
        let [shelf, high_pass] = k_weighting(48_000.0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-8;
        assert!(close(shelf.b[0], 1.535_124_859_586_97));
        assert!(close(shelf.b[1], -2.691_696_189_406_38));
        assert!(close(shelf.b[2], 1.198_392_810_852_85));
        assert!(close(shelf.a[0], -1.690_659_293_182_41));
        assert!(close(shelf.a[1], 0.732_480_774_215_85));
        assert!(close(high_pass.a[0], -1.990_047_454_833_98));
        assert!(close(high_pass.a[1], 0.990_072_250_366_21));
    }

    /// EBU Tech 3341 test 1: a 1 kHz stereo sine at -23 dBFS is -23 LUFS.
    #[test]
    fn a_minus_23_dbfs_stereo_sine_measures_minus_23_lufs() {
        for rate in [44_100, 48_000] {
            let measured = measure_sine(rate, 2, 1000.0, -23.0, 20.0);
            assert!((measured.lufs + 23.0).abs() < 0.1, "{rate}: {measured:?}");
            assert!(
                (measured.peak_dbfs + 23.0).abs() < 0.01,
                "{rate}: {measured:?}"
            );
        }
    }

    /// BS.1770's calibration: a 997 Hz sine at 0 dBFS on one channel is
    /// -3.01 LUFS.
    #[test]
    fn a_full_scale_mono_sine_measures_minus_3_lufs() {
        let measured = measure_sine(48_000, 1, 997.0, 0.0, 10.0);
        assert!((measured.lufs + 3.01).abs() < 0.05, "{measured:?}");
    }

    /// EBU Tech 3341 test 3: -36 dBFS for 10 s, -23 dBFS for 60 s, -36 dBFS
    /// for 10 s is -23 LUFS: the relative gate drops the quiet parts.
    #[test]
    fn the_relative_gate_leaves_out_quiet_parts() {
        let rate = 48_000;
        let mut meter = LoudnessMeter::default();
        let mut push = |dbfs: f64, secs: f64| {
            let amplitude = 10f64.powf(dbfs / 20.0);
            for i in 0..(secs * f64::from(rate)) as usize {
                let t = i as f64 / f64::from(rate);
                let s = (amplitude * (std::f64::consts::TAU * 1000.0 * t).sin()) as f32;
                meter.push_frame(&[s, s], rate);
            }
        };
        push(-36.0, 10.0);
        push(-23.0, 60.0);
        push(-36.0, 10.0);
        let measured = meter.finish().expect("a measurement");
        assert!((measured.lufs + 23.0).abs() < 0.1, "{measured:?}");
    }

    #[test]
    fn silence_and_audio_shorter_than_a_block_have_no_loudness() {
        let mut silent = LoudnessMeter::default();
        for _ in 0..48_000 {
            silent.push_frame(&[0.0, 0.0], 48_000);
        }
        assert_eq!(silent.finish(), None);
        let mut short = LoudnessMeter::default();
        for _ in 0..4_800 {
            short.push_frame(&[0.5, 0.5], 48_000);
        }
        assert_eq!(short.finish(), None);
    }
}
