//! Cleaning (spec "Clean", `design/mockups/clean.html`): the running screen
//! of a flush or backflush, and the backflush done screen. Positions are the
//! mockup's display px (368 x 448).

use pull_core::ui::{CleanProgram, UiEvent};

use super::common::{breathe, BottomLine, IconKind, NumberUnit, Paragraph, Rise};
use super::fill::{self, HoldFill};
use super::logo::{Logo, Renderer, CREMA_DASH, OUTLINE_DASH};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text, VCanvas};
use crate::motion::{Ease, Tween};
use crate::path::{Affine, Path};
use crate::theme::{color, paths, px, pxf, H, W};

/// Small caps title ("BACKFLUSH").
pub fn title(p: CleanProgram) -> &'static str {
    match p {
        CleanProgram::Flush => "FLUSH",
        CleanProgram::Backflush => "BACKFLUSH",
        CleanProgram::DetergentBackflush => "DETERGENT BACKFLUSH",
    }
}

pub fn name(p: CleanProgram) -> &'static str {
    match p {
        CleanProgram::Flush => "Flush",
        CleanProgram::Backflush => "Backflush",
        CleanProgram::DetergentBackflush => "Detergent backflush",
    }
}

/// The small caps title line at the top of the cleaning pages.
pub fn caps(parent: &mut Node, fonts: &Fonts, top: i32) -> Text {
    let mut t = Text::new(parent, fonts.small, color::MUTED);
    t.set_letter_space((0.08 * px(11.0) as f32).round() as i32);
    t.node().set_pos(0, top);
    t
}

/// Set and centre a caps title whose top is `top`.
pub fn set_caps(t: &mut Text, text: &str, top: i32) {
    t.set_text(text);
    let x = (W - t.width()) / 2;
    t.node().set_pos(x, top);
}

/// One cycle drop (15 x 18 px): empty, current (outlined, breathing) or done (filled crema).
struct CycleDrop {
    canvas: VCanvas,
    outline: Vec<crate::path::Pt>,
    drawn: Option<u8>,
}

const DROP_W: f32 = 15.0;
const DROP_H: f32 = 18.0;

impl CycleDrop {
    fn new(parent: &mut Node) -> CycleDrop {
        let m = 2.0;
        let canvas = VCanvas::new(parent, 0, 0, (DROP_W + 2.0 * m) as u32, (DROP_H + 2.0 * m) as u32);
        let s = DROP_W / 64.0;
        let p = Path::parse(paths::DROP).transformed(&Affine::translate(m, m).then(&Affine::scale(s)));
        CycleDrop { canvas, outline: p.subpaths[0].pts.clone(), drawn: None }
    }

    /// 0 empty, 1 current, 2 done.
    fn draw(&mut self, state: u8) {
        if self.drawn == Some(state) {
            return;
        }
        self.drawn = Some(state);
        let cv = &mut self.canvas;
        cv.clear();
        match state {
            2 => {
                cv.fill(&self.outline, color::CREMA, 1.0);
                cv.stroke(std::slice::from_ref(&self.outline), 1.5, color::CREMA, 1.0);
            }
            1 => cv.stroke(std::slice::from_ref(&self.outline), 1.5, color::TEXT, 1.0),
            _ => cv.stroke(std::slice::from_ref(&self.outline), 1.5, color::DOT, 1.0),
        }
        cv.commit();
    }
}

/// Running: title, one drop per cycle, the seconds left in the phase, "Water
/// on" or "Pause", and "Hold to stop": holding anywhere fills the screen grey
/// and stops the run (a flush shows "Flushing" instead).
pub struct CleanScreen {
    pub root: Node,
    title: Text,
    drops: Vec<CycleDrop>,
    number: NumberUnit,
    phase: Text,
    phase_color: (u32, u32, Tween),
    flushing: BottomLine,
    hint: BottomLine,
    pub stop: HoldFill,
    program: CleanProgram,
    /// Started on another device: no "Hold to stop".
    observed: bool,
    cycle: u8,
    on: bool,
    phase_end: u32,
    since: u32,
}

impl CleanScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> CleanScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        // First, so it lies under everything else.
        let stop = HoldFill::new(&mut root, fill::STOP);
        let title = caps(&mut root, fonts, 40);
        let number = NumberUnit::new(&mut root, fonts.big, px(56.0), fonts.unit, "s", W / 2, 150);
        let mut phase = Text::new(&mut root, fonts.body, color::TEXT);
        phase.node().set_pos(0, 272);
        let mut flushing = BottomLine::new(&mut root, fonts.body);
        flushing.set(&mut root, Some(IconKind::Drop), "Flushing");
        let mut hint = BottomLine::new(&mut root, fonts.body);
        hint.set(&mut root, None, "Hold to stop");
        CleanScreen {
            root,
            title,
            drops: Vec::new(),
            number,
            phase,
            phase_color: (color::TEXT, color::TEXT, Tween::hold(1.0)),
            flushing,
            hint,
            stop,
            program: CleanProgram::Flush,
            observed: false,
            cycle: 1,
            on: true,
            phase_end: 0,
            since: 0,
        }
    }

    pub fn start(&mut self, now: u32, p: CleanProgram, observed: bool) {
        self.program = p;
        self.observed = observed;
        self.since = now;
        set_caps(&mut self.title, title(p), 40);
        let n = if p == CleanProgram::Flush { 0 } else { p.cycles() as usize };
        while self.drops.len() < n {
            let d = CycleDrop::new(&mut self.root);
            self.drops.push(d);
        }
        let gap = 12.0;
        let total = n as f32 * DROP_W + n.saturating_sub(1) as f32 * gap;
        let x0 = (W as f32 - total) / 2.0;
        for (i, d) in self.drops.iter_mut().enumerate() {
            d.canvas.node().set_hidden(i >= n);
            d.canvas.node().set_pos((x0 + i as f32 * (DROP_W + gap)).round() as i32 - 2, 92 - 2);
            d.drawn = None;
        }
        let flush = p == CleanProgram::Flush;
        self.flushing.text.node().set_hidden(!flush);
        if let Some(i) = self.flushing.icon(IconKind::Drop) {
            i.node().set_hidden(!flush);
        }
        self.stop.reset();
        self.hint.set(&mut self.root, None, if observed { "Started on another device" } else { "Hold to stop" });
        self.hint.text.node().set_hidden(flush);
        self.phase.node().set_hidden(flush);
        self.set_phase(now, 1, true, u32::from(p.on_s()) * 1000);
        self.update(now);
    }

    pub fn set_phase(&mut self, now: u32, cycle: u8, on: bool, ms_left: u32) {
        if on != self.on {
            let from = color::mix(self.phase_color.0, self.phase_color.1, self.phase_color.2.at(now));
            self.phase_color = (from, if on { color::TEXT } else { color::MUTED }, Tween::new(now, 300, 0.0, 1.0, Ease::Ease));
        }
        self.cycle = cycle;
        self.on = on;
        self.phase_end = now + ms_left;
        self.phase.set_text(if on { "Water on" } else { "Pause" });
        let x = (W - self.phase.width()) / 2;
        self.phase.node().set_pos(x, 272);
    }

    /// Whether holding stops the run (a flush stops with the paddle; a run from
    /// another device stops there).
    pub fn stoppable(&self) -> bool {
        self.program != CleanProgram::Flush && !self.observed
    }

    /// Returns true once when holding covered the screen.
    pub fn update(&mut self, now: u32) -> bool {
        let left = self.phase_end.saturating_sub(now);
        let txt = if self.program == CleanProgram::Flush {
            format!("{}.{}", left / 1000, (left % 1000) / 100)
        } else {
            left.div_ceil(1000).to_string()
        };
        self.number.set(&txt);
        let (a, b, t) = self.phase_color;
        self.phase.set_color(color::mix(a, b, t.at(now)));
        let cur = usize::from(self.cycle.max(1) - 1);
        let on = self.on;
        for (j, d) in self.drops.iter_mut().enumerate() {
            let state = if j < cur || (j == cur && !on) { 2 } else if j == cur { 1 } else { 0 };
            d.draw(state);
            let o = if state == 1 { breathe(1600, self.since, now) } else { 1.0 };
            d.canvas.node().set_opa(o);
        }
        self.flushing.drop_opa(breathe(1600, self.since, now));
        self.stop.update(now)
    }
}

/// Backflush done: the check draws in, what to do next, the countdown drop.
/// After the detergent backflush it also offers the water backflush, and the
/// countdown runs 6 times longer (time to rinse the basket); holding the pill
/// pauses it.
pub struct CleanDoneScreen {
    pub root: Node,
    check: VCanvas,
    check_path: Path,
    title: Text,
    sub: Paragraph,
    /// After the detergent backflush: holding anywhere fills the screen and
    /// starts the water backflush; "Hold to backflush with water" says so.
    pub next: HoldFill,
    next_hint: Text,
    drop: Logo,
    program: CleanProgram,
    offer: bool,
    started: u32,
    /// Countdown time run so far (paused while the pill is held), and when it was last advanced.
    elapsed: f32,
    last: u32,
    finished: bool,
}

/// Countdown timings (ms), as on the shot's done screen.
const CREMA_START: f32 = 1200.0;
const CREMA_MS: f32 = 1200.0;
const OUTLINE_START: f32 = 2400.0;
const OUTLINE_MS: f32 = 4600.0;
const END_AT: f32 = 7100.0;

impl CleanDoneScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> CleanDoneScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        // First, so it lies under everything else.
        let next = HoldFill::new(&mut root, fill::START);
        let check = VCanvas::new(&mut root, (W - 56) / 2, 130, 56, 56);
        let check_path = Path::parse("M14 29 L23 38 L42 18");
        let title = Text::new(&mut root, fonts.title, color::TEXT);
        // Three lines at most (24 px apart from 248), the pill under them.
        let sub = Paragraph::new(fonts.small, color::MUTED, 248, W - 56, 24);
        let mut next_hint = Text::new(&mut root, fonts.body, color::TEXT);
        next_hint.set_text("Hold to backflush with water");
        let w = next_hint.width();
        next_hint.node().set_pos((W - w) / 2, 340);
        let dw = pxf(16.0);
        let mut drop = Logo::new(&mut root, Renderer::Vector, (W as f32 - dw) / 2.0, pxf(292.0 - 14.0 - 18.0), dw, 6.0);
        drop.outline_color = color::MUTED;
        drop.crema_color = color::CREMA;
        drop.track_color = Some(color::TRACK);
        CleanDoneScreen {
            root,
            check,
            check_path,
            title,
            sub,
            next,
            next_hint,
            drop,
            program: CleanProgram::Backflush,
            offer: false,
            started: 0,
            elapsed: 0.0,
            last: 0,
            finished: false,
        }
    }

    pub fn show(&mut self, now: u32, p: CleanProgram, stopped: bool, observed: bool) {
        self.program = p;
        self.offer = p == CleanProgram::DetergentBackflush && !stopped && !observed;
        let (t, s) = match (p, stopped) {
            (_, true) => (format!("{} stopped", name(p)), "Stopped before the last cycle."),
            (CleanProgram::DetergentBackflush, false) => ("Detergent backflush done".into(), "Rinse the blind basket, then backflush with water to wash the detergent out."),
            _ => (format!("{} done", name(p)), "Swap back to your basket."),
        };
        self.title.set_text(&t);
        let x = (W - self.title.width()) / 2;
        self.title.node().set_pos(x, 206);
        self.sub.set(&mut self.root, s);
        self.next.reset();
        self.next_hint.node().set_hidden(!self.offer);
        self.started = now;
        self.elapsed = 0.0;
        self.last = now;
        self.finished = false;
        self.update(now);
    }

    /// Whether "Hold to backflush with water" shows.
    pub fn offers_next(&self) -> bool {
        self.offer
    }

    /// The pill filled (start the water backflush) or the countdown ran out.
    pub fn update(&mut self, now: u32) -> Option<UiEvent> {
        let t0 = self.started;
        let k = Tween::new(t0 + 200, 600, 40.0, 0.0, Ease::Out).at(now);
        let pieces = self.check_path.subpaths[0].dashed(&[40.0], k);
        self.check.clear();
        self.check.stroke(&pieces, 2.4, color::GREEN, 1.0);
        self.check.commit();
        Rise::new(t0 + 250, 500).apply(self.title.node(), now);
        let r = Rise::new(t0 + 400, 500);
        self.sub.apply(|n| r.apply(n, now));
        Rise::new(t0 + 550, 500).apply(self.next_hint.node(), now);
        let fired = self.offer && self.next.update(now);
        // The countdown: 6x slower when the water backflush is offered, paused while it is held.
        let mult = if self.offer { 6.0 } else { 1.0 };
        let dt = now.saturating_sub(self.last) as f32;
        self.last = now;
        if !self.next.holding() {
            self.elapsed += dt / mult;
        }
        let e = self.elapsed;
        let crema = CREMA_DASH * Ease::EaseIn.apply(((e - CREMA_START) / CREMA_MS).clamp(0.0, 1.0));
        let outline = OUTLINE_DASH * ((e - OUTLINE_START) / OUTLINE_MS).clamp(0.0, 1.0);
        self.drop.draw(outline, crema);
        Rise::new(t0 + 700, 600).apply(self.drop.node(), now);
        if fired {
            self.finished = true;
            return Some(UiEvent::CleanStart(CleanProgram::Backflush));
        }
        if !self.finished && e >= END_AT {
            self.finished = true;
            return Some(UiEvent::CountdownFinished);
        }
        None
    }
}
