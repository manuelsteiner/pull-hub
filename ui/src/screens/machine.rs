//! The Machine page of the system center (`docs/micra.md`): the Micra's
//! power, steam, coffee temperature, steam level, pre-infusion, smart standby
//! and the way to cleaning, as tiles in a list that scrolls with its title.
//! Back floats over the list as a pill: it slips away while the list scrolls
//! down and comes back when it scrolls up or reaches either end (a swipe to
//! the right goes back too; pushing up at the end of the list closes the
//! system center as on the other pages). Every control sends a [`MicraCmd`] (or a
//! [`PreChange`] through the server); the hub shows the change at once and
//! the next visit confirms it. Steppers send 1 s after the last tap, so a run
//! of taps is one command.
//!
//! Layout (display px, 368 x 448): tiles 320 wide from x 24, 12 apart, 22 px
//! corners in the system center's tile colours; Power and Steam side by side
//! with the icon next to the text, crema when on; − and + 52 px round;
//! segments 46 px tall. Pre-infusion shows only when the server has a La
//! Marzocco login.

use pull_core::micra::{self, LinkState, MicraCmd, SmartStandby, StandbyMode};
use pull_core::preext::{PreChange, PreMode, Secs};
use pull_core::ui::MachineView;

use super::clean::{caps, set_caps};
use super::icons::IconKind;
use super::tiles::{labelled, nav_card, seg_y, step_mid, Labelled, NavCard, ScrollList, Segments, StepRow, Toggle, BTN, CW, GAP, NAV_H, SEG_H, SIDE, TOGGLE_H};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::theme::{color, px, W};

/// Steppers send this long after the last tap.
const SEND_MS: u32 = 1_000;
/// Smart standby choices, minutes (0 = off).
const STANDBY_MINUTES: [u16; 7] = [0, 15, 30, 45, 60, 90, 120];

/// The tiles start under the title and the status line.
const HEAD: i32 = 92;
const H_PAGE: i32 = crate::theme::H;

/// What a tap (or a stepper settling) asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    Cmd(MicraCmd),
    Pre(PreChange),
    Cleaning,
    Back,
}

/// A stepper value tapped but not sent yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Coffee(u16),
    Standby(u16),
    Prebrew(u16, u16),
    Preinfusion(u16),
}

impl Pending {
    fn same_kind(self, o: Pending) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&o)
    }
}

pub struct MachinePage {
    pub page: Node,
    status: Text,
    list: ScrollList,
    power: Toggle,
    steam: Toggle,
    coffee: Labelled,
    coffee_row: StepRow,
    level: Labelled,
    level_seg: Segments,
    pre: Labelled,
    /// Off | Pre-brew | Pre-infuse, or Off | Pre-brew where pre-infusion
    /// cannot be set; one shows.
    pre_seg: Segments,
    pre_seg2: Segments,
    pre_rows: [StepRow; 2],
    /// How many of `pre_rows` show (pre-brewing 2, pre-infusion 1).
    pre_rows_shown: usize,
    standby: Labelled,
    standby_row: StepRow,
    cleaning: NavCard,
    /// Tile tops in the list (content coordinates); `None`: not shown.
    y_toggles: i32,
    y_coffee: i32,
    y_level: i32,
    y_pre: Option<i32>,
    y_standby: i32,
    y_cleaning: Option<i32>,
    view: MachineView,
    pending: Option<(Pending, u32)>,
    cleaning_shown: bool,
    _title: Text,
}

impl MachinePage {
    /// `back`: puts the page's Back pill (the system center's) and returns its rect.
    pub fn new(sheet: &mut Node, fonts: &Fonts) -> MachinePage {
        let mut page = Node::container(sheet, 0, 0, W, H_PAGE);
        let mut list = ScrollList::new(&mut page, fonts, HEAD);
        let content = &mut list.content;
        let mut title = caps(content, fonts, 36);
        set_caps(&mut title, "MACHINE", 36);
        let status = Text::new(content, fonts.small, color::MUTED);
        let half = (CW - GAP) / 2;
        let power = Toggle::new(content, fonts, SIDE, half, &[IconKind::CardPower], "Power");
        let steam = Toggle::new(content, fonts, SIDE + half + GAP, half, &[IconKind::CardSteam], "Steam");

        let mid = step_mid(fonts);
        let step_h = mid + BTN / 2 + 14;
        let mut coffee = labelled(content, fonts, "Coffee", step_h);
        let coffee_row = StepRow::new(&mut coffee.node, fonts, mid);

        let sy = seg_y(fonts);
        let mut level = labelled(content, fonts, "Steam level", sy + SEG_H + 14);
        let level_seg = Segments::new(&mut level.node, fonts.body13, &["1", "2", "3"], sy);

        let mut pre = labelled(content, fonts, "Pre-infusion", sy + SEG_H + 14);
        let pre_seg = Segments::new(&mut pre.node, fonts.small, &["Off", "Pre-brew", "Pre-infuse"], sy);
        let pre_seg2 = Segments::new(&mut pre.node, fonts.small, &["Off", "Pre-brew"], sy);
        let mid1 = sy + SEG_H + 12 + BTN / 2;
        let pre_rows = [StepRow::new(&mut pre.node, fonts, mid1), StepRow::new(&mut pre.node, fonts, mid1 + BTN + 10)];

        let mut standby = labelled(content, fonts, "Standby after", step_h);
        let standby_row = StepRow::new(&mut standby.node, fonts, mid);

        let cleaning = nav_card(content, fonts, IconKind::CardClean, "Cleaning", "Flush and backflush");

        let mut p = MachinePage {
            page,
            status,
            list,
            power,
            steam,
            coffee,
            coffee_row,
            level,
            level_seg,
            pre,
            pre_seg,
            pre_seg2,
            pre_rows,
            pre_rows_shown: 0,
            standby,
            standby_row,
            cleaning,
            y_toggles: 0,
            y_coffee: 0,
            y_level: 0,
            y_pre: None,
            y_standby: 0,
            y_cleaning: None,
            view: MachineView::default(),
            pending: None,
            cleaning_shown: false,
            _title: title,
        };
        p.draw();
        p
    }

    /// The Micra's state.
    pub fn set_view(&mut self, view: MachineView) {
        self.view = view;
        self.draw();
    }

    /// The Cleaning row's line: crema "Backflush due" when one is due.
    pub fn set_care_due(&mut self, due: bool) {
        if due {
            self.cleaning.set_line("Backflush due", color::CREMA);
        } else {
            self.cleaning.set_line("Flush and backflush", color::MUTED);
        }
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

    fn coffee_now(&self) -> Option<u16> {
        match self.pending {
            Some((Pending::Coffee(t), _)) => Some(t),
            _ => self.view.status.coffee.map(|c| (c.target * 10.0 + 0.5) as u16),
        }
    }

    fn standby_now(&self) -> Option<u16> {
        match self.pending {
            Some((Pending::Standby(m), _)) => Some(m),
            _ => self.view.status.standby.map(|s| if s.enabled { s.minutes } else { 0 }),
        }
    }

    /// Pre-brewing (water on, pause) and pre-infusion times as shown.
    fn pre_times(&self) -> (Option<Secs>, Option<Secs>, Option<Secs>) {
        let Some(p) = self.view.pre else { return (None, None, None) };
        let (mut a, mut b, mut c) = (p.prebrew_in, p.prebrew_out, p.preinfusion);
        match self.pending {
            Some((Pending::Prebrew(i, o), _)) => {
                if let Some(s) = &mut a {
                    s.value = i;
                }
                if let Some(s) = &mut b {
                    s.value = o;
                }
            }
            Some((Pending::Preinfusion(v), _)) => {
                if let Some(s) = &mut c {
                    s.value = v;
                }
            }
            _ => {}
        }
        (a, b, c)
    }

    fn draw(&mut self) {
        let s = self.view.status;
        let ok = self.connected();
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

        self.power.set(s.on, match s.on {
            Some(true) => "On",
            Some(false) => "Standby",
            None => "\u{2013}",
        }, ok);
        let steam_on = s.steam.map(|b| b.enabled);
        let steam_txt = match (steam_on, s.steam_level()) {
            (Some(true), Some(l)) => format!("On \u{b7} level {l}"),
            (Some(true), None) => "On".to_owned(),
            (Some(false), _) => "Off".to_owned(),
            (None, _) => "\u{2013}".to_owned(),
        };
        self.steam.set(steam_on, &steam_txt, ok);

        let coffee = self.coffee_now();
        self.coffee_row.set(&coffee.map_or("\u{2013}".to_owned(), |t| format!("{}.{} \u{b0}C", t / 10, t % 10)), "", ok && coffee.is_some());
        let now_c = s.coffee.map_or(String::new(), |c| format!("{:.1} \u{b0}C now", c.current));
        self.coffee.set_note(&now_c, color::MUTED);
        self.coffee.node.set_opa(if ok { 1.0 } else { 0.6 });

        // The level stays settable while steam is off, muted.
        self.level_seg.set(s.steam_level().map(|l| usize::from(l) - 1), ok && steam_on.unwrap_or(false));
        let target = s.steam.map_or(String::new(), |b| format!("{:.0} \u{b0}C", b.target));
        self.level.set_note(&target, color::MUTED);
        self.level.node.set_opa(if ok { 1.0 } else { 0.6 });

        let sb = self.standby_now();
        self.standby_row.set(&sb.map_or("\u{2013}".to_owned(), |m| if m == 0 { "Off".to_owned() } else { format!("{m} min") }), "", ok && sb.is_some());
        self.standby.node.set_opa(if ok { 1.0 } else { 0.6 });

        // Pre-infusion: the mode, then its times (pre-brewing two, pre-infusion one).
        let mut pre_rows = 0;
        if let Some(p) = self.view.pre {
            let mode = p.mode;
            // Switched off: the last values, dimmed, nothing to change.
            let live = !p.error.is_some_and(|e| e.is_off());
            let modes = p.modes();
            let three = modes.len() == 3;
            self.pre_seg.frame.set_hidden(!three);
            self.pre_seg2.frame.set_hidden(three);
            let seg = if three { &mut self.pre_seg } else { &mut self.pre_seg2 };
            seg.set(mode.and_then(|m| modes.iter().position(|x| *x == m)), live);
            let (a, b, c) = self.pre_times();
            let fmt = |s: Secs| format!("{}.{} s", s.value / 10, s.value % 10);
            match mode {
                Some(PreMode::PreBrewing) => {
                    if let (Some(a), Some(b)) = (a, b) {
                        self.pre_rows[0].set(&fmt(a), "water", live);
                        self.pre_rows[1].set(&fmt(b), "pause", live);
                        pre_rows = 2;
                    }
                }
                Some(PreMode::PreInfusion) => {
                    if let Some(c) = c {
                        self.pre_rows[0].set(&fmt(c), "soak", live);
                        pre_rows = 1;
                    }
                }
                _ => {}
            }
            match p.error {
                Some(e) => self.pre.set_note(e.text(), if e.is_off() { color::MUTED } else { color::AMBER }),
                None => self.pre.set_note("", color::MUTED),
            }
        }
        for (i, r) in self.pre_rows.iter_mut().enumerate() {
            let shown = i < pre_rows;
            for n in [&mut r.minus, &mut r.plus] {
                n.set_hidden(!shown);
            }
            r.value.node().set_hidden(!shown);
            r.caption.node().set_hidden(!shown);
        }
        self.pre_rows_shown = pre_rows;
        self.layout(pre_rows);
    }

    /// Stack the tiles that show; the list's length follows.
    fn layout(&mut self, pre_rows: usize) {
        let mut y = HEAD;
        self.y_toggles = y;
        self.power.node.set_pos(self.power.x, y);
        self.steam.node.set_pos(self.steam.x, y);
        y += TOGGLE_H + GAP;
        self.y_coffee = y;
        self.coffee.node.set_pos(SIDE, y);
        y += self.coffee_h() + GAP;
        self.y_level = y;
        self.level.node.set_pos(SIDE, y);
        y += self.level_h() + GAP;
        self.y_pre = self.view.pre.map(|_| y);
        self.pre.node.set_hidden(self.y_pre.is_none());
        if self.y_pre.is_some() {
            let h = self.pre_h(pre_rows);
            self.pre.node.set_pos(SIDE, y);
            self.pre.node.set_size(CW, h);
            y += h + GAP;
        }
        self.y_standby = y;
        self.standby.node.set_pos(SIDE, y);
        y += self.coffee_h() + GAP;
        self.y_cleaning = self.cleaning_shown.then_some(y);
        self.cleaning.node.set_hidden(!self.cleaning_shown);
        if self.cleaning_shown {
            self.cleaning.node.set_pos(SIDE, y);
            y += NAV_H + GAP;
        }
        self.list.set_length(y - GAP);
    }

    fn coffee_h(&self) -> i32 {
        self.coffee_row.mid + BTN / 2 + 14
    }

    fn level_h(&self) -> i32 {
        self.level_seg.y + SEG_H + 14
    }

    fn pre_h(&self, rows: usize) -> i32 {
        match rows {
            0 => self.pre_seg.y + SEG_H + 14,
            n => self.pre_rows[n - 1].mid + BTN / 2 + 14,
        }
    }

    /// Whether a touch at screen (x, y) is on the list (it scrolls).
    pub fn in_list(&self, x: i32, y: i32) -> bool {
        self.list.in_list(x, y)
    }

    /// A drag on the list (see [`ScrollList::drag`]).
    pub fn scroll_drag(&mut self, now: u32, dy: i32, end: bool) -> bool {
        self.list.drag(now, dy, end)
    }

    /// Set a stepper value to send later; a different one waiting goes now.
    fn pend(&mut self, now: u32, p: Pending) -> Option<Tap> {
        let flushed = match self.pending {
            Some((old, _)) if !old.same_kind(p) => self.to_tap(old),
            _ => None,
        };
        self.pending = Some((p, now));
        self.draw();
        flushed
    }

    fn to_tap(&self, p: Pending) -> Option<Tap> {
        Some(match p {
            Pending::Coffee(t) => Tap::Cmd(MicraCmd::Coffee(t)),
            Pending::Standby(m) => {
                let sb = self.view.status.standby?;
                let mode = if m == 0 { sb.mode } else { StandbyMode::LastBrewing };
                let minutes = if m == 0 { sb.minutes } else { m };
                Tap::Cmd(MicraCmd::SmartStandby(SmartStandby { enabled: m > 0, minutes, mode }))
            }
            Pending::Prebrew(i, o) => Tap::Pre(PreChange::Prebrew { in_: i, out: o }),
            Pending::Preinfusion(v) => Tap::Pre(PreChange::Preinfusion(v)),
        })
    }

    /// A tap at screen (x, y) on this page.
    pub fn tap(&mut self, now: u32, x: i32, y: i32) -> Option<Tap> {
        if self.list.back_hit(x, y) {
            return Some(Tap::Back);
        }
        if !self.list.in_list(x, y) {
            return None;
        }
        let ly = self.list.list_y(y);
        let tx = x - SIDE;
        let within = |top: i32, h: i32| (top..top + h).contains(&ly).then_some(ly - top);
        if let Some(cy) = self.y_cleaning.and_then(|t| within(t, NAV_H)) {
            let _ = cy;
            return Some(Tap::Cleaning);
        }
        // Pre-infusion works through the server: no Bluetooth link needed.
        if let (Some(t), Some(p)) = (self.y_pre, self.view.pre) {
            let rows = self.pre_rows_shown;
            if let Some(cy) = within(t, self.pre_h(rows)) {
                if p.error.is_some_and(|e| e.is_off()) {
                    return None;
                }
                let modes = p.modes();
                let seg = if modes.len() == 3 { &self.pre_seg } else { &self.pre_seg2 };
                if let Some(i) = seg.hit(tx, cy) {
                    let m = modes[i];
                    return (p.mode != Some(m)).then_some(Tap::Pre(PreChange::Mode(m)));
                }
                let (a, b, c) = self.pre_times();
                let step = p.step;
                for (r, row) in self.pre_rows.iter().take(rows).enumerate() {
                    let d = row.hit(tx, cy);
                    if d == 0 {
                        continue;
                    }
                    let up = d > 0;
                    let pend = match (p.mode, r, a, b, c) {
                        (Some(PreMode::PreBrewing), 0, Some(a), Some(b), _) => Pending::Prebrew(a.step(up, step), b.value),
                        (Some(PreMode::PreBrewing), 1, Some(a), Some(b), _) => Pending::Prebrew(a.value, b.step(up, step)),
                        (Some(PreMode::PreInfusion), 0, _, _, Some(c)) => Pending::Preinfusion(c.step(up, step)),
                        _ => return None,
                    };
                    return self.pend(now, pend);
                }
                return None;
            }
        }
        if !self.connected() {
            return None;
        }
        let s = self.view.status;
        if let Some(_cy) = within(self.y_toggles, TOGGLE_H) {
            let half = (CW - GAP) / 2;
            if tx < half {
                let on = s.on?;
                return Some(Tap::Cmd(MicraCmd::Power(!on)));
            }
            if tx >= half + GAP {
                let on = s.steam?.enabled;
                return Some(Tap::Cmd(MicraCmd::Steam(!on)));
            }
            return None;
        }
        if let Some(cy) = within(self.y_coffee, self.coffee_h()) {
            let d = self.coffee_row.hit(tx, cy);
            let cur = self.coffee_now()?;
            if d == 0 {
                return None;
            }
            let next = if d > 0 { cur + micra::COFFEE_STEP } else { cur.saturating_sub(micra::COFFEE_STEP) };
            return self.pend(now, Pending::Coffee(micra::coffee_target(next)));
        }
        if let Some(cy) = within(self.y_level, self.level_h()) {
            let i = self.level_seg.hit(tx, cy)?;
            let l = i as u8 + 1;
            return (s.steam_level() != Some(l)).then_some(Tap::Cmd(MicraCmd::SteamLevel(l)));
        }
        if let Some(cy) = within(self.y_standby, self.coffee_h()) {
            let d = self.standby_row.hit(tx, cy);
            let cur = self.standby_now()?;
            if d == 0 {
                return None;
            }
            let i = STANDBY_MINUTES.iter().position(|m| *m >= cur).unwrap_or(0) as i32;
            let j = (i + d).clamp(0, STANDBY_MINUTES.len() as i32 - 1) as usize;
            return self.pend(now, Pending::Standby(STANDBY_MINUTES[j]));
        }
        None
    }

    /// Steppers send once the taps stop; the list's fling moves on.
    pub fn update(&mut self, now: u32) -> Option<Tap> {
        self.list.update(now);
        let (p, at) = self.pending?;
        if now >= at + SEND_MS {
            self.pending = None;
            return self.to_tap(p);
        }
        None
    }

    /// Back to the top (the page opens there), Back showing.
    pub fn reset_scroll(&mut self) {
        self.list.reset();
    }
}
