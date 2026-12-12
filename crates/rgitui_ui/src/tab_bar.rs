use std::cell::RefCell;
use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{
    div, px, AnimationExt, AnyElement, App, Bounds, ClickEvent, CursorStyle, Div, ElementId,
    Entity, Pixels, Point, Render, ScrollHandle, SharedString, Stateful, Window,
};
use rgitui_theme::{
    motion, rems_from_px, ActiveTheme, Color, MotionDuration, MotionEasing, StyledExt, ThemeColors,
    TypeSize,
};
use smallvec::SmallVec;

use crate::{IconButton, IconName};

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

fn tab_label_color(active: bool, hovered: bool, colors: &ThemeColors) -> gpui::Hsla {
    if active || hovered {
        colors.text
    } else {
        colors.text_muted
    }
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
    dirty: bool,
    unseen: bool,
    closeable: bool,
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
            dirty: false,
            unseen: false,
            closeable: true,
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
        let bg = if self.active {
            colors.tab_active_background
        } else {
            colors.tab_inactive_background
        };

        let label_color = tab_label_color(self.active, false, colors);
        let hover_label_color = tab_label_color(false, true, colors);

        let active_bg = colors.ghost_element_active;

        let mut tab = div()
            .id(self.id.clone())
            .group("tab")
            .relative()
            .h_flex()
            // Fill the bar so the active indicator sits on the bar's bottom
            // edge instead of floating a pixel above it.
            .h_full()
            .px(px(12.))
            .gap_1()
            .bg(bg)
            .cursor(CursorStyle::PointingHand)
            .active(move |s| s.bg(active_bg));

        // Only inactive tabs take the hover background: on the active tab it
        // would replace the background that marks it as active.
        if !self.active {
            tab = tab.hover(|s| s.bg(colors.ghost_element_hover));
        }

        // The indicator is always laid out, transparent on inactive tabs, so
        // its position never changes when the tab becomes active.

        if let Some(on_click) = self.on_click {
            tab = tab.on_click(on_click);
        }

        if let Some(tooltip) = self.tooltip {
            tab = tab.tooltip(crate::Tooltip::text(tooltip));
        }

        // Dirty indicator
        if self.dirty {
            tab = tab.child(
                div()
                    .w(px(6.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(colors.text_accent),
            );
        }

        let mut label = div()
            .min_w_0()
            .overflow_x_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(rems_from_px(TypeSize::BODY))
            .font_weight(if self.active {
                gpui::FontWeight::MEDIUM
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(label_color)
            .child(self.label);
        if !self.active {
            label = label.group_hover("tab", move |style| style.text_color(hover_label_color));
        }

        // The active tab's mark fills its label's width on the tab's bottom
        // edge, painted by the tab itself: a tab is wider than its label (its
        // padding, its change dot, its close button), and the strip's shared
        // mark would be hidden behind the tab's own background.
        let mut label_slot = div()
            .relative()
            .flex()
            .items_center()
            .h_full()
            .min_w_0()
            .child(label);
        if self.active {
            label_slot = label_slot.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(2.))
                    .h(px(MARK_HEIGHT))
                    .rounded(px(2.))
                    .bg(colors.text_accent),
            );
        }
        tab = tab.child(label_slot);

        if self.unseen {
            tab = tab.child(
                div()
                    .flex_shrink_0()
                    .w(px(6.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(cx.status().info),
            );
        }

        // Close button (visible on hover or when active)
        if self.closeable {
            let is_active = self.active;
            let mut close_btn = IconButton::new(
                ElementId::Name(format!("{}-close", self.id).into()),
                IconName::X,
            )
            .size(crate::ButtonSize::Compact)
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

            // Only show close button on hover or when tab is active
            tab = tab.child(
                div()
                    .when(!is_active, |el| {
                        el.invisible().group_hover("tab", |s| s.visible())
                    })
                    .child(close_btn),
            );
        }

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
#[derive(IntoElement)]
pub struct TabBar {
    tabs: SmallVec<[AnyElement; 4]>,
    end_slot: Option<AnyElement>,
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
}

impl RenderOnce for TabBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.colors();

        let mut bar = div()
            .h_flex()
            .w_full()
            .h(rgitui_theme::rems_from_px(30.))
            .bg(colors.tab_bar_background)
            .border_b_1()
            // The bar sits on a near-white surface, where the faint border
            // the panel strips use would not read as a line.
            .border_color(colors.border_strong)
            .overflow_x_hidden();

        // Scrollable tab area
        let mut tab_area = div().h_flex().h_full().flex_1().min_w_0();
        for tab in self.tabs {
            tab_area = tab_area.child(tab);
        }
        bar = bar.child(tab_area);

        // End slot (e.g., + button)
        if let Some(end) = self.end_slot {
            bar = bar.child(div().h_flex().px_1().child(end));
        }

        bar
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn inactive_tab_text_turns_ink_while_the_whole_tab_is_hovered() {
        let colors = rgitui_theme::argus::dark().colors;

        assert_eq!(tab_label_color(false, false, &colors), colors.text_muted);
        assert_eq!(tab_label_color(false, true, &colors), colors.text);
        assert_eq!(tab_label_color(true, false, &colors), colors.text);
        assert_eq!(tab_label_color(true, true, &colors), colors.text);
    }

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
}
