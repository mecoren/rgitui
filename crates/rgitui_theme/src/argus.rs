//! The Argus visual theme, transplanted from Argus 0.8.0's
//! `resources/theme.json` and the semantic roles in its `frontend/theme.rs`.
//!
//! Argus designs its surfaces as translucent layers over the window ground:
//! `layer`, `control` and `stroke` carry alpha, and the window may be Mica.
//! Those colours must not go through [`crate::palette::derive`], which lifts
//! them to opaque contrast floors; this module builds the token set directly.
//!
//! Only colours and dimensions are taken from Argus (both are facts, not
//! code); the implementation is rgitui's own.

use gpui::{Hsla, Rgba};

use crate::colors::{rgb, StatusColors, ThemeColors};
use crate::theme::{Appearance, Theme};

/// The names the theme picker and the settings resolve.
pub const DARK: &str = "Argus Dark";
pub const LIGHT: &str = "Argus Light";

/// Whether `name` is one of the Argus themes.
pub fn is_argus(name: &str) -> bool {
    name == DARK || name == LIGHT
}

/// `hex` at alpha `a`.
fn rgba(hex: u32, a: f32) -> Hsla {
    Hsla { a, ..rgb(hex) }
}

fn transparent() -> Hsla {
    Hsla::transparent_black()
}

fn white(a: f32) -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a,
    }
}

fn black(a: f32) -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a,
    }
}

fn with_alpha(color: Hsla, a: f32) -> Hsla {
    Hsla { a, ..color }
}

/// `from` moved toward `to` in premultiplied sRGB, alpha included.
fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let t = t.clamp(0.0, 1.0);
    let alpha = a.a + (b.a - a.a) * t;
    if alpha <= 0.0 {
        return transparent();
    }
    let channel = |x: f32, y: f32| (x * a.a + (y * b.a - x * a.a) * t) / alpha;
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
    .into()
}

/// What, laid over `under`, gives `over` in its place. The two are the same
/// colour at different strengths (the strokes are white or black).
fn remainder(under: Hsla, over: Hsla) -> Hsla {
    Hsla {
        a: 1.0 - (1.0 - over.a) / (1.0 - under.a),
        ..over
    }
}

/// The raw colours of one appearance, before the semantic roles are derived.
struct Spec {
    window_bg: Hsla,
    layer: Hsla,
    layer_strong: Hsla,
    hover: Hsla,
    press: Hsla,
    stroke: Hsla,
    stroke_strong: Hsla,
    control: Hsla,
    control_hover: Hsla,
    control_checked: Hsla,
    flyout: Hsla,
    scrim: Hsla,
    accent: Hsla,
    on_accent: Hsla,
    ink: Hsla,
    ink_muted: Hsla,
    ink_faint: Hsla,
    /// The insertion caret: the component library's #fafafa / #0a0a0a.
    caret: Hsla,
    /// The text-selection fill: #1d4ed8 at 30% dark, #55a0fc at 30% light.
    text_selection: Hsla,
    danger: Hsla,
    scroll_thumb: Hsla,
    scroll_thumb_hover: Hsla,
    cpu: Hsla,
    cpu_e: Hsla,
    mem: Hsla,
    io: Hsla,
    net: Hsla,
    gpu: Hsla,
    battery: Hsla,
    temperature: Hsla,
    group_windows: Hsla,
    group_user_1: Hsla,
    dark: bool,
}

fn spec(dark: bool) -> Spec {
    if dark {
        Spec {
            window_bg: rgb(0x202020),
            layer: rgba(0xffffff, 0.035),
            layer_strong: rgba(0xffffff, 0.06),
            hover: rgba(0xffffff, 0.045),
            press: rgba(0xffffff, 0.03),
            stroke: rgba(0xffffff, 0.07),
            stroke_strong: rgba(0xffffff, 0.12),
            control: rgba(0xffffff, 0.06),
            control_hover: rgba(0xffffff, 0.085),
            control_checked: rgba(0xffffff, 0.12),
            flyout: rgba(0x282930, 0.92),
            scrim: rgba(0x000000, 0.45),
            accent: rgb(0x4cc2ff),
            on_accent: rgb(0x00213b),
            ink: rgb(0xf1f2f6),
            ink_muted: rgb(0xa9adbb),
            ink_faint: rgb(0x6f7384),
            caret: rgb(0xfafafa),
            text_selection: rgba(0x1d4ed8, 0.3),
            danger: rgb(0xff6a5c),
            scroll_thumb: rgba(0xffffff, 0.2),
            scroll_thumb_hover: rgba(0xffffff, 0.34),
            cpu: rgb(0x46cff4),
            cpu_e: rgb(0x8eb2ff),
            mem: rgb(0x9b8cff),
            io: rgb(0xf4b446),
            net: rgb(0x4fd18b),
            gpu: rgb(0xff7aa8),
            battery: rgb(0xb6dc4b),
            temperature: rgb(0xff8b66),
            group_windows: rgb(0x9aabbf),
            group_user_1: rgb(0x45c8b4),
            dark,
        }
    } else {
        Spec {
            window_bg: rgb(0xf3f3f3),
            layer: rgba(0xffffff, 0.5),
            layer_strong: rgba(0xffffff, 0.78),
            hover: rgba(0x000000, 0.04),
            press: rgba(0x000000, 0.07),
            stroke: rgba(0x000000, 0.075),
            stroke_strong: rgba(0x000000, 0.14),
            control: rgba(0xffffff, 0.72),
            control_hover: rgba(0xfafafa, 0.55),
            control_checked: rgb(0xffffff),
            flyout: rgba(0xfafafc, 0.9),
            scrim: rgba(0x000000, 0.28),
            accent: rgb(0x0067c0),
            on_accent: rgb(0xffffff),
            ink: rgb(0x1b1c22),
            ink_muted: rgb(0x5b5f6d),
            ink_faint: rgb(0x8e92a0),
            caret: rgb(0x0a0a0a),
            text_selection: rgba(0x55a0fc, 0.3),
            danger: rgb(0xc42b1c),
            scroll_thumb: rgba(0x000000, 0.22),
            scroll_thumb_hover: rgba(0x000000, 0.38),
            cpu: rgb(0x0a8bbd),
            cpu_e: rgb(0x3a6fd6),
            mem: rgb(0x6a52ec),
            io: rgb(0xc27a00),
            net: rgb(0x1f9d55),
            gpu: rgb(0xd6336c),
            battery: rgb(0x6b8e00),
            temperature: rgb(0xcf4f26),
            group_windows: rgb(0x5c6e82),
            group_user_1: rgb(0x0b8273),
            dark,
        }
    }
}

fn theme(name: &str, appearance: Appearance) -> Theme {
    let s = spec(appearance == Appearance::Dark);
    let tint = if s.dark { 0.15 } else { 0.10 };
    // Menus and dialogs are opaque: their shadow is painted under the whole
    // surface, where a translucent one would darken it (Argus does the same).
    let flyout = Hsla { a: 1.0, ..s.flyout };
    // The ground code and tables sit on, composited from the window and the
    // workspace layer. Opaque, so syntax contrast arithmetic is meaningful.
    let chart_surface = s.window_bg.blend(s.layer);
    let selection = with_alpha(s.accent, 0.15);
    let accent_hover = mix(s.accent, if s.dark { white(1.0) } else { black(1.0) }, 0.12);
    let accent_active = mix(s.accent, if s.dark { white(1.0) } else { black(1.0) }, 0.22);

    let colors = ThemeColors {
        background: s.window_bg,
        window_background: transparent(),
        surface_background: s.layer,
        layer_strong: s.layer_strong,
        elevated_surface_background: flyout,
        editor_background: chart_surface,
        input_background: s.control,

        border: s.stroke,
        border_variant: s.stroke,
        control_edge: remainder(s.stroke, s.stroke_strong),
        border_strong: s.stroke_strong,
        border_focused: s.accent,
        border_selected: s.accent,
        border_disabled: with_alpha(s.stroke, s.stroke.a * 0.5),
        border_transparent: transparent(),

        element_background: s.control,
        element_hover: s.control_hover,
        element_active: s.control.blend(s.press),
        element_selected: s.control_checked,
        element_disabled: with_alpha(s.control, s.control.a * 0.5),
        ghost_element_background: transparent(),
        ghost_element_hover: s.hover,
        ghost_element_active: s.press,
        ghost_element_selected: selection,
        selection_background: selection,
        text_selection_background: s.text_selection,

        text: s.ink,
        caret: s.caret,
        text_muted: s.ink_muted,
        text_placeholder: s.ink_faint,
        text_disabled: s.ink_faint,
        text_accent: s.accent,

        icon: s.ink,
        icon_muted: s.ink_muted,
        icon_disabled: s.ink_faint,
        icon_accent: s.accent,

        accent: s.accent,
        accent_hover,
        accent_active,
        on_accent: s.on_accent,

        title_bar_background: transparent(),
        toolbar_background: transparent(),
        // The tab strip is a shade of the window ground, so the active tab's
        // brighter card stands out from it and the inactive cards read as
        // slightly darker pills, as on WPS's document tabs.
        tab_bar_background: s.hover,
        tab_active_background: s.control_checked,
        tab_inactive_background: transparent(),
        status_bar_background: transparent(),
        panel_background: s.layer,
        scrollbar_thumb_background: s.scroll_thumb,
        scrollbar_thumb_hover_background: s.scroll_thumb_hover,

        hint_background: with_alpha(s.accent, 0.08),
        scrim_background: s.scrim,

        vc_added: s.net,
        vc_modified: s.io,
        vc_deleted: s.danger,
        vc_conflict: s.temperature,
        vc_renamed: s.cpu_e,
        vc_untracked: s.group_windows,

        lanes: [
            s.cpu,
            s.mem,
            s.io,
            s.net,
            s.gpu,
            s.cpu_e,
            s.battery,
            s.group_user_1,
        ],
    };

    let status = StatusColors {
        error: s.danger,
        error_background: with_alpha(s.danger, tint),
        warning: s.io,
        warning_background: with_alpha(s.io, tint),
        success: s.net,
        success_background: with_alpha(s.net, tint),
        info: s.accent,
        info_background: with_alpha(s.accent, tint),
        hint: s.accent,
    };

    Theme {
        name: name.to_string(),
        appearance,
        colors,
        status,
    }
}

/// Argus's dark appearance.
pub fn dark() -> Theme {
    theme(DARK, Appearance::Dark)
}

/// Argus's light appearance.
pub fn light() -> Theme {
    theme(LIGHT, Appearance::Light)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::hsla_to_hex;

    #[test]
    fn the_dark_theme_keeps_argus_tokens() {
        let colors = dark().colors;
        assert_eq!(hsla_to_hex(colors.background), "#202020");
        assert_eq!(hsla_to_hex(colors.text), "#f1f2f6");
        assert_eq!(hsla_to_hex(colors.text_muted), "#a9adbb");
        assert_eq!(hsla_to_hex(colors.text_placeholder), "#6f7384");
        assert_eq!(hsla_to_hex(colors.accent), "#4cc2ff");
        assert_eq!(hsla_to_hex(colors.on_accent), "#00213b");
        assert_eq!(hsla_to_hex(colors.elevated_surface_background), "#282930");
        assert_eq!(colors.elevated_surface_background.a, 1.0);
        assert!((colors.surface_background.a - 0.035).abs() < 1e-6);
        assert!((colors.input_background.a - 0.06).abs() < 1e-6);
        assert!((colors.border.a - 0.07).abs() < 1e-6);
        assert!((colors.selection_background.a - 0.15).abs() < 1e-6);
        assert!((colors.scrim_background.a - 0.45).abs() < 1e-6);
    }

    #[test]
    fn the_light_theme_keeps_argus_tokens() {
        let colors = light().colors;
        assert_eq!(hsla_to_hex(colors.background), "#f3f3f3");
        assert_eq!(hsla_to_hex(colors.text), "#1b1c22");
        assert_eq!(hsla_to_hex(colors.text_muted), "#5b5f6d");
        assert_eq!(hsla_to_hex(colors.text_placeholder), "#8e92a0");
        assert_eq!(hsla_to_hex(colors.accent), "#0067c0");
        assert_eq!(hsla_to_hex(colors.on_accent), "#ffffff");
        assert_eq!(hsla_to_hex(colors.elevated_surface_background), "#fafafc");
        assert!((colors.surface_background.a - 0.5).abs() < 1e-6);
        assert!((colors.input_background.a - 0.72).abs() < 1e-6);
        assert!((colors.border.a - 0.075).abs() < 1e-6);
        assert!((colors.selection_background.a - 0.15).abs() < 1e-6);
        assert!((colors.scrim_background.a - 0.28).abs() < 1e-6);
    }

    #[test]
    fn the_control_edge_is_the_remainder_of_the_two_strokes() {
        let dark = dark().colors;
        let expected = 1.0 - (1.0 - 0.12) / (1.0 - 0.07);
        assert!((dark.control_edge.a - expected).abs() < 1e-6);
        let light = light().colors;
        let expected = 1.0 - (1.0 - 0.14) / (1.0 - 0.075);
        assert!((light.control_edge.a - expected).abs() < 1e-6);
    }

    #[test]
    fn the_window_ground_is_transparent_for_mica() {
        assert_eq!(dark().colors.window_background.a, 0.0);
        assert_eq!(light().colors.window_background.a, 0.0);
    }

    #[test]
    fn the_layout_ground_and_code_ground_are_opaque() {
        let colors = dark().colors;
        assert_eq!(colors.background.a, 1.0);
        assert_eq!(colors.editor_background.a, 1.0);
        assert_eq!(hsla_to_hex(colors.editor_background), "#282828");
    }

    #[test]
    fn status_and_file_colours_follow_argus_roles() {
        let colors = dark().colors;
        assert_eq!(hsla_to_hex(colors.vc_added), "#4fd18b");
        assert_eq!(hsla_to_hex(colors.vc_modified), "#f4b446");
        assert_eq!(hsla_to_hex(colors.vc_deleted), "#ff6a5c");
        assert_eq!(hsla_to_hex(colors.vc_renamed), "#8eb2ff");
        assert_eq!(colors.lanes.len(), 8);
        assert_eq!(hsla_to_hex(colors.lane(0)), "#46cff4");
    }

    #[test]
    fn field_caret_and_selection_follow_the_component_library() {
        let dark = dark().colors;
        assert_eq!(hsla_to_hex(dark.caret), "#fafafa");
        assert_eq!(&hsla_to_hex(dark.text_selection_background)[..7], "#1d4ed8");
        assert!((dark.text_selection_background.a - 0.3).abs() < 1e-6);

        let light = light().colors;
        assert_eq!(hsla_to_hex(light.caret), "#0a0a0a");
        assert_eq!(
            &hsla_to_hex(light.text_selection_background)[..7],
            "#55a0fc"
        );
        assert!((light.text_selection_background.a - 0.3).abs() < 1e-6);
    }

    #[test]
    fn raised_marks_use_argus_layer_strong() {
        let dark = dark().colors;
        assert!((dark.layer_strong.a - 0.06).abs() < 1e-6);
        assert_eq!(dark.layer_strong.blend(dark.background).a, 1.0);
        let light = light().colors;
        assert!((light.layer_strong.a - 0.78).abs() < 1e-6);
    }
}
