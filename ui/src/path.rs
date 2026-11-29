//! A small SVG path toolkit: parse the subset the prototype uses, flatten to
//! polylines, measure, apply `stroke-dasharray`/`stroke-dashoffset`, transform.
//! Pure Rust (no LVGL), so the drop draw-in, the countdown unwind and the
//! dotted travel arc are plain geometry with tests.

use core::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    fn lerp(self, o: Pt, t: f32) -> Pt {
        Pt::new(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
    fn dist(self, o: Pt) -> f32 {
        ((o.x - self.x).powi(2) + (o.y - self.y).powi(2)).sqrt()
    }
}

/// 2D affine transform (SVG `matrix(a b c d e f)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(x: f32, y: f32) -> Self {
        Affine { e: x, f: y, ..Self::IDENTITY }
    }
    pub fn scale(s: f32) -> Self {
        Affine { a: s, d: s, ..Self::IDENTITY }
    }
    /// Rotation by `deg` (clockwise on screen, like CSS) around `pivot`.
    pub fn rotate_about(deg: f32, pivot: Pt) -> Self {
        let (s, c) = (deg * PI / 180.0).sin_cos();
        let r = Affine { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 };
        Self::translate(pivot.x, pivot.y).then(&r).then(&Self::translate(-pivot.x, -pivot.y))
    }
    /// `self ∘ other`: apply `other` first, then `self`.
    pub fn then(&self, o: &Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }
    pub fn apply(&self, p: Pt) -> Pt {
        Pt::new(self.a * p.x + self.c * p.y + self.e, self.b * p.x + self.d * p.y + self.f)
    }
}

/// A flattened subpath with its cumulative arc length.
#[derive(Debug, Clone, PartialEq)]
pub struct Polyline {
    pub pts: Vec<Pt>,
    cum: Vec<f32>,
    pub closed: bool,
}

impl Polyline {
    fn new(pts: Vec<Pt>, closed: bool) -> Self {
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                acc += pts[i - 1].dist(*p);
            }
            cum.push(acc);
        }
        Self { pts, cum, closed }
    }

    pub fn length(&self) -> f32 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// Point at arc length `s` (clamped).
    pub fn point_at(&self, s: f32) -> Pt {
        let s = s.clamp(0.0, self.length());
        let i = self.cum.partition_point(|&c| c < s).max(1).min(self.pts.len() - 1);
        let seg = self.cum[i] - self.cum[i - 1];
        let t = if seg > 0.0 { (s - self.cum[i - 1]) / seg } else { 0.0 };
        self.pts[i - 1].lerp(self.pts[i], t)
    }

    /// The part between arc lengths `a` and `b` (a < b), with exact end points.
    pub fn slice(&self, a: f32, b: f32) -> Vec<Pt> {
        let (a, b) = (a.max(0.0), b.min(self.length()));
        if b <= a {
            return Vec::new();
        }
        let mut out = vec![self.point_at(a)];
        out.extend(
            self.pts.iter().zip(&self.cum).filter(|&(_, &c)| c > a && c < b).map(|(p, _)| *p),
        );
        out.push(self.point_at(b));
        out
    }

    /// Visible pieces under SVG `stroke-dasharray: pattern; stroke-dashoffset: offset`.
    /// An odd-length pattern repeats twice, as in SVG.
    pub fn dashed(&self, pattern: &[f32], offset: f32) -> Vec<Vec<Pt>> {
        let mut pat: Vec<f32> = pattern.to_vec();
        if pat.len() % 2 == 1 {
            pat.extend_from_slice(pattern);
        }
        let period: f32 = pat.iter().sum();
        if pat.is_empty() || period <= 0.0 {
            return vec![self.pts.clone()];
        }
        let len = self.length();
        // Dash pattern position at arc length 0 is `offset` (mod period).
        let mut s = -offset.rem_euclid(period);
        let mut out = Vec::new();
        let mut i = 0;
        while s < len {
            let d = pat[i % pat.len()];
            if i % 2 == 0 {
                let piece = self.slice(s, s + d);
                if piece.len() >= 2 {
                    out.push(piece);
                }
            }
            s += d;
            i += 1;
        }
        out
    }

    pub fn transformed(&self, m: &Affine) -> Polyline {
        Polyline::new(self.pts.iter().map(|p| m.apply(*p)).collect(), self.closed)
    }

    /// Without points closer than `min` to the last one kept (the ends stay).
    /// Curves are flattened in viewBox steps, which at a small size makes
    /// many tiny segments, and each costs a stroke pass.
    pub fn thinned(&self, min: f32) -> Polyline {
        let mut pts: Vec<Pt> = Vec::with_capacity(self.pts.len());
        for (i, &p) in self.pts.iter().enumerate() {
            let last = i + 1 == self.pts.len();
            match pts.last() {
                Some(&q) if !last && q.dist(p) < min => {}
                _ => pts.push(p),
            }
        }
        Polyline::new(pts, self.closed)
    }
}

/// A parsed and flattened SVG path (one or more subpaths).
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub subpaths: Vec<Polyline>,
}

/// Maximum segment length when flattening curves, in path units.
const STEP: f32 = 0.5;

impl Path {
    /// Parse an SVG path `d` string. Panics on syntax errors: the paths are
    /// constants from the design spec, so an error is a bug.
    pub fn parse(d: &str) -> Path {
        let mut toks = Tokens::new(d);
        let mut subpaths = Vec::new();
        let mut cur: Vec<Pt> = Vec::new();
        let (mut pos, mut start) = (Pt::default(), Pt::default());
        let mut cmd = b'M';
        while let Some(c) = toks.next_cmd_or_number(&mut cmd) {
            let rel = c.is_ascii_lowercase();
            let base = if rel { pos } else { Pt::default() };
            let pt = |t: &mut Tokens, base: Pt| Pt::new(base.x + t.num(), base.y + t.num());
            match c.to_ascii_uppercase() {
                b'M' => {
                    if cur.len() > 1 {
                        subpaths.push(Polyline::new(core::mem::take(&mut cur), false));
                    }
                    pos = pt(&mut toks, base);
                    start = pos;
                    cur = vec![pos];
                    cmd = if rel { b'l' } else { b'L' }; // implicit lineto after moveto
                }
                b'L' => {
                    pos = pt(&mut toks, base);
                    cur.push(pos);
                }
                b'H' => {
                    pos.x = if rel { pos.x + toks.num() } else { toks.num() };
                    cur.push(pos);
                }
                b'V' => {
                    pos.y = if rel { pos.y + toks.num() } else { toks.num() };
                    cur.push(pos);
                }
                b'C' => {
                    let (p1, p2, p3) = (pt(&mut toks, base), pt(&mut toks, base), pt(&mut toks, base));
                    flatten(&mut cur, |t| cubic(pos, p1, p2, p3, t));
                    pos = p3;
                }
                b'Q' => {
                    let (p1, p2) = (pt(&mut toks, base), pt(&mut toks, base));
                    flatten(&mut cur, |t| quad(pos, p1, p2, t));
                    pos = p2;
                }
                b'A' => {
                    let (rx, ry, rot) = (toks.num(), toks.num(), toks.num());
                    let (large, sweep) = (toks.num() != 0.0, toks.num() != 0.0);
                    let end = pt(&mut toks, base);
                    if let Some(arc) = Arc::from_endpoints(pos, end, rx, ry, rot, large, sweep) {
                        flatten(&mut cur, |t| arc.at(t));
                    } else {
                        cur.push(end);
                    }
                    pos = end;
                }
                b'Z' => {
                    if pos != start {
                        cur.push(start);
                    }
                    pos = start;
                    subpaths.push(Polyline::new(core::mem::take(&mut cur), true));
                    cur = vec![pos];
                }
                other => panic!("unsupported path command {}", other as char),
            }
        }
        if cur.len() > 1 {
            subpaths.push(Polyline::new(cur, false));
        }
        Path { subpaths }
    }

    pub fn length(&self) -> f32 {
        self.subpaths.iter().map(Polyline::length).sum()
    }

    pub fn transformed(&self, m: &Affine) -> Path {
        Path { subpaths: self.subpaths.iter().map(|s| s.transformed(m)).collect() }
    }

    /// See [`Polyline::thinned`].
    pub fn thinned(&self, min: f32) -> Path {
        Path { subpaths: self.subpaths.iter().map(|s| s.thinned(min)).collect() }
    }
}

/// Sample a curve `f(t)`, t in 0..=1, into `out` (start point already in `out`).
fn flatten(out: &mut Vec<Pt>, f: impl Fn(f32) -> Pt) {
    // Estimate the length with a coarse pass, then sample evenly in t.
    let coarse: f32 = (0..16).map(|i| f(i as f32 / 16.0).dist(f((i + 1) as f32 / 16.0))).sum();
    let n = ((coarse / STEP).ceil() as usize).clamp(2, 512);
    out.extend((1..=n).map(|i| f(i as f32 / n as f32)));
}

fn cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, t: f32) -> Pt {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Pt::new(
        a * p0.x + b * p1.x + c * p2.x + d * p3.x,
        a * p0.y + b * p1.y + c * p2.y + d * p3.y,
    )
}

fn quad(p0: Pt, p1: Pt, p2: Pt, t: f32) -> Pt {
    let u = 1.0 - t;
    let (a, b, c) = (u * u, 2.0 * u * t, t * t);
    Pt::new(a * p0.x + b * p1.x + c * p2.x, a * p0.y + b * p1.y + c * p2.y)
}

/// Elliptical arc in centre parameterisation (SVG implementation notes F.6.5).
struct Arc {
    c: Pt,
    rx: f32,
    ry: f32,
    cos_phi: f32,
    sin_phi: f32,
    theta1: f32,
    dtheta: f32,
}

impl Arc {
    fn from_endpoints(p1: Pt, p2: Pt, rx: f32, ry: f32, rot_deg: f32, large: bool, sweep: bool) -> Option<Arc> {
        if p1 == p2 || rx == 0.0 || ry == 0.0 {
            return None;
        }
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        let (sin_phi, cos_phi) = (rot_deg * PI / 180.0).sin_cos();
        let (dx, dy) = ((p1.x - p2.x) / 2.0, (p1.y - p2.y) / 2.0);
        let x1p = cos_phi * dx + sin_phi * dy;
        let y1p = -sin_phi * dx + cos_phi * dy;
        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
        if lambda > 1.0 {
            rx *= lambda.sqrt();
            ry *= lambda.sqrt();
        }
        let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
        let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
        let mut coef = (num / den).max(0.0).sqrt();
        if large == sweep {
            coef = -coef;
        }
        let cxp = coef * rx * y1p / ry;
        let cyp = -coef * ry * x1p / rx;
        let c = Pt::new(
            cos_phi * cxp - sin_phi * cyp + (p1.x + p2.x) / 2.0,
            sin_phi * cxp + cos_phi * cyp + (p1.y + p2.y) / 2.0,
        );
        let angle = |ux: f32, uy: f32, vx: f32, vy: f32| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        let (ux, uy) = ((x1p - cxp) / rx, (y1p - cyp) / ry);
        let (vx, vy) = ((-x1p - cxp) / rx, (-y1p - cyp) / ry);
        let theta1 = angle(1.0, 0.0, ux, uy);
        let mut dtheta = angle(ux, uy, vx, vy);
        if !sweep && dtheta > 0.0 {
            dtheta -= 2.0 * PI;
        } else if sweep && dtheta < 0.0 {
            dtheta += 2.0 * PI;
        }
        Some(Arc { c, rx, ry, cos_phi, sin_phi, theta1, dtheta })
    }

    fn at(&self, t: f32) -> Pt {
        let th = self.theta1 + self.dtheta * t;
        let (s, c) = th.sin_cos();
        let (x, y) = (self.rx * c, self.ry * s);
        Pt::new(
            self.cos_phi * x - self.sin_phi * y + self.c.x,
            self.sin_phi * x + self.cos_phi * y + self.c.y,
        )
    }
}

/// Tokenizer for path data: commands, numbers (incl. "1.5.5" and "-1-2" forms).
struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Tokens<'a> {
    fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), i: 0 }
    }

    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }

    /// Next command letter, or the repeated previous command if a number follows.
    fn next_cmd_or_number(&mut self, prev: &mut u8) -> Option<u8> {
        self.skip_sep();
        let &c = self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            *prev = c;
            Some(c)
        } else {
            Some(*prev)
        }
    }

    fn num(&mut self) -> f32 {
        self.skip_sep();
        let start = self.i;
        let mut seen_dot = false;
        let mut seen_e = false;
        while self.i < self.s.len() {
            let c = self.s[self.i];
            let ok = match c {
                b'0'..=b'9' => true,
                b'-' | b'+' => self.i == start || matches!(self.s[self.i - 1], b'e' | b'E'),
                b'.' if !seen_dot && !seen_e => {
                    seen_dot = true;
                    true
                }
                b'e' | b'E' if !seen_e => {
                    seen_e = true;
                    true
                }
                _ => false,
            };
            if !ok {
                break;
            }
            self.i += 1;
        }
        let txt = core::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        txt.parse().unwrap_or_else(|_| panic!("bad number in path at {start}: {txt:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const DROP: &str = "M32 6 C32 6 14 30 14 44 a18 18 0 0 0 36 0 C50 30 32 6 32 6 Z";
    pub const CREMA: &str = "M24 46 a8 8 0 0 0 8 8";

    #[test]
    fn drop_outline_is_about_150_long() {
        // Spec: "Outline path length about 150, curve about 14".
        let l = Path::parse(DROP).length();
        assert!((140.0..160.0).contains(&l), "drop length {l}");
    }

    #[test]
    fn crema_curve_is_a_quarter_circle() {
        let l = Path::parse(CREMA).length();
        // quarter of a circle with r = 8: 2*pi*8/4 = 12.57
        assert!((l - 12.566).abs() < 0.05, "crema length {l}");
    }

    #[test]
    fn drop_is_closed_and_symmetric() {
        let p = Path::parse(DROP);
        assert_eq!(p.subpaths.len(), 1);
        let s = &p.subpaths[0];
        assert!(s.closed);
        // Bottom of the drop is at y = 44 + 18 = 62, centred at x = 32.
        let bottom = s.pts.iter().fold(Pt::new(0.0, 0.0), |m, p| if p.y > m.y { *p } else { m });
        assert!((bottom.y - 62.0).abs() < 0.1 && (bottom.x - 32.0).abs() < 0.5, "{bottom:?}");
    }

    #[test]
    fn draw_in_with_dash_offset() {
        // stroke-dasharray: 150; stroke-dashoffset: 150 -> nothing; 75 -> first 75 units.
        let s = &Path::parse(DROP).subpaths[0];
        assert!(s.dashed(&[150.0], 150.0).iter().all(|p| p.len() < 2));
        let half = s.dashed(&[150.0], 75.0);
        assert_eq!(half.len(), 1);
        let l: f32 = half[0].windows(2).map(|w| w[0].dist(w[1])).sum();
        assert!((l - 75.0).abs() < 0.01, "{l}");
        assert_eq!(half[0][0], s.pts[0]);
    }

    #[test]
    fn dotted_arc_pattern() {
        // "2 4" over a straight 30-unit line: dashes at 0,6,12,18,24 -> 5 pieces.
        let p = &Path::parse("M0 0 H30").subpaths[0];
        assert_eq!(p.dashed(&[2.0, 4.0], 0.0).len(), 5);
    }

    #[test]
    fn relative_commands_and_implicit_lineto() {
        let p = Path::parse("m10 10 5 0 v5 h-5 z");
        let s = &p.subpaths[0];
        assert_eq!(s.pts, vec![Pt::new(10.0, 10.0), Pt::new(15.0, 10.0), Pt::new(15.0, 15.0), Pt::new(10.0, 15.0), Pt::new(10.0, 10.0)]);
        assert!((s.length() - 20.0).abs() < 1e-4);
    }

    #[test]
    fn rotation_about_pivot() {
        let m = Affine::rotate_about(90.0, Pt::new(45.0, 16.0));
        let p = m.apply(Pt::new(45.0, 26.0)); // 10 below the pivot
        assert!((p.x - 35.0).abs() < 1e-4 && (p.y - 16.0).abs() < 1e-4, "{p:?}");
    }
}
