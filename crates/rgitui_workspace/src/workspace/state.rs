use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Bounds, Entity, EntityId, FocusHandle, Pixels, WeakEntity, WeakFocusHandle};
use rgitui_git::GitOperationUpdate;

use crate::{
    BranchDialog, CommandPalette, CommitPanel, ConfirmDialog, CreatePrDialog, FileRenameDialog,
    InteractiveRebase, OperationProgressDialog, RenameDialog, RepoCloneDialog, RepoOpener,
    ShortcutsHelp, StashBranchDialog, StashSaveDialog, TagDialog, ThemeEditorDialog,
    WorktreeDialog,
};

use super::focus::{DrawnPanels, OverlayFocus};
use super::{ActiveOperation, OperationOutput, PendingCardUndo};

/// Which of the panels around the diff are hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PanelVisibility {
    pub sidebar_hidden: bool,
    pub right_panel_hidden: bool,
    /// Whether the commit graph is hidden so the bottom panel fills the center
    /// column.
    pub graph_hidden: bool,
}

impl PanelVisibility {
    /// Everything but the diff hidden: what focus mode shows.
    pub const FOCUSED: Self = Self {
        sidebar_hidden: true,
        right_panel_hidden: true,
        graph_hidden: true,
    };
}

/// Which repository tabs a single-row strip clips, and whether the list behind
/// its right-hand button is open. Transient UI state, never persisted.
#[derive(Default)]
pub(crate) struct ProjectTabOverflow {
    /// Indices of tabs not fully visible in the strip, in tab order.
    pub hidden: Vec<usize>,
    /// Whether the hidden-tabs popover is open.
    pub menu_open: bool,
    /// Whether the pointer is over the popover's trigger button. A press on
    /// the trigger closes the popover through the button itself, so the
    /// popover's outside-press handler must leave that press alone.
    pub trigger_hovered: bool,
    /// Set when the list opens so the next frame focuses it, which is what
    /// makes Escape close it instead of reaching the panel behind it.
    pub menu_pending_focus: bool,
}

impl ProjectTabOverflow {
    /// Forget the measured tabs and close the popover, for when the strip is
    /// not drawn or wraps onto multiple rows instead.
    pub fn clear(&mut self) {
        self.hidden.clear();
        self.menu_open = false;
        self.trigger_hovered = false;
        self.menu_pending_focus = false;
    }
}

/// Layout dimensions for resizable panels.
pub(crate) struct LayoutState {
    pub sidebar_width: f32,
    pub detail_panel_width: f32,
    pub diff_viewer_height: f32,
    pub commit_input_height: f32,
    /// The panels hidden right now. Sizes are kept while a panel is hidden,
    /// so showing it again restores the split the user had.
    pub visibility: PanelVisibility,
    /// What focus mode replaced, while it is on; leaving it puts exactly this
    /// back.
    pub focus_mode_restore: Option<PanelVisibility>,
    /// The view the right column opens on for each new tab.
    pub right_panel_tab: rgitui_settings::RightPanelTab,
    /// The sidebar sections new tabs open with, by id; `None` for the defaults.
    pub sidebar_sections: Option<Vec<String>>,
    /// The height the commit details were dragged to above the changed-files
    /// list, shared by every tab; `None` for the automatic split.
    pub detail_metadata_height: Option<f32>,
    pub content_bounds: Bounds<Pixels>,
    pub right_panel_bounds: Bounds<Pixels>,
    /// Where the right column's tab strip is scrolled, when it is too narrow
    /// for every tab.
    pub right_tab_scroll: gpui::ScrollHandle,
    /// Where the repository tab strip is scrolled, when the open repositories
    /// no longer fit across the window.
    pub project_tab_scroll: gpui::ScrollHandle,
    /// Which repository tabs the single-row strip currently clips. Shared so
    /// the prepaint probe can record them without re-entering the workspace.
    pub project_tab_overflow: Rc<RefCell<ProjectTabOverflow>>,
}

impl LayoutState {
    /// The panel visibility a saved layout records: focus mode is a passing
    /// state, so what it hid is saved as it was before.
    pub fn persisted_visibility(&self) -> PanelVisibility {
        self.focus_mode_restore.unwrap_or(self.visibility)
    }

    /// Takes on a saved layout. Widths are only floored here; how much of the
    /// window a side panel may take is decided when it is drawn.
    pub fn apply(&mut self, layout: &rgitui_settings::LayoutSettings) {
        self.sidebar_width = layout.sidebar_width.max(super::MIN_SIDEBAR_WIDTH);
        self.detail_panel_width = layout
            .detail_panel_width
            .max(super::layout::MIN_DETAIL_PANEL_WIDTH);
        self.diff_viewer_height = layout.diff_viewer_height;
        self.commit_input_height = layout.commit_input_height.max(300.0);
        self.visibility = PanelVisibility {
            sidebar_hidden: layout.sidebar_hidden,
            right_panel_hidden: layout.right_panel_hidden,
            graph_hidden: layout.graph_hidden,
        };
        self.focus_mode_restore = None;
        self.right_panel_tab = layout.right_panel_tab;
        self.sidebar_sections = layout.sidebar_sections.clone();
        self.detail_metadata_height = layout.detail_metadata_height;
    }

    /// The layout as saved settings record it.
    pub fn to_settings(&self) -> rgitui_settings::LayoutSettings {
        let visibility = self.persisted_visibility();
        rgitui_settings::LayoutSettings {
            sidebar_width: self.sidebar_width,
            detail_panel_width: self.detail_panel_width,
            diff_viewer_height: self.diff_viewer_height,
            commit_input_height: self.commit_input_height,
            graph_hidden: visibility.graph_hidden,
            sidebar_hidden: visibility.sidebar_hidden,
            right_panel_hidden: visibility.right_panel_hidden,
            right_panel_tab: self.right_panel_tab,
            sidebar_sections: self.sidebar_sections.clone(),
            detail_metadata_height: self.detail_metadata_height,
        }
    }
}

/// Modal dialog entities.
pub(crate) struct DialogState {
    pub branch_dialog: Entity<BranchDialog>,
    pub tag_dialog: Entity<TagDialog>,
    pub rename_dialog: Entity<RenameDialog>,
    pub file_rename_dialog: Entity<FileRenameDialog>,
    pub remote_dialog: Entity<crate::RemoteDialog>,
    pub confirm_dialog: Entity<ConfirmDialog>,
    pub stash_save_dialog: Entity<StashSaveDialog>,
    pub worktree_dialog: Entity<WorktreeDialog>,
    pub stash_branch_dialog: Entity<StashBranchDialog>,
    pub create_pr_dialog: Entity<CreatePrDialog>,
    pub repo_clone_dialog: Entity<RepoCloneDialog>,
    pub identity_dialog: Entity<crate::IdentityDialog>,
    pub workspace_dialog: Entity<crate::WorkspaceDialog>,
}

/// Overlay entities (command palette, settings, etc).
pub(crate) struct OverlayState {
    pub command_palette: Entity<CommandPalette>,
    pub interactive_rebase: Entity<InteractiveRebase>,
    pub repo_opener: Entity<RepoOpener>,
    pub shortcuts_help: Entity<ShortcutsHelp>,
    pub theme_editor: Entity<ThemeEditorDialog>,
    pub workspace_switcher: Entity<crate::WorkspaceSwitcher>,
    pub ref_picker: Entity<crate::ref_picker::RefPicker>,
    pub operation_progress: Entity<OperationProgressDialog>,
}

/// The commit panel one AI generation belongs to, captured when the request is
/// dispatched.
///
/// The panel used to be looked up by comparing each tab's `effective_repo_path`
/// against the id's, which is mutable inspection state: entering or leaving a
/// worktree mid-generation made every subsequent event match no tab, so the
/// result was dropped and the originating panel spun forever.
pub(crate) struct AiGenerationTarget {
    pub sequence: u64,
    pub panel: WeakEntity<CommitPanel>,
}

/// Git operation tracking state.
pub(crate) struct OperationState {
    pub active_git_operation: Option<GitOperationUpdate>,
    pub last_failed_git_operation: Option<GitOperationUpdate>,
    /// An operation refused for its credentials whose banner sent the user
    /// to sign in; it is retried once an account for that host connects.
    pub auth_retry: Option<GitOperationUpdate>,
    pub active_operations: Vec<ActiveOperation>,
    /// Reports of finished operations, oldest first: drawn as a stack of cards
    /// in the window's top-right corner and listed in the background-task
    /// panel. A card leaves the corner after a countdown; its report stays in
    /// the panel until dismissed or cleared.
    pub operation_outputs: Vec<OperationOutput>,
    /// The id the next finished operation's report gets. Ids key each report's
    /// elements in the panel and the corner card, and its auto-hide timer.
    pub next_operation_output_id: u64,
    /// An undo entry waiting for its operation to finish, so the operation's
    /// card can offer an Undo button.
    pub pending_card_undo: Option<PendingCardUndo>,
    /// Whether the title bar's background-task list is open.
    pub background_tasks_open: bool,
    /// Set when the list opens so the next render gives it focus; that is what
    /// makes Escape close it.
    pub background_tasks_pending_focus: bool,
    /// The panel the in-flight AI generation writes to. The generator refuses
    /// to start a second generation while one is running, so one slot is all
    /// there can ever be.
    pub ai_target: Option<AiGenerationTarget>,
}

/// Focus management state.
pub(crate) struct FocusState {
    /// Where focus goes back to once the open overlays close; see
    /// `Workspace::track_focus`.
    pub overlay_focus: OverlayFocus<WeakFocusHandle>,
    /// The tab and bottom panel view drawn last frame, so focus left on one that
    /// was swapped out can be handed to its replacement.
    pub drawn_panels: DrawnPanels<EntityId>,
    /// Whether the workspace has handed focus to a panel yet.
    ///
    /// One-shot: on a fresh launch nothing in the workspace holds focus, and
    /// gpui resolves an action along the path from the focused node up to the
    /// root — so until a panel has it, every keyboard shortcut lands above the
    /// handlers the workspace attaches and silently does nothing.
    pub initial_focus_taken: bool,
    /// Held by the home screen, which has no panel to take focus. Without it
    /// nothing is focused once the last tab closes, and every shortcut the
    /// home screen lists — Ctrl+O included — does nothing.
    pub home_focus: FocusHandle,
    /// Held by the background-task list while it is open, so Escape closes it.
    pub background_tasks_focus: FocusHandle,
    /// Held by the hidden-tabs popover while it is open, so Escape closes it.
    pub project_tabs_focus: FocusHandle,
    pub crash_recovery_available: bool,
    pub crash_recovery_shown: bool,
}
