//! The About page: what this build is, a manual update check, and the
//! release notes bundled from `CHANGELOG.md`.
//!
//! The changelog is compiled in rather than fetched: the page has to work
//! offline, and the file that ships the release notes to GitHub is the same
//! one the binary carries. The parser below is deliberately small — it knows
//! the two shapes `CHANGELOG.md` uses (`## [version] - date` sections with
//! `### Category` groups of wrapped `- ` bullets) and ignores everything
//! else.

use gpui::prelude::*;
use gpui::{
    div, img, px, AnyElement, ClickEvent, Context, ElementId, FontWeight, ObjectFit, SharedString,
    Task,
};
use rgitui_i18n::{t, tp};
use rgitui_theme::{ActiveTheme, Color, StyledExt};
use rgitui_ui::{
    Button, ButtonSize, ButtonStyle, Icon, IconName, IconSize, Label, LabelRole, LabelSize,
};
use semver::Version;

use super::view::SettingsView;
use crate::update_install::{self, UpdatePhase};
use crate::workspace::update_checker::{self, APP_VERSION};
use crate::{SettingsWindowAction, SettingsWindowActionGlobal};

/// The release notes the binary ships with. `release.yml` reads `CHANGELOG.md`
/// for the GitHub Release body; the Chinese file is the in-app translation, so
/// the two are updated together.
const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");
const CHANGELOG_ZH_CN: &str = include_str!("../../../../CHANGELOG.zh-CN.md");

/// The project URL, shown as a link on the page. Taken from the crate
/// metadata so it cannot drift from what the update checker asks.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// One released version, in file order (newest first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChangelogRelease {
    version: String,
    date: String,
    summary: Option<String>,
    groups: Vec<ChangelogGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChangelogGroup {
    heading: String,
    entries: Vec<String>,
}

impl ChangelogRelease {
    fn entry_count(&self) -> usize {
        self.groups.iter().map(|group| group.entries.len()).sum()
    }

    fn preview(&self) -> Option<String> {
        self.summary
            .as_deref()
            .and_then(|summary| summary.lines().find(|line| !line.trim().is_empty()))
            .map(str::to_string)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    NoReleases,
    Available { version: String, url: String },
    Failed,
}

/// State owned by the About page. Both language editions are parsed once when
/// the settings view is built; the active language only selects one of them.
pub(super) struct AboutState {
    releases_en: Vec<ChangelogRelease>,
    releases_zh: Vec<ChangelogRelease>,
    /// Expanded version, by number rather than position, so switching the
    /// language keeps the same release open.
    expanded: Option<String>,
    update: UpdateState,
    /// Monotonic id for the in-flight check, so a result for an older request
    /// cannot overwrite a newer one.
    generation: u64,
    task: Option<Task<()>>,
}

impl AboutState {
    pub(super) fn new() -> Self {
        let releases_en = parse_changelog(CHANGELOG);
        let releases_zh = parse_changelog(CHANGELOG_ZH_CN);
        Self {
            expanded: releases_en.first().map(|release| release.version.clone()),
            releases_en,
            releases_zh,
            update: UpdateState::Idle,
            generation: 0,
            task: None,
        }
    }

    /// Where to send the user when this platform has no installer: the release
    /// the check found, or the repository's latest release page.
    fn release_page_url(&self) -> Option<String> {
        match &self.update {
            UpdateState::Available { url, .. } => Some(url.clone()),
            _ => update_checker::repository_slug()
                .map(|repo| format!("https://github.com/{repo}/releases/latest")),
        }
    }

    /// The edition for the interface language. Only Simplified Chinese has a
    /// translated edition; every other language reads the English one.
    fn releases_for(&self, locale: &str) -> &[ChangelogRelease] {
        if locale.starts_with("zh") {
            &self.releases_zh
        } else {
            &self.releases_en
        }
    }
}

impl SettingsView {
    /// Ask GitHub for the latest release and report the answer on the page.
    /// The answer stays on the page rather than becoming the workspace's
    /// update banner: a manual check is a reply to the button, not a
    /// background notification.
    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.about.update == UpdateState::Checking {
            return;
        }

        // A failed download would otherwise keep covering the answer to the
        // check the user just asked for.
        if matches!(update_install::phase(cx), UpdatePhase::Failed(_)) {
            update_install::set_phase(cx, UpdatePhase::Idle);
        }

        let Some(repo) = update_checker::repository_slug() else {
            self.about.update = UpdateState::Failed;
            cx.notify();
            return;
        };

        self.about.generation = self.about.generation.wrapping_add(1);
        let generation = self.about.generation;
        self.about.update = UpdateState::Checking;
        cx.notify();

        let client = cx.http_client();
        self.about.task = Some(cx.spawn(async move |this, cx| {
            let result = update_checker::fetch_latest_release(client, &repo).await;

            this.update(cx, |this, cx| {
                if this.about.generation != generation {
                    return;
                }
                this.about.update = match result {
                    Ok(Some(release)) => resolve_update(release, &repo),
                    Ok(None) => UpdateState::NoReleases,
                    Err(error) => {
                        log::debug!("about: update check failed: {error}");
                        UpdateState::Failed
                    }
                };
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn render_about_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let mut section = div().v_flex().w_full().gap(px(16.));

        section = section.child(self.render_about_identity(cx));
        section = section.child(self.render_about_update(cx));
        section = section.child(self.render_about_changelog(cx, &colors));

        section
    }

    fn render_about_identity(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();

        let channel = if rgitui_settings::channel::is_release() {
            t!("settings.about.channel.release")
        } else {
            t!("settings.about.channel.dev")
        };

        let repository = div()
            .id("about-repository-link")
            .cursor_pointer()
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.open_url(REPOSITORY)))
            .child(
                Label::new(REPOSITORY.trim_start_matches("https://"))
                    .body()
                    .color(Color::Accent),
            );

        let mut card = Self::setting_card(cx).gap(px(0.));
        card = card
            .child(
                div()
                    .v_flex()
                    .w_full()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(12.))
                    .pb(px(14.))
                    .child(
                        img("icons/app-icon.png")
                            .w(rgitui_theme::rems_from_px(72.))
                            .h(rgitui_theme::rems_from_px(72.))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(Label::new("rgitui").role(LabelRole::Heading))
                    .child(
                        Label::new(t!("settings.about.tagline"))
                            .caption()
                            .color(Color::Muted),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .px(px(8.))
                            .py(px(2.))
                            .rounded_small()
                            .bg(colors.editor_background)
                            .border_1()
                            .border_color(colors.border_variant)
                            .child(
                                Label::new(t!(
                                    "settings.about.version_badge",
                                    version = APP_VERSION
                                ))
                                .caption()
                                .color(Color::Muted),
                            ),
                    ),
            )
            .child(Self::section_divider(cx))
            .child(Self::about_info_row(
                t!("settings.about.info.app_name"),
                Label::new("rgitui").body().into_any_element(),
            ))
            .child(Self::section_divider(cx))
            .child(Self::about_info_row(
                t!("settings.about.info.version"),
                Label::new(APP_VERSION).body().into_any_element(),
            ))
            .child(Self::section_divider(cx))
            .child(Self::about_info_row(
                t!("settings.about.info.channel"),
                Label::new(channel).body().into_any_element(),
            ))
            .child(Self::section_divider(cx))
            .child(Self::about_info_row(
                t!("settings.about.info.stack"),
                Label::new("Rust + GPUI").body().into_any_element(),
            ))
            .child(Self::section_divider(cx))
            .child(Self::about_info_row(
                t!("settings.about.info.repository"),
                repository.into_any_element(),
            ))
            .child(Self::section_divider(cx))
            .child(Self::about_info_row(
                t!("settings.about.info.license"),
                Label::new("MIT").body().into_any_element(),
            ));

        card
    }

    fn render_about_update(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let checking = self.about.update == UpdateState::Checking;
        let phase = update_install::phase(cx);
        let downloading = matches!(&phase, UpdatePhase::Downloading { .. });
        let colors = cx.colors().clone();

        let mut card = Self::setting_card(cx);
        card = card
            .child(Self::setting_label(
                t!("settings.about.update.title"),
                t!("settings.about.update.description"),
            ))
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        Label::new(t!("settings.about.update.current", version = APP_VERSION))
                            .caption()
                            .color(Color::Muted),
                    )
                    .child(
                        Button::new("about-check-updates", t!("settings.about.update.check"))
                            .style(ButtonStyle::Outlined)
                            .size(ButtonSize::Compact)
                            .disabled(checking || downloading)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.check_for_updates(cx)
                            })),
                    ),
            );

        // The download belongs to the workspace, not this page, so a phase that
        // is in flight or finished takes precedence over the local check result.
        card = match phase {
            UpdatePhase::Idle => match &self.about.update {
                UpdateState::Idle => card,
                UpdateState::Checking => card.child(
                    Label::new(t!("settings.about.update.checking"))
                        .caption()
                        .color(Color::Muted),
                ),
                UpdateState::UpToDate => card.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Icon::new(IconName::CheckCircle)
                                .size(IconSize::Small)
                                .color(Color::Success),
                        )
                        .child(
                            Label::new(t!("settings.about.update.up_to_date"))
                                .caption()
                                .color(Color::Muted),
                        ),
                ),
                UpdateState::NoReleases => card.child(
                    Label::new(t!("settings.about.update.no_releases"))
                        .caption()
                        .color(Color::Muted),
                ),
                UpdateState::Available { version, .. } => card.child(
                    div()
                        .h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            Label::new(t!(
                                "settings.about.update.available",
                                version = version.clone()
                            ))
                            .caption(),
                        )
                        .child(
                            Button::new(
                                "about-download-update",
                                t!("settings.about.update.download"),
                            )
                            .style(ButtonStyle::Primary)
                            .size(ButtonSize::Compact)
                            .on_click(|_, _, app| {
                                SettingsWindowActionGlobal::try_send(
                                    app,
                                    SettingsWindowAction::StartUpdateDownload,
                                );
                            }),
                        ),
                ),
                UpdateState::Failed => card.child(
                    Label::new(t!("settings.about.update.failed"))
                        .caption()
                        .color(Color::Error),
                ),
            },
            UpdatePhase::Downloading { percent } => {
                let label = match percent {
                    Some(percent) => t!(
                        "settings.about.update.downloading",
                        percent = percent.to_string()
                    ),
                    None => t!("update.downloading_unknown"),
                };
                card.child(
                    div()
                        .v_flex()
                        .w_full()
                        .gap(px(8.))
                        .py(px(2.))
                        .child(Label::new(label).caption().color(Color::Muted))
                        .child(update_install::progress_bar(&colors, percent)),
                )
            }
            UpdatePhase::Ready { version, path } => {
                let mut actions = div().h_flex().items_center().gap(px(8.));
                let reveal_path = path.clone();
                actions = actions.child(
                    Button::new("about-update-reveal", t!("settings.about.update.reveal"))
                        .style(ButtonStyle::Outlined)
                        .size(ButtonSize::Compact)
                        .on_click(move |_, _, _| update_install::reveal_artifact(&reveal_path)),
                );
                if cfg!(target_os = "windows") {
                    actions = actions.child(
                        Button::new("about-update-install", t!("settings.about.update.install"))
                            .style(ButtonStyle::Primary)
                            .size(ButtonSize::Compact)
                            .on_click(|_, _, app| {
                                SettingsWindowActionGlobal::try_send(
                                    app,
                                    SettingsWindowAction::InstallUpdate,
                                );
                            }),
                    );
                } else {
                    let open_path = path;
                    actions = actions.child(
                        Button::new("about-update-open", t!("settings.about.update.open_file"))
                            .style(ButtonStyle::Primary)
                            .size(ButtonSize::Compact)
                            .on_click(move |_, _, _| update_install::open_artifact(&open_path)),
                    );
                }

                card.child(
                    div()
                        .h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            Label::new(t!(
                                "settings.about.update.ready",
                                version = version.clone()
                            ))
                            .caption()
                            .color(Color::Success),
                        )
                        .child(actions),
                )
            }
            UpdatePhase::Failed(failure) => {
                let mut actions = div().h_flex().items_center().gap(px(8.));
                if let Some(url) = self.about.release_page_url() {
                    actions = actions.child(
                        Button::new(
                            "about-update-release-page",
                            t!("settings.about.update.open_release"),
                        )
                        .style(ButtonStyle::Outlined)
                        .size(ButtonSize::Compact)
                        .on_click(move |_, _, app| app.open_url(&url)),
                    );
                }
                actions = actions.child(
                    Button::new("about-update-retry", t!("settings.about.update.retry"))
                        .style(ButtonStyle::Outlined)
                        .size(ButtonSize::Compact)
                        .on_click(|_, _, app| {
                            SettingsWindowActionGlobal::try_send(
                                app,
                                SettingsWindowAction::StartUpdateDownload,
                            );
                        }),
                );

                card.child(
                    div()
                        .h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(Label::new(failure.message()).caption().color(Color::Error))
                        .child(actions),
                )
            }
        };

        card
    }

    fn render_about_changelog(
        &self,
        cx: &mut Context<Self>,
        colors: &rgitui_theme::ThemeColors,
    ) -> impl IntoElement {
        let locale = cx
            .try_global::<rgitui_i18n::ActiveLanguage>()
            .map(|language| language.locale().id.clone())
            .unwrap_or_default();
        let releases = self.about.releases_for(&locale);

        let mut card = Self::setting_card(cx).gap(px(0.));
        card = card.child(
            div()
                .h_flex()
                .w_full()
                .items_baseline()
                .justify_between()
                .gap(px(8.))
                .pb(px(2.))
                .child(Label::new(t!("settings.about.changelog.title")).title())
                .child(
                    Label::new(tp!("settings.about.changelog.count", releases.len()))
                        .caption()
                        .color(Color::Muted),
                ),
        );
        card = card.child(
            div().pb(px(6.)).child(
                Label::new(t!("settings.about.changelog.description"))
                    .caption()
                    .color(Color::Muted),
            ),
        );

        if releases.is_empty() {
            return card.child(
                Label::new(t!("settings.about.changelog.empty"))
                    .caption()
                    .color(Color::Muted),
            );
        }

        for (index, release) in releases.iter().enumerate() {
            if index > 0 {
                card = card.child(Self::section_divider(cx));
            }

            let expanded = self.about.expanded.as_deref() == Some(release.version.as_str());
            let preview = release.preview();
            let version = release.version.clone();
            let clicked_version = version.clone();
            let date = release.date.clone();

            let row = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "about-release-{}",
                    release.version
                ))))
                .h_flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .px(px(4.))
                .py(px(10.))
                .rounded_small()
                .cursor_pointer()
                .hover(|style| style.bg(colors.ghost_element_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.about.expanded =
                        if this.about.expanded.as_deref() == Some(clicked_version.as_str()) {
                            None
                        } else {
                            Some(clicked_version.clone())
                        };
                    cx.notify();
                }))
                .child(
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(IconSize::Small)
                    .color(Color::Muted),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            Label::new(t!(
                                "settings.about.version_badge",
                                version = version.clone()
                            ))
                            .title(),
                        )
                        .when_some(preview, |el, text| {
                            el.child(
                                Label::new(text)
                                    .caption()
                                    .color(Color::Muted)
                                    .single_line()
                                    .truncate(),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Label::new(date).caption().color(Color::Muted)),
                )
                .child(
                    div().flex_shrink_0().child(
                        Label::new(tp!(
                            "settings.about.changelog.entries",
                            release.entry_count()
                        ))
                        .caption()
                        .color(Color::Muted),
                    ),
                );

            card = card.child(row);

            if expanded {
                card = card.child(Self::render_release_details(release, colors));
            }
        }

        card
    }

    fn render_release_details(
        release: &ChangelogRelease,
        colors: &rgitui_theme::ThemeColors,
    ) -> AnyElement {
        let mut details = div()
            .v_flex()
            .w_full()
            .gap(px(10.))
            .pl(px(28.))
            .pr(px(4.))
            .pb(px(12.));

        if let Some(summary) = &release.summary {
            for paragraph in summary.split("\n\n") {
                details = details.child(
                    Label::new(paragraph.to_string())
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
        }

        for group in &release.groups {
            let mut group_view = div().v_flex().w_full().gap(px(4.));
            group_view = group_view.child(
                Label::new(category_label(&group.heading))
                    .size(LabelSize::Small)
                    .weight(FontWeight::SEMIBOLD),
            );
            for entry in &group.entries {
                group_view = group_view.child(
                    div()
                        .h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            div()
                                .mt(px(6.))
                                .size(px(4.))
                                .rounded_full()
                                .bg(colors.text_muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Label::new(entry.clone()).body()),
                        ),
                );
            }
            details = details.child(group_view);
        }

        details.into_any_element()
    }

    fn about_info_row(label: SharedString, value: AnyElement) -> impl IntoElement {
        div()
            .h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .py(px(8.))
            .child(Label::new(label).body().color(Color::Muted))
            .child(div().flex_shrink_0().child(value))
    }
}

fn category_label(heading: &str) -> SharedString {
    match heading {
        "Added" => t!("settings.about.category.added"),
        "Changed" => t!("settings.about.category.changed"),
        "Fixed" => t!("settings.about.category.fixed"),
        "Internal" => t!("settings.about.category.internal"),
        "Known limitations" => t!("settings.about.category.known_limitations"),
        "Performance" => t!("settings.about.category.performance"),
        other => SharedString::from(other),
    }
}

/// Parse the release sections of `CHANGELOG.md`, newest first.
///
/// A duplicated version heading keeps the first section, which is the same
/// rule `release.yml` applies when it extracts release notes. `Unreleased`
/// and any heading without a date are skipped.
fn parse_changelog(markdown: &str) -> Vec<ChangelogRelease> {
    let mut releases: Vec<ChangelogRelease> = Vec::new();
    let mut current: Option<ReleaseBuilder> = None;

    for line in markdown.lines() {
        if let Some((version, date)) = release_heading(line) {
            if let Some(builder) = current.take() {
                releases.push(builder.build());
            }
            if releases.iter().any(|release| release.version == version) {
                continue;
            }
            current = Some(ReleaseBuilder::new(version, date));
            continue;
        }

        if line.starts_with("## [") {
            if let Some(builder) = current.take() {
                releases.push(builder.build());
            }
            continue;
        }

        let Some(builder) = current.as_mut() else {
            continue;
        };

        if let Some(heading) = line.strip_prefix("### ") {
            builder.in_body = true;
            builder.groups.push(ChangelogGroup {
                heading: heading.trim().to_string(),
                entries: Vec::new(),
            });
        } else if let Some(entry) = line.strip_prefix("- ") {
            if let Some(group) = builder.groups.last_mut() {
                builder.in_body = true;
                group.entries.push(clean_inline(entry.trim()));
            }
        } else if line.starts_with("  ") && !line.trim().is_empty() {
            if let Some(entry) = builder
                .groups
                .last_mut()
                .and_then(|group| group.entries.last_mut())
            {
                entry.push(' ');
                entry.push_str(&clean_inline(line.trim()));
            }
        } else if !builder.in_body {
            if line.trim().is_empty() {
                builder.summary_paragraph_end();
            } else {
                builder.summary_line(line.trim().trim_start_matches('>').trim());
            }
        }
    }

    if let Some(builder) = current {
        releases.push(builder.build());
    }

    releases
}

fn release_heading(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("## [")?;
    let (version, tail) = rest.split_once(']')?;
    let date = tail.trim().strip_prefix('-')?.trim();
    if version == "Unreleased" || date.is_empty() {
        return None;
    }
    Some((version.to_string(), date.to_string()))
}

struct ReleaseBuilder {
    version: String,
    date: String,
    summary: Vec<Vec<String>>,
    summary_open: bool,
    groups: Vec<ChangelogGroup>,
    in_body: bool,
}

impl ReleaseBuilder {
    fn new(version: String, date: String) -> Self {
        Self {
            version,
            date,
            summary: Vec::new(),
            summary_open: false,
            groups: Vec::new(),
            in_body: false,
        }
    }

    fn summary_line(&mut self, line: &str) {
        if !self.summary_open {
            self.summary.push(Vec::new());
            self.summary_open = true;
        }
        if let Some(paragraph) = self.summary.last_mut() {
            paragraph.push(line.to_string());
        }
    }

    fn summary_paragraph_end(&mut self) {
        self.summary_open = false;
    }

    fn build(self) -> ChangelogRelease {
        let summary = if self.summary.is_empty() {
            None
        } else {
            let paragraphs: Vec<String> = self
                .summary
                .iter()
                .map(|lines| clean_inline(&lines.join(" ")))
                .filter(|paragraph| !paragraph.is_empty())
                .collect();
            if paragraphs.is_empty() {
                None
            } else {
                Some(paragraphs.join("\n\n"))
            }
        };

        ChangelogRelease {
            version: self.version,
            date: self.date,
            summary,
            groups: self.groups,
        }
    }
}

/// Drop the inline Markdown used in the changelog: bold/italic markers,
/// backticks, and link targets. `[label](url)` keeps the label.
fn clean_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '*' | '`' => index += 1,
            '[' => {
                let close = chars[index + 1..]
                    .iter()
                    .position(|character| *character == ']')
                    .map(|offset| index + 1 + offset);
                let link = close.and_then(|close| {
                    (chars.get(close + 1) == Some(&'('))
                        .then(|| {
                            chars[close + 2..]
                                .iter()
                                .position(|character| *character == ')')
                                .map(|offset| (close, close + 2 + offset))
                        })
                        .flatten()
                });
                if let Some((close, end)) = link {
                    for character in &chars[index + 1..close] {
                        out.push(*character);
                    }
                    index = end + 1;
                } else {
                    out.push(chars[index]);
                    index += 1;
                }
            }
            character => {
                out.push(character);
                index += 1;
            }
        }
    }

    out
}

/// What a release returned by GitHub means for the running build.
fn resolve_update(release: update_checker::ReleaseInfo, repo: &str) -> UpdateState {
    let current = Version::parse(APP_VERSION).ok();
    let latest = Version::parse(&release.version).ok();
    if matches!((current, latest), (Some(current), Some(latest)) if latest > current) {
        UpdateState::Available {
            version: release.version,
            url: release
                .html_url
                .unwrap_or_else(|| format!("https://github.com/{repo}/releases/latest")),
        }
    } else {
        UpdateState::UpToDate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
## [Unreleased]

### Added

- **Not shipped yet.** This section is ignored.

## [1.2.0] - 2026-02-03

A short summary
wrapped over two lines.

> **Upgrading:** save your work first.

### Added

- **A feature.** It does a thing
  over two lines.
- **Another feature.** With `code` and *emphasis*.

### Fixed

- A bug.

## [1.1.0] - 2026-01-01

### Fixed

- **Only a fix.** No summary here.
";

    #[test]
    fn parses_releases_newest_first_and_skips_unreleased() {
        let releases = parse_changelog(SAMPLE);
        assert_eq!(
            releases
                .iter()
                .map(|release| release.version.as_str())
                .collect::<Vec<_>>(),
            ["1.2.0", "1.1.0"]
        );
        assert_eq!(releases[0].date, "2026-02-03");
        assert_eq!(releases[1].date, "2026-01-01");
    }

    #[test]
    fn joins_wrapped_bullets_and_keeps_paragraphs() {
        let releases = parse_changelog(SAMPLE);
        let release = &releases[0];
        assert_eq!(
            release.summary.as_deref(),
            Some("A short summary wrapped over two lines.\n\nUpgrading: save your work first.")
        );
        assert_eq!(
            release.groups[0].entries[0],
            "A feature. It does a thing over two lines."
        );
        assert_eq!(
            release.groups[0].entries[1],
            "Another feature. With code and emphasis."
        );
        assert_eq!(release.groups[1].entries[0], "A bug.");
        assert_eq!(release.entry_count(), 3);
    }

    #[test]
    fn a_release_without_a_summary_is_accepted() {
        let releases = parse_changelog(SAMPLE);
        assert_eq!(releases[1].summary, None);
        assert_eq!(releases[1].preview(), None);
    }

    #[test]
    fn a_duplicate_version_keeps_the_first_section() {
        let releases = parse_changelog(
            "## [1.0.0] - 2026-01-01\n\n### Added\n\n- First.\n\n## [1.0.0] - 2026-01-01\n\n### Added\n\n- Second.\n",
        );
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].groups[0].entries, ["First."]);
    }

    #[test]
    fn headings_without_a_date_are_ignored() {
        let releases = parse_changelog("## [1.0.0]\n\n### Added\n\n- First.\n");
        assert!(releases.is_empty());
    }

    #[test]
    fn inline_markdown_is_removed() {
        assert_eq!(
            clean_inline("**Bold**, *italic*, `code` and [a link](https://example.com)."),
            "Bold, italic, code and a link."
        );
        assert_eq!(
            clean_inline("keep [brackets] alone"),
            "keep [brackets] alone"
        );
    }

    #[test]
    fn a_newer_release_is_offered_with_its_page() {
        let state = resolve_update(
            update_checker::ReleaseInfo {
                version: "99.0.0".to_string(),
                html_url: Some("https://example.com/releases/tag/v99.0.0".to_string()),
                asset: None,
            },
            "owner/repo",
        );
        assert_eq!(
            state,
            UpdateState::Available {
                version: "99.0.0".to_string(),
                url: "https://example.com/releases/tag/v99.0.0".to_string(),
            }
        );
    }

    #[test]
    fn the_running_version_and_an_unparseable_tag_are_up_to_date() {
        for version in [APP_VERSION, "not-a-version"] {
            let state = resolve_update(
                update_checker::ReleaseInfo {
                    version: version.to_string(),
                    html_url: None,
                    asset: None,
                },
                "owner/repo",
            );
            assert_eq!(state, UpdateState::UpToDate, "{version}");
        }
    }

    #[test]
    fn the_bundled_changelog_parses_into_releases() {
        let releases = parse_changelog(CHANGELOG);
        assert!(releases.len() > 10, "expected the whole changelog");
        assert!(releases.iter().all(|release| !release.date.is_empty()));
        assert!(releases.iter().any(|release| release.entry_count() > 0));
        assert!(!releases[0].version.is_empty());
    }

    fn contains_chinese(text: &str) -> bool {
        text.chars()
            .any(|character| ('\u{4e00}'..='\u{9fff}').contains(&character))
    }

    #[test]
    fn the_two_editions_describe_the_same_releases() {
        let shape = |release: &ChangelogRelease| {
            (
                release.version.clone(),
                release.date.clone(),
                release.summary.is_some(),
                release
                    .groups
                    .iter()
                    .map(|group| (group.heading.clone(), group.entries.len()))
                    .collect::<Vec<_>>(),
            )
        };
        let english: Vec<_> = parse_changelog(CHANGELOG).iter().map(shape).collect();
        let chinese: Vec<_> = parse_changelog(CHANGELOG_ZH_CN).iter().map(shape).collect();
        assert_eq!(english, chinese);
    }

    #[test]
    fn the_chinese_edition_is_translated() {
        for release in parse_changelog(CHANGELOG_ZH_CN) {
            let summary_translated = release.summary.as_deref().is_some_and(contains_chinese);
            let entries_translated = release
                .groups
                .iter()
                .flat_map(|group| &group.entries)
                .any(|entry| contains_chinese(entry));
            assert!(
                summary_translated || entries_translated,
                "{} has no Chinese text",
                release.version
            );
        }
    }

    #[test]
    fn the_changelog_edition_follows_the_interface_language() {
        let about = AboutState::new();
        let english = about.releases_for("en");
        let chinese = about.releases_for("zh-CN");
        assert!(!contains_chinese(
            english[0].summary.as_deref().unwrap_or_default()
        ));
        assert!(contains_chinese(
            chinese[0].summary.as_deref().unwrap_or_default()
        ));
        assert_eq!(chinese.len(), english.len());
    }

    /// Every download phase has a render path, and a phase that arrived from
    /// the banner must be drawable on this page too.
    #[test]
    fn the_about_page_renders_every_download_phase() {
        use rgitui_test_support::ViewTest;

        use super::super::view::SettingsSection;
        use crate::update_install::{UpdateFailure, UpdatePhase};

        let mut view = ViewTest::open(|window, cx| {
            rgitui_settings::init_test(cx);
            super::super::SettingsWindow::new(window, cx)
        });

        let phases = [
            UpdatePhase::Downloading { percent: None },
            UpdatePhase::Downloading { percent: Some(42) },
            UpdatePhase::Ready {
                version: "9.9.9".to_string(),
                path: std::path::PathBuf::from(
                    "rgitui-update/rgitui-9.9.9-x86_64-windows-setup.exe",
                ),
            },
            UpdatePhase::Failed(UpdateFailure::Network),
            UpdatePhase::Failed(UpdateFailure::MissingAsset),
            UpdatePhase::Idle,
        ];

        for phase in phases {
            view.app()
                .update(|cx| crate::update_install::set_phase(cx, phase));
            view.update(|settings_window, _, cx| {
                let inner = settings_window.view().clone();
                inner.update(cx, |view, cx| {
                    view.nav_mark_from = SettingsSection::About;
                    view.active_section = SettingsSection::About;
                    cx.notify();
                });
            });
        }
    }

    /// A headless draw of the page. The parser tests cover the data; this
    /// catches a render path that panics — a label built from a bad string, a
    /// layout that cannot measure — without needing a display.
    #[test]
    fn the_about_page_renders_in_a_settings_window() {
        use rgitui_test_support::ViewTest;

        use super::super::view::SettingsSection;

        let mut view = ViewTest::open(|window, cx| {
            rgitui_settings::init_test(cx);
            super::super::SettingsWindow::new(window, cx)
        });

        view.update(|settings_window, _, cx| {
            let inner = settings_window.view().clone();
            inner.update(cx, |view, cx| {
                view.nav_mark_from = SettingsSection::About;
                view.active_section = SettingsSection::About;
                cx.notify();
            });
        });
    }
}
