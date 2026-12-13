use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    div, px, relative, Animation, AnimationExt, ClickEvent, Context, ElementId, SharedString,
};
use rgitui_git::{GitOperationKind, GitOperationUpdate, PullAttempt, PullLocalChanges};
use rgitui_i18n::{t, Message};
use rgitui_theme::{ActiveTheme, Color, StyledExt};
use rgitui_ui::{
    Button, ButtonSize, ButtonStyle, Icon, IconButton, IconName, IconSize, Label, LabelSize,
    Tooltip,
};

use crate::operation_progress_dialog::{
    output_lines, FinishedOperation, OperationProgress, RunningOperation,
};
use crate::ToastKind;

use super::{OperationOutput, Workspace, OPERATION_OUTPUT_AUTO_HIDE_SECS};

/// How many finished-operation cards stay in the corner. A new one pushes the
/// oldest out, so a run of operations cannot fill the window.
const MAX_OPERATION_OUTPUTS: usize = 5;

impl Workspace {
    /// Opens the progress dialog for a running operation, from the status bar.
    pub(super) fn open_operation_progress(
        &mut self,
        operation: RunningOperation,
        cx: &mut Context<Self>,
    ) {
        self.overlays.operation_progress.update(cx, |dialog, cx| {
            dialog.show(OperationProgress::Running(operation), cx)
        });
    }

    /// Opens the progress dialog for a finished operation, from its card, with
    /// the operation's complete output.
    pub(super) fn open_operation_output(
        &mut self,
        operation: FinishedOperation,
        cx: &mut Context<Self>,
    ) {
        self.overlays.operation_progress.update(cx, |dialog, cx| {
            dialog.show(OperationProgress::Finished(operation), cx)
        });
    }

    /// Adds a finished operation's report to the corner stack and returns the
    /// id its card and timer are keyed on.
    pub(super) fn push_operation_output(
        &mut self,
        project_name: String,
        summary: Message,
        output: Message,
        is_error: bool,
        undo_entry_id: Option<u64>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.operations.next_operation_output_id;
        self.operations.next_operation_output_id += 1;
        self.operations.operation_outputs.push(OperationOutput {
            id,
            project_name,
            summary,
            output,
            is_error,
            undo_entry_id,
        });
        if self.operations.operation_outputs.len() > MAX_OPERATION_OUTPUTS {
            let excess = self.operations.operation_outputs.len() - MAX_OPERATION_OUTPUTS;
            self.operations.operation_outputs.drain(..excess);
        }
        cx.notify();
        id
    }

    /// Removes the report `id` once its time is up. An error stays until the
    /// user dismisses it.
    pub(super) fn schedule_operation_output_auto_hide(&mut self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_secs(OPERATION_OUTPUT_AUTO_HIDE_SECS))
                .await;
            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    let is_error = this
                        .operations
                        .operation_outputs
                        .iter()
                        .find(|output| output.id == id)
                        .is_none_or(|output| output.is_error);
                    if !is_error {
                        this.dismiss_operation_output(id, cx);
                    }
                })
                .ok();
            })
        })
        .detach();
    }

    fn dismiss_operation_output(&mut self, id: u64, cx: &mut Context<Self>) {
        self.operations
            .operation_outputs
            .retain(|output| output.id != id);
        cx.notify();
    }

    /// Take the undo entry waiting for `update`'s operation, if any. Matching
    /// the operation's kind and names keeps a stale entry from attaching to a
    /// different operation's card.
    pub(super) fn take_pending_card_undo(&mut self, update: &GitOperationUpdate) -> Option<u64> {
        let pending = self.operations.pending_card_undo.as_ref()?;
        let matches = pending.kind == update.kind
            && pending.remote_name == update.remote_name
            && pending.branch_name == update.branch_name;
        if !matches {
            return None;
        }
        self.operations
            .pending_card_undo
            .take()
            .map(|pending| pending.entry_id)
    }

    /// The stack of finished operations in the window's top-right corner,
    /// newest first. Clicking a card opens the operation's complete output in
    /// the dialog the status bar opens for a running operation.
    pub(super) fn render_operation_output_cards(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.operations.operation_outputs.is_empty() {
            return None;
        }

        let mut stack = div()
            .id("operation-output-stack")
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .w(px(380.))
            .max_w(relative(0.9))
            .v_flex()
            .gap(px(8.));
        // Newest on top, so a new report never hides behind the ones before it.
        for output in self.operations.operation_outputs.iter().rev() {
            stack = stack.child(self.render_operation_output_card(output, cx));
        }
        Some(stack.into_any_element())
    }

    /// One finished operation's card, with the bar that counts down the time
    /// it has left.
    fn render_operation_output_card(
        &self,
        output: &OperationOutput,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.colors().clone();

        let accent = if output.is_error {
            cx.status().error
        } else {
            cx.status().success
        };
        // Hover must not replace the card's surface with a translucent overlay
        // colour, or whatever is behind the card shows through it. Blending the
        // overlay into the surface keeps the result opaque.
        let hover_bg = colors
            .elevated_surface_background
            .blend(colors.ghost_element_hover);
        let icon = if output.is_error {
            IconName::XCircle
        } else {
            IconName::Check
        };
        let icon_color = if output.is_error {
            Color::Error
        } else {
            Color::Success
        };

        let id = output.id;
        let summary = operation_output_title(&output.project_name, &output.summary.translated());
        let full_output = output.output.translated();
        let first_line: SharedString = output_lines(&full_output).next().unwrap_or("").into();
        let opened = FinishedOperation {
            summary: output.summary.clone(),
            output: output.output.clone(),
            is_error: output.is_error,
        };
        let undo_entry_id = output.undo_entry_id;

        // A success hides itself when the bar runs out; an error stays until
        // dismissed, so it gets no bar. The bar is inset rather than laid along
        // the card's edge: gpui clips a child to a rectangle, so an edge-to-edge
        // strip would show square ends over the card's rounded corners.
        let countdown = (!output.is_error).then(|| {
            div()
                .absolute()
                .left(px(10.))
                .right(px(10.))
                .bottom(px(5.))
                .h(px(2.))
                .rounded(px(1.))
                .bg(colors.border)
                .child(
                    div()
                        .h_full()
                        .w(relative(1.0))
                        .rounded(px(1.))
                        .bg(accent)
                        .with_animation(
                            ElementId::NamedInteger("operation-output-countdown".into(), id),
                            Animation::new(Duration::from_secs(OPERATION_OUTPUT_AUTO_HIDE_SECS))
                                .with_max_fps(20.),
                            |bar, delta| bar.w(relative(1.0 - delta)),
                        ),
                )
        });

        div()
            .id(ElementId::NamedInteger("operation-output-card".into(), id))
            .occlude()
            .w_full()
            .v_flex()
            .gap(px(2.))
            .px(px(10.))
            .pt(px(8.))
            // Room for the countdown bar under the last line.
            .pb(px(13.))
            // Elevation supplies the surface, shadow, radius and border; the
            // accent colour comes after it, or it would be overridden.
            .elevation_3(cx)
            .border_color(accent)
            .overflow_hidden()
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .tooltip(Tooltip::text(t!("operation_progress.open.tooltip")))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_operation_output(opened.clone(), cx);
            }))
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(Icon::new(icon).size(IconSize::Small).color(icon_color))
                    .child(div().flex_1().min_w_0().child(Label::new(summary).body()))
                    .when_some(undo_entry_id, |row, entry_id| {
                        row.child(
                            Button::new(
                                ElementId::NamedInteger("operation-output-undo".into(), id),
                                t!("workspace.undo.action"),
                            )
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Transparent)
                            .color(Color::Accent)
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.dismiss_operation_output(id, cx);
                                    this.undo_entry(entry_id, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        Icon::new(IconName::Maximize)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        IconButton::new(
                            ElementId::NamedInteger("operation-output-dismiss".into(), id),
                            IconName::X,
                        )
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Transparent)
                        .color(Color::Muted)
                        .tooltip(t!("common.close"))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.dismiss_operation_output(id, cx);
                            },
                        )),
                    ),
            )
            .child(
                div().w_full().min_w_0().child(
                    Label::new(first_line)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .truncate(),
                ),
            )
            .when_some(countdown, |card, bar| card.child(bar))
    }

    /// What Pull does about uncommitted changes, as chosen in Settings.
    pub(super) fn pull_local_changes_setting(cx: &gpui::App) -> PullLocalChanges {
        cx.try_global::<rgitui_settings::SettingsState>()
            .map(|state| state.settings().pull_local_changes)
            .unwrap_or_default()
    }

    /// Run a failed operation again. `with_autostash` repeats a pull with
    /// autostash whatever it was first run with — the banner offers that when
    /// uncommitted changes are what stopped it.
    pub(super) fn retry_git_operation(
        &mut self,
        update: &GitOperationUpdate,
        with_autostash: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.active_project().cloned() else {
            self.show_toast("No active repository to retry.", ToastKind::Warning, cx);
            return;
        };

        // The checkout the operation actually ran in, carried on the update
        // itself. Resolving it here from what is being inspected *now* is
        // wrong whenever the failure arrives after the user has moved on —
        // and for a network operation, whose failure is a timeout or a
        // rejected push, arriving late is the normal case. Falling back to the
        // effective path covers operations that record no worktree.
        let worktree_path = update
            .worktree_path
            .clone()
            .unwrap_or_else(|| self.effective_worktree_path(cx));

        let local_changes = retry_pull_local_changes(
            update.pull,
            Self::pull_local_changes_setting(cx),
            with_autostash,
        );

        let handled = project.update(cx, |proj, cx| match update.kind {
            GitOperationKind::Fetch => {
                if let Some(remote_name) = update.remote_name.as_deref() {
                    proj.fetch_at(remote_name, &worktree_path, cx).detach();
                    true
                } else {
                    proj.fetch_default_at(&worktree_path, cx).detach();
                    true
                }
            }
            GitOperationKind::Pull => {
                if let Some(remote_name) = update.remote_name.as_deref() {
                    proj.pull_at(remote_name, local_changes, &worktree_path, cx)
                        .detach();
                    true
                } else {
                    proj.pull_default_at(local_changes, &worktree_path, cx)
                        .detach();
                    true
                }
            }
            GitOperationKind::Push | GitOperationKind::ForcePush => {
                let force = update.kind == GitOperationKind::ForcePush;
                if let Some(remote_name) = update.remote_name.as_deref() {
                    proj.push_at(remote_name, force, &worktree_path, cx)
                        .detach();
                    true
                } else {
                    proj.push_default_at(force, &worktree_path, cx).detach();
                    true
                }
            }
            GitOperationKind::Checkout => {
                if let Some(branch_name) = update.branch_name.as_deref() {
                    proj.checkout_branch(branch_name, cx).detach();
                    true
                } else {
                    false
                }
            }
            GitOperationKind::Merge => {
                if let Some(branch_name) = update.branch_name.as_deref() {
                    proj.merge_branch(branch_name, cx).detach();
                    true
                } else {
                    false
                }
            }
            GitOperationKind::RemoveRemote => {
                if let Some(remote_name) = update.remote_name.as_deref() {
                    proj.remove_remote(remote_name, cx).detach();
                    true
                } else {
                    false
                }
            }
            _ => false,
        });

        if !handled {
            self.show_toast(
                "This operation cannot be retried automatically.",
                ToastKind::Info,
                cx,
            );
        } else {
            self.operations.last_failed_git_operation = None;
        }
    }
}

/// The corner card's title: the repository the operation ran in, then what it
/// did. The stack is shared by every open repository, so the name comes first.
fn operation_output_title(project_name: &str, summary: &str) -> SharedString {
    format!("{project_name} · {summary}").into()
}

/// How a retried pull should treat uncommitted changes.
///
/// A pull that ran with autostash is retried with it: the user may have asked
/// for it explicitly, against the setting, and a pull lost to a timeout should
/// not come back as a plain one that their changes then block. Anything else
/// follows the setting as it stands now, so changing it and pressing Retry
/// does what was just chosen.
fn retry_pull_local_changes(
    attempt: Option<PullAttempt>,
    setting: PullLocalChanges,
    with_autostash: bool,
) -> PullLocalChanges {
    let ran_with_autostash =
        attempt.is_some_and(|attempt| attempt.local_changes == PullLocalChanges::Autostash);
    if with_autostash || ran_with_autostash {
        PullLocalChanges::Autostash
    } else {
        setting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_operation_names_its_repository_first() {
        assert_eq!(
            operation_output_title("rgitui", "Pushed 'main' to 'origin/main'").as_ref(),
            "rgitui · Pushed 'main' to 'origin/main'"
        );
    }

    fn attempt(local_changes: PullLocalChanges) -> Option<PullAttempt> {
        Some(PullAttempt {
            local_changes,
            blocked_by_local_changes: false,
        })
    }

    #[test]
    fn a_pull_that_ran_with_autostash_is_retried_with_it() {
        assert_eq!(
            retry_pull_local_changes(
                attempt(PullLocalChanges::Autostash),
                PullLocalChanges::RequireClean,
                false
            ),
            PullLocalChanges::Autostash,
            "an explicit autostash pull must not be retried as the setting's plain one"
        );
    }

    #[test]
    fn any_other_pull_is_retried_with_the_setting_as_it_stands() {
        for ran_with in [
            None,
            attempt(PullLocalChanges::GitDecides),
            attempt(PullLocalChanges::RequireClean),
        ] {
            for setting in [
                PullLocalChanges::GitDecides,
                PullLocalChanges::Autostash,
                PullLocalChanges::RequireClean,
            ] {
                assert_eq!(retry_pull_local_changes(ran_with, setting, false), setting);
            }
        }
    }

    #[test]
    fn retrying_with_autostash_overrides_the_setting() {
        assert_eq!(
            retry_pull_local_changes(
                attempt(PullLocalChanges::RequireClean),
                PullLocalChanges::RequireClean,
                true
            ),
            PullLocalChanges::Autostash
        );
    }
}
