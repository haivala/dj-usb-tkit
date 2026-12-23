//! The Export playlists page's columns: sections, defaults, cleaning and persistence.
//! Reordering is confined to one section; the section order (App playlist, rekordbox,
//! Mixxx, USB) is fixed.

use super::column_layout::{
    self, ColumnGroupSpec, ColumnSpec, ColumnSpec as Spec, catalog, catalog_groups,
    normalize_grouped as generic_normalize,
};
use super::{BackendService, SETTING_UI_EXPORT_PLAYLIST_COLUMNS};
use crate::error::BackendResult;
use crate::models::{
    ColumnLayout, GetExportPlaylistColumnsData, SetExportPlaylistColumnsData,
    SetExportPlaylistColumnsRequest,
};

const GROUP_APP: &str = "app";
const GROUP_REKORDBOX: &str = "rekordbox";
const GROUP_MIXXX: &str = "mixxx";
const GROUP_USB: &str = "usb";

/// Every column, in the default order.
pub(crate) const COLUMNS: [ColumnSpec; 12] = [
    Spec {
        id: "select",
        label_key: None,
        group: Some(GROUP_APP),
        locked: true,
        hidden_by_default: false,
        sortable: false,
    },
    Spec {
        id: "name",
        label_key: None,
        group: Some(GROUP_APP),
        locked: true,
        hidden_by_default: false,
        sortable: true,
    },
    Spec {
        id: "tracks",
        label_key: Some("ui-export-playlists-col-tracks"),
        group: Some(GROUP_APP),
        locked: false,
        hidden_by_default: false,
        sortable: true,
    },
    Spec {
        id: "length",
        label_key: Some("ui-track-table-length"),
        group: Some(GROUP_APP),
        locked: false,
        hidden_by_default: false,
        sortable: true,
    },
    Spec {
        id: "size",
        label_key: Some("ui-export-playlists-col-size"),
        group: Some(GROUP_APP),
        locked: false,
        hidden_by_default: false,
        sortable: true,
    },
    Spec {
        id: "rekordboxTracks",
        label_key: Some("ui-export-playlists-col-tracks"),
        group: Some(GROUP_REKORDBOX),
        locked: false,
        hidden_by_default: true,
        sortable: true,
    },
    Spec {
        id: "rekordboxLength",
        label_key: Some("ui-track-table-length"),
        group: Some(GROUP_REKORDBOX),
        locked: false,
        hidden_by_default: true,
        sortable: true,
    },
    Spec {
        id: "mixxxTracks",
        label_key: Some("ui-export-playlists-col-tracks"),
        group: Some(GROUP_MIXXX),
        locked: false,
        hidden_by_default: true,
        sortable: true,
    },
    Spec {
        id: "mixxxLength",
        label_key: Some("ui-track-table-length"),
        group: Some(GROUP_MIXXX),
        locked: false,
        hidden_by_default: true,
        sortable: true,
    },
    Spec {
        id: "status",
        label_key: Some("ui-export-playlists-col-state"),
        group: Some(GROUP_USB),
        locked: false,
        hidden_by_default: false,
        sortable: true,
    },
    Spec {
        id: "last",
        label_key: Some("ui-export-playlists-col-last-exported"),
        group: Some(GROUP_USB),
        locked: false,
        hidden_by_default: false,
        sortable: true,
    },
    Spec {
        id: "action",
        label_key: None,
        group: None,
        locked: true,
        hidden_by_default: false,
        sortable: false,
    },
];

pub(crate) const GROUPS: [ColumnGroupSpec; 4] = [
    ColumnGroupSpec {
        id: GROUP_APP,
        label_key: "ui-export-playlists-section-app",
    },
    ColumnGroupSpec {
        id: GROUP_REKORDBOX,
        label_key: "ui-export-playlists-group-compare-rekordbox",
    },
    ColumnGroupSpec {
        id: GROUP_MIXXX,
        label_key: "ui-export-playlists-group-compare-mixxx",
    },
    ColumnGroupSpec {
        id: GROUP_USB,
        label_key: "ui-common-usb",
    },
];

pub(crate) fn normalize(layout: &ColumnLayout) -> ColumnLayout {
    generic_normalize(&COLUMNS, layout)
}

/// The saved layout, cleaned; the default one when none is saved or it doesn't parse.
pub(crate) fn export_playlist_columns_setting(
    conn: &rusqlite::Connection,
) -> BackendResult<ColumnLayout> {
    column_layout::load_setting(
        conn,
        SETTING_UI_EXPORT_PLAYLIST_COLUMNS,
        &COLUMNS,
        generic_normalize,
    )
}

impl BackendService {
    pub fn get_export_playlist_columns(&self) -> BackendResult<GetExportPlaylistColumnsData> {
        let conn = self.db.connect()?;
        let layout = export_playlist_columns_setting(&conn)?;
        Ok(GetExportPlaylistColumnsData {
            columns: catalog(&COLUMNS),
            groups: catalog_groups(&GROUPS),
            layout,
        })
    }

    /// Saves `req.layout` cleaned, and answers with what was saved.
    pub fn set_export_playlist_columns(
        &self,
        req: SetExportPlaylistColumnsRequest,
    ) -> BackendResult<SetExportPlaylistColumnsData> {
        let layout = normalize(&req.layout);
        let conn = self.db.connect()?;
        column_layout::save_setting(&conn, SETTING_UI_EXPORT_PLAYLIST_COLUMNS, &layout)?;
        Ok(SetExportPlaylistColumnsData { layout })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::column_layout::default_layout as generic_default;

    fn layout(order: &[&str], hidden: &[&str]) -> ColumnLayout {
        ColumnLayout {
            order: order.iter().map(|id| id.to_string()).collect(),
            hidden: hidden.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn default_hides_external_columns() {
        assert_eq!(
            generic_default(&COLUMNS),
            layout(
                &[
                    "tracks",
                    "length",
                    "size",
                    "rekordboxTracks",
                    "rekordboxLength",
                    "mixxxTracks",
                    "mixxxLength",
                    "status",
                    "last"
                ],
                &[
                    "rekordboxTracks",
                    "rekordboxLength",
                    "mixxxTracks",
                    "mixxxLength"
                ]
            )
        );
    }

    #[test]
    fn normalize_ignores_cross_section_moves() {
        let cleaned = normalize(&layout(
            &[
                "last",
                "size",
                "mixxxTracks",
                "tracks",
                "length",
                "rekordboxTracks",
                "status",
            ],
            &["mixxxTracks", "tracks"],
        ));
        assert_eq!(
            cleaned,
            layout(
                &[
                    "size",
                    "tracks",
                    "length",
                    "rekordboxTracks",
                    "rekordboxLength",
                    "mixxxTracks",
                    "mixxxLength",
                    "last",
                    "status"
                ],
                &["tracks", "rekordboxLength", "mixxxTracks", "mixxxLength"]
            )
        );
        let cross_section = normalize(&layout(
            &[
                "status",
                "mixxxTracks",
                "rekordboxTracks",
                "last",
                "tracks",
                "length",
                "size",
            ],
            &[],
        ));
        assert_eq!(
            cross_section,
            layout(
                &[
                    "tracks",
                    "length",
                    "size",
                    "rekordboxTracks",
                    "rekordboxLength",
                    "mixxxTracks",
                    "mixxxLength",
                    "status",
                    "last"
                ],
                &["rekordboxLength", "mixxxLength"]
            )
        );
        let empty = normalize(&ColumnLayout::default());
        assert_eq!(empty, generic_default(&COLUMNS));
        assert_eq!(normalize(&empty), empty);
    }
}
