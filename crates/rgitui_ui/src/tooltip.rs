use gpui::prelude::*;
use gpui::{div, px, relative, rems, AnyView, App, Context, SharedString, Window};
use rgitui_theme::{ActiveTheme, Color, MotionDuration, StyledExt, UiFont};

use crate::{KeyBinding, Label, LabelSize, MotionExt};

const TOOLTIP_FONT_FAMILY: &str = "Segoe UI";

fn tooltip_font(mut font: gpui::Font) -> gpui::Font {
    font.family = SharedString::from(TOOLTIP_FONT_FAMILY);
    font
}

/// Factory for creating tooltip closures suitable for GPUI's `.tooltip()` API.
pub struct Tooltip;

impl Tooltip {
    /// Create a tooltip closure suitable for GPUI's `.tooltip()` method.
    /// Returns a closure that constructs a `TooltipView` as an `AnyView`.
    pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
        Self::build(text.into(), None, None)
    }

    /// Create a tooltip with a keyboard shortcut hint, shown muted at the end
    /// of the title line.
    pub fn with_shortcut(
        text: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        Self::build(text.into(), Some(shortcut.into()), None)
    }

    /// Create a tooltip with a second, muted line of detail under the title:
    /// a full path behind a truncated name, or why a control is disabled.
    pub fn with_meta(
        text: impl Into<SharedString>,
        meta: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        Self::build(text.into(), None, Some(meta.into()))
    }

    /// A tooltip with both a shortcut on the title line and a muted detail
    /// line under it. Either may be `None`.
    pub fn with_shortcut_and_meta(
        text: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        meta: Option<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        Self::build(text.into(), shortcut, meta)
    }

    fn build(
        text: SharedString,
        shortcut: Option<SharedString>,
        meta: Option<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |_window: &mut Window, cx: &mut App| {
            let text = text.clone();
            let shortcut = shortcut.clone();
            let meta = meta.clone();
            cx.new(move |_cx: &mut Context<TooltipView>| TooltipView {
                text,
                shortcut,
                meta,
            })
            .into()
        }
    }
}

/// A tooltip view for use with GPUI's `.tooltip()` API.
pub struct TooltipView {
    text: SharedString,
    shortcut: Option<SharedString>,
    meta: Option<SharedString>,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(
                Label::new(self.text.clone())
                    .size(LabelSize::Small)
                    .color(Color::Default),
            )
            .when_some(self.shortcut.clone(), |row, shortcut| {
                row.child(KeyBinding::new(shortcut))
            });

        // gpui places a tooltip one pixel from the pointer, so the card would
        // sit under the cursor graphic; the transparent padding moves it clear.
        // It fades in rather than popping: after the hover delay the eye is
        // on the control, and a short fade says the card belongs to it.
        div()
            .when_some(cx.try_global::<UiFont>(), |root, font| {
                root.font(tooltip_font(font.0.clone()))
            })
            .pl_2()
            .pt_2p5()
            .child(
                div()
                    .v_flex()
                    .max_w(rems(24.))
                    .px(px(8.))
                    .py(px(2.))
                    .gap_0p5()
                    // Argus sets the system tooltip line height to 4/3.
                    .line_height(relative(4.0 / 3.0))
                    .elevation_2(cx)
                    .border_color(colors.border)
                    .rounded_medium()
                    .child(title)
                    .when_some(self.meta.clone(), |card, meta| {
                        card.child(Label::new(meta).size(LabelSize::Small).color(Color::Muted))
                    })
                    .fade_in("tooltip-entrance", MotionDuration::Fast),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_uses_the_system_sego_ui_family() {
        let mut source = gpui::font("Segoe UI Variable Text");
        source.features = gpui::FontFeatures(Default::default());
        source.fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![
            "Microsoft YaHei UI".into()
        ]));

        let tooltip = tooltip_font(source.clone());

        assert_eq!(tooltip.family.as_ref(), "Segoe UI");
        assert_eq!(tooltip.features, source.features);
        assert_eq!(tooltip.fallbacks, source.fallbacks);
    }
}
