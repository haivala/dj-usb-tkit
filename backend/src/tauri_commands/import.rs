//! Importing from rekordbox and Mixxx: finding their libraries, scanning
//! them, and importing their playlists and track data.

use super::jobs::{LibraryScanJob, run_blocking_command, run_library_scan_job};
use crate::commands::BackendCommands;
use crate::i18n::tr;
use crate::models::{
    ApiResponse, ApplyExternalTrackDataData, ApplyExternalTrackDataRequest, DetectExternalDbData,
    ImportExternalPlaylistsData, ImportExternalPlaylistsRequest, ImportM3uPlaylistsData,
    ImportM3uPlaylistsRequest, ListExternalPlaylistsData, ListExternalPlaylistsRequest,
    ReloadPlaylistFromFileRequest, ScanLibraryData, ScanMixxxDbRequest, ScanRekordboxDbRequest,
};
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn scan_rekordbox_db(
    app: AppHandle,
    state: State<'_, BackendCommands>,
    request: ScanRekordboxDbRequest,
) -> Result<ApiResponse<ScanLibraryData>, String> {
    run_library_scan_job(
        &app,
        state.inner().clone(),
        LibraryScanJob {
            stage: "scan_rekordbox_db",
            starting: tr::ui_library_import_rekordbox_starting().render(),
            progress: tr::job_scan_rekordbox_db_progress().render(),
            completed: tr::job_scan_rekordbox_db_completed().render(),
            completed_counts: |d| {
                tr::job_scan_rekordbox_db_completed_counts(d.indexed, d.updated).render()
            },
        },
        move |commands| commands.scan_rekordbox_db(request),
    )
    .await
}

#[tauri::command]
pub async fn scan_mixxx_db(
    app: AppHandle,
    state: State<'_, BackendCommands>,
    request: ScanMixxxDbRequest,
) -> Result<ApiResponse<ScanLibraryData>, String> {
    run_library_scan_job(
        &app,
        state.inner().clone(),
        LibraryScanJob {
            stage: "scan_mixxx_db",
            starting: tr::ui_library_import_mixxx_starting().render(),
            progress: tr::job_scan_mixxx_db_progress().render(),
            completed: tr::job_scan_mixxx_db_completed().render(),
            completed_counts: |d| {
                tr::job_scan_mixxx_db_completed_counts(d.indexed, d.updated).render()
            },
        },
        move |commands| commands.scan_mixxx_db(request),
    )
    .await
}

#[tauri::command]
pub async fn detect_external_rekordbox_db(
    state: State<'_, BackendCommands>,
) -> Result<ApiResponse<DetectExternalDbData>, String> {
    let commands = state.inner().clone();
    Ok(
        run_blocking_command("detect_external_rekordbox_db", move || {
            commands.detect_external_rekordbox_db()
        })
        .await,
    )
}

#[tauri::command]
pub async fn list_mixxx_playlists(
    state: State<'_, BackendCommands>,
    request: ListExternalPlaylistsRequest,
) -> Result<ApiResponse<ListExternalPlaylistsData>, String> {
    let commands = state.inner().clone();
    Ok(run_blocking_command("list_mixxx_playlists", move || {
        commands.list_mixxx_playlists(request)
    })
    .await)
}

#[tauri::command]
pub async fn list_rekordbox_playlists(
    state: State<'_, BackendCommands>,
    request: ListExternalPlaylistsRequest,
) -> Result<ApiResponse<ListExternalPlaylistsData>, String> {
    let commands = state.inner().clone();
    Ok(run_blocking_command("list_rekordbox_playlists", move || {
        commands.list_rekordbox_playlists(request)
    })
    .await)
}

#[tauri::command]
pub async fn import_external_playlists(
    state: State<'_, BackendCommands>,
    request: ImportExternalPlaylistsRequest,
) -> Result<ApiResponse<crate::models::WithPlaylists<ImportExternalPlaylistsData>>, String> {
    let commands = state.inner().clone();
    Ok(
        tauri::async_runtime::spawn_blocking(move || commands.import_external_playlists(request))
            .await
            .unwrap_or_else(|err| {
                ApiResponse::failure(
                    crate::error::BackendError::Internal(format!(
                        "import_external_playlists task failed: {err}"
                    ))
                    .into(),
                )
            }),
    )
}

#[tauri::command]
pub async fn import_m3u_playlists(
    state: State<'_, BackendCommands>,
    request: ImportM3uPlaylistsRequest,
) -> Result<ApiResponse<crate::models::WithPlaylists<ImportM3uPlaylistsData>>, String> {
    let commands = state.inner().clone();
    Ok(
        tauri::async_runtime::spawn_blocking(move || commands.import_m3u_playlists(request))
            .await
            .unwrap_or_else(|err| {
                ApiResponse::failure(
                    crate::error::BackendError::Internal(format!(
                        "import_m3u_playlists task failed: {err}"
                    ))
                    .into(),
                )
            }),
    )
}

#[tauri::command]
pub async fn reload_playlist_from_file(
    state: State<'_, BackendCommands>,
    request: ReloadPlaylistFromFileRequest,
) -> Result<ApiResponse<crate::models::WithPlaylists<ImportM3uPlaylistsData>>, String> {
    let commands = state.inner().clone();
    Ok(
        tauri::async_runtime::spawn_blocking(move || commands.reload_playlist_from_file(request))
            .await
            .unwrap_or_else(|err| {
                ApiResponse::failure(
                    crate::error::BackendError::Internal(format!(
                        "reload_playlist_from_file task failed: {err}"
                    ))
                    .into(),
                )
            }),
    )
}

#[tauri::command]
pub async fn apply_external_track_data(
    state: State<'_, BackendCommands>,
    request: ApplyExternalTrackDataRequest,
) -> Result<ApiResponse<ApplyExternalTrackDataData>, String> {
    let commands = state.inner().clone();
    Ok(run_blocking_command("apply_external_track_data", move || {
        commands.apply_external_track_data(request)
    })
    .await)
}

#[tauri::command]
pub async fn detect_external_mixxx_db(
    state: State<'_, BackendCommands>,
) -> Result<ApiResponse<DetectExternalDbData>, String> {
    let commands = state.inner().clone();
    Ok(run_blocking_command("detect_external_mixxx_db", move || {
        commands.detect_external_mixxx_db()
    })
    .await)
}
