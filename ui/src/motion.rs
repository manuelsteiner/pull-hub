//! Timing curves and tweens, matching CSS semantics so the prototype's
//! `transition` and `@keyframes` values can be copied 1:1.
//! Pure Rust: no LVGL, unit-tested on the host.

/// CSS `cubic-bezier(x1, y1, x2, y2)`. Same solver as browsers (WebKit's
/// UnitBezier): Newton iterations on x(t), bisection as fallback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicBezier {
    cx: f32,
    bx: f32,
    ax: f32,
    cy: f32,
    by: f32,
    ay: f32,
}

impl CubicBezier {
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        let cx = 3.0 * x1;
        let bx = 3.0 * (x2 - x1) - cx;
        let ax = 1.0 - cx - bx;
        let cy = 3.0 * y1;
        let by = 3.0 * (y2 - y1) - cy;
        let ay = 1.0 - cy - by;
        Self { cx, bx, ax, cy, by, ay }
    }

    fn x(&self, t: f32) -> f32 {
        ((self.ax * t + self.bx) * t + self.cx) * t
    }

    fn y(&self, t: f32) -> f32 {
        ((self.ay * t + self.by) * t + self.cy) * t
    }

    fn dx(&self, t: f32) -> f32 {
        (3.0 * self.ax * t + 2.0 * self.bx) * t + self.cx
    }

    fn solve_t(&self, x: f32) -> f32 {
        let mut t = x;
        for _ in 0..8 {
            let err = self.x(t) - x;
            if err.abs() < 1e-5 {
                return t;
            }
            let d = self.dx(t);
            if d.abs() < 1e-6 {
                break;
            }
            t -= err / d;
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        t = x;
        for _ in 0..32 {
            let v = self.x(t);
            if (v - x).abs() < 1e-5 {
                break;
            }
            if v < x {
                lo = t;
            } else {
                hi = t;
            }
            t = (lo + hi) / 2.0;
        }
        t
    }

    /// Eased progress for linear progress `p` in 0..=1 (may overshoot 0..1).
    pub fn ease(&self, p: f32) -> f32 {
        if p <= 0.0 {
            0.0
        } else if p >= 1.0 {
            1.0
        } else {
            self.y(self.solve_t(p))
        }
    }
}

/// The curves used by the prototype.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ease {
    Linear,
    /// CSS `ease`
    Ease,
    /// CSS `ease-in`
    EaseIn,
    /// CSS `ease-in-out`
    EaseInOut,
    /// Spec "ease-out (standard)": cubic-bezier(.2, .8, .2, 1)
    Out,
    /// Spec "overshoot": cubic-bezier(.3, 1.4, .5, 1)
    Overshoot,
    /// 1 - (1 - p)^3, used by the target-weight count (JS in the prototype).
    OutCubic,
}

const EASE: CubicBezier = CubicBezier::new(0.25, 0.1, 0.25, 1.0);
const EASE_IN: CubicBezier = CubicBezier::new(0.42, 0.0, 1.0, 1.0);
const EASE_IN_OUT: CubicBezier = CubicBezier::new(0.42, 0.0, 0.58, 1.0);
const OUT: CubicBezier = CubicBezier::new(0.2, 0.8, 0.2, 1.0);
const OVERSHOOT: CubicBezier = CubicBezier::new(0.3, 1.4, 0.5, 1.0);

impl Ease {
    pub fn apply(self, p: f32) -> f32 {
        let p = p.clamp(0.0, 1.0);
        match self {
            Ease::Linear => p,
            Ease::Ease => EASE.ease(p),
            Ease::EaseIn => EASE_IN.ease(p),
            Ease::EaseInOut => EASE_IN_OUT.ease(p),
            Ease::Out => OUT.ease(p),
            Ease::Overshoot => OVERSHOOT.ease(p),
            Ease::OutCubic => 1.0 - (1.0 - p).powi(3),
        }
    }
}

/// A transition from `from` to `to`: like CSS `transition: <dur> <ease> <delay>`
/// or `animation: ... forwards` with two keyframes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tween {
    pub start_ms: u32,
    pub dur_ms: u32,
    pub from: f32,
    pub to: f32,
    pub ease: Ease,
}

impl Tween {
    /// Constant value (no motion).
    pub const fn hold(v: f32) -> Self {
        Self { start_ms: 0, dur_ms: 0, from: v, to: v, ease: Ease::Linear }
    }

    pub const fn new(start_ms: u32, dur_ms: u32, from: f32, to: f32, ease: Ease) -> Self {
        Self { start_ms, dur_ms, from, to, ease }
    }

    /// Value at absolute time `now_ms`. Before the start: `from`, after: `to`.
    pub fn at(&self, now_ms: u32) -> f32 {
        // A zero-length tween is an instant change: the target from its start on.
        if self.dur_ms == 0 {
            return if now_ms >= self.start_ms { self.to } else { self.from };
        }
        if now_ms <= self.start_ms {
            return self.from;
        }
        if now_ms >= self.start_ms + self.dur_ms {
            return self.to;
        }
        let p = (now_ms - self.start_ms) as f32 / self.dur_ms as f32;
        self.from + (self.to - self.from) * self.ease.apply(p)
    }

    pub fn end_ms(&self) -> u32 {
        self.start_ms + self.dur_ms
    }

    /// Retarget from the current value (like a CSS transition interrupted mid-way).
    pub fn retarget(&self, now_ms: u32, to: f32, dur_ms: u32, ease: Ease) -> Self {
        Self { start_ms: now_ms, dur_ms, from: self.at(now_ms), to, ease }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 2e-3
    }

    #[test]
    fn endpoints() {
        for e in [Ease::Linear, Ease::Ease, Ease::Out, Ease::Overshoot, Ease::OutCubic] {
            assert_eq!(e.apply(0.0), 0.0);
            assert_eq!(e.apply(1.0), 1.0);
        }
    }

    #[test]
    fn css_ease_reference_values() {
        // Browser reference: cubic-bezier(.25,.1,.25,1) at x=.5 is ~0.8024.
        assert!(close(Ease::Ease.apply(0.5), 0.8024), "{}", Ease::Ease.apply(0.5));
        // ease-in-out is symmetric.
        assert!(close(Ease::EaseInOut.apply(0.5), 0.5));
    }

    #[test]
    fn overshoot_goes_past_one() {
        let peak = (1..100).map(|i| Ease::Overshoot.apply(i as f32 / 100.0)).fold(0.0, f32::max);
        assert!(peak > 1.05 && peak < 1.2, "peak {peak}");
    }

    #[test]
    fn tween_holds_before_and_after() {
        let t = Tween::new(100, 200, 0.0, 10.0, Ease::Linear);
        assert_eq!(t.at(0), 0.0);
        assert_eq!(t.at(200), 5.0);
        assert_eq!(t.at(1000), 10.0);
    }

    #[test]
    fn instant_change_applies_at_its_start() {
        let t = Tween::new(100, 0, 0.0, 1.0, Ease::Ease);
        assert_eq!(t.at(99), 0.0);
        assert_eq!(t.at(100), 1.0);
        let r = Tween::hold(4.0).retarget(500, 6.0, 0, Ease::Ease);
        assert_eq!(r.at(500), 6.0);
    }

    #[test]
    fn retarget_starts_from_current_value() {
        let t = Tween::new(0, 100, 0.0, 10.0, Ease::Linear);
        let r = t.retarget(50, 0.0, 100, Ease::Linear);
        assert_eq!(r.at(50), 5.0);
        assert_eq!(r.at(150), 0.0);
    }
}
