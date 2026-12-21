//! Read-only push preflight: check where the remote branch stands before
//! pushing, without changing refs, FETCH_HEAD or configuration.

use std::path::Path;

use anyhow::{Context as _, Result};
use git2::{Oid, Repository};
use gpui::{AsyncApp, Context, Task, WeakEntity};

use super::auth::run_git_network_command_with_config;
use super::{push_target, GitProject};

/// How a push would relate to the remote branch right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushTargetState {
    /// Fast-forward, already up to date, or the remote branch does not exist.
    Ready,
    /// Both sides have commits the other does not; a force-with-lease push
    /// needs confirmation.
    Diverged,
    /// The remote has commits the local checkout does not; fetch first.
    FetchRequired,
}

/// What the preflight learned about the remote branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushInspection {
    pub state: PushTargetState,
    pub remote: String,
    pub branch: String,
    pub local_tip: String,
    /// `None` when the remote has no such branch yet.
    pub remote_tip: Option<String>,
    /// Commits on the local side the remote does not have.
    pub ahead: u32,
    /// Commits on the remote side the local branch does not have.
    pub behind: u32,
    /// Whether the remote tip exists in the local object store, so `ahead` and
    /// `behind` were computed exactly rather than reported as unknown.
    pub remote_checked: bool,
}

/// Decide the state from the tips and the ahead/behind counts.
///
/// `remote_tip` is `None` when the remote branch is missing and `Some("")`
/// when the remote answered with something unreadable. An unknown remote tip
/// asks for a fetch rather than risking a force push.
fn classify_push_state(
    local_tip: &str,
    remote_tip: Option<&str>,
    remote_present_locally: bool,
    ahead: u32,
    behind: u32,
) -> PushTargetState {
    match remote_tip {
        None => PushTargetState::Ready,
        Some("") => PushTargetState::FetchRequired,
        Some(remote) if remote == local_tip => PushTargetState::Ready,
        Some(_) if !remote_present_locally => PushTargetState::FetchRequired,
        Some(_) if ahead > 0 && behind > 0 => PushTargetState::Diverged,
        Some(_) if behind > 0 => PushTargetState::FetchRequired,
        Some(_) => PushTargetState::Ready,
    }
}

/// Arguments and `-c` configuration for the preflight `ls-remote`.
///
/// The configuration is deliberately empty: the preflight is a read-only
/// network check and must never carry proxy settings (see AGENTS.md §11).
fn ls_remote_invocation(url: &str, ref_name: &str) -> (Vec<String>, Vec<(String, String)>) {
    (
        vec![
            "ls-remote".to_string(),
            "--refs".to_string(),
            "--".to_string(),
            url.to_string(),
            ref_name.to_string(),
        ],
        Vec::new(),
    )
}

/// Ask the remote for the tip of `ref_name`, using no proxy configuration and
/// writing nothing locally.
fn ls_remote_branch_tip(worktree_path: &Path, url: &str, ref_name: &str) -> Result<Option<String>> {
    let (args, config) = ls_remote_invocation(url, ref_name);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let config_refs: Vec<(&str, &str)> = config
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let output = run_git_network_command_with_config(
        worktree_path,
        &arg_refs,
        None,
        &config_refs,
        None,
        false,
    )?;
    let Some(text) = output else {
        return Ok(None);
    };
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(oid), Some(name)) = (fields.next(), fields.next()) else {
            continue;
        };
        if name == ref_name && oid.len() == 40 && oid.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(Some(oid.to_string()));
        }
    }
    Ok(None)
}

/// Inspect where the branch pushed from `worktree_path` stands on its remote.
fn inspect_push(worktree_path: &Path, remote: Option<&str>) -> Result<PushInspection> {
    let repo = Repository::open(worktree_path)
        .with_context(|| format!("Failed to open worktree at {}", worktree_path.display()))?;
    let (remote_name, branch_name, _set_upstream) = push_target(&repo, remote)?;
    let local_oid = repo.head()?.peel_to_commit()?.id();
    let local_tip = local_oid.to_string();

    let fetch_url = repo
        .find_remote(&remote_name)?
        .url()
        .ok()
        .filter(|url| !url.is_empty())
        .map(str::to_string);
    let config = repo.config()?;
    let mut entries = config.multivar(&format!("remote.{remote_name}.pushurl"), None)?;
    let mut pushurls = Vec::new();
    while let Some(entry) = entries.next() {
        let entry = entry?;
        if let Ok(value) = entry.value() {
            if !value.is_empty() {
                pushurls.push(value.to_string());
            }
        }
    }
    let url = match pushurls.as_slice() {
        [] => fetch_url,
        [only] => Some(only.clone()),
        // Several push URLs are only equivalent to the fetch URL when they all
        // spell it the same way; otherwise one ls-remote cannot cover them.
        many if many
            .iter()
            .all(|url| Some(url.as_str()) == fetch_url.as_deref()) =>
        {
            fetch_url
        }
        _ => None,
    };
    let Some(url) = url else {
        anyhow::bail!("Push preflight is not supported for this remote");
    };

    let ref_name = format!("refs/heads/{branch_name}");
    let remote_tip = ls_remote_branch_tip(worktree_path, &url, &ref_name)?;

    let (state, ahead, behind, remote_checked) = match remote_tip.as_deref() {
        None => (PushTargetState::Ready, 0, 0, false),
        Some(remote_hex) => {
            let remote_oid = Oid::from_str(remote_hex)
                .with_context(|| format!("Invalid remote tip '{remote_hex}'"))?;
            if remote_oid == local_oid {
                (PushTargetState::Ready, 0, 0, true)
            } else if repo.find_commit(remote_oid).is_err() {
                (PushTargetState::FetchRequired, 0, 0, false)
            } else {
                let (ahead, behind) = repo.graph_ahead_behind(local_oid, remote_oid)?;
                let ahead = u32::try_from(ahead).unwrap_or(u32::MAX);
                let behind = u32::try_from(behind).unwrap_or(u32::MAX);
                let state = classify_push_state(&local_tip, Some(remote_hex), true, ahead, behind);
                (state, ahead, behind, true)
            }
        }
    };

    Ok(PushInspection {
        state,
        remote: remote_name,
        branch: branch_name,
        local_tip,
        remote_tip,
        ahead,
        behind,
        remote_checked,
    })
}

impl GitProject {
    /// Inspect where the branch pushed from `worktree_path` stands on its
    /// remote, so the workspace can ask before a force push or suggest a fetch.
    pub fn inspect_push_at(
        &mut self,
        remote: Option<String>,
        worktree_path: &Path,
        cx: &mut Context<Self>,
    ) -> Task<Result<PushInspection>> {
        let worktree_path = worktree_path.to_path_buf();
        cx.spawn(async move |_this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor()
                .spawn(async move { inspect_push(&worktree_path, remote.as_deref()) })
                .await
        })
    }
}

// Tests first (implementation follows in this module).
#[cfg(test)]
mod tests {
    use super::*;
    use rgitui_test_support::TempRepo;
    use std::fs;
    use std::path::Path;

    fn git(dir: &Path, args: &[&str]) -> std::process::Output {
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

    fn bare_remote() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote.git");
        git2::Repository::init_bare(&path).unwrap();
        let url = path.to_string_lossy().replace('\\', "/");
        (dir, url)
    }

    fn push_from_other_clone(remote_url: &str, contents: &str, message: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let clone = dir.path().join("other");
        git_ok(dir.path(), &["clone", "-b", "main", remote_url, "other"]);
        git_ok(&clone, &["config", "user.name", "Other"]);
        git_ok(&clone, &["config", "user.email", "other@example.com"]);
        fs::write(clone.join("a.txt"), contents).unwrap();
        git_ok(&clone, &["add", "a.txt"]);
        git_ok(&clone, &["commit", "-m", message]);
        git_ok(&clone, &["push", "origin", "main"]);
        git_ok(&clone, &["rev-parse", "HEAD"])
    }

    #[test]
    fn classify_push_state_covers_every_outcome() {
        assert_eq!(
            classify_push_state("aaa", None, false, 0, 0),
            PushTargetState::Ready
        );
        assert_eq!(
            classify_push_state("aaa", Some(""), false, 0, 0),
            PushTargetState::FetchRequired
        );
        assert_eq!(
            classify_push_state("aaa", Some("aaa"), true, 0, 0),
            PushTargetState::Ready
        );
        assert_eq!(
            classify_push_state("aaa", Some("bbb"), false, 1, 1),
            PushTargetState::FetchRequired
        );
        assert_eq!(
            classify_push_state("aaa", Some("bbb"), true, 2, 0),
            PushTargetState::Ready
        );
        assert_eq!(
            classify_push_state("aaa", Some("bbb"), true, 2, 1),
            PushTargetState::Diverged
        );
        assert_eq!(
            classify_push_state("aaa", Some("bbb"), true, 0, 2),
            PushTargetState::FetchRequired
        );
    }

    #[test]
    fn preflight_invocation_has_no_proxy_config() {
        let (args, config) =
            ls_remote_invocation("https://example.com/repo.git", "refs/heads/main");
        assert_eq!(args[0], "ls-remote");
        assert_eq!(args[1], "--refs");
        assert_eq!(args[2], "--");
        assert_eq!(args[3], "https://example.com/repo.git");
        assert_eq!(args[4], "refs/heads/main");
        assert!(
            config.is_empty(),
            "preflight must go direct, never through a proxy"
        );
        assert!(!args.iter().any(|arg| arg.contains("insteadOf")));
    }

    #[test]
    fn inspect_reports_ready_when_the_remote_branch_does_not_exist() {
        let fixture = TempRepo::init();
        fixture.commit_file("a.txt", "one\n", "base");
        let (_remote, url) = bare_remote();
        git_ok(fixture.path(), &["remote", "add", "origin", &url]);

        let inspection = inspect_push(fixture.path(), None).unwrap();
        assert_eq!(inspection.state, PushTargetState::Ready);
        assert_eq!(inspection.remote, "origin");
        assert_eq!(inspection.branch, "main");
        assert_eq!(inspection.remote_tip, None);
        assert_eq!(inspection.local_tip, fixture.head_oid().to_string());
        assert_eq!(inspection.ahead, 0);
        assert_eq!(inspection.behind, 0);
    }

    #[test]
    fn inspect_reports_ready_when_local_is_ahead() {
        let fixture = TempRepo::init();
        fixture.commit_file("a.txt", "one\n", "base");
        let (_remote, url) = bare_remote();
        git_ok(fixture.path(), &["remote", "add", "origin", &url]);
        git_ok(fixture.path(), &["push", "-u", "origin", "main"]);
        let remote_tip = git_ok(fixture.path(), &["rev-parse", "origin/main"]);
        fixture.commit_file("a.txt", "two\n", "second");

        let inspection = inspect_push(fixture.path(), None).unwrap();
        assert_eq!(inspection.state, PushTargetState::Ready);
        assert_eq!(inspection.remote_tip.as_deref(), Some(remote_tip.as_str()));
        assert_eq!(inspection.ahead, 1);
        assert_eq!(inspection.behind, 0);
        assert!(inspection.remote_checked);
    }

    #[test]
    fn inspect_reports_ready_when_tips_match() {
        let fixture = TempRepo::init();
        fixture.commit_file("a.txt", "one\n", "base");
        let (_remote, url) = bare_remote();
        git_ok(fixture.path(), &["remote", "add", "origin", &url]);
        git_ok(fixture.path(), &["push", "-u", "origin", "main"]);
        let tip = fixture.head_oid().to_string();

        let inspection = inspect_push(fixture.path(), None).unwrap();
        assert_eq!(inspection.state, PushTargetState::Ready);
        assert_eq!(inspection.remote_tip.as_deref(), Some(tip.as_str()));
        assert_eq!(inspection.local_tip, tip);
        assert_eq!(inspection.ahead, 0);
        assert_eq!(inspection.behind, 0);
        assert!(inspection.remote_checked);
    }

    #[test]
    fn inspect_requires_fetch_when_remote_moved_and_was_fetched() {
        let fixture = TempRepo::init();
        fixture.commit_file("a.txt", "one\n", "base");
        let (_remote, url) = bare_remote();
        git_ok(fixture.path(), &["remote", "add", "origin", &url]);
        git_ok(fixture.path(), &["push", "-u", "origin", "main"]);
        let remote_tip = push_from_other_clone(&url, "remote\n", "remote change");
        git_ok(fixture.path(), &["fetch", "origin"]);

        let inspection = inspect_push(fixture.path(), None).unwrap();
        assert_eq!(inspection.state, PushTargetState::FetchRequired);
        assert_eq!(inspection.remote_tip.as_deref(), Some(remote_tip.as_str()));
        assert_eq!(inspection.ahead, 0);
        assert_eq!(inspection.behind, 1);
        assert!(inspection.remote_checked);
    }

    #[test]
    fn inspect_reports_diverged_when_both_sides_moved() {
        let fixture = TempRepo::init();
        fixture.commit_file("a.txt", "one\n", "base");
        let (_remote, url) = bare_remote();
        git_ok(fixture.path(), &["remote", "add", "origin", &url]);
        git_ok(fixture.path(), &["push", "-u", "origin", "main"]);
        let remote_tip = push_from_other_clone(&url, "remote\n", "remote change");
        git_ok(fixture.path(), &["fetch", "origin"]);
        fixture.commit_file("a.txt", "local\n", "local change");

        let inspection = inspect_push(fixture.path(), None).unwrap();
        assert_eq!(inspection.state, PushTargetState::Diverged);
        assert_eq!(inspection.remote_tip.as_deref(), Some(remote_tip.as_str()));
        assert_eq!(inspection.ahead, 1);
        assert_eq!(inspection.behind, 1);
        assert!(inspection.remote_checked);
    }

    #[test]
    fn inspect_requires_fetch_when_remote_tip_is_unknown_locally() {
        let fixture = TempRepo::init();
        fixture.commit_file("a.txt", "one\n", "base");
        let (_remote, url) = bare_remote();
        git_ok(fixture.path(), &["remote", "add", "origin", &url]);
        git_ok(fixture.path(), &["push", "-u", "origin", "main"]);
        let remote_tip = push_from_other_clone(&url, "remote\n", "remote change");

        let inspection = inspect_push(fixture.path(), None).unwrap();
        assert_eq!(inspection.state, PushTargetState::FetchRequired);
        assert_eq!(inspection.remote_tip.as_deref(), Some(remote_tip.as_str()));
        assert!(!inspection.remote_checked);
    }
}
