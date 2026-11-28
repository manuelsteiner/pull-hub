//! Hold anywhere to start (moka) or stop (grey) a shot or a cleaning run: a
//! disc grows from the finger until it covers the screen, then it fires. Let
//! go early and it shrinks back. A short delay first, so taps and swipes show nothing.
//! The colour deepens as it spreads, and it brightens once when full.

use crate::lvx::Node;
use crate::motion::Ease;
use crate::theme::{color, H, W};

/// Nothing shows for this long (a tap or the start of a swipe).
const DELAY_MS: u32 = 150;
/// Then it covers the screen in this long.
const FILL_MS: f32 = 750.0;
/// Shrinks back from full in this long when let go.
const BACK_MS: f32 = 250.0;
/// Full and nothing came of it (no shot screen, no notice): drain after this.
const KEEP_MS: u32 = 3_000;
/// Starts finger-sized (display px).
const R0: f32 = 22.0;
/// How much of the colour shows at the start; full when it covers the screen.
const FIRST: f32 = 0.35;
/// When full: brightens this much further towards the accent and settles back.
const PULSE: f32 = 0.08;
const PULSE_UP_MS: f32 = 90.0;
const PULSE_DOWN_MS: f32 = 360.0;
/// A release below this progress still counts as a tap.
const TAP_MAX: f32 = 0.2;

/// Start: crema this far into the background (moka).
pub const START: (u32, f32) = (color::CREMA, 0.30);
/// Stop: a muted brick red, the same depth as the moka (dark enough that
/// grey text stays legible on it).
pub const STOP: (u32, f32) = (0xD9574A, 0.30);

pub struct HoldFill {
    /// Accent colour and how far it is mixed into the background.
    look: (u32, f32),
    /// The disc (no soft rings around it: each is another screen-sized
    /// translucent circle, measured 2026-11-28 at 180 ms per frame with two
    /// against ~80 without on the board).
    node: Node,
    at: (i32, i32),
    r_max: f32,
    p: f32,
    holding: bool,
    down_at: u32,
    last: u32,
    full_at: Option<u32>,
    drawn: Option<(i32, u8, u8)>,
}

impl HoldFill {
    pub fn new(parent: &mut Node, look: (u32, f32)) -> HoldFill {
        let mut node = Node::rect(parent, 0, 0, 1, 1, 0, color::BG);
        node.set_hidden(true);
        HoldFill { look, node, at: (W / 2, H / 2), r_max: 0.0, p: 0.0, holding: false, down_at: 0, last: 0, full_at: None, drawn: None }
    }

    /// Finger down at (x, y).
    pub fn press(&mut self, now: u32, x: i32, y: i32) {
        if self.full_at.is_some() {
            return;
        }
        if self.p <= 0.0 {
            self.at = (x, y);
            let (dx, dy) = (x.max(W - x) as f32, y.max(H - y) as f32);
            self.r_max = (dx * dx + dy * dy).sqrt() + 2.0;
        }
        self.holding = true;
        self.down_at = now;
        self.last = now;
    }

    /// Finger up or away. Returns whether it was short enough to be a tap.
    pub fn release(&mut self, now: u32) -> bool {
        let tap = self.full_at.is_none() && self.p < TAP_MAX;
        if self.holding {
            self.advance(now);
            self.holding = false;
        }
        tap
    }

    /// The finger is down on it.
    pub fn holding(&self) -> bool {
        self.holding
    }

    /// Shrink back from wherever it is (a refused start, no remote starts).
    pub fn drain(&mut self, now: u32) {
        self.full_at = None;
        self.holding = false;
        self.last = now;
    }

    /// Empty at once (a new screen).
    pub fn reset(&mut self) {
        self.p = 0.0;
        self.holding = false;
        self.full_at = None;
        self.draw(0);
    }

    fn advance(&mut self, now: u32) {
        if self.holding {
            let from = self.last.max(self.down_at + DELAY_MS);
            if now > from {
                self.p = (self.p + (now - from) as f32 / FILL_MS).min(1.0);
            }
        } else {
            self.p = (self.p - now.saturating_sub(self.last) as f32 / BACK_MS).max(0.0);
        }
        self.last = now;
    }

    /// Advance; true once when the screen is covered.
    pub fn update(&mut self, now: u32) -> bool {
        if let Some(t) = self.full_at {
            if now < t + KEEP_MS {
                self.draw(now);
                return false;
            }
            self.drain(now);
        }
        self.advance(now);
        let fired = self.holding && self.p >= 1.0;
        if fired {
            self.holding = false;
            self.full_at = Some(now);
        }
        self.draw(now);
        fired
    }

    fn draw(&mut self, now: u32) {
        let e = Ease::Ease.apply(self.p);
        let r = if self.p > 0.0 { (R0 + (self.r_max - R0) * e).round() as i32 } else { 0 };
        // Fades in over the first tenth (no pop), deepens as it spreads.
        let opa = (self.p * 10.0).min(1.0) * (FIRST + (1.0 - FIRST) * e);
        let pulse = self.full_at.map_or(0.0, |t| {
            let dt = now.saturating_sub(t) as f32;
            if dt < PULSE_UP_MS { dt / PULSE_UP_MS } else { (1.0 - (dt - PULSE_UP_MS) / PULSE_DOWN_MS).max(0.0) }
        });
        let key = (r, (opa * 255.0).round() as u8, (pulse * 255.0).round() as u8);
        if self.drawn == Some(key) {
            return;
        }
        self.drawn = Some(key);
        let (accent, tint) = self.look;
        let c = color::mix(color::BG, accent, tint + PULSE * Ease::Ease.apply(pulse));
        let n = &mut self.node;
        n.set_hidden(r <= 0);
        if r > 0 {
            // Solid, in the colour it would have over the black page: it lies
            // under everything else, so it looks the same as a translucent
            // disc, but LVGL neither blends it nor draws the black under it.
            n.set_bg(color::mix(color::BG, c, opa), 1.0);
            n.set_pos(self.at.0 - r, self.at.1 - r);
            n.set_size(2 * r, 2 * r);
            n.set_radius(r);
        }
    }
}
