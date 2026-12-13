//! Finding text in the rows a diff draws.

use std::collections::HashMap;
use std::ops::Range;

use gpui::HighlightStyle;
use rgitui_ui::TextKey;

use crate::row_view::{INCOMING_SCOPE, NEW_SCOPE, OLD_SCOPE, RESULT_SCOPE, UNIFIED_SCOPE};
use crate::text_select::SourceRows;
use crate::views::RowSet;

/// The most matches a single query collects. A one-character query on a
/// screenshot-sized diff can otherwise allocate a match per byte.
pub(crate) const MAX_MATCHES: usize = 10_000;

/// One occurrence of the query in a drawn row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindMatch {
    /// The text scope the row draws in: unified, old, new, result or incoming.
    pub scope: u64,
    pub row: u32,
    /// Byte range in the row's drawn text.
    pub range: Range<usize>,
}

/// The find bar's state: what was typed, where the matches are, and which one
/// is current.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FindState {
    pub open: bool,
    pub case_sensitive: bool,
    pub query: String,
    pub matches: Vec<FindMatch>,
    pub current: Option<usize>,
    /// The rows changed since the matches were computed.
    pub dirty: bool,
    /// The row set the matches were computed for.
    pub row_set: Option<RowSet>,
    /// The input should take focus when the bar next renders.
    pub pending_focus: bool,
}

impl FindState {
    /// Move to the next match, wrapping around. With no current match, the
    /// first one is selected.
    pub(crate) fn next(&mut self) {
        let Some(last) = self.matches.len().checked_sub(1) else {
            self.current = None;
            return;
        };
        self.current = Some(match self.current {
            Some(ix) if ix < last => ix + 1,
            Some(_) => 0,
            None => 0,
        });
    }

    /// Move to the previous match, wrapping around. With no current match,
    /// the last one is selected.
    pub(crate) fn prev(&mut self) {
        let Some(last) = self.matches.len().checked_sub(1) else {
            self.current = None;
            return;
        };
        self.current = Some(match self.current {
            Some(0) | None => last,
            Some(ix) => ix.min(last) - 1,
        });
    }

    /// The match currently stepped to, if any.
    pub(crate) fn current_match(&self) -> Option<&FindMatch> {
        self.current.and_then(|ix| self.matches.get(ix))
    }

    /// Replace the matches with a fresh search, keeping the same match
    /// selected when it still exists and the first one otherwise.
    pub(crate) fn adopt(&mut self, matches: Vec<FindMatch>) {
        let previous = self.current_match().cloned();
        self.matches = matches;
        self.current = previous
            .and_then(|match_| self.matches.iter().position(|it| *it == match_))
            .or_else(|| (!self.matches.is_empty()).then_some(0));
        self.dirty = false;
    }
}

/// The text scopes each row set draws in.
pub(crate) fn scopes_for(row_set: RowSet) -> &'static [u64] {
    match row_set {
        RowSet::Unified | RowSet::File => &[UNIFIED_SCOPE],
        RowSet::Split => &[OLD_SCOPE, NEW_SCOPE],
        RowSet::ThreeWay => &[OLD_SCOPE, RESULT_SCOPE, INCOMING_SCOPE],
        RowSet::Markdown | RowSet::None => &[],
    }
}

/// The find matches, grouped by the row they fall on, with the styles to draw
/// them in.
#[derive(Clone)]
pub(crate) struct FindOverlay {
    ranges: HashMap<(u64, u32), Vec<Range<usize>>>,
    current: Option<(u64, u32, Range<usize>)>,
    match_style: HighlightStyle,
    current_style: HighlightStyle,
}

impl FindOverlay {
    pub(crate) fn new(
        matches: &[FindMatch],
        current: Option<&FindMatch>,
        match_style: HighlightStyle,
        current_style: HighlightStyle,
    ) -> Self {
        let mut ranges: HashMap<(u64, u32), Vec<Range<usize>>> = HashMap::new();
        for found in matches {
            ranges
                .entry((found.scope, found.row))
                .or_default()
                .push(found.range.clone());
        }
        Self {
            ranges,
            current: current.map(|found| (found.scope, found.row, found.range.clone())),
            match_style,
            current_style,
        }
    }

    /// The highlighted ranges of the row `key` draws, with the current match
    /// in its own style.
    pub(crate) fn highlights(&self, key: TextKey) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(ranges) = self.ranges.get(&(key.scope, key.index)) else {
            return Vec::new();
        };
        ranges
            .iter()
            .map(|range| {
                let current = self
                    .current
                    .as_ref()
                    .is_some_and(|(scope, row, current_range)| {
                        *scope == key.scope && *row == key.index && current_range == range
                    });
                (
                    range.clone(),
                    if current {
                        self.current_style
                    } else {
                        self.match_style
                    },
                )
            })
            .collect()
    }
}

/// Find `query` in the rows `rows` draws in `scopes`.
///
/// Rows that are a continuation of a cut-short line are skipped: the line's
/// first row carries the whole searchable text, and searching the pieces too
/// would report the same occurrence once per piece.
pub(crate) fn search_rows(
    rows: &SourceRows,
    scopes: &[u64],
    query: &str,
    case_sensitive: bool,
) -> Vec<FindMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    'rows: for row in 0..rows.len() {
        for &scope in scopes {
            let Some(line) = rows.drawn(scope, row) else {
                continue;
            };
            for range in find_in_text(line.drawn(), query, case_sensitive) {
                matches.push(FindMatch {
                    scope,
                    row: row as u32,
                    range,
                });
                if matches.len() >= MAX_MATCHES {
                    break 'rows;
                }
            }
        }
    }
    matches
}

/// The byte ranges of `query` in `text`.
fn find_in_text(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if case_sensitive {
        return text
            .match_indices(query)
            .map(|(start, matched)| start..start + matched.len())
            .collect();
    }
    // ASCII lowercasing keeps every byte, so offsets map back unchanged.
    if text.is_ascii() && query.is_ascii() {
        let haystack = text.to_ascii_lowercase();
        let needle = query.to_ascii_lowercase();
        return haystack
            .match_indices(&needle)
            .map(|(start, matched)| start..start + matched.len())
            .collect();
    }
    // `char::to_lowercase` can change a character's byte length, so keep a map
    // from the lowercased bytes back to the original ones.
    let (lowered, map) = lower_with_map(text);
    let needle = query.to_lowercase();
    lowered
        .match_indices(&needle)
        .filter_map(|(start, matched)| map_range(&map, start..start + matched.len()))
        .collect()
}

/// `text` lowercased, with `(lowered_start, lowered_len, original_start,
/// original_len)` for every character.
fn lower_with_map(text: &str) -> (String, Vec<(usize, usize, usize, usize)>) {
    let mut lowered = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.chars().count());
    for (original_start, ch) in text.char_indices() {
        let lowered_start = lowered.len();
        let lowered_len = ch.to_lowercase().map(char::len_utf8).sum();
        lowered.extend(ch.to_lowercase());
        map.push((lowered_start, lowered_len, original_start, ch.len_utf8()));
    }
    (lowered, map)
}

/// Map a byte range in the lowercased text back to the original text.
fn map_range(map: &[(usize, usize, usize, usize)], range: Range<usize>) -> Option<Range<usize>> {
    if range.start >= range.end {
        return None;
    }
    let (_, _, original_start, _) = *map.iter().find(|(lower_start, lower_len, _, _)| {
        *lower_start <= range.start && range.start < lower_start + lower_len
    })?;
    let (_, _, last_start, last_len) =
        *map.iter().rev().find(|(lower_start, lower_len, _, _)| {
            *lower_start < range.end && range.end <= lower_start + lower_len
        })?;
    Some(original_start..last_start + last_len)
}

#[cfg(test)]
mod tests {
    use std::ops::Range;
    use std::sync::Arc;

    use super::*;
    use crate::row_view::UNIFIED_SCOPE;
    use crate::styled::StyledLine;
    use crate::{DisplayLineKind, DisplayRow};

    fn rows(lines: &[&str]) -> SourceRows {
        SourceRows::Unified(Arc::new(
            lines
                .iter()
                .map(|text| DisplayRow::Line {
                    old_num: None,
                    new_num: None,
                    styled: StyledLine::plain(*text),
                    kind: DisplayLineKind::Context,
                })
                .collect(),
        ))
    }

    fn rows_with_continuation(first: &str, rest: &str) -> SourceRows {
        SourceRows::Unified(Arc::new(vec![
            DisplayRow::Line {
                old_num: None,
                new_num: None,
                styled: StyledLine::plain(first),
                kind: DisplayLineKind::Context,
            },
            DisplayRow::Continuation {
                text: rest.into(),
                kind: DisplayLineKind::Context,
                chunk: 1,
            },
        ]))
    }

    fn m(row: u32, range: Range<usize>) -> FindMatch {
        FindMatch {
            scope: UNIFIED_SCOPE,
            row,
            range,
        }
    }

    #[test]
    fn empty_query_has_no_matches() {
        assert!(search_rows(&rows(&["alpha", "beta"]), &[UNIFIED_SCOPE], "", false).is_empty());
    }

    #[test]
    fn case_sensitive_matches_exact_substring() {
        let hits = search_rows(&rows(&["Alpha alpha"]), &[UNIFIED_SCOPE], "alpha", true);
        assert_eq!(hits, vec![m(0, 6..11)]);
    }

    #[test]
    fn case_insensitive_matches_both_cases() {
        let hits = search_rows(&rows(&["Alpha alpha"]), &[UNIFIED_SCOPE], "alpha", false);
        assert_eq!(hits, vec![m(0, 0..5), m(0, 6..11)]);
    }

    #[test]
    fn case_insensitive_maps_unicode_back_to_original_bytes() {
        let hits = search_rows(&rows(&["Ärger ärger"]), &[UNIFIED_SCOPE], "ärger", false);
        assert_eq!(hits, vec![m(0, 0..6), m(0, 7..13)]);
    }

    #[test]
    fn continuation_rows_are_not_searched_twice() {
        let hits = search_rows(
            &rows_with_continuation("abcdef", "ghijkl"),
            &[UNIFIED_SCOPE],
            "def",
            false,
        );
        assert_eq!(hits, vec![m(0, 3..6)]);
    }

    #[test]
    fn matches_are_capped() {
        let long = "a".repeat(20_000);
        let hits = search_rows(&rows(&[long.as_str()]), &[UNIFIED_SCOPE], "a", false);
        assert_eq!(hits.len(), MAX_MATCHES);
    }

    #[test]
    fn next_wraps_from_last_to_first() {
        let mut state = FindState {
            matches: vec![m(0, 0..1), m(1, 0..1)],
            current: Some(1),
            ..Default::default()
        };
        state.next();
        assert_eq!(state.current, Some(0));
    }

    #[test]
    fn prev_wraps_from_first_to_last() {
        let mut state = FindState {
            matches: vec![m(0, 0..1), m(1, 0..1)],
            current: Some(0),
            ..Default::default()
        };
        state.prev();
        assert_eq!(state.current, Some(1));
    }

    #[test]
    fn empty_matches_leave_current_none() {
        let mut state = FindState::default();
        state.next();
        assert_eq!(state.current, None);
        state.prev();
        assert_eq!(state.current, None);
    }

    #[test]
    fn scopes_follow_the_row_set() {
        use crate::row_view::{INCOMING_SCOPE, NEW_SCOPE, OLD_SCOPE, RESULT_SCOPE};
        use crate::views::RowSet;

        assert_eq!(scopes_for(RowSet::Unified), &[UNIFIED_SCOPE]);
        assert_eq!(scopes_for(RowSet::Split), &[OLD_SCOPE, NEW_SCOPE]);
        assert_eq!(
            scopes_for(RowSet::ThreeWay),
            &[OLD_SCOPE, RESULT_SCOPE, INCOMING_SCOPE]
        );
        assert_eq!(scopes_for(RowSet::File), &[UNIFIED_SCOPE]);
        assert!(scopes_for(RowSet::Markdown).is_empty());
    }

    #[test]
    fn adopt_keeps_the_same_match_selected() {
        let mut state = FindState {
            matches: vec![m(0, 0..1), m(1, 0..2), m(2, 0..3)],
            current: Some(1),
            ..Default::default()
        };
        state.adopt(vec![m(1, 0..2), m(2, 0..3)]);
        assert_eq!(state.current, Some(0));
    }

    #[test]
    fn adopt_falls_back_to_the_first_match() {
        let mut state = FindState {
            matches: vec![m(9, 0..1)],
            current: Some(0),
            ..Default::default()
        };
        state.adopt(vec![m(0, 0..1), m(1, 0..1)]);
        assert_eq!(state.current, Some(0));
    }

    #[test]
    fn adopt_empty_clears_current() {
        let mut state = FindState {
            current: Some(0),
            ..Default::default()
        };
        state.adopt(Vec::new());
        assert_eq!(state.current, None);
    }

    #[test]
    fn overlay_groups_matches_by_row() {
        let overlay = FindOverlay::new(
            &[m(0, 0..1), m(0, 2..3), m(1, 0..1)],
            None,
            Default::default(),
            Default::default(),
        );
        assert_eq!(overlay.highlights(TextKey::new(UNIFIED_SCOPE, 0)).len(), 2);
        assert_eq!(overlay.highlights(TextKey::new(UNIFIED_SCOPE, 1)).len(), 1);
        assert!(overlay
            .highlights(TextKey::new(UNIFIED_SCOPE, 2))
            .is_empty());
    }
}
