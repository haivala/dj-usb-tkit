//! Importing tracks and playlists from another DJ library on this computer
//! (Mixxx, rekordbox). Both libraries import the same way: each track is
//! upserted into the local `tracks` table, flagged as the library's, with its
//! cover and cues; values that differ from the track's own become conflicts
//! the user decides on. What differs per library (reading its database,
//! finding its covers and analysis files, its wording) is an
//! [`ExternalSource`].

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use uuid::Uuid;

use super::cues::replace_track_cues;
use super::import_conflicts::{
    ConflictedTrack, CueAction, DifferingFields, ExternalTrackData, LocalTrackData, cue_action,
    differing_fields, import_conflicts, load_local_track_data, track_file_paths,
};
use super::library::{ImportedFileCopies, file_size, import_status_with_copies};
use super::{
    BackendService, build_track_match_fingerprint, external_playlist_key, has_tracks_flagged,
    no_importable_tracks_error, now, save_imported_playlist, without_tracks_never_on_usb,
};
use crate::error::BackendResult;
use crate::i18n::{Text, tr};
use crate::logging::{self, Level};
use crate::models::{
    ApplyExternalTrackDataData, ApplyExternalTrackDataRequest, DetectExternalDbData,
    ExternalLibrary, ExternalPlaylistKind, ExternalPlaylistSummary, ImportExternalPlaylistData,
    ImportExternalPlaylistRequest, PlaylistListRow, PlaylistTreeKind, ScanLibraryData, TrackCue,
    WarningEntry,
};
use crate::scanner::is_library_audio_file;
use crate::utils::non_blank;

/// A library track's fields every source has.
pub(super) struct SourceTrack<'a> {
    pub file_path: &'a Path,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub genre: Option<&'a str>,
    pub bpm: Option<f64>,
    pub key: Option<&'a str>,
    pub duration_ms: Option<i64>,
}

/// Where a track's cover comes from.
pub(super) enum SourceArtwork {
    /// The library has none for it.
    None,
    /// The library names one that can't be found (the source logged it).
    Missing,
    /// This file, copied into the app's artwork folder.
    File(PathBuf),
}

/// What a source adds for a track that is being imported (not a copy of a
/// library track's file).
pub(super) struct SourceExtras {
    pub first_beat_ms: Option<i64>,
    /// The grid's lowest and highest tempo, for a grid that changes tempo
    /// within the track (rekordbox's dynamic grids); `None` for a constant
    /// one, and from a library without a grid.
    pub bpm_min: Option<f64>,
    pub bpm_max: Option<f64>,
    pub waveform_path: Option<String>,
    pub sample_rate: Option<u32>,
    pub artwork: SourceArtwork,
    pub cues: Vec<TrackCue>,
}

/// One external library: what [`TrackImporter`] needs from it.
/// An external library's database file: the one the user picked, else the
/// first of `candidates` (the library's usual places) that is a file. The
/// detect command, the imports and the library chips' "still there" check all
/// find it here. `Err(Some(path))`: the picked path is no file; `Err(None)`:
/// none of the candidates is.
pub(crate) fn external_db_path(
    picked: Option<&str>,
    candidates: fn() -> Vec<PathBuf>,
) -> Result<PathBuf, Option<PathBuf>> {
    match picked.and_then(crate::utils::non_blank) {
        Some(picked) => {
            let path = PathBuf::from(picked);
            if path.is_file() {
                Ok(path)
            } else {
                Err(Some(path))
            }
        }
        None => candidates().into_iter().find(|c| c.is_file()).ok_or(None),
    }
}

impl BackendService {
    /// The detect command of an external library: its database file
    /// ([`external_db_path`]), and whether its tracks (`source_flag`) are in
    /// the local library.
    pub(super) fn detect_external_db(
        &self,
        candidates: fn() -> Vec<PathBuf>,
        source_flag: &str,
    ) -> BackendResult<DetectExternalDbData> {
        let conn = self.db.connect()?;
        let path = external_db_path(None, candidates).ok();
        Ok(DetectExternalDbData {
            found: path.is_some(),
            path: path.map(|p| p.to_string_lossy().to_string()),
            imported: has_tracks_flagged(&conn, source_flag)?,
        })
    }
}

pub(super) trait ExternalSource {
    type Track;
    /// A track's id in the library, as its playlists list it.
    type Id: Hash + Eq;
    /// The `bpm_analyzer` / `tonality_source` / `cue_source` value of what
    /// this library gave, and its playlists' `import_source` prefix.
    const LIBRARY: &'static str;
    /// The library's name as the user reads it.
    const NAME: &'static str;
    const KIND: ExternalLibrary;
    /// The `tracks` column flagging this library's tracks.
    const SOURCE_FLAG: &'static str;
    /// Event Log source of the import's entries.
    const LOG_SOURCE: &'static str;
    /// Event Log code prefix of the import's entries.
    const CODE_PREFIX: &'static str;

    fn id(t: &Self::Track) -> Self::Id;

    fn track(t: &Self::Track) -> SourceTrack<'_>;
    /// Per-track warnings go to `warnings`.
    fn extras(
        &mut self,
        t: &Self::Track,
        warnings: &mut Vec<WarningEntry>,
    ) -> BackendResult<SourceExtras>;
    fn cues_imported_note(count: usize) -> Text;
    fn artwork_missing_note(count: usize) -> Text;
    fn done_status(indexed: usize, updated: usize, not_found: usize) -> Text;
    /// The source's own summary entries, after the shared ones.
    fn summary(&self, artwork_ok: usize, warnings: &mut Vec<WarningEntry>);

    /// An Event Log entry of this import: `code` under [`Self::CODE_PREFIX`].
    fn log(level: Level, code: &str, text: &Text) -> WarningEntry {
        logging::log_text(
            level,
            Self::LOG_SOURCE,
            &format!("{}.{code}", Self::CODE_PREFIX),
            text,
        )
    }
}

/// Upserts a library's tracks into the local `tracks` table (plus their
/// cover and cues) and tallies what happened. Every import of the library
/// (whole library, one playlist, the conflict dialog's re-import) goes
/// through it, so all treat a track identically.
pub(super) struct TrackImporter<S: ExternalSource> {
    pub source: S,
    /// Take cues, BPM, key and grid from the library even over the track's
    /// own values (the user chose the library's in the conflict dialog).
    pub force: bool,
    existing: HashMap<PathBuf, String>,
    artwork_dir: PathBuf,
    now: String,
    pub indexed: usize,
    pub updated: usize,
    pub not_found: Vec<String>,
    unsupported: usize,
    artwork_ok: usize,
    artwork_miss: usize,
    cue_tracks: usize,
    /// Tracks whose own values differ from the library's and were kept.
    pub conflicts: Vec<ConflictedTrack>,
    warnings: Vec<WarningEntry>,
    /// Byte-identical copies of a file, handled like the folder scan does.
    pub copies: ImportedFileCopies,
}

impl<S: ExternalSource> TrackImporter<S> {
    pub(super) fn new(source: S, tx: &Connection, data_dir: &Path) -> BackendResult<Self> {
        let existing = {
            let mut stmt = tx.prepare("SELECT file_path, id FROM tracks")?;
            stmt.query_map([], |row| {
                Ok((
                    PathBuf::from(row.get::<_, String>(0)?),
                    row.get::<_, String>(1)?,
                ))
            })?
            .filter_map(|r| r.ok())
            .collect()
        };
        let artwork_dir = crate::db::artwork_cache_dir(data_dir);
        let _ = std::fs::create_dir_all(&artwork_dir);
        Ok(Self {
            source,
            force: false,
            existing,
            artwork_dir,
            now: now(),
            indexed: 0,
            updated: 0,
            not_found: Vec::new(),
            unsupported: 0,
            artwork_ok: 0,
            artwork_miss: 0,
            cue_tracks: 0,
            conflicts: Vec::new(),
            warnings: Vec::new(),
            copies: ImportedFileCopies::new(S::LOG_SOURCE, S::SOURCE_FLAG),
        })
    }

    /// Insert or update one track; `None` when it was skipped (file missing
    /// or not a supported audio file).
    pub(super) fn upsert(
        &mut self,
        tx: &Connection,
        track: &S::Track,
    ) -> BackendResult<Option<String>> {
        let t = S::track(track);
        let file_path = t.file_path.to_string_lossy();
        // A missing file is skipped and reported, never deleted: the drive it's
        // on may just be unplugged, and deleting the track would take its
        // cues, edits and places in every playlist with it.
        if !t.file_path.exists() {
            self.not_found.push(file_path.into_owned());
            return Ok(None);
        }

        // Same rule as the folder scan: the libraries also take videos (and
        // Mixxx tracker modules), which the library leaves out.
        if !is_library_audio_file(t.file_path) {
            self.unsupported += 1;
            return Ok(None);
        }

        let fingerprint = build_track_match_fingerprint(
            t.title,
            t.artist,
            Some(t.album).filter(|s| !s.is_empty()),
        );
        let own = self.existing.get(t.file_path).cloned();
        if own.is_some() {
            self.copies.met(&file_path);
        }
        // A copy of a library track's file: that track stands in for it. The
        // entry is just another place the track is found: it renames
        // nothing, and its BPM, key, grid, cues, cover and analysis only fill
        // what the track lacks, a differing value going to the user as for
        // the track's own file.
        let (existing_id, via_copy) = match own {
            Some(id) => (Some(id), false),
            None => {
                let kept = self.copies.kept_track_for(tx, &file_path)?;
                let via_copy = kept.is_some();
                (kept, via_copy)
            }
        };
        let track_id = existing_id
            .clone()
            .unwrap_or_else(|| Uuid::now_v7().to_string());

        let mut extras = self.source.extras(track, &mut self.warnings)?;
        // Through a copy, a cover only goes to a track without one (copying
        // it would replace the track's cover file).
        if via_copy {
            let has_cover: bool = tx.query_row(
                "SELECT artwork_path IS NOT NULL FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get(0),
            )?;
            if has_cover {
                extras.artwork = SourceArtwork::None;
            }
        }
        let artwork_path = self.copy_artwork(extras.artwork, &track_id);
        let album = Some(t.album).filter(|a| !a.is_empty());
        let format_ext = crate::audio::format_ext_of(t.file_path);
        let external = ExternalTrackData {
            bpm: t.bpm,
            key: t.key,
            first_beat_ms: extras.first_beat_ms,
            cues: &extras.cues,
        };

        let local = match existing_id {
            Some(_) => load_local_track_data(tx, &track_id)?,
            None => LocalTrackData::default(),
        };
        let differing = if self.force {
            DifferingFields::default()
        } else {
            differing_fields(&local, &external, S::LIBRARY)
        };
        if differing.any() {
            // Named as the track is: a copy's entry renames nothing.
            let (title, artist) = if via_copy {
                tx.query_row(
                    "SELECT title, artist FROM tracks WHERE id = ?1",
                    params![track_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )?
            } else {
                (t.title.to_string(), t.artist.to_string())
            };
            self.conflicts.push(ConflictedTrack {
                track_id: track_id.clone(),
                title,
                artist,
                fields: differing,
            });
        }
        // A value that conflicts is left out, so the track keeps its own.
        let bpm = t.bpm.filter(|_| !differing.bpm);
        // The range belongs to that BPM: it comes and goes with it.
        let bpm_min = extras.bpm_min.filter(|_| bpm.is_some());
        let bpm_max = extras.bpm_max.filter(|_| bpm.is_some());
        let key = t.key.filter(|_| !differing.key);
        let first_beat_ms = extras.first_beat_ms.filter(|_| !differing.grid);

        if existing_id.is_some() {
            tx.execute(
                // The library's BPM / key / first beat replace the track's when
                // it has none, when they still came from the library (so a
                // tempo corrected there comes across), or when forced. A value
                // that differs from the track's own is left out above (the
                // user is asked). A value taken is marked as the library's
                // (?17), so the first analysis keeps it (see
                // `kept_analysis_values`). Reached through a copy (?19), the
                // track keeps its names, cover and analysis file.
                // SET expressions see the row's old values.
                &format!(
                    r#"UPDATE tracks SET
                    title = CASE WHEN ?19 THEN title ELSE ?1 END,
                    artist = CASE WHEN ?19 THEN artist ELSE ?2 END,
                    album = CASE WHEN ?19 THEN album ELSE ?3 END,
                    genre = CASE WHEN genre_source = 'user' OR ?19 THEN genre ELSE COALESCE(?14, genre) END,
                    bpm_analyzer = CASE WHEN ?4 IS NOT NULL
                                         AND (?13 OR bpm IS NULL OR bpm_analyzer = ?17)
                                        THEN ?17 ELSE bpm_analyzer END,
                    bpm = CASE WHEN ?4 IS NOT NULL
                                AND (?13 OR bpm IS NULL OR bpm_analyzer = ?17)
                               THEN ?4 ELSE bpm END,
                    bpm_min = CASE WHEN ?4 IS NOT NULL
                                    AND (?13 OR bpm IS NULL OR bpm_analyzer = ?17)
                                   THEN ?20 ELSE bpm_min END,
                    bpm_max = CASE WHEN ?4 IS NOT NULL
                                    AND (?13 OR bpm IS NULL OR bpm_analyzer = ?17)
                                   THEN ?21 ELSE bpm_max END,
                    tonality_source = CASE WHEN ?5 IS NOT NULL
                                            AND (?13 OR tonality IS NULL OR tonality_source = ?17)
                                           THEN ?17 ELSE tonality_source END,
                    tonality = CASE WHEN ?5 IS NOT NULL
                                     AND (?13 OR tonality IS NULL OR tonality_source = ?17)
                                    THEN ?5 ELSE tonality END,
                    first_beat_ms_source = CASE WHEN ?15 IS NOT NULL
                                                 AND (?13 OR first_beat_ms IS NULL OR first_beat_ms_source = ?17)
                                                THEN ?17 ELSE first_beat_ms_source END,
                    first_beat_ms = CASE WHEN ?15 IS NOT NULL
                                          AND (?13 OR first_beat_ms IS NULL OR first_beat_ms_source = ?17)
                                         THEN ?15 ELSE first_beat_ms END,
                    duration_ms = COALESCE(duration_ms, ?6),
                    sample_rate_hz = COALESCE(sample_rate_hz, ?7),
                    waveform_peaks_path = CASE WHEN ?19 THEN COALESCE(waveform_peaks_path, ?18)
                                               ELSE COALESCE(?18, waveform_peaks_path) END,
                    -- The app didn't draw an imported bundle.
                    waveform_generation = CASE
                        WHEN (CASE WHEN ?19 THEN COALESCE(waveform_peaks_path, ?18)
                                   ELSE COALESCE(?18, waveform_peaks_path) END)
                             IS waveform_peaks_path
                        THEN waveform_generation END,
                    artwork_path = CASE WHEN ?19 THEN COALESCE(artwork_path, ?8)
                                        ELSE COALESCE(?8, artwork_path) END,
                    format_ext = COALESCE(format_ext, ?9),
                    match_fingerprint = CASE WHEN ?19 THEN match_fingerprint ELSE ?10 END,
                    file_size_bytes = COALESCE(file_size_bytes, ?16),
                    {flag} = 1,
                    updated_at = ?11
                   WHERE id = ?12"#,
                    flag = S::SOURCE_FLAG
                ),
                params![
                    t.title,
                    t.artist,
                    album,
                    bpm,
                    key,
                    t.duration_ms,
                    extras.sample_rate,
                    artwork_path,
                    format_ext,
                    fingerprint,
                    self.now,
                    track_id,
                    self.force,
                    t.genre,
                    first_beat_ms,
                    file_size(&file_path),
                    S::LIBRARY,
                    extras.waveform_path,
                    via_copy,
                    bpm_min,
                    bpm_max,
                ],
            )?;
            self.updated += 1;
        } else {
            tx.execute(
                &format!(
                    r#"INSERT INTO tracks (
                    id, title, artist, album, bpm, tonality, file_path, format_ext,
                    duration_ms, sample_rate_hz, artwork_path, match_fingerprint,
                    {flag}, created_at, updated_at,
                    bpm_analyzer, tonality_source, genre,
                    first_beat_ms, first_beat_ms_source, file_size_bytes,
                    waveform_peaks_path, bpm_min, bpm_max
                   ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,?13,?13,
                     CASE WHEN ?5 IS NOT NULL THEN ?17 END,
                     CASE WHEN ?6 IS NOT NULL THEN ?17 END, ?14,
                     ?15, CASE WHEN ?15 IS NOT NULL THEN ?17 END, ?16, ?18,
                     ?19, ?20)"#,
                    flag = S::SOURCE_FLAG
                ),
                params![
                    track_id,
                    t.title,
                    t.artist,
                    album,
                    t.bpm,
                    t.key,
                    file_path,
                    format_ext,
                    t.duration_ms,
                    extras.sample_rate,
                    artwork_path,
                    fingerprint,
                    self.now,
                    t.genre,
                    extras.first_beat_ms,
                    file_size(&file_path),
                    S::LIBRARY,
                    extras.waveform_path,
                    extras.bpm_min,
                    extras.bpm_max,
                ],
            )?;
            self.existing
                .insert(t.file_path.to_path_buf(), track_id.clone());
            self.copies.added(&file_path);
            self.indexed += 1;
        }

        match cue_action(&local, &external, self.force, differing) {
            CueAction::Keep => {}
            CueAction::AdoptSource => {
                tx.execute(
                    "UPDATE tracks SET cue_source = ?1 WHERE id = ?2",
                    params![S::LIBRARY, track_id],
                )?;
            }
            CueAction::Write => {
                replace_track_cues(tx, &track_id, &extras.cues, S::LIBRARY)?;
                self.cue_tracks += 1;
            }
        }
        Ok(Some(track_id))
    }

    /// The track's cover, copied into the app's artwork folder.
    fn copy_artwork(&mut self, artwork: SourceArtwork, track_id: &str) -> Option<String> {
        let src = match artwork {
            SourceArtwork::None => return None,
            SourceArtwork::Missing => {
                self.artwork_miss += 1;
                return None;
            }
            SourceArtwork::File(src) => src,
        };
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
        let dest = self.artwork_dir.join(format!("{track_id}.{ext}"));
        match std::fs::copy(&src, &dest) {
            Ok(_) => {
                self.artwork_ok += 1;
                Some(dest.to_string_lossy().to_string())
            }
            Err(e) => {
                self.artwork_miss += 1;
                self.warnings.push(S::log(
                    Level::Error,
                    "artwork-copy-failed",
                    &tr::scan_warning_artwork_copy_failed(src.display(), e),
                ));
                None
            }
        }
    }

    /// The summary log entries, appended after the per-track warnings.
    pub(super) fn finish_warnings(&mut self) -> Vec<WarningEntry> {
        let mut notes = Vec::new();
        // Each skipped track's file, so the status line's "(see event log)" finds them.
        for path in &self.not_found {
            notes.push(S::log(
                Level::Warn,
                "file-not-found",
                &tr::scan_warning_track_file_not_found(path),
            ));
        }
        if self.unsupported > 0 {
            notes.push(S::log(
                Level::Info,
                "unsupported-skipped",
                &tr::scan_note_unsupported_skipped(self.unsupported),
            ));
        }
        if self.cue_tracks > 0 {
            notes.push(S::log(
                Level::Info,
                "cues-imported",
                &S::cues_imported_note(self.cue_tracks),
            ));
        }
        if !self.conflicts.is_empty() {
            notes.push(S::log(
                Level::Info,
                "cues-kept-local",
                &tr::scan_note_cues_kept_local(self.conflicts.len(), S::NAME),
            ));
        }
        if self.artwork_miss > 0 {
            notes.push(S::log(
                Level::Warn,
                "artwork-miss-summary",
                &S::artwork_missing_note(self.artwork_miss),
            ));
        }
        self.warnings.append(&mut notes);
        self.source.summary(self.artwork_ok, &mut self.warnings);
        self.warnings.append(&mut self.copies.warnings);
        std::mem::take(&mut self.warnings)
    }
}

impl BackendService {
    /// Imports every track of a library.
    pub(super) fn import_external_library<S: ExternalSource>(
        &self,
        source: S,
        tracks: &[S::Track],
        library_path: Option<&str>,
    ) -> BackendResult<ScanLibraryData> {
        let mut db_conn = self.db.connect()?;
        let tx = db_conn.transaction()?;
        let mut importer = TrackImporter::new(source, &tx, &self.db.data_dir())?;
        for t in tracks {
            importer.upsert(&tx, t)?;
        }
        let merged = importer.copies.merge(&tx, &self.db.data_dir())?;
        tx.commit()?;

        let warnings = importer.finish_warnings();
        let status_text = import_status_with_copies(
            S::done_status(importer.indexed, importer.updated, importer.not_found.len()),
            importer.copies.found,
        );
        Ok(ScanLibraryData {
            job_id: Uuid::now_v7().to_string(),
            indexed: importer.indexed,
            updated: importer.updated,
            // A missing file's track is never removed (see `TrackImporter::upsert`);
            // only tracks merged into an identical copy's track are.
            removed: merged.len(),
            conflicts: import_conflicts(S::KIND, library_path, &importer.conflicts),
            warnings,
            status_text,
        })
    }

    /// Imports one of a library's playlists as a local playlist, importing
    /// its tracks like the whole-library import does. `entry_ids`: the
    /// playlist's entries in order, as the library's track ids; `tracks`:
    /// the library's tracks, each with its [`ExternalSource::id`] (one the library
    /// deleted is missing). `name`: the playlist's name in the library.
    /// Tracks the library leaves out (missing or unsupported files) are
    /// skipped. A track the playlist lists twice is added twice: a playlist
    /// holds entries, not a set of tracks.
    pub(super) fn import_external_playlist<S: ExternalSource>(
        &self,
        source: S,
        req: &ImportExternalPlaylistRequest,
        name: &str,
        folders: &[String],
        entry_ids: &[S::Id],
        tracks: Vec<S::Track>,
    ) -> BackendResult<ImportExternalPlaylistData> {
        // A playlist with no name is called "<library> playlist".
        let name = non_blank(name)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} playlist", S::NAME));
        let name = name.as_str();
        let wanted: HashSet<&S::Id> = entry_ids.iter().collect();
        let tracks_by_id: HashMap<S::Id, S::Track> = tracks
            .into_iter()
            .map(|t| (S::id(&t), t))
            .filter(|(id, _)| wanted.contains(id))
            .collect();
        let mut db_conn = self.db.connect()?;
        let tx = db_conn.transaction()?;
        let mut importer = TrackImporter::new(source, &tx, &self.db.data_dir())?;

        let mut local_ids: Vec<String> = Vec::new();
        let mut deleted_in_library = 0usize;
        for entry_id in entry_ids {
            let Some(t) = tracks_by_id.get(entry_id) else {
                // Removed from the library (or its file flagged deleted).
                deleted_in_library += 1;
                continue;
            };
            if let Some(track_id) = importer.upsert(&tx, t)? {
                local_ids.push(track_id);
            }
        }

        // A track merged into an identical copy's is placed as that track. A
        // track the playlist names twice that way stays placed twice: the
        // merge maps both copies to one local id and the playlist holds that
        // id twice.
        let merged = importer.copies.merge(&tx, &self.db.data_dir())?;
        let local_ids: Vec<String> = local_ids
            .into_iter()
            .map(|id| merged.get(&id).cloned().unwrap_or(id))
            .collect();

        // The tracks stay in the library; the playlist doesn't take them.
        let (local_ids, never_on_usb) = without_tracks_never_on_usb(&tx, local_ids)?;
        if local_ids.is_empty() {
            // Dropping `tx` rolls back the (partial) track upserts too.
            return Err(no_importable_tracks_error(name, entry_ids.len()));
        }
        let key = external_playlist_key(S::LIBRARY, req.kind, &req.id);
        let (playlist, updated_existing) =
            save_imported_playlist(&tx, &key, name, folders, &local_ids)?;
        tx.commit()?;

        let mut warnings = importer.finish_warnings();
        let log = S::log;
        if never_on_usb > 0 {
            warnings.push(log(
                Level::Warn,
                "playlist-tracks-unplayable",
                &tr::scan_warning_playlist_tracks_unplayable(never_on_usb, name),
            ));
        }
        if deleted_in_library > 0 {
            warnings.push(log(
                Level::Warn,
                "playlist-tracks-deleted",
                &tr::scan_warning_playlist_tracks_deleted(deleted_in_library, name, S::NAME),
            ));
        }
        Ok(ImportExternalPlaylistData {
            playlist_id: playlist.id,
            name: playlist.name,
            updated_existing,
            added: local_ids.len(),
            skipped: entry_ids.len() - local_ids.len(),
            indexed: importer.indexed,
            conflicts: import_conflicts(S::KIND, req.path.as_deref(), &importer.conflicts),
            warnings,
        })
    }

    /// The conflict dialog's "Use <library>'s": imports these library tracks
    /// again from `tracks`, taking the library's cues, BPM, key and grid over
    /// their own.
    pub(super) fn reimport_external_tracks<S: ExternalSource>(
        &self,
        source: S,
        tracks: &[S::Track],
        req: &ApplyExternalTrackDataRequest,
    ) -> BackendResult<ApplyExternalTrackDataData> {
        let mut db_conn = self.db.connect()?;
        let tx = db_conn.transaction()?;
        let wanted = track_file_paths(&tx, &req.track_ids)?;
        let mut importer = TrackImporter::new(source, &tx, &self.db.data_dir())?;
        importer.force = true;
        let mut updated = 0;
        for t in tracks {
            if wanted.contains(S::track(t).file_path) && importer.upsert(&tx, t)?.is_some() {
                updated += 1;
            }
        }
        importer.copies.merge(&tx, &self.db.data_dir())?;
        tx.commit()?;
        Ok(ApplyExternalTrackDataData {
            updated,
            status_text: tr::import_conflicts_applied(updated, S::NAME).render(),
        })
    }
}

/// The import dialog's tree for a library without playlist folders: each
/// `Playlist`-kind item at the top level.
pub(crate) fn flat_playlist_tree(items: &[ExternalPlaylistSummary]) -> Vec<PlaylistListRow> {
    items
        .iter()
        .filter(|item| item.kind == ExternalPlaylistKind::Playlist)
        .map(|item| PlaylistListRow {
            kind: PlaylistTreeKind::Playlist,
            id: item.id.clone(),
            depth: 0,
            name: String::new(),
            playlist_ids: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::BackendService;

    /// One track's worth of library data, with the grid's tempo range.
    struct FakeTrack {
        file_path: PathBuf,
        bpm: Option<f64>,
        bpm_range: Option<(f64, f64)>,
    }

    struct FakeSource;

    impl ExternalSource for FakeSource {
        type Track = FakeTrack;
        type Id = PathBuf;
        const LIBRARY: &'static str = "rekordbox";
        const NAME: &'static str = "rekordbox";
        const KIND: ExternalLibrary = ExternalLibrary::Rekordbox;
        const SOURCE_FLAG: &'static str = "rekordbox_db_source";
        const LOG_SOURCE: &'static str = "scan-rekordbox-db";
        const CODE_PREFIX: &'static str = "scan.rekordbox-db";

        fn id(t: &FakeTrack) -> PathBuf {
            t.file_path.clone()
        }

        fn track(t: &FakeTrack) -> SourceTrack<'_> {
            SourceTrack {
                file_path: &t.file_path,
                title: "Title",
                artist: "Artist",
                album: "",
                genre: None,
                bpm: t.bpm,
                key: None,
                duration_ms: Some(200_000),
            }
        }

        fn extras(
            &mut self,
            t: &FakeTrack,
            _warnings: &mut Vec<WarningEntry>,
        ) -> BackendResult<SourceExtras> {
            Ok(SourceExtras {
                first_beat_ms: t.bpm_range.map(|_| 125),
                bpm_min: t.bpm_range.map(|(min, _)| min),
                bpm_max: t.bpm_range.map(|(_, max)| max),
                waveform_path: None,
                sample_rate: None,
                artwork: SourceArtwork::None,
                cues: Vec::new(),
            })
        }

        fn cues_imported_note(count: usize) -> Text {
            tr::scan_note_hot_cues_imported(count)
        }

        fn artwork_missing_note(count: usize) -> Text {
            tr::scan_warning_cover_missing(count)
        }

        fn done_status(indexed: usize, updated: usize, not_found: usize) -> Text {
            match not_found {
                0 => tr::library_import_done_mixxx(indexed, updated),
                count => tr::library_import_done_mixxx_not_found(indexed, updated, count),
            }
        }

        fn summary(&self, _artwork_ok: usize, _warnings: &mut Vec<WarningEntry>) {}
    }

    /// Import `tracks` into `service`'s library, as an external library would.
    fn import(service: &BackendService, tracks: &[FakeTrack]) {
        let conn = service.db.connect().unwrap();
        let mut importer = TrackImporter::new(FakeSource, &conn, &service.db.data_dir()).unwrap();
        for track in tracks {
            importer.upsert(&conn, track).unwrap();
        }
    }

    fn range(service: &BackendService, id: &str) -> (Option<f64>, Option<f64>) {
        let conn = service.db.connect().unwrap();
        conn.query_row(
            "SELECT bpm_min, bpm_max FROM tracks WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn an_imported_grid_range_is_stored_and_a_constant_grid_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let service = BackendService::new(dir.path()).unwrap();
        let file = dir.path().join("track.mp3");
        std::fs::write(&file, b"audio").unwrap();
        let track = |bpm, bpm_range| FakeTrack {
            file_path: file.clone(),
            bpm: Some(bpm),
            bpm_range,
        };

        import(&service, &[track(129.5, Some((128.0, 131.0)))]);
        let conn = service.db.connect().unwrap();
        let id: String = conn
            .query_row(
                "SELECT id FROM tracks WHERE file_path = ?1",
                [file.to_string_lossy()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(range(&service, &id), (Some(128.0), Some(131.0)));

        // The library's grid is now constant: the range goes with the BPM it
        // belonged to.
        import(&service, &[track(128.0, None)]);
        assert_eq!(range(&service, &id), (None, None));
    }
}
