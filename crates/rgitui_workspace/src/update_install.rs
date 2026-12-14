//! Shared state and platform actions for downloading an update inside the app.
//!
//! The download task itself lives on [`crate::workspace::Workspace`] so it
//! survives the settings window closing. This module holds the phase both
//! surfaces render, the temp directory the installer is saved into, and the
//! platform-specific "install" / "open" steps.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Global, SharedString};
use rgitui_i18n::t;
use rgitui_theme::{StyledExt, ThemeColors};

/// Why a download did not become installable. Only the category is kept so the
/// page can translate it; the underlying error stays in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateFailure {
    Network,
    MissingAsset,
    Write,
    Incomplete,
}

impl UpdateFailure {
    pub(crate) fn message(self) -> SharedString {
        match self {
            Self::Network => t!("update.failure.network"),
            Self::MissingAsset => t!("update.failure.missing_asset"),
            Self::Write => t!("update.failure.write"),
            Self::Incomplete => t!("update.failure.incomplete"),
        }
    }
}

/// What the update area shows. The About page and the workspace banner render
/// the same value, so a download started in one place is visible in the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdatePhase {
    Idle,
    /// `percent` is `None` while the total size is not known yet.
    Downloading {
        percent: Option<u8>,
    },
    Ready {
        version: String,
        path: PathBuf,
    },
    Failed(UpdateFailure),
}

/// App-scoped carrier for [`UpdatePhase`]. Replacing it notifies every entity
/// observing it, which is how the two surfaces stay in step.
pub(crate) struct UpdateInstallState(pub(crate) UpdatePhase);

impl Global for UpdateInstallState {}

/// The current phase, or `Idle` before any download has started.
pub(crate) fn phase(cx: &App) -> UpdatePhase {
    cx.try_global::<UpdateInstallState>()
        .map(|state| state.0.clone())
        .unwrap_or(UpdatePhase::Idle)
}

pub(crate) fn set_phase(cx: &mut App, next: UpdatePhase) {
    cx.set_global(UpdateInstallState(next));
}

/// Directory the installer is downloaded into, cleaned on the next start.
pub(crate) fn update_temp_dir() -> PathBuf {
    std::env::temp_dir().join("rgitui-update")
}

/// Remove installers left behind by an earlier session. Best effort: a scanner
/// may still hold the file, and the next start tries again.
pub(crate) fn cleanup_temp_dir() {
    let dir = update_temp_dir();
    if !dir.exists() {
        return;
    }
    if let Err(error) = std::fs::remove_dir_all(&dir) {
        log::debug!(
            "update: could not clean {} ({error}); retrying next start",
            dir.display()
        );
    }
}

/// Progress in whole percent, or `None` while the total size is unknown.
pub(crate) fn percent(downloaded: u64, total: u64) -> Option<u8> {
    if total == 0 {
        return None;
    }
    Some((downloaded.saturating_mul(100) / total).min(100) as u8)
}

/// Flags for the Inno Setup installer (`crates/rgitui/resources/windows/rgitui.iss`):
/// install without a wizard, close any other running copy through Restart
/// Manager, and ask the script to start the new build once the files are in
/// place.
///
/// `/RESTARTAPPLICATIONS` is deliberately not used: it only restarts the
/// applications Setup closed itself, and this app exits before Setup starts, so
/// there is nothing for it to restart. The script reads `/RESTARTAPP=1` and
/// launches `{app}\rgitui.exe` from its `[Run]` section instead.
#[cfg(target_os = "windows")]
pub(crate) fn installer_arguments() -> [&'static str; 3] {
    ["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPP=1"]
}

/// Start the downloaded installer. The caller quits afterwards so the installer
/// can replace the running executable.
#[cfg(target_os = "windows")]
pub(crate) fn launch_installer(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("installer not found: {}", path.display()));
    }
    std::process::Command::new(path)
        .args(installer_arguments())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not start installer: {error}"))
}

/// Hand the downloaded file to the desktop's default handler: a DMG is mounted,
/// an AppImage goes to the file manager's opinion of it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn open_artifact(path: &Path) {
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&path).spawn();
        #[cfg(target_os = "linux")]
        let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
    });
}

/// Windows builds install instead of opening the file; the secondary button
/// still reveals it, so this stays a folder reveal there.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn open_artifact(path: &Path) {
    reveal_artifact(path);
}

/// Show the downloaded file in the system file manager.
pub(crate) fn reveal_artifact(path: &Path) {
    let directory = path.parent().unwrap_or(path);
    crate::workspace::open_file_explorer(directory);
}

/// A 4px progress track with an accent fill. `percent` of `None` draws the
/// track only; the surrounding label carries the "downloading" state.
pub(crate) fn progress_bar(colors: &ThemeColors, percent: Option<u8>) -> AnyElement {
    let fill = percent.unwrap_or(0).min(100) as f32 / 100.;
    div()
        .h(px(4.))
        .w_full()
        .rounded_small()
        .overflow_hidden()
        .bg(colors.border_variant)
        .child(
            div()
                .h_full()
                .w(gpui::relative(fill))
                .rounded_small()
                .bg(colors.accent),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_rounds_down_and_stops_at_a_hundred() {
        assert_eq!(percent(0, 100), Some(0));
        assert_eq!(percent(1, 100), Some(1));
        assert_eq!(percent(99, 100), Some(99));
        assert_eq!(percent(100, 100), Some(100));
        // A server that reports a smaller total than the body must not overflow.
        assert_eq!(percent(120, 100), Some(100));
    }

    #[test]
    fn an_unknown_total_has_no_percent() {
        assert_eq!(percent(0, 0), None);
        assert_eq!(percent(4096, 0), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_installer_is_asked_to_start_the_new_build() {
        assert_eq!(
            installer_arguments(),
            ["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPP=1"]
        );
    }
}
