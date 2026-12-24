//! The track table's columns: which exist, which the user may hide or move, and the saved
//! layout. One layout covers every track list (library, playlist, USB playlist, USB
//! history). The frontend draws the columns; what a layout may hold is decided here.

use super::{BackendService, SETTING_UI_TRACK_COLUMNS, column_layout};
use crate::error::BackendResult;
use crate::models::{
    GetTrackColumnsData, SetTrackColumnsData, SetTrackColumnsRequest, TrackColumnLayout,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackColumn {
    /// The drag-to-reorder handle; only the app and USB playlist grids have it.
    Drag,
    Select,
    Cover,
    Waveform,
    /// Artist and title.
    Track,
    Album,
    Genre,
    Year,
    Bpm,
    Key,
    Rating,
    Color,
    Length,
    Format,
    Action,
}

impl TrackColumn {
    /// Every column, in the default order.
    pub(crate) const ALL: [Self; 15] = [
        Self::Drag,
        Self::Select,
        Self::Cover,
        Self::Waveform,
        Self::Track,
        Self::Album,
        Self::Genre,
        Self::Year,
        Self::Bpm,
        Self::Key,
        Self::Rating,
        Self::Color,
        Self::Length,
        Self::Format,
        Self::Action,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Drag => "drag",
            Self::Select => "select",
            Self::Cover => "cover",
            Self::Waveform => "waveform",
            Self::Track => "track",
            Self::Album => "album",
            Self::Genre => "genre",
            Self::Year => "year",
            Self::Bpm => "bpm",
            Self::Key => "key",
            Self::Rating => "rating",
            Self::Color => "color",
            Self::Length => "length",
            Self::Format => "format",
            Self::Action => "action",
        }
    }

    /// The `sortBy` key `TrackSort` sorts this column by (the Track header's first one).
    pub(crate) fn sort_key(self) -> Option<&'static str> {
        match self {
            Self::Track => Some("artist"),
            Self::Album => Some("album"),
            Self::Genre => Some("genre"),
            Self::Year => Some("year"),
            Self::Bpm => Some("bpm"),
            Self::Key => Some("key"),
            Self::Rating => Some("rating"),
            Self::Color => Some("color"),
            Self::Length => Some("durationMs"),
            Self::Format => Some("format"),
            Self::Drag | Self::Select | Self::Cover | Self::Waveform | Self::Action => None,
        }
    }

    fn label_key(self) -> Option<&'static str> {
        match self {
            Self::Track => Some("ui-track-table-track"),
            Self::Album => Some("ui-track-table-album"),
            Self::Genre => Some("ui-track-table-genre"),
            Self::Year => Some("ui-track-table-year"),
            Self::Bpm => Some("ui-track-table-bpm"),
            Self::Key => Some("ui-track-table-key"),
            Self::Rating => Some("ui-track-table-rating"),
            Self::Color => Some("ui-track-table-color"),
            Self::Length => Some("ui-track-table-length"),
            Self::Format => Some("ui-track-table-fmt"),
            Self::Drag | Self::Select | Self::Cover | Self::Waveform | Self::Action => None,
        }
    }

    /// Always shown, in a fixed place: drag, select, cover, waveform and track lead,
    /// action is last. Only the other columns are hidden or moved, between track and
    /// action.
    pub(crate) fn locked(self) -> bool {
        matches!(
            self,
            Self::Drag | Self::Select | Self::Cover | Self::Waveform | Self::Track | Self::Action
        )
    }

    /// Hidden until the user shows it: what a column added later starts as.
    fn hidden_by_default(self) -> bool {
        matches!(self, Self::Genre | Self::Rating | Self::Color)
    }
}

fn specs() -> Vec<column_layout::ColumnSpec> {
    TrackColumn::ALL
        .into_iter()
        .map(|column| column_layout::ColumnSpec {
            id: column.id(),
            label_key: column.label_key(),
            group: None,
            locked: column.locked(),
            hidden_by_default: column.hidden_by_default(),
            sortable: column.sort_key().is_some(),
        })
        .collect()
}

/// The layout with every optional column in its default place and default visibility.
#[cfg(test)]
pub(crate) fn default_layout() -> TrackColumnLayout {
    column_layout::default_layout(&specs())
}

/// `layout` cleaned: unknown, locked and repeated ids dropped, and each optional column it
/// lacks put in after the column it follows by default (first if none of those is there),
/// hidden if it starts hidden. `hidden` follows `order`.
pub(crate) fn normalize(layout: &TrackColumnLayout) -> TrackColumnLayout {
    column_layout::normalize(&specs(), layout)
}

/// The saved layout, cleaned; the default one when none is saved or it doesn't parse.
pub(crate) fn track_columns_setting(
    conn: &rusqlite::Connection,
) -> BackendResult<TrackColumnLayout> {
    column_layout::load_setting(
        conn,
        SETTING_UI_TRACK_COLUMNS,
        &specs(),
        column_layout::normalize,
    )
}

impl BackendService {
    pub fn get_track_columns(&self) -> BackendResult<GetTrackColumnsData> {
        let layout = track_columns_setting(&*self.db.connect()?)?;
        let columns = column_layout::catalog(&specs());
        Ok(GetTrackColumnsData { columns, layout })
    }

    /// Saves `req.layout` cleaned, and answers with what was saved.
    pub fn set_track_columns(
        &self,
        req: SetTrackColumnsRequest,
    ) -> BackendResult<SetTrackColumnsData> {
        let layout = normalize(&req.layout);
        let conn = self.db.connect()?;
        column_layout::save_setting(&conn, SETTING_UI_TRACK_COLUMNS, &layout)?;
        Ok(SetTrackColumnsData { layout })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(order: &[&str], hidden: &[&str]) -> TrackColumnLayout {
        let strings = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
        TrackColumnLayout {
            order: strings(order),
            hidden: strings(hidden),
        }
    }

    #[test]
    fn every_sort_key_is_one_track_sort_sorts_by() {
        for column in TrackColumn::ALL {
            if let Some(key) = column.sort_key() {
                assert!(
                    super::super::track_list::is_sort_key(key),
                    "{} sorts by {key}, which TrackSort doesn't know",
                    column.id()
                );
            }
        }
    }

    #[test]
    fn normalize_drops_unknown_locked_and_repeated_ids() {
        let cleaned = normalize(&layout(
            &["bpm", "nope", "waveform", "year", "bpm"],
            &["album", "track", "album", "nope"],
        ));
        assert_eq!(
            cleaned,
            layout(
                &[
                    "album", "genre", "bpm", "key", "rating", "color", "length", "format", "year"
                ],
                &["album", "genre", "rating", "color"],
            )
        );
    }

    #[test]
    fn normalize_puts_a_missing_column_after_its_default_predecessor() {
        let cleaned = normalize(&layout(&["format", "key", "album"], &[]));
        assert_eq!(
            cleaned.order,
            [
                "format", "key", "rating", "color", "length", "album", "genre", "year", "bpm"
            ]
        );
        assert_eq!(cleaned.hidden, ["rating", "color", "genre"]);
        assert_eq!(normalize(&TrackColumnLayout::default()), default_layout());
    }

    #[test]
    fn normalize_keeps_hidden_in_column_order() {
        let cleaned = normalize(&layout(
            &["format", "album", "year", "bpm", "key", "length"],
            &["album", "format"],
        ));
        assert_eq!(
            cleaned.hidden,
            ["format", "album", "genre", "rating", "color"]
        );
    }

    #[test]
    fn genre_rating_and_colour_start_hidden_and_stay_shown_once_shown() {
        assert_eq!(default_layout().hidden, ["genre", "rating", "color"]);
        // A layout saved before Genre, Rating and Colour existed: they come in hidden, in
        // their default places.
        let older = normalize(&layout(
            &["album", "year", "bpm", "key", "length", "format"],
            &[],
        ));
        assert_eq!(older, default_layout());
        let shown = layout(
            &[
                "genre", "album", "year", "bpm", "key", "rating", "color", "length", "format",
            ],
            &[],
        );
        assert_eq!(normalize(&shown), shown);
    }
}
