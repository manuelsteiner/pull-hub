//! Ready screen with the bean carousel (prototype `#s-ready`, `mk()`/`go()`).

use std::sync::Arc;

use pull_core::bag::{BagImage, MAX_H, MAX_W};
use pull_core::ui::{BeanCard, CarouselPos, Direction, Problems};

use super::common::{breathe, drag_offset, BottomLine, NumberUnit, Slide, Spring, SLIDE_OUT_MS, SWIPE_MIN};
use super::status::StatusRow;
use crate::fonts::Fonts;
use crate::lvx::{Node, Text, VCanvas};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, pxf, H, W};

/// Carousel timings from the prototype (slide timings in `common::Slide`).
const PARALLAX: f32 = 0.55;
const COUNT_MS: u32 = 320;
const DOT_MS: u32 = 300;
/// The bag shows this long after the ready screen appears or the last swipe,
/// then turns into the grams (design spec, "the bag while choosing").
const BAG_HOLD_MS: u32 = 800;
const BAG_MORPH_MS: u32 = 400;
/// The bag ends a little smaller as it fades; the grams start a little smaller.
const BAG_END_SCALE: f32 = 0.86;
const GRAMS_START_SCALE: f32 = 0.9;

struct Dot {
    node: Node,
    size: Tween,
    fill: Tween,
    ring: Tween,
}

struct Transition {
    slide: Slide,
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
    /// The next shot is manual (tap on the target weight).
    manual: bool,
    /// Top of the target weight row (display px), for its tap area.
    weight_y: i32,
    pub status: StatusRow,
    /// Live drag offset (prototype px) and the spring back after it.
    drag: Option<f32>,
    spring: Option<Spring>,
    /// Where the content was left by the last drag (start of the next slide).
    rest: (f32, f32),
    /// The current bean's bag in the target's slot, and when it starts
    /// turning into the grams.
    bag: VCanvas,
    bag_img: Option<Arc<BagImage>>,
    bag_until: u32,
    /// Last drawn bag scale and grams (opacity, scale), to skip redundant redraws.
    bag_scale: Option<f32>,
    grams_look: Option<(f32, f32)>,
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
        // The bag's box is centred on the weight row.
        let bag_y = px(weight_top + 28.0) - MAX_H as i32 / 2;
        let mut bag = VCanvas::new(&mut root, (W - MAX_W as i32) / 2, bag_y, MAX_W, MAX_H);
        bag.node().set_hidden(true);
        let hint = BottomLine::new(&mut root, fonts.body);
        let status = StatusRow::new(&mut root, fonts);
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
            manual: false,
            weight_y: px(weight_top),
            status,
            drag: None,
            spring: None,
            rest: (0.0, 1.0),
            bag,
            bag_img: None,
            bag_until: 0,
            bag_scale: None,
            grams_look: None,
        }
    }

    /// Show a bean without animation (entering the ready screen).
    pub fn show(&mut self, now: u32, bean: BeanCard, pos: CarouselPos, problems: Problems) {
        self.trans = None;
        self.drag = None;
        self.spring = None;
        self.rest = (0.0, 1.0);
        self.grams = Tween::hold(bean.target_g as f32);
        self.set_bag(now, bean.bag.clone());
        self.fill(&bean);
        self.bean = Some(bean);
        self.set_dots(now, pos, false);
        self.manual = false; // the logic sends `Manual(true)` after `Ready` when armed
        self.set_problems(now, problems);
        self.hint_since = now;
        self.place(0.0, 1.0);
    }

    /// Show `img` in the target's slot from `at`; `None` shows the grams.
    fn set_bag(&mut self, at: u32, img: Option<Arc<BagImage>>) {
        self.bag_img = img;
        self.bag_until = at + BAG_HOLD_MS;
        self.bag_scale = None;
    }

    /// Progress of the bag turning into the grams (0 = bag, 1 = grams).
    fn bag_progress(&self, now: u32) -> f32 {
        if self.bag_img.is_none() {
            return 1.0;
        }
        Ease::Ease.apply((now.saturating_sub(self.bag_until) as f32 / BAG_MORPH_MS as f32).min(1.0))
    }

    /// A tap on the slot while the bag shows: turn it into the grams now.
    /// Returns whether the tap was used for that.
    pub fn skip_bag(&mut self, now: u32) -> bool {
        if self.bag_img.is_some() && now < self.bag_until {
            self.bag_until = now;
            return true;
        }
        false
    }

    pub fn set_problems(&mut self, now: u32, p: Problems) {
        self.status.set(now, p);
        self.auto_stop = p.auto_stop();
        self.show_stop();
    }

    /// Manual next shot on or off: the target stays (it is still the aim) but
    /// turns muted, like without auto-stop, and the hint says so.
    pub fn set_manual(&mut self, on: bool) {
        self.manual = on;
        self.show_stop();
    }

    pub fn manual(&self) -> bool {
        self.manual
    }

    fn show_stop(&mut self) {
        let hint = match (self.auto_stop, self.manual) {
            (false, _) => "No auto-stop: stop with the paddle",
            (true, true) => "Manual: stop with the paddle",
            (true, false) => "Move the paddle left to start",
        };
        self.hint.set(&mut self.root, None, hint);
        let stops = self.auto_stop && !self.manual;
        self.weight.set_num_color(if stops { color::TEXT } else { color::MUTED });
    }

    /// Whether a tap at (x, y) is on the target weight (generous: the whole
    /// middle of the row, number and unit, with room above and below).
    pub fn target_hit(&self, x: i32, y: i32) -> bool {
        let (top, bottom) = (self.weight_y - px(10.0), self.weight_y + px(56.0 + 10.0));
        (x - W / 2).abs() <= px(70.0) && (top..bottom).contains(&y)
    }

    /// Carousel move (`go(d)`): `Next` slides content to the left.
    pub fn go(&mut self, now: u32, bean: BeanCard, pos: CarouselPos, dir: Direction) {
        let d = match dir {
            Direction::Next => 1.0,
            Direction::Prev => -1.0,
        };
        let (from_dx, from_opa) = self.rest;
        self.drag = None;
        self.spring = None;
        self.trans = Some(Transition { slide: Slide { start: now, dir: d, from_dx, from_opa }, pending: Some((bean, pos)) });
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

    fn at_end(&self, dx: f32) -> bool {
        (dx > 0.0 && self.pos.index == 0) || (dx < 0.0 && self.pos.index + 1 >= self.pos.count)
    }

    /// The finger moved the carousel by `dx` display px.
    pub fn drag(&mut self, dx: i32) {
        if self.trans.is_none() {
            self.spring = None;
            self.drag = Some(dx as f32 / crate::theme::SCALE);
        }
    }

    /// The finger lifted. Returns the swipe direction if it was one (the
    /// logic answers with `ShowBean`), otherwise springs back.
    pub fn release(&mut self, now: u32, dx: i32) -> Option<Direction> {
        let d = self.drag.take()?;
        let dxp = dx as f32 / crate::theme::SCALE;
        if dxp.abs() > SWIPE_MIN && !self.at_end(dxp) {
            return Some(if dxp < 0.0 { Direction::Next } else { Direction::Prev });
        }
        let (from, o) = drag_offset(d, self.at_end(d));
        self.spring = Some(Spring::new(now, from, o));
        None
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
        let (dx, o) = self.update_slide(now);
        self.update_bag(now, dx, o);
        self.status.update(now);
        self.weight.set(&format!("{}", self.grams.at(now).round() as i32));
        self.layout_dots(now);
        self.hint.set_opa(breathe(2600, self.hint_since, now));
        let _ = &self.grab;
    }

    /// The bag in the slot: it slides with the name, waits while the finger is
    /// on the carousel, then shrinks and fades while the grams grow into place.
    fn update_bag(&mut self, now: u32, dx: f32, o: f32) {
        if self.bag_img.is_some() && (self.drag.is_some() || self.spring.is_some()) && now < self.bag_until {
            self.bag_until = now + BAG_HOLD_MS;
        }
        let p = self.bag_progress(now);
        // Sliding to a bean with a bag: the old grams leave with the texts.
        let leaving = self.trans.as_ref().and_then(|t| t.pending.as_ref()).is_some_and(|(b, _)| b.bag.is_some());
        let grams = (p * if leaving { o } else { 1.0 }, GRAMS_START_SCALE + (1.0 - GRAMS_START_SCALE) * p);
        if self.grams_look != Some(grams) {
            self.grams_look = Some(grams);
            self.weight.node().set_opa(grams.0);
            self.weight.transform(0.0, grams.1);
        }
        match &self.bag_img {
            Some(img) if p < 1.0 => {
                let s = 1.0 - (1.0 - BAG_END_SCALE) * p;
                if self.bag_scale != Some(s) {
                    self.bag_scale = Some(s);
                    let img = img.clone();
                    self.bag.image(img.w as usize, img.h as usize, &img.bgra, s, 1.0);
                    self.bag.commit();
                }
                let n = self.bag.node();
                n.set_hidden(false);
                n.set_translate(pxf(dx), 0.0);
                n.set_opa(o * (1.0 - p));
            }
            _ => self.bag.node().set_hidden(true),
        }
    }

    /// Carousel slide, drag or spring: places the texts and returns the
    /// offset and opacity it used (prototype px, 0..1).
    fn update_slide(&mut self, now: u32) -> (f32, f32) {
        if let Some(tr) = &mut self.trans {
            let (dx, o, swapped, finished) = tr.slide.at(now);
            if swapped {
                if let Some((bean, pos)) = tr.pending.take() {
                    let at = tr.slide.start + SLIDE_OUT_MS;
                    self.fill(&bean);
                    if bean.bag.is_some() {
                        // The bag covers the change; the grams appear already set.
                        self.grams = Tween::hold(bean.target_g as f32);
                    } else {
                        let from = self.grams.at(at);
                        self.grams = Tween::new(at, COUNT_MS, from, bean.target_g as f32, Ease::OutCubic);
                    }
                    self.set_bag(at, bean.bag.clone());
                    self.bean = Some(bean);
                    self.set_dots(at, pos, true);
                }
            }
            self.place(dx, o);
            if finished {
                self.trans = None;
                self.rest = (0.0, 1.0);
            }
            (dx, o)
        } else if let Some(dx) = self.drag {
            let (d, o) = drag_offset(dx, self.at_end(dx));
            self.rest = (d, o);
            self.place(d, o);
            (d, o)
        } else if let Some(sp) = self.spring {
            let (d, o, done) = sp.at(now);
            self.place(d, o);
            if done {
                self.spring = None;
                self.rest = (0.0, 1.0);
            }
            (d, o)
        } else {
            self.place(self.rest.0, self.rest.1);
            self.rest
        }
    }
}
