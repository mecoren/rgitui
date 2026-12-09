use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, px, AnimationExt, App, ClickEvent, CursorStyle, ElementId, FocusHandle, Hsla,
    KeyDownEvent, SharedString, Window,
};
use rgitui_theme::motion::{self, lerp};
use rgitui_theme::{ActiveTheme, MotionDuration, MotionEasing};

use crate::{Label, LabelSize};

/// Event-agnostic toggle callback shared between pointer and keyboard
/// activation.
type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The track and thumb measurements of Argus's toggle: a 40×20 track, an
/// 18-wide thumb slot travelling 20 px, and a 12 px thumb that grows under
/// the pointer.
const TRACK_WIDTH: f32 = 40.0;
const TRACK_HEIGHT: f32 = 20.0;
const KNOB_SLOT: f32 = 18.0;
const KNOB_SIZE: f32 = 12.0;
const TRAVEL: f32 = 20.0;

thread_local! {
    /// The last resting side of every switch, so a switch mounting already on
    /// does not slide in from off. Built per thread like gpui's style caches.
    static LAST_SIDE: RefCell<HashMap<ElementId, bool>> = RefCell::new(HashMap::new());
}

/// Where the thumb starts when `checked` changed since the last render; `None`
/// on the first render and while the side is unchanged.
fn thumb_from(id: &ElementId, checked: bool) -> Option<f32> {
    LAST_SIDE.with(|sides| {
        let previous = sides.borrow_mut().insert(id.clone(), checked);
        previous
            .filter(|previous| *previous != checked)
            .map(|previous| if previous { TRAVEL } else { 0.0 })
    })
}

/// A Fluent-style on/off switch.
///
/// The settings pages use this for boolean options; tri-state choices keep
/// using [`crate::Checkbox`]. Geometry, colours, the On/Off state text and the
/// 167 ms move easing follow Argus's toggle.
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
        let checked = self.checked;
        let (track, border, thumb_color) = if checked {
            (colors.accent, colors.accent, colors.on_accent)
        } else {
            (
                gpui::transparent_black(),
                colors.text_muted,
                colors.text_muted,
            )
        };
        let focus_color = colors.border_focused;
        let hover_track = Hsla {
            l: (colors.accent.l * 1.08).min(1.0),
            ..colors.accent
        };

        let target = if checked { TRAVEL } else { 0.0 };
        let from = thumb_from(&self.id, checked);
        let state_text = if checked {
            rgitui_i18n::t!("settings.toggle.on")
        } else {
            rgitui_i18n::t!("settings.toggle.off")
        };
        let thumb = div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(KNOB_SLOT))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id(ElementId::NamedChild(
                        std::sync::Arc::new(self.id.clone()),
                        "thumb".into(),
                    ))
                    .size(px(KNOB_SIZE))
                    .rounded_full()
                    .bg(thumb_color)
                    .group_hover("rgitui-switch", |s| s.size(px(14.)))
                    .group_active("rgitui-switch", |s| s.w(px(17.)).h(px(14.))),
            );
        let thumb = match from {
            Some(from) => thumb
                .with_animation(
                    (
                        self.id.clone(),
                        if checked { "on" } else { "off" }.to_string(),
                    ),
                    motion::animation(MotionDuration::Fast, MotionEasing::Move),
                    move |thumb, delta| thumb.left(px(lerp(from, target, delta))),
                )
                .into_any_element(),
            None => thumb.left(px(target)).into_any_element(),
        };

        let mut track_el = div()
            .relative()
            .group("rgitui-switch")
            .w(px(TRACK_WIDTH))
            .h(px(TRACK_HEIGHT))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(track)
            .when(checked && !self.disabled, move |el| {
                el.hover(move |s| s.bg(hover_track))
            })
            .child(thumb);

        if self.disabled {
            track_el = track_el.cursor_not_allowed();
        } else if let Some(handle) = &self.focus_handle {
            track_el = track_el
                .track_focus(handle)
                .focus_visible(move |s| s.border_color(focus_color));
        }

        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .min_w(px(26.))
                    .flex()
                    .justify_end()
                    .text_color(colors.text_muted)
                    .child(Label::new(state_text).size(LabelSize::Default)),
            )
            .child(track_el);

        if let Some(label) = self.label {
            row = row.child(Label::new(label).size(LabelSize::Default));
        }

        if self.disabled {
            return row.into_any_element();
        }

        row = row.cursor(CursorStyle::PointingHand);

        let on_toggle = self.on_toggle;
        if let Some(toggle) = on_toggle.clone() {
            row = row.on_key_down(move |event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    toggle(window, cx);
                }
            });
        }

        if let Some(toggle) = on_toggle {
            row = row.on_click(move |_event, window, cx| toggle(window, cx));
        } else if let Some(on_click) = self.on_click {
            row = row.on_click(on_click);
        }

        row.into_any_element()
    }
}
