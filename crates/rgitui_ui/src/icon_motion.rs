//! Icons that move: a control's icon plays one short motion when the pointer
//! comes onto the control, as Argus's icons do.
//!
//! An icon is one rasterized sprite, so a motion is a transform of the whole
//! icon: a turn, a swing, a nudge, a swell or a squash. Every motion ends on
//! the icon exactly as it rests, drawn untransformed, and none repeats. Under
//! reduced motion nothing starts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    div, point, px, radians, Animation, AnimationExt, AnyElement, App, Div, ElementId, Size,
    Stateful, Svg, Transformation,
};
use rgitui_theme::MotionEasing;

use crate::IconName;

/// What an icon does when its control is pointed at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    /// Turns from this many degrees back to its place. The icon looks the
    /// same at the start: a whole turn, or one of its own symmetries.
    Spin(f32),
    /// Swings this many degrees and back.
    Swing(f32),
    /// Moves this far (px) and back.
    Nudge(f32, f32),
    /// Swells a little and settles.
    Pop,
    /// Closes and opens, as an eye.
    Blink,
}

/// How an icon is drawn at one moment of its motion.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    scale: (f32, f32),
    /// Clockwise, in radians.
    turn: f32,
    shift: (f32, f32),
}

impl Pose {
    const REST: Pose = Pose {
        scale: (1., 1.),
        turn: 0.,
        shift: (0., 0.),
    };
}

/// Out quickly and back at leisure: 0 at both ends, 1 a fifth of the way in.
fn there_and_back(t: f32) -> f32 {
    (PI * MotionEasing::Enter.apply(t)).sin()
}

impl Motion {
    /// The motion of an icon. Icons with a direction follow it, those that
    /// turn in real life turn, and the rest swell.
    fn of(name: IconName) -> Self {
        match name {
            // The gear has six teeth: a sixth of a turn brings it onto itself.
            IconName::Settings => Self::Spin(-60.),
            IconName::Refresh => Self::Spin(-360.),
            // A clock's hand swings, a pin and a star give a little.
            IconName::Clock => Self::Swing(-40.),
            IconName::Pin => Self::Swing(-18.),
            IconName::Sparkle => Self::Swing(18.),
            IconName::Trash => Self::Swing(-10.),
            // Down points down and back, up points up and back.
            IconName::ChevronDown | IconName::ArrowDown | IconName::Fetch => Self::Nudge(0., 2.),
            IconName::ChevronUp | IconName::ArrowUp => Self::Nudge(0., -2.),
            // Out to the corner it opens.
            IconName::ExternalLink => Self::Nudge(1.5, -1.5),
            IconName::ChevronRight => Self::Nudge(2., 0.),
            IconName::ChevronLeft => Self::Nudge(-2., 0.),
            IconName::Eye | IconName::EyeOff => Self::Blink,
            _ => Self::Pop,
        }
    }

    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Spin(degrees) if degrees.abs() >= 180. => 620,
            Self::Spin(_) => 420,
            Self::Swing(_) => 460,
            Self::Nudge(..) => 420,
            Self::Pop => 320,
            Self::Blink => 240,
        })
    }

    /// How far (0 to 1) a play of this motion begun at `since` is at `now`;
    /// `None` without a play and once it is over. A play runs its course
    /// once: a control drawn anew afterwards (another page and back, a
    /// dialog opened again) shows its icon at rest.
    fn played(self, since: Option<Instant>, now: Instant) -> Option<f32> {
        let t = now.saturating_duration_since(since?).as_secs_f32() / self.duration().as_secs_f32();
        (t < 1.).then_some(t)
    }

    /// The icon `t` (0 to 1) into the motion; at rest once it is over.
    fn pose(self, t: f32) -> Pose {
        if t >= 1. {
            return Pose::REST;
        }
        let t = t.max(0.);
        match self {
            Self::Spin(degrees) => Pose {
                turn: degrees.to_radians() * (1. - MotionEasing::Move.apply(t)),
                ..Pose::REST
            },
            Self::Swing(degrees) => Pose {
                turn: degrees.to_radians() * there_and_back(t),
                ..Pose::REST
            },
            Self::Nudge(x, y) => {
                let far = there_and_back(t);
                Pose {
                    shift: (x * far, y * far),
                    ..Pose::REST
                }
            }
            Self::Pop => {
                let scale = 1. + 0.14 * there_and_back(t);
                Pose {
                    scale: (scale, scale),
                    ..Pose::REST
                }
            }
            Self::Blink => Pose {
                scale: (1., 1. - 0.82 * (PI * t).sin()),
                ..Pose::REST
            },
        }
    }
}

/// One control's icon: how often it was set moving and when last.
struct Play {
    plays: u64,
    /// When the last play began. Its progress is taken from here rather than
    /// from the animation's own state, which GPUI drops whenever the control
    /// is not drawn and starts afresh when it is drawn again.
    since: Option<Instant>,
}

thread_local! {
    /// Every control's icon motion, by the control the icon is drawn in.
    static PLAYS: RefCell<HashMap<ElementId, Play>> = RefCell::default();
}

/// A cover the control `control` lays over itself (it must be `relative`):
/// the pointer coming onto it sets the control's icon moving. Its hover style
/// changes nothing to see: it is there because a view draws again when the
/// pointer comes onto or leaves an element with one, which starts the motion.
pub fn icon_probe(control: ElementId) -> Stateful<Div> {
    div()
        .id("icon-probe")
        .absolute()
        .inset_0()
        .hover(|style| style)
        .on_hover(move |hovered, _, cx| {
            if !*hovered || cx.reduce_motion() {
                return;
            }
            PLAYS.with(|plays| {
                if let Some(play) = plays.borrow_mut().get_mut(&control) {
                    play.plays += 1;
                    play.since = Some(Instant::now());
                }
            });
        })
}

/// `glyph` drawn through the motion the icon of `control` was last set on.
/// Outside a play it is handed back as it rests, without an animation.
pub(crate) fn moving_icon(control: ElementId, name: IconName, glyph: Svg, cx: &App) -> AnyElement {
    let still = cx.reduce_motion();
    let (plays, since) = PLAYS.with(|plays| {
        let mut all = plays.borrow_mut();
        // Notices and dialogs bring controls under ever new names: start over
        // rather than keep every one of them.
        if all.len() > 512 && !all.contains_key(&control) {
            all.clear();
        }
        let play = all.entry(control).or_insert(Play {
            plays: 0,
            since: None,
        });
        (play.plays, play.since)
    });
    let motion = Motion::of(name);
    let now = Instant::now();
    let Some(since) = since.filter(|&at| !still && motion.played(Some(at), now).is_some()) else {
        return glyph.into_any_element();
    };
    // A new id for each play keeps the frames coming until it is over; the
    // pose follows the play's own clock, so a control drawn anew during a
    // play takes it up where it is.
    glyph
        .with_animation(
            ElementId::NamedInteger("icon-motion".into(), plays),
            Animation::new(motion.duration()),
            move |glyph, _| {
                let t = motion.played(Some(since), Instant::now()).unwrap_or(1.);
                let pose = motion.pose(t);
                if pose == Pose::REST {
                    return glyph;
                }
                glyph.with_transformation(
                    Transformation::scale(Size {
                        width: pose.scale.0,
                        height: pose.scale.1,
                    })
                    .with_rotation(radians(pose.turn))
                    .with_translation(point(px(pose.shift.0), px(pose.shift.1))),
                )
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{there_and_back, Motion, Pose};
    use crate::IconName;
    use std::time::{Duration, Instant};

    fn at_rest(pose: Pose) -> bool {
        (pose.scale.0 - 1.).abs() < 1e-4
            && (pose.scale.1 - 1.).abs() < 1e-4
            && pose.turn.abs() < 1e-4
            && pose.shift.0.abs() < 1e-4
            && pose.shift.1.abs() < 1e-4
    }

    const ALL: [Motion; 6] = [
        Motion::Spin(-60.),
        Motion::Spin(360.),
        Motion::Swing(-18.),
        Motion::Nudge(2., 0.),
        Motion::Nudge(1.5, -1.5),
        Motion::Pop,
    ];

    #[test]
    fn a_play_runs_once_whenever_its_icon_is_drawn_again() {
        let since = Instant::now();
        let at = |ms: u64| since + Duration::from_millis(ms);
        let motion = Motion::Spin(-60.);
        // Never set moving: at rest.
        assert_eq!(motion.played(None, at(0)), None);
        // Partway through, by the play's own clock.
        let t = motion.played(Some(since), at(210)).unwrap();
        assert!((t - 0.5).abs() < 1e-3, "{t}");
        // Drawn again after the play is over (another page and back, a
        // dialog opened again): at rest rather than playing anew.
        assert_eq!(motion.played(Some(since), since + motion.duration()), None);
        assert_eq!(motion.played(Some(since), at(60_000)), None);
        // Drawn a moment before the play's stamp: at its start.
        assert_eq!(motion.played(Some(at(5)), since), Some(0.));
    }

    #[test]
    fn every_motion_ends_on_the_icon_at_rest() {
        for motion in ALL {
            assert_eq!(motion.pose(1.), Pose::REST, "{motion:?}");
            assert_eq!(motion.pose(1.5), Pose::REST, "{motion:?}");
            assert!(motion.duration().as_millis() <= 700, "{motion:?}");
            // Close to rest just before the end: nothing jumps on the last frame.
            let last = motion.pose(0.995);
            assert!((last.scale.0 - 1.).abs() < 0.02, "{motion:?}");
            assert!((last.scale.1 - 1.).abs() < 0.02, "{motion:?}");
            assert!(last.turn.abs() < 0.03, "{motion:?}");
            assert!(
                last.shift.0.abs() < 0.1 && last.shift.1.abs() < 0.1,
                "{motion:?}"
            );
        }
    }

    #[test]
    fn motions_that_go_and_return_start_at_rest_too() {
        assert!(there_and_back(0.).abs() < 1e-5);
        assert!(there_and_back(0.2) > 0.9);
        for motion in [
            Motion::Swing(-18.),
            Motion::Nudge(2., 0.),
            Motion::Pop,
            Motion::Blink,
        ] {
            assert!(at_rest(motion.pose(0.)), "{motion:?}");
        }
        // A nudge goes where it points and no further.
        let far = (0..=100)
            .map(|step| Motion::Nudge(2., -1.).pose(step as f32 / 100.).shift)
            .fold((0f32, 0f32), |far, at| (far.0.max(at.0), far.1.min(at.1)));
        assert!(far.0 > 1.9 && far.0 <= 2.);
        assert!(far.1 < -0.95 && far.1 >= -1.);
    }

    #[test]
    fn a_spin_starts_on_a_symmetry_of_the_icon_and_turns_one_way() {
        // The gear turns clockwise through a sixth of a turn.
        let start = Motion::Spin(-60.).pose(0.).turn;
        assert!((start + std::f32::consts::FRAC_PI_3).abs() < 1e-4);
        let mut last = start;
        for step in 1..=100 {
            let turn = Motion::Spin(-60.).pose(step as f32 / 100.).turn;
            assert!(turn >= last - 1e-4);
            last = turn;
        }
        assert!(Motion::Spin(360.).pose(0.).turn > 6.2);
    }

    #[test]
    fn icons_get_the_motion_their_shape_asks_for() {
        assert_eq!(Motion::of(IconName::Settings), Motion::Spin(-60.));
        assert_eq!(Motion::of(IconName::Refresh), Motion::Spin(-360.));
        assert_eq!(Motion::of(IconName::ExternalLink), Motion::Nudge(1.5, -1.5));
        assert_eq!(Motion::of(IconName::EyeOff), Motion::Blink);
        assert_eq!(Motion::of(IconName::ChevronDown), Motion::Nudge(0., 2.));
        assert_eq!(Motion::of(IconName::ChevronLeft), Motion::Nudge(-2., 0.));
        assert_eq!(Motion::of(IconName::Terminal), Motion::Pop);
        assert_eq!(Motion::of(IconName::Folder), Motion::Pop);
    }
}
