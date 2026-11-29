//! The weight curve of a shot, from the ShotStopper's FF1A samples
//! (`seq` u16, `t` 0.1 s, `w` 0.1 g signed; one per scale reading, ~10 Hz).
//!
//! The ShotStopper numbers its samples from 0 at every shot, so a new shot
//! shows as `seq` going back to 0 (or down). The first samples can still carry
//! the cup's weight from before the tare: those are dropped until the weight
//! first sits near zero. `total` counts the samples that existed from that point
//! (by `seq`), so `total - samples.len()` were lost over Bluetooth.
//!
//! The done screen draws the curve so far as a trendline ([`Curve::view`]):
//! weight and flow at evenly spaced times, or nothing when too much is missing.

use crate::ui::PullCurve;

/// Weight counted as "near zero" for the tare (tenths of a gram).
const TARE_DG: i16 = 5;
/// After this many samples a non-zero weight is the coffee, not the cup (the
/// hub connected mid-shot): stop waiting for the tare.
const TARE_WINDOW: u16 = 5;
/// At most this many samples per shot (300 s at 10 Hz).
pub const MAX_SAMPLES: usize = 3000;

/// Points of the done screen's trendline.
pub const VIEW_POINTS: usize = 80;
/// The trendline is left out when Bluetooth lost more than this share of the
/// samples (percent), ...
const VIEW_MAX_LOST_PCT: u32 = 20;
/// ... when two samples are further apart than this (0.1 s), ...
const VIEW_MAX_GAP: u16 = 10;
/// ... or when the samples start later or end earlier than this (0.1 s) from
/// the shot's start and end.
const VIEW_EDGE: u16 = 20;
/// Flow is the weight's change over this window (0.1 s each side).
const FLOW_HALF_WINDOW: f32 = 10.0;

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

    /// The curve so far as the done screen draws it, from 0 to the shot's
    /// end (`tenths`). `None` when it would mislead: too many samples lost,
    /// a long gap, or the start or the end missing (the hub joined mid-shot).
    pub fn view(&self, tenths: u32) -> Option<PullCurve> {
        let (Some(first), Some(last)) = (self.first_seq, self.last_seq) else { return None };
        let total = u32::from(last - first) + 1;
        let lost = total.saturating_sub(self.samples.len() as u32);
        if lost * 100 > total * VIEW_MAX_LOST_PCT {
            return None;
        }
        let s: Vec<(u16, i16)> = self.samples.iter().copied().filter(|&(t, _)| u32::from(t) <= tenths).collect();
        let (Some(a), Some(b)) = (s.first(), s.last()) else { return None };
        if s.len() < 20 || a.0 > VIEW_EDGE || u32::from(b.0) + u32::from(VIEW_EDGE) < tenths {
            return None;
        }
        if s.windows(2).any(|w| w[1].0.saturating_sub(w[0].0) > VIEW_MAX_GAP) {
            return None;
        }
        let end = tenths as f32;
        // Weight at time t (0.1 s): linear between samples, flat outside them.
        let at = |t: f32| -> f32 {
            let i = s.partition_point(|&(st, _)| f32::from(st) <= t);
            let w = if i == 0 {
                f32::from(s[0].1)
            } else if i == s.len() {
                f32::from(s[i - 1].1)
            } else {
                let (t0, w0) = (f32::from(s[i - 1].0), f32::from(s[i - 1].1));
                let (t1, w1) = (f32::from(s[i].0), f32::from(s[i].1));
                if t1 > t0 { w0 + (w1 - w0) * (t - t0) / (t1 - t0) } else { w1 }
            };
            w.max(0.0)
        };
        let times: Vec<f32> = (0..VIEW_POINTS).map(|i| end * i as f32 / (VIEW_POINTS - 1) as f32).collect();
        let weight: Vec<u16> = times.iter().map(|&t| at(t).round() as u16).collect();
        // Flow (0.01 g/s): the change over a window around t, then a 3-point average.
        let raw: Vec<f32> = times
            .iter()
            .map(|&t| {
                let (t0, t1) = ((t - FLOW_HALF_WINDOW).max(0.0), (t + FLOW_HALF_WINDOW).min(end));
                if t1 > t0 { ((at(t1) - at(t0)) * 100.0 / (t1 - t0)).max(0.0) } else { 0.0 }
            })
            .collect();
        let flow = (0..raw.len())
            .map(|i| {
                let w = &raw[i.saturating_sub(1)..(i + 2).min(raw.len())];
                (w.iter().sum::<f32>() / w.len() as f32).round() as u16
            })
            .collect();
        Some(PullCurve { weight, flow })
    }
}

/// A made-up shot's samples (`(seq, t, w)` every 0.1 s): ~6 s pre-infusion,
/// then ~2 g/s tapering, ending near 36 g at `tenths`. For the bench's
/// simulated shots and the UI trial, where there is no scale.
pub fn sample_shot(tenths: u16) -> Vec<(u16, u16, i16)> {
    let end = f32::from(tenths) / 10.0;
    let mut w = 0.0f32;
    (0..=tenths)
        .map(|i| {
            let t = f32::from(i) / 10.0;
            let f = if t < 6.2 {
                0.0
            } else if t < end - 2.0 {
                (2.05 * (1.0 - (-(t - 6.2) / 1.5).exp()) - 0.02 * (t - 6.2).max(0.0)).max(0.0)
            } else {
                (1.7 * (end - t) / 2.0).max(0.0)
            };
            w += f / 10.0;
            (i, i, (w * 10.0).round() as i16)
        })
        .collect()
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
    fn the_view_follows_the_shot() {
        let mut c = Curve::new();
        for (seq, t, w) in sample_shot(286) {
            c.push(seq, t, w);
        }
        let v = c.view(286).unwrap();
        assert_eq!((v.weight.len(), v.flow.len()), (VIEW_POINTS, VIEW_POINTS));
        assert_eq!(v.weight[0], 0);
        assert!(v.weight.windows(2).all(|w| w[1] >= w[0]), "weight only grows");
        let last = *v.weight.last().unwrap();
        assert!((300..400).contains(&last), "about 36 g: {last}");
        assert_eq!(v.flow[5], 0, "pre-infusion");
        let peak = *v.flow.iter().max().unwrap();
        assert!((150..250).contains(&peak), "about 2 g/s: {peak}");
    }

    #[test]
    fn no_view_when_too_much_is_missing() {
        let shot = sample_shot(286);
        // A fifth lost over Bluetooth, spread out.
        let mut c = Curve::new();
        shot.iter().filter(|s| s.0 % 4 != 3).for_each(|&(q, t, w)| c.push(q, t, w));
        assert!(c.view(286).is_none());
        // One 1.5 s gap.
        let mut c = Curve::new();
        shot.iter().filter(|s| !(100..115).contains(&s.0)).for_each(|&(q, t, w)| c.push(q, t, w));
        assert!(c.view(286).is_none());
        // The hub joined mid-shot.
        let mut c = Curve::new();
        shot.iter().filter(|s| s.0 > 100).for_each(|&(q, t, w)| c.push(q, t, w));
        assert!(c.view(286).is_none());
        // A few lost here and there is fine.
        let mut c = Curve::new();
        shot.iter().filter(|s| s.0 % 20 != 7).for_each(|&(q, t, w)| c.push(q, t, w));
        assert!(c.view(286).is_some());
    }

    #[test]
    fn never_tared_gives_no_curve() {
        let mut c = Curve::new();
        c.push(0, 0, 3260);
        c.push(1, 1, 3260);
        assert!(c.take().is_none());
    }
}
