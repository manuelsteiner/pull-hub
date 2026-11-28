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
use super::icons::{Icon, IconKind};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, H, W};

/// Steppers send this long after the last tap.
const SEND_MS: u32 = 1_000;
/// Smart standby choices, minutes (0 = off).
const STANDBY_MINUTES: [u16; 7] = [0, 15, 30, 45, 60, 90, 120];

const SIDE: i32 = 24;
const CW: i32 = W - 2 * SIDE;
/// The whole page scrolls above the Back band; the tiles start under the
/// title and the status line.
const TOP: i32 = 0;
const HEAD: i32 = 92;
/// The list's scroll bar ends here (above the Back pill).
const BAND: i32 = 372;
const GAP: i32 = 12;
const R: i32 = 22;
const PAD: i32 = 16;
const BTN: i32 = 52;
const SEG_H: i32 = 46;
const TOGGLE_H: i32 = 72;
const NAV_H: i32 = 76;
/// Room under the last tile so it scrolls clear of Back.
const END_PAD: i32 = H - BAND + 20;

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
}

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

fn card(parent: &mut Node, h: i32) -> Node {
    let mut n = Node::container(parent, SIDE, 0, CW, h);
    n.set_radius(R);
    n.set_bg(color::TILE_FILL, 1.0);
    n.set_border(1, color::TILE_BORDER);
    n
}

/// Power or Steam: icon, name and state; tapping anywhere switches it.
struct Toggle {
    node: Node,
    icon: Icon,
    name: Text,
    value: Text,
    x: i32,
}

impl Toggle {
    fn new(parent: &mut Node, fonts: &Fonts, x: i32, w: i32, kind: IconKind, name: &str) -> Toggle {
        let mut node = Node::container(parent, x, 0, w, TOGGLE_H);
        node.set_radius(R);
        // The icon in line with the name; the state under both gets the width.
        let mut icon = Icon::new(&mut node, kind);
        let (iw, ih) = (icon.w, icon.h);
        let mut t = Text::new(&mut node, fonts.body13_medium, color::TEXT);
        t.set_text(name);
        let value = Text::new(&mut node, fonts.small, color::MUTED);
        let (l1, l2, gap) = (t.font.line_height, value.font.line_height, 5);
        let y0 = (TOGGLE_H - l1 - gap - l2) / 2;
        icon.place(PAD, y0 + (l1 - ih) / 2);
        t.node().set_pos(PAD + iw + 8, y0);
        let mut v = value;
        v.node().set_pos(PAD, y0 + l1 + gap);
        Toggle { node, icon, name: t, value: v, x }
    }

    fn set(&mut self, on: Option<bool>, value: &str, enabled: bool) {
        let lit = on == Some(true);
        self.node.set_bg(if lit { color::mix(color::TILE_FILL, color::CREMA, 0.14) } else { color::TILE_FILL }, 1.0);
        self.node.set_border(1, if lit { color::mix(color::TILE_BORDER, color::CREMA, 0.5) } else { color::TILE_BORDER });
        self.icon.tint(lit.then_some(color::CREMA));
        self.value.set_text(value);
        self.value.set_color(if lit { color::CREMA } else { color::MUTED });
        self.name.set_color(color::TEXT);
        self.node.set_opa(if enabled { 1.0 } else { 0.4 });
    }
}

/// A row of pill segments ("1 | 2 | 3"); one is selected.
struct Segments {
    frame: Node,
    cells: Vec<(Node, Text)>,
    /// Inside the tile.
    y: i32,
    cell_w: i32,
}

impl Segments {
    fn new(parent: &mut Node, font: crate::lvx::Font, labels: &[&str], y: i32) -> Segments {
        let w = CW - 2 * PAD;
        let cell_w = w / labels.len() as i32;
        let mut frame = Node::container(parent, PAD, y, w, SEG_H);
        frame.set_radius(SEG_H / 2);
        frame.set_border(1, color::HAIRLINE);
        let mut cells = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            let x = i as i32 * cell_w;
            let mut bg = Node::rect(&mut frame, x + 3, 3, cell_w - 6, SEG_H - 6, (SEG_H - 6) / 2, color::TILE_BORDER);
            bg.set_hidden(true);
            let mut t = Text::new(&mut frame, font, color::MUTED);
            t.set_text(l);
            let (tw, lh) = (t.width(), t.font.line_height);
            t.node().set_pos(x + (cell_w - tw) / 2, (SEG_H - lh) / 2);
            cells.push((bg, t));
        }
        Segments { frame, cells, y, cell_w }
    }

    fn set(&mut self, selected: Option<usize>, enabled: bool) {
        self.frame.set_opa(if enabled { 1.0 } else { 0.4 });
        for (i, (bg, t)) in self.cells.iter_mut().enumerate() {
            let on = Some(i) == selected;
            bg.set_hidden(!on);
            t.set_color(if on { color::TEXT } else { color::MUTED });
        }
    }

    /// The cell at (x, y) in tile coordinates.
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.y - 4 || y >= self.y + SEG_H + 4 || x < PAD {
            return None;
        }
        let i = (x - PAD) / self.cell_w;
        (i >= 0 && (i as usize) < self.cells.len()).then_some(i as usize)
    }
}

/// − value +, with a caption under the value (pre-infusion) or none.
struct StepRow {
    minus: Node,
    plus: Node,
    value: Text,
    caption: Text,
    /// Vertical middle inside the tile.
    mid: i32,
}

fn round_button(parent: &mut Node, fonts: &Fonts, label: &str, x: i32, mid: i32) -> Node {
    let mut n = Node::container(parent, x, mid - BTN / 2, BTN, BTN);
    n.set_radius(BTN / 2);
    n.set_border(1, color::HAIRLINE);
    let mut t = Text::new(&mut n, fonts.title, color::TEXT);
    t.set_text(label);
    let (tw, lh) = (t.width(), t.font.line_height);
    t.node().set_pos((BTN - tw) / 2, (BTN - lh) / 2);
    n
}

impl StepRow {
    fn new(parent: &mut Node, fonts: &Fonts, mid: i32) -> StepRow {
        let minus = round_button(parent, fonts, "\u{2212}", PAD, mid);
        let plus = round_button(parent, fonts, "+", CW - PAD - BTN, mid);
        let value = Text::new(parent, fonts.title, color::TEXT);
        let caption = Text::new(parent, fonts.small, color::MUTED);
        StepRow { minus, plus, value, caption, mid }
    }

    fn set(&mut self, value: &str, caption: &str, enabled: bool) {
        self.value.set_text(value);
        self.caption.set_text(caption);
        let (vw, vh) = (self.value.width(), self.value.font.line_height);
        let (cw, ch) = (self.caption.width(), if caption.is_empty() { 0 } else { self.caption.font.line_height });
        let top = self.mid - (vh + ch) / 2;
        self.value.node().set_pos((CW - vw) / 2, top);
        self.caption.node().set_pos((CW - cw) / 2, top + vh - 2);
        self.value.set_color(if enabled { color::TEXT } else { color::DIM });
        for n in [&mut self.minus, &mut self.plus] {
            n.set_opa(if enabled { 1.0 } else { 0.4 });
        }
    }

    /// -1 (−), +1 (+) or 0 at (x, y) in tile coordinates (a little larger than drawn).
    fn hit(&self, x: i32, y: i32) -> i32 {
        if (y - self.mid).abs() > BTN / 2 + 6 {
            return 0;
        }
        if x < PAD + BTN + 16 {
            -1
        } else if x >= CW - PAD - BTN - 16 {
            1
        } else {
            0
        }
    }
}

/// A tile with a small label (and a note on the right) at the top.
struct Labelled {
    node: Node,
    _label: Text,
    note: Text,
}

fn labelled(parent: &mut Node, fonts: &Fonts, label: &str, h: i32) -> Labelled {
    let mut node = card(parent, h);
    let mut l = Text::new(&mut node, fonts.small, color::MUTED);
    l.set_text(label);
    l.node().set_pos(PAD, 12);
    let note = Text::new(&mut node, fonts.small, color::MUTED);
    Labelled { node, _label: l, note }
}

impl Labelled {
    fn set_note(&mut self, s: &str, c: u32) {
        self.note.set_text(s);
        self.note.set_color(c);
        let w = self.note.width();
        self.note.node().set_pos(CW - PAD - w, 12);
    }
}

pub struct MachinePage {
    pub page: Node,
    status: Text,
    content: Node,
    bar: Node,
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
    cleaning: Node,
    /// Tile tops in the list (content coordinates); `None`: not shown.
    y_toggles: i32,
    y_coffee: i32,
    y_level: i32,
    y_pre: Option<i32>,
    y_standby: i32,
    y_cleaning: Option<i32>,
    back_rect: Rect,
    back: Node,
    /// How much of Back shows (0..1), where it is going, and the scroll at
    /// which the list last turned (to tell up from down).
    back_k: f32,
    back_to: f32,
    turn_at: f32,
    view: MachineView,
    pending: Option<(Pending, u32)>,
    cleaning_shown: bool,
    /// How far the list is scrolled (px), its end, and a fling in progress.
    scroll: f32,
    max_scroll: i32,
    fling: Option<Tween>,
    /// While dragging: the scroll at the touch-down, and the last two (ms, dy).
    drag: Option<(f32, (u32, i32), (u32, i32))>,
    _title: Text,
    /// Owned so their pixels and nodes outlive the page's lifetime here.
    _keep: (Node, Icon, Text, Text, Icon, Text),
}

impl MachinePage {
    /// `back`: puts the page's Back pill (the system center's) and returns its rect.
    pub fn new(sheet: &mut Node, fonts: &Fonts) -> MachinePage {
        let mut page = Node::container(sheet, 0, 0, W, H);
        let mut view = Node::container(&mut page, 0, TOP, W, H - TOP);
        let mut content = Node::container(&mut view, 0, 0, W, 2 * H);
        let mut title = caps(&mut content, fonts, 36);
        set_caps(&mut title, "MACHINE", 36);
        let status = Text::new(&mut content, fonts.small, color::MUTED);
        let half = (CW - GAP) / 2;
        let power = Toggle::new(&mut content, fonts, SIDE, half, IconKind::CardPower, "Power");
        let steam = Toggle::new(&mut content, fonts, SIDE + half + GAP, half, IconKind::CardSteam, "Steam");

        let lh = fonts.small.line_height;
        let step_mid = 12 + lh + 8 + BTN / 2;
        let step_h = step_mid + BTN / 2 + 14;
        let mut coffee = labelled(&mut content, fonts, "Coffee", step_h);
        let coffee_row = StepRow::new(&mut coffee.node, fonts, step_mid);

        let seg_y = 12 + lh + 10;
        let mut level = labelled(&mut content, fonts, "Steam level", seg_y + SEG_H + 14);
        let level_seg = Segments::new(&mut level.node, fonts.body13, &["1", "2", "3"], seg_y);

        let mut pre = labelled(&mut content, fonts, "Pre-infusion", seg_y + SEG_H + 14);
        let pre_seg = Segments::new(&mut pre.node, fonts.small, &["Off", "Pre-brew", "Pre-infuse"], seg_y);
        let pre_seg2 = Segments::new(&mut pre.node, fonts.small, &["Off", "Pre-brew"], seg_y);
        let mid1 = seg_y + SEG_H + 12 + BTN / 2;
        let pre_rows = [StepRow::new(&mut pre.node, fonts, mid1), StepRow::new(&mut pre.node, fonts, mid1 + BTN + 10)];

        let mut standby = labelled(&mut content, fonts, "Standby after", step_h);
        let standby_row = StepRow::new(&mut standby.node, fonts, step_mid);

        let mut cleaning = card(&mut content, NAV_H);
        let mut ci = Icon::new(&mut cleaning, IconKind::CardClean);
        let (iw, ih) = (ci.w, ci.h);
        ci.place(PAD, (NAV_H - ih) / 2);
        let mut cn = Text::new(&mut cleaning, fonts.body13_medium, color::TEXT);
        cn.set_text("Cleaning");
        let mut cd = Text::new(&mut cleaning, fonts.small, color::MUTED);
        cd.set_text("Flush and backflush");
        let (l1, l2) = (cn.font.line_height, cd.font.line_height);
        let y0 = (NAV_H - l1 - l2) / 2;
        cn.node().set_pos(PAD + iw + 14, y0);
        cd.node().set_pos(PAD + iw + 14, y0 + l1);
        let mut chev = Icon::new(&mut cleaning, IconKind::Chevron);
        let (cw, ch) = (chev.w, chev.h);
        chev.place(CW - PAD - cw, (NAV_H - ch) / 2);

        let mut bar = Node::rect(&mut page, W - 9, HEAD, 3, 40, 2, color::DOT);
        bar.set_hidden(true);

        // Back: a pill on the page's black that floats over the list.
        let mut back = Node::container(&mut page, 0, 0, 1, 1);
        back.set_radius(px(20.0));
        back.set_bg(color::BG, 0.92);
        back.set_border(1, color::HAIRLINE);
        let mut bt = Text::new(&mut back, fonts.body, color::MUTED);
        bt.set_text("Back");
        let (padx, pady) = (px(12.0), px(5.0));
        let (bw, bh) = (bt.width() + 2 * padx + 2, bt.font.line_height + 2 * pady + 2);
        back.set_size(bw, bh);
        bt.node().set_pos(padx, pady);
        let mid = px(292.0 - 22.0) - fonts.body.line_height / 2;
        let back_rect = Rect { x: (W - bw) / 2, y: mid - bh / 2, w: bw, h: bh };
        back.set_pos(back_rect.x, back_rect.y);
        // Generous, and down to the screen's edge: taps near the bottom land low.
        let back_rect = Rect { x: back_rect.x - 30, y: back_rect.y - 16, w: back_rect.w + 60, h: H - (back_rect.y - 16) };

        let mut p = MachinePage {
            page,
            status,
            content,
            bar,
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
            back_rect,
            back,
            back_k: 1.0,
            back_to: 1.0,
            turn_at: 0.0,
            view: MachineView::default(),
            pending: None,
            cleaning_shown: false,
            scroll: 0.0,
            max_scroll: 0,
            fling: None,
            drag: None,
            _title: title,
            _keep: (view, ci, cn, cd, chev, bt),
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
        self.cleaning.set_hidden(!self.cleaning_shown);
        if self.cleaning_shown {
            self.cleaning.set_pos(SIDE, y);
            y += NAV_H + GAP;
        }
        let total = y - GAP + END_PAD;
        self.content.set_size(W, total);
        self.max_scroll = (total - (H - TOP)).max(0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll as f32);
        self.apply_scroll();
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

    fn apply_scroll(&mut self) {
        self.content.set_translate(0.0, -self.scroll);
        // Back slips away on the way down and returns on the way up or at an end.
        let at_end = self.scroll <= 0.5 || self.scroll >= self.max_scroll as f32 - 0.5;
        if at_end {
            self.back_to = 1.0;
            self.turn_at = self.scroll;
        } else if self.scroll > self.turn_at + 12.0 {
            self.back_to = 0.0;
            self.turn_at = self.scroll;
        } else if self.scroll < self.turn_at - 12.0 {
            self.back_to = 1.0;
            self.turn_at = self.scroll;
        } else if (self.back_to == 0.0 && self.scroll > self.turn_at) || (self.back_to == 1.0 && self.scroll < self.turn_at) {
            self.turn_at = self.scroll;
        }
        let view_h = BAND - HEAD;
        if self.max_scroll > 0 {
            let total = (self.max_scroll + H - TOP) as f32;
            let bh = ((view_h as f32 * view_h as f32 / total) as i32).max(24);
            let by = HEAD + ((view_h - bh) as f32 * self.scroll / self.max_scroll as f32) as i32;
            self.bar.set_size(3, bh);
            self.bar.set_pos(W - 9, by);
            self.bar.set_hidden(false);
        } else {
            self.bar.set_hidden(true);
        }
    }

    /// Whether a touch at screen (x, y) is on the list (it scrolls): all of
    /// the page (Back is a tap).
    pub fn in_list(&self, _x: i32, y: i32) -> bool {
        (TOP..H).contains(&y)
    }

    /// A drag on the list began or moved (`dy` since the touch went down), or
    /// ended (`end`). Returns true when the sheet should take it instead: a
    /// push up that starts at the end of the list closes the system center.
    pub fn scroll_drag(&mut self, now: u32, dy: i32, end: bool) -> bool {
        let max = self.max_scroll as f32;
        let (base, prev, last) = match self.drag {
            Some(d) => d,
            None if end => return false,
            None => {
                if dy < 0 && self.scroll >= max - 0.5 {
                    return true;
                }
                self.fling = None;
                (self.scroll, (now, 0), (now, 0))
            }
        };
        if end {
            self.drag = None;
            // Keep going a little in the direction of the last movement.
            let dt = (now.max(last.0) - prev.0).max(1) as f32;
            let v = (dy - prev.1) as f32 / dt; // px per ms, finger direction
            let to = (self.scroll - v * 220.0).clamp(0.0, max);
            if (to - self.scroll).abs() > 1.0 {
                self.fling = Some(Tween::new(now, 420, self.scroll, to, Ease::Out));
            }
            return false;
        }
        let prev = if now.saturating_sub(last.0) > 0 { last } else { prev };
        self.drag = Some((base, prev, (now, dy)));
        self.scroll = (base - dy as f32).clamp(0.0, max);
        self.apply_scroll();
        false
    }

    /// Screen y to list y.
    fn list_y(&self, y: i32) -> i32 {
        y - TOP + self.scroll.round() as i32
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
        if self.back_k > 0.5 && self.back_rect.contains(x, y) {
            return Some(Tap::Back);
        }
        if !self.in_list(x, y) {
            return None;
        }
        let ly = self.list_y(y);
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
        if (self.back_k - self.back_to).abs() > 0.01 {
            self.back_k += (self.back_to - self.back_k) * 0.3;
            if (self.back_k - self.back_to).abs() <= 0.01 {
                self.back_k = self.back_to;
            }
            let k = Ease::Ease.apply(self.back_k);
            self.back.set_translate(0.0, (1.0 - k) * 70.0);
            self.back.set_opa(k);
        }
        if let Some(f) = self.fling {
            self.scroll = f.at(now).clamp(0.0, self.max_scroll as f32);
            self.apply_scroll();
            if now >= f.start_ms + f.dur_ms {
                self.fling = None;
            }
        }
        let (p, at) = self.pending?;
        if now >= at + SEND_MS {
            self.pending = None;
            return self.to_tap(p);
        }
        None
    }

    /// Back to the top (the page opens there), Back showing.
    pub fn reset_scroll(&mut self) {
        self.back_k = 1.0;
        self.back_to = 1.0;
        self.turn_at = 0.0;
        self.back.set_translate(0.0, 0.0);
        self.back.set_opa(1.0);
        self.scroll = 0.0;
        self.fling = None;
        self.drag = None;
        self.apply_scroll();
    }
}
