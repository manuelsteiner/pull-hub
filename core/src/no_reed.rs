//! TEMPORARY stand-in for the reed switch, until it is fitted (BOARD-TODO
//! "Remove the no-reed fallback"): the ShotStopper's status takes the place
//! of the brew valve, so shots can be tested without the reed.
//!
//! - status 1 (brewing): the valve opened. Feed this *before* the status, so
//!   the hub is in the shot when "brewing" arrives.
//! - status 3, 4 or 0, or the ShotStopper gone: the valve closed. Feed this
//!   *after* the status, so the shot counts as stopped by the ShotStopper.
//!
//! What it cannot do (why the reed switch stays the real source): it sees
//! nothing while the ShotStopper or its scale is off (the ShotStopper only
//! tracks paddle runs with the scale connected), it cannot wake the hub on a
//! paddle pull, and it cannot tell whether water flows (a hub-started shot on
//! a machine in standby looks like a running shot).

use crate::hub::StopperStatus;
use crate::reed::{Ms, ShotKind, ValveEvent};

#[derive(Debug, Clone)]
pub struct NoReed {
    /// Shorter runs are flushes (as `ReedConfig::flush_below_ms`).
    flush_below_ms: Ms,
    open_since: Option<Ms>,
}

impl NoReed {
    pub fn new(flush_below_ms: Ms) -> NoReed {
        NoReed { flush_below_ms, open_since: None }
    }

    /// A ShotStopper status at `now`: the valve event it stands for, if any.
    pub fn status(&mut self, now: Ms, s: StopperStatus) -> Option<ValveEvent> {
        match s {
            StopperStatus::Brewing if self.open_since.is_none() => {
                self.open_since = Some(now);
                Some(ValveEvent::Opened { at: now })
            }
            StopperStatus::Stopped | StopperStatus::Completed | StopperStatus::Idle => self.close(now),
            _ => None,
        }
    }

    /// The ShotStopper disconnected: a run in progress ends here.
    pub fn lost(&mut self, now: Ms) -> Option<ValveEvent> {
        self.close(now)
    }

    fn close(&mut self, now: Ms) -> Option<ValveEvent> {
        let opened_at = self.open_since.take()?;
        let kind = if now - opened_at < self.flush_below_ms { ShotKind::Flush } else { ShotKind::Shot };
        Some(ValveEvent::Closed { opened_at, at: now, kind })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StopperStatus::*;

    #[test]
    fn a_shot_opens_on_brewing_and_closes_on_stopped() {
        let mut n = NoReed::new(8_000);
        assert_eq!(n.status(1_000, Brewing), Some(ValveEvent::Opened { at: 1_000 }));
        assert_eq!(n.status(4_000, Latched), None);
        assert_eq!(n.status(29_600, Stopped), Some(ValveEvent::Closed { opened_at: 1_000, at: 29_600, kind: ShotKind::Shot }));
        // Completed (the yield, 3 s later) closes nothing more.
        assert_eq!(n.status(32_600, Completed), None);
    }

    #[test]
    fn a_short_run_is_a_flush() {
        let mut n = NoReed::new(8_000);
        n.status(0, Brewing);
        assert_eq!(n.status(2_500, Stopped), Some(ValveEvent::Closed { opened_at: 0, at: 2_500, kind: ShotKind::Flush }));
    }

    #[test]
    fn brewing_twice_opens_once_and_a_lost_link_closes() {
        let mut n = NoReed::new(8_000);
        assert!(n.status(0, Brewing).is_some());
        assert_eq!(n.status(100, Brewing), None);
        assert!(matches!(n.lost(20_000), Some(ValveEvent::Closed { kind: ShotKind::Shot, .. })));
        assert_eq!(n.lost(21_000), None);
    }
}
