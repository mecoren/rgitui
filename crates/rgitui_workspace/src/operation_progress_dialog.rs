//! What a click on an operation opens: a running one from the status bar,
//! with how long it has been running and git's progress as it arrives, or a
//! finished one from the card in the window's top-right corner, with its
//! complete output.
//!
//! A fetch, pull or push asks git for `--progress` and reports its stderr
//! through a [`NetworkProgress`] handle (see `rgitui_git::progress`); this
//! dialog holds that handle and draws its latest lines. The lines change on
//! the thread running git, so the dialog is repainted by the running spinner
//! rather than by a notification.

use std::path::PathBuf;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{div, px, App, Context, Entity, EntityId, FocusHandle, Render, SharedString, Window};
use rgitui_git::{GitOperationKind, GitProject, NetworkProgress};
use rgitui_i18n::{t, Message};
use rgitui_theme::{ActiveTheme, Color, StyledExt};
use rgitui_ui::{Button, ButtonStyle, IconName, Label, Spinner, SpinnerSize};

use crate::dialog_frame::{Dialog, DIALOG_WIDTH_WIDE};
use crate::keymap::CommandId;
use crate::time::format_elapsed;

/// A running operation, as it was when the dialog opened. The progress handle
/// keeps filling in while the dialog is up.
#[derive(Clone)]
pub struct RunningOperation {
    /// The project the operation belongs to; ids are only unique within one.
    pub project: Entity<GitProject>,
    pub id: u64,
    pub kind: GitOperationKind,
    pub summary: Message,
    pub started_at: Instant,
    pub remote_name: Option<String>,
    pub branch_name: Option<String>,
    pub worktree_path: Option<PathBuf>,
    pub progress: Option<NetworkProgress>,
}

/// A finished operation, as the corner card reported it. Its output no longer
/// changes, so the dialog draws all of it.
#[derive(Clone)]
pub struct FinishedOperation {
    pub summary: Message,
    pub output: Message,
    pub is_error: bool,
}

/// What the dialog is showing.
#[derive(Clone)]
pub enum OperationProgress {
    Running(RunningOperation),
    Finished(FinishedOperation),
}

/// The dialog showing an operation's details and output.
pub struct OperationProgressDialog {
    focus_handle: FocusHandle,
    shown: Option<OperationProgress>,
    /// Set when the dialog opens so the next render focuses it; that is what
    /// makes Escape close it.
    pending_focus: bool,
}

impl OperationProgressDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            shown: None,
            pending_focus: false,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    /// Shows `shown` and takes focus on the next render.
    pub fn show(&mut self, shown: OperationProgress, cx: &mut Context<Self>) {
        self.shown = Some(shown);
        self.pending_focus = true;
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        cx.notify();
    }

    /// Closes the dialog when the operation it shows has finished.
    pub fn hide_if(&mut self, project: EntityId, id: u64, cx: &mut Context<Self>) {
        let finished = matches!(
            &self.shown,
            Some(OperationProgress::Running(operation))
                if operation.project.entity_id() == project && operation.id == id
        );
        if finished {
            self.dismiss(cx);
        }
    }

    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::Cancel => self.dismiss(cx),
            _ => cx.propagate(),
        }
    }

    /// The running time, and the spinner that keeps the live output repainting.
    fn render_elapsed(operation: &RunningOperation) -> impl IntoElement {
        div()
            .h_flex()
            .gap_2()
            .child(Spinner::new().size(SpinnerSize::Small))
            .child(
                Label::new(t!(
                    "operation_progress.elapsed",
                    duration = format_elapsed(operation.started_at.elapsed())
                ))
                .body()
                .color(Color::Muted),
            )
    }

    /// The box an operation's output is shown in: the Markdown code block's
    /// surface, so git's raw text reads as data and follows the theme.
    fn output_code_block(cx: &App) -> gpui::Div {
        let colors = cx.colors();
        div()
            .v_flex()
            .gap(px(2.))
            .px_3()
            .py_2()
            .rounded_medium()
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.editor_background)
    }

    /// Git's latest line per phase, in the code font. This is the only view of
    /// what git is doing while it runs; once it finishes the dialog closes and
    /// the outcome is reported as usual.
    fn render_output(progress: &NetworkProgress, cx: &App) -> impl IntoElement {
        let lines = progress.lines();
        let mut block = Self::output_code_block(cx);
        if lines.is_empty() {
            block = block.child(
                Label::new(t!("operation_progress.waiting"))
                    .body()
                    .color(Color::Placeholder),
            );
        }
        for line in lines {
            block = block.child(
                div()
                    .min_w_0()
                    .code_font_family(cx)
                    .child(Label::new(SharedString::from(line)).body().truncate()),
            );
        }
        div()
            .v_flex()
            .gap_1p5()
            .child(
                Label::new(t!("operation_progress.output"))
                    .caption()
                    .color(Color::Muted),
            )
            .child(block)
    }

    /// The complete output of a finished operation, in the code font. The
    /// modal body scrolls, so this is every line rather than the first one the
    /// corner card shows.
    fn render_finished_output(output: &Message, cx: &App) -> impl IntoElement {
        let text = output.translated();
        let mut block = Self::output_code_block(cx);
        for line in output_lines(&text) {
            block = block.child(
                div()
                    .min_w_0()
                    .code_font_family(cx)
                    .child(Label::new(SharedString::from(line.to_string())).body()),
            );
        }
        div()
            .v_flex()
            .gap_1p5()
            .child(
                Label::new(t!("operation_progress.result"))
                    .caption()
                    .color(Color::Muted),
            )
            .child(block)
    }

    /// A read-only fact about the operation, its value in the code font so a
    /// path and a branch name read as data rather than prose.
    fn detail_row(label: SharedString, value: SharedString, cx: &App) -> impl IntoElement {
        div()
            .h_flex()
            .gap_3()
            .min_w_0()
            .child(
                div()
                    .w(px(64.))
                    .flex_shrink_0()
                    .child(Label::new(label).caption().color(Color::Muted)),
            )
            .child(
                div()
                    .min_w_0()
                    .code_font_family(cx)
                    .child(Label::new(value).body().truncate()),
            )
    }
}

impl Render for OperationProgressDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shown) = self.shown.clone() else {
            return div().id("operation-progress-dialog").into_any_element();
        };

        if self.pending_focus {
            self.pending_focus = false;
            self.focus_handle.focus(window, cx);
        }

        let dialog = match shown {
            OperationProgress::Running(operation) => {
                let mut dialog =
                    Dialog::new("operation-progress-dialog", operation.summary.translated())
                        .icon(IconName::Terminal)
                        .width(DIALOG_WIDTH_WIDE)
                        .child(Self::render_elapsed(&operation));

                if let Some(remote) = &operation.remote_name {
                    dialog = dialog.child(Self::detail_row(
                        t!("operation_progress.remote"),
                        SharedString::from(remote.clone()),
                        cx,
                    ));
                }
                if let Some(branch) = &operation.branch_name {
                    dialog = dialog.child(Self::detail_row(
                        t!("operation_progress.branch"),
                        SharedString::from(branch.clone()),
                        cx,
                    ));
                }
                if let Some(worktree) = &operation.worktree_path {
                    dialog = dialog.child(Self::detail_row(
                        t!("operation_progress.worktree"),
                        SharedString::from(worktree.display().to_string()),
                        cx,
                    ));
                }
                if let Some(progress) = &operation.progress {
                    dialog = dialog.child(Self::render_output(progress, cx));
                }
                dialog
            }
            OperationProgress::Finished(operation) => {
                let mut dialog =
                    Dialog::new("operation-progress-dialog", operation.summary.translated())
                        .icon(if operation.is_error {
                            IconName::XCircle
                        } else {
                            IconName::Check
                        })
                        .width(DIALOG_WIDTH_WIDE)
                        .child(Self::render_finished_output(&operation.output, cx));
                // The banner's copy action, for the same reason: a long error
                // is worth pasting somewhere rather than retyping.
                if operation.is_error {
                    let copied = operation.output.translated();
                    dialog = dialog.button(
                        Button::new("copy-operation-output", t!("workspace.auth.copy_details"))
                            .style(ButtonStyle::Outlined)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copied.to_string(),
                                ));
                            }),
                    );
                }
                dialog
            }
        };

        dialog
            .button(
                Button::new("close-operation-progress", t!("common.close"))
                    .style(ButtonStyle::Outlined)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
            )
            .render(
                &self.focus_handle,
                "OperationProgress",
                &["Menu"],
                Self::dispatch_command,
                Self::dismiss,
                cx,
            )
    }
}

/// Git's progress output ends a phase with `\r` as well as a newline, so both
/// end a line in the card and the dialog.
pub(crate) fn output_lines(output: &str) -> impl Iterator<Item = &str> + '_ {
    output
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_phases_split_on_carriage_returns_and_newlines() {
        let output = "Enumerating objects: 5, done.\rCounting objects: 100% (5/5), done.\nTo github.com:me/repo.git\n";
        assert_eq!(
            output_lines(output).collect::<Vec<_>>(),
            vec![
                "Enumerating objects: 5, done.",
                "Counting objects: 100% (5/5), done.",
                "To github.com:me/repo.git",
            ]
        );
    }
}
