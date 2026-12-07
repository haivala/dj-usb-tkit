//! A minimal, streaming, symphonia-backed `rodio::Source` used by the playback worker
//! (`player.rs`) instead of `rodio::Decoder`.
//!
//! Why this exists: `rodio::Decoder::new(reader)` wraps any `Read + Seek` in rodio's own
//! private `ReadSeekSource`, whose `MediaSource::byte_len()` unconditionally returns `None`
//! (see rodio 0.20.1's `src/decoder/read_seek_source.rs`). Several symphonia format
//! demuxers — notably FLAC's, unconditionally regardless of seek mode — require a known
//! byte length to seek at all, and return `SeekError::Unseekable` without one. That makes
//! `rodio::Decoder`'s `try_seek` silently unable to do anything but the slowest possible
//! fallback for those formats, no matter what feature flags are enabled.
//!
//! This wraps symphonia's own `FormatReader`/`Decoder` directly (the same public APIs
//! rodio's own private decoder uses) over a `MediaSource` that reports a real byte length
//! (`file.metadata()?.len()`), which is all several demuxers need to seek efficiently. rodio
//! is still used for everything else (`Player`/`MixerDeviceSink`/`cpal` audio output) — only its
//! decoder layer is bypassed here.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rodio::math::nz;
use rodio::source::SeekError as RodioSeekError;
use rodio::{ChannelCount, SampleRate, Source};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoder, AudioDecoderOptions, CODEC_ID_NULL_AUDIO,
};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, SeekedTo, Track};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration as Frames, Time};

// Decode errors are not considered fatal — retry on the next packet, up to a point.
const MAX_DECODE_RETRIES: usize = 3;

/// A `symphonia::core::io::MediaSource` that reports a real byte length, unlike rodio's
/// private `ReadSeekSource`. This is the one thing that needs to differ from rodio's own
/// decoder for demuxer-level seeking to work for every format symphonia supports.
struct FileMediaSource {
    file: File,
    len: Option<u64>,
}

impl FileMediaSource {
    fn new(file: File) -> Self {
        let len = file.metadata().ok().map(|m| m.len());
        Self { file, len }
    }
}

impl MediaSource for FileMediaSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

impl Read for FileMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

impl Seek for FileMediaSource {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(pos)
    }
}

/// Opens `path` as a symphonia `MediaSource`. Every symphonia reader in the backend goes
/// through here, so they all handle the same files.
///
/// AIFF/AIFF-C files whose `SSND` chunk has a non-zero `offset` (padding between the chunk
/// header and the first sample; some encoders write a few KB of it) are rejected by
/// symphonia ("No support for AIFF block-aligned data"). For those, the file is served
/// through `AiffSsndOffsetSource`, which hides the padding so the file reads like one with
/// `offset == 0`.
pub(crate) fn open_media_source(path: &Path) -> std::io::Result<Box<dyn MediaSource>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if let Some(layout) = AiffSsndOffsetSource::detect(&mut file, len) {
        file.seek(SeekFrom::Start(0))?;
        return Ok(Box::new(AiffSsndOffsetSource::new(file, len, layout)));
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(Box::new(FileMediaSource::new(file)))
}

/// Where an AIFF file's `SSND` padding sits, from `AiffSsndOffsetSource::detect`.
struct AiffSsndLayout {
    form_size: u32,
    ssnd_pos: u64,
    ssnd_size: u32,
    offset: u32,
}

/// A view of an AIFF file with its `SSND` padding cut out: the FORM and SSND sizes shrink
/// by the padding, the SSND `offset`/`blockSize` fields read as 0, and everything after
/// them is shifted back over the padding. Positions are in that view.
struct AiffSsndOffsetSource {
    file: File,
    /// Up to here the view is the file itself (apart from `patches`).
    split: u64,
    /// Bytes skipped at `split`: the padding.
    skip: u64,
    len: u64,
    /// Rewritten big-endian u32 fields: (position, value).
    patches: [(u64, [u8; 4]); 4],
    pos: u64,
}

impl AiffSsndOffsetSource {
    /// Walks the chunks of a FORM AIFF/AIFC file and returns its SSND layout when the
    /// `offset` is non-zero; `None` for anything else (including other formats).
    fn detect(file: &mut File, len: u64) -> Option<AiffSsndLayout> {
        let mut header = [0u8; 12];
        file.seek(SeekFrom::Start(0)).ok()?;
        file.read_exact(&mut header).ok()?;
        if &header[0..4] != b"FORM" || !(&header[8..12] == b"AIFF" || &header[8..12] == b"AIFC") {
            return None;
        }
        let form_size = u32::from_be_bytes(header[4..8].try_into().ok()?);
        let mut pos = 12u64;
        while pos + 8 <= len {
            let mut chunk = [0u8; 8];
            file.seek(SeekFrom::Start(pos)).ok()?;
            file.read_exact(&mut chunk).ok()?;
            let size = u32::from_be_bytes(chunk[4..8].try_into().ok()?);
            if &chunk[0..4] == b"SSND" {
                let mut fields = [0u8; 4];
                file.read_exact(&mut fields).ok()?;
                let offset = u32::from_be_bytes(fields);
                // The padding must fit in the chunk, after the 8 bytes of offset/blockSize.
                if offset == 0 || u64::from(offset) + 8 > u64::from(size) {
                    return None;
                }
                return Some(AiffSsndLayout {
                    form_size,
                    ssnd_pos: pos,
                    ssnd_size: size,
                    offset,
                });
            }
            pos += 8 + u64::from(size) + u64::from(size & 1);
        }
        None
    }

    fn new(file: File, len: u64, layout: AiffSsndLayout) -> Self {
        let AiffSsndLayout {
            form_size,
            ssnd_pos,
            ssnd_size,
            offset,
        } = layout;
        Self {
            file,
            split: ssnd_pos + 16,
            skip: u64::from(offset),
            len: len - u64::from(offset),
            patches: [
                (4, form_size.saturating_sub(offset).to_be_bytes()),
                (ssnd_pos + 4, (ssnd_size - offset).to_be_bytes()),
                (ssnd_pos + 8, [0; 4]),
                (ssnd_pos + 12, [0; 4]),
            ],
            pos: 0,
        }
    }
}

impl MediaSource for AiffSsndOffsetSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

impl Read for AiffSsndOffsetSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let start = self.pos;
        let (real, max) = if start < self.split {
            (start, (self.split - start) as usize)
        } else {
            (start + self.skip, (self.len - start) as usize)
        };
        let want = buf.len().min(max);
        self.file.seek(SeekFrom::Start(real))?;
        let n = self.file.read(&mut buf[..want])?;
        for (at, bytes) in &self.patches {
            for (i, byte) in bytes.iter().enumerate() {
                let p = at + i as u64;
                if p >= start && p < start + n as u64 {
                    buf[(p - start) as usize] = *byte;
                }
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for AiffSsndOffsetSource {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        let next = next.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before start")
        })?;
        self.pos = next;
        Ok(next)
    }
}

/// The codecs every symphonia decoder in the backend is made from: symphonia's own, plus
/// the libopus-backed Opus decoder (`opus_decoder`), which symphonia lacks.
fn codecs() -> &'static CodecRegistry {
    static CODECS: std::sync::OnceLock<CodecRegistry> = std::sync::OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<crate::opus_decoder::OpusDecoder>();
        registry
    })
}

/// Opens and probes `path` for every symphonia reader in the backend. The format hint is
/// `extension`, or the file's own extension when `None`.
pub(crate) fn probe_format(
    path: &Path,
    extension: Option<&str>,
) -> Result<Box<dyn FormatReader>, SymphoniaError> {
    let source = open_media_source(path)?;
    let mut hint = Hint::new();
    if let Some(ext) = extension.or_else(|| path.extension().and_then(|ext| ext.to_str())) {
        hint.with_extension(ext);
    }
    symphonia::default::get_probe().probe(
        &hint,
        MediaSourceStream::new(source, Default::default()),
        FormatOptions::default(),
        MetadataOptions::default(),
    )
}

/// The first track symphonia can decode, with its audio parameters: the audio in a video
/// file, where the container's default track is often the (undecodable) video.
pub(crate) fn audio_track(format: &dyn FormatReader) -> Option<(&Track, &AudioCodecParameters)> {
    format
        .tracks()
        .iter()
        .find_map(|track| match &track.codec_params {
            Some(CodecParameters::Audio(params)) if params.codec != CODEC_ID_NULL_AUDIO => {
                Some((track, params))
            }
            _ => None,
        })
}

/// A decoder for `params`. `gapless` trims the encoder delay and padding.
fn make_decoder(
    params: &AudioCodecParameters,
    gapless: bool,
) -> Result<Box<dyn AudioDecoder>, SymphoniaError> {
    codecs().make_audio_decoder(params, &AudioDecoderOptions::default().gapless(gapless))
}

/// Whether rekordbox plays `params`' codec with its encoder delay and padding kept: MP3 (it
/// ignores the LAME delay field) and AAC (it doesn't skip the priming). Every other codec
/// is trimmed as its spec says; a Vorbis stream's first packet, for one, isn't audio.
fn rekordbox_keeps_encoder_delay(params: &AudioCodecParameters) -> bool {
    [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_AAC].contains(&params.codec)
}

/// A decoder on rekordbox's timeline, for analysis and transcodes, so beat grids, cues and
/// transcode offsets line up with what rekordbox and the players show. Readers put
/// `timeline_lead_in_frames` of silence before its first decoded frame.
pub(crate) fn make_timeline_decoder(
    params: &AudioCodecParameters,
) -> Result<Box<dyn AudioDecoder>, SymphoniaError> {
    make_decoder(params, !rekordbox_keeps_encoder_delay(params))
}

/// Whether symphonia 0.5's decoder for `params` clamped float samples to [-1, 1]: its MPEG
/// audio and Vorbis decoders did, 0.6's don't. Float readers clamp these themselves to keep
/// their results.
pub(crate) fn clamps_float_samples(params: &AudioCodecParameters) -> bool {
    [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS].contains(&params.codec)
}

/// The track's length in frames on rekordbox's timeline (`make_timeline_decoder`): with the
/// encoder delay and padding, which symphonia's frame count leaves out, for the codecs
/// rekordbox plays untrimmed, and the `timeline_lead_in_frames`.
pub(crate) fn timeline_frames(
    path: &Path,
    track: &Track,
    params: &AudioCodecParameters,
) -> Option<u64> {
    let extra = if rekordbox_keeps_encoder_delay(params) {
        u64::from(track.delay.unwrap_or(0)) + u64::from(track.padding.unwrap_or(0))
    } else {
        0
    };
    let lead_in = timeline_lead_in_frames(path, params) as u64;
    track.num_frames.map(|frames| frames + extra + lead_in)
}

/// Frames of silence rekordbox plays before what symphonia decodes from `path`: an MP3
/// whose first frame is a Xing/Info header with the MPEG CRC flag set (old LAME versions
/// with error protection on) has that header frame played as audio by rekordbox, which
/// symphonia skips as a header. Checked against rekordbox's first beats (2026-12-04);
/// symphonia 0.5 didn't recognize these headers and decoded them the same way. Readers on
/// the timeline put this much silence before the first decoded frame. 0 for anything else.
pub(crate) fn timeline_lead_in_frames(path: &Path, params: &AudioCodecParameters) -> usize {
    if ![CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3].contains(&params.codec) {
        return 0;
    }
    crc_protected_header_frame_samples(path).unwrap_or(0)
}

/// The samples per channel of `path`'s first MPEG Layer III frame when it's a Xing/Info
/// header frame with the CRC flag set; `None` otherwise.
fn crc_protected_header_frame_samples(path: &Path) -> Option<usize> {
    let mut file = File::open(path).ok()?;
    let mut id3 = [0u8; 10];
    file.read_exact(&mut id3).ok()?;
    let start = if &id3[..3] == b"ID3" {
        let size = id3[6..10]
            .iter()
            .fold(0u64, |size, byte| (size << 7) | u64::from(byte & 0x7f));
        let footer = if id3[5] & 0x10 != 0 { 10 } else { 0 };
        10 + size + footer
    } else {
        0
    };
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.take(4096).read_to_end(&mut buf).ok()?;
    let pos = buf
        .windows(2)
        .position(|pair| pair[0] == 0xff && pair[1] & 0xe0 == 0xe0)?;
    let header = u32::from_be_bytes(buf.get(pos..pos + 4)?.try_into().ok()?);
    // Version: 3 MPEG-1, 2 MPEG-2, 0 MPEG-2.5, 1 reserved. Layer: 1 is Layer III.
    let version = (header >> 19) & 0x3;
    let layer = (header >> 17) & 0x3;
    let crc_present = (header >> 16) & 0x1 == 0;
    if version == 1 || layer != 1 || !crc_present {
        return None;
    }
    let mono = (header >> 6) & 0x3 == 0x3;
    let mpeg1 = version == 3;
    // Encoders write the tag right after the side information, CRC flag or not.
    let side_info = match (mpeg1, mono) {
        (true, true) => 17,
        (true, false) => 32,
        (false, true) => 9,
        (false, false) => 17,
    };
    let tag = buf.get(pos + 4 + side_info..pos + 8 + side_info)?;
    (tag == b"Xing" || tag == b"Info").then_some(if mpeg1 { 1152 } else { 576 })
}

#[derive(Debug)]
pub struct DecoderError(pub String);

impl std::fmt::Display for DecoderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for DecoderError {}

fn to_decoder_error(err: SymphoniaError) -> DecoderError {
    DecoderError(err.to_string())
}

/// A streaming, seekable audio source backed directly by symphonia. Produces `f32` samples,
/// rodio's sample type, so it's a drop-in for `sink.append(...)`.
/// Gapless: the encoder delay and padding are trimmed.
pub struct SeekableSymphoniaSource {
    decoder: Box<dyn AudioDecoder>,
    format: Box<dyn FormatReader>,
    track_id: u32,
    current_frame_offset: usize,
    total_duration: Option<Time>,
    /// The last decoded packet, interleaved.
    buffer: Vec<f32>,
    rate: u32,
    channels: u16,
}

impl SeekableSymphoniaSource {
    pub fn open(path: &Path) -> Result<Self, DecoderError> {
        let format = probe_format(path, None).map_err(to_decoder_error)?;
        let (track, params) = audio_track(format.as_ref())
            .ok_or_else(|| DecoderError("no track with a supported codec".to_string()))?;
        let decoder = make_decoder(params, true).map_err(to_decoder_error)?;
        let track_id = track.id;
        let total_duration = track
            .time_base
            .zip(track.num_frames)
            .and_then(|(base, frames)| base.calc_duration(Frames::new(frames)));

        let mut source = Self {
            decoder,
            format,
            track_id,
            current_frame_offset: 0,
            total_duration,
            buffer: Vec::new(),
            rate: 0,
            channels: 0,
        };
        let mut decode_errors: usize = 0;
        loop {
            let packet = match source.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    return Err(DecoderError("audio file produced no samples".to_string()));
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Err(DecoderError("audio file produced no samples".to_string()));
                }
                Err(err) => return Err(to_decoder_error(err)),
            };
            if packet.track_id != track_id {
                continue;
            }
            match source.decoder.decode(&packet) {
                Ok(_) => break,
                Err(SymphoniaError::DecodeError(_)) => {
                    decode_errors += 1;
                    if decode_errors > MAX_DECODE_RETRIES {
                        return Err(DecoderError(
                            "too many consecutive decode errors".to_string(),
                        ));
                    }
                }
                Err(err) => return Err(to_decoder_error(err)),
            }
        }
        source.take_decoded();
        Ok(source)
    }

    /// Copies the decoder's last packet into `buffer`.
    fn take_decoded(&mut self) {
        let decoded = self.decoder.last_decoded();
        self.rate = decoded.spec().rate();
        self.channels = u16::try_from(decoded.spec().channels().count()).unwrap_or(u16::MAX);
        decoded.copy_to_vec_interleaved(&mut self.buffer);
    }

    /// The next packet of the track, `None` at the end of the stream or on a read error.
    fn next_track_packet(&mut self) -> Option<symphonia::core::packet::Packet> {
        loop {
            let packet = self.format.next_packet().ok().flatten()?;
            if packet.track_id == self.track_id {
                return Some(packet);
            }
        }
    }

    /// Decodes the next packet of the track into `buffer`, retrying past a few undecodable
    /// packets.
    fn decode_next(&mut self) -> Option<()> {
        let packet = self.next_track_packet()?;
        let mut ok = self.decoder.decode(&packet).is_ok();
        for _ in 0..MAX_DECODE_RETRIES {
            if ok {
                break;
            }
            let packet = self.next_track_packet()?;
            ok = self.decoder.decode(&packet).is_ok();
        }
        if !ok {
            return None;
        }
        self.take_decoded();
        Some(())
    }

    fn refine_position(&mut self, seek_res: SeekedTo) -> Result<(), DecoderError> {
        let mut samples_to_pass = u64::try_from(
            seek_res
                .required_ts
                .get()
                .saturating_sub(seek_res.actual_ts.get()),
        )
        .unwrap_or(0);
        let packet = loop {
            let candidate = self
                .next_track_packet()
                .ok_or_else(|| DecoderError("end of stream while seeking".to_string()))?;
            if candidate.dur.get() > samples_to_pass {
                break candidate;
            }
            samples_to_pass -= candidate.dur.get();
        };

        let mut decoded = self.decoder.decode(&packet).map(|_| ());
        for _ in 0..MAX_DECODE_RETRIES {
            if decoded.is_err() {
                let packet = self
                    .next_track_packet()
                    .ok_or_else(|| DecoderError("end of stream while seeking".to_string()))?;
                decoded = self.decoder.decode(&packet).map(|_| ());
            } else {
                break;
            }
        }
        decoded.map_err(to_decoder_error)?;
        self.take_decoded();
        self.current_frame_offset = samples_to_pass as usize * usize::from(self.channels);
        Ok(())
    }
}

impl Iterator for SeekableSymphoniaSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.current_frame_offset >= self.buffer.len() {
            self.decode_next()?;
            self.current_frame_offset = 0;
        }

        let sample = *self.buffer.get(self.current_frame_offset)?;
        self.current_frame_offset += 1;
        Some(sample)
    }
}

impl Source for SeekableSymphoniaSource {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.buffer.len())
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(self.channels).unwrap_or(nz!(1))
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(self.rate).unwrap_or(nz!(1))
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration.map(|time| {
            let (seconds, nanos) = time.parts();
            Duration::new(u64::try_from(seconds).unwrap_or(0), nanos)
        })
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), RodioSeekError> {
        let seek_beyond_end = self
            .total_duration()
            .is_some_and(|dur| dur.saturating_sub(pos).as_millis() < 1);

        let time: Time = if seek_beyond_end {
            let time = self.total_duration.expect("checked by seek_beyond_end");
            skip_back_a_tiny_bit(time)
        } else {
            Time::try_from_secs_f64(pos.as_secs_f64()).unwrap_or(Time::ZERO)
        };

        let to_skip = self.current_frame_offset % usize::from(self.channels().get());

        let seek_res = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: None,
                },
            )
            .map_err(|err| RodioSeekError::Other(Arc::new(to_decoder_error(err))))?;

        self.refine_position(seek_res)
            .map_err(|err| RodioSeekError::Other(Arc::new(err)))?;
        self.current_frame_offset += to_skip;

        Ok(())
    }
}

/// 0.1 ms before `time`, not before zero: a seek target just inside the end of the track.
fn skip_back_a_tiny_bit(time: Time) -> Time {
    match time.checked_sub_micros(100) {
        Some(earlier) if !earlier.is_negative() => earlier,
        _ => Time::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_fixture_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/formats/track_format_wav.wav")
    }

    fn flac_fixture_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/formats/track_format_flac.flac")
    }

    /// A 16-bit stereo AIFF-C `sowt` file whose SSND chunk has `offset` bytes of padding
    /// (0xEE) before `frames` frames of samples.
    fn write_padded_aifc(path: &Path, offset: u32, frames: u32) {
        let data_len = frames * 4;
        let ssnd_size = 8 + offset + data_len;
        let comm: Vec<u8> = [
            &2u16.to_be_bytes()[..],
            &frames.to_be_bytes(),
            &16u16.to_be_bytes(),
            // 44100 as an 80-bit extended float.
            &[0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0],
            b"sowt",
            &[0, 0],
        ]
        .concat();
        let mut body = Vec::new();
        body.extend_from_slice(b"AIFC");
        body.extend_from_slice(b"FVER");
        body.extend_from_slice(&4u32.to_be_bytes());
        body.extend_from_slice(&0xA280_5140u32.to_be_bytes());
        body.extend_from_slice(b"COMM");
        body.extend_from_slice(&(comm.len() as u32).to_be_bytes());
        body.extend_from_slice(&comm);
        body.extend_from_slice(b"SSND");
        body.extend_from_slice(&ssnd_size.to_be_bytes());
        body.extend_from_slice(&offset.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend(std::iter::repeat_n(0xEE, offset as usize));
        for i in 0..frames {
            let v = ((i % 200) as i16 - 100) * 100;
            body.extend_from_slice(&v.to_le_bytes());
            body.extend_from_slice(&v.to_le_bytes());
        }
        let mut file = b"FORM".to_vec();
        file.extend_from_slice(&(body.len() as u32).to_be_bytes());
        file.extend_from_slice(&body);
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn aiff_with_ssnd_padding_decodes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("padded.aiff");
        write_padded_aifc(&path, 2280, 44_100);

        let mut source = SeekableSymphoniaSource::open(&path).expect("padded AIFF should open");
        assert_eq!(source.channels().get(), 2);
        assert_eq!(source.sample_rate().get(), 44_100);
        // The first samples are the audio, not the 0xEE padding.
        let first: Vec<i16> = source
            .by_ref()
            .take(4)
            .map(|sample| (sample * 32_768.0).round() as i16)
            .collect();
        assert_eq!(first, vec![-10_000, -10_000, -9_900, -9_900]);
        assert_eq!(source.count(), 44_100 * 2 - 4);
    }

    #[test]
    fn aiff_without_padding_is_read_as_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.aiff");
        write_padded_aifc(&path, 0, 100);
        let mut file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        assert!(AiffSsndOffsetSource::detect(&mut file, len).is_none());
        assert!(SeekableSymphoniaSource::open(&path).is_ok());
    }

    /// An ID3v2 tag, then one MPEG-1 Layer III stereo frame header (`second` is its second
    /// byte: 0xFA with the CRC flag, 0xFB without) with `tag` written right after the
    /// 32 bytes of side information.
    fn write_header_frame(path: &Path, second: u8, tag: &[u8; 4]) {
        let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x05".to_vec();
        bytes.extend_from_slice(&[0; 5]);
        bytes.extend_from_slice(&[0xff, second, 0x90, 0x44]);
        bytes.extend_from_slice(&[0x12; 32]);
        bytes.extend_from_slice(tag);
        bytes.extend_from_slice(&[0; 400]);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn a_crc_protected_header_frame_is_played_as_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.mp3");
        write_header_frame(&path, 0xfa, b"Xing");
        assert_eq!(crc_protected_header_frame_samples(&path), Some(1152));
        write_header_frame(&path, 0xfa, b"Info");
        assert_eq!(crc_protected_header_frame_samples(&path), Some(1152));
        // Without the CRC flag rekordbox skips the header, as symphonia does.
        write_header_frame(&path, 0xfb, b"Xing");
        assert_eq!(crc_protected_header_frame_samples(&path), None);
        // An audio frame with the CRC flag isn't a header.
        write_header_frame(&path, 0xfa, b"\x12\x34\x56\x78");
        assert_eq!(crc_protected_header_frame_samples(&path), None);
    }

    #[test]
    fn decoder_error_display_shows_message() {
        let err = DecoderError("boom".to_string());
        assert_eq!(err.to_string(), "boom");
    }

    #[test]
    fn skip_back_a_tiny_bit_subtracts_a_tenth_of_a_millisecond() {
        let result = skip_back_a_tiny_bit(Time::from_millis(10_500));
        assert_eq!(result.parts(), (10, 499_900_000));
    }

    #[test]
    fn skip_back_a_tiny_bit_borrows_a_second() {
        let result = skip_back_a_tiny_bit(Time::try_new(5, 50_000).unwrap());
        assert_eq!(result.parts(), (4, 999_950_000));
    }

    #[test]
    fn skip_back_a_tiny_bit_saturates_at_zero() {
        let result = skip_back_a_tiny_bit(Time::try_new(0, 10_000).unwrap());
        assert_eq!(result, Time::ZERO);
    }

    #[test]
    fn seekable_symphonia_source_exposes_stream_metadata() {
        let decoder =
            SeekableSymphoniaSource::open(&wav_fixture_path()).expect("should decode wav fixture");
        assert!(decoder.current_span_len().unwrap_or(0) > 0);
    }

    #[test]
    fn seekable_symphonia_source_iterates_samples_across_packet_boundaries() {
        let decoder = SeekableSymphoniaSource::open(&flac_fixture_path())
            .expect("should decode flac fixture");
        // Pull far more samples than a single packet holds to force at least
        // one internal packet refill (Iterator::next's buffer-exhausted branch).
        let samples: Vec<f32> = decoder.take(200_000).collect();
        assert!(!samples.is_empty());
    }

    #[test]
    fn seekable_symphonia_source_open_errors_for_non_audio_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("not_audio.wav");
        std::fs::write(&path, b"definitely not audio data").unwrap();
        let Err(err) = SeekableSymphoniaSource::open(&path) else {
            panic!("expected an error for a non-audio file");
        };
        assert!(!err.0.is_empty());
    }
}
