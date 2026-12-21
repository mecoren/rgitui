//! History for a selected block of lines: map the working-tree selection to
//! `HEAD` line numbers, then ask `git log -L` for the commits that touched
//! that block.

use std::io::Read as _;
use std::path::Path;

use anyhow::{Context as _, Result};
use git2::Repository;
use gpui::{AsyncApp, Context, Task, WeakEntity};

use super::cancel::{CancellableProcess, OperationCancel};
use super::GitProject;

/// Upper bound on what a single `git log -L` may write before it is stopped.
const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// One commit from `git log -L`, with the block text before and after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRevision {
    pub oid: String,
    pub short_id: String,
    pub author: String,
    /// The author date, rendered as `YYYY-MM-DD`.
    pub date: String,
    pub summary: String,
    pub before: String,
    pub after: String,
}

/// The history of a selected line range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockHistory {
    pub path: String,
    /// The selected range mapped onto `HEAD`, 1-based and inclusive.
    pub head_range: Option<(u32, u32)>,
    pub revisions: Vec<BlockRevision>,
    pub truncated: bool,
    /// The selection has no counterpart in `HEAD` (it is newly added locally).
    pub local_only: bool,
}

#[derive(Debug, Clone, Copy)]
struct DiffHunk {
    old_start: i64,
    old_len: i64,
    new_start: i64,
    new_len: i64,
}

fn parse_range(text: &str) -> Option<(i64, i64)> {
    match text.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

fn parse_hunks(diff_text: &str) -> Vec<DiffHunk> {
    let mut hunks = Vec::new();
    for line in diff_text.lines() {
        let Some(rest) = line.strip_prefix("@@ ") else {
            continue;
        };
        let Some((old, rest)) = rest.split_once(' ') else {
            continue;
        };
        let Some((new, _)) = rest.split_once(' ') else {
            continue;
        };
        let Some((old_start, old_len)) = old.strip_prefix('-').and_then(parse_range) else {
            continue;
        };
        let Some((new_start, new_len)) = new.strip_prefix('+').and_then(parse_range) else {
            continue;
        };
        hunks.push(DiffHunk {
            old_start,
            old_len,
            new_start,
            new_len,
        });
    }
    hunks
}

fn map_line_to_head(line: u32, hunks: &[DiffHunk]) -> Option<u32> {
    let line = i64::from(line);
    let mut delta = 0_i64;
    for hunk in hunks {
        let new_end = if hunk.new_len == 0 {
            hunk.new_start
        } else {
            hunk.new_start + hunk.new_len - 1
        };
        if hunk.new_len > 0 && line >= hunk.new_start && line <= new_end {
            if hunk.old_len == 0 {
                return None;
            }
            let mapped = hunk.old_start + (line - hunk.new_start);
            return Some(mapped.max(1) as u32);
        }
        let starts_after = if hunk.new_len == 0 {
            hunk.new_start + 1
        } else {
            hunk.new_start + hunk.new_len
        };
        if line >= starts_after {
            delta += hunk.new_len - hunk.old_len;
        }
    }
    let mapped = line - delta;
    Some(mapped.max(1) as u32)
}

/// Map a 1-based inclusive working-tree line range onto `HEAD` using a
/// `git diff --unified=0 HEAD` result. Returns `None` when every selected line
/// lies in locally added text with no `HEAD` counterpart.
fn map_working_range_to_head(working_range: (u32, u32), diff_text: &str) -> Option<(u32, u32)> {
    let hunks = parse_hunks(diff_text);
    let (mut start, mut end) = working_range;
    if start == 0 {
        start = 1;
    }
    if end < start {
        std::mem::swap(&mut start, &mut end);
    }
    let mut mapped_min: Option<u32> = None;
    let mut mapped_max: Option<u32> = None;
    for line in start..=end {
        if let Some(head) = map_line_to_head(line, &hunks) {
            mapped_min = Some(mapped_min.map_or(head, |current| current.min(head)));
            mapped_max = Some(mapped_max.map_or(head, |current| current.max(head)));
        }
    }
    mapped_min.zip(mapped_max)
}

fn parse_record_diff(diff: &str) -> (String, String) {
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut in_hunk = false;
    for raw in diff.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("@@") {
            in_hunk = true;
            continue;
        }
        if !in_hunk || line.is_empty() {
            continue;
        }
        let mut chars = line.chars();
        let Some(marker) = chars.next() else {
            continue;
        };
        let content = chars.as_str();
        match marker {
            ' ' => {
                before.push(content);
                after.push(content);
            }
            '-' => before.push(content),
            '+' => after.push(content),
            _ => {}
        }
    }
    (before.join("\n"), after.join("\n"))
}

fn parse_log_records(text: &str) -> Vec<BlockRevision> {
    let mut revisions = Vec::new();
    for record in text.split('\u{1e}') {
        if record.is_empty() {
            continue;
        }
        let Some((header, diff)) = record.split_once('\n') else {
            continue;
        };
        let header = header.trim_end_matches('\r');
        let mut fields = header.splitn(6, '\u{1f}');
        let (Some(oid), Some(short_id), Some(author), Some(_email), Some(timestamp), Some(summary)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if oid.is_empty() {
            continue;
        }
        let date = timestamp
            .trim()
            .parse::<i64>()
            .ok()
            .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
            .map(|date| date.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        let (before, after) = parse_record_diff(diff);
        revisions.push(BlockRevision {
            oid: oid.to_string(),
            short_id: short_id.to_string(),
            author: author.to_string(),
            date,
            summary: summary.trim_end_matches('\r').to_string(),
            before,
            after,
        });
    }
    revisions
}

fn working_diff(worktree_path: &Path, rel_path: &str) -> Result<String> {
    let args = [
        "-c",
        "diff.relative=false",
        "--literal-pathspecs",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--unified=0",
        "HEAD",
        "--",
        rel_path,
    ];
    let mut command = super::git_read_command();
    command.current_dir(worktree_path);
    super::git_cli::push_git_args(&mut command, &args);
    let output = command.output().context("Failed to run git diff")?;
    if !output.status.success() {
        anyhow::bail!(
            "git diff failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Run `git log -L<start>,<end>:<path> HEAD`, reading a bounded amount of
/// output and stopping early if `cancel` fires. Returns the parsed revisions
/// and whether the output byte cap was hit.
fn run_block_log(
    worktree_path: &Path,
    rel_path: &str,
    head_range: (u32, u32),
    cancel: &OperationCancel,
) -> Result<(Vec<BlockRevision>, bool)> {
    if cancel.is_cancelled() {
        anyhow::bail!("Selection history was cancelled");
    }
    let range_arg = format!("-L{},{}:{}", head_range.0, head_range.1, rel_path);
    let format_arg = "--format=%x1e%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%s";
    let args = [
        "log",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        format_arg,
        &range_arg,
        "HEAD",
    ];
    let mut command = super::git_read_command();
    command.current_dir(worktree_path);
    super::git_cli::push_git_args(&mut command, &args);

    let (mut child, process) = CancellableProcess::spawn(command)?;
    if !cancel.begin(process.clone()) {
        process.kill();
        let _ = child.wait();
        anyhow::bail!("Selection history was cancelled");
    }
    let stdout_pipe = child.stdout.take().context("git log stdout is missing")?;
    let stderr_pipe = child.stderr.take().context("git log stderr is missing")?;
    let stderr_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut limited = stderr_pipe.take(64 * 1024);
        let _ = limited.read_to_end(&mut buffer);
        buffer
    });

    let mut stdout_pipe = stdout_pipe;
    let mut stdout_bytes = Vec::new();
    let mut truncated = false;
    let mut chunk = [0_u8; 8192];
    loop {
        match stdout_pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                let remaining = MAX_OUTPUT_BYTES.saturating_sub(stdout_bytes.len());
                if read > remaining {
                    stdout_bytes.extend_from_slice(&chunk[..remaining]);
                    truncated = true;
                    process.kill();
                    break;
                }
                stdout_bytes.extend_from_slice(&chunk[..read]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    drop(stdout_pipe);
    let status = child.wait();
    cancel.end();
    let stderr = stderr_thread.join().unwrap_or_default();
    if cancel.is_cancelled() {
        anyhow::bail!("Selection history was cancelled");
    }
    if !truncated {
        if let Ok(status) = status {
            if !status.success() {
                anyhow::bail!(
                    "git log failed: {}",
                    String::from_utf8_lossy(&stderr).trim()
                );
            }
        }
    }
    let text = String::from_utf8_lossy(&stdout_bytes);
    Ok((parse_log_records(&text), truncated))
}

/// History for the selected working-tree line range of `rel_path`.
pub(crate) fn compute_block_history(
    worktree_path: &Path,
    rel_path: &Path,
    working_range: (u32, u32),
    limit: usize,
    cancel: &OperationCancel,
) -> Result<BlockHistory> {
    if cancel.is_cancelled() {
        anyhow::bail!("Selection history was cancelled");
    }
    let repo = Repository::open(worktree_path)
        .with_context(|| format!("Failed to open repository at {}", worktree_path.display()))?;
    let display_path = rel_path.to_string_lossy().replace('\\', "/");
    {
        let head_tree = repo.head()?.peel_to_tree()?;
        if head_tree.get_path(rel_path).is_err() {
            return Ok(BlockHistory {
                path: display_path,
                head_range: None,
                revisions: Vec::new(),
                truncated: false,
                local_only: true,
            });
        }
    }
    drop(repo);

    let diff_text = working_diff(worktree_path, &display_path)?;
    let Some(head_range) = map_working_range_to_head(working_range, &diff_text) else {
        return Ok(BlockHistory {
            path: display_path,
            head_range: None,
            revisions: Vec::new(),
            truncated: false,
            local_only: true,
        });
    };
    if cancel.is_cancelled() {
        anyhow::bail!("Selection history was cancelled");
    }
    let (mut revisions, byte_truncated) =
        run_block_log(worktree_path, &display_path, head_range, cancel)?;
    let limit_truncated = revisions.len() > limit;
    if limit_truncated {
        revisions.truncate(limit);
    }
    Ok(BlockHistory {
        path: display_path,
        head_range: Some(head_range),
        revisions,
        truncated: byte_truncated || limit_truncated,
        local_only: false,
    })
}

impl GitProject {
    /// Compute the history of a selected working-tree line range off the UI
    /// thread. A newer request discards an older result by its request id in
    /// the view.
    pub fn block_history_async(
        &self,
        worktree_path: &Path,
        rel_path: &Path,
        working_range: (u32, u32),
        limit: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<BlockHistory>> {
        let worktree_path = worktree_path.to_path_buf();
        let rel_path = rel_path.to_path_buf();
        cx.spawn(async move |_this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor()
                .spawn(async move {
                    compute_block_history(
                        &worktree_path,
                        &rel_path,
                        working_range,
                        limit,
                        &OperationCancel::default(),
                    )
                })
                .await
        })
    }
}

// Tests first (implementation follows in this module).
#[cfg(test)]
mod tests {
    use super::*;
    use rgitui_test_support::TempRepo;
    use std::path::Path;
    use std::process::Output;

    fn git(dir: &Path, args: &[&str]) -> Output {
        super::super::git_command()
            .current_dir(dir)
            .args(args)
            .env("GIT_EDITOR", "true")
            .output()
            .expect("failed to run git")
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let output = git(dir, args);
        assert!(
            output.status.success(),
            "git {args:?} failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn commit_file(fixture: &TempRepo, path: &str, contents: &str, message: &str) {
        fixture.write_file(path, contents);
        git_ok(fixture.path(), &["add", "--", path]);
        git_ok(fixture.path(), &["commit", "-q", "-m", message]);
    }

    #[test]
    fn maps_lines_with_no_changes_to_the_same_range() {
        assert_eq!(map_working_range_to_head((2, 4), ""), Some((2, 4)));
    }

    #[test]
    fn maps_a_modified_line_to_its_head_line() {
        let diff = "@@ -2 +2 @@\n-old\n+new\n";
        assert_eq!(map_working_range_to_head((2, 2), diff), Some((2, 2)));
    }

    #[test]
    fn maps_lines_around_an_insertion() {
        let diff = "@@ -1,0 +2,1 @@\n+inserted\n";
        assert_eq!(map_working_range_to_head((2, 2), diff), None);
        assert_eq!(map_working_range_to_head((3, 3), diff), Some((2, 2)));
    }

    #[test]
    fn maps_lines_around_a_deletion() {
        let diff = "@@ -2 +1,0 @@\n-deleted\n";
        assert_eq!(map_working_range_to_head((2, 2), diff), Some((3, 3)));
        assert_eq!(map_working_range_to_head((1, 1), diff), Some((1, 1)));
    }

    #[test]
    fn maps_ranges_across_multiple_hunks() {
        let diff = "@@ -2,1 +2,2 @@\n+x\n@@ -10,1 +10,1 @@\n-y\n+z\n";
        assert_eq!(map_working_range_to_head((4, 4), diff), Some((3, 3)));
        assert_eq!(map_working_range_to_head((10, 10), diff), Some((10, 10)));
    }

    #[test]
    fn parses_records_with_before_and_after_text() {
        let sample = concat!(
            "\u{1e}1111111111111111111111111111111111111111\u{1f}1111111\u{1f}Alice\u{1f}alice@example.com\u{1f}1000\u{1f}third\n",
            "\ndiff --git a/file.txt b/file.txt\n",
            "--- a/file.txt\n+++ b/file.txt\n",
            "@@ -2,1 +2,1 @@\n-old\n+new\n",
            "\u{1e}2222222222222222222222222222222222222222\u{1f}2222222\u{1f}Alice\u{1f}alice@example.com\u{1f}900\u{1f}base\n",
            "\ndiff --git a/file.txt b/file.txt\n",
            "new file mode 100644\n--- /dev/null\n+++ b/file.txt\n",
            "@@ -0,0 +2,1 @@\n+added\n",
        );
        let revisions = parse_log_records(sample);
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].oid, "1111111111111111111111111111111111111111");
        assert_eq!(revisions[0].short_id, "1111111");
        assert_eq!(revisions[0].author, "Alice");
        assert_eq!(revisions[0].summary, "third");
        assert!(!revisions[0].date.is_empty());
        assert_eq!(revisions[0].before, "old");
        assert_eq!(revisions[0].after, "new");
        assert_eq!(revisions[1].before, "");
        assert_eq!(revisions[1].after, "added");
    }

    #[test]
    fn parses_a_deleted_file_record_with_an_empty_after_side() {
        let sample = concat!(
            "\u{1e}3333333333333333333333333333333333333333\u{1f}3333333\u{1f}Bob\u{1f}bob@example.com\u{1f}800\u{1f}delete\n",
            "\ndiff --git a/old.txt b/old.txt\n",
            "deleted file mode 100644\n--- a/old.txt\n+++ /dev/null\n",
            "@@ -2,1 +1,0 @@\n-removed\n",
        );
        let revisions = parse_log_records(sample);
        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].before, "removed");
        assert_eq!(revisions[0].after, "");
    }

    #[test]
    fn parses_empty_output_as_no_records() {
        assert!(parse_log_records("").is_empty());
    }

    #[test]
    fn computes_history_for_a_locally_modified_block() {
        let fixture = TempRepo::init();
        commit_file(&fixture, "file.txt", "line1\nline2\nline3\n", "base");
        commit_file(
            &fixture,
            "file.txt",
            "line1\nline2 changed\nline3\n",
            "second",
        );
        commit_file(
            &fixture,
            "file.txt",
            "line1\nline2 changed again\nline3\n",
            "third",
        );
        fixture.write_file("file.txt", "line1\nline2 working\nline3\n");

        let history = compute_block_history(
            fixture.path(),
            Path::new("file.txt"),
            (2, 2),
            100,
            &OperationCancel::default(),
        )
        .unwrap();
        assert_eq!(history.path, "file.txt");
        assert_eq!(history.head_range, Some((2, 2)));
        assert!(!history.truncated);
        assert!(!history.local_only);
        let summaries: Vec<&str> = history
            .revisions
            .iter()
            .map(|revision| revision.summary.as_str())
            .collect();
        assert_eq!(summaries, vec!["third", "second", "base"]);
        assert_eq!(history.revisions[0].before, "line2 changed");
        assert_eq!(history.revisions[0].after, "line2 changed again");
        assert_eq!(history.revisions[1].before, "line2");
        assert_eq!(history.revisions[1].after, "line2 changed");
        assert_eq!(history.revisions[2].before, "");
        assert_eq!(history.revisions[2].after, "line2");
    }

    #[test]
    fn truncates_at_the_revision_limit() {
        let fixture = TempRepo::init();
        commit_file(&fixture, "file.txt", "line1\nline2\nline3\n", "base");
        commit_file(
            &fixture,
            "file.txt",
            "line1\nline2 changed\nline3\n",
            "second",
        );
        commit_file(
            &fixture,
            "file.txt",
            "line1\nline2 changed again\nline3\n",
            "third",
        );

        let history = compute_block_history(
            fixture.path(),
            Path::new("file.txt"),
            (2, 2),
            2,
            &OperationCancel::default(),
        )
        .unwrap();
        assert_eq!(history.revisions.len(), 2);
        assert!(history.truncated);
    }

    #[test]
    fn marks_a_purely_added_selection_as_local_only() {
        let fixture = TempRepo::init();
        commit_file(&fixture, "file.txt", "line1\nline2\nline3\n", "base");
        fixture.write_file("file.txt", "line1\ninserted\nline2\nline3\n");

        let history = compute_block_history(
            fixture.path(),
            Path::new("file.txt"),
            (2, 2),
            100,
            &OperationCancel::default(),
        )
        .unwrap();
        assert!(history.local_only);
        assert!(history.revisions.is_empty());
        assert_eq!(history.head_range, None);
    }

    #[test]
    fn marks_a_file_missing_from_head_as_local_only() {
        let fixture = TempRepo::init();
        commit_file(&fixture, "tracked.txt", "base\n", "base");
        fixture.write_file("new.txt", "hello\n");

        let history = compute_block_history(
            fixture.path(),
            Path::new("new.txt"),
            (1, 1),
            100,
            &OperationCancel::default(),
        )
        .unwrap();
        assert!(history.local_only);
        assert!(history.revisions.is_empty());
        assert_eq!(history.head_range, None);
    }

    #[test]
    fn a_cancelled_operation_returns_an_error() {
        let fixture = TempRepo::init();
        commit_file(&fixture, "file.txt", "line1\nline2\nline3\n", "base");
        let cancel = OperationCancel::default();
        cancel.cancel();
        let result =
            compute_block_history(fixture.path(), Path::new("file.txt"), (2, 2), 100, &cancel);
        assert!(result.is_err());
    }
}
