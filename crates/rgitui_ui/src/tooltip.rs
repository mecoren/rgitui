use gpui::prelude::*;
use gpui::{
    div, px, relative, rems, AnimationExt, AnyView, App, Context, Font, Pixels, SharedString,
    TextRun, Window,
};
use rgitui_theme::{motion, ActiveTheme, Color, MotionDuration, MotionEasing, StyledExt, UiFont};

use crate::{KeyBinding, Label, LabelSize};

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

/// Widest a tooltip's card grows, in rems, before its text wraps.
const MAX_WIDTH_REMS: f32 = 24.;
/// The card's padding either side of its text: `px(8.)`.
const PADDING_PX: f32 = 8.;
/// The size the title and the detail line are drawn at, in rems: what
/// `LabelSize::Small` sets.
const TEXT_REMS: f32 = 0.75;

/// The width the card is fixed at, or `None` to let it be as wide as its text.
///
/// gpui lays a tooltip out at its smallest size, and text measured that way
/// has no width to wrap to: it comes out on one line however long it is, and
/// a maximum width on the card only cuts the card short while the text runs
/// on past it, off the window if the control is near the edge. Text that would
/// not fit therefore gets a card of a definite width, which it wraps inside.
fn fixed_card_width(text_widths: &[Pixels], padding: Pixels, max_width: Pixels) -> Option<Pixels> {
    text_widths
        .iter()
        .any(|width| *width + padding * 2. > max_width)
        .then_some(max_width)
}

/// How wide `text` is drawn in `font` at `font_size`, on one line.
fn text_width(text: &SharedString, font: &Font, font_size: Pixels, window: &Window) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.clone(), font_size, &[run], None)
        .width
}

/// A tooltip view for use with GPUI's `.tooltip()` API.
pub struct TooltipView {
    text: SharedString,
    shortcut: Option<SharedString>,
    meta: Option<SharedString>,
}

impl Render for TooltipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors();
        let rem_size = window.rem_size();
        let font = cx
            .try_global::<UiFont>()
            .map(|font| font.0.clone())
            .unwrap_or_else(|| window.text_style().font());
        // Only text that has no line breaks of its own is measured: one with
        // them wraps at them already.
        let mut widths = Vec::with_capacity(2);
        if self.shortcut.is_none() && !self.text.contains('\n') {
            widths.push(text_width(&self.text, &font, rem_size * TEXT_REMS, window));
        }
        if let Some(meta) = self.meta.as_ref().filter(|meta| !meta.contains('\n')) {
            widths.push(text_width(meta, &font, rem_size * TEXT_REMS, window));
        }
        let card_width = fixed_card_width(&widths, px(PADDING_PX), rem_size * MAX_WIDTH_REMS);

        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            // Free to shrink below its text, so a card of fixed width wraps
            // the title instead of the row pushing past it.
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(self.text.clone())
                        .size(LabelSize::Small)
                        .color(Color::Default),
                ),
            )
            .when_some(self.shortcut.clone(), |row, shortcut| {
                row.child(KeyBinding::new(shortcut))
            });

        // gpui places a tooltip one pixel from the pointer, so the card would
        // sit under the cursor graphic; the transparent padding moves it clear.
        // It enters as Argus's tooltip does: sliding up 4px while it fades in,
        // over 150ms on an ease-out cubic.
        div()
            .when_some(cx.try_global::<UiFont>(), |root, font| {
                root.font(tooltip_font(font.0.clone()))
            })
            .pl_2()
            .pt_2p5()
            .child(
                div()
                    .v_flex()
                    .map(|card| match card_width {
                        Some(width) => card.w(width),
                        None => card.max_w(rems(MAX_WIDTH_REMS)),
                    })
                    .px(px(PADDING_PX))
                    .py(px(2.))
                    .gap_0p5()
                    // Argus sets the system tooltip line height to 4/3.
                    .line_height(relative(4.0 / 3.0))
                    // Argus's tooltip has a stroke and no shadow.
                    .bg(colors.elevated_surface_background)
                    .border_1()
                    .border_color(colors.border)
                    .rounded_medium()
                    .child(title)
                    .when_some(self.meta.clone(), |card, meta| {
                        card.child(Label::new(meta).size(LabelSize::Small).color(Color::Muted))
                    })
                    .relative()
                    .with_animation(
                        "tooltip-entrance",
                        motion::animation(MotionDuration::Tooltip, MotionEasing::OutCubic),
                        |card, delta| card.opacity(delta).top(px(4.0 * (1.0 - delta))),
                    ),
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

    #[test]
    fn a_short_tooltip_is_as_wide_as_its_text() {
        assert_eq!(fixed_card_width(&[px(120.)], px(8.), px(320.)), None);
        assert_eq!(fixed_card_width(&[], px(8.), px(320.)), None);
    }

    #[test]
    fn a_long_title_or_detail_line_fixes_the_card_at_its_widest() {
        assert_eq!(
            fixed_card_width(&[px(470.)], px(8.), px(320.)),
            Some(px(320.))
        );
        assert_eq!(
            fixed_card_width(&[px(100.), px(310.)], px(8.), px(320.)),
            Some(px(320.))
        );
    }
}
