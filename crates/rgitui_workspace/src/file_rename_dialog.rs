//! Rename one working-tree file in place.

use std::path::Path;

use gpui::prelude::*;
use gpui::{div, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Render, Window};
use rgitui_git::file_ops::{validate_file_name, NameProblem};
use rgitui_i18n::{key, t};
use rgitui_ui::{Button, ButtonSize, ButtonStyle, IconName, TextInput, TextInputEvent};

use crate::dialog_frame::{context_line, field, field_note, Dialog};
use crate::CommandId;

/// Events emitted by the file rename dialog.
#[derive(Debug, Clone)]
pub enum FileRenameDialogEvent {
    Rename { path: String, new_name: String },
    Dismissed,
}

/// What is wrong with the name in the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameProblem {
    Name(NameProblem),
    Exists,
}

impl RenameProblem {
    fn message(self) -> gpui::SharedString {
        match self {
            RenameProblem::Name(NameProblem::Empty) => t!("file_rename.error.empty"),
            RenameProblem::Name(NameProblem::Separator | NameProblem::Dot) => {
                t!("file_rename.error.separator")
            }
            RenameProblem::Name(NameProblem::Reserved) => t!("file_rename.error.reserved"),
            RenameProblem::Name(_) => t!("file_rename.error.invalid"),
            RenameProblem::Exists => t!("file_rename.error.exists"),
        }
    }
}

/// A modal dialog for renaming one file in the working tree.
pub struct FileRenameDialog {
    /// The file's path relative to the working tree.
    path: String,
    old_name: String,
    editor: Entity<TextInput>,
    error: Option<RenameProblem>,
    visible: bool,
    pending_focus: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<FileRenameDialogEvent> for FileRenameDialog {}

impl FileRenameDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("file_rename.placeholder"));
            input
        });
        cx.subscribe(
            &editor,
            |this: &mut Self, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submit => this.try_rename(cx),
                TextInputEvent::Changed(_) => {
                    this.check_name(cx);
                    cx.notify();
                }
                TextInputEvent::Blurred => {}
            },
        )
        .detach();
        Self {
            path: String::new(),
            old_name: String::new(),
            editor,
            error: None,
            visible: false,
            pending_focus: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Show the dialog for `path`, with its current name selected.
    pub fn show_visible(&mut self, path: String, cx: &mut Context<Self>) {
        let old_name = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.path = path;
        self.old_name = old_name.clone();
        self.editor.update(cx, |editor, cx| {
            editor.set_text(old_name, cx);
        });
        self.set_error(None, cx);
        self.visible = true;
        self.pending_focus = true;
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.path.clear();
        self.old_name.clear();
        self.editor.update(cx, |editor, cx| editor.clear(cx));
        self.set_error(None, cx);
        cx.emit(FileRenameDialogEvent::Dismissed);
        cx.notify();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    fn set_error(&mut self, error: Option<RenameProblem>, cx: &mut Context<Self>) {
        let invalid = error.is_some();
        self.error = error;
        self.editor
            .update(cx, |editor, cx| editor.set_invalid(invalid, cx));
    }

    fn check_name(&mut self, cx: &mut Context<Self>) {
        let name = self.editor.read(cx).text().to_string();
        let problem = self.problem_for(&name);
        self.set_error(problem, cx);
    }

    fn problem_for(&self, name: &str) -> Option<RenameProblem> {
        if name == self.old_name {
            return None;
        }
        if let Err(problem) = validate_file_name(name) {
            return Some(RenameProblem::Name(problem));
        }
        let source = Path::new(&self.path);
        let Some(parent) = source.parent() else {
            return Some(RenameProblem::Name(NameProblem::Separator));
        };
        let target = parent.join(name);
        if target.exists()
            && std::fs::canonicalize(&target).ok() != std::fs::canonicalize(source).ok()
        {
            return Some(RenameProblem::Exists);
        }
        None
    }

    fn try_rename(&mut self, cx: &mut Context<Self>) {
        let new_name = self.editor.read(cx).text().to_string();
        if new_name == self.old_name {
            self.dismiss(cx);
            return;
        }
        if let Some(problem) = self.problem_for(&new_name) {
            self.set_error(Some(problem), cx);
            cx.notify();
            return;
        }
        let path = self.path.clone();
        self.visible = false;
        self.path.clear();
        self.old_name.clear();
        self.editor.update(cx, |editor, cx| editor.clear(cx));
        self.set_error(None, cx);
        cx.emit(FileRenameDialogEvent::Rename { path, new_name });
        cx.notify();
    }

    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::Cancel => self.dismiss(cx),
            CommandId::Confirm => self.try_rename(cx),
            _ => cx.propagate(),
        }
    }
}

impl Render for FileRenameDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().id("file-rename-dialog").into_any_element();
        }

        if self.pending_focus {
            self.pending_focus = false;
            self.editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.select_all(cx);
            });
        }

        let name = self.editor.read(cx).text();
        let can_rename = !name.is_empty() && self.error.is_none() && name != self.old_name;

        Dialog::new("file-rename-dialog", t!("file_rename.title"))
            .icon(IconName::Edit)
            .child(context_line(
                t!("file_rename.current"),
                IconName::FileModified,
                self.path.clone(),
            ))
            .child(
                field(t!("file_rename.new"), self.editor.clone()).child(field_note(
                    None::<gpui::SharedString>,
                    self.error.map(RenameProblem::message),
                )),
            )
            .button(
                Button::new("cancel-file-rename", t!("common.cancel"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Outlined)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.dismiss(cx);
                    })),
            )
            .button(
                Button::new("do-file-rename", t!("file_rename.action"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Primary)
                    .disabled(!can_rename)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.try_rename(cx);
                    })),
            )
            .render(
                &self.focus_handle,
                "FileRenameDialog",
                &["Menu"],
                Self::dispatch_command,
                Self::dismiss,
                cx,
            )
    }
}
