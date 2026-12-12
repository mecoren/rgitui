//! App update checker.
//!
//! Checks the GitHub releases API on startup to see if a newer version is
//! available. Runs in the background, non-blocking, and is gated by:
//!
//! 1. `settings.auto_check_updates` — users can opt out entirely.
//! 2. `settings.last_update_check_at` — a 24 hour cooldown throttles API
//!    traffic across restarts so frequent launches don't spam GitHub.
//!
//! When a newer release is detected the workspace shows a persistent banner
//! with a clickable "Download" button rather than a transient toast, so the
//! user can still act on it after returning to the app.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as AnyhowContext;
use chrono::Utc;
use futures::AsyncReadExt;
use gpui::http_client::{AsyncBody, HttpClient, Method, Request};
use gpui::{AsyncApp, BorrowAppContext, Context, WeakEntity};
use semver::Version;

use crate::Workspace;

use super::UpdateNotification;

/// Current app version. Matches Cargo.toml at build time.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The repository URL declared in the workspace Cargo.toml. We parse
/// `owner/repo` out of it at runtime so there is one source of truth.
const REPOSITORY_URL: &str = env!("CARGO_PKG_REPOSITORY");

/// How long to wait between background update checks across restarts.
const UPDATE_CHECK_INTERVAL: chrono::Duration = chrono::Duration::hours(24);

/// Check for app updates in the background.
///
/// This spawns a background task that:
/// 1. Returns immediately if the user disabled update checks.
/// 2. Returns immediately if the last successful check was < 24h ago.
/// 3. Fetches the latest release from GitHub.
/// 4. Compares versions using full semver ordering (including pre-releases).
/// 5. Shows a persistent banner if an update is available.
pub fn check_for_updates(workspace: WeakEntity<Workspace>, cx: &mut Context<Workspace>) {
    // Read settings on the main thread before we jump to the background.
    let (enabled, last_check_at) = cx
        .try_global::<rgitui_settings::SettingsState>()
        .map(|state| {
            let settings = state.settings();
            (settings.auto_check_updates, settings.last_update_check_at)
        })
        .unwrap_or((true, None));

    if !enabled {
        log::debug!("Update check skipped: disabled in settings");
        return;
    }

    if let Some(last_check) = last_check_at {
        let elapsed = Utc::now().signed_duration_since(last_check);
        if elapsed < UPDATE_CHECK_INTERVAL {
            let hours_left = (UPDATE_CHECK_INTERVAL - elapsed).num_hours();
            log::debug!(
                "Update check skipped: last check was {} hours ago (next in ~{}h)",
                elapsed.num_hours(),
                hours_left
            );
            return;
        }
    }

    let Some(repo) = parse_github_repo(REPOSITORY_URL) else {
        log::debug!(
            "Update check skipped: could not parse GitHub repo from '{}'",
            REPOSITORY_URL
        );
        return;
    };

    let http_client = cx.http_client();

    cx.spawn(async move |_, cx: &mut AsyncApp| {
        // Small delay to let the app fully start up first.
        cx.background_executor().timer(Duration::from_secs(5)).await;

        let release_info = match fetch_latest_release(http_client, &repo).await {
            Ok(Some(info)) => info,
            Ok(None) => {
                log::debug!("Update check: no releases published yet");
                return;
            }
            Err(e) => {
                log::debug!("Update check failed: {}", e);
                return;
            }
        };

        // Record the successful check so we throttle subsequent restarts.
        cx.update(|cx| {
            if cx.try_global::<rgitui_settings::SettingsState>().is_some() {
                cx.update_global::<rgitui_settings::SettingsState, _>(|state, _| {
                    state.mark_update_check_completed();
                });
            }
        });

        let current = match Version::parse(APP_VERSION) {
            Ok(v) => v,
            Err(e) => {
                log::warn!(
                    "Update check aborted: current version '{}' is not valid semver: {}",
                    APP_VERSION,
                    e
                );
                return;
            }
        };

        let latest = match Version::parse(&release_info.version) {
            Ok(v) => v,
            Err(e) => {
                log::debug!(
                    "Update check: latest tag '{}' is not valid semver: {}",
                    release_info.version,
                    e
                );
                return;
            }
        };

        if latest <= current {
            log::debug!(
                "Update check: running {}, latest is {} — no update needed",
                current,
                latest
            );
            return;
        }

        log::info!(
            "Update available: rgitui {} is out (you have {})",
            latest,
            current
        );

        let notification = UpdateNotification {
            latest_version: latest.to_string(),
            current_version: current.to_string(),
            release_url: release_info
                .html_url
                .unwrap_or_else(|| format!("https://github.com/{}/releases/latest", repo)),
        };

        cx.update(|cx| {
            workspace
                .update(cx, |ws, cx| {
                    ws.set_update_notification(notification, cx);
                })
                .ok();
        });
    })
    .detach();
}

/// One downloadable file listed on a GitHub release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleaseAsset {
    pub(crate) name: String,
    pub(crate) url: String,
    /// Declared size in bytes, or 0 when GitHub did not report one.
    pub(crate) size: u64,
}

/// Release info extracted from GitHub's /releases/latest response.
pub(crate) struct ReleaseInfo {
    pub(crate) version: String,
    pub(crate) html_url: Option<String>,
    /// The installer for the running platform, when the release publishes one.
    pub(crate) asset: Option<ReleaseAsset>,
}

/// The `owner/repo` the update check asks about, taken from the crate's
/// `repository` field so there is one source of truth.
pub(crate) fn repository_slug() -> Option<String> {
    parse_github_repo(REPOSITORY_URL)
}

/// Parse `owner/repo` out of a Cargo `repository` URL. Accepts forms like:
///
/// * `https://github.com/owner/repo`
/// * `https://github.com/owner/repo.git`
/// * `https://github.com/owner/repo/` (trailing slash)
///
/// Returns `None` for anything that is not a github.com URL we recognise.
fn parse_github_repo(url: &str) -> Option<String> {
    let stripped = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let stripped = stripped.trim_end_matches('/');
    let stripped = stripped.strip_suffix(".git").unwrap_or(stripped);
    // Expect exactly owner/repo (two segments).
    let mut parts = stripped.splitn(3, '/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("{}/{}", owner, repo))
}

/// Fetch the latest release from GitHub using the GPUI HTTP client.
pub(crate) async fn fetch_latest_release(
    client: Arc<dyn HttpClient>,
    repo: &str,
) -> anyhow::Result<Option<ReleaseInfo>> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo);

    let request = Request::builder()
        .method(Method::GET)
        .uri(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("rgitui/{}", APP_VERSION))
        .body(AsyncBody::empty())
        .context("Failed to build GitHub API request")?;

    let mut response = client
        .send(request)
        .await
        .context("Failed to send request to GitHub API")?;

    // A repository with no releases answers 404 here. That is not a failed
    // check: there is simply no newer version to offer.
    if response.status().as_u16() == 404 {
        return Ok(None);
    }

    if !response.status().is_success() {
        anyhow::bail!("GitHub API returned status {}", response.status());
    }

    let mut body = Vec::new();
    response
        .body_mut()
        .read_to_end(&mut body)
        .await
        .context("Failed to read response body")?;

    let json: serde_json::Value =
        serde_json::from_slice(&body).context("Failed to parse GitHub response")?;

    let tag_name = json["tag_name"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("No tag_name in release response"))?;

    // Strip 'v' prefix if present (e.g., "v0.2.0" -> "0.2.0")
    let version = tag_name.strip_prefix('v').unwrap_or(tag_name).to_string();

    let html_url = json["html_url"].as_str().map(|s| s.to_string());
    let asset = select_release_asset(&json["assets"]);

    Ok(Some(ReleaseInfo {
        version,
        html_url,
        asset,
    }))
}

/// Asset-name suffix of the installer for the platform this build runs on.
///
/// The names come from the release pipeline: `rgitui-<version>-x86_64-windows-setup.exe`
/// (`release.yml`), `rgitui-<version>-<arch>-macos.dmg` (`script/bundle-mac.sh`),
/// and `rgitui-<version>-x86_64.AppImage` (`release.yml`).
pub(crate) fn platform_asset_suffix() -> Option<&'static str> {
    asset_suffix_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Platform-parameterised so every default build can be tested on one host.
fn asset_suffix_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("-windows-setup.exe"),
        ("macos", "aarch64") => Some("-aarch64-macos.dmg"),
        ("macos", "x86_64") => Some("-x86_64-macos.dmg"),
        ("linux", "x86_64") => Some("-x86_64.AppImage"),
        _ => None,
    }
}

/// Pick the first release asset that is an installer for this platform.
fn select_release_asset(assets: &serde_json::Value) -> Option<ReleaseAsset> {
    select_release_asset_with_suffix(assets, platform_asset_suffix()?)
}

fn select_release_asset_with_suffix(
    assets: &serde_json::Value,
    suffix: &str,
) -> Option<ReleaseAsset> {
    assets.as_array()?.iter().find_map(|asset| {
        let name = asset["name"].as_str()?;
        let url = asset["browser_download_url"].as_str()?;
        // The name becomes a file name under the update temp directory, and the
        // URL is handed to the downloader, so both are checked here where the
        // release data first enters the process.
        if !name.ends_with(suffix) || !is_safe_asset_name(name) || !url.starts_with("https://") {
            return None;
        }
        Some(ReleaseAsset {
            name: name.to_string(),
            url: url.to_string(),
            size: asset["size"].as_u64().unwrap_or(0),
        })
    })
}

/// A release asset name must be a plain file name: it is joined onto the update
/// temp directory, so separators, drive prefixes, and `..` must never get
/// through.
pub(crate) fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(Version::parse("0.2.0").unwrap() > Version::parse("0.1.0").unwrap());
        assert!(Version::parse("0.1.1").unwrap() > Version::parse("0.1.0").unwrap());
        assert!(Version::parse("1.0.0").unwrap() > Version::parse("0.9.9").unwrap());
        // Pre-releases are strictly less than their associated release.
        assert!(Version::parse("0.1.0-rc1").unwrap() < Version::parse("0.1.0").unwrap());
        // Pre-releases order within the same base.
        assert!(Version::parse("0.1.0-rc1").unwrap() < Version::parse("0.1.0-rc2").unwrap());
    }

    #[test]
    fn the_update_check_asks_this_forks_repository() {
        assert_eq!(repository_slug().as_deref(), Some("mecoren/rgitui"));
    }

    #[test]
    fn test_parse_github_repo_https() {
        assert_eq!(
            parse_github_repo("https://github.com/noahbclarkson/rgitui"),
            Some("noahbclarkson/rgitui".to_string())
        );
    }

    #[test]
    fn test_parse_github_repo_https_dotgit() {
        assert_eq!(
            parse_github_repo("https://github.com/noahbclarkson/rgitui.git"),
            Some("noahbclarkson/rgitui".to_string())
        );
    }

    #[test]
    fn test_parse_github_repo_https_trailing_slash() {
        assert_eq!(
            parse_github_repo("https://github.com/owner/repo/"),
            Some("owner/repo".to_string())
        );
    }

    #[test]
    fn test_parse_github_repo_ssh() {
        assert_eq!(
            parse_github_repo("git@github.com:owner/repo.git"),
            Some("owner/repo".to_string())
        );
    }

    #[test]
    fn test_parse_github_repo_rejects_subpath() {
        assert_eq!(
            parse_github_repo("https://github.com/owner/repo/tree/main"),
            None
        );
    }

    #[test]
    fn test_parse_github_repo_rejects_non_github() {
        assert_eq!(parse_github_repo("https://gitlab.com/owner/repo"), None);
    }

    #[test]
    fn test_parse_github_repo_rejects_missing_repo() {
        assert_eq!(parse_github_repo("https://github.com/owner"), None);
    }

    #[test]
    fn test_parse_github_repo_rejects_empty() {
        assert_eq!(parse_github_repo(""), None);
    }

    #[test]
    fn every_supported_platform_has_an_asset_suffix() {
        assert_eq!(
            asset_suffix_for("windows", "x86_64"),
            Some("-windows-setup.exe")
        );
        assert_eq!(
            asset_suffix_for("macos", "aarch64"),
            Some("-aarch64-macos.dmg")
        );
        assert_eq!(
            asset_suffix_for("macos", "x86_64"),
            Some("-x86_64-macos.dmg")
        );
        assert_eq!(
            asset_suffix_for("linux", "x86_64"),
            Some("-x86_64.AppImage")
        );
        // Anything the pipeline does not build must not be offered a download.
        assert_eq!(asset_suffix_for("linux", "aarch64"), None);
        assert_eq!(asset_suffix_for("freebsd", "x86_64"), None);
    }

    fn release_assets() -> serde_json::Value {
        serde_json::json!([
            {
                "name": "rgitui-1.2.3-x86_64-windows.zip",
                "browser_download_url": "https://example.invalid/rgitui-1.2.3-x86_64-windows.zip",
                "size": 10
            },
            {
                "name": "rgitui-1.2.3-x86_64-windows-setup.exe",
                "browser_download_url": "https://example.invalid/rgitui-1.2.3-x86_64-windows-setup.exe",
                "size": 4242
            },
            {
                "name": "rgitui-1.2.3-aarch64-macos.dmg",
                "browser_download_url": "https://example.invalid/rgitui-1.2.3-aarch64-macos.dmg",
                "size": 99
            }
        ])
    }

    #[test]
    fn the_installer_asset_is_selected_for_the_platform() {
        let assets = release_assets();
        let windows = select_release_asset_with_suffix(&assets, "-windows-setup.exe")
            .expect("windows installer");
        assert_eq!(windows.name, "rgitui-1.2.3-x86_64-windows-setup.exe");
        assert_eq!(
            windows.url,
            "https://example.invalid/rgitui-1.2.3-x86_64-windows-setup.exe"
        );
        assert_eq!(windows.size, 4242);

        // The `.zip` archive must not be mistaken for the installer.
        assert_eq!(
            select_release_asset_with_suffix(&assets, "-windows-setup.exe")
                .map(|asset| asset.name)
                .as_deref(),
            Some("rgitui-1.2.3-x86_64-windows-setup.exe")
        );

        let mac = select_release_asset_with_suffix(&assets, "-aarch64-macos.dmg")
            .expect("macos disk image");
        assert_eq!(mac.name, "rgitui-1.2.3-aarch64-macos.dmg");
    }

    #[test]
    fn a_release_without_the_platform_installer_offers_no_asset() {
        assert!(select_release_asset_with_suffix(&release_assets(), "-x86_64.AppImage").is_none());
        assert!(
            select_release_asset_with_suffix(&serde_json::json!([]), "-windows-setup.exe")
                .is_none()
        );
        assert!(
            select_release_asset_with_suffix(&serde_json::Value::Null, "-windows-setup.exe")
                .is_none()
        );
    }

    #[test]
    fn an_asset_with_an_unsafe_name_or_url_is_skipped() {
        let assets = serde_json::json!([
            {
                "name": "../evil-windows-setup.exe",
                "browser_download_url": "https://example.invalid/evil.exe",
                "size": 1
            },
            {
                "name": "rgitui-1.2.3-windows-setup.exe",
                "browser_download_url": "http://example.invalid/plain-http.exe",
                "size": 1
            }
        ]);
        assert!(select_release_asset_with_suffix(&assets, "-windows-setup.exe").is_none());
    }

    #[test]
    fn asset_names_must_be_plain_file_names() {
        assert!(is_safe_asset_name("rgitui-1.2.3-x86_64-windows-setup.exe"));
        assert!(is_safe_asset_name("rgitui_1.2.3.AppImage"));
        assert!(!is_safe_asset_name(""));
        assert!(!is_safe_asset_name("."));
        assert!(!is_safe_asset_name(".."));
        assert!(!is_safe_asset_name("C:evil.exe"));
        assert!(!is_safe_asset_name("a/b.exe"));
        assert!(!is_safe_asset_name("a\\b.exe"));
        assert!(!is_safe_asset_name("with space.exe"));
        assert!(!is_safe_asset_name(&"a".repeat(129)));
    }
}
