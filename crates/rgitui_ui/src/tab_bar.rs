use std::cell::RefCell;
use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{
    div, point, px, AnimationExt, AnyElement, App, Bounds, BoxShadow, ClickEvent, CursorStyle, Div,
    ElementId, Entity, FontWeight, Hsla, Pixels, Point, Render, ScrollHandle, SharedString,
    Stateful, Window,
};
use rgitui_theme::{
    motion, rems_from_px, ActiveTheme, Color, MotionDuration, MotionEasing, StyledExt, ThemeColors,
    TypeSize,
};
use smallvec::SmallVec;

use crate::{Icon, IconButton, IconName, IconSize, Scrollbar, ScrollbarHover};

/// Argus's navigation mark: one accent bar under the selected tab, sliding to
/// the next one in 250 ms, rather than each tab drawing its own. The bar spans
/// the tab's label — it is as wide as the text above it, not a fixed stub — so
/// it is placed from bounds measured at prepaint.
const MARK_HEIGHT: f32 = 3.0;

struct TabMarkState {
    selected: usize,
    /// Each tab's label as (left, width) relative to the first tab: the tab's
    /// bounds with its own horizontal padding taken off.
    spans: Vec<(f32, f32)>,
    /// The last move, kept so a re-render keeps the running animation
    /// instead of dropping it halfway.
    slide: Option<((f32, f32), (f32, f32))>,
    epoch: u32,
}

thread_local! {
    static TAB_MARKS: RefCell<HashMap<&'static str, TabMarkState>> =
        RefCell::new(HashMap::new());
}

/// The label's (left, width) inside each tab, relative to the first tab.
fn mark_spans(bounds: &[Bounds<Pixels>], tab_padding: f32) -> Vec<(f32, f32)> {
    // The mark is the strip's first child, so the tabs follow it and the
    // first tab anchors the strip's content origin.
    let Some(first) = bounds.get(1) else {
        return Vec::new();
    };
    bounds[1..]
        .iter()
        .map(|bounds| {
            let left = f32::from(bounds.left() - first.left()) + tab_padding;
            let width = (f32::from(bounds.size.width) - tab_padding * 2.).max(0.);
            (left, width)
        })
        .collect()
}

fn record_mark(
    key: &'static str,
    active: usize,
    spans: Vec<(f32, f32)>,
    window: &mut Window,
    cx: &mut App,
) {
    if spans.is_empty() {
        return;
    }
    let changed = TAB_MARKS.with(|marks| {
        let mut marks = marks.borrow_mut();
        let state = marks.entry(key).or_insert_with(|| TabMarkState {
            selected: active,
            spans: spans.clone(),
            slide: None,
            epoch: 0,
        });
        if state.spans == spans {
            return false;
        }
        state.spans = spans;
        // A resize mid-slide would leave it aiming at the old spot.
        state.slide = None;
        true
    });
    if changed {
        let view = window.current_view();
        window.defer(cx, move |_, cx| cx.notify(view));
    }
}

/// Tracks the strip's tab placement after layout and notifies once, so the
/// mark is drawn at the measured spot on the next frame. `tab_padding` is a
/// tab's horizontal padding, which its label does not fill.
pub fn tab_mark_prepaint(
    key: &'static str,
    active: usize,
    tab_padding: f32,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| record_mark(key, active, mark_spans(&bounds, tab_padding), window, cx)
}

/// The same, for a strip whose tabs scroll sideways: a scrolling div hands
/// `on_children_prepainted` no bounds, but its [`ScrollHandle`] keeps them.
pub fn tab_mark_prepaint_from_scroll(
    key: &'static str,
    active: usize,
    scroll: &ScrollHandle,
    tab_padding: f32,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    let scroll = scroll.clone();
    move |_, window, cx| {
        // The mark itself is the strip's first child.
        let Some(first) = scroll.bounds_for_item(1) else {
            return;
        };
        let spans = (1..)
            .map_while(|index| scroll.bounds_for_item(index))
            .map(|bounds| {
                let left = f32::from(bounds.left() - first.left()) + tab_padding;
                let width = (f32::from(bounds.size.width) - tab_padding * 2.).max(0.);
                (left, width)
            })
            .collect();
        record_mark(key, active, spans, window, cx);
    }
}

/// The navigation mark, to be its strip's first child. `padding` is the
/// strip's horizontal padding: the first tab starts that far in. The spans it
/// draws were already narrowed to each tab's label when the strip was
/// measured, so the mark only adds that padding back.
pub fn tab_mark(
    key: &'static str,
    active: usize,
    padding: f32,
    colors: &ThemeColors,
) -> AnyElement {
    let (target, slide, epoch) = TAB_MARKS.with(|marks| {
        let mut marks = marks.borrow_mut();
        let Some(state) = marks.get_mut(key) else {
            return (None, None, 0);
        };
        if state.selected != active {
            let from = state.spans.get(state.selected).copied();
            let to = state.spans.get(active).copied();
            state.selected = active;
            state.slide = from.zip(to);
            if state.slide.is_some() {
                state.epoch += 1;
            }
        }
        (state.spans.get(active).copied(), state.slide, state.epoch)
    });

    let Some(target) = target else {
        // Nothing measured yet: keep the first child slot so the next
        // prepaint has a stable origin to read.
        return div()
            .absolute()
            .bottom(px(2.))
            .w(px(0.))
            .h(px(MARK_HEIGHT))
            .opacity(0.)
            .into_any_element();
    };

    let at = move |span: (f32, f32)| (padding + span.0, span.1);
    let (left, width) = at(target);
    let mark = div()
        .absolute()
        .bottom(px(2.))
        .left(px(left))
        .w(px(width))
        .h(px(MARK_HEIGHT))
        .rounded(px(2.))
        .bg(colors.text_accent);
    match slide {
        Some((from, to)) => {
            let (from_left, from_width) = at(from);
            let (to_left, to_width) = at(to);
            mark.with_animation(
                ElementId::Name(format!("{key}-mark-{epoch}").into()),
                motion::animation(MotionDuration::Slow, MotionEasing::Move),
                move |mark, delta| {
                    mark.left(px(motion::lerp(from_left, to_left, delta)))
                        .w(px(motion::lerp(from_width, to_width, delta)))
                },
            )
            .into_any_element()
        }
        None => mark.into_any_element(),
    }
}

/// Geometry of the card tabs a tab strip is made of: the selected tab is the
/// raised card, WPS-style, while the others sit flat on the strip with thin
/// separators between them, like Edge's unselected tabs.
const TAB_HEIGHT: f32 = 26.0;
const TAB_BAR_HEIGHT: f32 = 34.0;
/// The widest a title may draw before it is clipped; hovering the tab then
/// shows the full path in its tooltip.
const TAB_TITLE_MAX_WIDTH: f32 = 84.0;
/// Height of the hairline between two unselected tabs.
const TAB_SEPARATOR_HEIGHT: f32 = 14.0;
const TAB_PADDING_X: f32 = 8.0;
const TAB_GAP: f32 = 4.0;
/// The trailing slot shared by the change dot and the close button.
const TAB_SLOT: f32 = 20.0;

/// The soft lift under the active card. The shadow is the theme's scrim
/// (always black) at a fraction of its strength, so it stays a neutral
/// shading in dark and light themes alike.
fn tab_shadow(colors: &ThemeColors) -> Vec<BoxShadow> {
    let shading = |y: f32, blur: f32, alpha: f32| BoxShadow {
        color: Hsla {
            a: alpha,
            ..colors.scrim_background
        },
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![shading(1., 3., 0.12), shading(0., 1., 0.06)]
}

/// Interactions the tab bar does not draw itself — being dragged, or
/// accepting a drop — applied to the tab's element once it is built. Keeping
/// them boxed lets a tab take any payload type without the bar knowing it.
type ElementRefinement = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

/// A single tab in a tab bar.
#[derive(IntoElement)]
pub struct Tab {
    id: ElementId,
    label: SharedString,
    active: bool,
    separated: bool,
    dirty: bool,
    unseen: bool,
    closeable: bool,
    icon: Option<IconName>,
    tooltip: Option<SharedString>,
    on_click: Option<crate::ClickHandler>,
    on_close: Option<crate::ClickHandler>,
    drag: Option<ElementRefinement>,
    drop: Option<ElementRefinement>,
}

impl Tab {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active: false,
            separated: false,
            dirty: false,
            unseen: false,
            closeable: true,
            icon: None,
            tooltip: None,
            on_click: None,
            on_close: None,
            drag: None,
            drop: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Draw the hairline after the tab. Edge separates its unselected tabs
    /// with one, including after the last tab in the strip.
    pub fn separated(mut self, separated: bool) -> Self {
        self.separated = separated;
        self
    }

    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// Something in the tab changed since the user last looked at it, such
    /// as a worktree an agent is working in.
    pub fn unseen(mut self, unseen: bool) -> Self {
        self.unseen = unseen;
        self
    }

    pub fn closeable(mut self, closeable: bool) -> Self {
        self.closeable = closeable;
        self
    }

    /// A leading icon, as the document-type icon on a WPS tab. Tabs without
    /// one stay text-only.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Text shown when the pointer rests on the tab, e.g. the full path behind
    /// a tab labelled with only a folder name.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Box::new(handler));
        self
    }

    /// Makes the tab draggable: `value` travels with the drag and
    /// `constructor` builds the view drawn under the pointer meanwhile.
    pub fn on_drag<T, W>(
        mut self,
        value: T,
        constructor: impl Fn(&T, Point<Pixels>, &mut Window, &mut App) -> Entity<W> + 'static,
    ) -> Self
    where
        T: 'static,
        W: 'static + Render,
    {
        self.drag = Some(Box::new(move |tab| tab.on_drag(value, constructor)));
        self
    }

    /// Accepts a drop of a `T` dragged over this tab.
    pub fn on_drop<T: 'static>(
        mut self,
        listener: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.drop = Some(Box::new(move |tab| tab.on_drop(listener)));
        self
    }
}

impl RenderOnce for Tab {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.colors();

        let resting_bg = if self.active {
            colors.tab_active_background
        } else {
            // Unselected tabs sit flat on the strip; only the selected one is
            // a raised card.
            gpui::transparent_black()
        };
        let hover_bg = if self.active {
            colors.tab_active_background
        } else {
            colors.ghost_element_hover
        };
        let pressed_bg = if self.active {
            colors.tab_active_background
        } else {
            colors.ghost_element_active
        };

        let mut tab = div()
            .id(self.id.clone())
            .group("tab")
            .relative()
            .h_flex()
            .flex_shrink_0()
            .h(rems_from_px(TAB_HEIGHT))
            .px(px(TAB_PADDING_X))
            .gap(px(TAB_GAP))
            .rounded_medium()
            .bg(resting_bg)
            .cursor(CursorStyle::PointingHand)
            .active(move |s| s.bg(pressed_bg));

        if self.active {
            // The active card is the raised one; the shadow lifts it off the
            // strip the way WPS's white card sits above the coloured band.
            tab = tab.shadow(tab_shadow(colors));
        } else {
            tab = tab.hover(move |s| s.bg(hover_bg));
        }

        if let Some(on_click) = self.on_click {
            tab = tab.on_click(on_click);
        }

        if let Some(tooltip) = self.tooltip {
            tab = tab.tooltip(crate::Tooltip::text(tooltip));
        }

        // Edge's hairline after an unselected tab. It sits in the middle of
        // the gap to the next tab (or just past the last one), and steps
        // aside while the tab is hovered.
        if self.separated && !self.active {
            tab = tab.child(
                div()
                    .absolute()
                    .right(px(-(TAB_GAP / 2.0 + 0.5)))
                    .top(px((TAB_HEIGHT - TAB_SEPARATOR_HEIGHT) / 2.))
                    .w(px(1.))
                    .h(px(TAB_SEPARATOR_HEIGHT))
                    .bg(colors.border_strong)
                    .group_hover("tab", |s| s.opacity(0.)),
            );
        }

        // Leading icon, as a WPS tab carries its file-type mark.
        if let Some(icon) = self.icon {
            tab = tab.child(
                Icon::new(icon)
                    .size(IconSize::XSmall)
                    .color(if self.active {
                        Color::Accent
                    } else {
                        Color::Muted
                    }),
            );
        }

        let label = div()
            .min_w_0()
            .overflow_x_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(rems_from_px(TypeSize::CAPTION))
            .font_weight(if self.active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(colors.text)
            .child(self.label);

        // The title grows with its text up to `TAB_TITLE_MAX_WIDTH`, then is
        // ellipsized; the tab's tooltip carries the full path on hover.
        let label_slot = div()
            .flex()
            .items_center()
            .h_full()
            .min_w_0()
            .max_w(rems_from_px(TAB_TITLE_MAX_WIDTH))
            .overflow_x_hidden()
            .child(label);
        tab = tab.child(label_slot);

        if self.unseen {
            tab = tab.child(
                div()
                    .flex_shrink_0()
                    .w(px(5.))
                    .h(px(5.))
                    .rounded_full()
                    .bg(cx.status().info),
            );
        }

        // Closing and unsaved changes share the trailing slot, as on qraft's
        // editor tabs: a change dot sits there at rest, and hovering the tab
        // swaps it for the close button in the same spot.
        let mut slot = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .size(px(TAB_SLOT));

        if self.dirty {
            slot = slot.child(
                div()
                    .w(px(5.))
                    .h(px(5.))
                    .rounded_full()
                    .bg(colors.text_accent)
                    .group_hover("tab", |s| s.opacity(0.)),
            );
        }

        if self.closeable {
            let mut close_btn = IconButton::new(
                ElementId::Name(format!("{}-close", self.id).into()),
                IconName::X,
            )
            .size(crate::ButtonSize::None)
            .color(Color::Muted)
            .tooltip(rgitui_i18n::t!("common.close"));

            if let Some(on_close) = self.on_close {
                close_btn = close_btn.on_click(move |event, window, cx| {
                    // Prevent the click from bubbling to the tab row, which would
                    // otherwise activate the tab on the same gesture that closes it.
                    cx.stop_propagation();
                    on_close(event, window, cx);
                });
            }

            slot = slot.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .invisible()
                    .group_hover("tab", |s| s.visible())
                    .child(close_btn),
            );
        }
        tab = tab.child(slot);

        if let Some(drag) = self.drag {
            tab = drag(tab);
        }
        if let Some(drop) = self.drop {
            tab = drop(tab);
        }

        tab
    }
}

/// A horizontal tab bar containing multiple tabs. Each tab marks itself when
/// it is the active one, so the bar only arranges them.
#[derive(Default)]
struct TabBarPointer {
    hovered: bool,
}

#[derive(IntoElement)]
pub struct TabBar {
    tabs: SmallVec<[AnyElement; 4]>,
    end_slot: Option<AnyElement>,
    scroll: Option<ScrollHandle>,
    wrap: bool,
}

impl Default for TabBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TabBar {
    pub fn new() -> Self {
        Self {
            tabs: SmallVec::new(),
            end_slot: None,
            scroll: None,
            wrap: false,
        }
    }

    pub fn tab(mut self, tab: impl IntoElement) -> Self {
        self.tabs.push(tab.into_any_element());
        self
    }

    pub fn end_slot(mut self, slot: impl IntoElement) -> Self {
        self.end_slot = Some(slot.into_any_element());
        self
    }

    /// The strip scrolls sideways with a mouse wheel (Shift+wheel also works,
    /// as the platform sends it as a horizontal delta) when the tabs overflow
    /// the bar. `scroll` keeps that position across frames and lets the owner
    /// bring the active tab back into view.
    pub fn scroll(mut self, scroll: ScrollHandle) -> Self {
        self.scroll = Some(scroll);
        self
    }

    /// Flow the tabs onto as many rows as they need instead of keeping them
    /// on one scrolling row. The bar grows with its rows; no scrollbar or
    /// horizontal scrolling is drawn.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }
}

impl RenderOnce for TabBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.wrap {
            let colors = cx.colors();
            let mut bar = div()
                .id("project-tab-bar")
                .relative()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .w_full()
                .px(px(4.))
                .py(px(4.))
                .gap(px(4.))
                .bg(colors.tab_bar_background)
                .children(self.tabs);
            if let Some(end) = self.end_slot {
                bar = bar.child(div().h_flex().flex_shrink_0().child(end));
            }
            return bar.into_any_element();
        }

        let scroll_hover = window.use_keyed_state(
            ElementId::Name("project-tab-bar-scroll-hover".into()),
            cx,
            |_, _| ScrollbarHover::default(),
        );
        let (scrollbar_hovered, scrollbar_hover) = {
            let state = scroll_hover.read(cx);
            (state.is_hovered(), state.clone())
        };
        let pointer = window.use_keyed_state(
            ElementId::Name("project-tab-bar-pointer".into()),
            cx,
            |_, _| TabBarPointer::default(),
        );
        let over_bar = pointer.read(cx).hovered;
        let hover_pointer = pointer.clone();
        let colors = cx.colors();
        let scroll = self.scroll.unwrap_or_default();

        let mut strip = div()
            .id("tab-bar-strip")
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_1()
            .min_w_0()
            .px(px(4.))
            .gap(px(4.))
            .overflow_x_scroll()
            .track_scroll(&scroll);
        for tab in self.tabs {
            strip = strip.child(tab);
        }

        let mut bar = div()
            .id("project-tab-bar")
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(rems_from_px(TAB_BAR_HEIGHT))
            .bg(colors.tab_bar_background)
            .overflow_x_hidden()
            .child(strip)
            .on_hover(move |hovered, _window, cx| {
                let hovered = *hovered;
                hover_pointer.update(cx, |state, cx| {
                    if state.hovered == hovered {
                        return;
                    }
                    state.hovered = hovered;
                    cx.notify();
                });
            });

        // End slot (e.g., + button)
        if let Some(end) = self.end_slot {
            bar = bar.child(div().h_flex().flex_shrink_0().pr(px(4.)).child(end));
        }

        // Like qraft's hover scrollbar: the strip stays clean at rest and
        // shows its thin horizontal bar while the pointer is over it or on
        // the bar itself. The overlay's hitbox blocks hover from reaching the
        // strip behind it, so the bar reports its own hover/drag state.
        let show_scrollbar = over_bar || scrollbar_hovered;
        bar.child(
            div().when(!show_scrollbar, |el| el.invisible()).child(
                Scrollbar::horizontal("project-tab-scrollbar", scroll)
                    .overlay()
                    .track_hover(scrollbar_hover),
            ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    fn strip_bounds(left: f32, width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(left), px(0.)), size(px(width), px(26.)))
    }

    #[test]
    fn mark_spans_are_the_tab_labels_relative_to_the_first_tab() {
        // The mark is the strip's first child; the tabs follow it.
        let bounds = [
            strip_bounds(0., 0.),
            strip_bounds(6., 40.),
            strip_bounds(50., 30.),
        ];

        // The padding a tab puts around its label is not part of the line.
        assert_eq!(mark_spans(&bounds, 8.), [(8., 24.), (52., 14.)]);
    }

    #[test]
    fn an_unmeasured_strip_has_no_spans() {
        assert_eq!(mark_spans(&[], 8.), Vec::<(f32, f32)>::new());
        assert_eq!(
            mark_spans(&[strip_bounds(0., 0.)], 8.),
            Vec::<(f32, f32)>::new()
        );
    }

    #[test]
    fn a_label_narrower_than_its_padding_leaves_no_negative_span() {
        assert_eq!(
            mark_spans(&[strip_bounds(0., 0.), strip_bounds(6., 10.)], 8.),
            [(8., 0.)]
        );
    }

    #[test]
    fn the_wheel_scrolls_an_overflowing_tab_strip_sideways() {
        use gpui::{div, Context, IntoElement, ParentElement, Render, Window};
        use rgitui_test_support::ViewTest;

        struct Page {
            scroll: ScrollHandle,
        }

        impl Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let mut bar = TabBar::new().scroll(self.scroll.clone());
                for index in 0..12 {
                    bar = bar.tab(Tab::new(
                        ElementId::NamedInteger("test-tab".into(), index),
                        SharedString::from(format!("repository-name-{index}")),
                    ));
                }
                div()
                    .size_full()
                    .v_flex()
                    .child(div().h(px(30.)))
                    .child(bar)
                    .child(div().flex_1().min_h_0().w_full())
            }
        }

        let mut view = ViewTest::open(|_, _| Page {
            scroll: ScrollHandle::new(),
        });
        view.simulate_mouse_move(point(px(200.), px(45.)));
        view.simulate_scroll(point(px(200.), px(45.)), point(px(0.), px(-120.)));
        let offset = view.read(|page, _| page.scroll.offset().x);
        assert!(
            offset < px(0.),
            "the strip should have scrolled: {offset:?}"
        );
    }

    #[test]
    fn wrapped_tabs_grow_the_bar_to_fit_their_rows() {
        use std::cell::Cell;
        use std::rc::Rc;

        use gpui::{canvas, div, Context, IntoElement, ParentElement, Render, Window};
        use rgitui_test_support::ViewTest;

        struct Page {
            wrap: bool,
            below_top: Rc<Cell<f32>>,
        }

        impl Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let mut bar = TabBar::new();
                if self.wrap {
                    bar = bar.wrap();
                }
                for index in 0..10 {
                    bar = bar.tab(Tab::new(
                        ElementId::NamedInteger("wrapped-tab".into(), index),
                        SharedString::from(format!("repository-name-{index}")),
                    ));
                }
                let below_top = self.below_top.clone();
                div()
                    .size_full()
                    .v_flex()
                    .child(div().w(px(200.)).child(bar))
                    .child(
                        canvas(
                            move |bounds, _, _| below_top.set(f32::from(bounds.top())),
                            |_, _, _, _| {},
                        )
                        .h(px(10.))
                        .w_full(),
                    )
            }
        }

        let mut single = ViewTest::open(|_, _| Page {
            wrap: false,
            below_top: Rc::new(Cell::new(0.)),
        });
        single.draw();
        let single_top = single.read(|page, _| page.below_top.get());

        let mut wrapped = ViewTest::open(|_, _| Page {
            wrap: true,
            below_top: Rc::new(Cell::new(0.)),
        });
        wrapped.draw();
        let wrapped_top = wrapped.read(|page, _| page.below_top.get());

        assert_eq!(single_top, TAB_BAR_HEIGHT);
        assert!(
            wrapped_top > TAB_BAR_HEIGHT * 2.,
            "tabs should wrap onto several rows: single={single_top}, wrapped={wrapped_top}"
        );
    }
}
