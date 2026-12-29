//! Frontend settings and the external tool checks.

use super::*;
use crate::i18n::tr;
use crate::models::{
    ReorderPlaylistTracksRequest, SetExportSyncModeData, SetExportSyncModeRequest, SetLanguageData,
    SetLanguageRequest, TrackEditMark,
};

impl BackendService {
    pub fn get_frontend_settings(&self) -> BackendResult<GetFrontendSettingsData> {
        let conn = self.db.connect()?;
        let mut values = std::collections::HashMap::<String, String>::new();
        let keys = frontend_ui_setting_keys();
        for key in keys {
            if let Some(value) = crate::service::app_setting(&conn, key)? {
                values.insert(key.to_string(), value);
            }
        }
        let node_available = check_node_available();
        let essentia_installed = check_essentia_installed(&self.db.data_dir());
        let track_columns = super::track_columns::track_columns_setting(&conn)?;
        let export_playlist_columns =
            super::export_playlist_columns::export_playlist_columns_setting(&conn)?;
        Ok(GetFrontendSettingsData {
            values,
            track_columns,
            export_playlist_columns,
            node_available,
            essentia_installed,
        })
    }

    pub fn remove_essentia(&self) -> BackendResult<()> {
        let essentia_dir = self.db.data_dir().join("essentia");
        if essentia_dir.exists() {
            std::fs::remove_dir_all(&essentia_dir).map_err(|e| {
                BackendError::Internal(format!("failed to remove essentia dir: {e}"))
            })?;
        }
        let conn = self.db.connect()?;
        for key in [SETTING_UI_BPM_ENGINE, SETTING_UI_KEY_ENGINE] {
            delete_app_setting(&conn, key)?;
        }
        Ok(())
    }

    pub fn set_frontend_setting(
        &self,
        req: SetFrontendSettingRequest,
    ) -> BackendResult<SetFrontendSettingData> {
        let key = req.key.trim();
        // The USB folder is saved by `select_usb`, the sync mode by `set_export_sync_mode`,
        // the track columns (`ui_track_columns_v1`, not a key here) by `set_track_columns`.
        if !frontend_ui_setting_keys().contains(&key)
            || key == SETTING_UI_USB_ROOT
            || key == SETTING_UI_EXPORT_PRUNE_STALE
        {
            return Err(BackendError::Internal(format!(
                "unsupported frontend setting key: {key}"
            )));
        }
        let conn = self.db.connect()?;
        if let Some(raw_value) = req.value {
            let value = raw_value.trim().to_string();
            if value.len() > 262_144 {
                return Err(BackendError::Internal(
                    "frontend setting value too large".to_string(),
                ));
            }
            crate::service::save_app_setting(&conn, key, value)?;
        } else {
            delete_app_setting(&conn, key)?;
        }
        Ok(SetFrontendSettingData { saved: true })
    }

    /// Saves the folder the app shows as the USB when it starts (`ui_usb_root_v1`, read back by
    /// `get_frontend_settings`). `None` saves it empty rather than removing it: the frontend
    /// copies the saved settings at startup, and a missing one would leave its old copy.
    pub(super) fn save_usb_root_setting(&self, root: Option<&str>) -> BackendResult<()> {
        let conn = self.db.connect()?;
        crate::service::save_app_setting(&conn, SETTING_UI_USB_ROOT, root.unwrap_or_default())?;
        Ok(())
    }

    /// Saves the export sync mode. In additive mode a playlist whose name the
    /// selected USB has keeps its order there, so its order is locked here
    /// (`playlist_sort_locked`): the open playlist's column sort is saved as
    /// its order first, while the old mode still allows it. The mode is saved
    /// even if that fails; the status line says so.
    pub fn set_export_sync_mode(
        &self,
        req: SetExportSyncModeRequest,
    ) -> BackendResult<SetExportSyncModeData> {
        let usb_root = self.selected_usb_root();
        let open = req.playlist_id.as_deref().filter(|id| !id.is_empty());
        let locked = match open {
            Some(id) => self.playlist_sort_locked(id, usb_root.as_deref(), req.prune_stale)?,
            None => false,
        };
        let mut sort_failed = false;
        if let (true, Some(id), Some(sort)) = (locked, open, req.sort) {
            let prune_stale_now = export_prune_stale_setting(&*self.db.connect()?)?;
            if !self.playlist_sort_locked(id, usb_root.as_deref(), prune_stale_now)? {
                let saved = self.save_playlist_track_order(ReorderPlaylistTracksRequest {
                    playlist_id: id.to_string(),
                    sort_by: Some(sort.sort_by),
                    sort_dir: sort.sort_dir,
                    move_entry_id: None,
                    before_entry_id: None,
                    move_track_id: None,
                    before_track_id: None,
                });
                if let Err(err) = saved {
                    crate::logging::debug(
                        "settings",
                        format!(
                            "Saving the sort before the sync mode failed: {}",
                            err.english()
                        ),
                    );
                    sort_failed = true;
                }
            }
        }

        let conn = self.db.connect()?;
        crate::service::save_app_setting(
            &conn,
            SETTING_UI_EXPORT_PRUNE_STALE,
            if req.prune_stale { "1" } else { "0" },
        )?;

        let status_text = match open.filter(|_| locked) {
            Some(id) => {
                let name = super::playlists::playlist_name(&conn, id)?;
                if sort_failed {
                    tr::settings_sync_mode_additive_locked_sort_failed(name)
                } else {
                    tr::settings_sync_mode_additive_locked(name)
                }
            }
            None if req.prune_stale => tr::settings_sync_mode_mirror_saved(),
            None => tr::settings_sync_mode_additive_saved(),
        }
        .render();
        Ok(SetExportSyncModeData {
            prune_stale: req.prune_stale,
            locked,
            status_text,
        })
    }

    /// Saves the language and makes it the process's language. Not a frontend setting: it
    /// changes every text the backend renders, so the caches holding rendered text go too.
    pub fn set_language(&self, req: SetLanguageRequest) -> BackendResult<SetLanguageData> {
        let language = req.language.trim();
        if !crate::i18n::languages().contains(&language) {
            return Err(BackendError::Validation(
                crate::i18n::tr::settings_language_unknown(language),
            ));
        }
        let conn = self.db.connect()?;
        crate::service::save_app_setting(&conn, SETTING_UI_LANGUAGE, language)?;
        crate::i18n::set_language(language).map_err(BackendError::Internal)?;
        // The USB caches hold warnings rendered in the old language.
        self.invalidate_usb_parse_cache();
        Ok(SetLanguageData {
            language: language.to_string(),
        })
    }

    /// Makes the saved language (`SETTING_UI_LANGUAGE`) the process's language, or with none
    /// saved, the computer's when the app has it (`i18n::system_language`); that one isn't
    /// saved, so it follows the computer until a language is chosen. Called once by the
    /// desktop app at startup, not from `new`: the language is process-wide, and tests
    /// construct many services side by side. A saved language the app no longer has stays
    /// English, with a warning.
    pub fn apply_saved_language(&self) -> BackendResult<()> {
        let conn = self.db.connect()?;
        let saved: Option<String> = crate::service::app_setting(&conn, SETTING_UI_LANGUAGE)?;
        let Some(language) = saved.filter(|value| !value.trim().is_empty()) else {
            if let Some(language) = crate::i18n::system_language() {
                crate::i18n::set_language(language).map_err(BackendError::Internal)?;
            }
            return Ok(());
        };
        if crate::i18n::set_language(language.trim()).is_err() {
            crate::logging::emit_text(
                crate::logging::Level::Warn,
                "settings",
                &crate::i18n::tr::settings_warning_language_unavailable(language.trim()),
            );
        }
        Ok(())
    }
}

pub(super) fn frontend_ui_setting_keys() -> &'static [&'static str] {
    &[
        SETTING_UI_THEME,
        SETTING_UI_ACCENT_HUE,
        SETTING_UI_ACCENT_MONO,
        SETTING_UI_BACKGROUND_TINT,
        SETTING_UI_CORNERS,
        SETTING_UI_USB_ROOT,
        SETTING_UI_EXPORT_PRUNE_STALE,
        SETTING_UI_EXPORT_BACKUP,
        SETTING_UI_BACKUP_RETENTION_COUNT,
        SETTING_UI_ANALYSIS_BPM_RANGE,
        SETTING_UI_BPM_ENGINE,
        SETTING_UI_KEY_ENGINE,
        SETTING_UI_SIDEBAR_COLLAPSED,
        SETTING_UI_SIDEBAR_WIDTH,
        SETTING_UI_HELP_SEEN,
        SETTING_UI_KEY_NOTATION,
        SETTING_UI_CUE_START_ON_FIRST_BEAT,
        SETTING_UI_CUE_BEATGRID_LEVEL,
        SETTING_UI_CUE_QUANTIZE,
        SETTING_UI_CUE_METRONOME_MIX,
        SETTING_UI_CUE_FOLLOW_GRID,
    ]
}

/// The user's configured local library folders (`LibrarySources`). An
/// explicit "this is my library folder" assertion from the user outranks
/// stale USB-device history for that same path (see
/// `crate::service::usb::identity::all_usb_device_root_paths`).
/// The value saved under `key` in `app_settings`, if any.
pub(crate) fn app_setting(conn: &rusqlite::Connection, key: &str) -> BackendResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?)
}

/// Saves `value` under `key` in `app_settings`.
pub(crate) fn save_app_setting(
    conn: &rusqlite::Connection,
    key: &str,
    value: impl rusqlite::ToSql,
) -> BackendResult<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now()],
    )?;
    Ok(())
}

pub(crate) fn delete_app_setting(conn: &rusqlite::Connection, key: &str) -> BackendResult<()> {
    conn.execute("DELETE FROM app_settings WHERE key = ?1", params![key])?;
    Ok(())
}

pub(crate) fn configured_source_roots(conn: &rusqlite::Connection) -> BackendResult<Vec<String>> {
    Ok(LibrarySources::load(conn)?.roots)
}

/// The user's currently-configured export sync mode, read directly from
/// `app_settings` (the same `"1"`/`"0"` string the frontend mirrors into
/// `localStorage` under `SETTING_UI_EXPORT_PRUNE_STALE`). Defaults to `true`
/// (mirror/prune-stale) when unset, matching the frontend's own default.
pub(crate) fn export_prune_stale_setting(conn: &rusqlite::Connection) -> BackendResult<bool> {
    let raw: Option<String> = crate::service::app_setting(conn, SETTING_UI_EXPORT_PRUNE_STALE)?;
    Ok(raw.map(|value| value == "1").unwrap_or(true))
}

/// All known USB device root paths, minus any that are also currently
/// configured as a local `sourceRoots` folder. `all_usb_device_root_paths`
/// intentionally never forgets a path once it's been seen as a USB root
/// (see its doc comment) -- an explicit "this is my library folder"
/// assertion from the user is what overrides that stale taint for reused
/// mount paths (e.g. `/mnt/data` remounted as a permanent local folder),
/// not the passage of time or a prune action.
pub(crate) fn untainted_usb_root_paths(conn: &rusqlite::Connection) -> BackendResult<Vec<String>> {
    let source_roots = configured_source_roots(conn)?;
    let all_roots = crate::service::usb::identity::all_usb_device_root_paths(conn)?;
    Ok(all_roots
        .into_iter()
        .filter(|root| {
            !source_roots.iter().any(|sr| {
                normalize_source_root_for_matching(sr) == normalize_source_root_for_matching(root)
            })
        })
        .collect())
}

/// Whether a path is on an exported USB stick: under a known device root
/// (`untainted_usb_root_paths`), or in a `Contents` folder next to the
/// vendor folder -- a stick the app never registered, or a copy of one.
/// Paths under a configured source root only take the known-root check:
/// the user said that folder is their library.
pub(crate) struct UsbPathCheck {
    device_roots: Vec<String>,
    source_roots: Vec<String>,
    /// Per `Contents` parent: whether it holds the vendor folder.
    export_roots: std::cell::RefCell<std::collections::HashMap<PathBuf, bool>>,
}

impl UsbPathCheck {
    pub(crate) fn load(conn: &rusqlite::Connection) -> BackendResult<Self> {
        Ok(Self {
            device_roots: untainted_usb_root_paths(conn)?,
            source_roots: configured_source_roots(conn)?,
            export_roots: Default::default(),
        })
    }

    pub(crate) fn is_usb_path(&self, path: &str) -> bool {
        if self
            .device_roots
            .iter()
            .any(|root| browse_path_matches_root(path, root))
        {
            return true;
        }
        if self
            .source_roots
            .iter()
            .any(|root| browse_path_matches_root(path, root))
        {
            return false;
        }
        let mut export_roots = self.export_roots.borrow_mut();
        stored_file_path(path)
            .ancestors()
            .filter(|dir| dir.file_name().is_some_and(|name| name == "Contents"))
            .filter_map(Path::parent)
            .any(|root| {
                *export_roots.entry(root.to_path_buf()).or_insert_with(|| {
                    usb::vendor_compat::VendorDir::ALL
                        .iter()
                        .any(|dir| root.join(dir.name()).is_dir())
                })
            })
    }
}

/// Fills the derived fields every frontend-bound `Track` carries, one query
/// each for the whole batch (not per-row). Call this from any method that
/// returns `Track` rows to the frontend.
///
/// - `is_usb_path` mirrors `resolve_playback_source`'s `is_usb_rooted` check
///   exactly: [`UsbPathCheck`] on `file_path` only.
/// - `key_display` / `key_color` follow the user's key notation setting
///   (display only; `key` itself is what gets edited and exported).
/// - `bpm_source_text` / `key_source_text`: the BPM and key pills' tooltips,
///   from `bpm_analyzer` / `key_source`.
/// - `duration_text`: the Length cell.
/// - `edit_mark`: the lit cue button, from `cue_count` / `grid_edited`.
/// - An empty title or artist reads "Unknown Title" / "Unknown Artist".
pub(crate) fn apply_frontend_track_fields(
    conn: &rusqlite::Connection,
    tracks: &mut [Track],
) -> BackendResult<()> {
    let usb_paths = UsbPathCheck::load(conn)?;
    let notation = key_notation::key_notation_setting(conn)?;
    let layout = super::track_columns::track_columns_setting(conn)?;
    let visibility = super::track_columns::format_column_visibility(&layout);
    for track in tracks.iter_mut() {
        track.is_usb_path = usb_paths.is_usb_path(&track.file_path);
        track.sample_rate_text = Some(crate::service::format_compat::sample_rate_text(
            track.sample_rate_hz,
        ));
        track.bit_depth_text = Some(crate::service::format_compat::bit_depth_text(
            track.bit_depth,
            track.bitrate_kbps,
        ));
        crate::service::format_compat::refine_track_format_compat(
            &mut track.format_compat,
            track.format_ext.as_deref(),
            track.sample_rate_hz,
            track.bit_depth,
            track.bitrate_kbps,
            track.loudness_lufs,
            track.peak_dbfs,
            visibility,
        );
        track.bpm_source_text = value_source_text(track.bpm_analyzer.as_deref());
        track.key_source_text = value_source_text(track.key_source.as_deref());
        track.duration_text = Some(crate::utils::track_length_text(track.duration_ms));
        track.edit_mark = edit_mark(track.cue_count, track.grid_edited);
        if track.title.trim().is_empty() {
            track.title = tr::track_row_unknown_title().render();
        }
        if track.artist.trim().is_empty() {
            track.artist = tr::track_row_unknown_artist().render();
        }
        (track.key_display, track.key_color) =
            key_notation::key_display_fields(track.key.as_deref(), notation);
    }
    super::transcode::fill_track_transcodes(conn, tracks)?;
    Ok(())
}

/// A row's lit cue button for a track with `cues` cues; `None` when it has
/// none and its beat grid wasn't set by hand.
pub(crate) fn edit_mark(cues: u32, grid_edited: bool) -> Option<TrackEditMark> {
    let tooltip = match (cues, grid_edited) {
        (0, false) => return None,
        (0, true) => tr::track_row_edit_mark_grid(),
        (_, false) => tr::track_row_edit_mark_cues(cues),
        (_, true) => tr::track_row_edit_mark_cues_grid(cues),
    };
    Some(TrackEditMark {
        // One character: the button has room for no more.
        count_text: match cues {
            0 => String::new(),
            1..=9 => cues.to_string(),
            _ => "∞".to_string(),
        },
        tooltip: tooltip.render(),
    })
}

/// The BPM or key pill's tooltip for a value from `source`
/// (`Track::bpm_analyzer`, `Track::key_source`): "Manually set", "From
/// Mixxx", "From rekordbox", or which of this app's analyzers found it.
/// `None` without one.
pub(crate) fn value_source_text(source: Option<&str>) -> Option<String> {
    let source = source.and_then(crate::utils::non_blank)?;
    Some(
        match source {
            "user" => tr::track_table_source_user(),
            "mixxx" => tr::track_table_source_mixxx(),
            "rekordbox" => tr::track_table_source_rekordbox(),
            other => tr::track_table_source_analyzer(other),
        }
        .render(),
    )
}

pub fn check_essentia_installed(data_dir: &std::path::Path) -> bool {
    let node_modules = data_dir.join("essentia/node_modules");
    node_modules.join("essentia.js/package.json").is_file()
        && node_modules
            .join("essentia.js/dist/essentia-wasm.umd.js")
            .is_file()
        && node_modules.join("node-wav/package.json").is_file()
}

pub(super) fn check_node_available() -> bool {
    let node_bin = crate::essentia_runtime::node_bin();
    let mut cmd = std::process::Command::new(&node_bin);
    cmd.arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::utils::suppress_console_window(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}
