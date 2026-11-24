//! Building blocks shared by the screens: CSS-like text placement, the
//! prototype's keyframe animations (rise, breathe), number + unit pairs and
//! the bottom hint line.

use crate::lvx::{ascent, text_width, Font, Node, Text};
use crate::motion::{Ease, Tween};
use crate::path::Pt;
use crate::theme::{color, px, pxf, W};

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

pub use super::icons::{Icon, IconKind};

/// The bottom line (prototype `.bl`): optional icon + text, centred, 22 px
/// from the bottom, 12 px muted text, 6 px gap. Each icon kind is created
/// once and kept (LVGL holds a pointer to its pixels); others are hidden.
pub struct BottomLine {
    pub text: Text,
    icons: Vec<Icon>,
    shown: Option<IconKind>,
    bottom: i32,
}

impl BottomLine {
    pub fn new(parent: &mut Node, font: Font) -> Self {
        let text = Text::new(parent, font, color::MUTED);
        BottomLine { text, icons: Vec::new(), shown: None, bottom: px(292.0 - 22.0) }
    }

    /// Set the content and re-centre.
    pub fn set(&mut self, parent: &mut Node, icon: Option<IconKind>, text: &str) {
        self.text.set_text(text);
        if let Some(k) = icon {
            if !self.icons.iter().any(|i| i.kind == k) {
                self.icons.push(Icon::new(parent, k));
            }
        }
        self.shown = icon;
        for i in &mut self.icons {
            let hide = Some(i.kind) != icon;
            i.node().set_hidden(hide);
        }
        self.layout();
    }

    /// The shown icon, if it is of `kind`.
    pub fn icon(&mut self, kind: IconKind) -> Option<&mut Icon> {
        if self.shown != Some(kind) {
            return None;
        }
        self.icons.iter_mut().find(|i| i.kind == kind)
    }

    fn layout(&mut self) {
        let lh = self.text.font.line_height;
        let shown = self.shown;
        let (iw, ih) = self.icons.iter().find(|i| Some(i.kind) == shown).map_or((0, 0), |i| (i.w, i.h));
        let gap = if shown.is_some() { px(6.0) } else { 0 };
        let box_h = lh.max(ih);
        let top = self.bottom - box_h;
        let x0 = (W - (iw + gap + self.text.width())) / 2;
        if let Some(i) = self.icons.iter_mut().find(|i| Some(i.kind) == shown) {
            i.place(x0, top + (box_h - ih) / 2);
        }
        self.text.node().set_pos(x0 + iw + gap, top + (box_h - lh) / 2);
    }

    pub fn set_opa(&mut self, o: f32) {
        self.text.node().set_opa(o);
        for i in &mut self.icons {
            i.node().set_opa(o);
        }
    }

    /// Apply a rise-in to the shown icon (the text gets it separately).
    pub fn apply_rise(&mut self, r: &Rise, now: u32) {
        if let Some(k) = self.shown {
            if let Some(i) = self.icons.iter_mut().find(|i| i.kind == k) {
                r.apply(i.node(), now);
            }
        }
    }

    /// Breathing for the drop icon (the mini paddle does not breathe).
    pub fn drop_opa(&mut self, o: f32) {
        if let Some(i) = self.icon(IconKind::Drop) {
            i.node().set_opa(o);
        }
    }
}

/// Carousel motion (prototype `mk().go()`): the outgoing content slides
/// `SLIDE` px and fades (180 ms, transform ease-in, opacity ease), then the
/// new content comes in from the other side (340 ms ease-out).
#[derive(Debug, Clone, Copy)]
pub struct Slide {
    pub start: u32,
    /// +1: content moves left (swipe left, `Direction::Next`).
    pub dir: f32,
    /// Where the content was when the slide started (after a drag).
    pub from_dx: f32,
    pub from_opa: f32,
}

/// Rubber band past the ends (0.25x) and the drag fade (prototype `mv`).
pub fn drag_offset(dx: f32, at_end: bool) -> (f32, f32) {
    let d = if at_end { dx * 0.25 } else { dx };
    (d, 1.0 - (dx.abs() / 220.0).min(0.45))
}

/// Spring back after a drag that did not swipe: transform .45s overshoot, opacity .3s.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    dx: Tween,
    opa: Tween,
}

impl Spring {
    pub fn new(now: u32, from_dx: f32, from_opa: f32) -> Spring {
        Spring { dx: Tween::new(now, 450, from_dx, 0.0, Ease::Overshoot), opa: Tween::new(now, 300, from_opa, 1.0, Ease::Ease) }
    }
    /// (dx, opa, finished)
    pub fn at(&self, now: u32) -> (f32, f32, bool) {
        (self.dx.at(now), self.opa.at(now), now >= self.dx.end_ms())
    }
}

/// Minimum horizontal drag for a swipe (prototype: 40 px).
pub const SWIPE_MIN: f32 = 40.0;

pub const SLIDE_OUT_MS: u32 = 180;
pub const SLIDE_IN_MS: u32 = 340;
const SLIDE_PX: f32 = 44.0;

impl Slide {
    /// (dx in prototype px for a factor-1 element, opacity, swapped, finished)
    pub fn at(&self, now: u32) -> (f32, f32, bool, bool) {
        let t = now.saturating_sub(self.start);
        if t < SLIDE_OUT_MS {
            let p = t as f32 / SLIDE_OUT_MS as f32;
            let to = -self.dir * SLIDE_PX;
            let dx = self.from_dx + (to - self.from_dx) * Ease::EaseIn.apply(p);
            (dx, self.from_opa * (1.0 - Ease::Ease.apply(p)), false, false)
        } else {
            let p = ((t - SLIDE_OUT_MS) as f32 / SLIDE_IN_MS as f32).min(1.0);
            (self.dir * SLIDE_PX * (1.0 - Ease::Out.apply(p)), Ease::Ease.apply(p), true, p >= 1.0)
        }
    }
}

/// Centre of the 240 x 292 prototype screen, in display px.
pub fn centre() -> Pt {
    Pt::new(pxf(120.0), pxf(146.0))
}

/// Centred text wrapped at word boundaries to `max_w` display px: one label
/// per line, `line_h` apart (CSS `line-height` in display px).
pub struct Paragraph {
    lines: Vec<Text>,
    font: Font,
    color: u32,
    top: i32,
    max_w: i32,
    line_h: i32,
}

impl Paragraph {
    pub fn new(font: Font, color: u32, top: i32, max_w: i32, line_h: i32) -> Paragraph {
        Paragraph { lines: Vec::new(), font, color, top, max_w, line_h }
    }

    /// Greedy word wrap.
    pub fn wrap(font: Font, text: &str, max_w: i32) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            match out.last_mut() {
                Some(l) if text_width(font, &format!("{l} {word}"), 0) <= max_w => {
                    l.push(' ');
                    l.push_str(word);
                }
                _ => out.push(word.to_owned()),
            }
        }
        out
    }

    pub fn set(&mut self, parent: &mut Node, text: &str) {
        let lines = Self::wrap(self.font, text, self.max_w);
        while self.lines.len() < lines.len() {
            self.lines.push(Text::new(parent, self.font, self.color));
        }
        let pad = (self.line_h - self.font.line_height) / 2;
        for (i, t) in self.lines.iter_mut().enumerate() {
            match lines.get(i) {
                Some(l) => {
                    t.set_text(l);
                    let x = (W - t.width()) / 2;
                    t.node().set_hidden(false);
                    t.node().set_pos(x, self.top + i as i32 * self.line_h + pad);
                }
                None => t.node().set_hidden(true),
            }
        }
    }

    pub fn set_color(&mut self, c: u32) {
        self.color = c;
        for t in &mut self.lines {
            t.set_color(c);
        }
    }

    pub fn apply(&mut self, f: impl Fn(&mut Node)) {
        for t in &mut self.lines {
            f(t.node());
        }
    }
}
