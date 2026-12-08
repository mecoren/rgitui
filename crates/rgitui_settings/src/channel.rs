//! Build channel of the running binary.
//!
//! Two channels exist because a locally built binary must not adopt the data
//! directories of an installed release:
//!
//! - `release` — built on GitHub Actions (any CI build, including the tag
//!   release pipeline) or with `RGITUI_RELEASE=1`; config and cache under
//!   `cn.wait.rgitui`, keyring service `rgitui`.
//! - `dev` — every other build, `cargo build --release` included; config and
//!   cache under `cn.wait.rgitui.dev`, keyring service `rgitui.dev`.
//!
//! The channel is decided at compile time by this crate's `build.rs` and
//! embedded as `RGITUI_CHANNEL`. `debug_assertions` is deliberately not used
//! as the signal: a local `--release` build is still a dev build, and running
//! it must not touch the real settings and history.

/// True when this binary was produced by the release pipeline.
pub fn is_release() -> bool {
    matches!(option_env!("RGITUI_CHANNEL"), Some("release"))
}

/// Channel name for log lines.
pub fn name() -> &'static str {
    if is_release() {
        "release"
    } else {
        "dev"
    }
}

/// Product name used for window titles, so an installed release and a locally
/// built binary running side by side are told apart in the taskbar. Nothing
/// matches on this string; the installers and desktop files keep the plain
/// `rgitui` name.
pub fn display_name() -> &'static str {
    if is_release() {
        "rgitui"
    } else {
        "rgitui (dev)"
    }
}

/// Name of the per-channel directory both `config_dir` and `cache_dir` hang
/// under, mirroring clippi's `cn.wait.clippi(.dev)` split.
pub fn app_dir_name() -> &'static str {
    if is_release() {
        "cn.wait.rgitui"
    } else {
        "cn.wait.rgitui.dev"
    }
}

/// Name of the keyring service that holds API tokens.
///
/// Separated per channel so a dev build cannot read or overwrite the release
/// build's stored tokens (and vice versa).
pub fn keyring_service() -> &'static str {
    if is_release() {
        "rgitui"
    } else {
        "rgitui.dev"
    }
}
