//! MPEG-1 Layer III frame headers: the one reader for the seek index builder
//! and the MP3 encoder's output. Also the ID3v2 tag in front of the frames.

/// The bytes of the ID3v2 tag `bytes` starts with (header, body, footer);
/// 0 when there is none. `None` for a header cut short or a size that isn't
/// syncsafe (a byte with its top bit set).
pub(crate) fn id3v2_tag_len(bytes: &[u8]) -> Option<usize> {
    if bytes.get(0..3) != Some(b"ID3") {
        return Some(0);
    }
    let header = bytes.get(0..10)?;
    if header[6..10].iter().any(|byte| byte & 0x80 != 0) {
        return None;
    }
    let size = header[6..10]
        .iter()
        .fold(0usize, |value, byte| (value << 7) | usize::from(*byte));
    let footer = usize::from(header[5] & 0x10 != 0) * 10;
    Some(10 + size + footer)
}

/// Where a header frame's Xing/Info tag starts, from the start of the frame
/// whose 4-byte `header` is given: right after the side information.
/// Encoders put it there whether or not the frame has the CRC flag set (seen
/// on real CRC-protected files, 2026-12-09).
pub(crate) fn xing_tag_offset(header: u32) -> usize {
    let mpeg1 = (header >> 19) & 0x3 == 0x3;
    let mono = (header >> 6) & 0x3 == 0x3;
    let side_info = match (mpeg1, mono) {
        (true, true) => 17,
        (true, false) => 32,
        (false, true) => 9,
        (false, false) => 17,
    };
    4 + side_info
}

/// What a header frame's Xing/Info tag, starting at `tag_at` in `frame`, says:
/// the declared frame count, if any, and the encoder string. `None` when it is
/// cut short.
pub(crate) fn xing_fields(frame: &[u8], tag_at: usize) -> Option<(Option<u32>, &[u8])> {
    let read_u32 = |at: usize| {
        frame
            .get(at..at + 4)
            .map(|bytes| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    let flags = read_u32(tag_at + 4)?;
    let mut cursor = tag_at + 8;
    let declared = if flags & 0x1 != 0 {
        cursor += 4;
        Some(read_u32(cursor - 4)?)
    } else {
        None
    };
    // Byte count, seek table and quality.
    for (flag, len) in [(0x2, 4), (0x4, 100), (0x8, 4)] {
        if flags & flag != 0 {
            cursor += len;
        }
    }
    Some((declared, frame.get(cursor..cursor + 9)?))
}

/// Whether rekordbox and the players play the header frame `encoder` wrote as
/// one more frame of (silent) audio, and count it, or skip it. `None` for an
/// encoder not seen in a rekordbox export. The count is checked against
/// rekordbox's `PVBR` (docs/WAVEFORMS.md), the silence against its waveforms of
/// LAME files (2026-12-25).
pub(crate) fn header_frame_is_played(encoder: &[u8]) -> Option<bool> {
    let is = |name: &[u8]| encoder.starts_with(name);
    if is(b"LAME") || is(b"iTunes") {
        Some(true)
    } else if is(b"Lavc") || is(b"Lavf") || is(b"Lame") {
        Some(false)
    } else {
        None
    }
}

/// One MPEG-1 Layer III frame at `offset` in a file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mp3Frame {
    pub(crate) offset: usize,
    /// Bytes, header and padding included: `144 * bitrate / sample rate`,
    /// plus the padding byte.
    pub(crate) length: usize,
    pub(crate) padding: usize,
    pub(crate) bitrate_kbps: u16,
    pub(crate) sample_rate: u32,
}

/// The MPEG-1 Layer III frame whose header starts at `offset`. `None` for
/// no frame sync, another MPEG version or layer, or a free-format or
/// reserved bitrate or sample rate.
pub(crate) fn parse_mpeg1_layer3_frame(bytes: &[u8], offset: usize) -> Option<Mp3Frame> {
    let header = u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?);
    if header & 0xffe0_0000 != 0xffe0_0000
        || (header >> 19) & 0x3 != 0x3
        || (header >> 17) & 0x3 != 0x1
    {
        return None;
    }
    const BITRATES: [u16; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const SAMPLE_RATES: [u32; 4] = [44_100, 48_000, 32_000, 0];
    let bitrate_kbps = BITRATES[((header >> 12) & 0xf) as usize];
    let sample_rate = SAMPLE_RATES[((header >> 10) & 0x3) as usize];
    if bitrate_kbps == 0 || sample_rate == 0 {
        return None;
    }
    let padding = ((header >> 9) & 1) as usize;
    let length = 144_000 * usize::from(bitrate_kbps) / sample_rate as usize + padding;
    Some(Mp3Frame {
        offset,
        length,
        padding,
        bitrate_kbps,
        sample_rate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_len(header: [u8; 4]) -> Option<usize> {
        parse_mpeg1_layer3_frame(&header, 0).map(|frame| frame.length)
    }

    #[test]
    fn frame_length_follows_the_header() {
        // 320 kbit/s, 44.1 kHz, no padding / padding; 48 kHz.
        assert_eq!(frame_len([0xFF, 0xFB, 0xE0, 0x44]), Some(1044));
        assert_eq!(frame_len([0xFF, 0xFB, 0xE2, 0x44]), Some(1045));
        assert_eq!(frame_len([0xFF, 0xFB, 0xE4, 0x44]), Some(960));
        // MPEG-2, or no sync.
        assert_eq!(frame_len([0xFF, 0xF3, 0xE0, 0x44]), None);
        assert_eq!(frame_len([0x00, 0xFB, 0xE0, 0x44]), None);
    }
}
