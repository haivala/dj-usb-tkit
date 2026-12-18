//! The USB check, its parity comparison, and repairs.

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunUsbDiagnosticsRequest {
    #[serde(default)]
    pub usb_root: Option<String>,
    /// The job carries only the databases, so the checks that read the stick's
    /// own filesystem (its partitions and filesystem) are skipped.
    #[serde(default)]
    pub db_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagStatus {
    Pass,
    Warn,
    Fail,
}

impl DiagStatus {
    /// Pass when `ok`, else `bad`.
    pub fn pass_or(ok: bool, bad: DiagStatus) -> DiagStatus {
        if ok { DiagStatus::Pass } else { bad }
    }

    pub fn worst(a: &DiagStatus, b: &DiagStatus) -> DiagStatus {
        match (a, b) {
            (DiagStatus::Fail, _) | (_, DiagStatus::Fail) => DiagStatus::Fail,
            (DiagStatus::Warn, _) | (_, DiagStatus::Warn) => DiagStatus::Warn,
            _ => DiagStatus::Pass,
        }
    }

    pub fn worst_of(statuses: &[&DiagStatus]) -> DiagStatus {
        let mut result = DiagStatus::Pass;
        for s in statuses {
            result = DiagStatus::worst(&result, s);
        }
        result
    }

    /// The worst status among `checks`: a section's status.
    pub fn of_checks(checks: &[DiagCheck]) -> DiagStatus {
        DiagStatus::worst_of(&checks.iter().map(|c| &c.status).collect::<Vec<_>>())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagCountsSummary {
    pub contents_count: usize,
    pub indexed_count: usize,
    pub mismatch_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagCheck {
    /// The catalog key of `label`: what the report's layout and overview match
    /// a check on, so they never compare translated text. Empty for a check
    /// named by data (a playlist's row).
    #[serde(skip)]
    pub key: &'static str,
    pub label: String,
    pub status: DiagStatus,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl DiagCheck {
    pub fn new(
        label: crate::i18n::Text,
        status: DiagStatus,
        detail: impl crate::i18n::IntoArg,
    ) -> Self {
        Self {
            key: label.key(),
            label: label.render(),
            status,
            detail: crate::i18n::shown(detail),
            link: None,
        }
    }

    /// A check named by data, such as a playlist's name.
    pub fn named(label: String, status: DiagStatus, detail: impl crate::i18n::IntoArg) -> Self {
        Self {
            key: "",
            label,
            status,
            detail: crate::i18n::shown(detail),
            link: None,
        }
    }

    pub fn with_link(mut self, link: impl Into<String>) -> Self {
        self.link = Some(link.into());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagSummaryRow {
    pub label: String,
    pub status: DiagStatus,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagSection {
    /// The catalog key of `title` for a report's display section: what the overview finds
    /// a section by, so it never compares translated text. Empty for the sections the
    /// checks build, before they're laid out.
    #[serde(skip)]
    pub key: &'static str,
    pub title: String,
    pub status: DiagStatus,
    pub checks: Vec<DiagCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<DiagCountsSummary>,
}

/// A health-card note's button: `id` is the command the frontend runs,
/// `label` its text.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagOverviewAction {
    pub id: String,
    pub label: String,
}

/// Diagnostics sections shown side by side under one heading.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagSectionGroup {
    pub title: String,
    pub sections: Vec<DiagSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunUsbDiagnosticsData {
    pub overall_status: DiagStatus,
    /// What the user sees first: the verdict, the symptom lines and which
    /// buttons show (`service::diagnostics::usb_health_summary`).
    pub summary: UsbHealthSummary,
    /// The technical report: the stage sections below regrouped into display
    /// order (`service::diagnostics::regroup_sections`).
    pub section_groups: Vec<DiagSectionGroup>,
    // Per-stage sections, as computed. Backend-only (CLI tool, tests); the UI
    // gets the same checks through `sections`.
    #[serde(skip_serializing)]
    pub pdb_integrity: DiagSection,
    #[serde(skip_serializing)]
    pub edb_access: DiagSection,
    #[serde(skip_serializing)]
    pub contents_integrity: DiagSection,
    #[serde(skip_serializing)]
    pub analysis_integrity: DiagSection,
    #[serde(skip_serializing)]
    pub playlist_resolution: DiagSection,
    /// The per-playlist comparison of the two databases, for the playlist
    /// table under Technical details. Empty when one database is missing or
    /// unreadable.
    pub playlist_details: Vec<UsbParityPlaylistDetail>,
    /// Raw player-counter table signals -- consumed by the `run_usb_diagnostics`
    /// CLI debug tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdj_counter_snapshot: Option<PlayerCounterSnapshot>,
    /// The player-counter snapshot rendered as a `DiagSection`.
    #[serde(default, skip_serializing)]
    pub cdj_counter_section: Option<DiagSection>,
    /// After Check files (or a repair's check): every fix Repair USB would
    /// run, and what it can't fix. Not sent: the repair runs from them, and
    /// the UI gets them as the summary's lines and a Technical details section.
    #[serde(default, skip_serializing)]
    pub found_fixes: Vec<RepairFixProposal>,
    #[serde(default, skip_serializing)]
    pub unsupported_items: Vec<RepairUnsupportedItem>,
    #[serde(default, skip_serializing)]
    pub detected_issues: Vec<String>,
    pub warnings: Vec<WarningEntry>,
    pub duration_ms: u64,
    /// The status line after the run.
    #[serde(default)]
    pub status_text: String,
    /// "Completed in 370ms", in the report's header.
    #[serde(default)]
    pub duration_text: String,
    /// "PASS", on the report's badge.
    #[serde(default)]
    pub status_label: String,
    /// "USB health: good", the health dots' tooltip.
    #[serde(default)]
    pub health_text: String,
    /// Why Edit order can't start on this USB after this check (none: it
    /// can), as `fetch_usb_playlists` gives it.
    #[serde(default)]
    pub order_edit_blocked_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerCounterSnapshot {
    pub playlist_count_candidate: usize,
    pub song_count_candidate: usize,
    pub confidence: String,
    pub shape_mode: String,
    pub baseline_init_like: bool,
    /// The PDB has tracks but t19 does not count them (still the init
    /// template, or an app-written ring at another count), so older players
    /// show 0 or 1 songs (repaired by `repair_pdb_t19_template_state`).
    #[serde(default)]
    pub t19_template_state: bool,
    pub t00_tracks: usize,
    pub t08_entries: usize,
    pub t11: PlayerTableSignal,
    pub t12: PlayerTableSignal,
    pub t17: PlayerTableSignal,
    pub t18: PlayerTableSignal,
    pub t19: PlayerTableSignal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerTableSignal {
    pub table_type: u32,
    pub ec: u32,
    pub first: u32,
    pub last: u32,
    pub chain_len: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_page: Option<PlayerPageSignal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerPageSignal {
    pub page: u32,
    pub seq: u32,
    pub nrs: u8,
    pub u3: u8,
    pub num_rl: u16,
    pub rowpf0: u16,
    pub tranrf0: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbParityPlaylistDetail {
    pub name: String,
    /// Playlist entries, repeats included.
    pub pdb_tracks: usize,
    /// Playlist entries, repeats included.
    pub edb_tracks: usize,
    /// Playlist entries paired across the databases, repeats included.
    pub matched_tracks: usize,
    pub only_in_pdb: usize,
    pub only_in_edb: usize,
    pub order_mismatch: bool,
    #[serde(default)]
    pub path_mismatch_tracks: usize,
    #[serde(default)]
    pub dictionary_id_issue_tracks: usize,
    /// Both databases have the playlist (matched by name). Its id may
    /// differ: rekordbox numbers each database's playlists separately.
    #[serde(default)]
    pub playlist_in_both: bool,
    /// The playlist sits in the same place in both databases' playlist list
    /// (its position among the playlists both have, in its folder).
    #[serde(default)]
    pub sort_order_match: bool,
    #[serde(default)]
    pub parent_match: Option<bool>,
    #[serde(default)]
    pub pdb_playlist_id: Option<u32>,
    #[serde(default)]
    pub edb_playlist_id: Option<u32>,
    #[serde(default)]
    pub pdb_sort_order: Option<u32>,
    #[serde(default)]
    pub edb_sort_order: Option<u32>,
    /// PDB entries beyond the eDB count for a track matched directly or by
    /// the analysis-path/title+artist fallback.
    #[serde(default)]
    pub pdb_duplicate_entries: usize,
    #[serde(default)]
    pub edb_missing_core_metadata: usize,
    #[serde(default)]
    pub pdb_missing_core_metadata: usize,
    #[serde(default)]
    pub artwork_mismatch_tracks: usize,
    /// Tracks whose star rating or colour differs between the PDB and the eDB.
    #[serde(default)]
    pub rating_colour_mismatch_tracks: usize,
    /// Tracks whose other synced fields (comment, ISRC, genre, label, …)
    /// differ between the PDB and the eDB. A note: never fails parity.
    #[serde(default)]
    pub field_note_tracks: usize,
    /// Other playlists of the same folder and name (ignoring case and
    /// punctuation), in either database: the strict parity repair merges
    /// them into the first.
    #[serde(default)]
    pub same_name_copies: usize,
    #[serde(default)]
    pub sample_only_in_pdb: Vec<String>,
    #[serde(default)]
    pub sample_only_in_edb: Vec<String>,
    #[serde(default)]
    pub sample_metadata_mismatches: Vec<String>,
    /// PDB playlist entries, and those whose track row exists (resolution).
    #[serde(default)]
    pub pdb_entries: usize,
    #[serde(default)]
    pub resolved_pdb_entries: usize,
    pub status: DiagStatus,
    /// The playlist table's matched column: "118 (98%)", matched playlist
    /// entries as a percentage of the larger side.
    #[serde(default)]
    pub matched_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairUsbDiagnosticsRequest {
    #[serde(default)]
    pub usb_root: Option<String>,
    /// The name for the playlist that unlisted audio files go into, from the
    /// name dialog. Without it, a USB with unlisted audio repairs nothing and
    /// the result's `name_needed` asks for it; blank uses the default.
    #[serde(default)]
    pub unindexed_playlist_name: Option<String>,
    /// The stick carries only the two databases, no audio or analysis files:
    /// skip every detector that reads them, so a database-only snapshot does
    /// not report missing audio as a fault (and does not ask for a name for
    /// audio that is not there).
    #[serde(default)]
    pub db_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckUsbFilesRequest {
    #[serde(default)]
    pub usb_root: Option<String>,
}

/// What the USB health card says, decided backend-side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsbVerdict {
    /// Nothing Repair USB would change and nothing for the user to do.
    Ready,
    /// Repair USB fixes everything found.
    NeedsRepair,
    /// Something Repair USB can't fix; `attention` says what to do.
    NeedsAttention,
}

/// A line under the symptoms that offers its own button (the Engine DJ
/// library being behind).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbHealthNote {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<DiagOverviewAction>,
}

/// The USB health card's content: one headline, what the user will notice
/// at the player, and which buttons show.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbHealthSummary {
    pub verdict: UsbVerdict,
    /// "This USB needs repair".
    pub headline: String,
    /// One sentence on the main consequence, under the headline.
    #[serde(default)]
    pub consequence: Option<String>,
    /// What the user will notice at the player, one finding per line.
    pub symptoms: Vec<String>,
    /// What Repair USB can't fix, as instructions.
    pub attention: Vec<String>,
    pub notes: Vec<UsbHealthNote>,
    /// After a repair: what it changed, in the symptoms' words, with
    /// deletions named. Empty otherwise.
    #[serde(default)]
    pub repaired: Vec<String>,
    /// After a repair: what it tried and couldn't do.
    #[serde(default)]
    pub repair_failed: Vec<String>,
    /// Repair USB is offered (there is something it fixes).
    pub show_repair: bool,
    /// Under the Repair USB button, when it's offered.
    pub repair_hint: Option<String>,
    /// Check files has read the stick's audio and analysis files for this
    /// result, so its findings are in the lines above.
    pub files_checked: bool,
    /// The "haven't been checked" block, when `files_checked` is false: its
    /// sentence and what Check files looks for.
    #[serde(default)]
    pub unchecked_text: Option<String>,
    #[serde(default)]
    pub unchecked_items: Vec<String>,
}

/// Repair USB stopped before writing anything: the USB has audio files no
/// player lists, and the playlist they go into needs a name.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairNameNeeded {
    pub count: usize,
    pub default_name: String,
    /// Why the dialog asks, with the count.
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairUnsupportedItem {
    pub issue: String,
    pub reason: String,
    /// `"event-log"` when the Event Log already lists the affected items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairFixProposal {
    pub id: String,
    pub title: String,
    pub description: String,
    pub estimated_writes: usize,
    pub estimated_deletes: usize,
    /// `"event-log"` when the Event Log already lists the affected items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The files on the stick the fix reads or writes one by one (1 for a fix
    /// that only changes the databases): its share of the repair's progress.
    #[serde(skip)]
    pub work_items: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairUsbDiagnosticsData {
    /// Set when the repair stopped before writing to ask for the unlisted
    /// audio playlist's name; send the request again with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_needed: Option<RepairNameNeeded>,
    // Not sent: the UI gets `diagnostics`. The repair CLI prints the issues
    // and the fixes applied, skipped and failed; tests read the rest.
    #[serde(default, skip_serializing)]
    pub detected_issues: Vec<String>,
    #[serde(default, skip_serializing)]
    pub proposed_fixes: Vec<RepairFixProposal>,
    #[serde(default, skip_serializing)]
    pub unsupported_items: Vec<RepairUnsupportedItem>,
    #[serde(default, skip_serializing)]
    pub applied_fixes: Vec<String>,
    #[serde(default, skip_serializing)]
    pub skipped_fixes: Vec<String>,
    #[serde(default, skip_serializing)]
    pub failed_fixes: Vec<String>,
    #[serde(default, skip_serializing)]
    pub estimated_file_writes: usize,
    #[serde(default, skip_serializing)]
    pub estimated_file_deletes: usize,
    pub warnings: Vec<WarningEntry>,
    pub duration_ms: u64,
    /// The status line after the repair.
    #[serde(default)]
    pub status_text: String,
    /// The check after the repair, Check files included; its summary says
    /// what the repair changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Box<RunUsbDiagnosticsData>>,
    /// Whether an apply may have changed what the USB lists and player menu
    /// show, so the UI must stop showing what it has loaded.
    #[serde(default)]
    pub usb_content_changed: bool,
}
