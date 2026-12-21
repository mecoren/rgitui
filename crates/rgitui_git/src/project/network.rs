use super::failure::{failure_of, OperationFailure};
use super::messages::{error, error_message};
use anyhow::{Context as _, Result};
use git2::Repository;
use gpui::{AsyncApp, Context, Task, WeakEntity};
use rgitui_i18n::{msg, msgp, Message};
use std::path::{Path, PathBuf};

use crate::progress::NetworkProgress;
use crate::types::*;

use super::argsafe::{validate_branch_name, validate_remote_name};
use super::auth::{
    resolve_raw_remote_url, run_git_network_command, run_git_network_command_with_config,
};
use super::autostash::{pending_autostash, AutostashRestore};
use super::local_ops::format_path_list;
use super::proxy::NetworkProxyState;
use super::{
    head_branch_name, parse_remote_tracking_ref, pull_target, push_target,
    repo_has_worktree_changes, GitProject, GitProjectEvent, RefreshData,
};

/// Open the repository handle for a specific working tree. Network operations
/// resolve their branch and upstream from *this* checkout, which is what makes
/// pushing from an inspected worktree push that worktree's branch rather than
/// the branch the main checkout happens to be on.
fn open_worktree_repo(worktree_path: &Path) -> Result<Repository> {
    Repository::open(worktree_path)
        .with_context(|| format!("Failed to open worktree at {}", worktree_path.display()))
}

/// How a pull ended, when git got far enough to leave something to report.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PullOutcome {
    /// There was nothing to integrate.
    UpToDate,
    /// The remote branch was integrated.
    Updated,
    /// Git stopped part-way with a merge or rebase to resolve.
    Conflicts {
        count: usize,
        /// Git stashed uncommitted changes first and is holding them until the
        /// operation is continued or aborted.
        autostash_pending: bool,
    },
}

#[derive(Debug)]
struct PullReport {
    outcome: PullOutcome,
    /// What git printed.
    output: Option<String>,
    /// The pull itself went through, but reapplying the changes git had
    /// stashed for it conflicted. Git has put them in the stash list.
    autostash_conflicted: bool,
}

/// A pull git refused or could not carry out.
#[derive(Debug)]
struct PullFailure {
    error: anyhow::Error,
    /// See [`PullAttempt::blocked_by_local_changes`].
    blocked_by_local_changes: bool,
}

impl From<anyhow::Error> for PullFailure {
    fn from(error: anyhow::Error) -> Self {
        Self {
            error,
            blocked_by_local_changes: false,
        }
    }
}

impl From<git2::Error> for PullFailure {
    fn from(error: git2::Error) -> Self {
        anyhow::Error::from(error).into()
    }
}

/// What stood in the way when git refused to pull over uncommitted changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LocalChangesBlock {
    /// An incoming commit touches these files, which have uncommitted changes.
    Files(Vec<String>),
    /// The pull rebases, and a rebase will not start with any tracked file
    /// changed, whichever files the incoming commits touch.
    Rebase,
}

/// Recognise git refusing a pull because of uncommitted changes to tracked
/// files, from its output (which [`super::git_command`] keeps in English).
///
/// Only that refusal counts. Git words an untracked file standing in the way
/// almost identically, but a stash does not take untracked files, so offering
/// autostash for it would promise a fix that does not work.
fn local_changes_block(output: &str) -> Option<LocalChangesBlock> {
    if output.contains("cannot pull with rebase") {
        return Some(LocalChangesBlock::Rebase);
    }

    let mut lines = output.lines().skip_while(|line| {
        !line.contains("Your local changes to the following files would be overwritten")
    });
    lines.next()?;
    // The files follow, indented, up to git's advice on what to do about them.
    let files = lines
        .take_while(|line| line.starts_with([' ', '\t']))
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    Some(LocalChangesBlock::Files(files))
}

impl LocalChangesBlock {
    fn message(&self) -> Message {
        match self {
            LocalChangesBlock::Files(files) if !files.is_empty() => msg!(
                "git.pull.blocked_files_detail",
                paths = format_path_list(files)
            ),
            LocalChangesBlock::Files(_) => msg!("git.pull.blocked_detail"),
            LocalChangesBlock::Rebase => msg!("git.pull.blocked_rebase_detail"),
        }
    }
}

/// Config entries as the borrowed `-c` pairs the git runner expects.
fn config_refs(entries: &[(String, String)]) -> Vec<(&str, &str)> {
    entries
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}

/// The proxy configuration for `args` in `worktree_path`, when the remote URL
/// is GitHub and the proxy has not already failed this session.
fn proxy_config_for_args(
    worktree_path: &Path,
    args: &[&str],
    proxy: &NetworkProxyState,
) -> Option<Vec<(String, String)>> {
    let remote_url = resolve_raw_remote_url(worktree_path, args)?;
    proxy.proxy_config(&remote_url)
}

/// Whether a failed proxy attempt may be retried directly without disturbing
/// work already in progress: the checkout must still be clean, with no
/// unresolved entries and no autostash waiting to be restored.
fn pull_can_fall_back(repo: &Repository) -> bool {
    repo.state() == git2::RepositoryState::Clean
        && repo
            .index()
            .map(|index| !index.has_conflicts())
            .unwrap_or(false)
        && pending_autostash(repo).is_none()
}

/// Fetch `remote_name`, trying the proxy first when configured. On a proxy
/// failure the direct route gets one attempt and `true` is returned so the
/// caller can remember the failure for this session.
fn run_fetch_with_proxy(
    worktree_path: &Path,
    remote_name: &str,
    progress: &NetworkProgress,
    proxy: &NetworkProxyState,
) -> (Result<Option<String>>, bool) {
    let args = ["fetch", "--prune", remote_name];
    if let Some(entries) = proxy_config_for_args(worktree_path, &args, proxy) {
        let config = config_refs(&entries);
        match run_git_network_command_with_config(
            worktree_path,
            &args,
            Some(progress),
            &config,
            None,
            true,
        ) {
            Ok(details) => return (Ok(details), false),
            Err(error) => {
                log::info!("fetch: proxy attempt failed, retrying directly: {}", error);
                progress.clear();
                let notice = rgitui_i18n::t!("git.fetch.proxy_fallback");
                progress.push(&notice);
                let direct = run_git_network_command(worktree_path, &args, Some(progress));
                return (direct, true);
            }
        }
    }
    (
        run_git_network_command(worktree_path, &args, Some(progress)),
        false,
    )
}

fn pull_report_from_result(
    worktree_path: &Path,
    state_before: git2::RepositoryState,
    result: Result<Option<String>>,
) -> Result<PullReport, PullFailure> {
    match result {
        Ok(output) => {
            let up_to_date = output
                .as_deref()
                .is_some_and(|text| text.contains("Already up to date."));
            // Git exits successfully with unmerged entries in exactly one case:
            // the pull went through and reapplying its autostash conflicted.
            let autostash_conflicted = Repository::open(worktree_path)?.index()?.has_conflicts();
            Ok(PullReport {
                outcome: if up_to_date {
                    PullOutcome::UpToDate
                } else {
                    PullOutcome::Updated
                },
                output,
                autostash_conflicted,
            })
        }
        Err(e) => {
            let text = e.to_string();
            let repo = Repository::open(worktree_path)?;
            // A pull that leaves a merge or rebase behind stopped part-way,
            // whatever it printed; one that was already in progress did not
            // come from this pull.
            let stopped = state_before == git2::RepositoryState::Clean
                && repo.state() != git2::RepositoryState::Clean;
            if stopped || text.contains("CONFLICT") || text.contains("Automatic merge failed") {
                Ok(PullReport {
                    outcome: PullOutcome::Conflicts {
                        count: repo.index()?.conflicts()?.count(),
                        autostash_pending: pending_autostash(&repo).is_some(),
                    },
                    output: Some(text),
                    autostash_conflicted: false,
                })
            } else if let Some(block) = local_changes_block(&text) {
                Err(PullFailure {
                    error: error(block.message()),
                    blocked_by_local_changes: true,
                })
            } else {
                Err(e.into())
            }
        }
    }
}

/// Run `git pull` in `worktree_path` and work out what it left behind.
///
/// Whether uncommitted changes stop the pull is `local_changes`' call. Under
/// [`PullLocalChanges::GitDecides`] nothing is checked up front: git refuses on
/// its own, touching nothing, when an incoming commit would overwrite one, and
/// that refusal comes back as a [`PullFailure`] marked as blocked.
fn run_pull_with_proxy(
    worktree_path: &Path,
    remote_name: &str,
    branch_name: &str,
    local_changes: PullLocalChanges,
    progress: &NetworkProgress,
    proxy: &NetworkProxyState,
) -> (Result<PullReport, PullFailure>, bool) {
    if let Err(error) = validate_remote_name(remote_name) {
        return (Err(error.into()), false);
    }
    if let Err(error) = validate_branch_name(branch_name) {
        return (Err(error.into()), false);
    }

    let state_before = {
        let repo = match Repository::open(worktree_path) {
            Ok(repo) => repo,
            Err(error) => return (Err(error.into()), false),
        };
        if local_changes == PullLocalChanges::RequireClean {
            match repo_has_worktree_changes(&repo) {
                Ok(true) => {
                    return (
                        Err(PullFailure {
                            error: error(msg!(
                                "git.error.clean_worktree_required",
                                operation = GitOperationKind::Pull.name()
                            )),
                            blocked_by_local_changes: true,
                        }),
                        false,
                    )
                }
                Ok(false) => {}
                Err(error) => return (Err(error.into()), false),
            }
        }
        repo.state()
    };

    let mut args = vec!["pull"];
    if local_changes == PullLocalChanges::Autostash {
        args.push("--autostash");
    }
    args.push(remote_name);
    args.push(branch_name);

    if let Some(entries) = proxy_config_for_args(worktree_path, &args, proxy) {
        let config = config_refs(&entries);
        let result = run_git_network_command_with_config(
            worktree_path,
            &args,
            Some(progress),
            &config,
            None,
            true,
        );
        return match result {
            Ok(output) => (
                pull_report_from_result(worktree_path, state_before, Ok(output)),
                false,
            ),
            Err(proxy_error) => {
                match pull_report_from_result(worktree_path, state_before, Err(proxy_error)) {
                    // The proxy got far enough for git to stop on a conflict.
                    Ok(report) => (Ok(report), false),
                    // A local-change refusal is a pull outcome, not a proxy failure.
                    Err(failure) if failure.blocked_by_local_changes => (Err(failure), false),
                    Err(failure) => {
                        let can_fall_back = Repository::open(worktree_path)
                            .ok()
                            .is_some_and(|repo| pull_can_fall_back(&repo));
                        if !can_fall_back {
                            return (Err(failure), false);
                        }
                        log::info!(
                            "pull: proxy attempt failed, retrying directly: {}",
                            failure.error
                        );
                        progress.clear();
                        let notice = rgitui_i18n::t!("git.pull.proxy_fallback");
                        progress.push(&notice);
                        let direct = run_git_network_command(worktree_path, &args, Some(progress));
                        (
                            pull_report_from_result(worktree_path, state_before, direct),
                            true,
                        )
                    }
                }
            }
        };
    }

    let direct = run_git_network_command(worktree_path, &args, Some(progress));
    (
        pull_report_from_result(worktree_path, state_before, direct),
        false,
    )
}

/// Delete `branch_name` on `remote_name`, returning what git printed.
fn delete_remote_branch(
    worktree_path: &Path,
    remote_name: &str,
    branch_name: &str,
    progress: &NetworkProgress,
) -> Result<Option<String>> {
    validate_remote_name(remote_name)?;
    validate_branch_name(branch_name)?;
    run_git_network_command(
        worktree_path,
        &["push", remote_name, "--delete", branch_name],
        Some(progress),
    )
}

/// Publish `oid` as `branch_name` on `remote_name`, returning what git
/// printed.
fn publish_remote_branch(
    worktree_path: &Path,
    remote_name: &str,
    branch_name: &str,
    oid: git2::Oid,
    progress: &NetworkProgress,
) -> Result<Option<String>> {
    validate_remote_name(remote_name)?;
    validate_branch_name(branch_name)?;
    let refspec = format!("{oid}:refs/heads/{branch_name}");
    run_git_network_command(
        worktree_path,
        &["push", remote_name, &refspec],
        Some(progress),
    )
}

/// Rename `old_branch` to `new_branch` on `remote_name`: publish the new name
/// at the old tip, then delete the old name.
///
/// Two pushes rather than one refspec pair, so that a refusal to delete (a
/// protected or default branch) is reported as exactly that, after the new
/// branch has already been published.
fn rename_remote_branch(
    worktree_path: &Path,
    remote_name: &str,
    old_branch: &str,
    new_branch: &str,
    progress: &NetworkProgress,
) -> Result<Option<String>> {
    validate_remote_name(remote_name)?;
    validate_branch_name(old_branch)?;
    validate_branch_name(new_branch)?;

    let old_ref = format!("refs/remotes/{remote_name}/{old_branch}");
    let new_ref = format!("refs/remotes/{remote_name}/{new_branch}");
    let missing = || {
        error(msg!(
            "git.error.remote_branch_not_found",
            remote = remote_name,
            branch = old_branch
        ))
    };
    let oid = {
        let repo = Repository::open(worktree_path)?;
        let reference = repo.find_reference(&old_ref).map_err(|_| missing())?;
        reference.target().ok_or_else(missing)?
    };

    let created = publish_remote_branch(worktree_path, remote_name, new_branch, oid, progress)?;
    if let Err(delete_error) = run_git_network_command(
        worktree_path,
        &["push", remote_name, "--delete", old_branch],
        Some(progress),
    ) {
        return Err(error(msg!(
            "git.rename_remote_branch.partial",
            remote = remote_name,
            old_branch = old_branch,
            new_branch = new_branch,
            error = error_message(&delete_error)
        )));
    }

    // git updates the remote-tracking refs of both names itself; make sure of
    // it anyway, so the sidebar does not keep showing the old branch until the
    // next fetch.
    if let Ok(repo) = Repository::open(worktree_path) {
        let _ = repo.reference(&new_ref, oid, true, "rename remote branch");
        if let Ok(mut stale) = repo.find_reference(&old_ref) {
            let _ = stale.delete();
        }
    }
    Ok(created)
}

/// How a non-current branch ended up after its upstream was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UpdateBranchOutcome {
    /// The branch was behind upstream and its ref moved forward.
    FastForwarded { incoming: usize },
    /// Already level with upstream, or ahead of it; nothing moved.
    UpToDate { ahead: usize },
}

#[derive(Debug)]
struct UpdateBranchReport {
    remote: String,
    remote_branch: String,
    outcome: UpdateBranchOutcome,
}

/// A branch update that stopped. A fetch failure may succeed on a retry; a
/// branch that has diverged, has no upstream, or is checked out here will
/// fail the same way however often it is tried.
#[derive(Debug)]
struct UpdateBranchFailure {
    error: anyhow::Error,
    retryable: bool,
}

impl UpdateBranchFailure {
    fn terminal(error: anyhow::Error) -> Self {
        Self {
            error,
            retryable: false,
        }
    }
}

impl From<anyhow::Error> for UpdateBranchFailure {
    fn from(error: anyhow::Error) -> Self {
        Self::terminal(error)
    }
}

impl From<git2::Error> for UpdateBranchFailure {
    fn from(error: git2::Error) -> Self {
        Self::terminal(anyhow::Error::from(error))
    }
}

/// The upstream remote and remote branch a local branch tracks, if any.
fn branch_upstream(repo: &Repository, branch_name: &str) -> Option<(String, String)> {
    let branch = repo
        .find_branch(branch_name, git2::BranchType::Local)
        .ok()?;
    let upstream = branch.upstream().ok()?;
    let name = upstream.name().ok().flatten()?;
    parse_remote_tracking_ref(name)
}

/// The local branch checked out at `path`, or `None` when the folder is gone,
/// cannot be opened, or has a detached HEAD.
fn worktree_head_branch(path: &Path) -> Option<String> {
    Repository::open(path)
        .ok()
        .and_then(|repo| head_branch_name(&repo).ok())
}

/// Find the worktree, including the main checkout, that has `branch` checked
/// out. Moving a branch ref while any worktree has it checked out would leave
/// that worktree's HEAD and files out of step, so the caller has to fast-forward
/// there with git instead.
fn worktree_checked_out_branch(repo_path: &Path, branch: &str) -> Option<PathBuf> {
    let repo = Repository::open(repo_path).ok()?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(workdir) = repo.workdir() {
        candidates.push(workdir.to_path_buf());
    }
    // Opening a linked worktree puts the main checkout at the parent of the
    // common git directory. That is only a guess, so it counts only when the
    // candidate opens a checkout sharing this repository's common git dir.
    let common_dir = repo.commondir().to_path_buf();
    if common_dir != repo.path() {
        if let Some(main_workdir) = common_dir
            .parent()
            .and_then(|candidate| Repository::open(candidate).ok())
            .filter(|main| main.commondir() == common_dir)
            .and_then(|main| main.workdir().map(Path::to_path_buf))
        {
            candidates.push(main_workdir);
        }
    }
    if let Ok(names) = repo.worktrees() {
        for name in names.iter().filter_map(|name| name.ok().flatten()) {
            if let Ok(worktree) = repo.find_worktree(name) {
                candidates.push(worktree.path().to_path_buf());
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates
        .into_iter()
        .find(|path| path.is_dir() && worktree_head_branch(path).as_deref() == Some(branch))
}

/// Fast-forward the branch checked out at `path` with git itself, so the
/// worktree's HEAD, index and files move together. A dirty worktree that the
/// incoming commits would overwrite is refused by git without losing anything.
fn fast_forward_checked_out_worktree(path: &Path, target: git2::Oid) -> Result<()> {
    let target = target.to_string();
    let output = super::git_command()
        .current_dir(path)
        .args(["merge", "--ff-only", target.as_str()])
        .output()
        .with_context(|| format!("Failed to run git merge in {}", path.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let detail = match (stderr.is_empty(), stdout.is_empty()) {
        (false, true) => stderr,
        (true, false) => stdout,
        (false, false) => format!("{stderr}\n{stdout}"),
        (true, true) => format!(
            "git merge --ff-only failed in {} with {}",
            path.display(),
            output.status
        ),
    };
    anyhow::bail!(detail)
}

/// Compare a non-current local branch with its refreshed upstream and apply a
/// fast-forward when the branch is behind.
fn apply_branch_update(
    worktree_path: &Path,
    branch_name: &str,
    remote: &str,
    remote_branch: &str,
) -> Result<UpdateBranchOutcome, UpdateBranchFailure> {
    let repo = open_worktree_repo(worktree_path)?;
    let local_oid = repo
        .find_branch(branch_name, git2::BranchType::Local)
        .ok()
        .and_then(|branch| branch.get().target())
        .ok_or_else(|| {
            UpdateBranchFailure::terminal(error(msg!(
                "git.error.branch_not_found",
                branch = branch_name
            )))
        })?;
    let upstream_ref = format!("refs/remotes/{remote}/{remote_branch}");
    let upstream_oid = repo
        .find_reference(&upstream_ref)
        .ok()
        .and_then(|reference| reference.target())
        .ok_or_else(|| {
            UpdateBranchFailure::terminal(error(msg!(
                "git.error.update_branch_upstream_missing",
                remote = remote,
                remote_branch = remote_branch
            )))
        })?;

    if local_oid == upstream_oid {
        return Ok(UpdateBranchOutcome::UpToDate { ahead: 0 });
    }
    let (ahead_local, behind_local) = repo.graph_ahead_behind(local_oid, upstream_oid)?;
    if ahead_local > 0 && behind_local > 0 {
        return Err(UpdateBranchFailure::terminal(error(msg!(
            "git.error.update_branch_diverged",
            branch = branch_name,
            remote = remote,
            remote_branch = remote_branch,
            ahead = ahead_local,
            behind = behind_local
        ))));
    }
    if behind_local == 0 {
        return Ok(UpdateBranchOutcome::UpToDate { ahead: ahead_local });
    }

    match worktree_checked_out_branch(worktree_path, branch_name) {
        Some(path) => {
            drop(repo);
            fast_forward_checked_out_worktree(&path, upstream_oid)?;
        }
        None => {
            let mut reference = repo.find_reference(&format!("refs/heads/{branch_name}"))?;
            reference.set_target(
                upstream_oid,
                &format!("update branch: fast-forward to '{remote}/{remote_branch}'"),
            )?;
        }
    }
    Ok(UpdateBranchOutcome::FastForwarded {
        incoming: behind_local,
    })
}

/// Fetch the upstream of `branch_name` and fast-forward the branch to it when
/// that is possible without a checkout.
fn update_branch(
    worktree_path: &Path,
    branch_name: &str,
    progress: &NetworkProgress,
    proxy: &NetworkProxyState,
) -> (Result<UpdateBranchReport, UpdateBranchFailure>, bool) {
    if let Err(error) = validate_branch_name(branch_name) {
        return (Err(UpdateBranchFailure::terminal(error)), false);
    }
    let (remote, remote_branch) = match open_worktree_repo(worktree_path) {
        Ok(repo) => {
            if repo
                .find_branch(branch_name, git2::BranchType::Local)
                .is_err()
            {
                return (
                    Err(UpdateBranchFailure::terminal(error(msg!(
                        "git.error.branch_not_found",
                        branch = branch_name
                    )))),
                    false,
                );
            }
            // The workspace routes the checked-out branch to Pull, so reaching
            // here on it means the branch changed hands underneath us; never
            // move a branch this worktree has checked out.
            if head_branch_name(&repo).ok().as_deref() == Some(branch_name) {
                return (
                    Err(UpdateBranchFailure::terminal(error(msg!(
                        "git.error.update_branch_is_current",
                        branch = branch_name
                    )))),
                    false,
                );
            }
            match branch_upstream(&repo, branch_name) {
                Some(upstream) => upstream,
                None => {
                    return (
                        Err(UpdateBranchFailure::terminal(error(msg!(
                            "git.error.update_branch_no_upstream",
                            branch = branch_name
                        )))),
                        false,
                    )
                }
            }
        }
        Err(error) => return (Err(UpdateBranchFailure::terminal(error)), false),
    };
    if let Err(error) =
        validate_remote_name(&remote).and_then(|()| validate_branch_name(&remote_branch))
    {
        return (Err(UpdateBranchFailure::terminal(error)), false);
    }

    let (fetch_result, proxy_failed) =
        run_fetch_with_proxy(worktree_path, &remote, progress, proxy);
    if let Err(error) = fetch_result {
        return (
            Err(UpdateBranchFailure {
                error,
                retryable: true,
            }),
            proxy_failed,
        );
    }
    let outcome = match apply_branch_update(worktree_path, branch_name, &remote, &remote_branch) {
        Ok(outcome) => outcome,
        Err(failure) => return (Err(failure), proxy_failed),
    };
    (
        Ok(UpdateBranchReport {
            remote,
            remote_branch,
            outcome,
        }),
        proxy_failed,
    )
}

impl GitProject {
    pub fn fetch_default_at(
        &mut self,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!("fetch_default: worktree={}", worktree_path.display());
        let remote_name = match self.preferred_remote_name_at(worktree_path) {
            Ok(remote_name) => remote_name,
            Err(error) => {
                return self.fail_to_start_task(
                    GitOperationKind::Fetch,
                    msg!("git.fetch.not_started"),
                    error,
                    true,
                    worktree_path,
                    cx,
                )
            }
        };
        self.fetch_at(&remote_name, worktree_path, cx)
    }

    /// Pull the branch `worktree_path` has checked out from its upstream.
    /// `local_changes` says what to do about uncommitted changes.
    pub fn pull_default_at(
        &mut self,
        local_changes: PullLocalChanges,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "pull_default: local_changes={:?} worktree={}",
            local_changes,
            worktree_path.display()
        );
        let (remote_name, branch_name) =
            match open_worktree_repo(worktree_path).and_then(|repo| pull_target(&repo, None)) {
                Ok(target) => target,
                Err(error) => {
                    return self.fail_to_start_task(
                        GitOperationKind::Pull,
                        msg!("git.pull.not_started"),
                        error,
                        true,
                        worktree_path,
                        cx,
                    )
                }
            };
        self.pull_from_at(&remote_name, &branch_name, local_changes, worktree_path, cx)
    }

    pub fn push_default_at(
        &mut self,
        force: bool,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "push_default: force={} worktree={}",
            force,
            worktree_path.display()
        );
        let (remote_name, branch_name, set_upstream) =
            match open_worktree_repo(worktree_path).and_then(|repo| push_target(&repo, None)) {
                Ok(target) => target,
                Err(error) => {
                    return self.fail_to_start_task(
                        GitOperationKind::push(force),
                        msg!("git.push.not_started"),
                        error,
                        true,
                        worktree_path,
                        cx,
                    )
                }
            };
        self.push_to_at(
            &remote_name,
            &branch_name,
            force,
            set_upstream,
            worktree_path,
            cx,
        )
    }

    /// Fetch from a remote, running git in the given worktree.
    pub fn fetch_at(
        &mut self,
        remote_name: &str,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "fetch: remote={} worktree={}",
            remote_name,
            worktree_path.display()
        );
        let remote_name = remote_name.to_string();
        let task_remote_name = remote_name.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let proxy = self.network_proxy.clone();
        let operation_id = self.begin_network_operation(
            GitOperationKind::Fetch,
            msg!("git.fetch.running", remote = &remote_name),
            Some(remote_name.clone()),
            self.head_branch_at(worktree_path),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: (anyhow::Result<(Option<String>, RefreshData)>, bool) = cx
                .background_executor()
                .spawn(async move {
                    let (fetch_result, proxy_failed) = match validate_remote_name(&task_remote_name)
                    {
                        Ok(()) => run_fetch_with_proxy(
                            &task_worktree_path,
                            &task_remote_name,
                            &task_progress,
                            &proxy,
                        ),
                        Err(error) => (Err(error), false),
                    };
                    let result = fetch_result.and_then(|details| {
                        let data = refresh.gather()?;
                        anyhow::Ok((details, data))
                    });
                    (result, proxy_failed)
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    let (result, proxy_failed) = result;
                    if proxy_failed {
                        this.network_proxy.mark_proxy_failed();
                    }
                    match result {
                        Ok((details, data)) => {
                            this.apply_operation_refresh(data, cx);
                            this.complete_op(
                                operation_id,
                                GitOperationKind::Fetch,
                                msg!("git.fetch.done", remote = &remote_name),
                                (
                                    details
                                        .map(Message::verbatim)
                                        .or(Some(msg!("git.fetch.detail"))),
                                    Some(remote_name.clone()),
                                    this.head_branch.clone(),
                                ),
                                cx,
                            );
                            cx.emit(GitProjectEvent::RefsChanged);
                        }
                        Err(e) => {
                            log::error!("Fetch failed: {}", e);
                            this.fail_op_with_error(
                                operation_id,
                                GitOperationKind::Fetch,
                                msg!("git.fetch.failed", remote = &remote_name),
                                &e,
                                (Some(remote_name.clone()), this.head_branch.clone(), true),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }

    /// Pull into the given worktree, merging into the branch *that* worktree
    /// has checked out.
    pub fn pull_at(
        &mut self,
        remote_name: &str,
        local_changes: PullLocalChanges,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "pull: remote={} local_changes={:?} worktree={}",
            remote_name,
            local_changes,
            worktree_path.display()
        );
        let branch_name = match open_worktree_repo(worktree_path)
            .and_then(|repo| pull_target(&repo, Some(remote_name)).map(|(_, branch)| branch))
        {
            Ok(branch_name) => branch_name,
            Err(error) => {
                return self.fail_to_start_task(
                    GitOperationKind::Pull,
                    msg!("git.pull.not_started"),
                    error,
                    true,
                    worktree_path,
                    cx,
                )
            }
        };
        self.pull_from_at(remote_name, &branch_name, local_changes, worktree_path, cx)
    }

    pub fn pull_from_at(
        &mut self,
        remote_name: &str,
        branch_name: &str,
        local_changes: PullLocalChanges,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "pull_from: remote={} branch={} local_changes={:?} worktree={}",
            remote_name,
            branch_name,
            local_changes,
            worktree_path.display()
        );
        let remote_name = remote_name.to_string();
        let branch_name = branch_name.to_string();
        let task_remote_name = remote_name.clone();
        let task_branch_name = branch_name.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let proxy = self.network_proxy.clone();
        let operation_id = self.begin_network_operation(
            GitOperationKind::Pull,
            if local_changes == PullLocalChanges::Autostash {
                msg!(
                    "git.pull.autostash_running",
                    branch = &branch_name,
                    remote = &remote_name
                )
            } else {
                msg!(
                    "git.pull.running",
                    branch = &branch_name,
                    remote = &remote_name
                )
            },
            Some(remote_name.clone()),
            Some(branch_name.clone()),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: (Result<(PullReport, RefreshData), PullFailure>, bool) = cx
                .background_executor()
                .spawn(async move {
                    let (pull_result, proxy_failed) = run_pull_with_proxy(
                        &task_worktree_path,
                        &task_remote_name,
                        &task_branch_name,
                        local_changes,
                        &task_progress,
                        &proxy,
                    );
                    let result = pull_result.and_then(|report| {
                        let data = refresh.gather()?;
                        Ok((report, data))
                    });
                    (result, proxy_failed)
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    let (result, proxy_failed) = result;
                    if proxy_failed {
                        this.network_proxy.mark_proxy_failed();
                    }
                    let finish = |this: &Self,
                                  state: GitOperationState,
                                  summary: Message,
                                  details: Message,
                                  (retryable, blocked_by_local_changes): (bool, bool),
                                  failure: Option<OperationFailure>,
                                  cx: &mut Context<Self>| {
                        cx.emit(GitProjectEvent::OperationUpdated(GitOperationUpdate {
                            id: operation_id,
                            kind: GitOperationKind::Pull,
                            state,
                            summary,
                            details: Some(details),
                            remote_name: Some(remote_name.clone()),
                            branch_name: Some(branch_name.clone()),
                            worktree_path: this.operation_worktree(operation_id),
                            retryable,
                            pull: Some(PullAttempt {
                                local_changes,
                                blocked_by_local_changes,
                            }),
                            progress: None,
                            failure,
                        }));
                    };

                    match result {
                        Ok((report, data)) => {
                            this.apply_operation_refresh(data, cx);
                            let output = report.output.map(Message::verbatim);
                            match report.outcome {
                                PullOutcome::Conflicts {
                                    count,
                                    autostash_pending,
                                } => {
                                    let details = if autostash_pending {
                                        msgp!(
                                            "git.pull.conflicts_autostash_detail",
                                            count,
                                            remote = &remote_name,
                                            branch = &branch_name
                                        )
                                    } else {
                                        msgp!(
                                            "git.pull.conflicts_detail",
                                            count,
                                            remote = &remote_name,
                                            branch = &branch_name
                                        )
                                    };
                                    finish(
                                        this,
                                        GitOperationState::Failed,
                                        msg!("git.pull.conflict", remote = &remote_name),
                                        details,
                                        (false, false),
                                        None,
                                        cx,
                                    );
                                }
                                PullOutcome::UpToDate => finish(
                                    this,
                                    GitOperationState::Succeeded,
                                    msg!(
                                        "git.pull.up_to_date",
                                        branch = &branch_name,
                                        remote = &remote_name
                                    ),
                                    output.unwrap_or(msg!("git.pull.detail")),
                                    (false, false),
                                    None,
                                    cx,
                                ),
                                PullOutcome::Updated => finish(
                                    this,
                                    GitOperationState::Succeeded,
                                    msg!(
                                        "git.pull.done",
                                        branch = &branch_name,
                                        remote = &remote_name
                                    ),
                                    output.unwrap_or(msg!("git.pull.detail")),
                                    (false, false),
                                    None,
                                    cx,
                                ),
                            }
                            if report.autostash_conflicted {
                                this.report_autostash_restore(
                                    AutostashRestore::Conflicted,
                                    Some(branch_name.clone()),
                                    cx,
                                );
                            }
                            cx.emit(GitProjectEvent::RepositoryChanged);
                        }
                        Err(failure) => {
                            log::error!("Pull failed: {}", failure.error);
                            finish(
                                this,
                                GitOperationState::Failed,
                                if failure.blocked_by_local_changes {
                                    msg!("git.pull.blocked", remote = &remote_name)
                                } else {
                                    msg!("git.pull.failed", remote = &remote_name)
                                },
                                error_message(&failure.error),
                                (true, failure.blocked_by_local_changes),
                                failure_of(&failure.error),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }

    /// Update a local branch from its upstream remote branch without checking
    /// it out: fetch upstream, then fast-forward the branch when it can.
    ///
    /// The caller routes a branch checked out in `worktree_path` to the pull
    /// path instead; this covers every other local branch, including one checked
    /// out in another worktree (fast-forwarded there with git). A branch that
    /// has diverged from its upstream is left alone and reported as an error.
    pub fn update_branch_at(
        &mut self,
        branch_name: &str,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "update_branch: branch={} worktree={}",
            branch_name,
            worktree_path.display()
        );
        let branch_name = branch_name.to_string();
        let task_branch_name = branch_name.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let proxy = self.network_proxy.clone();
        let operation_id = self.begin_network_operation(
            GitOperationKind::UpdateBranch,
            msg!("git.update_branch.running", branch = &branch_name),
            None,
            Some(branch_name.clone()),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: (
                Result<(UpdateBranchReport, RefreshData), UpdateBranchFailure>,
                bool,
            ) = cx
                .background_executor()
                .spawn(async move {
                    let (update_result, proxy_failed) = update_branch(
                        &task_worktree_path,
                        &task_branch_name,
                        &task_progress,
                        &proxy,
                    );
                    let result = update_result.and_then(|report| {
                        let data = refresh.gather()?;
                        Ok((report, data))
                    });
                    (result, proxy_failed)
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    let (result, proxy_failed) = result;
                    if proxy_failed {
                        this.network_proxy.mark_proxy_failed();
                    }
                    match result {
                        Ok((report, data)) => {
                            this.apply_operation_refresh(data, cx);
                            match report.outcome {
                                UpdateBranchOutcome::FastForwarded { incoming } => {
                                    this.complete_op(
                                        operation_id,
                                        GitOperationKind::UpdateBranch,
                                        msg!(
                                            "git.update_branch.done",
                                            branch = &branch_name,
                                            remote = &report.remote,
                                            remote_branch = &report.remote_branch
                                        ),
                                        (
                                            Some(msgp!(
                                                "git.update_branch.fast_forward_detail",
                                                incoming,
                                                remote = &report.remote,
                                                remote_branch = &report.remote_branch
                                            )),
                                            Some(report.remote),
                                            Some(branch_name.clone()),
                                        ),
                                        cx,
                                    );
                                }
                                UpdateBranchOutcome::UpToDate { ahead } => {
                                    let details = if ahead > 0 {
                                        msgp!("git.update_branch.ahead_detail", ahead)
                                    } else {
                                        msg!("git.update_branch.up_to_date_detail")
                                    };
                                    this.complete_op(
                                        operation_id,
                                        GitOperationKind::UpdateBranch,
                                        msg!(
                                            "git.update_branch.up_to_date",
                                            branch = &branch_name,
                                            remote = &report.remote,
                                            remote_branch = &report.remote_branch
                                        ),
                                        (
                                            Some(details),
                                            Some(report.remote),
                                            Some(branch_name.clone()),
                                        ),
                                        cx,
                                    );
                                }
                            }
                            cx.emit(GitProjectEvent::RefsChanged);
                        }
                        Err(failure) => {
                            log::error!("Update branch failed: {}", failure.error);
                            this.fail_op_with_error(
                                operation_id,
                                GitOperationKind::UpdateBranch,
                                msg!("git.update_branch.failed", branch = &branch_name),
                                &failure.error,
                                (None, Some(branch_name.clone()), failure.retryable),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }

    /// Push the branch checked out in the given worktree.
    pub fn push_at(
        &mut self,
        remote_name: &str,
        force: bool,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "push: remote={} force={} worktree={}",
            remote_name,
            force,
            worktree_path.display()
        );
        let (branch_name, set_upstream) = match open_worktree_repo(worktree_path).and_then(|repo| {
            push_target(&repo, Some(remote_name)).map(|(_, branch, set)| (branch, set))
        }) {
            Ok(target) => target,
            Err(error) => {
                return self.fail_to_start_task(
                    GitOperationKind::push(force),
                    msg!("git.push.not_started"),
                    error,
                    true,
                    worktree_path,
                    cx,
                )
            }
        };
        self.push_to_at(
            remote_name,
            &branch_name,
            force,
            set_upstream,
            worktree_path,
            cx,
        )
    }

    pub fn push_to_at(
        &mut self,
        remote_name: &str,
        remote_branch_name: &str,
        force: bool,
        set_upstream: bool,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "push_to: remote={} branch={} force={} worktree={}",
            remote_name,
            remote_branch_name,
            force,
            worktree_path.display()
        );
        let remote_name = remote_name.to_string();
        let remote_branch_name = remote_branch_name.to_string();
        let task_remote_name = remote_name.clone();
        let task_remote_branch_name = remote_branch_name.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let kind = GitOperationKind::push(force);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let operation_id = self.begin_network_operation(
            kind,
            if force {
                msg!(
                    "git.force_push.running",
                    remote = &remote_name,
                    branch = &remote_branch_name
                )
            } else {
                msg!(
                    "git.push.running",
                    remote = &remote_name,
                    branch = &remote_branch_name
                )
            },
            Some(remote_name.clone()),
            Some(remote_branch_name.clone()),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: anyhow::Result<(Message, Option<String>, RefreshData)> = cx
                .background_executor()
                .spawn(async move {
                    let (msg, details) = {
                        let repo = Repository::open(&task_worktree_path)?;
                        let branch_name = head_branch_name(&repo)?;
                        drop(repo);

                        validate_remote_name(&task_remote_name)?;
                        validate_branch_name(&task_remote_branch_name)?;

                        let mut args = vec!["push"];
                        // The lease refuses to overwrite commits on the remote
                        // that this checkout has not fetched, which a plain
                        // --force silently throws away.
                        if force {
                            args.push("--force-with-lease");
                        }
                        if set_upstream {
                            args.push("--set-upstream");
                        }
                        args.push(task_remote_name.as_str());
                        let refspec = format!("HEAD:{}", task_remote_branch_name);
                        args.push(refspec.as_str());
                        let details = run_git_network_command(
                            &task_worktree_path,
                            &args,
                            Some(&task_progress),
                        )?;
                        let msg = if force {
                            msg!(
                                "git.force_push.done",
                                branch = &branch_name,
                                remote = &task_remote_name,
                                remote_branch = &task_remote_branch_name
                            )
                        } else if set_upstream {
                            msg!(
                                "git.push.done_set_upstream",
                                branch = &branch_name,
                                remote = &task_remote_name,
                                remote_branch = &task_remote_branch_name
                            )
                        } else {
                            msg!(
                                "git.push.done",
                                branch = &branch_name,
                                remote = &task_remote_name,
                                remote_branch = &task_remote_branch_name
                            )
                        };
                        (msg, details)
                    };
                    let data = refresh.gather()?;
                    Ok((msg, details, data))
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    match result {
                        Ok((msg, details, data)) => {
                            this.apply_operation_refresh(data, cx);
                            this.complete_op(
                                operation_id,
                                kind,
                                msg,
                                (
                                    details
                                        .map(Message::verbatim)
                                        .or(Some(msg!("git.push.detail"))),
                                    Some(remote_name.clone()),
                                    Some(remote_branch_name.clone()),
                                ),
                                cx,
                            );
                            cx.emit(GitProjectEvent::RefsChanged);
                        }
                        Err(e) => {
                            log::error!("Push failed: {}", e);
                            this.fail_op_with_error(
                                operation_id,
                                kind,
                                if force {
                                    msg!("git.force_push.failed", remote = &remote_name)
                                } else {
                                    msg!("git.push.failed", remote = &remote_name)
                                },
                                &e,
                                (
                                    Some(remote_name.clone()),
                                    Some(remote_branch_name.clone()),
                                    true,
                                ),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }

    /// Delete `branch_name` on `remote_name`, running git in `worktree_path`.
    pub fn delete_remote_branch_at(
        &mut self,
        remote_name: &str,
        branch_name: &str,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "delete_remote_branch: remote={} branch={} worktree={}",
            remote_name,
            branch_name,
            worktree_path.display()
        );
        let remote_name = remote_name.to_string();
        let branch_name = branch_name.to_string();
        let task_remote_name = remote_name.clone();
        let task_branch_name = branch_name.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let operation_id = self.begin_network_operation(
            GitOperationKind::DeleteRemoteBranch,
            msg!(
                "git.delete_remote_branch.running",
                remote = &remote_name,
                branch = &branch_name
            ),
            Some(remote_name.clone()),
            Some(branch_name.clone()),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: anyhow::Result<(Option<String>, RefreshData)> = cx
                .background_executor()
                .spawn(async move {
                    let details = delete_remote_branch(
                        &task_worktree_path,
                        &task_remote_name,
                        &task_branch_name,
                        &task_progress,
                    )?;
                    let data = refresh.gather()?;
                    anyhow::Ok((details, data))
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    match result {
                        Ok((details, data)) => {
                            this.apply_operation_refresh(data, cx);
                            this.complete_op(
                                operation_id,
                                GitOperationKind::DeleteRemoteBranch,
                                msg!(
                                    "git.delete_remote_branch.done",
                                    remote = &remote_name,
                                    branch = &branch_name
                                ),
                                (
                                    details
                                        .map(Message::verbatim)
                                        .or(Some(msg!("git.delete_remote_branch.detail"))),
                                    Some(remote_name.clone()),
                                    Some(branch_name.clone()),
                                ),
                                cx,
                            );
                            cx.emit(GitProjectEvent::RefsChanged);
                        }
                        Err(e) => {
                            log::error!("Delete remote branch failed: {}", e);
                            this.fail_op_with_error(
                                operation_id,
                                GitOperationKind::DeleteRemoteBranch,
                                msg!(
                                    "git.delete_remote_branch.failed",
                                    remote = &remote_name,
                                    branch = &branch_name
                                ),
                                &e,
                                (Some(remote_name.clone()), Some(branch_name.clone()), false),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }

    /// Publish `branch_name` on `remote_name` again at `oid`, undoing a delete.
    pub fn restore_remote_branch_at(
        &mut self,
        remote_name: &str,
        branch_name: &str,
        oid: git2::Oid,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "restore_remote_branch: remote={} branch={} oid={} worktree={}",
            remote_name,
            branch_name,
            oid,
            worktree_path.display()
        );
        let remote_name = remote_name.to_string();
        let branch_name = branch_name.to_string();
        let task_remote_name = remote_name.clone();
        let task_branch_name = branch_name.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let operation_id = self.begin_network_operation(
            GitOperationKind::RestoreRemoteBranch,
            msg!(
                "git.restore_remote_branch.running",
                remote = &remote_name,
                branch = &branch_name
            ),
            Some(remote_name.clone()),
            Some(branch_name.clone()),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: anyhow::Result<(Option<String>, RefreshData)> = cx
                .background_executor()
                .spawn(async move {
                    let details = publish_remote_branch(
                        &task_worktree_path,
                        &task_remote_name,
                        &task_branch_name,
                        oid,
                        &task_progress,
                    )?;
                    // git creates the tracking ref itself when its fetch
                    // refspec covers the branch; make sure of it anyway so the
                    // sidebar shows the restored branch at once.
                    if let Ok(repo) = Repository::open(&task_worktree_path) {
                        let _ = repo.reference(
                            &format!("refs/remotes/{task_remote_name}/{task_branch_name}"),
                            oid,
                            true,
                            "restore remote branch",
                        );
                    }
                    let data = refresh.gather()?;
                    anyhow::Ok((details, data))
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    match result {
                        Ok((details, data)) => {
                            this.apply_operation_refresh(data, cx);
                            this.complete_op(
                                operation_id,
                                GitOperationKind::RestoreRemoteBranch,
                                msg!(
                                    "git.restore_remote_branch.done",
                                    remote = &remote_name,
                                    branch = &branch_name
                                ),
                                (
                                    details
                                        .map(Message::verbatim)
                                        .or(Some(msg!("git.restore_remote_branch.detail"))),
                                    Some(remote_name.clone()),
                                    Some(branch_name.clone()),
                                ),
                                cx,
                            );
                            cx.emit(GitProjectEvent::RefsChanged);
                        }
                        Err(e) => {
                            log::error!("Restore remote branch failed: {}", e);
                            this.fail_op_with_error(
                                operation_id,
                                GitOperationKind::RestoreRemoteBranch,
                                msg!(
                                    "git.restore_remote_branch.failed",
                                    remote = &remote_name,
                                    branch = &branch_name
                                ),
                                &e,
                                (Some(remote_name.clone()), Some(branch_name.clone()), false),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }

    /// Rename `old_branch` to `new_branch` on `remote_name`: publish the new
    /// name at the old tip, then delete the old name.
    pub fn rename_remote_branch_at(
        &mut self,
        remote_name: &str,
        old_branch: &str,
        new_branch: &str,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        log::info!(
            "rename_remote_branch: remote={} old={} new={} worktree={}",
            remote_name,
            old_branch,
            new_branch,
            worktree_path.display()
        );
        let remote_name = remote_name.to_string();
        let old_branch = old_branch.to_string();
        let new_branch = new_branch.to_string();
        let task_remote_name = remote_name.clone();
        let task_old_branch = old_branch.clone();
        let task_new_branch = new_branch.clone();
        let task_worktree_path = worktree_path.to_path_buf();
        let refresh = self.operation_refresh(worktree_path);
        let progress = NetworkProgress::new();
        let task_progress = progress.clone();
        let operation_id = self.begin_network_operation(
            GitOperationKind::RenameRemoteBranch,
            msg!(
                "git.rename_remote_branch.running",
                remote = &remote_name,
                old_branch = &old_branch,
                new_branch = &new_branch
            ),
            Some(remote_name.clone()),
            Some(old_branch.clone()),
            worktree_path,
            progress,
            cx,
        );
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: anyhow::Result<(Option<String>, RefreshData)> = cx
                .background_executor()
                .spawn(async move {
                    let details = rename_remote_branch(
                        &task_worktree_path,
                        &task_remote_name,
                        &task_old_branch,
                        &task_new_branch,
                        &task_progress,
                    )?;
                    let data = refresh.gather()?;
                    anyhow::Ok((details, data))
                })
                .await;

            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    match result {
                        Ok((details, data)) => {
                            this.apply_operation_refresh(data, cx);
                            this.complete_op(
                                operation_id,
                                GitOperationKind::RenameRemoteBranch,
                                msg!(
                                    "git.rename_remote_branch.done",
                                    remote = &remote_name,
                                    old_branch = &old_branch,
                                    new_branch = &new_branch
                                ),
                                (
                                    details
                                        .map(Message::verbatim)
                                        .or(Some(msg!("git.rename_remote_branch.detail"))),
                                    Some(remote_name.clone()),
                                    Some(new_branch.clone()),
                                ),
                                cx,
                            );
                            cx.emit(GitProjectEvent::RefsChanged);
                        }
                        Err(e) => {
                            log::error!("Rename remote branch failed: {}", e);
                            this.fail_op_with_error(
                                operation_id,
                                GitOperationKind::RenameRemoteBranch,
                                msg!(
                                    "git.rename_remote_branch.failed",
                                    remote = &remote_name,
                                    old_branch = &old_branch,
                                    new_branch = &new_branch
                                ),
                                &e,
                                (Some(remote_name.clone()), Some(old_branch.clone()), false),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    Ok(())
                })
            })?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::local_ops::{abort_in_progress_operation, continue_in_progress_operation};
    use super::*;
    use rgitui_test_support::TempRepo;

    const BASE: &str = "one\ntwo\nthree\nfour\nfive\n";

    fn git(repo: &TempRepo, args: &[&str]) -> String {
        let output = super::super::git_command()
            .current_dir(repo.path())
            .args(args)
            .output()
            .expect("failed to run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn read(repo: &TempRepo, file: &str) -> String {
        std::fs::read_to_string(repo.path().join(file)).expect("file should exist")
    }

    fn state(repo: &TempRepo) -> git2::RepositoryState {
        Repository::open(repo.path()).unwrap().state()
    }

    /// A repository to pull from, and a checkout of it that is one pull behind
    /// nothing yet: both hold `shared.txt` and `mine.txt` at the same commit.
    ///
    /// The checkout pins every setting a pull consults, so the machine's own
    /// git config — a global `pull.rebase` or `merge.autoStash` — cannot change
    /// what these tests exercise.
    fn remote_and_checkout(rebase: bool) -> (TempRepo, TempRepo) {
        let remote = TempRepo::init();
        remote.commit_file("shared.txt", BASE, "add shared");
        remote.commit_file("mine.txt", "mine\n", "add mine");

        let checkout = TempRepo::init();
        let url = remote.path().to_string_lossy().to_string();
        git(&checkout, &["remote", "add", "origin", &url]);
        for (key, value) in [
            ("pull.rebase", if rebase { "true" } else { "false" }),
            ("pull.ff", "true"),
            ("merge.autoStash", "false"),
            ("rebase.autoStash", "false"),
            ("commit.gpgSign", "false"),
        ] {
            git(&checkout, &["config", key, value]);
        }
        git(&checkout, &["pull", "origin", "main"]);
        (remote, checkout)
    }

    fn pull(
        checkout: &TempRepo,
        local_changes: PullLocalChanges,
    ) -> Result<PullReport, PullFailure> {
        run_pull_with_proxy(
            checkout.path(),
            "origin",
            "main",
            local_changes,
            &NetworkProgress::new(),
            &NetworkProxyState::default(),
        )
        .0
    }

    fn unreachable_proxy_prefix() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind local port");
        let port = listener.local_addr().expect("local addr").port();
        drop(listener);
        format!("http://127.0.0.1:{port}/")
    }

    fn file_url(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        if cfg!(windows) {
            format!("file:///{}", text.trim_start_matches('/'))
        } else {
            format!("file://{text}")
        }
    }

    /// A checkout whose `origin` is a GitHub URL rewritten by the repository's
    /// own config to a local bare repository under `owner/repo.git`. The proxy
    /// rewrite matches the full URL, which is longer than the repository's
    /// `https://github.com/` prefix, so a proxy attempt goes to the unreachable
    /// local port while the direct retry reaches the local bare repository.
    struct ProxiedCheckout {
        _root: tempfile::TempDir,
        source: TempRepo,
        checkout: TempRepo,
        bare: std::path::PathBuf,
    }

    impl ProxiedCheckout {
        fn new() -> Self {
            let source = TempRepo::init();
            source.commit_file("shared.txt", BASE, "add shared");

            let root = tempfile::TempDir::new().expect("temp root");
            let bare = root.path().join("owner").join("repo.git");
            git2::Repository::init_bare(&bare).expect("init bare remote");
            let bare_arg = bare.to_string_lossy().into_owned();
            git(&source, &["push", &bare_arg, "main:main"]);

            let base = format!("{}/", file_url(root.path()).trim_end_matches('/'));
            let checkout = TempRepo::init();
            git(
                &checkout,
                &[
                    "remote",
                    "add",
                    "origin",
                    "https://github.com/owner/repo.git",
                ],
            );
            git(
                &checkout,
                &[
                    "config",
                    &format!("url.{base}.insteadOf"),
                    "https://github.com/",
                ],
            );
            for (key, value) in [
                ("pull.rebase", "false"),
                ("pull.ff", "true"),
                ("merge.autoStash", "false"),
                ("rebase.autoStash", "false"),
                ("commit.gpgSign", "false"),
            ] {
                git(&checkout, &["config", key, value]);
            }
            git(&checkout, &["fetch", "origin"]);
            git(&checkout, &["checkout", "-B", "main", "origin/main"]);
            git(
                &checkout,
                &["branch", "--set-upstream-to=origin/main", "main"],
            );

            Self {
                _root: root,
                source,
                checkout,
                bare,
            }
        }

        fn advance_remote(&self, contents: &str) {
            self.source
                .commit_file("shared.txt", contents, "their change");
            let bare_arg = self.bare.to_string_lossy().into_owned();
            git(&self.source, &["push", &bare_arg, "main:main"]);
        }
    }

    fn progress_mentions_proxy(progress: &NetworkProgress) -> bool {
        progress.lines().iter().any(|line| {
            line.contains("Proxy fetch failed")
                || line.contains("Proxy pull failed")
                || line.contains("代理")
        })
    }

    fn configured_origin_url(checkout: &TempRepo) -> String {
        git(checkout, &["config", "--get", "remote.origin.url"])
    }

    #[test]
    fn a_fetch_falls_back_to_the_direct_route_after_the_proxy_fails() {
        let setup = ProxiedCheckout::new();
        setup.advance_remote(&BASE.replace("one", "theirs"));
        let mut proxy = NetworkProxyState::default();
        proxy.set_prefix(Some(unreachable_proxy_prefix()));
        let progress = NetworkProgress::new();

        let (result, proxy_failed) =
            run_fetch_with_proxy(setup.checkout.path(), "origin", &progress, &proxy);

        assert!(proxy_failed);
        result.expect("the direct fetch should succeed");
        assert_eq!(
            git(&setup.checkout, &["rev-parse", "refs/remotes/origin/main"]),
            git(&setup.source, &["rev-parse", "main"]),
        );
        assert!(
            progress_mentions_proxy(&progress),
            "no fallback notice in {:?}",
            progress.lines()
        );
        assert_eq!(
            configured_origin_url(&setup.checkout),
            "https://github.com/owner/repo.git"
        );
    }

    #[test]
    fn a_remembered_proxy_failure_skips_the_proxy_attempt() {
        let setup = ProxiedCheckout::new();
        setup.advance_remote(&BASE.replace("one", "theirs"));
        let mut proxy = NetworkProxyState::default();
        proxy.set_prefix(Some(unreachable_proxy_prefix()));
        proxy.mark_proxy_failed();
        let progress = NetworkProgress::new();

        let (result, proxy_failed) =
            run_fetch_with_proxy(setup.checkout.path(), "origin", &progress, &proxy);

        assert!(!proxy_failed);
        result.expect("the direct fetch should succeed");
        assert!(
            !progress_mentions_proxy(&progress),
            "the remembered failure should skip the proxy attempt: {:?}",
            progress.lines()
        );
    }

    #[test]
    fn a_pull_falls_back_to_the_direct_route_after_the_proxy_fails() {
        let setup = ProxiedCheckout::new();
        let theirs = BASE.replace("one", "theirs");
        setup.advance_remote(&theirs);
        let mut proxy = NetworkProxyState::default();
        proxy.set_prefix(Some(unreachable_proxy_prefix()));
        let progress = NetworkProgress::new();

        let (result, proxy_failed) = run_pull_with_proxy(
            setup.checkout.path(),
            "origin",
            "main",
            PullLocalChanges::GitDecides,
            &progress,
            &proxy,
        );

        assert!(proxy_failed);
        let report = result.expect("the direct pull should succeed");
        assert_eq!(report.outcome, PullOutcome::Updated);
        assert_eq!(read(&setup.checkout, "shared.txt"), theirs);
        assert!(
            progress_mentions_proxy(&progress),
            "no fallback notice in {:?}",
            progress.lines()
        );
        assert_eq!(
            configured_origin_url(&setup.checkout),
            "https://github.com/owner/repo.git"
        );
    }

    #[test]
    fn only_a_clean_checkout_may_fall_back_to_a_direct_pull() {
        let (_remote, checkout) = remote_and_checkout(false);
        let repo = Repository::open(checkout.path()).unwrap();
        assert!(pull_can_fall_back(&repo));
        drop(repo);

        let (_remote, conflicted) = diverged_with_uncommitted_change(false);
        pull(&conflicted, PullLocalChanges::Autostash).unwrap();
        let repo = Repository::open(conflicted.path()).unwrap();
        assert!(pending_autostash(&repo).is_some());
        assert!(!pull_can_fall_back(&repo));
    }

    /// The remote and the checkout each commit a different first line of
    /// `shared.txt`, so pulling stops on a conflict; `mine.txt` is edited and
    /// left uncommitted.
    fn diverged_with_uncommitted_change(rebase: bool) -> (TempRepo, TempRepo) {
        let (remote, checkout) = remote_and_checkout(rebase);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.commit_file("shared.txt", &BASE.replace("one", "ours"), "our change");
        checkout.write_file("mine.txt", "mine\nuncommitted\n");
        (remote, checkout)
    }

    #[test]
    fn nothing_to_pull_is_reported_as_up_to_date() {
        let (_remote, checkout) = remote_and_checkout(false);
        let report = pull(&checkout, PullLocalChanges::GitDecides).unwrap();
        assert_eq!(report.outcome, PullOutcome::UpToDate);
        assert!(!report.autostash_conflicted);
    }

    /// The case from the issue: an uncommitted edit to one file must not stop
    /// a pull whose commits only touch another.
    #[test]
    fn git_pulls_past_uncommitted_changes_the_incoming_commits_do_not_touch() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("mine.txt", "mine\nuncommitted\n");

        let report = pull(&checkout, PullLocalChanges::GitDecides).unwrap();

        assert_eq!(report.outcome, PullOutcome::Updated);
        assert_eq!(read(&checkout, "shared.txt"), BASE.replace("one", "theirs"));
        assert_eq!(read(&checkout, "mine.txt"), "mine\nuncommitted\n");
    }

    #[test]
    fn git_refusing_to_overwrite_a_change_is_reported_as_blocked_and_names_the_file() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("shared.txt", &BASE.replace("five", "uncommitted"));
        let head = checkout.head_oid();

        let failure = pull(&checkout, PullLocalChanges::GitDecides).unwrap_err();

        assert!(failure.blocked_by_local_changes);
        let message = error_message(&failure.error).english();
        assert!(message.contains("shared.txt"), "got {message:?}");
        assert!(message.contains("AutoStash"), "got {message:?}");
        // Git refused before touching anything.
        assert_eq!(checkout.head_oid(), head);
        assert_eq!(
            read(&checkout, "shared.txt"),
            BASE.replace("five", "uncommitted")
        );
    }

    #[test]
    fn requiring_a_clean_tree_refuses_before_git_runs() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("mine.txt", "mine\nuncommitted\n");
        let head = checkout.head_oid();

        let failure = pull(&checkout, PullLocalChanges::RequireClean).unwrap_err();

        assert!(failure.blocked_by_local_changes);
        assert_eq!(
            checkout.head_oid(),
            head,
            "a pull git itself would have accepted must still be refused"
        );
    }

    #[test]
    fn requiring_a_clean_tree_ignores_untracked_files() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("scratch.txt", "untracked\n");

        let report = pull(&checkout, PullLocalChanges::RequireClean).unwrap();
        assert_eq!(report.outcome, PullOutcome::Updated);
    }

    #[test]
    fn autostash_pulls_over_a_changed_file_and_puts_the_change_back() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("shared.txt", &BASE.replace("five", "uncommitted"));

        let report = pull(&checkout, PullLocalChanges::Autostash).unwrap();

        assert_eq!(report.outcome, PullOutcome::Updated);
        assert!(!report.autostash_conflicted);
        assert_eq!(
            read(&checkout, "shared.txt"),
            BASE.replace("one", "theirs").replace("five", "uncommitted")
        );
        assert_eq!(git(&checkout, &["stash", "list"]), "");
    }

    #[test]
    fn an_autostash_that_conflicts_on_the_way_back_is_kept_in_the_stash_list() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("shared.txt", &BASE.replace("one", "uncommitted"));

        let report = pull(&checkout, PullLocalChanges::Autostash).unwrap();

        // The pull itself went through; it is the reapplied change that
        // conflicts, and the caller reports that separately.
        assert_eq!(report.outcome, PullOutcome::Updated);
        assert!(report.autostash_conflicted);
        assert_eq!(checkout.head_oid(), remote.head_oid());
        assert_eq!(state(&checkout), git2::RepositoryState::Clean);
        assert!(
            git(&checkout, &["stash", "list"]).contains("autostash"),
            "the uncommitted change must be recoverable from the stash list"
        );
    }

    #[test]
    fn a_pull_stopped_by_a_merge_conflict_holds_the_autostash_until_it_is_aborted() {
        let (_remote, checkout) = diverged_with_uncommitted_change(false);
        let head = checkout.head_oid();

        let report = pull(&checkout, PullLocalChanges::Autostash).unwrap();
        assert_eq!(
            report.outcome,
            PullOutcome::Conflicts {
                count: 1,
                autostash_pending: true
            }
        );
        // Git took the uncommitted change out of the tree for the merge.
        assert_eq!(read(&checkout, "mine.txt"), "mine\n");
        assert_eq!(git(&checkout, &["stash", "list"]), "");

        let restore = abort_in_progress_operation(checkout.path()).unwrap();

        assert_eq!(restore, Some(AutostashRestore::Applied));
        assert_eq!(state(&checkout), git2::RepositoryState::Clean);
        assert_eq!(checkout.head_oid(), head);
        assert_eq!(read(&checkout, "shared.txt"), BASE.replace("one", "ours"));
        assert_eq!(read(&checkout, "mine.txt"), "mine\nuncommitted\n");
        assert!(pending_autostash(checkout.repo()).is_none());
    }

    #[test]
    fn concluding_a_conflicted_merge_pull_restores_the_autostash() {
        let (remote, checkout) = diverged_with_uncommitted_change(false);
        let ours = checkout.head_oid();
        pull(&checkout, PullLocalChanges::Autostash).unwrap();

        checkout.write_file("shared.txt", &BASE.replace("one", "resolved"));
        git(&checkout, &["add", "shared.txt"]);
        let (_summary, restore) = continue_in_progress_operation(checkout.path()).unwrap();

        assert_eq!(restore, Some(AutostashRestore::Applied));
        assert_eq!(state(&checkout), git2::RepositoryState::Clean);
        let merge = checkout.repo().find_commit(checkout.head_oid()).unwrap();
        assert_eq!(
            merge.parent_ids().collect::<Vec<_>>(),
            vec![ours, remote.head_oid()]
        );
        assert_eq!(read(&checkout, "mine.txt"), "mine\nuncommitted\n");
        assert!(pending_autostash(checkout.repo()).is_none());
        assert_eq!(git(&checkout, &["stash", "list"]), "");
    }

    #[test]
    fn aborting_a_conflicted_rebase_pull_restores_the_autostash() {
        let (_remote, checkout) = diverged_with_uncommitted_change(true);
        let head = checkout.head_oid();

        let report = pull(&checkout, PullLocalChanges::Autostash).unwrap();
        assert_eq!(
            report.outcome,
            PullOutcome::Conflicts {
                count: 1,
                autostash_pending: true
            }
        );

        let restore = abort_in_progress_operation(checkout.path()).unwrap();

        assert_eq!(restore, Some(AutostashRestore::Applied));
        assert_eq!(state(&checkout), git2::RepositoryState::Clean);
        // Back on the branch, at the commit it had — not left detached on the
        // commit the rebase had reached.
        assert_eq!(git(&checkout, &["symbolic-ref", "--short", "HEAD"]), "main");
        assert_eq!(checkout.head_oid(), head);
        assert_eq!(read(&checkout, "shared.txt"), BASE.replace("one", "ours"));
        assert_eq!(read(&checkout, "mine.txt"), "mine\nuncommitted\n");
        assert_eq!(git(&checkout, &["stash", "list"]), "");
    }

    #[test]
    fn aborting_a_rebase_without_an_autostash_returns_to_the_branch() {
        let (_remote, checkout) = diverged_with_uncommitted_change(true);
        git(&checkout, &["checkout", "--", "mine.txt"]);
        let head = checkout.head_oid();
        let report = pull(&checkout, PullLocalChanges::GitDecides).unwrap();
        assert_eq!(
            report.outcome,
            PullOutcome::Conflicts {
                count: 1,
                autostash_pending: false
            }
        );

        let restore = abort_in_progress_operation(checkout.path()).unwrap();

        assert_eq!(restore, None);
        assert_eq!(state(&checkout), git2::RepositoryState::Clean);
        assert_eq!(git(&checkout, &["symbolic-ref", "--short", "HEAD"]), "main");
        assert_eq!(checkout.head_oid(), head);
    }

    #[test]
    fn continuing_a_conflicted_rebase_pull_leaves_the_autostash_to_git() {
        let (_remote, checkout) = diverged_with_uncommitted_change(true);
        pull(&checkout, PullLocalChanges::Autostash).unwrap();

        checkout.write_file("shared.txt", &BASE.replace("one", "resolved"));
        git(&checkout, &["add", "shared.txt"]);
        let (_summary, restore) = continue_in_progress_operation(checkout.path()).unwrap();

        // Git reapplied it cleanly, so there is nothing further to report.
        assert_eq!(restore, None);
        assert_eq!(state(&checkout), git2::RepositoryState::Clean);
        assert_eq!(read(&checkout, "mine.txt"), "mine\nuncommitted\n");
        assert_eq!(git(&checkout, &["stash", "list"]), "");
    }

    #[test]
    fn a_rebase_pull_refused_over_uncommitted_changes_is_reported_as_blocked() {
        let (remote, checkout) = remote_and_checkout(true);
        remote.commit_file("shared.txt", &BASE.replace("one", "theirs"), "their change");
        checkout.write_file("mine.txt", "mine\nuncommitted\n");

        let failure = pull(&checkout, PullLocalChanges::GitDecides).unwrap_err();
        assert!(failure.blocked_by_local_changes);

        // The same pull with autostash is what gets past it.
        let report = pull(&checkout, PullLocalChanges::Autostash).unwrap();
        assert_eq!(report.outcome, PullOutcome::Updated);
        assert_eq!(read(&checkout, "mine.txt"), "mine\nuncommitted\n");
    }

    /// A stash does not take untracked files, so autostash cannot help here and
    /// must not be offered.
    #[test]
    fn an_untracked_file_in_the_way_is_not_reported_as_blocked_by_local_changes() {
        let (remote, checkout) = remote_and_checkout(false);
        remote.commit_file("new.txt", "theirs\n", "add new");
        checkout.write_file("new.txt", "untracked\n");

        let failure = pull(&checkout, PullLocalChanges::GitDecides).unwrap_err();

        assert!(!failure.blocked_by_local_changes);
        assert_eq!(read(&checkout, "new.txt"), "untracked\n");
    }

    #[test]
    fn a_pull_without_conflicts_is_not_mistaken_for_one_when_a_merge_is_already_in_progress() {
        let (_remote, checkout) = diverged_with_uncommitted_change(false);
        git(&checkout, &["checkout", "--", "mine.txt"]);
        pull(&checkout, PullLocalChanges::GitDecides).unwrap();
        assert_eq!(state(&checkout), git2::RepositoryState::Merge);

        // Git refuses a second pull outright; that is a failure, not a new
        // conflict to resolve.
        let failure = pull(&checkout, PullLocalChanges::GitDecides).unwrap_err();
        assert!(!failure.blocked_by_local_changes);
    }

    #[test]
    fn the_blocking_files_are_read_from_gits_refusal() {
        let output = "From /tmp/remote\n * branch            main       -> FETCH_HEAD\n\
                      error: Your local changes to the following files would be overwritten by merge:\n\
                      \tsrc/a.rs\n\tdocs/b.md\n\
                      Please commit your changes or stash them before you merge.\nAborting\n\
                      Updating b7b4571..8f9bbdd";
        assert_eq!(
            local_changes_block(output),
            Some(LocalChangesBlock::Files(vec![
                "src/a.rs".to_string(),
                "docs/b.md".to_string()
            ]))
        );
    }

    #[test]
    fn a_refusal_from_the_merge_strategy_is_recognised_too() {
        // A true merge with a staged change words the same refusal differently.
        let output =
            "error: Your local changes to the following files would be overwritten by merge:\n  \
                      shared.txt\nMerge with strategy ort failed.";
        assert_eq!(
            local_changes_block(output),
            Some(LocalChangesBlock::Files(vec!["shared.txt".to_string()]))
        );
    }

    #[test]
    fn a_rebase_refusal_names_no_files() {
        let output = "error: cannot pull with rebase: You have unstaged changes.\n\
                      error: Please commit or stash them.";
        assert_eq!(local_changes_block(output), Some(LocalChangesBlock::Rebase));
    }

    #[test]
    fn other_failures_are_not_blamed_on_local_changes() {
        for output in [
            "error: The following untracked working tree files would be overwritten by merge:\n\
             \tnew.txt\nPlease move or remove them before you merge.\nAborting",
            "fatal: unable to access 'https://example.com/repo.git/': Could not resolve host",
            "fatal: Need to specify how to reconcile divergent branches.",
        ] {
            assert_eq!(local_changes_block(output), None, "for {output:?}");
        }
    }

    /// Publish `main` as `branch` on `origin` and fetch it back, so the
    /// checkout has the remote-tracking ref the menu actions work from.
    fn push_remote_branch(checkout: &TempRepo, branch: &str) {
        let refspec = format!("main:refs/heads/{branch}");
        git(checkout, &["push", "origin", &refspec]);
        git(checkout, &["fetch", "origin"]);
    }

    #[test]
    fn deleting_a_remote_branch_removes_it_from_the_remote_and_the_tracking_refs() {
        let (remote, checkout) = remote_and_checkout(false);
        push_remote_branch(&checkout, "feature");
        let progress = NetworkProgress::new();

        delete_remote_branch(checkout.path(), "origin", "feature", &progress).unwrap();

        assert_eq!(git(&remote, &["branch", "--list", "feature"]), "");
        let repo = Repository::open(checkout.path()).unwrap();
        assert!(repo.find_reference("refs/remotes/origin/feature").is_err());
    }

    #[test]
    fn renaming_a_remote_branch_publishes_the_new_name_and_deletes_the_old_one() {
        let (remote, checkout) = remote_and_checkout(false);
        push_remote_branch(&checkout, "feature");
        let progress = NetworkProgress::new();

        rename_remote_branch(checkout.path(), "origin", "feature", "renamed", &progress).unwrap();

        assert_eq!(git(&remote, &["branch", "--list", "feature"]), "");
        assert!(git(&remote, &["branch", "--list", "renamed"]).contains("renamed"));
        let repo = Repository::open(checkout.path()).unwrap();
        assert!(repo.find_reference("refs/remotes/origin/renamed").is_ok());
        assert!(repo.find_reference("refs/remotes/origin/feature").is_err());
    }

    #[test]
    fn a_refused_delete_leaves_the_new_branch_and_says_so() {
        let (remote, checkout) = remote_and_checkout(false);
        let progress = NetworkProgress::new();

        // The remote has `main` checked out, so it refuses to delete it.
        let error =
            rename_remote_branch(checkout.path(), "origin", "main", "renamed-main", &progress)
                .expect_err("deleting the remote's checked-out branch must be refused");

        assert!(
            error.to_string().contains("renamed-main"),
            "unhelpful error: {error}"
        );
        assert!(git(&remote, &["branch", "--list", "main"]).contains("main"));
        assert!(git(&remote, &["branch", "--list", "renamed-main"]).contains("renamed-main"));
    }

    #[test]
    fn publishing_a_deleted_branch_brings_it_back_at_the_same_tip() {
        let (remote, checkout) = remote_and_checkout(false);
        push_remote_branch(&checkout, "feature");
        let progress = NetworkProgress::new();
        let oid = Repository::open(checkout.path())
            .unwrap()
            .find_reference("refs/remotes/origin/feature")
            .unwrap()
            .target()
            .unwrap();

        delete_remote_branch(checkout.path(), "origin", "feature", &progress).unwrap();
        publish_remote_branch(checkout.path(), "origin", "feature", oid, &progress).unwrap();

        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/feature"]),
            oid.to_string()
        );
        let repo = Repository::open(checkout.path()).unwrap();
        assert_eq!(
            repo.find_reference("refs/remotes/origin/feature")
                .unwrap()
                .target(),
            Some(oid)
        );
    }

    /// The checkout has `main` checked out and a local `feature` tracking the
    /// remote's `feature` branch, both at the base commit.
    fn checkout_with_tracked_feature() -> (TempRepo, TempRepo) {
        let (remote, checkout) = remote_and_checkout(false);
        git(&remote, &["branch", "feature"]);
        git(&checkout, &["fetch", "origin"]);
        git(
            &checkout,
            &["branch", "--track", "feature", "origin/feature"],
        );
        (remote, checkout)
    }

    /// Commit a file on `branch` and leave `main` checked out again, using git
    /// itself so the libgit2 handle the fixture holds stays untouched.
    fn commit_on_then_return(
        repo: &TempRepo,
        branch: &str,
        file: &str,
        contents: &str,
        message: &str,
    ) {
        git(repo, &["checkout", branch]);
        repo.write_file(file, contents);
        git(repo, &["add", file]);
        git(
            repo,
            &["-c", "commit.gpgSign=false", "commit", "-m", message],
        );
        git(repo, &["checkout", "main"]);
    }

    fn update_branch_for(
        checkout: &TempRepo,
        branch: &str,
    ) -> (Result<UpdateBranchReport, UpdateBranchFailure>, bool) {
        update_branch(
            checkout.path(),
            branch,
            &NetworkProgress::new(),
            &NetworkProxyState::default(),
        )
    }

    #[test]
    fn updating_a_non_current_branch_fast_forwards_it_without_touching_the_checkout() {
        let (remote, checkout) = checkout_with_tracked_feature();
        let before_main = checkout.head_oid();
        let before_shared = read(&checkout, "shared.txt");
        let theirs = BASE.replace("one", "theirs");
        commit_on_then_return(&remote, "feature", "shared.txt", &theirs, "their change");
        let feature_tip = git(&remote, &["rev-parse", "feature"]);

        let (result, proxy_failed) = update_branch_for(&checkout, "feature");

        let report = result.expect("the branch should fast-forward");
        assert!(!proxy_failed);
        assert_eq!(report.remote, "origin");
        assert_eq!(report.remote_branch, "feature");
        assert_eq!(
            report.outcome,
            UpdateBranchOutcome::FastForwarded { incoming: 1 }
        );
        assert_eq!(git(&checkout, &["rev-parse", "feature"]), feature_tip);
        assert_eq!(
            git(&checkout, &["symbolic-ref", "--short", "HEAD"]),
            "main",
            "the checked-out branch must not change"
        );
        assert_eq!(checkout.head_oid(), before_main);
        assert_eq!(
            read(&checkout, "shared.txt"),
            before_shared,
            "the working tree must not be touched"
        );
    }

    #[test]
    fn updating_a_branch_level_with_its_upstream_moves_nothing() {
        let (_remote, checkout) = checkout_with_tracked_feature();
        let before = git(&checkout, &["rev-parse", "feature"]);

        let (result, _) = update_branch_for(&checkout, "feature");

        assert_eq!(
            result.expect("level branch should be up to date").outcome,
            UpdateBranchOutcome::UpToDate { ahead: 0 }
        );
        assert_eq!(git(&checkout, &["rev-parse", "feature"]), before);
    }

    #[test]
    fn updating_a_branch_ahead_of_its_upstream_reports_the_lead_without_moving_it() {
        let (_remote, checkout) = checkout_with_tracked_feature();
        commit_on_then_return(&checkout, "feature", "local.txt", "ours\n", "local work");
        let before = git(&checkout, &["rev-parse", "feature"]);

        let (result, _) = update_branch_for(&checkout, "feature");

        assert_eq!(
            result.expect("ahead branch should be up to date").outcome,
            UpdateBranchOutcome::UpToDate { ahead: 1 }
        );
        assert_eq!(git(&checkout, &["rev-parse", "feature"]), before);
    }

    #[test]
    fn updating_a_diverged_branch_fails_without_moving_it() {
        let (remote, checkout) = checkout_with_tracked_feature();
        commit_on_then_return(&checkout, "feature", "local.txt", "ours\n", "local work");
        commit_on_then_return(
            &remote,
            "feature",
            "shared.txt",
            &BASE.replace("one", "theirs"),
            "their change",
        );
        let before = git(&checkout, &["rev-parse", "feature"]);

        let (result, _) = update_branch_for(&checkout, "feature");

        let failure = result.expect_err("a diverged branch cannot be fast-forwarded");
        let text = error_message(&failure.error).english();
        assert!(text.contains("diverged"), "got {text:?}");
        assert!(text.contains("1 local, 1 remote"), "got {text:?}");
        assert!(!failure.retryable, "retrying cannot undo a divergence");
        assert_eq!(git(&checkout, &["rev-parse", "feature"]), before);
    }

    #[test]
    fn updating_a_branch_with_no_upstream_is_refused() {
        let (_remote, checkout) = remote_and_checkout(false);
        git(&checkout, &["branch", "local-only"]);

        let (result, _) = update_branch_for(&checkout, "local-only");

        let failure = result.expect_err("a branch with no upstream has nothing to update from");
        let text = error_message(&failure.error).english();
        assert!(text.contains("no upstream"), "got {text:?}");
        assert!(!failure.retryable);
    }

    #[test]
    fn updating_a_branch_whose_upstream_was_deleted_reports_the_missing_upstream() {
        let (remote, checkout) = checkout_with_tracked_feature();
        git(&remote, &["branch", "-D", "feature"]);
        let before = git(&checkout, &["rev-parse", "feature"]);

        let (result, _) = update_branch_for(&checkout, "feature");

        let failure = result.expect_err("the pruned upstream leaves nothing to update from");
        let text = error_message(&failure.error).english();
        assert!(text.contains("origin/feature"), "got {text:?}");
        assert!(!failure.retryable);
        assert_eq!(git(&checkout, &["rev-parse", "feature"]), before);
    }

    #[test]
    fn updating_a_branch_checked_out_in_another_worktree_fast_forwards_there() {
        let (remote, checkout) = checkout_with_tracked_feature();
        let worktree_path = checkout.path().join("feature-wt");
        let worktree_arg = worktree_path.to_string_lossy().to_string();
        git(&checkout, &["worktree", "add", &worktree_arg, "feature"]);
        let theirs = BASE.replace("one", "theirs");
        commit_on_then_return(&remote, "feature", "shared.txt", &theirs, "their change");
        let feature_tip = git(&remote, &["rev-parse", "feature"]);

        let (result, _) = update_branch_for(&checkout, "feature");

        let report = result.expect("the branch should fast-forward in its worktree");
        assert_eq!(
            report.outcome,
            UpdateBranchOutcome::FastForwarded { incoming: 1 }
        );
        assert_eq!(git(&checkout, &["rev-parse", "feature"]), feature_tip);
        assert_eq!(
            std::fs::read_to_string(worktree_path.join("shared.txt")).expect("worktree file"),
            theirs,
            "the worktree that checks the branch out must move with it"
        );
    }

    #[test]
    fn updating_the_checked_out_branch_here_is_refused_by_the_helper() {
        let (_remote, checkout) = remote_and_checkout(false);

        let (result, _) = update_branch_for(&checkout, "main");

        let failure = result.expect_err("the checked-out branch belongs to the pull path");
        let text = error_message(&failure.error).english();
        assert!(text.contains("working tree"), "got {text:?}");
        assert!(!failure.retryable);
    }
}
