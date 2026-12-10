//! The live output of a network operation.
//!
//! Fetch, pull and push run git with `--progress`, and git reports what it is
//! doing on stderr. [`NetworkProgress`] is the handle the thread running git
//! writes those lines into and the view draws them from: it is cloned, so both
//! sides share one log.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// How many lines to keep. Git reuses the same few phase lines, so this holds
/// a whole fetch and then some.
const KEPT_LINES: usize = 24;
/// A single line is cut to this many characters: progress lines are short, and
/// one very long line should not grow a row without bound.
const LINE_CHARS: usize = 200;
/// A line longer than this many bytes is taken as it stands, so a stream of
/// nonsense cannot grow the buffer without bound.
const MAX_LINE_BYTES: usize = 4096;

/// The live stderr of a network operation (fetch, pull, push).
///
/// An update for a phase that is already in the log (`Receiving objects: 40%`,
/// then `Receiving objects: 55%`) replaces the earlier line, so the log reads
/// as a set of progress bars rather than a transcript.
#[derive(Clone, Default)]
pub struct NetworkProgress {
    log: Arc<Mutex<ProgressLog>>,
}

#[derive(Default)]
struct ProgressLog {
    /// `(phase, line)`, oldest first.
    lines: VecDeque<(String, String)>,
}

impl NetworkProgress {
    pub fn new() -> Self {
        Self::default()
    }

    /// The lines to show, oldest first, one per phase.
    pub fn lines(&self) -> Vec<String> {
        let log = self
            .log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        log.lines.iter().map(|(_, line)| line.clone()).collect()
    }

    /// Records one line of git's stderr. Called from the thread running git.
    pub fn push(&self, line: &str) {
        let line = clean_line(line);
        if line.is_empty() {
            return;
        }
        let phase = phase_of(&line);
        let mut log = self
            .log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((_, existing)) = log.lines.iter_mut().find(|(known, _)| *known == phase) {
            *existing = line;
            return;
        }
        log.lines.push_back((phase, line));
        if log.lines.len() > KEPT_LINES {
            log.lines.pop_front();
        }
    }
}

impl std::fmt::Debug for NetworkProgress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkProgress")
            .field("lines", &self.lines().len())
            .finish()
    }
}

/// `line` with terminal control sequences and surrounding whitespace removed,
/// cut to [`LINE_CHARS`] characters.
fn clean_line(line: &str) -> String {
    let line = strip_ansi(line).trim().to_string();
    if line.chars().count() <= LINE_CHARS {
        line
    } else {
        line.chars().take(LINE_CHARS).collect()
    }
}

/// The phase a progress line belongs to: the part before its first colon. A
/// line that reports no number is a note rather than progress (`From …`,
/// `Fast-forward`); it is kept as it is, so it never merges with anything.
fn phase_of(line: &str) -> String {
    if !line.chars().any(|c| c.is_ascii_digit()) {
        return line.to_lowercase();
    }
    match line.split_once(':') {
        Some((phase, _)) if !phase.trim().is_empty() && phase.trim().chars().count() <= 48 => {
            phase.trim().to_lowercase()
        }
        _ => line.to_lowercase(),
    }
}

/// Drops ANSI escape sequences from `text`: the colours and erase-line codes
/// git writes for a terminal mean nothing in a label.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: `ESC [ … final byte in 0x40..=0x7e`.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: `ESC ] … BEL` or `ESC ] … ESC \`.
            Some(']') => {
                let mut previous = '\0';
                for c in chars.by_ref() {
                    if c == '\u{7}' || (previous == '\u{1b}' && c == '\\') {
                        break;
                    }
                    previous = c;
                }
            }
            // Any other two-character escape: drop both.
            _ => {}
        }
    }
    out
}

/// Collects bytes from git's stderr and hands back complete lines.
///
/// Git ends a progress update with `\r` (so the next one overwrites it on a
/// terminal) and everything else with `\n`.
#[derive(Default)]
pub(crate) struct LineBuffer {
    pending: Vec<u8>,
}

impl LineBuffer {
    /// Feeds a chunk of stderr and returns the lines it completed.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &byte in chunk {
            match byte {
                b'\n' | b'\r' => self.take_pending(&mut lines),
                _ => {
                    self.pending.push(byte);
                    if self.pending.len() >= MAX_LINE_BYTES {
                        self.take_pending(&mut lines);
                    }
                }
            }
        }
        lines
    }

    /// The last line, when the stream ended without a newline.
    pub(crate) fn finish(&mut self) -> Option<String> {
        let mut lines = Vec::new();
        self.take_pending(&mut lines);
        lines.pop()
    }

    fn take_pending(&mut self, lines: &mut Vec<String>) {
        if self.pending.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        let text = clean_line(&text);
        if !text.is_empty() {
            lines.push(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_keeps_only_its_latest_line() {
        let progress = NetworkProgress::new();
        progress.push("Receiving objects:  40% (4/10)\r");
        progress.push("Receiving objects:  90% (9/10)\r");
        assert_eq!(progress.lines(), vec!["Receiving objects:  90% (9/10)"]);
    }

    #[test]
    fn different_phases_are_kept_side_by_side() {
        let progress = NetworkProgress::new();
        progress.push("remote: Counting objects: 100% (3/3), done.");
        progress.push("Receiving objects: 100% (3/3), done.");
        progress.push("Resolving deltas: 100% (1/1), done.");
        assert_eq!(
            progress.lines(),
            vec![
                "remote: Counting objects: 100% (3/3), done.",
                "Receiving objects: 100% (3/3), done.",
                "Resolving deltas: 100% (1/1), done.",
            ]
        );
    }

    #[test]
    fn notes_without_numbers_do_not_merge() {
        let progress = NetworkProgress::new();
        progress.push("From github.com:owner/repo");
        progress.push("   abc1234..def5678  main -> origin/main");
        progress.push("Fast-forward");
        assert_eq!(
            progress.lines(),
            vec![
                "From github.com:owner/repo",
                // Git indents ref updates; the dialog shows them flush.
                "abc1234..def5678  main -> origin/main",
                "Fast-forward",
            ]
        );
    }

    #[test]
    fn the_log_is_bounded() {
        let progress = NetworkProgress::new();
        for index in 0..KEPT_LINES + 10 {
            progress.push(&format!("note {index}"));
        }
        let lines = progress.lines();
        assert_eq!(lines.len(), KEPT_LINES);
        assert!(lines.last().is_some_and(|line| line.ends_with("33")));
    }

    #[test]
    fn colours_are_dropped() {
        assert_eq!(strip_ansi("\u{1b}[31merror\u{1b}[m"), "error");
        assert_eq!(
            strip_ansi("\u{1b}[KReceiving objects: 45%"),
            "Receiving objects: 45%"
        );
    }

    #[test]
    fn long_lines_are_cut() {
        let line = "x".repeat(LINE_CHARS + 20);
        assert_eq!(clean_line(&line).chars().count(), LINE_CHARS);
    }

    #[test]
    fn a_buffer_hands_back_lines_on_carriage_returns_and_newlines() {
        let mut buffer = LineBuffer::default();
        assert_eq!(
            buffer.feed(b"Receiving objects: 10%\rReceiving objects: 20%\n"),
            vec!["Receiving objects: 10%", "Receiving objects: 20%"]
        );
        assert_eq!(buffer.feed(b"Fast-for"), Vec::<String>::new());
        assert_eq!(buffer.feed(b"ward\n"), vec!["Fast-forward"]);
        assert_eq!(buffer.finish(), None);
    }

    #[test]
    fn a_buffer_returns_a_last_line_without_a_newline() {
        let mut buffer = LineBuffer::default();
        assert_eq!(buffer.feed(b"Updating abc..def"), Vec::<String>::new());
        assert_eq!(buffer.finish().as_deref(), Some("Updating abc..def"));
    }

    #[test]
    fn a_completed_line_arriving_in_two_chunks_is_joined() {
        let mut buffer = LineBuffer::default();
        assert_eq!(buffer.feed("héllo ".as_bytes()), Vec::<String>::new());
        // A UTF-8 character may itself be split between reads.
        let bytes = "wörld\n".as_bytes();
        assert_eq!(buffer.feed(&bytes[..2]), Vec::<String>::new());
        assert_eq!(buffer.feed(&bytes[2..]), vec!["héllo wörld"]);
    }

    #[test]
    fn progress_is_debuggable() {
        let progress = NetworkProgress::new();
        progress.push("Receiving objects: 45%");
        assert!(format!("{progress:?}").contains("NetworkProgress"));
    }
}
