//! eDB access, Contents, BPM/key, beat grid, analysis and playlist checks.

use super::*;
use crate::i18n::tr;

pub(crate) fn diagnose_edb_access(
    edb_path: &std::path::Path,
    conn: Option<&rusqlite::Connection>,
) -> DiagSection {
    let mut checks = Vec::new();

    if !edb_path.exists() {
        checks.push(DiagCheck::new(
            tr::diagnostics_check_edb(),
            DiagStatus::Warn,
            tr::diagnostics_check_edb_missing(),
        ));
    } else {
        // How it was opened, or why it couldn't be, is in the Event Log (`open_edb`'s warnings).
        let (status, detail) = if conn.is_some() {
            (DiagStatus::Pass, tr::diagnostics_check_edb_opened())
        } else {
            (DiagStatus::Fail, tr::diagnostics_check_edb_unable())
        };
        checks.push(DiagCheck::new(tr::diagnostics_check_edb(), status, detail));
    }

    let status = DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>());
    DiagSection {
        key: "",
        title: "Database Access".to_string(),
        status,
        checks,
        counts: None,
    }
}

#[cfg(test)]
pub(crate) fn diagnose_contents_integrity(
    contents_count: usize,
    indexed_count: usize,
) -> DiagSection {
    let mut checks = Vec::new();

    // Test-only, so its text stays English.
    checks.push(DiagCheck::named(
        "Audio files".to_string(),
        DiagStatus::Pass,
        format!("{contents_count} audio files found"),
    ));

    checks.push(DiagCheck::named(
        "Indexed tracks".to_string(),
        DiagStatus::Pass,
        format!(
            "{} in PDB/eDB",
            counted(indexed_count, "indexed track path", "indexed track paths")
        ),
    ));

    let mismatch = contents_count as i64 - indexed_count as i64;
    let mismatch_status = if mismatch == 0 {
        DiagStatus::Pass
    } else if mismatch < 0 && mismatch.unsigned_abs() > 5 {
        DiagStatus::Fail
    } else {
        DiagStatus::Warn
    };
    checks.push(DiagCheck::named(
        "Count match".to_string(),
        mismatch_status,
        if mismatch == 0 {
            "Exact match".to_string()
        } else if mismatch > 0 {
            format!("{mismatch} audio files not playlist-referenced in PDB/eDB")
        } else {
            format!(
                "{} DB entries have no matching audio file",
                mismatch.unsigned_abs()
            )
        },
    ));

    let status = DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>());
    DiagSection {
        key: "",
        title: "Contents Integrity".to_string(),
        status,
        checks,
        counts: Some(DiagCountsSummary {
            contents_count,
            indexed_count,
            mismatch_count: mismatch,
        }),
    }
}

/// A database the stick doesn't have is `None`: no count for it, and no
/// agreement check, since there is nothing to compare.
pub(crate) fn diagnose_contents_integrity_db_only(
    pdb_indexed_count: Option<usize>,
    edb_indexed_count: Option<usize>,
    pdb_only_count: usize,
    edb_only_count: usize,
    played_tracks_one_db: usize,
) -> DiagSection {
    let mut checks = Vec::new();

    if let Some(count) = pdb_indexed_count {
        checks.push(DiagCheck::new(
            tr::diagnostics_check_pdb_paths(),
            DiagStatus::Pass,
            tr::diagnostics_check_paths_count(count),
        ));
    }
    if let Some(count) = edb_indexed_count {
        checks.push(DiagCheck::new(
            tr::diagnostics_check_edb_paths(),
            DiagStatus::Pass,
            tr::diagnostics_check_paths_count(count),
        ));
    }
    let (Some(pdb_indexed_count), Some(edb_indexed_count)) = (pdb_indexed_count, edb_indexed_count)
    else {
        let status = DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>());
        return DiagSection {
            key: "",
            title: "Contents Integrity".to_string(),
            status,
            checks,
            counts: Some(DiagCountsSummary {
                contents_count: pdb_indexed_count.unwrap_or(0),
                indexed_count: edb_indexed_count.unwrap_or(0),
                mismatch_count: 0,
            }),
        };
    };

    let disagreement_status = if pdb_only_count == 0 && edb_only_count == 0 {
        DiagStatus::Pass
    } else {
        DiagStatus::Warn
    };
    let parts: Vec<crate::i18n::Text> = [
        (
            pdb_only_count,
            tr::diagnostics_check_path_agreement_pdb_only as fn(usize) -> _,
        ),
        (
            edb_only_count,
            tr::diagnostics_check_path_agreement_edb_only,
        ),
        (
            played_tracks_one_db,
            tr::diagnostics_check_path_agreement_played_tracks,
        ),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, text)| text(count))
    .collect();
    let disagreement_detail = if parts.is_empty() {
        tr::diagnostics_check_path_agreement_agree().render()
    } else {
        super::pdb_integrity::join_rendered(&parts, "; ")
    };
    let agreement = DiagCheck::new(
        tr::diagnostics_check_path_agreement(),
        disagreement_status,
        disagreement_detail,
    );
    checks.push(agreement);

    let status = DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>());
    DiagSection {
        key: "",
        title: "Contents Integrity".to_string(),
        status,
        checks,
        counts: Some(DiagCountsSummary {
            contents_count: pdb_indexed_count,
            indexed_count: edb_indexed_count,
            mismatch_count: pdb_only_count as i64 - edb_only_count as i64,
        }),
    }
}

/// An audio file whose rows disagree on BPM or key, with what every row of
/// it gets. A stick exported from several rekordbox libraries has a row per
/// library for one file, in the PDB and the eDB alike; the newest of them
/// carries the newest data: the eDB row with the highest `content_id` when
/// the eDB has the file, else the PDB row with the highest id. The key is
/// the newest row's (the next newest with one, when it has none). The BPM is
/// the beat-grid tempo of the newest row's analysis file (`.DAT`, else
/// `.EXT`), else the newest row's BPM likewise. Analysis files are never
/// changed.
#[derive(Debug, Clone)]
pub(crate) struct BpmKeyMismatch {
    pub track_path: String,
    /// Tempo (x100) every row gets.
    pub tempo_x100: Option<u32>,
    /// Key every row gets.
    pub key: Option<String>,
    /// PDB rows that differ: (track id, tempo differs, key differs).
    pub pdb_rows: Vec<(u32, bool, bool)>,
    /// eDB rows that differ: (content id, BPM differs, key differs).
    pub edb_rows: Vec<(i64, bool, bool)>,
    /// What each row and the analysis file hold, for the Event Log: data,
    /// not translated.
    pub values: String,
}

/// One eDB `content` row's BPM, key and analysis file.
struct EdbBpmKeyRow {
    content_id: i64,
    bpmx100: Option<i64>,
    key: Option<String>,
    analysis_path: Option<String>,
}

/// The beat-grid tempo (x100) of the bundle at `dat`: the `.DAT`'s, else
/// the `.EXT`'s. Only the beat-grid chunks are read.
fn bundle_grid_tempo(dat: &std::path::Path) -> Option<u32> {
    [dat.to_path_buf(), dat.with_extension("EXT")]
        .iter()
        .find_map(|p| {
            crate::service::anlz::read_anlz_chunks(p, &[*b"PQTZ", *b"PQT2"])
                .and_then(|bytes| crate::service::anlz::read_beatgrid_tempo_from_anlz(&bytes))
        })
        .map(u32::from)
        .filter(|t| *t > 0)
}

/// Every audio file the PDB lists whose PDB rows, eDB rows (when an eDB
/// connection is given) and -- only with `scan_anlz` -- newest analysis
/// file disagree on BPM or key; see [`BpmKeyMismatch`] for what wins.
/// `scan_anlz` reads the analysis files off the stick, so the automatic USB
/// diagnosis (a database-only check) leaves it off and only the repair flow,
/// which scans analysis files anyway, turns it on; without it the BPM is the
/// newest row's. Key names match in any notation (`same_key_any_notation`:
/// `Db` == `C#`, `B` == `1B`): players show their own notation whatever the
/// database holds. An analysis file shared with another track
/// (`analysis_ownership`) isn't this file's to take a BPM from.
pub(crate) fn detect_bpm_key_mismatches(
    usb_root: &std::path::Path,
    parsed: &crate::pdb::reader::ParsedPdb,
    edb: Option<&rusqlite::Connection>,
    scan_anlz: bool,
    app_master_db_id: Option<u32>,
) -> Vec<BpmKeyMismatch> {
    use crate::service::key_notation::same_key_any_notation;
    let mut edb_by_path = HashMap::<String, Vec<EdbBpmKeyRow>>::new();
    if let Some(conn) = edb {
        let key_name = if table_exists(conn, "key") {
            "k.name"
        } else {
            "NULL"
        };
        let key_join = if table_exists(conn, "key") {
            r#"LEFT JOIN "key" k ON k.key_id = c.key_id"#
        } else {
            ""
        };
        let analysis = crate::edb::content_column_or_null(conn, "analysisDataFilePath");
        let sql = format!(
            "SELECT c.content_id, c.path, c.bpmx100, {key_name}, {analysis} FROM content c \
             {key_join} WHERE c.path IS NOT NULL"
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    EdbBpmKeyRow {
                        content_id: row.get(0)?,
                        bpmx100: row.get(2)?,
                        key: row.get(3)?,
                        analysis_path: row.get(4)?,
                    },
                ))
            })
        {
            for (path, row) in rows.filter_map(Result::ok) {
                edb_by_path.entry(path).or_default().push(row);
            }
        }
    }

    let non_owners = if scan_anlz {
        scan_analysis_ownership(usb_root, parsed, app_master_db_id, true).non_owner_track_ids()
    } else {
        HashSet::new()
    };
    let key_name = |row: &crate::pdb::reader::PdbTrackRow| {
        parsed
            .keys
            .get(&row.key_id)
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
    };
    let nonblank = |key: &Option<String>| {
        key.as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
    };
    let mut files =
        std::collections::BTreeMap::<&str, Vec<&crate::pdb::reader::PdbTrackRow>>::new();
    for track in &parsed.tracks {
        files
            .entry(track.track_file_path.as_str())
            .or_default()
            .push(track);
    }
    let mut out = Vec::new();
    for (path, mut pdb_rows) in files {
        // Newest first: eDB rows by content id, then PDB rows by id.
        pdb_rows.sort_by_key(|t| std::cmp::Reverse(t.id));
        let mut edb_rows = edb_by_path
            .get(path)
            .map(|rows| rows.iter().collect::<Vec<_>>())
            .unwrap_or_default();
        edb_rows.sort_by_key(|r| std::cmp::Reverse(r.content_id));

        let newest_bundle = edb_rows
            .first()
            .and_then(|r| r.analysis_path.clone())
            .or_else(|| pdb_rows.first().map(|t| t.anlz_path.clone()))
            .filter(|p| !p.trim().is_empty());
        let grid_tempo = newest_bundle
            .filter(|_| scan_anlz)
            .filter(|bundle| {
                // Not this file's when its PDB rows there are another's.
                !pdb_rows
                    .iter()
                    .any(|t| t.anlz_path == *bundle && non_owners.contains(&t.id))
            })
            .and_then(|bundle| crate::service::usb::root::resolve_usb_side_path(usb_root, &bundle))
            .and_then(|dat| bundle_grid_tempo(&dat));
        let tempo_x100 = grid_tempo.or_else(|| {
            edb_rows
                .iter()
                .filter_map(|r| r.bpmx100.and_then(|v| u32::try_from(v).ok()))
                .chain(pdb_rows.iter().map(|t| t.tempo_x100))
                .find(|t| *t > 0)
        });
        let key = edb_rows
            .iter()
            .find_map(|r| nonblank(&r.key))
            .or_else(|| pdb_rows.iter().find_map(|t| key_name(t)));

        let tempo_differs = |value: Option<u32>| tempo_x100.is_some_and(|t| value != Some(t));
        let key_differs = |value: Option<&str>| {
            key.as_deref()
                .is_some_and(|k| !value.is_some_and(|v| same_key_any_notation(k, v)))
        };
        let pdb_wrong = pdb_rows
            .iter()
            .map(|t| {
                (
                    t.id,
                    tempo_differs((t.tempo_x100 > 0).then_some(t.tempo_x100)),
                    key_differs(key_name(t).as_deref()),
                )
            })
            .filter(|(_, tempo, key)| *tempo || *key)
            .collect::<Vec<_>>();
        let edb_wrong = edb_rows
            .iter()
            .map(|r| {
                (
                    r.content_id,
                    tempo_differs(r.bpmx100.and_then(|v| u32::try_from(v).ok())),
                    key_differs(nonblank(&r.key).as_deref()),
                )
            })
            .filter(|(_, tempo, key)| *tempo || *key)
            .collect::<Vec<_>>();
        if pdb_wrong.is_empty() && edb_wrong.is_empty() {
            continue;
        }
        let bpm =
            |t: Option<u32>| t.map_or("-".to_string(), |t| format!("{:.2}", f64::from(t) / 100.0));
        let mut values = vec![format!(
            "set to {} / {}{}",
            bpm(tempo_x100),
            key.as_deref().unwrap_or("-"),
            if grid_tempo.is_some() {
                " (BPM from the analysis grid)"
            } else {
                ""
            }
        )];
        values.extend(pdb_rows.iter().map(|t| {
            format!(
                "PDB #{} {} / {}",
                t.id,
                bpm((t.tempo_x100 > 0).then_some(t.tempo_x100)),
                key_name(t).as_deref().unwrap_or("-")
            )
        }));
        values.extend(edb_rows.iter().map(|r| {
            format!(
                "eDB #{} {} / {}",
                r.content_id,
                bpm(r.bpmx100.and_then(|v| u32::try_from(v).ok())),
                nonblank(&r.key).as_deref().unwrap_or("-")
            )
        }));
        out.push(BpmKeyMismatch {
            track_path: path.to_string(),
            tempo_x100,
            key,
            pdb_rows: pdb_wrong,
            edb_rows: edb_wrong,
            values: values.join(", "),
        });
    }
    out
}

/// A track whose analysis bundle has a beat grid in the format older app
/// versions wrote (see [`detect_outdated_beat_grids`]).
#[derive(Debug, Clone)]
pub(crate) struct OutdatedBeatGrid {
    pub(crate) dat: std::path::PathBuf,
}

/// The tracks whose beat grid is in a format app versions before 0.3.7 wrote
/// and some players (e.g. the XDJ-AZ) reject. The repair's detector,
/// so Check files and Repair USB agree. Only tracks this app exported
/// can have one, and the stick's export log says which were last exported by
/// such a version (a record without `app_version`), so only those tracks'
/// `.DAT` files are read, and of those only the `PQTZ` chunk. Its misplaced
/// header is the mark: the `.EXT` `PQT2` without its checksum was fixed
/// earlier (0.3.7-rc.3) than the header (0.3.7), so every bundle with the old
/// `PQT2` has the old header too, and the repair rewrites both. When the log
/// can't be read, every track's bundle is checked. rekordbox-made bundles
/// never match. `None` when the stick has no export log: this app never
/// exported to it.
pub(crate) fn detect_outdated_beat_grids(
    usb_root: &std::path::Path,
    parsed: &crate::pdb::reader::ParsedPdb,
) -> Option<Vec<OutdatedBeatGrid>> {
    use crate::service::anlz::{has_misplaced_pqtz_header, read_anlz_chunks};

    // `None`: the log can't be read, so every track is a candidate.
    let candidates = match crate::service::export_log::load_export_log(usb_root) {
        Ok(Some(log)) => {
            Some(crate::service::export_log::fingerprints_last_exported_before_versioning(&log))
        }
        Ok(None) => return None,
        Err(_) => None,
    };
    let mut bundles = parsed
        .tracks
        .iter()
        .filter(|track| {
            candidates.as_ref().is_none_or(|candidates| {
                candidates.contains(&track_identity_key(&track.track_file_path, "", "", None))
            })
        })
        .filter_map(|track| {
            crate::service::usb::root::resolve_usb_side_path_lexical(usb_root, &track.anlz_path)
                .map(|dat| OutdatedBeatGrid { dat })
        })
        .collect::<Vec<_>>();
    // Folder by folder, not in PDB order: fewer seeks on a cold stick.
    bundles.sort_by(|a, b| a.dat.cmp(&b.dat));
    bundles.retain(|bundle| {
        read_anlz_chunks(&bundle.dat, &[*b"PQTZ"])
            .is_some_and(|dat| has_misplaced_pqtz_header(&dat))
    });
    Some(bundles)
}

/// `edb_content_rows` is the eDB's `content` row count when it could be read;
/// with no tracks there are no analysis refs to miss.
/// The outer `None` of `pdb` / `edb_playlist_tracks` means the stick has no
/// such database: its check is left out rather than failed.
pub(crate) fn diagnose_analysis_integrity(
    pdb: Option<Option<&crate::pdb::reader::ParsedPdb>>,
    edb_playlist_tracks: Option<Option<&HashMap<String, Vec<UsbTrack>>>>,
    edb_content_rows: Option<usize>,
) -> DiagSection {
    let mut checks = Vec::new();

    if let Some(Some(parsed)) = pdb {
        let total_tracks = parsed.tracks.len();
        let mut path_refs = HashSet::<String>::new();
        let mut tracks_with_ref = 0usize;
        for track in &parsed.tracks {
            let path = normalize_analysis_path_for_identity(&track.anlz_path);
            if path.is_empty() {
                continue;
            }
            tracks_with_ref += 1;
            path_refs.insert(path);
        }
        let missing = total_tracks.saturating_sub(tracks_with_ref);
        checks.push(DiagCheck::new(
            tr::diagnostics_check_pdb_analysis(),
            if missing == 0 {
                DiagStatus::Pass
            } else {
                DiagStatus::Warn
            },
            tr::diagnostics_check_pdb_analysis_detail(
                tracks_with_ref,
                total_tracks,
                path_refs.len(),
            ),
        ));
    } else if pdb.is_some() {
        checks.push(DiagCheck::new(
            tr::diagnostics_check_pdb_analysis(),
            DiagStatus::Fail,
            tr::diagnostics_check_no_pdb_data(),
        ));
    }

    if let Some(Some(edb_playlist_tracks)) = edb_playlist_tracks {
        let mut analysis_by_content_id = HashMap::<String, String>::new();
        let mut total_playlist_entries = 0usize;
        for tracks in edb_playlist_tracks.values() {
            total_playlist_entries += tracks.len();
            for track in tracks {
                let key = if track.id.trim().is_empty() {
                    track_identity_key(track.identity_path(), &track.title, &track.artist, None)
                } else {
                    track.id.clone()
                };
                analysis_by_content_id.entry(key).or_insert_with(|| {
                    normalize_analysis_path_for_identity(
                        track
                            .usb_analysis_path_raw
                            .as_deref()
                            .or(track.usb_analysis_path.as_deref())
                            .unwrap_or_default(),
                    )
                });
            }
        }
        let unique_content_rows = analysis_by_content_id.len();
        let refs = analysis_by_content_id
            .values()
            .filter(|path| !path.is_empty())
            .cloned()
            .collect::<Vec<_>>();
        let unique_refs = refs.iter().cloned().collect::<HashSet<_>>().len();
        let missing = unique_content_rows.saturating_sub(refs.len());
        checks.push(DiagCheck::new(
            tr::diagnostics_check_edb_analysis(),
            if missing == 0 {
                DiagStatus::Pass
            } else {
                DiagStatus::Warn
            },
            tr::diagnostics_check_edb_analysis_detail(
                refs.len(),
                unique_content_rows,
                unique_refs,
                total_playlist_entries,
            ),
        ));
    } else if edb_playlist_tracks.is_some() && edb_content_rows == Some(0) {
        checks.push(DiagCheck::new(
            tr::diagnostics_check_edb_analysis(),
            DiagStatus::Pass,
            tr::diagnostics_check_edb_analysis_no_tracks(),
        ));
    } else if edb_playlist_tracks.is_some() {
        checks.push(DiagCheck::new(
            tr::diagnostics_check_edb_analysis(),
            DiagStatus::Warn,
            tr::diagnostics_check_edb_analysis_no_data(),
        ));
    }

    let status = DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>());
    DiagSection {
        key: "",
        title: "Analysis Files".to_string(),
        status,
        checks,
        counts: None,
    }
}
