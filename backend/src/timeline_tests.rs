//! One timeline for analysis and playback: where a click in the audio is, on
//! files made here with known clicks. See docs/WAVEFORMS.md "MP3 timeline".

use crate::anlz::{anlz_chunk_payload, build_anlz_2ex_file, build_anlz_ext_file};
use crate::audio::SeekableSymphoniaSource;
use crate::service::analysis::{
    decode_audio_mono_chunks_metered, decode_for_detection, waveform_detail_bins_for_duration,
};
use mp3lame_encoder::{Bitrate, Builder, FlushGap, MonoPcm, Quality};
use rodio::Source;
use std::path::{Path, PathBuf};
use std::time::Duration;

const RATE: usize = 44_100;
/// LAME's encoder delay and the decoder's.
const ENCODER_DELAY: f64 = 1105.0;
const FRAME: f64 = 1152.0;

/// `secs` seconds with a click every 500 ms, the first `lead_ms` in: a short
/// pulse, loudest at its centre.
fn click_samples(secs: usize, lead_ms: usize) -> Vec<f32> {
    let mut samples = vec![0f32; secs * RATE];
    for centre in (lead_ms * RATE / 1000..samples.len()).step_by(RATE / 2) {
        for at in centre.saturating_sub(100)..(centre + 100).min(samples.len()) {
            let t = (at as f32 - centre as f32) / 12.0;
            samples[at] = 0.8 * (-t * t).exp();
        }
    }
    samples
}

fn write_wav(path: &Path, samples: &[f32]) {
    let data_len = samples.len() as u32 * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&[1, 0, 1, 0]);
    out.extend_from_slice(&(RATE as u32).to_le_bytes());
    out.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    out.extend_from_slice(&[2, 0, 16, 0]);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for v in samples {
        out.extend_from_slice(&((v * 32_767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

/// A 320 kbit/s LAME MP3 with its Info header frame, or without it.
fn write_lame_mp3(path: &Path, samples: &[f32], with_header: bool) {
    let mut builder = Builder::new().unwrap();
    builder.set_num_channels(1).unwrap();
    builder.set_sample_rate(RATE as u32).unwrap();
    builder.set_brate(Bitrate::Kbps320).unwrap();
    builder.set_quality(Quality::NearBest).unwrap();
    builder.set_to_write_vbr_tag(true).unwrap();
    let mut encoder = builder.build().unwrap();
    let mut mp3 = Vec::with_capacity(samples.len() * 5 / 4 + 7200);
    encoder.encode_to_vec(MonoPcm(samples), &mut mp3).unwrap();
    mp3.reserve(7200);
    encoder.flush_to_vec::<FlushGap>(&mut mp3).unwrap();
    let mut tag = Vec::with_capacity(encoder.lame_tag_size());
    encoder.lame_tag_encode_to_vec(&mut tag).unwrap();
    if with_header {
        mp3[..tag.len()].copy_from_slice(&tag);
    } else {
        mp3.drain(..tag.len());
    }
    std::fs::write(path, mp3).unwrap();
}

/// A click MP3 as LAME writes it: the kind analysis up to 0.9.1 had 26 ms early.
pub(crate) fn write_lame_click_mp3(path: &Path, secs: usize, lead_ms: usize) {
    write_lame_mp3(path, &click_samples(secs, lead_ms), true);
}

/// The same clicks in each kind of file, and how many samples later than in
/// the source each has them on the players.
fn click_files(dir: &Path, secs: usize, lead_ms: usize) -> Vec<(&'static str, PathBuf, f64)> {
    let samples = click_samples(secs, lead_ms);
    let [wav, header, plain] = ["click.wav", "header.mp3", "plain.mp3"].map(|name| dir.join(name));
    write_wav(&wav, &samples);
    write_lame_mp3(&header, &samples, true);
    write_lame_mp3(&plain, &samples, false);
    vec![
        ("wav", wav, 0.0),
        ("LAME MP3", header, ENCODER_DELAY + FRAME),
        ("MP3 without a header frame", plain, ENCODER_DELAY),
    ]
}

/// All of `path` as analysis decodes it, mono.
fn analysis_samples(path: &Path) -> (Vec<f32>, usize) {
    let mut samples = Vec::new();
    let rate = decode_audio_mono_chunks_metered(path, None, &mut |chunk, _| {
        samples.extend_from_slice(chunk);
        true
    })
    .unwrap();
    (samples, rate as usize)
}

/// Up to `frames` frames of what `source` plays next, mono.
fn play(source: &mut SeekableSymphoniaSource, frames: usize) -> Vec<f32> {
    let channels = usize::from(source.channels().get());
    let samples: Vec<f32> = source.by_ref().take(frames * channels).collect();
    samples
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

fn loudest(samples: &[f32]) -> usize {
    (0..samples.len())
        .max_by(|a, b| samples[*a].abs().total_cmp(&samples[*b].abs()))
        .unwrap()
}

#[test]
fn a_click_is_analyzed_and_played_where_the_players_have_it() {
    let dir = tempfile::tempdir().unwrap();
    for (name, path, offset) in click_files(dir.path(), 5, 200) {
        let (analyzed, rate) = analysis_samples(&path);
        assert_eq!(rate, RATE);
        let mut source = SeekableSymphoniaSource::open(&path).unwrap();
        let total = source.total_duration().unwrap().as_secs_f64();
        for (what, samples) in [
            ("analysis", analyzed),
            ("playback", play(&mut source, usize::MAX / 8)),
        ] {
            let off = (total - samples.len() as f64 / RATE as f64).abs();
            assert!(off < 0.001, "{name} {what}: length off by {off}");
            for beat in 0..9 {
                let click = (RATE / 5 + beat * RATE / 2) as f64 + offset;
                let from = click as usize - 2_000;
                let found = from + loudest(&samples[from..from + 4_000]);
                assert!(
                    (found as f64 - click).abs() <= 3.0,
                    "{name} {what}: {found}, not {click}"
                );
            }
        }
    }
}

#[test]
fn a_seek_lands_on_the_same_audio_as_playing_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut files: Vec<PathBuf> = click_files(dir.path(), 5, 200)
        .into_iter()
        .map(|(_, path, _)| path)
        .collect();
    let formats = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio/formats");
    files.extend(["track_format_aac.m4a", "track_format_flac.flac"].map(|name| formats.join(name)));
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let mut source = SeekableSymphoniaSource::open(&path).unwrap();
        let rate = source.sample_rate().get() as usize;
        let whole = play(&mut source, usize::MAX / 8);
        assert_eq!(whole.len(), analysis_samples(&path).0.len(), "{name}");
        // Played to its end, a track is opened again.
        let mut source = SeekableSymphoniaSource::open(&path).unwrap();
        // Into the lead-in, just after it, and further on; backwards too.
        for ms in [700, 10, 0, 30, 180, 450] {
            if whole.len() < (ms + 100) * rate / 1000 {
                continue;
            }
            source
                .try_seek(Duration::from_millis(ms as u64))
                .unwrap_or_else(|err| panic!("{name} at {ms} ms: {err}"));
            let after = play(&mut source, rate / 20);
            let from = ms * rate / 1000;
            let error = (0..after.len())
                .map(|i| (after[i] - whole[from + i]).abs())
                .fold(0.0f32, f32::max);
            assert!(error < 0.02, "{name} at {ms} ms: off by {error}");
        }
    }
}

#[test]
fn every_detail_waveform_has_a_click_in_the_entry_of_its_time() {
    let dir = tempfile::tempdir().unwrap();
    for (name, path, offset) in click_files(dir.path(), 60, 200) {
        let decoded = decode_for_detection(&path, waveform_detail_bins_for_duration).unwrap();
        let waveform = decoded.waveform.unwrap();
        let duration_ms = decoded.duration_ms.unwrap();
        let ext = build_anlz_ext_file(&waveform, "", None, duration_ms, None, &[]);
        let two = build_anlz_2ex_file(&waveform, "", duration_ms);
        let heights: [(&str, Vec<u8>); 3] = [
            (
                "PWV3",
                anlz_chunk_payload(&ext, b"PWV3")
                    .unwrap()
                    .iter()
                    .map(|entry| entry & 0x1f)
                    .collect(),
            ),
            (
                "PWV5",
                anlz_chunk_payload(&ext, b"PWV5")
                    .unwrap()
                    .chunks(2)
                    .map(|entry| (entry[1] >> 2) & 0x1f)
                    .collect(),
            ),
            (
                "PWV7",
                anlz_chunk_payload(&two, b"PWV7")
                    .unwrap()
                    .chunks(3)
                    .map(|entry| entry[0])
                    .collect(),
            ),
        ];
        for (tag, entries) in &heights {
            // At the start, in the middle and at the end.
            for beat in [0, 1, 60, 118] {
                let click = (RATE / 5 + beat * RATE / 2) as f64 + offset;
                let entry = (click * 150.0 / RATE as f64) as usize;
                let from = entry - 20;
                let near = &entries[from..entry + 20];
                let top = *near.iter().max().unwrap();
                let found = from + near.iter().position(|h| *h == top).unwrap();
                assert!(top > 0, "{name} {tag} beat {beat}");
                assert!(
                    found.abs_diff(entry) <= 1,
                    "{name} {tag} beat {beat}: entry {found}, not {entry}"
                );
            }
        }
    }
}
