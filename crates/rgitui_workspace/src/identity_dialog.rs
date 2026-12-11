use gpui::prelude::*;
use gpui::{
    div, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, Render, Window,
};
use rgitui_i18n::{key, t};
use rgitui_theme::Color;
use rgitui_ui::{
    Button, ButtonSize, ButtonStyle, IconName, Label, LabelSize, TextInput, TextInputEvent,
};

use crate::dialog_frame::{field, field_note, Dialog};
use crate::CommandId;

/// Events emitted by the git identity dialog.
#[derive(Debug, Clone)]
pub enum IdentityDialogEvent {
    /// Write these values to the repository's own git config; a blank field
    /// removes the override so the global value is inherited.
    Save {
        name: String,
        email: String,
    },
    Dismissed,
}

/// A modal dialog for editing the name and email the repository commits as.
///
/// The title bar shows that identity; clicking it opens this dialog, so it can
/// be changed without going through the settings window.
pub struct IdentityDialog {
    name: Entity<TextInput>,
    email: Entity<TextInput>,
    /// The global values a blank field falls back to, shown as hints.
    global_name: Option<String>,
    global_email: Option<String>,
    visible: bool,
    pending_focus: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<IdentityDialogEvent> for IdentityDialog {}

impl IdentityDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("identity_dialog.name.placeholder"));
            input
        });
        let email = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("identity_dialog.email.placeholder"));
            input
        });
        for editor in [&name, &email] {
            cx.subscribe(editor, |this: &mut Self, _, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Submit) {
                    this.save(cx);
                }
            })
            .detach();
        }

        Self {
            name,
            email,
            global_name: None,
            global_email: None,
            visible: false,
            pending_focus: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Show what git would commit as in this repository, focusing the name
    /// field on the next render.
    pub fn show_visible(
        &mut self,
        name: Option<String>,
        email: Option<String>,
        global_name: Option<String>,
        global_email: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.global_name = global_name;
        self.global_email = global_email;
        self.visible = true;
        self.pending_focus = true;
        self.name.update(cx, |editor, cx| {
            editor.set_text(name.unwrap_or_default(), cx)
        });
        self.email.update(cx, |editor, cx| {
            editor.set_text(email.unwrap_or_default(), cx)
        });
        cx.notify();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.emit(IdentityDialogEvent::Dismissed);
        cx.notify();
    }

    /// Fill both fields with the global identity, so it can be pinned for this
    /// repository or adjusted from there.
    fn use_global(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.global_name.clone().unwrap_or_default();
        let email = self.global_email.clone().unwrap_or_default();
        self.name.update(cx, |editor, cx| editor.set_text(name, cx));
        self.email
            .update(cx, |editor, cx| editor.set_text(email, cx));
        self.name.update(cx, |editor, cx| editor.focus(window, cx));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().trim().to_string();
        let email = self.email.read(cx).text().trim().to_string();
        self.visible = false;
        cx.emit(IdentityDialogEvent::Save { name, email });
        cx.notify();
    }

    /// The hint under the name field: the global value a blank field inherits.
    fn global_name_hint(&self) -> Option<gpui::SharedString> {
        self.global_name
            .as_deref()
            .map(|value| t!("identity_dialog.inherit_hint", value = value))
    }

    fn global_email_hint(&self) -> Option<gpui::SharedString> {
        self.global_email
            .as_deref()
            .map(|value| t!("identity_dialog.inherit_hint", value = value))
    }

    /// Runs a keyboard command scoped to `IdentityDialog`.
    ///
    /// Enter is not handled here: it is propagated so the focused field's own
    /// submission saves once.
    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            CommandId::Cancel => self.dismiss(cx),
            _ => cx.propagate(),
        }
    }
}

impl Render for IdentityDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().id("identity-dialog").into_any_element();
        }

        if self.pending_focus {
            self.pending_focus = false;
            self.name.update(cx, |editor, cx| editor.focus(window, cx));
        }

        let has_global = self.global_name.is_some() || self.global_email.is_some();

        Dialog::new("identity-dialog", t!("identity_dialog.title"))
            .icon(IconName::User)
            .child(
                Label::new(t!("identity_dialog.description"))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(
                field(t!("identity_dialog.name"), self.name.clone())
                    .child(field_note(self.global_name_hint(), None)),
            )
            .child(
                field(t!("identity_dialog.email"), self.email.clone())
                    .child(field_note(self.global_email_hint(), None)),
            )
            .tab_order(vec![
                self.name.focus_handle(cx),
                self.email.focus_handle(cx),
            ])
            .button(
                Button::new("identity-use-global", t!("identity_dialog.use_global"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Outlined)
                    .disabled(!has_global)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.use_global(window, cx);
                    })),
            )
            .button(
                Button::new("identity-cancel", t!("common.cancel"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Outlined)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.dismiss(cx);
                    })),
            )
            .button(
                Button::new("identity-save", t!("identity_dialog.save"))
                    .size(ButtonSize::Default)
                    .style(ButtonStyle::Primary)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.save(cx);
                    })),
            )
            .render(
                &self.focus_handle,
                "IdentityDialog",
                &["Menu"],
                Self::dispatch_command,
                Self::dismiss,
                cx,
            )
    }
}
