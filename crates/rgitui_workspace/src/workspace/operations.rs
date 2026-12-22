use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    div, px, relative, Animation, AnimationExt, ClickEvent, Context, ElementId, Entity,
    MouseButton, MouseDownEvent, SharedString,
};
use rgitui_git::{
    GitOperationKind, GitOperationState, GitOperationUpdate, GitProject, NetworkProgress,
    PullAttempt, PullLocalChanges,
};
use rgitui_i18n::{msg, t, Message};
use rgitui_theme::{ActiveTheme, Color, StyledExt, ThemeColors};
use rgitui_ui::{
    overlay_card, scrollable, Button, ButtonSize, ButtonStyle, Icon, IconButton, IconName,
    IconSize, Label, LabelSize, Spinner, SpinnerSize, Tooltip,
};

use crate::operation_progress_dialog::{
    output_lines, FinishedOperation, OperationProgress, RunningOperation,
};
use crate::repo_clone_dialog::repo_name_from_url;
use crate::time::format_elapsed;
use crate::{ToastKind, Toolbar};

use super::{ActiveOperation, OperationOutput, Workspace, OPERATION_OUTPUT_AUTO_HIDE_SECS};

/// How many of a finished report's cards stay in the corner at once. A new one
/// pushes the oldest out, so a run of operations cannot fill the window. The
/// report itself stays in the background-task list.
const MAX_OPERATION_OUTPUTS: usize = 5;

/// How many finished operations the background-task list keeps. Older reports
/// are dropped so a long session's history stays a list rather than a log.
const MAX_FINISHED_TASKS: usize = 20;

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

    /// Opens where a running operation reports its progress: a clone returns
    /// to the clone dialog with its progress bar, everything else opens the
    /// live-output dialog.
    pub(super) fn open_running_operation(
        &mut self,
        operation: RunningOperation,
        cx: &mut Context<Self>,
    ) {
        if operation.kind == GitOperationKind::Clone {
            if let (Some(url), Some(path)) = (
                operation.remote_name.clone(),
                operation.worktree_path.clone(),
            ) {
                self.dialogs.repo_clone_dialog.update(cx, |dialog, cx| {
                    dialog.show_clone_progress(
                        url,
                        path,
                        operation.progress.clone(),
                        operation.started_at,
                        cx,
                    );
                });
                return;
            }
        }
        self.open_operation_progress(operation, cx);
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

    /// Opens or closes the list of every running and recently finished
    /// background task.
    pub(super) fn toggle_background_tasks(&mut self, cx: &mut Context<Self>) {
        self.operations.background_tasks_open = !self.operations.background_tasks_open;
        if self.operations.background_tasks_open {
            self.operations.background_tasks_pending_focus = true;
        }
        cx.notify();
    }

    /// Closes the background-task list if it is open.
    pub(super) fn dismiss_background_tasks(&mut self, cx: &mut Context<Self>) {
        if self.operations.background_tasks_open {
            self.operations.background_tasks_open = false;
            cx.notify();
        }
    }

    /// The drop-down under the title bar's background-task button: every
    /// running operation, then every recently finished report. Clicking a row
    /// opens its live details or its complete output.
    pub(super) fn render_background_tasks(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.operations.background_tasks_open {
            return None;
        }
        let colors = cx.colors().clone();
        let running: Vec<(String, RunningOperation, bool)> = self
            .operations
            .active_operations
            .iter()
            .rev()
            .map(|active| {
                let can_cancel = active
                    .project
                    .read(cx)
                    .can_cancel_operation(active.update.id);
                (
                    active.project_name.clone(),
                    RunningOperation {
                        project: active.project.clone(),
                        id: active.update.id,
                        kind: active.update.kind,
                        summary: active.update.summary.clone(),
                        started_at: active.started_at,
                        remote_name: active.update.remote_name.clone(),
                        branch_name: active.update.branch_name.clone(),
                        worktree_path: active.update.worktree_path.clone(),
                        progress: active.update.progress.clone(),
                    },
                    can_cancel,
                )
            })
            .collect();
        // Every finished report is listed, including the ones whose card has
        // already counted down out of the corner. A success stays until the
        // user dismisses it or clears the finished tasks.
        let finished: Vec<(u64, String, FinishedOperation, Option<NetworkProgress>)> = self
            .operations
            .operation_outputs
            .iter()
            .rev()
            .map(|output| {
                (
                    output.id,
                    output.project_name.clone(),
                    FinishedOperation {
                        summary: output.summary.clone(),
                        output: output.output.clone(),
                        is_error: output.is_error,
                    },
                    output.progress.clone(),
                )
            })
            .collect();
        let has_finished = !finished.is_empty();

        let mut list = div()
            .id("background-tasks-list")
            .v_flex()
            .w_full()
            .max_h(px(400.))
            .p_1p5()
            .gap(px(2.));
        if running.is_empty() && finished.is_empty() {
            list = list.child(
                div().px(px(8.)).py(px(14.)).child(
                    Label::new(t!("background_tasks.empty"))
                        .body()
                        .color(Color::Muted),
                ),
            );
        } else {
            if !running.is_empty() {
                list = list.child(Self::background_tasks_header(t!(
                    "background_tasks.running"
                )));
                for (index, (project_name, operation, can_cancel)) in
                    running.into_iter().enumerate()
                {
                    list = list.child(self.render_background_running_row(
                        index,
                        &project_name,
                        operation,
                        can_cancel,
                        &colors,
                        cx,
                    ));
                }
            }
            if has_finished {
                list = list.child(Self::background_tasks_header(t!(
                    "background_tasks.finished"
                )));
                for (index, (id, project_name, operation, progress)) in
                    finished.into_iter().enumerate()
                {
                    list = list.child(self.render_background_finished_row(
                        index,
                        id,
                        &project_name,
                        operation,
                        progress,
                        &colors,
                        cx,
                    ));
                }
            }
        }

        let header =
            div()
                .h_flex()
                .w_full()
                .flex_shrink_0()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .border_b_1()
                .border_color(colors.border)
                .child(
                    Icon::new(IconName::Terminal)
                        .size(IconSize::Small)
                        .color(Color::Muted),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(t!("background_tasks.title")).title()),
                )
                .child(
                    IconButton::new("background-tasks-close", IconName::X)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Transparent)
                        .color(Color::Muted)
                        .tooltip(t!("common.close"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.dismiss_background_tasks(cx)
                        })),
                );

        let mut card = overlay_card("background-tasks-panel", cx)
            .absolute()
            .top(px(6.))
            .right(px(8.))
            .w(px(380.))
            .max_w(relative(0.95))
            .child(header)
            .child(scrollable("background-tasks-scroll", list));
        // Completed tasks stay in the list until this clears them. Clicking it
        // does not close the panel: running tasks, if any, are still on show.
        if has_finished {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p_1p5()
                    .border_t_1()
                    .border_color(colors.border)
                    .child(
                        Button::new(
                            "background-tasks-clear-finished",
                            t!("background_tasks.clear_finished"),
                        )
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Subtle)
                        .full_width()
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| this.clear_finished_operations(cx),
                        )),
                    ),
            );
        }

        Some(
            div()
                .id("background-tasks-backdrop")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .track_focus(&self.focus.background_tasks_focus)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.dismiss_background_tasks(cx)
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn background_tasks_header(label: SharedString) -> impl IntoElement {
        div().px(px(8.)).pt(px(6.)).pb(px(2.)).child(
            Label::new(label)
                .size(LabelSize::XSmall)
                .color(Color::Muted),
        )
    }

    fn render_background_running_row(
        &self,
        index: usize,
        project_name: &str,
        operation: RunningOperation,
        can_cancel: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let title = operation_output_title(project_name, &operation.summary.translated());
        let detail: Option<SharedString> = operation.progress.as_ref().map(|progress| {
            progress
                .lines()
                .last()
                .cloned()
                .map(SharedString::from)
                .unwrap_or_else(|| t!("operation_progress.waiting"))
        });
        let elapsed = format_elapsed(operation.started_at.elapsed());
        let cancel_target = can_cancel.then(|| (operation.project.clone(), operation.id));
        let opened = operation;
        div()
            .id(ElementId::NamedInteger(
                "background-task-running".into(),
                index as u64,
            ))
            .h_flex()
            .w_full()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded_medium()
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_running_operation(opened.clone(), cx);
                this.dismiss_background_tasks(cx);
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .child(Spinner::new().size(SpinnerSize::Small)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap(px(2.))
                    .child(Label::new(title).body().truncate())
                    .when_some(detail, |col, detail| {
                        col.child(
                            Label::new(detail)
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .truncate(),
                        )
                    }),
            )
            .child(
                Label::new(elapsed)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .when_some(cancel_target, |row, (project, id)| {
                row.child(
                    IconButton::new(
                        ElementId::NamedInteger("background-task-stop".into(), index as u64),
                        IconName::X,
                    )
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Transparent)
                    .color(Color::Muted)
                    .tooltip(t!("background_tasks.stop.tooltip"))
                    .on_click(cx.listener(
                        move |_this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            project.update(cx, |project, _| project.cancel_operation(id));
                        },
                    )),
                )
            })
            .child(
                Icon::new(IconName::Maximize)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
    }

    fn render_background_finished_row(
        &self,
        index: usize,
        id: u64,
        project_name: &str,
        operation: FinishedOperation,
        progress: Option<NetworkProgress>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let icon = if operation.is_error {
            IconName::XCircle
        } else {
            IconName::Check
        };
        let icon_color = if operation.is_error {
            Color::Error
        } else {
            Color::Success
        };
        let fill_color = if operation.is_error {
            cx.status().error
        } else {
            cx.status().success
        };
        let title = operation_output_title(project_name, &operation.summary.translated());
        let output = operation.output.translated();
        let detail: SharedString = output_lines(&output).next().unwrap_or("").into();
        // A task that reported progress keeps its bar once finished: filled for
        // a success, stopped where git gave up for a failure.
        let bar = progress.and_then(|progress| {
            let fraction = if operation.is_error {
                progress.fraction()?
            } else {
                1.
            };
            Some(
                div()
                    .h(px(4.))
                    .w_full()
                    .rounded_small()
                    .overflow_hidden()
                    .bg(colors.border_variant)
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .rounded_small()
                            .bg(fill_color),
                    ),
            )
        });
        let opened = operation;
        div()
            .id(ElementId::NamedInteger(
                "background-task-finished".into(),
                index as u64,
            ))
            .v_flex()
            .w_full()
            .gap(px(4.))
            .px(px(8.))
            .py(px(6.))
            .rounded_medium()
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_operation_output(opened.clone(), cx);
                this.dismiss_background_tasks(cx);
            }))
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .gap(px(8.))
                    .child(Icon::new(icon).size(IconSize::Small).color(icon_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .v_flex()
                            .gap(px(2.))
                            .child(Label::new(title).body().truncate())
                            .child(
                                Label::new(detail)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted)
                                    .truncate(),
                            ),
                    )
                    .child(
                        Icon::new(IconName::Maximize)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        IconButton::new(
                            ElementId::NamedInteger("background-task-dismiss".into(), index as u64),
                            IconName::X,
                        )
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Transparent)
                        .color(Color::Muted)
                        .tooltip(t!("common.dismiss"))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.dismiss_operation_output(id, cx);
                            },
                        )),
                    ),
            )
            .when_some(bar, |row, bar| row.child(bar))
    }

    /// Applies an operation update from `project` to the workspace's shared
    /// operation state: the status bar's running list, the failure banner and
    /// the finished reports in the corner. `toolbar` is the owning tab's
    /// toolbar, when the project is open in one.
    pub(super) fn apply_operation_update(
        &mut self,
        project: &Entity<GitProject>,
        toolbar: Option<&Entity<Toolbar>>,
        update: &GitOperationUpdate,
        cx: &mut Context<Self>,
    ) {
        let is_running = update.state == GitOperationState::Running;
        let operation_id = update.id;
        let project_id = project.entity_id();
        // A dialog showing this operation has nothing left to show once it
        // ends: the outcome is reported the way every other outcome is.
        if !is_running {
            self.overlays.operation_progress.update(cx, |dialog, cx| {
                dialog.hide_if(project_id, operation_id, cx);
            });
        }
        // An automatic fetch stays quiet when it works and reports a failure
        // once, not on every interval.
        let announce = self.observe_network_operation(project, update, cx);
        // Everything kept past this event holds the `Message` and translates it
        // when drawn; only the toasts, which are gone in seconds, are
        // translated here.
        let failure = match &update.details {
            Some(details) => msg!(
                "workspace.operation.failure",
                summary = &update.summary,
                details = details
            ),
            None => update.summary.clone(),
        };
        // The corner stack is shared by every open repository, so each report
        // names the one its operation ran in. A clone runs through the current
        // tab or an empty stand-in, so it is named after its remote instead.
        let project_name = operation_project_name(project.read(cx).repo_name(), update);
        // A terminal update carries no progress handle, so take the one the
        // running task held: the completed row draws the bar it filled from it.
        let finished_progress = self
            .operations
            .active_operations
            .iter()
            .find(|op| op.project.entity_id() == project_id && op.update.id == operation_id)
            .and_then(|op| op.update.progress.clone());

        match update.state {
            GitOperationState::Running => {
                self.set_status_message(update.summary.clone(), cx);
                if update.kind == GitOperationKind::Clone {
                    if let (Some(url), Some(path), Some(progress)) = (
                        update.remote_name.as_deref(),
                        update.worktree_path.as_deref(),
                        update.progress.clone(),
                    ) {
                        self.dialogs.repo_clone_dialog.update(cx, |dialog, cx| {
                            dialog.set_clone_progress(url, path, progress, cx)
                        });
                    }
                }
                self.operations.active_git_operation = Some(update.clone());
                self.operations.active_operations.push(ActiveOperation {
                    project: project.clone(),
                    project_name: project_name.clone(),
                    update: update.clone(),
                    started_at: Instant::now(),
                });
                // No toast: the status bar reports the operation while it runs,
                // and the outcome gets one when it finishes.
            }
            GitOperationState::Succeeded => {
                self.operations.active_operations.retain(|op| {
                    !(op.project.entity_id() == project_id && op.update.id == operation_id)
                });
                if matches!(
                    update.kind,
                    GitOperationKind::Fetch
                        | GitOperationKind::Pull
                        | GitOperationKind::UpdateBranch
                ) {
                    self.note_fetched(project);
                }
                self.set_status_message(update.summary.clone(), cx);
                if self
                    .operations
                    .active_git_operation
                    .as_ref()
                    .is_some_and(|op| op.id == operation_id)
                {
                    self.operations.active_git_operation = None;
                }
                if self
                    .operations
                    .last_failed_git_operation
                    .as_ref()
                    .is_some_and(|op| update.kind.settles(op.kind))
                {
                    self.operations.last_failed_git_operation = None;
                }
                // The card in the corner reports the outcome and its output; a
                // toast would say the same thing a second time, at the other end
                // of the window.
                let card_undo = self.take_pending_card_undo(update);
                let reported = if let Some(details) = update
                    .details
                    .as_ref()
                    .filter(|details| announce && !details.translated().is_empty())
                {
                    let id = self.push_operation_output(
                        project_name,
                        update.summary.clone(),
                        details.clone(),
                        false,
                        finished_progress,
                        card_undo,
                        cx,
                    );
                    self.schedule_operation_output_auto_hide(id, cx);
                    true
                } else {
                    false
                };
                if announce && !reported {
                    self.show_toast(update.summary.translated(), ToastKind::Success, cx);
                }
            }
            GitOperationState::Failed => {
                self.operations.active_operations.retain(|op| {
                    !(op.project.entity_id() == project_id && op.update.id == operation_id)
                });
                if self
                    .operations
                    .active_git_operation
                    .as_ref()
                    .is_some_and(|op| op.id == operation_id)
                {
                    self.operations.active_git_operation = None;
                }
                self.operations.last_failed_git_operation = Some(update.clone());
                // The operation did not happen, so the reversal it would have
                // offered must not stay in the stack.
                if let Some(entry_id) = self.take_pending_card_undo(update) {
                    self.undo_stack.remove(entry_id);
                }
                if announce {
                    self.set_status_message(failure.clone(), cx);
                    let error_output = update.details.clone().unwrap_or_else(|| failure.clone());
                    // The corner card reports it, next to the banner that offers
                    // the retry; a toast as well would say the same thing a third
                    // time.
                    self.push_operation_output(
                        project_name,
                        update.summary.clone(),
                        error_output,
                        true,
                        finished_progress,
                        None,
                        cx,
                    );
                }
            }
            // Stopped on request: said plainly, with no failure banner or retry,
            // since nothing went wrong.
            GitOperationState::Cancelled => {
                self.operations.active_operations.retain(|op| {
                    !(op.project.entity_id() == project_id && op.update.id == operation_id)
                });
                if self
                    .operations
                    .active_git_operation
                    .as_ref()
                    .is_some_and(|op| op.id == operation_id)
                {
                    self.operations.active_git_operation = None;
                }
                self.set_status_message(update.summary.clone(), cx);
                // Cancelled, so there is nothing to reverse.
                if let Some(entry_id) = self.take_pending_card_undo(update) {
                    self.undo_stack.remove(entry_id);
                }
                if announce {
                    self.show_toast(update.summary.translated(), ToastKind::Info, cx);
                }
            }
        }

        if let Some(toolbar) = toolbar {
            toolbar.update(cx, |tb, cx| {
                tb.set_fetching(is_running && update.kind == GitOperationKind::Fetch, cx);
                tb.set_pulling(
                    is_running
                        && matches!(
                            update.kind,
                            GitOperationKind::Pull | GitOperationKind::UpdateBranch
                        ),
                    cx,
                );
                tb.set_pushing(is_running && update.kind.is_push(), cx);
            });
        }
        // The title bar's task count and the open background-task list read
        // the operation state this update just changed.
        cx.notify();
    }

    /// Adds a finished operation's report to the background-task list and the
    /// corner stack, and returns the id its elements and timer are keyed on.
    pub(super) fn push_operation_output(
        &mut self,
        project_name: String,
        summary: Message,
        output: Message,
        is_error: bool,
        progress: Option<NetworkProgress>,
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
            progress,
            card_hidden: false,
            undo_entry_id,
        });
        // The list keeps a session's history, but not without end.
        if self.operations.operation_outputs.len() > MAX_FINISHED_TASKS {
            let excess = self.operations.operation_outputs.len() - MAX_FINISHED_TASKS;
            self.operations.operation_outputs.drain(..excess);
        }
        // A card still counting down in the corner: a new one pushes the oldest
        // off the stack. Its report stays in the list.
        hide_overflowing_cards(&mut self.operations.operation_outputs);
        cx.notify();
        id
    }

    /// Clears every finished task from the background-task list, whether its
    /// corner card is still counting down or already gone.
    pub(super) fn clear_finished_operations(&mut self, cx: &mut Context<Self>) {
        if self.operations.operation_outputs.is_empty() {
            return;
        }
        self.operations.operation_outputs.clear();
        cx.notify();
    }

    /// Takes the report `id` out of the corner once its time is up. The report
    /// stays in the background-task list; an error's card stays in the corner
    /// until the user dismisses it.
    pub(super) fn schedule_operation_output_auto_hide(&mut self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_secs(OPERATION_OUTPUT_AUTO_HIDE_SECS))
                .await;
            cx.update(|cx| {
                this.update(cx, |this, cx| {
                    let Some(output) = this
                        .operations
                        .operation_outputs
                        .iter_mut()
                        .find(|output| output.id == id)
                    else {
                        return;
                    };
                    if !output.is_error {
                        output.card_hidden = true;
                        cx.notify();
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
    /// newest first. On the home screen, where there is no status bar, running
    /// operations sit above them so a clone minimized to the background stays
    /// visible and opens its details when clicked. Clicking a finished card
    /// opens the operation's complete output in the dialog the status bar opens
    /// for a running operation.
    pub(super) fn render_operation_output_cards(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let show_running = self.home_shown();
        // A report whose card has counted down stays in the background-task
        // list, but draws nothing in the corner.
        let has_cards = self
            .operations
            .operation_outputs
            .iter()
            .any(|output| !output.card_hidden);
        if !has_cards && !(show_running && !self.operations.active_operations.is_empty()) {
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
        if show_running {
            for (index, active) in self.operations.active_operations.iter().rev().enumerate() {
                stack = stack.child(self.render_running_operation_card(active, index, cx));
            }
        }
        // Newest on top, so a new report never hides behind the ones before it.
        for output in self.operations.operation_outputs.iter().rev() {
            if !output.card_hidden {
                stack = stack.child(self.render_operation_output_card(output, cx));
            }
        }
        Some(stack.into_any_element())
    }

    /// One running operation's card, used where there is no status bar to
    /// report it. Clicking opens its live details.
    fn render_running_operation_card(
        &self,
        active: &ActiveOperation,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.colors().clone();
        let accent = cx.status().info;
        // Blending the hover overlay into the surface keeps the card opaque;
        // see `render_operation_output_card`.
        let hover_bg = colors
            .elevated_surface_background
            .blend(colors.ghost_element_hover);
        let operation = RunningOperation {
            project: active.project.clone(),
            id: active.update.id,
            kind: active.update.kind,
            summary: active.update.summary.clone(),
            started_at: active.started_at,
            remote_name: active.update.remote_name.clone(),
            branch_name: active.update.branch_name.clone(),
            worktree_path: active.update.worktree_path.clone(),
            progress: active.update.progress.clone(),
        };
        let summary: SharedString = active.update.summary.translated();
        let elapsed = format_elapsed(active.started_at.elapsed());

        div()
            .id(ElementId::NamedInteger(
                "running-operation-card".into(),
                index as u64,
            ))
            .occlude()
            .w_full()
            .h_flex()
            .gap(px(6.))
            .px(px(10.))
            .py(px(8.))
            .elevation_3(cx)
            .border_color(accent)
            .overflow_hidden()
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .tooltip(Tooltip::text(t!("operation_progress.open.tooltip")))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_running_operation(operation.clone(), cx);
            }))
            .child(Spinner::new().size(SpinnerSize::Small))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(summary).body().truncate()),
            )
            .child(
                Label::new(elapsed)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(
                Icon::new(IconName::Maximize)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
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
            GitOperationKind::UpdateBranch => {
                if let Some(branch_name) = update.branch_name.as_deref() {
                    let is_current =
                        proj.head_branch_at(&worktree_path).as_deref() == Some(branch_name);
                    if is_current {
                        proj.pull_default_at(local_changes, &worktree_path, cx)
                            .detach();
                    } else {
                        proj.update_branch_at(branch_name, &worktree_path, cx)
                            .detach();
                    }
                    true
                } else {
                    false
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

/// Hides the oldest corner cards until no more than [`MAX_OPERATION_OUTPUTS`]
/// stay in the corner. The reports themselves are kept: the background-task
/// list still shows every finished task.
fn hide_overflowing_cards(outputs: &mut [OperationOutput]) {
    let mut visible = outputs.iter().filter(|output| !output.card_hidden).count();
    for output in outputs.iter_mut() {
        if visible <= MAX_OPERATION_OUTPUTS {
            break;
        }
        if !output.card_hidden {
            output.card_hidden = true;
            visible -= 1;
        }
    }
}

/// The corner card's title: the repository the operation ran in, then what it
/// did. The stack is shared by every open repository, so the name comes first.
fn operation_output_title(project_name: &str, summary: &str) -> SharedString {
    format!("{project_name} · {summary}").into()
}

/// The name a background-task row or report shows for its operation: a clone
/// is named after the folder it was cloned into (the user may have renamed
/// it, e.g. a mirror or fork), falling back to the last segment of its remote
/// URL; everything else after the repository it ran in.
fn operation_project_name(project_name: &str, update: &GitOperationUpdate) -> String {
    if update.kind == GitOperationKind::Clone {
        if let Some(name) = update
            .worktree_path
            .as_deref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
        {
            return name.to_string();
        }
        if let Some(name) = update.remote_name.as_deref().and_then(repo_name_from_url) {
            return name;
        }
    }
    project_name.to_string()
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

    fn operation_update(kind: GitOperationKind, remote_name: Option<&str>) -> GitOperationUpdate {
        GitOperationUpdate {
            id: 1,
            kind,
            state: GitOperationState::Running,
            summary: Message::verbatim("summary"),
            details: None,
            remote_name: remote_name.map(str::to_string),
            branch_name: None,
            worktree_path: None,
            retryable: false,
            pull: None,
            progress: None,
            failure: None,
        }
    }

    #[test]
    fn a_clone_is_named_after_its_destination_folder() {
        let mut update = operation_update(
            GitOperationKind::Clone,
            Some("git@github.com:Koimsure/c001apk.git"),
        );
        update.worktree_path = Some(r"C:\Develop\project\00_AI\refproj\Arke".into());
        assert_eq!(
            operation_project_name("rgitui", &update),
            "Arke",
            "the destination folder the user chose wins over the remote URL"
        );
    }

    #[test]
    fn a_clone_is_named_after_the_last_segment_of_its_remote() {
        let update = operation_update(
            GitOperationKind::Clone,
            Some("https://github.com/user/opencode.git"),
        );
        assert_eq!(
            operation_project_name("rgitui", &update),
            "opencode",
            "a clone must not borrow the name of the tab it was started from"
        );
    }

    #[test]
    fn a_clone_without_a_usable_remote_falls_back_to_the_project_name() {
        let update = operation_update(GitOperationKind::Clone, None);
        assert_eq!(operation_project_name("rgitui", &update), "rgitui");
    }

    #[test]
    fn other_operations_keep_the_repository_name() {
        let update = operation_update(GitOperationKind::Fetch, Some("origin"));
        assert_eq!(operation_project_name("rgitui", &update), "rgitui");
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

    fn finished_operation(id: u64) -> OperationOutput {
        OperationOutput {
            id,
            project_name: "rgitui".to_string(),
            summary: Message::verbatim("summary"),
            output: Message::verbatim("output"),
            is_error: false,
            progress: None,
            card_hidden: false,
            undo_entry_id: None,
        }
    }

    #[test]
    fn the_corner_keeps_the_newest_cards_but_the_list_keeps_every_report() {
        let count = MAX_OPERATION_OUTPUTS + 3;
        let mut outputs: Vec<OperationOutput> = (0..count as u64).map(finished_operation).collect();

        hide_overflowing_cards(&mut outputs);

        assert_eq!(
            outputs.len(),
            count,
            "hiding a card must not drop its report from the list"
        );
        let visible: Vec<u64> = outputs
            .iter()
            .filter(|output| !output.card_hidden)
            .map(|output| output.id)
            .collect();
        assert_eq!(
            visible,
            (3..count as u64).collect::<Vec<_>>(),
            "the newest cards stay in the corner"
        );
    }

    #[test]
    fn a_card_that_already_expired_is_not_brought_back() {
        let mut outputs: Vec<OperationOutput> = (0..MAX_OPERATION_OUTPUTS as u64)
            .map(finished_operation)
            .collect();
        outputs[1].card_hidden = true;

        let next = MAX_OPERATION_OUTPUTS as u64;
        outputs.push(finished_operation(next));
        outputs.push(finished_operation(next + 1));
        hide_overflowing_cards(&mut outputs);

        assert!(
            outputs[1].card_hidden,
            "an expired card stays out of the corner when a new task finishes"
        );
        assert!(
            outputs.iter().filter(|output| !output.card_hidden).count() <= MAX_OPERATION_OUTPUTS
        );
    }
}
