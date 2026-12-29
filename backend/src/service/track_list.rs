//! Search and column sort shared by every paginated track list (Library,
//! playlists, USB playlists and history).
//!
//! Both run server-side over the whole list before paging, so they span rows
//! the frontend has not loaded yet. The frontend only sends the search text,
//! column key and direction.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::i18n::tr;
use crate::models::{GetSelectionDurationData, SortedAs, Track, UsbTrack};
use crate::utils::LeftOut;

use super::key_notation;

/// The fields a track list searches and sorts by.
pub(crate) trait ListTrack {
    /// The stable key used when this row is selected. Playlist entries can
    /// share a track id, so playlist rows use their occurrence-specific entry id.
    fn selection_id(&self) -> &str;
    /// The row's `id`: the track's, the same on each of its playlist entries.
    fn track_id(&self) -> &str;
    fn title(&self) -> &str;
    fn artist(&self) -> &str;
    fn album(&self) -> Option<&str>;
    fn year(&self) -> Option<u32>;
    fn genre(&self) -> Option<&str>;
    fn rating(&self) -> u8;
    fn color_id(&self) -> u8;
    fn format_ext(&self) -> Option<&str>;
    fn sample_rate_hz(&self) -> Option<u32>;
    fn bit_depth(&self) -> Option<u8>;
    fn bpm(&self) -> Option<f64>;
    fn duration_ms(&self) -> Option<u64>;
    fn key(&self) -> Option<&str>;
    fn file_size_bytes(&self) -> Option<i64>;
}

macro_rules! impl_list_track {
    ($ty:ty, $track:ident => $selection_id:expr) => {
        impl ListTrack for $ty {
            fn selection_id(&self) -> &str {
                let $track = self;
                $selection_id
            }
            fn track_id(&self) -> &str {
                &self.id
            }
            fn title(&self) -> &str {
                &self.title
            }
            fn artist(&self) -> &str {
                &self.artist
            }
            fn album(&self) -> Option<&str> {
                self.album.as_deref()
            }
            fn year(&self) -> Option<u32> {
                self.year
            }
            fn genre(&self) -> Option<&str> {
                self.genre.as_deref()
            }
            fn rating(&self) -> u8 {
                self.rating
            }
            fn color_id(&self) -> u8 {
                self.color_id
            }
            fn format_ext(&self) -> Option<&str> {
                self.format_ext.as_deref()
            }
            fn sample_rate_hz(&self) -> Option<u32> {
                self.sample_rate_hz
            }
            fn bit_depth(&self) -> Option<u8> {
                self.bit_depth
            }
            fn bpm(&self) -> Option<f64> {
                self.bpm
            }
            fn duration_ms(&self) -> Option<u64> {
                self.duration_ms
            }
            fn key(&self) -> Option<&str> {
                self.key.as_deref()
            }
            fn file_size_bytes(&self) -> Option<i64> {
                self.file_size_bytes
            }
        }
    };
}

impl_list_track!(Track, track => track.entry_id.as_deref().unwrap_or(&track.id));
impl_list_track!(UsbTrack, track => track.entry_id.as_deref().unwrap_or(&track.id));

/// A list of references sorts and searches as the tracks do.
impl<T: ListTrack> ListTrack for &T {
    fn selection_id(&self) -> &str {
        (*self).selection_id()
    }
    fn track_id(&self) -> &str {
        (*self).track_id()
    }
    fn title(&self) -> &str {
        (*self).title()
    }
    fn artist(&self) -> &str {
        (*self).artist()
    }
    fn album(&self) -> Option<&str> {
        (*self).album()
    }
    fn year(&self) -> Option<u32> {
        (*self).year()
    }
    fn genre(&self) -> Option<&str> {
        (*self).genre()
    }
    fn rating(&self) -> u8 {
        (*self).rating()
    }
    fn color_id(&self) -> u8 {
        (*self).color_id()
    }
    fn format_ext(&self) -> Option<&str> {
        (*self).format_ext()
    }
    fn sample_rate_hz(&self) -> Option<u32> {
        (*self).sample_rate_hz()
    }
    fn bit_depth(&self) -> Option<u8> {
        (*self).bit_depth()
    }
    fn bpm(&self) -> Option<f64> {
        (*self).bpm()
    }
    fn duration_ms(&self) -> Option<u64> {
        (*self).duration_ms()
    }
    fn key(&self) -> Option<&str> {
        (*self).key()
    }
    fn file_size_bytes(&self) -> Option<i64> {
        (*self).file_size_bytes()
    }
}

/// A track where the list last sorted it: `was` has the values it had then, of
/// the fields an edit changes.
struct Placed<'a, T> {
    track: &'a T,
    was: Option<&'a SortedAs>,
}

impl<T: ListTrack> ListTrack for Placed<'_, T> {
    fn selection_id(&self) -> &str {
        self.track.selection_id()
    }
    fn track_id(&self) -> &str {
        self.track.track_id()
    }
    fn title(&self) -> &str {
        self.track.title()
    }
    fn artist(&self) -> &str {
        self.track.artist()
    }
    fn album(&self) -> Option<&str> {
        self.track.album()
    }
    fn year(&self) -> Option<u32> {
        self.was.map_or_else(|| self.track.year(), |was| was.year)
    }
    fn genre(&self) -> Option<&str> {
        self.was
            .map_or_else(|| self.track.genre(), |was| was.genre.as_deref())
    }
    fn rating(&self) -> u8 {
        self.was
            .map_or_else(|| self.track.rating(), |was| was.rating)
    }
    fn color_id(&self) -> u8 {
        self.was
            .map_or_else(|| self.track.color_id(), |was| was.color_id)
    }
    fn format_ext(&self) -> Option<&str> {
        self.track.format_ext()
    }
    fn sample_rate_hz(&self) -> Option<u32> {
        self.track.sample_rate_hz()
    }
    fn bit_depth(&self) -> Option<u8> {
        self.track.bit_depth()
    }
    fn bpm(&self) -> Option<f64> {
        self.was.map_or_else(|| self.track.bpm(), |was| was.bpm)
    }
    fn duration_ms(&self) -> Option<u64> {
        self.track.duration_ms()
    }
    fn key(&self) -> Option<&str> {
        self.was
            .map_or_else(|| self.track.key(), |was| was.key.as_deref())
    }
    fn file_size_bytes(&self) -> Option<i64> {
        self.track.file_size_bytes()
    }
}

/// Track count and summed file size of a whole list, taken before the search
/// filter: what an export of it copies, shown in the list's heading. Tracks
/// without a known size add nothing.
pub(crate) fn list_totals<T: ListTrack>(tracks: &[T]) -> (usize, u64) {
    let size_bytes = tracks
        .iter()
        .filter_map(|track| track.file_size_bytes())
        .filter(|&size| size > 0)
        .map(|size| size as u64)
        .sum();
    (tracks.len(), size_bytes)
}

/// Summed length of `tracks` and how many had none: the "Total time" of a
/// list and its "(N without length)". A length of 0 counts as none.
pub(crate) fn duration_totals<'a, T: ListTrack + 'a>(
    tracks: impl IntoIterator<Item = &'a T>,
) -> (u64, usize) {
    duration_totals_where(tracks, |_| true)
}

/// `duration_totals` for a list whose rule leaves some lengths out: a track
/// `counts` rejects adds nothing and is one more without length.
pub(crate) fn duration_totals_where<'a, T: ListTrack + 'a>(
    tracks: impl IntoIterator<Item = &'a T>,
    counts: impl Fn(&T) -> bool,
) -> (u64, usize) {
    tracks.into_iter().fold((0, 0), |(total, unknown), track| {
        match track.duration_ms().filter(|&d| d > 0 && counts(track)) {
            Some(d) => (total + d, unknown),
            None => (total, unknown + 1),
        }
    })
}

/// The selection bar's time: the tracks of `tracks` whose selection key is
/// in `ids`, each selected row once, summed over those `counts` accepts --
/// the rule of that list's own "Total time". USB playlist entries use an
/// occurrence-specific key, so repeated tracks count independently.
pub(crate) fn selection_duration<T: ListTrack>(
    tracks: &[T],
    ids: &[String],
    counts: impl Fn(&T) -> bool,
    left_out: LeftOut,
) -> GetSelectionDurationData {
    let mut wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let selected: Vec<&T> = tracks
        .iter()
        .filter(|track| wanted.remove(track.selection_id()))
        .collect();
    let (total_duration_ms, duration_unknown_count) =
        duration_totals_where(selected.iter().copied(), counts);
    GetSelectionDurationData {
        total_duration_ms,
        duration_unknown_count,
        track_count: selected.len(),
        duration_unknown_text: if duration_unknown_count == 0 {
            String::new()
        } else {
            match left_out {
                LeftOut::NoLength => tr::selection_bar_duration_unknown(duration_unknown_count),
                LeftOut::NotAnalyzed => {
                    tr::selection_bar_duration_unanalyzed(duration_unknown_count)
                }
            }
            .render()
        },
        duration_text: if total_duration_ms == 0 {
            String::new()
        } else {
            let duration = crate::utils::duration_text(total_duration_ms);
            if duration_unknown_count == 0 {
                tr::selection_bar_duration(duration)
            } else {
                tr::selection_bar_duration_at_least(duration)
            }
            .render()
        },
    }
}

/// A search over title, artist, album, genre and year. Each word of the text
/// must appear, case-insensitively, in one of those fields, so a query may mix
/// them in any order ("techno 2009", "Artist Title"). Blank text matches
/// every track.
#[derive(Debug, Clone)]
pub(crate) struct TrackQuery {
    lowered: String,
}

impl TrackQuery {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            lowered: text.trim().to_lowercase(),
        }
    }

    /// Whether the search is blank: it matches every track.
    pub(crate) fn is_empty(&self) -> bool {
        self.lowered.is_empty()
    }

    pub(crate) fn matches<T: ListTrack>(&self, track: &T) -> bool {
        self.is_empty() || self.matches_text(&Self::search_text(track))
    }

    /// The text a search looks in: the searched fields, lowercased, one per
    /// line. A list kept between searches keeps it with each track.
    pub(crate) fn search_text<T: ListTrack>(track: &T) -> String {
        let year = track.year().map(|y| y.to_string()).unwrap_or_default();
        [
            track.title(),
            track.artist(),
            track.album().unwrap_or_default(),
            track.genre().unwrap_or_default(),
            &year,
        ]
        .map(str::to_lowercase)
        .join("\n")
    }

    /// Whether every word of the search is in one of the fields of
    /// `search_text`. A word never holds a line break, so one found in the
    /// whole text lies inside a single field.
    pub(crate) fn matches_text(&self, text: &str) -> bool {
        self.lowered
            .split_whitespace()
            .all(|word| text.contains(word))
    }

    pub(crate) fn retain<T: ListTrack>(&self, items: &mut Vec<T>) {
        if !self.is_empty() {
            items.retain(|track| self.matches(track));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    Title,
    Artist,
    Album,
    Genre,
    Year,
    Format,
    SampleRate,
    BitDepth,
    Bpm,
    DurationMs,
    Key,
    Rating,
    Color,
}

impl SortColumn {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "title" => Self::Title,
            "artist" => Self::Artist,
            "album" => Self::Album,
            "genre" => Self::Genre,
            "year" => Self::Year,
            "format" => Self::Format,
            "sampleRate" => Self::SampleRate,
            "bitDepth" => Self::BitDepth,
            "bpm" => Self::Bpm,
            "durationMs" => Self::DurationMs,
            "key" => Self::Key,
            "rating" => Self::Rating,
            "color" => Self::Color,
            _ => return None,
        })
    }

    /// Strings compare case-insensitively, missing year/bpm/duration/rating count as 0,
    /// colours follow rekordbox's order after none, `artist` is tie-broken by title, and keys follow the Camelot wheel with
    /// unknown keys last.
    fn compare<T: ListTrack>(self, a: &T, b: &T) -> Ordering {
        match self {
            Self::Title | Self::Artist | Self::Album | Self::Genre | Self::Format => {
                self.text_key(a).cmp(&self.text_key(b))
            }
            Self::Year => a.year().unwrap_or(0).cmp(&b.year().unwrap_or(0)),
            Self::SampleRate => a
                .sample_rate_hz()
                .unwrap_or(0)
                .cmp(&b.sample_rate_hz().unwrap_or(0)),
            Self::BitDepth => a.bit_depth().unwrap_or(0).cmp(&b.bit_depth().unwrap_or(0)),
            Self::Bpm => a
                .bpm()
                .unwrap_or(0.0)
                .partial_cmp(&b.bpm().unwrap_or(0.0))
                .unwrap_or(Ordering::Equal),
            Self::DurationMs => a
                .duration_ms()
                .unwrap_or(0)
                .cmp(&b.duration_ms().unwrap_or(0)),
            Self::Key => key_notation::compare_keys(a.key(), b.key()),
            Self::Rating => a.rating().cmp(&b.rating()),
            Self::Color => a.color_id().cmp(&b.color_id()),
        }
    }
}

impl SortColumn {
    fn is_text(self) -> bool {
        matches!(
            self,
            Self::Title | Self::Artist | Self::Album | Self::Genre | Self::Format
        )
    }

    /// A text column's key, lowercased once per track rather than on every
    /// comparison: the same order as `compare`. None for the other columns.
    fn text_key<T: ListTrack>(self, track: &T) -> Option<(String, String)> {
        let ci = |value: Option<&str>| value.unwrap_or_default().to_lowercase();
        Some(match self {
            Self::Title => (ci(Some(track.title())), String::new()),
            Self::Artist => (ci(Some(track.artist())), ci(Some(track.title()))),
            Self::Album => (ci(track.album()), String::new()),
            Self::Genre => (ci(track.genre()), String::new()),
            Self::Format => (ci(track.format_ext()), String::new()),
            Self::Year
            | Self::SampleRate
            | Self::BitDepth
            | Self::Bpm
            | Self::DurationMs
            | Self::Key
            | Self::Rating
            | Self::Color => {
                return None;
            }
        })
    }
}

/// The rows of a `total`-row list a page request takes: from `offset` (none:
/// the start), `limit` rows (`0`: the rest of the list). The one paging rule
/// of the track-list commands.
pub(crate) fn page_range(
    total: usize,
    offset: Option<usize>,
    limit: usize,
) -> std::ops::Range<usize> {
    let start = offset.unwrap_or(0).min(total);
    let end = match limit {
        0 => total,
        limit => start.saturating_add(limit).min(total),
    };
    start..end
}

/// Whether `key` is a column sort key `TrackSort` sorts by.
#[cfg(test)]
pub(crate) fn is_sort_key(key: &str) -> bool {
    SortColumn::parse(key).is_some()
}

/// A requested column sort: `sort_by` is one of `title` | `artist` | `album` |
/// `genre` | `year` | `format` | `bpm` | `durationMs` | `key` | `rating` |
/// `color`, `sort_dir` is `asc` (default) or
/// `desc`. An absent or unknown column leaves the caller's natural order
/// (file path, playlist position or PDB entry order) untouched.
#[derive(Debug, Clone)]
pub(crate) struct TrackSort<'a> {
    /// Trimmed request value.
    by: &'a str,
    /// Trimmed request value.
    dir: &'a str,
    /// Tracks kept in the place their earlier values gave them, by id.
    was: HashMap<&'a str, &'a SortedAs>,
}

impl<'a> TrackSort<'a> {
    pub(crate) fn new(sort_by: Option<&'a str>, sort_dir: Option<&'a str>) -> Self {
        Self {
            by: sort_by.map(str::trim).unwrap_or_default(),
            dir: sort_dir.map(str::trim).unwrap_or_default(),
            was: HashMap::new(),
        }
    }

    /// Sorts the tracks in `sorted_as` by the values given there, so a page
    /// read after an edit continues the order the pages before it had.
    pub(crate) fn keeping(mut self, sorted_as: &'a [SortedAs]) -> Self {
        self.was = sorted_as.iter().map(|was| (was.id.as_str(), was)).collect();
        self
    }

    fn placed<'t, T: ListTrack>(&'t self, track: &'t T) -> Placed<'t, T> {
        Placed {
            track,
            was: self.was.get(track.track_id()).copied(),
        }
    }

    /// Stable in-place sort, so rows with equal keys keep the caller's order.
    pub(crate) fn apply<T: ListTrack>(&self, items: &mut [T]) {
        let Some(column) = SortColumn::parse(self.by) else {
            return;
        };
        let desc = self.dir == "desc";
        if column.is_text() {
            // Stable, as `sort_by`.
            if desc {
                items.sort_by_cached_key(|track| {
                    std::cmp::Reverse(column.text_key(&self.placed(track)))
                });
            } else {
                items.sort_by_cached_key(|track| column.text_key(&self.placed(track)));
            }
            return;
        }
        items.sort_by(|a, b| {
            let ord = column.compare(&self.placed(a), &self.placed(b));
            if desc { ord.reverse() } else { ord }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, bpm: Option<f64>, key: Option<&str>) -> UsbTrack {
        UsbTrack {
            title: title.to_string(),
            artist: artist.to_string(),
            bpm,
            key: key.map(str::to_string),
            ..UsbTrack::default()
        }
    }

    fn titles(items: &[UsbTrack]) -> Vec<&str> {
        items.iter().map(|t| t.title.as_str()).collect()
    }

    fn timed(id: &str, duration_ms: Option<u64>) -> UsbTrack {
        UsbTrack {
            id: id.to_string(),
            duration_ms,
            ..UsbTrack::default()
        }
    }

    #[test]
    fn duration_totals_counts_only_known_positive_durations() {
        let tracks = [
            timed("1", Some(200_000)),
            timed("2", Some(100_000)),
            timed("3", Some(0)),
            timed("4", None),
        ];
        assert_eq!(duration_totals(&tracks), (300_000, 2));
    }

    #[test]
    fn selection_duration_takes_each_ticked_id_once() {
        // "1" twice, as a history can list it; "gone" isn't in the list.
        let tracks = [
            timed("1", Some(200_000)),
            timed("2", None),
            timed("1", Some(200_000)),
            timed("3", Some(100_000)),
        ];
        let ids = ["1", "2", "gone"].map(String::from);
        let data = selection_duration(&tracks, &ids, |_| true, LeftOut::NoLength);
        assert_eq!(data.total_duration_ms, 200_000);
        assert_eq!(data.duration_unknown_count, 1);
        assert_eq!(data.track_count, 2);
        assert_eq!(
            data.duration_unknown_text,
            "1 of the selected tracks has no length yet"
        );
        // `counts` leaves a track's length out without unticking it; the
        // library's rule says why.
        let data = selection_duration(&tracks, &ids, |track| track.id != "1", LeftOut::NotAnalyzed);
        assert_eq!((data.total_duration_ms, data.track_count), (0, 2));
        assert_eq!(
            data.duration_unknown_text,
            "2 of the selected tracks are not analyzed yet"
        );
    }

    #[test]
    fn query_matches_title_artist_album_case_insensitively_and_across_fields() {
        let mut with_album = track("Night Drive", "Example Artist", None, None);
        with_album.album = Some("Demo Album".into());
        with_album.genre = Some("Deep Techno".into());
        with_album.year = Some(2009);
        let mut items = vec![with_album, track("Other", "Someone Else", None, None)];
        for text in [
            "night",
            " EXAMPLE ",
            "demo album",
            "drive example",
            "techno",
            "2009",
            "techno 2009 night",
            "artist drive",
        ] {
            assert!(TrackQuery::new(text).matches(&items[0]), "{text}");
            assert!(!TrackQuery::new(text).matches(&items[1]), "{text}");
        }
        // Every word has to match somewhere.
        assert!(!TrackQuery::new("techno 1994").matches(&items[0]));
        TrackQuery::new("  ").retain(&mut items);
        assert_eq!(items.len(), 2);
        TrackQuery::new("someone").retain(&mut items);
        assert_eq!(titles(&items), ["Other"]);
        assert!(TrackQuery::new(" \t ").is_empty());
        assert!(TrackQuery::new(" Mixed Case ").matches_text("mixed\ncase"));
    }

    #[test]
    fn absent_or_unknown_column_keeps_natural_order() {
        let original = vec![
            track("b", "", None, None),
            track("a", "", None, None),
            track("c", "", None, None),
        ];
        for sort in [
            TrackSort::new(None, Some("desc")),
            TrackSort::new(Some("  "), None),
            TrackSort::new(Some("rating"), Some("asc")),
        ] {
            let mut items = original.clone();
            sort.apply(&mut items);
            assert_eq!(titles(&items), ["b", "a", "c"]);
        }
    }

    #[test]
    fn title_is_case_insensitive_and_desc_reverses() {
        let mut items = vec![
            track("beta", "", None, None),
            track("Alpha", "", None, None),
            track("gamma", "", None, None),
        ];
        TrackSort::new(Some(" title "), None).apply(&mut items);
        assert_eq!(titles(&items), ["Alpha", "beta", "gamma"]);
        TrackSort::new(Some("title"), Some(" desc ")).apply(&mut items);
        assert_eq!(titles(&items), ["gamma", "beta", "Alpha"]);
    }

    #[test]
    fn artist_ties_break_by_title() {
        let mut items = vec![
            track("Second", "Example Artist", None, None),
            track("Only", "Another Artist", None, None),
            track("first", "example artist", None, None),
        ];
        TrackSort::new(Some("artist"), None).apply(&mut items);
        assert_eq!(titles(&items), ["Only", "first", "Second"]);
    }

    #[test]
    fn missing_bpm_sorts_as_zero() {
        let mut items = vec![
            track("fast", "", Some(174.0), None),
            track("unknown", "", None, None),
            track("slow", "", Some(90.0), None),
        ];
        TrackSort::new(Some("bpm"), None).apply(&mut items);
        assert_eq!(titles(&items), ["unknown", "slow", "fast"]);
    }

    #[test]
    fn missing_year_sorts_as_zero() {
        let with_year = |title: &str, year: Option<u32>| UsbTrack {
            year,
            ..track(title, "", None, None)
        };
        let mut items = vec![
            with_year("newer", Some(2021)),
            with_year("unknown", None),
            with_year("older", Some(1994)),
        ];
        TrackSort::new(Some("year"), None).apply(&mut items);
        assert_eq!(titles(&items), ["unknown", "older", "newer"]);
    }

    #[test]
    fn sample_rate_and_bit_depth_sort_numerically() {
        let with = |title: &str, sample_rate_hz: Option<u32>, bit_depth: Option<u8>| UsbTrack {
            sample_rate_hz,
            bit_depth,
            ..track(title, "", None, None)
        };
        let items = || {
            vec![
                with("cd", Some(44_100), Some(16)),
                with("hires", Some(96_000), Some(24)),
                with("unknown", None, None),
            ]
        };
        let mut sorted = items();
        TrackSort::new(Some("sampleRate"), None).apply(&mut sorted);
        assert_eq!(titles(&sorted), ["unknown", "cd", "hires"]);
        let mut sorted = items();
        TrackSort::new(Some("bitDepth"), Some("desc")).apply(&mut sorted);
        assert_eq!(titles(&sorted), ["hires", "cd", "unknown"]);
    }

    #[test]
    fn genre_is_case_insensitive_with_missing_first() {
        let with_genre = |title: &str, genre: Option<&str>| UsbTrack {
            genre: genre.map(str::to_string),
            ..track(title, "", None, None)
        };
        let mut items = vec![
            with_genre("techno", Some("Techno")),
            with_genre("unknown", None),
            with_genre("house", Some("house")),
        ];
        TrackSort::new(Some("genre"), None).apply(&mut items);
        assert_eq!(titles(&items), ["unknown", "house", "techno"]);
        TrackSort::new(Some("genre"), Some("desc")).apply(&mut items);
        assert_eq!(titles(&items), ["techno", "house", "unknown"]);
    }

    #[test]
    fn rating_sorts_unrated_first() {
        let rated = |title: &str, rating: u8| UsbTrack {
            rating,
            ..track(title, "", None, None)
        };
        let mut items = vec![rated("five", 5), rated("none", 0), rated("two", 2)];
        TrackSort::new(Some("rating"), None).apply(&mut items);
        assert_eq!(titles(&items), ["none", "two", "five"]);
        TrackSort::new(Some("rating"), Some("desc")).apply(&mut items);
        assert_eq!(titles(&items), ["five", "two", "none"]);
    }

    #[test]
    fn an_edited_track_keeps_the_place_it_was_sorted_to() {
        let rows = |edited: u8| {
            [("a", 0), ("b", edited), ("c", 0), ("d", 3)].map(|(id, rating)| UsbTrack {
                id: id.to_string(),
                genre: Some(id.to_string()),
                rating,
                ..UsbTrack::default()
            })
        };
        let ids = |rows: &[UsbTrack]| rows.iter().map(|t| t.id.clone()).collect::<String>();
        let was = [SortedAs {
            id: "b".to_string(),
            genre: Some("z".to_string()),
            ..SortedAs::default()
        }];

        let mut tracks = rows(5);
        TrackSort::new(Some("rating"), None).apply(&mut tracks);
        assert_eq!(ids(&tracks), "acdb");
        let mut tracks = rows(5);
        TrackSort::new(Some("rating"), None)
            .keeping(&was)
            .apply(&mut tracks);
        assert_eq!(ids(&tracks), "abcd");
        TrackSort::new(Some("genre"), Some("desc"))
            .keeping(&was)
            .apply(&mut tracks);
        assert_eq!(ids(&tracks), "bdca");
    }

    #[test]
    fn colour_sorts_in_rekordbox_order_after_none() {
        let coloured = |title: &str, color_id: u8| UsbTrack {
            color_id,
            ..track(title, "", None, None)
        };
        let mut items = vec![
            coloured("purple", 8),
            coloured("none", 0),
            coloured("pink", 1),
        ];
        TrackSort::new(Some("color"), None).apply(&mut items);
        assert_eq!(titles(&items), ["none", "pink", "purple"]);
    }

    #[test]
    fn key_follows_the_wheel_with_unknown_last() {
        let mut items = vec![
            track("none", "", None, None),
            track("2A", "", None, Some("2A")),
            track("1A", "", None, Some("1A")),
        ];
        TrackSort::new(Some("key"), None).apply(&mut items);
        assert_eq!(titles(&items), ["1A", "2A", "none"]);
    }

    #[test]
    fn page_range_starts_at_offset_and_stops_at_the_end() {
        assert_eq!(page_range(10, None, 3), 0..3);
        assert_eq!(page_range(10, Some(8), 3), 8..10);
        assert_eq!(page_range(10, Some(20), 3), 10..10);
        assert_eq!(page_range(10, Some(4), 0), 4..10);
        assert_eq!(page_range(9000, None, 6000), 0..6000);
        assert_eq!(page_range(9000, Some(10), usize::MAX), 10..9000);
    }
}
