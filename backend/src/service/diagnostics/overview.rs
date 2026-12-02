//! Display layout: grouping checks into the Technical details sections.

use super::*;
use crate::i18n::{Text, tr};

pub(super) const DISPLAY_DRIVE: usize = 0;
pub(super) const DISPLAY_PDB: usize = 1;
pub(super) const DISPLAY_EDB: usize = 2;
pub(super) const DISPLAY_ENGINE: usize = 3;
pub(super) const DISPLAY_PLAYLISTS: usize = 4;
pub(super) const DISPLAY_ANALYSIS: usize = 6;
pub(super) const DISPLAY_LOW_LEVEL: usize = 7;

/// The Engine row's button: the frontend runs `write_usb_engine_library`.
pub(crate) const ENGINE_LIBRARY_WRITE_ACTION: &str = "write_usb_engine_library";

/// One section of the diagnostics report as the user sees it.
pub(super) struct DisplaySection {
    /// Heading of the box this section is a column in; consecutive sections
    /// with the same group share the box.
    group: fn() -> Text,
    title: fn() -> Text,
    /// Check labels this section gathers, in display order.
    pub(super) labels: &'static [fn() -> Text],
}

/// Display sections of the diagnostics report, in render order. Checks are
/// computed per diagnose stage (PDB, eDB, contents, ...) and regrouped here by
/// what they tell the user: the drive itself first, then the databases on the
/// USB, then playlists and analysis, raw format counters last. `DISPLAY_*`
/// index into it.
pub(super) const DISPLAY_LAYOUT: [DisplaySection; 9] = [
    DisplaySection {
        group: tr::diagnostics_group_drive,
        title: tr::diagnostics_section_drive_format,
        labels: &[tr::diagnostics_check_drive_layout],
    },
    DisplaySection {
        group: tr::diagnostics_group_databases,
        title: tr::diagnostics_section_pdb,
        labels: &[
            tr::diagnostics_check_pdb_exists,
            tr::diagnostics_check_pdb_parseable,
            tr::diagnostics_check_pdb_header,
            tr::diagnostics_check_pdb_page_headers,
            tr::diagnostics_check_pdb_structure,
            tr::diagnostics_check_string_alignment,
            T19_TEMPLATE_STATE_LABEL,
            tr::diagnostics_check_parse_warnings,
        ],
    },
    DisplaySection {
        group: tr::diagnostics_group_databases,
        title: tr::diagnostics_section_edb,
        labels: &[
            tr::diagnostics_check_edb,
            tr::diagnostics_check_edb_history,
            tr::diagnostics_check_pdb_paths,
            tr::diagnostics_check_edb_paths,
            tr::diagnostics_check_path_agreement,
            tr::diagnostics_check_edb_analysis,
            tr::diagnostics_check_bpm_key,
        ],
    },
    DisplaySection {
        group: tr::diagnostics_group_databases,
        title: tr::diagnostics_section_engine,
        labels: &[],
    },
    DisplaySection {
        group: tr::diagnostics_group_library,
        title: tr::diagnostics_area_playlists,
        labels: &[
            tr::diagnostics_check_playlist_data,
            tr::diagnostics_check_parity_identity,
            tr::diagnostics_check_parity_membership,
            tr::diagnostics_check_parity_ordering,
            tr::diagnostics_check_parity_duplicates,
            tr::diagnostics_check_overall_resolution,
            tr::diagnostics_check_unresolved_playlists,
            tr::diagnostics_check_pdb_playlists,
            tr::diagnostics_check_orphaned_entries,
            tr::diagnostics_check_pdb_history,
        ],
    },
    DisplaySection {
        group: tr::diagnostics_group_library,
        title: tr::diagnostics_area_track_details,
        labels: &[
            tr::diagnostics_check_parity_pdb_metadata,
            tr::diagnostics_check_parity_edb_metadata,
            tr::diagnostics_check_parity_dictionary,
            tr::diagnostics_check_parity_artwork,
            tr::diagnostics_check_parity_rating_colour,
            tr::diagnostics_check_parity_paths,
        ],
    },
    DisplaySection {
        group: tr::diagnostics_group_library,
        title: tr::diagnostics_section_analysis,
        labels: &[
            tr::diagnostics_check_pdb_analysis,
            tr::diagnostics_check_shared_analysis,
        ],
    },
    DisplaySection {
        group: tr::diagnostics_group_low_level,
        title: tr::diagnostics_section_player_counters,
        labels: &[
            tr::diagnostics_check_predicted_counter,
            tr::diagnostics_check_shape_mode,
            tr::diagnostics_check_cross_check,
            tr::diagnostics_check_history_pointers,
            tr::diagnostics_check_primitive_signal,
        ],
    },
    DisplaySection {
        group: tr::diagnostics_group_low_level,
        title: tr::diagnostics_section_page_format,
        labels: &[
            tr::diagnostics_check_num_rl_pages,
            tr::diagnostics_check_nrs_wrapping,
        ],
    },
];

/// Regroups report sections into `layout` order.
/// `sources` pairs each stage section with the display section that receives
/// its checks whose label is not in `layout` (e.g. the per-playlist
/// resolution rows). Within a display section, listed labels come first in
/// layout order, unlisted ones after in arrival order. A display section's
/// status is the worst of its checks, plus the stage status of every source
/// whose checks all landed in it (keeps e.g. the player-counter confidence
/// warning, which no single check carries). Empty sections are dropped;
/// consecutive sections sharing a `group` come out as one group.
pub(super) fn regroup_sections(
    layout: &[DisplaySection],
    sources: &[(&DiagSection, usize)],
) -> Vec<DiagSectionGroup> {
    let mut grouped: Vec<Vec<(usize, DiagCheck)>> = vec![Vec::new(); layout.len()];
    let mut statuses: Vec<Vec<DiagStatus>> = vec![Vec::new(); layout.len()];
    for (section, default_target) in sources {
        let mut targets = HashSet::new();
        for check in &section.checks {
            let (target, rank) = layout
                .iter()
                .enumerate()
                .find_map(|(i, display)| {
                    display
                        .labels
                        .iter()
                        .position(|label| !check.key.is_empty() && label().key() == check.key)
                        .map(|rank| (i, rank))
                })
                .unwrap_or((*default_target, usize::MAX));
            targets.insert(target);
            statuses[target].push(check.status.clone());
            grouped[target].push((rank, check.clone()));
        }
        if targets.len() <= 1 {
            let target = targets.into_iter().next().unwrap_or(*default_target);
            statuses[target].push(section.status.clone());
        }
    }
    let mut groups: Vec<DiagSectionGroup> = Vec::new();
    // The catalog key of the last group's title: sections join it by key, not translated text.
    let mut last_group_key = "";
    for (display, (mut checks, statuses)) in layout.iter().zip(grouped.into_iter().zip(statuses)) {
        if checks.is_empty() {
            continue;
        }
        checks.sort_by_key(|(rank, _)| *rank);
        let title = (display.title)();
        let section = DiagSection {
            key: title.key(),
            title: title.render(),
            status: DiagStatus::worst_of(&statuses.iter().collect::<Vec<_>>()),
            checks: checks.into_iter().map(|(_, c)| c).collect(),
            counts: None,
        };
        let group = (display.group)();
        match groups.last_mut() {
            Some(last) if last_group_key == group.key() => last.sections.push(section),
            _ => groups.push(DiagSectionGroup {
                title: group.render(),
                sections: vec![section],
            }),
        }
        last_group_key = group.key();
    }
    groups
}
