use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, px, App, ClickEvent, CursorStyle, ElementId, FocusHandle, KeyDownEvent, SharedString,
    Window,
};
use rgitui_theme::{ActiveTheme, Radius};

use crate::{Label, LabelSize};

/// Event-agnostic toggle callback shared between pointer and keyboard
/// activation.
type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A Fluent-style on/off switch.
///
/// The settings pages use this for boolean options; tri-state choices keep
/// using [`crate::Checkbox`]. The thumb moves without an animation for now;
/// the state, geometry and colours follow Argus's 40x20 switch.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    disabled: bool,
    label: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
    on_click: Option<crate::ClickHandler>,
    on_toggle: Option<ToggleHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            disabled: false,
            label: None,
            focus_handle: None,
            on_click: None,
            on_toggle: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Render an accessible label beside the track; the whole row toggles.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.colors();
        let track = if self.checked {
            colors.accent
        } else {
            colors.text_placeholder
        };
        let thumb_color = if self.checked {
            colors.on_accent
        } else {
            colors.background
        };
        let focus_color = colors.border_focused;
        let hover = colors.ghost_element_hover;

        let track_el = div()
            .relative()
            .w(px(40.))
            .h(px(20.))
            .flex_shrink_0()
            .rounded_full()
            .bg(track)
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(if self.checked { 22. } else { 2. }))
                    .w(px(16.))
                    .h(px(16.))
                    .rounded_full()
                    .bg(thumb_color),
            );

        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(track_el);

        if let Some(label) = self.label {
            row = row.child(Label::new(label).size(LabelSize::Default));
        }

        if self.disabled {
            return row.opacity(0.5).into_any_element();
        }

        row = row
            .cursor(CursorStyle::PointingHand)
            .rounded(Radius::SMALL)
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(move |s| s.bg(hover));

        let on_toggle = self.on_toggle;
        if let Some(handle) = self.focus_handle {
            row = row
                .track_focus(&handle)
                .focus_visible(move |s| s.border_color(focus_color).border_1());
            if let Some(toggle) = on_toggle.clone() {
                row = row.on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                        toggle(window, cx);
                    }
                });
            }
        }

        if let Some(toggle) = on_toggle {
            row = row.on_click(move |_event, window, cx| toggle(window, cx));
        } else if let Some(on_click) = self.on_click {
            row = row.on_click(on_click);
        }

        row.into_any_element()
    }
}
