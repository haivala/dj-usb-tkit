use backend::commands::BackendCommands;
use backend::models::RunUsbDiagnosticsRequest;
use serde_json::json;
use std::env;
use std::path::PathBuf;

fn main() {
    let mut args = env::args().skip(1).collect::<Vec<_>>();
    if args.is_empty() {
        eprintln!("usage: run_usb_diagnostics <usb_root> [data_dir]");
        std::process::exit(2);
    }

    let usb_root = args.remove(0);
    let data_dir = args
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".tmp-diag-data"));

    let backend = match BackendCommands::new(&data_dir) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("failed to init backend: {err:?}");
            std::process::exit(1);
        }
    };

    let response = backend.run_usb_diagnostics_with_progress(
        RunUsbDiagnosticsRequest {
            usb_root: Some(usb_root),
            db_only: false,
        },
        |_, _, _| {},
    );

    if !response.ok {
        eprintln!("diagnostics failed: {:?}", response.error);
        std::process::exit(1);
    }

    let Some(data) = response.data else {
        eprintln!("diagnostics returned no data");
        std::process::exit(1);
    };

    fn section_json(s: &backend::models::DiagSection) -> serde_json::Value {
        json!({
            "status": s.status,
            "checks": s.checks.iter().map(|c| json!({
                "label": c.label,
                "status": c.status,
                "detail": c.detail,
            })).collect::<Vec<_>>(),
        })
    }

    let payload = json!({
        "overallStatus": data.data.overall_status,
        "warnings": data.data.warnings,
        "cdjCounterSnapshot": data.data.cdj_counter_snapshot,
        "playlistDetailCount": data.data.playlist_details.len(),
        "sections": {
            "pdbIntegrity": section_json(&data.data.pdb_integrity),
            "edbAccess": section_json(&data.data.edb_access),
            "contentsIntegrity": section_json(&data.data.contents_integrity),
            "analysisIntegrity": section_json(&data.data.analysis_integrity),
            "playlistResolution": section_json(&data.data.playlist_resolution),
            "cdjCounter": data.data.cdj_counter_section.as_ref().map(section_json),
        },
    });
    println!("{}", serde_json::to_string_pretty(&payload).unwrap());
}
