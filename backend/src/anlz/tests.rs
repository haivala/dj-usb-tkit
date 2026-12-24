use super::*;

/// A waveform of `bins` bins that changes from bin to bin.
pub(crate) fn varied_waveform(bins: usize, seed: usize) -> WaveformData {
    let energy = (0..bins)
        .map(|i| ((i + seed) * 13 % 127) as u8)
        .collect::<Vec<_>>();
    WaveformData {
        peaks: (0..bins)
            .map(|i| ((i + seed) * 37 % 90) as u8 + 5)
            .collect(),
        bands: (0..bins).map(|i| ((i + seed) % 6) as u8).collect(),
        low_energy: energy.clone(),
        mid_energy: energy.clone(),
        high_energy: energy.clone(),
        low_energy_full: energy.clone(),
        mid_energy_full: energy.clone(),
        high_energy_full: energy,
        peak_level: 1.0,
        three_band: ThreeBandLevels::default(),
    }
}

#[test]
fn usb_analysis_path_hash_matches_known_sample() {
    let track_path = "/Contents/Artist/Album/track-001.mp3";
    let hash = usb_analysis_path_hash(track_path);
    assert_eq!(hash, 0x0002_F0E4);
    assert_eq!(usb_analysis_bucket_from_hash(hash), 0x02E);
}

#[test]
fn usb_analysis_path_hash_matches_fixture_unicode_paths() {
    let app_path = "/Contents/Fixture Ö Artist/Fixture Ä Album/01 - Fixture Å Track.flac";
    let rb_collision_path =
        "/Contents/Fixture Ö Artist/Fixture Ä Album/01 - Fixture Å Track-1.flac";

    let app_hash = usb_analysis_path_hash(app_path);
    assert_eq!(app_hash, 0x0000_03B9);
    assert_eq!(usb_analysis_bucket_from_hash(app_hash), 0x019);

    let rb_hash = usb_analysis_path_hash(rb_collision_path);
    assert_eq!(rb_hash, 0x0000_8501);
    assert_eq!(usb_analysis_bucket_from_hash(rb_hash), 0x001);
}
use tempfile::tempdir;

fn read_u32_be(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn collect_chunk_tags(data: &[u8]) -> Vec<String> {
    let mut pos = 28;
    let mut tags = Vec::new();
    while pos + 12 <= data.len() {
        tags.push(String::from_utf8_lossy(&data[pos..pos + 4]).to_string());
        let total_len = read_u32_be(data, pos + 8) as usize;
        if total_len == 0 {
            break;
        }
        pos += total_len;
    }
    tags
}

fn verify_anlz_structure(data: &[u8], label: &str) {
    assert!(data.len() >= 28, "{label}: file too short for PMAI header");
    assert_eq!(&data[0..4], b"PMAI", "{label}: missing PMAI magic");

    let file_len_field = read_u32_be(data, 8) as usize;
    assert_eq!(
        file_len_field,
        data.len(),
        "{label}: file-level length field ({file_len_field}) != actual size ({})",
        data.len()
    );

    let mut pos = 28;
    let mut chunk_count = 0;
    while pos + 12 <= data.len() {
        let tag = &data[pos..pos + 4];
        let header_len = read_u32_be(data, pos + 4) as usize;
        let total_len = read_u32_be(data, pos + 8) as usize;

        assert!(
            header_len >= 12,
            "{label}: chunk {:?} header_len ({header_len}) < minimum 12",
            String::from_utf8_lossy(tag)
        );
        assert!(
            total_len >= header_len,
            "{label}: chunk {:?} total_len ({total_len}) < header_len ({header_len})",
            String::from_utf8_lossy(tag)
        );
        assert!(
            pos + total_len <= data.len(),
            "{label}: chunk {:?} at {pos} extends past file end ({} + {total_len} > {})",
            String::from_utf8_lossy(tag),
            pos,
            data.len()
        );

        pos += total_len;
        chunk_count += 1;
    }
    assert!(
        chunk_count > 0,
        "{label}: no chunks found after PMAI header"
    );
    assert_eq!(
        pos,
        data.len(),
        "{label}: {pos} bytes consumed but file is {} bytes",
        data.len()
    );
}

// --- Transcode bundle ---

#[test]
fn a_transcode_bundle_has_its_own_waveforms_and_the_tracks_grid_moved() {
    let track_wave = WaveformData::from_peaks(vec![40; 300]);
    let transcode_wave = WaveformData::from_peaks(vec![200; 300]);
    let cue = [AnlzCue {
        position_ms: 1_000,
        hot_cue: 1,
        ..Default::default()
    }];
    let track_dat =
        build_anlz_dat_file(&track_wave, "/a.flac", Some(128.0), 30_000, Some(100), &cue);
    let track_ext =
        build_anlz_ext_file(&track_wave, "/a.flac", Some(128.0), 30_000, Some(100), &cue);
    // Drawn from the transcode file alone: no grid, no cues.
    let transcode_dat = build_anlz_dat_file(&transcode_wave, "", None, 30_000, None, &[]);
    let transcode_ext = build_anlz_ext_file(&transcode_wave, "", None, 30_000, None, &[]);

    let dat = transcode_bundle_file(&track_dat, &transcode_dat, 25).unwrap();
    let ext = transcode_bundle_file(&track_ext, &transcode_ext, 25).unwrap();

    assert_eq!(collect_chunk_tags(&dat), collect_chunk_tags(&track_dat));
    assert_eq!(collect_chunk_tags(&ext), collect_chunk_tags(&track_ext));
    let chunk = |file: &[u8], tag: &[u8; 4]| {
        let (_, range) = anlz_chunk_ranges(file)
            .unwrap()
            .into_iter()
            .find(|(t, _)| t == tag)
            .unwrap();
        file[range].to_vec()
    };
    for tag in [b"PWAV", b"PWV2"] {
        assert_eq!(chunk(&dat, tag), chunk(&transcode_dat, tag));
    }
    for tag in [b"PWV3", b"PWV4", b"PWV5"] {
        assert_eq!(chunk(&ext, tag), chunk(&transcode_ext, tag));
    }
    assert_eq!(chunk(&ext, b"PCO2"), chunk(&track_ext, b"PCO2"));
    assert_eq!(read_u32_be_at(&dat, 8), Some(dat.len() as u32));

    let before = pqtz_beats(&track_dat).unwrap();
    let after = pqtz_beats(&dat).unwrap();
    assert_eq!(before.len(), after.len());
    assert!(
        before
            .iter()
            .zip(&after)
            .all(|(b, a)| a.0 == b.0 && a.1 == b.1 && a.2 == b.2 + 25)
    );
    assert_eq!(read_first_beat_from_anlz(&dat), Some(125));
    assert_eq!(read_first_beat_from_anlz(&ext), Some(125));
    // PQT2 still agrees with PQTZ, as rekordbox checks.
    assert_eq!(pqt2_checksum_ok(&dat, &ext), Some(true));
}

// --- DAT file ---

#[test]
fn dat_has_correct_chunk_order() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "/Contents/Test/track.mp3",
        Some(120.0),
        30_000,
        None,
        &[],
    );
    let tags = collect_chunk_tags(&dat);
    assert_eq!(
        tags,
        vec!["PPTH", "PVBR", "PQTZ", "PWAV", "PWV2", "PCOB", "PCOB"],
        "DAT chunk order must match reference"
    );
}

#[test]
fn dat_without_path_skips_ppth() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        Some(120.0),
        30_000,
        None,
        &[],
    );
    let tags = collect_chunk_tags(&dat);
    assert_eq!(tags[0], "PVBR");
}

#[test]
fn dat_pqtz_beat_count_matches_bpm_and_duration() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        Some(120.0),
        30_000,
        None,
        &[],
    );
    let pqtz = anlz_chunk_payload(&dat, b"PQTZ").expect("PQTZ chunk");
    assert_eq!(pqtz.len(), 61 * 8, "120 BPM × 30s = 61 beats × 8 bytes");
}

#[test]
fn dat_pqtz_header_matches_rekordbox_layout() {
    // From a rekordbox export of a track with 649 beats: unknown1, unknown2,
    // then the beat count (0x289), which differs here.
    let rekordbox: [u8; 12] = [0, 0, 0, 0, 0, 0x08, 0, 0, 0, 0, 0x02, 0x89];
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        Some(140.0),
        277_820,
        Some(53),
        &[],
    );
    let pos = dat.windows(4).position(|w| w == b"PQTZ").unwrap();
    assert_eq!(&dat[pos + 12..pos + 20], &rekordbox[..8]);
    assert!(!has_misplaced_pqtz_header(&dat));
}

fn bundle_at(bpm: f64, first_beat_ms: u32) -> (Vec<u8>, Vec<u8>) {
    let waveform = WaveformData::from_peaks(vec![128; 400]);
    (
        build_anlz_dat_file(&waveform, "", Some(bpm), 200_000, Some(first_beat_ms), &[]),
        build_anlz_ext_file(&waveform, "", Some(bpm), 200_000, Some(first_beat_ms), &[]),
    )
}

/// An `.EXT` whose first `PCO2` claims to run past the end of the file,
/// and where that chunk starts.
fn ext_damaged_at_pco2() -> (Vec<u8>, Vec<u8>, usize) {
    let (_, ext) = bundle_at(120.0, 437);
    let at = anlz_chunks(&ext)
        .find(|chunk| &chunk.tag == b"PCO2")
        .expect("PCO2")
        .range
        .start;
    let mut damaged = ext.clone();
    damaged[at + 8..at + 12].copy_from_slice(&u32::MAX.to_be_bytes());
    (ext, damaged, at)
}

#[test]
fn only_a_grid_that_changes_tempo_has_a_bpm_range() {
    let (constant, _) = bundle_at(128.0, 125);
    assert_eq!(bpm_range_from_anlz(&constant), None);
    // A file without a grid at all has no range either.
    assert_eq!(bpm_range_from_anlz(&build_anlz_file_header()), None);

    // Raise the tempo of the grid's second half to 130.00 BPM.
    let range = anlz_chunks(&constant)
        .find(|chunk| &chunk.tag == b"PQTZ")
        .expect("PQTZ")
        .range;
    let body = range.start + read_u32_be_at(&constant, range.start + 4).unwrap() as usize;
    let beats = (range.end - body) / 8;
    assert!(beats >= 2);
    let mut variable = constant;
    for beat in beats / 2..beats {
        variable[body + beat * 8 + 2..body + beat * 8 + 4]
            .copy_from_slice(&13_000u16.to_be_bytes());
    }
    assert_eq!(bpm_range_from_anlz(&variable), Some((128.0, 130.0)));
    // The first beat is still read from the same file.
    assert_eq!(read_first_beat_from_anlz(&variable), Some(125));
}

#[test]
fn a_short_pqt2_header_has_no_first_beat_or_tempo() {
    let file = |header: &[u8]| {
        let mut file = super::build_anlz_file_header();
        append_anlz_chunk(&mut file, b"PQT2", header, &[0xAA; 16]);
        file
    };
    // First beat 2 at 120.00 BPM, 1234 ms, at chunk offsets 24..32.
    let mut header = vec![0u8; 44];
    header[12..20].copy_from_slice(&[0, 2, 0x2E, 0xE0, 0, 0, 0x04, 0xD2]);
    let full = file(&header);
    assert_eq!(read_first_beat_from_anlz(&full), Some(1234));
    assert_eq!(read_beatgrid_tempo_from_anlz(&full), Some(12_000));
    // Cut off before the first beat's time: it isn't read from the payload.
    let short = file(&header[..14]);
    assert_eq!(read_first_beat_from_anlz(&short), None);
    assert_eq!(read_beatgrid_tempo_from_anlz(&short), None);
}

#[test]
fn every_reader_stops_at_a_damaged_chunk() {
    use super::{anlz_chunk_payload, row_waveform_from_anlz_bytes};
    let (ext, damaged, at) = ext_damaged_at_pco2();
    assert!(anlz_chunk_payload(&ext, b"PWV5").is_some());

    // Chunks before the damage read; nothing after it does, not even a
    // chunk whose header is intact.
    assert!(anlz_chunk_payload(&damaged, b"PWV3").is_some());
    assert!(row_waveform_from_anlz_bytes(&damaged).is_some());
    assert_eq!(anlz_chunk_payload(&damaged, b"PWV5"), None);
    assert_eq!(anlz_chunk_payload(&damaged, b"PWV4"), None);
    let mut chunks = anlz_chunks(&damaged);
    assert!(chunks.by_ref().all(|chunk| chunk.range.end <= at));
    assert_eq!(chunks.end(), at);
    assert!(!chunks.complete());
    assert_eq!(anlz_chunk_ranges(&damaged), None);
    assert_eq!(has_pvb2_chunk(&damaged), None);

    // A rewrite keeps the damaged tail as it is.
    let renamed = ensure_ppth_chunk(&damaged, "/Contents/a.mp3");
    assert!(renamed.ends_with(&damaged[at..]));
    assert_eq!(
        ppth_path_from_anlz(&renamed).as_deref(),
        Some("/Contents/a.mp3")
    );
    assert_eq!(u32_at(&renamed, 8) as usize, renamed.len());
}

#[test]
fn readers_ignore_the_file_length_in_the_header() {
    use super::anlz_chunk_payload;
    let (dat, ext) = bundle_at(120.0, 437);
    for (file, tag) in [(&dat, b"PQTZ"), (&ext, b"PWV5")] {
        let mut wrong = file.clone();
        wrong[8..12].copy_from_slice(&1u32.to_be_bytes());
        assert_eq!(
            anlz_chunk_payload(&wrong, tag),
            anlz_chunk_payload(file, tag)
        );
        assert!(anlz_chunk_ranges(&wrong).is_some());
    }
}

#[test]
fn a_file_walks_cleanly_only_when_its_chunks_end_at_its_end() {
    use super::anlz_file_walks_cleanly;
    let (dat, ext) = bundle_at(120.0, 437);
    let (_, damaged, _) = ext_damaged_at_pco2();
    let mut trailing = ext.clone();
    trailing.extend_from_slice(&[1, 2, 3]);
    let mut header_only = dat[..28].to_vec();
    header_only[8..12].copy_from_slice(&28u32.to_be_bytes());
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    for (name, bytes, clean) in [
        ("dat.DAT", dat.as_slice(), true),
        ("ext.EXT", ext.as_slice(), true),
        ("header.DAT", header_only.as_slice(), true),
        ("damaged.EXT", damaged.as_slice(), false),
        ("truncated.EXT", &ext[..ext.len() - 3], false),
        ("trailing.EXT", trailing.as_slice(), false),
        (
            "audio.DAT",
            b"ID3 not an analysis file at all".as_slice(),
            false,
        ),
    ] {
        assert_eq!(anlz_file_walks_cleanly(&file(name, bytes)), clean, "{name}");
    }
    assert!(!anlz_file_walks_cleanly(&dir.path().join("gone.DAT")));
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

#[test]
fn pqt2_matches_rekordbox_layout_and_checksum() {
    let (dat, ext) = bundle_at(131.82, 295);
    let beats = pqtz_beats(&dat).unwrap();
    let pos = ext.windows(4).position(|w| w == b"PQT2").unwrap();
    let header = &ext[pos..pos + 56];
    assert_eq!(u32_at(header, 4), 56);
    assert_eq!(u32_at(header, 16), 0x0100_0002);
    let entry = |at: usize| {
        (
            u16::from_be_bytes([header[at], header[at + 1]]),
            u16::from_be_bytes([header[at + 2], header[at + 3]]),
            u32_at(header, at + 4),
        )
    };
    assert_eq!(entry(24), beats[0]);
    assert_eq!(entry(32), *beats.last().unwrap());
    assert_eq!(u32_at(header, 40), beats.len() as u32);
    let sum: u32 = beats
        .iter()
        .map(|(n, t, ms)| u32::from(*n) + u32::from(*t) + ms)
        .sum();
    assert_eq!(u32_at(header, 44), sum);
    assert_eq!(&header[48..56], &[0; 8]);
    assert_eq!(pqt2_checksum_ok(&dat, &ext), Some(true));

    // The body is each beat's microseconds; PQTZ holds the floored ms.
    let body = anlz_chunk_payload(&ext, b"PQT2").unwrap();
    let interval_us = 60_000_000.0 / 131.82;
    for (i, (&(_, _, ms), us)) in beats.iter().zip(body.as_chunks::<2>().0).enumerate() {
        let exact = 295_000 + (i as f64 * interval_us).round() as u64;
        let us = u64::from(u16::from_be_bytes([us[0], us[1]]));
        assert!(us < 1000);
        assert_eq!(u64::from(ms) * 1000 + us, exact, "beat {i}");
    }
}

#[test]
fn pqt2_body_reproduces_a_rekordbox_100_bpm_grid() {
    // rekordbox: beats at 355.102 ms + n × 600 ms, every body entry 0x66.
    let grid = BeatGrid {
        first_beat_number: 3,
        tempo_x100: 10_000,
        first_us: 355_102,
        interval_us: 600_000.0,
        num_beats: 398,
    };
    let chunk = pqt2_chunk(&grid).unwrap();
    let body = &chunk[56..];
    assert!(body.as_chunks::<2>().0.iter().all(|e| e == &[0x00, 0x66]));
    assert_eq!(u32_at(&chunk, 24 + 4), 355);
    assert_eq!(u32_at(&chunk, 32 + 4), 238_555);
    assert_eq!(&chunk[24..26], &[0, 3]);
}

#[test]
fn checks_on_the_chunks_read_match_checks_on_the_whole_file() {
    let (dat, ext) = bundle_at(120.0, 437);
    let pqtz = dat.windows(4).position(|w| w == b"PQTZ").unwrap();
    let mut old_dat = dat.clone();
    old_dat[pqtz + 12..pqtz + 20].copy_from_slice(&PQTZ_HEADER_MISPLACED);
    let pqt2 = ext.windows(4).position(|w| w == b"PQT2").unwrap();
    let mut zero_sum_ext = ext.clone();
    zero_sum_ext[pqt2 + 44..pqt2 + 48].fill(0);
    // Cut inside the last chunk: a whole-file walk fails on it.
    let truncated_ext = ext[..ext.len() - 3].to_vec();
    // Bytes after the last chunk too few for a chunk header.
    let mut trailing_ext = ext.clone();
    trailing_ext.extend_from_slice(&[1, 2, 3]);

    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let all = [*b"PQTZ", *b"PQT2", *b"PVBR", *b"PVB2"];
    for (dat_bytes, ext_bytes) in [
        (&dat, &ext),
        (&old_dat, &zero_sum_ext),
        (&dat, &truncated_ext),
        (&dat, &trailing_ext),
    ] {
        let dat_read = read_anlz_chunks(&file("t.DAT", dat_bytes), &all).unwrap();
        let ext_read = read_anlz_chunks(&file("t.EXT", ext_bytes), &all).unwrap();
        assert!(
            dat_read.len() < dat_bytes.len(),
            "the waveforms were skipped"
        );
        assert_eq!(
            has_misplaced_pqtz_header(&dat_read),
            has_misplaced_pqtz_header(dat_bytes)
        );
        assert_eq!(
            read_beatgrid_tempo_from_anlz(&dat_read),
            read_beatgrid_tempo_from_anlz(dat_bytes)
        );
        assert_eq!(
            read_beatgrid_tempo_from_anlz(&ext_read),
            read_beatgrid_tempo_from_anlz(ext_bytes)
        );
        assert_eq!(
            pqt2_checksum_ok(&dat_read, &ext_read),
            pqt2_checksum_ok(dat_bytes, ext_bytes)
        );
        assert_eq!(has_pvb2_chunk(&ext_read), has_pvb2_chunk(ext_bytes));
        assert_eq!(pvbr_total_samples(&dat_read), pvbr_total_samples(dat_bytes));
    }
    assert!(has_misplaced_pqtz_header(
        &read_anlz_chunks(&file("o.DAT", &old_dat), &[*b"PQTZ"]).unwrap()
    ));
    assert_eq!(
        pqt2_checksum_ok(&dat, &truncated_ext),
        None,
        "the truncated case is one a whole-file walk rejects"
    );
}

#[test]
fn pre_0_3_7_grids_are_rebuilt_from_their_own_beats() {
    let (dat, ext) = bundle_at(120.0, 437);
    // As a pre-0.3.7 app wrote them: PQTZ value two bytes early, PQT2
    // without checksum and with the old `(i % 4, 0)` body.
    let mut old_dat = dat.clone();
    let pqtz = old_dat.windows(4).position(|w| w == b"PQTZ").unwrap();
    old_dat[pqtz + 12..pqtz + 20].copy_from_slice(&PQTZ_HEADER_MISPLACED);
    let mut old_ext = ext.clone();
    let pqt2 = old_ext.windows(4).position(|w| w == b"PQT2").unwrap();
    old_ext[pqt2 + 44..pqt2 + 48].fill(0);
    let count = u32_at(&old_ext, pqt2 + 40) as usize;
    for i in 0..count {
        let at = pqt2 + 56 + i * 2;
        old_ext[at..at + 2].copy_from_slice(&[(i % 4) as u8, 0]);
    }
    assert!(has_misplaced_pqtz_header(&old_dat));
    assert_eq!(pqt2_checksum_ok(&old_dat, &old_ext), Some(false));

    let grid = beat_grid_from_pqtz(&old_dat).expect("constant-tempo grid");
    assert_eq!(with_beat_grid(&old_dat, &grid), Some(dat));
    assert_eq!(with_beat_grid(&old_ext, &grid), Some(ext));
}

#[test]
fn grid_rebuild_keeps_beats_whose_tempo_field_is_rounded() {
    // 127.996 BPM is stored as 128.00; following the field would drift
    // by over 10 ms by the end, so the beats' own spacing is used.
    let (dat, _) = bundle_at(127.996, 0);
    let grid = beat_grid_from_pqtz(&dat).expect("grid");
    let rebuilt = pqtz_beats(&with_beat_grid(&dat, &grid).unwrap()).unwrap();
    for (old, new) in pqtz_beats(&dat).unwrap().iter().zip(&rebuilt) {
        assert!(old.2.abs_diff(new.2) <= 1, "{old:?} vs {new:?}");
    }
}

#[test]
fn dat_pqtz_beat_entries_have_correct_format() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        Some(120.0),
        10_000,
        Some(0),
        &[],
    );
    let pqtz = anlz_chunk_payload(&dat, b"PQTZ").expect("PQTZ chunk");
    assert_eq!(pqtz.len(), 21 * 8);

    let beat_num = u16::from_be_bytes([pqtz[0], pqtz[1]]);
    let tempo = u16::from_be_bytes([pqtz[2], pqtz[3]]);
    let time = u32::from_be_bytes([pqtz[4], pqtz[5], pqtz[6], pqtz[7]]);
    assert_eq!(beat_num, 1);
    assert_eq!(tempo, 12000);
    assert_eq!(time, 0);

    // Fifth beat: beat_number=1 (wraps 4→1), time ≈ 2000ms
    let beat5 = &pqtz[4 * 8..5 * 8];
    assert_eq!(u16::from_be_bytes([beat5[0], beat5[1]]), 1);
    assert_eq!(
        u32::from_be_bytes([beat5[4], beat5[5], beat5[6], beat5[7]]),
        2000
    );
}

#[test]
fn dat_pwav_encoding() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![100; 100]),
        "",
        None,
        30_000,
        None,
        &[],
    );
    let pwav = anlz_chunk_payload(&dat, b"PWAV").expect("PWAV");
    assert_eq!(pwav.len(), 400);
    for &b in pwav {
        let height = b & 0x1F;
        let whiteness = (b >> 5) & 0x07;
        assert!(height <= 31);
        assert!(whiteness <= 7);
    }
}

#[test]
fn dat_pwv2_encoding() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![100; 100]),
        "",
        None,
        30_000,
        None,
        &[],
    );
    let pwv2 = anlz_chunk_payload(&dat, b"PWV2").expect("PWV2");
    assert_eq!(pwv2.len(), 100);
    for &b in pwv2 {
        let height = b & 0x0F;
        let upper = (b >> 4) & 0x0F;
        assert!(height <= 15, "PWV2 height must be 0-15");
        assert_eq!(upper, 0, "PWV2 upper nibble must be 0");
    }
}

#[test]
fn preview_resampling_preserves_transient_spikes() {
    let mut peaks = vec![8u8; 400];
    for i in (0..400).step_by(50) {
        peaks[i] = 100;
    }
    let out = peaks_to_absolute_levels(&peaks, 100, 1.0, 31);
    let strong_bins = out.iter().filter(|&&v| v >= 20).count();
    assert!(
        strong_bins >= 6,
        "expected preserved spikes, got {strong_bins} strong bins"
    );
}

#[test]
fn energy_resampling_preserves_window_peaks() {
    let mut e = vec![5u8; 1200];
    for i in (20..1200).step_by(100) {
        e[i] = 120;
    }
    let out = resample_energy(&e, 120);
    let bright_bins = out.iter().filter(|&&v| v >= 60).count();
    assert!(
        bright_bins >= 8,
        "expected bright peak bins, got {bright_bins}"
    );
}

#[test]
fn dat_pcob_chunks_present() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        None,
        30_000,
        None,
        &[],
    );
    let tags = collect_chunk_tags(&dat);
    let pcob_count = tags.iter().filter(|t| *t == "PCOB").count();
    assert_eq!(pcob_count, 2, "DAT should have 2 empty PCOB chunks");
}

// --- EXT file ---

#[test]
fn ext_has_correct_chunk_order() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "/Contents/Test/track.mp3",
        Some(128.0),
        30_000,
        None,
        &[],
    );
    let tags = collect_chunk_tags(&ext);
    assert_eq!(
        tags,
        vec![
            "PPTH", "PWV3", "PCOB", "PCOB", "PCO2", "PCO2", "PQT2", "PWV5", "PWV4",
        ],
        "EXT chunk order must match reference (no PSSI: phrases are not analyzed)"
    );
}

#[test]
fn ext_pwv3_whiteness_uses_frequency_band_bits() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![80; 100]),
        "",
        None,
        10_000,
        None,
        &[],
    );
    let pwv3 = anlz_chunk_payload(&ext, b"PWV3").expect("PWV3");
    let mut saw_non7 = false;
    for &b in pwv3 {
        let whiteness = (b >> 5) & 0x07;
        assert!(whiteness <= 5, "PWV3 whiteness out of expected range");
        if whiteness != 7 {
            saw_non7 = true;
        }
    }
    assert!(
        saw_non7,
        "PWV3 should carry varying whiteness/frequency bands"
    );
}

#[test]
fn ext_pwv3_entry_count_scales_with_duration() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        None,
        30_000,
        None,
        &[],
    );
    let pwv3 = anlz_chunk_payload(&ext, b"PWV3").expect("PWV3");
    assert_eq!(
        pwv3.len(),
        4504,
        "30s detail count follows ceil(duration × 150) + 4"
    );
}

#[test]
fn ext_pwv5_same_entry_count_as_pwv3() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        None,
        30_000,
        None,
        &[],
    );
    let pwv3 = anlz_chunk_payload(&ext, b"PWV3").expect("PWV3");
    let pwv5 = anlz_chunk_payload(&ext, b"PWV5").expect("PWV5");
    assert_eq!(pwv5.len(), pwv3.len() * 2, "PWV5 = 2 bytes per PWV3 entry");
}

#[test]
fn ext_pwv4_has_1200_entries() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "",
        None,
        30_000,
        None,
        &[],
    );
    let pwv4 = anlz_chunk_payload(&ext, b"PWV4").expect("PWV4");
    assert_eq!(pwv4.len(), 7200, "1200 × 6 bytes");
}

#[test]
fn ext_pwv4_uses_nxs2_style_support_and_band_lanes() {
    // Bass-dominant input: high low energy, moderate mid, low high
    let waveform = WaveformData {
        peaks: vec![80; 200],
        bands: vec![0; 200],
        low_energy: vec![100; 200],
        mid_energy: vec![30; 200],
        high_energy: vec![10; 200],
        low_energy_full: vec![127; 200],
        mid_energy_full: vec![38; 200],
        high_energy_full: vec![13; 200],
        peak_level: 1.0,
        three_band: ThreeBandLevels::default(),
    };
    let ext = build_anlz_ext_file(&waveform, "", None, 30_000, None, &[]);
    let pwv4 = anlz_chunk_payload(&ext, b"PWV4").expect("PWV4");
    assert_eq!(pwv4.len(), 7200, "1200 × 6 bytes");

    // Check all entries stay in the expected NXS2-style lane ranges.
    let mut checked = 0;
    for entry in pwv4.chunks(6) {
        let b0 = entry[0]; // amplitude lane
        let b1 = entry[1]; // support/luminance lane
        let b2 = entry[2]; // background lane
        let b3 = entry[3]; // low lane
        let b4 = entry[4]; // mid
        let b5 = entry[5]; // front/intensity lane

        assert!(b0 <= 127, "byte0 out of range: {b0}");
        assert!(b2 <= 127, "byte2 out of range: {b2}");
        assert!(b3 <= 127, "byte3 out of range: {b3}");
        assert!(b4 <= 127, "byte4 out of range: {b4}");
        assert!(b5 <= 127, "byte5 out of range: {b5}");

        assert!(b1 >= 96, "support lane should keep a high baseline");
        if b3 > 0 || b4 > 0 || b5 > 0 {
            assert!(
                b3 > b4,
                "low ({b3}) should exceed mid ({b4}) for bass-dominant input"
            );
            assert!(b5 > 0, "front lane ({b5}) should remain populated");
            checked += 1;
        }
    }
    assert!(checked > 0, "should have non-zero frequency entries");
}

// --- 2EX file ---

#[test]
fn twoex_has_correct_chunk_order() {
    let twoex = build_anlz_2ex_file(
        &WaveformData::from_peaks(vec![128; 100]),
        "/Contents/Test/track.mp3",
        30_000,
    );
    let tags = collect_chunk_tags(&twoex);
    assert_eq!(
        tags,
        vec!["PPTH", "PWV7", "PWV6", "PWVC"],
        "2EX chunk order must match reference"
    );
}

#[test]
fn twoex_pwv7_is_3_bytes_per_entry() {
    let twoex = build_anlz_2ex_file(&WaveformData::from_peaks(vec![128; 100]), "", 30_000);
    let pwv7 = anlz_chunk_payload(&twoex, b"PWV7").expect("PWV7");
    assert_eq!(pwv7.len(), 4504 * 3);
}

#[test]
fn twoex_pwv6_has_1200_entries() {
    let twoex = build_anlz_2ex_file(&WaveformData::from_peaks(vec![128; 100]), "", 30_000);
    let pwv6 = anlz_chunk_payload(&twoex, b"PWV6").expect("PWV6");
    assert_eq!(pwv6.len(), 1200 * 3, "1200 × 3 bytes");
}

#[test]
fn twoex_bass_is_stored_in_the_first_lane() {
    let bass = [vec![0.8; 1504], vec![0.2; 1504], vec![0.1; 1504]];
    let waveform = WaveformData {
        three_band: ThreeBandLevels {
            peak: bass.clone(),
            rms: bass,
            full_peak: vec![0.8; 1504],
        },
        ..WaveformData::from_peaks(vec![80; 2400])
    };
    let twoex = build_anlz_2ex_file(&waveform, "", 10_000);
    let pwv7 = anlz_chunk_payload(&twoex, b"PWV7").expect("PWV7");
    assert_eq!(pwv7[300..303], [58, 16, 1]);
    let pwv6 = anlz_chunk_payload(&twoex, b"PWV6").expect("PWV6");
    assert_eq!(pwv6[300..303], [57, 27, 24]);
}

fn pulsed_waveform_for_band(
    bins: usize,
    bpm: f64,
    duration_ms: u64,
    first_beat_ms: u32,
    band: u8,
) -> WaveformData {
    let mut peaks = vec![5u8; bins];
    let mut low = vec![3u8; bins];
    let mut mid = vec![3u8; bins];
    let mut high = vec![3u8; bins];
    let interval = 60_000.0 / bpm;
    let mut t = first_beat_ms as f64;
    while t < duration_ms as f64 {
        let idx = ((t / duration_ms as f64) * bins as f64).round() as usize;
        if idx < bins {
            peaks[idx] = 90;
            match band {
                0 => low[idx] = 110,
                1 => mid[idx] = 110,
                _ => high[idx] = 110,
            }
        }
        t += interval;
    }
    WaveformData {
        peaks,
        bands: vec![3; bins],
        low_energy: low.clone(),
        mid_energy: mid.clone(),
        high_energy: high.clone(),
        low_energy_full: low,
        mid_energy_full: mid,
        high_energy_full: high,
        peak_level: 1.0,
        three_band: ThreeBandLevels::default(),
    }
}

#[test]
fn estimate_first_beat_handles_low_band_driven_beats() {
    let wf = pulsed_waveform_for_band(6000, 140.0, 180_000, 52, 0);
    let got = estimate_first_beat_ms(&wf, Some(140.0), 180_000);
    assert!(got.abs_diff(52) <= 20, "expected ~52ms, got {got}ms");
}

#[test]
fn estimate_first_beat_handles_mid_band_driven_beats() {
    let wf = pulsed_waveform_for_band(6000, 128.0, 210_000, 120, 1);
    let got = estimate_first_beat_ms(&wf, Some(128.0), 210_000);
    assert!(got.abs_diff(120) <= 25, "expected ~120ms, got {got}ms");
}

#[test]
fn estimate_first_beat_handles_high_band_driven_beats() {
    let wf = pulsed_waveform_for_band(6000, 90.0, 200_000, 165, 2);
    let got = estimate_first_beat_ms(&wf, Some(90.0), 200_000);
    assert!(got.abs_diff(165) <= 25, "expected ~165ms, got {got}ms");
}

// --- Structure consistency ---

#[test]
fn dat_structure_consistent() {
    verify_anlz_structure(
        &build_anlz_dat_file(
            &WaveformData::from_peaks(vec![128; 512]),
            "",
            Some(120.0),
            60_000,
            None,
            &[],
        ),
        "DAT",
    );
}

#[test]
fn ext_structure_consistent() {
    verify_anlz_structure(
        &build_anlz_ext_file(
            &WaveformData::from_peaks(vec![128; 512]),
            "",
            None,
            60_000,
            None,
            &[],
        ),
        "EXT",
    );
}

#[test]
fn twoex_structure_consistent() {
    verify_anlz_structure(
        &build_anlz_2ex_file(&WaveformData::from_peaks(vec![128; 512]), "", 60_000),
        "2EX",
    );
}

#[test]
fn all_files_consistent_with_empty_peaks() {
    verify_anlz_structure(
        &build_anlz_dat_file(&WaveformData::empty(), "", None, 30_000, None, &[]),
        "DAT-empty",
    );
    verify_anlz_structure(
        &build_anlz_ext_file(&WaveformData::empty(), "", None, 30_000, None, &[]),
        "EXT-empty",
    );
    verify_anlz_structure(
        &build_anlz_2ex_file(&WaveformData::empty(), "", 30_000),
        "2EX-empty",
    );
}

// --- PPTH ---

#[test]
fn ppth_encodes_utf16be_path() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 10]),
        "/Contents/Test/track.mp3",
        None,
        30_000,
        None,
        &[],
    );
    let ppth = anlz_chunk_payload(&dat, b"PPTH").expect("PPTH chunk");
    let u16s: Vec<u16> = ppth
        .chunks(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    let decoded = String::from_utf16(&u16s[..u16s.len() - 1]).expect("valid UTF-16");
    assert_eq!(decoded, "/Contents/Test/track.mp3");
}

#[test]
fn ppth_encodes_unicode_usb_path_as_utf16be() {
    let path = "/Contents/Fixture Ö Artist/Fixture Ä Album/03 - Entä jos Fixture.flac";
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 10]),
        path,
        None,
        30_000,
        None,
        &[],
    );
    assert_eq!(ppth_path_from_anlz(&dat).as_deref(), Some(path));
}

#[test]
fn ensure_ppth_chunk_inserts_unicode_path_before_existing_chunks() {
    let path = "/Contents/Fixture Ö Artist/Fixture Ä Album/05 - Mitä Fixture.flac";
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 10]),
        "",
        Some(120.0),
        30_000,
        None,
        &[],
    );
    assert_eq!(
        collect_chunk_tags(&dat).first().map(String::as_str),
        Some("PVBR")
    );

    let fixed = ensure_ppth_chunk(&dat, path);
    let tags = collect_chunk_tags(&fixed);
    assert_eq!(tags.first().map(String::as_str), Some("PPTH"));
    assert_eq!(tags.get(1).map(String::as_str), Some("PVBR"));
    assert_eq!(ppth_path_from_anlz(&fixed).as_deref(), Some(path));
}

// --- Bundle writer ---

#[test]
fn write_bundle_creates_three_files() {
    let dir = tempdir().unwrap();
    let paths = AnlzBundlePaths {
        dat_path: dir.path().join("ANLZ0000.DAT"),
        ext_path: dir.path().join("ANLZ0000.EXT"),
        twoex_path: dir.path().join("ANLZ0000.2EX"),
    };

    write_generated_anlz_bundle(
        &WaveformData::from_peaks(vec![128; 100]),
        &paths,
        "",
        None,
        30_000,
        None,
        &[],
    )
    .unwrap();

    assert!(paths.dat_path.is_file());
    assert!(paths.ext_path.is_file());
    assert!(paths.twoex_path.is_file());
    assert_eq!(&std::fs::read(&paths.dat_path).unwrap()[0..4], b"PMAI");
    assert_eq!(&std::fs::read(&paths.ext_path).unwrap()[0..4], b"PMAI");
    assert_eq!(&std::fs::read(&paths.twoex_path).unwrap()[0..4], b"PMAI");
}

#[test]
fn with_seek_index_fills_pvbr_in_place_and_keeps_other_chunks() {
    let dat = build_anlz_dat_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "",
        Some(128.0),
        30_000,
        None,
        &[],
    );
    assert_eq!(pvbr_total_samples(&dat), Some(0));
    let mut payload = vec![0u8; PVBR_PAYLOAD_LEN];
    payload[4..8].copy_from_slice(&417u32.to_be_bytes());
    payload[PVBR_PAYLOAD_LEN - 4..].copy_from_slice(&11_520u32.to_be_bytes());

    let patched = with_seek_index(&dat, &SeekIndex::Pvbr(payload.clone())).unwrap();
    assert_eq!(patched.len(), dat.len());
    assert_eq!(pvbr_total_samples(&patched), Some(11_520));
    assert_eq!(
        anlz_chunk_payload(&patched, b"PVBR").unwrap(),
        payload.as_slice()
    );
    assert_eq!(collect_chunk_tags(&patched), collect_chunk_tags(&dat));
    for tag in [b"PQTZ", b"PWAV", b"PWV2"] {
        assert_eq!(
            anlz_chunk_payload(&patched, tag),
            anlz_chunk_payload(&dat, tag)
        );
    }
}

#[test]
fn with_seek_index_appends_or_replaces_pvb2_at_the_end() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "",
        Some(128.0),
        30_000,
        None,
        &[],
    );
    assert_eq!(has_pvb2_chunk(&ext), Some(false));
    let chunk = |entries: u32| super::Pvb2Chunk {
        header: [&[0u8; 12][..], &entries.to_be_bytes(), &20u32.to_be_bytes()].concat(),
        payload: vec![0u8; entries as usize * 20],
    };

    let once = with_seek_index(&ext, &SeekIndex::Pvb2(chunk(3))).unwrap();
    assert_eq!(has_pvb2_chunk(&once), Some(true));
    let mut tags = collect_chunk_tags(&ext);
    tags.push("PVB2".to_string());
    assert_eq!(collect_chunk_tags(&once), tags);
    assert_eq!(read_u32_be_at(&once, 8), Some(once.len() as u32));

    let twice = with_seek_index(&once, &SeekIndex::Pvb2(chunk(5))).unwrap();
    assert_eq!(collect_chunk_tags(&twice), tags);
    assert_eq!(anlz_chunk_payload(&twice, b"PVB2").unwrap().len(), 5 * 20);
    assert_eq!(&twice[28..ext.len()], &ext[28..]);
}

#[test]
fn fill_seek_index_writes_mp3_pvbr_and_flac_pvb2_once() {
    let dir = tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio");
    let dat_path = dir.path().join("A.DAT");
    let ext_path = dir.path().join("A.EXT");
    let waveform = WaveformData::from_peaks(vec![128; 400]);
    let dat = build_anlz_dat_file(&waveform, "", Some(120.0), 30_000, None, &[]);
    let ext = build_anlz_ext_file(&waveform, "", Some(120.0), 30_000, None, &[]);
    std::fs::write(&dat_path, &dat).unwrap();
    std::fs::write(&ext_path, &ext).unwrap();

    // MP3: the `.DAT`'s PVBR, in place.
    let mp3 = fixtures.join("embedded/track_embedded.mp3");
    assert_eq!(
        fill_seek_index(&dat_path, &mp3, SeekAudio::Mp3).unwrap(),
        SeekFill::Filled
    );
    let filled = std::fs::read(&dat_path).unwrap();
    assert!(pvbr_total_samples(&filled).is_some_and(|total| total > 0));
    assert_eq!(filled.len(), dat.len());
    assert_eq!(
        fill_seek_index(&dat_path, &mp3, SeekAudio::Mp3).unwrap(),
        SeekFill::AlreadySet
    );

    // FLAC: the `.EXT`'s PVB2, appended.
    let flac = fixtures.join("formats/track_format_flac.flac");
    assert_eq!(has_pvb2_chunk(&ext), Some(false));
    assert_eq!(
        fill_seek_index(&dat_path, &flac, SeekAudio::Flac).unwrap(),
        SeekFill::Filled
    );
    assert_eq!(
        has_pvb2_chunk(&std::fs::read(&ext_path).unwrap()),
        Some(true)
    );
    assert_eq!(
        fill_seek_index(&dat_path, &flac, SeekAudio::Flac).unwrap(),
        SeekFill::AlreadySet
    );
}

#[test]
fn with_seek_index_refuses_a_damaged_file() {
    let mut dat = build_anlz_dat_file(&WaveformData::empty(), "", None, 30_000, None, &[]);
    let len = dat.len();
    dat.truncate(len - 3);
    assert_eq!(pvbr_total_samples(&dat), None);
    assert!(with_seek_index(&dat, &SeekIndex::Pvbr(vec![0; PVBR_PAYLOAD_LEN])).is_none());
}

// --- Cue points ---

fn sample_cues() -> Vec<AnlzCue> {
    vec![
        AnlzCue {
            position_ms: 1_000,
            hot_cue: 0,
            comment: "Intro".to_string(),
            ..AnlzCue::default()
        },
        AnlzCue {
            position_ms: 64_000,
            hot_cue: 0,
            ..AnlzCue::default()
        },
        AnlzCue {
            position_ms: 2_000,
            hot_cue: 1,
            color_id: 2,
            color_rgb: (0xE1, 0x24, 0x24),
            color_code: 2,
            comment: "Drop".to_string(),
        },
        AnlzCue {
            position_ms: 128_000,
            hot_cue: 3,
            color_id: 5,
            color_rgb: (0x4E, 0xB6, 0x48),
            color_code: 5,
            ..AnlzCue::default()
        },
    ]
}

#[test]
fn empty_cue_chunks_match_previous_placeholder_bytes() {
    // The historical empty placeholders: PCOB header type + memory_count
    // 0xFFFFFFFF, PCO2 header type only.
    let pcob = pcob_chunk(1, &[]);
    assert_eq!(&pcob[0..4], b"PCOB");
    assert_eq!(read_u32_be(&pcob, 4), 0x18); // len_header
    assert_eq!(read_u32_be(&pcob, 8), 0x18); // len_tag (no entries)
    assert_eq!(read_u32_be(&pcob, 12), 1); // type
    assert_eq!(read_u32_be(&pcob, 20), 0xFFFF_FFFF); // memory_count

    let pco2 = pco2_chunk(0, &[]);
    assert_eq!(&pco2[0..4], b"PCO2");
    assert_eq!(read_u32_be(&pco2, 4), 0x14);
    assert_eq!(read_u32_be(&pco2, 8), 0x14);
    assert_eq!(read_u32_be(&pco2, 12), 0); // type
}

#[test]
fn pcpt_entry_is_56_bytes_with_expected_fields() {
    let pcob = pcob_chunk(1, &sample_cues());
    // sample_cues has two hot cues (slots 1 and 3), sorted by slot.
    assert_eq!(read_u32_be(&pcob, 12), 1); // type
    assert_eq!(u16::from_be_bytes([pcob[18], pcob[19]]), 2); // len_cues
    // Hot list: real Rekordbox always writes the 0xFFFFFFFF sentinel here,
    // regardless of entry count.
    assert_eq!(read_u32_be(&pcob, 20), 0xFFFF_FFFF); // memory_count
    let body = &pcob[24..];
    assert_eq!(&body[0..4], b"PCPT");
    assert_eq!(read_u32_be(body, 4), 0x1C); // len_header
    assert_eq!(read_u32_be(body, 8), 0x38); // len_entry
    assert_eq!(read_u32_be(body, 12), 1); // hot_cue slot
    assert_eq!(read_u32_be(body, 16), 0); // status (always 0)
    assert_eq!(read_u32_be(body, 20), 0x0001_0000); // unknown1
    assert_eq!(body[28], 1); // type = point
    assert_eq!(&body[29..32], &[0x00, 0x03, 0xe8]); // reserved constant
    assert_eq!(read_u32_be(body, 32), 2_000); // time
    assert_eq!(read_u32_be(body, 36), 0xFFFF_FFFF); // loop_time
}

#[test]
fn pcob_memory_count_matches_real_rekordbox_semantics() {
    // Memory list, 2 entries (sample_cues has two memory points):
    // real Rekordbox writes `count - 1` when non-empty.
    let mem_pcob = pcob_chunk(0, &sample_cues());
    assert_eq!(read_u32_be(&mem_pcob, 20), 1); // memory_count = count - 1

    // Memory list, empty: sentinel, unchanged from before.
    let empty_mem_pcob = pcob_chunk(0, &[]);
    assert_eq!(read_u32_be(&empty_mem_pcob, 20), 0xFFFF_FFFF);

    // Hot list, empty: sentinel too.
    let empty_hot_pcob = pcob_chunk(1, &[]);
    assert_eq!(read_u32_be(&empty_hot_pcob, 20), 0xFFFF_FFFF);
}

#[test]
fn pcp2_entry_encodes_comment_and_rgb() {
    let pco2 = pco2_chunk(1, &sample_cues());
    let body = &pco2[20..];
    assert_eq!(&body[0..4], b"PCP2");
    assert_eq!(read_u32_be(body, 4), 0x10); // len_header
    let len_entry = read_u32_be(body, 8) as usize;
    assert_eq!(len_entry, body.len().min(len_entry));
    assert_eq!(len_entry % 4, 0, "entry length must be 4-byte aligned");
    assert_eq!(read_u32_be(body, 12), 1); // hot_cue
    assert_eq!(body[16], 1); // type
    assert_eq!(&body[17..20], &[0x00, 0x03, 0xe8]); // reserved constant
    assert_eq!(read_u32_be(body, 20), 2_000); // time
    assert_eq!(body[28], 2); // color_id
    assert_eq!(body[29], 1); // reserved constant
    let len_comment = read_u32_be(body, 40) as usize;
    assert_eq!(len_comment, ("Drop".encode_utf16().count() + 1) * 2);
    let comment_units: Vec<u16> = body[44..44 + len_comment - 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes(*c))
        .collect();
    assert_eq!(String::from_utf16_lossy(&comment_units), "Drop");
    // color_code + RGB follow the NUL-terminated comment
    let rgb_off = 44 + len_comment;
    assert_eq!(body[rgb_off], 2); // color_code
    assert_eq!(&body[rgb_off + 1..rgb_off + 4], &[0xE1, 0x24, 0x24]);
}

// Hot cue A as a CDJ-2000NXS2 (firmware 1.87) wrote it: color_id and
// color_code 0, the colour only in the RGB after the (empty) comment.
#[test]
fn cdj_written_pcp2_keeps_its_rgb() {
    let words: [u32; 22] = [
        0x5043_5032,
        0x10,
        0x58,
        1,
        0x0100_0096,
        0x17,
        0,
        0x0003_0000,
        0,
        0,
        0,
        0x00ff_0017,
        0,
        0x1000,
        0,
        0,
        0,
        0x058c,
        0,
        0,
        0x1000,
        0,
    ];
    let entry: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
    let cue = parse_pcp2_entry(&entry).expect("parses");
    assert_eq!((cue.hot_cue, cue.position_ms), (1, 23));
    assert_eq!((cue.color_id, cue.color_code), (0, 0));
    assert_eq!(cue.color_rgb, (0xff, 0x00, 0x17));
    assert_eq!(cue.comment, "");
}

#[test]
fn cues_round_trip_through_ext_file() {
    let ext = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "",
        Some(128.0),
        180_000,
        Some(0),
        &sample_cues(),
    );
    verify_anlz_structure(&ext, "EXT with cues");

    let decoded = read_cues_from_anlz(&ext);
    assert_eq!(decoded.len(), 4);

    let mut memory: Vec<_> = decoded.iter().filter(|c| c.hot_cue == 0).collect();
    memory.sort_by_key(|c| c.position_ms);
    assert_eq!(memory[0].position_ms, 1_000);
    assert_eq!(memory[0].comment, "Intro");
    assert_eq!(memory[1].position_ms, 64_000);

    let hot: Vec<_> = decoded.iter().filter(|c| c.hot_cue != 0).collect();
    assert_eq!(hot.len(), 2);
    let drop = hot.iter().find(|c| c.hot_cue == 1).expect("slot 1");
    assert_eq!(drop.position_ms, 2_000);
    assert_eq!(drop.color_id, 2);
    assert_eq!(drop.comment, "Drop");
}

#[test]
fn apply_analysis_edits_injects_cues_and_shifts_beatgrid_only() {
    let plain = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "/Contents/x.mp3",
        Some(120.0),
        120_000,
        None,
        &[],
    );
    let before_tags = collect_chunk_tags(&plain);

    let edited = apply_analysis_edits_to_anlz(
        &plain,
        &AnlzAnalysisEdits {
            bpm: Some(120.0),
            duration_ms: Some(120_000),
            first_beat_ms: Some(250),
            cues: Some(&sample_cues()),
        },
    );

    // Chunk order and every non-cue / non-beatgrid chunk are unchanged.
    assert_eq!(collect_chunk_tags(&edited), before_tags);
    for tag in [b"PPTH", b"PWV3", b"PWV5", b"PWV4"] {
        assert_eq!(
            anlz_chunk_payload(&plain, tag),
            anlz_chunk_payload(&edited, tag),
            "{} must be byte-identical",
            String::from_utf8_lossy(tag)
        );
    }
    // PQT2 beat times moved.
    assert_ne!(
        anlz_chunk_payload(&plain, b"PQT2"),
        anlz_chunk_payload(&edited, b"PQT2"),
    );
    // Cues now decode back out.
    assert_eq!(read_cues_from_anlz(&edited).len(), 4);
    assert!(read_cues_from_anlz(&plain).is_empty());
    verify_anlz_structure(&edited, "edited EXT");
}

#[test]
fn no_bpm_writes_no_beat_grid() {
    let waveform = WaveformData::from_peaks(vec![128; 400]);
    let dat = build_anlz_dat_file(&waveform, "/Contents/x.mp3", None, 120_000, None, &[]);
    let ext = build_anlz_ext_file(&waveform, "/Contents/x.mp3", None, 120_000, None, &[]);
    verify_anlz_structure(&dat, "no-bpm DAT");
    verify_anlz_structure(&ext, "no-bpm EXT");
    assert!(anlz_chunk_payload(&dat, b"PQTZ").is_none());
    assert!(anlz_chunk_payload(&ext, b"PQT2").is_none());
    assert_eq!(read_beatgrid_tempo_from_anlz(&dat), None);
    // The waveforms are still there.
    assert!(anlz_chunk_payload(&dat, b"PWAV").is_some());
    assert!(anlz_chunk_payload(&ext, b"PWV5").is_some());
}

#[test]
fn apply_analysis_edits_without_bpm_keeps_the_grid_and_applies_cues() {
    let plain = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "/Contents/x.mp3",
        Some(128.0),
        120_000,
        None,
        &[],
    );
    let edited = apply_analysis_edits_to_anlz(
        &plain,
        &AnlzAnalysisEdits {
            bpm: None,
            duration_ms: Some(120_000),
            first_beat_ms: Some(250),
            cues: Some(&sample_cues()),
        },
    );
    assert_eq!(
        anlz_chunk_payload(&plain, b"PQT2"),
        anlz_chunk_payload(&edited, b"PQT2"),
        "no known tempo: the grid must not be rebuilt"
    );
    assert_eq!(read_beatgrid_tempo_from_anlz(&edited), Some(12_800));
    assert_eq!(read_cues_from_anlz(&edited).len(), 4);
    verify_anlz_structure(&edited, "edited EXT");
}

#[test]
fn apply_analysis_edits_without_duration_keeps_the_grid() {
    let plain = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "/Contents/x.mp3",
        Some(128.0),
        120_000,
        None,
        &[],
    );
    let edited = apply_analysis_edits_to_anlz(
        &plain,
        &AnlzAnalysisEdits {
            bpm: Some(140.0),
            duration_ms: None,
            first_beat_ms: Some(250),
            cues: Some(&sample_cues()),
        },
    );
    assert_eq!(
        anlz_chunk_payload(&plain, b"PQT2"),
        anlz_chunk_payload(&edited, b"PQT2"),
        "no known length: the grid must not be rebuilt"
    );
    assert_eq!(read_cues_from_anlz(&edited).len(), 4);
    verify_anlz_structure(&edited, "edited EXT");
}

#[test]
fn apply_analysis_edits_rebuilds_beatgrid_from_bpm_alone() {
    // Simulates a bundle whose beat grid was baked with a stale tempo:
    // built at 120 BPM with an explicit anchor at 0ms.
    let plain = build_anlz_ext_file(
        &WaveformData::from_peaks(vec![128; 400]),
        "/Contents/x.mp3",
        Some(120.0),
        120_000,
        Some(0),
        &[],
    );
    assert_eq!(read_beatgrid_tempo_from_anlz(&plain), Some(12_000));

    // A bpm-only correction -- no cues, no explicit first_beat_ms, which
    // is exactly the shape of a track re-analyzed to the right tempo
    // with no confident first-beat -- must still rebuild the grid.
    let edited = apply_analysis_edits_to_anlz(
        &plain,
        &AnlzAnalysisEdits {
            bpm: Some(140.0),
            duration_ms: Some(120_000),
            first_beat_ms: None,
            cues: None,
        },
    );

    assert_eq!(read_beatgrid_tempo_from_anlz(&edited), Some(14_000));
    // The anchor already embedded in the bundle (0ms) is preserved,
    // wrapped to the new tempo's beat interval -- not discarded.
    assert_eq!(read_first_beat_from_anlz(&edited), Some(0));
    for tag in [b"PPTH", b"PWV3", b"PWV5", b"PWV4"] {
        assert_eq!(
            anlz_chunk_payload(&plain, tag),
            anlz_chunk_payload(&edited, tag),
            "{} must be byte-identical",
            String::from_utf8_lossy(tag)
        );
    }
    verify_anlz_structure(&edited, "bpm-only edited EXT");

    // A no-op edit (nothing to change) still returns the input verbatim.
    let untouched = apply_analysis_edits_to_anlz(
        &plain,
        &AnlzAnalysisEdits {
            bpm: None,
            duration_ms: None,
            first_beat_ms: None,
            cues: None,
        },
    );
    assert_eq!(untouched, plain);
}

#[test]
fn a_waveform_of_2400_bins_stretched_to_the_detail_length_is_told_apart() {
    // What the USB repairs drew with up to 0.6.6.
    let bins = 2400;
    let duration_ms = 222_000;
    // What the USB repairs drew up to 0.6.6.
    let drawn = build_anlz_ext_file(&varied_waveform(bins, 0), "", None, duration_ms, None, &[]);
    assert_eq!(pwv3_stretched_from_bins(&drawn, bins), Some(true));
    // What analysis (and rekordbox) draw: one value per detail entry.
    let detail = detail_entry_count(duration_ms) as usize;
    let analyzed = build_anlz_ext_file(
        &varied_waveform(detail, 0),
        "",
        None,
        duration_ms,
        None,
        &[],
    );
    assert_eq!(pwv3_stretched_from_bins(&analyzed, bins), Some(false));
    // Silence is constant over its bins whoever drew it.
    let flat = WaveformData {
        peaks: vec![40; bins],
        bands: vec![3; bins],
        ..varied_waveform(bins, 0)
    };
    let flat = build_anlz_ext_file(&flat, "", None, duration_ms, None, &[]);
    assert_eq!(pwv3_stretched_from_bins(&flat, bins), None);
    // Too short to tell: nearly every bin holds one entry.
    let short = build_anlz_ext_file(&varied_waveform(bins, 0), "", None, 16_000, None, &[]);
    assert_eq!(pwv3_stretched_from_bins(&short, bins), None);
    // No PWV3 at all.
    let dat = build_anlz_dat_file(&varied_waveform(bins, 0), "", None, duration_ms, None, &[]);
    assert_eq!(pwv3_stretched_from_bins(&dat, bins), None);
}

#[test]
fn waveform_chunks_are_swapped_and_everything_else_kept() {
    let cues = [AnlzCue {
        hot_cue: 1,
        position_ms: 1_000,
        ..AnlzCue::default()
    }];
    let old = build_anlz_ext_file(
        &varied_waveform(2400, 0),
        "/Contents/a.mp3",
        Some(128.0),
        222_000,
        Some(120),
        &cues,
    );
    let source = build_anlz_ext_file(&varied_waveform(33_304, 0), "", None, 222_000, None, &[]);
    let swapped = with_waveform_chunks(&old, &source).expect("swap");
    assert_eq!(waveform_chunks(&swapped), waveform_chunks(&source));
    let rest = |data: &[u8]| {
        super::anlz_chunks(data)
            .filter(|chunk| !WAVEFORM_TAGS.contains(&&chunk.tag))
            .map(|chunk| data[chunk.range].to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(rest(&swapped), rest(&old), "grid, cues and PPTH are kept");
    assert_eq!(read_cues_from_anlz(&swapped).len(), 1);
    assert_eq!(
        read_u32_be_at(&swapped, 8),
        Some(swapped.len() as u32),
        "the file length is the new one"
    );
    // Bytes that aren't an analysis file are left alone.
    assert!(with_waveform_chunks(b"not anlz", &source).is_none());
}

#[test]
fn estimated_anlz_bundle_bytes_is_not_less_than_the_real_bundle() {
    let long_path = format!(
        "/Contents/Artist/{}/{}",
        "Album ".repeat(6),
        "Track ".repeat(6)
    );
    let cues: Vec<AnlzCue> = (0..8)
        .map(|slot| AnlzCue {
            position_ms: 1_000 * (slot + 1),
            hot_cue: slot + 1,
            color_id: slot as u8,
            color_rgb: (200, 100, 50),
            color_code: 1,
            comment: "Cue comment text".to_string(),
        })
        .chain((0..8).map(|i| AnlzCue {
            position_ms: 10_000 + 1_000 * i,
            hot_cue: 0,
            color_id: 0,
            color_rgb: (0, 0, 0),
            color_code: 0,
            comment: "Memory point comment".to_string(),
        }))
        .collect();
    for seconds in [30u64, 180, 600, 3600] {
        let duration_ms = seconds * 1000;
        let bins = (seconds as usize * 150).max(400);
        let waveform = varied_waveform(bins, 3);
        let dat = build_anlz_dat_file(
            &waveform,
            &long_path,
            Some(128.0),
            duration_ms,
            Some(50),
            &cues,
        );
        let ext = build_anlz_ext_file(
            &waveform,
            &long_path,
            Some(128.0),
            duration_ms,
            Some(50),
            &cues,
        );
        let twoex = build_anlz_2ex_file(&waveform, &long_path, duration_ms);
        let real = (dat.len() + ext.len() + twoex.len()) as u64;
        let estimate = estimated_anlz_bundle_bytes(duration_ms, Some(128.0));
        assert!(
            estimate >= real && estimate <= real + 4096,
            "{seconds}s: estimate {estimate}, real {real}"
        );
        assert!(
            estimated_anlz_bundle_bytes(duration_ms, None) >= real,
            "{seconds}s: an unknown tempo is sized for a fast one"
        );
    }
}
