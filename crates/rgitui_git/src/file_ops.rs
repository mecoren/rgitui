//! Filesystem operations on working-tree files, validated before they run.
//!
//! The sidebar's rename and delete commands go through here so the rules that
//! keep a file operation inside the worktree live in one place: no `.git`
//! internals, no submodules, no directories, no symlinks, no paths outside the
//! worktree, and no name the platform cannot hold.

use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use git2::Repository;

/// Why a name cannot become a file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Separator,
    Dot,
    Reserved,
    TrailingSpaceOrDot,
    TooLong,
}

/// A file operation that was refused before it touched anything.
#[derive(Debug)]
pub enum FileOpError {
    NotARepository(git2::Error),
    BareRepository,
    NotFound,
    NotAFile,
    Symlink,
    OutsideWorktree,
    GitDirectory,
    Submodule,
    InvalidName(NameProblem),
    AlreadyExists,
    Io(std::io::Error),
    Index(git2::Error),
}

impl fmt::Display for FileOpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileOpError::NotARepository(error) => write!(f, "not a repository: {error}"),
            FileOpError::BareRepository => write!(f, "a bare repository has no working tree"),
            FileOpError::NotFound => write!(f, "the file does not exist"),
            FileOpError::NotAFile => write!(f, "the path is not a regular file"),
            FileOpError::Symlink => write!(f, "symbolic links cannot be moved"),
            FileOpError::OutsideWorktree => write!(f, "the path is outside the working tree"),
            FileOpError::GitDirectory => write!(f, "paths inside .git cannot be moved"),
            FileOpError::Submodule => write!(f, "paths inside a submodule cannot be moved"),
            FileOpError::InvalidName(problem) => write!(f, "invalid file name: {problem:?}"),
            FileOpError::AlreadyExists => write!(f, "the target already exists"),
            FileOpError::Io(error) => write!(f, "{error}"),
            FileOpError::Index(error) => write!(f, "updating the index failed: {error}"),
        }
    }
}

impl std::error::Error for FileOpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FileOpError::NotARepository(error) => Some(error),
            FileOpError::Io(error) => Some(error),
            FileOpError::Index(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for FileOpError {
    fn from(error: std::io::Error) -> Self {
        FileOpError::Io(error)
    }
}

/// Rename `relative_path` to `new_name` in the same directory.
///
/// A tracked file's stage-0 index entry moves with it, keeping staged content
/// staged and turning the change into a rename in Git's view. Entries Git must
/// not move (conflicted, skip-worktree, assume-unchanged, intent-to-add, or a
/// target path already in the index) are left alone. Returns the new path
/// relative to the working tree.
pub fn rename_worktree_file(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
    new_name: &str,
) -> Result<PathBuf, FileOpError> {
    let (repo, root, source) = resolve_existing(repo_path, worktree_path, relative_path)?;
    validate_file_name(new_name).map_err(FileOpError::InvalidName)?;
    let parent = source.parent().ok_or(FileOpError::NotAFile)?;
    let target = parent.join(new_name);
    let case_only = target.exists() && same_file::is_same_file(&source, &target).unwrap_or(false);
    if target.exists() && !case_only {
        return Err(FileOpError::AlreadyExists);
    }
    if case_only {
        case_only_rename(&source, &target)?;
    } else {
        fs::rename(&source, &target)?;
    }

    let old_rel = source
        .strip_prefix(&root)
        .map_err(|_| FileOpError::OutsideWorktree)?
        .to_path_buf();
    let new_rel = target
        .strip_prefix(&root)
        .map_err(|_| FileOpError::OutsideWorktree)?
        .to_path_buf();
    if let Err(error) = move_index_entry(&repo, &old_rel, &new_rel) {
        // Keep disk and index in step: if the entry could not move, put the
        // file back where it was.
        if case_only {
            let _ = case_only_rename(&target, &source);
        } else {
            let _ = fs::rename(&target, &source);
        }
        return Err(FileOpError::Index(error));
    }
    Ok(new_rel)
}

/// Move a tracked stage-0 entry from `old_rel` to `new_rel`, leaving every
/// other index entry untouched.
fn move_index_entry(repo: &Repository, old_rel: &Path, new_rel: &Path) -> Result<(), git2::Error> {
    const CE_INTENT_TO_ADD: u16 = 0x2000;
    const CE_SKIP_WORKTREE: u16 = 0x4000;
    const CE_ASSUME_VALID: u16 = 0x8000;
    const CE_STAGE_MASK: u16 = 0x3000;

    let mut index = repo.index()?;
    let old_bytes = index_path_bytes(old_rel);
    let new_bytes = index_path_bytes(new_rel);
    let case_only = old_bytes.eq_ignore_ascii_case(&new_bytes);
    if index.conflict_get(old_rel).is_ok() || index.conflict_get(new_rel).is_ok() {
        return Ok(());
    }
    let Some(mut entry) = index.get_path(old_rel, 0) else {
        return Ok(());
    };
    if entry.flags_extended & (CE_INTENT_TO_ADD | CE_SKIP_WORKTREE | CE_ASSUME_VALID) != 0 {
        return Ok(());
    }
    if let Some(existing) = index.get_path(new_rel, 0) {
        // Case-insensitive platforms may resolve the new spelling to the old
        // entry itself; only a genuinely different entry blocks the move.
        if !(case_only && existing.path == old_bytes) {
            return Ok(());
        }
    }

    entry.path = new_bytes;
    entry.flags &= !CE_STAGE_MASK;
    index.remove_path(old_rel)?;
    index.add(&entry)?;
    index.write()?;
    Ok(())
}

/// Repository-relative path in the byte form the index stores: `/` separated.
fn index_path_bytes(relative: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for component in relative.components() {
        if let Component::Normal(part) = component {
            if !bytes.is_empty() {
                bytes.push(b'/');
            }
            bytes.extend_from_slice(part.as_encoded_bytes());
        }
    }
    bytes
}

/// Move `relative_path` into `rollback_dir`, returning where it landed.
///
/// A rename is tried first; when the rollback directory is on another volume,
/// the bytes are copied and the source removed.
pub fn move_file_to_rollback(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
    rollback_dir: &Path,
) -> Result<PathBuf, FileOpError> {
    let (_repo, _root, source) = resolve_existing(repo_path, worktree_path, relative_path)?;
    fs::create_dir_all(rollback_dir)?;
    let name = source.file_name().ok_or(FileOpError::NotAFile)?;
    let destination = rollback_dir.join(name);
    if destination.exists() {
        return Err(FileOpError::AlreadyExists);
    }
    move_path(&source, &destination)?;
    Ok(destination)
}

/// Move a file from the rollback directory back to `relative_path`.
pub fn restore_file_from_rollback(
    repo_path: &Path,
    worktree_path: &Path,
    rollback_path: &Path,
    relative_path: &Path,
) -> Result<(), FileOpError> {
    let (_repo, _root, target) = resolve_relative(repo_path, worktree_path, relative_path)?;
    if target.exists() {
        return Err(FileOpError::AlreadyExists);
    }
    let metadata = fs::symlink_metadata(rollback_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            FileOpError::NotFound
        } else {
            FileOpError::Io(error)
        }
    })?;
    if metadata.file_type().is_symlink() {
        return Err(FileOpError::Symlink);
    }
    if !metadata.is_file() {
        return Err(FileOpError::NotAFile);
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    move_path(rollback_path, &target)
}

fn resolve_existing(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
) -> Result<(Repository, PathBuf, PathBuf), FileOpError> {
    let (repo, root, absolute) = resolve_relative(repo_path, worktree_path, relative_path)?;
    let metadata = fs::symlink_metadata(&absolute).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            FileOpError::NotFound
        } else {
            FileOpError::Io(error)
        }
    })?;
    if metadata.file_type().is_symlink() {
        return Err(FileOpError::Symlink);
    }
    if !metadata.is_file() {
        return Err(FileOpError::NotAFile);
    }
    let absolute = absolute.canonicalize()?;
    if !absolute.starts_with(&root) {
        return Err(FileOpError::OutsideWorktree);
    }
    Ok((repo, root, absolute))
}

fn resolve_relative(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
) -> Result<(Repository, PathBuf, PathBuf), FileOpError> {
    if relative_path.as_os_str().is_empty()
        || relative_path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(FileOpError::OutsideWorktree);
    }
    let repo = Repository::open(worktree_path)
        .or_else(|_| Repository::open(repo_path))
        .map_err(FileOpError::NotARepository)?;
    let root = repo
        .workdir()
        .ok_or(FileOpError::BareRepository)?
        .canonicalize()?;
    let absolute = root.join(relative_path);

    if let Some(Component::Normal(first)) = relative_path.components().next() {
        if first.to_string_lossy().eq_ignore_ascii_case(".git") {
            return Err(FileOpError::GitDirectory);
        }
    }
    let git_dir = repo
        .path()
        .canonicalize()
        .unwrap_or_else(|_| repo.path().to_path_buf());
    if absolute.starts_with(&git_dir) {
        return Err(FileOpError::GitDirectory);
    }
    if let Ok(submodules) = repo.submodules() {
        for submodule in submodules.iter() {
            let sub_path = submodule.path();
            if relative_path.starts_with(sub_path) || absolute.starts_with(root.join(sub_path)) {
                return Err(FileOpError::Submodule);
            }
        }
    }
    Ok((repo, root, absolute))
}

/// Whether `name` can be a file name on this platform.
pub fn validate_file_name(name: &str) -> Result<(), NameProblem> {
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(NameProblem::Separator);
    }
    if name == "." || name == ".." {
        return Err(NameProblem::Dot);
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(NameProblem::TrailingSpaceOrDot);
    }
    if name.len() > 255 {
        return Err(NameProblem::TooLong);
    }
    let stem = name
        .split_once('.')
        .map_or(name, |(stem, _)| stem)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        return Err(NameProblem::Reserved);
    }
    Ok(())
}

/// Rename `source` to `target` when the two names differ only in case: the
/// file is moved aside first, because the platform would answer the second
/// rename with "already exists".
fn case_only_rename(source: &Path, target: &Path) -> Result<(), FileOpError> {
    let parent = source.parent().ok_or(FileOpError::NotAFile)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let aside = parent.join(format!(".rgitui-rename-{}-{stamp}", std::process::id()));
    fs::rename(source, &aside)?;
    match fs::rename(&aside, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::rename(&aside, source);
            Err(FileOpError::Io(error))
        }
    }
}

/// Rename, or copy and remove when the two paths are on different volumes.
fn move_path(from: &Path, to: &Path) -> Result<(), FileOpError> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(rename_error) => match fs::copy(from, to) {
            Ok(_) => {
                fs::remove_file(from)?;
                Ok(())
            }
            Err(_) => Err(FileOpError::Io(rename_error)),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use rgitui_test_support::TempRepo;

    use super::*;

    fn fresh_index(repo: &TempRepo) -> git2::Index {
        git2::Repository::open(repo.path())
            .expect("repo")
            .index()
            .expect("index")
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let output = crate::project::git_command()
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git should run");
        assert!(
            output.status.success(),
            "git {args:?} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn repo_with_conflict() -> TempRepo {
        let repo = TempRepo::init();
        repo.commit_file("a.txt", "base\n", "base");
        git_ok(repo.path(), &["branch", "other"]);
        repo.commit_file("a.txt", "ours\n", "ours");
        git_ok(repo.path(), &["checkout", "-q", "other"]);
        repo.commit_file("a.txt", "theirs\n", "theirs");
        git_ok(repo.path(), &["checkout", "-q", "main"]);
        let merge = crate::project::git_command()
            .current_dir(repo.path())
            .args(["merge", "other"])
            .output()
            .expect("git merge should run");
        assert!(!merge.status.success(), "merge should conflict");
        repo
    }

    #[test]
    fn renames_an_untracked_file_without_touching_the_index() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "a");
        let new = rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");
        assert_eq!(new, Path::new("b.txt"));
        assert!(repo.path().join("b.txt").exists());
        assert!(!repo.path().join("a.txt").exists());
        assert!(fresh_index(&repo).get_path(Path::new("a.txt"), 0).is_none());
    }

    #[test]
    fn a_rename_moves_the_tracked_files_index_entry() {
        let repo = TempRepo::init();
        let head_blob = repo.commit_file("a.txt", "a", "add");
        let blob = repo
            .repo()
            .find_commit(head_blob)
            .expect("commit")
            .tree()
            .expect("tree")
            .get_path(Path::new("a.txt"))
            .expect("entry")
            .id();
        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");
        let index = fresh_index(&repo);
        assert!(index.get_path(Path::new("a.txt"), 0).is_none());
        let moved = index.get_path(Path::new("b.txt"), 0).expect("b.txt entry");
        assert_eq!(moved.id, blob);
    }

    #[test]
    fn a_rename_keeps_staged_content_as_staged() {
        let repo = TempRepo::init();
        repo.commit_file("a.txt", "base\n", "add");
        repo.write_file("a.txt", "staged\n");
        repo.stage("a.txt");
        repo.write_file("a.txt", "worktree\n");
        let staged_oid = fresh_index(&repo)
            .get_path(Path::new("a.txt"), 0)
            .expect("staged entry")
            .id;

        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");

        let index = fresh_index(&repo);
        assert!(index.get_path(Path::new("a.txt"), 0).is_none());
        let moved = index.get_path(Path::new("b.txt"), 0).expect("b.txt entry");
        assert_eq!(
            moved.id, staged_oid,
            "the staged blob must not be replaced by the worktree content"
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("b.txt")).expect("worktree"),
            "worktree\n"
        );
    }

    #[test]
    fn a_rename_undo_moves_the_index_entry_back() {
        let repo = TempRepo::init();
        repo.commit_file("a.txt", "a\n", "add");
        let oid = fresh_index(&repo)
            .get_path(Path::new("a.txt"), 0)
            .expect("entry")
            .id;
        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");
        rename_worktree_file(repo.path(), repo.path(), Path::new("b.txt"), "a.txt")
            .expect("rename back should succeed");
        let index = fresh_index(&repo);
        assert!(index.get_path(Path::new("b.txt"), 0).is_none());
        assert_eq!(
            index
                .get_path(Path::new("a.txt"), 0)
                .expect("a.txt entry")
                .id,
            oid
        );
    }

    #[test]
    fn a_rename_does_not_move_a_conflicted_entry() {
        let repo = repo_with_conflict();
        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");
        let index = fresh_index(&repo);
        assert!(index.get_path(Path::new("b.txt"), 0).is_none());
        assert!(
            index.conflict_get(Path::new("a.txt")).is_ok(),
            "the conflict entry stays under its old path"
        );
    }

    #[test]
    fn a_rename_leaves_a_skip_worktree_entry_alone() {
        let repo = TempRepo::init();
        repo.commit_file("a.txt", "a\n", "add");
        git_ok(repo.path(), &["update-index", "--skip-worktree", "a.txt"]);
        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");
        let index = fresh_index(&repo);
        assert!(index.get_path(Path::new("b.txt"), 0).is_none());
        assert!(
            index.get_path(Path::new("a.txt"), 0).is_some(),
            "skip-worktree entry must not be moved"
        );
    }

    #[test]
    fn a_rename_does_not_overwrite_an_existing_index_entry() {
        let repo = TempRepo::init();
        repo.commit_file("a.txt", "a\n", "add");
        repo.write_file("b.txt", "staged b\n");
        repo.stage("b.txt");
        fs::remove_file(repo.path().join("b.txt")).expect("remove worktree b.txt");
        let b_oid = fresh_index(&repo)
            .get_path(Path::new("b.txt"), 0)
            .expect("b entry")
            .id;

        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect("rename should succeed");

        let index = fresh_index(&repo);
        assert_eq!(
            index.get_path(Path::new("b.txt"), 0).expect("b entry").id,
            b_oid,
            "an existing index entry must not be overwritten"
        );
        assert!(index.get_path(Path::new("a.txt"), 0).is_some());
    }

    #[test]
    fn refuses_git_directory_paths() {
        let repo = TempRepo::init();
        let error =
            rename_worktree_file(repo.path(), repo.path(), Path::new(".git/config"), "config")
                .expect_err("a file inside .git must be refused");
        assert!(matches!(error, FileOpError::GitDirectory));
    }

    #[test]
    fn refuses_directories() {
        let repo = TempRepo::init();
        repo.write_file("dir/a.txt", "a");
        let error = rename_worktree_file(repo.path(), repo.path(), Path::new("dir"), "other")
            .expect_err("a directory must be refused");
        assert!(matches!(error, FileOpError::NotAFile));
    }

    #[test]
    fn refuses_paths_outside_the_worktree() {
        let repo = TempRepo::init();
        let error = rename_worktree_file(
            repo.path(),
            repo.path(),
            Path::new("../outside.txt"),
            "x.txt",
        )
        .expect_err("a path outside the worktree must be refused");
        assert!(matches!(error, FileOpError::OutsideWorktree));
    }

    #[test]
    fn refuses_an_existing_target() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "a");
        repo.write_file("b.txt", "b");
        let error = rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "b.txt")
            .expect_err("an existing target must be refused");
        assert!(matches!(error, FileOpError::AlreadyExists));
    }

    #[test]
    fn refuses_invalid_names() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "a");
        for name in [
            "", "a/b", "a\\b", ".", "..", "CON", "con.txt", "name.", "name ",
        ] {
            let error = rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), name)
                .expect_err("an invalid name must be refused");
            assert!(
                matches!(error, FileOpError::InvalidName(_)),
                "{name:?} produced {error:?}"
            );
        }
    }

    #[test]
    fn a_case_only_rename_changes_the_spelling() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "a");
        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "A.txt")
            .expect("case-only rename should succeed");
        let names: Vec<String> = fs::read_dir(repo.path())
            .expect("read_dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().any(|name| name == "A.txt"),
            "the file should be spelled A.txt, got {names:?}"
        );
    }

    #[test]
    fn a_case_only_rename_updates_a_tracked_index_entry() {
        let repo = TempRepo::init();
        repo.commit_file("a.txt", "a\n", "add");
        let blob = fresh_index(&repo)
            .get_path(Path::new("a.txt"), 0)
            .expect("entry")
            .id;
        rename_worktree_file(repo.path(), repo.path(), Path::new("a.txt"), "A.txt")
            .expect("case-only rename should succeed");
        let index = fresh_index(&repo);
        let paths: Vec<String> = index
            .iter()
            .map(|entry| String::from_utf8_lossy(&entry.path).into_owned())
            .collect();
        assert!(
            paths.iter().any(|path| path == "A.txt"),
            "index paths: {paths:?}"
        );
        assert!(
            !paths.iter().any(|path| path == "a.txt"),
            "index paths: {paths:?}"
        );
        assert_eq!(
            index
                .get_path(Path::new("A.txt"), 0)
                .expect("A.txt entry")
                .id,
            blob
        );
    }

    #[test]
    fn moves_to_rollback_and_restores() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "contents");
        let rollback = tempfile::tempdir().expect("rollback dir");
        let moved = move_file_to_rollback(
            repo.path(),
            repo.path(),
            Path::new("a.txt"),
            rollback.path(),
        )
        .expect("move to rollback should succeed");
        assert!(!repo.path().join("a.txt").exists());
        assert_eq!(fs::read_to_string(&moved).expect("read"), "contents");

        restore_file_from_rollback(repo.path(), repo.path(), &moved, Path::new("a.txt"))
            .expect("restore should succeed");
        assert_eq!(
            fs::read_to_string(repo.path().join("a.txt")).expect("read"),
            "contents"
        );
        assert!(!moved.exists());
    }

    #[test]
    fn refuses_to_restore_over_an_existing_file() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "contents");
        let rollback = tempfile::tempdir().expect("rollback dir");
        let moved = move_file_to_rollback(
            repo.path(),
            repo.path(),
            Path::new("a.txt"),
            rollback.path(),
        )
        .expect("move to rollback should succeed");
        repo.write_file("a.txt", "new contents");
        let error =
            restore_file_from_rollback(repo.path(), repo.path(), &moved, Path::new("a.txt"))
                .expect_err("restore over an existing file must be refused");
        assert!(matches!(error, FileOpError::AlreadyExists));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks() {
        use std::os::unix::fs::symlink;

        let repo = TempRepo::init();
        repo.write_file("a.txt", "a");
        symlink(repo.path().join("a.txt"), repo.path().join("link.txt")).expect("symlink");
        let error = rename_worktree_file(repo.path(), repo.path(), Path::new("link.txt"), "other")
            .expect_err("a symlink must be refused");
        assert!(matches!(error, FileOpError::Symlink));
    }
}
