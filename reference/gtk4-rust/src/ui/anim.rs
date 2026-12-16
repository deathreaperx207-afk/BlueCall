//! Spring and easing helpers for the floating controller.
//!
//! Animations are driven by GTK frame ticks and never block: call actions are
//! dispatched immediately and only the visual state follows the spring.

use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

/// A damped spring towards a target value.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f64,
    pub target: f64,
    velocity: f64,
    stiffness: f64,
    damping: f64,
}

impl Spring {
    /// A slightly under-damped spring: quick, with a soft settle.
    pub fn snappy(initial: f64) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            stiffness: 320.0,
            damping: 26.0,
        }
    }

    pub fn set_target(&mut self, target: f64) {
        self.target = target;
    }

    /// Jumps to `value`, which also becomes the target.
    pub fn jump_to(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Jumps straight to the target (reduced motion).
    pub fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    /// Advances the spring by `dt` seconds. Returns `true` while moving.
    pub fn step(&mut self, dt: f64) -> bool {
        let dt = dt.clamp(0.0, 0.05);
        // Semi-implicit Euler: stable for the stiffness used here.
        let force = -self.stiffness * (self.value - self.target) - self.damping * self.velocity;
        self.velocity += force * dt;
        self.value += self.velocity * dt;
        let settled = (self.value - self.target).abs() < 0.0015 && self.velocity.abs() < 0.01;
        if settled {
            self.value = self.target;
            self.velocity = 0.0;
        }
        !settled
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < 0.0015 && self.velocity.abs() < 0.01
    }
}

/// Standard easing curve (smooth start and end).
pub fn ease_in_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    0.5 - 0.5 * (PI * t).cos()
}

/// Linear interpolation.
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// A one-shot timed tween driven by frame ticks.
#[derive(Clone, Debug)]
pub struct Tween {
    pub value: f64,
    from: f64,
    to: f64,
    elapsed: f64,
    duration: f64,
    done: bool,
}

impl Tween {
    pub fn new(from: f64, to: f64, duration: Duration) -> Self {
        Self {
            value: from,
            from,
            to,
            elapsed: 0.0,
            duration: duration.as_secs_f64().max(1e-3),
            done: false,
        }
    }

    pub fn step(&mut self, dt: f64) -> bool {
        if self.done {
            return false;
        }
        self.elapsed += dt;
        let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
        self.value = lerp(self.from, self.to, ease_in_out(t));
        if t >= 1.0 {
            self.done = true;
        }
        !self.done
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn finish(&mut self) {
        self.value = self.to;
        self.done = true;
    }
}

/// Monotonic frame clock shared by the animations of one widget.
#[derive(Clone)]
pub struct FrameClock {
    last: Rc<Cell<Option<std::time::Instant>>>,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self {
            last: Rc::new(Cell::new(None)),
        }
    }
}

impl FrameClock {
    /// Seconds since the previous call, clamped to a sane range.
    pub fn tick(&self) -> f64 {
        let now = std::time::Instant::now();
        let dt = self
            .last
            .get()
            .map(|last| now.duration_since(last).as_secs_f64())
            .unwrap_or(1.0 / 60.0);
        self.last.set(Some(now));
        dt.clamp(0.0, 0.05)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_to_its_target() {
        let mut s = Spring::snappy(0.0);
        s.set_target(1.0);
        let mut frames = 0;
        while s.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 600, "spring did not settle");
        }
        assert_eq!(s.value, 1.0);
        assert!(s.is_settled());
        // Roughly 250–450 ms, the specified expansion time.
        assert!(frames > 8 && frames < 40, "{frames} frames");
    }

    #[test]
    fn spring_overshoots_only_slightly() {
        let mut s = Spring::snappy(0.0);
        s.set_target(1.0);
        let mut peak: f64 = 0.0;
        for _ in 0..120 {
            s.step(1.0 / 60.0);
            peak = peak.max(s.value);
        }
        assert!(peak > 1.0, "a soft bounce is expected");
        assert!(peak < 1.12, "the bounce must stay subtle: {peak}");
    }

    #[test]
    fn spring_is_stable_with_large_time_steps() {
        let mut s = Spring::snappy(0.0);
        s.set_target(1.0);
        for _ in 0..400 {
            s.step(0.05);
            assert!(s.value.is_finite());
            assert!(s.value.abs() < 3.0);
        }
        assert!((s.value - 1.0).abs() < 0.01);
    }

    #[test]
    fn snap_and_settle() {
        let mut s = Spring::snappy(0.0);
        s.jump_to(3.0);
        assert_eq!((s.value, s.target), (3.0, 3.0));
        assert!(s.is_settled());
        s.set_target(5.0);
        s.snap();
        assert_eq!(s.value, 5.0);
        assert!(s.is_settled());
        assert!(!s.step(1.0 / 60.0));
    }

    #[test]
    fn tween_runs_for_its_duration_and_ends_exactly() {
        let mut t = Tween::new(0.0, 1.0, Duration::from_millis(250));
        let mut frames = 0;
        while t.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(t.value, 1.0);
        assert!(t.is_done());
        assert!(!t.step(1.0 / 60.0));

        let mut t = Tween::new(2.0, 0.0, Duration::from_millis(100));
        t.finish();
        assert_eq!(t.value, 0.0);
    }

    #[test]
    fn easing_is_monotonic_and_bounded() {
        let mut last = -1.0;
        for i in 0..=100 {
            let v = ease_in_out(i as f64 / 100.0);
            assert!((0.0..=1.0).contains(&v));
            assert!(v >= last);
            last = v;
        }
        assert_eq!(ease_in_out(0.0), 0.0);
        assert_eq!(ease_in_out(1.0), 1.0);
        assert_eq!(lerp(10.0, 20.0, 0.5), 15.0);
    }
}
