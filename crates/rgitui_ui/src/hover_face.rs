//! A control's face easing between rest, hover and press.
//!
//! [`crate::Button`] and [`crate::IconButton`] use this, and so does any
//! control that draws its own face but should answer the pointer the same way
//! (the toolbar's fetch/pull/push buttons, which carry a count and swap their
//! icon for a spinner and so cannot be a `Button`).
//!
//! Argus fades a control's face in under the pointer over ~140 ms and deepens
//! it while the control is held; the same here, driven by a spring so the
//! pointer can leave again mid-fade and the face turns back from where it is
//! drawn instead of restarting.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    px, AnimationExt, AnimationPhase, App, Div, ElementId, Entity, Hsla, MouseButton,
    SpringAnimation, Stateful, Window,
};
use rgitui_theme::motion::{self, MotionDuration};

/// Where the pointer has a control: under it, or holding it down. Kept with
/// the control's element across frames, so the face can ease between rest,
/// hover and press instead of snapping between them.
#[derive(Default)]
struct PointerState {
    hovered: bool,
    pressed: bool,
    /// Where the pointer was when it last came on. A control that lifts moves
    /// its own hitbox up, so a pointer parked on its bottom edge would be
    /// outside the raised control, drop it, be inside again, and strobe. A
    /// pointer that has not moved cannot have left: that one report is the
    /// lift, not the pointer.
    entered_at: Option<gpui::Point<gpui::Pixels>>,
}

/// Whether two pointer positions are the same place, allowing for the
/// sub-pixel wobble a trackpad reports while resting.
fn same_place(a: gpui::Point<gpui::Pixels>, b: gpui::Point<gpui::Pixels>) -> bool {
    (a.x - b.x).abs() <= px(1.0) && (a.y - b.y).abs() <= px(1.0)
}

/// How far a control rises under the pointer, in pixels, matching the lift
/// Argus gives its cards: enough to read as movement, too little to disturb
/// the row it sits in.
const LIFT: f32 = 2.0;

/// How a control answers the pointer.
#[derive(Clone, Copy)]
pub struct Face {
    /// At rest, under the pointer, and held down.
    rest: Hsla,
    hover: Hsla,
    active: Hsla,
    /// Whether it answers the pointer at all: a disabled control does not, and
    /// keeps its resting face.
    responds: bool,
    /// Whether it rises under the pointer. A control flush with what it sits
    /// in (a caption button at the window edge) does not.
    lifts: bool,
}

impl Face {
    /// A control that acts on a click: its face fades in under the pointer and
    /// rises, and it lets back down while it is held.
    pub fn new(rest: Hsla, hover: Hsla, active: Hsla) -> Self {
        Self {
            rest,
            hover,
            active,
            responds: true,
            lifts: true,
        }
    }

    /// A control whose face never changes, as a disabled one's.
    pub fn still(face: Hsla) -> Self {
        Self {
            rest: face,
            hover: face,
            active: face,
            responds: false,
            lifts: false,
        }
    }

    /// Keeps the control in its place: it fades in under the pointer but does
    /// not rise.
    pub fn anchored(mut self) -> Self {
        self.lifts = false;
        self
    }
}

/// The face a control is drawn with at eased tone `phase`: 0 at rest, 1 under
/// the pointer, 2 held down.
pub fn face_color(phase: AnimationPhase, rest: Hsla, hover: Hsla, active: Hsla) -> Hsla {
    if phase.0 <= 1.0 {
        phase.interpolate_between_clamped(0.0..=1.0, rest, hover)
    } else {
        phase.interpolate_between_clamped(1.0..=2.0, hover, active)
    }
}

/// How far above its place the control is drawn at eased tone `phase`: raised
/// under the pointer, let back down while it is held, as Argus lifts a card.
pub fn face_lift(phase: AnimationPhase) -> f32 {
    let hover = phase.0.clamp(0.0, 1.0);
    let press = (phase.0 - 1.0).clamp(0.0, 1.0);
    LIFT * hover * (1.0 - press)
}

/// The colour a style paints under the pointer, with no alpha, so a control
/// that is transparent at rest fades its face in rather than flashing it.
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

/// Eases `el`'s face as the pointer enters, holds and leaves it, and returns
/// it wrapped in that animation.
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
        responds,
        lifts,
    } = face;
    let state = window.use_keyed_state(key.clone(), cx, |_, _| PointerState::default());
    let (hovered, pressed) = {
        let state = state.read(cx);
        (state.hovered, state.pressed)
    };

    let mut el = el;
    if responds {
        let hover_state = state.clone();
        el = el.on_hover(move |hovered, window, cx| {
            let at = window.mouse_position();
            hover_state.update(cx, |state, cx| {
                if *hovered {
                    if !state.hovered {
                        state.hovered = true;
                        state.entered_at = Some(at);
                        cx.notify();
                    }
                    return;
                }
                if !state.hovered {
                    return;
                }
                // The control lifting under a parked pointer reads as the
                // pointer leaving it; the pointer has not moved, so stay.
                if state
                    .entered_at
                    .is_some_and(|entered| same_place(entered, at))
                {
                    return;
                }
                state.hovered = false;
                // Leaving lets go of a press it no longer holds.
                state.pressed = false;
                state.entered_at = None;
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

    let tone = if pressed {
        2.0
    } else if hovered {
        1.0
    } else {
        0.0
    };
    // Relative, so the lift offsets the control without moving its
    // neighbours; a press takes it back down.
    let el = if lifts { el.relative() } else { el };
    el.with_spring(
        ElementId::NamedChild(Arc::new(key), "face".into()),
        SpringAnimation::new(motion::spring(MotionDuration::Fast)).to(AnimationPhase(tone)),
        move |el, phase| {
            let el = el.bg(face_color(phase, rest, hover, active));
            if lifts {
                el.top(px(-face_lift(phase)))
            } else {
                el
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use gpui::rgba;

    use super::*;

    #[test]
    fn the_face_at_rest_is_the_style_colour() {
        let rest = rgba(0x101010ff).into();
        let hover = rgba(0x202020ff).into();
        let active = rgba(0x303030ff).into();

        assert_eq!(face_color(AnimationPhase(0.0), rest, hover, active), rest);
        assert_eq!(face_color(AnimationPhase(1.0), rest, hover, active), hover);
        assert_eq!(face_color(AnimationPhase(2.0), rest, hover, active), active);
        // Overshoot, from an underdamped spring or a retarget, never leaves
        // the colours the style defines.
        assert_eq!(face_color(AnimationPhase(-1.0), rest, hover, active), rest);
        assert_eq!(face_color(AnimationPhase(3.0), rest, hover, active), active);
    }

    #[test]
    fn the_control_rises_under_the_pointer_and_lets_back_down_when_held() {
        assert_eq!(face_lift(AnimationPhase(0.0)), 0.0);
        assert_eq!(face_lift(AnimationPhase(1.0)), LIFT);
        // A press puts it back where it started, so a click reads as the
        // control settling rather than as another move.
        assert_eq!(face_lift(AnimationPhase(2.0)), 0.0);
        // Mid-flight it is somewhere between, and never past the two ends.
        let mid = face_lift(AnimationPhase(0.5));
        assert!(mid > 0.0 && mid < LIFT);
        assert_eq!(face_lift(AnimationPhase(-1.0)), 0.0);
        assert_eq!(face_lift(AnimationPhase(3.0)), 0.0);
    }

    #[test]
    fn a_ghost_face_fades_in_from_nothing() {
        let hover = rgba(0xffffff1a);
        assert_eq!(transparent(Some(hover.into())).a, 0.0);
        assert_eq!(transparent(None).a, 0.0);
    }
}
