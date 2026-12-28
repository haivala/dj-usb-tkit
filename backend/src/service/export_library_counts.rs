//! `get_batch_export_library_counts`: the external libraries' matching
//! playlists and track counts for the Export playlists page's count columns.

use super::BackendService;
use super::mixxx_import::{list_mixxx_playlists_from, mixxx_playlist_count_by_id, open_mixxx_db};
use super::rekordbox_import::{
    list_rekordbox_playlists_from, open_rekordbox_db, rekordbox_playlist_count_by_id,
};
use crate::error::BackendResult;
use crate::models::{
    BatchExportLibraryCountRow, BatchExportLibraryCountsData, BatchExportLibraryPlaylistCount,
    ExternalPlaylistKind, ExternalPlaylistSummary, GetBatchExportLibraryCountsRequest,
};
use rusqlite::Connection;
use std::collections::HashMap;

pub(crate) const LIBRARY_REKORDBOX: &str = "rekordbox";
pub(crate) const LIBRARY_MIXXX: &str = "mixxx";
const MATCH_IMPORTED_SOURCE: &str = "importedSource";
const MATCH_SAME_NAME: &str = "sameName";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MatchedPlaylistCount {
    pub playlist_name: String,
    pub track_count: usize,
    pub duration_ms: u64,
    pub match_kind: &'static str,
}

/// Splits an `import_source` of the form `<library>:<kind>:<id>`; `None`
/// when the library doesn't match or the id is empty. The id may contain
/// colons (Windows paths do), so it is the rest of the string.
pub(crate) fn parse_import_source<'a>(
    source: &'a str,
    library: &str,
) -> Option<(ExternalPlaylistKind, &'a str)> {
    let mut parts = source.trim().splitn(3, ':');
    let source_library = parts.next()?.trim();
    if source_library != library {
        return None;
    }
    let kind = match parts.next()?.trim() {
        "playlist" => ExternalPlaylistKind::Playlist,
        "crate" => ExternalPlaylistKind::Crate,
        "history" => ExternalPlaylistKind::History,
        _ => return None,
    };
    let id = parts.next()?.trim();
    (!id.is_empty()).then_some((kind, id))
}

/// The external playlist matching one app playlist: its imported source
/// first (looked up by id, even when its count is 0), else the first listed
/// playlist of kind `playlist` with the same trimmed name.
pub(crate) fn match_playlist_count(
    import_source: Option<&str>,
    name: &str,
    library: &str,
    mut by_id: impl FnMut(ExternalPlaylistKind, &str) -> BackendResult<Option<(String, usize, u64)>>,
    listed: &[ExternalPlaylistSummary],
) -> BackendResult<Option<MatchedPlaylistCount>> {
    if let Some((kind, id)) = import_source.and_then(|source| parse_import_source(source, library))
        && let Some((playlist_name, track_count, duration_ms)) = by_id(kind, id)?
    {
        return Ok(Some(MatchedPlaylistCount {
            playlist_name,
            track_count,
            duration_ms,
            match_kind: MATCH_IMPORTED_SOURCE,
        }));
    }
    let trimmed = name.trim();
    let found = listed
        .iter()
        .filter(|item| item.kind == ExternalPlaylistKind::Playlist)
        .find(|item| item.name.trim() == trimmed);
    Ok(found.map(|item| MatchedPlaylistCount {
        playlist_name: item.name.trim().to_string(),
        track_count: item.track_count,
        duration_ms: item.duration_ms,
        match_kind: MATCH_SAME_NAME,
    }))
}

fn load_library_counts(
    library: &str,
    playlists: &[(String, String, Option<String>)],
    open_and_list: impl FnOnce() -> BackendResult<(Connection, Vec<ExternalPlaylistSummary>)>,
    by_id: impl Fn(
        &Connection,
        ExternalPlaylistKind,
        &str,
    ) -> BackendResult<Option<(String, usize, u64)>>,
) -> (bool, HashMap<String, MatchedPlaylistCount>) {
    let Ok((conn, listed)) = open_and_list() else {
        return (false, HashMap::new());
    };
    let mut counts = HashMap::new();
    for (id, name, import_source) in playlists {
        let matched = match_playlist_count(
            import_source.as_deref(),
            name,
            library,
            |kind, external_id| by_id(&conn, kind, external_id),
            &listed,
        );
        match matched {
            Ok(Some(count)) => {
                counts.insert(id.clone(), count);
            }
            Ok(None) => {}
            Err(err) => {
                crate::logging::debug(
                    "export-counts",
                    format!("{library} count for {name} failed: {err:?}"),
                );
            }
        }
    }
    (true, counts)
}

impl BackendService {
    pub fn get_batch_export_library_counts(
        &self,
        req: GetBatchExportLibraryCountsRequest,
    ) -> BackendResult<BatchExportLibraryCountsData> {
        let requested = |library: &str| {
            req.libraries
                .iter()
                .any(|item| item.trim().eq_ignore_ascii_case(library))
        };
        let want_rekordbox = requested(LIBRARY_REKORDBOX);
        let want_mixxx = requested(LIBRARY_MIXXX);

        let conn = self.db.connect()?;
        let mut stmt = conn.prepare("SELECT id, name, import_source FROM playlists")?;
        let playlists: Vec<(String, String, Option<String>)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .filter_map(|row| row.ok())
            .collect();

        let (rekordbox_available, rekordbox_counts) = if want_rekordbox {
            load_library_counts(
                LIBRARY_REKORDBOX,
                &playlists,
                || {
                    let (_, external) = open_rekordbox_db(None)?;
                    let (items, _) = list_rekordbox_playlists_from(&external)?;
                    Ok((external, items))
                },
                rekordbox_playlist_count_by_id,
            )
        } else {
            (false, HashMap::new())
        };
        let (mixxx_available, mixxx_counts) = if want_mixxx {
            load_library_counts(
                LIBRARY_MIXXX,
                &playlists,
                || {
                    let external = open_mixxx_db(None)?;
                    let items = list_mixxx_playlists_from(&external)?;
                    Ok((external, items))
                },
                mixxx_playlist_count_by_id,
            )
        } else {
            (false, HashMap::new())
        };

        let to_count = |matched: &MatchedPlaylistCount| BatchExportLibraryPlaylistCount {
            playlist_name: matched.playlist_name.clone(),
            track_count: matched.track_count,
            duration_ms: matched.duration_ms,
            match_kind: matched.match_kind.to_string(),
        };
        let rows = playlists
            .iter()
            .map(|(playlist_id, _, _)| BatchExportLibraryCountRow {
                playlist_id: playlist_id.clone(),
                rekordbox: rekordbox_counts.get(playlist_id).map(to_count),
                mixxx: mixxx_counts.get(playlist_id).map(to_count),
            })
            .collect();

        Ok(BatchExportLibraryCountsData {
            rekordbox_available,
            mixxx_available,
            rows,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(
        id: &str,
        name: &str,
        kind: ExternalPlaylistKind,
        count: usize,
        duration_ms: u64,
    ) -> ExternalPlaylistSummary {
        ExternalPlaylistSummary {
            id: id.to_string(),
            name: name.to_string(),
            kind,
            track_count: count,
            duration_ms,
            existing_playlist: None,
            note_text: String::new(),
        }
    }

    #[test]
    fn imported_source_wins_even_when_empty() {
        let listed = vec![listed(
            "1",
            "Same",
            ExternalPlaylistKind::Playlist,
            5,
            250_000,
        )];
        let matched = match_playlist_count(
            Some("rekordbox:playlist:42"),
            "Same",
            "rekordbox",
            |kind, id| {
                assert_eq!(kind, ExternalPlaylistKind::Playlist);
                assert_eq!(id, "42");
                Ok(Some(("Imported".to_string(), 0, 123_000)))
            },
            &listed,
        )
        .unwrap()
        .unwrap();
        assert_eq!(matched.playlist_name, "Imported");
        assert_eq!(matched.track_count, 0);
        assert_eq!(matched.duration_ms, 123_000);
        assert_eq!(matched.match_kind, "importedSource");
    }

    #[test]
    fn missing_imported_source_falls_back_to_same_name() {
        let listed = vec![
            listed("1", "Same", ExternalPlaylistKind::Crate, 9, 900_000),
            listed("2", "  Same ", ExternalPlaylistKind::Playlist, 3, 333_000),
            listed("3", "Same", ExternalPlaylistKind::Playlist, 7, 777_000),
        ];
        let matched = match_playlist_count(
            Some("mixxx:playlist:99"),
            "Same",
            "mixxx",
            |_, _| Ok(None),
            &listed,
        )
        .unwrap()
        .unwrap();
        assert_eq!(matched.playlist_name, "Same");
        assert_eq!(matched.track_count, 3);
        assert_eq!(matched.duration_ms, 333_000);
        assert_eq!(matched.match_kind, "sameName");
    }

    #[test]
    fn wrong_library_source_is_ignored_and_no_match_is_none() {
        let listed = vec![listed(
            "1",
            "Other",
            ExternalPlaylistKind::Playlist,
            3,
            300_000,
        )];
        let mut called = false;
        let matched = match_playlist_count(
            Some("rekordbox:playlist:42"),
            "Missing",
            "mixxx",
            |_, _| {
                called = true;
                Ok(None)
            },
            &listed,
        )
        .unwrap();
        assert!(matched.is_none());
        assert!(!called);
    }
}
