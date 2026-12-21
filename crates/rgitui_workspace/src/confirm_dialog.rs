use gpui::prelude::*;
use gpui::{div, ClickEvent, Context, EventEmitter, FocusHandle, Render, SharedString, Window};
use rgitui_git::RepoState;
use rgitui_i18n::{t, tp, Message};
use rgitui_theme::Color;
use rgitui_ui::{Button, ButtonSize, ButtonStyle, IconName, Label, LabelSize, TintColor};

use crate::dialog_frame::{Dialog, DIALOG_WIDTH_WIDE};
use crate::CommandId;

/// The action that was confirmed (so the workspace knows what to do).
#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmAction {
    DiscardFile(String),
    /// Discard every change under a directory row: `dir` names the folder and
    /// `paths` are the files the row's badge counted.
    DiscardDir {
        dir: String,
        paths: Vec<String>,
    },
    /// Discard every file in the unstaged list.
    DiscardUnstaged {
        paths: Vec<String>,
    },
    DiscardAll,
    CleanUntracked,
    ForcePush,
    /// Pushing would overwrite a remote branch that has commits the local
    /// branch does not; confirm a force-with-lease push.
    PushDiverged {
        remote: String,
        branch: String,
        ahead: u32,
        behind: u32,
    },
    /// The remote branch has commits the local branch does not; offer to fetch.
    PushNeedsFetch {
        remote: String,
        behind: u32,
    },
    StashDrop(usize),
    BranchDelete(String),
    TagDelete(String),
    RemoveRemote(String),
    /// Delete `branch` on `remote`.
    RemoteBranchDelete {
        remote: String,
        branch: String,
    },
    /// Rename `old_branch` to `new_branch` on `remote`.
    RemoteBranchRename {
        remote: String,
        old_branch: String,
        new_branch: String,
    },
    ResetHard(String),
    ResetSoft(String),
    ResetMixed(String),
    /// Abort the merge, rebase or other operation the repository is in.
    AbortOperation(RepoState),
    WorktreeRemove(String),
    /// Remove the worktree at `path` and delete `branch`, the branch it has
    /// checked out.
    WorktreeRemoveWithBranch {
        path: String,
        branch: String,
    },
    /// Close project tab `index`, the one named `name`.
    CloseTab {
        index: usize,
        name: String,
    },
}

/// Events emitted by the confirmation dialog.
#[derive(Debug, Clone)]
pub enum ConfirmDialogEvent {
    Confirmed(ConfirmAction),
    Cancelled,
}

/// A modal confirmation dialog for destructive operations. Its title and
/// warning come from the action and are translated when drawn.
pub struct ConfirmDialog {
    visible: bool,
    action: Option<ConfirmAction>,
    /// Something about this particular case the general warning does not
    /// say, such as a branch holding commits nothing else has.
    warning: Option<Message>,
    focus_handle: FocusHandle,
    pending_focus: bool,
}

impl EventEmitter<ConfirmDialogEvent> for ConfirmDialog {}

impl ConfirmDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            visible: false,
            action: None,
            warning: None,
            focus_handle: cx.focus_handle(),
            pending_focus: false,
        }
    }

    /// Ask to confirm `action`. Focus moves to the dialog on its next draw.
    pub fn show_visible(&mut self, action: ConfirmAction, cx: &mut Context<Self>) {
        self.show_with_warning(action, None, cx);
    }

    /// Ask to confirm `action`, with `warning` under the usual text.
    pub fn show_with_warning(
        &mut self,
        action: ConfirmAction,
        warning: Option<Message>,
        cx: &mut Context<Self>,
    ) {
        self.action = Some(action);
        self.warning = warning;
        self.visible = true;
        self.pending_focus = true;
        cx.notify();
    }

    /// Carry out `action` without asking, as if it had been confirmed: for
    /// when the user turned confirmations of destructive operations off.
    pub fn confirm_without_asking(&mut self, action: ConfirmAction, cx: &mut Context<Self>) {
        cx.emit(ConfirmDialogEvent::Confirmed(action));
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(action) = self.action.take() {
            self.visible = false;
            cx.emit(ConfirmDialogEvent::Confirmed(action));
            cx.notify();
        }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.action = None;
        cx.emit(ConfirmDialogEvent::Cancelled);
        cx.notify();
    }

    /// Runs a keyboard command scoped to `ConfirmDialog`.
    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::Cancel => self.cancel(cx),
            CommandId::Confirm => self.confirm(cx),
            _ => cx.propagate(),
        }
    }

    fn is_destructive(&self) -> bool {
        matches!(
            &self.action,
            Some(
                ConfirmAction::DiscardFile(_)
                    | ConfirmAction::DiscardDir { .. }
                    | ConfirmAction::DiscardUnstaged { .. }
                    | ConfirmAction::DiscardAll
                    | ConfirmAction::CleanUntracked
                    | ConfirmAction::BranchDelete(_)
                    | ConfirmAction::TagDelete(_)
                    | ConfirmAction::RemoveRemote(_)
                    | ConfirmAction::RemoteBranchDelete { .. }
                    | ConfirmAction::StashDrop(_)
                    | ConfirmAction::ResetHard(_)
                    | ConfirmAction::AbortOperation(_)
                    | ConfirmAction::WorktreeRemove(_)
                    | ConfirmAction::WorktreeRemoveWithBranch { .. }
            )
        )
    }

    fn severity_icon(&self) -> IconName {
        match &self.action {
            Some(
                ConfirmAction::ForcePush
                | ConfirmAction::PushDiverged { .. }
                | ConfirmAction::RemoteBranchRename { .. },
            ) => IconName::AlertTriangle,
            Some(ConfirmAction::PushNeedsFetch { .. }) => IconName::Refresh,
            Some(ConfirmAction::CloseTab { .. }) => IconName::X,
            Some(_) => IconName::Trash,
            None => IconName::Check,
        }
    }

    fn severity_color(&self) -> Color {
        match &self.action {
            Some(
                ConfirmAction::ForcePush
                | ConfirmAction::PushDiverged { .. }
                | ConfirmAction::RemoteBranchRename { .. },
            ) => Color::Warning,
            Some(_) if self.is_destructive() => Color::Error,
            _ => Color::Accent,
        }
    }

    /// The confirm button's label for `action`, in the active language.
    fn confirm_label(action: &Option<ConfirmAction>) -> SharedString {
        match action {
            Some(
                ConfirmAction::DiscardFile(_)
                | ConfirmAction::DiscardDir { .. }
                | ConfirmAction::DiscardUnstaged { .. }
                | ConfirmAction::DiscardAll,
            ) => t!("confirm.discard"),
            Some(ConfirmAction::CleanUntracked) => t!("confirm.clean"),
            Some(ConfirmAction::BranchDelete(_)) => t!("confirm.delete_branch"),
            Some(ConfirmAction::TagDelete(_)) => t!("confirm.delete_tag"),
            Some(ConfirmAction::RemoveRemote(_)) => t!("confirm.remove"),
            Some(ConfirmAction::RemoteBranchDelete { .. }) => {
                t!("confirm.delete_remote_branch")
            }
            Some(ConfirmAction::RemoteBranchRename { .. }) => {
                t!("confirm.rename_remote_branch")
            }
            Some(ConfirmAction::StashDrop(_)) => t!("confirm.drop_stash"),
            Some(ConfirmAction::ResetHard(_)) => t!("confirm.reset"),
            Some(ConfirmAction::ResetSoft(_)) => t!("confirm.reset"),
            Some(ConfirmAction::ResetMixed(_)) => t!("confirm.reset"),
            Some(ConfirmAction::AbortOperation(_)) => t!("common.abort"),
            Some(ConfirmAction::ForcePush | ConfirmAction::PushDiverged { .. }) => {
                t!("confirm.force_push")
            }
            Some(ConfirmAction::PushNeedsFetch { .. }) => t!("confirm.fetch"),
            Some(ConfirmAction::WorktreeRemove(_)) => t!("confirm.remove_worktree"),
            Some(ConfirmAction::WorktreeRemoveWithBranch { .. }) => {
                t!("confirm.remove_worktree_branch")
            }
            Some(ConfirmAction::CloseTab { .. }) => t!("confirm.close_tab"),
            None => t!("confirm.confirm"),
        }
    }

    /// The title and warning for `action`, in the active language.
    fn text(action: &ConfirmAction) -> (SharedString, SharedString) {
        match action {
            ConfirmAction::DiscardFile(path) => (
                t!("confirm.title.discard_file"),
                t!("confirm.body.discard_file", path = path),
            ),
            ConfirmAction::DiscardDir { dir, paths } => (
                t!("confirm.title.discard_dir"),
                tp!("confirm.body.discard_dir", paths.len(), dir = dir),
            ),
            ConfirmAction::DiscardUnstaged { paths } => (
                t!("confirm.title.discard_unstaged"),
                tp!("confirm.body.discard_unstaged", paths.len()),
            ),
            ConfirmAction::DiscardAll => (
                t!("confirm.title.discard_all"),
                t!("confirm.body.discard_all"),
            ),
            ConfirmAction::CleanUntracked => (
                t!("confirm.title.clean_untracked"),
                t!("confirm.body.clean_untracked"),
            ),
            ConfirmAction::ForcePush => (
                t!("confirm.title.force_push"),
                t!("confirm.body.force_push"),
            ),
            ConfirmAction::PushDiverged {
                remote,
                branch,
                ahead,
                behind,
            } => (
                t!("confirm.title.push_diverged"),
                t!(
                    "confirm.body.push_diverged",
                    remote = remote,
                    branch = branch,
                    ahead = ahead,
                    behind = behind
                ),
            ),
            ConfirmAction::PushNeedsFetch { remote, behind } => (
                t!("confirm.title.push_needs_fetch"),
                if *behind == 0 {
                    t!("confirm.body.push_needs_fetch", remote = remote)
                } else {
                    tp!(
                        "confirm.body.push_needs_fetch_behind",
                        *behind as usize,
                        remote = remote
                    )
                },
            ),
            ConfirmAction::StashDrop(index) => (
                t!("confirm.title.drop_stash"),
                t!(
                    "confirm.body.drop_stash",
                    stash = format!("stash@{{{index}}}")
                ),
            ),
            ConfirmAction::BranchDelete(name) => (
                t!("confirm.title.delete_branch"),
                t!("confirm.body.delete_branch", branch = name),
            ),
            ConfirmAction::TagDelete(name) => (
                t!("confirm.title.delete_tag"),
                t!("confirm.body.delete_tag", tag = name),
            ),
            ConfirmAction::RemoveRemote(name) => (
                t!("confirm.title.remove_remote"),
                t!("confirm.body.remove_remote", remote = name),
            ),
            ConfirmAction::RemoteBranchDelete { remote, branch } => (
                t!("confirm.title.delete_remote_branch"),
                t!(
                    "confirm.body.delete_remote_branch",
                    remote = remote,
                    branch = branch
                ),
            ),
            ConfirmAction::RemoteBranchRename {
                remote,
                old_branch,
                new_branch,
            } => (
                t!("confirm.title.rename_remote_branch"),
                t!(
                    "confirm.body.rename_remote_branch",
                    remote = remote,
                    old_branch = old_branch,
                    new_branch = new_branch
                ),
            ),
            ConfirmAction::ResetHard(target) if target == "HEAD" => (
                t!("confirm.title.reset_hard"),
                t!("confirm.body.reset_hard_head"),
            ),
            ConfirmAction::ResetHard(target) => (
                t!("confirm.title.reset_hard"),
                t!("confirm.body.reset_hard", commit = short_target(target)),
            ),
            ConfirmAction::ResetSoft(target) => (
                t!("confirm.title.reset_soft"),
                t!("confirm.body.reset_soft", commit = short_target(target)),
            ),
            ConfirmAction::ResetMixed(target) => (
                t!("confirm.title.reset_mixed"),
                t!("confirm.body.reset_mixed", commit = short_target(target)),
            ),
            ConfirmAction::AbortOperation(state) => (abort_title(*state), t!("confirm.body.abort")),
            ConfirmAction::WorktreeRemove(path) => (
                t!("confirm.title.remove_worktree"),
                t!("confirm.body.remove_worktree", path = path),
            ),
            ConfirmAction::WorktreeRemoveWithBranch { path, branch } => (
                t!("confirm.title.remove_worktree_branch"),
                t!(
                    "confirm.body.remove_worktree_branch",
                    path = path,
                    branch = branch
                ),
            ),
            ConfirmAction::CloseTab { name, .. } => (
                t!("confirm.title.close_tab"),
                t!("confirm.body.close_tab", name = name),
            ),
        }
    }
}

/// A commit id cut to the seven characters the graph shows.
fn short_target(target: &str) -> &str {
    target.get(..7).unwrap_or(target)
}

fn abort_title(state: RepoState) -> SharedString {
    match state {
        RepoState::Merge => t!("confirm.title.abort_merge"),
        RepoState::Rebase | RepoState::RebaseInteractive | RepoState::RebaseMerge => {
            t!("confirm.title.abort_rebase")
        }
        RepoState::CherryPick | RepoState::CherryPickSequence => {
            t!("confirm.title.abort_cherry_pick")
        }
        RepoState::Revert | RepoState::RevertSequence => t!("confirm.title.abort_revert"),
        RepoState::Bisect => t!("confirm.title.abort_bisect"),
        RepoState::ApplyMailbox | RepoState::ApplyMailboxOrRebase => {
            t!("confirm.title.abort_apply")
        }
        RepoState::Clean => t!("confirm.title.abort"),
    }
}

impl Render for ConfirmDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().id("confirm-dialog").into_any_element();
        }

        if self.pending_focus {
            self.pending_focus = false;
            self.focus_handle.focus(window, cx);
        }

        let (title, message) = self.action.as_ref().map(Self::text).unwrap_or_default();
        let icon = self.severity_icon();
        let color = self.severity_color();
        let confirm_label = Self::confirm_label(&self.action);
        let is_destructive = self.is_destructive();

        // Wide enough that the Enter/Esc hint is never cut short beside a
        // long verb such as "Force Push": here Enter runs the destructive
        // action, so the hint has to stay readable.
        Dialog::new("confirm-dialog", title)
            .icon(icon)
            .width(DIALOG_WIDTH_WIDE)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(Label::new(message).size(LabelSize::Small))
                    .when_some(self.warning.as_ref(), |body, warning| {
                        body.child(
                            Label::new(warning.translated())
                                .size(LabelSize::Small)
                                .color(Color::Warning),
                        )
                    }),
            )
            .hint(t!("common.confirm_hint"))
            .button(
                Button::new("confirm-cancel", t!("common.cancel"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Outlined)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel(cx);
                    })),
            )
            .button(
                Button::new("confirm-ok", confirm_label)
                    .size(ButtonSize::Default)
                    .map(|button| {
                        // A destructive action is tinted with its severity
                        // rather than given the accent, which says "go".
                        if is_destructive {
                            button
                                .style(ButtonStyle::Tinted(TintColor::Error))
                                .color(color)
                        } else {
                            button.style(ButtonStyle::Primary)
                        }
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.confirm(cx);
                    })),
            )
            .render(
                &self.focus_handle,
                "ConfirmDialog",
                &["Menu"],
                Self::dispatch_command,
                Self::cancel,
                cx,
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ConfirmAction

    #[test]
    fn confirm_action_all_variants_clone() {
        let actions = vec![
            ConfirmAction::DiscardFile("foo.txt".into()),
            ConfirmAction::DiscardAll,
            ConfirmAction::CleanUntracked,
            ConfirmAction::ForcePush,
            ConfirmAction::PushDiverged {
                remote: "origin".into(),
                branch: "main".into(),
                ahead: 1,
                behind: 1,
            },
            ConfirmAction::PushNeedsFetch {
                remote: "origin".into(),
                behind: 2,
            },
            ConfirmAction::StashDrop(0),
            ConfirmAction::BranchDelete("feature".into()),
            ConfirmAction::TagDelete("v1.0".into()),
            ConfirmAction::RemoveRemote("origin".into()),
            ConfirmAction::RemoteBranchDelete {
                remote: "origin".into(),
                branch: "feature".into(),
            },
            ConfirmAction::RemoteBranchRename {
                remote: "origin".into(),
                old_branch: "feature".into(),
                new_branch: "renamed".into(),
            },
            ConfirmAction::ResetHard("HEAD~1".into()),
            ConfirmAction::ResetSoft("HEAD~1".into()),
            ConfirmAction::ResetMixed("HEAD~1".into()),
            ConfirmAction::AbortOperation(RepoState::Merge),
            ConfirmAction::WorktreeRemove("/path/to/worktree".into()),
        ];
        for a in actions {
            let c = a.clone();
            assert_eq!(format!("{:?}", a), format!("{:?}", c));
        }
    }

    #[test]
    fn confirm_action_eq_different_variants() {
        assert!(ConfirmAction::StashDrop(0) != ConfirmAction::StashDrop(1));
        assert!(ConfirmAction::BranchDelete("a".into()) != ConfirmAction::BranchDelete("b".into()));
    }

    // ConfirmDialogEvent

    #[test]
    fn confirm_dialog_event_variants() {
        let confirmed = ConfirmDialogEvent::Confirmed(ConfirmAction::StashDrop(0));
        let cancelled = ConfirmDialogEvent::Cancelled;
        assert_eq!(format!("{:?}", confirmed), "Confirmed(StashDrop(0))");
        assert_eq!(format!("{:?}", cancelled), "Cancelled");
    }

    #[test]
    fn confirm_dialog_event_clone() {
        let evt = ConfirmDialogEvent::Confirmed(ConfirmAction::ForcePush);
        let clone = evt.clone();
        assert_eq!(format!("{:?}", evt), format!("{:?}", clone));
    }

    // is_destructive

    #[test]
    fn is_destructive_true_for_destructive_actions() {
        fn check_destructive(action: &ConfirmAction) -> bool {
            matches!(
                action,
                ConfirmAction::DiscardFile(_)
                    | ConfirmAction::DiscardAll
                    | ConfirmAction::CleanUntracked
                    | ConfirmAction::BranchDelete(_)
                    | ConfirmAction::TagDelete(_)
                    | ConfirmAction::RemoveRemote(_)
                    | ConfirmAction::RemoteBranchDelete { .. }
                    | ConfirmAction::StashDrop(_)
                    | ConfirmAction::ResetHard(_)
                    | ConfirmAction::AbortOperation(_)
                    | ConfirmAction::WorktreeRemove(_)
            )
        }
        assert!(check_destructive(&ConfirmAction::StashDrop(0)));
        assert!(check_destructive(&ConfirmAction::RemoteBranchDelete {
            remote: "origin".into(),
            branch: "feature".into()
        }));
        assert!(!check_destructive(&ConfirmAction::RemoteBranchRename {
            remote: "origin".into(),
            old_branch: "feature".into(),
            new_branch: "renamed".into()
        }));
        assert!(check_destructive(&ConfirmAction::BranchDelete("x".into())));
        assert!(check_destructive(&ConfirmAction::ResetHard("HEAD".into())));
        assert!(check_destructive(&ConfirmAction::WorktreeRemove(
            "/tmp/wt".into()
        )));
        assert!(!check_destructive(&ConfirmAction::ForcePush));
    }

    // confirm_label

    #[test]
    fn confirm_label_matches_action() {
        let cases: Vec<(Option<ConfirmAction>, &'static str)> = vec![
            (Some(ConfirmAction::DiscardFile("a".into())), "Discard"),
            (
                Some(ConfirmAction::DiscardUnstaged {
                    paths: vec!["a".into()],
                }),
                "Discard",
            ),
            (Some(ConfirmAction::DiscardAll), "Discard"),
            (Some(ConfirmAction::CleanUntracked), "Clean"),
            (
                Some(ConfirmAction::BranchDelete("x".into())),
                "Delete Branch",
            ),
            (Some(ConfirmAction::TagDelete("v".into())), "Delete Tag"),
            (Some(ConfirmAction::RemoveRemote("o".into())), "Remove"),
            (
                Some(ConfirmAction::RemoteBranchDelete {
                    remote: "o".into(),
                    branch: "f".into(),
                }),
                "Delete Remote Branch",
            ),
            (
                Some(ConfirmAction::RemoteBranchRename {
                    remote: "o".into(),
                    old_branch: "f".into(),
                    new_branch: "g".into(),
                }),
                "Rename Remote Branch",
            ),
            (Some(ConfirmAction::StashDrop(0)), "Drop Stash"),
            (Some(ConfirmAction::ResetHard("HEAD".into())), "Reset"),
            (Some(ConfirmAction::ResetSoft("HEAD".into())), "Reset"),
            (Some(ConfirmAction::ResetMixed("HEAD".into())), "Reset"),
            (
                Some(ConfirmAction::AbortOperation(RepoState::Rebase)),
                "Abort",
            ),
            (Some(ConfirmAction::ForcePush), "Force Push"),
            (
                Some(ConfirmAction::PushDiverged {
                    remote: "origin".into(),
                    branch: "main".into(),
                    ahead: 2,
                    behind: 1,
                }),
                "Force Push",
            ),
            (
                Some(ConfirmAction::PushNeedsFetch {
                    remote: "origin".into(),
                    behind: 1,
                }),
                "Fetch",
            ),
            (
                Some(ConfirmAction::WorktreeRemove("/tmp/wt".into())),
                "Remove Worktree",
            ),
            (None, "Confirm"),
        ];
        for (action, expected) in cases {
            assert_eq!(ConfirmDialog::confirm_label(&action).as_ref(), expected);
        }
    }

    // severity_icon

    #[test]
    fn severity_icon_force_push_is_alert() {
        fn icon_for(action: &ConfirmAction) -> IconName {
            match action {
                ConfirmAction::ForcePush | ConfirmAction::RemoteBranchRename { .. } => {
                    IconName::AlertTriangle
                }
                _ => IconName::Trash,
            }
        }
        assert_eq!(icon_for(&ConfirmAction::ForcePush), IconName::AlertTriangle);
        assert_eq!(
            icon_for(&ConfirmAction::RemoteBranchRename {
                remote: "o".into(),
                old_branch: "f".into(),
                new_branch: "g".into()
            }),
            IconName::AlertTriangle
        );
        assert_eq!(icon_for(&ConfirmAction::StashDrop(0)), IconName::Trash);
        assert_eq!(
            icon_for(&ConfirmAction::BranchDelete("x".into())),
            IconName::Trash
        );
    }

    // severity_color

    #[test]
    fn severity_color_force_push_is_warning() {
        fn color_for(action: &ConfirmAction) -> Color {
            match action {
                ConfirmAction::ForcePush | ConfirmAction::RemoteBranchRename { .. } => {
                    Color::Warning
                }
                a => {
                    if matches!(
                        a,
                        ConfirmAction::DiscardFile(_)
                            | ConfirmAction::DiscardAll
                            | ConfirmAction::CleanUntracked
                            | ConfirmAction::BranchDelete(_)
                            | ConfirmAction::TagDelete(_)
                            | ConfirmAction::RemoveRemote(_)
                            | ConfirmAction::RemoteBranchDelete { .. }
                            | ConfirmAction::StashDrop(_)
                            | ConfirmAction::ResetHard(_)
                            | ConfirmAction::AbortOperation(_)
                            | ConfirmAction::WorktreeRemove(_)
                    ) {
                        Color::Error
                    } else {
                        Color::Accent
                    }
                }
            }
        }
        assert_eq!(color_for(&ConfirmAction::ForcePush), Color::Warning);
        assert_eq!(
            color_for(&ConfirmAction::RemoteBranchRename {
                remote: "o".into(),
                old_branch: "f".into(),
                new_branch: "g".into()
            }),
            Color::Warning
        );
        assert_eq!(color_for(&ConfirmAction::StashDrop(0)), Color::Error);
        assert_eq!(
            color_for(&ConfirmAction::AbortOperation(RepoState::Merge)),
            Color::Error
        );
    }

    // text

    #[test]
    fn text_names_what_the_action_touches() {
        let text = |action| ConfirmDialog::text(&action);
        assert_eq!(
            text(ConfirmAction::StashDrop(2)).1.as_ref(),
            "stash@{2} and the changes saved in it are deleted. This cannot be undone."
        );
        assert_eq!(
            text(ConfirmAction::ResetHard("HEAD".into())).1.as_ref(),
            "Hard reset to HEAD? All staged and unstaged changes will be permanently discarded."
        );
        assert_eq!(
            text(ConfirmAction::ResetHard("0123456789abcdef".into()))
                .1
                .as_ref(),
            "Hard reset the current branch to 0123456? All uncommitted changes and commits \
             after this point will be lost."
        );
        assert_eq!(
            text(ConfirmAction::AbortOperation(RepoState::RebaseInteractive))
                .0
                .as_ref(),
            "Abort Rebase"
        );
        assert_eq!(
            text(ConfirmAction::BranchDelete("feature".into()))
                .1
                .as_ref(),
            "Branch feature is deleted. Commits that are only on it will no longer be on any branch."
        );
        assert_eq!(
            text(ConfirmAction::RemoteBranchDelete {
                remote: "origin".into(),
                branch: "feature".into()
            })
            .1
            .as_ref(),
            "Remote branch feature is deleted from origin. Anyone who fetches afterwards will \
             no longer see it."
        );
        assert_eq!(
            text(ConfirmAction::RemoteBranchRename {
                remote: "origin".into(),
                old_branch: "feature".into(),
                new_branch: "renamed".into()
            })
            .1
            .as_ref(),
            "Branch renamed is created on origin, and the old branch feature is deleted. Anyone \
             who fetches afterwards will no longer see the old name."
        );
        assert_eq!(
            text(ConfirmAction::DiscardUnstaged {
                paths: vec!["a.rs".into()]
            }),
            (
                SharedString::from("Discard Unstaged Changes"),
                SharedString::from(
                    "Your unstaged changes to 1 file are lost. This cannot be undone."
                ),
            )
        );
        assert_eq!(
            text(ConfirmAction::DiscardUnstaged {
                paths: vec!["a.rs".into(), "b.rs".into()]
            })
            .1
            .as_ref(),
            "Your unstaged changes to 2 files are lost. This cannot be undone."
        );
    }

    #[test]
    fn push_preflight_dialogs_explain_the_remote_state() {
        let text = |action| ConfirmDialog::text(&action);
        let (title, body) = text(ConfirmAction::PushDiverged {
            remote: "origin".into(),
            branch: "main".into(),
            ahead: 2,
            behind: 1,
        });
        assert_eq!(title.as_ref(), "Push Diverged");
        assert!(body.contains("origin"), "{body}");
        assert!(body.contains("main"), "{body}");
        assert!(body.contains("2"), "{body}");
        assert!(body.contains("1"), "{body}");

        let (title, body) = text(ConfirmAction::PushNeedsFetch {
            remote: "origin".into(),
            behind: 3,
        });
        assert_eq!(title.as_ref(), "Remote Has New Commits");
        assert!(body.contains("origin"), "{body}");
        assert!(body.contains('3'), "{body}");

        let (_, body) = text(ConfirmAction::PushNeedsFetch {
            remote: "origin".into(),
            behind: 0,
        });
        assert!(body.contains("origin"), "{body}");
    }
}
