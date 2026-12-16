//! URL-prefix proxy rewriting for cloned GitHub repositories.
//!
//! Proxies such as `gh-proxy.com` accept a GitHub URL appended to their own
//! base URL (`https://gh-proxy.com/https://github.com/owner/repo.git`). The
//! rewriting happens only for the clone command's source URL; nothing is
//! written to git's configuration, so the user's own terminal is unaffected.

use rgitui_settings::normalize_clone_proxy_prefix;

use super::auth::ssh_to_https;

/// One `git clone` invocation in the clone attempt sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloneAttempt {
    pub url: String,
    pub via_proxy: bool,
}

/// Why the clone loop should try another URL after a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CloneRetry {
    /// The proxy attempt failed; the next attempt uses the original URL.
    ProxyFailed(CloneAttempt),
    /// A direct transfer was interrupted; retry once directly (over HTTPS for
    /// an SSH origin).
    TransportInterrupted(CloneAttempt),
}

/// The URL to clone when `url` is a public GitHub address that can be served
/// through `prefix`, or `None` when the URL should be cloned directly.
///
/// Only `https://github.com/...`, `git@github.com:...` and
/// `ssh://git@github.com/...` are rewritten to the HTTPS form behind the
/// prefix. URLs for other hosts, URLs with credentials in them, and URLs that
/// already point at a proxy are left alone.
pub(crate) fn proxied_github_url(url: &str, prefix: &str) -> Option<String> {
    let prefix = normalize_clone_proxy_prefix(prefix)?;
    let https_url = github_https_url(url)?;
    Some(format!("{prefix}{https_url}"))
}

fn github_https_url(url: &str) -> Option<String> {
    let rest = strip_prefix_ascii_case(url, "https://github.com/")
        .or_else(|| strip_prefix_ascii_case(url, "git@github.com:"))
        .or_else(|| strip_prefix_ascii_case(url, "ssh://git@github.com/"))?;
    if rest.is_empty()
        || rest.starts_with('/')
        || rest
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
    {
        return None;
    }
    Some(format!("https://github.com/{rest}"))
}

fn strip_prefix_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// The ordered attempts a clone makes: a proxied attempt first when one
/// applies, then the original URL directly, then the existing one-time
/// transport retry on the direct route.
#[derive(Debug, Clone)]
pub(crate) struct CloneAttemptPlan {
    original_url: String,
    current: CloneAttempt,
    direct_retry_used: bool,
}

impl CloneAttemptPlan {
    pub(crate) fn new(original_url: &str, proxy_prefix: Option<&str>) -> Self {
        let current = match proxy_prefix.and_then(|prefix| proxied_github_url(original_url, prefix))
        {
            Some(url) => CloneAttempt {
                url,
                via_proxy: true,
            },
            None => CloneAttempt {
                url: original_url.to_string(),
                via_proxy: false,
            },
        };
        Self {
            original_url: original_url.to_string(),
            current,
            direct_retry_used: false,
        }
    }

    pub(crate) fn current(&self) -> &CloneAttempt {
        &self.current
    }

    /// Decide the next attempt after a failed one. `resettable` is whether the
    /// destination can be cleaned for another try; `transport_interrupted` is
    /// whether the failure looked like a dropped transfer.
    pub(crate) fn after_failure(
        &mut self,
        resettable: bool,
        transport_interrupted: bool,
    ) -> Option<CloneRetry> {
        if !resettable {
            return None;
        }
        if self.current.via_proxy {
            let next = CloneAttempt {
                url: self.original_url.clone(),
                via_proxy: false,
            };
            self.current = next.clone();
            return Some(CloneRetry::ProxyFailed(next));
        }
        if self.direct_retry_used || !transport_interrupted {
            return None;
        }
        self.direct_retry_used = true;
        let url = ssh_to_https(&self.original_url).unwrap_or_else(|| self.original_url.clone());
        let next = CloneAttempt {
            url,
            via_proxy: false,
        };
        self.current = next.clone();
        Some(CloneRetry::TransportInterrupted(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GH_PROXY: &str = "https://gh-proxy.com/";

    #[test]
    fn proxies_github_https_and_ssh_urls() {
        let expected = "https://gh-proxy.com/https://github.com/owner/repo.git";
        assert_eq!(
            proxied_github_url("https://github.com/owner/repo.git", GH_PROXY).as_deref(),
            Some(expected)
        );
        assert_eq!(
            proxied_github_url("https://github.com/owner/repo", GH_PROXY).as_deref(),
            Some("https://gh-proxy.com/https://github.com/owner/repo")
        );
        assert_eq!(
            proxied_github_url("git@github.com:owner/repo.git", GH_PROXY).as_deref(),
            Some(expected)
        );
        assert_eq!(
            proxied_github_url("ssh://git@github.com/owner/repo.git", GH_PROXY).as_deref(),
            Some(expected)
        );
        assert_eq!(
            proxied_github_url("HTTPS://GITHUB.COM/Owner/Repo.git", GH_PROXY).as_deref(),
            Some("https://gh-proxy.com/https://github.com/Owner/Repo.git")
        );
    }

    #[test]
    fn normalises_a_missing_trailing_slash_on_the_prefix() {
        assert_eq!(
            proxied_github_url(
                "https://github.com/owner/repo.git",
                "https://mirror.example/base"
            )
            .as_deref(),
            Some("https://mirror.example/base/https://github.com/owner/repo.git")
        );
    }

    #[test]
    fn leaves_non_github_and_credentialed_urls_alone() {
        for url in [
            "https://gitlab.com/owner/repo.git",
            "https://github.com.evil/owner/repo.git",
            "https://user@github.com/owner/repo.git",
            "https://user:token@github.com/owner/repo.git",
            "https://github.com:443/owner/repo.git",
            "https://x.com/https://github.com/owner/repo.git",
            "git@gitlab.com:owner/repo.git",
            "git@github.com.evil:owner/repo.git",
            "https://gh-proxy.com/https://github.com/owner/repo.git",
            "",
            "https://github.com/",
            "https://github.com/owner/repo with space",
        ] {
            assert_eq!(proxied_github_url(url, GH_PROXY), None, "{url}");
        }
    }

    #[test]
    fn an_invalid_proxy_prefix_does_not_rewrite_the_url() {
        for prefix in ["", "gh-proxy.com", "ftp://gh-proxy.com/", "https://"] {
            assert_eq!(
                proxied_github_url("https://github.com/owner/repo.git", prefix),
                None,
                "{prefix}"
            );
        }
    }

    #[test]
    fn an_enabled_proxy_is_tried_before_the_original_url() {
        let mut plan = CloneAttemptPlan::new("https://github.com/owner/repo.git", Some(GH_PROXY));
        assert!(plan.current().via_proxy);
        assert_eq!(
            plan.current().url,
            "https://gh-proxy.com/https://github.com/owner/repo.git"
        );

        let Some(CloneRetry::ProxyFailed(next)) = plan.after_failure(true, false) else {
            panic!("expected proxy fallback");
        };
        assert!(!next.via_proxy);
        assert_eq!(next.url, "https://github.com/owner/repo.git");
        assert_eq!(plan.current(), &next);
    }

    #[test]
    fn after_a_proxy_failure_the_direct_route_keeps_its_one_transport_retry() {
        let mut plan = CloneAttemptPlan::new("git@github.com:owner/repo.git", Some(GH_PROXY));
        assert_eq!(
            plan.current().url,
            "https://gh-proxy.com/https://github.com/owner/repo.git"
        );
        let Some(CloneRetry::ProxyFailed(direct)) = plan.after_failure(true, true) else {
            panic!("expected proxy fallback");
        };
        assert_eq!(direct.url, "git@github.com:owner/repo.git");

        let Some(CloneRetry::TransportInterrupted(retry)) = plan.after_failure(true, true) else {
            panic!("expected transport retry");
        };
        assert_eq!(retry.url, "https://github.com/owner/repo.git");
        assert!(!retry.via_proxy);
        assert!(plan.after_failure(true, true).is_none());
    }

    #[test]
    fn an_https_direct_route_retries_the_same_url_once() {
        let mut plan = CloneAttemptPlan::new("https://github.com/owner/repo.git", None);
        assert_eq!(plan.current().url, "https://github.com/owner/repo.git");
        assert!(!plan.current().via_proxy);
        assert!(plan.after_failure(true, false).is_none());

        let Some(CloneRetry::TransportInterrupted(retry)) = plan.after_failure(true, true) else {
            panic!("expected transport retry");
        };
        assert_eq!(retry.url, "https://github.com/owner/repo.git");
        assert!(plan.after_failure(true, true).is_none());
    }

    #[test]
    fn no_retry_happens_when_the_destination_cannot_be_reset() {
        let mut plan = CloneAttemptPlan::new("https://github.com/owner/repo.git", Some(GH_PROXY));
        assert!(plan.after_failure(false, true).is_none());
        assert!(plan.current().via_proxy);
    }

    #[test]
    fn a_disabled_or_ineligible_proxy_starts_with_the_original_url() {
        for (url, prefix) in [
            ("https://github.com/owner/repo.git", None),
            ("https://gitlab.com/owner/repo.git", Some(GH_PROXY)),
        ] {
            let plan = CloneAttemptPlan::new(url, prefix);
            assert_eq!(plan.current().url, url);
            assert!(!plan.current().via_proxy);
        }
    }
}
