//! The generic column-layout engine shared by the track tables and the Export playlists
//! page: which columns exist, their sections, defaults, cleaning, persistence and catalog.

use crate::error::{BackendError, BackendResult};
use crate::models::{ColumnGroupInfo, ColumnInfo, ColumnLayout};
use rusqlite::Connection;

/// One column of a column-editable table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnSpec {
    pub id: &'static str,
    pub label_key: Option<&'static str>,
    pub group: Option<&'static str>,
    pub locked: bool,
    pub hidden_by_default: bool,
    pub sortable: bool,
}

/// One section of a grouped column editor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnGroupSpec {
    pub id: &'static str,
    pub label_key: &'static str,
}

fn optional_indices(specs: &[ColumnSpec]) -> Vec<usize> {
    specs
        .iter()
        .enumerate()
        .filter(|(_, spec)| !spec.locked)
        .map(|(index, _)| index)
        .collect()
}

fn parse_optional(specs: &[ColumnSpec], ids: &[String]) -> Vec<usize> {
    let mut parsed: Vec<usize> = Vec::new();
    for id in ids {
        let id = id.trim();
        if let Some(index) = specs.iter().position(|spec| !spec.locked && spec.id == id)
            && !parsed.contains(&index)
        {
            parsed.push(index);
        }
    }
    parsed
}

/// The layout with every optional column in its default place and default visibility.
pub(crate) fn default_layout(specs: &[ColumnSpec]) -> ColumnLayout {
    let optional = optional_indices(specs);
    ColumnLayout {
        order: optional
            .iter()
            .map(|&index| specs[index].id.to_string())
            .collect(),
        hidden: optional
            .iter()
            .filter(|&&index| specs[index].hidden_by_default)
            .map(|&index| specs[index].id.to_string())
            .collect(),
    }
}

/// `layout` cleaned: unknown, locked and repeated ids dropped, and each optional column it
/// lacks put after the column it follows by default (first if none of those is there),
/// hidden if it starts hidden. `hidden` follows `order`.
pub(crate) fn normalize(specs: &[ColumnSpec], layout: &ColumnLayout) -> ColumnLayout {
    let optional = optional_indices(specs);
    let mut order = parse_optional(specs, &layout.order);
    let mut hidden = parse_optional(specs, &layout.hidden);
    for (position, &index) in optional.iter().enumerate() {
        if order.contains(&index) {
            continue;
        }
        let at = optional[..position]
            .iter()
            .rev()
            .find_map(|before| order.iter().position(|placed| placed == before))
            .map_or(0, |found| found + 1);
        order.insert(at, index);
        if specs[index].hidden_by_default && !hidden.contains(&index) {
            hidden.push(index);
        }
    }
    hidden.sort_by_key(|index| order.iter().position(|placed| placed == index));
    ColumnLayout {
        order: order
            .into_iter()
            .map(|index| specs[index].id.to_string())
            .collect(),
        hidden: hidden
            .into_iter()
            .map(|index| specs[index].id.to_string())
            .collect(),
    }
}

/// Like `normalize`, but the requested order is stable-partitioned into the sections'
/// configured order (the order of first appearance in `specs`). Cross-section moves are
/// ignored; order inside a section is kept.
pub(crate) fn normalize_grouped(specs: &[ColumnSpec], layout: &ColumnLayout) -> ColumnLayout {
    let normalized = normalize(specs, layout);
    let requested = parse_optional(specs, &normalized.order);
    let mut groups: Vec<Option<&str>> = Vec::new();
    for &index in &optional_indices(specs) {
        let group = specs[index].group;
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    let mut order: Vec<usize> = Vec::new();
    for group in groups {
        for &index in &requested {
            if specs[index].group == group {
                order.push(index);
            }
        }
    }
    let hidden = parse_optional(specs, &normalized.hidden);
    let mut hidden: Vec<usize> = hidden
        .into_iter()
        .filter(|index| order.contains(index))
        .collect();
    hidden.sort_by_key(|index| order.iter().position(|placed| placed == index));
    ColumnLayout {
        order: order
            .into_iter()
            .map(|index| specs[index].id.to_string())
            .collect(),
        hidden: hidden
            .into_iter()
            .map(|index| specs[index].id.to_string())
            .collect(),
    }
}

/// The saved layout under `key`, cleaned; the default one when none is saved or it doesn't
/// parse.
pub(crate) fn load_setting(
    conn: &Connection,
    key: &str,
    specs: &[ColumnSpec],
    normalize: fn(&[ColumnSpec], &ColumnLayout) -> ColumnLayout,
) -> BackendResult<ColumnLayout> {
    let raw: Option<String> = super::app_setting(conn, key)?;
    let saved = raw.and_then(|raw| match serde_json::from_str::<ColumnLayout>(&raw) {
        Ok(layout) => Some(layout),
        Err(err) => {
            crate::logging::debug(
                "settings",
                format!("Saved column layout unreadable, using the default: {err}"),
            );
            None
        }
    });
    Ok(saved
        .as_ref()
        .map_or_else(|| default_layout(specs), |layout| normalize(specs, layout)))
}

/// Saves `layout` as JSON under `key`.
pub(crate) fn save_setting(
    conn: &Connection,
    key: &str,
    layout: &ColumnLayout,
) -> BackendResult<()> {
    let value =
        serde_json::to_string(layout).map_err(|err| BackendError::Internal(err.to_string()))?;
    super::save_app_setting(conn, key, value)
}

/// The catalog of every column, including the locked ones.
pub(crate) fn catalog(specs: &[ColumnSpec]) -> Vec<ColumnInfo> {
    specs
        .iter()
        .map(|spec| ColumnInfo {
            id: spec.id.to_string(),
            label_key: spec.label_key.map(str::to_string),
            group: spec.group.map(str::to_string),
            sortable: spec.sortable,
            locked: spec.locked,
        })
        .collect()
}

/// The catalog of the editor's sections.
pub(crate) fn catalog_groups(groups: &[ColumnGroupSpec]) -> Vec<ColumnGroupInfo> {
    groups
        .iter()
        .map(|group| ColumnGroupInfo {
            id: group.id.to_string(),
            label_key: group.label_key.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECS: [ColumnSpec; 7] = [
        ColumnSpec {
            id: "select",
            label_key: None,
            group: Some("app"),
            locked: true,
            hidden_by_default: false,
            sortable: false,
        },
        ColumnSpec {
            id: "a",
            label_key: Some("a"),
            group: Some("app"),
            locked: false,
            hidden_by_default: false,
            sortable: true,
        },
        ColumnSpec {
            id: "b",
            label_key: Some("b"),
            group: Some("app"),
            locked: false,
            hidden_by_default: true,
            sortable: true,
        },
        ColumnSpec {
            id: "x",
            label_key: Some("x"),
            group: Some("ext"),
            locked: false,
            hidden_by_default: true,
            sortable: true,
        },
        ColumnSpec {
            id: "y",
            label_key: Some("y"),
            group: Some("ext"),
            locked: false,
            hidden_by_default: false,
            sortable: true,
        },
        ColumnSpec {
            id: "c",
            label_key: Some("c"),
            group: Some("usb"),
            locked: false,
            hidden_by_default: false,
            sortable: true,
        },
        ColumnSpec {
            id: "action",
            label_key: None,
            group: None,
            locked: true,
            hidden_by_default: false,
            sortable: false,
        },
    ];

    fn layout(order: &[&str], hidden: &[&str]) -> ColumnLayout {
        ColumnLayout {
            order: order.iter().map(|id| id.to_string()).collect(),
            hidden: hidden.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn default_layout_keeps_only_optional_columns_and_default_hidden() {
        assert_eq!(
            default_layout(&SPECS),
            layout(&["a", "b", "x", "y", "c"], &["b", "x"])
        );
    }

    #[test]
    fn normalize_drops_unknown_locked_and_repeated_ids() {
        assert_eq!(
            normalize(
                &SPECS,
                &layout(&["y", "nope", "select", "a", "y"], &["b", "select", "b"])
            ),
            layout(&["y", "c", "a", "b", "x"], &["b", "x"])
        );
    }

    #[test]
    fn normalize_puts_missing_columns_after_their_default_predecessor() {
        let cleaned = normalize(&SPECS, &layout(&["c", "a"], &[]));
        assert_eq!(cleaned.order, ["c", "a", "b", "x", "y"]);
        assert_eq!(cleaned.hidden, ["b", "x"]);
    }

    #[test]
    fn normalize_grouped_ignores_cross_section_moves_and_inserts_missing() {
        let cleaned = normalize_grouped(&SPECS, &layout(&["c", "x", "a", "y"], &["y"]));
        assert_eq!(cleaned.order, ["a", "b", "x", "y", "c"]);
        assert_eq!(cleaned.hidden, ["b", "y"]);
        assert_eq!(
            normalize_grouped(&SPECS, &layout(&["y", "b", "a", "c", "x"], &["b"])),
            layout(&["b", "a", "y", "x", "c"], &["b"])
        );
        assert_eq!(
            normalize_grouped(&SPECS, &ColumnLayout::default()),
            default_layout(&SPECS)
        );
    }
}
