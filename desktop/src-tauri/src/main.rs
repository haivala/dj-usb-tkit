#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Mutex, OnceLock, mpsc};
use std::{fs, io::Write, path::Path, path::PathBuf, process::Command};

use backend::commands::BackendCommands;
use backend::i18n::tr;
use backend::logging::Level;
use serde::Serialize;
use tauri::Emitter;
use tauri::Manager;
use tauri::webview::Color;
use tauri_plugin_dialog::{DialogExt, FilePath};

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static BACKEND_LOG_BUFFER: OnceLock<Mutex<Vec<BackendLogPayload>>> = OnceLock::new();
const BACKEND_LOG_EVENT_CHANNEL: &str = "backend:log";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BackendLogPayload {
    level: String,
    source: String,
    /// A warning's code, so the Event Log entry keeps it; empty for a plain line.
    #[serde(skip_serializing_if = "String::is_empty")]
    code: String,
    /// What the Event Log shows: the current language for a catalog text.
    message: String,
    timestamp: String,
    /// The line for the log file, in English. Written here, not by the UI, so the file stays
    /// English and a page reload's replay of this buffer doesn't write it twice.
    #[serde(skip)]
    file_line: String,
    /// False for a developer line (`logging::debug`): the log file only, never the Event Log
    /// nor the replay after a page reload.
    #[serde(skip)]
    in_event_log: bool,
}

/// Whether the session log file is ready: set once its folder is known and the file was
/// cleared. Read and set under `BACKEND_LOG_BUFFER`'s lock, so a line is written exactly once:
/// by `push_backend_log_entry`, or by `write_buffered_backend_log` if it came earlier.
static BACKEND_LOG_FILE_READY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn push_backend_log_entry(
    level: &str,
    source: &str,
    code: &str,
    message: String,
    english: &str,
) -> BackendLogPayload {
    // Local time: the log file is read by people, like every time the app shows.
    let timestamp = chrono::Local::now().to_rfc3339();
    let payload = BackendLogPayload {
        level: level.to_string(),
        source: source.to_string(),
        code: code.to_string(),
        message,
        file_line: log_file_line(&timestamp, level, &format!("[{source}] {english}")),
        timestamp,
        in_event_log: level != backend::logging::Level::Debug.as_str(),
    };
    let buf = BACKEND_LOG_BUFFER.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = buf.lock() {
        if BACKEND_LOG_FILE_READY.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = send_log_file_line(payload.file_line.clone());
        }
        guard.push(payload.clone());
        if guard.len() > 2000 {
            let drop_count = guard.len() - 2000;
            guard.drain(0..drop_count);
        }
    }
    payload
}

/// Once the session log file is ready: writes the backend lines logged before it was, then
/// lets every later line go straight to the file.
fn write_buffered_backend_log() {
    let buf = BACKEND_LOG_BUFFER.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(guard) = buf.lock() {
        for payload in guard.iter() {
            let _ = send_log_file_line(payload.file_line.clone());
        }
        BACKEND_LOG_FILE_READY.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A desktop line (startup, panics) through the backend log sink, so it is filed like every
/// backend line: a debug line goes to the log file only.
fn emit_backend_log(level: Level, source: &str, message: impl AsRef<str>) {
    backend::logging::emit(level, source, message.as_ref());
}

/// Waits for a file dialog's answer, sent on `rx` by its callback; `None`
/// when the user cancelled.
async fn dialog_answer<T: Send + 'static>(
    rx: mpsc::Receiver<Option<T>>,
) -> Result<Option<T>, String> {
    tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|err| format!("dialog task failed: {err}"))?
        .map_err(|err| format!("dialog response failed: {err}"))
}

/// A picked path as the frontend gets it.
fn picked_path_text(path: FilePath) -> String {
    match path {
        FilePath::Path(path_buf) => path_buf.to_string_lossy().to_string(),
        FilePath::Url(url) => url.to_string(),
    }
}

/// A folder dialog titled `title`: the picked folder, or `None`.
async fn pick_one_folder(app: tauri::AppHandle, title: String) -> Result<Option<String>, String> {
    let (tx, rx) = mpsc::channel::<Option<FilePath>>();
    app.dialog()
        .file()
        .set_title(title)
        .pick_folder(move |folder| {
            let _ = tx.send(folder);
        });
    Ok(dialog_answer(rx).await?.map(picked_path_text))
}

#[tauri::command]
async fn pick_source_folders(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let (tx, rx) = mpsc::channel::<Option<Vec<FilePath>>>();

    app.dialog()
        .file()
        .set_title(tr::library_source_folders_dialog_title().render())
        .pick_folders(move |folders| {
            let _ = tx.send(folders);
        });

    let selected = dialog_answer(rx).await?.unwrap_or_default();
    Ok(selected.into_iter().map(picked_path_text).collect())
}

/// The Settings drawer's "Change" for the transcode folder.
#[tauri::command]
async fn pick_transcode_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    pick_one_folder(app, tr::settings_transcode_folder_dialog_title().render()).await
}

#[tauri::command]
async fn pick_usb_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    pick_one_folder(app, tr::usb_root_dialog_title().render()).await
}

/// The M3U import's "Choose playlist file…".
#[tauri::command]
async fn pick_m3u_files(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let (tx, rx) = mpsc::channel::<Option<Vec<FilePath>>>();
    app.dialog()
        .file()
        .set_title(tr::playlist_import_m3u_files_dialog_title().render())
        .add_filter(tr::playlist_import_m3u_filter().render(), &["m3u", "m3u8"])
        .pick_files(move |files| {
            let _ = tx.send(files);
        });
    let selected = dialog_answer(rx).await?.unwrap_or_default();
    Ok(selected.into_iter().map(picked_path_text).collect())
}

/// The M3U import's "Choose folder of playlists…".
#[tauri::command]
async fn pick_m3u_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    pick_one_folder(app, tr::playlist_import_m3u_folder_dialog_title().render()).await
}

#[tauri::command]
async fn save_text_file(
    app: tauri::AppHandle,
    suggested_file_name: String,
    contents: String,
) -> Result<bool, String> {
    let (tx, rx) = mpsc::channel::<Option<FilePath>>();

    app.dialog()
        .file()
        .set_title(tr::tracklist_export_dialog_title().render())
        .add_filter(tr::tracklist_export_dialog_filter_text().render(), &["txt"])
        .set_file_name(&suggested_file_name)
        .save_file(move |path| {
            let _ = tx.send(path);
        });

    let Some(path) = dialog_answer(rx).await? else {
        return Ok(false);
    };

    let path_buf = match path {
        FilePath::Path(path_buf) => path_buf,
        FilePath::Url(url) => url
            .to_file_path()
            .map_err(|_| "unsupported file URL for save target".to_string())?,
    };

    fs::write(&path_buf, contents)
        .map_err(|err| format!("failed to write {}: {err}", path_buf.display()))?;

    Ok(true)
}

fn log_dir() -> PathBuf {
    LOG_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(".app-data"))
}

fn frontend_log_path() -> PathBuf {
    log_dir().join("dj-usb-tkit-event-log.txt")
}

/// Renames each of `names` in `data_dir` that exists to `<name>.quarantine-<secs>`;
/// the new paths.
fn quarantine_files(data_dir: &Path, names: &[&str]) -> Result<Vec<PathBuf>, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut moved = Vec::<PathBuf>::new();
    for name in names {
        let src = data_dir.join(name);
        if !src.exists() {
            continue;
        }
        let dst = data_dir.join(format!("{name}.quarantine-{stamp}"));
        fs::rename(&src, &dst)
            .map_err(|err| format!("failed to quarantine {}: {err}", src.display()))?;
        moved.push(dst);
    }
    Ok(moved)
}

fn quarantine_backend_db_files(data_dir: &Path) -> Result<Vec<PathBuf>, String> {
    quarantine_files(
        data_dir,
        &["backend.db", "backend.db-wal", "backend.db-shm"],
    )
}

fn quarantine_frontend_state_files(data_dir: &Path) -> Result<Vec<PathBuf>, String> {
    quarantine_files(
        data_dir,
        &[
            "local.db",
            "local.db-wal",
            "local.db-shm",
            "Local Storage",
            "Session Storage",
            "WebKit",
            "WebKitNetworkProcess",
            "Cache",
            "GPUCache",
        ],
    )
}

fn safe_reset_requested() -> bool {
    if std::env::var("DJ_USB_TKIT_SAFE_RESET")
        .ok()
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return true;
    }
    std::env::args().any(|arg| arg == "--safe-reset")
}

fn init_backend_commands_with_recovery(data_dir: &Path) -> Result<BackendCommands, String> {
    // Enables local HDD staging of the USB-resident PDB/eDB files for the
    // one long-lived `BackendCommands` this desktop app process constructs.
    // See `usb::staging::init_cache_root`'s doc comment for why this call
    // lives here rather than inside `BackendCommands::new` itself.
    backend::service::usb::staging::init_cache_root(data_dir);
    match BackendCommands::new(data_dir) {
        Ok(commands) => Ok(commands),
        Err(first_err) => {
            let moved = quarantine_backend_db_files(data_dir)?;
            if moved.is_empty() {
                return Err(format!("backend init failed: {}", first_err.message));
            }
            BackendCommands::new(data_dir).map_err(|retry_err| {
                format!(
                    "backend init failed after DB recovery (data dir: {}): {}",
                    data_dir.display(),
                    retry_err.message
                )
            })
        }
    }
}

fn configure_desktop_analysis_runtime(_app: &tauri::AppHandle) -> Result<(), String> {
    let essentia_enabled = std::env::var("DJTKIT_ENABLE_ESSENTIA_JS")
        .ok()
        .map(|v| !(v == "0" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true);
    if !essentia_enabled {
        emit_backend_log(
            backend::logging::Level::Debug,
            "startup",
            "analysis runtime setup skipped: DJTKIT_ENABLE_ESSENTIA_JS=0",
        );
        return Ok(());
    }
    let is_file = |p: &Path| p.is_file();
    let desktop_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.to_path_buf());
    let resource_dir = _app.path().resource_dir().ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));

    let mut resolved_node = backend::essentia_runtime::node();
    if resolved_node.is_none() {
        let mut runtime_candidates = Vec::<PathBuf>::new();
        if let Some(dir) = resource_dir.as_ref() {
            runtime_candidates.push(dir.join("bin").join("node"));
            runtime_candidates.push(dir.join("bin").join("node.exe"));
            runtime_candidates.push(dir.join("node"));
            runtime_candidates.push(dir.join("node.exe"));
            runtime_candidates.push(dir.join("_up_").join("runtime").join("bin").join("node"));
            runtime_candidates.push(
                dir.join("_up_")
                    .join("runtime")
                    .join("bin")
                    .join("node.exe"),
            );
            runtime_candidates.push(
                dir.join("DJ_USB_Tkit")
                    .join("_up_")
                    .join("runtime")
                    .join("bin")
                    .join("node"),
            );
            runtime_candidates.push(
                dir.join("DJ_USB_Tkit")
                    .join("_up_")
                    .join("runtime")
                    .join("bin")
                    .join("node.exe"),
            );
        }
        if let Some(dir) = exe_dir.as_ref() {
            runtime_candidates.push(dir.join("node"));
            runtime_candidates.push(dir.join("node.exe"));
        }
        if let Some(dir) = desktop_root.as_ref() {
            runtime_candidates.push(dir.join("runtime").join("bin").join("node"));
            runtime_candidates.push(dir.join("runtime").join("bin").join("node.exe"));
        }

        if let Some(runtime) = runtime_candidates
            .into_iter()
            .find(|p| is_file(p.as_path()))
        {
            backend::essentia_runtime::set_node(runtime.clone());
            resolved_node = Some(runtime);
        }

        // Fall back to system PATH if no bundled node was found.
        if resolved_node.is_none()
            && let Ok(output) = std::process::Command::new("which").arg("node").output()
            && output.status.success()
        {
            let path_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path_str.is_empty() {
                let path = PathBuf::from(&path_str);
                if path.is_file() {
                    resolved_node = Some(path);
                }
            }
        }
    }

    let mut resolved_runner = backend::essentia_runtime::runner();
    if resolved_runner.is_none() {
        let mut runner_candidates = Vec::<PathBuf>::new();
        if let Some(dir) = resource_dir.as_ref() {
            runner_candidates.push(dir.join("scripts").join("essentia_runner.cjs"));
            runner_candidates.push(dir.join("essentia_runner.cjs"));
            runner_candidates.push(dir.join("_up_").join("scripts").join("essentia_runner.cjs"));
            runner_candidates.push(
                dir.join("DJ_USB_Tkit")
                    .join("_up_")
                    .join("scripts")
                    .join("essentia_runner.cjs"),
            );
        }
        if let Some(dir) = desktop_root.as_ref() {
            runner_candidates.push(dir.join("scripts").join("essentia_runner.cjs"));
        }
        if let Some(runner) = runner_candidates.into_iter().find(|p| is_file(p.as_path())) {
            backend::essentia_runtime::set_runner(runner.clone());
            resolved_runner = Some(runner);
        }
    }

    let mut resolved_modules = backend::essentia_runtime::node_modules();
    if resolved_modules.is_none()
        && let Ok(app_data) = _app.path().app_data_dir()
    {
        let modules_dir = app_data.join("essentia").join("node_modules");
        if modules_dir.join("essentia.js").is_dir() {
            backend::essentia_runtime::set_node_modules(modules_dir.clone());
            resolved_modules = Some(modules_dir);
        }
    }

    emit_backend_log(
        backend::logging::Level::Debug,
        "startup",
        format!(
            "analysis runtime resolved: node={} runner={} modules={}",
            resolved_node
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "not found".to_string()),
            resolved_runner
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "not found".to_string()),
            resolved_modules
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "not found".to_string())
        ),
    );

    let node_bin = backend::essentia_runtime::node_bin();
    let runner_path = backend::essentia_runtime::runner()
        .unwrap_or_else(|| PathBuf::from("../desktop/scripts/essentia_runner.cjs"));
    if !runner_path.is_file() {
        emit_backend_log(
            backend::logging::Level::Warn,
            "startup",
            format!(
                "analysis runtime unavailable: runner missing at {}; essentia disabled",
                runner_path.display()
            ),
        );
        return Ok(());
    }

    let mut probe_cmd = Command::new(&node_bin);
    probe_cmd.arg(&runner_path).arg(r#"{"sampleRate":44100}"#);
    backend::essentia_runtime::apply_node_modules(&mut probe_cmd);
    backend::utils::suppress_console_window(&mut probe_cmd);
    let probe = match probe_cmd.output() {
        Ok(output) => output,
        Err(err) => {
            emit_backend_log(
                backend::logging::Level::Warn,
                "startup",
                format!(
                    "analysis runtime unavailable: failed to start node '{}' with runner '{}': {err}; essentia disabled",
                    node_bin.display(),
                    runner_path.display()
                ),
            );
            return Ok(());
        }
    };

    if !probe.status.success() {
        emit_backend_log(
            backend::logging::Level::Warn,
            "startup",
            format!(
                "analysis runtime unavailable: node '{}' failed to execute runner '{}' (status: {}); essentia disabled",
                node_bin.display(),
                runner_path.display(),
                probe.status
            ),
        );
        return Ok(());
    }

    let probe_stdout = String::from_utf8_lossy(&probe.stdout);
    if !(probe_stdout.contains("\"ok\":false") && probe_stdout.contains("missing pcm payload")) {
        emit_backend_log(
            backend::logging::Level::Warn,
            "startup",
            format!(
                "analysis runtime unavailable: unexpected runner probe output from '{}': {}; essentia disabled",
                runner_path.display(),
                probe_stdout.trim()
            ),
        );
        return Ok(());
    }

    Ok(())
}

/// Each app launch starts a fresh session log; a webview reload keeps it.
fn clear_frontend_log() -> Result<(), String> {
    let path = frontend_log_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create log dir failed: {err}"))?;
    }
    // Earlier versions' name for the session log; nothing reads it any more.
    let _ = fs::remove_file(log_dir().join("frontend-console.log"));
    fs::write(&path, b"").map_err(|err| format!("clear log failed: {err}"))
}

#[tauri::command]
fn open_frontend_log(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let path = frontend_log_path();
    if !path.exists() {
        fs::write(&path, b"").map_err(|err| format!("create log failed: {err}"))?;
    }
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|err| format!("open log failed: {err}"))
}

/// Opens the file manager on the track file's folder, with the file selected.
#[tauri::command]
fn reveal_track_file(app: tauri::AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let path = PathBuf::from(path);
    if !path.is_file() {
        return Err(format!("file not found: {}", path.display()));
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|err| format!("show in folder failed: {err}"))
}

const VALID_LOG_LEVELS: &[&str] = &["log", "info", "warn", "error", "debug", "trace"];

/// The session log's single writer: one background thread that keeps the
/// file open and appends queued lines. `append_frontend_log` is a sync
/// command, so it runs on the main (window) thread; opening, appending and
/// closing the file there for every line -- analysis logs several per track
/// -- kept that thread in file I/O (slow on Windows, where each close is also
/// virus-scanned) until the window showed "Not Responding".
fn frontend_log_sender() -> &'static Mutex<mpsc::Sender<String>> {
    static SENDER: OnceLock<Mutex<mpsc::Sender<String>>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || write_frontend_log_lines(&rx));
        Mutex::new(tx)
    })
}

fn write_frontend_log_lines(rx: &mpsc::Receiver<String>) {
    let path = frontend_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(file) = fs::OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let mut out = std::io::BufWriter::new(file);
    while let Ok(line) = rx.recv() {
        let _ = writeln!(out, "{line}");
        // Write out everything already queued, then flush once, so the file
        // is complete whenever the queue is idle (the log can be opened).
        while let Ok(line) = rx.try_recv() {
            let _ = writeln!(out, "{line}");
        }
        let _ = out.flush();
    }
}

#[tauri::command]
fn append_frontend_log(level: String, message: String) -> Result<(), String> {
    let now = chrono::Local::now().to_rfc3339();
    send_log_file_line(log_file_line(&now, &level, &message))
}

/// One session log line: `[time] [level] message`, on one line.
fn log_file_line(timestamp: &str, level: &str, message: &str) -> String {
    let level = if VALID_LOG_LEVELS.contains(&level) {
        level
    } else {
        "info"
    };
    let message = message.replace('\n', "\\n").replace('\r', "\\r");
    format!("[{timestamp}] [{level}] {message}")
}

fn send_log_file_line(line: String) -> Result<(), String> {
    frontend_log_sender()
        .lock()
        .map_err(|err| format!("log queue lock failed: {err}"))?
        .send(line)
        .map_err(|err| format!("log writer stopped: {err}"))
}

#[tauri::command]
fn get_backend_log_buffer() -> Result<Vec<BackendLogPayload>, String> {
    let buf = BACKEND_LOG_BUFFER.get_or_init(|| Mutex::new(Vec::new()));
    let guard = buf
        .lock()
        .map_err(|err| format!("backend log buffer lock failed: {err}"))?;
    Ok(guard
        .iter()
        .filter(|payload| payload.in_event_log)
        .cloned()
        .collect())
}

#[tauri::command]
async fn show_window(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        w.show().map_err(|e| format!("show failed: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
/// `rgb` is the page's resolved `--bg` (theme, accent hue and background tint applied).
async fn set_theme_background(app: tauri::AppHandle, rgb: [u8; 3]) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        let [r, g, b] = rgb;
        w.set_background_color(Some(Color(r, g, b, 255)))
            .map_err(|e| format!("set background failed: {e}"))?;
    }
    Ok(())
}

/// Install the project-wide backend log sink so `backend::logging::emit`
/// from anywhere in the lib forwards into the UI Event Log.
fn install_backend_log_sink(app: tauri::AppHandle) {
    backend::logging::set_sink(Box::new(move |line| {
        let payload = push_backend_log_entry(
            line.level.as_str(),
            line.source,
            line.code,
            line.message.to_string(),
            line.english,
        );
        if payload.in_event_log {
            let _ = app.emit(BACKEND_LOG_EVENT_CHANNEL, payload);
        }
    }));
}

/// Install a panic hook that pushes the panic info to the Event Log before
/// re-running the default panic handler (so the process still aborts/logs
/// to stderr as usual). Without this, panics in worker threads vanish from
/// the UI.
fn install_backend_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown location".to_string());
        let payload_str = if let Some(s) = info.payload().downcast_ref::<&'static str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        emit_backend_log(
            backend::logging::Level::Error,
            "panic",
            format!("panic at {location}: {payload_str}"),
        );
        prev(info);
    }));
}

/// Keeps WebKit's GPU (DMA-BUF) renderer working on NVIDIA. Under Wayland
/// the driver's explicit sync makes the compositor drop the app ("Error 71");
/// under X11 WebKit can't allocate its GBM buffers and the window stays
/// black, so finished frames go to the window through shared memory there
/// (still drawn on the GPU). Turning the renderer off instead composites
/// every frame on the CPU. Other drivers keep WebKit's defaults, and a
/// variable the user set is never overridden.
#[cfg(target_os = "linux")]
fn configure_webkit_renderer() {
    if !Path::new("/proc/driver/nvidia/version").exists() {
        return;
    }
    let wayland_display = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    // GTK takes the first backend GDK_BACKEND lists ("*" or unset: Wayland
    // when a Wayland display is there).
    let on_wayland = match std::env::var("GDK_BACKEND") {
        Ok(backends) if !backends.trim().is_empty() => {
            match backends.split(',').next().map(str::trim) {
                Some("wayland") => true,
                Some("*") => wayland_display,
                _ => false,
            }
        }
        _ => wayland_display,
    };
    let var = if on_wayland {
        ("__NV_DISABLE_EXPLICIT_SYNC", "1")
    } else {
        ("WEBKIT_DMABUF_RENDERER_FORCE_SHM", "1")
    };
    if std::env::var_os(var.0).is_none() {
        // SAFETY: set once during startup before worker threads are spawned.
        unsafe { std::env::set_var(var.0, var.1) };
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        // Suppress a noisy GTK/GIO warning emitted by some folder listings:
        // "GLib-GIO-CRITICAL ... g_file_info_get_size: should not be reached"
        // This is a native dialog warning and does not affect app behavior.
        glib::log_set_default_handler(|domain, level, message| {
            let is_known_noise = domain == Some("GLib-GIO")
                && message.contains("g_file_info_get_size")
                && message.contains("should not be reached");
            if is_known_noise {
                return;
            }
            glib::log_default_handler(domain, level, Some(message));
        });

        configure_webkit_renderer();
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Files dropped into a source folder or deleted from one while the app was in the
        // background: only the folders whose date changed are read, behind
        // the scenes, and the library reloads when a listing changed (see
        // `report_listing_progress`). Nothing waits for it.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(true) = event
                && let Some(commands) = window.try_state::<BackendCommands>()
            {
                commands.check_source_folders_for_changes();
                let _ = commands.refresh_usb_drives();
            }
        })
        .setup(|app| {
            let app_handle = app.handle().clone();

            // Route every backend log line and every panic into the UI Event
            // Log via the existing `backend:log` event channel.
            install_backend_log_sink(app_handle.clone());
            install_backend_panic_hook();

            configure_desktop_analysis_runtime(&app_handle)?;
            let fallback = std::env::current_dir()
                .map(|p| p.join(".app-data"))
                .unwrap_or_else(|_| PathBuf::from(".app-data"));
            let data_dir = app.path().app_data_dir().unwrap_or(fallback);

            if safe_reset_requested() {
                let mut quarantined = quarantine_backend_db_files(&data_dir)?;
                let mut frontend_quarantined = quarantine_frontend_state_files(&data_dir)?;
                quarantined.append(&mut frontend_quarantined);
                if quarantined.is_empty() {
                    emit_backend_log(
                        Level::Warn,
                        "startup",
                        "safe reset requested, but no state files were found to quarantine",
                    );
                } else {
                    emit_backend_log(
                        Level::Warn,
                        "startup",
                        format!(
                            "safe reset quarantined: {}",
                            quarantined
                                .iter()
                                .map(|p| p.to_string_lossy().to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                }
            }

            // Store data dir for frontend log path resolution
            let _ = LOG_DIR.set(data_dir.clone());
            if let Err(err) = clear_frontend_log() {
                emit_backend_log(Level::Warn, "startup", format!("startup: {err}"));
            }
            write_buffered_backend_log();

            let commands = init_backend_commands_with_recovery(&data_dir)?;
            // The saved language, before any command answers. Not in `BackendCommands::new`:
            // the language is process-wide (see `apply_saved_language`).
            let _ = commands.apply_saved_language();
            // The machine and the data folder, first in the Event Log at every launch: in
            // the saved language, so only now.
            backend::logging::emit_text(
                backend::logging::Level::Info,
                "startup",
                &backend::service::BackendService::system_resource_summary(),
            );
            backend::logging::emit_text(
                backend::logging::Level::Info,
                "startup",
                &backend::i18n::tr::system_data_folder(data_dir.display()),
            );
            // The source folders the covers come from, before the window asks for one. A USB
            // gets in when it's validated. Only their paths: listing them walks every folder
            // and reads new files' tags, which comes after the window shows, as a job.
            if let Some(folders) = commands.source_folder_paths().data {
                backend::tauri_commands::library::allow_asset_scope(app.handle(), &folders);
            }
            emit_backend_log(
                Level::Debug,
                "startup",
                "startup: backend initialized",
            );
            if let Some(transitions) = commands.take_playback_transitions() {
                backend::tauri_commands::playback::start_playback_transition_relay(
                    app.handle().clone(),
                    transitions,
                );
                emit_backend_log(
                    Level::Debug,
                    "startup",
                    "startup: playback transition relay started",
                );
            } else {
                emit_backend_log(
                    Level::Warn,
                    "startup",
                    "playback transition receiver already taken; natural end-of-track detection disabled",
                );
            }
            backend::tauri_commands::library::report_listing_progress(
                app.handle().clone(),
                &commands,
            );
            app.manage(commands);
            {
                let handle = app.handle().clone();
                app.state::<BackendCommands>()
                    .start_usb_autoconnect(move |payload| {
                        let _ = handle.emit("usb:drives-changed", payload);
                    });
            }
            app.manage(backend::tauri_commands::essentia::EssentiaDownloadCancel(
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ));
            emit_backend_log(
                Level::Debug,
                "startup",
                "startup: backend state managed",
            );

            // Set webview background to dark purple to prevent white flash.
            // Window starts hidden (config), we show it after a brief delay
            // so the dark CSS has time to paint before the window appears.
            if let Some(window) = app.get_webview_window("main") {
                // Must match CSS --bg (#0c0a12) in styles.css
                let _ = window.set_background_color(Some(Color(12, 10, 18, 255)));
                emit_backend_log(
                    Level::Debug,
                    "startup",
                    "startup: window background set",
                );

                // Set window icon from embedded PNG
                let icon_bytes = include_bytes!("../icons/icon.png");
                match tauri::image::Image::from_bytes(icon_bytes) {
                    Ok(icon) => {
                        if let Err(e) = window.set_icon(icon) {
                            emit_backend_log(
                                Level::Warn,
                                "startup",
                                format!("set_icon failed: {e}"),
                            );
                        } else {
                            emit_backend_log(
                                Level::Debug,
                                "startup",
                                "startup: window icon set",
                            );
                        }
                    }
                    Err(e) => emit_backend_log(
                        Level::Warn,
                        "startup",
                        format!("icon decode failed: {e}"),
                    ),
                }
            }
            emit_backend_log(Level::Debug, "startup", "startup: setup completed");

            Ok(())
        })
        // A command a running job blocks (`backend::job_conflicts`) is refused here, before
        // it runs, with the reason the UI shows on its disabled controls.
        .invoke_handler({
            let commands: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
            backend::tauri_commands::library::scan_library,
            backend::tauri_commands::import::scan_rekordbox_db,
            backend::tauri_commands::import::scan_mixxx_db,
            backend::tauri_commands::import::list_mixxx_playlists,
            backend::tauri_commands::import::list_rekordbox_playlists,
            backend::tauri_commands::import::import_external_playlists,
            backend::tauri_commands::import::import_m3u_playlists,
            backend::tauri_commands::import::reload_playlist_from_file,
            backend::tauri_commands::import::apply_external_track_data,
            backend::tauri_commands::library::browse_source_files,
            backend::tauri_commands::library::log_library_copies,
            backend::tauri_commands::library::get_library_sources,
            backend::tauri_commands::library::add_source_folders,
            backend::tauri_commands::library::remove_source_folder,
            backend::tauri_commands::library::set_source_folder_enabled,
            backend::tauri_commands::library::set_external_library_enabled,
            backend::tauri_commands::library::resolve_track_identity,
            backend::tauri_commands::library::get_track_detail,
            backend::tauri_commands::library::save_track_analysis_edits,
            backend::tauri_commands::usb::get_usb_track_detail,
            backend::tauri_commands::usb::save_usb_track_analysis_edits,
            backend::tauri_commands::library::save_track_metadata_edits,
            backend::tauri_commands::library::get_tracks_metadata_summary,
            backend::tauri_commands::usb::get_usb_tracks_metadata_summary,
            backend::tauri_commands::usb::save_usb_track_metadata_edits,
            backend::tauri_commands::library::relocate_source_root,
            backend::tauri_commands::playlists::create_playlist,
            backend::tauri_commands::playlists::rename_playlist,
            backend::tauri_commands::playlists::move_playlist_tree_item,
            backend::tauri_commands::playlists::create_playlist_folder,
            backend::tauri_commands::playlists::rename_playlist_folder,
            backend::tauri_commands::playlists::delete_playlist_folder,
            backend::tauri_commands::playlists::set_playlist_folder_collapsed,
            backend::tauri_commands::playlists::delete_playlist,
            backend::tauri_commands::playlists::list_playlists,
            backend::tauri_commands::playlists::get_playlist_tracks,
            backend::tauri_commands::playlists::get_playlist_export_space,
            backend::tauri_commands::playlists::get_playlists_export_space,
            backend::tauri_commands::playlists::get_batch_export_overview,
            backend::tauri_commands::playlists::get_batch_export_library_counts,
            backend::tauri_commands::library::list_matching_track_ids,
            backend::tauri_commands::playlists::get_selection_duration,
            backend::tauri_commands::playlists::add_library_selection_to_playlists,
            backend::tauri_commands::playlists::add_track_candidates_to_playlists,
            backend::tauri_commands::playlists::get_playlist_membership,
            backend::tauri_commands::playlists::remove_tracks_from_playlist,
            backend::tauri_commands::playlists::reorder_playlist_tracks,
            backend::tauri_commands::settings::get_ui_texts,
            backend::tauri_commands::jobs::get_blocked_actions,
            backend::tauri_commands::settings::get_frontend_settings,
            backend::tauri_commands::settings::set_frontend_setting,
            backend::tauri_commands::settings::get_track_columns,
            backend::tauri_commands::settings::set_track_columns,
            backend::tauri_commands::settings::get_export_playlist_columns,
            backend::tauri_commands::settings::set_export_playlist_columns,
            backend::tauri_commands::settings::set_language,
            backend::tauri_commands::usb::set_export_sync_mode,
            backend::tauri_commands::usb::select_usb,
            backend::tauri_commands::usb::list_usb_devices,
            backend::tauri_commands::usb::usb_autoconnect_snapshot,
            backend::tauri_commands::usb::refresh_usb_drives,
            backend::tauri_commands::usb::preview_prune_usb_device,
            backend::tauri_commands::usb::prune_usb_device,
            backend::tauri_commands::usb::set_usb_device_name,
            backend::tauri_commands::usb::set_usb_audio_formats,
            backend::tauri_commands::usb::set_usb_engine_library,
            backend::tauri_commands::usb::write_usb_engine_library,
            backend::tauri_commands::usb::list_usb_backups,
            backend::tauri_commands::usb::restore_usb_backup,
            backend::tauri_commands::usb::delete_usb_backup,
            backend::tauri_commands::settings::run_data_migrations,
            backend::tauri_commands::usb::fetch_usb_playlists,
            backend::tauri_commands::usb::fetch_usb_histories,
            backend::tauri_commands::usb::get_usb_player_menu_config,
            backend::tauri_commands::usb::update_usb_player_menu_config,
            backend::tauri_commands::usb::get_usb_background_color,
            backend::tauri_commands::usb::set_usb_background_color,
            backend::tauri_commands::usb::remove_usb_playlist,
            backend::tauri_commands::usb_order_edit::begin_usb_order_edit,
            backend::tauri_commands::usb_order_edit::move_usb_playlist,
            backend::tauri_commands::usb_order_edit::move_usb_playlist_track,
            backend::tauri_commands::usb_order_edit::sort_usb_playlist_tracks,
            backend::tauri_commands::usb_order_edit::cancel_usb_order_edit,
            backend::tauri_commands::usb_order_edit::commit_usb_order_edit,
            backend::tauri_commands::usb::inspect_usb_track,
            backend::tauri_commands::usb::fetch_usb_playlist_tracks,
            backend::tauri_commands::usb::fetch_usb_history_tracks,
            backend::tauri_commands::usb::get_usb_history_tracklist_options,
            backend::tauri_commands::usb::build_usb_history_tracklist,
            backend::tauri_commands::analysis::analyze_new_tracks,
            backend::tauri_commands::analysis::set_analysis_paused,
            backend::tauri_commands::analysis::cancel_analysis,
            backend::tauri_commands::transcode::transcode_tracks,
            backend::tauri_commands::transcode::cancel_transcode,
            backend::tauri_commands::transcode::remove_track_transcodes,
            backend::tauri_commands::transcode::get_transcode_formats,
            backend::tauri_commands::transcode::get_transcode_folder,
            backend::tauri_commands::transcode::set_transcode_folder,
            pick_transcode_folder,
            backend::tauri_commands::export::export_to_usb,
            backend::tauri_commands::export::export_playlists_to_usb,
            backend::tauri_commands::diagnostics::run_usb_diagnostics,
            backend::tauri_commands::diagnostics::check_usb_files,
            backend::tauri_commands::diagnostics::repair_usb_diagnostics,
            backend::tauri_commands::import::detect_external_rekordbox_db,
            backend::tauri_commands::import::detect_external_mixxx_db,
            backend::tauri_commands::usb::initialize_usb,
            backend::tauri_commands::essentia::download_essentia,
            backend::tauri_commands::essentia::cancel_essentia_download,
            backend::tauri_commands::essentia::remove_essentia,
            backend::tauri_commands::updates::check_for_update,
            backend::tauri_commands::updates::install_update,
            backend::tauri_commands::playback::play_resolved_track,
            backend::tauri_commands::playback::stop_playback_native,
            backend::tauri_commands::playback::pause_playback_native,
            backend::tauri_commands::playback::resume_playback_native,
            backend::tauri_commands::playback::get_playback_status_native,
            backend::tauri_commands::playback::set_playback_metronome,
            open_frontend_log,
            reveal_track_file,
            append_frontend_log,
            get_backend_log_buffer,
            pick_source_folders,
            pick_usb_folder,
            pick_m3u_files,
            pick_m3u_folder,
            save_text_file,
            show_window,
            set_theme_background
        ];
            move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
                if let Some(refusal) =
                    backend::tauri_commands::jobs::refuse_blocked_command(
                        invoke.message.webview_ref(),
                        invoke.message.command(),
                    )
                {
                    invoke.resolver.resolve(refusal);
                    return true;
                }
                commands(invoke)
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to run tauri application");
}
