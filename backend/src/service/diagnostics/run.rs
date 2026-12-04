//! The USB check: what USB select runs. It reads the staged databases, the
//! drive layout and the Engine DJ library, never the audio or analysis
//! files (Check files does, `service::repair`).

use super::*;
use crate::i18n::tr;
use crate::service::usb::staging::{UsbDatabases, UsbDatabasesExt};

/// The check's progress steps, one per stage: finding the stick, then its
/// five numbered parts. It reports `(step, CHECK_STEPS)`.
pub(crate) const CHECK_STEPS: usize = 6;

impl BackendService {
    pub fn run_usb_diagnostics(
        &self,
        req: RunUsbDiagnosticsRequest,
    ) -> BackendResult<RunUsbDiagnosticsData> {
        self.run_usb_diagnostics_with_progress(req, |_, _, _| {})
    }

    pub fn run_usb_diagnostics_with_progress<F>(
        &self,
        req: RunUsbDiagnosticsRequest,
        on_progress: F,
    ) -> BackendResult<RunUsbDiagnosticsData>
    where
        F: crate::progress::ProgressFn,
    {
        self.run_usb_diagnostics_with_progress_impl(req, None, None, on_progress)
            .map(|(data, _)| data)
    }

    /// Same as `run_usb_diagnostics_with_progress`, but lets a caller that
    /// already has an open eDB connection and/or a locally-staged PDB path
    /// (e.g. `repair_usb_diagnostics_with_progress`, which runs this as a
    /// baseline alongside its own eDB/PDB reads) share them instead of each
    /// paying the USB stat/copy/key-negotiation cost separately. Passing
    /// `None` for either opens/stages it internally exactly as before. The
    /// PDB's parse comes from `parsed_staged_pdb`, so a caller that reads the
    /// same staged PDB afterwards gets the same parse. Also returns the
    /// findings, for Check files and the repair to add theirs to.
    pub(crate) fn run_usb_diagnostics_with_progress_impl<F>(
        &self,
        req: RunUsbDiagnosticsRequest,
        edb_conn: Option<&rusqlite::Connection>,
        staged_pdb_path: Option<&std::path::Path>,
        mut on_progress: F,
    ) -> BackendResult<(RunUsbDiagnosticsData, Findings)>
    where
        F: crate::progress::ProgressFn,
    {
        const SLOW_USB_STAGE_MS: u128 = 3_000;
        let start = std::time::Instant::now();
        let mut stage_started = std::time::Instant::now();
        let mut note_stage = |name: &str| {
            crate::service::usb::log_stage_timing(
                "usb-diagnostics",
                name,
                &mut stage_started,
                SLOW_USB_STAGE_MS,
            );
        };
        on_progress(0, CHECK_STEPS, &tr::usb_progress_resolving_root().render());
        let usb_root = resolve_usb_root(req.usb_root.as_deref())?;
        let mut raw_warnings = Vec::<WarningEntry>::new();
        logging::debug(
            "usb-diagnostics",
            format!("USB root: {}", usb_root.display()),
        );
        note_stage("resolve usb root");

        // A stick without a PDB checks the path it would have.
        let pdb_path = match staged_pdb_path {
            Some(p) => p.to_path_buf(),
            None => UsbDatabases::present(&usb_root)?
                .pdb()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| crate::service::usb::vendor_compat::vendor_pdb_path(&usb_root)),
        };

        // --- 1. PDB Integrity ---
        on_progress(
            1,
            CHECK_STEPS,
            &tr::diagnostics_progress_checking_pdb_integrity().render(),
        );
        let (mut pdb_integrity, staged_parse) =
            diagnose_pdb_integrity(&pdb_path, |path| self.parsed_staged_pdb(path));
        let parsed_pdb: Option<&crate::pdb_reader::ParsedPdb> =
            staged_parse.as_deref().map(|staged| &*staged.parsed);
        let edb_path = vendor_edb_path(&usb_root);
        let has_pdb = pdb_path.exists();
        let has_edb = edb_path.exists();
        if !has_pdb && has_edb {
            // Like a missing eDB: players reading the other database still work,
            // and the repair builds this one from it.
            for check in &mut pdb_integrity.checks {
                check.status = DiagStatus::Warn;
            }
            pdb_integrity.status = DiagStatus::Warn;
        }
        note_stage("pdb integrity");

        // --- 2. DB Access ---
        on_progress(
            2,
            CHECK_STEPS,
            &tr::diagnostics_progress_checking_database_access().render(),
        );
        let mut edb_open_warnings = Vec::<WarningEntry>::new();
        let owned_edb_conn: Option<rusqlite::Connection> = if edb_conn.is_some() {
            None
        } else if has_edb {
            open_edb_from_usb_root(&usb_root, &mut edb_open_warnings)
        } else {
            None
        };
        let conn: Option<&rusqlite::Connection> = edb_conn.or(owned_edb_conn.as_ref());
        let mut edb_access = diagnose_edb_access(&edb_path, conn);
        raw_warnings.append(&mut edb_open_warnings);
        let edb_library = conn.and_then(|c| self.staged_edb(&usb_root, Some(c), &mut raw_warnings));
        let edb_playlist_tracks = edb_library
            .as_deref()
            .and_then(crate::edb::EdbLibrary::playlists_or_none)
            .map(|m| {
                m.iter()
                    .map(|(name, playlist)| (name.clone(), playlist.tracks.clone()))
                    .collect::<HashMap<_, _>>()
            });
        // Without a PDB, the library checks below read the eDB's tracks,
        // playlists and analysis references instead.
        let edb_catalog = if has_pdb {
            None
        } else {
            conn.and_then(|c| crate::edb::edb_as_parsed_pdb(c).ok())
        };
        let catalog = parsed_pdb.or(edb_catalog.as_ref());

        // eDB history counts
        {
            let (edb_h, edb_hc) = if let Some(conn) = conn {
                let h = if table_exists(conn, "history") {
                    conn.query_row("SELECT COUNT(*) FROM history", [], |r| r.get::<_, i64>(0))
                        .unwrap_or(0)
                        .max(0) as usize
                } else {
                    0
                };
                let hc = if table_exists(conn, "history_content") {
                    conn.query_row("SELECT COUNT(*) FROM history_content", [], |r| {
                        r.get::<_, i64>(0)
                    })
                    .unwrap_or(0)
                    .max(0) as usize
                } else {
                    0
                };
                (h, hc)
            } else {
                (0, 0)
            };
            let detail = if edb_h > 0 || edb_hc > 0 {
                tr::diagnostics_check_edb_history_counts(edb_h, edb_hc)
            } else {
                tr::diagnostics_check_history_empty()
            };
            edb_access.checks.push(DiagCheck::new(
                tr::diagnostics_check_edb_history(),
                DiagStatus::Pass,
                detail,
            ));
        }

        note_stage("db access");

        // --- 3. Contents Integrity ---
        on_progress(
            3,
            CHECK_STEPS,
            &tr::diagnostics_progress_checking_contents_integrity().render(),
        );
        let pdb_indexed_paths = parsed_pdb
            .map(|parsed| {
                parsed
                    .tracks
                    .iter()
                    .map(|t| audio_path_key(&t.track_file_path))
                    .filter(|p| !p.is_empty())
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default();
        let edb_indexed_paths = conn
            .map(|c| {
                collect_edb_audio_paths(c)
                    .iter()
                    .map(|p| audio_path_key(p))
                    .filter(|p| !p.is_empty())
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default();

        // Played tracks one database lacks are paths the two disagree on
        // like any other; the history sync copies them, so they are named
        // in the detail (the same detector as the fix).
        let played_tracks_one_db = match (parsed_pdb, conn) {
            (Some(parsed), Some(conn)) => {
                crate::service::usb::history::unshared_played_tracks(parsed, conn)
                    .map(|played| played.len())
                    .unwrap_or(0)
            }
            _ => 0,
        };
        let mut artist_layout_rows = 0usize;
        let mut bpm_key_mismatches = 0usize;
        let mut shared_analysis_tracks = 0usize;
        let pdb_only_count = pdb_indexed_paths.difference(&edb_indexed_paths).count();
        let edb_only_count = edb_indexed_paths.difference(&pdb_indexed_paths).count();
        let mut contents_integrity = diagnose_contents_integrity_db_only(
            has_pdb.then_some(pdb_indexed_paths.len()),
            has_edb.then_some(edb_indexed_paths.len()),
            pdb_only_count,
            edb_only_count,
            played_tracks_one_db,
        );

        // String alignment: a track/album row whose UTF-16 string slot isn't 4-byte aligned
        // freezes/comm-errors CDJ hardware while browsing (see `detect_pdb_string_misalignment`
        // for the full MIPS-alignment explanation). `dump_pdb_anomalies`-style checks only look
        // at page/table shape, so this is otherwise invisible on read.
        if has_pdb {
            let (artist_layout, misaligned): (Vec<_>, Vec<_>) =
                crate::service::repair::detect_pdb_string_misalignment(
                    &std::fs::read(&pdb_path).unwrap_or_default(),
                )
                .into_iter()
                .partition(|m| m.slot_label == "ascii_name_offset");
            let status = if misaligned.is_empty() {
                DiagStatus::Pass
            } else {
                DiagStatus::Fail
            };
            let detail = if misaligned.is_empty() {
                tr::diagnostics_check_string_alignment_ok()
            } else {
                tr::diagnostics_check_string_alignment_misaligned(misaligned.len())
            };
            // The window says how many; the Event Log names each row.
            for m in &misaligned {
                raw_warnings.push(logging::log_text(
                    Level::Warn,
                    "usb-diagnostics",
                    "usb.diagnostics.pdb-string-misalignment",
                    &tr::diagnostics_warning_string_misalignment(format!(
                        "{} #{} ({})",
                        table_type_label(m.table_type),
                        m.id,
                        m.slot_label
                    )),
                ));
            }
            let alignment_check =
                DiagCheck::new(tr::diagnostics_check_string_alignment(), status, detail);
            contents_integrity.checks.push(if misaligned.is_empty() {
                alignment_check
            } else {
                alignment_check.with_link("event-log")
            });

            // Artist rows with a short ASCII name at 12 instead of rekordbox's 10: CDJs read
            // them fine, but an Engine DJ player's own import of export.pdb shows no artist.
            artist_layout_rows = artist_layout.len();
            let (status, detail) = if artist_layout.is_empty() {
                (DiagStatus::Pass, tr::diagnostics_check_artist_layout_ok())
            } else {
                let detail = tr::diagnostics_check_artist_layout_moved(artist_layout.len());
                raw_warnings.push(logging::log_text(
                    Level::Warn,
                    "usb-diagnostics",
                    "usb.diagnostics.pdb-artist-name-layout",
                    &detail,
                ));
                (DiagStatus::Warn, detail)
            };
            contents_integrity.checks.push(DiagCheck::new(
                tr::diagnostics_check_artist_layout(),
                status,
                detail,
            ));
            contents_integrity.status = DiagStatus::worst_of(
                &contents_integrity
                    .checks
                    .iter()
                    .map(|c| &c.status)
                    .collect::<Vec<_>>(),
            );
        }
        note_stage("contents integrity");

        // --- 4. Analysis Integrity ---
        on_progress(
            4,
            CHECK_STEPS,
            &tr::diagnostics_progress_checking_analysis_references().render(),
        );
        let edb_content_rows = conn.and_then(|c| {
            c.query_row("SELECT COUNT(*) FROM content", [], |r| r.get::<_, i64>(0))
                .ok()
                .map(|n| n.max(0) as usize)
        });
        let mut analysis_integrity = diagnose_analysis_integrity(
            has_pdb.then_some(parsed_pdb),
            has_edb.then_some(edb_playlist_tracks.as_ref()),
            edb_content_rows,
        );
        if let Some(parsed) = parsed_pdb {
            // Database-only: the ANLZ beat grids are compared by the repair
            // preview, which scans the analysis files anyway.
            let mismatches = detect_bpm_key_mismatches(&usb_root, parsed, conn, false, None);
            bpm_key_mismatches = mismatches.len();
            let (status, detail) = if mismatches.is_empty() {
                (DiagStatus::Pass, tr::diagnostics_check_bpm_key_ok())
            } else {
                (
                    DiagStatus::Warn,
                    tr::diagnostics_check_bpm_key_mismatch(mismatches.len()),
                )
            };
            // The window says how many; the Event Log names each track.
            for m in &mismatches {
                raw_warnings.push(logging::log_text(
                    Level::Warn,
                    "usb-diagnostics",
                    "usb.diagnostics.bpm-key-mismatch",
                    &tr::diagnostics_warning_bpm_key_mismatch(&m.track_path),
                ));
            }
            let bpm_key_check = DiagCheck::new(tr::diagnostics_check_bpm_key(), status, detail);
            analysis_integrity.checks.push(if mismatches.is_empty() {
                bpm_key_check
            } else {
                bpm_key_check.with_link("event-log")
            });
            note_stage("BPM/key check");
        }
        if let Some(parsed) = catalog {
            // Database-only, like the BPM check: track rows naming the same
            // bundle. The repair preview also reads each bundle's PPTH.
            let shared = scan_analysis_ownership(&usb_root, parsed, None, false).shared;
            let shared_tracks = shared.iter().map(|b| b.track_ids.len()).sum::<usize>();
            shared_analysis_tracks = shared_tracks;
            for bundle in &shared {
                let tracks = bundle
                    .track_ids
                    .iter()
                    .filter_map(|id| parsed.tracks.iter().find(|t| t.id == *id))
                    .map(|t| t.track_file_path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let dat = bundle
                    .dat
                    .strip_prefix(&usb_root)
                    .unwrap_or(&bundle.dat)
                    .to_string_lossy()
                    .replace('\\', "/");
                raw_warnings.push(logging::log_text(
                    Level::Warn,
                    "usb-diagnostics",
                    "usb.diagnostics.shared-analysis",
                    &tr::diagnostics_warning_shared_analysis(format!("/{dat}"), tracks),
                ));
            }
            let shared_check = if shared.is_empty() {
                DiagCheck::new(
                    tr::diagnostics_check_shared_analysis(),
                    DiagStatus::Pass,
                    tr::diagnostics_check_shared_analysis_ok(),
                )
            } else {
                DiagCheck::new(
                    tr::diagnostics_check_shared_analysis(),
                    DiagStatus::Warn,
                    tr::diagnostics_check_shared_analysis_shared(shared_tracks, shared.len()),
                )
                .with_link("event-log")
            };
            analysis_integrity.checks.push(shared_check);
            note_stage("shared analysis check");
            analysis_integrity.status = DiagStatus::worst_of(
                &analysis_integrity
                    .checks
                    .iter()
                    .map(|c| &c.status)
                    .collect::<Vec<_>>(),
            );
        }
        note_stage("analysis integrity");

        // --- 5. Playlists: the two databases compared ---
        on_progress(
            5,
            CHECK_STEPS,
            &tr::diagnostics_progress_comparing_playlist_sources().render(),
        );
        // Only with both databases: one alone has nothing to compare, and the
        // missing one is its own finding. An eDB without playlists compares
        // as one: the PDB's playlists are missing from it.
        let edb_playlists = edb_library
            .as_deref()
            .filter(|_| has_pdb)
            .map(|library| library.resolved_playlists(&usb_root));
        let mut rating_colour_mismatches = 0usize;
        let (playlist_resolution, playlist_details, folders_one_db) = match catalog {
            None => (
                DiagSection {
                    key: "",
                    title: "Playlists".to_string(),
                    status: DiagStatus::Fail,
                    checks: vec![DiagCheck::new(
                        tr::diagnostics_check_playlist_data(),
                        DiagStatus::Fail,
                        tr::diagnostics_check_no_pdb_data(),
                    )],
                    counts: None,
                },
                Vec::new(),
                Vec::new(),
            ),
            Some(parsed) => {
                let no_playlists = HashMap::new();
                let (edb_map, rating_colour, field_notes) = match (edb_playlists.as_ref(), conn) {
                    (Some(playlists), Some(conn)) => (
                        playlists,
                        compare_rating_colour(conn, parsed, playlists),
                        compare_note_fields(conn, parsed, playlists),
                    ),
                    _ => (
                        &no_playlists,
                        RatingColourParity::default(),
                        FieldNoteParity::default(),
                    ),
                };
                let (mut checks, _, mut details, _) =
                    build_usb_parity_comparison(parsed, edb_map, &rating_colour, &field_notes);
                let mut folders = Vec::new();
                if edb_playlists.is_none() {
                    // Resolution alone: a PDB-only check.
                    checks = playlist_resolution_checks(&details);
                    for detail in &mut details {
                        detail.status = if detail.resolved_pdb_entries < detail.pdb_entries {
                            DiagStatus::Fail
                        } else {
                            DiagStatus::Pass
                        };
                    }
                } else if let Some(conn) = conn {
                    match crate::edb::read_edb_playlist_tree(conn) {
                        Ok(edb_tree) => {
                            folders = folders_in_one_database(&parsed.playlist_tree, &edb_tree);
                        }
                        Err(err) => logging::debug(
                            "usb-diagnostics",
                            format!("eDB playlist tree unreadable, folders not compared: {err:?}"),
                        ),
                    }
                    // After the playlist identity line.
                    checks.insert(1.min(checks.len()), folder_parity_check(&folders));
                }
                rating_colour_mismatches = rating_colour.mismatched_tracks;
                let status =
                    DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>());
                (
                    DiagSection {
                        key: "",
                        title: "Playlists".to_string(),
                        status,
                        checks,
                        counts: None,
                    },
                    details,
                    folders,
                )
            }
        };
        raw_warnings.extend(playlist_comparison_warnings(
            &playlist_details,
            edb_playlists.is_some(),
        ));
        raw_warnings.extend(folder_parity_warnings(&folders_one_db));
        note_stage("compare playlists");

        let engine_library_section = Some(self.engine_library_section(&usb_root));
        let drive_section = drive_layout_section(&usb_root, &mut raw_warnings);

        let cdj_counter_snapshot = parsed_pdb.and_then(|parsed| {
            compute_player_counter_snapshot(
                &pdb_path,
                parsed,
                crate::service::export_helpers::edb_t19_property(&usb_root).as_ref(),
            )
        });
        let cdj_counter_section = cdj_counter_snapshot
            .as_ref()
            .map(player_counter_snapshot_section);

        let findings = check_findings(&CheckFacts {
            has_pdb,
            has_edb,
            drive: drive_section.as_ref(),
            engine: engine_library_section.as_ref(),
            stages: [
                &pdb_integrity,
                &edb_access,
                &contents_integrity,
                &analysis_integrity,
                &playlist_resolution,
            ],
            playlist_details: &playlist_details,
            compared: edb_playlists.is_some(),
            folders_one_db: folders_one_db.len(),
            tracks_one_db: pdb_only_count + if has_pdb { edb_only_count } else { 0 },
            artist_layout_rows,
            bpm_key_mismatches,
            shared_analysis_tracks,
            tracks_without_analysis: parsed_pdb.map_or(0, |parsed| {
                parsed
                    .tracks
                    .iter()
                    .filter(|t| normalize_analysis_path_for_identity(&t.anlz_path).is_empty())
                    .count()
            }),
            rating_colour_mismatches,
        });

        let mut display_sources: Vec<_> =
            drive_section.iter().map(|s| (s, DISPLAY_DRIVE)).collect();
        display_sources.extend([
            (&pdb_integrity, DISPLAY_PDB),
            (&playlist_resolution, DISPLAY_PLAYLISTS),
            (&analysis_integrity, DISPLAY_ANALYSIS),
            (&edb_access, DISPLAY_EDB),
            (&contents_integrity, DISPLAY_EDB),
        ]);
        display_sources.extend(engine_library_section.iter().map(|s| (s, DISPLAY_ENGINE)));
        display_sources.extend(cdj_counter_section.iter().map(|s| (s, DISPLAY_LOW_LEVEL)));
        let section_groups = regroup_sections(&DISPLAY_LAYOUT, &display_sources);
        let sections_status = DiagStatus::worst_of(&[
            drive_section
                .as_ref()
                .map_or(&DiagStatus::Pass, |section| &section.status),
            &pdb_integrity.status,
            &edb_access.status,
            &contents_integrity.status,
            &analysis_integrity.status,
            &playlist_resolution.status,
            engine_library_section
                .as_ref()
                .map_or(&DiagStatus::Pass, |section| &section.status),
        ]);
        self.record_order_edit_gate(&usb_root, findings.needs_parity_repair());
        let mut data = usb_check_data(
            UsbCheckParts {
                section_groups,
                pdb_integrity,
                edb_access,
                contents_integrity,
                analysis_integrity,
                playlist_resolution,
                playlist_details,
                cdj_counter_snapshot,
                cdj_counter_section,
                engine_library_section,
                warnings: raw_warnings,
            },
            sections_status,
            &findings,
            start.elapsed().as_millis() as u64,
        );
        data.order_edit_blocked_text = self.usb_order_edit_blocked_text(&usb_root);
        Ok((data, findings))
    }
}
