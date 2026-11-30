//! Importing from rekordbox and Mixxx: finding their libraries, scanning
//! them, and importing their playlists and track data.

use super::jobs::{JobIdentity, emit_job_event, emit_job_failed, run_blocking_command};
use crate::commands::BackendCommands;
use crate::i18n::tr;
use crate::job_conflicts::JobType;
use crate::models::{
    ApiResponse, ApplyExternalTrackDataData, ApplyExternalTrackDataRequest,
    DetectExternalMixxxDbData, DetectExternalRekordboxDbData, ImportExternalPlaylistsData,
    ImportExternalPlaylistsRequest, ListExternalPlaylistsData, ListExternalPlaylistsRequest,
    ScanLibraryData, ScanMixxxDbRequest, ScanRekordboxDbRequest,
};
use tauri::{AppHandle, State};
use uuid::Uuid;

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

/// The job lines of one external library's scan.
struct LibraryScanJob {
    stage: &'static str,
    starting: String,
    progress: String,
    /// The completed line without counts, when the response has no data.
    completed: String,
    completed_counts: fn(&ScanLibraryData) -> String,
}

/// Runs an external library's scan as a job: started, progress, then
/// completed or failed.
async fn run_library_scan_job(
    app: &AppHandle,
    commands: BackendCommands,
    job: LibraryScanJob,
    scan: impl FnOnce(&BackendCommands) -> ApiResponse<ScanLibraryData> + Send + 'static,
) -> Result<ApiResponse<ScanLibraryData>, String> {
    let job_id = Uuid::now_v7().to_string();
    let identity = JobIdentity {
        job_id: &job_id,
        job_type: JobType::Scan,
        stage: job.stage,
    };
    emit_job_event(app, "job.started", identity, 0, 1, 0, job.starting);
    emit_job_event(app, "job.progress", identity, 0, 1, 30, job.progress);

    let response = match tauri::async_runtime::spawn_blocking(move || scan(&commands)).await {
        Ok(resp) => resp,
        Err(err) => ApiResponse::failure(
            crate::error::BackendError::Internal(format!("{} task failed: {err}", job.stage))
                .into(),
        ),
    };
    if response.ok {
        let summary = response
            .data
            .as_ref()
            .map(job.completed_counts)
            .unwrap_or(job.completed);
        emit_job_event(app, "job.completed", identity, 1, 1, 100, summary);
    } else {
        emit_job_failed(
            app,
            identity,
            response.error.as_ref().map(|e| e.message.clone()),
        );
    }

    Ok(response)
}

#[tauri::command]
pub async fn detect_external_rekordbox_db(
    state: State<'_, BackendCommands>,
) -> Result<ApiResponse<DetectExternalRekordboxDbData>, String> {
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
) -> Result<ApiResponse<DetectExternalMixxxDbData>, String> {
    let commands = state.inner().clone();
    Ok(run_blocking_command("detect_external_mixxx_db", move || {
        commands.detect_external_mixxx_db()
    })
    .await)
}
