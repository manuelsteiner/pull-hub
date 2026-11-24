//! The hold pill (spec "Hub", `design/mockups/hold-to-start.html`, `clean.html`):
//! a `.lnk`-style pill that fills when held. Held for 0.7 s it fills (ease-out),
//! let go early and it runs back in about 0.2 s. The fill is a crema tint
//! sweeping left to right while the small drop draws its outline and then its
//! crema curve; the border warms to crema. A stop pill fills muted, without
//! the drop. When full it reports once and empties again after a moment.

use crate::fonts::Fonts;
use crate::lvx::{text_width, Node, Text, VCanvas};
use crate::path::{Affine, Path, Polyline, Pt};
use crate::theme::{color, paths, W};

/// Full after this long held.
const FILL_MS: f32 = 700.0;
/// Runs back from full in this long when let go.
const BACK_MS: f32 = 220.0;
/// Empties this long after it filled.
const RESET_MS: u32 = 400;

/// Display px, from the mockups (368 x 448 px).
const H: i32 = 38;
const DROP_W: f32 = 15.0;
const DROP_H: f32 = 18.0;
const GAP: i32 = 9;
const TINT: f32 = 0.22;

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Points of a rounded rectangle (radius = half the height), clockwise from
/// the left end. Convex, so clipping by a vertical line is simple.
fn capsule(w: f32, h: f32, inset: f32) -> Vec<Pt> {
    let r = h / 2.0 - inset;
    let (cy, xl, xr) = (h / 2.0, h / 2.0, w - h / 2.0);
    let n = 16;
    let mut pts = Vec::with_capacity(2 * n + 2);
    for i in 0..=n {
        let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / n as f32;
        pts.push(Pt::new(xl + r * a.cos(), cy + r * a.sin()));
    }
    for i in 0..=n {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / n as f32;
        pts.push(Pt::new(xr + r * a.cos(), cy + r * a.sin()));
    }
    pts
}

/// The part of convex polygon `poly` left of `x` (Sutherland-Hodgman, one edge).
fn clip_left_of(poly: &[Pt], x: f32) -> Vec<Pt> {
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (ain, bin) = (a.x <= x, b.x <= x);
        if ain {
            out.push(a);
        }
        if ain != bin {
            let t = (x - a.x) / (b.x - a.x);
            out.push(Pt::new(x, a.y + (b.y - a.y) * t));
        }
    }
    out
}

pub struct HoldPill {
    node: Node,
    canvas: VCanvas,
    label: Text,
    stop: bool,
    w: i32,
    x: i32,
    y: i32,
    /// Drop outline and crema curve in canvas px (pills with the drop).
    drop: Option<(Polyline, Polyline)>,
    p: f32,
    holding: bool,
    last: u32,
    full_at: Option<u32>,
    drawn: Option<(f32, bool)>,
}

impl HoldPill {
    /// `drop`: the small drop before the label (start pills); `stop`: the
    /// muted fill of "Hold to stop".
    pub fn new(parent: &mut Node, fonts: &Fonts, label: &str, drop: bool, stop: bool) -> HoldPill {
        let mut node = Node::container(parent, 0, 0, 1, H);
        node.set_radius(H / 2);
        node.set_border(2, color::HAIRLINE);
        let (pad_l, pad_r) = if drop { (13, 17) } else { (17, 17) };
        let icon_w = if drop { DROP_W.round() as i32 + GAP } else { 0 };
        let w = pad_l + icon_w + text_width(fonts.body, label, 0) + pad_r;
        node.set_size(w, H);
        // The fill and the drop under the label.
        let canvas = VCanvas::new(&mut node, 0, 0, w as u32, H as u32);
        let mut label_t = Text::new(&mut node, fonts.body, color::MUTED);
        label_t.set_text(label);
        let lh = label_t.font.line_height;
        label_t.node().set_pos(pad_l + icon_w, (H - lh) / 2);
        let drop = drop.then(|| {
            let s = DROP_W / 64.0;
            let m = Affine::translate(pad_l as f32, (H as f32 - DROP_H) / 2.0).then(&Affine::scale(s));
            let take = |d: &str| {
                let mut p = Path::parse(d).transformed(&m);
                p.subpaths.remove(0)
            };
            (take(paths::DROP), take(paths::CREMA))
        });
        let mut pill = HoldPill { node, canvas, label: label_t, stop, w, x: 0, y: 0, drop, p: 0.0, holding: false, last: 0, full_at: None, drawn: None };
        pill.draw();
        pill
    }

    pub fn width(&self) -> i32 {
        self.w
    }

    pub fn height(&self) -> i32 {
        H
    }

    pub fn node(&mut self) -> &mut Node {
        &mut self.node
    }

    /// Centre the pill on (cx, cy) display px.
    pub fn center_at(&mut self, cx: i32, cy: i32) {
        self.x = cx - self.w / 2;
        self.y = cy - H / 2;
        self.node.set_pos(self.x, self.y);
        self.node.set_pivot(self.w / 2, H / 2);
    }

    /// Centred horizontally with its top at `y`.
    pub fn place_top(&mut self, y: i32) {
        self.center_at(W / 2, y + H / 2);
    }

    /// The touch area: the pill and a generous margin (it is about 3 mm tall).
    pub fn hit(&self, x: i32, y: i32) -> bool {
        let (mx, my) = (16, 24);
        x >= self.x - mx && x < self.x + self.w + mx && y >= self.y - my && y < self.y + H + my
    }

    pub fn holding(&self) -> bool {
        self.holding
    }

    pub fn press(&mut self, now: u32) {
        if self.full_at.is_none() {
            self.holding = true;
            self.last = now;
        }
    }

    pub fn release(&mut self, now: u32) {
        self.advance(now);
        self.holding = false;
    }

    /// Back to empty at once (a new screen).
    pub fn reset(&mut self) {
        self.p = 0.0;
        self.holding = false;
        self.full_at = None;
        self.draw();
    }

    fn advance(&mut self, now: u32) {
        let dt = now.saturating_sub(self.last) as f32;
        self.last = now;
        self.p = if self.holding { (self.p + dt / FILL_MS).min(1.0) } else { (self.p - dt / BACK_MS).max(0.0) };
    }

    /// Advance; true once when the pill has filled.
    pub fn update(&mut self, now: u32) -> bool {
        if let Some(t) = self.full_at {
            if now >= t + RESET_MS {
                self.full_at = None;
                self.p = 0.0;
                self.last = now;
            }
            self.draw();
            return false;
        }
        self.advance(now);
        let fired = self.holding && self.p >= 1.0;
        if fired {
            self.holding = false;
            self.full_at = Some(now);
        }
        self.draw();
        fired
    }

    fn draw(&mut self) {
        let key = ((self.p * 200.0).round() / 200.0, self.holding || self.full_at.is_some());
        if self.drawn == Some(key) {
            return;
        }
        self.drawn = Some(key);
        let (p, held) = key;
        let e = ease_out(p);
        let accent = if self.stop { color::MUTED } else { color::CREMA };
        self.node.set_border(2, color::mix(color::HAIRLINE, accent, e));
        self.label.set_color(if held { color::TEXT } else { color::MUTED });
        let cv = &mut self.canvas;
        cv.clear();
        if e > 0.0 {
            let shape = capsule(self.w as f32, H as f32, 2.0);
            let part = clip_left_of(&shape, self.w as f32 * e);
            if part.len() >= 3 {
                cv.fill(&part, accent, TINT);
            }
        }
        if let Some((outline, crema)) = &self.drop {
            let base = if held { color::TEXT } else { color::MUTED };
            let w = 1.5;
            cv.stroke(std::slice::from_ref(&outline.pts), w, base, 1.0);
            // The outline draws in crema over the first 75 %, then the crema curve.
            let o = ease_out((p / 0.75).min(1.0));
            if o > 0.0 {
                cv.stroke(&[outline.slice(0.0, outline.length() * o)], w * 1.1, color::CREMA, 1.0);
            }
            let c = ease_out(((p - 0.7) / 0.3).max(0.0));
            if c > 0.0 {
                cv.stroke(&[crema.slice(0.0, crema.length() * c)], w, color::CREMA, 1.0);
            }
        }
        cv.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_a_capsule_keeps_the_left_part() {
        let c = capsule(100.0, 38.0, 0.0);
        let left = clip_left_of(&c, 30.0);
        assert!(left.iter().all(|p| p.x <= 30.0 + 1e-3));
        assert!(left.iter().any(|p| (p.x - 30.0).abs() < 1e-3));
        assert!(clip_left_of(&c, -1.0).is_empty());
        assert_eq!(clip_left_of(&c, 200.0).len(), c.len());
    }
}
