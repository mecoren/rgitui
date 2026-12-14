//! What the branch table leaves visible, and in what order.
//!
//! The panel owns the widgets; the decisions — which branches a search and a
//! set of column filters keep, what values a column offers, how a sort
//! compares two branches — live here as pure functions so they can be tested
//! without a display.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use rgitui_git::BranchInfo;

/// A column of the branch table, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BranchColumn {
    Name,
    State,
    Upstream,
    Drift,
    Author,
    LastCommit,
}

/// Column widths at the default UI font size, which the panel scales with the
/// rem size. The name column takes what the others leave.
pub(super) const STATE_COLUMN_WIDTH: f32 = 76.0;
pub(super) const UPSTREAM_COLUMN_WIDTH: f32 = 120.0;
pub(super) const DRIFT_COLUMN_WIDTH: f32 = 76.0;
pub(super) const AUTHOR_COLUMN_WIDTH: f32 = 120.0;
pub(super) const LAST_COMMIT_COLUMN_WIDTH: f32 = 92.0;
/// Narrowest the name column is allowed to get before other columns give way.
pub(super) const NAME_COLUMN_MIN_WIDTH: f32 = 96.0;

/// Which columns a table `width` pixels wide has room for.
///
/// The name column always stays; the rest are dropped one at a time, least
/// useful first — the author, then the upstream, then the drift, then the
/// date — so a narrow panel keeps its branch names, their status and when
/// they last moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ColumnFit {
    pub(super) state: bool,
    pub(super) upstream: bool,
    pub(super) drift: bool,
    pub(super) author: bool,
    pub(super) last_commit: bool,
}

impl ColumnFit {
    /// Whether `column` is shown.
    pub(super) fn shows(self, column: BranchColumn) -> bool {
        match column {
            BranchColumn::Name => true,
            BranchColumn::State => self.state,
            BranchColumn::Upstream => self.upstream,
            BranchColumn::Drift => self.drift,
            BranchColumn::Author => self.author,
            BranchColumn::LastCommit => self.last_commit,
        }
    }

    /// The width of the fixed columns this fit keeps.
    pub(super) fn fixed_width(self) -> f32 {
        let mut width = 0.0;
        if self.state {
            width += STATE_COLUMN_WIDTH;
        }
        if self.upstream {
            width += UPSTREAM_COLUMN_WIDTH;
        }
        if self.drift {
            width += DRIFT_COLUMN_WIDTH;
        }
        if self.author {
            width += AUTHOR_COLUMN_WIDTH;
        }
        if self.last_commit {
            width += LAST_COMMIT_COLUMN_WIDTH;
        }
        width
    }
}

/// Fit the columns into `width` pixels.
pub(super) fn fit_columns(width: f32) -> ColumnFit {
    let mut fit = ColumnFit {
        state: true,
        upstream: true,
        drift: true,
        author: true,
        last_commit: true,
    };
    // Dropping order: each entry is the column given up at that step.
    let drops: [fn(&mut ColumnFit); 5] = [
        |fit| fit.author = false,
        |fit| fit.upstream = false,
        |fit| fit.drift = false,
        |fit| fit.last_commit = false,
        |fit| fit.state = false,
    ];
    for drop in drops {
        if NAME_COLUMN_MIN_WIDTH + fit.fixed_width() <= width {
            break;
        }
        drop(&mut fit);
    }
    fit
}

impl BranchColumn {
    /// Whether the column reads best largest-first: drift and dates do, names
    /// and statuses do not.
    fn defaults_to_descending(self) -> bool {
        matches!(self, Self::Drift | Self::LastCommit)
    }
}

/// The dimension a column can be filtered by.
///
/// A few columns share a dimension with another: the name column's filter can
/// narrow by the whole name or by the branch's first path segment, which is
/// what the search bar's "Path" dropdown offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FilterDomain {
    Name,
    Path,
    State,
    Upstream,
    Drift,
    Author,
    Age,
}

impl FilterDomain {
    /// The values a fixed-list domain offers, in reading order. `None` for a
    /// domain whose values come from the branches themselves.
    pub(super) fn fixed_values(self) -> Option<&'static [&'static str]> {
        match self {
            Self::State => Some(&["head", "merged", "unmerged", "unknown"]),
            Self::Drift => Some(&["both", "unpushed", "unpulled", "level", "unknown"]),
            Self::Age => Some(&["week", "month", "quarter", "year", "older", "unknown"]),
            Self::Name | Self::Path | Self::Upstream | Self::Author => None,
        }
    }
}

/// How a branch reads in the status column, most specific first.
pub(super) fn state_of(branch: &BranchInfo) -> &'static str {
    if branch.is_head {
        return "head";
    }
    match branch.is_merged_into_main {
        Some(true) => "merged",
        Some(false) => "unmerged",
        None => "unknown",
    }
}

/// How a branch has drifted from its upstream.
fn drift_of(branch: &BranchInfo) -> &'static str {
    if !branch.has_ahead_behind() {
        return "unknown";
    }
    match (branch.ahead_count() > 0, branch.behind_count() > 0) {
        (true, true) => "both",
        (true, false) => "unpushed",
        (false, true) => "unpulled",
        (false, false) => "level",
    }
}

/// The bucket a branch's last commit falls in, as non-overlapping ranges so
/// that selecting several of them means what it says.
fn age_of(branch: &BranchInfo, now: i64) -> &'static str {
    let Some(time) = branch.last_commit_time else {
        return "unknown";
    };
    let age = now.saturating_sub(time);
    const DAY: i64 = 24 * 60 * 60;
    if age <= 7 * DAY {
        "week"
    } else if age <= 30 * DAY {
        "month"
    } else if age <= 90 * DAY {
        "quarter"
    } else if age <= 365 * DAY {
        "year"
    } else {
        "older"
    }
}

/// The first `/`-separated segment of a branch name, which is the folder a
/// branch is grouped under; empty for a name with no folder.
fn path_of(branch: &BranchInfo) -> &str {
    match branch.name.split_once('/') {
        Some((path, _)) => path,
        None => "",
    }
}

/// The value `domain` has for `branch`, as the id its filter list carries.
/// Empty means "none": no folder, no upstream, no author, no commit date.
pub(super) fn value_of(branch: &BranchInfo, domain: FilterDomain, now: i64) -> String {
    match domain {
        FilterDomain::Name => branch.name.clone(),
        FilterDomain::Path => path_of(branch).to_string(),
        FilterDomain::State => state_of(branch).to_string(),
        FilterDomain::Upstream => branch.upstream.clone().unwrap_or_default(),
        FilterDomain::Drift => drift_of(branch).to_string(),
        FilterDomain::Author => branch.author_email.clone().unwrap_or_default(),
        FilterDomain::Age => age_of(branch, now).to_string(),
    }
}

/// One choice in a column's value filter: the id it filters by and how many
/// of `branches` carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ValueCount {
    pub(super) id: String,
    pub(super) count: usize,
}

/// The values `domain` offers over the candidate branches, with their counts:
/// the fixed lists in reading order, the others most common first, ties by
/// value.
///
/// `selected` ids that no branch carries any more are kept with a count of
/// zero, so a stale choice stays visible and can be switched off.
pub(super) fn values(
    branches: &[BranchInfo],
    candidates: &[usize],
    domain: FilterDomain,
    now: i64,
    selected: &BTreeSet<String>,
) -> Vec<ValueCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for index in candidates {
        *counts
            .entry(value_of(&branches[*index], domain, now))
            .or_default() += 1;
    }
    for id in selected {
        counts.entry(id.clone()).or_default();
    }

    match domain.fixed_values() {
        Some(order) => order
            .iter()
            .filter_map(|id| {
                counts.get(*id).map(|count| ValueCount {
                    id: (*id).to_string(),
                    count: *count,
                })
            })
            .collect(),
        None => {
            let mut values: Vec<ValueCount> = counts
                .into_iter()
                .map(|(id, count)| ValueCount { id, count })
                .collect();
            values.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
            values
        }
    }
}

/// How the search bar reads a query.
#[derive(Debug, Clone)]
pub(super) struct BranchQuery {
    pub(super) text: String,
    pub(super) regex: bool,
    pub(super) case_sensitive: bool,
}

/// A compiled query: what it matches, or that there is nothing to match.
#[derive(Debug, Clone)]
pub(super) enum Matcher {
    /// An empty query keeps every branch.
    All,
    /// The query is not a valid regular expression; nothing matches until it
    /// is fixed.
    Nothing,
    Literal {
        needle: String,
        case_sensitive: bool,
    },
    Regex(Box<regex::Regex>),
}

impl Matcher {
    /// Compile `query`. `Err` carries the regex error the field shows.
    pub(super) fn compile(query: &BranchQuery) -> Result<Self, regex::Error> {
        let text = query.text.trim();
        if text.is_empty() {
            return Ok(Self::All);
        }
        if query.regex {
            let pattern = if query.case_sensitive {
                text.to_string()
            } else {
                format!("(?i){text}")
            };
            return regex::Regex::new(&pattern).map(|regex| Self::Regex(Box::new(regex)));
        }
        let needle = if query.case_sensitive {
            text.to_string()
        } else {
            text.to_lowercase()
        };
        Ok(Self::Literal {
            needle,
            case_sensitive: query.case_sensitive,
        })
    }

    fn is_match(&self, field: &str) -> bool {
        match self {
            Self::All => true,
            Self::Nothing => false,
            Self::Literal {
                needle,
                case_sensitive,
            } => {
                if *case_sensitive {
                    field.contains(needle.as_str())
                } else {
                    field.to_lowercase().contains(needle.as_str())
                }
            }
            Self::Regex(regex) => regex.is_match(field),
        }
    }

    /// Whether `branch` answers the query through its name, its upstream, its
    /// author or its tip's short hash — "text or hash", as the placeholder
    /// promises.
    pub(super) fn matches(&self, branch: &BranchInfo) -> bool {
        match self {
            Self::All => true,
            Self::Nothing => false,
            _ => {
                self.is_match(&branch.name)
                    || branch
                        .upstream
                        .as_deref()
                        .is_some_and(|upstream| self.is_match(upstream))
                    || branch
                        .author_email
                        .as_deref()
                        .is_some_and(|author| self.is_match(author))
                    || branch
                        .tip_oid
                        .is_some_and(|oid| self.is_match(&format!("{oid:.7}")))
            }
        }
    }
}

/// A selected sort, or `None` for the project's own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BranchSort {
    pub(super) column: BranchColumn,
    pub(super) descending: bool,
}

/// What clicking `column`'s header does: sort by it, reverse it, then stop
/// sorting altogether.
pub(super) fn cycle_sort(current: Option<BranchSort>, column: BranchColumn) -> Option<BranchSort> {
    match current {
        Some(sort) if sort.column == column => {
            if sort.descending {
                None
            } else {
                Some(BranchSort {
                    column,
                    descending: true,
                })
            }
        }
        _ => Some(BranchSort {
            column,
            descending: column.defaults_to_descending(),
        }),
    }
}

/// A value on a column's scale, used only for sorting.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Text(String),
    Num(i64),
}

fn rank_of(branch: &BranchInfo, column: BranchColumn) -> Option<Rank> {
    match column {
        BranchColumn::Name => Some(Rank::Text(branch.name.to_lowercase())),
        BranchColumn::State => Some(Rank::Num(match state_of(branch) {
            "head" => 0,
            "unmerged" => 1,
            "merged" => 2,
            _ => 3,
        })),
        BranchColumn::Upstream => branch
            .upstream
            .as_deref()
            .map(|upstream| Rank::Text(upstream.to_lowercase())),
        BranchColumn::Drift => branch
            .has_ahead_behind()
            .then(|| Rank::Num((branch.ahead_count() + branch.behind_count()) as i64)),
        BranchColumn::Author => branch
            .author_email
            .as_deref()
            .map(|author| Rank::Text(author.to_lowercase())),
        BranchColumn::LastCommit => branch.last_commit_time.map(Rank::Num),
    }
}

/// Compare two ranks, keeping branches without a value last whichever way the
/// sort runs.
fn compare_rank(a: &Option<Rank>, b: &Option<Rank>, descending: bool) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let order = a.cmp(b);
            if descending {
                order.reverse()
            } else {
                order
            }
        }
    }
}

/// The branches of `candidates` that `matcher` and `selected` keep, in the
/// order `sort` asks for; indices point into `branches`.
///
/// A domain with several values keeps a branch that carries any of them; a
/// branch has to answer every non-empty domain, the way a grid's column
/// filters combine.
pub(super) fn visible(
    branches: &[BranchInfo],
    candidates: &[usize],
    matcher: &Matcher,
    selected: &BTreeMap<FilterDomain, BTreeSet<String>>,
    sort: Option<BranchSort>,
    now: i64,
) -> Vec<usize> {
    let active: Vec<(FilterDomain, &BTreeSet<String>)> = selected
        .iter()
        .filter(|(_, values)| !values.is_empty())
        .map(|(domain, values)| (*domain, values))
        .collect();

    let mut visible: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|index| {
            let branch = &branches[*index];
            matcher.matches(branch)
                && active
                    .iter()
                    .all(|(domain, values)| values.contains(&value_of(branch, *domain, now)))
        })
        .collect();

    if let Some(sort) = sort {
        let ranks: Vec<Option<Rank>> = branches
            .iter()
            .map(|branch| rank_of(branch, sort.column))
            .collect();
        let names: Vec<String> = branches
            .iter()
            .map(|branch| branch.name.to_lowercase())
            .collect();
        visible.sort_by(|a, b| {
            compare_rank(&ranks[*a], &ranks[*b], sort.descending)
                .then_with(|| names[*a].cmp(&names[*b]))
                .then_with(|| a.cmp(b))
        });
    }

    visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgitui_git::BranchInfo;

    fn branch(name: &str) -> BranchInfo {
        BranchInfo {
            name: name.to_string(),
            is_head: false,
            is_remote: false,
            upstream: None,
            ahead: None,
            behind: None,
            tip_oid: None,
            author_email: None,
            last_commit_time: None,
            is_merged_into_main: None,
            is_merged_into_head: None,
        }
    }

    fn merged(mut branch: BranchInfo, merged: bool) -> BranchInfo {
        branch.is_merged_into_main = Some(merged);
        branch
    }

    fn tracked(mut branch: BranchInfo, ahead: usize, behind: usize) -> BranchInfo {
        branch.ahead = Some(ahead);
        branch.behind = Some(behind);
        branch
    }

    fn at(mut branch: BranchInfo, time: i64) -> BranchInfo {
        branch.last_commit_time = Some(time);
        branch
    }

    fn by(branch: BranchInfo, author: &str) -> BranchInfo {
        let mut branch = branch;
        branch.author_email = Some(author.to_string());
        branch
    }

    fn query(text: &str) -> BranchQuery {
        BranchQuery {
            text: text.to_string(),
            regex: false,
            case_sensitive: false,
        }
    }

    fn all(count: usize) -> Vec<usize> {
        (0..count).collect()
    }

    // value_of — each domain reads the field the column shows

    #[test]
    fn state_reads_head_then_the_merge_flag() {
        let mut head = branch("main");
        head.is_head = true;
        assert_eq!(value_of(&head, FilterDomain::State, 0), "head");
        assert_eq!(
            value_of(&merged(branch("a"), true), FilterDomain::State, 0),
            "merged"
        );
        assert_eq!(
            value_of(&merged(branch("b"), false), FilterDomain::State, 0),
            "unmerged"
        );
        assert_eq!(value_of(&branch("c"), FilterDomain::State, 0), "unknown");
    }

    #[test]
    fn drift_reads_counted_upstream_drift_only() {
        assert_eq!(
            value_of(&tracked(branch("a"), 0, 0), FilterDomain::Drift, 0),
            "level"
        );
        assert_eq!(
            value_of(&tracked(branch("b"), 2, 0), FilterDomain::Drift, 0),
            "unpushed"
        );
        assert_eq!(
            value_of(&tracked(branch("c"), 0, 3), FilterDomain::Drift, 0),
            "unpulled"
        );
        assert_eq!(
            value_of(&tracked(branch("d"), 1, 3), FilterDomain::Drift, 0),
            "both"
        );
        assert_eq!(value_of(&branch("e"), FilterDomain::Drift, 0), "unknown");
    }

    #[test]
    fn age_buckets_do_not_overlap() {
        const DAY: i64 = 24 * 60 * 60;
        let now = 1_000 * DAY;
        let bucket = |days: i64| age_of(&at(branch("a"), now - days * DAY), now);
        assert_eq!(bucket(0), "week");
        assert_eq!(bucket(7), "week");
        assert_eq!(bucket(8), "month");
        assert_eq!(bucket(31), "quarter");
        assert_eq!(bucket(91), "year");
        assert_eq!(bucket(366), "older");
        assert_eq!(age_of(&branch("b"), now), "unknown");
    }

    #[test]
    fn path_is_the_first_segment_only() {
        assert_eq!(
            value_of(&branch("feature/login"), FilterDomain::Path, 0),
            "feature"
        );
        assert_eq!(value_of(&branch("main"), FilterDomain::Path, 0), "");
    }

    // Matcher — text or hash

    #[test]
    fn an_empty_query_matches_everything() {
        let matcher = Matcher::compile(&query("   ")).unwrap();
        assert!(matches!(matcher, Matcher::All));
        assert!(matcher.matches(&branch("anything")));
    }

    #[test]
    fn literal_queries_are_case_insensitive_by_default() {
        let matcher = Matcher::compile(&query("FEAT")).unwrap();
        assert!(matcher.matches(&branch("feature/login")));
        assert!(!matcher.matches(&branch("main")));
    }

    #[test]
    fn a_case_sensitive_query_keeps_its_case() {
        let mut sensitive = query("FEAT");
        sensitive.case_sensitive = true;
        let matcher = Matcher::compile(&sensitive).unwrap();
        assert!(!matcher.matches(&branch("feature/login")));
        sensitive.text = "feat".to_string();
        assert!(Matcher::compile(&sensitive)
            .unwrap()
            .matches(&branch("feature/login")));
    }

    #[test]
    fn the_query_also_reads_upstream_author_and_short_hash() {
        let mut tracked_branch = branch("a");
        tracked_branch.upstream = Some("origin/topic".to_string());
        let authored = by(branch("b"), "ada@example.com");

        assert!(Matcher::compile(&query("origin/topic"))
            .unwrap()
            .matches(&tracked_branch));
        assert!(Matcher::compile(&query("ada@")).unwrap().matches(&authored));

        let mut hashed = branch("c");
        hashed.tip_oid = Some("1234567890abcdef1234567890abcdef12345678".parse().unwrap());
        assert!(Matcher::compile(&query("1234567"))
            .unwrap()
            .matches(&hashed));
        assert!(!Matcher::compile(&query("7654321"))
            .unwrap()
            .matches(&hashed));
    }

    #[test]
    fn a_regex_query_compiles_and_matches_the_whole_name() {
        let mut regex = query("^feature/.*$");
        regex.regex = true;
        let matcher = Matcher::compile(&regex).unwrap();
        assert!(matcher.matches(&branch("feature/login")));
        assert!(!matcher.matches(&branch("x/feature/login")));
    }

    #[test]
    fn an_invalid_regex_is_an_error_and_matches_nothing() {
        let mut regex = query("(");
        regex.regex = true;
        assert!(Matcher::compile(&regex).is_err());
        assert!(!Matcher::Nothing.matches(&branch("(x)")));
    }

    // values — counts and ordering

    #[test]
    fn text_values_are_most_common_first_and_keep_stale_choices() {
        let branches = vec![
            by(branch("a"), "ada@example.com"),
            by(branch("b"), "ada@example.com"),
            by(branch("c"), "bob@example.com"),
        ];
        let values = self::values(
            &branches,
            &all(3),
            FilterDomain::Author,
            0,
            &BTreeSet::new(),
        );
        assert_eq!(values[0].id, "ada@example.com");
        assert_eq!(values[0].count, 2);
        assert_eq!(values[1].id, "bob@example.com");
        assert_eq!(values[1].count, 1);

        let stale: BTreeSet<String> = ["gone@example.com".to_string()].into_iter().collect();
        let values = self::values(&branches, &all(3), FilterDomain::Author, 0, &stale);
        let gone = values.iter().find(|value| value.id == "gone@example.com");
        assert_eq!(gone.map(|value| value.count), Some(0));
    }

    #[test]
    fn fixed_values_keep_their_reading_order() {
        let branches = vec![
            merged(branch("a"), false),
            merged(branch("b"), false),
            merged(branch("c"), true),
        ];
        let values = self::values(&branches, &all(3), FilterDomain::State, 0, &BTreeSet::new());
        let ids: Vec<&str> = values.iter().map(|value| value.id.as_str()).collect();
        assert_eq!(ids, ["merged", "unmerged"]);
    }

    // visible — filters, then sort

    #[test]
    fn several_values_in_one_domain_are_an_or() {
        let branches = vec![
            merged(branch("a"), true),
            merged(branch("b"), false),
            branch("c"),
        ];
        let mut selected = BTreeMap::new();
        selected.insert(
            FilterDomain::State,
            ["merged".to_string(), "unmerged".to_string()]
                .into_iter()
                .collect(),
        );
        let visible = visible(&branches, &all(3), &Matcher::All, &selected, None, 0);
        assert_eq!(visible, vec![0, 1]);
    }

    #[test]
    fn domains_are_an_and() {
        let branches = vec![
            merged(by(branch("a"), "ada@example.com"), true),
            merged(branch("b"), true),
        ];
        let mut selected = BTreeMap::new();
        selected.insert(
            FilterDomain::State,
            ["merged".to_string()].into_iter().collect(),
        );
        selected.insert(
            FilterDomain::Author,
            ["ada@example.com".to_string()].into_iter().collect(),
        );
        let visible = visible(&branches, &all(2), &Matcher::All, &selected, None, 0);
        assert_eq!(visible, vec![0]);
    }

    #[test]
    fn an_empty_domain_does_not_filter() {
        let branches = vec![branch("a"), branch("b")];
        let mut selected = BTreeMap::new();
        selected.insert(FilterDomain::Name, BTreeSet::new());
        assert_eq!(
            visible(&branches, &all(2), &Matcher::All, &selected, None, 0),
            vec![0, 1]
        );
    }

    #[test]
    fn no_sort_keeps_the_project_order() {
        let branches = vec![branch("zulu"), branch("alpha")];
        assert_eq!(
            visible(&branches, &all(2), &Matcher::All, &BTreeMap::new(), None, 0),
            vec![0, 1]
        );
    }

    #[test]
    fn sorting_by_name_ascends_and_ties_break_by_name() {
        let branches = vec![branch("zulu"), branch("Alpha"), branch("alpha")];
        let sort = BranchSort {
            column: BranchColumn::Name,
            descending: false,
        };
        let visible = visible(
            &branches,
            &all(3),
            &Matcher::All,
            &BTreeMap::new(),
            Some(sort),
            0,
        );
        assert_eq!(visible, vec![1, 2, 0]);
    }

    #[test]
    fn sorting_by_date_puts_newest_first_and_unknowns_last() {
        let branches = vec![
            at(branch("old"), 100),
            branch("none"),
            at(branch("new"), 300),
        ];
        let sort = BranchSort {
            column: BranchColumn::LastCommit,
            descending: true,
        };
        let newest_first = visible(
            &branches,
            &all(3),
            &Matcher::All,
            &BTreeMap::new(),
            Some(sort),
            0,
        );
        assert_eq!(newest_first, vec![2, 0, 1]);

        let ascending = BranchSort {
            column: BranchColumn::LastCommit,
            descending: false,
        };
        let oldest_first = visible(
            &branches,
            &all(3),
            &Matcher::All,
            &BTreeMap::new(),
            Some(ascending),
            0,
        );
        assert_eq!(oldest_first, vec![0, 2, 1], "unknown stays last either way");
    }

    #[test]
    fn sorting_by_drift_sums_the_two_counts() {
        let branches = vec![
            tracked(branch("a"), 0, 0),
            tracked(branch("b"), 3, 3),
            tracked(branch("c"), 2, 0),
            branch("d"),
        ];
        let sort = BranchSort {
            column: BranchColumn::Drift,
            descending: true,
        };
        let visible = visible(
            &branches,
            &all(4),
            &Matcher::All,
            &BTreeMap::new(),
            Some(sort),
            0,
        );
        assert_eq!(visible, vec![1, 2, 0, 3]);
    }

    #[test]
    fn the_health_chips_candidates_are_respected() {
        let branches = vec![branch("a"), branch("b"), branch("c")];
        let visible = visible(
            &branches,
            &[0, 2],
            &Matcher::compile(&query("c")).unwrap(),
            &BTreeMap::new(),
            None,
            0,
        );
        assert_eq!(visible, vec![2]);
    }

    // cycle_sort — ascending, descending, off

    #[test]
    fn clicking_a_header_cycles_through_both_directions_and_off() {
        let first = cycle_sort(None, BranchColumn::Name).unwrap();
        assert!(!first.descending);
        let second = cycle_sort(Some(first), BranchColumn::Name).unwrap();
        assert!(second.descending);
        assert_eq!(cycle_sort(Some(second), BranchColumn::Name), None);
    }

    #[test]
    fn numeric_columns_start_largest_first() {
        let sort = cycle_sort(None, BranchColumn::LastCommit).unwrap();
        assert!(sort.descending);
    }

    #[test]
    fn choosing_another_column_starts_its_cycle_over() {
        let current = cycle_sort(None, BranchColumn::Name).unwrap();
        let next = cycle_sort(Some(current), BranchColumn::Drift).unwrap();
        assert_eq!(next.column, BranchColumn::Drift);
        assert!(next.descending);
    }

    // fit_columns — the name column is the last to give way

    #[test]
    fn a_wide_panel_keeps_every_column() {
        let fit = fit_columns(900.0);
        assert_eq!(
            fit,
            ColumnFit {
                state: true,
                upstream: true,
                drift: true,
                author: true,
                last_commit: true,
            }
        );
    }

    #[test]
    fn a_narrow_panel_drops_the_author_first_then_the_upstream() {
        let wide_enough_for_all = 96.0 + 76.0 + 120.0 + 76.0 + 120.0 + 92.0;
        let fit = fit_columns(wide_enough_for_all - 1.0);
        assert!(!fit.author, "the author goes first");
        assert!(fit.upstream);

        let without_author = wide_enough_for_all - 120.0;
        let fit = fit_columns(without_author - 1.0);
        assert!(!fit.author);
        assert!(!fit.upstream, "then the upstream");
        assert!(fit.drift && fit.last_commit);
    }

    #[test]
    fn the_default_panel_keeps_the_name_the_state_and_the_date() {
        // The right column's default width, less its cell padding.
        let fit = fit_columns(352.0 - 20.0);
        assert!(fit.state);
        assert!(fit.last_commit);
        assert!(!fit.author && !fit.upstream && !fit.drift);
    }

    #[test]
    fn a_very_narrow_panel_keeps_only_the_name() {
        let fit = fit_columns(100.0);
        assert!(!fit.state && !fit.upstream && !fit.drift && !fit.author && !fit.last_commit);
        assert_eq!(fit.fixed_width(), 0.0);
    }
}
