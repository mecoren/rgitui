//! Shared configuration for `git` subprocesses: environment sanitising,
//! read-only restrictions, Windows-safe argument transport and path lists.

use std::ffi::OsString;
use std::io::Write as _;
use std::ops::Range;
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};

use anyhow::{Context as _, Result};

use super::EnvChange;

/// Git redirection variables that must not leak from the environment rgitui
/// was started in: they would silently point commands at another repository or
/// index. Call sites that really need one set it on the `Command` themselves.
const BASE_ENV_REMOVE: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_EXTERNAL_DIFF",
    "GIT_DIFF_OPTS",
];

/// Non-interactive defaults for every git process started from the GUI. A
/// call site that needs a different value overrides it with `.env(...)` after
/// [`super::git_command`] returns.
const BASE_ENV_SET: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_PAGER", "cat"),
    ("GIT_EDITOR", "true"),
    ("GIT_SEQUENCE_EDITOR", "true"),
];

/// Global `-c` settings for commands that only read from a repository.
///
/// They keep a read from running repository-configured programs (fsmonitor,
/// hooks, external diff, signature verification, lazy submodule recursion) and
/// from being confused by the user's `diff.relative`, `core.quotepath` or log
/// output encoding settings. Lazy fetching is deliberately not disabled here:
/// a partial clone may still need it to read the objects a query asks for.
pub(super) const READ_ONLY_CONFIG_ARGS: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=",
    "-c",
    "diff.autoRefreshIndex=false",
    "-c",
    "hook.post-index-change.enabled=false",
    "-c",
    "diff.external=",
    "-c",
    "core.attributesFile=",
    "-c",
    "submodule.recurse=false",
    "-c",
    "log.showSignature=false",
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "core.quotepath=off",
    "-c",
    "color.ui=false",
    "-c",
    "i18n.logOutputEncoding=UTF-8",
];

/// The environment changes [`super::git_command`] applies on top of the
/// locale handling.
pub(super) fn base_env_changes() -> Vec<EnvChange> {
    let mut changes: Vec<EnvChange> = BASE_ENV_REMOVE
        .iter()
        .map(|key| EnvChange::Remove(OsString::from(key)))
        .collect();
    changes.extend(
        BASE_ENV_SET
            .iter()
            .map(|(key, value)| EnvChange::Set(OsString::from(key), OsString::from(value))),
    );
    changes
}

/// Windows command-line quote for an argument Cygwin/MSYS `globify` would
/// otherwise rewrite. Git for Windows parses the quoted form back to the same
/// argument, so this is safe for every `git.exe`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn quoted_against_msys_globbing(arg: &str) -> Option<String> {
    let globbed =
        arg.starts_with('~') || arg.contains(['?', '*', '[', '"', '\'', '(', ')', '{', '}']);
    if !globbed {
        return None;
    }

    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
            continue;
        }
        if ch == '"' {
            for _ in 0..backslashes * 2 + 1 {
                quoted.push('\\');
            }
        } else {
            for _ in 0..backslashes {
                quoted.push('\\');
            }
        }
        backslashes = 0;
        quoted.push(ch);
    }
    for _ in 0..backslashes * 2 {
        quoted.push('\\');
    }
    quoted.push('"');
    Some(quoted)
}

fn push_git_arg(cmd: &mut Command, arg: &str) {
    #[cfg(windows)]
    if let Some(quoted) = quoted_against_msys_globbing(arg) {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(quoted);
        return;
    }
    cmd.arg(arg);
}

pub(crate) fn push_git_args(cmd: &mut Command, args: &[&str]) {
    for arg in args {
        push_git_arg(cmd, arg);
    }
}

/// Maximum characters we put in one command line. Windows caps a process
/// command line at 32,767; the rest is margin for the executable and quoting.
fn command_line_limit() -> usize {
    if cfg!(windows) {
        30_000
    } else {
        200_000
    }
}

fn base_command_len(args: &[&str]) -> usize {
    args.iter().map(|arg| arg.len() + 1).sum::<usize>() + 128
}

/// Split `paths` into index ranges whose `len + 3` cost fits `limit`, keeping
/// the base command length in mind. A single path longer than the limit gets a
/// batch of its own rather than being dropped.
pub(crate) fn batch_paths(base_len: usize, paths: &[String], limit: usize) -> Vec<Range<usize>> {
    let mut batches = Vec::new();
    let mut start = 0;
    while start < paths.len() {
        let mut length = base_len;
        let mut end = start;
        while end < paths.len() {
            let next = length + paths[end].len() + 3;
            if next > limit && end > start {
                break;
            }
            length = next;
            end += 1;
        }
        batches.push(start..end);
        start = end;
    }
    batches
}

fn pathspec_option_unsupported(stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let mentions_option = text.contains("pathspec-from-file") || text.contains("pathspec-file-nul");
    mentions_option
        && (text.contains("unknown")
            || text.contains("unrecognized")
            || text.contains("invalid option")
            || text.contains("usage:"))
}

fn zero_exit_status() -> ExitStatus {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(0)
    }
}

fn empty_success_output() -> Output {
    Output {
        status: zero_exit_status(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    }
}

/// Run `git` with `args` and `paths` supplied as a NUL-separated
/// `--pathspec-from-file` list, so the call does not hit the command-line
/// length limit and paths are matched literally. Falls back to batched
/// `-- <paths>` arguments on git versions without pathspec-from-file.
pub(crate) fn run_git_paths(root: &Path, args: &[&str], paths: &[String]) -> Result<Output> {
    if paths.is_empty() {
        return Ok(empty_success_output());
    }

    let mut cmd = super::git_command();
    cmd.current_dir(root);
    cmd.arg("--literal-pathspecs");
    push_git_args(&mut cmd, args);
    cmd.args(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut input = Vec::new();
    for path in paths {
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }

    let mut child = cmd.spawn().context("Failed to run git")?;
    let mut stdin = child.stdin.take().context("git stdin was not piped")?;
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().context("Failed to wait for git")?;
    let _ = writer.join();

    if !output.status.success() && pathspec_option_unsupported(&output.stderr) {
        return run_git_paths_batched(root, args, paths);
    }
    Ok(output)
}

/// [`run_git_paths`] without pathspec-from-file: `-- <paths>` split into
/// command-line-sized batches. Also used directly as the fallback for old git.
pub(crate) fn run_git_paths_batched(
    root: &Path,
    args: &[&str],
    paths: &[String],
) -> Result<Output> {
    if paths.is_empty() {
        return Ok(empty_success_output());
    }

    let batches = batch_paths(base_command_len(args), paths, command_line_limit());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    for range in batches {
        let mut cmd = super::git_command();
        cmd.current_dir(root);
        cmd.arg("--literal-pathspecs");
        push_git_args(&mut cmd, args);
        cmd.arg("--");
        for path in &paths[range] {
            push_git_arg(&mut cmd, path);
        }
        let output = cmd.output().context("Failed to run git")?;
        stdout.extend_from_slice(&output.stdout);
        stderr.extend_from_slice(&output.stderr);
        if !output.status.success() {
            return Ok(Output {
                status: output.status,
                stdout,
                stderr,
            });
        }
    }
    Ok(Output {
        status: zero_exit_status(),
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::EnvChange;
    use rgitui_test_support::TempRepo;

    fn removed(changes: &[EnvChange], key: &str) -> bool {
        changes
            .iter()
            .any(|change| matches!(change, EnvChange::Remove(name) if name == key))
    }

    fn set_value<'a>(changes: &'a [EnvChange], key: &str) -> Option<&'a std::ffi::OsStr> {
        changes.iter().find_map(|change| match change {
            EnvChange::Set(name, value) if name == key => Some(value.as_os_str()),
            _ => None,
        })
    }

    #[test]
    fn base_env_clears_inherited_git_redirections() {
        let changes = base_env_changes();
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_COMMON_DIR",
            "GIT_PREFIX",
            "GIT_EXTERNAL_DIFF",
            "GIT_DIFF_OPTS",
        ] {
            assert!(removed(&changes, key), "{key} should be removed");
        }
    }

    #[test]
    fn base_env_sets_non_interactive_defaults() {
        let changes = base_env_changes();
        assert_eq!(
            set_value(&changes, "GIT_TERMINAL_PROMPT"),
            Some("0".as_ref())
        );
        assert_eq!(set_value(&changes, "GIT_PAGER"), Some("cat".as_ref()));
        assert_eq!(set_value(&changes, "GIT_EDITOR"), Some("true".as_ref()));
        assert_eq!(
            set_value(&changes, "GIT_SEQUENCE_EDITOR"),
            Some("true".as_ref())
        );
    }

    #[test]
    fn read_only_config_disables_repository_programs() {
        for setting in [
            "core.fsmonitor=false",
            "core.hooksPath=",
            "diff.autoRefreshIndex=false",
            "hook.post-index-change.enabled=false",
            "diff.external=",
            "core.attributesFile=",
            "submodule.recurse=false",
            "log.showSignature=false",
            "safe.bareRepository=explicit",
            "core.quotepath=off",
            "color.ui=false",
            "i18n.logOutputEncoding=UTF-8",
        ] {
            assert!(
                READ_ONLY_CONFIG_ARGS.contains(&setting),
                "missing read-only setting {setting}"
            );
        }
    }

    /// Child half of `inherited_git_environment_does_not_redirect_commands`.
    /// Runs as a no-op in a normal test run when the probe variable is absent.
    #[test]
    fn probe_uses_only_the_requested_repository() {
        let Ok(repo) = std::env::var("RGITUI_PROBE_REPO") else {
            return;
        };
        let output = crate::project::git_command()
            .current_dir(&repo)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .expect("git rev-parse should run");
        assert!(
            output.status.success(),
            "git rev-parse failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let expected = std::fs::canonicalize(&repo).expect("canonical repo");
        let got = std::fs::canonicalize(&got).unwrap_or_else(|error| {
            panic!("git reported {got:?}, which cannot be canonicalised: {error}")
        });
        assert_eq!(got, expected, "git resolved a different repository");
    }

    #[test]
    fn windows_quoting_touches_only_globbing_characters() {
        assert_eq!(quoted_against_msys_globbing("plain"), None);
        assert_eq!(quoted_against_msys_globbing("path with spaces"), None);
        assert_eq!(
            quoted_against_msys_globbing("~user"),
            Some("\"~user\"".to_string())
        );
        assert_eq!(
            quoted_against_msys_globbing("*.rs"),
            Some("\"*.rs\"".to_string())
        );
        assert_eq!(
            quoted_against_msys_globbing("a\"b"),
            Some("\"a\\\"b\"".to_string())
        );
        assert_eq!(
            quoted_against_msys_globbing("*a\\"),
            Some("\"*a\\\\\"".to_string())
        );
        assert_eq!(
            quoted_against_msys_globbing("a [b] {c} (d)?"),
            Some("\"a [b] {c} (d)?\"".to_string())
        );
    }

    #[test]
    fn batches_fit_the_limit_except_an_indivisible_path() {
        let paths: Vec<String> = ["aaaa", "bbbb", "cccc"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(batch_paths(0, &paths, 14), vec![0..2, 2..3]);
        assert_eq!(batch_paths(0, &paths, 7), vec![0..1, 1..2, 2..3]);
        let long = vec!["a".repeat(40)];
        assert_eq!(batch_paths(0, &long, 10), vec![0..1]);
        assert!(batch_paths(0, &[], 10).is_empty());
    }

    #[test]
    fn unsupported_pathspec_options_are_recognised() {
        assert!(pathspec_option_unsupported(
            b"error: unknown option `pathspec-file-nul'\nusage: git checkout ..."
        ));
        assert!(pathspec_option_unsupported(
            b"fatal: unrecognized argument: --pathspec-from-file=-"
        ));
        assert!(!pathspec_option_unsupported(
            b"error: pathspec 'missing' did not match any file(s) known to git"
        ));
    }

    #[test]
    fn run_git_paths_stages_and_resets_only_the_listed_special_paths() {
        let repo = TempRepo::with_commits(1);
        let name = "目录 [x] 文件.txt";
        repo.write_file(name, "hello\n");
        repo.write_file("other.txt", "other\n");

        let added = run_git_paths(repo.path(), &["add", "-A", "-f"], &[name.to_string()])
            .expect("git add should run");
        assert!(
            added.status.success(),
            "add failed: {}",
            String::from_utf8_lossy(&added.stderr)
        );
        let index = git2::Repository::open(repo.path())
            .expect("repo")
            .index()
            .expect("index");
        assert!(index.get_path(Path::new(name), 0).is_some());
        assert!(index.get_path(Path::new("other.txt"), 0).is_none());

        let reset = run_git_paths(repo.path(), &["reset", "-q", "HEAD"], &[name.to_string()])
            .expect("git reset should run");
        assert!(
            reset.status.success(),
            "reset failed: {}",
            String::from_utf8_lossy(&reset.stderr)
        );
        let index = git2::Repository::open(repo.path())
            .expect("repo")
            .index()
            .expect("index");
        assert!(index.get_path(Path::new(name), 0).is_none());
    }

    #[test]
    fn run_git_paths_handles_lists_beyond_the_command_line_limit() {
        let repo = TempRepo::with_commits(1);
        let mut paths = Vec::new();
        for index in 0..350 {
            let name = format!("dir/file-{index:03}-{}.txt", "x".repeat(80));
            repo.write_file(&name, "content\n");
            paths.push(name);
        }

        let added =
            run_git_paths(repo.path(), &["add", "-A", "-f"], &paths).expect("git add should run");
        assert!(
            added.status.success(),
            "add failed: {}",
            String::from_utf8_lossy(&added.stderr)
        );
        let index = git2::Repository::open(repo.path())
            .expect("repo")
            .index()
            .expect("index");
        assert!(index.get_path(Path::new(&paths[0]), 0).is_some());
        assert!(index.get_path(Path::new(&paths[349]), 0).is_some());

        let batched = run_git_paths_batched(repo.path(), &["add", "-A", "-f"], &paths)
            .expect("batched git add should run");
        assert!(
            batched.status.success(),
            "batched add failed: {}",
            String::from_utf8_lossy(&batched.stderr)
        );
    }

    #[test]
    fn inherited_git_environment_does_not_redirect_commands() {
        let repo = TempRepo::init();
        let poison = TempRepo::init();
        let exe = std::env::current_exe().expect("test binary");
        let output = std::process::Command::new(exe)
            .args([
                "--exact",
                "project::git_cli::tests::probe_uses_only_the_requested_repository",
                "--nocapture",
            ])
            .env("GIT_DIR", poison.path().join(".git"))
            .env("GIT_WORK_TREE", poison.path())
            .env("GIT_INDEX_FILE", poison.path().join(".git").join("index"))
            .env("RGITUI_PROBE_REPO", repo.path())
            .output()
            .expect("probe process should start");
        assert!(
            output.status.success(),
            "probe failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
