//! Shared helpers: little-endian byte reads and writes, and counted and
//! sized text. The PDB's own layouts live in [`crate::pdb`].

// ---------------------------------------------------------------------------
// Byte reads
// ---------------------------------------------------------------------------

/// `bytes` as lowercase hex, two digits per byte.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn read_u8_at(bytes: &[u8], offset: usize) -> Option<u8> {
    bytes.get(offset).copied()
}

pub fn read_u16_le_at(bytes: &[u8], offset: usize) -> Option<u16> {
    bytes
        .get(offset..offset + 2)
        .and_then(|s| <[u8; 2]>::try_from(s).ok())
        .map(u16::from_le_bytes)
}

pub fn read_u32_le_at(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset + 4)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map(u32::from_le_bytes)
}

// ---------------------------------------------------------------------------
// Byte writes
// ---------------------------------------------------------------------------

pub fn write_u8_at(bytes: &mut [u8], offset: usize, value: u8) -> bool {
    if let Some(dst) = bytes.get_mut(offset) {
        *dst = value;
        true
    } else {
        false
    }
}

pub fn write_u16_le_at(bytes: &mut [u8], offset: usize, value: u16) -> bool {
    if let Some(dst) = bytes.get_mut(offset..offset + 2) {
        dst.copy_from_slice(&value.to_le_bytes());
        true
    } else {
        false
    }
}

pub fn write_u32_le_at(bytes: &mut [u8], offset: usize, value: u32) -> bool {
    if let Some(dst) = bytes.get_mut(offset..offset + 4) {
        dst.copy_from_slice(&value.to_le_bytes());
        true
    } else {
        false
    }
}

// ---------------------------------------------------------------------------
// Counted text
// ---------------------------------------------------------------------------

/// `count` followed by the singular or plural phrase ("1 track" / "3 tracks"),
/// English's plural rule. Only for English-only text: log-file lines
/// (`logging::debug`), a repair's file-format detail, `detected_issues`,
/// `Internal` errors. A text a user reads is a catalog key, whose plural forms
/// a translation picks.
pub fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The status line's link to the Event Log ("(2 warnings)"), a field of its own beside the
/// status text; empty without warnings, which shows no link.
pub fn warning_text(warning_count: usize) -> String {
    if warning_count == 0 {
        String::new()
    } else {
        crate::i18n::tr::status_warning_count(warning_count).render()
    }
}

const KIB: f64 = 1024.0;
const MIB: f64 = KIB * KIB;
const GIB: f64 = MIB * KIB;

/// A size as the track tables and headings show it: whole KB and MB, GB with one decimal
/// ("2 KB", "412 MB", "1.2 GB"). Binary units, like file managers and `df` show a USB
/// stick's size.
pub fn byte_size(bytes: u64) -> crate::i18n::Text {
    use crate::i18n::{Num, tr};
    let n = bytes as f64;
    if n >= GIB {
        tr::format_size_gb(Num::fixed(n / GIB, 1))
    } else if n >= MIB {
        tr::format_size_mb(Num::fixed((n / MIB).round(), 0))
    } else {
        tr::format_size_kb(Num::fixed((n / KIB).round(), 0))
    }
}

/// A size with one decimal from KB up, and bytes below that ("512 B", "2.5 KB", "3.0 GB"):
/// for sizes that are small or close together.
pub fn byte_size_precise(bytes: u64) -> crate::i18n::Text {
    use crate::i18n::{Num, tr};
    let n = bytes as f64;
    if n >= GIB {
        tr::format_size_gb(Num::fixed(n / GIB, 1))
    } else if n >= MIB {
        tr::format_size_mb(Num::fixed(n / MIB, 1))
    } else if n >= KIB {
        tr::format_size_kb(Num::fixed(n / KIB, 1))
    } else {
        tr::format_size_b(bytes)
    }
}

/// "30 tracks · 412 MB" above a USB track table. The size is left out when no
/// track in the list has a known size.
pub fn track_list_summary(track_count: usize, size_bytes: u64) -> String {
    use crate::i18n::tr;
    if size_bytes > 0 {
        tr::track_list_summary_size(track_count, byte_size(size_bytes))
    } else {
        tr::format_track_count(track_count)
    }
    .render()
}

/// A length as `m:ss`, or `h:mm:ss` from an hour ("3:45", "1:02:03"), the same in every
/// language. Rounded down to the second.
pub fn duration_text(ms: u64) -> String {
    let seconds = ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A track's Length cell: `duration_text`, or "-" without a known length.
pub fn track_length_text(duration_ms: Option<u64>) -> String {
    match duration_ms {
        Some(ms) if ms > 0 => duration_text(ms),
        _ => "-".to_string(),
    }
}

/// An elapsed time as `duration_text` plus milliseconds ("0:03.062"), for
/// job timings in the Event Log.
pub fn elapsed_text(ms: u64) -> String {
    format!("{}.{:03}", duration_text(ms), ms % 1000)
}

/// Why a list's "Total time" leaves a track out: a playlist or USB list has
/// no length for it, while the library counts only analyzed tracks
/// (`library_length_known`), whatever lengths the others' tags give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    NoLength,
    NotAnalyzed,
}

/// A track list's footer: "Total time: 1:02:03", with "(2 without length)" or,
/// in the library, "(2 not analyzed)" for the tracks it leaves out.
pub fn track_list_total_time(total_ms: u64, left_out_count: usize, left_out: LeftOut) -> String {
    use crate::i18n::tr;
    let duration = duration_text(total_ms);
    match (left_out_count, left_out) {
        (0, _) => tr::track_list_total_time(duration),
        (count, LeftOut::NoLength) => tr::track_list_total_time_unknown(duration, count),
        (count, LeftOut::NotAnalyzed) => tr::track_list_total_time_unanalyzed(duration, count),
    }
    .render()
}

/// A stored RFC 3339 time in the computer's time zone, as "2026-04-07 13:00": the same in
/// every language, like the Backups page's times. Text that isn't such a time comes back
/// as it is.
pub fn local_date_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339.trim())
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| rfc3339.to_string())
}

// ---------------------------------------------------------------------------
// Process helpers
// ---------------------------------------------------------------------------

/// Stop a spawned console-subsystem process (bundled `node`, used to run the
/// essentia analysis runner) from flashing a console window when launched
/// from the GUI app on Windows.
pub fn suppress_console_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod list_text_tests {
    use super::{
        LeftOut, byte_size, byte_size_precise, duration_text, elapsed_text, local_date_time,
        track_list_summary, track_list_total_time, warning_text,
    };

    #[test]
    fn warning_text_is_empty_without_warnings_and_counts_otherwise() {
        assert_eq!(warning_text(0), "");
        assert_eq!(warning_text(1), "(1 warning)");
        assert_eq!(warning_text(2), "(2 warnings)");
    }

    #[test]
    fn byte_size_uses_kb_mb_and_gb_like_the_ui() {
        let size = |bytes| byte_size(bytes).render();
        assert_eq!(size(0), "0 KB");
        assert_eq!(size(1536), "2 KB");
        assert_eq!(size(2560), "3 KB");
        assert_eq!(size(412 * 1024 * 1024), "412 MB");
        assert_eq!(size(1288490189), "1.2 GB");
        assert_eq!(size(27 * 1024 * 1024 * 1024), "27.0 GB");
    }

    #[test]
    fn byte_size_precise_has_a_decimal_from_kb_up() {
        let size = |bytes| byte_size_precise(bytes).render();
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1024), "1.0 KB");
        assert_eq!(size(2560), "2.5 KB");
        assert_eq!(size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(size(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn durations_are_minutes_and_seconds_with_hours_from_an_hour() {
        assert_eq!(duration_text(0), "0:00");
        assert_eq!(duration_text(65_999), "1:05");
        assert_eq!(duration_text(3_661_000), "1:01:01");
        assert_eq!(elapsed_text(3_062), "0:03.062");
        assert_eq!(elapsed_text(65_009), "1:05.009");
        assert_eq!(elapsed_text(3_661_500), "1:01:01.500");
        assert_eq!(
            track_list_total_time(180_000, 0, LeftOut::NotAnalyzed),
            "Total time: 3:00"
        );
        assert_eq!(
            track_list_total_time(180_000, 2, LeftOut::NoLength),
            "Total time: 3:00 (2 without length)"
        );
        assert_eq!(
            track_list_total_time(180_000, 2, LeftOut::NotAnalyzed),
            "Total time: 3:00 (2 not analyzed)"
        );
    }

    #[test]
    fn local_date_time_shows_minutes_and_keeps_text_it_cant_read() {
        let shown = local_date_time("2026-04-07T10:00:00Z");
        assert_eq!(shown.len(), "2026-04-07 10:00".len(), "{shown}");
        assert!(shown.starts_with("2026-04-0"), "{shown}");
        assert_eq!(local_date_time("yesterday"), "yesterday");
    }

    #[test]
    fn track_list_summary_leaves_out_an_unknown_size() {
        assert_eq!(track_list_summary(1, 0), "1 track");
        assert_eq!(track_list_summary(30, 0), "30 tracks");
        assert_eq!(
            track_list_summary(30, 412 * 1024 * 1024),
            "30 tracks · 412 MB"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_u8_in_bounds() {
        assert_eq!(read_u8_at(&[0xAB, 0xCD], 0), Some(0xAB));
        assert_eq!(read_u8_at(&[0xAB, 0xCD], 1), Some(0xCD));
    }

    #[test]
    fn read_u8_out_of_bounds() {
        assert_eq!(read_u8_at(&[0xAB], 1), None);
        assert_eq!(read_u8_at(&[], 0), None);
    }

    #[test]
    fn read_u16_le() {
        // 0x0201 little-endian
        assert_eq!(read_u16_le_at(&[0x01, 0x02], 0), Some(0x0201));
        assert_eq!(read_u16_le_at(&[0xFF, 0x01, 0x02], 1), Some(0x0201));
    }

    #[test]
    fn read_u16_le_out_of_bounds() {
        assert_eq!(read_u16_le_at(&[0x01], 0), None);
        assert_eq!(read_u16_le_at(&[0x01, 0x02], 2), None);
    }

    #[test]
    fn read_u32_le() {
        assert_eq!(
            read_u32_le_at(&[0x01, 0x02, 0x03, 0x04], 0),
            Some(0x04030201)
        );
    }

    #[test]
    fn read_u32_le_out_of_bounds() {
        assert_eq!(read_u32_le_at(&[0x01, 0x02, 0x03], 0), None);
    }

    #[test]
    fn write_u8_in_bounds() {
        let mut buf = [0u8; 2];
        assert!(write_u8_at(&mut buf, 1, 0xAB));
        assert_eq!(buf, [0x00, 0xAB]);
    }

    #[test]
    fn write_u8_out_of_bounds() {
        let mut buf = [0u8; 1];
        assert!(!write_u8_at(&mut buf, 1, 0xAB));
    }

    #[test]
    fn write_u16_le() {
        let mut buf = [0u8; 4];
        assert!(write_u16_le_at(&mut buf, 1, 0x0201));
        assert_eq!(buf, [0x00, 0x01, 0x02, 0x00]);
    }

    #[test]
    fn write_u16_le_out_of_bounds() {
        let mut buf = [0u8; 1];
        assert!(!write_u16_le_at(&mut buf, 0, 0x0201));
    }

    #[test]
    fn write_u32_le() {
        let mut buf = [0u8; 4];
        assert!(write_u32_le_at(&mut buf, 0, 0x04030201));
        assert_eq!(buf, [0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn write_u32_le_out_of_bounds() {
        let mut buf = [0u8; 3];
        assert!(!write_u32_le_at(&mut buf, 0, 1));
    }
}
