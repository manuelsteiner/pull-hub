//! A small anti-aliased rasterizer for the UI's vector bits (drop logo,
//! paddle, check mark, icons): round-capped polyline strokes, polygon fills
//! and circles. Pure Rust, no LVGL; pixels are stored in LVGL's ARGB8888
//! layout (B, G, R, A, straight alpha) so a canvas can show them directly.
//!
//! Why not tiny-skia: the esp toolchain's Xtensa LLVM (rustc 1.97) crashes
//! compiling it ("Cannot select: XtensaISD::PCREL_WRAPPER" on a `[2 x float]`
//! constant pool from `if .. {1.0} else {2.0}` in its hairline code).

use crate::path::Pt;

pub struct Raster {
    pub w: usize,
    pub h: usize,
    /// B, G, R, A per pixel.
    pub px: Vec<u8>,
    /// Coverage scratch (0..=1), reused between calls.
    cov: Vec<f32>,
}

/// Inclusive pixel bounds of a shape, clipped to the raster.
struct Bounds {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Raster {
    pub fn new(w: usize, h: usize) -> Raster {
        Raster { w, h, px: vec![0; w * h * 4], cov: vec![0.0; w * h] }
    }

    pub fn clear(&mut self) {
        self.px.fill(0);
    }

    fn bounds(&self, min: Pt, max: Pt) -> Option<Bounds> {
        let x0 = min.x.floor().max(0.0) as usize;
        let y0 = min.y.floor().max(0.0) as usize;
        let x1 = (max.x.ceil() as isize).min(self.w as isize - 1);
        let y1 = (max.y.ceil() as isize).min(self.h as isize - 1);
        (x1 >= x0 as isize && y1 >= y0 as isize).then_some(Bounds { x0, y0, x1: x1 as usize, y1: y1 as usize })
    }

    /// Source-over blend `color` with the coverage scratch inside `b`, then clear it.
    fn blend(&mut self, b: &Bounds, color: u32, opa: f32) {
        let (sr, sg, sb) = (((color >> 16) & 0xFF) as f32, ((color >> 8) & 0xFF) as f32, (color & 0xFF) as f32);
        for y in b.y0..=b.y1 {
            for x in b.x0..=b.x1 {
                let i = y * self.w + x;
                let a = self.cov[i].min(1.0) * opa;
                self.cov[i] = 0.0;
                if a <= 0.0 {
                    continue;
                }
                let p = &mut self.px[i * 4..i * 4 + 4];
                let da = p[3] as f32 / 255.0;
                let oa = a + da * (1.0 - a);
                let mix = |s: f32, d: u8| ((s * a + d as f32 * da * (1.0 - a)) / oa).round() as u8;
                p[0] = mix(sb, p[0]);
                p[1] = mix(sg, p[1]);
                p[2] = mix(sr, p[2]);
                p[3] = (oa * 255.0).round() as u8;
            }
        }
    }

    /// Stroke polylines with round caps and joins (union of capsules).
    pub fn stroke(&mut self, pieces: &[Vec<Pt>], width: f32, color: u32, opa: f32) {
        let r = width / 2.0;
        let mut all: Option<Bounds> = None;
        for piece in pieces {
            for seg in piece.windows(2) {
                let (a, b) = (seg[0], seg[1]);
                let min = Pt::new(a.x.min(b.x) - r - 1.0, a.y.min(b.y) - r - 1.0);
                let max = Pt::new(a.x.max(b.x) + r + 1.0, a.y.max(b.y) + r + 1.0);
                let Some(bb) = self.bounds(min, max) else { continue };
                for y in bb.y0..=bb.y1 {
                    for x in bb.x0..=bb.x1 {
                        let p = Pt::new(x as f32 + 0.5, y as f32 + 0.5);
                        let c = (r + 0.5 - dist_to_segment(p, a, b)).clamp(0.0, 1.0);
                        let i = y * self.w + x;
                        if c > self.cov[i] {
                            self.cov[i] = c;
                        }
                    }
                }
                all = Some(union(all, bb));
            }
        }
        if let Some(b) = all {
            self.blend(&b, color, opa);
        }
    }

    /// Fill a closed polygon (even-odd), 4 sub-scanlines per pixel row with
    /// exact horizontal coverage.
    pub fn fill(&mut self, poly: &[Pt], color: u32, opa: f32) {
        if poly.len() < 3 {
            return;
        }
        let (mut min, mut max) = (poly[0], poly[0]);
        for p in poly {
            min = Pt::new(min.x.min(p.x), min.y.min(p.y));
            max = Pt::new(max.x.max(p.x), max.y.max(p.y));
        }
        let Some(b) = self.bounds(min, max) else { return };
        let mut xs: Vec<f32> = Vec::with_capacity(8);
        for y in b.y0..=b.y1 {
            for s in 0..4 {
                let sy = y as f32 + (s as f32 + 0.5) / 4.0;
                xs.clear();
                for (i, p) in poly.iter().enumerate() {
                    let q = poly[(i + 1) % poly.len()];
                    if (p.y <= sy) != (q.y <= sy) {
                        xs.push(p.x + (sy - p.y) / (q.y - p.y) * (q.x - p.x));
                    }
                }
                xs.sort_by(f32::total_cmp);
                for [x0, x1] in xs.as_chunks::<2>().0 {
                    let (l, r) = (x0.max(b.x0 as f32), x1.min(b.x1 as f32 + 1.0));
                    let mut x = l.floor() as usize;
                    while (x as f32) < r && x <= b.x1 {
                        let overlap = (r.min(x as f32 + 1.0) - l.max(x as f32)).max(0.0);
                        self.cov[y * self.w + x] += overlap * 0.25;
                        x += 1;
                    }
                }
            }
        }
        self.blend(&b, color, opa);
    }

    /// Filled circle with an outline.
    pub fn circle(&mut self, c: Pt, r: f32, fill: u32, stroke: u32, width: f32) {
        let ext = r + width / 2.0 + 1.0;
        let Some(b) = self.bounds(Pt::new(c.x - ext, c.y - ext), Pt::new(c.x + ext, c.y + ext)) else { return };
        let disc = |p: Pt| (r + 0.5 - p_dist(p, c)).clamp(0.0, 1.0);
        let ring = |p: Pt| (width / 2.0 + 0.5 - (p_dist(p, c) - r).abs()).clamp(0.0, 1.0);
        for (f, color) in [(&disc as &dyn Fn(Pt) -> f32, fill), (&ring, stroke)] {
            for y in b.y0..=b.y1 {
                for x in b.x0..=b.x1 {
                    self.cov[y * self.w + x] = f(Pt::new(x as f32 + 0.5, y as f32 + 0.5));
                }
            }
            self.blend(&b, color, 1.0);
        }
    }
}

impl Raster {
    /// Replace the contents with an image (B, G, R, A, straight alpha; `iw` x
    /// `ih`), centred and scaled by `s` (bilinear, premultiplied so edges stay
    /// clean), at opacity `opa`.
    pub fn image(&mut self, iw: usize, ih: usize, bgra: &[u8], s: f32, opa: f32) {
        self.px.fill(0);
        if opa <= 0.0 || s <= 0.0 || iw == 0 || ih == 0 || bgra.len() < iw * ih * 4 {
            return;
        }
        let (ox, oy) = ((self.w as f32 - iw as f32 * s) / 2.0, (self.h as f32 - ih as f32 * s) / 2.0);
        let Some(b) = self.bounds(Pt::new(ox, oy), Pt::new(ox + iw as f32 * s, oy + ih as f32 * s)) else { return };
        // Premultiplied source pixel, transparent outside.
        let at = |x: isize, y: isize| -> [f32; 4] {
            if x < 0 || y < 0 || x >= iw as isize || y >= ih as isize {
                return [0.0; 4];
            }
            let p = &bgra[(y as usize * iw + x as usize) * 4..][..4];
            let a = p[3] as f32 / 255.0;
            [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a]
        };
        for y in b.y0..=b.y1 {
            let v = (y as f32 + 0.5 - oy) / s - 0.5;
            let (vy, fy) = (v.floor() as isize, v - v.floor());
            for x in b.x0..=b.x1 {
                let u = (x as f32 + 0.5 - ox) / s - 0.5;
                let (ux, fx) = (u.floor() as isize, u - u.floor());
                let (p00, p10, p01, p11) = (at(ux, vy), at(ux + 1, vy), at(ux, vy + 1), at(ux + 1, vy + 1));
                let mut c = [0.0f32; 4];
                for k in 0..4 {
                    let top = p00[k] + (p10[k] - p00[k]) * fx;
                    let bottom = p01[k] + (p11[k] - p01[k]) * fx;
                    c[k] = top + (bottom - top) * fy;
                }
                let a = c[3] * opa;
                if a <= 0.0 {
                    continue;
                }
                let i = (y * self.w + x) * 4;
                let un = |v: f32| (v / c[3]).round().clamp(0.0, 255.0) as u8;
                self.px[i..i + 4].copy_from_slice(&[un(c[0]), un(c[1]), un(c[2]), (a * 255.0).round() as u8]);
            }
        }
    }
}

fn union(a: Option<Bounds>, b: Bounds) -> Bounds {
    match a {
        None => b,
        Some(a) => Bounds { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) },
    }
}

fn p_dist(a: Pt, b: Pt) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p_dist(p, Pt::new(a.x + t * dx, a.y + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_sum(r: &Raster) -> f32 {
        r.px.as_chunks::<4>().0.iter().map(|p| p[3] as f32 / 255.0).sum()
    }

    #[test]
    fn stroke_area_matches_width_times_length() {
        let mut r = Raster::new(40, 20);
        r.stroke(&[vec![Pt::new(10.0, 10.0), Pt::new(30.0, 10.0)]], 2.0, 0xFFFFFF, 1.0);
        // 20 x 2 rectangle + two half-discs of radius 1 = 40 + pi.
        let a = alpha_sum(&r);
        assert!((a - (40.0 + core::f32::consts::PI)).abs() < 1.5, "{a}");
    }

    #[test]
    fn fill_area_matches_polygon_area() {
        let mut r = Raster::new(20, 20);
        r.fill(&[Pt::new(2.3, 2.0), Pt::new(12.7, 2.0), Pt::new(12.7, 9.5), Pt::new(2.3, 9.5)], 0xFF0000, 1.0);
        let a = alpha_sum(&r);
        assert!((a - 10.4 * 7.5).abs() < 0.6, "{a}");
        // Colour lands in the R channel of B, G, R, A.
        let i = (5 * 20 + 5) * 4;
        assert_eq!(&r.px[i..i + 4], &[0, 0, 255, 255]);
    }

    #[test]
    fn image_is_centred_scaled_and_faded() {
        // 2 x 2 opaque red into 6 x 6 at scale 1: the middle 2 x 2.
        let red: Vec<u8> = [0, 0, 255, 255].repeat(4);
        let mut r = Raster::new(6, 6);
        r.image(2, 2, &red, 1.0, 1.0);
        assert_eq!(&r.px[(2 * 6 + 2) * 4..][..4], &[0, 0, 255, 255]);
        assert_eq!(r.px[3], 0); // top-left corner stays transparent
        assert!((alpha_sum(&r) - 4.0).abs() < 0.01);
        // Half opacity halves the alpha, not the colour.
        r.image(2, 2, &red, 1.0, 0.5);
        assert_eq!(&r.px[(2 * 6 + 2) * 4..][..4], &[0, 0, 255, 128]);
        // Scale 2 covers about four times the area (edges are soft).
        r.image(2, 2, &red, 2.0, 1.0);
        assert!((alpha_sum(&r) - 16.0).abs() < 3.0, "{}", alpha_sum(&r));
        // A transparent neighbour must not darken the colour at the edge.
        let half: Vec<u8> = [[0, 0, 255, 255], [0, 0, 0, 0]].concat().repeat(2);
        r.image(2, 2, &half, 1.0, 1.0);
        assert_eq!(&r.px[(2 * 6 + 2) * 4..][..3], &[0, 0, 255]);
    }

    #[test]
    fn source_over_keeps_alpha_of_opaque_dest() {
        let mut r = Raster::new(4, 4);
        r.fill(&[Pt::new(0.0, 0.0), Pt::new(4.0, 0.0), Pt::new(4.0, 4.0), Pt::new(0.0, 4.0)], 0x000000, 1.0);
        r.fill(&[Pt::new(0.0, 0.0), Pt::new(4.0, 0.0), Pt::new(4.0, 4.0), Pt::new(0.0, 4.0)], 0xFFFFFF, 0.5);
        assert_eq!(r.px[3], 255);
        assert!((r.px[0] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn clipped_shapes_do_not_panic() {
        let mut r = Raster::new(8, 8);
        r.stroke(&[vec![Pt::new(-20.0, -20.0), Pt::new(30.0, 30.0)]], 3.0, 0xFFFFFF, 1.0);
        r.fill(&[Pt::new(-5.0, -5.0), Pt::new(50.0, 0.0), Pt::new(0.0, 50.0)], 0xFFFFFF, 1.0);
        r.circle(Pt::new(100.0, 100.0), 3.0, 0, 0xFFFFFF, 1.0);
    }
}
