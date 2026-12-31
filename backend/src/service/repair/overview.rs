//! What the detect phase found, as the health card's findings: each fix's
//! symptom line (`Symptom`) with its count, and what no fix covers.

use super::run::DetectedRepairs;
use super::*;
use crate::i18n::tr;
use crate::service::diagnostics::{Findings, Symptom};

/// The symptom a fix fixes. None for bookkeeping (never a finding; an
/// unknown header compatibility value is the check's own finding) and for
/// the strict parity merge, whose findings the check's playlist comparison
/// words (a missing database aside, see `detected_findings`).
pub(super) fn fix_symptom(fix_id: &str) -> Option<Symptom> {
    Some(match fix_id {
        PDB_TRUNCATED_TABLE_CHAIN_FIX_ID
        | PDB_TORN_GROWTH_PAGES_FIX_ID
        | PDB_DAMAGED_PAGE_HEADERS_FIX_ID
        | DAMAGED_TRACK_ROWS_FIX_ID
        | REBUILD_DAMAGED_TRACK_ROWS_FIX_ID
        | DAMAGED_PLAYLISTS_FIX_ID
        | PDB_INCONSISTENT_FOOTERS_FIX_ID
        | PDB_EC_CONFLICT_FIX_ID
        | PDB_STRING_ALIGNMENT_FIX_ID => Symptom::Damage,
        PDB_EMPTY_DUPLICATE_PLAYLISTS_FIX_ID | PDB_TRACK_ROWS_FIX_ID => Symptom::DuplicateEntries,
        PDB_T19_TEMPLATE_STATE_FIX_ID => Symptom::TrackCount,
        PDB_ARTIST_NAME_LAYOUT_FIX_ID => Symptom::MissingText,
        SYNC_HISTORY_FIX_ID => Symptom::History,
        RELINK_MOVED_AUDIO_FIX_ID => Symptom::MovedAudio,
        UNINDEXED_AUDIO_PLAYLIST_FIX_ID => Symptom::UnlistedAudio,
        DUPLICATE_AUDIO_COPIES_FIX_ID => Symptom::DuplicateAudio,
        REMOVE_MISSING_AUDIO_REFERENCES_FIX_ID => Symptom::MissingAudio,
        STRAY_TRACKS_FIX_ID => Symptom::TracksMissing,
        EMPTY_ANALYSIS_FILES_FIX_ID => Symptom::EmptyAnalysis,
        UPDATE_APP_ANALYSIS_FIX_ID => Symptom::WrongAnalysis,
        BPM_KEY_MISMATCH_FIX_ID => Symptom::BpmKey,
        _ => return None,
    })
}

/// The count in a fix's symptom line, from what the detect phase found.
fn fix_count(fix_id: &str, found: &DetectedRepairs) -> usize {
    match fix_id {
        PDB_EMPTY_DUPLICATE_PLAYLISTS_FIX_ID => found.pdb_empty_duplicate_playlists.len(),
        PDB_TRACK_ROWS_FIX_ID => found.pdb_track_row_repair.affected_tracks,
        PDB_ARTIST_NAME_LAYOUT_FIX_ID => found.pdb_misaligned.artists.len(),
        SYNC_HISTORY_FIX_ID => (found.history_sync.pdb.len() + found.history_sync.edb.len()).max(1),
        RELINK_MOVED_AUDIO_FIX_ID => found.moved_audio_relinks.len(),
        UNINDEXED_AUDIO_PLAYLIST_FIX_ID => found.unindexed_audio_files.len(),
        DUPLICATE_AUDIO_COPIES_FIX_ID => found.duplicate_audio_copies.len(),
        REMOVE_MISSING_AUDIO_REFERENCES_FIX_ID => found.missing_audio_paths.len(),
        // Only the strays the other database lacks: the ones Check files
        // counts as missing on some players.
        STRAY_TRACKS_FIX_ID => found.stray_tracks.one_database,
        EMPTY_ANALYSIS_FILES_FIX_ID => found.empty_analysis_paths.len(),
        UPDATE_APP_ANALYSIS_FIX_ID => found.app_bundle_updates,
        BPM_KEY_MISMATCH_FIX_ID => found.bpm_key_mismatches.len(),
        _ => 0,
    }
}

/// Each found fix's symptom, and what no fix covers as instructions.
pub(super) fn detected_findings(
    found: &DetectedRepairs,
    fixes: &[RepairFixProposal],
    unsupported: &[RepairUnsupportedItem],
) -> Findings {
    let mut findings = Findings::default();
    for fix in fixes {
        if fix.id == STRICT_PARITY_UPGRADE_FIX_ID && found.missing_database.is_some() {
            findings.add(Symptom::DatabaseMissing, 0);
        } else if let Some(symptom) = fix_symptom(&fix.id) {
            findings.add(symptom, fix_count(&fix.id, found));
        }
    }
    // The drive layout is the check's own finding, worded there.
    let drive_layout = tr::repair_unsupported_drive_layout().render();
    for item in unsupported.iter().filter(|item| item.issue != drive_layout) {
        findings.attention(format!("{}. {}", item.issue, item.reason));
    }
    findings
}
