/// Run all USB repair fixes (or a preview) on a USB root.
///
/// Usage:
///   cargo run --manifest-path backend/Cargo.toml --bin run_usb_repair -- \
///       <usb_root> [data_dir] [apply|preview] [--skip=<fix_id>,<fix_id>...]
///
/// Default mode is "preview" (dry-run). Pass "apply" to actually write changes.
/// `--skip` leaves those fixes unchecked, as a user unticking them in the
/// repair dialog would.
use std::env;
use std::path::PathBuf;

use backend::commands::BackendCommands;
use backend::models::RepairUsbDiagnosticsRequest;

fn main() {
    let args: Vec<_> = env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: run_usb_repair <usb_root> [data_dir] [apply|preview]");
        std::process::exit(2);
    }
    let usb_root = args[1].clone();
    let skip: Vec<String> = args
        .iter()
        .filter_map(|s| s.strip_prefix("--skip="))
        .flat_map(|ids| ids.split(',').map(str::to_string))
        .collect();
    let data_dir = args
        .get(2)
        .filter(|s| !matches!(s.as_str(), "apply" | "preview") && !s.starts_with("--skip="))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".tmp-diag-data"));
    let mode = args
        .iter()
        .find(|s| matches!(s.as_str(), "apply" | "preview"))
        .map(|s| s.as_str())
        .unwrap_or("preview");
    let apply = mode == "apply";

    let backend = match BackendCommands::new(&data_dir) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("failed to init backend: {:?}", e);
            std::process::exit(1);
        }
    };

    println!("mode={mode}  usb={usb_root}");
    println!();

    // Match real UI behavior: the repair dialog defaults to checking every
    // *supported* proposed fix (including the optional
    // keep_engine_library_up_to_date) and sends that explicit id list on
    // Apply. The backend's own "selected_fix_ids empty = select all" shortcut
    // is NOT what any UI path actually sends — it deliberately excludes
    // keep_engine_library_up_to_date. Run a preview first to collect the same
    // "supported" id set the UI would check, then apply with that explicit
    // list, so this CLI's "apply" matches what a real user gets from
    // "select all, hit apply" rather than the narrower empty-list shortcut.
    let selected_fix_ids = if apply {
        let preview = backend.repair_usb_diagnostics(RepairUsbDiagnosticsRequest {
            fix_names: Default::default(),
            usb_root: Some(usb_root.clone()),
            apply: false,
            selected_fix_ids: vec![],
        });
        if !preview.ok {
            eprintln!(
                "repair preview failed: {}",
                preview
                    .error
                    .as_ref()
                    .map(|e| e.message.as_str())
                    .unwrap_or("unknown")
            );
            std::process::exit(1);
        }
        preview
            .data
            .map(|d| {
                d.data
                    .proposed_fixes
                    .into_iter()
                    .filter(|f| f.supported && !skip.contains(&f.id))
                    .map(|f| f.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    } else {
        vec![]
    };

    let resp = backend.repair_usb_diagnostics_with_progress(
        RepairUsbDiagnosticsRequest {
            fix_names: Default::default(),
            usb_root: Some(usb_root.clone()),
            apply,
            selected_fix_ids,
        },
        |cur, tot, text| {
            let (msg, detail) = backend::progress::split(text);
            let detail = detail.map(|d| format!(" ({d})")).unwrap_or_default();
            eprintln!("  [{cur}/{tot}] {msg}{detail}");
        },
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

    let data = resp.data.unwrap();

    println!("detected_issues ({}):", data.data.detected_issues.len());
    for s in &data.data.detected_issues {
        println!("  {s}");
    }
    println!();
    println!("proposed_fixes ({}):", data.data.proposed_fixes.len());
    for f in &data.data.proposed_fixes {
        println!("  [{}] {}", f.id, f.title);
    }
    println!();
    if apply {
        println!("applied ({}):", data.data.applied_fixes.len());
        for s in &data.data.applied_fixes {
            println!("  {s}");
        }
        println!("skipped ({}):", data.data.skipped_fixes.len());
        for s in &data.data.skipped_fixes {
            println!("  {s}");
        }
        if !data.data.failed_fixes.is_empty() {
            println!("FAILED ({}):", data.data.failed_fixes.len());
            for s in &data.data.failed_fixes {
                println!("  {s}");
            }
        }
    }
    println!();
    let errors: Vec<_> = data
        .data
        .warnings
        .iter()
        .filter(|w| w.level == "error")
        .collect();
    if !errors.is_empty() {
        println!("warnings/errors ({}):", errors.len());
        for w in &errors {
            println!("  [{}] {}", w.code, w.message);
        }
    } else if apply {
        println!("no error-level warnings after repair");
    }
}
