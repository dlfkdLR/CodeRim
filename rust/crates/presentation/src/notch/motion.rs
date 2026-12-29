//! Analytic, interruptible motion. Times are monotonic seconds. Frame rate
//! never enters a spring calculation, including after a direction change.
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug)]
pub enum Curve {
    Spring(f64, f64),
    EaseIn(f64),
    EaseOut(f64),
    EaseInOut(f64),
    Spin,
}
use Curve::*;

pub const FOLD: Curve = Spring(0.42, 0.78);
pub const CELL: Curve = Spring(0.36, 0.82);
pub const ORB: Curve = Spring(0.36, 0.70);
pub const ACCOUNT: Curve = Spring(0.30, 0.82);
pub const BRIDGE: Curve = Spring(0.32, 0.86);
pub const CHANGE_END: Curve = EaseInOut(0.24);
pub const MERGE: Curve = EaseIn(0.2);
pub const GLIDE: Curve = Spring(0.50, 0.86);
// Swift's view-level animation governs opacity independently of the
// controller's short entrance offset and exit slide.
pub const CARD: Curve = Spring(0.50, 0.86);
pub const DISMISS: Curve = Spring(0.50, 0.86);
pub const ENTER_OFFSET: Curve = Spring(0.18, 0.85);
pub const EXIT_OFFSET: Curve = EaseOut(0.18);
pub const CROSSFADE: Curve = EaseInOut(0.16);
pub const READING: Curve = Spring(0.90, 0.90);
pub const RESET: Curve = EaseInOut(0.85);
pub const PRESS: Curve = Spring(0.3, 0.62);
pub const SPIN_SECONDS: f64 = 0.95;
pub const CARD_GRACE: f64 = 0.25;
pub const FOLD_GRACE: f64 = 0.45;
pub const EDGE_FADE: f64 = 0.16;
pub const ARRIVAL: f64 = 0.05;

pub fn stagger(index: usize) -> f64 {
    index.min(4) as f64 * 0.045
}
pub fn gradient_phase(now: f64) -> f64 {
    ((now * 30.).floor() % 90.) * TAU / 90.
}

fn timing(x: f64, a: f64, b: f64) -> f64 {
    // Invert x of the unit Bézier, then read y (controls 0 and 1).
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..20 {
        let t = (lo + hi) * 0.5;
        let u = 1. - t;
        if 3. * t * u * (u * a + t * b) + t * t * t < x {
            lo = t;
        } else {
            hi = t;
        }
    }
    let t = (lo + hi) * 0.5;
    t * t * (3. - 2. * t)
}

#[derive(Clone, Copy, Debug)]
pub struct Motion {
    start: f64,
    from: f64,
    velocity: f64,
    target: f64,
    curve: Curve,
}

impl Motion {
    pub fn at(value: f64) -> Self {
        Self {
            start: 0.,
            from: value,
            velocity: 0.,
            target: value,
            curve: FOLD,
        }
    }
    pub fn target(self) -> f64 {
        self.target
    }
    pub fn value(self, now: f64) -> f64 {
        self.sample(now).0
    }
    pub fn unit(self, now: f64) -> f64 {
        self.value(now).clamp(0., 1.)
    }
    pub fn active(self, now: f64) -> bool {
        self.sample(now).2
    }

    pub fn set(&mut self, now: f64, target: f64, curve: Curve, delay: f64, reduce: bool) {
        if reduce {
            *self = Self::at(target);
            return;
        }
        if self.target == target {
            return;
        }
        let (from, velocity, moving) = self.sample(now);
        *self = Self {
            // A reversed in-flight animation continues immediately from the
            // displayed position and velocity, without a second stagger.
            start: now + if moving { 0. } else { delay },
            from,
            velocity,
            target,
            curve,
        };
    }

    fn sample(self, now: f64) -> (f64, f64, bool) {
        let settled = (self.target, 0., false);
        let diff = self.from - self.target;
        if diff == 0. && self.velocity == 0. {
            return settled;
        }
        let t = now - self.start;
        if t <= 0. {
            return (self.from, self.velocity, true);
        }
        let (duration, a, b) = match self.curve {
            Spring(response, damping) => {
                let w = TAU / response;
                let decay = w * damping;
                let freq = w * (1. - damping * damping).sqrt();
                let (sin, cos) = (freq * t).sin_cos();
                let c = (self.velocity + decay * diff) / freq;
                let amplitude = (-decay * t).exp();
                let delta = amplitude * (diff * cos + c * sin);
                let velocity = freq * amplitude * (c * cos - diff * sin) - decay * delta;
                let threshold = (diff.abs() * 0.0005).max(0.0001);
                return if delta.abs() < threshold && velocity.abs() < threshold * w {
                    settled
                } else {
                    (self.target + delta, velocity, true)
                };
            }
            EaseIn(s) => (s, 0.42, 1.),
            EaseOut(s) => (s, 0., 0.58),
            EaseInOut(s) => (s, 0.42, 0.58),
            Spin => (SPIN_SECONDS, 0.32, 0.14),
        };
        if t >= duration {
            return settled;
        }
        (self.from - diff * timing(t / duration, a, b), 0., true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sixty_and_one_twenty_hz_agree_including_after_interruption() {
        fn run(hz: usize) -> Vec<f64> {
            let mut spring = Motion::at(0.);
            let mut trace = Vec::new();
            for frame in 0..=hz * 2 {
                let t = frame as f64 / hz as f64;
                if frame == 0 || frame == hz / 6 || frame == hz / 3 {
                    let (before, speed, _) = spring.sample(t);
                    spring.set(t, if frame == hz / 6 { 0. } else { 1. }, FOLD, 0., false);
                    assert_eq!(spring.sample(t), (before, speed, true));
                }
                if frame.is_multiple_of(hz / 60) {
                    trace.push(spring.value(t));
                }
            }
            assert!(!spring.active(2.));
            trace
        }
        assert_eq!(run(60), run(120));
        assert_eq!(
            [0, 1, 2, 3, 4, 9].map(stagger),
            [0., 0.045, 0.09, 0.135, 0.18, 0.18]
        );
        let mut fold = Motion::at(0.);
        fold.set(0., 1., FOLD, 0., false);
        assert!(fold.active(0.42));
        assert!(fold.value(0.35) > 1.);
        assert_eq!(fold.value(1.), 1.);
    }

    #[test]
    fn retraction_lands_exactly_at_zero_and_reduce_motion_stops_immediately() {
        let mut v = Motion::at(70.);
        v.set(0., 90., READING, 0., false);
        v.set(0.1, 0., RESET, 0., false);
        let mut previous = v.value(0.1);
        for i in 0..=86 {
            let next = v.value(0.1 + f64::from(i) / 100.);
            assert!(next >= 0. && next <= previous);
            previous = next;
        }
        assert_eq!(previous, 0.);
        v.set(1., 90., READING, 0., false);
        v.set(1.1, 90., READING, 0., true);
        assert!(!v.active(1.1));
        assert_eq!(v.value(1.1), 90.);
        let mut spin = Motion::at(0.);
        spin.set(0., 360., Spin, 0., false);
        assert!(spin.value(0.475) > 180.);
        assert!(!spin.active(0.95));
        assert_eq!(gradient_phase(0.), gradient_phase(3.));
        assert_eq!(gradient_phase(0.), gradient_phase(0.03));
    }
}

#[cfg(test)]
mod replay {
    use super::*;

    #[test]
    fn tooltip_alpha_tracks_swift_insertion_and_dismissal() {
        // macOS-recheck/motion/samples.csv, C/F, relative to each signal.
        for (start, curve, samples) in [
            (
                0.,
                CARD,
                [
                    (43.6, 0.078),
                    (90.1, 0.314),
                    (130.1, 0.510),
                    (170.1, 0.675),
                    (230.1, 0.843),
                ],
            ),
            (
                1.,
                DISMISS,
                [
                    (50.1, 0.867),
                    (81.0, 0.718),
                    (123.6, 0.502),
                    (170.1, 0.314),
                    (222.0, 0.165),
                ],
            ),
        ] {
            let mut motion = Motion::at(start);
            motion.set(0., 1. - start, curve, 0., false);
            for (ms, expected) in samples {
                let alpha = motion.unit(ms / 1000.);
                assert!(
                    (alpha - expected).abs() <= 0.08,
                    "{curve:?} at {ms}ms, {alpha} vs {expected}"
                );
            }
        }
    }
}
