//! Audio file formats: what a file is, by its extension (spelling variants
//! of one format, `.wav`/`.wave`, `.aif`/`.aiff`, `.flac`/`.fla`, classify
//! the same) and, where the extension can't tell, by the codec inside.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Mp3,
    Flac,
    Wav,
    Aiff,
    Aac,
    M4a,
    Mp4,
    M4p,
    Ogg,
    Opus,
    /// Not a file extension, but a format name some sources store in place of
    /// one.
    Alac,
}

impl AudioFormat {
    /// Case-insensitive, surrounding whitespace ignored. `None` for anything
    /// that isn't a known audio format.
    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext.trim().to_ascii_lowercase().as_str() {
            "mp3" => Self::Mp3,
            "flac" | "fla" => Self::Flac,
            "wav" | "wave" => Self::Wav,
            "aif" | "aiff" => Self::Aiff,
            "aac" => Self::Aac,
            "m4a" => Self::M4a,
            "mp4" => Self::Mp4,
            "m4p" => Self::M4p,
            "ogg" => Self::Ogg,
            "opus" => Self::Opus,
            "alac" => Self::Alac,
            _ => return None,
        })
    }

    pub fn of_path(path: &Path) -> Option<Self> {
        Self::from_extension(path.extension()?.to_str()?)
    }

    /// [`Self::of_path`] for a stored path string (local or USB-relative).
    pub fn of_path_str(path: &str) -> Option<Self> {
        Self::of_path(Path::new(path.trim()))
    }

    /// One spelling per format, for comparing two files' formats.
    pub fn canonical_extension(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::Wav => "wav",
            Self::Aiff => "aif",
            Self::Aac => "aac",
            Self::M4a => "m4a",
            Self::Mp4 => "mp4",
            Self::M4p => "m4p",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
            Self::Alac => "alac",
        }
    }
}

/// Whether an MP4 container (`.m4a`) holds ALAC rather than AAC. Probes the
/// file's header; an unreadable file counts as AAC.
pub fn is_alac_file(path: &Path) -> bool {
    file_holds_codec(
        path,
        "m4a",
        symphonia::core::codecs::audio::well_known::CODEC_ID_ALAC,
    )
}

/// Whether an Ogg container (`.ogg`) holds Opus audio rather than Vorbis.
/// Probes the file's header; an unreadable file counts as not Opus.
pub fn is_opus_in_ogg(path: &Path) -> bool {
    file_holds_codec(
        path,
        "ogg",
        symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS,
    )
}

/// Whether the container at `path`, probed as an `extension` file, has a
/// track in `codec`. False when the file can't be read.
fn file_holds_codec(
    path: &Path,
    extension: &str,
    codec: symphonia::core::codecs::audio::AudioCodecId,
) -> bool {
    super::probe_format(path, Some(extension)).is_ok_and(|format| {
        format.tracks().iter().any(|track| {
            matches!(
                &track.codec_params,
                Some(symphonia::core::codecs::CodecParameters::Audio(params))
                    if params.codec == codec
            )
        })
    })
}

/// The format the scan records for a file: its extension, except an `.ogg`
/// holding Opus audio, which is recorded as `opus`, so the library shows
/// the codec the file really holds.
pub fn recorded_format_ext(path: &Path) -> Option<String> {
    let ext = format_ext_of(path)?;
    if AudioFormat::from_extension(&ext) == Some(AudioFormat::Ogg) && is_opus_in_ogg(path) {
        return Some(AudioFormat::Opus.canonical_extension().to_string());
    }
    Some(ext)
}

/// Whether a scanned `.m4a` holds ALAC rather than AAC: the scan records a
/// bit depth only for lossless audio.
pub fn m4a_is_alac_by_bit_depth(bit_depth: Option<u8>) -> bool {
    bit_depth.is_some_and(|bits| bits > 0)
}

/// Whether two paths are the same audio format, spelling variants included.
/// Two unknown extensions match when they are equal. This rules out an
/// MP3/FLAC match; it does not prove equal encoding or file identity.
pub fn same_format_extension(a: &str, b: &str) -> bool {
    fn format(path: &str) -> Option<String> {
        let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        Some(
            AudioFormat::from_extension(&extension)
                .map_or(extension, |format| format.canonical_extension().to_string()),
        )
    }
    matches!((format(a), format(b)), (Some(a), Some(b)) if a == b)
}

/// The lowercase file extension of `path`'s last segment, or `None` when it has
/// none. Shared by the scanner, `row_to_track`, and USB track building so a
/// track's format is always known on the wire even when the DB column or PDB
/// row omits it.
pub fn format_ext_from_path(path: &str) -> Option<String> {
    format_ext_of(Path::new(path.trim()))
}

/// [`format_ext_from_path`] for a path on this machine.
pub fn format_ext_of(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.trim().to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ogg_holding_opus_is_recorded_as_opus() {
        let fixture = |name: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/audio/formats")
                .join(name)
        };
        let vorbis = fixture("track_format_ogg.ogg");
        let opus = fixture("track_format_ogg_opus.ogg");
        assert!(!is_opus_in_ogg(&vorbis));
        assert!(is_opus_in_ogg(&opus));
        assert_eq!(recorded_format_ext(&vorbis).as_deref(), Some("ogg"));
        assert_eq!(recorded_format_ext(&opus).as_deref(), Some("opus"));
        // Not there to probe: by its extension.
        assert_eq!(
            recorded_format_ext(Path::new("/nowhere/a.OGG")).as_deref(),
            Some("ogg")
        );
    }

    #[test]
    fn format_ext_from_path_lowercases_and_handles_missing() {
        assert_eq!(
            format_ext_from_path("/Contents/Artist/Song.MP3").as_deref(),
            Some("mp3")
        );
        assert_eq!(
            format_ext_from_path("relative/Track.FlAc").as_deref(),
            Some("flac")
        );
        assert_eq!(format_ext_from_path("/no/extension/here"), None);
        assert_eq!(format_ext_from_path(""), None);
        assert_eq!(format_ext_from_path("  /x/y.wav  ").as_deref(), Some("wav"));
    }

    #[test]
    fn spelling_variants_classify_the_same() {
        assert_eq!(AudioFormat::of_path_str("a.WAVE"), Some(AudioFormat::Wav));
        assert_eq!(AudioFormat::of_path_str("a.aiff"), Some(AudioFormat::Aiff));
        assert_eq!(AudioFormat::of_path_str("a.aif"), Some(AudioFormat::Aiff));
        assert_eq!(AudioFormat::of_path_str("a.txt"), None);
        assert_eq!(AudioFormat::of_path_str("noext"), None);
    }

    #[test]
    fn same_format_extension_folds_spellings_but_not_formats() {
        assert!(same_format_extension("/a/x.WAV", "/b/y.wave"));
        assert!(same_format_extension("x.aiff", "y.aif"));
        assert!(same_format_extension("x.xyz", "y.XYZ"));
        assert!(!same_format_extension("x.mp3", "y.flac"));
        assert!(!same_format_extension("x.m4a", "y.aac"));
        assert!(!same_format_extension("x", "y"));
    }
}
