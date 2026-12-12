//! Motion tokens: the durations and easing curves every animation in rgitui
//! uses, so motion reads as one product rather than one number per screen.
//!
//! The values follow Zed (`crates/ui/src/styles/animation.rs`): short, eased
//! out, no bounce, and no exit animations that would keep a dismissed surface
//! over the content the user is reaching for. Motion is only for showing where
//! something came from or that a state changed. A control that follows the
//! pointer (a button's face under hover and press) eases with [`spring`], so
//! it can turn back mid-flight; nothing animates on every keypress or scroll.
//!
//! Every helper builds a [`gpui::Animation`], and gpui's `AnimationExt`
//! renders the end state without scheduling frames while
//! [`gpui::App::reduce_motion`] is set, which `rgitui_settings` keeps in step
//! with the user's "Reduce motion" setting.

use std::time::Duration;

use gpui::{Animation, SpringConfig};

/// How long a transition runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionDuration {
    /// 83ms. Hover and press feedback, following Fluent's fast fade.
    Hover,
    /// 167ms. Small things near the pointer: menus, tooltips, a chevron
    /// turning, a toggle's state change.
    Fast,
    /// 167ms. Surfaces that enter: popovers, dialogs, toasts, the palette.
    Standard,
    /// 250ms. Something that travels across a surface: an indicator moving
    /// between tabs, a panel opening. The ceiling for anything a user waits on.
    Slow,
}

impl MotionDuration {
    pub const fn millis(self) -> u64 {
        match self {
            MotionDuration::Hover => 83,
            MotionDuration::Fast | MotionDuration::Standard => 167,
            MotionDuration::Slow => 250,
        }
    }

    pub const fn duration(self) -> Duration {
        Duration::from_millis(self.millis())
    }
}

impl From<MotionDuration> for Duration {
    fn from(value: MotionDuration) -> Self {
        value.duration()
    }
}

/// The shape of a transition over its duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionEasing {
    /// Fluent's decelerating entrance: `cubic-bezier(0.33, 1, 0.68, 1)`.
    Enter,
    /// Fluent's accelerating exit: `cubic-bezier(0.7, 0, 1, 0.5)`.
    Exit,
    /// Fluent's curve for something moving between two places:
    /// `cubic-bezier(0.33, 0, 0.1, 1)`.
    Move,
}

/// A CSS cubic-bezier timing function sampled at `t`.
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    // Solve x(s) = t by bisection; these curves are monotonic in x.
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if curve(x1, x2, mid) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve(y1, y2, (low + high) / 2.0)
}

impl MotionEasing {
    /// Maps linear progress `t` in `0..=1` to eased progress in `0..=1`.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            MotionEasing::Enter => bezier(0.33, 1.0, 0.68, 1.0, t),
            MotionEasing::Exit => bezier(0.7, 0.0, 1.0, 0.5, t),
            MotionEasing::Move => bezier(0.33, 0.0, 0.1, 1.0, t),
        }
    }
}

/// A one-shot animation with a token duration and easing.
pub fn animation(duration: MotionDuration, easing: MotionEasing) -> Animation {
    Animation::new(duration.duration()).with_easing(move |t| easing.apply(t))
}

/// A critically damped spring that comes to rest in about `duration`.
///
/// For state that can change while it is still moving: a pointer entering a
/// button and leaving again before its face has faded in. Retargeting a
/// spring keeps its position and velocity, so the face turns back from
/// wherever it is drawn instead of restarting, and critical damping means it
/// never overshoots the colour it is heading for.
pub fn spring(duration: MotionDuration) -> SpringConfig {
    // A critically damped spring is within 1% of its target after about
    // 6.6 / ω0 seconds; 8 / ω0 leaves room for gpui's own settling tolerance.
    let omega = 8.0 / duration.duration().as_secs_f32();
    SpringConfig::new(omega * omega, 2.0 * omega, 1.0)
}

/// Linear interpolation between `from` and `to` at eased progress `delta`.
pub fn lerp(from: f32, to: f32, delta: f32) -> f32 {
    from + (to - from) * delta
}

/// How long a number takes to count from one value to the next. Longer than
/// the surface durations: nobody waits on it, and a count that lands within a
/// few frames reads as a jump rather than as counting.
pub const COUNT_DURATION: Duration = Duration::from_millis(400);

/// How far an entering surface travels while it fades in, in pixels. Enough
/// to say which edge it came from, too little to read as movement.
pub const ENTER_DISTANCE: f32 = 4.0;

/// How long a loading indicator waits before it appears, so an operation that
/// finishes quickly never flashes a spinner.
pub const LOADING_DELAY: Duration = Duration::from_millis(300);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_stay_in_the_short_range() {
        for duration in [
            MotionDuration::Hover,
            MotionDuration::Fast,
            MotionDuration::Standard,
            MotionDuration::Slow,
        ] {
            assert!((80..=250).contains(&duration.millis()), "{duration:?}");
        }
        assert!(MotionDuration::Hover.millis() < MotionDuration::Fast.millis());
        assert!(MotionDuration::Fast.millis() <= MotionDuration::Standard.millis());
        assert!(MotionDuration::Standard.millis() < MotionDuration::Slow.millis());
    }

    #[test]
    fn every_easing_starts_at_zero_ends_at_one_and_never_overshoots() {
        for easing in [MotionEasing::Enter, MotionEasing::Exit, MotionEasing::Move] {
            assert_eq!(easing.apply(0.0), 0.0, "{easing:?}");
            assert!((easing.apply(1.0) - 1.0).abs() < 1e-6, "{easing:?}");
            let mut previous = 0.0;
            for step in 1..=100 {
                let value = easing.apply(step as f32 / 100.0);
                assert!((0.0..=1.0).contains(&value), "{easing:?} at {step}");
                assert!(value >= previous, "{easing:?} is not monotonic at {step}");
                previous = value;
            }
        }
    }

    #[test]
    fn enter_front_loads_and_exit_back_loads() {
        assert!(MotionEasing::Enter.apply(0.5) > 0.5);
        assert!(MotionEasing::Exit.apply(0.5) < 0.5);
    }

    #[test]
    fn the_spring_never_overshoots_and_settles_within_its_token() {
        for duration in [
            MotionDuration::Hover,
            MotionDuration::Fast,
            MotionDuration::Standard,
            MotionDuration::Slow,
        ] {
            let (omega, ratio) = spring(duration).canonical();
            assert!(
                (ratio - 1.0).abs() < 1e-6,
                "critically damped: {duration:?}"
            );
            assert!(omega > 0.0, "{duration:?}");
        }

        // A longer token settles more slowly than a shorter one.
        let (slow, _) = spring(MotionDuration::Slow).canonical();
        let (fast, _) = spring(MotionDuration::Fast).canonical();
        assert!(fast > slow);
    }

    #[test]
    fn progress_outside_the_unit_range_is_clamped() {
        assert_eq!(MotionEasing::Enter.apply(-1.0), 0.0);
        assert_eq!(MotionEasing::Move.apply(2.0), 1.0);
    }

    #[test]
    fn lerp_hits_both_ends() {
        assert_eq!(lerp(4.0, 0.0, 0.0), 4.0);
        assert_eq!(lerp(4.0, 0.0, 1.0), 0.0);
        assert_eq!(lerp(0.0, 90.0, 0.5), 45.0);
    }
}
