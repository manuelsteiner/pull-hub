//! Touch gestures from raw samples (prototype `pointerdown/move/up`).
//! Pure: the touch driver feeds `Some((x, y))` while a finger is down and
//! `None` when it lifts; the view decides what a drag means on each screen.

/// Distance (display px) before a press becomes a drag (prototype: 6 px).
pub const CAPTURE_PX: i32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// Finger down at (x, y).
    Down { x: i32, y: i32 },
    /// Moved past the capture distance; offset from the press point.
    Drag { dx: i32, dy: i32 },
    /// Finger up after a drag.
    Release { dx: i32, dy: i32 },
    /// Finger up without a drag.
    Tap { x: i32, y: i32 },
}

#[derive(Debug, Default)]
pub struct Gestures {
    start: Option<(i32, i32)>,
    last: (i32, i32),
    dragging: bool,
}

impl Gestures {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one sample; returns what happened (at most one event).
    pub fn sample(&mut self, p: Option<(i32, i32)>) -> Option<Touch> {
        match (self.start, p) {
            (None, Some((x, y))) => {
                self.start = Some((x, y));
                self.last = (x, y);
                self.dragging = false;
                Some(Touch::Down { x, y })
            }
            (Some((sx, sy)), Some((x, y))) => {
                self.last = (x, y);
                let (dx, dy) = (x - sx, y - sy);
                if !self.dragging && (dx.abs() >= CAPTURE_PX || dy.abs() >= CAPTURE_PX) {
                    self.dragging = true;
                }
                self.dragging.then_some(Touch::Drag { dx, dy })
            }
            (Some((sx, sy)), None) => {
                self.start = None;
                let (x, y) = self.last;
                Some(if self.dragging { Touch::Release { dx: x - sx, dy: y - sy } } else { Touch::Tap { x: sx, y: sy } })
            }
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_moves_are_a_tap() {
        let mut g = Gestures::new();
        assert_eq!(g.sample(Some((100, 200))), Some(Touch::Down { x: 100, y: 200 }));
        assert_eq!(g.sample(Some((104, 203))), None);
        assert_eq!(g.sample(None), Some(Touch::Tap { x: 100, y: 200 }));
        assert_eq!(g.sample(None), None);
    }

    #[test]
    fn drag_then_release() {
        let mut g = Gestures::new();
        g.sample(Some((200, 200)));
        assert_eq!(g.sample(Some((180, 202))), Some(Touch::Drag { dx: -20, dy: 2 }));
        // Once dragging, every move reports, even back near the start.
        assert_eq!(g.sample(Some((198, 200))), Some(Touch::Drag { dx: -2, dy: 0 }));
        assert_eq!(g.sample(Some((120, 210))), Some(Touch::Drag { dx: -80, dy: 10 }));
        assert_eq!(g.sample(None), Some(Touch::Release { dx: -80, dy: 10 }));
    }
}
