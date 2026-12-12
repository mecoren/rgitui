//! In-app download of the update installer and the hand-off to it.
//!
//! The task runs on the workspace entity rather than the settings window: the
//! settings window is a separate OS window, so a download owned by it would be
//! dropped the moment the user closed the window, leaving the banner stuck on a
//! phase nothing updates any more.

use std::io::Write as _;
use std::sync::Arc;

use futures::AsyncReadExt;
use gpui::{AsyncApp, Context};
use http_client::http::header::CONTENT_LENGTH;
use http_client::{AsyncBody, HttpClient};

use super::update_checker;
use super::Workspace;
use crate::update_install::{self, UpdateFailure, UpdatePhase};

/// Bytes per streamed chunk. Larger chunks mean fewer wakes for the progress
/// update; smaller ones keep the buffer cheap and the bar responsive.
const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;

impl Workspace {
    /// Download the latest release's installer for this platform.
    ///
    /// The release is resolved again here instead of reusing the notification:
    /// a click can come long after the check ran, and the asset address must
    /// belong to the version the page is offering.
    pub(crate) fn start_update_download(&mut self, cx: &mut Context<Self>) {
        if matches!(update_install::phase(cx), UpdatePhase::Downloading { .. }) {
            return;
        }

        let Some(repo) = update_checker::repository_slug() else {
            update_install::set_phase(cx, UpdatePhase::Failed(UpdateFailure::MissingAsset));
            cx.notify();
            return;
        };

        update_install::set_phase(cx, UpdatePhase::Downloading { percent: None });
        cx.notify();

        let client = cx.http_client();
        cx.spawn(async move |_, cx: &mut AsyncApp| {
            let phase = download_latest(client, &repo, cx).await;
            cx.update(|cx| update_install::set_phase(cx, phase));
        })
        .detach();
    }

    /// Start the downloaded installer and exit so it can replace the running
    /// executable. Other platforms have no installer to run, so they hand the
    /// file to the desktop and keep the app open.
    pub(crate) fn install_update_and_restart(&mut self, cx: &mut Context<Self>) {
        let UpdatePhase::Ready { path, .. } = update_install::phase(cx) else {
            return;
        };

        #[cfg(target_os = "windows")]
        match update_install::launch_installer(&path) {
            Ok(()) => cx.quit(),
            Err(error) => {
                log::error!("update: {error}");
                update_install::set_phase(cx, UpdatePhase::Failed(UpdateFailure::Write));
                cx.notify();
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = cx;
            update_install::open_artifact(&path);
        }
    }
}

/// Resolve the latest release, download its installer, and report the phase the
/// UI should end on. Every failure is mapped to a category the page translates.
async fn download_latest(
    client: Arc<dyn HttpClient>,
    repo: &str,
    cx: &mut AsyncApp,
) -> UpdatePhase {
    let release = match update_checker::fetch_latest_release(client.clone(), repo).await {
        Ok(Some(release)) => release,
        Ok(None) => return UpdatePhase::Failed(UpdateFailure::MissingAsset),
        Err(error) => {
            log::debug!("update download: could not resolve the release: {error}");
            return UpdatePhase::Failed(UpdateFailure::Network);
        }
    };

    let Some(asset) = release.asset else {
        return UpdatePhase::Failed(UpdateFailure::MissingAsset);
    };

    download_asset(client, &asset, &release.version, cx).await
}

async fn download_asset(
    client: Arc<dyn HttpClient>,
    asset: &update_checker::ReleaseAsset,
    version: &str,
    cx: &mut AsyncApp,
) -> UpdatePhase {
    let directory = update_install::update_temp_dir();
    // A previous attempt's file must not be mistaken for this one, and the
    // retry may be for a different version.
    let _ = std::fs::remove_dir_all(&directory);
    if let Err(error) = std::fs::create_dir_all(&directory) {
        log::debug!(
            "update download: cannot create {}: {error}",
            directory.display()
        );
        return UpdatePhase::Failed(UpdateFailure::Write);
    }
    let path = directory.join(&asset.name);

    let mut response = match client.get(&asset.url, AsyncBody::empty(), true).await {
        Ok(response) => response,
        Err(error) => {
            log::debug!("update download: request failed: {error}");
            return UpdatePhase::Failed(UpdateFailure::Network);
        }
    };
    if !response.status().is_success() {
        log::debug!("update download: GitHub returned {}", response.status());
        return UpdatePhase::Failed(UpdateFailure::Network);
    }

    let total = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(asset.size);

    let mut file = match std::fs::File::create(&path) {
        Ok(file) => file,
        Err(error) => {
            log::debug!("update download: cannot create {}: {error}", path.display());
            return UpdatePhase::Failed(UpdateFailure::Write);
        }
    };

    let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
    let mut downloaded = 0u64;
    let mut last_percent: Option<u8> = None;
    loop {
        let read = match response.body_mut().read(&mut buffer).await {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                log::debug!("update download: read failed: {error}");
                let _ = std::fs::remove_file(&path);
                return UpdatePhase::Failed(UpdateFailure::Network);
            }
        };
        if let Err(error) = file.write_all(&buffer[..read]) {
            log::debug!("update download: write failed: {error}");
            let _ = std::fs::remove_file(&path);
            return UpdatePhase::Failed(UpdateFailure::Write);
        }
        downloaded += read as u64;

        // Only a whole-percent change is worth a repaint.
        let percent = update_install::percent(downloaded, total);
        if percent != last_percent {
            last_percent = percent;
            cx.update(|cx| update_install::set_phase(cx, UpdatePhase::Downloading { percent }));
        }
    }

    if let Err(error) = file.sync_all() {
        log::debug!("update download: cannot flush {}: {error}", path.display());
        let _ = std::fs::remove_file(&path);
        return UpdatePhase::Failed(UpdateFailure::Write);
    }
    drop(file);

    if total > 0 && downloaded != total {
        log::debug!("update download: expected {total} bytes, received {downloaded}");
        let _ = std::fs::remove_file(&path);
        return UpdatePhase::Failed(UpdateFailure::Incomplete);
    }

    log::info!("update download: {} ready at {}", version, path.display());
    UpdatePhase::Ready {
        version: version.to_string(),
        path,
    }
}
