//! A small rollback area for deleted working-tree files.
//!
//! A delete first moves the file under [`cache_dir()`] and records it in a
//! journal, so it can be restored from the undo stack. Once the undo window
//! closes the file is sent to the platform's recycle bin; a crash leaves the
//! journal behind for the next startup to finish.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How long a delete can be undone, matching the workspace undo stack.
const UNDO_EXPIRY_SECS: u64 = 60;
/// One second past the undo window, so a click at the boundary still undoes.
const PURGE_GRACE_SECS: u64 = 1;

/// One file waiting in the rollback area.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TrashEntry {
    pub id: String,
    pub repo_path: PathBuf,
    pub original_path: PathBuf,
    pub rollback_path: PathBuf,
    pub deleted_at: u64,
    pub expires_at: u64,
}

/// The journal of one repository's rollback area.
pub(crate) struct TrashJournal {
    root: PathBuf,
    repo_key: String,
    entries: Vec<TrashEntry>,
}

impl TrashJournal {
    pub(crate) fn load(root: &Path, repo_key: &str) -> Self {
        let path = Self::path(root, repo_key);
        let entries = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            root: root.to_path_buf(),
            repo_key: repo_key.to_string(),
            entries,
        }
    }

    fn path(root: &Path, repo_key: &str) -> PathBuf {
        root.join(format!("{repo_key}.json"))
    }

    pub(crate) fn entries(&self) -> &[TrashEntry] {
        &self.entries
    }

    pub(crate) fn push(&mut self, entry: TrashEntry) {
        self.entries.push(entry);
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<TrashEntry> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        Some(self.entries.remove(index))
    }

    pub(crate) fn remove_by_rollback(&mut self, rollback_path: &Path) -> Option<TrashEntry> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.rollback_path == rollback_path)?;
        Some(self.entries.remove(index))
    }

    pub(crate) fn save(&self) -> anyhow::Result<()> {
        fs::create_dir_all(&self.root)?;
        let path = Self::path(&self.root, &self.repo_key);
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(&self.entries)?)?;
        fs::rename(&temp, &path)?;
        Ok(())
    }

    pub(crate) fn rollback_root(&self) -> PathBuf {
        self.root.join(&self.repo_key)
    }

    /// Send every entry past its undo window to the recycle bin.
    pub(crate) fn purge_expired(&mut self, now: u64, sink: &dyn PurgeSink) -> usize {
        let expired: Vec<TrashEntry> = self
            .entries
            .iter()
            .filter(|entry| now >= entry.expires_at.saturating_add(PURGE_GRACE_SECS))
            .cloned()
            .collect();
        self.purge_entries(expired, sink);
        self.entries.len()
    }

    /// Send every entry to the recycle bin, e.g. on startup.
    pub(crate) fn purge_all(&mut self, sink: &dyn PurgeSink) -> usize {
        let all = self.entries.clone();
        self.purge_entries(all, sink);
        self.entries.len()
    }

    fn purge_entries(&mut self, entries: Vec<TrashEntry>, sink: &dyn PurgeSink) {
        let rollback_root = self
            .rollback_root()
            .canonicalize()
            .unwrap_or_else(|_| self.rollback_root());
        for entry in entries {
            let path = entry
                .rollback_path
                .canonicalize()
                .unwrap_or_else(|_| entry.rollback_path.clone());
            if !path.starts_with(&rollback_root) || !path.exists() {
                self.remove(&entry.id);
                continue;
            }
            match sink.purge(&path) {
                Ok(()) => {
                    let parent = path.parent().map(Path::to_path_buf);
                    self.remove(&entry.id);
                    if let Some(parent) = parent {
                        let _ = fs::remove_dir(parent);
                    }
                }
                Err(error) => {
                    log::warn!(
                        "could not send {} to the recycle bin: {error}",
                        path.display()
                    );
                }
            }
        }
    }
}

/// Moves files to the platform's recycle bin.
pub(crate) trait PurgeSink {
    fn purge(&self, path: &Path) -> Result<(), String>;
}

/// The real recycle bin.
pub(crate) struct OsTrash;

impl PurgeSink for OsTrash {
    fn purge(&self, path: &Path) -> Result<(), String> {
        trash::delete(path).map_err(|error| error.to_string())
    }
}

/// A delete that has been moved aside and recorded.
pub(crate) struct StagedDelete {
    pub entry: TrashEntry,
}

/// The root every repository's rollback area sits under.
pub(crate) fn cache_root() -> PathBuf {
    rgitui_settings::cache_dir().join("file-trash")
}

/// The key one repository's journal and rollback directory are named by.
pub(crate) fn repo_key(repo_path: &Path) -> String {
    // Windows paths are case-insensitive, so the same repository must not get
    // two rollback areas by being opened with different casing.
    #[cfg(windows)]
    let key = repo_path.to_string_lossy().to_ascii_lowercase();
    #[cfg(not(windows))]
    let key = repo_path.to_string_lossy();
    format!("{:x}", md5::compute(key.as_bytes()))
}

/// Move `relative_path` into this repository's rollback area and record it.
pub(crate) fn stage_delete(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
    root: &Path,
) -> anyhow::Result<StagedDelete> {
    let repo_key = repo_key(repo_path);
    let id = uuid::Uuid::new_v4().to_string();
    let rollback_dir = root.join(&repo_key).join(&id);
    let rollback_path = rgitui_git::file_ops::move_file_to_rollback(
        repo_path,
        worktree_path,
        relative_path,
        &rollback_dir,
    )
    .map_err(|error| anyhow::anyhow!(error))?;
    let now = now_secs();
    let entry = TrashEntry {
        id,
        repo_path: repo_path.to_path_buf(),
        original_path: worktree_path.join(relative_path),
        rollback_path,
        deleted_at: now,
        expires_at: now.saturating_add(UNDO_EXPIRY_SECS),
    };
    let mut journal = TrashJournal::load(root, &repo_key);
    journal.push(entry.clone());
    if let Err(error) = journal.save() {
        // No journal means no recovery and no later purge; put the file back.
        let _ = rgitui_git::file_ops::restore_file_from_rollback(
            repo_path,
            worktree_path,
            &entry.rollback_path,
            relative_path,
        );
        return Err(error);
    }
    Ok(StagedDelete { entry })
}

/// Put a staged delete back where it was and drop its journal entry.
pub(crate) fn restore(
    repo_path: &Path,
    worktree_path: &Path,
    relative_path: &Path,
    rollback_path: &Path,
    root: &Path,
) -> anyhow::Result<()> {
    rgitui_git::file_ops::restore_file_from_rollback(
        repo_path,
        worktree_path,
        rollback_path,
        relative_path,
    )
    .map_err(|error| anyhow::anyhow!(error))?;
    let repo_key = repo_key(repo_path);
    let mut journal = TrashJournal::load(root, &repo_key);
    journal.remove_by_rollback(rollback_path);
    journal.save()?;
    Ok(())
}

/// Finish every journal left behind by a previous run.
pub(crate) fn purge_stale(root: &Path, sink: &dyn PurgeSink) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Some(repo_key) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let mut journal = TrashJournal::load(root, repo_key);
        if journal.entries().is_empty() {
            continue;
        }
        journal.purge_all(sink);
        if let Err(error) = journal.save() {
            log::warn!("could not save trash journal {}: {error}", path.display());
        }
    }
}

/// Send this run's expired entries to the recycle bin, leaving the rest.
pub(crate) fn sweep_expired(root: &Path, sink: &dyn PurgeSink) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = now_secs();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Some(repo_key) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let mut journal = TrashJournal::load(root, repo_key);
        let before = journal.entries().len();
        if journal.purge_expired(now, sink) == before {
            continue;
        }
        if let Err(error) = journal.save() {
            log::warn!("could not save trash journal {}: {error}", path.display());
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::path::{Path, PathBuf};

    use rgitui_test_support::TempRepo;

    use super::*;

    struct FakeSink {
        purged: RefCell<Vec<PathBuf>>,
    }

    impl FakeSink {
        fn new() -> Self {
            Self {
                purged: RefCell::new(Vec::new()),
            }
        }

        fn paths(&self) -> Vec<PathBuf> {
            self.purged.borrow().clone()
        }
    }

    impl PurgeSink for FakeSink {
        fn purge(&self, path: &Path) -> Result<(), String> {
            self.purged.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }

    fn entry(root: &Path, id: &str, expires_at: u64) -> TrashEntry {
        let rollback_path = root.join("repo").join(id).join("a.txt");
        fs::create_dir_all(rollback_path.parent().expect("parent")).expect("rollback dir");
        fs::write(&rollback_path, "a").expect("rollback file");
        TrashEntry {
            id: id.to_string(),
            repo_path: PathBuf::from("/repo"),
            original_path: PathBuf::from("/repo/a.txt"),
            rollback_path,
            deleted_at: 0,
            expires_at,
        }
    }

    #[test]
    fn journal_round_trips_entries() {
        let dir = tempfile::tempdir().expect("root");
        let mut journal = TrashJournal::load(dir.path(), "repo");
        journal.push(entry(dir.path(), "one", 100));
        journal.save().expect("save");

        let loaded = TrashJournal::load(dir.path(), "repo");
        assert_eq!(loaded.entries().len(), 1);
        assert_eq!(loaded.entries()[0].id, "one");
    }

    #[test]
    fn expired_entries_are_purged_through_sink() {
        let dir = tempfile::tempdir().expect("root");
        let mut journal = TrashJournal::load(dir.path(), "repo");
        journal.push(entry(dir.path(), "expired", 10));
        journal.push(entry(dir.path(), "future", 10_000));
        let sink = FakeSink::new();

        journal.purge_expired(1_000, &sink);

        assert_eq!(sink.paths().len(), 1);
        assert!(sink.paths()[0].ends_with("expired/a.txt"));
        assert_eq!(journal.entries().len(), 1);
        assert_eq!(journal.entries()[0].id, "future");
    }

    #[test]
    fn purge_refuses_paths_outside_the_rollback_root() {
        let dir = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        let outside_file = outside.path().join("a.txt");
        fs::write(&outside_file, "a").expect("outside file");
        let mut journal = TrashJournal::load(dir.path(), "repo");
        journal.push(TrashEntry {
            id: "outside".to_string(),
            repo_path: PathBuf::from("/repo"),
            original_path: PathBuf::from("/repo/a.txt"),
            rollback_path: outside_file,
            deleted_at: 0,
            expires_at: 10,
        });
        let sink = FakeSink::new();

        journal.purge_expired(1_000, &sink);

        assert!(sink.paths().is_empty());
        assert!(journal.entries().is_empty());
    }

    #[test]
    fn corrupt_journal_is_ignored() {
        let dir = tempfile::tempdir().expect("root");
        fs::write(dir.path().join("repo.json"), "{ not json").expect("write");

        let journal = TrashJournal::load(dir.path(), "repo");

        assert!(journal.entries().is_empty());
    }

    #[test]
    fn stage_delete_records_and_moves_the_file() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "contents");
        let root = tempfile::tempdir().expect("root");

        let staged = stage_delete(repo.path(), repo.path(), Path::new("a.txt"), root.path())
            .expect("stage delete");

        assert!(!repo.path().join("a.txt").exists());
        assert!(staged.entry.rollback_path.exists());
        assert!(staged.entry.expires_at > staged.entry.deleted_at);
        let journal = TrashJournal::load(root.path(), &repo_key(repo.path()));
        assert_eq!(journal.entries().len(), 1);
    }

    #[test]
    fn restore_puts_the_file_back() {
        let repo = TempRepo::init();
        repo.write_file("a.txt", "contents");
        let root = tempfile::tempdir().expect("root");
        let staged = stage_delete(repo.path(), repo.path(), Path::new("a.txt"), root.path())
            .expect("stage delete");

        restore(
            repo.path(),
            repo.path(),
            Path::new("a.txt"),
            &staged.entry.rollback_path,
            root.path(),
        )
        .expect("restore");

        assert_eq!(
            fs::read_to_string(repo.path().join("a.txt")).expect("read"),
            "contents"
        );
        let journal = TrashJournal::load(root.path(), &repo_key(repo.path()));
        assert!(journal.entries().is_empty());
    }
}
