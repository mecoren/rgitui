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
/// How many recent raw lines to keep for the expandable live output. Updates
/// that overwrite a phase line are included, so the expanded view shows the
/// stream as git reported it.
const HISTORY_LINES: usize = 200;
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
    /// Every cleaned line git reported, oldest first, bounded to
    /// [`HISTORY_LINES`].
    history: VecDeque<String>,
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

    /// The newest lines git reported, oldest first, up to `limit`. Unlike
    /// [`Self::lines`], progress updates that replaced an earlier line of the
    /// same phase are kept, for an expanded live-output view.
    pub fn recent_lines(&self, limit: usize) -> Vec<String> {
        let log = self
            .log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let skip = log.history.len().saturating_sub(limit);
        log.history.iter().skip(skip).cloned().collect()
    }

    /// How far the operation has got as a fraction from 0 to 1, as far as git's
    /// reported percentages tell; `None` before the first percentage arrives.
    ///
    /// Git reports each phase (`Receiving objects`, `Resolving deltas`, …) as
    /// its own 0–100% bar, so the phases are placed end to end in the order git
    /// runs them and the latest value per phase is used.
    pub fn fraction(&self) -> Option<f32> {
        let log = self
            .log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut overall: Option<f32> = None;
        for (_, line) in &log.lines {
            let Some(percent) = percent_of(line) else {
                continue;
            };
            let (start, end) = phase_span(line);
            let value = start + (end - start) * (f32::from(percent) / 100.0);
            overall = Some(match overall {
                Some(current) => current.max(value),
                None => value,
            });
        }
        overall.map(|fraction| fraction.clamp(0.0, 1.0))
    }

    /// Empties the log, for an operation started over after a dropped
    /// connection.
    pub fn clear(&self) {
        let mut log = self
            .log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        log.lines.clear();
        log.history.clear();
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
        log.history.push_back(line.clone());
        if log.history.len() > HISTORY_LINES {
            log.history.pop_front();
        }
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

/// The percentage a progress line reports, when it has one.
fn percent_of(line: &str) -> Option<u8> {
    let percent_pos = line.find('%')?;
    let before = &line[..percent_pos];
    let digits_start = before
        .as_bytes()
        .iter()
        .rposition(|byte| !byte.is_ascii_digit())
        .map_or(0, |index| index + 1);
    let digits = &before[digits_start..];
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u8>().ok().map(|percent| percent.min(100))
}

/// The share of the whole operation the phase a line reports covers, as a
/// `(start, end)` span from 0 to 1, following the order git runs the phases.
fn phase_span(line: &str) -> (f32, f32) {
    let lower = line.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);
    if has("receiving objects") {
        (0.10, 0.80)
    } else if has("resolving deltas") {
        (0.80, 0.90)
    } else if has("updating files") || has("checking out files") {
        (0.90, 1.0)
    } else if has("counting objects") || has("compressing objects") || has("enumerating objects") {
        (0.0, 0.10)
    } else {
        (0.0, 1.0)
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

/// Collects git's stderr while streaming its progress to a live sink.
///
/// Git ends every in-place progress update with `\r` (so the next one
/// overwrites it on a terminal); a clone of a large repository emits thousands
/// of them. Those updates go to `sink` for the live view but are left out of
/// the captured output, which keeps only newline-terminated lines with their
/// leading whitespace intact (pull-failure parsing reads the indentation of
/// git's file list). What reaches an error report is the command's actual
/// messages and errors, not its whole progress history.
pub(crate) struct StderrCapture {
    sink: NetworkProgress,
    line: Vec<u8>,
    pending_cr: bool,
    captured: Vec<u8>,
}

impl StderrCapture {
    pub(crate) fn new(sink: NetworkProgress) -> Self {
        Self {
            sink,
            line: Vec::new(),
            pending_cr: false,
            captured: Vec::new(),
        }
    }

    /// Feeds a chunk of stderr as it arrives.
    pub(crate) fn feed(&mut self, chunk: &[u8]) {
        for &byte in chunk {
            if self.pending_cr {
                if byte == b'\n' {
                    // CRLF ends an ordinary line, not a progress update.
                    self.finish_line();
                    self.pending_cr = false;
                    continue;
                }
                // The carriage return ended a progress update: report it to
                // the live view and drop it from the captured output.
                self.push_sink();
                self.line.clear();
                self.pending_cr = false;
            }
            match byte {
                b'\n' => self.finish_line(),
                b'\r' => self.pending_cr = true,
                _ => {
                    self.line.push(byte);
                    if self.line.len() >= MAX_LINE_BYTES {
                        self.push_sink();
                        self.line.clear();
                    }
                }
            }
        }
    }

    /// Returns the captured output once the stream has ended.
    pub(crate) fn finish(mut self) -> String {
        if self.pending_cr {
            self.push_sink();
            self.line.clear();
        } else if !self.line.is_empty() {
            self.push_sink();
            self.push_captured_line();
        }
        String::from_utf8_lossy(&self.captured).into_owned()
    }

    fn finish_line(&mut self) {
        let text = String::from_utf8_lossy(&self.line).into_owned();
        if let Some((progress, message)) = split_progress_then_message(&text) {
            self.sink.push(progress);
            self.sink.push(message);
            self.captured
                .extend_from_slice(trimmed_end(message.as_bytes()));
            self.captured.push(b'\n');
        } else {
            self.push_sink();
            self.push_captured_line();
            self.captured.push(b'\n');
        }
        self.line.clear();
    }

    fn push_captured_line(&mut self) {
        let line = trimmed_end(&self.line);
        self.captured.extend_from_slice(line);
    }

    fn push_sink(&self) {
        if self.line.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.line);
        self.sink.push(&text);
    }
}

/// `bytes` without trailing ASCII whitespace, keeping leading indentation.
fn trimmed_end(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(0, |index| index + 1);
    &bytes[..end]
}

/// Splits a progress update from an error message git appended without a line
/// break when the transfer failed mid-progress.
fn split_progress_then_message(line: &str) -> Option<(&str, &str)> {
    if !line.contains('%') {
        return None;
    }
    let mut split: Option<usize> = None;
    for marker in ["fetch-pack:", "fatal:", "error:", "warning:"] {
        let mut offset = 0;
        while let Some(position) = line[offset..].find(marker) {
            let index = offset + position;
            if index > 0 && !line.as_bytes()[index - 1].is_ascii_whitespace() {
                split = Some(split.map_or(index, |current| current.min(index)));
                break;
            }
            offset = index + marker.len();
        }
    }
    split.map(|index| (line[..index].trim_end(), &line[index..]))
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
    fn progress_updates_reach_the_sink_but_not_the_captured_output() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress.clone());
        capture.feed(
            b"Cloning into 'repo'...\nReceiving objects:  10%\rReceiving objects:  12%\rfatal: early EOF\nfatal: fetch-pack: invalid index-pack output\n",
        );
        assert_eq!(
            capture.finish(),
            "Cloning into 'repo'...\nfatal: early EOF\nfatal: fetch-pack: invalid index-pack output\n"
        );
        assert_eq!(
            progress.lines(),
            vec![
                "Cloning into 'repo'...",
                "Receiving objects:  12%",
                "fatal: early EOF",
                "fatal: fetch-pack: invalid index-pack output",
            ]
        );
    }

    #[test]
    fn an_error_appended_to_a_progress_line_is_split_off() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress.clone());
        capture.feed(
            b"Receiving objects:  99% (186341/186490), 250.12 MiB | 107.00 KiB/sfetch-pack: unexpected disconnect while reading sideband packet\nfatal: early EOF\n",
        );
        assert_eq!(
            capture.finish(),
            "fetch-pack: unexpected disconnect while reading sideband packet\nfatal: early EOF\n"
        );
        assert_eq!(
            progress.lines(),
            vec![
                "Receiving objects:  99% (186341/186490), 250.12 MiB | 107.00 KiB/s",
                "fetch-pack: unexpected disconnect while reading sideband packet",
                "fatal: early EOF",
            ]
        );
    }

    #[test]
    fn indented_lines_are_kept_for_pull_failure_parsing() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress);
        capture.feed(
            b"error: Your local changes to the following files would be overwritten by merge:\n\tfile one.txt  \n\tfile two.txt \nPlease commit your changes or stash them before you merge.\n",
        );
        let captured = capture.finish();
        assert!(captured.contains("\n\tfile one.txt\n\tfile two.txt\n"));
    }

    #[test]
    fn crlf_line_endings_are_kept_as_lines() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress.clone());
        capture.feed(b"Updating abc..def\r\nFast-forward\r\n");
        assert_eq!(capture.finish(), "Updating abc..def\nFast-forward\n");
        assert_eq!(progress.lines(), vec!["Updating abc..def", "Fast-forward"]);
    }

    #[test]
    fn a_trailing_progress_update_is_not_captured() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress.clone());
        capture.feed(b"Receiving objects:  45%\r");
        assert_eq!(capture.finish(), "");
        assert_eq!(progress.lines(), vec!["Receiving objects:  45%"]);
    }

    #[test]
    fn a_last_line_without_a_newline_is_kept() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress);
        capture.feed(b"Updating abc..def");
        assert_eq!(capture.finish(), "Updating abc..def");
    }

    #[test]
    fn a_completed_line_arriving_in_two_chunks_is_joined() {
        let progress = NetworkProgress::new();
        let mut capture = StderrCapture::new(progress.clone());
        capture.feed("héllo ".as_bytes());
        // A UTF-8 character may itself be split between reads.
        let bytes = "wörld\n".as_bytes();
        capture.feed(&bytes[..2]);
        capture.feed(&bytes[2..]);
        assert_eq!(capture.finish(), "héllo wörld\n");
        assert_eq!(progress.lines(), vec!["héllo wörld"]);
    }

    #[test]
    fn progress_is_debuggable() {
        let progress = NetworkProgress::new();
        progress.push("Receiving objects: 45%");
        assert!(format!("{progress:?}").contains("NetworkProgress"));
    }

    #[test]
    fn progress_fraction_follows_git_phases_in_order() {
        let progress = NetworkProgress::new();
        assert_eq!(progress.fraction(), None);
        progress.push("Cloning into 'repo'...");
        assert_eq!(progress.fraction(), None);
        progress.push("remote: Counting objects: 100% (10/10), done.");
        assert!((progress.fraction().unwrap() - 0.10).abs() < 1e-5);
        progress.push("Receiving objects:  50% (5/10)");
        assert!((progress.fraction().unwrap() - 0.45).abs() < 1e-5);
        progress.push("Receiving objects: 100% (10/10), done.");
        assert!((progress.fraction().unwrap() - 0.80).abs() < 1e-5);
        progress.push("Resolving deltas: 100% (5/5), done.");
        assert!((progress.fraction().unwrap() - 0.90).abs() < 1e-5);
        progress.push("Updating files: 100% (10/10), done.");
        assert!((progress.fraction().unwrap() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn clearing_forgets_an_earlier_attempt() {
        let progress = NetworkProgress::new();
        progress.push("Receiving objects:  99% (1/2)");
        assert!(progress.fraction().is_some());
        progress.clear();
        assert!(progress.lines().is_empty());
        assert!(progress.recent_lines(10).is_empty());
        assert_eq!(progress.fraction(), None);
    }

    #[test]
    fn recent_lines_keep_updates_for_the_expanded_output() {
        let progress = NetworkProgress::new();
        progress.push("Cloning into 'repo'...");
        progress.push("Receiving objects:  40%");
        progress.push("Receiving objects:  60%");
        assert_eq!(
            progress.lines(),
            vec!["Cloning into 'repo'...", "Receiving objects:  60%"]
        );
        assert_eq!(
            progress.recent_lines(2),
            vec!["Receiving objects:  40%", "Receiving objects:  60%"]
        );
        assert_eq!(
            progress.recent_lines(10),
            vec![
                "Cloning into 'repo'...",
                "Receiving objects:  40%",
                "Receiving objects:  60%",
            ]
        );
    }

    #[test]
    fn the_recent_history_is_bounded() {
        let progress = NetworkProgress::new();
        for index in 0..HISTORY_LINES + 10 {
            progress.push(&format!("update {index}"));
        }
        let history = progress.recent_lines(HISTORY_LINES * 2);
        assert_eq!(history.len(), HISTORY_LINES);
        assert!(history.first().is_some_and(|line| line.ends_with("10")));
        assert!(history.last().is_some_and(|line| line.ends_with("209")));
    }

    #[test]
    fn a_percentage_is_read_from_the_progress_line() {
        assert_eq!(percent_of("Receiving objects:  45% (45/100)"), Some(45));
        assert_eq!(percent_of("Resolving deltas: 100% (1/1), done."), Some(100));
        assert_eq!(percent_of("remote: Total 321 (delta 80)"), None);
        assert_eq!(percent_of("Cloning into 'repo'..."), None);
        assert_eq!(percent_of("Receiving objects: 150% (3/2)"), Some(100));
    }
}
