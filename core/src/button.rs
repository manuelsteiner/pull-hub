//! A push button sampled while awake (BOOT): a short press when let go
//! before `long_ms`, a long press as soon as it has been held that long
//! (like the PMU's PWR key). A press already down at start-up (the one that
//! woke the hub) counts only after it was let go.

use crate::reed::Ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Short,
    Long,
}

#[derive(Debug, Clone)]
pub struct Button {
    long_ms: Ms,
    /// When the current press started; `None` when up or already reported.
    down_since: Option<Ms>,
    /// Down, and not to be reported (held from start-up, or long already sent).
    ignore: bool,
}

impl Button {
    /// `down`: the button's state at start-up.
    pub fn new(long_ms: Ms, down: bool) -> Button {
        Button { long_ms, down_since: None, ignore: down }
    }

    /// One sample at `now`.
    pub fn sample(&mut self, now: Ms, down: bool) -> Option<Press> {
        if !down {
            self.ignore = false;
            return self.down_since.take().map(|_| Press::Short);
        }
        if self.ignore {
            return None;
        }
        let since = *self.down_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.long_ms {
            self.down_since = None;
            self.ignore = true;
            return Some(Press::Long);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(b: &mut Button, from: Ms, to: Ms, down: bool) -> Vec<(Ms, Press)> {
        (from..to).step_by(50).filter_map(|t| b.sample(t, down).map(|p| (t, p))).collect()
    }

    #[test]
    fn short_on_release_long_while_held() {
        let mut b = Button::new(1500, false);
        assert!(run(&mut b, 0, 1000, true).is_empty());
        assert_eq!(run(&mut b, 1000, 1100, false), vec![(1000, Press::Short)]);
        // Held: long at 1.5 s, nothing more until let go, nothing on release.
        assert_eq!(run(&mut b, 2000, 6000, true), vec![(3500, Press::Long)]);
        assert!(run(&mut b, 6000, 6500, false).is_empty());
    }

    #[test]
    fn the_press_that_woke_the_hub_does_not_count() {
        let mut b = Button::new(1500, true);
        assert!(run(&mut b, 0, 3000, true).is_empty());
        assert!(run(&mut b, 3000, 3100, false).is_empty());
        assert_eq!(run(&mut b, 4000, 4200, true), vec![]);
        assert_eq!(run(&mut b, 4200, 4300, false), vec![(4200, Press::Short)]);
    }
}
