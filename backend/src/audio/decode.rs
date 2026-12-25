//! Audio decoding for the whole backend: playback (`SeekableSymphoniaSource`, the
//! `rodio::Source` the player queues), analysis, transcoding and the format check all open
//! files through here, so they all read the same files the same way.
//!
//! rodio is built without decoders and only plays the samples (`Player`/`MixerDeviceSink`
//! over `cpal`). The reader here is symphonia's own `FormatReader`/`Decoder`, over a
//! `MediaSource` that reports the file's real byte length: several demuxers (FLAC's in
//! particular) can only seek with it.

use super::error::{AudioError, AudioResult};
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
use symphonia::core::units::{Time, Timestamp};

// Decode errors are not considered fatal — retry on the next packet, up to a point.
const MAX_DECODE_RETRIES: usize = 3;

/// A `symphonia::core::io::MediaSource` over a file that reports its real byte length,
/// which demuxer-level seeking needs.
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
fn open_media_source(path: &Path) -> std::io::Result<Box<dyn MediaSource>> {
    Ok(Box::new(FileMediaSource::new(File::open(path)?)))
}

/// The codecs every symphonia decoder in the backend is made from: symphonia's own, plus
/// the libopus-backed Opus decoder (`opus`), which symphonia lacks.
fn codecs() -> &'static CodecRegistry {
    static CODECS: std::sync::OnceLock<CodecRegistry> = std::sync::OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<super::opus::OpusDecoder>();
        registry
    })
}

/// Opens and probes `path` for every symphonia reader in the backend. The format hint is
/// `extension`, or the file's own extension when `None`.
pub fn probe_format(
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
pub fn audio_track(format: &dyn FormatReader) -> Option<(&Track, &AudioCodecParameters)> {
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
pub fn make_timeline_decoder(
    params: &AudioCodecParameters,
) -> Result<Box<dyn AudioDecoder>, SymphoniaError> {
    make_decoder(params, !rekordbox_keeps_encoder_delay(params))
}

/// Whether symphonia 0.5's decoder for `params` clamped float samples to [-1, 1]: its MPEG
/// audio and Vorbis decoders did, 0.6's don't. Float readers clamp these themselves to keep
/// their results.
pub fn clamps_float_samples(params: &AudioCodecParameters) -> bool {
    [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS].contains(&params.codec)
}

/// The track's length in frames on rekordbox's timeline (`make_timeline_decoder`): with the
/// encoder delay and padding, which symphonia's frame count leaves out, for the codecs
/// rekordbox plays untrimmed, and the `timeline_lead_in_frames`.
pub fn timeline_frames(path: &Path, track: &Track, params: &AudioCodecParameters) -> Option<u64> {
    let extra = if rekordbox_keeps_encoder_delay(params) {
        u64::from(track.delay.unwrap_or(0)) + u64::from(track.padding.unwrap_or(0))
    } else {
        0
    };
    let lead_in = timeline_lead_in_frames(path, params) as u64;
    track.num_frames.map(|frames| frames + extra + lead_in)
}

/// Frames of silence rekordbox and the players play before what symphonia decodes from
/// `path`: an MP3's Xing/Info header frame, which symphonia skips, when they play it as
/// audio (`FirstFrame::header_played`). Readers on the timeline put this much silence
/// before the first decoded frame. 0 for anything else.
pub fn timeline_lead_in_frames(path: &Path, params: &AudioCodecParameters) -> usize {
    if ![CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3].contains(&params.codec) {
        return 0;
    }
    FirstFrame::read(path)
        .filter(|frame| frame.header_played == Some(true))
        .map_or(0, |frame| frame.samples)
}

/// How many ms later an MP3's audio is on the timeline than analysis up to 0.9.1 had it:
/// that version left out the header frame unless it had the CRC flag. `None` when it had
/// it right, or the file can't be read.
pub fn mp3_shift_since_0_9_1_ms(path: &Path) -> Option<u32> {
    FirstFrame::read(path)
        .filter(|frame| frame.header_played == Some(true) && !frame.crc)
        .map(|frame| frame.ms())
}

/// How many ms later an MP3's audio is on the timeline than in Mixxx, which always drops
/// the first frame of an MP3, header or not (its `soundsourcemp3.cpp`), and keeps the
/// encoder delay. 0 for a file that isn't an MP3 or can't be read.
pub fn mp3_shift_from_mixxx_ms(path: &Path) -> u32 {
    if super::AudioFormat::of_path(path) != Some(super::AudioFormat::Mp3) {
        return 0;
    }
    FirstFrame::read(path)
        .filter(|frame| frame.header_played != Some(false))
        .map_or(0, |frame| frame.ms())
}

/// The first MPEG Layer III frame of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FirstFrame {
    /// Samples per channel.
    samples: usize,
    sample_rate: u32,
    crc: bool,
    /// For a Xing/Info header frame, whether rekordbox and the players play it as audio;
    /// `None` for a frame of audio. They play one with the CRC flag whatever wrote it (old
    /// LAME versions with error protection on; checked against rekordbox's first beats,
    /// 2026-12-04), else it depends on the encoder (`mp3_frame::header_frame_is_played`).
    header_played: Option<bool>,
}

impl FirstFrame {
    fn read(path: &Path) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let mut id3 = [0u8; 10];
        file.read_exact(&mut id3).ok()?;
        let start = crate::mp3_frame::id3v2_tag_len(&id3)?;
        file.seek(SeekFrom::Start(start as u64)).ok()?;
        let mut buf = Vec::new();
        file.take(8192).read_to_end(&mut buf).ok()?;
        (0..buf.len().saturating_sub(3)).find_map(|at| Self::parse(&buf[at..]))
    }

    /// The frame `bytes` starts with.
    fn parse(bytes: &[u8]) -> Option<Self> {
        let header = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
        // Version: 3 MPEG-1, 2 MPEG-2, 0 MPEG-2.5, 1 reserved. Layer: 1 is Layer III.
        let version = (header >> 19) & 0x3;
        let rate_index = ((header >> 10) & 0x3) as usize;
        if header >> 21 != 0x7ff
            || version == 1
            || (header >> 17) & 0x3 != 1
            || matches!((header >> 12) & 0xf, 0 | 0xf)
            || rate_index == 3
        {
            return None;
        }
        let base_rate = [44_100, 48_000, 32_000][rate_index];
        let (samples, sample_rate) = match version {
            3 => (1152, base_rate),
            2 => (576, base_rate / 2),
            _ => (576, base_rate / 4),
        };
        let crc = (header >> 16) & 0x1 == 0;
        let tag_at = crate::mp3_frame::xing_tag_offset(header);
        let is_header = bytes
            .get(tag_at..tag_at + 4)
            .is_some_and(|tag| tag == b"Xing" || tag == b"Info");
        Some(Self {
            samples,
            sample_rate,
            crc,
            header_played: is_header.then(|| {
                crc || crate::mp3_frame::xing_fields(bytes, tag_at)
                    .and_then(|(_, encoder)| crate::mp3_frame::header_frame_is_played(encoder))
                    .unwrap_or(false)
            }),
        })
    }

    fn ms(self) -> u32 {
        (self.samples as f64 * 1000.0 / f64::from(self.sample_rate)).round() as u32
    }
}

fn to_decoder_error(err: SymphoniaError) -> AudioError {
    AudioError::Invalid(err.to_string())
}

/// A streaming, seekable audio source backed directly by symphonia. Produces `f32` samples,
/// rodio's sample type, so it's a drop-in for `sink.append(...)`.
/// On rekordbox's timeline (`make_timeline_decoder`), so a position heard here is the same
/// position in the waveform, the beat grid and on the players.
pub struct SeekableSymphoniaSource {
    decoder: Box<dyn AudioDecoder>,
    format: Box<dyn FormatReader>,
    track_id: u32,
    current_frame_offset: usize,
    total_duration: Option<Time>,
    /// Frames of silence before the first decoded one (`timeline_lead_in_frames`).
    lead_in: usize,
    /// The timestamp of the first decoded frame: negative for an MP3 whose encoder delay
    /// is played.
    first_ts: Timestamp,
    /// How far before a seek target decoding starts: MP3 and AAC frames overlap.
    preroll: i64,
    /// The last decoded packet, interleaved.
    buffer: Vec<f32>,
    rate: u32,
    channels: u16,
}

impl SeekableSymphoniaSource {
    pub fn open(path: &Path) -> AudioResult<Self> {
        let format = probe_format(path, None).map_err(to_decoder_error)?;
        let (track, params) = audio_track(format.as_ref())
            .ok_or_else(|| AudioError::Invalid("no track with a supported codec".to_string()))?;
        let decoder = make_timeline_decoder(params).map_err(to_decoder_error)?;
        let track_id = track.id;
        let lead_in = timeline_lead_in_frames(path, params);
        let total_duration = params
            .sample_rate
            .filter(|rate| *rate > 0)
            .zip(timeline_frames(path, track, params))
            .and_then(|(rate, frames)| Time::try_from_secs_f64(frames as f64 / f64::from(rate)));
        let keeps_delay = rekordbox_keeps_encoder_delay(params);

        let mut source = Self {
            decoder,
            format,
            track_id,
            current_frame_offset: 0,
            total_duration,
            lead_in,
            first_ts: Timestamp::ZERO,
            preroll: if keeps_delay { 2048 } else { 0 },
            buffer: Vec::new(),
            rate: 0,
            channels: 0,
        };
        let mut decode_errors: usize = 0;
        loop {
            let packet = match source.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    return Err(AudioError::Invalid(
                        "audio file produced no samples".to_string(),
                    ));
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Err(AudioError::Invalid(
                        "audio file produced no samples".to_string(),
                    ));
                }
                Err(err) => return Err(to_decoder_error(err)),
            };
            if packet.track_id != track_id {
                continue;
            }
            if keeps_delay {
                source.first_ts = source.first_ts.min(packet.pts);
            }
            match source.decoder.decode(&packet) {
                Ok(_) => break,
                Err(SymphoniaError::DecodeError(_)) => {
                    decode_errors += 1;
                    if decode_errors > MAX_DECODE_RETRIES {
                        return Err(AudioError::Invalid(
                            "too many consecutive decode errors".to_string(),
                        ));
                    }
                }
                Err(err) => return Err(to_decoder_error(err)),
            }
        }
        source.take_decoded();
        source.prepend_silence(lead_in);
        Ok(source)
    }

    /// Puts `frames` of silence before what `buffer` holds.
    fn prepend_silence(&mut self, frames: usize) {
        self.buffer.splice(
            0..0,
            std::iter::repeat_n(0.0, frames * usize::from(self.channels)),
        );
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

    /// Decodes from where a seek landed up to the frame at `wanted_ts`. The packets before
    /// its own are decoded too: MP3 and AAC frames need the ones before them.
    fn refine_position(&mut self, seek_res: SeekedTo, wanted_ts: i64) -> AudioResult<()> {
        self.decoder.reset();
        let mut left =
            u64::try_from(wanted_ts.saturating_sub(seek_res.actual_ts.get())).unwrap_or(0);
        let mut failed = 0usize;
        loop {
            let packet = self
                .next_track_packet()
                .ok_or_else(|| AudioError::Invalid("end of stream while seeking".to_string()))?;
            // With the delay and padding, which the timeline decoder keeps.
            let block = packet.block_dur().get();
            let reached = block > left;
            match self.decoder.decode(&packet).map(|_| ()) {
                Ok(()) if reached => {
                    self.take_decoded();
                    // A timestamp isn't always one frame (HE-AAC's core runs at half rate).
                    let frames = self.buffer.len() / usize::from(self.channels.max(1));
                    let skip = (left as f64 * frames as f64 / block as f64).round() as usize;
                    self.current_frame_offset = skip.min(frames) * usize::from(self.channels);
                    return Ok(());
                }
                Err(err) if reached => {
                    failed += 1;
                    if failed > MAX_DECODE_RETRIES {
                        return Err(to_decoder_error(err));
                    }
                    left = 0;
                }
                // Data from before the seek point may be missing here.
                _ => left -= block,
            }
        }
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

        // Where `time` is after the silence, and how much of the silence is left there.
        let rate = f64::from(self.sample_rate().get());
        let wanted = (time_secs(time) * rate).round() as usize;
        let silence_left = self.lead_in.saturating_sub(wanted);
        let after = Time::try_from_secs_f64(wanted.saturating_sub(self.lead_in) as f64 / rate)
            .unwrap_or(Time::ZERO);
        let wanted_ts = self
            .format
            .tracks()
            .iter()
            .find(|track| track.id == self.track_id)
            .and_then(|track| track.time_base)
            .and_then(|base| base.calc_timestamp(after))
            .map(|ts| ts.get().saturating_add(self.first_ts.get()));
        let to = match wanted_ts {
            Some(ts) => SeekTo::Timestamp {
                ts: Timestamp::new(ts.saturating_sub(self.preroll).max(self.first_ts.get())),
                track_id: self.track_id,
            },
            None => SeekTo::Time {
                time: after,
                track_id: None,
            },
        };

        let seek_res = self
            .format
            .seek(SeekMode::Accurate, to)
            .map_err(|err| RodioSeekError::Other(Arc::new(to_decoder_error(err))))?;

        let wanted_ts = wanted_ts.unwrap_or(seek_res.required_ts.get());
        self.refine_position(seek_res, wanted_ts)
            .map_err(|err| RodioSeekError::Other(Arc::new(err)))?;
        self.prepend_silence(silence_left);
        self.current_frame_offset += to_skip;

        Ok(())
    }
}

fn time_secs(time: Time) -> f64 {
    let (seconds, nanos) = time.parts();
    seconds as f64 + f64::from(nanos) / 1e9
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
        assert!(SeekableSymphoniaSource::open(&path).is_ok());
    }

    /// An ID3v2 tag, then one MPEG-1 Layer III stereo frame header (`second` is its second
    /// byte: 0xFA with the CRC flag, 0xFB without) with `tag` written right after the
    /// 32 bytes of side information, then no flags and `encoder`.
    fn write_header_frame(path: &Path, second: u8, tag: &[u8; 4], encoder: &[u8; 9]) {
        let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x05".to_vec();
        bytes.extend_from_slice(&[0; 5]);
        bytes.extend_from_slice(&[0xff, second, 0x90, 0x44]);
        bytes.extend_from_slice(&[0x12; 32]);
        bytes.extend_from_slice(tag);
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(encoder);
        bytes.extend_from_slice(&[0; 400]);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_header_frame_is_played_as_rekordbox_does() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frame.mp3");
        for (second, tag, encoder, played) in [
            // With the CRC flag, whatever wrote it.
            (0xfa, b"Xing", b"\0\0\0\0\0\0\0\0\0", Some(true)),
            (0xfa, b"Info", b"Lavc58.13", Some(true)),
            // Without it, by encoder.
            (0xfb, b"Info", b"LAME3.100", Some(true)),
            (0xfb, b"Xing", b"LAME3.99r", Some(true)),
            (0xfb, b"Info", b"iTunes 12", Some(true)),
            (0xfb, b"Info", b"Lavc58.13", Some(false)),
            (0xfb, b"Xing", b"\0\0\0\0\0\0\0\0\0", Some(false)),
            // Audio, not a header.
            (0xfa, b"\x12\x34\x56\x78", b"LAME3.100", None),
        ] {
            write_header_frame(&path, second, tag, encoder);
            let frame = FirstFrame::read(&path).unwrap();
            assert_eq!(frame.header_played, played, "{second:x} {encoder:?}");
            assert_eq!((frame.samples, frame.sample_rate), (1152, 44_100));
            // 0.9.1 already had the ones with the CRC flag right.
            let old_was_early = played == Some(true) && second == 0xfb;
            assert_eq!(mp3_shift_since_0_9_1_ms(&path), old_was_early.then_some(26));
            // Mixxx drops the first frame, header or not.
            let expected = if played == Some(false) { 0 } else { 26 };
            assert_eq!(mp3_shift_from_mixxx_ms(&path), expected);
        }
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
        assert!(!err.to_string().is_empty());
    }
}
