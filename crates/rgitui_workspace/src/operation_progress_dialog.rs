//! What a click on the running operation in the status bar opens: the
//! operation, how long it has been running, and git's progress as it arrives.
//!
//! A fetch, pull or push asks git for `--progress` and reports its stderr
//! through a [`NetworkProgress`] handle (see `rgitui_git::progress`); this
//! dialog holds that handle and draws its latest lines. The lines change on
//! the thread running git, so the dialog is repainted by the running spinner
//! rather than by a notification.

use std::path::PathBuf;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{div, px, App, Context, EntityId, FocusHandle, Render, SharedString, Window};
use rgitui_git::NetworkProgress;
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
    pub project: EntityId,
    pub id: u64,
    pub summary: Message,
    pub started_at: Instant,
    pub remote_name: Option<String>,
    pub branch_name: Option<String>,
    pub worktree_path: Option<PathBuf>,
    pub progress: Option<NetworkProgress>,
}

/// The dialog showing a running operation's details and live output.
pub struct OperationProgressDialog {
    focus_handle: FocusHandle,
    operation: Option<RunningOperation>,
    /// Set when the dialog opens so the next render focuses it; that is what
    /// makes Escape close it.
    pending_focus: bool,
}

impl OperationProgressDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            operation: None,
            pending_focus: false,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.operation.is_some()
    }

    /// Shows `operation` and takes focus on the next render.
    pub fn show(&mut self, operation: RunningOperation, cx: &mut Context<Self>) {
        self.operation = Some(operation);
        self.pending_focus = true;
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.operation = None;
        cx.notify();
    }

    /// Closes the dialog when the operation it shows has finished.
    pub fn hide_if(&mut self, project: EntityId, id: u64, cx: &mut Context<Self>) {
        if self
            .operation
            .as_ref()
            .is_some_and(|operation| operation.project == project && operation.id == id)
        {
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

    /// Git's latest line per phase, in the code font. This is the only view of
    /// what git is doing while it runs; once it finishes the dialog closes and
    /// the outcome is reported as usual.
    fn render_output(progress: &NetworkProgress, cx: &App) -> impl IntoElement {
        let lines = progress.lines();
        let mut block = div()
            .v_flex()
            .gap(px(2.))
            .p_2()
            .rounded_medium()
            .bg(cx.colors().editor_background);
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
        let Some(operation) = self.operation.clone() else {
            return div().id("operation-progress-dialog").into_any_element();
        };

        if self.pending_focus {
            self.pending_focus = false;
            self.focus_handle.focus(window, cx);
        }

        let mut dialog = Dialog::new("operation-progress-dialog", operation.summary.translated())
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
            .button(
                Button::new("close-operation-progress", t!("common.close"))
                    .style(ButtonStyle::Subtle)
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
