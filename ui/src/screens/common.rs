//! Building blocks shared by the screens: CSS-like text placement, the
//! prototype's keyframe animations (rise, breathe), number + unit pairs and
//! the bottom hint line.

use crate::lvx::{ascent, Font, Node, VCanvas, Text};
use crate::motion::{Ease, Tween};
use crate::path::{Affine, Path, Pt};
use crate::theme::{color, paths, px, pxf, W};

/// Baseline of text with CSS `line-height: 1` in a box starting at `top`
/// (`font_px` = CSS font-size in display px).
pub fn baseline_line_height_1(font: Font, font_px: i32, top: i32) -> i32 {
    let a = ascent(font);
    let content = font.line_height;
    top + (font_px - content) / 2 + a
}

/// CSS `@keyframes rise` (opacity 0 -> 1, translateY 6px -> 0), timing `ease`.
#[derive(Clone, Copy)]
pub struct Rise {
    opa: Tween,
    y: Tween,
}

impl Rise {
    pub fn new(start_ms: u32, dur_ms: u32) -> Self {
        Rise {
            opa: Tween::new(start_ms, dur_ms, 0.0, 1.0, Ease::Ease),
            y: Tween::new(start_ms, dur_ms, 6.0, 0.0, Ease::Ease),
        }
    }
    pub fn apply(&self, node: &mut Node, now: u32) {
        node.set_opa(self.opa.at(now));
        node.set_translate(0.0, pxf(self.y.at(now)));
    }
}

/// CSS `@keyframes breathe` (opacity .35 -> 1 -> .35), `ease-in-out infinite`.
pub fn breathe(period_ms: u32, start_ms: u32, now: u32) -> f32 {
    let t = now.saturating_sub(start_ms) % period_ms;
    let half = period_ms / 2;
    let (p, up) = if t < half { (t as f32 / half as f32, true) } else { ((t - half) as f32 / half as f32, false) };
    let e = Ease::EaseInOut.apply(p);
    if up { 0.35 + 0.65 * e } else { 1.0 - 0.65 * e }
}

/// A big number with a unit on its baseline ("28.6 s", "36 g"), centred
/// horizontally, inside a container so it can be scaled and moved as one.
pub struct NumberUnit {
    node: Node,
    num: Text,
    unit: Text,
    /// Centre x and the CSS line box top of the number (display px).
    cx: i32,
    top: i32,
    font_px: i32,
    gap: i32,
}

impl NumberUnit {
    pub fn new(parent: &mut Node, num_font: Font, num_px: i32, unit_font: Font, unit: &str, cx: i32, top: i32) -> Self {
        let mut node = Node::container(parent, 0, top, W, num_px);
        let num = Text::new(&mut node, num_font, color::TEXT);
        let mut unit_t = Text::new(&mut node, unit_font, color::MUTED);
        unit_t.set_text(unit);
        // Transforms scale around the centre of the line box.
        node.set_pivot(cx, num_px / 2);
        NumberUnit { node, num, unit: unit_t, cx, top, font_px: num_px, gap: px(4.0) }
    }

    pub fn set(&mut self, value: &str) {
        self.num.set_text(value);
        let total = self.num.width() + self.gap + self.unit.width();
        let x0 = self.cx - total / 2;
        let base = baseline_line_height_1(self.num.font, self.font_px, 0);
        self.num.place_baseline(x0, base);
        let ux = x0 + self.num.width() + self.gap;
        self.unit.place_baseline(ux, base);
    }

    pub fn set_num_color(&mut self, c: u32) {
        self.num.set_color(c);
    }

    pub fn node(&mut self) -> &mut Node {
        &mut self.node
    }

    /// CSS `transform: translateY(dy) scale(s)` with the origin at the centre.
    pub fn transform(&mut self, dy: f32, s: f32) {
        self.node.set_scale(s);
        self.node.set_translate(0.0, dy);
    }

    pub fn top(&self) -> i32 {
        self.top
    }
}

/// Small icons drawn with the rasterizer, scaled from their SVG viewBox.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconKind {
    /// Breathing crema drop, 10 x 12 (viewBox 64 x 72, stroke 7).
    Drop,
}

pub struct Icon {
    canvas: VCanvas,
    kind: IconKind,
    pub w: i32,
    pub h: i32,
}

impl Icon {
    pub fn new(parent: &mut Node, kind: IconKind) -> Icon {
        let (w, h) = match kind {
            IconKind::Drop => (px(10.0), px(12.0)),
        };
        // 1 px margin around the viewBox so round strokes are not clipped.
        let canvas = VCanvas::new(parent, 0, 0, w as u32 + 2, h as u32 + 2);
        let mut icon = Icon { canvas, kind, w, h };
        icon.draw();
        icon
    }

    fn draw(&mut self) {
        self.canvas.clear();
        match self.kind {
            IconKind::Drop => {
                let s = self.w as f32 / 64.0;
                let m = Affine::translate(1.0, 1.0).then(&Affine::scale(s));
                let drop = Path::parse(paths::DROP).transformed(&m);
                self.canvas.stroke(&[drop.subpaths[0].pts.clone()], 7.0 * s, color::CREMA, 1.0);
            }
        }
        self.canvas.commit();
    }

    pub fn node(&mut self) -> &mut Node {
        self.canvas.node()
    }
}

/// The bottom line (prototype `.bl`): optional icon + text, centred, 22 px
/// from the bottom, 12 px muted text, 6 px gap.
pub struct BottomLine {
    pub text: Text,
    icon: Option<Icon>,
    icon_shown: bool,
    bottom: i32,
}

impl BottomLine {
    pub fn new(parent: &mut Node, font: Font) -> Self {
        let text = Text::new(parent, font, color::MUTED);
        BottomLine { text, icon: None, icon_shown: false, bottom: px(292.0 - 22.0) }
    }

    /// Set the content and re-centre. The icon is created on first use.
    pub fn set(&mut self, parent: &mut Node, icon: Option<IconKind>, text: &str) {
        self.text.set_text(text);
        if let Some(k) = icon {
            if self.icon.as_ref().map(|i| i.kind) != Some(k) {
                self.icon = Some(Icon::new(parent, k));
            }
        }
        self.icon_shown = icon.is_some();
        if let Some(i) = &mut self.icon {
            i.node().set_hidden(!self.icon_shown);
        }
        self.layout();
    }

    fn layout(&mut self) {
        let lh = self.text.font.line_height;
        let (iw, ih) = match (&self.icon, self.icon_shown) {
            (Some(i), true) => (i.w, i.h),
            _ => (0, 0),
        };
        let gap = if self.icon_shown { px(6.0) } else { 0 };
        let box_h = lh.max(ih);
        let top = self.bottom - box_h;
        let x0 = (W - (iw + gap + self.text.width())) / 2;
        if let (Some(i), true) = (&mut self.icon, self.icon_shown) {
            i.node().set_pos(x0 - 1, top + (box_h - ih) / 2 - 1);
        }
        self.text.node().set_pos(x0 + iw + gap, top + (box_h - lh) / 2);
    }

    pub fn set_opa(&mut self, o: f32) {
        self.text.node().set_opa(o);
        if let Some(i) = &mut self.icon {
            i.node().set_opa(o);
        }
    }

    pub fn icon_opa(&mut self, o: f32) {
        if let Some(i) = &mut self.icon {
            i.node().set_opa(o);
        }
    }
}

/// Centre of the 240 x 292 prototype screen, in display px.
pub fn centre() -> Pt {
    Pt::new(pxf(120.0), pxf(146.0))
}
