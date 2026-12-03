//! The USB check, its parity comparison, and repairs.

use super::jobs::run_usb_job_with_progress;
use crate::commands::BackendCommands;
use crate::i18n::tr;
use crate::job_conflicts::JobType;
use crate::models::{
    ApiResponse, CheckUsbFilesRequest, RepairUsbDiagnosticsData, RepairUsbDiagnosticsRequest,
    RunUsbDiagnosticsData, RunUsbDiagnosticsRequest,
};
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn run_usb_diagnostics(
    app: AppHandle,
    state: State<'_, BackendCommands>,
    request: RunUsbDiagnosticsRequest,
) -> Result<ApiResponse<crate::models::WithPlaylists<RunUsbDiagnosticsData>>, String> {
    let commands = state.inner().clone();
    run_usb_job_with_progress(
        &app,
        JobType::Diagnostics,
        "run_usb_diagnostics",
        tr::job_run_usb_diagnostics_started(),
        tr::job_run_usb_diagnostics_completed(),
        move |mut progress| {
            commands.run_usb_diagnostics_with_progress(request, move |c, t, m| {
                progress(c, t, m);
            })
        },
    )
    .await
}

#[tauri::command]
pub async fn check_usb_files(
    app: AppHandle,
    state: State<'_, BackendCommands>,
    request: CheckUsbFilesRequest,
) -> Result<ApiResponse<RunUsbDiagnosticsData>, String> {
    let commands = state.inner().clone();
    run_usb_job_with_progress(
        &app,
        JobType::Diagnostics,
        "check_usb_files",
        tr::job_check_usb_files_started(),
        tr::job_check_usb_files_completed(),
        move |mut progress| {
            commands.check_usb_files_with_progress(request, move |c, t, m| {
                progress(c, t, m);
            })
        },
    )
    .await
}

#[tauri::command]
pub async fn repair_usb_diagnostics(
    app: AppHandle,
    state: State<'_, BackendCommands>,
    request: RepairUsbDiagnosticsRequest,
) -> Result<ApiResponse<crate::models::WithPlaylists<RepairUsbDiagnosticsData>>, String> {
    let commands = state.inner().clone();
    run_usb_job_with_progress(
        &app,
        JobType::Diagnostics,
        "repair_usb_diagnostics",
        tr::job_repair_usb_diagnostics_started(),
        tr::job_repair_usb_diagnostics_completed(),
        move |mut progress| {
            commands.repair_usb_diagnostics_with_progress(request, move |c, t, m| {
                progress(c, t, m);
            })
        },
    )
    .await
}
