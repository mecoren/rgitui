//! A control's face answering the pointer, as Argus's controls do.
//!
//! [`crate::Button`] and [`crate::IconButton`] use this, and so does any
//! control that draws its own face but should answer the pointer the same way
//! (the toolbar's fetch/pull/push buttons, which carry a count and swap their
//! icon for a spinner and so cannot be a `Button`).
//!
//! Argus switches a control's face at once: the hover fill the moment the
//! pointer is on it, the press fill while it is held, and the resting face
//! again as soon as either ends. Nothing fades and nothing moves.

use gpui::prelude::*;
use gpui::{App, Div, ElementId, Entity, Hsla, MouseButton, Stateful, Window};

/// Where the pointer has a control: under it, or holding it down. Kept with
/// the control's element across frames, so the face can be drawn for the
/// state the pointer is in.
#[derive(Default)]
struct PointerState {
    hovered: bool,
    pressed: bool,
}

/// How a control answers the pointer.
#[derive(Clone, Copy)]
pub struct Face {
    /// At rest, under the pointer, and held down.
    rest: Hsla,
    hover: Hsla,
    active: Hsla,
    /// The text colour while the control is held down. Only labels that
    /// inherit their colour follow it; icons keep the colour they are drawn
    /// with, as Argus's do.
    pressed_text: Option<Hsla>,
    /// Whether it answers the pointer at all: a disabled control does not, and
    /// keeps its resting face.
    responds: bool,
}

impl Face {
    /// A control that acts on a click: its face switches under the pointer and
    /// while it is held, as Argus's buttons do.
    pub fn new(rest: Hsla, hover: Hsla, active: Hsla) -> Self {
        Self {
            rest,
            hover,
            active,
            pressed_text: None,
            responds: true,
        }
    }

    /// A control whose face never changes, as a disabled one's.
    pub fn still(face: Hsla) -> Self {
        Self {
            rest: face,
            hover: face,
            active: face,
            pressed_text: None,
            responds: false,
        }
    }

    /// Held down, the control's texts turn this colour, as Argus dims a
    /// pressed button's label to its secondary ink.
    pub fn pressed_text(mut self, color: Hsla) -> Self {
        self.pressed_text = Some(color);
        self
    }
}

/// The face a control is drawn with: held down, under the pointer, or at rest.
pub fn face_color(hovered: bool, pressed: bool, rest: Hsla, hover: Hsla, active: Hsla) -> Hsla {
    if pressed {
        active
    } else if hovered {
        hover
    } else {
        rest
    }
}

/// The colour a style paints under the pointer, with no alpha, so a control
/// that is transparent at rest does not flash a face before the pointer is
/// on it.
pub fn transparent(color: Option<Hsla>) -> Hsla {
    color
        .map(|color| Hsla { a: 0.0, ..color })
        .unwrap_or_else(gpui::transparent_black)
}

/// Records that the pointer is holding the control down, or has let go.
fn set_pressed(state: &Entity<PointerState>, pressed: bool, cx: &mut App) {
    state.update(cx, |state, cx| {
        if state.pressed != pressed {
            state.pressed = pressed;
            cx.notify();
        }
    });
}

/// Draws `el`'s face for where the pointer is: the resting fill, the hover
/// fill under the pointer, the press fill (and [`Face::pressed_text`]) while
/// it is held, switching at once as Argus's controls do.
///
/// `el` must already carry its id, its handlers and its children; `key` is
/// where the pointer state is kept, and must be unique among the element's
/// siblings.
pub fn hover_face(
    el: Stateful<Div>,
    key: ElementId,
    face: Face,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let Face {
        rest,
        hover,
        active,
        pressed_text,
        responds,
    } = face;
    let state = window.use_keyed_state(key, cx, |_, _| PointerState::default());
    let (hovered, pressed) = {
        let state = state.read(cx);
        (state.hovered, state.pressed)
    };

    let mut el = el;
    if responds {
        let hover_state = state.clone();
        el = el.on_hover(move |hovered, _window, cx| {
            let hovered = *hovered;
            hover_state.update(cx, |state, cx| {
                if state.hovered == hovered {
                    return;
                }
                state.hovered = hovered;
                // Leaving lets go of a press it no longer holds.
                state.pressed = false;
                cx.notify();
            });
        });

        let down = state.clone();
        let up = state.clone();
        let out = state.clone();
        el = el
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                set_pressed(&down, true, cx)
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                set_pressed(&up, false, cx)
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                set_pressed(&out, false, cx)
            });
    }

    let el = el.bg(face_color(hovered, pressed, rest, hover, active));
    match (pressed, pressed_text) {
        (true, Some(color)) if responds => el.text_color(color),
        _ => el,
    }
}

#[cfg(test)]
mod tests {
    use gpui::rgba;

    use super::*;

    #[test]
    fn the_face_switches_at_once_between_its_three_states() {
        let rest = rgba(0x101010ff).into();
        let hover = rgba(0x202020ff).into();
        let active = rgba(0x303030ff).into();

        assert_eq!(face_color(false, false, rest, hover, active), rest);
        assert_eq!(face_color(true, false, rest, hover, active), hover);
        assert_eq!(face_color(true, true, rest, hover, active), active);
    }

    #[test]
    fn a_press_wins_over_a_hover() {
        let rest = rgba(0x101010ff).into();
        let hover = rgba(0x202020ff).into();
        let active = rgba(0x303030ff).into();

        assert_eq!(face_color(false, true, rest, hover, active), active);
    }

    #[test]
    fn a_still_face_never_responds() {
        let face = rgba(0x101010ff).into();
        let still = Face::still(face);

        assert!(!still.responds);
        assert_eq!(still.pressed_text, None);
        assert_eq!(
            face_color(false, false, still.rest, still.hover, still.active),
            face
        );
        assert_eq!(
            face_color(true, true, still.rest, still.hover, still.active),
            face
        );
    }

    #[test]
    fn a_pressed_text_colour_is_kept_for_the_held_state() {
        let face = Face::new(gpui::black(), gpui::black(), gpui::black())
            .pressed_text(rgba(0x606060ff).into());

        assert_eq!(face.pressed_text, Some(rgba(0x606060ff).into()));
        assert!(face.responds);
    }

    #[test]
    fn a_ghost_face_rests_without_a_fill() {
        let hover = rgba(0xffffff1a);
        assert_eq!(transparent(Some(hover.into())).a, 0.0);
        assert_eq!(transparent(None).a, 0.0);
    }
}
