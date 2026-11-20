//! Brew valve detection from the reed switch.
//!
//! The brew solenoid runs on AC, so its field (and the reed switch) pulses at
//! 100 Hz while the valve is open. The valve counts as open while pulses keep
//! arriving and as closed once none has come for `close_gap_ms` (30 to 50 ms).
//! A single stray pulse does not open it: `open_pulses` pulses, each within the
//! gap of the previous one, are needed.
//!
//! Times are monotonic milliseconds. The firmware calls [`ReedDetector::pulse`]
//! from the GPIO edge (via a queue) and [`ReedDetector::poll`] regularly
//! (every 10 ms is plenty) to notice the end of a shot.

/// Monotonic time in milliseconds.
pub type Ms = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReedConfig {
    /// No pulse for this long means the valve closed (spec: 30 to 50 ms).
    pub close_gap_ms: Ms,
    /// Consecutive pulses needed before the valve counts as open.
    pub open_pulses: u8,
    /// Shots shorter than this are flushes and not logged (spec: 8 s).
    pub flush_below_ms: Ms,
    /// Edges closer than this to the last counted pulse are contact bounce
    /// (pulses at 100 Hz are 10 ms apart).
    pub min_pulse_gap_ms: Ms,
}

impl Default for ReedConfig {
    fn default() -> Self {
        Self { close_gap_ms: 40, open_pulses: 3, flush_below_ms: 8_000, min_pulse_gap_ms: 4 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValveEvent {
    /// The valve opened; `at` is the time of the first pulse.
    Opened { at: Ms },
    /// The valve closed; `at` is the time of the last pulse.
    Closed { opened_at: Ms, at: Ms, kind: ShotKind },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotKind {
    Flush,
    Shot,
}

impl ValveEvent {
    /// Duration of a closed valve event.
    pub fn duration_ms(&self) -> Option<Ms> {
        match *self {
            ValveEvent::Closed { opened_at, at, .. } => Some(at - opened_at),
            ValveEvent::Opened { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Closed,
    /// Pulses seen, not enough yet.
    Arming { first: Ms, last: Ms, count: u8 },
    Open { since: Ms, last: Ms },
}

#[derive(Debug, Clone)]
pub struct ReedDetector {
    cfg: ReedConfig,
    state: State,
}

impl ReedDetector {
    pub fn new(cfg: ReedConfig) -> Self {
        Self { cfg, state: State::Closed }
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open { .. })
    }

    /// A pulse (one closing edge of the reed switch) at `t`.
    pub fn pulse(&mut self, t: Ms) -> Option<ValveEvent> {
        let last = match self.state {
            State::Closed => None,
            State::Arming { last, .. } | State::Open { last, .. } => Some(last),
        };
        if last.is_some_and(|l| t.saturating_sub(l) < self.cfg.min_pulse_gap_ms) {
            return None; // bounce
        }
        // A pulse that arrives after the gap first ends whatever was going on.
        let ended = self.poll(t);
        let gap = self.cfg.close_gap_ms;
        self.state = match self.state {
            State::Closed => State::Arming { first: t, last: t, count: 1 },
            State::Arming { first, last, count } if t.saturating_sub(last) < gap => {
                State::Arming { first, last: t, count: count + 1 }
            }
            State::Arming { .. } => State::Arming { first: t, last: t, count: 1 },
            State::Open { since, .. } => State::Open { since, last: t },
        };
        if let State::Arming { first, last, count } = self.state {
            if count >= self.cfg.open_pulses {
                self.state = State::Open { since: first, last };
                // At most one event per call: a close and an open in the same
                // pulse would need a 40 ms gap and 3 pulses at once.
                return ended.or(Some(ValveEvent::Opened { at: first }));
            }
        }
        ended
    }

    /// Check for the end of pulses at time `now`.
    pub fn poll(&mut self, now: Ms) -> Option<ValveEvent> {
        let gap = self.cfg.close_gap_ms;
        match self.state {
            State::Open { since, last } if now.saturating_sub(last) >= gap => {
                self.state = State::Closed;
                let kind = if last - since < self.cfg.flush_below_ms { ShotKind::Flush } else { ShotKind::Shot };
                Some(ValveEvent::Closed { opened_at: since, at: last, kind })
            }
            State::Arming { last, .. } if now.saturating_sub(last) >= gap => {
                // Stray pulses that never reached `open_pulses`.
                self.state = State::Closed;
                None
            }
            _ => None,
        }
    }

    /// Start in the open state (woke from deep sleep on the reed switch: the
    /// wake-up itself was the first pulse, at `t`).
    pub fn assume_open(&mut self, t: Ms) {
        self.state = State::Open { since: t, last: t };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feed 100 Hz pulses from `start` for `dur` ms, polling every ms.
    /// Returns all events with the time they happened.
    fn run(d: &mut ReedDetector, start: Ms, dur: Ms, period: Ms, until: Ms) -> Vec<(Ms, ValveEvent)> {
        let mut out = Vec::new();
        for t in start..until {
            let ev = if t >= start && t < start + dur && (t - start).is_multiple_of(period) { d.pulse(t) } else { d.poll(t) };
            if let Some(e) = ev {
                out.push((t, e));
            }
        }
        out
    }

    #[test]
    fn a_shot_opens_and_closes() {
        let mut d = ReedDetector::new(ReedConfig::default());
        let ev = run(&mut d, 1000, 28_000, 10, 30_000);
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert_eq!(ev[0], (1020, ValveEvent::Opened { at: 1000 }));
        let (t, closed) = ev[1];
        // Last pulse at 1000 + 27_990, noticed 40 ms later.
        assert_eq!(closed, ValveEvent::Closed { opened_at: 1000, at: 28_990, kind: ShotKind::Shot });
        assert_eq!(t, 28_990 + 40);
        assert_eq!(closed.duration_ms(), Some(27_990));
    }

    #[test]
    fn under_8_s_is_a_flush() {
        let mut d = ReedDetector::new(ReedConfig::default());
        let ev = run(&mut d, 0, 5_000, 10, 6_000);
        assert!(matches!(ev.last(), Some((_, ValveEvent::Closed { kind: ShotKind::Flush, .. }))));
    }

    #[test]
    fn exactly_8_s_is_a_shot() {
        let mut d = ReedDetector::new(ReedConfig::default());
        // Pulses at 0, 10, ..., 8000: last - first = 8000.
        let ev = run(&mut d, 0, 8_001, 10, 9_000);
        assert!(matches!(ev.last(), Some((_, ValveEvent::Closed { kind: ShotKind::Shot, .. }))), "{ev:?}");
    }

    #[test]
    fn stray_pulses_do_not_open() {
        let mut d = ReedDetector::new(ReedConfig::default());
        assert_eq!(d.pulse(0), None);
        assert_eq!(d.pulse(10), None); // two pulses, three needed
        assert_eq!(d.poll(60), None);
        assert!(!d.is_open());
        // Isolated pulses 100 ms apart never open it.
        for t in (200..2000).step_by(100) {
            assert_eq!(d.pulse(t), None);
        }
        assert!(!d.is_open());
    }

    #[test]
    fn jitter_within_the_gap_keeps_it_open() {
        let mut d = ReedDetector::new(ReedConfig::default());
        let mut t = 0;
        let mut events = Vec::new();
        // Gaps of 10, 25, 35 ms (missed edges) keep the valve open.
        for gap in [10, 10, 10, 25, 35, 10, 39, 10].iter().cycle().take(400) {
            if let Some(e) = d.pulse(t) {
                events.push(e);
            }
            for s in 1..*gap {
                assert_eq!(d.poll(t + s), None, "closed early at {}", t + s);
            }
            t += gap;
        }
        assert_eq!(events, vec![ValveEvent::Opened { at: 0 }]);
        assert!(d.is_open());
    }

    #[test]
    fn two_shots_back_to_back() {
        let mut d = ReedDetector::new(ReedConfig::default());
        let mut ev = run(&mut d, 0, 3_000, 10, 3_100);
        ev.extend(run(&mut d, 3_100, 25_000, 10, 30_000));
        let kinds: Vec<_> = ev.iter().map(|(_, e)| *e).collect();
        assert!(matches!(kinds[..], [
            ValveEvent::Opened { at: 0 },
            ValveEvent::Closed { kind: ShotKind::Flush, .. },
            ValveEvent::Opened { at: 3_100 },
            ValveEvent::Closed { kind: ShotKind::Shot, .. },
        ]), "{kinds:?}");
    }

    #[test]
    fn close_and_reopen_in_one_pulse_call() {
        // A long silence, then a burst: the first pulse after the gap reports
        // the close; the burst opens again on its third pulse.
        let mut d = ReedDetector::new(ReedConfig::default());
        for t in (0..10_000).step_by(10) {
            d.pulse(t);
        }
        let e = d.pulse(20_000);
        assert!(matches!(e, Some(ValveEvent::Closed { at: 9_990, .. })), "{e:?}");
        assert_eq!(d.pulse(20_010), None);
        assert_eq!(d.pulse(20_020), Some(ValveEvent::Opened { at: 20_000 }));
    }

    #[test]
    fn contact_bounce_is_one_pulse() {
        let mut d = ReedDetector::new(ReedConfig::default());
        // One physical closing with three bounces, then nothing: no shot.
        for t in [100, 101, 102, 103] {
            assert_eq!(d.pulse(t), None);
        }
        assert_eq!(d.poll(200), None);
        assert!(!d.is_open());
        // Bouncy 100 Hz pulses still open the valve on the third real pulse.
        let mut ev = Vec::new();
        for k in 0..5u64 {
            for b in 0..3 {
                ev.extend(d.pulse(1000 + k * 10 + b));
            }
        }
        assert_eq!(ev, vec![ValveEvent::Opened { at: 1000 }]);
    }

    #[test]
    fn woken_by_the_reed_switch() {
        let mut d = ReedDetector::new(ReedConfig::default());
        d.assume_open(500);
        assert!(d.is_open());
        let ev = run(&mut d, 520, 20_000, 10, 21_000);
        assert!(matches!(ev[..], [(_, ValveEvent::Closed { opened_at: 500, kind: ShotKind::Shot, .. })]), "{ev:?}");
    }
}
