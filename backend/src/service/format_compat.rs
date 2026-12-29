//! CDJ (Pioneer / rekordbox) playback-compatibility judgement for a track's
//! audio format.
//!
//! This rule used to live in the frontend (`vanilla-ui/track_table.mjs`
//! `validateFormatCompatibility` / `describeTrackFormat`). It moved here so it
//! has one home and so the "will be auto-converted on export" claim can't
//! drift from what the export pipeline actually does -- the WAV autofix branch
//! and `copy_wav_normalized_if_needed` both go through
//! [`WavFormatIssue::is_export_autofixable`].
//!
//! Inputs are all fields already present on `Track` (`UsbTrack` only carries
//! `format_ext`, so its verdict is whether players read the extension and
//! whether the stick's USB audio formats allow it; see
//! [`compute_usb_format_compat`]). Missing
//! technical fields mean "can't judge" -> `Ok`, matching the old frontend
//! behaviour where a `null` sample rate / bitrate short-circuited the check.

use std::path::Path;

use crate::audio::WavFormatIssue;
use crate::audio::{AudioFormat, is_alac_file};
use crate::i18n::{Num, Text, tr};
use crate::models::{FormatCompat, FormatCompatSeverity};
use crate::service::track_columns::FormatColumnVisibility;
use crate::service::usb::identity::UsbAudioFormats;
use crate::track_formats::{
    UsbAudioFormat, UsbAudioFormatOfExtension, is_player_extension, never_goes_on_usb,
};

const RATES_WAV: [u32; 3] = [44_100, 48_000, 96_000];
const RATES_HIRES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
const RATES_AAC: [u32; 6] = [16_000, 22_050, 24_000, 32_000, 44_100, 48_000];
const BITS_LOSSLESS: [u8; 2] = [16, 24];

impl FormatCompat {
    fn ok() -> Self {
        Self::default()
    }

    fn warn(message: Text) -> Self {
        Self {
            severity: FormatCompatSeverity::Warn,
            warning: Some(message.render()),
            ..Self::default()
        }
    }

    /// A format that can never go on a USB (`never_goes_on_usb`): playlists
    /// don't take the track.
    fn never_on_usb() -> Self {
        Self {
            add_blocked: true,
            ..Self::warn(tr::format_compat_never_on_usb())
        }
    }

    fn autofix(message: Text) -> Self {
        Self {
            severity: FormatCompatSeverity::Autofix,
            warning: Some(message.render()),
            ..Self::default()
        }
    }

    /// Fills in the FMT badge and its tooltip: `details` (see
    /// [`format_details`]), then the warning.
    fn with_badge(mut self, format_ext: Option<&str>, details: &[String]) -> Self {
        self.badge = format_badge(format_ext);
        let details = (!details.is_empty()).then(|| details.join(" · "));
        self.tooltip = match (details, &self.warning) {
            (Some(details), Some(warning)) => Some(format!("{details} — {warning}")),
            (details, warning) => details.or_else(|| warning.clone()),
        };
        self
    }
}

/// The FMT badge's text for a file: its extension in capitals, or "Unknown".
pub(crate) fn format_badge(format_ext: Option<&str>) -> String {
    format_ext.and_then(crate::utils::non_blank).map_or_else(
        || tr::track_table_format_unknown().render(),
        str::to_ascii_uppercase,
    )
}

/// What the FMT column says about a file besides its format: `["44.1 kHz",
/// "16-bit"]`, or the bitrate when there's no bit depth (`["320 kbps"]`).
pub(crate) fn format_details(
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
) -> Vec<String> {
    let mut parts = Vec::new();
    parts.extend(sample_rate_detail(sample_rate_hz));
    if let Some(depth) = bit_depth_detail(bit_depth) {
        parts.push(depth);
    } else if let Some(bitrate) = bitrate_detail(bitrate_kbps) {
        parts.push(bitrate);
    }
    parts
}

fn sample_rate_detail(sample_rate_hz: Option<u32>) -> Option<String> {
    let rate = sample_rate_hz.filter(|&rate| rate > 0)?;
    let khz = f64::from(rate) / 1000.0;
    let khz = Num::fixed(khz, if khz.fract() == 0.0 { 0 } else { 1 });
    Some(tr::track_table_format_sample_rate(khz).render())
}

fn bit_depth_detail(bit_depth: Option<u8>) -> Option<String> {
    let depth = bit_depth.filter(|&depth| depth > 0)?;
    Some(tr::track_table_format_bit_depth(depth).render())
}

fn bitrate_detail(bitrate_kbps: Option<u32>) -> Option<String> {
    let bitrate = bitrate_kbps.filter(|&rate| rate > 0)?;
    Some(tr::track_table_format_bitrate(bitrate).render())
}

/// The Sample Rate cell: the kHz number alone ("44.1"), since the column
/// header is "kHz"; "-" without a rate.
pub(crate) fn sample_rate_text(sample_rate_hz: Option<u32>) -> String {
    let Some(rate) = sample_rate_hz.filter(|&rate| rate > 0) else {
        return "-".to_string();
    };
    let khz = f64::from(rate) / 1000.0;
    let khz = Num::fixed(khz, if khz.fract() == 0.0 { 0 } else { 1 });
    tr::track_table_format_sample_rate_value(khz).render()
}

/// The Bit Depth cell: "16-bit", the bitrate fallback ("320 kbps") for a
/// lossy file without a bit depth, or "-" without either.
pub(crate) fn bit_depth_text(bit_depth: Option<u8>, bitrate_kbps: Option<u32>) -> String {
    bit_depth_detail(bit_depth)
        .or_else(|| bitrate_detail(bitrate_kbps))
        .unwrap_or_else(|| "-".to_string())
}

/// Rebuilds a track's FMT badge and tooltip with the sample rate and/or bit
/// depth left out when the track table shows them as their own column.
#[allow(clippy::too_many_arguments)]
pub(crate) fn refine_track_format_compat(
    compat: &mut FormatCompat,
    format_ext: Option<&str>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    loudness_lufs: Option<f64>,
    peak_dbfs: Option<f64>,
    visibility: FormatColumnVisibility,
) {
    let mut details = Vec::new();
    if !visibility.sample_rate {
        details.extend(sample_rate_detail(sample_rate_hz));
    }
    let depth = bit_depth_detail(bit_depth);
    if !visibility.bit_depth
        && let Some(depth) = depth.clone()
    {
        details.push(depth);
    }
    if !visibility.bit_depth
        && depth.is_none()
        && let Some(bitrate) = bitrate_detail(bitrate_kbps)
    {
        details.push(bitrate);
    }
    details.extend(loudness_details(loudness_lufs, peak_dbfs));
    *compat = compat.clone().with_badge(format_ext, &details);
}

/// Verdict for a track's format. `wav_extensible_kind` is the stored
/// `WavFormatIssue::as_db_str` value (`Track.wav_extensible_kind`), or `None`
/// for non-WAV / clean WAV files.
pub(crate) fn compute_format_compat(
    format_ext: Option<&str>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    wav_extensible_kind: Option<&str>,
) -> FormatCompat {
    compute_track_format_compat(
        format_ext,
        sample_rate_hz,
        bit_depth,
        bitrate_kbps,
        wav_extensible_kind,
        None,
        None,
    )
}

/// `compute_format_compat` for a library track, whose tooltip also gives
/// the loudness and peak analysis measured, when it has them.
pub(crate) fn compute_track_format_compat(
    format_ext: Option<&str>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    wav_extensible_kind: Option<&str>,
    loudness_lufs: Option<f64>,
    peak_dbfs: Option<f64>,
) -> FormatCompat {
    let mut details = format_details(sample_rate_hz, bit_depth, bitrate_kbps);
    details.extend(loudness_details(loudness_lufs, peak_dbfs));
    format_compat_verdict(
        format_ext,
        sample_rate_hz,
        bit_depth,
        bitrate_kbps,
        wav_extensible_kind,
    )
    .with_badge(format_ext, &details)
}

/// The FMT tooltip's loudness parts: `["-8.4 LUFS", "peak -0.3 dBFS"]`.
fn loudness_details(loudness_lufs: Option<f64>, peak_dbfs: Option<f64>) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(lufs) = loudness_lufs.filter(|v| v.is_finite()) {
        parts.push(tr::track_table_format_loudness(Num::fixed(lufs, 1)).render());
    }
    if let Some(peak) = peak_dbfs.filter(|v| v.is_finite()) {
        parts.push(tr::track_table_format_peak(Num::fixed(peak, 1)).render());
    }
    parts
}

fn format_compat_verdict(
    format_ext: Option<&str>,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    wav_extensible_kind: Option<&str>,
) -> FormatCompat {
    let format = format_ext.and_then(AudioFormat::from_extension);

    if format == Some(AudioFormat::Wav)
        && let Some(issue) = wav_extensible_kind.and_then(WavFormatIssue::from_db_str)
    {
        return if issue.is_export_autofixable() {
            FormatCompat::autofix(tr::format_compat_wav_extensible_autofix())
        } else {
            FormatCompat::warn(tr::format_compat_wav_extensible_unsupported())
        };
    }

    let Some(format) = format else {
        return FormatCompat::warn(tr::format_compat_unlisted());
    };
    let verdict = format_verdict(format, sample_rate_hz, bit_depth, bitrate_kbps);
    let is_wave = format_ext.is_some_and(|ext| ext.trim().eq_ignore_ascii_case("wave"));
    if is_wave && verdict.severity == FormatCompatSeverity::Ok {
        return FormatCompat::autofix(tr::format_compat_wave_extension());
    }
    verdict
}

/// A file already on a USB stick: no export will rename or convert it, and
/// USB rows carry no sample rate / bit depth / bitrate, so the verdict is
/// whether players read its extension, and whether its format is ticked in
/// the stick's USB audio formats. `file_path` is the file on the stick; it is
/// only read for an `.m4a` when the stick allows one of ALAC and AAC but not
/// the other.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_usb_format_compat(
    format_ext: Option<&str>,
    file_path: &Path,
    formats: &UsbAudioFormats,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
    visibility: FormatColumnVisibility,
) -> FormatCompat {
    let mut compat =
        usb_format_compat_verdict(format_ext, file_path, formats).with_badge(format_ext, &[]);
    refine_track_format_compat(
        &mut compat,
        format_ext,
        sample_rate_hz,
        bit_depth,
        bitrate_kbps,
        None,
        None,
        visibility,
    );
    compat
}

fn usb_format_compat_verdict(
    format_ext: Option<&str>,
    file_path: &Path,
    formats: &UsbAudioFormats,
) -> FormatCompat {
    let Some(ext) = format_ext.filter(|ext| is_player_extension(ext)) else {
        return if format_ext.is_some_and(never_goes_on_usb) {
            FormatCompat::never_on_usb()
        } else {
            FormatCompat::warn(tr::format_compat_unlisted())
        };
    };
    let format = match UsbAudioFormat::of_extension(ext) {
        UsbAudioFormatOfExtension::Known(format) => format,
        UsbAudioFormatOfExtension::AlacOrAac => {
            if formats.allows(UsbAudioFormat::Alac) == formats.allows(UsbAudioFormat::Aac) {
                UsbAudioFormat::Aac
            } else if is_alac_file(file_path) {
                UsbAudioFormat::Alac
            } else {
                UsbAudioFormat::Aac
            }
        }
        UsbAudioFormatOfExtension::None => return FormatCompat::ok(),
    };
    if formats.allows(format) {
        FormatCompat::ok()
    } else {
        FormatCompat::warn(tr::format_compat_not_allowed_on_usb(format.label()))
    }
}

fn format_verdict(
    format: AudioFormat,
    sample_rate_hz: Option<u32>,
    bit_depth: Option<u8>,
    bitrate_kbps: Option<u32>,
) -> FormatCompat {
    match format {
        AudioFormat::Wav => match (sample_rate_hz, bit_depth) {
            (Some(sr), Some(bd)) if !RATES_WAV.contains(&sr) || !BITS_LOSSLESS.contains(&bd) => {
                FormatCompat::warn(tr::format_compat_outside_wav())
            }
            _ => FormatCompat::ok(),
        },
        AudioFormat::Mp3 => {
            let Some(sr) = sample_rate_hz else {
                return FormatCompat::ok();
            };
            if !RATES_AAC.contains(&sr) {
                return FormatCompat::warn(tr::format_compat_outside_mp3_sample_rate());
            }
            // A CBR MPEG-1/2 Layer III stream can't exceed its tier's ceiling
            // (320 kbps at 32/44.1/48 kHz, 160 at the lower rates), so a higher
            // *average* bitrate just means the file is VBR -- which CDJs play
            // fine. Only an implausibly low bitrate is worth flagging.
            match bitrate_kbps {
                Some(br) if br < mp3_bitrate_floor(sr) => {
                    FormatCompat::warn(tr::format_compat_outside_mp3_bitrate())
                }
                _ => FormatCompat::ok(),
            }
        }
        AudioFormat::Aac | AudioFormat::Mp4 => match (sample_rate_hz, bitrate_kbps) {
            (Some(sr), Some(br)) if !RATES_AAC.contains(&sr) || !(16..=320).contains(&br) => {
                FormatCompat::warn(tr::format_compat_outside_aac())
            }
            _ => FormatCompat::ok(),
        },
        AudioFormat::M4a => {
            let Some(sr) = sample_rate_hz else {
                return FormatCompat::ok();
            };
            if bitrate_kbps.is_none() && bit_depth.is_none() {
                return FormatCompat::ok();
            }
            // .m4a can be AAC or ALAC -- pass if either profile matches.
            let aac_ok =
                RATES_AAC.contains(&sr) && bitrate_kbps.is_some_and(|br| (16..=320).contains(&br));
            let alac_ok = RATES_HIRES.contains(&sr)
                && bit_depth.is_some_and(|bd| BITS_LOSSLESS.contains(&bd));
            if aac_ok || alac_ok {
                FormatCompat::ok()
            } else {
                FormatCompat::warn(tr::format_compat_outside_m4a())
            }
        }
        AudioFormat::Flac | AudioFormat::Aiff => match (sample_rate_hz, bit_depth) {
            (Some(sr), Some(bd)) if !RATES_HIRES.contains(&sr) || !BITS_LOSSLESS.contains(&bd) => {
                let name = if format == AudioFormat::Flac {
                    "FLAC"
                } else {
                    "AIFF"
                };
                FormatCompat::warn(tr::format_compat_outside_lossless(name))
            }
            _ => FormatCompat::ok(),
        },
        // Export leaves these off the USB (`split_off_unplayable_tracks`).
        AudioFormat::M4p => FormatCompat::never_on_usb(),
        AudioFormat::Ogg | AudioFormat::Opus => {
            FormatCompat::warn(tr::format_compat_converted_on_export())
        }
        AudioFormat::Alac => FormatCompat::warn(tr::format_compat_unlisted()),
    }
}

fn mp3_bitrate_floor(sample_rate_hz: u32) -> u32 {
    if [16_000, 22_050, 24_000].contains(&sample_rate_hz) {
        8
    } else {
        32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_in_spec_formats_are_ok() {
        assert_eq!(
            compute_format_compat(Some("wav"), Some(44_100), Some(16), None, None).severity,
            FormatCompatSeverity::Ok
        );
        assert_eq!(
            compute_format_compat(Some("flac"), Some(88_200), Some(24), None, None).severity,
            FormatCompatSeverity::Ok
        );
        assert_eq!(
            compute_format_compat(Some("mp3"), Some(44_100), Some(0), Some(320), None).severity,
            FormatCompatSeverity::Ok
        );
    }

    // The FMT cell shows these as they are: the badge, and a tooltip of the
    // technical details followed by the warning.
    #[test]
    fn a_measured_track_s_tooltip_gives_its_loudness_and_peak() {
        let measured = compute_track_format_compat(
            Some("flac"),
            Some(44_100),
            Some(16),
            None,
            None,
            Some(-8.43),
            Some(-0.27),
        );
        assert_eq!(
            measured.tooltip.as_deref(),
            Some("44.1 kHz · 16-bit · -8.4 LUFS · peak -0.3 dBFS")
        );
    }

    #[test]
    fn badge_and_tooltip_describe_the_file() {
        let plain = compute_format_compat(Some(" wav "), Some(44_100), Some(16), None, None);
        assert_eq!(plain.badge, "WAV");
        assert_eq!(plain.tooltip.as_deref(), Some("44.1 kHz · 16-bit"));

        let mp3 = compute_format_compat(Some("mp3"), Some(48_000), None, Some(320), None);
        assert_eq!(mp3.tooltip.as_deref(), Some("48 kHz · 320 kbps"));

        let warned = compute_format_compat(Some("flac"), Some(192_000), Some(24), None, None);
        assert_eq!(
            warned.tooltip.as_deref(),
            Some("192 kHz · 24-bit — Outside FLAC support (16/24-bit, 44.1/48/88.2/96 kHz)")
        );

        let bare = compute_format_compat(Some("wav"), None, None, None, None);
        assert_eq!(bare.tooltip, None);

        let unknown = compute_format_compat(None, None, None, None, None);
        assert_eq!(unknown.badge, "Unknown");
        assert_eq!(unknown.tooltip.as_deref(), Some("Unlisted format"));

        let usb = compute_usb_format_compat(
            Some("mp3"),
            Path::new("a.mp3"),
            &UsbAudioFormats::default(),
            None,
            None,
            None,
            Default::default(),
        );
        assert_eq!((usb.badge.as_str(), usb.tooltip), ("MP3", None));
    }

    #[test]
    fn a_shown_column_keeps_its_detail_out_of_the_tooltip() {
        let base = || {
            compute_track_format_compat(
                Some("flac"),
                Some(44_100),
                Some(16),
                None,
                None,
                Some(-8.4),
                Some(-0.3),
            )
        };
        let mut both = base();
        refine_track_format_compat(
            &mut both,
            Some("flac"),
            Some(44_100),
            Some(16),
            None,
            Some(-8.4),
            Some(-0.3),
            FormatColumnVisibility {
                sample_rate: true,
                bit_depth: true,
            },
        );
        assert_eq!(both.tooltip.as_deref(), Some("-8.4 LUFS · peak -0.3 dBFS"));

        let mut rate_only = base();
        refine_track_format_compat(
            &mut rate_only,
            Some("flac"),
            Some(44_100),
            Some(16),
            None,
            Some(-8.4),
            Some(-0.3),
            FormatColumnVisibility {
                sample_rate: true,
                bit_depth: false,
            },
        );
        assert_eq!(
            rate_only.tooltip.as_deref(),
            Some("16-bit · -8.4 LUFS · peak -0.3 dBFS")
        );

        let mut depth_only = base();
        refine_track_format_compat(
            &mut depth_only,
            Some("flac"),
            Some(44_100),
            Some(16),
            None,
            Some(-8.4),
            Some(-0.3),
            FormatColumnVisibility {
                sample_rate: false,
                bit_depth: true,
            },
        );
        assert_eq!(
            depth_only.tooltip.as_deref(),
            Some("44.1 kHz · -8.4 LUFS · peak -0.3 dBFS")
        );

        let mp3 = compute_format_compat(Some("mp3"), Some(48_000), None, Some(320), None);
        let mut mp3_hidden = mp3.clone();
        refine_track_format_compat(
            &mut mp3_hidden,
            Some("mp3"),
            Some(48_000),
            None,
            Some(320),
            None,
            None,
            FormatColumnVisibility {
                sample_rate: true,
                bit_depth: true,
            },
        );
        assert_eq!(mp3_hidden.tooltip, None);

        assert_eq!(sample_rate_text(Some(44_100)), "44.1");
        assert_eq!(sample_rate_text(Some(48_000)), "48");
        assert_eq!(sample_rate_text(None), "-");
        assert_eq!(bit_depth_text(Some(24), None), "24-bit");
        assert_eq!(bit_depth_text(None, Some(320)), "320 kbps");
        assert_eq!(bit_depth_text(None, None), "-");
    }

    #[test]
    fn missing_technical_fields_are_not_flagged() {
        assert_eq!(
            compute_format_compat(Some("wav"), None, None, None, None).severity,
            FormatCompatSeverity::Ok
        );
        assert_eq!(
            compute_format_compat(Some("mp3"), None, None, None, None).severity,
            FormatCompatSeverity::Ok
        );
    }

    #[test]
    fn out_of_spec_lossless_warns() {
        assert_eq!(
            compute_format_compat(Some("wav"), Some(192_000), Some(24), None, None).severity,
            FormatCompatSeverity::Warn
        );
        assert_eq!(
            compute_format_compat(Some("flac"), Some(44_100), Some(32), None, None).severity,
            FormatCompatSeverity::Warn
        );
    }

    #[test]
    fn vbr_mp3_above_320_is_allowed() {
        // A reported average bitrate over the CBR ceiling can only be VBR.
        assert_eq!(
            compute_format_compat(Some("mp3"), Some(44_100), None, Some(341), None).severity,
            FormatCompatSeverity::Ok
        );
        // ...but a nonsensically low bitrate still flags.
        assert_eq!(
            compute_format_compat(Some("mp3"), Some(44_100), None, Some(4), None).severity,
            FormatCompatSeverity::Warn
        );
    }

    #[test]
    fn wave_extension_is_autofix_unless_the_audio_itself_is_out_of_spec() {
        let wave = compute_format_compat(Some("WAVE"), Some(44_100), Some(16), None, None);
        assert_eq!(wave.severity, FormatCompatSeverity::Autofix);
        assert!(wave.warning.unwrap().contains("exported as .wav"));
        assert_eq!(
            compute_format_compat(Some("wave"), Some(192_000), Some(24), None, None).severity,
            FormatCompatSeverity::Warn
        );
    }

    #[test]
    fn usb_rows_warn_only_for_extensions_players_dont_read() {
        for ext in [
            "mp3", "M4A", "aac", "mp4", "wav", "aif", "aiff", "flac", "fla",
        ] {
            assert_eq!(
                compute_usb_format_compat(
                    Some(ext),
                    Path::new(""),
                    &UsbAudioFormats::default(),
                    None,
                    None,
                    None,
                    Default::default()
                )
                .severity,
                FormatCompatSeverity::Ok,
                "{ext}"
            );
        }
        for ext in [Some("wave"), Some("ogg"), Some("opus"), Some("m4p"), None] {
            assert_eq!(
                compute_usb_format_compat(
                    ext,
                    Path::new(""),
                    &UsbAudioFormats::default(),
                    None,
                    None,
                    None,
                    Default::default()
                )
                .severity,
                FormatCompatSeverity::Warn,
                "{ext:?}"
            );
        }
    }

    fn formats_without(unticked: &[&str]) -> UsbAudioFormats {
        let items: Vec<(String, bool)> = UsbAudioFormat::DEFAULT_ORDER
            .into_iter()
            .map(|format| (format.id().to_string(), !unticked.contains(&format.id())))
            .collect();
        UsbAudioFormats::from_request(&items).unwrap()
    }

    #[test]
    fn usb_rows_warn_for_formats_the_stick_does_not_allow() {
        let no_flac = formats_without(&["flac"]);
        let flac = compute_usb_format_compat(
            Some("fla"),
            Path::new("a.fla"),
            &no_flac,
            None,
            None,
            None,
            Default::default(),
        );
        assert_eq!(flac.severity, FormatCompatSeverity::Warn);
        assert_eq!(
            flac.warning.as_deref(),
            Some("FLAC is not allowed on this USB (USB audio formats)")
        );
        assert_eq!(
            compute_usb_format_compat(
                Some("mp3"),
                Path::new("a.mp3"),
                &no_flac,
                None,
                None,
                None,
                Default::default()
            )
            .severity,
            FormatCompatSeverity::Ok
        );
    }

    #[test]
    fn usb_m4a_is_judged_by_the_codec_inside() {
        let alac = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/formats/track_format_alac.m4a");
        let verdict = |path: &Path, unticked: &[&str]| {
            compute_usb_format_compat(
                Some("m4a"),
                path,
                &formats_without(unticked),
                None,
                None,
                None,
                Default::default(),
            )
            .severity
        };
        assert_eq!(verdict(&alac, &["alac"]), FormatCompatSeverity::Warn);
        assert_eq!(verdict(&alac, &["aac"]), FormatCompatSeverity::Ok);
        // Unreadable: counts as AAC.
        let missing = Path::new("missing.m4a");
        assert_eq!(verdict(missing, &["aac"]), FormatCompatSeverity::Warn);
        assert_eq!(verdict(missing, &["alac"]), FormatCompatSeverity::Ok);
        assert_eq!(
            verdict(missing, &["alac", "aac"]),
            FormatCompatSeverity::Warn
        );
    }

    #[test]
    fn wav_extensible_pcm_is_autofix_other_is_warn() {
        let pcm = compute_format_compat(
            Some("wav"),
            Some(44_100),
            Some(24),
            None,
            Some("extensible_pcm"),
        );
        assert_eq!(pcm.severity, FormatCompatSeverity::Autofix);
        assert!(pcm.warning.unwrap().contains("converted to standard PCM"));

        let other = compute_format_compat(
            Some("wav"),
            Some(44_100),
            Some(24),
            None,
            Some("extensible_other"),
        );
        assert_eq!(other.severity, FormatCompatSeverity::Warn);
    }

    #[test]
    fn unrecognised_extension_warns() {
        assert_eq!(
            compute_format_compat(Some("ogg"), None, None, None, None).severity,
            FormatCompatSeverity::Warn
        );
        assert_eq!(
            compute_format_compat(Some(""), None, None, None, None).severity,
            FormatCompatSeverity::Warn
        );
    }

    #[test]
    fn m4a_passes_on_either_aac_or_alac_profile() {
        // ALAC profile
        assert_eq!(
            compute_format_compat(Some("m4a"), Some(96_000), Some(24), None, None).severity,
            FormatCompatSeverity::Ok
        );
        // AAC profile
        assert_eq!(
            compute_format_compat(Some("m4a"), Some(44_100), None, Some(256), None).severity,
            FormatCompatSeverity::Ok
        );
        // neither
        assert_eq!(
            compute_format_compat(Some("m4a"), Some(192_000), Some(32), Some(700), None).severity,
            FormatCompatSeverity::Warn
        );
    }
}
