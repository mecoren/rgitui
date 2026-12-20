use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    div, px, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, Render,
    ScrollHandle, SharedString, Window,
};
use rgitui_git::NetworkProgress;
use rgitui_i18n::{key, t};
use rgitui_settings::SettingsState;
use rgitui_theme::{ActiveTheme, Color, StyledExt};
use rgitui_ui::{
    Button, ButtonSize, ButtonStyle, Icon, IconName, IconSize, Label, Scrollbar, Spinner,
    SpinnerSize, Switch, TextInput, TextInputEvent, TintColor, Tooltip,
};

use crate::dialog_frame::{field, field_note, Dialog, DIALOG_WIDTH_WIDE};
use crate::time::format_elapsed;
use crate::CommandId;

/// How many recent output lines the expanded live view keeps on show.
const EXPANDED_OUTPUT_LINES: usize = 40;

#[derive(Debug, Clone)]
pub enum RepoCloneEvent {
    CloneRepo {
        url: String,
        path: PathBuf,
        proxy_enabled: bool,
    },
    /// The user asked to stop the clone bound to this dialog.
    CancelClone {
        url: String,
        path: PathBuf,
    },
    Dismissed,
}

/// The clone a dialog is currently showing, kept while it runs so the dialog
/// can be restored from the background-task list and its outcome matched.
#[derive(Clone)]
struct CloneTarget {
    url: String,
    path: PathBuf,
}

pub struct RepoCloneDialog {
    visible: bool,
    url_editor: Entity<TextInput>,
    path_editor: Entity<TextInput>,
    focus_handle: FocusHandle,
    /// Set when the dialog is shown so the next render focuses the URL field.
    /// Lets us focus from call sites that have no `Window` without leaving the
    /// user to click in first.
    pending_focus: bool,
    /// True while this dialog is bound to a clone, whether it is on screen or
    /// minimized to the background.
    cloning: bool,
    /// The clone this dialog is bound to, while it runs.
    target: Option<CloneTarget>,
    /// The live progress of that clone, handed over by the workspace; the
    /// status row draws its progress bar from it.
    progress: Option<NetworkProgress>,
    /// When the bound clone started, for the inline elapsed time.
    started_at: Option<Instant>,
    /// Whether the live output is expanded below the progress bar.
    details_open: bool,
    /// Whether the live output box is expanded to its scrollable tail.
    output_expanded: bool,
    /// Scroll position of the expanded live output box.
    output_scroll: ScrollHandle,
    /// Newest line last scrolled into view, so new output follows the tail.
    output_last_line: Option<String>,
    /// Set when the last clone attempt failed, so the user can fix the URL/path
    /// and retry without re-entering everything.
    error: Option<String>,
    /// Whether this clone should try the configured proxy first. Starts from
    /// the active workspace's proxy switch and can be toggled for this clone.
    proxy_enabled: bool,
}

impl RepoCloneDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let url_editor = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("clone_dialog.url.placeholder"));
            input
        });
        let path_editor = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("clone_dialog.path.placeholder"));
            input
        });

        cx.subscribe(
            &url_editor,
            |this: &mut Self, _, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Submit) {
                    this.clone_repo(cx);
                }
            },
        )
        .detach();
        cx.subscribe(
            &path_editor,
            |this: &mut Self, _, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Submit) {
                    this.clone_repo(cx);
                }
            },
        )
        .detach();

        Self {
            visible: false,
            url_editor,
            path_editor,
            focus_handle: cx.focus_handle(),
            pending_focus: false,
            cloning: false,
            target: None,
            progress: None,
            started_at: None,
            details_open: false,
            output_expanded: false,
            output_scroll: ScrollHandle::new(),
            output_last_line: None,
            error: None,
            proxy_enabled: false,
        }
    }

    /// Puts the inline details back to their collapsed, compact state.
    fn reset_output_view(&mut self) {
        self.details_open = false;
        self.output_expanded = false;
        self.output_last_line = None;
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show_visible(
        &mut self,
        default_path: Option<String>,
        proxy_default: bool,
        cx: &mut Context<Self>,
    ) {
        self.visible = true;
        self.pending_focus = true;
        self.cloning = false;
        self.target = None;
        self.progress = None;
        self.started_at = None;
        self.reset_output_view();
        self.error = None;
        let proxy_ready = cx.try_global::<SettingsState>().is_some_and(|state| {
            state
                .settings()
                .git
                .clone_proxy
                .effective_prefix()
                .is_some()
        });
        self.proxy_enabled = proxy_default && proxy_ready;
        self.url_editor.update(cx, |e, cx| e.clear(cx));

        self.path_editor.update(cx, |e, cx| {
            if let Some(path) = default_path {
                e.set_text(path, cx);
            } else {
                e.clear(cx);
            }
        });

        cx.notify();
    }

    /// Hides the dialog. A clone that is still running stays bound to the
    /// dialog so the background-task list can bring it back; a finished or
    /// idle dialog is reset.
    pub fn hide(&mut self, cx: &mut Context<Self>) {
        if self.visible {
            self.visible = false;
            self.reset_output_view();
            if !self.cloning {
                self.target = None;
                self.progress = None;
                self.started_at = None;
                self.error = None;
            }
            cx.emit(RepoCloneEvent::Dismissed);
            cx.notify();
        }
    }

    fn clone_repo(&mut self, cx: &mut Context<Self>) {
        if self.cloning {
            return;
        }
        let url = self.url_editor.read(cx).text().trim().to_string();
        let path = self.path_editor.read(cx).text().trim().to_string();

        if url.is_empty() || path.is_empty() {
            return;
        }

        // Stay open in a loading state; the workspace runs the clone and calls
        // `on_clone_finished` with the outcome.
        let path_buf = PathBuf::from(&path);
        self.cloning = true;
        self.target = Some(CloneTarget {
            url: url.clone(),
            path: path_buf.clone(),
        });
        self.progress = None;
        self.started_at = Some(Instant::now());
        self.reset_output_view();
        self.error = None;
        cx.emit(RepoCloneEvent::CloneRepo {
            url,
            path: path_buf,
            proxy_enabled: self.proxy_enabled,
        });
        cx.notify();
    }

    /// Asks the workspace to stop the clone this dialog is bound to.
    fn cancel_clone(&mut self, cx: &mut Context<Self>) {
        if !self.cloning {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        cx.emit(RepoCloneEvent::CancelClone {
            url: target.url,
            path: target.path,
        });
    }

    /// Gives the dialog the live output handle of the clone it started, so the
    /// status row's progress bar can follow it. Ignored for a clone this dialog
    /// is not showing.
    pub fn set_clone_progress(
        &mut self,
        url: &str,
        path: &Path,
        progress: NetworkProgress,
        cx: &mut Context<Self>,
    ) {
        let bound = self.cloning
            && self
                .target
                .as_ref()
                .is_some_and(|target| target.url == url && target.path == path);
        if bound {
            self.progress = Some(progress);
            cx.notify();
        }
    }

    /// Brings the dialog back on screen bound to a running clone, with its
    /// progress bar and live output.
    pub fn show_clone_progress(
        &mut self,
        url: String,
        path: PathBuf,
        progress: Option<NetworkProgress>,
        started_at: Instant,
        cx: &mut Context<Self>,
    ) {
        let same_clone = self
            .target
            .as_ref()
            .is_some_and(|target| target.url == url && target.path == path);
        self.visible = true;
        self.pending_focus = true;
        self.cloning = true;
        self.target = Some(CloneTarget {
            url: url.clone(),
            path: path.clone(),
        });
        self.progress = progress;
        self.started_at = Some(started_at);
        if !same_clone {
            self.reset_output_view();
        }
        self.error = None;
        self.url_editor.update(cx, |e, cx| e.set_text(url, cx));
        self.path_editor.update(cx, |e, cx| {
            e.set_text(path.to_string_lossy().into_owned(), cx)
        });
        cx.notify();
    }

    /// Report that the user stopped this clone: the dialog goes back to idle
    /// with the URL and path kept, ready to start again, and no error is shown.
    pub fn on_clone_cancelled(&mut self, url: &str, path: &Path, cx: &mut Context<Self>) {
        let bound = self
            .target
            .as_ref()
            .is_some_and(|target| target.url == url && target.path == path);
        if !bound {
            return;
        }
        self.cloning = false;
        self.target = None;
        self.progress = None;
        self.started_at = None;
        self.reset_output_view();
        self.error = None;
        cx.notify();
    }

    /// Report the outcome of a clone. On success the dialog closes (the cloned
    /// repo is now loaded); on failure it stays open and shows the error so the
    /// user can fix the URL/path and retry. A failure of a clone whose dialog
    /// is minimized is reported by the operation's card instead.
    pub fn on_clone_finished(
        &mut self,
        url: &str,
        path: &Path,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let bound = self
            .target
            .as_ref()
            .is_some_and(|target| target.url == url && target.path == path);
        if !bound {
            return;
        }
        self.cloning = false;
        self.target = None;
        self.progress = None;
        self.started_at = None;
        self.reset_output_view();
        match result {
            Ok(()) => {
                self.visible = false;
                self.error = None;
            }
            Err(message) => {
                self.error = self.visible.then_some(message);
            }
        }
        cx.notify();
    }

    /// The detailed progress shown below the progress bar: how long the clone
    /// has been running and git's live output. The output can be expanded to a
    /// larger scrollable tail of recent updates; lines wrap so full messages
    /// stay readable.
    fn render_clone_details(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let mut column = div().v_flex().gap_1p5();
        if let Some(started_at) = self.started_at {
            column = column.child(
                Label::new(t!(
                    "operation_progress.elapsed",
                    duration = format_elapsed(started_at.elapsed())
                ))
                .body()
                .color(Color::Muted),
            );
        }
        let output_toggle = if self.output_expanded {
            t!("clone_dialog.collapse_output")
        } else {
            t!("clone_dialog.expand_output")
        };
        let header = div()
            .h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                Label::new(t!("operation_progress.output"))
                    .caption()
                    .color(Color::Muted),
            )
            .child(
                Button::new("toggle-clone-output", output_toggle)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Subtle)
                    .icon(if self.output_expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.output_expanded = !this.output_expanded;
                        this.output_last_line = None;
                        cx.notify();
                    })),
            );
        let lines = match (self.progress.as_ref(), self.output_expanded) {
            (Some(progress), true) => progress.recent_lines(EXPANDED_OUTPUT_LINES),
            (Some(progress), false) => progress.lines(),
            (None, _) => Vec::new(),
        };
        if self.output_expanded {
            let newest = lines.last().cloned();
            if self.output_last_line != newest {
                self.output_last_line = newest;
                self.output_scroll.scroll_to_bottom();
            }
        }
        let mut content = div().v_flex().w_full().gap(px(2.));
        if lines.is_empty() {
            content = content.child(
                Label::new(t!("operation_progress.waiting"))
                    .body()
                    .color(Color::Placeholder),
            );
        }
        for line in lines {
            content = content.child(
                div()
                    .min_w_0()
                    .code_font_family(cx)
                    .child(Label::new(SharedString::from(line)).body()),
            );
        }
        let mut block = div()
            .id("clone-output-box")
            .v_flex()
            .w_full()
            .gap(px(2.))
            .px_3()
            .py_2()
            .rounded_medium()
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.editor_background);
        if self.output_expanded {
            block = block
                .max_h(px(280.))
                .overflow_y_scroll()
                .track_scroll(&self.output_scroll)
                .child(content)
                .child(
                    Scrollbar::vertical("clone-output-scrollbar", self.output_scroll.clone())
                        .overlay(),
                );
        } else {
            block = block.child(content);
        }
        column.child(header).child(block)
    }

    fn browse_path(&mut self, cx: &mut Context<Self>) {
        let current_url = self.url_editor.read(cx).text().to_string();
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let picked = rfd::AsyncFileDialog::new()
                .set_title(t!("clone_dialog.browse_title").to_string())
                .pick_folder()
                .await
                .map(|handle| handle.path().to_path_buf());
            let Some(folder) = picked else { return };
            let destination = match repo_name_from_url(&current_url) {
                Some(name) => folder.join(name),
                None => folder,
            };
            cx.update(|cx| {
                let _ = this.update(cx, |this, cx| {
                    this.path_editor.update(cx, |e, cx| {
                        e.set_text(destination.to_string_lossy().into_owned(), cx);
                    });
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Runs a keyboard command scoped to `RepoCloneDialog`.
    ///
    /// Enter is not handled here: it is propagated so the focused field's own
    /// submission fires exactly once.
    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::Cancel => self.hide(cx),
            _ => cx.propagate(),
        }
    }
}

impl EventEmitter<RepoCloneEvent> for RepoCloneDialog {}

pub(crate) fn repo_name_from_url(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let last = trimmed
        .rsplit_once(['/', '\\', ':'])
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let name = last.strip_suffix(".git").unwrap_or(last);
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

impl Render for RepoCloneDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().id("repo-clone-dialog-hidden").into_any_element();
        }

        if self.pending_focus {
            self.pending_focus = false;
            self.url_editor.update(cx, |e, cx| e.focus(window, cx));
        }

        let can_clone = !self.url_editor.read(cx).text().trim().is_empty()
            && !self.path_editor.read(cx).text().trim().is_empty();
        let tab_order = vec![
            self.url_editor.focus_handle(cx),
            self.path_editor.focus_handle(cx),
        ];

        let path_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().child(self.path_editor.clone()))
            .child(
                Button::new("browse-path", t!("common.browse"))
                    .style(ButtonStyle::Subtle)
                    .icon(IconName::Folder)
                    .disabled(self.cloning)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.browse_path(cx);
                    })),
            );

        // While the clone runs the dialog shows a live progress bar of what git
        // has reported. Clicking the bar (or View Details) expands the live
        // output below it in place. A failure lands in the same slot, so the
        // user fixes the URL or the path and presses Enter again without
        // retyping anything.
        let details_label = if self.details_open {
            t!("clone_dialog.hide_details")
        } else {
            t!("clone_dialog.view_details")
        };
        let status = if self.cloning {
            let colors = cx.colors().clone();
            let percent = self
                .progress
                .as_ref()
                .and_then(NetworkProgress::fraction)
                .map(|fraction| (fraction * 100.0).round().clamp(0.0, 100.0) as u8);
            div()
                .id("clone-progress")
                .h_flex()
                .w_full()
                .min_h(px(18.))
                .gap_2()
                .cursor_pointer()
                .tooltip(Tooltip::text(details_label.clone()))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.cloning {
                        this.details_open = !this.details_open;
                        cx.notify();
                    }
                }))
                .child(
                    Spinner::new()
                        .size(SpinnerSize::Small)
                        .label(t!("clone_dialog.cloning")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(crate::update_install::progress_bar(&colors, percent)),
                )
                .child(
                    Icon::new(if self.details_open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
                )
                .into_any_element()
        } else {
            field_note(
                (!can_clone).then(|| t!("clone_dialog.hint")),
                self.error.clone().map(SharedString::from),
            )
            .into_any_element()
        };
        let inline_details = (self.cloning && self.details_open)
            .then(|| self.render_clone_details(cx).into_any_element());

        let proxy_controls = cx
            .try_global::<SettingsState>()
            .filter(|state| state.settings().git.clone_proxy.enabled)
            .map(|state| {
                let address_available = state.settings().git.clone_proxy.address_prefix().is_some();
                let control = if address_available {
                    Switch::new("clone-proxy-toggle", self.proxy_enabled)
                        .disabled(self.cloning)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.cloning {
                                return;
                            }
                            this.proxy_enabled = !this.proxy_enabled;
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    Label::new(t!("workspace.home.workspace.fetch_proxy_unavailable"))
                        .caption()
                        .color(Color::Warning)
                        .into_any_element()
                };
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        Label::new(t!("clone_dialog.proxy"))
                            .caption()
                            .color(Color::Muted),
                    )
                    .child(control)
            });

        let mut dialog = Dialog::new("repo-clone-dialog", t!("clone_dialog.title"))
            .icon(IconName::ArrowDown)
            .width(DIALOG_WIDTH_WIDE)
            .tab_order(tab_order)
            .child(field(t!("clone_dialog.url"), self.url_editor.clone()))
            .child(field(t!("clone_dialog.path"), path_row));
        if let Some(controls) = proxy_controls {
            dialog = dialog.child(controls);
        }
        dialog = dialog.child(status);
        if let Some(details) = inline_details {
            dialog = dialog.child(details);
        }

        // While the clone runs the footer offers a way to stop it, the
        // in-place details and a way to hand it to the background; dismissing
        // keeps it running either way.
        if self.cloning {
            dialog = dialog
                .button(
                    Button::new("stop-clone", t!("clone_dialog.stop"))
                        .size(ButtonSize::Default)
                        .style(ButtonStyle::Tinted(TintColor::Error))
                        .color(Color::Error)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cancel_clone(cx);
                        })),
                )
                .button(
                    Button::new("view-clone-details", details_label)
                        .size(ButtonSize::Default)
                        .style(ButtonStyle::Outlined)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.cloning {
                                this.details_open = !this.details_open;
                                cx.notify();
                            }
                        })),
                )
                .button(
                    Button::new("minimize-clone", t!("clone_dialog.run_in_background"))
                        .size(ButtonSize::Default)
                        .style(ButtonStyle::Primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.hide(cx);
                        })),
                );
        } else {
            dialog = dialog
                .button(
                    Button::new("cancel", t!("common.cancel"))
                        .size(ButtonSize::Default)
                        .style(ButtonStyle::Outlined)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.hide(cx);
                        })),
                )
                .button(
                    Button::new("clone", t!("common.clone"))
                        .size(ButtonSize::Default)
                        .style(ButtonStyle::Primary)
                        .disabled(!can_clone || self.cloning)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.clone_repo(cx);
                        })),
                );
        }

        dialog.render(
            &self.focus_handle,
            "RepoCloneDialog",
            &["Menu"],
            Self::dispatch_command,
            Self::hide,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::repo_name_from_url;

    #[test]
    fn https_url_with_git_suffix() {
        assert_eq!(
            repo_name_from_url("https://github.com/user/repo.git"),
            Some("repo".to_string())
        );
    }

    #[test]
    fn https_url_without_git_suffix() {
        assert_eq!(
            repo_name_from_url("https://github.com/user/repo"),
            Some("repo".to_string())
        );
    }

    #[test]
    fn https_url_trailing_slash() {
        assert_eq!(
            repo_name_from_url("https://github.com/user/repo/"),
            Some("repo".to_string())
        );
    }

    #[test]
    fn scp_style_ssh_url() {
        assert_eq!(
            repo_name_from_url("git@github.com:user/repo.git"),
            Some("repo".to_string())
        );
    }

    #[test]
    fn ssh_url_scheme() {
        assert_eq!(
            repo_name_from_url("ssh://git@github.com/user/repo.git"),
            Some("repo".to_string())
        );
    }

    #[test]
    fn empty_url_returns_none() {
        assert_eq!(repo_name_from_url(""), None);
        assert_eq!(repo_name_from_url("   "), None);
    }

    #[test]
    fn bare_repo_name() {
        assert_eq!(repo_name_from_url("repo.git"), Some("repo".to_string()));
    }

    #[test]
    fn windows_path() {
        assert_eq!(
            repo_name_from_url(r"C:\repos\repo.git"),
            Some("repo".to_string())
        );
        assert_eq!(
            repo_name_from_url(r"C:\repos\repo\"),
            Some("repo".to_string())
        );
    }
}
