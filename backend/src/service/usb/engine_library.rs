//! The Engine DJ library setting: per USB stick, whether this app writes the
//! library Denon Prime and Numark Mixstream players read. Stored in the
//! stick's `drive.json` (see `usb::identity::read_usb_engine_library`), like
//! the USB audio formats, so it travels with the stick. Export and every other
//! change this app makes to the stick rewrite the library while it's on
//! (`refresh_engine_library`); "Write Engine DJ Library Now" writes it at once.

use super::identity::{
    read_usb_engine_firmware, read_usb_engine_library, write_usb_engine_library,
};
use super::root::{can_write_file_at, has_write_access, resolve_usb_root};
use crate::error::{BackendError, BackendResult};
use crate::i18n::tr;
use crate::logging::{self, Level};
use crate::models::{
    SetUsbEngineLibraryRequest, UsbEngineLibraryData, WriteUsbEngineLibraryData,
    WriteUsbEngineLibraryRequest,
};
use crate::service::BackendService;
use std::path::Path;

pub(crate) fn engine_library_data(usb_root: &Path) -> UsbEngineLibraryData {
    let writable = has_write_access(usb_root);
    UsbEngineLibraryData {
        enabled: read_usb_engine_library(usb_root),
        firmware: read_usb_engine_firmware(usb_root),
        firmware_hint: crate::service::engine_firmware_hint(usb_root).render(),
        writable,
        hint: if writable {
            tr::usb_engine_library_hint()
        } else {
            tr::usb_settings_read_only()
        }
        .render(),
    }
}

impl BackendService {
    /// Saves the setting on the stick. Turning it on writes nothing yet: the
    /// next export does, or "Write Engine DJ Library Now".
    pub fn set_usb_engine_library(
        &self,
        req: SetUsbEngineLibraryRequest,
    ) -> BackendResult<UsbEngineLibraryData> {
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        if !can_write_file_at(&usb_root) {
            return Err(BackendError::Validation(
                tr::usb_engine_library_error_read_only(),
            ));
        }
        write_usb_engine_library(&usb_root, req.enabled, req.firmware).map_err(|err| {
            BackendError::Internal(format!(
                "failed to write the USB's Engine DJ library setting: {err}"
            ))
        })?;
        Ok(engine_library_data(&usb_root))
    }

    /// Writes the stick's Engine DJ library now, from what is on it (the
    /// diagnostics button when it's out of date or not written yet).
    pub fn write_usb_engine_library(
        &self,
        req: WriteUsbEngineLibraryRequest,
    ) -> BackendResult<WriteUsbEngineLibraryData> {
        let usb_root = resolve_usb_root(Some(&req.usb_root))?;
        let summary = self.rebuild_engine_library_with_local_sources(&usb_root)?;
        let text =
            tr::export_engine_written(summary.tracks, summary.analyzed_tracks, summary.playlists);
        let mut warnings = summary.warnings;
        if let Err(err) = super::app_version::record_app_write(&usb_root) {
            warnings.push(logging::log_text(
                Level::Warn,
                "engine-export",
                "engine.app-version-stamp-failed",
                &tr::usb_app_version_stamp_failed(err.to_string()),
            ));
        }
        warnings.push(logging::log_text(
            Level::Info,
            "engine-export",
            "engine.library-written",
            &text,
        ));
        Ok(WriteUsbEngineLibraryData {
            warnings,
            status_text: text.render(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::EngineFirmware;

    #[test]
    fn the_setting_defaults_to_whether_the_stick_has_an_engine_folder_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let service = BackendService::new(dir.path()).unwrap();
        let usb = tempfile::tempdir().unwrap();
        let root = usb.path().to_string_lossy().to_string();
        assert!(
            !engine_library_data(usb.path()).enabled,
            "no Engine folder: off"
        );

        std::fs::create_dir_all(usb.path().join(enginedb::ENGINE_LIBRARY_DIR)).unwrap();
        assert!(
            engine_library_data(usb.path()).enabled,
            "an Engine folder: on"
        );

        let saved = service
            .set_usb_engine_library(SetUsbEngineLibraryRequest {
                usb_root: root.clone(),
                enabled: false,
                firmware: EngineFirmware::Auto,
            })
            .unwrap();
        assert!(!saved.enabled, "the user's choice wins over the folder");
        assert!(saved.writable);
        assert!(!engine_library_data(usb.path()).enabled);

        let saved = service
            .set_usb_engine_library(SetUsbEngineLibraryRequest {
                usb_root: root,
                enabled: true,
                firmware: EngineFirmware::Engine3,
            })
            .unwrap();
        assert_eq!(saved.firmware, EngineFirmware::Engine3);
        let data = engine_library_data(usb.path());
        assert!(data.enabled);
        assert_eq!(data.firmware, EngineFirmware::Engine3);
        assert_eq!(
            crate::service::engine_export::engine_schema(usb.path()),
            enginedb::SchemaVersion::V2_21_0
        );
    }
}
