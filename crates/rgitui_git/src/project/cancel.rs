//! Stopping a long-running operation from another thread.
//!
//! An operation keeps one [`OperationCancel`] and hands a clone of it to the
//! child processes it starts: commit hooks, a networked git command. Cancelling
//! marks it cancelled, kills the child process running at that moment with
//! everything it started, and refuses to start another.

use parking_lot::Mutex;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Default)]
pub(crate) struct OperationCancel(Arc<CancelState>);

#[derive(Default)]
struct CancelState {
    cancelled: AtomicBool,
    /// The child process running now, if one is.
    running: Mutex<Option<Arc<CancellableProcess>>>,
}

impl OperationCancel {
    /// Cancel: kill the running child, if any, and refuse to start another.
    /// Returns at once; the kill itself runs on a thread of its own, since it
    /// may start a process.
    pub(crate) fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        if let Some(process) = self.0.running.lock().clone() {
            std::thread::spawn(move || process.kill());
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// Record `process` as the child running now. False when the operation was
    /// cancelled before it could be recorded: the caller kills it itself.
    pub(crate) fn begin(&self, process: Arc<CancellableProcess>) -> bool {
        let mut running = self.0.running.lock();
        // Checked under the lock `cancel` takes after setting the flag, so
        // either this sees the flag or `cancel` sees the process.
        if self.is_cancelled() {
            return false;
        }
        *running = Some(process);
        true
    }

    pub(crate) fn end(&self) {
        *self.0.running.lock() = None;
    }

    #[cfg(test)]
    pub(crate) fn has_running(&self) -> bool {
        self.0.running.lock().is_some()
    }
}

/// A started child process that can be killed with everything it started.
///
/// A hook runs as `git hook run` → `sh` → the script and whatever the script
/// runs, and a clone as `git clone` → `git-remote-https` or `ssh` and
/// `git index-pack`, so killing `git` alone would leave the rest running.
pub(crate) struct CancellableProcess {
    pid: u32,
    /// On Windows, a job object the process was put in as soon as it started:
    /// the processes Git's sh starts for a script are not its children in
    /// the process tree, so only the job reaches them all.
    #[cfg(windows)]
    job: Option<windows_job::Job>,
}

impl CancellableProcess {
    /// Run `cmd` with piped stdout and stderr as a process that can be killed
    /// whole. Elsewhere than Windows it leads a process group of its own, which
    /// the kill then reaches.
    pub(crate) fn spawn(mut cmd: Command) -> std::io::Result<(Child, Arc<Self>)> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let process = Self {
            pid: child.id(),
            #[cfg(windows)]
            job: windows_job::Job::holding(&child),
        };
        Ok((child, Arc::new(process)))
    }

    pub(crate) fn kill(&self) {
        #[cfg(windows)]
        if self.job.as_ref().is_some_and(windows_job::Job::terminate) {
            return;
        }
        kill_process_tree(self.pid);
    }
}

/// Kill process `pid` and its descendants with the system's own tool: the
/// fallback when the process could not be put in a job.
fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    let status = {
        use std::os::windows::process::CommandExt;
        Command::new("taskkill")
            .creation_flags(0x08000000)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    };
    // The process was started as the leader of its own process group, so the
    // negative id reaches the whole group.
    #[cfg(not(windows))]
    let status = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Err(error) = status {
        log::warn!("Could not stop child process {pid}: {error}");
    }
}

#[cfg(windows)]
mod windows_job {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
    };

    /// A job object holding one process and every process it starts. Closing
    /// it leaves them running; only [`Job::terminate`] stops them.
    pub(super) struct Job(HANDLE);

    // SAFETY: a job object handle is a kernel handle, valid on any thread,
    // and the job is only terminated and closed through it.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        /// A new job holding `child`, or `None` when the system refuses.
        pub(super) fn holding(child: &std::process::Child) -> Option<Self> {
            // SAFETY: the job handle is checked before use and owned by the
            // returned `Job`; the process handle is borrowed from `child`,
            // which outlives the call.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = Self(handle);
                if AssignProcessToJobObject(handle, child.as_raw_handle() as HANDLE) == 0 {
                    return None;
                }
                Some(job)
            }
        }

        /// Kill every process in the job. False if the system refused.
        pub(super) fn terminate(&self) -> bool {
            // SAFETY: `self.0` is a job handle this `Job` owns.
            unsafe { TerminateJobObject(self.0, 1) != 0 }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a job handle this `Job` owns, closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::OperationCancel;

    #[test]
    fn cancel_sets_the_flag_and_clears_once_cancelled() {
        let cancel = OperationCancel::default();
        assert!(!cancel.is_cancelled());
        cancel.cancel();
        assert!(cancel.is_cancelled());
    }
}
