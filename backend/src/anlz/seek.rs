//! Audio-frame indexes for the ANLZ `PVBR` (MP3) and `PVB2` (FLAC) chunks.
//!
//! These parsers intentionally accept only files whose frame layout can be
//! reproduced deterministically. An unsupported or malformed file gets a
//! [`SeekIndexSkip`] reason instead of a guessed index. The rules are in
//! docs/WAVEFORMS.md ("Seek-index chunks").

use super::*;
use crate::mp3_frame::{Mp3Frame, parse_mpeg1_layer3_frame};

pub(super) const PVBR_ENTRIES: usize = 400;
pub(super) const PVBR_PAYLOAD_LEN: usize = PVBR_ENTRIES * 4 + 4;
const PVB2_ENTRIES: usize = 400;
const MP3_SAMPLES_PER_FRAME: u32 = 1152;
/// Some otherwise-valid MP3s put a short legacy tag or encoder preamble
/// between ID3v2 and the first MPEG frame. It is outside the audio stream, so
/// it does not affect the PVBR offsets, which are relative to that frame.
const MAX_LEADING_MP3_PREAMBLE: usize = 4 * 1024;

/// A zero-filled run this long inside the audio is damage, not an encoder
/// layout: far more than any frame (at most 1441 bytes) or padding.
const CORRUPT_ZERO_RUN: usize = 64 * 1024;

/// The seek index a source audio file gets.
#[derive(Debug)]
pub enum SeekIndex {
    /// The 1604-byte `PVBR` payload (400 offsets + total samples).
    Pvbr(Vec<u8>),
    Pvb2(Pvb2Chunk),
}

#[derive(Debug)]
pub struct Pvb2Chunk {
    /// The 20 bytes after the common 12-byte chunk header.
    pub header: Vec<u8>,
    pub payload: Vec<u8>,
}

/// Why a file gets no seek index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekIndexSkip {
    Unreadable,
    BadId3v2,
    NoAudioFrames,
    UnsupportedMpegVersion,
    LostSync,
    TruncatedFrame,
    MixedSampleRate,
    ApeOrLyrics3Tag,
    VbriHeader,
    UnknownEncoder,
    XingCountMismatch,
    NotFlac,
    BadStreamInfo,
    UnknownTotalSamples,
    FlacFrameSequence,
    TooLarge,
    /// A large zero-filled region inside the audio (a damaged file).
    CorruptedAudio,
}

impl SeekIndexSkip {
    const ALL: [Self; 17] = [
        Self::Unreadable,
        Self::BadId3v2,
        Self::NoAudioFrames,
        Self::UnsupportedMpegVersion,
        Self::LostSync,
        Self::TruncatedFrame,
        Self::MixedSampleRate,
        Self::ApeOrLyrics3Tag,
        Self::VbriHeader,
        Self::UnknownEncoder,
        Self::XingCountMismatch,
        Self::NotFlac,
        Self::BadStreamInfo,
        Self::UnknownTotalSamples,
        Self::FlacFrameSequence,
        Self::TooLarge,
        Self::CorruptedAudio,
    ];

    /// A stable name to store the reason by (`SeekSkipMemory`).
    pub fn code(self) -> String {
        format!("{self:?}")
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|skip| skip.code() == code)
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Unreadable => "audio file could not be read",
            Self::BadId3v2 => "malformed ID3v2 tag",
            Self::NoAudioFrames => "no MPEG audio frames",
            Self::UnsupportedMpegVersion => "MPEG-2/2.5 or not Layer III",
            Self::LostSync => "unexplained bytes between MPEG frames",
            Self::TruncatedFrame => "truncated last MPEG frame in a VBR or Xing/Info file",
            Self::MixedSampleRate => "sample rate changes mid-file",
            Self::ApeOrLyrics3Tag => "malformed APE or Lyrics3 tag",
            Self::VbriHeader => "VBRI header",
            Self::UnknownEncoder => "unknown encoder in Xing/Info header",
            Self::XingCountMismatch => "Xing/Info frame count disagrees with the file",
            Self::NotFlac => "no fLaC marker",
            Self::BadStreamInfo => "malformed FLAC metadata",
            Self::UnknownTotalSamples => "FLAC STREAMINFO has no sample count",
            Self::FlacFrameSequence => "FLAC frames are not a continuous sequence",
            Self::TooLarge => "file too large for the index",
            Self::CorruptedAudio => "audio corrupted (a large zero-filled region)",
        }
    }

    /// Whether the log line asks for the file to be reported (a layout not supported yet)
    /// rather than replaced (damaged audio).
    pub fn asks_for_report(self) -> bool {
        !matches!(self, Self::CorruptedAudio)
    }
}

/// The audio a seek index is built from: an MP3 gets a `PVBR`, a FLAC a
/// `PVB2`. Which a file is, the caller knows; any other format has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekAudio {
    Mp3,
    Flac,
}

/// The seek index for the `audio` file at `path`.
fn seek_index_for_audio(path: &Path, audio: SeekAudio) -> Result<SeekIndex, SeekIndexSkip> {
    seek_index_for_audio_reporting(path, audio, &mut |_| {})
}

/// [`seek_index_for_audio`], calling `on_read` with the byte count of each
/// chunk read from the file: a slow USB stick can take minutes on one file,
/// and the repair preview shows the read speed meanwhile.
pub fn seek_index_for_audio_reporting(
    path: &Path,
    audio: SeekAudio,
    on_read: &mut dyn FnMut(usize),
) -> Result<SeekIndex, SeekIndexSkip> {
    let bytes = read_reporting(path, on_read).map_err(|_| SeekIndexSkip::Unreadable)?;
    match audio {
        SeekAudio::Mp3 => parse_mp3_pvbr(&bytes).map(SeekIndex::Pvbr),
        SeekAudio::Flac => parse_flac_pvb2(&bytes).map(SeekIndex::Pvb2),
    }
}

/// `std::fs::read`, in 1 MiB chunks reported to `on_read`.
fn read_reporting(path: &Path, on_read: &mut dyn FnMut(usize)) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    const CHUNK: usize = 1 << 20;
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata().map(|m| m.len() as usize).unwrap_or(0);
    // Room for the final zero-length read's chunk too.
    let mut bytes = Vec::with_capacity(size + CHUNK);
    loop {
        let start = bytes.len();
        bytes.resize(start + CHUNK, 0);
        match file.read(&mut bytes[start..]) {
            Ok(0) => {
                bytes.truncate(start);
                return Ok(bytes);
            }
            Ok(n) => {
                bytes.truncate(start + n);
                on_read(n);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => bytes.truncate(start),
            Err(err) => return Err(err),
        }
    }
}

pub(super) fn parse_mp3_pvbr(bytes: &[u8]) -> Result<Vec<u8>, SeekIndexSkip> {
    let mut start = id3v2_end(bytes)?;
    // rekordbox ignores APE and Lyrics3 tags: the frames end where they start.
    let end = strip_ape_and_lyrics3_tags(bytes, id3v1_start(bytes))?;
    if start >= end {
        return Err(SeekIndexSkip::NoAudioFrames);
    }

    // Legacy ID3v1 tags and encoder-private bytes sometimes appear directly
    // before the first MPEG frame, rather than at the end. FFmpeg accepts
    // such files; the prefix is not part of the frame stream. Keep this
    // bounded so a damaged or wholly non-MP3 file cannot be searched through.
    if parse_mpeg1_layer3_frame(bytes, start).is_none() {
        let search_end = (start + MAX_LEADING_MP3_PREAMBLE).min(end);
        if let Some(first_frame) =
            (start + 1..search_end).find(|&at| parse_mpeg1_layer3_frame(bytes, at).is_some())
        {
            // The existing zero-frame exception below is deliberately more
            // restrictive: a zero preamble can be a wiped audio frame.
            if bytes[start..first_frame].iter().any(|byte| *byte != 0) {
                start = first_frame;
            }
        }
    }

    let mut frames = Vec::new();
    let mut offset = start;
    // Two damaged layouts rekordbox was seen to handle, both only on CBR
    // files without a Xing/Info header (checked below): a zero run exactly
    // one frame long before the first frame (a wiped header frame) is
    // skipped, and a truncated last frame isn't counted.
    let mut leading_gap = false;
    let mut truncated_tail = false;
    if let Some(after_zeros) = bytes[start..end]
        .iter()
        .position(|byte| *byte != 0)
        .map(|run| start + run)
        .filter(|after| *after > start)
        && let Some(first) = parse_mpeg1_layer3_frame(bytes, after_zeros)
        && after_zeros - start == first.length - first.padding
    {
        leading_gap = true;
        offset = after_zeros;
    }
    while offset < end {
        let Some(frame) = parse_mpeg1_layer3_frame(bytes, offset) else {
            // Encoders pad the tail with zeros or 0xaa; anything else is a
            // layout we can't reproduce.
            if bytes[offset..end]
                .iter()
                .all(|byte| *byte == 0 || *byte == 0xaa)
            {
                break;
            }
            let zero_run = bytes[offset..end]
                .iter()
                .take_while(|byte| **byte == 0)
                .count();
            return Err(if zero_run >= CORRUPT_ZERO_RUN {
                SeekIndexSkip::CorruptedAudio
            } else if is_other_mpeg_frame(bytes, offset) {
                SeekIndexSkip::UnsupportedMpegVersion
            } else {
                SeekIndexSkip::LostSync
            });
        };
        if offset + frame.length > end {
            truncated_tail = true;
            break;
        }
        frames.push(frame);
        offset += frame.length;
    }
    let Some(&first) = frames.first() else {
        return Err(SeekIndexSkip::NoAudioFrames);
    };
    if frames
        .iter()
        .any(|frame| frame.sample_rate != first.sample_rate)
    {
        return Err(SeekIndexSkip::MixedSampleRate);
    }

    let header = mp3_header_frame(&bytes[first.offset..first.offset + first.length])?;
    let counted: &[Mp3Frame] = match header {
        Some(header) if header.skip => &frames[1..],
        _ => &frames,
    };
    if counted.is_empty() {
        return Err(SeekIndexSkip::NoAudioFrames);
    }
    if let Some(declared) = header.and_then(|header| header.declared_frames) {
        let counted_len = counted.len() as u64;
        // Xing/Info conventionally counts the audio frames after its own
        // header; rekordbox nevertheless counts a LAME/iTunes header frame.
        let header_counted = header.is_some_and(|header| !header.skip);
        let declared = u64::from(declared);
        if declared != counted_len && !(header_counted && declared + 1 == counted_len) {
            return Err(SeekIndexSkip::XingCountMismatch);
        }
    }

    // CBR vs VBR is decided on the audio frames: a header frame that is
    // counted is still not audio, and may carry its own bitrate.
    let audio = match header {
        Some(_) => &frames[1..],
        None => &frames[..],
    };
    let is_vbr = audio
        .iter()
        .any(|frame| frame.bitrate_kbps != audio[0].bitrate_kbps);
    let plain_cbr = header.is_none() && !is_vbr;
    if leading_gap && !plain_cbr {
        return Err(SeekIndexSkip::LostSync);
    }
    if truncated_tail && !plain_cbr {
        return Err(SeekIndexSkip::TruncatedFrame);
    }

    let total_samples = u32::try_from(counted.len())
        .ok()
        .and_then(|count| count.checked_mul(MP3_SAMPLES_PER_FRAME))
        .ok_or(SeekIndexSkip::TooLarge)?;
    let base = counted[0].offset;
    let mut payload = vec![0u8; PVBR_PAYLOAD_LEN];
    if is_vbr {
        let count = counted.len();
        for i in 0..PVBR_ENTRIES {
            let frame_index = ((i + 1) * count / PVBR_ENTRIES).saturating_sub(8);
            let relative = counted[frame_index.min(count - 1)].offset - base;
            let relative = u32::try_from(relative).map_err(|_| SeekIndexSkip::TooLarge)?;
            payload[i * 4..i * 4 + 4].copy_from_slice(&relative.to_be_bytes());
        }
    }
    payload[PVBR_ENTRIES * 4..].copy_from_slice(&total_samples.to_be_bytes());
    Ok(payload)
}

/// Where the ID3v2 tag ends (0 without one); a malformed tag, or one
/// longer than the file, is `BadId3v2`.
fn id3v2_end(bytes: &[u8]) -> Result<usize, SeekIndexSkip> {
    crate::mp3_frame::id3v2_tag_len(bytes)
        .filter(|end| *end <= bytes.len())
        .ok_or(SeekIndexSkip::BadId3v2)
}

pub(super) fn id3v1_start(bytes: &[u8]) -> usize {
    let candidate = bytes.len().saturating_sub(128);
    if bytes.get(candidate..candidate + 3) == Some(b"TAG") {
        candidate
    } else {
        bytes.len()
    }
}

/// Where the audio ends once any APEv2 and Lyrics3v2 tags before `end` (the
/// ID3v1 tag, or the end of the file) are taken off, by their own sizes. A
/// tag whose size doesn't fit is `ApeOrLyrics3Tag`.
fn strip_ape_and_lyrics3_tags(bytes: &[u8], mut end: usize) -> Result<usize, SeekIndexSkip> {
    let malformed = SeekIndexSkip::ApeOrLyrics3Tag;
    loop {
        if end >= 32 && &bytes[end - 32..end - 24] == b"APETAGEX" {
            // Footer: size (items + footer) at +12, flags at +20; bit 31 = a
            // 32-byte header precedes the items.
            let read_le = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let size = read_le(end - 20) as usize;
            let header = if read_le(end - 12) & 0x8000_0000 != 0 {
                32
            } else {
                0
            };
            end = end
                .checked_sub(size + header)
                .filter(|_| size >= 32)
                .ok_or(malformed)?;
            continue;
        }
        if end >= 15 && &bytes[end - 9..end] == b"LYRICS200" {
            // Lyrics3v2: a 6-digit size (from LYRICSBEGIN) before the marker.
            let size = std::str::from_utf8(&bytes[end - 15..end - 9])
                .ok()
                .and_then(|digits| digits.parse::<usize>().ok())
                .ok_or(malformed)?;
            let tag_start = end.checked_sub(15 + size).ok_or(malformed)?;
            if !bytes[tag_start..].starts_with(b"LYRICSBEGIN") {
                return Err(malformed);
            }
            end = tag_start;
            continue;
        }
        return Ok(end);
    }
}

/// An MPEG audio frame sync that isn't MPEG-1 Layer III.
fn is_other_mpeg_frame(bytes: &[u8], offset: usize) -> bool {
    bytes
        .get(offset..offset + 2)
        .is_some_and(|sync| sync[0] == 0xff && sync[1] & 0xe0 == 0xe0)
}

#[derive(Clone, Copy, Debug)]
struct XingHeader {
    /// rekordbox leaves this header frame out of the counted frames.
    skip: bool,
    declared_frames: Option<u32>,
}

/// The first frame's Xing/Info header, if it has one. Unknown encoder
/// strings and VBRI headers are rejected.
fn mp3_header_frame(frame: &[u8]) -> Result<Option<XingHeader>, SeekIndexSkip> {
    let truncated = SeekIndexSkip::TruncatedFrame;
    let read_u32 = |at: usize| -> Result<u32, SeekIndexSkip> {
        frame
            .get(at..at + 4)
            .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
            .ok_or(truncated)
    };
    let xing_offset = crate::mp3_frame::xing_tag_offset(read_u32(0)?);

    // VBRI sits at a fixed 32 bytes after the frame header.
    if frame.get(36..40) == Some(b"VBRI") {
        return Err(SeekIndexSkip::VbriHeader);
    }
    let signature = frame.get(xing_offset..xing_offset + 4).ok_or(truncated)?;
    if signature != b"Xing" && signature != b"Info" {
        return Ok(None);
    }

    let flags = read_u32(xing_offset + 4)?;
    let mut cursor = xing_offset + 8;
    let declared_frames = if flags & 0x1 != 0 {
        cursor += 4;
        Some(read_u32(cursor - 4)?)
    } else {
        None
    };
    if flags & 0x2 != 0 {
        cursor += 4;
    }
    if flags & 0x4 != 0 {
        cursor += 100;
    }
    if flags & 0x8 != 0 {
        cursor += 4;
    }
    let encoder = frame.get(cursor..cursor + 9).ok_or(truncated)?;
    let skip = if encoder.starts_with(b"LAME") || encoder.starts_with(b"iTunes") {
        false
    } else if encoder.starts_with(b"Lavc")
        || encoder.starts_with(b"Lavf")
        || encoder.starts_with(b"Lame")
    {
        true
    } else {
        return Err(SeekIndexSkip::UnknownEncoder);
    };
    Ok(Some(XingHeader {
        skip,
        declared_frames,
    }))
}

#[derive(Clone, Copy, Debug)]
struct FlacFrame {
    first_sample: u64,
    offset: usize,
    block_size: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FlacFrameHeader {
    blocking_strategy: bool,
    number: u64,
    block_size: u32,
}

pub(super) fn parse_flac_pvb2(bytes: &[u8]) -> Result<Pvb2Chunk, SeekIndexSkip> {
    let marker = id3v2_end(bytes)?;
    if bytes.get(marker..marker + 4) != Some(b"fLaC") {
        return Err(SeekIndexSkip::NotFlac);
    }
    let mut cursor = marker + 4;
    let mut total_samples = None;
    loop {
        let block_header = bytes
            .get(cursor..cursor + 4)
            .ok_or(SeekIndexSkip::BadStreamInfo)?;
        let is_last = block_header[0] & 0x80 != 0;
        let block_type = block_header[0] & 0x7f;
        let length = (usize::from(block_header[1]) << 16)
            | (usize::from(block_header[2]) << 8)
            | usize::from(block_header[3]);
        let data_start = cursor + 4;
        let block = bytes
            .get(data_start..data_start + length)
            .ok_or(SeekIndexSkip::BadStreamInfo)?;
        if block_type == 0 {
            if block.len() != 34 {
                return Err(SeekIndexSkip::BadStreamInfo);
            }
            let packed = u64::from_be_bytes(block[10..18].try_into().unwrap());
            total_samples = Some(packed & 0x0f_ffff_ffff);
        }
        cursor = data_start + length;
        if is_last {
            break;
        }
    }
    let total_samples = total_samples.ok_or(SeekIndexSkip::BadStreamInfo)?;
    if total_samples == 0 {
        return Err(SeekIndexSkip::UnknownTotalSamples);
    }
    let first_audio_offset = cursor;
    let first_header =
        parse_flac_frame_header(bytes, cursor).ok_or(SeekIndexSkip::FlacFrameSequence)?;
    if first_header.number != 0 {
        return Err(SeekIndexSkip::FlacFrameSequence);
    }
    let strategy = first_header.blocking_strategy;
    let nominal_block_size = first_header.block_size;
    let mut frames = vec![FlacFrame {
        first_sample: 0,
        offset: cursor,
        block_size: first_header.block_size,
    }];
    let mut search = cursor + 2;

    // FLAC frames carry no length, so the next frame is the next header that
    // passes its CRC-8 and continues the frame/sample sequence.
    while let Some(relative) = bytes[search.min(bytes.len())..]
        .iter()
        .position(|byte| *byte == 0xff)
    {
        let candidate = search + relative;
        search = candidate + 1;
        let Some(header) = parse_flac_frame_header(bytes, candidate) else {
            continue;
        };
        let last = frames[frames.len() - 1];
        let expected_first = last.first_sample + u64::from(last.block_size);
        let sequence_matches = header.blocking_strategy == strategy
            && if strategy {
                header.number == expected_first
            } else {
                header.number == frames.len() as u64
                    && expected_first == (frames.len() as u64) * u64::from(nominal_block_size)
            };
        if !sequence_matches {
            continue;
        }
        frames.push(FlacFrame {
            first_sample: expected_first,
            offset: candidate,
            block_size: header.block_size,
        });
        search = candidate + 2;
    }
    let last = frames[frames.len() - 1];
    if last.first_sample + u64::from(last.block_size) != total_samples {
        return Err(SeekIndexSkip::FlacFrameSequence);
    }

    let selected: Vec<FlacFrame> = if frames.len() <= PVB2_ENTRIES {
        frames[..frames.len() - 1].to_vec()
    } else {
        (0..PVB2_ENTRIES)
            .map(|i| {
                let target = (i as u64) * total_samples / PVB2_ENTRIES as u64;
                let index = frames
                    .partition_point(|frame| frame.first_sample <= target)
                    .saturating_sub(1);
                frames[index]
            })
            .collect()
    };

    let entry_count = u32::try_from(selected.len()).map_err(|_| SeekIndexSkip::TooLarge)?;
    let mut header = Vec::with_capacity(20);
    header.extend_from_slice(&0u32.to_be_bytes());
    header.extend_from_slice(&total_samples.to_be_bytes());
    header.extend_from_slice(&entry_count.to_be_bytes());
    header.extend_from_slice(&20u32.to_be_bytes());
    let mut payload = Vec::with_capacity(selected.len() * 20);
    for frame in selected {
        payload.extend_from_slice(&frame.first_sample.to_be_bytes());
        payload.extend_from_slice(&((frame.offset - first_audio_offset) as u64).to_be_bytes());
        payload.extend_from_slice(&frame.block_size.to_be_bytes());
    }
    Ok(Pvb2Chunk { header, payload })
}

pub(super) fn parse_flac_frame_header(bytes: &[u8], offset: usize) -> Option<FlacFrameHeader> {
    let fixed = bytes.get(offset..offset + 4)?;
    if fixed[0] != 0xff || fixed[1] & 0xfe != 0xf8 || fixed[3] & 0x01 != 0 {
        return None;
    }
    let blocking_strategy = fixed[1] & 1 != 0;
    let block_size_code = fixed[2] >> 4;
    let sample_rate_code = fixed[2] & 0x0f;
    let channel_assignment = fixed[3] >> 4;
    let sample_size_code = (fixed[3] >> 1) & 0x07;
    if block_size_code == 0
        || sample_rate_code == 0x0f
        || channel_assignment > 10
        || matches!(sample_size_code, 3 | 7)
    {
        return None;
    }
    let (number, number_len) = decode_utf8_uint(bytes.get(offset + 4..)?)?;
    let mut cursor = offset + 4 + number_len;
    let block_size = match block_size_code {
        1 => 192,
        2..=5 => 576u32 << (block_size_code - 2),
        6 => {
            let value = u32::from(*bytes.get(cursor)?);
            cursor += 1;
            value + 1
        }
        7 => {
            let value = u32::from(u16::from_be_bytes(
                bytes.get(cursor..cursor + 2)?.try_into().ok()?,
            ));
            cursor += 2;
            value + 1
        }
        _ => 256u32 << (block_size_code - 8),
    };
    cursor += match sample_rate_code {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    let stored_crc = *bytes.get(cursor)?;
    if flac_crc8(bytes.get(offset..cursor)?) != stored_crc {
        return None;
    }
    Some(FlacFrameHeader {
        blocking_strategy,
        number,
        block_size,
    })
}

pub(super) fn decode_utf8_uint(bytes: &[u8]) -> Option<(u64, usize)> {
    let first = *bytes.first()?;
    let length: usize = match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        0xfe => 7,
        _ => return None,
    };
    let mut value = u64::from(first & (0x7f >> (length - 1)));
    for byte in bytes.get(1..length)? {
        if byte & 0xc0 != 0x80 {
            return None;
        }
        value = (value << 6) | u64::from(byte & 0x3f);
    }
    Some((value, length))
}

pub(super) fn flac_crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for byte in bytes {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

// ===========================================================================
// PVBR — MP3 seek index, deliberately left empty
// ===========================================================================
//
// len_header = 0x10 (16)
// Offset 12-15: unknown (4 bytes, 0)
// Offset 16+:   400 u32 byte offsets + u32 total samples (1604 bytes)
//
// All zeros is what rekordbox itself writes for non-MP3 files and, apart from the
// total, for CBR MP3s. A generated bundle gets it filled from the audio right
// after it is written, an MP3's `PVBR` and a FLAC's `.EXT` `PVB2` alike
// ([`fill_seek_index`], via [`with_seek_index`]). The rules are in
// docs/WAVEFORMS.md ("Seek-index chunks").

pub(super) fn append_pvbr_chunk(file: &mut Vec<u8>) {
    let header = vec![0u8; 4]; // unknown1 = 0
    let payload = vec![0u8; PVBR_PAYLOAD_LEN]; // empty index and total
    append_anlz_chunk(file, b"PVBR", &header, &payload);
}

/// What [`fill_seek_index`] did with a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekFill {
    Filled,
    /// The seek index is already there: an MP3's `PVBR` with a sample total,
    /// or a FLAC's `PVB2` (rekordbox's, or filled before).
    AlreadySet,
    /// Neither an MP3 nor a FLAC: no seek index, as rekordbox writes it.
    NoSeekIndex,
    /// The `.DAT` has no well-formed `PVBR` to fill, or the `.EXT` doesn't
    /// walk cleanly.
    NoSeekChunk,
    /// A file whose seek index can't be reproduced exactly; the bundle stays
    /// without one rather than a guessed one.
    Skipped(SeekIndexSkip),
}

/// Fill a bundle's seek index from its source audio (`audio`, at
/// `audio_path`), in place, as rekordbox writes it: an MP3's `PVBR` in the
/// `.DAT` (the 400 offsets, zero for CBR, and the sample total), a FLAC's
/// `PVB2` at the end of the `.EXT`. The FLAC rule matches rekordbox's long
/// tracks closely, not exactly. Safe to call again.
pub fn fill_seek_index(
    dat_path: &Path,
    audio_path: &Path,
    audio: SeekAudio,
) -> AnlzResult<SeekFill> {
    let file = match audio {
        SeekAudio::Mp3 => {
            let dat = std::fs::read(dat_path)?;
            match pvbr_total_samples(&dat) {
                Some(0) => {}
                Some(_) => return Ok(SeekFill::AlreadySet),
                None => return Ok(SeekFill::NoSeekChunk),
            }
            (dat_path.to_path_buf(), dat)
        }
        SeekAudio::Flac => {
            let ext_path = dat_path.with_extension("EXT");
            let ext = std::fs::read(&ext_path)?;
            match has_pvb2_chunk(&ext) {
                Some(false) => {}
                Some(true) => return Ok(SeekFill::AlreadySet),
                None => return Ok(SeekFill::NoSeekChunk),
            }
            (ext_path, ext)
        }
    };
    let index = match seek_index_for_audio(audio_path, audio) {
        Ok(index) => index,
        Err(skip) => return Ok(SeekFill::Skipped(skip)),
    };
    let (path, bytes) = file;
    let Some(patched) = with_seek_index(&bytes, &index) else {
        return Ok(SeekFill::NoSeekChunk);
    };
    atomic_write_bytes(&path, &patched)?;
    Ok(SeekFill::Filled)
}

/// Every chunk of a `PMAI` file as (fourcc, byte range). `None` unless the
/// whole file walks cleanly, so a patch never lands in a damaged file.
pub(super) fn anlz_chunk_ranges(data: &[u8]) -> Option<Vec<([u8; 4], std::ops::Range<usize>)>> {
    let mut chunks = anlz_chunks(data);
    let ranges = chunks
        .by_ref()
        .map(|chunk| (chunk.tag, chunk.range))
        .collect();
    chunks.complete().then_some(ranges)
}

/// The byte range of a `.DAT`'s well-formed `PVBR` (its 16-byte header and
/// full payload), among `chunks`.
fn pvbr_range(chunks: Vec<([u8; 4], std::ops::Range<usize>)>) -> Option<std::ops::Range<usize>> {
    chunks
        .into_iter()
        .find(|(tag, range)| tag == b"PVBR" && range.len() == 16 + PVBR_PAYLOAD_LEN)
        .map(|(_, range)| range)
}

/// The total sample count in a `.DAT`'s `PVBR`; `None` without a
/// well-formed one. Zero means the seek index is empty.
pub fn pvbr_total_samples(dat: &[u8]) -> Option<u32> {
    let range = pvbr_range(anlz_chunk_ranges(dat)?)?;
    read_u32_be_at(dat, range.end - 4)
}

/// Whether an `.EXT` has a `PVB2`; `None` when the file doesn't walk cleanly.
pub fn has_pvb2_chunk(ext: &[u8]) -> Option<bool> {
    anlz_chunk_ranges(ext).map(|chunks| chunks.iter().any(|(tag, _)| tag == b"PVB2"))
}

/// `data` with its seek index set: a `.DAT`'s `PVBR` payload replaced in
/// place, or an `.EXT`'s `PVB2` replaced or appended at the end (where
/// rekordbox writes it). Every other chunk is kept byte for byte. `None` when
/// the file doesn't walk cleanly or a `.DAT` has no `PVBR` to fill.
pub fn with_seek_index(data: &[u8], index: &SeekIndex) -> Option<Vec<u8>> {
    let chunks = anlz_chunk_ranges(data)?;
    match index {
        SeekIndex::Pvbr(payload) => {
            let range = pvbr_range(chunks)?;
            if payload.len() != PVBR_PAYLOAD_LEN {
                return None;
            }
            let mut out = data.to_vec();
            out[range.start + 16..range.end].copy_from_slice(payload);
            Some(out)
        }
        SeekIndex::Pvb2(chunk) => {
            let mut out = data[..28].to_vec();
            for (tag, range) in chunks {
                if &tag != b"PVB2" {
                    out.extend_from_slice(&data[range]);
                }
            }
            append_anlz_chunk(&mut out, b"PVB2", &chunk.header, &chunk.payload);
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // MPEG-1 Layer III, 44.1 kHz, no padding, joint stereo, no CRC.
    const KBPS_128: u8 = 0x90;
    const KBPS_320: u8 = 0xe0;

    fn mp3_frame(bitrate_byte: u8) -> Vec<u8> {
        let header = [0xff, 0xfb, bitrate_byte, 0x64];
        let frame = parse_mpeg1_layer3_frame(&header, 0).expect("valid test header");
        let mut bytes = vec![0u8; frame.length];
        bytes[..4].copy_from_slice(&header);
        bytes
    }

    /// A 320 kbps header frame with a Xing/Info tag at the stereo offset.
    fn xing_frame(signature: &[u8; 4], declared_frames: u32, encoder: &[u8]) -> Vec<u8> {
        let mut frame = mp3_frame(KBPS_320);
        frame[36..40].copy_from_slice(signature);
        frame[40..44].copy_from_slice(&1u32.to_be_bytes());
        frame[44..48].copy_from_slice(&declared_frames.to_be_bytes());
        frame[48..48 + encoder.len()].copy_from_slice(encoder);
        frame
    }

    fn file(frames: &[Vec<u8>]) -> Vec<u8> {
        frames.concat()
    }

    fn total(payload: &[u8]) -> u32 {
        u32::from_be_bytes(payload[PVBR_ENTRIES * 4..].try_into().unwrap())
    }

    fn entry(payload: &[u8], i: usize) -> u32 {
        u32::from_be_bytes(payload[i * 4..i * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn cbr_mp3_has_zero_offsets_and_counted_sample_total() {
        let payload = parse_mp3_pvbr(&file(&vec![mp3_frame(KBPS_320); 3])).unwrap();
        assert_eq!(&payload[..PVBR_ENTRIES * 4], &[0; PVBR_ENTRIES * 4]);
        assert_eq!(total(&payload), 3 * 1152);
    }

    #[test]
    fn vbr_entries_follow_the_minus_eight_frame_rule() {
        let frames: Vec<Vec<u8>> = (0..1_000)
            .map(|i| mp3_frame(if i % 3 == 0 { KBPS_128 } else { KBPS_320 }))
            .collect();
        let offsets: Vec<u32> = frames
            .iter()
            .scan(0u32, |offset, frame| {
                let start = *offset;
                *offset += frame.len() as u32;
                Some(start)
            })
            .collect();
        let payload = parse_mp3_pvbr(&file(&frames)).unwrap();
        for i in 0..PVBR_ENTRIES {
            let frame_index = ((i + 1) * 1_000 / PVBR_ENTRIES).saturating_sub(8);
            assert_eq!(entry(&payload, i), offsets[frame_index], "entry {i}");
        }
        assert_eq!(total(&payload), 1_000 * 1152);
    }

    #[test]
    fn lame_header_frame_is_counted_but_not_used_for_cbr_detection() {
        // The Info frame runs at 320 kbps over 128 kbps CBR audio.
        let mut frames = vec![xing_frame(b"Info", 4, b"LAME3.100")];
        frames.extend(vec![mp3_frame(KBPS_128); 4]);
        let payload = parse_mp3_pvbr(&file(&frames)).unwrap();
        assert_eq!(&payload[..PVBR_ENTRIES * 4], &[0; PVBR_ENTRIES * 4]);
        assert_eq!(total(&payload), 5 * 1152);
    }

    #[test]
    fn lavc_header_frame_is_not_counted() {
        let mut frames = vec![xing_frame(b"Info", 4, b"Lavc61.19")];
        frames.extend(vec![mp3_frame(KBPS_128); 4]);
        assert_eq!(total(&parse_mp3_pvbr(&file(&frames)).unwrap()), 4 * 1152);
    }

    #[test]
    fn a_crc_protected_header_frame_is_found_after_the_side_info() {
        let mut header = xing_frame(b"Info", 4, b"Lavc61.19");
        header[1] = 0xfa; // CRC flag set
        let mut frames = vec![header];
        frames.extend(vec![mp3_frame(KBPS_128); 4]);
        assert_eq!(total(&parse_mp3_pvbr(&file(&frames)).unwrap()), 4 * 1152);
    }

    #[test]
    fn lavf_header_frame_is_not_counted() {
        let mut frames = vec![xing_frame(b"Info", 4, b"Lavf54.63")];
        frames.extend(vec![mp3_frame(KBPS_128); 4]);
        assert_eq!(total(&parse_mp3_pvbr(&file(&frames)).unwrap()), 4 * 1152);
    }

    #[test]
    fn short_non_frame_preamble_before_audio_is_left_out() {
        let audio = file(&vec![mp3_frame(KBPS_320); 3]);
        let mut id3v1 = vec![0u8; 128];
        id3v1[..3].copy_from_slice(b"TAG");
        assert_eq!(
            total(&parse_mp3_pvbr(&[id3v1, audio.clone()].concat()).unwrap()),
            3 * 1152
        );
        let junk = [b"Fusion preamble".as_slice(), &[0x01; 183]].concat();
        assert_eq!(
            total(&parse_mp3_pvbr(&[junk, audio].concat()).unwrap()),
            3 * 1152
        );
    }

    #[test]
    fn tags_and_tail_fill_are_accepted() {
        let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x05".to_vec();
        bytes.extend_from_slice(&[0; 5]);
        bytes.extend(file(&vec![mp3_frame(KBPS_320); 2]));
        bytes.extend_from_slice(&[0xaa; 40]);
        let mut id3v1 = vec![0u8; 128];
        id3v1[..3].copy_from_slice(b"TAG");
        bytes.extend(id3v1);
        assert_eq!(total(&parse_mp3_pvbr(&bytes).unwrap()), 2 * 1152);
    }

    fn vbr_frames(count: usize) -> Vec<Vec<u8>> {
        (0..count)
            .map(|i| mp3_frame(if i % 3 == 0 { KBPS_128 } else { KBPS_320 }))
            .collect()
    }

    fn lyrics3_tag(fields: &[u8]) -> Vec<u8> {
        let mut tag = b"LYRICSBEGIN".to_vec();
        tag.extend_from_slice(fields);
        let size = tag.len();
        tag.extend_from_slice(format!("{size:06}").as_bytes());
        tag.extend_from_slice(b"LYRICS200");
        tag
    }

    /// An APEv2 tag with a header, one item and a footer.
    fn ape_tag() -> Vec<u8> {
        let item = b"\x07\x00\x00\x00\x00\x00\x00\x00MP3GAIN\x00137,190";
        let size = (item.len() + 32) as u32;
        let block = |flags: u32| {
            let mut block = b"APETAGEX".to_vec();
            block.extend_from_slice(&2000u32.to_le_bytes());
            block.extend_from_slice(&size.to_le_bytes());
            block.extend_from_slice(&1u32.to_le_bytes());
            block.extend_from_slice(&flags.to_le_bytes());
            block.extend_from_slice(&[0; 8]);
            block
        };
        [block(0xa000_0000), item.to_vec(), block(0x8000_0000)].concat()
    }

    fn id3v1() -> Vec<u8> {
        let mut tag = vec![0u8; 128];
        tag[..3].copy_from_slice(b"TAG");
        tag
    }

    // The layouts below were checked against a rekordbox export of real
    // files: Lyrics3 and APE tags (VBR with a LAME header, and CBR), a zero
    // run in place of the first frame, and a truncated last frame (CBR).

    #[test]
    fn ape_and_lyrics3_tags_are_left_out_of_the_frames() {
        let cbr = file(&vec![mp3_frame(KBPS_320); 3]);
        let bytes = [cbr.clone(), lyrics3_tag(b"IND0000200"), id3v1()].concat();
        assert_eq!(parse_mp3_pvbr(&bytes), parse_mp3_pvbr(&cbr));
        assert_eq!(total(&parse_mp3_pvbr(&bytes).unwrap()), 3 * 1152);

        let mut lame_vbr = vec![xing_frame(b"Xing", 999, b"LAME3.97 ")];
        lame_vbr.extend(vbr_frames(999));
        let lame_vbr = file(&lame_vbr);
        let tagged = [lame_vbr.clone(), ape_tag(), id3v1()].concat();
        assert_eq!(parse_mp3_pvbr(&tagged), parse_mp3_pvbr(&lame_vbr));
        let both = [lame_vbr.clone(), ape_tag(), lyrics3_tag(b"IND0000200")].concat();
        assert_eq!(parse_mp3_pvbr(&both), parse_mp3_pvbr(&lame_vbr));
    }

    #[test]
    fn a_zero_run_one_frame_long_before_cbr_audio_is_skipped() {
        let frames = vec![mp3_frame(KBPS_320); 3];
        let gap = vec![0u8; frames[0].len()];
        let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
        bytes.extend([gap.clone(), file(&frames)].concat());
        let payload = parse_mp3_pvbr(&bytes).unwrap();
        assert_eq!(&payload[..PVBR_ENTRIES * 4], &[0; PVBR_ENTRIES * 4]);
        assert_eq!(total(&payload), 3 * 1152);

        // Not proven: VBR audio, a Xing header, or a run of another length.
        let vbr = [gap.clone(), file(&vbr_frames(30))].concat();
        assert_eq!(parse_mp3_pvbr(&vbr), Err(SeekIndexSkip::LostSync));
        let mut lame = vec![xing_frame(b"Info", 3, b"LAME3.100")];
        lame.extend(frames.clone());
        let lame = [gap.clone(), file(&lame)].concat();
        assert_eq!(parse_mp3_pvbr(&lame), Err(SeekIndexSkip::LostSync));
        let short = [vec![0u8; 100], file(&frames)].concat();
        assert_eq!(parse_mp3_pvbr(&short), Err(SeekIndexSkip::LostSync));
    }

    #[test]
    fn a_large_zero_filled_region_is_corrupted_audio_not_a_layout_to_report() {
        let frames = file(&vec![mp3_frame(KBPS_320); 3]);
        let zeros = vec![0u8; CORRUPT_ZERO_RUN];
        for bytes in [
            [zeros.clone(), frames.clone()].concat(),
            [frames.clone(), zeros.clone(), frames.clone()].concat(),
        ] {
            assert_eq!(parse_mp3_pvbr(&bytes), Err(SeekIndexSkip::CorruptedAudio));
        }
        assert!(!SeekIndexSkip::CorruptedAudio.asks_for_report());
        // Zeros at the very end are tail fill, not damage.
        let tail = [frames.clone(), zeros].concat();
        assert_eq!(total(&parse_mp3_pvbr(&tail).unwrap()), 3 * 1152);
    }

    #[test]
    fn a_truncated_last_cbr_frame_is_not_counted() {
        let mut bytes = file(&vec![mp3_frame(KBPS_320); 3]);
        bytes.truncate(bytes.len() - 10);
        bytes.extend(id3v1());
        assert_eq!(total(&parse_mp3_pvbr(&bytes).unwrap()), 2 * 1152);

        // Not proven: VBR audio or a Xing header.
        let mut vbr = file(&vbr_frames(30));
        vbr.truncate(vbr.len() - 10);
        assert_eq!(parse_mp3_pvbr(&vbr), Err(SeekIndexSkip::TruncatedFrame));
        let mut lame = vec![xing_frame(b"Info", 3, b"LAME3.100")];
        lame.extend(vec![mp3_frame(KBPS_320); 3]);
        let mut lame = file(&lame);
        lame.truncate(lame.len() - 10);
        assert_eq!(parse_mp3_pvbr(&lame), Err(SeekIndexSkip::TruncatedFrame));
    }

    #[test]
    fn unreproducible_mp3_layouts_are_skipped_with_a_reason() {
        let cbr = || vec![mp3_frame(KBPS_320); 3];

        let mut junk = cbr();
        junk.insert(1, vec![0x12]);
        assert_eq!(parse_mp3_pvbr(&file(&junk)), Err(SeekIndexSkip::LostSync));

        let mut mpeg2 = mp3_frame(KBPS_320);
        mpeg2[1] = 0xf3;
        assert_eq!(
            parse_mp3_pvbr(&mpeg2),
            Err(SeekIndexSkip::UnsupportedMpegVersion)
        );

        let mut unknown = vec![xing_frame(b"Xing", 3, b"GOGO-2.39")];
        unknown.extend(cbr());
        assert_eq!(
            parse_mp3_pvbr(&file(&unknown)),
            Err(SeekIndexSkip::UnknownEncoder)
        );

        let mut mismatch = vec![xing_frame(b"Info", 9, b"LAME3.100")];
        mismatch.extend(cbr());
        assert_eq!(
            parse_mp3_pvbr(&file(&mismatch)),
            Err(SeekIndexSkip::XingCountMismatch)
        );

        let mut vbri = cbr();
        vbri[0][36..40].copy_from_slice(b"VBRI");
        assert_eq!(parse_mp3_pvbr(&file(&vbri)), Err(SeekIndexSkip::VbriHeader));

        // A tag whose own size doesn't fit.
        let mut ape = file(&cbr());
        let mut footer = vec![0u8; 32];
        footer[..8].copy_from_slice(b"APETAGEX");
        ape.extend(footer);
        assert_eq!(parse_mp3_pvbr(&ape), Err(SeekIndexSkip::ApeOrLyrics3Tag));
        let mut lyrics = file(&cbr());
        lyrics.extend_from_slice(b"999999LYRICS200");
        assert_eq!(parse_mp3_pvbr(&lyrics), Err(SeekIndexSkip::ApeOrLyrics3Tag));
    }

    fn flac_fixture() -> Vec<u8> {
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/formats/track_format_flac.flac"),
        )
        .unwrap()
    }

    #[test]
    fn flac_fixture_produces_consistent_pvb2_entries() {
        let chunk = parse_flac_pvb2(&flac_fixture()).expect("parse FLAC");
        assert_eq!(chunk.header.len(), 20);
        let count = u32::from_be_bytes(chunk.header[12..16].try_into().unwrap()) as usize;
        assert_eq!(chunk.payload.len(), count * 20);
        assert_eq!(
            u64::from_be_bytes(chunk.header[4..12].try_into().unwrap()),
            88_200
        );
        assert_eq!(count, 19);
        assert_eq!(&chunk.payload[0..16], &[0; 16]);
        let absolute_offsets = [
            8_286u64, 9_531, 10_783, 12_047, 13_303, 14_566, 15_839, 17_109, 18_359, 19_613,
            20_868, 22_129, 23_384, 24_640, 25_903, 27_157, 28_423, 29_680, 30_921,
        ];
        for (entry, expected_absolute) in chunk
            .payload
            .as_chunks::<20>()
            .0
            .iter()
            .zip(absolute_offsets)
        {
            let relative = u64::from_be_bytes(entry[8..16].try_into().unwrap());
            assert_eq!(relative, expected_absolute - absolute_offsets[0]);
        }
        for pair in chunk.payload.as_chunks::<20>().0.windows(2) {
            let first_sample = u64::from_be_bytes(pair[0][0..8].try_into().unwrap());
            let next_sample = u64::from_be_bytes(pair[1][0..8].try_into().unwrap());
            let block_size = u32::from_be_bytes(pair[0][16..20].try_into().unwrap());
            assert_eq!(next_sample, first_sample + u64::from(block_size));
        }
    }

    #[test]
    fn damaged_flac_gets_no_index() {
        // A broken CRC on the second frame's header breaks the sequence.
        let mut bad_frame = flac_fixture();
        bad_frame[9_531 + 2] ^= 0x01;
        assert_eq!(
            parse_flac_pvb2(&bad_frame).map(|_| ()),
            Err(SeekIndexSkip::FlacFrameSequence)
        );

        // STREAMINFO's total samples end at file offset 25 (no ID3v2 here).
        let mut wrong_total = flac_fixture();
        assert_eq!(&wrong_total[0..4], b"fLaC");
        wrong_total[25] ^= 0x01;
        assert_eq!(
            parse_flac_pvb2(&wrong_total).map(|_| ()),
            Err(SeekIndexSkip::FlacFrameSequence)
        );
    }

    #[test]
    fn ffmpeg_vbr_fixture_produces_offsets_and_skips_its_header_frame() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/embedded/track_embedded.mp3");
        let payload = parse_mp3_pvbr(&std::fs::read(path).unwrap()).expect("parse VBR MP3");
        assert!(payload[..PVBR_ENTRIES * 4].iter().any(|byte| *byte != 0));
        assert!(total(&payload) > 0);
        assert_eq!(total(&payload) % 1152, 0);
    }
}
