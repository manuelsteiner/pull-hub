//! Wake screen (prototype `#s-wake`): logo draws in, "PULL" rises in,
//! optional bottom line. Sleep is the same screen played in reverse.

use pull_core::ui::BottomLine as Line;

use super::common::{breathe, BottomLine, IconKind, Rise};
use super::logo::{Logo, Renderer, CREMA_DASH, OUTLINE_DASH};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, pxf, H, W};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Wake,
    Sleep,
}

pub struct WakeScreen {
    pub root: Node,
    logo: Logo,
    word: Text,
    word_x: i32,
    word_y: i32,
    line: BottomLine,
    has_line: bool,
    mode: Mode,
    started: u32,
    finished: bool,
    /// Held on the first frame (the sleep animation waits for an update download).
    held: bool,
    /// When the hold began: the line ("Installing x") breathes meanwhile.
    held_since: u32,
}

impl WakeScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts, renderer: Renderer) -> WakeScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        // Column: logo 64 x 72, 14 px gap, "PULL" (14 px, letter-spacing .35em).
        let col = 72.0 + 14.0 + fonts.logo.line_height as f32 / crate::theme::SCALE;
        let top = (292.0 - col) / 2.0;
        let logo = Logo::new(&mut root, renderer, pxf(88.0), pxf(top), pxf(64.0), 1.5);
        let mut word = Text::new(&mut root, fonts.logo, color::TEXT);
        let ls = (0.35 * px(14.0) as f32).round() as i32;
        word.set_letter_space(ls);
        word.set_text("PULL");
        // `padding-left: .35em` balances the trailing letter space.
        let word_x = (W - word.width()) / 2 + ls / 2;
        let word_y = px(top + 72.0 + 14.0);
        let line = BottomLine::new(&mut root, fonts.body);
        WakeScreen { root, logo, word, word_x, word_y, line, has_line: false, mode: Mode::Wake, started: 0, finished: false, held: false, held_since: 0 }
    }

    fn set_line(&mut self, line: Option<Line>) {
        let (icon, text) = match &line {
            Some(Line::LowBattery { percent }) => (Some(IconKind::Battery), format!("{percent}%, charge soon")),
            Some(Line::Updated { version }) => (Some(IconKind::Check), format!("Updated to {version}")),
            Some(Line::Installing { version }) => (Some(IconKind::Download), format!("Installing {version}")),
            Some(Line::PoweringOff) => (None, "Powering off".to_owned()),
            None => (None, String::new()),
        };
        self.has_line = line.is_some();
        self.line.set(&mut self.root, icon, &text);
    }

    pub fn wake(&mut self, now: u32, line: Option<Line>) {
        self.set_line(line);
        self.mode = Mode::Wake;
        self.started = now;
        self.finished = false;
        self.held = false;
        self.update(now);
    }

    pub fn sleep(&mut self, now: u32, line: Option<Line>) {
        self.set_line(line);
        self.mode = Mode::Sleep;
        self.started = now;
        self.finished = false;
        self.held = false;
        self.update(now);
    }

    /// Hold the animation on its first frame (true), or let it play on from
    /// there (false).
    pub fn hold(&mut self, now: u32, held: bool) {
        self.held = held;
        self.started = now;
        self.held_since = now;
        if !held {
            self.line.set_opa(1.0); // the sleep animation fades it from here
        }
    }

    /// Which animation ran: the sleep animation reuses this screen.
    pub fn is_sleep(&self) -> bool {
        matches!(self.mode, Mode::Sleep)
    }

    /// Returns true once, when the animation is over (wake: time to show the
    /// next screen; sleep: the screen is black). Nothing moves after that.
    pub fn update(&mut self, now: u32) -> bool {
        if self.finished {
            return false;
        }
        if self.held {
            self.started = now; // stays on the first frame
        }
        let t0 = self.started;
        self.word.node().set_pos(self.word_x, self.word_y);
        let end = match self.mode {
            Mode::Wake => {
                // draw 1.4s ease; crema 1s ease from .8s; "PULL" rise .8s from 1s; line rise .6s from 1.5s.
                let o = Tween::new(t0, 1400, OUTLINE_DASH, 0.0, Ease::Ease).at(now);
                let c = Tween::new(t0 + 800, 1000, CREMA_DASH, 0.0, Ease::Ease).at(now);
                self.logo.draw(o, c);
                Rise::new(t0 + 1000, 800).apply(self.word.node(), now);
                let r = Rise::new(t0 + 1500, 600);
                r.apply(self.line.text.node(), now);
                self.line.apply_rise(&r, now);
                if self.has_line { 3600 } else { 2800 }
            }
            Mode::Sleep => {
                // "PULL" fades .8s from .2s; crema undraws .8s from .3s; outline 1.4s from .9s; line fades from 2s.
                let o = Tween::new(t0 + 900, 1400, 0.0, OUTLINE_DASH, Ease::Ease).at(now);
                let c = Tween::new(t0 + 300, 800, 0.0, CREMA_DASH, Ease::Ease).at(now);
                self.logo.draw(o, c);
                self.word.node().set_translate(0.0, 0.0);
                self.word.node().set_opa(Tween::new(t0 + 200, 800, 1.0, 0.0, Ease::Ease).at(now));
                if self.held {
                    // Downloading: the line breathes like the ready screen's hint
                    // (from full, 2.6 s), so the wait reads as work in progress.
                    self.line.set_opa(breathe(2600, self.held_since.saturating_sub(1300), now));
                } else {
                    self.line.set_opa(Tween::new(t0 + 2000, 800, 1.0, 0.0, Ease::Ease).at(now));
                }
                3200
            }
        };
        if !self.finished && now >= t0 + end {
            self.finished = true;
            return true;
        }
        false
    }
}
