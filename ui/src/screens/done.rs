//! Done screen (prototype `#s-done`, `countdown()`).

use pull_core::ui::{Direction, PullCurve, SaveState};

use super::common::{centre, drag_offset, NumberUnit, Rise, Slide, Spring, SWIPE_MIN};
use super::logo::{Logo, Renderer, CREMA_DASH, OUTLINE_DASH};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text, VCanvas};
use crate::motion::{Ease, Tween};
use crate::path::{Affine, Path, Pt};
use crate::theme::{color, paths, px, pxf, H, W};

/// Check mark (16 x 16 viewBox) drawn in with `stroke-dasharray: 18`.
struct Check {
    canvas: VCanvas,
    path: Path,
    color: u32,
    /// The last offset and colour drawn: the same again is skipped.
    drawn: Option<(f32, u32)>,
}

impl Check {
    fn new(parent: &mut Node) -> Check {
        let size = px(16.0) as u32 + 2;
        let s = pxf(1.0);
        let path = Path::parse(paths::CHECK).transformed(&Affine::translate(1.0, 1.0).then(&Affine::scale(s)));
        Check { canvas: VCanvas::new(parent, 0, 0, size, size), path, color: color::GREEN, drawn: None }
    }
    fn draw(&mut self, offset: f32) {
        if self.drawn == Some((offset, self.color)) {
            return;
        }
        self.drawn = Some((offset, self.color));
        let k = crate::theme::SCALE;
        let pieces = self.path.subpaths[0].dashed(&[18.0 * k], offset * k);
        self.canvas.clear();
        self.canvas.stroke(&pieces, 1.5 * k, self.color, 1.0);
        self.canvas.commit();
    }
}

/// The shot's weight (crema) and flow (muted) as two lines without axes under
/// the Saved row, drawn in from the left at the shot's own pace (Settings:
/// Pull curve). Each line is scaled to its own maximum.
///
/// Both lines are drawn once, whole, into a canvas when the screen shows; a
/// clipping container in front of it widens to reveal them. Drawing the
/// lines every frame cost 25-35 ms on the board (the vector canvas) or made
/// LVGL redraw ~100k px a frame (`lv_line`).
struct Trend {
    /// Clips the canvas; its width is how far the lines have drawn in.
    clip: Node,
    canvas: VCanvas,
    /// The weight line's head while it draws: a small crema dot.
    head: Node,
    /// The weight line in canvas px, for the head.
    weight: Vec<Pt>,
    /// The last width revealed (display px): the same again is skipped.
    drawn: Option<i32>,
}

/// The strip (design px): 160 x 42, its top 192 px down with the texts 26 px
/// up; the canvas has room around it for the line ends.
const TREND_X: f32 = 40.0;
const TREND_Y: f32 = 192.0;
const TREND_W: f32 = 160.0;
const TREND_H: f32 = 42.0;
const TREND_PAD: f32 = 2.0;
/// The head's diameter (design px).
const TREND_HEAD: f32 = 4.0;
/// With the strip, the time, the details and the Saved row sit this much higher.
const TREND_UP: f32 = 26.0;
/// The lines draw in from here, over this long (ms after the screen shows),
/// then stay whole to the end of the countdown.
const TREND_AT: u32 = 700;
const TREND_MS: u32 = 4_400;

impl Trend {
    fn new(parent: &mut Node) -> Trend {
        let w = pxf(TREND_W + 2.0 * TREND_PAD).ceil() as u32;
        let h = pxf(TREND_H + 2.0 * TREND_PAD).ceil() as u32;
        let (x, y) = (pxf(TREND_X - TREND_PAD).round() as i32, pxf(TREND_Y - TREND_PAD).round() as i32);
        let mut clip = Node::container(parent, x, y, 0, h as i32);
        let canvas = VCanvas::new(&mut clip, 0, 0, w, h);
        clip.set_hidden(true);
        let d = px(TREND_HEAD);
        let mut head = Node::rect(parent, 0, 0, d, d, d, color::CREMA);
        head.set_hidden(true);
        Trend { clip, canvas, head, weight: Vec::new(), drawn: None }
    }

    /// The shot's lines (`None`: no strip). Draws them, whole, hidden.
    fn set(&mut self, curve: Option<&PullCurve>) {
        self.drawn = None;
        self.clip.set_size(0, self.clip_h());
        self.head.set_hidden(true);
        let Some(c) = curve else {
            self.weight.clear();
            self.clip.set_hidden(true);
            return;
        };
        let line = |v: &[u16]| -> Vec<Pt> {
            let max = f32::from(v.iter().copied().max().unwrap_or(0).max(1));
            let n = (v.len().max(2) - 1) as f32;
            v.iter()
                .enumerate()
                .map(|(i, &y)| Pt::new(pxf(TREND_PAD + TREND_W * i as f32 / n), pxf(TREND_PAD + TREND_H - TREND_H * f32::from(y) / max)))
                .collect()
        };
        self.weight = line(&c.weight);
        let flow = line(&c.flow);
        let k = crate::theme::SCALE;
        self.canvas.clear();
        self.canvas.stroke(&[flow], 1.0 * k, color::MUTED, 1.0);
        self.canvas.stroke(&[self.weight.clone()], 1.5 * k, color::CREMA, 1.0);
        self.canvas.commit();
        self.clip.set_hidden(false);
    }

    fn clip_h(&self) -> i32 {
        pxf(TREND_H + 2.0 * TREND_PAD).ceil() as i32
    }

    fn shown(&self) -> bool {
        !self.weight.is_empty()
    }

    /// Reveal up to `p` (0..=1) of the way across.
    fn draw(&mut self, p: f32) {
        if !self.shown() {
            return;
        }
        // The line's cut in canvas px; at the end the whole canvas (line caps).
        let cut = pxf(TREND_PAD + TREND_W * p);
        let w = if p >= 1.0 { self.canvas.width() as i32 } else { cut.round() as i32 };
        if self.drawn == Some(w) {
            return;
        }
        self.drawn = Some(w);
        self.clip.set_size(w, self.clip_h());
        let head = (p > 0.0 && p < 1.0).then(|| upto(&self.weight, cut).last().copied()).flatten();
        match head {
            Some(e) => {
                let r = pxf(TREND_HEAD) / 2.0;
                let (x0, y0) = (pxf(TREND_X - TREND_PAD).round(), pxf(TREND_Y - TREND_PAD).round());
                self.head.set_pos((x0 + e.x - r).round() as i32, (y0 + e.y - r).round() as i32);
                self.head.set_hidden(false);
            }
            None => self.head.set_hidden(true),
        }
    }
}

/// The part of a line left of `x`, ending exactly at `x`.
fn upto(line: &[Pt], x: f32) -> Vec<Pt> {
    let mut out = Vec::with_capacity(line.len());
    for (i, &p) in line.iter().enumerate() {
        if p.x <= x {
            out.push(p);
            continue;
        }
        if let Some(&a) = i.checked_sub(1).and_then(|j| line.get(j)) {
            let t = if p.x > a.x { (x - a.x) / (p.x - a.x) } else { 0.0 };
            out.push(Pt::new(x, a.y + (p.y - a.y) * t));
        }
        break;
    }
    out
}

pub struct DoneScreen {
    pub root: Node,
    /// Holds the screen's parts (kept alive; it used to fade them to black).
    _wrap: Node,
    time: NumberUnit,
    /// Details line: "36.2 g, " (static) + the bean name (slides on a swipe).
    details: Node,
    prefix: Text,
    name: Text,
    slide: Option<(Slide, String)>,
    drag: Option<(f32, bool)>,
    spring: Option<Spring>,
    rest: (f32, f32),
    yield_dg: Option<u16>,
    saved_row: Node,
    check: Check,
    saved: Text,
    sub: Text,
    drop: Logo,
    trend: Trend,
    started: u32,
    /// The countdown restarts on a bean swipe; the rest of the screen does not.
    countdown: u32,
    finished: bool,
    /// The shot's time and the difference to the bag's previous shot (tenths;
    /// `None`: nothing to compare, or a bean swipe made it another bag's shot).
    tenths: u32,
    delta: Option<i32>,
    /// The time turned into the difference; the number's opacity and offset
    /// last applied (set only on change: every change redraws it).
    morphed: bool,
    applied: (f32, f32),
}

/// Late in the countdown (the time is the result: it stays up the longer,
/// ~4.7 s, the difference the last ~2.4 s) the time turns into the difference
/// to the bag's previous shot, muted: the time fades out, the difference
/// rises in like the ready screen's hint. Off in Settings (Compare).
const MORPH_AT: u32 = 4_700;
const MORPH_OUT_MS: u32 = 150;
const MORPH_IN_MS: u32 = 300;

/// Countdown timings (ms after the countdown starts).
const CREMA_START: u32 = 1200;
const CREMA_MS: u32 = 1200;
const OUTLINE_START: u32 = 2400;
const OUTLINE_MS: u32 = 4600;
/// The drop is empty: the logic goes back to the ready screen (cross-fade).
const END_AT: u32 = 7100;

impl DoneScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> DoneScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        let mut wrap = Node::container(&mut root, 0, 0, W, H);
        let c = centre();
        let fs = px(56.0);
        let time = NumberUnit::new(&mut wrap, fonts.big, fs, fonts.unit, "s", c.x.round() as i32, (c.y - fs as f32 / 2.0).round() as i32);
        // Details column starts 14 px below the centre.
        let mut details = Node::container(&mut wrap, 0, 0, W, px(20.0));
        let prefix = Text::new(&mut details, fonts.body13, color::MUTED);
        let name = Text::new(&mut details, fonts.body13, color::MUTED);
        let mut saved_row = Node::container(&mut wrap, 0, 0, W, px(16.0));
        let check = Check::new(&mut saved_row);
        let saved = Text::new(&mut saved_row, fonts.body, color::GREEN);
        let sub = Text::new(&mut wrap, fonts.small, color::DIM);
        // Countdown drop: 16 x 18 at the bottom (bottom 14), stroke 6 in viewBox units.
        let dw = pxf(16.0);
        let drop = Logo::new(&mut wrap, Renderer::Vector, (W as f32 - dw) / 2.0, pxf(292.0 - 14.0 - 18.0), dw, 6.0);
        let trend = Trend::new(&mut wrap);
        DoneScreen {
            root,
            _wrap: wrap,
            time,
            details,
            prefix,
            name,
            slide: None,
            drag: None,
            spring: None,
            rest: (0.0, 1.0),
            yield_dg: None,
            saved_row,
            check,
            saved,
            sub,
            drop,
            trend,
            started: 0,
            countdown: 0,
            finished: false,
            tenths: 0,
            delta: None,
            morphed: false,
            applied: (1.0, 0.0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, now: u32, tenths: u32, yield_dg: Option<u16>, bean: &str, saved: SaveState, prev_tenths: Option<u32>, curve: Option<PullCurve>) {
        self.trend.set(curve.as_ref());
        self.tenths = tenths;
        self.delta = prev_tenths.map(|p| tenths as i32 - p as i32).filter(|d| *d != 0);
        self.show_time();
        self.name.set_text(bean);
        self.slide = None;
        self.yield_dg = yield_dg;
        self.set_prefix();
        let (col, txt, sub) = match saved {
            SaveState::Server => (color::GREEN, "Saved", ""),
            SaveState::HubOnly => (color::MUTED, "Saved on hub", "Syncs when the server is back"),
        };
        self.check.color = col;
        self.saved.set_color(col);
        self.saved.set_text(txt);
        self.sub.set_text(sub);
        self.layout();
        self.drop.outline_color = color::MUTED;
        self.drop.crema_color = color::CREMA;
        self.drop.track_color = Some(color::TRACK);
        self.started = now;
        self.countdown = now;
        self.finished = false;
        self.update(now);
    }

    /// The shot's time, as it first shows.
    fn show_time(&mut self) {
        let t = self.tenths;
        self.time.set(&format!("{}.{}", t / 10, t % 10));
        self.time.set_num_color(color::TEXT);
        self.morphed = false;
    }

    /// The number's opacity and its offset (display px, down) for the morph.
    fn morph(&mut self, now: u32) -> (f32, f32) {
        let Some(d) = self.delta else { return (1.0, 0.0) };
        let at = self.countdown + MORPH_AT;
        if now < at {
            return (1.0, 0.0);
        }
        let t = now - at;
        if t < MORPH_OUT_MS {
            return (1.0 - Ease::Ease.apply(t as f32 / MORPH_OUT_MS as f32), 0.0);
        }
        if !self.morphed {
            self.morphed = true;
            let sign = if d > 0 { "+" } else { "\u{2212}" };
            let a = d.unsigned_abs();
            self.time.set(&format!("{sign}{}.{}", a / 10, a % 10));
            self.time.set_num_color(color::MUTED);
        }
        let e = Ease::Ease.apply(((t - MORPH_OUT_MS) as f32 / MORPH_IN_MS as f32).min(1.0));
        (e, pxf(6.0) * (1.0 - e))
    }

    fn set_prefix(&mut self) {
        let p = self.yield_dg.map_or_else(String::new, |y| format!("{}.{} g, ", y / 10, y % 10));
        self.prefix.set_text(&p);
    }

    /// The final yield arrived (about 3 s after the shot ended).
    pub fn set_yield(&mut self, yield_dg: u16) {
        self.yield_dg = Some(yield_dg);
        self.set_prefix();
        self.layout();
    }

    /// A bean swipe after the shot: the name slides (carousel motion) and the
    /// countdown starts again (prototype `dc` with `onGo: countdown()`).
    pub fn go(&mut self, now: u32, bean: &str, dir: Direction) {
        let d = if dir == Direction::Next { 1.0 } else { -1.0 };
        let (from_dx, from_opa) = self.rest;
        self.drag = None;
        self.spring = None;
        self.slide = Some((Slide { start: now, dir: d, from_dx, from_opa }, bean.to_owned()));
        self.countdown = now;
        self.finished = false;
        // Now another bag's shot: no comparison (its previous shot is not here).
        self.delta = None;
        if self.morphed {
            self.show_time();
        }
    }

    /// The finger moved the bean name by `dx` display px; `at_end` = no bean that way.
    pub fn drag(&mut self, dx: i32, at_end: bool) {
        if self.slide.is_none() {
            self.spring = None;
            self.drag = Some((dx as f32 / crate::theme::SCALE, at_end));
        }
    }

    /// The finger lifted: a swipe direction, or spring back.
    pub fn release(&mut self, now: u32, dx: i32, at_end: bool) -> Option<Direction> {
        let (d, end) = self.drag.take()?;
        let dxp = dx as f32 / crate::theme::SCALE;
        if dxp.abs() > SWIPE_MIN && !at_end {
            return Some(if dxp < 0.0 { Direction::Next } else { Direction::Prev });
        }
        let (from, o) = drag_offset(d, end);
        self.spring = Some(Spring::new(now, from, o));
        None
    }

    /// How much higher the texts sit (design px): room for the strip.
    fn up(&self) -> f32 {
        if self.trend.shown() { TREND_UP } else { 0.0 }
    }

    fn layout(&mut self) {
        let c = centre();
        let top = (c.y + pxf(14.0 - self.up())).round() as i32;
        let lh = self.name.font.line_height;
        self.details.set_pos(0, top);
        self.details.set_size(W, lh);
        let x = (W - self.prefix.width() - self.name.width()) / 2;
        self.prefix.node().set_pos(x, 0);
        let nx = x + self.prefix.width();
        self.name.node().set_pos(nx, 0);
        // Saved row: margin-top 10, check 16 x 16 + 6 gap + text, centred.
        let row_top = top + lh + px(10.0);
        let row_h = px(16.0).max(self.saved.font.line_height);
        self.saved_row.set_pos(0, row_top);
        self.saved_row.set_size(W, row_h);
        let total = px(16.0) + px(6.0) + self.saved.width();
        let x0 = (W - total) / 2;
        self.check.canvas.node().set_pos(x0 - 1, (row_h - px(16.0)) / 2 - 1);
        let saved_lh = self.saved.font.line_height;
        self.saved.node().set_pos(x0 + px(16.0) + px(6.0), (row_h - saved_lh) / 2);
        let sub_top = row_top + row_h + px(4.0);
        let sub_x = (W - self.sub.width()) / 2;
        self.sub.node().set_pos(sub_x, sub_top);
    }

    /// Returns true once, when the countdown has run out.
    pub fn update(&mut self, now: u32) -> bool {
        let t0 = self.started;
        let c0 = self.countdown;
        // Final time lifts 30 px (.8s ease-out, delay .15s); with the strip,
        // 26 px more.
        let lift = Tween::new(t0 + 150, 800, 0.0, -30.0 - self.up(), Ease::Out).at(now);
        // The strip draws in at the shot's pace, linear: it reads as the pull.
        self.trend.draw(Tween::new(t0 + TREND_AT, TREND_MS, 0.0, 1.0, Ease::Linear).at(now));
        let (opa, dy) = self.morph(now);
        self.time.transform(pxf(lift) + dy, 1.0);
        if (opa, dy) != self.applied {
            self.applied = (opa, dy);
            self.time.node().set_opa(opa);
        }
        Rise::new(t0 + 500, 600).apply(&mut self.details, now);
        if let Some((slide, bean)) = &mut self.slide {
            let (dx, opa, swapped, finished) = slide.at(now);
            if swapped && self.name.text() != bean.as_str() {
                let b = bean.clone();
                self.name.set_text(&b);
                self.layout();
            }
            self.name.node().set_translate(pxf(dx), 0.0);
            self.name.node().set_opa(opa);
            if finished {
                self.slide = None;
                self.rest = (0.0, 1.0);
            }
        } else if let Some((dx, end)) = self.drag {
            let (d, o) = drag_offset(dx, end);
            self.rest = (d, o);
            self.name.node().set_translate(pxf(d), 0.0);
            self.name.node().set_opa(o);
        } else if let Some(sp) = self.spring {
            let (d, o, done) = sp.at(now);
            self.name.node().set_translate(pxf(d), 0.0);
            self.name.node().set_opa(o);
            if done {
                self.spring = None;
                self.rest = (0.0, 1.0);
            }
        }
        Rise::new(t0 + 750, 600).apply(&mut self.saved_row, now);
        Rise::new(t0 + 900, 600).apply(self.sub.node(), now);
        self.check.draw(Tween::new(t0 + 950, 500, 18.0, 0.0, Ease::Ease).at(now));
        // Countdown: crema drains (ease-in), then the outline unwinds (linear).
        let crema = Tween::new(c0 + CREMA_START, CREMA_MS, 0.0, CREMA_DASH, Ease::EaseIn).at(now);
        let outline = Tween::new(c0 + OUTLINE_START, OUTLINE_MS, 0.0, OUTLINE_DASH, Ease::Linear).at(now);
        self.drop.draw(outline, crema);
        Rise::new(t0 + 1100, 600).apply(self.drop_node(), now);
        // Empty: tell the logic (it shows the ready screen).
        if !self.finished && now >= c0 + END_AT {
            self.finished = true;
            return true;
        }
        false
    }

    fn drop_node(&mut self) -> &mut Node {
        self.drop.node()
    }
}
