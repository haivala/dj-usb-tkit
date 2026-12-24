//! Analysis bundles: the `.DAT`, `.EXT` and `.2EX` of one track, the
//! folder rekordbox names for a track path, and writing a bundle.

use super::*;

/// The folder rekordbox gives `track_path`'s bundles under the analysis
/// folder: `P` and a three-digit hex bucket, then the eight-digit hex hash
/// of the path, e.g. `P02E/0001F6B2`.
pub fn bundle_folder(track_path: &str) -> PathBuf {
    let hash = usb_analysis_path_hash(track_path);
    Path::new(&format!("P{:03X}", usb_analysis_bucket_from_hash(hash))).join(format!("{hash:08X}"))
}

/// The extensions of an analysis bundle's files, in their order: `.DAT`,
/// `.EXT`, `.2EX`.
pub const ANLZ_BUNDLE_EXTENSIONS: [&str; 3] = ["DAT", "EXT", "2EX"];

/// The files of one analysis bundle (DAT/EXT/2EX), side by side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnlzBundlePaths {
    pub dat_path: PathBuf,
    pub ext_path: PathBuf,
    pub twoex_path: PathBuf,
}

impl AnlzBundlePaths {
    /// The bundle whose `.DAT` is `dat`.
    pub fn from_dat(dat: PathBuf) -> Self {
        Self {
            ext_path: dat.with_extension("EXT"),
            twoex_path: dat.with_extension("2EX"),
            dat_path: dat,
        }
    }

    /// The bundle's files, in [`ANLZ_BUNDLE_EXTENSIONS`] order.
    pub fn files(&self) -> [&Path; 3] {
        [&self.dat_path, &self.ext_path, &self.twoex_path].map(PathBuf::as_path)
    }

    /// Deletes the bundle's files; a missing one is fine.
    pub fn remove(&self) {
        for file in self.files() {
            let _ = std::fs::remove_file(file);
        }
    }
}

pub(super) fn usb_analysis_path_hash(track_path: &str) -> u32 {
    let mut hash = 0u32;
    for code_unit in track_path.encode_utf16() {
        let value = code_unit as u32;
        hash = 37_813u32
            .wrapping_mul(23_497u32.wrapping_mul(hash).wrapping_add(value))
            .wrapping_add(value);
    }

    let reduced = ((0xA7C5_075Bu64 * hash as u64) >> 49) as u32;
    hash.wrapping_sub(0x30D43u32.wrapping_mul(reduced))
}

pub(super) fn usb_analysis_bucket_from_hash(hash: u32) -> u16 {
    let mut bucket = (hash & 0x1) as u16;
    bucket |= ((hash >> 1) & 0x2) as u16;
    bucket |= ((hash >> 4) & 0x4) as u16;
    bucket |= ((hash >> 4) & 0x8) as u16;
    bucket |= ((hash >> 5) & 0x10) as u16;
    bucket |= ((hash >> 8) & 0x20) as u16;
    bucket |= ((hash >> 10) & 0x40) as u16;
    bucket
}

/// How many files a bundle has: `.DAT`, `.EXT` and `.2EX`.
pub const BUNDLE_FILES: u64 = 3;
/// Bytes per beat of the beat grid: 8 in the `.DAT`'s `PQTZ`, 2 in the
/// `.EXT`'s `PQT2`.
const BUNDLE_BYTES_PER_BEAT: u64 = 10;
/// The tempo a grid is sized for when the track's isn't known yet: a fast
/// one, since a faster track has more beats.
const BUNDLE_UNKNOWN_BPM: f64 = 200.0;
/// What a bundle holds whatever the track's length: headers, path, seek
/// index, previews and cue lists. Checked by a test against the real
/// builders with a long path and 16 commented cues.
const BUNDLE_FIXED_BYTES: u64 = 18_000;

/// An upper bound for the bytes of the bundle made for a track of
/// `duration_ms` at `bpm`: the three waveforms' detail entries take 1, 2 and
/// 3 bytes each (`PWV3`, `PWV5`, `PWV7`).
pub fn estimated_anlz_bundle_bytes(duration_ms: u64, bpm: Option<f64>) -> u64 {
    let bpm = bpm.filter(|bpm| *bpm > 0.0).unwrap_or(BUNDLE_UNKNOWN_BPM);
    let beats = (duration_ms as f64 * bpm / 60_000.0).ceil() as u64 + 1;
    BUNDLE_FIXED_BYTES
        + u64::from(detail_entry_count(duration_ms)) * 6
        + beats * BUNDLE_BYTES_PER_BEAT
}

/// Writes a new bundle to `paths`. Without `first_beat_ms_override` the
/// first beat is estimated from the waveform, once for both files that hold
/// the grid.
pub fn write_generated_anlz_bundle(
    waveform: &WaveformData,
    paths: &AnlzBundlePaths,
    track_path: &str,
    bpm: Option<f64>,
    duration_ms: u64,
    first_beat_ms_override: Option<u32>,
    cues: &[AnlzCue],
) -> AnlzResult<()> {
    let first_beat_ms = Some(
        first_beat_ms_override
            .unwrap_or_else(|| estimate_first_beat_ms(waveform, bpm, duration_ms)),
    );
    let dat = build_anlz_dat_file(waveform, track_path, bpm, duration_ms, first_beat_ms, cues);
    let ext = build_anlz_ext_file(waveform, track_path, bpm, duration_ms, first_beat_ms, cues);
    let twoex = build_anlz_2ex_file(waveform, track_path, duration_ms);
    atomic_write_bytes(&paths.dat_path, &dat)?;
    atomic_write_bytes(&paths.ext_path, &ext)?;
    atomic_write_bytes(&paths.twoex_path, &twoex)?;
    Ok(())
}

/// The `PPTH` track path of one ANLZ file. Only the start of the file is
/// read; `PPTH` is the first chunk.
pub fn file_ppth(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = Vec::with_capacity(4096);
    std::fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_end(&mut head)
        .ok()?;
    ppth_path_from_anlz(&head)
}

/// The `PPTH` track path of a bundle: its `.DAT`'s, else its `.EXT`'s.
pub fn bundle_ppth(dat: &Path) -> Option<String> {
    file_ppth(dat).or_else(|| file_ppth(&dat.with_extension("EXT")))
}
