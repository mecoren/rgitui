//! Embeds the build channel (`release` / `dev`) as `RGITUI_CHANNEL`.
//!
//! Only the release pipeline produces a `release` binary: GitHub Actions sets
//! `GITHUB_ACTIONS=true`, and `RGITUI_RELEASE=1` is the manual escape hatch for
//! a release built by hand (the `script/bundle-*` installers set it). Everything
//! else — `cargo run`, `cargo build`, `cargo build --release` — is `dev`, which
//! keeps a locally built binary out of the installed app's data directories.
//! Defaulting to `dev` means a forgotten flag can never publish a binary that
//! writes into the wrong directory; the CI signal covers the pipeline itself.
//!
//! The channel lives in this crate because every path a user can see
//! (config dir, cache dir, keyring service) is resolved here; `build.rs` of the
//! `rgitui` binary cannot inject env vars into this crate's compilation.
fn main() {
    println!("cargo:rerun-if-env-changed=GITHUB_ACTIONS");
    println!("cargo:rerun-if-env-changed=RGITUI_RELEASE");
    let ci = std::env::var("GITHUB_ACTIONS")
        .map(|value| value == "true")
        .unwrap_or(false);
    let explicit = std::env::var("RGITUI_RELEASE")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    println!(
        "cargo:rustc-env=RGITUI_CHANNEL={}",
        if ci || explicit { "release" } else { "dev" }
    );
}
