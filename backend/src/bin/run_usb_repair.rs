/// Check files or Repair USB on a USB root, from the command line.
///
/// Usage:
///   cargo run --manifest-path backend/Cargo.toml --bin run_usb_repair -- \
///       <usb_root> [data_dir] [check|apply] [--name=<playlist name>]
///
/// Default mode is "check" (Check files: reads, writes nothing). "apply" runs
/// Repair USB: every fix found, with a backup first. A USB with unlisted
/// audio needs `--name=` for the playlist they go into (empty uses the
/// default), as the app's name dialog asks.
use std::env;
use std::path::PathBuf;

use backend::commands::BackendCommands;
use backend::models::{
    CheckUsbFilesRequest, DiagStatus, RepairUsbDiagnosticsRequest, RunUsbDiagnosticsData,
};

fn print_check(label: &str, data: &RunUsbDiagnosticsData) {
    let summary = &data.summary;
    println!("{label}.overall={:?}", data.overall_status);
    println!("{label}.verdict={:?} {}", summary.verdict, summary.headline);
    for line in &summary.symptoms {
        println!("{label}.symptom  {line}");
    }
    for line in &summary.attention {
        println!("{label}.attention  {line}");
    }
    for line in &summary.repaired {
        println!("{label}.repaired  {line}");
    }
    for line in &summary.repair_failed {
        println!("{label}.repair_failed  {line}");
    }
    let failed_playlists = data
        .playlist_details
        .iter()
        .filter(|d| matches!(d.status, DiagStatus::Fail))
        .count();
    println!("{label}.failed_playlists={failed_playlists}");
    let failed_checks = data
        .section_groups
        .iter()
        .flat_map(|g| &g.sections)
        .flat_map(|s| &s.checks)
        .filter(|c| !matches!(c.status, DiagStatus::Pass))
        .map(|c| format!("{}: {}", c.label, c.detail))
        .collect::<Vec<_>>();
    println!("{label}.failed_checks={}", failed_checks.join(" || "));
}

fn main() {
    let args: Vec<_> = env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: run_usb_repair <usb_root> [data_dir] [check|apply] [--name=<name>]");
        std::process::exit(2);
    }
    let usb_root = args[1].clone();
    let name = args
        .iter()
        .find_map(|s| s.strip_prefix("--name="))
        .map(str::to_string);
    let data_dir = args
        .get(2)
        .filter(|s| !matches!(s.as_str(), "apply" | "check") && !s.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".tmp-diag-data"));
    let apply = args.iter().any(|s| s == "apply");

    let backend = match BackendCommands::new(&data_dir) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("failed to init backend: {:?}", e);
            std::process::exit(1);
        }
    };
    let on_progress = |cur: usize, tot: usize, text: &str| {
        let (msg, detail) = backend::progress::split(text);
        let detail = detail.map(|d| format!(" ({d})")).unwrap_or_default();
        eprintln!("  [{cur}/{tot}] {msg}{detail}");
    };

    println!(
        "mode={}  usb={usb_root}",
        if apply { "apply" } else { "check" }
    );
    println!();

    let before = backend.check_usb_files_with_progress(
        CheckUsbFilesRequest {
            usb_root: Some(usb_root.clone()),
        },
        on_progress,
    );
    let Some(before) = before.data.filter(|_| before.ok) else {
        eprintln!(
            "check failed: {}",
            before
                .error
                .as_ref()
                .map(|e| e.message.as_str())
                .unwrap_or("unknown")
        );
        std::process::exit(1);
    };
    print_check("before", &before);
    if !apply {
        return;
    }
    println!();

    let resp = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            usb_root: Some(usb_root.clone()),
            unindexed_playlist_name: name,
            db_only: false,
        },
        on_progress,
    );
    if !resp.ok {
        eprintln!(
            "repair failed: {}",
            resp.error
                .as_ref()
                .map(|e| e.message.as_str())
                .unwrap_or("unknown")
        );
        std::process::exit(1);
    }
    let data = resp.data.unwrap().data;
    if let Some(needed) = &data.name_needed {
        eprintln!(
            "{} files are unlisted: pass --name=<playlist name> (empty for \"{}\")",
            needed.count, needed.default_name
        );
        std::process::exit(2);
    }
    println!("detected_issues ({}):", data.detected_issues.len());
    for s in &data.detected_issues {
        println!("  {s}");
    }
    println!("applied ({}):", data.applied_fixes.len());
    for s in &data.applied_fixes {
        println!("  {s}");
    }
    println!("skipped ({}):", data.skipped_fixes.len());
    for s in &data.skipped_fixes {
        println!("  {s}");
    }
    if !data.failed_fixes.is_empty() {
        println!("FAILED ({}):", data.failed_fixes.len());
        for s in &data.failed_fixes {
            println!("  {s}");
        }
    }
    println!();
    if let Some(after) = &data.diagnostics {
        print_check("after", after);
    }
    let errors: Vec<_> = data
        .warnings
        .iter()
        .filter(|w| w.level == "error")
        .collect();
    if !errors.is_empty() {
        println!("warnings/errors ({}):", errors.len());
        for w in &errors {
            println!("  [{}] {}", w.code, w.message);
        }
    } else {
        println!("no error-level warnings after repair");
    }
}
