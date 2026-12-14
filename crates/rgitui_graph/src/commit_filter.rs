//! Client-side filtering of the loaded commit list.
//!
//! The graph is laid out from the commits it is given, so a filter removes
//! commits *before* the layout runs: lanes end at a filtered-out commit the
//! way they end at the oldest loaded page. Everything here is pure, so the
//! value lists and the reachability walk are testable without a display.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rgitui_git::{CommitInfo, RefLabel};

/// The dimensions the commit list can be filtered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CommitDomain {
    /// Whose commit it is.
    Author,
    /// How old the commit is.
    Age,
    /// Which branch the commit is reachable from.
    Branch,
}

impl CommitDomain {
    /// The values a domain offers in reading order, or `None` when they come
    /// from the commits themselves.
    pub(super) fn fixed_values(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Age => Some(&["today", "week", "month", "quarter", "older", "unknown"]),
            Self::Author | Self::Branch => None,
        }
    }
}

/// The values chosen in the commit list's filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct CommitFilter {
    /// What the search box holds, matched case-insensitively against the
    /// message, the author and the short hash. Empty when the search box is
    /// set to highlight instead of filter.
    pub(super) text: String,
    pub(super) authors: BTreeSet<String>,
    pub(super) ages: BTreeSet<String>,
    pub(super) branches: BTreeSet<String>,
}

impl CommitFilter {
    pub(super) fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.authors.is_empty()
            && self.ages.is_empty()
            && self.branches.is_empty()
    }

    /// The chosen values for `domain`.
    pub(super) fn set(&mut self, domain: CommitDomain) -> &mut BTreeSet<String> {
        match domain {
            CommitDomain::Author => &mut self.authors,
            CommitDomain::Age => &mut self.ages,
            CommitDomain::Branch => &mut self.branches,
        }
    }

    /// The chosen values for `domain`, read-only.
    pub(super) fn values_of(&self, domain: CommitDomain) -> &BTreeSet<String> {
        match domain {
            CommitDomain::Author => &self.authors,
            CommitDomain::Age => &self.ages,
            CommitDomain::Branch => &self.branches,
        }
    }
}

/// Which age bucket a commit falls in, as non-overlapping ranges.
fn age_of(commit: &CommitInfo, now: i64) -> &'static str {
    let time = commit.time.timestamp();
    let age = now.saturating_sub(time);
    const DAY: i64 = 24 * 60 * 60;
    if age <= DAY {
        "today"
    } else if age <= 7 * DAY {
        "week"
    } else if age <= 30 * DAY {
        "month"
    } else if age <= 90 * DAY {
        "quarter"
    } else if age >= 0 {
        "older"
    } else {
        "unknown"
    }
}

/// The branch names a commit carries as a ref label.
fn branch_labels(commit: &CommitInfo) -> impl Iterator<Item = &str> {
    commit.refs.iter().filter_map(|label| match label {
        RefLabel::LocalBranch(name) | RefLabel::RemoteBranch(name) => Some(name.as_str()),
        RefLabel::Head | RefLabel::Tag(_) => None,
    })
}

/// The commits reachable from each branch's tip, within `commits`.
///
/// A branch's tip is the commit carrying its label; walking parents from
/// there is what "commits of this branch" means inside the loaded window. A
/// label on a commit that is not the tip (a ref pointing at an older commit)
/// is walked from as well, so the result is the union of every labelled tip.
fn reachable_by_branch(commits: &[CommitInfo]) -> BTreeMap<String, HashSet<usize>> {
    let index_of: HashMap<git2::Oid, usize> = commits
        .iter()
        .enumerate()
        .map(|(index, commit)| (commit.oid, index))
        .collect();
    let mut tips: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, commit) in commits.iter().enumerate() {
        for name in branch_labels(commit) {
            tips.entry(name).or_default().push(index);
        }
    }

    let mut reachable = BTreeMap::new();
    for (name, starts) in tips {
        let mut seen = HashSet::new();
        let mut stack = starts;
        while let Some(index) = stack.pop() {
            if !seen.insert(index) {
                continue;
            }
            for parent in &commits[index].parent_oids {
                if let Some(parent_index) = index_of.get(parent) {
                    if !seen.contains(parent_index) {
                        stack.push(*parent_index);
                    }
                }
            }
        }
        reachable.insert(name.to_string(), seen);
    }
    reachable
}

/// One choice in a filter's value list: the id it filters by and how many of
/// `commits` carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ValueCount {
    pub(super) id: String,
    pub(super) count: usize,
}

/// What `domain` calls the commit's value, or `None` when the commit has none
/// (HEAD has no branch label of its own, a commit with no time has no age).
fn value_of(commit: &CommitInfo, domain: CommitDomain, now: i64) -> Vec<String> {
    match domain {
        CommitDomain::Author => vec![commit.author.email.clone()],
        CommitDomain::Age => vec![age_of(commit, now).to_string()],
        CommitDomain::Branch => branch_labels(commit).map(str::to_string).collect(),
    }
}

/// The values `domain` offers over `commits`, most common first, ties by
/// value; the fixed lists keep their reading order.
pub(super) fn values(
    commits: &[CommitInfo],
    domain: CommitDomain,
    now: i64,
    selected: &BTreeSet<String>,
) -> Vec<ValueCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    match domain {
        CommitDomain::Branch => {
            for (name, reachable) in reachable_by_branch(commits) {
                counts.insert(name, reachable.len());
            }
        }
        _ => {
            for commit in commits {
                for id in value_of(commit, domain, now) {
                    *counts.entry(id).or_default() += 1;
                }
            }
        }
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

/// Whether the search box text appears in the commit's message, its author or
/// its short hash. `needle` is already lowercased; empty matches everything.
fn text_matches(commit: &CommitInfo, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let contains = |field: &str| field.to_lowercase().contains(needle);
    contains(&commit.summary)
        || contains(&commit.message)
        || contains(&commit.author.name)
        || contains(&commit.author.email)
        || contains(&commit.short_id)
}

/// Whether `commit` answers every non-empty dimension of `filter`; several
/// values in one dimension are an OR.
pub(super) fn keeps(
    commit: &CommitInfo,
    index: usize,
    filter: &CommitFilter,
    reachable: &BTreeMap<String, HashSet<usize>>,
    now: i64,
    needle: &str,
) -> bool {
    if !text_matches(commit, needle) {
        return false;
    }
    if !filter.authors.is_empty() && !filter.authors.contains(&commit.author.email) {
        return false;
    }
    if !filter.ages.is_empty() && !filter.ages.contains(age_of(commit, now)) {
        return false;
    }
    if !filter.branches.is_empty() {
        let in_one = filter.branches.iter().any(|branch| {
            reachable
                .get(branch)
                .is_some_and(|set| set.contains(&index))
        });
        if !in_one {
            return false;
        }
    }
    true
}

/// The commits `filter` keeps, in their original order.
pub(super) fn filtered_commits(
    commits: &[CommitInfo],
    filter: &CommitFilter,
    now: i64,
) -> Vec<CommitInfo> {
    if filter.is_empty() {
        return commits.to_vec();
    }
    let reachable = if filter.branches.is_empty() {
        BTreeMap::new()
    } else {
        reachable_by_branch(commits)
    };
    let needle = filter.text.trim().to_lowercase();
    commits
        .iter()
        .enumerate()
        .filter(|(index, commit)| keeps(commit, *index, filter, &reachable, now, &needle))
        .map(|(_, commit)| commit.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgitui_git::{RefLabel, Signature};
    use std::sync::Arc;

    fn oid(byte: u8) -> git2::Oid {
        git2::Oid::from_bytes(&[byte; 20]).unwrap()
    }

    fn commit(byte: u8, author: &str, parents: &[u8]) -> CommitInfo {
        let signature = Signature {
            name: author.to_string(),
            email: format!("{author}@example.com"),
        };
        CommitInfo {
            oid: oid(byte),
            short_id: format!("{byte:07}"),
            summary: format!("commit {byte}"),
            message: format!("commit {byte}"),
            author: signature.clone(),
            committer: signature,
            co_authors: Vec::new(),
            time: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            parent_oids: parents.iter().map(|parent| oid(*parent)).collect(),
            refs: Vec::new(),
            is_signed: false,
        }
    }

    fn with_ref(mut commit: CommitInfo, label: RefLabel) -> CommitInfo {
        commit.refs.push(label);
        commit
    }

    fn at(mut commit: CommitInfo, time: i64) -> CommitInfo {
        commit.time = chrono::DateTime::from_timestamp(time, 0).unwrap();
        commit
    }

    fn selected(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    // age_of — buckets do not overlap

    #[test]
    fn age_buckets_cover_the_ranges_without_gaps() {
        const DAY: i64 = 24 * 60 * 60;
        let now = 1_000 * DAY;
        let bucket = |days: i64| age_of(&at(commit(1, "ada", &[]), now - days * DAY), now);
        assert_eq!(bucket(0), "today");
        assert_eq!(bucket(1), "today");
        assert_eq!(bucket(2), "week");
        assert_eq!(bucket(8), "month");
        assert_eq!(bucket(31), "quarter");
        assert_eq!(bucket(91), "older");
    }

    // values — authors come from the commits, branch values from reachability

    #[test]
    fn author_values_count_the_commits_they_wrote() {
        let commits = vec![
            commit(1, "ada", &[]),
            commit(2, "ada", &[1]),
            commit(3, "bob", &[1]),
        ];
        let values = values(&commits, CommitDomain::Author, 0, &BTreeSet::new());
        assert_eq!(values[0].id, "ada@example.com");
        assert_eq!(values[0].count, 2);
        assert_eq!(values[1].id, "bob@example.com");
    }

    #[test]
    fn branch_values_count_the_commits_reachable_from_them() {
        // main: 1 <- 2 <- 3, feature: 4 <- 5 branching off 2.
        let commits = vec![
            with_ref(commit(3, "ada", &[2]), RefLabel::LocalBranch("main".into())),
            with_ref(
                commit(5, "ada", &[4]),
                RefLabel::LocalBranch("feature".into()),
            ),
            commit(2, "ada", &[1]),
            commit(4, "ada", &[2]),
            commit(1, "ada", &[]),
        ];
        let values = values(&commits, CommitDomain::Branch, 0, &BTreeSet::new());
        let main = values.iter().find(|value| value.id == "main").unwrap();
        let feature = values.iter().find(|value| value.id == "feature").unwrap();
        assert_eq!(main.count, 3, "1, 2 and 3 are reachable from main");
        assert_eq!(feature.count, 4, "5, 4 and what they branch from: 2 and 1");
    }

    #[test]
    fn fixed_age_values_keep_their_reading_order() {
        let now = 1_700_000_000;
        let commits = vec![
            at(commit(1, "ada", &[]), now - 60 * 60 * 24 * 40),
            at(commit(2, "ada", &[1]), now),
        ];
        let values = values(&commits, CommitDomain::Age, now, &BTreeSet::new());
        let ids: Vec<&str> = values.iter().map(|value| value.id.as_str()).collect();
        assert_eq!(ids, ["today", "quarter"]);
    }

    // filtered_commits — OR within a dimension, AND across dimensions

    #[test]
    fn several_authors_are_an_or() {
        let commits = vec![
            commit(1, "ada", &[]),
            commit(2, "bob", &[1]),
            commit(3, "cy", &[2]),
        ];
        let filter = CommitFilter {
            authors: selected(&["ada@example.com", "cy@example.com"]),
            ..Default::default()
        };
        let kept = filtered_commits(&commits, &filter, 0);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].oid, oid(1));
        assert_eq!(kept[1].oid, oid(3));
    }

    #[test]
    fn the_search_text_matches_message_author_and_hash() {
        let mut hit = commit(1, "ada", &[]);
        hit.summary = "Fix the parser".to_string();
        let commits = vec![hit, commit(2, "bob", &[])];
        let filter = CommitFilter {
            text: "PARSER".to_string(),
            ..Default::default()
        };
        let kept = filtered_commits(&commits, &filter, 0);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].oid, oid(1));

        let by_author = CommitFilter {
            text: "bob@".to_string(),
            ..Default::default()
        };
        assert_eq!(filtered_commits(&commits, &by_author, 0).len(), 1);

        let by_hash = CommitFilter {
            text: "0000002".to_string(),
            ..Default::default()
        };
        assert_eq!(filtered_commits(&commits, &by_hash, 0).len(), 1);
    }

    #[test]
    fn an_empty_filter_keeps_everything() {
        let commits = vec![commit(1, "ada", &[]), commit(2, "bob", &[1])];
        let kept = filtered_commits(&commits, &CommitFilter::default(), 0);
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn author_and_branch_filters_combine_as_an_and() {
        let commits = vec![
            with_ref(commit(3, "ada", &[2]), RefLabel::LocalBranch("main".into())),
            with_ref(
                commit(5, "bob", &[4]),
                RefLabel::LocalBranch("feature".into()),
            ),
            commit(2, "bob", &[1]),
            commit(4, "bob", &[2]),
            commit(1, "ada", &[]),
        ];
        let filter = CommitFilter {
            authors: selected(&["bob@example.com"]),
            branches: selected(&["main"]),
            ..Default::default()
        };
        let kept = filtered_commits(&commits, &filter, 0);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].oid, oid(2));
    }

    #[test]
    fn a_branch_filter_keeps_only_commits_reachable_from_it() {
        let commits = vec![
            with_ref(commit(1, "ada", &[]), RefLabel::LocalBranch("main".into())),
            commit(2, "ada", &[1]),
            with_ref(
                commit(3, "ada", &[2]),
                RefLabel::RemoteBranch("origin/main".into()),
            ),
        ];
        let filter = CommitFilter {
            branches: selected(&["origin/main"]),
            ..Default::default()
        };
        let kept = filtered_commits(&commits, &filter, 0);
        assert_eq!(kept.len(), 3, "the remote tip reaches the whole history");
    }

    #[test]
    fn an_age_filter_drops_newer_commits() {
        let now = 1_700_000_000;
        let commits = vec![
            at(commit(1, "ada", &[]), now - 60 * 60 * 24 * 40),
            at(commit(2, "ada", &[1]), now),
        ];
        let filter = CommitFilter {
            ages: selected(&["quarter"]),
            ..Default::default()
        };
        let kept = filtered_commits(&commits, &filter, now);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].oid, oid(1));
    }

    #[test]
    fn the_filter_lists_keep_selected_values_that_no_longer_appear() {
        let commits = vec![commit(1, "ada", &[])];
        let values = super::values(
            &commits,
            CommitDomain::Author,
            0,
            &selected(&["gone@example.com"]),
        );
        assert!(values
            .iter()
            .any(|value| value.id == "gone@example.com" && value.count == 0));
    }

    // Arc-wrapped input is what the view holds.
    #[test]
    fn filtering_a_shared_list_leaves_the_original_alone() {
        let commits = Arc::new(vec![commit(1, "ada", &[]), commit(2, "bob", &[1])]);
        let filter = CommitFilter {
            authors: selected(&["ada@example.com"]),
            ..Default::default()
        };
        let kept = filtered_commits(&commits, &filter, 0);
        assert_eq!(kept.len(), 1);
        assert_eq!(commits.len(), 2);
    }
}
