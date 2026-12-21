//! Undoing a conflict resolution: Git keeps the original stages in the
//! index's resolve-undo extension, so a resolved path can be turned back into
//! a conflict while the operation is still in progress.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use anyhow::{bail, Context as _, Result};
use git2::Repository;

use super::local_ops::ensure_repo_relative_path;

/// One saved conflict stage from Git's resolve-undo extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStage {
    pub stage: u8,
    /// Octal mode as Git prints it, e.g. `100644`.
    pub mode: String,
    pub oid: String,
}

/// A resolved path whose original conflict stages Git still remembers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConflict {
    pub path: String,
    pub stages: Vec<ResolvedStage>,
}

struct LsFileEntry {
    mode: String,
    oid: String,
    stage: u8,
    path: String,
}

fn conflict_operation_in_progress(repo: &Repository) -> bool {
    use git2::RepositoryState::{
        ApplyMailbox, ApplyMailboxOrRebase, CherryPick, CherryPickSequence, Merge, Rebase,
        RebaseInteractive, RebaseMerge, Revert, RevertSequence,
    };
    if matches!(
        repo.state(),
        Merge
            | Revert
            | RevertSequence
            | CherryPick
            | CherryPickSequence
            | Rebase
            | RebaseInteractive
            | RebaseMerge
            | ApplyMailbox
            | ApplyMailboxOrRebase
    ) {
        return true;
    }
    // libgit2 can report Clean for a rebase whose state directory git wrote.
    let git_dir = repo.path();
    [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "rebase-merge",
        "rebase-apply",
    ]
    .iter()
    .any(|name| git_dir.join(name).exists())
}

fn parse_ls_files_z(bytes: &[u8]) -> Vec<LsFileEntry> {
    let mut entries = Vec::new();
    for record in bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let info = String::from_utf8_lossy(&record[..tab]);
        let mut fields = info.split_whitespace();
        let (Some(mode), Some(oid), Some(stage)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(stage) = stage.parse::<u8>() else {
            continue;
        };
        entries.push(LsFileEntry {
            mode: mode.to_string(),
            oid: oid.to_string(),
            stage,
            path: String::from_utf8_lossy(&record[tab + 1..]).into_owned(),
        });
    }
    entries
}

fn ls_files_entries(worktree_path: &Path, flag: &str) -> Result<Vec<LsFileEntry>> {
    let output = super::git_read_command()
        .current_dir(worktree_path)
        .args(["ls-files", "-z", flag])
        .output()
        .context("Failed to run git ls-files")?;
    if !output.status.success() {
        bail!(
            "git ls-files {flag} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(parse_ls_files_z(&output.stdout))
}

/// Paths whose conflict was resolved during the operation in progress, in the
/// order Git reports them. Empty outside a merge, rebase, revert or
/// cherry-pick (or when nothing has been resolved yet).
pub fn resolved_conflicts_at(worktree_path: &Path) -> Result<Vec<ResolvedConflict>> {
    let repo = Repository::open(worktree_path)
        .with_context(|| format!("Could not open repository at {}", worktree_path.display()))?;
    if !conflict_operation_in_progress(&repo) {
        return Ok(Vec::new());
    }

    let saved = ls_files_entries(worktree_path, "--resolve-undo")?;
    if saved.is_empty() {
        return Ok(Vec::new());
    }
    let unmerged: HashSet<String> = ls_files_entries(worktree_path, "--unmerged")?
        .into_iter()
        .map(|entry| entry.path)
        .collect();

    let mut order = Vec::new();
    let mut by_path: HashMap<String, Vec<ResolvedStage>> = HashMap::new();
    for entry in saved {
        if !(1..=3).contains(&entry.stage) || unmerged.contains(&entry.path) {
            continue;
        }
        if !by_path.contains_key(&entry.path) {
            order.push(entry.path.clone());
        }
        by_path.entry(entry.path).or_default().push(ResolvedStage {
            stage: entry.stage,
            mode: entry.mode,
            oid: entry.oid,
        });
    }

    let mut conflicts = Vec::with_capacity(order.len());
    for path in order {
        let mut stages = by_path.remove(&path).unwrap_or_default();
        stages.sort_by_key(|stage| stage.stage);
        conflicts.push(ResolvedConflict { path, stages });
    }
    Ok(conflicts)
}

/// [`resolved_conflicts_at`] reduced to the paths the UI needs.
pub fn resolved_conflict_paths_at(worktree_path: &Path) -> Result<Vec<String>> {
    Ok(resolved_conflicts_at(worktree_path)?
        .into_iter()
        .map(|conflict| conflict.path)
        .collect())
}

fn run_git_paths_checked(worktree_path: &Path, args: &[&str], paths: &[String]) -> Result<()> {
    let output =
        super::git_cli::run_git_paths(worktree_path, args, paths).context("Failed to run git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn run_update_index_info(worktree_path: &Path, input: &[u8]) -> Result<()> {
    let mut command = super::git_command();
    command
        .current_dir(worktree_path)
        .args(["update-index", "-z", "--index-info"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("Failed to run git update-index")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input)?;
    }
    let output = child
        .wait_with_output()
        .context("Failed to wait for git update-index")?;
    if !output.status.success() {
        bail!(
            "git update-index failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Turn the named resolved paths back into unresolved conflicts while the
/// operation is still in progress. All paths are checked before anything is
/// changed, so a stale request leaves the repository untouched.
pub(crate) fn revert_conflict_resolutions_in(worktree_path: &Path, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let repo = Repository::open(worktree_path)
        .with_context(|| format!("Could not open repository at {}", worktree_path.display()))?;
    if !conflict_operation_in_progress(&repo) {
        bail!("No merge, rebase, revert or cherry-pick is in progress.");
    }

    let conflicts = resolved_conflicts_at(worktree_path)?;
    let by_path: HashMap<&str, &ResolvedConflict> = conflicts
        .iter()
        .map(|conflict| (conflict.path.as_str(), conflict))
        .collect();
    let index = repo.index().context("Failed to open the index")?;

    let mut seen = HashSet::new();
    let mut selected: Vec<&ResolvedConflict> = Vec::new();
    for path in paths {
        let relative = Path::new(path);
        ensure_repo_relative_path(relative)?;
        if !seen.insert(path.as_str()) {
            continue;
        }
        let Some(conflict) = by_path.get(path.as_str()) else {
            bail!("'{path}' has no resolved conflict to revert; refresh and try again.");
        };
        if index.get_path(relative, 0).is_none() {
            bail!("'{path}' is no longer resolved; refresh and try again.");
        }
        let has_ours = conflict.stages.iter().any(|stage| stage.stage == 2);
        let has_theirs = conflict.stages.iter().any(|stage| stage.stage == 3);
        if !has_ours && !has_theirs {
            bail!("'{path}' has no saved conflict stages to restore.");
        }
        selected.push(conflict);
    }

    let mut merge_paths = Vec::new();
    let mut single_conflicts = Vec::new();
    let mut ours_paths = Vec::new();
    let mut theirs_paths = Vec::new();
    for conflict in selected {
        let has_ours = conflict.stages.iter().any(|stage| stage.stage == 2);
        let has_theirs = conflict.stages.iter().any(|stage| stage.stage == 3);
        if has_ours && has_theirs {
            merge_paths.push(conflict.path.clone());
        } else {
            single_conflicts.push(conflict.clone());
            if has_ours {
                ours_paths.push(conflict.path.clone());
            } else {
                theirs_paths.push(conflict.path.clone());
            }
        }
    }

    if !merge_paths.is_empty() {
        run_git_paths_checked(
            worktree_path,
            &[
                "checkout",
                "--merge",
                "--no-recurse-submodules",
                "--ignore-skip-worktree-bits",
            ],
            &merge_paths,
        )?;
    }

    if !single_conflicts.is_empty() {
        let mut input = Vec::new();
        for conflict in &single_conflicts {
            write!(input, "0 {}\t", git2::Oid::ZERO_SHA1)?;
            input.extend_from_slice(conflict.path.as_bytes());
            input.push(0);
            for stage in &conflict.stages {
                write!(input, "{} {} {}\t", stage.mode, stage.oid, stage.stage)?;
                input.extend_from_slice(conflict.path.as_bytes());
                input.push(0);
            }
        }
        run_update_index_info(worktree_path, &input)?;
        if !ours_paths.is_empty() {
            run_git_paths_checked(
                worktree_path,
                &[
                    "checkout",
                    "--ours",
                    "--no-recurse-submodules",
                    "--ignore-skip-worktree-bits",
                ],
                &ours_paths,
            )?;
        }
        if !theirs_paths.is_empty() {
            run_git_paths_checked(
                worktree_path,
                &[
                    "checkout",
                    "--theirs",
                    "--no-recurse-submodules",
                    "--ignore-skip-worktree-bits",
                ],
                &theirs_paths,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgitui_test_support::TempRepo;
    use std::path::Path;
    use std::process::{Command, Output};

    fn git_command(dir: &Path, args: &[&str]) -> Command {
        let mut command = crate::project::git_command();
        command.current_dir(dir);
        crate::project::git_cli::push_git_args(&mut command, args);
        command
    }

    fn git_run(dir: &Path, args: &[&str]) -> Output {
        git_command(dir, args).output().expect("git should run")
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let output = git_run(dir, args);
        assert!(
            output.status.success(),
            "git {args:?} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn repo_with_modify_modify_conflict() -> TempRepo {
        let repo = TempRepo::init();
        repo.write_file("f.txt", "base\n");
        git_ok(repo.path(), &["add", "f.txt"]);
        git_ok(repo.path(), &["commit", "-qm", "base"]);
        git_ok(repo.path(), &["branch", "other"]);
        repo.write_file("f.txt", "ours\n");
        git_ok(repo.path(), &["commit", "-qam", "ours"]);
        git_ok(repo.path(), &["checkout", "-q", "other"]);
        repo.write_file("f.txt", "theirs\n");
        git_ok(repo.path(), &["commit", "-qam", "theirs"]);
        git_ok(repo.path(), &["checkout", "-q", "main"]);
        let merge = git_run(repo.path(), &["merge", "other"]);
        assert!(!merge.status.success(), "merge should stop on a conflict");
        repo
    }

    fn repo_with_modify_delete_conflict() -> TempRepo {
        let repo = TempRepo::init();
        repo.write_file("f.txt", "base\n");
        git_ok(repo.path(), &["add", "f.txt"]);
        git_ok(repo.path(), &["commit", "-qm", "base"]);
        git_ok(repo.path(), &["branch", "other"]);
        repo.write_file("f.txt", "ours\n");
        git_ok(repo.path(), &["commit", "-qam", "ours"]);
        git_ok(repo.path(), &["checkout", "-q", "other"]);
        git_ok(repo.path(), &["rm", "-q", "f.txt"]);
        git_ok(repo.path(), &["commit", "-qm", "delete"]);
        git_ok(repo.path(), &["checkout", "-q", "main"]);
        let merge = git_run(repo.path(), &["merge", "other"]);
        assert!(!merge.status.success(), "merge should stop on a conflict");
        repo
    }

    fn resolve_with(repo: &TempRepo, path: &str, content: &str) {
        repo.write_file(path, content);
        git_ok(repo.path(), &["add", path]);
    }

    #[test]
    fn both_sided_conflict_can_be_reverted() {
        let repo = repo_with_modify_modify_conflict();
        resolve_with(&repo, "f.txt", "resolved\n");

        let resolved = resolved_conflicts_at(repo.path()).expect("list resolved conflicts");
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].path, "f.txt");
        let stages: Vec<u8> = resolved[0].stages.iter().map(|stage| stage.stage).collect();
        assert_eq!(stages, vec![1, 2, 3]);

        revert_conflict_resolutions_in(repo.path(), &["f.txt".to_string()])
            .expect("revert should restore the conflict");

        let unmerged = git_ok(repo.path(), &["ls-files", "-u"]);
        assert_eq!(unmerged.lines().count(), 3, "unmerged:\n{unmerged}");
        let worktree = std::fs::read_to_string(repo.path().join("f.txt")).expect("f.txt");
        assert!(
            worktree.contains("<<<<<<<") && worktree.contains(">>>>>>>"),
            "conflict markers should be back:\n{worktree}"
        );
        assert!(resolved_conflicts_at(repo.path()).expect("list").is_empty());
    }

    #[test]
    fn modify_delete_conflict_can_be_reverted() {
        let repo = repo_with_modify_delete_conflict();
        resolve_with(&repo, "f.txt", "ours\n");

        let resolved = resolved_conflicts_at(repo.path()).expect("list resolved conflicts");
        assert_eq!(resolved.len(), 1);
        let stages: Vec<u8> = resolved[0].stages.iter().map(|stage| stage.stage).collect();
        assert_eq!(stages, vec![1, 2], "modify/delete has no incoming stage");

        revert_conflict_resolutions_in(repo.path(), &["f.txt".to_string()])
            .expect("revert should restore the modify/delete conflict");

        let unmerged = git_ok(repo.path(), &["ls-files", "-u"]);
        assert_eq!(unmerged.lines().count(), 2, "unmerged:\n{unmerged}");
        let index = git2::Repository::open(repo.path())
            .expect("repo")
            .index()
            .expect("index");
        let conflict = index
            .conflict_get(Path::new("f.txt"))
            .expect("f.txt should be conflicted again");
        assert!(conflict.ancestor.is_some());
        assert!(conflict.our.is_some());
        assert!(conflict.their.is_none());
        let worktree = std::fs::read_to_string(repo.path().join("f.txt")).expect("f.txt");
        assert_eq!(worktree, "ours\n");
    }

    #[test]
    fn no_operation_has_no_resolved_conflicts_and_refuses_revert() {
        let repo = TempRepo::init();
        repo.write_file("f.txt", "content\n");
        git_ok(repo.path(), &["add", "f.txt"]);
        git_ok(repo.path(), &["commit", "-qm", "base"]);

        assert!(resolved_conflicts_at(repo.path()).expect("list").is_empty());
        assert!(revert_conflict_resolutions_in(repo.path(), &["f.txt".to_string()]).is_err());
    }

    #[test]
    fn a_stale_request_leaves_every_path_untouched() {
        let repo = repo_with_modify_modify_conflict();
        resolve_with(&repo, "f.txt", "resolved\n");

        let error = revert_conflict_resolutions_in(
            repo.path(),
            &["f.txt".to_string(), "missing.txt".to_string()],
        )
        .expect_err("unknown path should refuse the whole request");
        assert!(error.to_string().contains("missing.txt"));

        let index = git2::Repository::open(repo.path())
            .expect("repo")
            .index()
            .expect("index");
        assert!(
            index.get_path(Path::new("f.txt"), 0).is_some(),
            "f.txt must stay resolved after a refused request"
        );
    }
}
