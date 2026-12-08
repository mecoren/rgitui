//! The font the interface is drawn in, resolved once for every window.
//!
//! The main window and the settings window are separate roots, and gpui
//! inherits a font only from an element's ancestors. The settings window used
//! to set none, so it fell back to the platform's proportional sans while the
//! main window drew in the configured UI font. Both roots now ask
//! [`UiFontCache::font`], so they cannot disagree.

use std::sync::Arc;

use gpui::{App, Font, FontFallbacks, FontFeatures, SharedString};

/// The family used when the `ui_font` setting is empty: Argus's interface
/// family. Code, hashes and paths use the code font instead
/// (`rgitui_theme::Typography`).
pub(crate) const DEFAULT_UI_FONT: &str = "Segoe UI Variable Text";
/// The display optical family, for page and dialog headings.
pub(crate) const DEFAULT_DISPLAY_FONT: &str = "Segoe UI Variable Display";

/// Equal-width digits, shared by the interface and its measurements.
fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// The UI fonts, rebuilt only when the configured family or the language
/// changes. Building a [`Font`] allocates its fallback list, and a root
/// renders every frame.
#[derive(Default)]
pub(crate) struct UiFontCache {
    built: Option<(String, String, Font, Font)>,
}

impl UiFontCache {
    /// The UI font for the current settings and language.
    pub(crate) fn font(&mut self, cx: &App) -> Font {
        self.build(cx).0
    }

    /// The display font for headings, following the chosen interface family.
    pub(crate) fn display_font(&mut self, cx: &App) -> Font {
        self.build(cx).1
    }

    fn build(&mut self, cx: &App) -> (Font, Font) {
        let primary = cx
            .try_global::<rgitui_settings::SettingsState>()
            .map(|state| state.settings().ui_font.clone())
            .filter(|family| !family.is_empty())
            .unwrap_or_else(|| DEFAULT_UI_FONT.to_string());
        let display = if primary == DEFAULT_UI_FONT {
            DEFAULT_DISPLAY_FONT.to_string()
        } else {
            primary.clone()
        };
        let locale_id = cx
            .try_global::<rgitui_i18n::ActiveLanguage>()
            .map(|language| language.locale().id.clone())
            .unwrap_or_default();

        match &self.built {
            Some((family, locale, body, display_font))
                if *family == primary && *locale == locale_id =>
            {
                (body.clone(), display_font.clone())
            }
            _ => {
                let body = build_ui_font(&primary, &locale_id);
                let display_font = build_display_font(&display, &locale_id);
                self.built = Some((primary, locale_id, body.clone(), display_font.clone()));
                (body, display_font)
            }
        }
    }
}

/// `primary` with the fallbacks for `locale_id`, never listing `primary` as
/// its own fallback.
pub(crate) fn build_ui_font(primary: &str, locale_id: &str) -> Font {
    build_font(primary, locale_id)
}

/// The display face for headings, falling back through the interface families.
pub(crate) fn build_display_font(primary: &str, locale_id: &str) -> Font {
    build_font(primary, locale_id)
}

fn build_font(primary: &str, locale_id: &str) -> Font {
    let fallbacks: Vec<String> = ui_font_fallbacks(locale_id)
        .into_iter()
        .filter(|family| *family != primary)
        .map(str::to_string)
        .collect();

    let mut font = gpui::font(SharedString::from(primary.to_string()));
    font.fallbacks = Some(FontFallbacks::from_fonts(fallbacks));
    font.features = tabular();
    font
}

/// Fallback families for the UI font.
///
/// The Argus interface stack comes first (Segoe UI Variable, then Segoe UI and
/// YaHei for Chinese), followed by the bundled IBM Plex Sans and each
/// platform's own interface sans, so a configured family that is missing
/// degrades to a proportional face rather than a monospace one. A Simplified
/// Chinese UI adds that script's fonts at the end, so Han characters get
/// Simplified glyph shapes rather than whatever the platform picks first.
/// They are left out for every other language.
fn ui_font_fallbacks(locale_id: &str) -> Vec<&'static str> {
    let mut families = vec![
        DEFAULT_UI_FONT,
        #[cfg(target_os = "windows")]
        "Segoe UI",
        #[cfg(target_os = "windows")]
        "Microsoft YaHei UI",
        "IBM Plex Sans",
        #[cfg(target_os = "macos")]
        "Helvetica Neue",
        #[cfg(target_os = "linux")]
        "Cantarell",
        #[cfg(target_os = "linux")]
        "Noto Sans",
        #[cfg(target_os = "linux")]
        "DejaVu Sans",
        "Arial",
    ];
    if rgitui_i18n::locale_script(locale_id).as_deref() == Some("hans") {
        families.extend([
            #[cfg(target_os = "windows")]
            "Microsoft YaHei",
            #[cfg(target_os = "macos")]
            "PingFang SC",
            #[cfg(target_os = "macos")]
            "Hiragino Sans GB",
            "Noto Sans CJK SC",
            "Noto Sans SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
            "WenQuanYi Zen Hei",
            "Droid Sans Fallback",
        ]);
    }
    families
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_font_fallbacks_add_chinese_fonts_only_for_a_simplified_chinese_ui() {
        let english = ui_font_fallbacks("en");
        assert!(!english.contains(&"Noto Sans CJK SC"));
        assert_eq!(english.first(), Some(&DEFAULT_UI_FONT));
        assert_eq!(english.last(), Some(&"Arial"));

        let chinese = ui_font_fallbacks("zh-CN");
        assert!(chinese.contains(&"Noto Sans CJK SC"));
        assert!(chinese.starts_with(&english));

        assert_eq!(ui_font_fallbacks("zh-TW"), english);
        assert_eq!(ui_font_fallbacks("ja"), english);
    }

    #[test]
    fn the_primary_font_is_not_its_own_fallback() {
        let font = build_ui_font(DEFAULT_UI_FONT, "en");
        let fallbacks = font.fallbacks.expect("fallbacks set");
        assert!(!fallbacks
            .fallback_list()
            .iter()
            .any(|f| f == DEFAULT_UI_FONT));
    }

    #[test]
    fn the_display_face_falls_back_to_the_interface_family() {
        let font = build_display_font(DEFAULT_DISPLAY_FONT, "en");
        let fallbacks = font.fallbacks.expect("fallbacks set");
        assert!(fallbacks
            .fallback_list()
            .iter()
            .any(|f| f == DEFAULT_UI_FONT));
    }
}
