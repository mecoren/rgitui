use gpui::prelude::*;
use gpui::{
    div, point, px, relative, AnyElement, AnyView, App, BoxShadow, ClickEvent, CursorStyle,
    ElementId, Hsla, MouseButton, SharedString, StyleRefinement, Window,
};
use rgitui_theme::{ActiveTheme, Color, Radius, StyledExt};

use crate::{
    hover_face, icon_probe, transparent, Face, Icon, IconName, IconSize, Label, LabelSize, Tooltip,
};

/// A tooltip factory closure matching GPUI's native `.tooltip()` signature.
type TooltipBuilder = Box<dyn Fn(&mut Window, &mut App) -> AnyView + 'static>;

/// Button visual styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonStyle {
    /// The one action a surface exists for (Create, Save, Commit): filled
    /// with the accent, its label in the colour that reads on it. Use it
    /// once per surface.
    Primary,
    /// Solid background color.
    Filled,
    /// Default: transparent, shows bg on hover.
    #[default]
    Subtle,
    /// Border + semi-transparent background.
    Outlined,
    /// Semantic tinted button.
    Tinted(TintColor),
    /// Fully transparent, only text color changes.
    Transparent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintColor {
    Accent,
    Error,
    Warning,
    Success,
}

/// Button sizes controlling height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonSize {
    Large,
    #[default]
    Default,
    Compact,
    None,
}

impl ButtonSize {
    pub fn height(&self) -> gpui::Rems {
        match self {
            ButtonSize::Large => rgitui_theme::rems_from_px(rgitui_theme::Metrics::CONTROL_HEIGHT),
            ButtonSize::Default => {
                rgitui_theme::rems_from_px(rgitui_theme::Metrics::CONTROL_HEIGHT)
            }
            ButtonSize::Compact => {
                rgitui_theme::rems_from_px(rgitui_theme::Metrics::CONTROL_HEIGHT_SMALL)
            }
            ButtonSize::None => rgitui_theme::rems_from_px(20.0),
        }
    }

    fn icon_size(&self) -> IconSize {
        match self {
            ButtonSize::Large | ButtonSize::Default => IconSize::Medium,
            ButtonSize::Compact => IconSize::Small,
            ButtonSize::None => IconSize::XSmall,
        }
    }

    fn label_size(&self) -> LabelSize {
        LabelSize::Default
    }
}

/// Resolved background, hover, active, and border colors for a button style.
struct ResolvedColors {
    background: Option<Hsla>,
    hover: Option<Hsla>,
    active: Option<Hsla>,
    border: Option<Hsla>,
}

/// A colour lifted a little, as Argus brightens a filled button under the
/// pointer: its lightness times 1.08, as the interface's `brightness(1.08)`.
fn brighter(color: Hsla) -> Hsla {
    Hsla {
        l: (color.l * 1.08).min(1.0),
        ..color
    }
}

impl ButtonStyle {
    fn colors(self, cx: &App) -> ResolvedColors {
        let colors = cx.colors();
        match self {
            ButtonStyle::Primary => ResolvedColors {
                background: Some(colors.accent),
                hover: Some(brighter(colors.accent)),
                active: Some(colors.accent.opacity(0.9)),
                border: None,
            },
            ButtonStyle::Filled => ResolvedColors {
                background: Some(colors.element_background),
                hover: Some(colors.element_hover),
                active: Some(colors.ghost_element_active),
                border: None,
            },
            ButtonStyle::Subtle => ResolvedColors {
                background: None,
                hover: Some(colors.ghost_element_hover),
                active: Some(colors.ghost_element_active),
                border: None,
            },
            ButtonStyle::Outlined => ResolvedColors {
                background: Some(colors.element_background),
                hover: Some(colors.element_hover),
                active: Some(colors.ghost_element_active),
                border: Some(colors.border),
            },
            ButtonStyle::Tinted(tint) => {
                let status = cx.status();
                let bg_color = match tint {
                    TintColor::Accent => status.info_background,
                    TintColor::Error => status.error_background,
                    TintColor::Warning => status.warning_background,
                    TintColor::Success => status.success_background,
                };
                ResolvedColors {
                    background: Some(bg_color),
                    hover: Some(Hsla {
                        a: (bg_color.a + 0.1).min(1.0),
                        ..bg_color
                    }),
                    active: Some(Hsla {
                        a: (bg_color.a + 0.2).min(1.0),
                        ..bg_color
                    }),
                    border: None,
                }
            }
            ButtonStyle::Transparent => ResolvedColors {
                background: None,
                hover: Some(colors.ghost_element_hover),
                active: Some(colors.ghost_element_active),
                border: None,
            },
        }
    }

    /// Whether this style paints a solid (non-ghost) surface. Solid styles swap
    /// to the dedicated disabled surface when disabled, and keep their own
    /// surface when selected; ghost styles take the selected background.
    fn is_solid(self) -> bool {
        matches!(
            self,
            ButtonStyle::Primary
                | ButtonStyle::Filled
                | ButtonStyle::Outlined
                | ButtonStyle::Tinted(_)
        )
    }

    /// The label and icon colour for an enabled button of this style, unless
    /// the caller set one.
    fn label_color(self, cx: &App) -> Option<Color> {
        match self {
            ButtonStyle::Primary => Some(Color::Custom(cx.colors().on_accent)),
            _ => None,
        }
    }
}

/// Shared base for [`Button`] and [`IconButton`].
///
/// Owns the single style, state, cursor, focus, and click-handling path so both
/// public components resolve appearance and behavior identically. Callers build a
/// `ButtonLike`, push their content as children, and render it.
#[derive(IntoElement)]
struct ButtonLike {
    id: ElementId,
    style: ButtonStyle,
    size: ButtonSize,
    disabled: bool,
    selected: bool,
    full_width: bool,
    fixed_size: bool,
    tab_index: isize,
    tooltip: Option<TooltipBuilder>,
    on_click: Option<crate::ClickHandler>,
    children: Vec<AnyElement>,
}

impl ButtonLike {
    fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: ButtonStyle::default(),
            size: ButtonSize::default(),
            disabled: false,
            selected: false,
            full_width: false,
            fixed_size: false,
            tab_index: 0,
            tooltip: None,
            on_click: None,
            children: Vec::new(),
        }
    }

    fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    /// Render as a square button sized to [`ButtonSize::height`] on both axes.
    fn fixed_size(mut self, fixed_size: bool) -> Self {
        self.fixed_size = fixed_size;
        self
    }

    fn tab_index(mut self, tab_index: isize) -> Self {
        self.tab_index = tab_index;
        self
    }

    fn tooltip(mut self, tooltip: TooltipBuilder) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    fn on_click(mut self, on_click: Option<crate::ClickHandler>) -> Self {
        self.on_click = on_click;
        self
    }
}

impl ParentElement for ButtonLike {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ButtonLike {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.colors();
        let resolved = self.style.colors(cx);

        let height = self.size.height();
        // Argus's button face: 32 px tall with 12 px side padding, 24 px with
        // 8 px, a 6 px gap to its icon, and a 4 px radius.
        let (padding, gap) = match self.size {
            ButtonSize::Large | ButtonSize::Default => (px(12.), px(6.)),
            ButtonSize::Compact => (px(8.), px(6.)),
            ButtonSize::None => (px(4.), px(4.)),
        };

        // The faces the button eases between: at rest, under the pointer and
        // held down. A selected ghost button keeps its selected face under the
        // pointer, which hover would otherwise hide, and a disabled one has a
        // single face it never leaves.
        let face = if self.disabled {
            let still = if self.style.is_solid() {
                colors.element_disabled
            } else {
                transparent(resolved.hover)
            };
            Face::still(still)
        } else if self.selected && !self.style.is_solid() {
            let selected = colors.ghost_element_selected;
            // As Argus's selected navigation keeps its fill while pressed, a
            // selected ghost button has one face it never leaves.
            Face::new(selected, selected, selected)
        } else {
            let rest = resolved
                .background
                .unwrap_or_else(|| transparent(resolved.hover));
            let hover = resolved.hover.unwrap_or(rest);
            let face = Face::new(rest, hover, resolved.active.unwrap_or(hover));
            if matches!(self.style, ButtonStyle::Primary | ButtonStyle::Tinted(_)) {
                face
            } else {
                // Held down, the label dims to the secondary ink, as Argus
                // dims a plain button's text while its fill darkens.
                face.pressed_text(colors.text_muted)
            }
        };

        // Every style carries a 1px border, transparent unless the style draws
        // one, so the keyboard focus ring can recolour it without shifting the
        // content by a pixel when focus arrives.
        let mut container = div()
            .id(self.id.clone())
            .relative()
            .h_flex()
            .h(height)
            .line_height(relative(1.0))
            .rounded(Radius::SMALL)
            .border_1()
            .border_color(resolved.border.unwrap_or(gpui::transparent_black()));

        // Disabled controls are conventionally removed from the keyboard tab order.
        if !self.disabled {
            container = container.tab_index(self.tab_index);
        }

        if self.fixed_size {
            container = container.w(height).justify_center();
        } else {
            container = container.px(padding).gap(gap);
        }

        if self.full_width {
            container = container.w_full().justify_center();
        }

        if self.disabled {
            // Disabled affordance: the label switches to the disabled text
            // colour and the pointer to not-allowed. Ghost styles are not also
            // faded: the disabled colour is already the dimmest readable tone,
            // and halving it made labels such as "Create PR" all but vanish.
            if resolved.border.is_some() {
                container = container.border_color(colors.border_disabled);
            }
            container = container
                .text_color(colors.text_disabled)
                .cursor_not_allowed();
        } else {
            // A label that takes its colour from the button follows the face:
            // at rest the text colour, while held the secondary ink.
            container = container
                .text_color(colors.text)
                .cursor(CursorStyle::PointingHand);

            container = if self.style == ButtonStyle::Primary {
                // The usual ring is the accent, which vanishes on an accent
                // fill: draw the label colour just inside the edge and the
                // accent ring around it instead.
                let inner = colors.on_accent;
                let ring = colors.border_focused;
                container.focus_visible(move |s: StyleRefinement| {
                    s.border_color(inner).shadow(vec![BoxShadow {
                        color: ring,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(2.),
                        inset: false,
                    }])
                })
            } else {
                let focus_color = colors.border_focused;
                container.focus_visible(move |s: StyleRefinement| s.border_color(focus_color))
            };

            if let Some(on_click) = self.on_click {
                container = container
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(on_click);
            }
        }

        container = container.children(self.children);

        if matches!(self.style, ButtonStyle::Filled | ButtonStyle::Outlined) {
            // Fluent controls carry a stronger bottom edge over the 1px
            // stroke. Drawn inside the button so it never changes its size.
            container = container.overflow_hidden().child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(colors.control_edge),
            );
        }

        if let Some(tooltip) = self.tooltip {
            container = container.tooltip(move |window, cx| tooltip(window, cx));
        }

        // The face switches at once as the pointer enters, holds and leaves,
        // as Argus's controls do.
        hover_face(container, self.id, face, window, cx)
    }
}

/// A clickable button with optional icon and label.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    label_color: Option<Color>,
    icon: Option<IconName>,
    icon_position: IconPosition,
    style: ButtonStyle,
    size: ButtonSize,
    disabled: bool,
    selected: bool,
    full_width: bool,
    tab_index: isize,
    tooltip: Option<TooltipBuilder>,
    on_click: Option<crate::ClickHandler>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IconPosition {
    #[default]
    Start,
    End,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            label_color: None,
            icon: None,
            icon_position: IconPosition::Start,
            style: ButtonStyle::default(),
            size: ButtonSize::default(),
            disabled: false,
            selected: false,
            full_width: false,
            tab_index: 0,
            tooltip: None,
            on_click: None,
        }
    }

    /// Set a plain-text tooltip.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(Box::new(Tooltip::text(tooltip.into())));
        self
    }

    /// Set a tooltip from a factory closure matching GPUI's native `.tooltip()`
    /// signature, allowing richer tooltips (for example with a shortcut hint).
    pub fn tooltip_fn(
        mut self,
        tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_position(mut self, pos: IconPosition) -> Self {
        self.icon_position = pos;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.label_color = Some(color);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// Set the keyboard tab-navigation index. Defaults to `0`, which makes the
    /// button focusable and reachable via Tab.
    pub fn tab_index(mut self, tab_index: isize) -> Self {
        self.tab_index = tab_index;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let label_color = if self.disabled {
            Color::Disabled
        } else if self.selected {
            Color::Accent
        } else {
            self.label_color
                .or_else(|| self.style.label_color(cx))
                .unwrap_or(Color::Default)
        };

        let icon_el = self.icon.map(|name| {
            Icon::new(name)
                .size(self.size.icon_size())
                .color(label_color)
                .animated(self.id.clone())
        });
        // A plain label takes the button's own text colour, so the face can dim
        // it while the button is held; an icon keeps the colour it is drawn
        // with, as in Argus.
        let label_el = Label::new(self.label)
            .size(self.size.label_size())
            .color(label_color)
            .when(matches!(label_color, Color::Default), |label| {
                label.inherit_text_color()
            });

        let control = self.id.clone();
        let has_icon = self.icon.is_some();
        let mut base = ButtonLike::new(self.id)
            .style(self.style)
            .size(self.size)
            .disabled(self.disabled)
            .selected(self.selected)
            .full_width(self.full_width)
            .tab_index(self.tab_index)
            .on_click(self.on_click);

        if let Some(tooltip) = self.tooltip {
            base = base.tooltip(tooltip);
        }

        let element = match self.icon_position {
            IconPosition::Start => base.children(icon_el).child(label_el),
            IconPosition::End => base.child(label_el).children(icon_el),
        };
        // The pointer coming onto the button moves its icon, as in Argus.
        if has_icon && !self.disabled {
            element.child(icon_probe(control))
        } else {
            element
        }
    }
}

/// An icon-only button.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    color: Color,
    style: ButtonStyle,
    size: ButtonSize,
    disabled: bool,
    selected: bool,
    loading: bool,
    tab_index: isize,
    tooltip: Option<TooltipBuilder>,
    on_click: Option<crate::ClickHandler>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        Self {
            id: id.into(),
            icon,
            color: Color::Default,
            style: ButtonStyle::Subtle,
            size: ButtonSize::Default,
            disabled: false,
            selected: false,
            loading: false,
            tab_index: 0,
            tooltip: None,
            on_click: None,
        }
    }

    /// Set a plain-text tooltip.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(Box::new(Tooltip::text(tooltip.into())));
        self
    }

    /// Set a tooltip from a factory closure matching GPUI's native `.tooltip()`
    /// signature, allowing richer tooltips (for example with a shortcut hint).
    pub fn tooltip_fn(
        mut self,
        tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// While `loading`, the icon turns a full circle each second, as the
    /// spinner does: for a button whose click starts work that takes a while.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Set the keyboard tab-navigation index. Defaults to `0`, which makes the
    /// button focusable and reachable via Tab.
    pub fn tab_index(mut self, tab_index: isize) -> Self {
        self.tab_index = tab_index;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon_color = if self.disabled {
            Color::Disabled
        } else if self.selected {
            Color::Accent
        } else {
            self.style.label_color(cx).unwrap_or(self.color)
        };

        let control = self.id.clone();
        let icon_el = Icon::new(self.icon)
            .size(self.size.icon_size())
            .color(icon_color)
            .spinning(self.loading)
            .animated(control.clone());

        let mut base = ButtonLike::new(self.id)
            .style(self.style)
            .size(self.size)
            .disabled(self.disabled)
            .selected(self.selected)
            .fixed_size(true)
            .tab_index(self.tab_index)
            .on_click(self.on_click);

        if let Some(tooltip) = self.tooltip {
            base = base.tooltip(tooltip);
        }

        let button = base.child(icon_el);
        // The pointer coming onto the button moves its icon, as in Argus.
        if self.disabled {
            button
        } else {
            button.child(icon_probe(control))
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{div, point, px, Context, MouseButton, ParentElement, Render};
    use rgitui_test_support::ViewTest;

    use super::*;

    /// A page holding one button at its top-left corner.
    struct Page;

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(Button::new("save", "Save").on_click(|_, _, _| {}))
        }
    }

    /// A page with the pointer parked away from its button: a fresh window
    /// starts with the pointer at the top-left corner, on top of it.
    fn open() -> ViewTest<Page> {
        let mut view = ViewTest::open(|_, _| Page);
        view.app().run_until_parked();
        view.simulate_mouse_move(point(px(600.), px(400.)));
        view.app().run_until_parked();
        let _ = next_frame(&mut view);
        view
    }

    /// Delivers the next frame and reports how many frame callbacks were
    /// waiting for it: zero means nothing asked to be drawn again.
    fn next_frame<V: Render>(view: &mut ViewTest<V>) -> usize {
        let callbacks = view.update(|_, window, cx| window.simulate_next_frame(cx));
        view.app().run_until_parked();
        callbacks
    }

    fn point_at_button(view: &mut ViewTest<Page>) {
        view.simulate_mouse_move(point(px(10.), px(10.)));
        view.app().run_until_parked();
    }

    #[test]
    fn a_button_at_rest_asks_for_no_frames() {
        let mut view = open();
        assert_eq!(next_frame(&mut view), 0, "an idle button stays idle");
    }

    #[test]
    fn the_face_switches_at_once_under_the_pointer_and_out_again() {
        let mut view = open();

        point_at_button(&mut view);
        assert_eq!(
            next_frame(&mut view),
            0,
            "hovering draws no animation frames"
        );

        view.simulate_mouse_move(point(px(600.), px(400.)));
        view.app().run_until_parked();
        assert_eq!(next_frame(&mut view), 0, "leaving draws none either");
    }

    #[test]
    fn holding_the_button_down_switches_it_at_once() {
        let mut view = open();
        point_at_button(&mut view);
        assert_eq!(next_frame(&mut view), 0);

        view.simulate_mouse_down(point(px(10.), px(10.)), MouseButton::Left);
        view.app().run_until_parked();
        assert_eq!(
            next_frame(&mut view),
            0,
            "a press draws no animation frames"
        );

        view.simulate_mouse_up(point(px(10.), px(10.)), MouseButton::Left);
        view.app().run_until_parked();
        assert_eq!(next_frame(&mut view), 0, "letting go draws none either");
    }

    #[test]
    fn pointing_at_an_icon_button_sets_its_icon_moving() {
        struct IconPage;

        impl Render for IconPage {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(IconButton::new("settings-icon", IconName::Settings))
            }
        }

        let mut view = ViewTest::open(|_, _| IconPage);
        view.app().run_until_parked();
        view.simulate_mouse_move(point(px(600.), px(400.)));
        view.app().run_until_parked();
        let _ = next_frame(&mut view);

        view.simulate_mouse_move(point(px(10.), px(10.)));
        view.app().run_until_parked();
        assert!(
            next_frame(&mut view) > 0,
            "the icon moves as the pointer comes onto the button"
        );
    }

    #[test]
    fn a_loading_icon_keeps_turning() {
        struct Loading;

        impl Render for Loading {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(IconButton::new("refresh", IconName::Refresh).loading(true))
            }
        }

        let mut view = ViewTest::open(|_, _| Loading);
        view.app().run_until_parked();
        assert!(
            next_frame(&mut view) > 0,
            "a loading icon asks for animation frames"
        );
        assert!(
            next_frame(&mut view) > 0,
            "and keeps asking, rather than turning once"
        );
    }

    #[test]
    fn a_disabled_button_never_animates() {
        struct Disabled;

        impl Render for Disabled {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(Button::new("save", "Save").disabled(true))
            }
        }

        let mut view = ViewTest::open(|_, _| Disabled);
        view.app().run_until_parked();
        view.simulate_mouse_move(point(px(10.), px(10.)));
        view.app().run_until_parked();
        let callbacks = view.update(|_, window, cx| window.simulate_next_frame(cx));
        assert_eq!(callbacks, 0);
    }
}
