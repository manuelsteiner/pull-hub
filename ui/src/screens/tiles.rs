//! The building blocks of the system center's list pages (Machine,
//! Settings): tiles in the system center's tile colours, toggles, segments,
//! − value + rows, a row that leads to another page, and the list itself,
//! which scrolls with its title under a floating Back pill.
//!
//! Layout (display px, 368 x 448): tiles 320 wide from x 24, 12 apart, 22 px
//! corners; − and + 52 px round; segments 46 px tall. Back floats over the
//! list as a pill: it slips away while the list scrolls down and comes back
//! when it scrolls up or reaches either end.

use super::icons::{Icon, IconKind};
use crate::fonts::Fonts;
use crate::lvx::{Font, Node, Text};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, H, W};

pub const SIDE: i32 = 24;
pub const CW: i32 = W - 2 * SIDE;
/// The whole page scrolls; the list's view starts at the top.
const TOP: i32 = 0;
/// The list's scroll bar ends here (above the Back pill).
const BAND: i32 = 372;
pub const GAP: i32 = 12;
const R: i32 = 22;
pub const PAD: i32 = 16;
pub const BTN: i32 = 52;
pub const SEG_H: i32 = 46;
pub const TOGGLE_H: i32 = 72;
pub const NAV_H: i32 = 76;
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

/// A tile across the list.
pub fn card(parent: &mut Node, h: i32) -> Node {
    let mut n = Node::container(parent, SIDE, 0, CW, h);
    n.set_radius(R);
    n.set_bg(color::TILE_FILL, 1.0);
    n.set_border(1, color::TILE_BORDER);
    n
}

/// Icon, name and state; tapping anywhere switches it. Several icons for
/// one that shows its state as an icon (appearance); one shows.
pub struct Toggle {
    pub node: Node,
    icons: Vec<Icon>,
    name: Text,
    value: Text,
    pub x: i32,
}

impl Toggle {
    pub fn new(parent: &mut Node, fonts: &Fonts, x: i32, w: i32, kinds: &[IconKind], name: &str) -> Toggle {
        let mut node = Node::container(parent, x, 0, w, TOGGLE_H);
        node.set_radius(R);
        // The icon in line with the name; the state under both gets the width.
        let mut t = Text::new(&mut node, fonts.body13_medium, color::TEXT);
        t.set_text(name);
        let value = Text::new(&mut node, fonts.small, color::MUTED);
        let (l1, l2, gap) = (t.font.line_height, value.font.line_height, 5);
        let y0 = (TOGGLE_H - l1 - gap - l2) / 2;
        let mut icons: Vec<Icon> = kinds.iter().map(|k| Icon::new(&mut node, *k)).collect();
        let iw = icons.iter().map(|i| i.w).max().unwrap_or(0);
        for i in &mut icons {
            let (w, h) = (i.w, i.h);
            i.place(PAD + (iw - w) / 2, y0 + (l1 - h) / 2);
        }
        t.node().set_pos(PAD + iw + 8, y0);
        let mut v = value;
        v.node().set_pos(PAD, y0 + l1 + gap);
        let mut tg = Toggle { node, icons, name: t, value: v, x };
        tg.show_icon(0);
        tg
    }

    /// Show icon `i` of the ones given at creation.
    pub fn show_icon(&mut self, i: usize) {
        for (j, ic) in self.icons.iter_mut().enumerate() {
            ic.node().set_hidden(j != i);
        }
    }

    /// `on`: crema when on; `None` while unknown.
    pub fn set(&mut self, on: Option<bool>, value: &str, enabled: bool) {
        let lit = on == Some(true);
        self.node.set_bg(if lit { color::mix(color::TILE_FILL, color::CREMA, 0.14) } else { color::TILE_FILL }, 1.0);
        self.node.set_border(1, if lit { color::mix(color::TILE_BORDER, color::CREMA, 0.5) } else { color::TILE_BORDER });
        for ic in &mut self.icons {
            ic.tint(lit.then_some(color::CREMA));
        }
        self.value.set_text(value);
        self.value.set_color(if lit { color::CREMA } else { color::MUTED });
        self.name.set_color(color::TEXT);
        self.node.set_opa(if enabled { 1.0 } else { 0.4 });
    }
}

/// A row of pill segments ("1 | 2 | 3"); one is selected.
pub struct Segments {
    pub frame: Node,
    cells: Vec<(Node, Text)>,
    /// Inside the tile.
    pub y: i32,
    cell_w: i32,
}

impl Segments {
    pub fn new(parent: &mut Node, font: Font, labels: &[&str], y: i32) -> Segments {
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

    pub fn set(&mut self, selected: Option<usize>, enabled: bool) {
        self.frame.set_opa(if enabled { 1.0 } else { 0.4 });
        for (i, (bg, t)) in self.cells.iter_mut().enumerate() {
            let on = Some(i) == selected;
            bg.set_hidden(!on);
            t.set_color(if on { color::TEXT } else { color::MUTED });
        }
    }

    /// The cell at (x, y) in tile coordinates.
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.y - 4 || y >= self.y + SEG_H + 4 || x < PAD {
            return None;
        }
        let i = (x - PAD) / self.cell_w;
        (i >= 0 && (i as usize) < self.cells.len()).then_some(i as usize)
    }
}

/// − value +, with a caption under the value or none.
pub struct StepRow {
    pub minus: Node,
    pub plus: Node,
    pub value: Text,
    pub caption: Text,
    /// Vertical middle inside the tile.
    pub mid: i32,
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
    pub fn new(parent: &mut Node, fonts: &Fonts, mid: i32) -> StepRow {
        let minus = round_button(parent, fonts, "\u{2212}", PAD, mid);
        let plus = round_button(parent, fonts, "+", CW - PAD - BTN, mid);
        let value = Text::new(parent, fonts.title, color::TEXT);
        let caption = Text::new(parent, fonts.small, color::MUTED);
        StepRow { minus, plus, value, caption, mid }
    }

    pub fn set(&mut self, value: &str, caption: &str, enabled: bool) {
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
    pub fn hit(&self, x: i32, y: i32) -> i32 {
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

    /// The tile height for a row in the middle `mid`.
    pub fn tile_h(&self) -> i32 {
        self.mid + BTN / 2 + 14
    }
}

/// A tile with a small label (and a note on the right) at the top.
pub struct Labelled {
    pub node: Node,
    _label: Text,
    note: Text,
}

pub fn labelled(parent: &mut Node, fonts: &Fonts, label: &str, h: i32) -> Labelled {
    let mut node = card(parent, h);
    let mut l = Text::new(&mut node, fonts.small, color::MUTED);
    l.set_text(label);
    l.node().set_pos(PAD, 12);
    let note = Text::new(&mut node, fonts.small, color::MUTED);
    Labelled { node, _label: l, note }
}

impl Labelled {
    pub fn set_note(&mut self, s: &str, c: u32) {
        self.note.set_text(s);
        self.note.set_color(c);
        let w = self.note.width();
        self.note.node().set_pos(CW - PAD - w, 12);
    }
}

/// The middle of a − value + row under a tile's label.
pub fn step_mid(fonts: &Fonts) -> i32 {
    12 + fonts.small.line_height + 8 + BTN / 2
}

/// The top of segments under a tile's label.
pub fn seg_y(fonts: &Fonts) -> i32 {
    12 + fonts.small.line_height + 10
}

/// A tile that leads to another page: icon, name, one line, chevron.
pub struct NavCard {
    pub node: Node,
    _keep: (Icon, Text, Text, Icon),
}

impl NavCard {
    /// The line under the name, and its colour.
    pub fn set_line(&mut self, line: &str, c: u32) {
        self._keep.2.set_text(line);
        self._keep.2.set_color(c);
    }
}

pub fn nav_card(parent: &mut Node, fonts: &Fonts, kind: IconKind, name: &str, line: &str) -> NavCard {
    let mut node = card(parent, NAV_H);
    let mut ci = Icon::new(&mut node, kind);
    let (iw, ih) = (ci.w, ci.h);
    ci.place(PAD, (NAV_H - ih) / 2);
    let mut cn = Text::new(&mut node, fonts.body13_medium, color::TEXT);
    cn.set_text(name);
    let mut cd = Text::new(&mut node, fonts.small, color::MUTED);
    cd.set_text(line);
    let (l1, l2) = (cn.font.line_height, cd.font.line_height);
    let y0 = (NAV_H - l1 - l2) / 2;
    cn.node().set_pos(PAD + iw + 14, y0);
    cd.node().set_pos(PAD + iw + 14, y0 + l1);
    let mut chev = Icon::new(&mut node, IconKind::Chevron);
    let (cw, ch) = (chev.w, chev.h);
    chev.place(CW - PAD - cw, (NAV_H - ch) / 2);
    NavCard { node, _keep: (ci, cn, cd, chev) }
}

/// A drag: the scroll at the touch-down, and the last two (ms, dy).
type DragState = (f32, (u32, i32), (u32, i32));

/// The page's list: it scrolls with its title, a thin bar shows where, and
/// Back floats over it. Build the tiles into `content`, then give the
/// list its length with [`ScrollList::set_length`].
pub struct ScrollList {
    pub content: Node,
    _view: Node,
    bar: Node,
    back: Node,
    _back_text: Text,
    back_rect: Rect,
    /// Where the scroll bar starts (under the title).
    head: i32,
    /// How much of Back shows (0..1), where it is going, and the scroll at
    /// which the list last turned (to tell up from down).
    back_k: f32,
    back_to: f32,
    turn_at: f32,
    /// How far the list is scrolled (px), its end, and a fling in progress.
    scroll: f32,
    max_scroll: i32,
    fling: Option<Tween>,
    /// While dragging: the scroll at the touch-down, and the last two (ms, dy).
    drag: Option<DragState>,
}

impl ScrollList {
    pub fn new(page: &mut Node, fonts: &Fonts, head: i32) -> ScrollList {
        let mut view = Node::container(page, 0, TOP, W, H - TOP);
        let content = Node::container(&mut view, 0, 0, W, 2 * H);
        let mut bar = Node::rect(page, W - 9, head, 3, 40, 2, color::DOT);
        bar.set_hidden(true);
        // Back: a pill on the page's black that floats over the list.
        let mut back = Node::container(page, 0, 0, 1, 1);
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
        let r = Rect { x: (W - bw) / 2, y: mid - bh / 2, w: bw, h: bh };
        back.set_pos(r.x, r.y);
        // Generous, and down to the screen's edge: taps near the bottom land low.
        let back_rect = Rect { x: r.x - 30, y: r.y - 16, w: r.w + 60, h: H - (r.y - 16) };
        ScrollList {
            content,
            _view: view,
            bar,
            back,
            _back_text: bt,
            back_rect,
            head,
            back_k: 1.0,
            back_to: 1.0,
            turn_at: 0.0,
            scroll: 0.0,
            max_scroll: 0,
            fling: None,
            drag: None,
        }
    }

    /// The list ends at `end` (content coordinates, under the last tile).
    pub fn set_length(&mut self, end: i32) {
        let total = end + END_PAD;
        self.content.set_size(W, total);
        self.max_scroll = (total - (H - TOP)).max(0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll as f32);
        self.apply_scroll();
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
        let view_h = BAND - self.head;
        if self.max_scroll > 0 {
            let total = (self.max_scroll + H - TOP) as f32;
            let bh = ((view_h as f32 * view_h as f32 / total) as i32).max(24);
            let by = self.head + ((view_h - bh) as f32 * self.scroll / self.max_scroll as f32) as i32;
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

    /// Whether a tap at screen (x, y) is on Back (while it shows).
    pub fn back_hit(&self, x: i32, y: i32) -> bool {
        self.back_k > 0.5 && self.back_rect.contains(x, y)
    }

    /// A drag on the list began or moved (`dy` since the touch went down), or
    /// ended (`end`). Returns true when the sheet should take it instead: a
    /// push up that starts at the end of the list closes the system center.
    pub fn drag(&mut self, now: u32, dy: i32, end: bool) -> bool {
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
    pub fn list_y(&self, y: i32) -> i32 {
        y - TOP + self.scroll.round() as i32
    }

    /// Back's slide and the fling move on.
    pub fn update(&mut self, now: u32) {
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
    }

    /// Back to the top (the page opens there), Back showing.
    pub fn reset(&mut self) {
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
