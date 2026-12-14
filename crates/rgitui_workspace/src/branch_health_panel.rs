//! Branch Health Panel — a searchable, filterable table of local branches.
//!
//! The panel carries three things that work together:
//!
//! - **Health chips** (All / Unmerged / Stale / Diverged), each with its count.
//! - **A search bar** in the shape of the IDE's Git log bar: a text-or-hash
//!   field with `.*` (regex) and `Cc` (case) toggles, plus branch / user /
//!   date / path filters and a sort control.
//! - **A table** whose header filters the list by the values a column holds:
//!   several values in one column are an OR, columns combine as an AND.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    anchored, canvas, deferred, div, px, relative, uniform_list, Anchor, AnyElement, App, Bounds,
    ClickEvent, Context, ElementId, Entity, FocusHandle, Hsla, ListSizingBehavior, MouseButton,
    MouseDownEvent, Pixels, Render, SharedString, Stateful, UniformListScrollHandle, WeakEntity,
    Window,
};
use rgitui_git::{BranchInfo, GitProject, GitProjectEvent};
use rgitui_i18n::{key, t};
use rgitui_theme::{scaled_px, ActiveTheme, Color, StyledExt};
use rgitui_ui::{
    hover_face, scrollable, transparent, Button, ButtonSize, ButtonStyle, CheckState, Checkbox,
    Face, Icon, IconName, IconSize, Label, LabelSize, Scrollbar, TextInput, TextInputEvent,
    Tooltip,
};

use crate::branch_filter::{
    self, BranchColumn, BranchQuery, BranchSort, ColumnFit, FilterDomain, Matcher,
    AUTHOR_COLUMN_WIDTH, DRIFT_COLUMN_WIDTH, LAST_COMMIT_COLUMN_WIDTH, STATE_COLUMN_WIDTH,
    UPSTREAM_COLUMN_WIDTH,
};
use crate::time::format_relative_time_abbreviated;

const STALE_DAYS: i64 = 30;
const STALE_SECONDS: i64 = STALE_DAYS * 24 * 60 * 60;

/// Argus's table geometry: 30px rows, 10px of cell padding and a 30px header
/// band.
const ROW_HEIGHT: f32 = 30.0;
const HEADER_HEIGHT: f32 = 30.0;
const CELL_PADDING: f32 = 10.0;
const FILTER_TOGGLE_HEIGHT: f32 = 22.0;
const FUNNEL_SIZE: f32 = 18.0;
const VALUES_POPOVER_WIDTH: f32 = 268.0;
const VALUES_LIST_MAX_HEIGHT: f32 = 240.0;
/// Height of one row in a filter's value list.
const VALUE_ROW_HEIGHT: f32 = 24.0;
/// Width assumed for the first frame, before the bounds tracker has measured
/// the panel.
const UNMEASURED_WIDTH: f32 = 352.0;
/// Where the table's own geometry is defined, in rems at the default font
/// size.
const BASE_REM_PX: f32 = 16.0;

#[derive(Clone, Debug, PartialEq)]
pub enum BranchHealthFilter {
    All,
    Unmerged,
    Stale,
    Diverged,
}

impl BranchHealthFilter {
    fn id(&self) -> &'static str {
        match self {
            BranchHealthFilter::All => "all",
            BranchHealthFilter::Unmerged => "unmerged",
            BranchHealthFilter::Stale => "stale",
            BranchHealthFilter::Diverged => "diverged",
        }
    }
}

/// Which of a dimension's two entry points opened its value filter: the
/// search bar's dropdown or the column header's funnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilterAnchor {
    Bar,
    Header,
}

/// The value filter currently open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OpenFilter {
    domain: FilterDomain,
    anchor: FilterAnchor,
}

/// Column widths in pixels, after the UI font size has been applied.
#[derive(Clone, Copy)]
struct Widths {
    state: f32,
    upstream: f32,
    drift: f32,
    author: f32,
    last_commit: f32,
}

impl Widths {
    fn new(rem: Pixels) -> Self {
        let scaled = |width: f32| f32::from(scaled_px(width, rem));
        Self {
            state: scaled(STATE_COLUMN_WIDTH),
            upstream: scaled(UPSTREAM_COLUMN_WIDTH),
            drift: scaled(DRIFT_COLUMN_WIDTH),
            author: scaled(AUTHOR_COLUMN_WIDTH),
            last_commit: scaled(LAST_COMMIT_COLUMN_WIDTH),
        }
    }
}

pub struct BranchHealthPanel {
    filter: BranchHealthFilter,
    branches: Rc<Vec<BranchInfo>>,
    /// The branch indices `visibly` leaves, in the order the table shows them.
    visible: Rc<Vec<usize>>,
    stats: (usize, usize, usize, usize),
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    project: WeakEntity<GitProject>,

    /// The search bar's field, in the shape of the IDE's Git log bar.
    query: BranchQuery,
    query_editor: Entity<TextInput>,
    matcher: Matcher,

    /// Values chosen in the column filters, by dimension.
    selected: BTreeMap<FilterDomain, BTreeSet<String>>,
    /// The value filter being edited: which dimension, and which of its two
    /// entry points opened it, so only that one draws the popover.
    open_filter: Option<OpenFilter>,
    draft: BTreeSet<String>,
    /// The trigger the pointer is on, so a press there does not count as
    /// "outside" the popover it belongs to.
    hovered_trigger: Option<OpenFilter>,
    value_search: String,
    value_editor: Entity<TextInput>,

    sort: Option<BranchSort>,
    /// The panel's own bounds, measured each frame; the table's columns are
    /// fitted to its width.
    container_bounds: Bounds<Pixels>,
}

impl BranchHealthPanel {
    pub fn new(cx: &mut Context<Self>, project: WeakEntity<GitProject>) -> Self {
        let branches = project
            .upgrade()
            .map(|proj| proj.read(cx).branches().to_vec())
            .unwrap_or_default();

        if let Some(proj) = project.upgrade() {
            cx.subscribe(&proj, |this, project, event: &GitProjectEvent, cx| {
                if matches!(
                    event,
                    GitProjectEvent::RepositoryChanged
                        | GitProjectEvent::StatusChanged
                        | GitProjectEvent::HeadChanged
                        | GitProjectEvent::RefsChanged
                        | GitProjectEvent::AheadBehindRefreshed
                ) {
                    let branches = project.read(cx).branches().to_vec();
                    if *this.branches != branches {
                        this.branches = Rc::new(branches);
                        this.rebuild_view_data(cx);
                    }
                }
            })
            .detach();
        }

        let query_editor = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("branch_health.search.placeholder"));
            input.set_compact(true);
            input.set_clear_on_escape(true);
            input.set_clearable(true);
            input
        });
        cx.subscribe(
            &query_editor,
            |this: &mut Self, _, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed(text) = event {
                    this.query.text = text.to_string();
                    this.recompile(cx);
                }
            },
        )
        .detach();

        let value_editor = cx.new(|cx| {
            let mut input = TextInput::new(cx);
            input.set_placeholder_message(key!("branch_health.values.search"));
            input.set_compact(true);
            input.set_clear_on_escape(true);
            input.set_clearable(true);
            input
        });
        cx.subscribe(
            &value_editor,
            |this: &mut Self, _, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed(text) = event {
                    this.value_search = text.to_string();
                    cx.notify();
                }
            },
        )
        .detach();

        let stats = compute_branch_stats(&branches);
        let visible = Rc::new(filter_branch_indices(
            &branches,
            &BranchHealthFilter::All,
            now_seconds(),
        ));

        Self {
            filter: BranchHealthFilter::All,
            branches: Rc::new(branches),
            visible,
            stats,
            scroll_handle: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            project,
            query: BranchQuery {
                text: String::new(),
                regex: false,
                case_sensitive: false,
            },
            query_editor,
            matcher: Matcher::All,
            selected: BTreeMap::new(),
            open_filter: None,
            draft: BTreeSet::new(),
            hovered_trigger: None,
            value_search: String::new(),
            value_editor,
            sort: None,
            container_bounds: Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(0.), px(0.))),
        }
    }

    /// Refresh the branch list from the project.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.upgrade() else {
            return;
        };
        let branches = proj.read(cx).branches().to_vec();
        if *self.branches != branches {
            self.branches = Rc::new(branches);
            self.rebuild_view_data(cx);
        }
    }

    fn rebuild_view_data(&mut self, cx: &mut Context<Self>) {
        self.stats = compute_branch_stats(&self.branches);
        self.refresh_visible(cx);
    }

    /// Give the panel a branch list without a repository, so the drawing
    /// tests do not need one.
    #[cfg(test)]
    fn set_branches_for_test(&mut self, branches: Vec<BranchInfo>, cx: &mut Context<Self>) {
        self.branches = Rc::new(branches);
        self.rebuild_view_data(cx);
    }

    /// Recompute what the table shows: the health chip's candidates, narrowed
    /// by the search bar and the column filters, in the chosen order.
    fn refresh_visible(&mut self, cx: &mut Context<Self>) {
        let now = now_seconds();
        let candidates = filter_branch_indices(&self.branches, &self.filter, now);
        self.visible = Rc::new(branch_filter::visible(
            &self.branches,
            &candidates,
            &self.matcher,
            &self.selected,
            self.sort,
            now,
        ));
        cx.notify();
    }

    /// Compile the search text, flagging the field when it is not a valid
    /// regular expression.
    fn recompile(&mut self, cx: &mut Context<Self>) {
        match Matcher::compile(&self.query) {
            Ok(matcher) => {
                self.matcher = matcher;
                self.query_editor
                    .update(cx, |input, cx| input.set_invalid(false, cx));
            }
            Err(_) => {
                self.matcher = Matcher::Nothing;
                self.query_editor
                    .update(cx, |input, cx| input.set_invalid(true, cx));
            }
        }
        self.refresh_visible(cx);
    }

    fn set_filter(&mut self, filter: BranchHealthFilter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.refresh_visible(cx);
    }

    fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.query.regex = !self.query.regex;
        self.recompile(cx);
    }

    fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.query.case_sensitive = !self.query.case_sensitive;
        self.recompile(cx);
    }

    fn cycle_sort(&mut self, column: BranchColumn, cx: &mut Context<Self>) {
        self.sort = branch_filter::cycle_sort(self.sort, column);
        self.refresh_visible(cx);
    }

    fn clear_sort(&mut self, cx: &mut Context<Self>) {
        self.sort = None;
        self.refresh_visible(cx);
    }

    fn open_values(&mut self, domain: FilterDomain, anchor: FilterAnchor, cx: &mut Context<Self>) {
        self.open_filter = Some(OpenFilter { domain, anchor });
        self.draft = self.selected.get(&domain).cloned().unwrap_or_default();
        self.value_search.clear();
        self.value_editor
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.notify();
    }

    fn close_values(&mut self, cx: &mut Context<Self>) {
        self.open_filter = None;
        self.draft.clear();
        cx.notify();
    }

    fn toggle_draft(&mut self, domain: FilterDomain, id: &str, cx: &mut Context<Self>) {
        if self.open_filter.map(|open| open.domain) != Some(domain) {
            return;
        }
        if !self.draft.remove(id) {
            self.draft.insert(id.to_string());
        }
        cx.notify();
    }

    /// Keep the draft as the column's filter. An empty draft removes the
    /// filter rather than filtering everything out.
    fn apply_values(&mut self, cx: &mut Context<Self>) {
        let Some(OpenFilter { domain, .. }) = self.open_filter else {
            return;
        };
        if self.draft.is_empty() {
            self.selected.remove(&domain);
        } else {
            self.selected.insert(domain, self.draft.clone());
        }
        self.open_filter = None;
        self.draft.clear();
        self.refresh_visible(cx);
    }

    fn clear_values(&mut self, cx: &mut Context<Self>) {
        let Some(OpenFilter { domain, .. }) = self.open_filter else {
            return;
        };
        self.selected.remove(&domain);
        self.draft.clear();
        self.open_filter = None;
        self.refresh_visible(cx);
    }

    fn clear_all_filters(&mut self, cx: &mut Context<Self>) {
        self.selected.clear();
        self.draft.clear();
        self.open_filter = None;
        self.query.text.clear();
        self.query_editor
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.recompile(cx);
    }

    /// A press outside the value popover closes it, unless it lands on the
    /// trigger that opened it and will toggle it itself.
    fn dismiss_popover_on_outside_press(&mut self, cx: &mut Context<Self>) {
        if self.open_filter.is_some() && self.open_filter != self.hovered_trigger {
            self.open_filter = None;
            self.draft.clear();
            cx.notify();
        }
    }
    fn has_filters(&self) -> bool {
        !self.query.text.trim().is_empty()
            || self.selected.values().any(|values| !values.is_empty())
    }
}

impl Render for BranchHealthPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
        let rem = window.rem_size();
        let row_height = f32::from(scaled_px(ROW_HEIGHT, rem));
        let header_height = f32::from(scaled_px(HEADER_HEIGHT, rem));
        let cell_padding = f32::from(scaled_px(CELL_PADDING, rem));
        let widths = Widths::new(rem);
        let fit = self.column_fit(rem, cell_padding);

        let bounds_tracker = self.bounds_tracker(cx);
        let visible = self.visible.clone();
        let branches = self.branches.clone();
        let hover = colors.ghost_element_hover;
        let rule = colors.border_variant;

        let rows = uniform_list(
            "branch-health-list",
            visible.len(),
            move |range: Range<usize>, _window: &mut Window, _cx: &mut App| {
                let last = visible.len();
                range
                    .map(|position| {
                        render_row(
                            &branches[visible[position]],
                            position,
                            last,
                            row_height,
                            cell_padding,
                            fit,
                            widths,
                            hover,
                            rule,
                        )
                    })
                    .collect()
            },
        )
        .flex_1()
        .min_h_0()
        .w_full()
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .track_scroll(&self.scroll_handle);

        let body = if self.visible.is_empty() {
            self.render_empty(cx).into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(rows)
                .child(
                    Scrollbar::vertical("branch-health-scrollbar", self.scroll_handle.clone())
                        .overlay(),
                )
                .into_any_element()
        };

        div()
            .id("branch-health-panel")
            .track_focus(&self.focus_handle)
            .relative()
            .v_flex()
            .size_full()
            .bg(colors.panel_background)
            .child(bounds_tracker)
            .child(self.render_toolbar(window, cx))
            .child(self.render_search_bar(window, cx))
            .child(
                div()
                    .w_full()
                    .h(px(header_height))
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(cell_padding))
                    .border_b_1()
                    .border_color(rule)
                    .child(self.render_header(fit, widths, window, cx)),
            )
            .child(body)
            .into_any_element()
    }
}

impl BranchHealthPanel {
    /// Measure the panel so the table can drop columns that no longer fit.
    fn bounds_tracker(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        canvas(
            move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this: &mut BranchHealthPanel, cx| {
                    if this.container_bounds != bounds {
                        this.container_bounds = bounds;
                        cx.notify();
                    }
                })
                .ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// The columns a panel this wide has room for. The fit is computed in the
    /// table's own (default-font) units so the widths stay in one place.
    fn column_fit(&self, rem: Pixels, cell_padding: f32) -> ColumnFit {
        let width = f32::from(self.container_bounds.size.width);
        let width = if width > 0.0 {
            width
        } else {
            f32::from(scaled_px(UNMEASURED_WIDTH, rem))
        };
        let available = (width - 2.0 * cell_padding).max(0.0);
        let baseline = available * BASE_REM_PX / f32::from(rem);
        branch_filter::fit_columns(baseline)
    }

    /// The filters, each carrying its own count, so the counts and the
    /// controls that act on them are one row rather than two.
    fn render_toolbar(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let colors = cx.colors().clone();
        let hover_bg = colors.ghost_element_hover;
        let pressed_bg = colors.ghost_element_active;
        let selected_bg = colors.ghost_element_selected;
        let (total, unmerged, stale, diverged) = self.stats;
        let filters = [
            (BranchHealthFilter::All, t!("common.filter.all"), total),
            (
                BranchHealthFilter::Unmerged,
                t!("branch_health.unmerged"),
                unmerged,
            ),
            (BranchHealthFilter::Stale, t!("branch_health.stale"), stale),
            (
                BranchHealthFilter::Diverged,
                t!("branch_health.diverged"),
                diverged,
            ),
        ];

        div()
            .id("branch-health-toolbar")
            .h_flex()
            .w_full()
            .h(px(32.))
            .px_1p5()
            .gap_0p5()
            .flex_shrink_0()
            .border_b_1()
            .border_color(colors.border_variant)
            .children(filters.into_iter().map(|(filter, label, count)| {
                let active = self.filter == filter;
                let key = ElementId::Name(format!("bh-filter-{}", filter.id()).into());
                let el = div()
                    .id(key.clone())
                    .h_flex()
                    .h(rgitui_theme::rems_from_px(22.))
                    .px_1p5()
                    .gap_1()
                    .rounded_medium()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_filter(filter.clone(), cx);
                    }))
                    .child(Label::new(label).size(LabelSize::XSmall).color(if active {
                        Color::Default
                    } else {
                        Color::Muted
                    }))
                    .child(
                        Label::new(SharedString::from(count.to_string()))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    );
                let face = if active {
                    Face::new(selected_bg, selected_bg, pressed_bg)
                } else {
                    Face::new(transparent(Some(hover_bg)), hover_bg, pressed_bg)
                };
                hover_face(el, key, face, window, cx)
            }))
            .into_any_element()
    }

    /// The IDE-style search row: a text-or-hash field with its `.*` and `Cc`
    /// toggles, the four filters and the sort control.
    fn render_search_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let rule = colors.border_variant;
        let hint = if self.matcher_error() {
            div()
                .child(
                    Label::new(t!("branch_health.search.invalid"))
                        .size(LabelSize::XSmall)
                        .color(Color::Error),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let toggles = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .child(self.render_toggle(
                "bh-regex",
                t!("branch_health.search.regex"),
                t!("branch_health.search.regex"),
                self.query.regex,
                |this, cx| this.toggle_regex(cx),
                window,
                cx,
            ))
            .child(self.render_toggle(
                "bh-case",
                t!("branch_health.search.case_sensitive"),
                t!("branch_health.search.case_sensitive"),
                self.query.case_sensitive,
                |this, cx| this.toggle_case(cx),
                window,
                cx,
            ));

        let filters = div().flex().flex_row().items_center().gap(px(2.)).children(
            [
                (FilterDomain::Name, t!("branch_health.filter.branch")),
                (FilterDomain::Author, t!("branch_health.filter.user")),
                (FilterDomain::Age, t!("branch_health.filter.date")),
                (FilterDomain::Path, t!("branch_health.filter.path")),
            ]
            .into_iter()
            .map(|(domain, label)| self.render_filter_trigger(domain, label, window, cx)),
        );

        div()
            .id("branch-health-search")
            .v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(2.))
            .px(px(6.))
            .py(px(4.))
            .border_b_1()
            .border_color(rule)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .child(
                        Icon::new(IconName::Search)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(div().flex_1().min_w_0().child(self.query_editor.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .w_full()
                    .child(toggles)
                    .child(filters)
                    .child(div().flex_1())
                    .child(self.render_sort_button(window, cx)),
            )
            .child(hint)
            .into_any_element()
    }

    fn matcher_error(&self) -> bool {
        matches!(self.matcher, Matcher::Nothing)
    }

    /// One of the search bar's text toggles: `.*` or `Cc`.
    fn render_toggle(
        &self,
        id: &'static str,
        text: SharedString,
        tooltip: SharedString,
        active: bool,
        on_click: fn(&mut Self, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let key = ElementId::Name(format!("{id}-toggle").into());
        let el = div()
            .id(key.clone())
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .h(px(FILTER_TOGGLE_HEIGHT))
            .px(px(6.))
            .rounded_small()
            .cursor_pointer()
            .tooltip(Tooltip::text(tooltip))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_click(this, cx)))
            .child(Label::new(text).size(LabelSize::XSmall).color(if active {
                Color::Accent
            } else {
                Color::Muted
            }));
        let face = if active {
            Face::new(
                colors.accent.opacity(0.14),
                colors.accent.opacity(0.2),
                colors.accent.opacity(0.26),
            )
        } else {
            Face::new(
                transparent(Some(colors.ghost_element_hover)),
                colors.ghost_element_hover,
                colors.ghost_element_active,
            )
        };
        hover_face(el, key, face, window, cx).into_any_element()
    }

    /// The sort control at the end of the search bar: sort by name while
    /// nothing is sorted, clear the sort once something is.
    fn render_sort_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.colors().clone();
        let (icon, tooltip, action) = match self.sort {
            Some(sort) if sort.descending => (
                IconName::ArrowDown,
                t!("branch_health.sort.clear"),
                SortAction::Clear,
            ),
            Some(_) => (
                IconName::ArrowUp,
                t!("branch_health.sort.clear"),
                SortAction::Clear,
            ),
            None => (
                IconName::ArrowUp,
                t!("branch_health.sort.tooltip"),
                SortAction::SortByName,
            ),
        };
        let active = self.sort.is_some();
        let key = ElementId::from("bh-sort-toggle");
        let el = div()
            .id(key.clone())
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .h(px(FILTER_TOGGLE_HEIGHT))
            .w(px(FILTER_TOGGLE_HEIGHT))
            .rounded_small()
            .cursor_pointer()
            .tooltip(Tooltip::text(tooltip))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| match action {
                    SortAction::Clear => this.clear_sort(cx),
                    SortAction::SortByName => this.cycle_sort(BranchColumn::Name, cx),
                }),
            )
            .child(Icon::new(icon).size(IconSize::XSmall).color(if active {
                Color::Accent
            } else {
                Color::Muted
            }));
        let face = Face::new(
            transparent(Some(colors.ghost_element_hover)),
            colors.ghost_element_hover,
            colors.ghost_element_active,
        );
        hover_face(el, key, face, window, cx).into_any_element()
    }

    /// A search-bar filter trigger: its name, a chevron, and the popover it
    /// opens.
    ///
    /// The trigger is wrapped in a plain div because the hover tracking and
    /// the popover live there: `hover_face` already owns the control's own
    /// hover listener, and GPUI allows only one per element.
    fn render_filter_trigger(
        &self,
        domain: FilterDomain,
        label: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let active = self
            .selected
            .get(&domain)
            .is_some_and(|values| !values.is_empty());
        let key = ElementId::Name(format!("bh-trigger-{}", domain_id(domain)).into());
        let el = div()
            .id(key.clone())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .h(px(FILTER_TOGGLE_HEIGHT))
            .px(px(6.))
            .rounded_small()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.open_filter
                    == Some(OpenFilter {
                        domain,
                        anchor: FilterAnchor::Bar,
                    })
                {
                    this.close_values(cx);
                } else {
                    this.open_values(domain, FilterAnchor::Bar, cx);
                }
            }))
            .child(Label::new(label).size(LabelSize::XSmall).color(if active {
                Color::Accent
            } else {
                Color::Muted
            }))
            .when(active, |el| {
                let count = self.selected.get(&domain).map_or(0, BTreeSet::len);
                el.child(
                    Label::new(SharedString::from(count.to_string()))
                        .size(LabelSize::XSmall)
                        .color(Color::Accent),
                )
            })
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            );
        let face = Face::new(
            transparent(Some(colors.ghost_element_hover)),
            colors.ghost_element_hover,
            colors.ghost_element_active,
        );
        let trigger = hover_face(el, key, face, window, cx);

        div()
            .id(ElementId::Name(
                format!("bh-trigger-wrap-{}", domain_id(domain)).into(),
            ))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .on_hover(cx.listener(move |this, hovered: &bool, _, _| {
                let open = OpenFilter {
                    domain,
                    anchor: FilterAnchor::Bar,
                };
                if *hovered {
                    this.hovered_trigger = Some(open);
                } else if this.hovered_trigger == Some(open) {
                    this.hovered_trigger = None;
                }
            }))
            .child(trigger)
            .when_some(
                (self.open_filter
                    == Some(OpenFilter {
                        domain,
                        anchor: FilterAnchor::Bar,
                    }))
                .then(|| self.render_values_popover(domain, window, cx)),
                |el, popover| {
                    el.child(
                        div().absolute().top(relative(1.)).left_0().child(deferred(
                            anchored()
                                .anchor(Anchor::TopLeft)
                                .snap_to_window_with_margin(px(8.))
                                .child(div().pt(px(4.)).child(popover)),
                        )),
                    )
                },
            )
            .into_any_element()
    }

    /// A column header's funnel: the same value filter, opened from the
    /// column it belongs to.
    fn render_funnel(
        &self,
        domain: FilterDomain,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let active = self
            .selected
            .get(&domain)
            .is_some_and(|values| !values.is_empty());
        let key = ElementId::Name(format!("bh-funnel-{}", domain_id(domain)).into());
        let el = div()
            .id(key.clone())
            .flex()
            .items_center()
            .justify_center()
            .w(px(FUNNEL_SIZE))
            .h(px(FUNNEL_SIZE))
            .rounded_small()
            .cursor_pointer()
            .tooltip(Tooltip::text(t!("branch_health.values.filter")))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.open_filter
                    == Some(OpenFilter {
                        domain,
                        anchor: FilterAnchor::Header,
                    })
                {
                    this.close_values(cx);
                } else {
                    this.open_values(domain, FilterAnchor::Header, cx);
                }
            }))
            .child(
                Icon::new(IconName::Filter)
                    .size(IconSize::XSmall)
                    .color(if active { Color::Accent } else { Color::Muted }),
            );
        let face = Face::new(
            transparent(Some(colors.ghost_element_hover)),
            colors.ghost_element_hover,
            colors.ghost_element_active,
        );
        let funnel = hover_face(el, key, face, window, cx);

        div()
            .id(ElementId::Name(
                format!("bh-funnel-wrap-{}", domain_id(domain)).into(),
            ))
            .relative()
            .flex()
            .items_center()
            .on_hover(cx.listener(move |this, hovered: &bool, _, _| {
                let open = OpenFilter {
                    domain,
                    anchor: FilterAnchor::Header,
                };
                if *hovered {
                    this.hovered_trigger = Some(open);
                } else if this.hovered_trigger == Some(open) {
                    this.hovered_trigger = None;
                }
            }))
            .child(funnel)
            .when_some(
                (self.open_filter
                    == Some(OpenFilter {
                        domain,
                        anchor: FilterAnchor::Header,
                    }))
                .then(|| self.render_values_popover(domain, window, cx)),
                |el, popover| {
                    el.child(
                        div().absolute().top(relative(1.)).right_0().child(deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(div().pt(px(4.)).child(popover)),
                        )),
                    )
                },
            )
            .into_any_element()
    }

    /// The value filter: a search field, the column's values with their
    /// counts, and the buttons that keep or drop the choice.
    fn render_values_popover(
        &self,
        domain: FilterDomain,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let colors = cx.colors().clone();
        let hover = colors.ghost_element_hover;
        let rule = colors.border_variant;
        let now = now_seconds();
        let candidates = filter_branch_indices(&self.branches, &self.filter, now);
        let values = branch_filter::values(&self.branches, &candidates, domain, now, &self.draft);
        let needle = self.value_search.trim().to_lowercase();

        let rows: Vec<AnyElement> = values
            .into_iter()
            .filter(|value| {
                needle.is_empty()
                    || value_label(domain, &value.id)
                        .to_lowercase()
                        .contains(&needle)
            })
            .enumerate()
            .map(|(index, value)| {
                let selected = self.draft.contains(&value.id);
                let value_id = value.id.clone();
                let row_id = ElementId::NamedInteger(
                    format!("bh-value-{}", domain_id(domain)).into(),
                    index as u64,
                );
                div()
                    .id(row_id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .h(px(VALUE_ROW_HEIGHT))
                    .px_1()
                    .gap_2()
                    .rounded_small()
                    .cursor_pointer()
                    .hover(move |el| el.bg(hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_draft(domain, &value_id, cx);
                    }))
                    .child(Checkbox::new(
                        ElementId::NamedInteger(
                            format!("bh-check-{}", domain_id(domain)).into(),
                            index as u64,
                        ),
                        if selected {
                            CheckState::Checked
                        } else {
                            CheckState::Unchecked
                        },
                    ))
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(value_label(domain, &value.id))
                                .size(LabelSize::XSmall)
                                .truncate(),
                        ),
                    )
                    .child(
                        Label::new(SharedString::from(value.count.to_string()))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .into_any_element()
            })
            .collect();

        let list = if rows.is_empty() {
            div()
                .px_1()
                .py_2()
                .child(
                    Label::new(t!("branch_health.values.empty"))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .into_any_element()
        } else {
            // The list gets a definite height: `overflow_y_scroll` only scrolls
            // an element whose own box is bounded, so a long value list would
            // otherwise push the buttons out of the popover.
            let list_height = (rows.len() as f32 * VALUE_ROW_HEIGHT).min(VALUES_LIST_MAX_HEIGHT);
            div()
                .w_full()
                .child(scrollable(
                    format!("bh-values-scroll-{}", domain_id(domain)),
                    div()
                        .id(format!("bh-values-{}", domain_id(domain)))
                        .v_flex()
                        .w_full()
                        .h(px(list_height))
                        .children(rows),
                ))
                .into_any_element()
        };

        div()
            .id(format!("bh-values-popover-{}", domain_id(domain)))
            .occlude()
            .relative()
            .v_flex()
            .gap_1()
            .p_2()
            .w(px(VALUES_POPOVER_WIDTH))
            .elevation_2(cx)
            .on_mouse_down(
                MouseButton::Left,
                |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                    cx.stop_propagation();
                },
            )
            .on_mouse_move(|_: &gpui::MouseMoveEvent, _: &mut Window, cx: &mut App| {
                cx.stop_propagation();
            })
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.dismiss_popover_on_outside_press(cx);
            }))
            .child(
                Label::new(domain_label(domain))
                    .size(LabelSize::Small)
                    .color(Color::Default),
            )
            .child(self.value_editor.clone())
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .pt_1()
                    .border_t_1()
                    .border_color(rule)
                    .child(
                        Button::new("bh-values-clear", t!("branch_health.values.clear"))
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Subtle)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.clear_values(cx)),
                            ),
                    )
                    .child(
                        Button::new("bh-values-apply", t!("branch_health.values.apply"))
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Primary)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.apply_values(cx)),
                            ),
                    ),
            )
    }

    /// The table header: a sortable label and a funnel per column that has
    /// room.
    fn render_header(
        &self,
        fit: ColumnFit,
        widths: Widths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h_full()
            .gap_0();

        let cells = [
            (BranchColumn::Name, FilterDomain::Name, None),
            (BranchColumn::State, FilterDomain::State, Some(widths.state)),
            (
                BranchColumn::Upstream,
                FilterDomain::Upstream,
                Some(widths.upstream),
            ),
            (BranchColumn::Drift, FilterDomain::Drift, Some(widths.drift)),
            (
                BranchColumn::Author,
                FilterDomain::Author,
                Some(widths.author),
            ),
            (
                BranchColumn::LastCommit,
                FilterDomain::Age,
                Some(widths.last_commit),
            ),
        ];
        for (column, domain, width) in cells {
            if !fit.shows(column) {
                continue;
            }
            header = header.child(self.render_header_cell(
                column,
                column_label(column),
                domain,
                width,
                window,
                cx,
            ));
        }
        header.into_any_element()
    }

    fn render_header_cell(
        &self,
        column: BranchColumn,
        label: SharedString,
        domain: FilterDomain,
        width: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.colors().clone();
        let hover = colors.ghost_element_hover;
        let accent = colors.accent;
        let sorted = self.sort.is_some_and(|sort| sort.column == column);
        let descending = self.sort.is_some_and(|sort| sort.descending);
        let sort_target = div()
            .id(ElementId::Name(
                format!("bh-header-{}", column_id(column)).into(),
            ))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded_small()
            .cursor_pointer()
            .hover(move |el| el.bg(hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.cycle_sort(column, cx)))
            .child(Label::new(label).size(LabelSize::XSmall).color(if sorted {
                Color::Default
            } else {
                Color::Muted
            }))
            .when(sorted, |el| {
                el.child(
                    Icon::new(if descending {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronUp
                    })
                    .size(IconSize::XSmall)
                    .color(Color::Accent),
                )
            });

        let filtered = self
            .selected
            .get(&domain)
            .is_some_and(|values| !values.is_empty());
        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .min_w_0()
            .gap(px(2.))
            .when(filtered, |el| el.bg(accent.opacity(0.08)))
            .when_some(width, |el, width| el.w(px(width)).flex_shrink_0())
            .when(width.is_none(), |el| el.flex_1())
            .child(sort_target)
            .child(self.render_funnel(domain, window, cx))
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .v_flex()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                Label::new(t!("branch_health.empty"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .when(self.has_filters(), |el| {
                el.child(
                    Button::new("bh-clear-filters", t!("branch_health.clear_filters"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Subtle)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.clear_all_filters(cx)),
                        ),
                )
            })
            .when(self.filter != BranchHealthFilter::All, |el| {
                el.child(
                    Button::new("bh-clear-health", t!("common.filter.all"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Subtle)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_filter(BranchHealthFilter::All, cx)
                        })),
                )
            })
            .into_any_element()
    }
}

/// What the sort control does when pressed.
#[derive(Clone, Copy)]
enum SortAction {
    Clear,
    SortByName,
}

fn domain_id(domain: FilterDomain) -> &'static str {
    match domain {
        FilterDomain::Name => "name",
        FilterDomain::Path => "path",
        FilterDomain::State => "state",
        FilterDomain::Upstream => "upstream",
        FilterDomain::Drift => "drift",
        FilterDomain::Author => "author",
        FilterDomain::Age => "age",
    }
}

fn column_id(column: BranchColumn) -> &'static str {
    match column {
        BranchColumn::Name => "name",
        BranchColumn::State => "state",
        BranchColumn::Upstream => "upstream",
        BranchColumn::Drift => "drift",
        BranchColumn::Author => "author",
        BranchColumn::LastCommit => "last-commit",
    }
}

/// What a column header calls its column.
fn column_label(column: BranchColumn) -> SharedString {
    match column {
        BranchColumn::Name => t!("branch_health.column.name"),
        BranchColumn::State => t!("branch_health.column.state"),
        BranchColumn::Upstream => t!("branch_health.column.upstream"),
        BranchColumn::Drift => t!("branch_health.column.drift"),
        BranchColumn::Author => t!("branch_health.column.author"),
        BranchColumn::LastCommit => t!("branch_health.column.last_commit"),
    }
}

/// What a filter calls a dimension.
fn domain_label(domain: FilterDomain) -> SharedString {
    match domain {
        FilterDomain::Name => t!("branch_health.column.name"),
        FilterDomain::Path => t!("branch_health.filter.path"),
        FilterDomain::State => t!("branch_health.column.state"),
        FilterDomain::Upstream => t!("branch_health.column.upstream"),
        FilterDomain::Drift => t!("branch_health.column.drift"),
        FilterDomain::Author => t!("branch_health.column.author"),
        FilterDomain::Age => t!("branch_health.filter.date"),
    }
}

/// What a filter list calls one of its values.
fn value_label(domain: FilterDomain, id: &str) -> SharedString {
    match (domain, id) {
        (FilterDomain::Upstream, "") => t!("sidebar.branch.no_upstream"),
        (FilterDomain::Author, "") => t!("branch_health.author.none"),
        (FilterDomain::Path, "") => t!("branch_health.path.none"),
        (FilterDomain::State, "head") => t!("branch_health.state.head"),
        (FilterDomain::State, "merged") => t!("branch_health.merged"),
        (FilterDomain::State, "unmerged") => t!("branch_health.unmerged"),
        (FilterDomain::State, _) => t!("branch_health.state.unknown"),
        (FilterDomain::Drift, "both") => t!("branch_health.drift.both"),
        (FilterDomain::Drift, "unpushed") => t!("branch_health.drift.unpushed"),
        (FilterDomain::Drift, "unpulled") => t!("branch_health.drift.unpulled"),
        (FilterDomain::Drift, "level") => t!("branch_health.drift.level"),
        (FilterDomain::Drift, _) => t!("branch_health.drift.unknown"),
        (FilterDomain::Age, "week") => t!("branch_health.age.week"),
        (FilterDomain::Age, "month") => t!("branch_health.age.month"),
        (FilterDomain::Age, "quarter") => t!("branch_health.age.quarter"),
        (FilterDomain::Age, "year") => t!("branch_health.age.year"),
        (FilterDomain::Age, "older") => t!("branch_health.age.older"),
        (FilterDomain::Age, _) => t!("branch_health.age.unknown"),
        (_, id) => SharedString::from(id.to_string()),
    }
}

/// One table row: the branch's name with its HEAD mark, then whichever of the
/// other columns the panel has room for.
#[allow(clippy::too_many_arguments)]
fn render_row(
    branch: &BranchInfo,
    position: usize,
    total: usize,
    row_height: f32,
    cell_padding: f32,
    fit: ColumnFit,
    widths: Widths,
    hover: Hsla,
    rule: Hsla,
) -> AnyElement {
    let muted = || {
        Label::new(SharedString::new_static("—"))
            .size(LabelSize::XSmall)
            .color(Color::Muted)
    };
    let text = |value: SharedString| {
        Label::new(value)
            .size(LabelSize::XSmall)
            .color(Color::Muted)
            .truncate()
    };
    let cell = |width: f32| div().w(px(width)).flex_shrink_0().min_w_0().pr_2();

    let name = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .w(px(12.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(branch.is_head, |el| {
                    el.child(
                        Icon::new(IconName::Check)
                            .size(IconSize::XSmall)
                            .color(Color::Accent),
                    )
                }),
        )
        .child(
            div().min_w_0().child(
                Label::new(SharedString::from(branch.name.clone()))
                    .size(LabelSize::Small)
                    .when(branch.is_head, |label| {
                        label.weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .truncate(),
            ),
        );

    let mut row = div()
        .id(ElementId::NamedInteger("bh-row".into(), position as u64))
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(px(row_height))
        .px(px(cell_padding))
        .gap(px(0.))
        .hover(move |el| el.bg(hover))
        .when(position + 1 < total, |el| {
            el.border_b_1().border_color(rule)
        })
        .child(name);

    if fit.state {
        let (state, color) = match branch_filter::state_of(branch) {
            "head" => (t!("branch_health.state.head"), Color::Accent),
            "merged" => (t!("branch_health.merged"), Color::Muted),
            "unmerged" => (t!("branch_health.unmerged"), Color::Warning),
            _ => (t!("branch_health.state.unknown"), Color::Placeholder),
        };
        row = row.child(
            cell(widths.state).child(
                Label::new(state)
                    .size(LabelSize::XSmall)
                    .color(color)
                    .truncate(),
            ),
        );
    }
    if fit.upstream {
        row = row.child(cell(widths.upstream).child(match &branch.upstream {
            Some(upstream) => text(SharedString::from(upstream.clone())),
            None => muted(),
        }));
    }
    if fit.drift {
        row = row.child(cell(widths.drift).child(
            match crate::sidebar::ahead_behind_text(branch.ahead_count(), branch.behind_count()) {
                Some(drift) => text(SharedString::from(drift)),
                None => muted(),
            },
        ));
    }
    if fit.author {
        row = row.child(cell(widths.author).child(match &branch.author_email {
            Some(author) => text(SharedString::from(author.clone())),
            None => muted(),
        }));
    }
    if fit.last_commit {
        row = row.child(
            cell(widths.last_commit).child(match branch.last_commit_time {
                Some(time) => text(format_relative_time_abbreviated(time)),
                None => muted(),
            }),
        );
    }

    row.into_any_element()
}

/// The branches of `branches` the health chip keeps, as indices in project
/// order.
fn filter_branch_indices(
    branches: &[BranchInfo],
    filter: &BranchHealthFilter,
    now: i64,
) -> Vec<usize> {
    branches
        .iter()
        .enumerate()
        .filter(|(_, branch)| {
            if branch.is_remote {
                return false;
            }
            match filter {
                BranchHealthFilter::All => true,
                BranchHealthFilter::Unmerged => {
                    branch.is_merged_into_main == Some(false) && !branch.is_head
                }
                BranchHealthFilter::Stale => branch
                    .last_commit_time
                    .is_some_and(|time| now.saturating_sub(time) > STALE_SECONDS),
                BranchHealthFilter::Diverged => {
                    branch.ahead_count() > 0 && branch.behind_count() > 0
                }
            }
        })
        .map(|(index, _)| index)
        .collect()
}

/// Filter branches by the given filter, as references. Used by the tests that
/// pin the health chip semantics.
#[cfg(test)]
fn filter_branches<'a>(
    branches: &'a [BranchInfo],
    filter: &'a BranchHealthFilter,
) -> Vec<&'a BranchInfo> {
    filter_branch_indices(branches, filter, now_seconds())
        .into_iter()
        .map(|index| &branches[index])
        .collect()
}

/// Compute branch health statistics: (total, unmerged, stale, diverged).
fn compute_branch_stats(branches: &[BranchInfo]) -> (usize, usize, usize, usize) {
    let now = now_seconds();

    let local: Vec<&BranchInfo> = branches.iter().filter(|b| !b.is_remote).collect();
    let total = local.len();
    let unmerged = local
        .iter()
        .filter(|b| b.is_merged_into_main == Some(false) && !b.is_head)
        .count();
    let stale = local
        .iter()
        .filter(|b| {
            b.last_commit_time
                .is_some_and(|time| now.saturating_sub(time) > STALE_SECONDS)
        })
        .count();
    let diverged = local
        .iter()
        .filter(|b| b.ahead_count() > 0 && b.behind_count() > 0)
        .count();
    (total, unmerged, stale, diverged)
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgitui_git::BranchInfo;

    fn make_branch(
        name: &str,
        is_head: bool,
        is_remote: bool,
        is_merged_into_main: Option<bool>,
        last_commit_time: Option<i64>,
        ahead: usize,
        behind: usize,
    ) -> BranchInfo {
        BranchInfo {
            name: name.to_string(),
            is_head,
            is_remote,
            upstream: None,
            ahead: Some(ahead),
            behind: Some(behind),
            tip_oid: None,
            author_email: None,
            last_commit_time,
            is_merged_into_main,
            is_merged_into_head: None,
        }
    }

    // BranchHealthFilter::id

    #[test]
    fn branch_health_filter_ids_are_stable() {
        assert_eq!(BranchHealthFilter::All.id(), "all");
        assert_eq!(BranchHealthFilter::Unmerged.id(), "unmerged");
        assert_eq!(BranchHealthFilter::Stale.id(), "stale");
        assert_eq!(BranchHealthFilter::Diverged.id(), "diverged");
    }

    // BranchHealthFilter equality

    #[test]
    fn branch_health_filter_eq() {
        assert_eq!(BranchHealthFilter::All, BranchHealthFilter::All);
        assert_eq!(BranchHealthFilter::Unmerged, BranchHealthFilter::Unmerged);
        assert_eq!(BranchHealthFilter::Stale, BranchHealthFilter::Stale);
        assert_eq!(BranchHealthFilter::Diverged, BranchHealthFilter::Diverged);
        assert_ne!(BranchHealthFilter::All, BranchHealthFilter::Unmerged);
    }

    // filtered_branches — All filter returns all local non-remote branches
    #[test]
    fn filtered_branches_all_includes_local_branches() {
        let now = now_seconds();

        let branches = vec![
            make_branch("main", false, false, Some(true), Some(now - 100), 0, 0),
            make_branch("feature", false, false, Some(false), Some(now - 100), 0, 0),
            make_branch("origin/main", false, true, None, Some(now - 100), 0, 0), // remote — excluded
        ];

        let filtered: Vec<_> = filter_branches(&branches, &BranchHealthFilter::All);
        assert_eq!(filtered.len(), 2, "All filter returns only local branches");
        assert!(filtered.iter().all(|b| !b.is_remote));
    }

    // filtered_branches — Unmerged filter excludes HEAD
    #[test]
    fn filtered_branches_unmerged_excludes_head() {
        let now = now_seconds();

        let branches = vec![
            make_branch("main", false, false, Some(false), Some(now - 100), 0, 0),
            make_branch("HEAD", true, false, Some(false), Some(now - 100), 0, 0), // is_head — excluded
        ];

        let filtered: Vec<_> = filter_branches(&branches, &BranchHealthFilter::Unmerged);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "main");
        assert!(!filtered[0].is_head);
    }

    // filtered_branches — Stale filter excludes recent branches
    #[test]
    fn filtered_branches_stale_excludes_recent() {
        let now = now_seconds();

        // 10 days ago — not stale (STALE_DAYS = 30)
        let recent_time = now - (10 * 24 * 60 * 60);
        // 40 days ago — stale
        let stale_time = now - (40 * 24 * 60 * 60);

        let branches = vec![
            make_branch("recent", false, false, Some(false), Some(recent_time), 0, 0),
            make_branch("old", false, false, Some(false), Some(stale_time), 0, 0),
        ];

        let filtered: Vec<_> = filter_branches(&branches, &BranchHealthFilter::Stale);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "old");
    }

    // filtered_branches — Diverged filter requires ahead AND behind
    #[test]
    fn filtered_branches_diverged_requires_ahead_and_behind() {
        let now = now_seconds();

        let branches = vec![
            make_branch("ahead-only", false, false, Some(false), Some(now), 3, 0),
            make_branch("behind-only", false, false, Some(false), Some(now), 0, 2),
            make_branch("diverged", false, false, Some(false), Some(now), 3, 2),
            make_branch("clean", false, false, Some(false), Some(now), 0, 0),
        ];

        let filtered: Vec<_> = filter_branches(&branches, &BranchHealthFilter::Diverged);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "diverged");
    }

    // stats — counts match expected
    #[test]
    fn stats_counts_correctly() {
        let now = now_seconds();

        let recent_time = now - (10 * 24 * 60 * 60);
        let stale_time = now - (40 * 24 * 60 * 60);

        let branches = vec![
            // main — merged, recent
            make_branch("main", false, false, Some(true), Some(recent_time), 0, 0),
            // feature — unmerged, not head, recent
            make_branch(
                "feature",
                false,
                false,
                Some(false),
                Some(recent_time),
                0,
                0,
            ),
            // stale-branch — stale, not merged
            make_branch("stale", false, false, Some(false), Some(stale_time), 0, 0),
            // origin/main — remote, excluded
            make_branch("origin/main", false, true, None, Some(stale_time), 0, 0),
            // diverged — diverged
            make_branch(
                "diverged",
                false,
                false,
                Some(false),
                Some(recent_time),
                2,
                1,
            ),
        ];

        let (total, unmerged, stale, diverged) = compute_branch_stats(&branches);
        assert_eq!(total, 4, "4 local branches");
        assert_eq!(
            unmerged, 3,
            "3 unmerged (feature, stale, diverged — HEAD excluded)"
        );
        assert_eq!(stale, 1, "1 stale (stale)");
        assert_eq!(diverged, 1, "1 diverged");
    }

    // stats — empty branch list
    #[test]
    fn stats_empty_branches() {
        let (total, unmerged, stale, diverged) = compute_branch_stats(&[]);
        assert_eq!(total, 0);
        assert_eq!(unmerged, 0);
        assert_eq!(stale, 0);
        assert_eq!(diverged, 0);
    }

    // stats — HEAD branch is counted in total but not in unmerged
    #[test]
    fn stats_head_not_in_unmerged() {
        let now = now_seconds();

        let branches = vec![
            make_branch("HEAD", true, false, Some(false), Some(now), 0, 0),
            make_branch("other", false, false, Some(false), Some(now), 0, 0),
        ];

        let (total, unmerged, _, _) = compute_branch_stats(&branches);
        assert_eq!(total, 2, "HEAD counts in total");
        assert_eq!(unmerged, 1, "HEAD excluded from unmerged");
    }
}

/// Drawing tests: the panel's render paths run in a headless window, so a
/// control that cannot lay out or paint fails here rather than in the app.
#[cfg(test)]
mod view_tests {
    use gpui::prelude::*;
    use gpui::{div, Context, Entity, Render, Window};
    use rgitui_git::GitProject;
    use rgitui_test_support::{TempRepo, ViewTest};

    use super::{
        filter_branch_indices, now_seconds, BranchHealthFilter, BranchHealthPanel, FilterAnchor,
    };
    use crate::branch_filter::{self, BranchColumn, FilterDomain};

    struct Host {
        panel: Entity<BranchHealthPanel>,
        _repo: TempRepo,
    }

    fn branches() -> Vec<rgitui_git::BranchInfo> {
        let now = super::now_seconds();
        let make = |name: &str, head: bool, merged: Option<bool>, age: i64, ahead: usize| {
            rgitui_git::BranchInfo {
                name: name.to_string(),
                is_head: head,
                is_remote: name.starts_with("origin/"),
                upstream: Some(format!("origin/{name}")),
                ahead: Some(ahead),
                behind: Some(2),
                tip_oid: None,
                author_email: Some("ada@example.com".to_string()),
                last_commit_time: Some(now - age),
                is_merged_into_main: merged,
                is_merged_into_head: merged,
            }
        };
        vec![
            make("main", true, Some(true), 3_600, 0),
            make("feature/login", false, Some(false), 60 * 60 * 24 * 3, 2),
            make("release/1.0", false, Some(true), 60 * 60 * 24 * 40, 0),
            make("origin/main", false, None, 3_600 * 2, 0),
        ]
    }

    impl Host {
        fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
            let repo = TempRepo::init();
            let project = cx.new(|cx| {
                GitProject::open(repo.path().to_path_buf(), 50, cx).expect("repository opens")
            });
            let panel = cx.new(|cx| BranchHealthPanel::new(cx, project.downgrade()));
            panel.update(cx, |panel, cx| panel.set_branches_for_test(branches(), cx));
            Self { panel, _repo: repo }
        }
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.panel.clone())
        }
    }

    /// Every value filter draws its popover, and the values it lists can be
    /// toggled and applied.
    #[test]
    fn every_value_filter_draws_and_applies() {
        let mut host = ViewTest::open(Host::new);
        host.draw();

        for domain in [
            FilterDomain::Name,
            FilterDomain::Path,
            FilterDomain::State,
            FilterDomain::Upstream,
            FilterDomain::Drift,
            FilterDomain::Author,
            FilterDomain::Age,
        ] {
            host.update(|host, _, cx| {
                host.panel.update(cx, |panel, cx| {
                    panel.open_values(domain, FilterAnchor::Bar, cx);
                    panel.open_values(domain, FilterAnchor::Header, cx);
                    panel.close_values(cx);
                    panel.open_values(domain, FilterAnchor::Bar, cx);
                });
            });
            host.draw();

            let first = host.read(|host, cx| {
                let panel = host.panel.read(cx);
                branch_filter::values(
                    &panel.branches,
                    &filter_branch_indices(&panel.branches, &panel.filter, now_seconds()),
                    domain,
                    now_seconds(),
                    &panel.draft,
                )
                .into_iter()
                .next()
                .map(|value| value.id)
            });
            if let Some(id) = first {
                host.update(|host, _, cx| {
                    host.panel
                        .update(cx, |panel, cx| panel.toggle_draft(domain, &id, cx));
                });
                host.draw();
            }

            host.update(|host, _, cx| {
                host.panel.update(cx, |panel, cx| panel.apply_values(cx));
            });
            host.draw();
        }
    }

    /// The search bar's toggles and the header's sort cycle draw without a
    /// panic, and the health chips still narrow the table.
    #[test]
    fn the_search_bar_and_header_controls_draw() {
        let mut host = ViewTest::open(Host::new);
        host.draw();

        host.update(|host, _, cx| {
            host.panel.update(cx, |panel, cx| {
                panel.toggle_regex(cx);
                panel.toggle_case(cx);
                panel.cycle_sort(BranchColumn::Name, cx);
                panel.cycle_sort(BranchColumn::Name, cx);
                panel.cycle_sort(BranchColumn::Name, cx);
                panel.set_filter(BranchHealthFilter::Unmerged, cx);
                panel.clear_all_filters(cx);
                panel.set_filter(BranchHealthFilter::All, cx);
            });
        });
        host.draw();

        host.read(|host, cx| {
            let panel = host.panel.read(cx);
            assert!(panel.query.regex && panel.query.case_sensitive);
            assert!(panel.sort.is_none());
            assert_eq!(panel.visible.len(), 3, "the three local branches");
        });
    }
}
