use gpui::prelude::*;
use gpui::{
    div, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Render, SharedString, Window,
};
use rgitui_i18n::{key, t};
use rgitui_ui::{Button, ButtonSize, ButtonStyle, IconName, TextInput, TextInputEvent};

use crate::dialog_frame::{context_line, field, field_note, Dialog, DIALOG_WIDTH_WIDE};
use crate::CommandId;

/// Events emitted by the remote dialog.
#[derive(Debug, Clone)]
pub enum RemoteDialogEvent {
    Save {
        name: String,
        url: String,
        push_url: Option<String>,
    },
    Dismissed,
}

/// A modal dialog for pointing an existing remote at another URL.
pub struct RemoteDialog {
    name: String,
    url: Entity<TextInput>,
    push_url: Entity<TextInput>,
    /// What the remote was opened with, so saving an untouched dialog closes it
    /// instead of rewriting the same two values.
    original: (String, Option<String>),
    error: Option<SharedString>,
    visible: bool,
    /// Set when the dialog is shown so the next render focuses the URL field.
    pending_focus: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<RemoteDialogEvent> for RemoteDialog {}

impl RemoteDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let url = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            // An example of the expected shape, not prose: the same in every
            // language.
            input.set_placeholder("https://example.com/owner/repo.git");
            input
        });
        let push_url = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("remote_dialog.push_url.placeholder"));
            input
        });

        cx.subscribe(
            &url,
            |this: &mut Self, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submit => this.try_save(cx),
                TextInputEvent::Blurred => {}
                TextInputEvent::Changed(_) => {
                    this.set_error(None, cx);
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe(
            &push_url,
            |this: &mut Self, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submit => this.try_save(cx),
                TextInputEvent::Blurred => {}
                TextInputEvent::Changed(_) => {
                    this.set_error(None, cx);
                    cx.notify();
                }
            },
        )
        .detach();

        Self {
            name: String::new(),
            url,
            push_url,
            original: (String::new(), None),
            error: None,
            visible: false,
            pending_focus: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Show the dialog for the remote `name`, whose fetch URL is `url` and
    /// whose separate push URL, if it has one, is `push_url`.
    pub fn show_visible(
        &mut self,
        name: String,
        url: String,
        push_url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.name = name;
        self.original = (url.clone(), push_url.clone());
        self.url.update(cx, |input, cx| input.set_text(url, cx));
        self.push_url.update(cx, |input, cx| match push_url {
            Some(push_url) => input.set_text(push_url, cx),
            None => input.clear(cx),
        });
        self.set_error(None, cx);
        self.visible = true;
        self.pending_focus = true;
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.name.clear();
        self.original = (String::new(), None);
        self.url.update(cx, |input, cx| input.clear(cx));
        self.push_url.update(cx, |input, cx| input.clear(cx));
        self.set_error(None, cx);
        cx.emit(RemoteDialogEvent::Dismissed);
        cx.notify();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Shows `error` under the URL field (or clears it) and gives the field the
    /// matching error border.
    fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        let invalid = error.is_some();
        self.error = error;
        self.url
            .update(cx, |input, cx| input.set_invalid(invalid, cx));
    }

    fn try_save(&mut self, cx: &mut Context<Self>) {
        let url = self.url.read(cx).text().trim().to_string();
        if url.is_empty() {
            self.set_error(Some(t!("remote_dialog.url.empty")), cx);
            cx.notify();
            return;
        }
        let push = self.push_url.read(cx).text().trim().to_string();
        let push_url = (!push.is_empty()).then_some(push);

        if url == self.original.0 && push_url == self.original.1 {
            self.dismiss(cx);
            return;
        }

        let name = self.name.clone();
        self.visible = false;
        self.name.clear();
        self.original = (String::new(), None);
        self.url.update(cx, |input, cx| input.clear(cx));
        self.push_url.update(cx, |input, cx| input.clear(cx));
        self.set_error(None, cx);
        cx.emit(RemoteDialogEvent::Save {
            name,
            url,
            push_url,
        });
        cx.notify();
    }

    /// Runs a keyboard command scoped to `RemoteDialog`.
    ///
    /// Enter is not handled here: it is propagated so the focused field's own
    /// submission fires exactly once.
    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::Cancel => self.dismiss(cx),
            _ => cx.propagate(),
        }
    }
}

impl Render for RemoteDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().id("remote-dialog").into_any_element();
        }

        if self.pending_focus {
            self.pending_focus = false;
            // Open with the URL selected, so typing replaces it.
            self.url.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(cx);
            });
        }

        let url_empty = self.url.read(cx).text().trim().is_empty();
        let can_save = !url_empty && self.error.is_none();

        Dialog::new("remote-dialog", t!("remote_dialog.title"))
            .icon(IconName::Edit)
            .width(DIALOG_WIDTH_WIDE)
            .child(context_line(
                t!("remote_dialog.remote"),
                IconName::Fetch,
                self.name.clone(),
            ))
            .child(
                field(t!("remote_dialog.url"), self.url.clone())
                    .child(field_note(None, self.error.clone())),
            )
            .child(
                field(t!("remote_dialog.push_url"), self.push_url.clone())
                    .child(field_note(Some(t!("remote_dialog.push_url.hint")), None)),
            )
            .button(
                Button::new("cancel-remote", t!("common.cancel"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Outlined)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.dismiss(cx);
                    })),
            )
            .button(
                Button::new("do-remote", t!("remote_dialog.save"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Primary)
                    .disabled(!can_save)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.try_save(cx);
                    })),
            )
            .render(
                &self.focus_handle,
                "RemoteDialog",
                &["Menu"],
                Self::dispatch_command,
                Self::dismiss,
                cx,
            )
    }
}
