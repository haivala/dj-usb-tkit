//! The USB health card: findings turned into one headline, symptom lines in
//! the words of what the user notices at the player, and which buttons show.
//! The check, Check files and Repair USB all report through it, so a finding
//! reads the same wherever it shows.

use super::*;
use crate::i18n::{Text, tr};
use crate::models::{UsbHealthNote, UsbHealthSummary, UsbVerdict};
use std::collections::BTreeMap;

/// One kind of finding, in the order its line shows. Each is something
/// Repair USB fixes; what it can't fix goes to `Findings::attention`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Symptom {
    Damage,
    DatabaseMissing,
    PlaylistsMissing,
    FoldersMissing,
    PlaylistTracks,
    PlaylistOrder,
    PlaylistPosition,
    DuplicateEntries,
    TracksMissing,
    TrackCount,
    History,
    TrackDetails,
    BpmKey,
    MissingText,
    MissingAudio,
    MovedAudio,
    DuplicateAudio,
    UnlistedAudio,
    EmptyAnalysis,
    WrongAnalysis,
    Irregular,
}

impl Symptom {
    pub(crate) fn line(self, count: usize) -> Text {
        match self {
            Symptom::Damage => tr::usb_symptom_damage(),
            Symptom::DatabaseMissing => tr::usb_symptom_database_missing(),
            Symptom::PlaylistsMissing => tr::usb_symptom_playlists_missing(count),
            Symptom::FoldersMissing => tr::usb_symptom_folders_missing(count),
            Symptom::PlaylistTracks => tr::usb_symptom_playlist_tracks(count),
            Symptom::PlaylistOrder => tr::usb_symptom_playlist_order(count),
            Symptom::PlaylistPosition => tr::usb_symptom_playlist_position(count),
            Symptom::DuplicateEntries => tr::usb_symptom_duplicate_entries(count),
            Symptom::TracksMissing => tr::usb_symptom_tracks_missing(count),
            Symptom::TrackCount => tr::usb_symptom_track_count(),
            Symptom::History => tr::usb_symptom_history(count),
            Symptom::TrackDetails => tr::usb_symptom_track_details(count),
            Symptom::BpmKey => tr::usb_symptom_bpm_key(count),
            Symptom::MissingText => tr::usb_symptom_missing_text(count),
            Symptom::MissingAudio => tr::usb_symptom_missing_audio(count),
            Symptom::MovedAudio => tr::usb_symptom_moved_audio(count),
            Symptom::DuplicateAudio => tr::usb_symptom_duplicate_audio(count),
            Symptom::UnlistedAudio => tr::usb_symptom_unlisted_audio(count),
            Symptom::EmptyAnalysis => tr::usb_symptom_empty_analysis(count),
            Symptom::WrongAnalysis => tr::usb_symptom_wrong_analysis(count),
            Symptom::Irregular => tr::usb_symptom_irregular(),
        }
    }

    /// The two databases disagree: players see different libraries.
    fn splits_library(self) -> bool {
        matches!(
            self,
            Symptom::DatabaseMissing
                | Symptom::PlaylistsMissing
                | Symptom::FoldersMissing
                | Symptom::PlaylistTracks
                | Symptom::PlaylistOrder
                | Symptom::PlaylistPosition
                | Symptom::TracksMissing
                | Symptom::History
                | Symptom::TrackDetails
                | Symptom::BpmKey
        )
    }
}

/// What a check found, before it's worded.
#[derive(Debug, Default, Clone)]
pub(crate) struct Findings {
    symptoms: BTreeMap<Symptom, usize>,
    /// Rendered: some come from the repair's unsupported items.
    pub(crate) attention: Vec<String>,
    pub(crate) notes: Vec<UsbHealthNote>,
}

impl Findings {
    /// Adds a finding; the same kind found twice (by the check and by Check
    /// files) keeps the larger count. A count of 0 adds nothing, except for
    /// the kinds whose line has no count.
    pub(crate) fn add(&mut self, symptom: Symptom, count: usize) {
        let countless = matches!(
            symptom,
            Symptom::Damage | Symptom::DatabaseMissing | Symptom::TrackCount | Symptom::Irregular
        );
        if count == 0 && !countless {
            return;
        }
        let entry = self.symptoms.entry(symptom).or_default();
        *entry = (*entry).max(count);
    }

    /// Some players show the USB's playlists differently: what the strict
    /// parity merge of Repair USB fixes. An order edit can't be saved to
    /// both databases until it has run.
    pub(crate) fn needs_parity_repair(&self) -> bool {
        self.symptoms.keys().any(|symptom| {
            matches!(
                symptom,
                Symptom::DatabaseMissing
                    | Symptom::PlaylistsMissing
                    | Symptom::FoldersMissing
                    | Symptom::PlaylistTracks
                    | Symptom::PlaylistOrder
                    | Symptom::PlaylistPosition
                    | Symptom::DuplicateEntries
                    | Symptom::TracksMissing
            )
        })
    }

    /// The count of one kind of finding; 0 when not found.
    pub(crate) fn count(&self, symptom: Symptom) -> usize {
        self.symptoms.get(&symptom).copied().unwrap_or(0)
    }

    pub(crate) fn attention(&mut self, text: impl crate::i18n::IntoArg) {
        let text = crate::i18n::shown(text);
        if !self.attention.contains(&text) {
            self.attention.push(text);
        }
    }

    pub(crate) fn merge(&mut self, other: Findings) {
        for (symptom, count) in other.symptoms {
            self.add(symptom, count);
        }
        for text in other.attention {
            self.attention(text);
        }
        for note in other.notes {
            if !self.notes.iter().any(|n| n.text == note.text) {
                self.notes.push(note);
            }
        }
    }

    pub(crate) fn has_symptoms(&self) -> bool {
        !self.symptoms.is_empty()
    }

    pub(crate) fn symptoms(&self) -> impl Iterator<Item = (Symptom, usize)> + '_ {
        self.symptoms.iter().map(|(s, n)| (*s, *n))
    }
}

/// What a repair did, for the summary after it.
#[derive(Debug, Default, Clone)]
pub(crate) struct RepairReport {
    pub(crate) repaired: Vec<Text>,
    pub(crate) failed: Vec<Text>,
}

/// The health card for `findings`. `files_checked`: Check files' detectors
/// ran for this result.
pub(crate) fn usb_health_summary(
    findings: &Findings,
    files_checked: bool,
    repair: Option<&RepairReport>,
) -> UsbHealthSummary {
    let verdict = if !findings.attention.is_empty() {
        UsbVerdict::NeedsAttention
    } else if findings.has_symptoms() {
        UsbVerdict::NeedsRepair
    } else {
        UsbVerdict::Ready
    };
    let headline = match verdict {
        UsbVerdict::Ready => tr::usb_health_ready(),
        UsbVerdict::NeedsRepair => tr::usb_health_needs_repair(),
        UsbVerdict::NeedsAttention => tr::usb_health_needs_attention(),
    };
    let consequence = (verdict == UsbVerdict::NeedsRepair)
        .then(|| {
            if findings.symptoms.contains_key(&Symptom::Damage) {
                Some(tr::usb_health_consequence_damage())
            } else if findings.symptoms.keys().any(|s| s.splits_library()) {
                Some(tr::usb_health_consequence_library())
            } else {
                None
            }
        })
        .flatten();
    let show_repair = findings.has_symptoms();
    let (unchecked_text, unchecked_items) = if files_checked {
        (None, Vec::new())
    } else {
        let follow = if show_repair {
            tr::usb_health_unchecked_repair()
        } else {
            tr::usb_health_unchecked_ready()
        };
        (
            Some(format!(
                "{} {}",
                tr::usb_health_unchecked().render(),
                follow.render()
            )),
            [
                tr::usb_health_unchecked_audio(),
                tr::usb_health_unchecked_waveforms(),
                tr::usb_health_unchecked_bpm(),
            ]
            .iter()
            .map(Text::render)
            .collect(),
        )
    };
    UsbHealthSummary {
        verdict,
        headline: headline.render(),
        consequence: consequence.map(|t| t.render()),
        symptoms: findings
            .symptoms()
            .map(|(symptom, count)| symptom.line(count).render())
            .collect(),
        attention: findings.attention.clone(),
        notes: findings.notes.clone(),
        repaired: repair
            .map(|r| r.repaired.iter().map(Text::render).collect())
            .unwrap_or_default(),
        repair_failed: repair
            .map(|r| r.failed.iter().map(Text::render).collect())
            .unwrap_or_default(),
        show_repair,
        repair_hint: show_repair.then(|| tr::usb_health_repair_backup().render()),
        files_checked,
        unchecked_text,
        unchecked_items,
    }
}

/// What `check_findings` reads: the check's sections and the counts behind
/// their detail text.
pub(super) struct CheckFacts<'a> {
    pub(super) has_pdb: bool,
    pub(super) has_edb: bool,
    pub(super) drive: Option<&'a DiagSection>,
    pub(super) engine: Option<&'a DiagSection>,
    /// PDB integrity, eDB access, contents, analysis, playlists.
    pub(super) stages: [&'a DiagSection; 5],
    pub(super) playlist_details: &'a [UsbParityPlaylistDetail],
    /// The playlists were compared across both databases.
    pub(super) compared: bool,
    /// Folders only one database has (`folders_in_one_database`).
    pub(super) folders_one_db: usize,
    /// Tracks only one database lists.
    pub(super) tracks_one_db: usize,
    pub(super) artist_layout_rows: usize,
    pub(super) bpm_key_mismatches: usize,
    pub(super) shared_analysis_tracks: usize,
    pub(super) tracks_without_analysis: usize,
    pub(super) rating_colour_mismatches: usize,
}

/// The check's findings: every check that doesn't pass becomes a symptom
/// line, something to do by hand, or the Engine DJ library's note.
pub(super) fn check_findings(facts: &CheckFacts<'_>) -> Findings {
    let mut findings = Findings::default();
    let is = |check: &DiagCheck, label: fn() -> Text| check.key == label().key();

    if facts
        .drive
        .is_some_and(|d| !matches!(d.status, DiagStatus::Pass))
    {
        findings.attention(tr::diagnostics_overview_drive_layout());
    }
    // Only a stick with the setting on has the sync and version checks;
    // behind is not a repair, it has its own button.
    if let Some(engine) = facts.engine
        && !matches!(engine.status, DiagStatus::Pass)
        && engine.checks.iter().any(|c| {
            !matches!(c.status, DiagStatus::Pass)
                && (is(c, tr::diagnostics_check_engine_sync) || is(c, tr::ui_usb_engine_firmware))
        })
    {
        findings.notes.push(UsbHealthNote {
            text: tr::usb_health_engine_behind().render(),
            action: Some(DiagOverviewAction {
                id: ENGINE_LIBRARY_WRITE_ACTION.to_string(),
                label: tr::diagnostics_action_engine_write().render(),
            }),
        });
    }
    match (facts.has_pdb, facts.has_edb) {
        (false, false) => {
            findings.attention(tr::usb_attention_no_database());
            return findings;
        }
        // The repair builds the missing one from the other.
        (true, false) | (false, true) => findings.add(Symptom::DatabaseMissing, 0),
        (true, true) => {}
    }

    let details = facts.playlist_details;
    let count =
        |f: &dyn Fn(&UsbParityPlaylistDetail) -> bool| details.iter().filter(|d| f(d)).count();
    if facts.compared {
        findings.add(Symptom::PlaylistsMissing, count(&|d| !d.playlist_in_both));
        findings.add(Symptom::FoldersMissing, facts.folders_one_db);
        findings.add(
            Symptom::PlaylistTracks,
            count(&|d| d.playlist_in_both && (d.only_in_pdb > 0 || d.only_in_edb > 0)),
        );
        findings.add(Symptom::PlaylistOrder, count(&|d| d.order_mismatch));
        findings.add(
            Symptom::PlaylistPosition,
            count(&|d| d.playlist_in_both && !d.sort_order_match),
        );
        findings.add(
            Symptom::DuplicateEntries,
            count(&|d| d.pdb_duplicate_entries > 0 || d.same_name_copies > 0),
        );
        let totals = ParityTotals::from_details(details);
        findings.add(Symptom::TracksMissing, totals.total_path_mismatches);
        findings.add(
            Symptom::TrackDetails,
            [
                totals.total_pdb_missing_core_metadata,
                totals.total_edb_missing_core_metadata,
                totals.total_artwork_mismatches,
                totals.total_dictionary_id_issues,
                facts.rating_colour_mismatches,
            ]
            .into_iter()
            .max()
            .unwrap_or(0),
        );
    }
    findings.add(
        Symptom::PlaylistTracks,
        count(&|d| d.resolved_pdb_entries < d.pdb_entries),
    );
    findings.add(Symptom::TracksMissing, facts.tracks_one_db);
    findings.add(Symptom::BpmKey, facts.bpm_key_mismatches);
    findings.add(Symptom::WrongAnalysis, facts.shared_analysis_tracks);
    findings.add(Symptom::MissingText, facts.artist_layout_rows);

    // The rest by check: what isn't counted above.
    for check in facts.stages.iter().flat_map(|s| &s.checks) {
        if matches!(check.status, DiagStatus::Pass) {
            continue;
        }
        if is(check, tr::diagnostics_check_pdb_exists) || is(check, tr::diagnostics_check_edb) {
            if facts.has_pdb && facts.has_edb {
                findings.attention(if is(check, tr::diagnostics_check_edb) {
                    tr::diagnostics_overview_edb_unreadable()
                } else {
                    tr::diagnostics_overview_pdb_unreadable()
                });
            }
        } else if is(check, tr::diagnostics_check_pdb_parseable) {
            if facts.has_pdb {
                findings.attention(tr::diagnostics_overview_pdb_unreadable());
            }
        } else if is(check, T19_TEMPLATE_STATE_LABEL) {
            findings.add(Symptom::TrackCount, 0);
        } else if is(check, tr::diagnostics_check_pdb_analysis)
            || is(check, tr::diagnostics_check_edb_analysis)
        {
            findings.add(Symptom::EmptyAnalysis, facts.tracks_without_analysis.max(1));
        } else if [
            tr::diagnostics_check_pdb_header as fn() -> Text,
            tr::diagnostics_check_pdb_page_headers,
            tr::diagnostics_check_pdb_structure,
            tr::diagnostics_check_string_alignment,
        ]
        .into_iter()
        .any(|label| is(check, label))
        {
            findings.add(Symptom::Damage, 0);
        } else if [
            tr::diagnostics_check_artist_layout as fn() -> Text,
            tr::diagnostics_check_bpm_key,
            tr::diagnostics_check_shared_analysis,
            tr::diagnostics_check_path_agreement,
            tr::diagnostics_check_playlist_data,
            tr::diagnostics_check_overall_resolution,
            tr::diagnostics_check_unresolved_playlists,
            tr::diagnostics_check_parity_identity,
            tr::diagnostics_check_parity_folders,
            tr::diagnostics_check_parity_membership,
            tr::diagnostics_check_parity_ordering,
            tr::diagnostics_check_parity_duplicates,
            tr::diagnostics_check_parity_pdb_metadata,
            tr::diagnostics_check_parity_edb_metadata,
            tr::diagnostics_check_parity_dictionary,
            tr::diagnostics_check_parity_artwork,
            tr::diagnostics_check_parity_rating_colour,
            tr::diagnostics_check_parity_paths,
        ]
        .into_iter()
        .any(|label| is(check, label))
        {
            // Counted above.
        } else {
            findings.add(Symptom::Irregular, 0);
        }
    }
    findings
}

/// The check's sections, as `usb_check_data` puts them in the result.
pub(super) struct UsbCheckParts {
    pub(super) section_groups: Vec<DiagSectionGroup>,
    pub(super) pdb_integrity: DiagSection,
    pub(super) edb_access: DiagSection,
    pub(super) contents_integrity: DiagSection,
    pub(super) analysis_integrity: DiagSection,
    pub(super) playlist_resolution: DiagSection,
    pub(super) playlist_details: Vec<UsbParityPlaylistDetail>,
    pub(super) cdj_counter_snapshot: Option<PlayerCounterSnapshot>,
    pub(super) cdj_counter_section: Option<DiagSection>,
    pub(super) warnings: Vec<WarningEntry>,
}

/// The status the health dot and badge show, agreeing with the headline: a
/// USB that needs repair or attention never shows PASS.
fn status_for(findings: &Findings, sections_status: DiagStatus) -> DiagStatus {
    if !findings.attention.is_empty() {
        DiagStatus::Fail
    } else if findings.has_symptoms() && matches!(sections_status, DiagStatus::Pass) {
        DiagStatus::Warn
    } else {
        sections_status
    }
}

/// `files_checked`: whether the check's own file detectors ran, which puts the
/// "haven't been checked" block up when false. A database-only snapshot has no
/// files to run them on and passes true, so it claims nothing unchecked.
pub(super) fn usb_check_data(
    parts: UsbCheckParts,
    sections_status: DiagStatus,
    findings: &Findings,
    files_checked: bool,
    duration_ms: u64,
) -> RunUsbDiagnosticsData {
    let data = RunUsbDiagnosticsData {
        overall_status: sections_status,
        summary: usb_health_summary(findings, files_checked, None),
        section_groups: parts.section_groups,
        pdb_integrity: parts.pdb_integrity,
        edb_access: parts.edb_access,
        contents_integrity: parts.contents_integrity,
        analysis_integrity: parts.analysis_integrity,
        playlist_resolution: parts.playlist_resolution,
        playlist_details: parts.playlist_details,
        cdj_counter_snapshot: parts.cdj_counter_snapshot,
        cdj_counter_section: parts.cdj_counter_section,
        found_fixes: Vec::new(),
        unsupported_items: Vec::new(),
        detected_issues: Vec::new(),
        warnings: parts.warnings,
        duration_ms,
        status_text: tr::diagnostics_complete(duration_ms).render(),
        duration_text: tr::diagnostics_duration(duration_ms).render(),
        status_label: String::new(),
        health_text: String::new(),
        order_edit_blocked_text: None,
    };
    with_findings(data, findings, files_checked, None, None)
}

/// `data` with its summary, status and badge texts for `findings` (Check
/// files' merged in when `files_checked`; a repair's result when `repair`).
/// `files_group` goes under Technical details after the check's groups.
pub(crate) fn with_findings(
    mut data: RunUsbDiagnosticsData,
    findings: &Findings,
    files_checked: bool,
    repair: Option<&RepairReport>,
    files_group: Option<DiagSectionGroup>,
) -> RunUsbDiagnosticsData {
    let overall_status = status_for(findings, data.overall_status.clone());
    let status_label = match overall_status {
        DiagStatus::Pass => tr::diagnostics_status_pass(),
        DiagStatus::Warn => tr::diagnostics_status_warn(),
        DiagStatus::Fail => tr::diagnostics_status_fail(),
    }
    .render();
    let health_text = match overall_status {
        DiagStatus::Pass => tr::diagnostics_health_good(),
        DiagStatus::Warn => tr::diagnostics_health_warnings(),
        DiagStatus::Fail => tr::diagnostics_health_issues(),
    }
    .render();
    data.section_groups.extend(files_group);
    data.summary = usb_health_summary(findings, files_checked, repair);
    data.overall_status = overall_status;
    data.status_label = status_label;
    data.health_text = health_text;
    data
}
