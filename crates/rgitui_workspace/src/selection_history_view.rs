use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    div, uniform_list, App, ClickEvent, Context, ElementId, EventEmitter, FocusHandle,
    ListSizingBehavior, Render, ScrollStrategy, SharedString, UniformListScrollHandle, WeakEntity,
    Window,
};
use rgitui_git::{BlockHistory, BlockRevision};
use rgitui_i18n::t;
use rgitui_settings::SettingsState;
use rgitui_theme::{rems_from_px, scaled_px, ActiveTheme, Color, StyledExt};
use rgitui_ui::{EmptyState, Label, LabelSize, Scrollbar, Tooltip};

use crate::keymap;
use crate::CommandId;

/// Events emitted by the selection history view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionHistoryViewEvent {
    CommitSelected(String),
    Dismissed,
}

/// Shows the commits that changed a selected block of lines, with the block's
/// text before and after each commit.
pub struct SelectionHistoryView {
    history: Option<BlockHistory>,
    path: Option<String>,
    range: Option<(u32, u32)>,
    loading: bool,
    error: Option<String>,
    /// Incremented on every new request; results for an older id are dropped.
    request_id: u64,
    revisions: Arc<Vec<BlockRevision>>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    highlighted_row: Option<usize>,
    selected_row: Option<usize>,
}

impl EventEmitter<SelectionHistoryViewEvent> for SelectionHistoryView {}

impl SelectionHistoryView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            history: None,
            path: None,
            range: None,
            loading: false,
            error: None,
            request_id: 0,
            revisions: Arc::new(Vec::new()),
            scroll_handle: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            highlighted_row: None,
            selected_row: None,
        }
    }

    /// Start a new request for `range` of `path`, clearing the previous result.
    /// Returns the request id to pass back to [`Self::apply_result`].
    pub fn begin(&mut self, path: String, range: (u32, u32), cx: &mut Context<Self>) -> u64 {
        self.request_id += 1;
        self.path = Some(path);
        self.range = Some(range);
        self.history = None;
        self.revisions = Arc::new(Vec::new());
        self.loading = true;
        self.error = None;
        self.highlighted_row = None;
        self.selected_row = None;
        self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
        self.request_id
    }

    /// Show the result of request `request_id`, ignoring results whose request
    /// has since been replaced.
    pub fn apply_result(
        &mut self,
        request_id: u64,
        result: Result<BlockHistory, String>,
        cx: &mut Context<Self>,
    ) {
        if request_id != self.request_id {
            return;
        }
        self.loading = false;
        match result {
            Ok(history) => {
                let has_revisions = !history.revisions.is_empty();
                self.revisions = Arc::new(history.revisions.clone());
                self.history = Some(history);
                self.error = None;
                self.highlighted_row = None;
                self.selected_row = has_revisions.then_some(0);
            }
            Err(error) => {
                self.history = None;
                self.revisions = Arc::new(Vec::new());
                self.error = Some(error);
                self.highlighted_row = None;
                self.selected_row = None;
            }
        }
        cx.notify();
    }

    pub fn has_data(&self) -> bool {
        !self.revisions.is_empty()
    }

    pub fn file_path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn dispatch_command(&mut self, cmd: CommandId, _window: &mut Window, cx: &mut Context<Self>) {
        let count = self.revisions.len();
        match cmd {
            CommandId::Cancel => cx.emit(SelectionHistoryViewEvent::Dismissed),
            _ if count == 0 => {}
            CommandId::SelectNext => self.highlight_row(
                self.highlighted_row
                    .map_or(0, |row| (row + 1).min(count - 1)),
                ScrollStrategy::Nearest,
                cx,
            ),
            CommandId::SelectPrev => self.highlight_row(
                self.highlighted_row.map_or(0, |row| row.saturating_sub(1)),
                ScrollStrategy::Nearest,
                cx,
            ),
            CommandId::SelectFirst => self.highlight_row(0, ScrollStrategy::Top, cx),
            CommandId::SelectLast => self.highlight_row(count - 1, ScrollStrategy::Bottom, cx),
            CommandId::Confirm => {
                if let Some(row) = self.highlighted_row.or(self.selected_row) {
                    self.open_commit(row, cx);
                }
            }
            _ => cx.propagate(),
        }
    }

    fn highlight_row(&mut self, row: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        self.highlighted_row = Some(row);
        self.selected_row = Some(row);
        self.scroll_handle.scroll_to_item(row, strategy);
        cx.notify();
    }

    fn open_commit(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(revision) = self.revisions.get(row) {
            cx.emit(SelectionHistoryViewEvent::CommitSelected(
                revision.oid.clone(),
            ));
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = cx.colors();
        let path = self.path.as_deref().unwrap_or_default();
        let (start, end) = self.range.unwrap_or((1, 1));
        div()
            .h_flex()
            .w_full()
            .h(rems_from_px(26.))
            .flex_shrink_0()
            .px_2()
            .gap_2()
            .bg(colors.toolbar_background)
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                Label::new(t!(
                    "selection_history.header",
                    path = path,
                    start = start,
                    end = end
                ))
                .size(LabelSize::Small),
            )
            .child(div().flex_1())
            .child(
                Label::new(t!("selection_history.title"))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
    }

    fn render_state(
        &self,
        title: SharedString,
        description: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let colors = cx.colors();
        let mut empty = EmptyState::new(title);
        if let Some(description) = description {
            empty = empty.description(description);
        }
        div()
            .id("selection-history-view")
            .track_focus(&self.focus_handle)
            .v_flex()
            .size_full()
            .bg(colors.editor_background)
            .child(self.render_header(cx))
            .child(div().flex_1().child(empty))
            .into_any_element()
    }
}

impl Render for SelectionHistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        if let Some(error) = &self.error {
            return self.render_state(
                t!("selection_history.title"),
                Some(t!("selection_history.error", error = error.as_str())),
                cx,
            );
        }
        if self.loading {
            return self.render_state(t!("selection_history.loading"), None, cx);
        }
        let Some(history) = &self.history else {
            return self.render_state(t!("selection_history.empty"), None, cx);
        };
        if history.local_only {
            return self.render_state(t!("selection_history.local_only"), None, cx);
        }
        if history.revisions.is_empty() {
            return self.render_state(t!("selection_history.empty"), None, cx);
        }

        let revisions = self.revisions.clone();
        let count = revisions.len();
        let view: WeakEntity<SelectionHistoryView> = cx.weak_entity();
        let editor_bg = colors.editor_background;
        let text_color = colors.text;
        let text_muted = colors.text_muted;
        let ghost_hover = colors.ghost_element_hover;
        let selected_bg = colors.ghost_element_selected;
        let highlight_bg = colors.ghost_element_active;
        let compactness = cx.global::<SettingsState>().settings().compactness;
        let row_height = scaled_px(compactness.spacing(24.0), window.rem_size());
        let highlighted_row = self.highlighted_row;
        let selected_row = self.selected_row;
        let scroll_handle = self.scroll_handle.clone();
        let focus_handle = self.focus_handle.clone();

        let list = uniform_list(
            "selection-history-commits",
            count,
            move |range: Range<usize>, _window: &mut Window, cx: &mut App| {
                range
                    .map(|i| {
                        let revision = &revisions[i];
                        let effective_bg = if selected_row == Some(i) {
                            selected_bg
                        } else if highlighted_row == Some(i) {
                            highlight_bg
                        } else {
                            editor_bg
                        };
                        let view_row = view.clone();
                        let view_sha = view.clone();
                        div()
                            .id(ElementId::NamedInteger(
                                "selection-history-commit".into(),
                                i as u64,
                            ))
                            .h_flex()
                            .h(row_height)
                            .w_full()
                            .px_2()
                            .gap_3()
                            .bg(effective_bg)
                            .hover(move |s| s.bg(ghost_hover))
                            .text_xs()
                            .on_click(move |event: &ClickEvent, _: &mut Window, cx: &mut App| {
                                view_row
                                    .update(cx, |this, cx| {
                                        this.highlighted_row = Some(i);
                                        this.selected_row = Some(i);
                                        if event.click_count() >= 2 {
                                            this.open_commit(i, cx);
                                        }
                                        cx.notify();
                                    })
                                    .ok();
                            })
                            .child(
                                div()
                                    .id(ElementId::NamedInteger(
                                        "selection-history-sha".into(),
                                        i as u64,
                                    ))
                                    .flex_shrink_0()
                                    .code_font_family(cx)
                                    .text_color(text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(text_color).underline())
                                    .tooltip(Tooltip::text(t!("selection_history.open_commit")))
                                    .on_click(
                                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                            view_sha
                                                .update(cx, |this, cx| this.open_commit(i, cx))
                                                .ok();
                                        },
                                    )
                                    .child(SharedString::from(revision.short_id.clone())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(text_color)
                                    .child(SharedString::from(revision.summary.clone())),
                            )
                            .child(
                                div()
                                    .w(rems_from_px(120.))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(text_muted)
                                    .child(SharedString::from(revision.author.clone())),
                            )
                            .child(
                                div()
                                    .w(rems_from_px(80.))
                                    .flex_shrink_0()
                                    .flex()
                                    .justify_end()
                                    .text_color(text_muted)
                                    .child(SharedString::from(revision.date.clone())),
                            )
                            .into_any_element()
                    })
                    .collect()
            },
        )
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .flex_grow(1.0)
        .track_scroll(&scroll_handle);

        let preview_row = selected_row.or(highlighted_row).unwrap_or(0);
        let preview = self.revisions.get(preview_row).cloned();
        let mut preview_area = div()
            .v_flex()
            .w_full()
            .h(rems_from_px(150.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(colors.panel_background);
        if let Some(revision) = preview {
            let side = |title: SharedString, text: String, id: &'static str| {
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(
                        Label::new(title)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        div()
                            .id(id)
                            .flex_1()
                            .overflow_hidden()
                            .text_xs()
                            .code_font_family(cx)
                            .text_color(text_color)
                            .child(SharedString::from(text)),
                    )
            };
            preview_area = preview_area
                .h_flex()
                .child(side(
                    t!("selection_history.before"),
                    revision.before,
                    "selection-history-before",
                ))
                .child(side(
                    t!("selection_history.after"),
                    revision.after,
                    "selection-history-after",
                ));
        } else {
            preview_area = preview_area.h_flex();
        }

        div()
            .id("selection-history-view")
            .track_focus(&focus_handle)
            .map(|el| {
                keymap::bind_actions(
                    el,
                    "SelectionHistoryView List",
                    &["Menu"],
                    cx,
                    Self::dispatch_command,
                )
            })
            .v_flex()
            .size_full()
            .bg(editor_bg)
            .child(self.render_header(cx))
            .child(list)
            .child(
                Scrollbar::vertical("selection-history-scrollbar", self.scroll_handle.clone())
                    .overlay(),
            )
            .child(preview_area)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision(oid: &str) -> BlockRevision {
        BlockRevision {
            oid: oid.to_string(),
            short_id: oid[..7].to_string(),
            author: "Test".to_string(),
            date: "2026-01-01".to_string(),
            summary: format!("commit {oid}"),
            before: "before".to_string(),
            after: "after".to_string(),
        }
    }

    fn history(path: &str, oid: &str) -> BlockHistory {
        BlockHistory {
            path: path.to_string(),
            head_range: Some((1, 2)),
            revisions: vec![revision(oid)],
            truncated: false,
            local_only: false,
        }
    }

    #[test]
    fn a_stale_result_does_not_replace_a_newer_request() {
        let mut view = rgitui_test_support::ViewTest::open(|_, cx| {
            rgitui_settings::init_test(cx);
            SelectionHistoryView::new(cx)
        });
        let first = view.update(|view, _, cx| view.begin("a.txt".into(), (1, 2), cx));
        let second = view.update(|view, _, cx| view.begin("b.txt".into(), (3, 4), cx));
        view.update(|view, _, cx| {
            view.apply_result(first, Ok(history("a.txt", "aaaaaaa")), cx);
        });
        view.read(|view, _| {
            assert!(!view.has_data());
            assert_eq!(view.file_path(), Some("b.txt"));
            assert!(view.loading);
        });

        view.update(|view, _, cx| {
            view.apply_result(second, Ok(history("b.txt", "bbbbbbb")), cx);
        });
        view.read(|view, _| {
            assert!(view.has_data());
            assert_eq!(view.selected_row, Some(0));
            assert!(!view.loading);
        });
    }
}
