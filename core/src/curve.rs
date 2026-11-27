//! The weight curve of a shot, from the ShotStopper's FF1A samples
//! (`seq` u16, `t` 0.1 s, `w` 0.1 g signed; one per scale reading, ~10 Hz).
//!
//! The ShotStopper numbers its samples from 0 at every shot, so a new shot
//! shows as `seq` going back to 0 (or down). The first samples can still carry
//! the cup's weight from before the tare: those are dropped until the weight
//! first sits near zero. `total` counts the samples that existed from that point
//! (by `seq`), so `total - samples.len()` were lost over Bluetooth.

/// Weight counted as "near zero" for the tare (tenths of a gram).
const TARE_DG: i16 = 5;
/// After this many samples a non-zero weight is the coffee, not the cup (the
/// hub connected mid-shot): stop waiting for the tare.
const TARE_WINDOW: u16 = 5;
/// At most this many samples per shot (300 s at 10 Hz).
pub const MAX_SAMPLES: usize = 3000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveData {
    /// `(t in 0.1 s, w in 0.1 g)`, in arrival order.
    pub samples: Vec<(u16, i16)>,
    /// Samples the ShotStopper produced from the first kept one on.
    pub total: u16,
}

#[derive(Debug, Clone, Default)]
pub struct Curve {
    samples: Vec<(u16, i16)>,
    last_seq: Option<u16>,
    /// `seq` of the first kept sample, once the tare is past.
    first_seq: Option<u16>,
}

impl Curve {
    pub fn new() -> Curve {
        Curve::default()
    }

    /// One FF1A notification.
    pub fn push(&mut self, seq: u16, t: u16, w: i16) {
        match self.last_seq {
            Some(l) if seq == l => return, // the same sample again
            // `seq` went back: a new shot on the ShotStopper, start over.
            Some(l) if seq < l => *self = Curve::default(),
            _ => {}
        }
        self.last_seq = Some(seq);
        if self.first_seq.is_none() {
            if w.abs() > TARE_DG && seq < TARE_WINDOW {
                return; // still the cup from before the tare
            }
            self.first_seq = Some(seq);
        }
        if self.samples.len() < MAX_SAMPLES {
            self.samples.push((t, w));
        }
    }

    /// The finished curve (`None` if nothing was kept); starts over.
    pub fn take(&mut self) -> Option<CurveData> {
        let c = std::mem::take(self);
        let (Some(first), Some(last)) = (c.first_seq, c.last_seq) else { return None };
        if c.samples.is_empty() {
            return None;
        }
        let total = (last - first).saturating_add(1).max(c.samples.len() as u16);
        Some(CurveData { samples: c.samples, total })
    }

    pub fn clear(&mut self) {
        *self = Curve::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_the_pre_tare_samples_and_counts_losses() {
        let mut c = Curve::new();
        c.push(0, 0, 3260); // the cup, before the tare
        c.push(1, 1, 0);
        c.push(2, 2, 1);
        // 3 lost
        c.push(4, 4, 5);
        let d = c.take().unwrap();
        assert_eq!(d.samples, vec![(1, 0), (2, 1), (4, 5)]);
        assert_eq!(d.total, 4);
        assert!(c.take().is_none(), "take starts over");
    }

    #[test]
    fn a_new_shot_starts_over() {
        let mut c = Curve::new();
        for s in 0..10 {
            c.push(s, s, 0);
        }
        c.push(0, 0, 0);
        c.push(1, 1, 2);
        let d = c.take().unwrap();
        assert_eq!(d.samples, vec![(0, 0), (1, 2)]);
        assert_eq!(d.total, 2);
    }

    #[test]
    fn joining_mid_shot_keeps_the_coffee() {
        let mut c = Curve::new();
        c.push(120, 120, 180); // 18 g already in the cup
        c.push(121, 121, 184);
        let d = c.take().unwrap();
        assert_eq!(d.samples.len(), 2);
        assert_eq!(d.total, 2);
    }

    #[test]
    fn never_tared_gives_no_curve() {
        let mut c = Curve::new();
        c.push(0, 0, 3260);
        c.push(1, 1, 3260);
        assert!(c.take().is_none());
    }
}
