//! Ready screen with the bean carousel (prototype `#s-ready`, `mk()`/`go()`).

use std::sync::Arc;

use pull_core::bag::{BagImage, MAX_H, MAX_W};
use pull_core::ui::{BeanCard, CarouselPos, Direction, MachineLine, Notice, Problems};

use super::common::{breathe, drag_offset, BottomLine, IconKind, NumberUnit, Slide, Spring, SLIDE_OUT_MS, SWIPE_MIN};
use super::fill::{self, HoldFill};
use super::logo::{Logo, Renderer, CREMA_DASH, OUTLINE_DASH};
use super::status::StatusRow;
use crate::fonts::Fonts;
use crate::lvx::{Node, Text, VCanvas};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, pxf, H, W};

/// Carousel timings from the prototype (slide timings in `common::Slide`).
/// The whole column (tag, name, origin, bag or grams) moves as one card.
const DOT_MS: u32 = 300;
/// The bag shows this long after the ready screen appears or the last swipe,
/// then turns into the grams (design spec, "the bag while choosing").
const BAG_HOLD_MS: u32 = 800;
const BAG_MORPH_MS: u32 = 400;
/// The bag ends a little smaller as it fades; the grams start a little smaller.
const BAG_END_SCALE: f32 = 0.86;
const GRAMS_START_SCALE: f32 = 0.9;
/// A new hint rises into place in this long.
const MORPH_MS: u32 = 300;
/// A notice ("Move the paddle back first") stays this long.
const NOTICE_MS: u32 = 4_000;
/// The bean column and the standby screen swap in this long: one fades
/// out in the first half, the other in during the second (no overlap).
const STANDBY_FADE_MS: u32 = 600;
/// Hold to wake draws the drop like the wake animation (outline over the
/// dim drop, then the crema curve; no fill disc): nothing for a tap, then
/// drawn in this long. Let go early and it unwinds.
const WAKE_DELAY_MS: u32 = 150;
const WAKE_HOLD_MS: f32 = 900.0;
const WAKE_BACK_MS: f32 = 300.0;
/// The wake animation's proportions (outline 1.4 s, crema 1 s from 0.8 s,
/// of 1.8 s).
const WAKE_OUTLINE_END: f32 = 1.4 / 1.8;
const WAKE_CREMA_START: f32 = 0.8 / 1.8;
/// Drawn: the number warms to crema in this long, then the bean column
/// comes back (once the Micra reports it is on).
const WAKE_WARM_MS: u32 = 600;
/// The finished drop stays this long before the bean column comes back
/// (about as long as the wake animation shows the whole logo).
const WAKE_SHOW_MS: u32 = 1_000;
/// The standby drop's width (prototype px; the logo's viewBox is 64 x 72).
const SB_DROP_W: f32 = 36.0;
/// A release below this progress still counts as a tap.
const WAKE_TAP_MAX: f32 = 0.2;

/// What a hold that covered the screen asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldDone {
    /// Start a shot (hold to start).
    Start,
    /// Wake the Micra (the standby screen).
    Wake,
}

pub fn notice_text(n: Notice) -> &'static str {
    match n {
        Notice::Busy => "The Stopper is busy, try again",
        Notice::PaddleOn => "Move the paddle back first",
        Notice::NoScale => "No scale: start with the paddle",
        Notice::ManualArmed => "Manual is on: start with the paddle",
        Notice::Refused => "The Stopper refused to start",
        Notice::NoAnswer => "No answer from the Stopper",
        Notice::NoWater => "No water: is the machine on?",
    }
}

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
    /// The ShotStopper takes remote starts: holding anywhere fills the
    /// screen and starts the shot.
    fill: HoldFill,
    hold: bool,
    /// The Micra heating, just ready, or in standby: said on the bottom line
    /// (no shot until it is hot anyway).
    machine: Option<MachineLine>,
    notice: Option<(Notice, u32)>,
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
    /// Last drawn bag scale and grams (opacity, scale, offset), to skip redundant redraws.
    bag_scale: Option<f32>,
    grams_look: Option<(f32, f32, f32)>,
    /// The Micra in standby (with its boiler's last reading): the standby
    /// screen shows in place of the bean column (`docs/micra.md`).
    standby: Option<Option<u16>>,
    /// The bean column's opacity (it fades out in the first half of the look).
    col_opa: f32,
    /// 0: the bean column, 1: the standby screen.
    look: Tween,
    sb: Node,
    sb_logo: Logo,
    sb_temp: NumberUnit,
    /// Hold to wake: progress (0..1), the finger down since, last advanced.
    wake_p: f32,
    wake_down: Option<u32>,
    wake_last: u32,
    /// When the drop was fully drawn: the number warms.
    waking: Option<u32>,
    /// Last applied standby look (opacity, outline and crema offsets, warmth).
    sb_drawn: Option<(f32, f32, f32, f32)>,
}

/// Prototype normal line height for a font (display px -> prototype px).
fn lh(t: &Text) -> f32 {
    t.font.line_height as f32 / crate::theme::SCALE
}

impl ReadyScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> ReadyScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        // First, so it lies under everything else.
        let fill = HoldFill::new(&mut root, fill::START);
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
        // The standby screen (`design/mockups/standby.html`, G): the drop at rest,
        // the boiler cooling, "Micra in standby". Column (prototype px): drop
        // SB_DROP_W wide, 18, number (line-height 1, 56), 10, label.
        let mut sb = Node::container(&mut root, 0, 0, W, H);
        let mut sb_label = Text::new(&mut sb, fonts.body13, color::MUTED);
        sb_label.set_text("Micra in standby");
        let drop_h = SB_DROP_W * 72.0 / 64.0;
        let scol = drop_h + 18.0 + 56.0 + 10.0 + lh(&sb_label);
        let stop = (292.0 - scol) / 2.0;
        // The same stroke on screen as the wake logo's (1.5 at 64 wide).
        // Vector: it draws the dim drop as a track under the outline.
        let mut sb_logo = Logo::new(&mut sb, Renderer::Vector, pxf(120.0 - SB_DROP_W / 2.0), pxf(stop), pxf(SB_DROP_W), 1.5 * 64.0 / SB_DROP_W);
        sb_logo.track_color = Some(color::DIM);
        let sb_temp = NumberUnit::new(&mut sb, fonts.big, px(56.0), fonts.unit, "\u{b0}C", W / 2, px(stop + drop_h + 18.0));
        let label_y = px(stop + drop_h + 18.0 + 56.0 + 10.0);
        let lx = (W - sb_label.width()) / 2;
        sb_label.node().set_pos(lx, label_y);
        sb.set_hidden(true);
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
            fill,
            hold: false,
            machine: None,
            notice: None,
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
            standby: None,
            col_opa: 1.0,
            look: Tween::hold(0.0),
            sb,
            sb_logo,
            sb_temp,
            wake_p: 0.0,
            wake_down: None,
            wake_last: 0,
            waking: None,
            sb_drawn: None,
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
        self.hold = false; // and `HoldToStart` after `Ready`
        self.notice = None;
        self.fill.reset();
        self.set_problems(now, problems);
        // Entering the screen: the hint is already in place, no rise.
        self.hint_since = now.saturating_sub(MORPH_MS);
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
        self.show_stop(now);
    }

    /// Manual next shot on or off: the target stays (it is still the aim) but
    /// turns muted, like without auto-stop, and the hint says so.
    pub fn set_manual(&mut self, now: u32, on: bool) {
        self.manual = on;
        self.show_stop(now);
    }

    pub fn manual(&self) -> bool {
        self.manual
    }

    /// The ShotStopper takes remote starts: holding anywhere starts a shot.
    pub fn set_hold(&mut self, now: u32, on: bool) {
        self.hold = on;
        if !on {
            self.fill.drain(now);
        }
        self.show_stop(now);
    }

    /// Finger down at (x, y): starts the fill when holding starts shots,
    /// or draws the drop on the standby screen.
    pub fn hold_press(&mut self, now: u32, x: i32, y: i32) {
        if self.standby.is_some() {
            if self.waking.is_none() {
                self.advance_wake(now);
                self.wake_down = Some(now);
                self.wake_last = now;
            }
        } else if self.hold {
            self.fill.press(now, x, y);
        }
    }

    /// Finger up or away (a drag). Returns whether the touch was short
    /// enough to still count as a tap.
    pub fn hold_release(&mut self, now: u32) -> bool {
        if self.wake_down.is_some() {
            self.advance_wake(now);
            self.wake_down = None;
            return self.wake_p < WAKE_TAP_MAX;
        }
        self.fill.release(now)
    }

    /// Hold to wake: draws while held (after the tap delay), unwinds when let go.
    fn advance_wake(&mut self, now: u32) {
        if self.waking.is_some() {
            return;
        }
        match self.wake_down {
            Some(d) => {
                let from = self.wake_last.max(d + WAKE_DELAY_MS);
                if now > from {
                    self.wake_p = (self.wake_p + (now - from) as f32 / WAKE_HOLD_MS).min(1.0);
                }
            }
            None => self.wake_p = (self.wake_p - now.saturating_sub(self.wake_last) as f32 / WAKE_BACK_MS).max(0.0),
        }
        self.wake_last = now;
    }

    pub fn hold(&self) -> bool {
        self.hold
    }

    /// The Micra's line on the bottom line (`None`: the usual hint). In
    /// standby the standby screen takes the bean column's place.
    pub fn set_machine(&mut self, now: u32, line: Option<MachineLine>) {
        self.machine = line;
        let standby = match line {
            Some(MachineLine::Standby { current }) => Some(current),
            _ => None,
        };
        match (self.standby.is_some(), standby) {
            (false, Some(_)) => {
                // Into standby (or back, when waking did not take).
                self.waking = None;
                self.wake_p = 0.0;
                self.wake_down = None;
                self.wake_last = now;
                self.fill.drain(now);
                self.look = self.look.retarget(now, 1.0, STANDBY_FADE_MS, Ease::Ease);
            }
            (true, None) => {
                // Awake: once the number has warmed, if it was held.
                self.wake_down = None;
                let at = self.waking.map_or(now, |w| (w + WAKE_SHOW_MS).max(now));
                self.look = Tween::new(at, STANDBY_FADE_MS, self.look.at(now), 0.0, Ease::Ease);
            }
            _ => {}
        }
        if let Some(c) = standby {
            match c {
                Some(t) => {
                    self.sb_temp.set(&t.to_string());
                    self.sb_temp.node().set_hidden(false);
                }
                // No reading: no number rather than a made-up one.
                None => self.sb_temp.node().set_hidden(true),
            }
        }
        self.standby = standby;
        self.show_stop(now);
    }

    /// The standby screen shows (or is on its way in).
    pub fn in_standby(&self) -> bool {
        self.standby.is_some()
    }

    /// A hub start did not happen: say why for a few seconds.
    pub fn notice(&mut self, now: u32, n: Notice) {
        self.notice = Some((n, now));
        self.fill.drain(now);
        self.show_stop(now);
    }

    fn show_stop(&mut self, now: u32) {
        let hint = match (self.auto_stop, self.manual, self.hold) {
            (false, _, _) => "No auto-stop: stop with the paddle",
            (true, true, _) => "Manual: stop with the paddle",
            (true, false, true) => "Move paddle or hold to start",
            (true, false, false) => "Move the paddle left to start",
        };
        let notice = self.notice.filter(|(_, at)| now < at + NOTICE_MS).map(|(n, _)| n);
        let heating;
        let (icon, text, c) = match (notice, self.machine) {
            (Some(n), _) => (None, notice_text(n), color::AMBER),
            (None, Some(MachineLine::Heating { current, target })) => {
                heating = format!("Heating {current} \u{2192} {target} \u{b0}C");
                (Some(IconKind::MachineHeating), heating.as_str(), color::CREMA)
            }
            (None, Some(MachineLine::Ready)) => (Some(IconKind::MachineReady), "Ready", color::GREEN),
            (None, Some(MachineLine::Standby { .. })) => (None, "Hold to wake", color::MUTED),
            (None, None) => (None, hint, color::MUTED),
        };
        let changed = self.hint.text.text() != text;
        // Only the number counts up while it heats: no rise for each degree.
        let rise = changed && !(matches!(self.machine, Some(MachineLine::Heating { .. })) && self.hint.text.text().starts_with("Heating"));
        if changed {
            self.hint.set(&mut self.root, icon, text);
            if rise {
                self.hint_since = now;
            }
        }
        self.hint.text.set_color(c);
        let stops = self.auto_stop && !self.manual;
        self.weight.set_num_color(if stops { color::TEXT } else { color::MUTED });
    }

    /// The hint (it rises in when it changes, then breathes) and the fill.
    /// Returns true once when the fill covered the screen.
    fn update_hint(&mut self, now: u32) -> bool {
        if let Some((_, at)) = self.notice {
            if now >= at + NOTICE_MS {
                self.notice = None;
                self.show_stop(now);
            }
        }
        let text = Ease::Ease.apply((now.saturating_sub(self.hint_since) as f32 / MORPH_MS as f32).min(1.0));
        // The text breathes once it is in (a notice holds still).
        // Shifted half a period so the breathing starts at full opacity.
        let b = if self.notice.is_some() { 1.0 } else { breathe(2600, (self.hint_since + MORPH_MS).saturating_sub(1300), now) };
        self.hint.set_opa(text * if text >= 1.0 { b } else { 1.0 });
        self.hint.text.node().set_translate(0.0, pxf(6.0 * (1.0 - text)));
        self.fill.update(now)
    }

    /// Whether a tap at (x, y) is on the target weight (generous: the whole
    /// middle of the row, number and unit, with room above and below).
    pub fn target_hit(&self, x: i32, y: i32) -> bool {
        if self.standby.is_some() {
            return false;
        }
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
        if self.trans.is_none() && self.standby.is_none() {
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

    /// Place the sliding texts: `dx` in prototype px, `opa` for all three
    /// (the bag and the grams follow in `update_bag`).
    fn place(&mut self, dx: f32, opa: f32) {
        let opa = opa * self.col_opa;
        for (t, top) in [(&mut self.tag, self.tag_y), (&mut self.name, self.name_y), (&mut self.origin, self.origin_y)] {
            let x = (W - t.width()) / 2;
            t.node().set_pos(x, top);
            t.node().set_translate(pxf(dx), 0.0);
            t.node().set_opa(opa);
        }
    }

    /// Returns once what a hold that covered the screen asked for.
    pub fn update(&mut self, now: u32) -> Option<HoldDone> {
        let look = self.look.at(now);
        self.col_opa = ((0.5 - look) * 2.0).clamp(0.0, 1.0);
        let (dx, o) = self.update_slide(now);
        self.update_bag(now, dx, o);
        self.status.update(now);
        self.weight.set(&format!("{}", self.grams.at(now).round() as i32));
        self.layout_dots(now);
        self.update_standby(now, look);
        let _ = &self.grab;
        let start = self.update_hint(now);
        if self.standby.is_some() && self.waking.is_none() {
            self.advance_wake(now);
            if self.wake_down.is_some() && self.wake_p >= 1.0 {
                // Drawn: the number warms, the Micra is switched on.
                self.wake_down = None;
                self.waking = Some(now);
                self.show_stop(now);
                return Some(HoldDone::Wake);
            }
        }
        start.then_some(HoldDone::Start)
    }

    /// The standby screen: its opacity, the drop (dim; held, its outline
    /// draws over it and then its crema curve, as when the hub wakes) and the
    /// number (dim; warms to crema once drawn).
    fn update_standby(&mut self, now: u32, look: f32) {
        let p = self.wake_p;
        let ol = OUTLINE_DASH * (1.0 - Ease::Ease.apply((p / WAKE_OUTLINE_END).min(1.0)));
        let c = CREMA_DASH * (1.0 - Ease::Ease.apply(((p - WAKE_CREMA_START) / (1.0 - WAKE_CREMA_START)).clamp(0.0, 1.0)));
        let warm = self.waking.map_or(0.0, |w| Tween::new(w, WAKE_WARM_MS, 0.0, 1.0, Ease::Ease).at(now));
        // Faded out: back to rest for next time.
        if look <= 0.0 && self.standby.is_none() {
            self.waking = None;
            self.wake_p = 0.0;
        }
        let key = (look, ol, c, warm);
        if self.sb_drawn == Some(key) {
            return;
        }
        self.sb_drawn = Some(key);
        let o = ((look - 0.5) * 2.0).clamp(0.0, 1.0);
        self.sb.set_hidden(o <= 0.0);
        self.sb.set_opa(o);
        self.sb_logo.draw(ol, c);
        self.sb_temp.set_num_color(color::mix(color::DIM, color::CREMA, warm));
        for d in &mut self.dots {
            d.node.set_opa(self.col_opa);
        }
    }

    /// The bag and the grams slide with the card. The bag waits while the
    /// finger is on the carousel, then shrinks and fades while the grams grow
    /// into place.
    fn update_bag(&mut self, now: u32, dx: f32, o: f32) {
        if self.bag_img.is_some() && (self.drag.is_some() || self.spring.is_some()) && now < self.bag_until {
            self.bag_until = now + BAG_HOLD_MS;
        }
        let p = self.bag_progress(now);
        let o = o * self.col_opa;
        let grams = (p * o, GRAMS_START_SCALE + (1.0 - GRAMS_START_SCALE) * p, dx);
        if self.grams_look != Some(grams) {
            self.grams_look = Some(grams);
            self.weight.node().set_opa(grams.0);
            self.weight.transform(0.0, grams.1);
            self.weight.node().set_translate(pxf(dx), 0.0);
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
                    // The grams slide in with the card (no counting).
                    self.grams = Tween::hold(bean.target_g as f32);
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
