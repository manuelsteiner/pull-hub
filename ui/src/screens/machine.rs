//! The Machine page of the system center (`docs/micra.md`): the Micra's
//! power, coffee temperature, steam, steam level and smart standby, and the
//! way to cleaning. Every control sends a [`MicraCmd`]; the hub shows the
//! change at once and the next visit confirms it. The coffee temperature goes
//! out 1 s after the last tap, so a run of taps is one command.
//!
//! No mockup yet: rows like the Clean page (name left, control right, hairline
//! between), controls in the menu's pill style.

use pull_core::micra::{self, LinkState, MicraCmd, SmartStandby, StandbyMode};
use pull_core::ui::MachineView;

use super::clean::{caps, set_caps};
use super::icons::{Icon, IconKind};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::theme::{color, px, W};

/// The coffee target goes out this long after the last tap.
const COFFEE_SEND_MS: u32 = 1_000;
/// Smart standby choices, minutes (0 = off).
const STANDBY_MINUTES: [u16; 7] = [0, 15, 30, 45, 60, 90, 120];

const LEFT: i32 = 32;
const RIGHT: i32 = W - 32;
const ROW_H: i32 = 48;
const CTRL_H: i32 = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// A little larger than drawn (the controls are small on the panel).
    fn hit(self) -> Rect {
        let d = px(6.0);
        Rect { x: self.x - d, y: self.y - d, w: self.w + 2 * d, h: self.h + 2 * d }
    }
}

/// A row of pill segments ("Off | On", "1 | 2 | 3"); one is selected.
struct Segments {
    frame: Node,
    cells: Vec<(Node, Text, Rect)>,
    selected: Option<usize>,
}

impl Segments {
    /// Right-aligned at `right`, vertically centred on `mid`.
    fn new(parent: &mut Node, fonts: &Fonts, labels: &[&str], cell_w: i32, right: i32, mid: i32) -> Segments {
        let w = cell_w * labels.len() as i32;
        let (x0, y0) = (right - w, mid - CTRL_H / 2);
        let mut frame = Node::container(parent, x0, y0, w, CTRL_H);
        frame.set_radius(CTRL_H / 2);
        frame.set_border(1, color::HAIRLINE);
        let mut cells = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            let x = i as i32 * cell_w;
            let mut bg = Node::rect(&mut frame, x + 2, 2, cell_w - 4, CTRL_H - 4, (CTRL_H - 4) / 2, color::TILE_BORDER);
            bg.set_hidden(true);
            let mut t = Text::new(&mut frame, fonts.small, color::MUTED);
            t.set_text(l);
            let (tw, lh) = (t.width(), t.font.line_height);
            t.node().set_pos(x + (cell_w - tw) / 2, (CTRL_H - lh) / 2);
            cells.push((bg, t, Rect { x: x0 + x, y: y0, w: cell_w, h: CTRL_H }));
        }
        Segments { frame, cells, selected: None }
    }

    fn set(&mut self, selected: Option<usize>, enabled: bool) {
        self.selected = selected;
        self.frame.set_opa(if enabled { 1.0 } else { 0.4 });
        for (i, (bg, t, _)) in self.cells.iter_mut().enumerate() {
            let on = Some(i) == selected;
            bg.set_hidden(!on);
            t.set_color(if on { color::TEXT } else { color::MUTED });
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.cells.iter().position(|(_, _, r)| r.hit().contains(x, y))
    }
}

/// A small round button with one character ("−", "+").
fn round_button(parent: &mut Node, fonts: &Fonts, label: &str, x: i32, mid: i32) -> (Node, Rect) {
    let s = CTRL_H;
    let mut n = Node::container(parent, x, mid - s / 2, s, s);
    n.set_radius(s / 2);
    n.set_border(1, color::HAIRLINE);
    let mut t = Text::new(&mut n, fonts.body13_medium, color::TEXT);
    t.set_text(label);
    let (tw, lh) = (t.width(), t.font.line_height);
    t.node().set_pos((s - tw) / 2, (s - lh) / 2);
    (n, Rect { x, y: mid - s / 2, w: s, h: s })
}

/// What a tap on the page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    Cmd(MicraCmd),
    Cleaning,
    Back,
}

pub struct MachinePage {
    pub page: Node,
    title: Text,
    status: Text,
    labels: Vec<Text>,
    power: Segments,
    steam: Segments,
    level: Segments,
    minus: (Node, Rect),
    plus: (Node, Rect),
    coffee: Text,
    standby: Text,
    standby_rect: Rect,
    cleaning: (Text, Rect),
    _chevrons: Vec<Icon>,
    back_rect: Rect,
    view: MachineView,
    /// Coffee target (tenths of a °C) tapped but not sent yet, and the last tap.
    pending: Option<(u16, u32)>,
    cleaning_shown: bool,
}

fn row_mid(i: i32) -> i32 {
    ROWS_TOP + i * ROW_H + ROW_H / 2
}

const ROWS_TOP: i32 = 80;

impl MachinePage {
    /// `back_rect`: where the system center put the page's Back pill.
    pub fn new(sheet: &mut Node, fonts: &Fonts, back: impl FnOnce(&mut Node) -> Rect) -> MachinePage {
        let mut page = Node::container(sheet, 0, 0, W, H_PAGE);
        let mut title = caps(&mut page, fonts, 36);
        set_caps(&mut title, "MACHINE", 36);
        let status = Text::new(&mut page, fonts.small, color::MUTED);
        let names = ["Power", "Coffee", "Steam", "Steam level", "Standby after", "Cleaning"];
        let mut labels = Vec::new();
        Node::rect(&mut page, LEFT, ROWS_TOP, RIGHT - LEFT, 1, 0, color::ROW_LINE);
        for (i, n) in names.iter().enumerate() {
            let mut t = Text::new(&mut page, fonts.body13_medium, color::TEXT);
            t.set_text(n);
            let lh = t.font.line_height;
            t.node().set_pos(LEFT + 2, row_mid(i as i32) - lh / 2);
            labels.push(t);
            Node::rect(&mut page, LEFT, ROWS_TOP + (i as i32 + 1) * ROW_H, RIGHT - LEFT, 1, 0, color::ROW_LINE);
        }
        let power = Segments::new(&mut page, fonts, &["Off", "On"], 44, RIGHT, row_mid(0));
        let plus = round_button(&mut page, fonts, "+", RIGHT - CTRL_H, row_mid(1));
        let mut coffee = Text::new(&mut page, fonts.body13_medium, color::TEXT);
        coffee.set_text("93.0 \u{b0}C");
        let value_w = crate::lvx::text_width(fonts.body13_medium, "100.0 \u{b0}C", 0) + px(8.0);
        let minus = round_button(&mut page, fonts, "\u{2212}", RIGHT - CTRL_H - value_w - CTRL_H, row_mid(1));
        let steam = Segments::new(&mut page, fonts, &["Off", "On"], 44, RIGHT, row_mid(2));
        let level = Segments::new(&mut page, fonts, &["1", "2", "3"], 36, RIGHT, row_mid(3));
        let mut chevrons = Vec::new();
        let mut standby = Text::new(&mut page, fonts.body13, color::TEXT);
        standby.set_text("30 min");
        let standby_rect = Rect { x: RIGHT - 120, y: ROWS_TOP + 4 * ROW_H, w: 120, h: ROW_H };
        let mut cleaning_t = Text::new(&mut page, fonts.body13, color::MUTED);
        cleaning_t.set_text("");
        let cleaning_rect = Rect { x: LEFT, y: ROWS_TOP + 5 * ROW_H, w: RIGHT - LEFT, h: ROW_H };
        for i in [4, 5] {
            let mut c = Icon::new(&mut page, IconKind::Chevron);
            let (cw, ch) = (c.w, c.h);
            c.place(RIGHT - 4 - cw, row_mid(i) - ch / 2);
            chevrons.push(c);
        }
        let back_rect = back(&mut page);
        let mut p = MachinePage {
            page,
            title,
            status,
            labels,
            power,
            steam,
            level,
            minus,
            plus,
            coffee,
            standby,
            standby_rect,
            cleaning: (cleaning_t, cleaning_rect),
            _chevrons: chevrons,
            back_rect,
            view: MachineView::default(),
            pending: None,
            cleaning_shown: false,
        };
        p.draw();
        p
    }

    /// The Micra's state.
    pub fn set_view(&mut self, view: MachineView) {
        self.view = view;
        self.draw();
    }

    /// Whether cleaning is offered (the ShotStopper takes remote runs).
    pub fn set_cleaning(&mut self, on: bool) {
        if on != self.cleaning_shown {
            self.cleaning_shown = on;
            self.draw();
        }
    }

    fn connected(&self) -> bool {
        self.view.link == LinkState::Ok
    }

    fn draw(&mut self) {
        let s = self.view.status;
        let ok = self.connected();
        // The line under the title says how it stands.
        let line = match self.view.link {
            LinkState::NoToken => "Not set up: the server has no token".to_owned(),
            LinkState::NotFound => "Looking for the Micra".to_owned(),
            LinkState::TokenRejected => "The Micra did not take the token".to_owned(),
            LinkState::PairingMode => "In pairing mode: switch it off and on".to_owned(),
            LinkState::Ok => match (s.on, s.coffee) {
                (Some(false), _) => "In standby".to_owned(),
                (_, Some(c)) if c.current + 1.5 < c.target => format!("Heating {:.0} \u{2192} {:.0} \u{b0}C", c.current, c.target),
                (_, Some(_)) => "Ready".to_owned(),
                _ => "Connected".to_owned(),
            },
        };
        self.status.set_text(&line);
        let sw = self.status.width();
        self.status.node().set_pos((W - sw) / 2, 36 + px(16.0));
        let on = s.on.unwrap_or(false);
        self.power.set(s.on.map(usize::from), ok);
        let steam_on = s.steam.map(|b| b.enabled);
        self.steam.set(steam_on.map(usize::from), ok);
        // The level stays settable while steam is off, muted.
        self.level.set(s.steam_level().map(|l| usize::from(l) - 1), ok && steam_on.unwrap_or(false));
        let target = self.pending.map(|(t, _)| t).or(s.coffee.map(|c| (c.target * 10.0).round() as u16));
        self.coffee.set_text(&target.map_or("\u{2013}".to_owned(), |t| format!("{}.{} \u{b0}C", t / 10, t % 10)));
        let (cw, lh) = (self.coffee.width(), self.coffee.font.line_height);
        let mid_x = (self.minus.1.x + CTRL_H + self.plus.1.x) / 2;
        self.coffee.node().set_pos(mid_x - cw / 2, row_mid(1) - lh / 2);
        self.coffee.set_color(if ok { color::TEXT } else { color::DIM });
        for n in [&mut self.minus.0, &mut self.plus.0] {
            n.set_opa(if ok && target.is_some() { 1.0 } else { 0.4 });
        }
        let standby = match s.standby {
            Some(sb) if sb.enabled => format!("{} min", sb.minutes),
            Some(_) => "Off".to_owned(),
            None => "\u{2013}".to_owned(),
        };
        self.standby.set_text(&standby);
        let (tw, lh) = (self.standby.width(), self.standby.font.line_height);
        self.standby.node().set_pos(RIGHT - 4 - px(8.0) - tw, row_mid(4) - lh / 2);
        self.standby.set_color(if ok { color::TEXT } else { color::DIM });
        for (i, l) in self.labels.iter_mut().enumerate() {
            let enabled = if i == 5 { self.cleaning_shown } else { ok };
            l.set_color(if enabled { color::TEXT } else { color::DIM });
        }
        let _ = on;
        let _ = &self.title;
    }

    /// A tap at (x, y) on this page.
    pub fn tap(&mut self, now: u32, x: i32, y: i32) -> Option<Tap> {
        if self.back_rect.contains(x, y) {
            return Some(Tap::Back);
        }
        if self.cleaning_shown && self.cleaning.1.contains(x, y) {
            return Some(Tap::Cleaning);
        }
        if !self.connected() {
            return None;
        }
        let s = self.view.status;
        if let Some(i) = self.power.hit(x, y) {
            return (s.on != Some(i == 1)).then_some(Tap::Cmd(MicraCmd::Power(i == 1)));
        }
        if let Some(i) = self.steam.hit(x, y) {
            return (s.steam.map(|b| b.enabled) != Some(i == 1)).then_some(Tap::Cmd(MicraCmd::Steam(i == 1)));
        }
        if let Some(i) = self.level.hit(x, y) {
            let l = i as u8 + 1;
            return (s.steam_level() != Some(l)).then_some(Tap::Cmd(MicraCmd::SteamLevel(l)));
        }
        let step = |up: bool| {
            let cur = self.pending.map(|(t, _)| t).or(s.coffee.map(|c| (c.target * 10.0).round() as u16))?;
            let next = if up { cur + micra::COFFEE_STEP } else { cur.saturating_sub(micra::COFFEE_STEP) };
            Some(micra::coffee_target(next))
        };
        for (up, r) in [(false, self.minus.1), (true, self.plus.1)] {
            if r.hit().contains(x, y) {
                if let Some(t) = step(up) {
                    self.pending = Some((t, now));
                    self.draw();
                }
                return None;
            }
        }
        if self.standby_rect.contains(x, y) {
            let sb = s.standby?;
            let cur = if sb.enabled { sb.minutes } else { 0 };
            let i = STANDBY_MINUTES.iter().position(|m| *m >= cur).unwrap_or(0);
            let next = STANDBY_MINUTES[(i + 1) % STANDBY_MINUTES.len()];
            let mode = if next == 0 { sb.mode } else { StandbyMode::LastBrewing };
            let minutes = if next == 0 { sb.minutes } else { next };
            return Some(Tap::Cmd(MicraCmd::SmartStandby(SmartStandby { enabled: next > 0, minutes, mode })));
        }
        None
    }

    /// The coffee target goes out once the taps stop.
    pub fn update(&mut self, now: u32) -> Option<MicraCmd> {
        let (t, at) = self.pending?;
        if now >= at + COFFEE_SEND_MS {
            self.pending = None;
            return Some(MicraCmd::Coffee(t));
        }
        None
    }
}

const H_PAGE: i32 = crate::theme::H;
