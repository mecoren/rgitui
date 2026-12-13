use gpui::prelude::*;
use gpui::{div, App, FontWeight, Rems, SharedString, Window};
use rgitui_theme::{rems_from_px, Color, DisplayFont, TypeSize};

/// Label sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelSize {
    XSmall,
    Small,
    #[default]
    Default,
    Large,
}

/// What a piece of text is, which decides its size and weight. Prefer a role
/// to a raw [`LabelSize`]: the roles are the app's type scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelRole {
    /// Metadata, hints, counts, column headers: 12px.
    Caption,
    /// Text that is read: list rows, field values, messages: 13px.
    Body,
    /// The name of a dialog, card or section: 14px medium.
    Title,
    /// A dialog or page-section heading: 20px medium, display family.
    Heading,
    /// The top of a page, such as a settings page: 26px medium, display
    /// family.
    PageTitle,
}

impl LabelRole {
    /// Text size in rems, which scale with the UI font size setting.
    pub fn size(self) -> Rems {
        rems_from_px(match self {
            LabelRole::Caption => TypeSize::CAPTION,
            LabelRole::Body => TypeSize::BODY,
            LabelRole::Title => TypeSize::TITLE,
            LabelRole::Heading => TypeSize::HEADING,
            LabelRole::PageTitle => TypeSize::PAGE_TITLE,
        })
    }

    pub fn weight(self) -> FontWeight {
        match self {
            LabelRole::Caption | LabelRole::Body => FontWeight::NORMAL,
            LabelRole::Title | LabelRole::Heading | LabelRole::PageTitle => FontWeight::MEDIUM,
        }
    }

    /// Whether the role uses the display optical family.
    pub fn display(self) -> bool {
        matches!(self, LabelRole::Heading | LabelRole::PageTitle)
    }
}

/// A text label with semantic color and size support.
#[derive(IntoElement)]
pub struct Label {
    text: SharedString,
    color: Color,
    size: LabelSize,
    role: Option<LabelRole>,
    weight: Option<gpui::FontWeight>,
    strikethrough: bool,
    italic: bool,
    truncate: bool,
    truncate_start: bool,
    single_line: bool,
    /// Take the text colour from the element around the label instead of the
    /// theme. A control's face sets it while the control is held down.
    inherit_color: bool,
}

impl Label {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            color: Color::Default,
            size: LabelSize::Default,
            role: None,
            weight: None,
            strikethrough: false,
            italic: false,
            truncate: false,
            truncate_start: false,
            single_line: false,
            inherit_color: false,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Draw the text in the colour of the element around it, so a pressed
    /// control's face can dim it without rebuilding the label.
    pub fn inherit_text_color(mut self) -> Self {
        self.inherit_color = true;
        self
    }

    pub fn size(mut self, size: LabelSize) -> Self {
        self.size = size;
        self
    }

    /// Size and weight the label for what it is. An explicit
    /// [`Label::weight`] still wins over the role's weight.
    pub fn role(mut self, role: LabelRole) -> Self {
        self.role = Some(role);
        self
    }

    /// Shorthand for [`LabelRole::Caption`].
    pub fn caption(self) -> Self {
        self.role(LabelRole::Caption)
    }

    /// Shorthand for [`LabelRole::Body`].
    pub fn body(self) -> Self {
        self.role(LabelRole::Body)
    }

    /// Shorthand for [`LabelRole::Title`].
    pub fn title(self) -> Self {
        self.role(LabelRole::Title)
    }

    /// Shorthand for [`LabelRole::Heading`].
    pub fn heading(self) -> Self {
        self.role(LabelRole::Heading)
    }

    /// Shorthand for [`LabelRole::PageTitle`].
    pub fn page_title(self) -> Self {
        self.role(LabelRole::PageTitle)
    }

    pub fn weight(mut self, weight: gpui::FontWeight) -> Self {
        self.weight = Some(weight);
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Truncate with an ellipsis when the label is wider than its container.
    /// Give the parents `min_w_0()` so the label is allowed to shrink.
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    /// Truncate with a leading ellipsis, keeping the end of the text visible:
    /// for paths, where the file or folder name matters most. Give the parents
    /// `min_w_0()` so the label is allowed to shrink.
    pub fn truncate_start(mut self) -> Self {
        self.truncate_start = true;
        self
    }

    /// Never wrap: keep the text on one line at its natural width. For short
    /// values that must not break (shortcuts, counts, hashes).
    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }
}

impl RenderOnce for Label {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut el = div();
        if !self.inherit_color {
            el = el.text_color(self.color.color(cx));
        }

        el = match (self.role, self.size) {
            (Some(role), _) => el.text_size(role.size()),
            (None, LabelSize::XSmall) => el.text_size(rems_from_px(TypeSize::SMALL)),
            (None, LabelSize::Small) => el.text_size(rems_from_px(TypeSize::CAPTION)),
            (None, LabelSize::Default) => el.text_size(rems_from_px(TypeSize::BODY)),
            (None, LabelSize::Large) => el.text_size(rems_from_px(16.0)),
        };

        if self.role.is_some_and(LabelRole::display) {
            if let Some(font) = cx.try_global::<DisplayFont>() {
                el = el.font(font.0.clone());
            }
        }

        if let Some(weight) = self.weight.or(self.role.map(LabelRole::weight)) {
            el = el.font_weight(weight);
        }

        if self.italic {
            el = el.italic();
        }

        if self.strikethrough {
            el = el.line_through();
        }

        if self.truncate {
            el = el
                .min_w_0()
                .overflow_x_hidden()
                .whitespace_nowrap()
                .text_ellipsis();
        } else if self.truncate_start {
            el = el
                .min_w_0()
                .overflow_x_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start();
        } else if self.single_line {
            el = el.whitespace_nowrap();
        }

        el.child(self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn roles_form_a_rising_scale_with_medium_titles() {
        let rem = px(16.);
        let sizes: Vec<_> = [
            LabelRole::Caption,
            LabelRole::Body,
            LabelRole::Title,
            LabelRole::Heading,
            LabelRole::PageTitle,
        ]
        .map(|role| role.size().to_pixels(rem))
        .to_vec();
        assert!(sizes.windows(2).all(|pair| pair[0] < pair[1]), "{sizes:?}");
        assert_eq!(sizes[0], px(12.));
        assert_eq!(sizes[1], px(13.));
        assert_eq!(sizes[2], px(14.));
        assert_eq!(sizes[4], px(26.));
        assert_eq!(LabelRole::Title.weight(), FontWeight::MEDIUM);
        assert_eq!(LabelRole::Body.weight(), FontWeight::NORMAL);
        assert!(LabelRole::Heading.display());
        assert!(!LabelRole::Title.display());
    }
}
