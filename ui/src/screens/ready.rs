//! Ready screen with the bean carousel (prototype `#s-ready`, `mk()`/`go()`).

use pull_core::ui::{BeanCard, CarouselPos, Direction, Problems};

use super::common::{baseline_line_height_1, breathe, BottomLine, NumberUnit};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, pxf, H, W};

/// Carousel timings from the prototype.
const OUT_MS: u32 = 180;
const IN_MS: u32 = 340;
const SLIDE: f32 = 44.0;
const PARALLAX: f32 = 0.55;
const COUNT_MS: u32 = 320;
const DOT_MS: u32 = 300;

struct Dot {
    node: Node,
    size: Tween,
    fill: Tween,
    ring: Tween,
}

struct Transition {
    start: u32,
    dir: f32,
    pending: Option<(BeanCard, CarouselPos)>,
}

pub struct ReadyScreen {
    pub root: Node,
    grab: Node,
    tag: Text,
    name: Text,
    origin: Text,
    weight: NumberUnit,
    dots: Vec<Dot>,
    hint: BottomLine,
    /// Baselines (display px) of tag, name, origin; dots row top.
    tag_y: i32,
    name_y: i32,
    origin_y: i32,
    dots_y: i32,
    bean: Option<BeanCard>,
    pos: CarouselPos,
    grams: Tween,
    trans: Option<Transition>,
    hint_since: u32,
    auto_stop: bool,
}

/// Prototype normal line height for a font (display px -> prototype px).
fn lh(t: &Text) -> f32 {
    t.font.line_height as f32 / crate::theme::SCALE
}

impl ReadyScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> ReadyScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        let grab = Node::rect(&mut root, (W - px(26.0)) / 2, px(7.0), px(26.0), px(3.0), px(2.0), color::HAIRLINE);
        let mut tag = Text::new(&mut root, fonts.small, color::MUTED);
        tag.set_letter_space((0.08 * px(11.0) as f32).round() as i32);
        let name = Text::new(&mut root, fonts.name, color::TEXT);
        let origin = Text::new(&mut root, fonts.body, color::MUTED);

        // Flex column, centred vertically (prototype px): tag, 6, name, 2,
        // origin, 14, weight (line-height 1, 56), 16, dots (6).
        let col = lh(&tag) + 6.0 + lh(&name) + 2.0 + lh(&origin) + 14.0 + 56.0 + 16.0 + 6.0;
        let top = (292.0 - col) / 2.0;
        let tag_top = top;
        let name_top = tag_top + lh(&tag) + 6.0;
        let origin_top = name_top + lh(&name) + 2.0;
        let weight_top = origin_top + lh(&origin) + 14.0;
        let dots_top = weight_top + 56.0 + 16.0;

        let weight = NumberUnit::new(&mut root, fonts.big, px(56.0), fonts.unit, "g", W / 2, px(weight_top));
        let hint = BottomLine::new(&mut root, fonts.body);
        let _ = baseline_line_height_1; // weight placement handled by NumberUnit
        ReadyScreen {
            root,
            grab,
            tag,
            name,
            origin,
            weight,
            dots: Vec::new(),
            hint,
            tag_y: px(tag_top),
            name_y: px(name_top),
            origin_y: px(origin_top),
            dots_y: px(dots_top),
            bean: None,
            pos: CarouselPos { index: 0, count: 0, anchor: 0 },
            grams: Tween::hold(0.0),
            trans: None,
            hint_since: 0,
            auto_stop: true,
        }
    }

    /// Show a bean without animation (entering the ready screen).
    pub fn show(&mut self, now: u32, bean: BeanCard, pos: CarouselPos, problems: Problems) {
        self.trans = None;
        self.grams = Tween::hold(bean.target_g as f32);
        self.fill(&bean);
        self.bean = Some(bean);
        self.set_dots(now, pos, false);
        self.set_problems(problems);
        self.hint_since = now;
        self.place(0.0, 1.0);
    }

    pub fn set_problems(&mut self, p: Problems) {
        self.auto_stop = p.auto_stop();
        let hint = if self.auto_stop { "Move the paddle left to start" } else { "No auto-stop: stop with the paddle" };
        self.hint.set(&mut self.root, None, hint);
        self.weight.set_num_color(if self.auto_stop { color::TEXT } else { color::MUTED });
    }

    /// Carousel move (`go(d)`): `Next` slides content to the left.
    pub fn go(&mut self, now: u32, bean: BeanCard, pos: CarouselPos, dir: Direction) {
        let d = match dir {
            Direction::Next => 1.0,
            Direction::Prev => -1.0,
        };
        self.trans = Some(Transition { start: now, dir: d, pending: Some((bean, pos)) });
    }

    fn fill(&mut self, b: &BeanCard) {
        self.tag.set_text(&b.tag);
        self.name.set_text(&b.name);
        self.origin.set_text(&b.origin);
    }

    fn set_dots(&mut self, now: u32, pos: CarouselPos, animate: bool) {
        while self.dots.len() < pos.count as usize {
            let node = Node::rect(&mut self.root, 0, 0, 1, 1, 0, color::DOT);
            self.dots.push(Dot { node, size: Tween::hold(4.0), fill: Tween::hold(0.0), ring: Tween::hold(0.0) });
        }
        let dur = if animate { DOT_MS } else { 0 };
        for (i, dot) in self.dots.iter_mut().enumerate() {
            let cur = i == pos.index as usize;
            let anchor_ring = !cur && i == pos.anchor as usize;
            let (size, fill, ring) = (if cur { 6.0 } else { 4.0 }, if cur { 1.0 } else { 0.0 }, if anchor_ring { 1.0 } else { 0.0 });
            dot.size = dot.size.retarget(now, size, dur, Ease::Ease);
            dot.fill = dot.fill.retarget(now, fill, dur, Ease::Ease);
            dot.ring = dot.ring.retarget(now, ring, dur, Ease::Ease);
            dot.node.set_hidden(i >= pos.count as usize);
        }
        self.pos = pos;
    }

    fn layout_dots(&mut self, now: u32) {
        let n = self.pos.count as usize;
        let sizes: Vec<f32> = self.dots.iter().take(n).map(|d| d.size.at(now)).collect();
        let total: f32 = sizes.iter().sum::<f32>() + 6.0 * (n.saturating_sub(1)) as f32;
        let mut x = 120.0 - total / 2.0;
        let row_mid = self.dots_y as f32 + pxf(3.0);
        for (dot, s) in self.dots.iter_mut().zip(sizes) {
            let d = pxf(s).round() as i32;
            dot.node.set_size(d, d);
            dot.node.set_radius(d);
            dot.node.set_pos(pxf(x).round() as i32, (row_mid - d as f32 / 2.0).round() as i32);
            let (f, r) = (dot.fill.at(now), dot.ring.at(now));
            // Current: text colour. Anchor (not current): hollow muted ring. Others: #3a3936.
            let bg = color::mix(color::DOT, color::TEXT, f);
            dot.node.set_bg(bg, 1.0 - r * (1.0 - f));
            dot.node.set_border(if r > 0.01 { px(1.0).max(1) } else { 0 }, color::MUTED);
            x += s + 6.0;
        }
    }

    /// Place the sliding texts: `dx` in prototype px for the name (tag and
    /// origin move at 0.55x), `opa` for all three.
    fn place(&mut self, dx: f32, opa: f32) {
        for (t, top, f) in [
            (&mut self.tag, self.tag_y, PARALLAX),
            (&mut self.name, self.name_y, 1.0),
            (&mut self.origin, self.origin_y, PARALLAX),
        ] {
            let x = (W - t.width()) / 2;
            t.node().set_pos(x, top);
            t.node().set_translate(pxf(dx * f), 0.0);
            t.node().set_opa(opa);
        }
    }

    pub fn update(&mut self, now: u32) {
        if let Some(tr) = &mut self.trans {
            let t = now.saturating_sub(tr.start);
            let d = tr.dir;
            if t < OUT_MS {
                // Outgoing: transform .18s ease-in, opacity .18s ease.
                let p = t as f32 / OUT_MS as f32;
                let dx = -d * SLIDE * Ease::EaseIn.apply(p);
                let o = 1.0 - Ease::Ease.apply(p);
                self.place(dx, o);
            } else {
                if let Some((bean, pos)) = tr.pending.take() {
                    let at = tr.start + OUT_MS;
                    self.fill(&bean);
                    let from = self.grams.at(at);
                    self.grams = Tween::new(at, COUNT_MS, from, bean.target_g as f32, Ease::OutCubic);
                    self.bean = Some(bean);
                    self.set_dots(at, pos, true);
                }
                let p = ((t - OUT_MS) as f32 / IN_MS as f32).min(1.0);
                let dx = d * SLIDE * (1.0 - Ease::Out.apply(p));
                let o = Ease::Ease.apply(p);
                self.place(dx, o);
                if p >= 1.0 {
                    self.trans = None;
                }
            }
        } else {
            self.place(0.0, 1.0);
        }
        self.weight.set(&format!("{}", self.grams.at(now).round() as i32));
        self.layout_dots(now);
        self.hint.set_opa(breathe(2600, self.hint_since, now));
        let _ = &self.grab;
    }
}
