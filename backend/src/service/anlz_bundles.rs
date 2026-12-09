//! Where analysis bundles go on a stick and which track owns one, and the
//! seek index as the app fills it: the app's side of the `anlz` module.

use crate::anlz::{
    AnlzBundlePaths, SeekAudio, SeekFill, SeekIndex, SeekIndexSkip, bundle_folder, bundle_ppth,
};
use crate::audio_format::AudioFormat;
use crate::error::BackendResult;
use crate::service::diagnostics::usb_path_key;
use crate::service::usb::vendor_compat::{USB_ANALYSIS_DIR, vendor_root_dir};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// `track_path`'s first bundle on the stick at `usb_root`: `ANLZ0000` in
/// the folder rekordbox names for the path ([`bundle_folder`]).
pub fn canonical_analysis_bundle_paths(usb_root: &Path, track_path: &str) -> AnlzBundlePaths {
    let folder = vendor_root_dir(usb_root)
        .join(USB_ANALYSIS_DIR)
        .join(bundle_folder(track_path));
    AnlzBundlePaths::from_dat(folder.join("ANLZ0000.DAT"))
}

/// The bundle `track_path` gets: the first `ANLZnnnn` in its hash folder
/// (`canonical_analysis_bundle_paths`) that is free or already this track's.
/// Two paths can hash to the same folder; rekordbox then numbers the second
/// track's bundle `ANLZ0001`, and players tell them apart by `PPTH`. A file
/// is this track's when its `PPTH` names the track; one without `PPTH` may be
/// another track's, so it is never taken over.
pub fn analysis_bundle_paths_for_track(usb_root: &Path, track_path: &str) -> AnlzBundlePaths {
    planned_analysis_bundle_paths_for_track(usb_root, track_path, &mut HashMap::new())
}

/// [`analysis_bundle_paths_for_track`] for an export that writes its bundles
/// later: `planned` holds the `.DAT`s already picked (keyed to their
/// track's `usb_path_key`), which count as taken though not written yet.
/// The pick joins them.
pub fn planned_analysis_bundle_paths_for_track(
    usb_root: &Path,
    track_path: &str,
    planned: &mut HashMap<PathBuf, String>,
) -> AnlzBundlePaths {
    let canonical = canonical_analysis_bundle_paths(usb_root, track_path);
    let Some(dir) = canonical.dat_path.parent() else {
        return canonical;
    };
    let key = usb_path_key(track_path);
    let paths = (0..10_000u32)
        .map(|n| dir.join(format!("ANLZ{n:04}.DAT")))
        .find(|dat| match planned.get(dat) {
            Some(owner) => *owner == key,
            None => {
                !dat.is_file() || bundle_ppth(dat).is_some_and(|ppth| usb_path_key(&ppth) == key)
            }
        })
        .map_or(canonical, AnlzBundlePaths::from_dat);
    planned.insert(paths.dat_path.clone(), key);
    paths
}

/// Whether the bundle at `dat` may be used for `track_path`: its `PPTH`
/// names the track, or it has none. A bundle naming another track is that
/// track's.
pub fn analysis_bundle_claimable(dat: &Path, track_path: &str) -> bool {
    bundle_ppth(dat).is_none_or(|ppth| usb_path_key(&ppth) == usb_path_key(track_path))
}

/// The seek index `audio_path` gets, by its format; none for a format
/// without one.
pub fn seek_audio(audio_path: &Path) -> Option<SeekAudio> {
    match AudioFormat::of_path(audio_path)? {
        AudioFormat::Mp3 => Some(SeekAudio::Mp3),
        AudioFormat::Flac => Some(SeekAudio::Flac),
        _ => None,
    }
}

/// [`crate::anlz::seek_index_for_audio_reporting`] for the format of the
/// file at `path` ([`seek_audio`]); `Ok(None)` for a format without a
/// seek index, which keeps the empty `PVBR` and gets no `PVB2`.
pub fn seek_index_for_audio_reporting(
    path: &Path,
    on_read: &mut dyn FnMut(usize),
) -> Result<Option<SeekIndex>, SeekIndexSkip> {
    match seek_audio(path) {
        Some(audio) => crate::anlz::seek_index_for_audio_reporting(path, audio, on_read).map(Some),
        None => Ok(None),
    }
}

/// Fills a bundle's seek index from its source audio
/// ([`crate::anlz::fill_seek_index`]); the USB repair writes the same. A
/// file it can't be built for is named in the Event Log.
pub fn fill_seek_index(dat_path: &Path, audio_path: &Path) -> BackendResult<SeekFill> {
    let Some(audio) = seek_audio(audio_path) else {
        return Ok(SeekFill::NoSeekIndex);
    };
    let fill = crate::anlz::fill_seek_index(dat_path, audio_path, audio);
    match &fill {
        Ok(SeekFill::Skipped(skip)) => {
            let path = audio_path.display();
            let format = match audio {
                SeekAudio::Flac => "FLAC",
                SeekAudio::Mp3 => "MP3",
            };
            crate::logging::emit_text(
                crate::logging::Level::Warn,
                "anlz",
                &if skip.asks_for_report() {
                    crate::i18n::tr::repair_warning_seek_data_skipped_report(
                        format,
                        skip.describe(),
                        path,
                    )
                } else {
                    crate::i18n::tr::repair_warning_seek_data_skipped_replace(
                        format,
                        skip.describe(),
                        path,
                    )
                },
            );
        }
        Err(err) => crate::logging::debug(
            "anlz",
            format!("seek index not written ({err}): {}", audio_path.display()),
        ),
        _ => {}
    }
    Ok(fill?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal `.DAT` whose `PPTH` names `track_path` (none when empty).
    fn dat_naming(track_path: &str) -> Vec<u8> {
        crate::anlz::ensure_ppth_chunk(&crate::anlz::build_anlz_file_header(), track_path)
    }

    #[test]
    fn analysis_bundle_paths_for_track_never_takes_another_tracks_file() {
        let usb = tempfile::tempdir().expect("tempdir");
        let track = "/Contents/Some Artist/Some Album/Track.mp3";
        let AnlzBundlePaths { dat_path: dat0, .. } =
            canonical_analysis_bundle_paths(usb.path(), track);
        let slot = |n: &str| dat0.with_file_name(format!("ANLZ{n}.DAT"));
        let pick = || analysis_bundle_paths_for_track(usb.path(), track).dat_path;
        // Free folder: ANLZ0000, as before.
        assert_eq!(pick(), slot("0000"));

        std::fs::create_dir_all(dat0.parent().unwrap()).unwrap();
        // ANLZ0000 already this track's: reused.
        std::fs::write(&dat0, dat_naming(track)).unwrap();
        assert_eq!(pick(), slot("0000"));
        // Another track's, or nobody's (no PPTH): the next free slot.
        std::fs::write(&dat0, dat_naming("/Contents/Other/Other.mp3")).unwrap();
        assert_eq!(pick(), slot("0001"));
        std::fs::write(&dat0, dat_naming("")).unwrap();
        assert_eq!(pick(), slot("0001"));
        // ANLZ0001 this track's: found again on the next export.
        std::fs::write(slot("0001"), dat_naming(track)).unwrap();
        assert_eq!(pick(), slot("0001"));
    }

    /// A purge export picks every bundle before it writes any: one picked
    /// for another track is taken though its folder is still empty.
    #[test]
    fn planned_analysis_bundle_paths_skip_another_tracks_planned_bundle() {
        let usb = tempfile::tempdir().expect("tempdir");
        let track = "/Contents/Some Artist/Some Album/Track.mp3";
        let AnlzBundlePaths { dat_path: dat0, .. } =
            canonical_analysis_bundle_paths(usb.path(), track);
        let slot = |n: &str| dat0.with_file_name(format!("ANLZ{n}.DAT"));
        let other = usb_path_key("/Contents/Other/Other.mp3");

        let mut planned = HashMap::from([(slot("0000"), other)]);
        let pick =
            planned_analysis_bundle_paths_for_track(usb.path(), track, &mut planned).dat_path;
        assert_eq!(pick, slot("0001"));
        assert_eq!(
            planned.get(&slot("0001")),
            Some(&usb_path_key(track)),
            "the pick is planned too"
        );
        // The same track again (in a second playlist): its own planned bundle.
        let again =
            planned_analysis_bundle_paths_for_track(usb.path(), track, &mut planned).dat_path;
        assert_eq!(again, slot("0001"));
    }

    #[test]
    fn canonical_analysis_bundle_paths_match_known_usb_sample() {
        let usb = Path::new("/mnt/usb");
        let track_path = "/Contents/Artist/Album/track-001.mp3";
        let AnlzBundlePaths {
            dat_path: dat,
            ext_path: ext,
            twoex_path: twoex,
        } = canonical_analysis_bundle_paths(usb, track_path);
        assert_eq!(
            dat,
            Path::new("/mnt/usb/PIONEER/USBANLZ/P02E/0002F0E4/ANLZ0000.DAT")
        );
        assert_eq!(
            ext,
            Path::new("/mnt/usb/PIONEER/USBANLZ/P02E/0002F0E4/ANLZ0000.EXT")
        );
        assert_eq!(
            twoex,
            Path::new("/mnt/usb/PIONEER/USBANLZ/P02E/0002F0E4/ANLZ0000.2EX")
        );
    }

    #[test]
    fn fill_seek_index_leaves_formats_without_one_alone() {
        let dir = tempfile::tempdir().unwrap();
        let dat_path = dir.path().join("A.DAT");
        let wav = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio/formats/track_format_wav.wav");
        assert_eq!(
            fill_seek_index(&dat_path, &wav).unwrap(),
            SeekFill::NoSeekIndex
        );
        assert!(!dat_path.exists());
    }
}
