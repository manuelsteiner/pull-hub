//! System center (spec "System center"): a sheet pulled down from the top of
//! the ready screen with the menu (Setup, Info tiles, battery and update
//! lines), the Wi-Fi setup page (QR code, hotspot countdown) and the
//! read-only Info page. With the ShotStopper's remote firmware a third tile,
//! Clean, comes first: the Clean page lists Flush and both backflushes, and
//! the backflushes have a prep page with "Hold to start" (spec "Clean").
//!
//! Addition to the spec: a brightness slider under the tiles (small sun,
//! track, large sun). Drag or tap; the view applies it at once and reports
//! the final value with `BrightnessSet` when the finger lifts. Next to it a
//! round button cycles the appearance: Dark (moon), Light (sun), Auto (half
//! circle: light from sunrise to sunset).
//!
//! EXPERIMENT (sound, spec option A): a volume slider under it (small
//! speaker), with a round mute button under the appearance button; mute keeps
//! the level. The update is one pill, "Install update 0.3.2".

use pull_core::ui::{CleanProgram, HotspotInfo, SystemInfo, ThemeMode, Tile, UiEvent, BRIGHTNESS_DEFAULT, BRIGHTNESS_MIN};

use crate::theme::color::theme;

use super::clean::{caps, set_caps, title};
use super::common::{breathe, IconKind, Paragraph};
use super::fill::{self, HoldFill};
use super::machine::{MachinePage, Tap as MachineTap};
use super::icons::Icon;
use crate::fonts::Fonts;
use crate::lvx::{Node, Text, VCanvas};
use crate::motion::{Ease, Tween};
use crate::path::Pt;
use crate::theme::{color, px, H, W};

/// The two slider rows of the menu page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderKind {
    Brightness,
    /// EXPERIMENT (sound).
    Volume,
}

/// Pull distance that opens or closes the sheet (prototype: 70 px).
pub const SNAP_PX: i32 = 107; // 70 * 1.53
/// Top band where a pull-down starts (prototype: 36 px).
pub const PULL_ZONE_PX: i32 = 55; // 36 * 1.53
const SHEET_MS: u32 = 450;
const PAGE_MS: u32 = 350;
const IDLE_CLOSE_MS: u32 = 30_000;
/// A hotspot stop this soon after a touch was the "Stop hotspot" tap.
const STOP_TAP_MS: u32 = 2_000;

use crate::theme::color::{ROW_LINE, TILE_BORDER, TILE_FILL};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Menu,
    Setup,
    Info,
    Clean,
    Prep,
    Machine,
}

const PAGES: [Page; 6] = [Page::Menu, Page::Setup, Page::Info, Page::Clean, Page::Prep, Page::Machine];

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    /// The touch area of a small button: invisibly larger than what is drawn,
    /// about 7 mm tall at the panel's ~320 ppi (the pills themselves are ~3 mm).
    fn hit(self) -> Rect {
        let (dx, dy) = (px(10.0), px(16.0));
        Rect { x: self.x - dx, y: self.y - dy, w: self.w + 2 * dx, h: self.h + 2 * dy }
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// A pill button (prototype `.lnk`): 12 px muted text, 1 px hairline border.
struct Pill {
    node: Node,
    text: Text,
}

impl Pill {
    fn new(parent: &mut Node, fonts: &Fonts, label: &str) -> Pill {
        let mut node = Node::container(parent, 0, 0, 1, 1);
        node.set_radius(px(20.0));
        node.set_border(1, color::HAIRLINE);
        let mut text = Text::new(&mut node, fonts.body, color::MUTED);
        text.set_text(label);
        let (padx, pady) = (px(10.0), px(4.0));
        let (w, h) = (text.width() + 2 * padx + 2, text.font.line_height + 2 * pady + 2);
        node.set_size(w, h);
        text.node().set_pos(padx, pady);
        Pill { node, text }
    }
    fn size(&self) -> (i32, i32) {
        (self.text.width() + 2 * px(10.0) + 2, self.text.font.line_height + 2 * px(4.0) + 2)
    }
}

struct TileView {
    node: Node,
    rect: Rect,
    /// Owned so its pixels outlive the canvas that shows them.
    icon: Icon,
    text: Text,
}

fn tile(parent: &mut Node, fonts: &Fonts, x: i32, y: i32, kind: IconKind, label: &str) -> TileView {
    let s = px(84.0);
    let mut node = Node::container(parent, x, y, s, s);
    node.set_bg(TILE_FILL, 1.0);
    node.set_border(1, TILE_BORDER);
    let icon = Icon::new(&mut node, kind);
    let mut text = Text::new(&mut node, fonts.body, color::TEXT);
    text.set_text(label);
    let mut t = TileView { node, rect: Rect { x, y, w: s, h: s }, icon, text };
    t.layout(x, y, s, s, px(18.0));
    t
}

impl TileView {
    fn layout(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32) {
        self.rect = Rect { x, y, w, h };
        self.node.set_pos(x, y);
        self.node.set_size(w, h);
        self.node.set_radius(radius);
        let gap = px(8.0);
        let col = self.icon.h + gap + self.text.font.line_height;
        let top = (h - col) / 2;
        let iw = self.icon.w;
        self.icon.place((w - iw) / 2, top);
        let tw = self.text.width();
        let ih = self.icon.h;
        self.text.node().set_pos((w - tw) / 2, top + ih + gap);
    }
}

fn small_caps(parent: &mut Node, fonts: &Fonts, text: &str, top: i32) -> Text {
    let mut t = Text::new(parent, fonts.small, color::MUTED);
    t.set_letter_space((0.08 * px(11.0) as f32).round() as i32);
    t.set_text(text);
    let x = (W - t.width()) / 2;
    t.node().set_pos(x, top);
    t
}

/// A slider row on the menu page: brightness (from `BRIGHTNESS_MIN`) or volume (from 0).
struct Slider {
    _low: Icon,
    _track: Node,
    fill: Node,
    knob: Node,
    /// Track span in display px (x of 0 % and 100 %) and its centre line.
    x0: i32,
    x1: i32,
    cy: i32,
    /// Touch area (the whole row, generous vertically).
    rect: Rect,
    percent: u8,
    min: u8,
}

impl Slider {
    fn new(parent: &mut Node, x: i32, y: i32, w: i32, low: IconKind, min: u8, initial: u8) -> Slider {
        let mut low = Icon::new(parent, low);
        let row_h = px(15.0);
        let cy = y + row_h / 2;
        low.place(x, cy - low.h / 2);
        let gap = px(10.0);
        let (x0, x1) = (x + low.w + gap, x + w - px(6.0));
        let th = px(3.0);
        let track = Node::rect(parent, x0, cy - th / 2, x1 - x0, th, th, color::HAIRLINE);
        let fill = Node::rect(parent, x0, cy - th / 2, 1, th, th, color::MUTED);
        let k = px(12.0);
        let knob = Node::rect(parent, x0, cy - k / 2, k, k, k, color::TEXT);
        let pad = px(12.0);
        let rect = Rect { x: x - pad, y: y - pad, w: w + 2 * pad, h: row_h + 2 * pad };
        let mut s = Slider { _low: low, _track: track, fill, knob, x0, x1, cy, rect, percent: 0, min };
        s.set(initial);
        s
    }

    fn set(&mut self, percent: u8) {
        self.percent = percent.clamp(self.min, 100);
        let f = f32::from(self.percent - self.min) / f32::from(100 - self.min);
        let x = self.x0 + ((self.x1 - self.x0) as f32 * f).round() as i32;
        let th = px(3.0);
        self.fill.set_size((x - self.x0).max(1), th);
        let k = px(12.0);
        self.knob.set_pos(x - k / 2, self.cy - k / 2);
    }

    /// Percentage for a finger at display x (whole steps of 5 %).
    fn percent_at(&self, x: i32) -> u8 {
        let f = ((x - self.x0) as f32 / (self.x1 - self.x0) as f32).clamp(0.0, 1.0);
        let p = f32::from(self.min) + f * f32::from(100 - self.min);
        ((p / 5.0).round() * 5.0).clamp(f32::from(self.min), 100.0) as u8
    }
}

struct Menu {
    page: Node,
    clean: TileView,
    /// Instead of Clean once a Micra is set up (its page leads to cleaning).
    machine: TileView,
    setup: TileView,
    info: TileView,
    /// Top of the tile row and which first tile shows (Clean, Machine or none).
    tiles_top: i32,
    clean_shown: Option<Option<Tile>>,
    slider: Slider,
    _appearance: Node,
    /// One icon per setting (LVGL holds their pixels); only the current one shows.
    appearance_icons: [Icon; 3],
    appearance_rect: Rect,
    theme_mode: ThemeMode,
    volume: Slider,
    _mute: Node,
    /// Sound on (two waves) and muted (crossed out); only one shows.
    mute_icons: [Icon; 2],
    mute_rect: Rect,
    muted: bool,
    /// Halfway between the brightness and the volume row: the rows' touch
    /// areas overlap (they are larger than drawn), this line divides them.
    rows_split: i32,
    battery_icon: Icon,
    battery: Text,
    /// "Install update 0.3.2": download icon and text in one pill.
    install: Node,
    install_icon: Icon,
    install_text: Text,
    update_rect: Rect,
    lines_top: i32,
}

struct Setup {
    page: Node,
    _qr_box: Node,
    qr: VCanvas,
    qr_text: String,
    /// Bottom edge of the QR box (display px).
    qr_bottom: i32,
    join: Text,
    ssid: Text,
    status_dot: Node,
    status: Text,
    countdown: Text,
    stop: Pill,
    stop_rect: Rect,
    /// "Starting hotspot", under the empty QR box until the hotspot is up.
    starting: Text,
    starting_since: u32,
    ends_at: u32,
    phone: bool,
    status_since: u32,
}

struct InfoRowView {
    label: Text,
    value: Text,
    dot: Node,
    line: Node,
}

struct InfoPage {
    page: Node,
    rows: Vec<InfoRowView>,
    rows_top: i32,
    back_rect: Rect,
}

/// The Clean page: three rows and Back.
struct CleanPage {
    page: Node,
    /// Touch areas of Flush, Backflush, Backflush with detergent.
    rows: [Rect; 3],
    back_rect: Rect,
    /// Owned so their pixels outlive the canvases.
    _chevrons: Vec<Icon>,
}

/// A backflush prep page: the blind basket from above, what to do, how long,
/// Back and "Hold to start".
struct PrepPage {
    page: Node,
    title: Text,
    art: VCanvas,
    text: Paragraph,
    sub: Text,
    back_rect: Rect,
    /// Holding anywhere (but Back) fills the page and starts the program.
    start: HoldFill,
    program: CleanProgram,
}

/// Clean page rows (mockup `clean.html`): name and one line.
const CLEAN_ROWS: [(CleanProgram, &str, &str); 3] = [
    (CleanProgram::Flush, "Flush", "2 s through the group"),
    (CleanProgram::Backflush, "Backflush", "Water, 5 \u{d7} 10 s"),
    (CleanProgram::DetergentBackflush, "With detergent", "Detergent, 8 \u{d7} 10 s"),
];

fn prep_text(p: CleanProgram) -> (&'static str, &'static str) {
    match p {
        CleanProgram::DetergentBackflush => ("Lock in the blind basket with a quarter teaspoon of detergent.", "8 \u{d7} 10 s on, 10 s off \u{b7} about 2\u{bd} min"),
        _ => ("Lock in the blind basket, clean, without detergent.", "5 \u{d7} 10 s on, 10 s off \u{b7} about 1\u{bd} min"),
    }
}

/// The blind basket from above: rim, solid floor, detergent specks.
fn draw_basket(cv: &mut VCanvas, detergent: bool) {
    use crate::path::Pt;
    let c = Pt::new(52.0, 52.0);
    let disc = |r: f32| -> Vec<Pt> {
        (0..=72).map(|i| {
            let a = i as f32 / 72.0 * std::f32::consts::TAU;
            Pt::new(c.x + r * a.cos(), c.y + r * a.sin())
        }).collect()
    };
    cv.clear();
    // Translucent, so the hold fill shows through: a faint wall, the floor a
    // little lighter, the rims drawn over them.
    cv.fill(&disc(44.0), color::TEXT, 0.07);
    cv.fill(&disc(34.0), color::TEXT, 0.07);
    cv.stroke(&[disc(44.0)], 1.5, color::TEXT, 1.0);
    cv.stroke(&[disc(34.0)], 1.5, color::HAIRLINE, 1.0);
    if detergent {
        for (x, y, r) in [(47.0, 50.0, 2.0), (54.0, 47.0, 1.6), (56.0, 55.0, 2.2), (49.0, 57.0, 1.4), (60.0, 51.0, 1.2)] {
            cv.circle(Pt::new(x, y), r, color::CREMA, color::CREMA, 0.0);
        }
    }
    cv.commit();
}

/// A `Back` pill centred at `cx` in the bottom slot; returns its touch area.
fn back_pill(page: &mut Node, fonts: &Fonts, cx: i32) -> Rect {
    let mut back = Pill::new(page, fonts, "Back");
    let (bw, bh) = back.size();
    let r = Rect { x: cx - bw / 2, y: bottom_mid(fonts) - bh / 2, w: bw, h: bh };
    back.node.set_pos(r.x, r.y);
    // Down to the screen's edge: taps near the bottom land low.
    let h = r.hit();
    Rect { h: H - h.y, ..h }
}

/// The middle of the bottom slot (the ready screen's hint line).
fn bottom_mid(fonts: &Fonts) -> i32 {
    px(292.0 - 22.0) - fonts.body.line_height / 2
}

pub struct SystemCenter {
    sheet: Node,
    grab: Node,
    menu: Menu,
    setup: Setup,
    info: InfoPage,
    clean: CleanPage,
    prep: PrepPage,
    machine: Box<MachinePage>,
    fonts: Fonts,
    page: Page,
    page_fade: [Tween; 6],
    /// Sheet position 0 (closed) .. 1 (open).
    pos: Tween,
    open: bool,
    dragging: Option<f32>,
    last_touch: u32,
    hotspot: Option<HotspotInfo>,
    /// The hotspot stopped without a tap (timed out, or the phone saved the
    /// settings): close straight to the ready screen.
    close_to_ready: bool,
}

impl SystemCenter {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> SystemCenter {
        let mut sheet = Node::container(parent, 0, 0, W, H);
        sheet.set_bg(color::BG, 1.0);
        sheet.set_translate(0.0, -(H as f32));
        sheet.set_hidden(true);

        // ---- menu
        let mut page = Node::container(&mut sheet, 0, 0, W, H);
        let lh_small = fonts.small.line_height;
        let tiles = px(84.0);
        // Column: "PULL", 16, tiles, 16, brightness, 24, volume, 16, the battery
        // line, 10, the update pill (space kept when there is no update), centred.
        let slider_h = px(15.0);
        let pill_h = fonts.body.line_height + 2 * px(4.0) + 2;
        // The round buttons (30) must not touch: rows 39 apart, 9 between the buttons.
        let row_gap = px(24.0);
        let col = lh_small + px(16.0) + tiles + px(16.0) + 2 * slider_h + row_gap + px(16.0) + lh_small + px(10.0) + pill_h;
        let top = (H - col) / 2;
        small_caps(&mut page, fonts, "PULL", top);
        let tiles_top = top + lh_small + px(16.0);
        let gap = px(14.0);
        let x0 = (W - 2 * tiles - gap) / 2;
        let clean = tile(&mut page, fonts, x0, tiles_top, IconKind::Clean, "Clean");
        let machine = tile(&mut page, fonts, x0, tiles_top, IconKind::Machine, "Machine");
        let setup = tile(&mut page, fonts, x0, tiles_top, IconKind::Wifi, "Setup");
        let info = tile(&mut page, fonts, x0 + tiles + gap, tiles_top, IconKind::Info, "Info");
        // Slider row: the slider, then the round appearance button at the right end
        // (moon Dark, sun Light, half circle Auto; a tap cycles).
        let row_w = 2 * tiles + gap;
        let (bd, bgap) = (px(30.0), px(14.0));
        let slider_top = tiles_top + tiles + px(16.0);
        let slider = Slider::new(&mut page, x0, slider_top, row_w - bd - bgap, IconKind::SunLow, BRIGHTNESS_MIN, BRIGHTNESS_DEFAULT);
        let (bx, by) = (x0 + row_w - bd, slider_top + slider_h / 2 - bd / 2);
        let mut button = Node::container(&mut page, bx, by, bd, bd);
        button.set_radius(bd);
        button.set_border(1, color::HAIRLINE);
        // Volume row: the same slider (from 0) and a round mute button under the appearance one.
        let volume_top = slider_top + slider_h + row_gap;
        let volume = Slider::new(&mut page, x0, volume_top, row_w - bd - bgap, IconKind::SpeakerLow, 0, 50);
        let my = volume_top + slider_h / 2 - bd / 2;
        let mut mute = Node::container(&mut page, bx, my, bd, bd);
        mute.set_radius(bd);
        mute.set_border(1, color::HAIRLINE);
        let mute_icons = [IconKind::Speaker, IconKind::SpeakerMuted].map(|k| {
            let mut i = Icon::new(&mut mute, k);
            let (w, h) = (i.w, i.h);
            i.place((bd - w) / 2, (bd - h) / 2);
            i
        });
        let mute_rect = Rect { x: bx, y: my, w: bd, h: bd }.hit();
        let appearance_icons = [IconKind::ThemeDark, IconKind::ThemeLight, IconKind::ThemeAuto].map(|k| {
            let mut i = Icon::new(&mut button, k);
            let (w, h) = (i.w, i.h);
            i.place((bd - w) / 2, (bd - h) / 2);
            i
        });
        let appearance_rect = Rect { x: bx, y: by, w: bd, h: bd }.hit();
        let lines_top = volume_top + slider_h + px(16.0);
        let battery_icon = Icon::new(&mut page, IconKind::Battery);
        let battery = Text::new(&mut page, fonts.small, color::MUTED);
        let mut install = Node::container(&mut page, 0, 0, 1, 1);
        install.set_radius(px(20.0));
        install.set_border(1, color::HAIRLINE);
        let install_icon = Icon::new(&mut install, IconKind::Download);
        let install_text = Text::new(&mut install, fonts.body, color::MUTED);
        let grab = Node::rect(&mut sheet, (W - px(26.0)) / 2, H - px(14.0) - px(3.0), px(26.0), px(3.0), px(2.0), color::HAIRLINE);
        let menu = Menu {
            page,
            clean,
            machine,
            setup,
            info,
            tiles_top,
            clean_shown: None,
            slider,
            _appearance: button,
            appearance_icons,
            appearance_rect,
            theme_mode: ThemeMode::Dark,
            volume,
            _mute: mute,
            mute_icons,
            mute_rect,
            muted: false,
            rows_split: (slider_top + volume_top + slider_h) / 2,
            battery_icon,
            battery,
            install,
            install_icon,
            install_text,
            update_rect: Rect { x: 0, y: 0, w: 0, h: 0 },
            lines_top,
        };

        // ---- setup
        let mut page = Node::container(&mut sheet, 0, 0, W, H);
        let top = px(20.0);
        small_caps(&mut page, fonts, "WI-FI SETUP", top);
        let qr_top = top + lh_small + px(12.0);
        let qr_size = px(104.0);
        // Dark modules on a light square in both themes (scanners expect that):
        // the bright `text` square on black, a white tile on paper.
        let light = theme() == pull_core::ui::Theme::Light;
        let mut qr_box = Node::rect(&mut page, (W - qr_size) / 2, qr_top, qr_size, qr_size, px(10.0), if light { TILE_FILL } else { color::TEXT });
        if light {
            qr_box.set_border(1, TILE_BORDER);
        }
        let inner = qr_size - 2 * px(8.0);
        let qr = VCanvas::new(&mut qr_box, px(8.0), px(8.0), inner as u32, inner as u32);
        let mut join = Text::new(&mut page, fonts.body13, color::TEXT);
        join.set_text("Join ");
        let ssid = Text::new(&mut page, fonts.body13_medium, color::TEXT);
        let status_dot = Node::rect(&mut page, 0, 0, px(6.0), px(6.0), px(6.0), color::CREMA);
        let status = Text::new(&mut page, fonts.small, color::MUTED);
        let countdown = Text::new(&mut page, fonts.small, color::MUTED);
        let stop = Pill::new(&mut page, fonts, "Stop hotspot");
        let mut starting = Text::new(&mut page, fonts.body13, color::MUTED);
        starting.set_text("Starting hotspot");
        let sw = starting.width();
        starting.node().set_pos((W - sw) / 2, qr_top + qr_size + px(10.0));
        let setup = Setup {
            page,
            _qr_box: qr_box,
            qr,
            qr_text: String::new(),
            qr_bottom: qr_top + qr_size,
            join,
            ssid,
            status_dot,
            status,
            countdown,
            stop,
            stop_rect: Rect { x: 0, y: 0, w: 0, h: 0 },
            starting,
            starting_since: 0,
            ends_at: 0,
            phone: false,
            status_since: 0,
        };

        // ---- info
        let mut page = Node::container(&mut sheet, 0, 0, W, H);
        let top = px(18.0);
        small_caps(&mut page, fonts, "INFO", top);
        let rows_top = top + lh_small + px(6.0);
        let mut back = Pill::new(&mut page, fonts, "Back");
        let (bw, bh) = back.size();
        let back_rect = Rect { x: (W - bw) / 2, y: H - px(14.0) - bh, w: bw, h: bh };
        back.node.set_pos(back_rect.x, back_rect.y);
        let info = InfoPage { page, rows: Vec::new(), rows_top, back_rect: back_rect.hit() };

        // ---- clean: the programs as cards (icon, name, one line, chevron);
        // the whole card is the target.
        let mut page = Node::container(&mut sheet, 0, 0, W, H);
        let mut t = caps(&mut page, fonts, 40);
        set_caps(&mut t, "CLEAN", 40);
        let (left, card_w, card_h, gap) = (24, W - 48, 84, 12);
        let mut y = 80;
        let mut rows = [Rect { x: 0, y: 0, w: 0, h: 0 }; 3];
        let mut chevrons = Vec::new();
        for (i, (_, name, line)) in CLEAN_ROWS.iter().enumerate() {
            let mut card = Node::container(&mut page, left, y, card_w, card_h);
            card.set_radius(22);
            card.set_bg(TILE_FILL, 1.0);
            card.set_border(1, TILE_BORDER);
            let kind = [IconKind::CardFlush, IconKind::CardBackflush, IconKind::CardDetergent][i];
            let mut icon = Icon::new(&mut card, kind);
            let (iw, ih) = (icon.w, icon.h);
            icon.place(16, (card_h - ih) / 2);
            let mut n = Text::new(&mut card, fonts.body13_medium, color::TEXT);
            n.set_text(name);
            let mut l = Text::new(&mut card, fonts.small, color::MUTED);
            l.set_text(line);
            let (l1, l2) = (n.font.line_height, l.font.line_height);
            let ty = (card_h - l1 - l2) / 2;
            n.node().set_pos(16 + iw + 14, ty);
            l.node().set_pos(16 + iw + 14, ty + l1);
            let mut chev = Icon::new(&mut card, IconKind::Chevron);
            let (cw, ch) = (chev.w, chev.h);
            chev.place(card_w - 16 - cw, (card_h - ch) / 2);
            chevrons.push(chev);
            chevrons.push(icon);
            rows[i] = Rect { x: left, y, w: card_w, h: card_h };
            y += card_h + gap;
        }
        let back_rect = back_pill(&mut page, fonts, W / 2);
        let clean = CleanPage { page, rows, back_rect, _chevrons: chevrons };

        // ---- prep
        let mut page = Node::container(&mut sheet, 0, 0, W, H);
        // First, so it lies under everything else.
        let start = HoldFill::new(&mut page, fill::START);
        let ptitle = caps(&mut page, fonts, 40);
        let mut art = VCanvas::new(&mut page, (W - 104) / 2, 96, 104, 104);
        draw_basket(&mut art, true);
        let text = Paragraph::new(fonts.body13, color::TEXT, 214, W - 60, 27);
        let sub = Text::new(&mut page, fonts.small, color::DIM);
        let mut hint = Text::new(&mut page, fonts.body, color::TEXT);
        hint.set_text("Hold to start");
        let (hw, lh) = (hint.width(), hint.font.line_height);
        hint.node().set_pos((W - hw) / 2, bottom_mid(fonts) - px(30.0) - lh / 2);
        std::mem::forget(hint);
        let back_rect = back_pill(&mut page, fonts, W / 2);
        let prep = PrepPage { page, title: ptitle, art, text, sub, back_rect, start, program: CleanProgram::Backflush };
        let machine = Box::new(MachinePage::new(&mut sheet, fonts));
        let mut sc = SystemCenter {
            sheet,
            grab,
            menu,
            setup,
            info,
            clean,
            prep,
            machine,
            fonts: *fonts,
            page: Page::Menu,
            page_fade: [Tween::hold(1.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0)],
            pos: Tween::hold(0.0),
            open: false,
            dragging: None,
            last_touch: 0,
            hotspot: None,
            close_to_ready: false,
        };
        sc.set_info(&SystemInfo { battery_percent: None, battery_low: false, update_ready: None, rows: vec![], clean: false, machine: false });
        sc.set_theme_mode(ThemeMode::Dark);
        sc
    }

    pub fn is_open(&self) -> bool {
        self.open || self.dragging.is_some()
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// 0 (closed) .. 1 (open), for the screen behind it.
    pub fn progress(&self, now: u32) -> f32 {
        self.dragging.unwrap_or_else(|| self.pos.at(now)).clamp(0.0, 1.0)
    }

    /// A pull is in progress: `p` = how far down (0..1).
    pub fn drag(&mut self, now: u32, p: f32) {
        self.last_touch = now;
        if !self.open {
            self.show_page(now, Page::Menu, true);
        }
        self.dragging = Some(p.clamp(0.0, 1.0));
    }

    /// The pull ended; `dy` in display px. Returns the event to send, if any.
    pub fn release(&mut self, now: u32, dy: i32) -> Option<UiEvent> {
        let from = self.dragging.take().unwrap_or_else(|| self.pos.at(now));
        let was_open = self.open;
        self.open = if was_open { dy > -SNAP_PX } else { dy > SNAP_PX };
        let to = if self.open { 1.0 } else { 0.0 };
        self.pos = Tween::new(now, SHEET_MS, from, to, Ease::Out);
        self.last_touch = now;
        match (was_open, self.open) {
            (false, true) => Some(UiEvent::SystemCenterOpened),
            (true, false) => Some(UiEvent::SystemCenterClosed),
            _ => None,
        }
    }

    /// Close at once (a shot started).
    pub fn close_now(&mut self, now: u32) -> Option<UiEvent> {
        let was = self.open;
        self.open = false;
        self.dragging = None;
        self.pos = Tween::new(now, 0, 0.0, 0.0, Ease::Out);
        was.then_some(UiEvent::SystemCenterClosed)
    }

    fn show_page(&mut self, now: u32, p: Page, instant: bool) {
        self.page = p;
        let dur = if instant { 0 } else { PAGE_MS };
        if p != Page::Prep {
            self.prep.start.reset();
        }
        for (i, page) in PAGES.into_iter().enumerate() {
            let target = if page == p { 1.0 } else { 0.0 };
            self.page_fade[i] = self.page_fade[i].retarget(now, target, dur, Ease::Ease);
        }
    }

    /// A swipe to the right: back one page, like its Back (none on the menu).
    pub fn back(&mut self, now: u32) -> Option<UiEvent> {
        if !self.open {
            return None;
        }
        let r = match self.page {
            Page::Menu => return None,
            Page::Machine => {
                self.show_page(now, Page::Menu, false);
                return None;
            }
            Page::Setup => self.setup.stop_rect,
            Page::Info => self.info.back_rect,
            Page::Clean => self.clean.back_rect,
            Page::Prep => self.prep.back_rect,
        };
        self.tap(now, r.x + r.w / 2, r.y + r.h / 2)
    }

    /// Whether a touch at (x, y) lands on the Machine page's list (it scrolls).
    pub fn list_hit(&self, x: i32, y: i32) -> bool {
        self.open && self.page == Page::Machine && self.machine.in_list(x, y)
    }

    /// Scroll the Machine page: moved `dy` since the touch went down, or let go.
    /// Returns true when the sheet should take the drag (push up at the end).
    pub fn list_drag(&mut self, now: u32, dy: i32, end: bool) -> bool {
        self.last_touch = now;
        self.machine.scroll_drag(now, dy, end)
    }

    /// The slider a touch at (x, y) grabs, if any.
    pub fn slider_hit(&self, x: i32, y: i32) -> Option<SliderKind> {
        if !self.open || self.page != Page::Menu {
            return None;
        }
        let upper = y < self.menu.rows_split;
        if upper && self.menu.slider.rect.contains(x, y) {
            Some(SliderKind::Brightness)
        } else if !upper && self.menu.volume.rect.contains(x, y) {
            Some(SliderKind::Volume)
        } else {
            None
        }
    }

    /// The finger is on a slider at display x. Returns the new percentage
    /// when it changed (the caller applies brightness to the panel).
    pub fn slide(&mut self, now: u32, which: SliderKind, x: i32) -> Option<u8> {
        self.last_touch = now;
        let s = match which {
            SliderKind::Brightness => &mut self.menu.slider,
            SliderKind::Volume => &mut self.menu.volume,
        };
        let p = s.percent_at(x);
        (p != s.percent).then(|| {
            s.set(p);
            p
        })
    }

    pub fn volume(&self) -> u8 {
        self.menu.volume.percent
    }

    /// EXPERIMENT: the stored volume and mute.
    pub fn set_volume(&mut self, level: u8, muted: bool) {
        self.menu.volume.set(level);
        self.menu.muted = muted;
        self.menu.mute_icons[0].node().set_hidden(muted);
        self.menu.mute_icons[1].node().set_hidden(!muted);
    }


    pub fn brightness(&self) -> u8 {
        self.menu.slider.percent
    }

    /// Brightness from the logic (stored setting, console).
    pub fn set_brightness(&mut self, percent: u8) {
        self.menu.slider.set(percent);
    }

    /// The appearance setting shown on the round button.
    pub fn set_theme_mode(&mut self, m: ThemeMode) {
        self.menu.theme_mode = m;
        let shown = match m {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
            ThemeMode::Auto => 2,
        };
        for (i, icon) in self.menu.appearance_icons.iter_mut().enumerate() {
            icon.node().set_hidden(i != shown);
        }
    }

    pub fn theme_mode(&self) -> ThemeMode {
        self.menu.theme_mode
    }

    /// Open at once on the menu (after the UI was built again for a theme switch).
    pub fn open_now(&mut self, now: u32) {
        self.open_on(now, Page::Menu);
    }

    /// Open at once on `page` (the Clean page after a flush).
    pub fn open_on(&mut self, now: u32, page: Page) {
        self.open = true;
        self.dragging = None;
        self.pos = Tween::hold(1.0);
        self.last_touch = now;
        self.show_page(now, page, true);
    }

    /// The prep page's hold to start, when that page shows.
    pub fn prep_hold(&mut self) -> Option<&mut HoldFill> {
        (self.open && self.page == Page::Prep).then_some(&mut self.prep.start)
    }

    /// A touch on the prep page that holds (anywhere but Back).
    pub fn prep_hold_hit(&self, x: i32, y: i32) -> bool {
        self.open && self.page == Page::Prep && !self.prep.back_rect.contains(x, y)
    }

    fn show_prep(&mut self, now: u32, p: CleanProgram) {
        let pr = &mut self.prep;
        pr.program = p;
        set_caps(&mut pr.title, title(p), 40);
        draw_basket(&mut pr.art, p == CleanProgram::DetergentBackflush);
        let (text, sub) = prep_text(p);
        pr.text.set(&mut pr.page, text);
        pr.sub.set_text(sub);
        let x = (W - pr.sub.width()) / 2;
        pr.sub.node().set_pos(x, 318);
        self.show_page(now, Page::Prep, false);
    }

    /// A tap at (x, y) while open. Returns the event for the logic, if any.
    pub fn tap(&mut self, now: u32, x: i32, y: i32) -> Option<UiEvent> {
        self.last_touch = now;
        let upper = y < self.menu.rows_split;
        match self.page {
            Page::Menu if upper && self.menu.appearance_rect.contains(x, y) => {
                let m = self.menu.theme_mode.next();
                self.set_theme_mode(m);
                Some(UiEvent::ThemeModeSet(m))
            }
            Page::Menu if !upper && self.menu.mute_rect.contains(x, y) => {
                let muted = !self.menu.muted;
                let level = self.menu.volume.percent;
                self.set_volume(level, muted);
                Some(UiEvent::MuteSet(muted))
            }
            Page::Menu if upper && self.menu.slider.rect.contains(x, y) => {
                self.slide(now, SliderKind::Brightness, x);
                Some(UiEvent::BrightnessSet(self.menu.slider.percent))
            }
            Page::Menu if !upper && self.menu.volume.rect.contains(x, y) => {
                self.slide(now, SliderKind::Volume, x);
                Some(UiEvent::VolumeSet(self.menu.volume.percent))
            }
            Page::Menu if self.menu.clean_shown == Some(Some(Tile::Clean)) && self.menu.clean.rect.contains(x, y) => {
                self.show_page(now, Page::Clean, false);
                Some(UiEvent::TileTapped(Tile::Clean))
            }
            Page::Menu if self.menu.clean_shown == Some(Some(Tile::Machine)) && self.menu.machine.rect.contains(x, y) => {
                self.machine.reset_scroll();
                self.show_page(now, Page::Machine, false);
                Some(UiEvent::TileTapped(Tile::Machine))
            }
            Page::Machine => match self.machine.tap(now, x, y)? {
                MachineTap::Cmd(c) => Some(UiEvent::Machine(c)),
                MachineTap::Pre(c) => Some(UiEvent::PreExtraction(c)),
                MachineTap::Cleaning => {
                    self.show_page(now, Page::Clean, false);
                    None
                }
                MachineTap::Back => {
                    self.show_page(now, Page::Menu, false);
                    None
                }
            },
            Page::Menu if self.menu.setup.rect.contains(x, y) => {
                if self.hotspot.is_none() {
                    self.setup_starting(now);
                }
                self.show_page(now, Page::Setup, false);
                Some(UiEvent::TileTapped(Tile::Setup))
            }
            Page::Menu if self.menu.info.rect.contains(x, y) => {
                self.show_page(now, Page::Info, false);
                Some(UiEvent::TileTapped(Tile::Info))
            }
            Page::Menu if self.menu.update_rect.w > 0 && self.menu.update_rect.contains(x, y) => Some(UiEvent::InstallUpdateTapped),
            Page::Setup if self.setup.stop_rect.contains(x, y) => {
                self.show_page(now, Page::Menu, false);
                Some(UiEvent::StopHotspotTapped)
            }
            Page::Info if self.info.back_rect.contains(x, y) => {
                self.show_page(now, Page::Menu, false);
                None
            }
            Page::Clean if self.clean.back_rect.contains(x, y) => {
                // Back where it came from: the Machine page leads here once a Micra is set up.
                let from = if self.menu.clean_shown == Some(Some(Tile::Machine)) { Page::Machine } else { Page::Menu };
                self.show_page(now, from, false);
                None
            }
            Page::Clean => match self.clean.rows.iter().position(|r| r.contains(x, y)).map(|i| CLEAN_ROWS[i].0) {
                // A flush starts on the tap; the logic answers with the cleaning screen.
                Some(CleanProgram::Flush) => Some(UiEvent::CleanStart(CleanProgram::Flush)),
                Some(p) => {
                    self.show_prep(now, p);
                    None
                }
                None => None,
            },
            Page::Prep if self.prep.back_rect.contains(x, y) => {
                self.show_page(now, Page::Clean, false);
                None
            }
            _ => None,
        }
    }

    /// The Micra's state for the Machine page.
    pub fn set_machine(&mut self, view: pull_core::ui::MachineView) {
        self.machine.set_view(view);
    }

    pub fn set_info(&mut self, info: &SystemInfo) {
        // Always Machine (cleaning lives on its page): a tile that turned into
        // Clean while the Micra was not heard from yet invited a mistaken flush.
        let first = Some(Tile::Machine);
        self.layout_tiles(first);
        self.machine.set_cleaning(info.clean);
        let m = &mut self.menu;
        let lh = self.fonts.small.line_height;
        // Battery line: icon only when low; no line without a battery.
        let has_battery = info.battery_percent.is_some();
        let txt = match (info.battery_percent, info.battery_low) {
            (Some(p), true) => format!("Battery {p}%, charge soon"),
            (Some(p), false) => format!("Battery {p}%"),
            (None, _) => String::new(),
        };
        m.battery.set_text(&txt);
        m.battery.node().set_hidden(!has_battery);
        let low = info.battery_low && has_battery;
        let (iw, gap) = if low { (m.battery_icon.w, px(6.0)) } else { (0, 0) };
        let x = (W - iw - gap - m.battery.width()) / 2;
        m.battery_icon.node().set_hidden(!low);
        let bh = m.battery_icon.h;
        m.battery_icon.place(x, m.lines_top + (lh - bh) / 2);
        m.battery.node().set_pos(x + iw + gap, m.lines_top);
        // The update: one pill, download icon + "Install update 0.3.2", at the
        // bottom under the battery line (also when there is no battery line).
        let y = m.lines_top + lh + px(10.0);
        let shown = info.update_ready.is_some();
        m.install.set_hidden(!shown);
        match &info.update_ready {
            Some(v) => {
                m.install_text.set_text(&format!("Install update {v}"));
                let (padx, pady, gap) = (px(10.0), px(4.0), px(6.0));
                let blh = m.install_text.font.line_height;
                let (iw, ih) = (m.install_icon.w, m.install_icon.h);
                let (pw, ph) = (padx + iw + gap + m.install_text.width() + padx + 2, blh + 2 * pady + 2);
                m.install_icon.place(padx, (ph - ih) / 2);
                m.install_text.node().set_pos(padx + iw + gap, pady);
                let (px0, py0) = ((W - pw) / 2, y);
                m.install.set_pos(px0, py0);
                m.install.set_size(pw, ph);
                m.update_rect = Rect { x: px0, y: py0, w: pw, h: ph }.hit();
            }
            None => m.update_rect = Rect { x: 0, y: 0, w: 0, h: 0 },
        }
        self.set_rows(info);
    }

    /// Two square tiles (Setup, Info), or three narrower ones with Clean or
    /// Machine first (mockup: 98 x 104 px, 12 apart), in the same row band.
    fn layout_tiles(&mut self, first: Option<Tile>) {
        let m = &mut self.menu;
        if m.clean_shown == Some(first) {
            return;
        }
        m.clean_shown = Some(first);
        let band = px(84.0);
        m.clean.node.set_hidden(first != Some(Tile::Clean));
        m.machine.node.set_hidden(first != Some(Tile::Machine));
        if let Some(f) = first {
            let (w, h, gap) = (98, 104, 12);
            let x0 = (W - 3 * w - 2 * gap) / 2;
            let y = m.tiles_top + (band - h) / 2;
            let lead = if f == Tile::Machine { &mut m.machine } else { &mut m.clean };
            for (i, t) in [lead, &mut m.setup, &mut m.info].into_iter().enumerate() {
                t.layout(x0 + i as i32 * (w + gap), y, w, h, 24);
            }
        } else {
            let gap = px(14.0);
            let x0 = (W - 2 * band - gap) / 2;
            m.setup.layout(x0, m.tiles_top, band, band, px(18.0));
            m.info.layout(x0 + band + gap, m.tiles_top, band, band, px(18.0));
        }
    }

    fn set_rows(&mut self, info: &SystemInfo) {
        let fonts = self.fonts;
        let page = &mut self.info;
        while page.rows.len() < info.rows.len() {
            let label = Text::new(&mut page.page, fonts.small, color::MUTED);
            let value = Text::new(&mut page.page, fonts.small, color::TEXT);
            let dot = Node::rect(&mut page.page, 0, 0, px(6.0), px(6.0), px(6.0), color::GREEN);
            let line = Node::rect(&mut page.page, 0, 0, px(196.0), 1, 0, ROW_LINE);
            page.rows.push(InfoRowView { label, value, dot, line });
        }
        let lh = fonts.small.line_height;
        let row_h = lh + 2 * px(4.0) + 1;
        let (w, x0) = (px(196.0), (W - px(196.0)) / 2);
        for (i, rv) in page.rows.iter_mut().enumerate() {
            let Some(r) = info.rows.get(i) else {
                for n in [rv.label.node(), rv.value.node()] {
                    n.set_hidden(true);
                }
                rv.dot.set_hidden(true);
                rv.line.set_hidden(true);
                continue;
            };
            let y = page.rows_top + i as i32 * row_h;
            rv.label.set_text(&r.label);
            rv.label.node().set_hidden(false);
            rv.label.node().set_pos(x0, y + px(4.0));
            rv.value.set_text(&r.value);
            let vw = rv.value.width();
            rv.value.node().set_hidden(false);
            rv.value.node().set_pos(x0 + w - vw, y + px(4.0));
            match r.ok {
                Some(ok) => {
                    let d = px(6.0);
                    rv.dot.set_hidden(false);
                    rv.dot.set_bg(if ok { color::GREEN } else { color::AMBER }, 1.0);
                    rv.dot.set_pos(x0 + w - vw - px(5.0) - d, y + px(4.0) + (lh - d) / 2);
                }
                None => rv.dot.set_hidden(true),
            }
            rv.line.set_hidden(false);
            rv.line.set_pos(x0, y + row_h - 1);
        }
    }

    /// The Setup page until the hotspot is up: an empty QR box and a
    /// breathing "Starting hotspot" (no stale code, nothing half laid out).
    fn setup_starting(&mut self, now: u32) {
        let s = &mut self.setup;
        s.qr.clear();
        s.qr.commit();
        s.qr_text.clear();
        s.starting_since = now;
        s.starting.node().set_hidden(false);
        for t in [&mut s.join, &mut s.ssid, &mut s.status, &mut s.countdown] {
            t.node().set_hidden(true);
        }
        s.status_dot.set_hidden(true);
        s.stop.node.set_hidden(true);
        s.stop_rect = Rect { x: 0, y: 0, w: 0, h: 0 };
    }

    pub fn set_hotspot(&mut self, now: u32, h: Option<HotspotInfo>) {
        match &h {
            Some(info) => {
                let s = &mut self.setup;
                s.starting.node().set_hidden(true);
                for t in [&mut s.join, &mut s.ssid, &mut s.status, &mut s.countdown] {
                    t.node().set_hidden(false);
                }
                s.status_dot.set_hidden(false);
                s.stop.node.set_hidden(false);
                let qr_text = format!("WIFI:T:WPA;S:{};P:{};;", info.ssid, info.password);
                if qr_text != s.qr_text {
                    draw_qr(&mut s.qr, &qr_text);
                    s.qr_text = qr_text;
                }
                s.ssid.set_text(&info.ssid);
                let (jw, sw) = (s.join.width(), s.ssid.width());
                let x = (W - jw - sw) / 2;
                let join_top = s.qr_bottom + px(10.0);
                s.join.node().set_pos(x, join_top);
                s.ssid.node().set_pos(x + jw, join_top);
                if info.phone_connected != s.phone || s.status_since == 0 {
                    s.status_since = now.max(1);
                }
                s.phone = info.phone_connected;
                s.ends_at = now + info.ends_in_s * 1000;
                let (txt, c) = if s.phone { ("Device connected", color::GREEN) } else { ("Waiting for connection", color::MUTED) };
                s.status.set_text(txt);
                s.status.set_color(c);
                s.status_dot.set_bg(if s.phone { color::GREEN } else { color::CREMA }, 1.0);
                let dw = px(6.0);
                let lh = s.status.font.line_height;
                let stop_y = s.join.font.line_height + join_top + px(3.0);
                let x = (W - dw - px(5.0) - s.status.width()) / 2;
                s.status_dot.set_pos(x, stop_y + (lh - dw) / 2);
                s.status.node().set_pos(x + dw + px(5.0), stop_y);
            }
            None => {
                if self.page == Page::Setup {
                    // Stopped by a tap on "Stop hotspot", or it never came up
                    // (the hub gave up on it): the menu. Timed out, or the phone
                    // saved the settings: back to the ready screen.
                    let never_up = self.hotspot.is_none();
                    if self.open && !never_up && now >= self.last_touch + STOP_TAP_MS {
                        self.close_to_ready = true;
                    } else {
                        self.show_page(now, Page::Menu, false);
                    }
                }
            }
        }
        self.hotspot = h;
    }

    /// Advance animations. Returns `SystemCenterClosed` when it closed on its own.
    pub fn update(&mut self, now: u32) -> Option<UiEvent> {
        let p = self.progress(now);
        self.sheet.set_hidden(p <= 0.0);
        self.sheet.set_translate(0.0, (p - 1.0) * H as f32);
        for (i, page) in [&mut self.menu.page, &mut self.setup.page, &mut self.info.page, &mut self.clean.page, &mut self.prep.page, &mut self.machine.page]
            .into_iter()
            .enumerate()
        {
            let o = self.page_fade[i].at(now);
            page.set_hidden(o <= 0.0);
            page.set_opa(o);
        }
        self.grab.set_hidden(self.page != Page::Menu);
        // Setup page: countdown and status line.
        if self.hotspot.is_some() {
            let s = &mut self.setup;
            let left = s.ends_at.saturating_sub(now) / 1000;
            // Countdown line, the "Stop hotspot" pill under it (like the menu's update line).
            s.countdown.set_text(&format!("Stops in {}:{:02}", left / 60, left % 60));
            let (cw, (pw, ph)) = (s.countdown.width(), s.stop.size());
            let y = H - px(16.0) - ph;
            let lh = s.countdown.font.line_height;
            s.countdown.node().set_pos((W - cw) / 2, y - px(10.0) - lh);
            s.stop.node.set_pos((W - pw) / 2, y);
            s.stop_rect = Rect { x: (W - pw) / 2, y, w: pw, h: ph }.hit();
            let dot = if s.phone { 1.0 } else { breathe(1600, s.status_since, now) };
            s.status_dot.set_opa(dot);
        } else if self.page == Page::Setup {
            let s = &mut self.setup;
            s.starting.node().set_opa(breathe(1600, s.starting_since, now));
        }
        // The coffee temperature goes out once the taps stop.
        match self.machine.update(now) {
            Some(MachineTap::Cmd(c)) => return Some(UiEvent::Machine(c)),
            Some(MachineTap::Pre(c)) => return Some(UiEvent::PreExtraction(c)),
            _ => {}
        }
        // The prep page's "Hold to start" filled: the logic starts the program.
        if self.prep.start.update(now) && self.open && self.page == Page::Prep {
            self.last_touch = now;
            return Some(UiEvent::CleanStart(self.prep.program));
        }
        if std::mem::take(&mut self.close_to_ready) && self.open {
            return self.release(now, -2 * SNAP_PX);
        }
        // 30 s without a touch closes it (not while the hotspot page is up).
        if self.open && self.dragging.is_none() && self.page != Page::Setup && now >= self.last_touch + IDLE_CLOSE_MS {
            return self.release(now, -2 * SNAP_PX);
        }
        None
    }
}

/// Draw `text` as a QR code (medium error correction), whole-pixel modules,
/// centred in the canvas on the light box.
fn draw_qr(cv: &mut VCanvas, text: &str) {
    let Ok(qr) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else { return };
    let n = qr.size();
    let size = cv.width() as i32;
    let m = (size / n).max(1);
    let off = ((size - m * n) / 2) as f32;
    cv.clear();
    for y in 0..n {
        for x in 0..n {
            if qr.get_module(x, y) {
                let (px0, py0) = (off + (x * m) as f32, off + (y * m) as f32);
                let r = [Pt::new(px0, py0), Pt::new(px0 + m as f32, py0), Pt::new(px0 + m as f32, py0 + m as f32), Pt::new(px0, py0 + m as f32)];
                let module = if theme() == pull_core::ui::Theme::Light { color::TEXT } else { color::BG };
                cv.fill(&r, module, 1.0);
            }
        }
    }
    cv.commit();
}
