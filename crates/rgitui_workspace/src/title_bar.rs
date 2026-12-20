use gpui::prelude::*;
use gpui::{
    div, px, App, ClickEvent, Decorations, ElementId, FontFallbacks, MouseButton, MouseDownEvent,
    SharedString, Window, WindowControlArea,
};
use rgitui_i18n::t;
use rgitui_theme::{ActiveTheme, Color, StyledExt};
use rgitui_ui::{
    hover_face, icon_probe, transparent, Face, Icon, IconName, IconSize, KeyBinding, Label,
    LabelSize, Tooltip, WindowControl, WindowControlType,
};

use crate::keymap;
use crate::CommandId;

/// Whether the main window draws its own caption.
///
/// On Windows the system caption would stack a second bar, carrying nothing
/// but the app name and the window buttons, on top of the title bar below.
/// The window is created with a transparent title bar instead (see
/// `rgitui::main`), and this title bar becomes the caption: it marks itself as
/// the drag area and draws the minimise, maximise and close buttons, which the
/// platform still hit-tests as caption buttons, so snap layouts, double-click
/// to maximise and the system menu keep working.
pub const CLIENT_CAPTION: bool = cfg!(target_os = "windows");

/// The settings window's title: the platform's window title and, where the
/// app draws the caption, the text in it. One string so the two cannot drift.
pub fn settings_window_title() -> SharedString {
    t!("title_bar.settings_window")
}

/// Height of the title bar, and of the caption buttons drawn in it.
const TITLE_BAR_HEIGHT: f32 = 34.0;

/// Width of a Windows caption button, the size the system draws them at.
const CAPTION_BUTTON_WIDTH: f32 = 46.0;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Which side panels are hidden, for the title bar's layout toggles.
#[derive(Debug, Clone, Copy, Default)]
pub struct PanelToggles {
    pub sidebar_hidden: bool,
    pub right_panel_hidden: bool,
}

/// The open workspace's fetch-proxy switch, for its title-bar button.
#[derive(Debug, Clone, Copy, Default)]
pub struct FetchProxyToggle {
    pub enabled: bool,
    pub address_available: bool,
}

/// The application title bar.
#[derive(IntoElement)]
pub struct TitleBar {
    /// The open workspace's name; clicking it opens the switcher.
    workspace_name: Option<SharedString>,
    repo_name: Option<SharedString>,
    branch_name: Option<SharedString>,
    /// How many commits the checked-out branch has, shown after its name once
    /// the deferred graph pass has counted them.
    commit_count: Option<usize>,
    has_changes: bool,
    head_detached: bool,
    repo_state_label: Option<SharedString>,
    /// The name and email commits are authored as; `None` on the home screen.
    identity: Option<(Option<SharedString>, Option<SharedString>)>,
    /// How many background tasks are running, for the button's badge.
    background_tasks_running: usize,
    /// Whether the background-task list is open.
    background_tasks_open: bool,
    on_workspace_click: Option<ClickHandler>,
    on_repo_click: Option<ClickHandler>,
    on_branch_click: Option<ClickHandler>,
    on_home_click: Option<ClickHandler>,
    on_open_repo_click: Option<ClickHandler>,
    on_commands_click: Option<ClickHandler>,
    on_help_click: Option<ClickHandler>,
    on_identity_click: Option<ClickHandler>,
    on_background_tasks_click: Option<ClickHandler>,
    panel_toggles: Option<(PanelToggles, ClickHandler, ClickHandler)>,
    fetch_proxy_toggle: Option<(FetchProxyToggle, ClickHandler)>,
    /// Shown in place of the repository and branch by a window that is not
    /// the workspace (the settings window).
    window_title: Option<SharedString>,
    /// Whether to show the command palette and help hints.
    hints: bool,
}

impl TitleBar {
    pub fn new(repo_name: impl Into<SharedString>, branch_name: impl Into<SharedString>) -> Self {
        Self {
            repo_name: Some(repo_name.into()),
            branch_name: Some(branch_name.into()),
            ..Self::home()
        }
    }

    /// A title bar with no repository, for the home screen.
    pub fn home() -> Self {
        Self {
            workspace_name: None,
            repo_name: None,
            branch_name: None,
            commit_count: None,
            has_changes: false,
            head_detached: false,
            repo_state_label: None,
            identity: None,
            background_tasks_running: 0,
            background_tasks_open: false,
            on_workspace_click: None,
            on_repo_click: None,
            on_branch_click: None,
            on_home_click: None,
            on_open_repo_click: None,
            on_commands_click: None,
            on_help_click: None,
            on_identity_click: None,
            on_background_tasks_click: None,
            panel_toggles: None,
            fetch_proxy_toggle: None,
            window_title: None,
            hints: true,
        }
    }

    /// The open workspace, as a control that opens the workspace switcher.
    pub fn workspace(
        mut self,
        name: Option<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.workspace_name = name;
        self.on_workspace_click = Some(Box::new(on_click));
        self
    }

    /// Leaves out the repository name, for a workspace already named after
    /// its one repository: the name would only be said twice.
    pub fn hide_repo_name(mut self) -> Self {
        self.repo_name = None;
        self
    }

    /// The Home and Open Repository buttons. Home is left out where it would
    /// lead nowhere: on the home screen itself.
    pub fn navigation(
        mut self,
        show_home: bool,
        on_home: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_open_repo: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_home_click = show_home.then(|| Box::new(on_home) as ClickHandler);
        self.on_open_repo_click = Some(Box::new(on_open_repo));
        self
    }

    /// What the Commands and Help hints do when clicked.
    pub fn on_hints(
        mut self,
        on_commands: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_help: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_commands_click = Some(Box::new(on_commands));
        self.on_help_click = Some(Box::new(on_help));
        self
    }

    /// Buttons that show and hide the sidebar and the right column.
    pub fn panel_toggles(
        mut self,
        state: PanelToggles,
        on_sidebar: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_right_panel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.panel_toggles = Some((state, Box::new(on_sidebar), Box::new(on_right_panel)));
        self
    }

    /// The open workspace's fetch-proxy toggle.
    pub fn fetch_proxy_toggle(
        mut self,
        state: FetchProxyToggle,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.fetch_proxy_toggle = Some((state, Box::new(on_click)));
        self
    }

    /// The caption of a secondary window: its title as the drag area and the
    /// caption buttons, nothing else. Only needed where [`CLIENT_CAPTION`] is
    /// set; elsewhere the platform draws the caption.
    pub fn window_caption(title: impl Into<SharedString>) -> Self {
        Self {
            window_title: Some(title.into()),
            hints: false,
            ..Self::home()
        }
    }

    pub fn has_changes(mut self, has_changes: bool) -> Self {
        self.has_changes = has_changes;
        self
    }

    /// How many commits the checked-out branch has, next to its name.
    pub fn commit_count(mut self, count: Option<usize>) -> Self {
        self.commit_count = count;
        self
    }

    pub fn head_detached(mut self, detached: bool) -> Self {
        self.head_detached = detached;
        self
    }

    pub fn repo_state(mut self, label: impl Into<SharedString>) -> Self {
        self.repo_state_label = Some(label.into());
        self
    }

    pub fn on_repo_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_repo_click = Some(Box::new(handler));
        self
    }

    pub fn on_branch_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_branch_click = Some(Box::new(handler));
        self
    }

    /// The name and email git commits as, and what clicking that label does.
    pub fn identity(
        mut self,
        name: Option<SharedString>,
        email: Option<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.identity = Some((name, email));
        self.on_identity_click = Some(Box::new(on_click));
        self
    }

    /// The background-task button and how many tasks are running.
    pub fn background_tasks(
        mut self,
        running: usize,
        open: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.background_tasks_running = running;
        self.background_tasks_open = open;
        self.on_background_tasks_click = Some(Box::new(on_click));
        self
    }

    fn render_separator(colors: &rgitui_theme::ThemeColors) -> gpui::Div {
        div()
            .w(px(1.))
            .h(px(14.))
            .rounded(px(0.5))
            .bg(colors.border_variant)
    }

    /// A `key — what it does` hint, with the keystroke read from the keymap,
    /// that runs the command when clicked.
    ///
    /// Returns nothing when the command is unbound, so removing a binding in
    /// `keymap.json` removes the hint rather than leaving a lie in the title bar.
    fn render_keyboard_hint(
        id: &'static str,
        command: CommandId,
        label_text: SharedString,
        on_click: Option<ClickHandler>,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<impl IntoElement> {
        let key = keymap::shortcut(command, cx)?;
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let hint = div()
            .id(id)
            .h_flex()
            .h(rgitui_theme::rems_from_px(22.))
            .px(px(4.))
            .gap_1()
            .rounded_medium()
            .child(KeyBinding::new(key).chip())
            .child(
                Label::new(label_text)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            );
        let clickable = on_click.is_some();
        let mut hint = claim_presses(hint);
        if let Some(handler) = on_click {
            hint = hint.cursor_pointer().on_click(handler);
        }
        let face = if clickable {
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg)
        } else {
            Face::still(transparent(Some(hover_bg)))
        };
        Some(hover_face(
            hint,
            ElementId::Name(id.into()),
            face,
            window,
            cx,
        ))
    }

    /// The open workspace's name and a chevron: the way to the switcher.
    fn render_workspace_button(
        name: SharedString,
        on_click: Option<ClickHandler>,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let button = div()
            .id("title-workspace")
            .h_flex()
            .h(rgitui_theme::rems_from_px(22.))
            .px(px(6.))
            .gap(px(5.))
            .min_w_0()
            .rounded_medium()
            // The resting text colour, which the pressed face dims.
            .text_color(colors.text)
            .child(
                Icon::new(IconName::Workspace)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new(name)
                    .size(LabelSize::Default)
                    .weight(gpui::FontWeight::MEDIUM)
                    .truncate()
                    .inherit_text_color(),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            );
        let clickable = on_click.is_some();
        let face = if clickable {
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg)
                .pressed_text(colors.text_muted)
        } else {
            Face::still(transparent(Some(hover_bg)))
        };
        let mut button = claim_presses(button);
        if let Some(handler) = on_click {
            button = button
                .cursor_pointer()
                .tooltip(keymap::command_tooltip(
                    t!("title_bar.switch_workspace.tooltip"),
                    CommandId::SwitchWorkspace,
                ))
                .on_click(handler);
        }
        hover_face(
            button,
            ElementId::Name("title-workspace".into()),
            face,
            window,
            cx,
        )
    }

    /// A small icon button in the title bar.
    fn render_icon_button(
        id: &'static str,
        icon: IconName,
        tooltip: impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static,
        on_click: ClickHandler,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let button = claim_presses(
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(rgitui_theme::rems_from_px(24.))
                .rounded_medium()
                .cursor_pointer()
                .tooltip(tooltip)
                .on_click(on_click)
                .child(
                    Icon::new(icon)
                        .size(IconSize::Small)
                        .color(Color::Muted)
                        .animated(ElementId::Name(id.into())),
                )
                // The pointer coming onto the button moves its icon, as in Argus.
                .child(icon_probe(ElementId::Name(id.into()))),
        );
        hover_face(
            button,
            ElementId::Name(id.into()),
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg),
            window,
            cx,
        )
    }

    /// A title-bar toggle whose icon colour carries the on/off state.
    fn render_toggle_icon_button(
        id: &'static str,
        icon: IconName,
        tooltip: SharedString,
        icon_color: Color,
        on_click: ClickHandler,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let button = claim_presses(
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(rgitui_theme::rems_from_px(24.))
                .rounded_medium()
                .cursor_pointer()
                .tooltip(Tooltip::text(tooltip))
                .on_click(on_click)
                .child(
                    Icon::new(icon)
                        .size(IconSize::Small)
                        .color(icon_color)
                        .animated(ElementId::Name(id.into())),
                )
                .child(icon_probe(ElementId::Name(id.into()))),
        );
        hover_face(
            button,
            ElementId::Name(id.into()),
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg),
            window,
            cx,
        )
    }

    /// The repository name. Clicking it opens the repository picker, the way
    /// Zed's project name opens recent projects.
    fn render_repo_button(
        name: SharedString,
        on_click: Option<ClickHandler>,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let button = div()
            .id("title-repo")
            .h_flex()
            .h(rgitui_theme::rems_from_px(22.))
            .px(px(6.))
            .gap(px(5.))
            .min_w_0()
            .rounded_medium()
            // The resting text colour, which the pressed face dims.
            .text_color(colors.text)
            .child(
                Icon::new(IconName::Folder)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new(name)
                    .size(LabelSize::Default)
                    .truncate()
                    .inherit_text_color(),
            );
        let clickable = on_click.is_some();
        let face = if clickable {
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg)
                .pressed_text(colors.text_muted)
        } else {
            Face::still(transparent(Some(hover_bg)))
        };
        let mut button = claim_presses(button);
        if let Some(handler) = on_click {
            button = button
                .cursor_pointer()
                .tooltip(keymap::command_tooltip(
                    t!("title_bar.switch_repo.tooltip"),
                    CommandId::OpenRepo,
                ))
                .on_click(handler);
        }
        hover_face(
            button,
            ElementId::Name("title-repo".into()),
            face,
            window,
            cx,
        )
    }

    fn render_branch_pill(
        branch_name: SharedString,
        head_detached: bool,
        has_changes: bool,
        on_click: Option<ClickHandler>,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let branch_color = if head_detached {
            Color::Warning
        } else {
            Color::Accent
        };
        let hover_bg = colors.ghost_element_active;
        let pressed_bg = colors.element_active;
        let tooltip = if head_detached {
            t!("workspace.detached.title", commit = branch_name)
        } else {
            t!("title_bar.branch.tooltip", branch = branch_name)
        };

        let pill = div()
            .id("title-branch-pill")
            .h_flex()
            .h(rgitui_theme::rems_from_px(22.))
            .px(px(8.))
            .gap(px(4.))
            .min_w_0()
            .rounded_medium()
            .cursor_pointer()
            .tooltip(Tooltip::text(tooltip))
            .child(
                Icon::new(IconName::GitBranch)
                    .size(IconSize::Small)
                    .color(branch_color),
            )
            .child(
                Label::new(branch_name)
                    .size(LabelSize::Default)
                    .color(branch_color)
                    .truncate(),
            )
            .when(head_detached, |el| {
                el.child(
                    Label::new(t!("title_bar.detached"))
                        .size(LabelSize::Small)
                        .color(Color::Warning),
                )
            })
            .when(has_changes && !head_detached, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .w(px(6.))
                        .h(px(6.))
                        .rounded_full()
                        .bg(colors.vc_modified),
                )
            });
        let clickable = on_click.is_some();
        let mut pill = claim_presses(pill);
        if let Some(handler) = on_click {
            pill = pill.on_click(handler);
        }
        let rest = colors.ghost_element_hover;
        let face = if clickable {
            Face::new(rest, hover_bg, pressed_bg)
        } else {
            Face::still(rest)
        };
        hover_face(
            pill,
            ElementId::Name("title-branch-pill".into()),
            face,
            window,
            cx,
        )
    }

    /// The git identity commits are authored as, next to the commit count on
    /// the left of the title bar. Clicking it opens the dialog that changes it.
    fn render_identity_button(
        name: Option<SharedString>,
        email: Option<SharedString>,
        on_click: Option<ClickHandler>,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let (text, tooltip): (SharedString, SharedString) =
            match crate::commit_panel::identity_label(name.as_deref(), email.as_deref()) {
                Some(label) => {
                    let tooltip = t!("title_bar.identity.tooltip", identity = label.as_str());
                    (label.into(), tooltip)
                }
                None => (
                    t!("title_bar.identity.unset"),
                    t!("title_bar.identity.set_tooltip"),
                ),
            };

        let button = div()
            .id("title-identity")
            .h_flex()
            .h(rgitui_theme::rems_from_px(22.))
            .px(px(6.))
            .gap(px(4.))
            .min_w_0()
            .max_w(rgitui_theme::rems_from_px(320.))
            .rounded_medium()
            .tooltip(Tooltip::text(tooltip))
            .child(
                Icon::new(IconName::User)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
            .child(
                Label::new(text)
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .truncate(),
            );
        let clickable = on_click.is_some();
        let mut button = claim_presses(button);
        if let Some(handler) = on_click {
            button = button.cursor_pointer().on_click(handler);
        }
        let face = if clickable {
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg)
        } else {
            Face::still(transparent(Some(hover_bg)))
        };
        hover_face(
            button,
            ElementId::Name("title-identity".into()),
            face,
            window,
            cx,
        )
    }

    /// The background-task button: how many tasks are running, and the way to
    /// the list of every running and recently finished one.
    fn render_background_tasks_button(
        running: usize,
        open: bool,
        on_click: ClickHandler,
        colors: &rgitui_theme::ThemeColors,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let hover_bg = colors.ghost_element_hover;
        let active_bg = colors.ghost_element_active;
        let icon_color = if running > 0 || open {
            Color::Accent
        } else {
            Color::Muted
        };
        let button = claim_presses(
            div()
                .id("title-background-tasks")
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(rgitui_theme::rems_from_px(24.))
                .rounded_medium()
                .cursor_pointer()
                .tooltip(Tooltip::text(t!("title_bar.background_tasks.tooltip")))
                .on_click(on_click)
                .child(
                    Icon::new(IconName::Terminal)
                        .size(IconSize::Small)
                        .color(icon_color)
                        .animated(ElementId::Name("title-background-tasks".into())),
                )
                .child(icon_probe(ElementId::Name("title-background-tasks".into())))
                .when(running > 0, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(-1.))
                            .right(px(-1.))
                            .min_w(px(14.))
                            .h(px(14.))
                            .px(px(3.))
                            .rounded_full()
                            .bg(colors.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Label::new(SharedString::from(running.to_string()))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Custom(colors.on_accent)),
                            ),
                    )
                }),
        );
        let face = if open {
            Face::new(active_bg, hover_bg, active_bg)
        } else {
            Face::new(transparent(Some(hover_bg)), hover_bg, active_bg)
        };
        hover_face(
            button,
            ElementId::Name("title-background-tasks".into()),
            face,
            window,
            cx,
        )
    }

    /// The minimise, maximise and close buttons of a Windows caption.
    ///
    /// They carry no click handlers: each is registered as the matching caption
    /// area, so the system answers the click — and shows the snap layouts
    /// flyout over the maximise button — exactly as it does for its own
    /// caption. `occlude` keeps the title bar's drag area from claiming them.
    fn render_caption_buttons(window: &mut Window, cx: &mut App) -> gpui::Div {
        // Segoe Fluent Icons ships with Windows 11; Windows 10 has the same
        // glyphs at the same code points in Segoe MDL2 Assets.
        let mut glyph_font = gpui::font("Segoe Fluent Icons");
        glyph_font.fallbacks = Some(FontFallbacks::from_fonts(vec![
            "Segoe MDL2 Assets".to_string()
        ]));

        let colors = cx.colors().clone();
        let maximized = window.is_maximized();

        let button = |id: &'static str,
                      glyph: &'static str,
                      area: WindowControlArea,
                      window: &mut Window,
                      cx: &mut App| {
            let is_close = area == WindowControlArea::Close;
            let hover_bg = colors.ghost_element_hover;
            let active_bg = colors.ghost_element_active;
            let text = colors.text;
            let close_bg = cx.status().error;
            let el = div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .w(px(CAPTION_BUTTON_WIDTH))
                .h_full()
                .text_size(px(10.))
                .text_color(colors.icon_muted)
                .map(|el| {
                    if is_close {
                        // The platform convention: a red close button with a
                        // white glyph, whatever the theme.
                        el.hover(move |s| s.text_color(gpui::white()))
                            .active(move |s| s.text_color(gpui::white().opacity(0.8)))
                    } else {
                        el.hover(move |s| s.text_color(text))
                            .active(move |s| s.text_color(text))
                    }
                })
                .window_control_area(area)
                .child(glyph);
            // Flush with the window edge, as the platform's caption buttons are.
            let face = if is_close {
                Face::new(close_bg.opacity(0.0), close_bg, close_bg.opacity(0.8))
            } else {
                Face::new(transparent(Some(hover_bg)), hover_bg, active_bg)
            };
            hover_face(el, ElementId::Name(id.into()), face, window, cx)
        };

        div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h_full()
            .font(glyph_font)
            .child(button(
                "caption-minimize",
                "\u{e921}",
                WindowControlArea::Min,
                window,
                cx,
            ))
            .child(if maximized {
                button(
                    "caption-restore",
                    "\u{e923}",
                    WindowControlArea::Max,
                    window,
                    cx,
                )
            } else {
                button(
                    "caption-maximize",
                    "\u{e922}",
                    WindowControlArea::Max,
                    window,
                    cx,
                )
            })
            .child(button(
                "caption-close",
                "\u{e8bb}",
                WindowControlArea::Close,
                window,
                cx,
            ))
    }
}

/// Keeps a press on an interactive part of the title bar for that control.
///
/// Over the drag area the press arrives as a caption press; unless something
/// handles it, the system takes it as the start of a window move and the
/// control under the pointer never sees its click.
fn claim_presses<E: InteractiveElement>(element: E) -> E {
    element.on_mouse_down(
        MouseButton::Left,
        |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation(),
    )
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.colors().clone();

        let mut bar = div()
            .id("title-bar")
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .w_full()
            .h(rgitui_theme::rems_from_px(TITLE_BAR_HEIGHT))
            .bg(colors.title_bar_background)
            .border_b_1()
            .border_color(colors.border_variant)
            .when(CLIENT_CAPTION, |el| {
                el.window_control_area(WindowControlArea::Drag)
            });

        // On Linux with server decorations, the WM owns the window controls so we
        // don't render them here. On client decorations we render them.
        if matches!(window.window_decorations(), Decorations::Client { .. }) {
            // Window controls on the left (Linux CSD convention)
            bar = bar.child(
                div()
                    .h_flex()
                    .pl(px(8.))
                    .gap(px(4.))
                    .child(WindowControl::new(
                        "minimize",
                        WindowControlType::Minimize,
                        cx,
                    ))
                    .child(WindowControl::new(
                        "maximize",
                        if window.is_maximized() {
                            WindowControlType::Restore
                        } else {
                            WindowControlType::Maximize
                        },
                        cx,
                    ))
                    .child(WindowControl::new("close", WindowControlType::Close, cx)),
            );
        }

        let mut identity = div().h_flex().min_w_0().pl(px(12.)).gap(px(6.)).child(
            Icon::new(IconName::GitCommit)
                .size(IconSize::Small)
                .color(Color::Accent),
        );

        let has_workspace = self.workspace_name.is_some();
        if let Some(workspace_name) = self.workspace_name {
            identity = identity.child(Self::render_workspace_button(
                workspace_name,
                self.on_workspace_click,
                &colors,
                window,
                cx,
            ));
        }

        if let Some(repo_name) = self.repo_name {
            if has_workspace {
                identity = identity.child(
                    Label::new(SharedString::new_static("/"))
                        .size(LabelSize::Small)
                        .color(Color::Placeholder),
                );
            }
            identity = identity.child(Self::render_repo_button(
                repo_name,
                self.on_repo_click,
                &colors,
                window,
                cx,
            ));
        } else if !has_workspace {
            let title = self
                .window_title
                .unwrap_or_else(|| SharedString::new_static("rgitui"));
            identity = identity.child(
                Label::new(title)
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .truncate(),
            );
        }

        if let Some(branch_name) = self.branch_name {
            identity =
                identity
                    .child(Self::render_separator(&colors))
                    .child(Self::render_branch_pill(
                        branch_name,
                        self.head_detached,
                        self.has_changes,
                        self.on_branch_click,
                        &colors,
                        window,
                        cx,
                    ));
            // The checked-out branch's commit count, outside the pill: a fact
            // about the branch rather than part of the control that switches
            // it.
            if let Some(count) = self.commit_count {
                identity = identity.child(
                    div()
                        .id("title-branch-commit-count")
                        .flex_shrink_0()
                        .tooltip(Tooltip::text(t!(
                            "title_bar.branch.commit_count.tooltip",
                            count = count
                        )))
                        .child(
                            Label::new(SharedString::from(count.to_string()))
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                );
            }
        }

        if let Some(state_label) = self.repo_state_label {
            identity = identity.child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .h(rgitui_theme::rems_from_px(20.))
                    .px(px(6.))
                    .gap(px(4.))
                    .rounded_small()
                    .bg(cx.status().warning_background)
                    .child(
                        Icon::new(IconName::FileConflict)
                            .size(IconSize::XSmall)
                            .color(Color::Warning),
                    )
                    .child(
                        Label::new(state_label)
                            .size(LabelSize::XSmall)
                            .color(Color::Warning)
                            .weight(gpui::FontWeight::SEMIBOLD),
                    ),
            );
        }

        // The git identity sits with the branch and its commit count on the
        // left, ruled off from them so the two groups do not run together.
        if let Some((name, email)) = self.identity {
            identity = identity.child(Self::render_separator(&colors)).child(
                Self::render_identity_button(
                    name,
                    email,
                    self.on_identity_click,
                    &colors,
                    window,
                    cx,
                ),
            );
        }

        bar = bar.child(identity).child(div().flex_1().min_w(px(16.)));

        if let Some(on_click) = self.on_background_tasks_click {
            bar = bar.child(Self::render_background_tasks_button(
                self.background_tasks_running,
                self.background_tasks_open,
                on_click,
                &colors,
                window,
                cx,
            ));
        }

        let mut controls = div().h_flex().flex_shrink_0().gap(px(2.)).pr(px(8.));
        if let Some(on_home) = self.on_home_click {
            controls = controls.child(Self::render_icon_button(
                "title-home",
                IconName::Home,
                keymap::command_tooltip(t!("title_bar.home.tooltip"), CommandId::WorkspaceHome),
                on_home,
                &colors,
                window,
                cx,
            ));
        }
        if let Some(on_open) = self.on_open_repo_click {
            controls = controls.child(Self::render_icon_button(
                "title-open-repo",
                IconName::Plus,
                keymap::command_tooltip(t!("title_bar.open_repo.tooltip"), CommandId::OpenRepo),
                on_open,
                &colors,
                window,
                cx,
            ));
        }
        if let Some((state, on_sidebar, on_right)) = self.panel_toggles {
            controls = controls
                .child(div().w(px(6.)))
                .child(Self::render_icon_button(
                    "title-toggle-sidebar",
                    IconName::PanelLeft,
                    keymap::command_tooltip(
                        if state.sidebar_hidden {
                            t!("title_bar.show_sidebar.tooltip")
                        } else {
                            t!("title_bar.hide_sidebar.tooltip")
                        },
                        CommandId::ToggleSidebar,
                    ),
                    on_sidebar,
                    &colors,
                    window,
                    cx,
                ))
                .child(Self::render_icon_button(
                    "title-toggle-right-panel",
                    IconName::PanelRight,
                    keymap::command_tooltip(
                        if state.right_panel_hidden {
                            t!("title_bar.show_right_panel.tooltip")
                        } else {
                            t!("title_bar.hide_right_panel.tooltip")
                        },
                        CommandId::ToggleRightPanel,
                    ),
                    on_right,
                    &colors,
                    window,
                    cx,
                ));
        }
        if let Some((state, on_click)) = self.fetch_proxy_toggle {
            let (tooltip, icon_color) = if !state.enabled {
                (t!("workspace.home.workspace.fetch_proxy"), Color::Muted)
            } else if state.address_available {
                (
                    t!("workspace.home.workspace.fetch_proxy_off"),
                    Color::Accent,
                )
            } else {
                (
                    t!("workspace.home.workspace.fetch_proxy_unavailable"),
                    Color::Warning,
                )
            };
            controls = controls.child(Self::render_toggle_icon_button(
                "title-fetch-proxy",
                IconName::Fetch,
                tooltip,
                icon_color,
                on_click,
                &colors,
                window,
                cx,
            ));
        }
        bar = bar.child(controls);

        if self.hints {
            bar = bar.child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .pr(px(10.))
                    .children(Self::render_keyboard_hint(
                        "title-commands",
                        CommandId::CommandPalette,
                        t!("title_bar.commands"),
                        self.on_commands_click,
                        &colors,
                        window,
                        cx,
                    ))
                    .children(Self::render_keyboard_hint(
                        "title-help",
                        CommandId::Shortcuts,
                        t!("title_bar.help"),
                        self.on_help_click,
                        &colors,
                        window,
                        cx,
                    )),
            );
        }

        if CLIENT_CAPTION && !window.is_fullscreen() {
            bar = bar.child(Self::render_caption_buttons(window, cx));
        }

        bar
    }
}
