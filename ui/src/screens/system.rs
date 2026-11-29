//! System center (spec "System center"): a sheet pulled down from the top of
//! the ready screen with the menu (Machine, Settings and Info tiles, battery
//! and update lines), the Machine page (the Micra, and the way to cleaning:
//! the Clean page lists Flush and both backflushes, the backflushes have a
//! prep page with "Hold to start"), the Settings page (appearance, sound,
//! brightness, volume, and the way to Wi-Fi setup: QR code, hotspot
//! countdown) and the read-only Info page. The update is one pill,
//! "Install update 0.3.2".

use pull_core::ui::{CareLine, CareView, CleanProgram, HotspotInfo, InfoCard, Power, SystemInfo, ThemeMode, Tile, UiEvent};

use crate::theme::color::theme;

use super::clean::{caps, set_caps, title};
use super::common::{breathe, IconKind, Paragraph};
use super::fill::{self, HoldFill};
use super::machine::{MachinePage, Tap as MachineTap};
use super::settings::{SettingsPage, Tap as SettingsTap};
use super::icons::Icon;
use crate::fonts::Fonts;
use crate::lvx::{Node, Text, VCanvas};
use crate::motion::{Ease, Tween};
use crate::path::Pt;
use crate::theme::{color, px, H, W};

/// Pull distance that opens or closes the sheet (prototype: 70 px).
pub const SNAP_PX: i32 = 107; // 70 * 1.53
/// Top band where a pull-down starts (prototype: 36 px).
pub const PULL_ZONE_PX: i32 = 55; // 36 * 1.53
const SHEET_MS: u32 = 450;
const PAGE_MS: u32 = 350;
const IDLE_CLOSE_MS: u32 = 30_000;
/// A hotspot stop this soon after a touch was the "Stop hotspot" tap.
const STOP_TAP_MS: u32 = 2_000;

use crate::theme::color::{TILE_BORDER, TILE_FILL};
use super::tiles::{card, ScrollList, CW, GAP, PAD, SIDE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Menu,
    Settings,
    Setup,
    Info,
    Clean,
    Prep,
    Machine,
}

const PAGES: [Page; 7] = [Page::Menu, Page::Settings, Page::Setup, Page::Info, Page::Clean, Page::Prep, Page::Machine];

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
struct Menu {
    page: Node,
    clean: TileView,
    /// Instead of Clean once a Micra is set up (its page leads to cleaning).
    machine: TileView,
    settings: TileView,
    info: TileView,
    /// Top of the tile row and which first tile shows (Clean, Machine or none).
    tiles_top: i32,
    clean_shown: Option<Option<Tile>>,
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
    /// The line above the row (not on a card's first).
    line: Node,
}


/// An Info card: icon and name on top (one icon per kind, the right one
/// shows), the rows under it.
struct InfoCardView {
    node: Node,
    icons: Vec<Icon>,
    name: Text,
}

/// The Info page: the rows in cards (Hub, Network, Devices), a list like
/// Settings and Machine with the floating Back.
struct InfoPage {
    page: Node,
    list: ScrollList,
    cards: Vec<InfoCardView>,
    rows: Vec<InfoRowView>,
}

impl InfoPage {
    fn new(sheet: &mut Node, fonts: &Fonts) -> InfoPage {
        let mut page = Node::container(sheet, 0, 0, W, H);
        let mut list = ScrollList::new(&mut page, fonts, INFO_HEAD);
        let content = &mut list.content;
        let mut title = caps(content, fonts, 36);
        set_caps(&mut title, "INFO", 36);
        let mut cards = Vec::new();
        for _ in 0..INFO_CARDS {
            let mut node = card(content, 0);
            let mut icons: Vec<Icon> = InfoCard::ALL.iter().map(|k| Icon::new(&mut node, info_icon(*k))).collect();
            let name = Text::new(&mut node, fonts.body13_medium, color::TEXT);
            let lh = name.font.line_height;
            for i in &mut icons {
                let h = i.h;
                i.place(PAD, INFO_CARD_TOP + (lh - h) / 2);
            }
            node.set_hidden(true);
            cards.push(InfoCardView { node, icons, name });
        }
        let mut rows = Vec::new();
        for _ in 0..INFO_ROWS {
            let label = Text::new(content, fonts.small, color::MUTED);
            let value = Text::new(content, fonts.body13, color::TEXT);
            let dot = Node::rect(content, 0, 0, px(6.0), px(6.0), px(6.0), color::GREEN);
            let line = Node::rect(content, 0, 0, CW - 2 * PAD, 1, 0, TILE_BORDER);
            rows.push(InfoRowView { label, value, dot, line });
        }
        page.set_hidden(true);
        InfoPage { page, list, cards, rows }
    }
}

/// An Info card's icon for its kind.
fn info_icon(k: InfoCard) -> IconKind {
    match k {
        InfoCard::Hub => IconKind::CardHub,
        InfoCard::Network => IconKind::CardWifi,
        InfoCard::Devices => IconKind::CardBluetooth,
    }
}

/// An Info card's header (icon and name) from its top.
const INFO_CARD_TOP: i32 = 16;

/// The Info list starts here (under its title), like Settings.
const INFO_HEAD: i32 = 72;
/// Cards and rows made up front (cards first, so the rows draw over them).
const INFO_CARDS: usize = 3;
const INFO_ROWS: usize = 12;

/// The Clean page: three rows and Back.
struct CleanPage {
    page: Node,
    /// Touch areas of Flush, Backflush, Backflush with detergent.
    rows: [Rect; 3],
    back_rect: Rect,
    /// Owned so their pixels outlive the canvases.
    _chevrons: Vec<Icon>,
    /// Each card's line (Backflush and Detergent backflush say when they are due).
    lines: Vec<Text>,
}

/// A backflush's line on the Clean page: "Due · 52 shots since the last"
/// (crema) or "In 140 shots" (muted).
fn care_line(l: CareLine) -> (String, u32) {
    let unit = |n: u32| match (l.shots, n == 1) {
        (true, true) => "shot",
        (true, false) => "shots",
        (false, true) => "day",
        (false, false) => "days",
    };
    if l.due {
        (format!("Due \u{b7} {} {} since the last", l.since, unit(l.since)), color::CREMA)
    } else {
        (format!("In {} {}", l.left, unit(l.left)), color::MUTED)
    }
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
    (CleanProgram::DetergentBackflush, "Detergent backflush", "Detergent, 8 \u{d7} 10 s"),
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
    // Info, Machine and Settings are built on first use or while the ready
    // screen is idle (`build_one`), not with the rest: on the board they took
    // ~0.6 s of every wake and theme switch (2026-11-29). Until then their
    // state waits here.
    info: Option<InfoPage>,
    clean: CleanPage,
    prep: PrepPage,
    machine: Option<Box<MachinePage>>,
    settings: Option<Box<SettingsPage>>,
    values: Values,
    last_info: Option<SystemInfo>,
    machine_view: pull_core::ui::MachineView,
    cleaning: bool,
    care: CareView,
    fonts: Fonts,
    page: Page,
    page_fade: [Tween; 7],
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

/// The Settings page's values while it is not built yet.
struct Values {
    theme: ThemeMode,
    level: u8,
    muted: bool,
    percent: u8,
    auto_off: u16,
    idle_sleep: u16,
    compare: bool,
    curve: bool,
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
        // Column: "PULL", 16, tiles, 16, the battery line. Placed where it sat
        // when the brightness and volume rows (15 + 24 + 15, then 16) were
        // under the tiles and the update pill under the battery line (10 + the
        // pill's height): both moved away (Settings page, bottom), and "PULL"
        // and the tiles stay where they always were.
        let pill_h = fonts.body.line_height + 2 * px(4.0) + 2;
        let old_rows = 2 * px(15.0) + px(24.0) + px(16.0);
        let col = lh_small + px(16.0) + tiles + px(16.0) + old_rows + lh_small + px(10.0) + pill_h;
        let top = (H - col) / 2;
        small_caps(&mut page, fonts, "PULL", top);
        let tiles_top = top + lh_small + px(16.0);
        let gap = px(14.0);
        let x0 = (W - 2 * tiles - gap) / 2;
        let clean = tile(&mut page, fonts, x0, tiles_top, IconKind::Clean, "Clean");
        let machine = tile(&mut page, fonts, x0, tiles_top, IconKind::Machine, "Machine");
        let settings = tile(&mut page, fonts, x0, tiles_top, IconKind::Settings, "Settings");
        let info = tile(&mut page, fonts, x0 + tiles + gap, tiles_top, IconKind::Info, "Info");
        let lines_top = tiles_top + tiles + px(16.0);
        let battery_icon = Icon::new(&mut page, IconKind::BatteryLevel);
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
            settings,
            info,
            tiles_top,
            clean_shown: None,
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

        // ---- clean: the programs as cards (icon, name, one line, chevron);
        // the whole card is the target.
        let mut page = Node::container(&mut sheet, 0, 0, W, H);
        let mut t = caps(&mut page, fonts, 40);
        set_caps(&mut t, "CLEAN", 40);
        let (left, card_w, card_h, gap) = (24, W - 48, 84, 12);
        let mut y = 80;
        let mut rows = [Rect { x: 0, y: 0, w: 0, h: 0 }; 3];
        let mut chevrons = Vec::new();
        let mut lines = Vec::new();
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
            lines.push(l);
            rows[i] = Rect { x: left, y, w: card_w, h: card_h };
            y += card_h + gap;
        }
        let back_rect = back_pill(&mut page, fonts, W / 2);
        let clean = CleanPage { page, rows, back_rect, _chevrons: chevrons, lines };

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
        let mut sc = SystemCenter {
            sheet,
            grab,
            menu,
            setup,
            info: None,
            clean,
            prep,
            machine: None,
            settings: None,
            values: Values {
                theme: ThemeMode::Dark,
                level: 50,
                muted: false,
                percent: pull_core::ui::BRIGHTNESS_DEFAULT,
                auto_off: pull_core::ui::AUTO_OFF_DEFAULT,
                idle_sleep: pull_core::ui::IDLE_SLEEP_DEFAULT,
                compare: true,
                curve: true,
            },
            last_info: None,
            machine_view: Default::default(),
            cleaning: false,
            care: CareView::default(),
            fonts: *fonts,
            page: Page::Menu,
            page_fade: [Tween::hold(1.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0), Tween::hold(0.0)],
            pos: Tween::hold(0.0),
            open: false,
            dragging: None,
            last_touch: 0,
            hotspot: None,
            close_to_ready: false,
        };
        sc.set_info(&SystemInfo {
            battery_percent: None,
            battery_low: false,
            power: Power::Battery,
            update_ready: None,
            rows: vec![],
            clean: false,
            machine: false,
        });
        sc.set_theme_mode(ThemeMode::Dark);
        sc
    }

    pub fn is_open(&self) -> bool {
        self.open || self.dragging.is_some()
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// Build page `p` now if it waits (it shows next).
    fn ensure(&mut self, p: Page) {
        let fonts = self.fonts;
        match p {
            Page::Info if self.info.is_none() => {
                self.info = Some(InfoPage::new(&mut self.sheet, &fonts));
                if let Some(info) = self.last_info.take() {
                    self.set_rows(&info);
                    self.last_info = Some(info);
                }
            }
            Page::Machine if self.machine.is_none() => {
                let mut m = Box::new(MachinePage::new(&mut self.sheet, &fonts));
                m.page.set_hidden(true);
                m.set_view(self.machine_view);
                m.set_cleaning(self.cleaning);
                m.set_care_due(Self::any_due(&self.care));
                self.machine = Some(m);
            }
            Page::Settings if self.settings.is_none() => {
                let mut s = Box::new(SettingsPage::new(&mut self.sheet, &fonts));
                s.page.set_hidden(true);
                let v = &self.values;
                s.set_theme_mode(v.theme);
                s.set_volume(v.level, v.muted);
                s.set_brightness(v.percent);
                s.set_auto_off(v.auto_off);
                s.set_idle_sleep(v.idle_sleep);
                s.set_compare(v.compare);
                s.set_curve(v.curve);
                self.settings = Some(s);
            }
            _ => {}
        }
    }

    /// Build the next page that waits, if any (one per call: each takes
    /// 0.15 to 0.25 s on the board). Returns whether it built one.
    pub fn build_one(&mut self) -> bool {
        let next = if self.settings.is_none() {
            Page::Settings
        } else if self.machine.is_none() {
            Page::Machine
        } else if self.info.is_none() {
            Page::Info
        } else {
            return false;
        };
        self.ensure(next);
        true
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
        self.ensure(p);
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
            Page::Machine | Page::Settings | Page::Info => {
                self.show_page(now, Page::Menu, false);
                return None;
            }
            Page::Setup => self.setup.stop_rect,
            Page::Clean => self.clean.back_rect,
            Page::Prep => self.prep.back_rect,
        };
        self.tap(now, r.x + r.w / 2, r.y + r.h / 2)
    }

    /// Whether a touch at (x, y) lands on a page's list (it scrolls).
    pub fn list_hit(&self, x: i32, y: i32) -> bool {
        self.open
            && match self.page {
                Page::Machine => self.machine.as_ref().is_some_and(|m| m.in_list(x, y)),
                Page::Settings => self.settings.as_ref().is_some_and(|s| s.in_list(x, y)),
                Page::Info => self.info.as_ref().is_some_and(|i| i.list.in_list(x, y)),
                _ => false,
            }
    }

    /// Scroll the Machine or Settings page: moved `dy` since the touch went
    /// down, or let go. Returns true when the sheet should take the drag
    /// (push up at the end).
    pub fn list_drag(&mut self, now: u32, dy: i32, end: bool) -> bool {
        self.last_touch = now;
        match self.page {
            Page::Settings => self.settings.as_mut().is_some_and(|s| s.scroll_drag(now, dy, end)),
            Page::Info => self.info.as_mut().is_some_and(|i| i.list.drag(now, dy, end)),
            _ => self.machine.as_mut().is_some_and(|m| m.scroll_drag(now, dy, end)),
        }
    }

    pub fn volume(&self) -> u8 {
        self.settings.as_ref().map_or(self.values.level, |s| s.volume())
    }

    /// The stored volume and mute.
    pub fn set_volume(&mut self, level: u8, muted: bool) {
        (self.values.level, self.values.muted) = (level, muted);
        if let Some(s) = &mut self.settings {
            s.set_volume(level, muted);
        }
    }

    pub fn brightness(&self) -> u8 {
        self.settings.as_ref().map_or(self.values.percent.max(pull_core::ui::BRIGHTNESS_MIN), |s| s.brightness())
    }

    /// Brightness from the logic (stored setting, console).
    pub fn set_brightness(&mut self, percent: u8) {
        self.values.percent = percent;
        if let Some(s) = &mut self.settings {
            s.set_brightness(percent);
        }
    }

    /// The automatic power-off (minutes asleep, 0 = never).
    pub fn set_auto_off(&mut self, minutes: u16) {
        self.values.auto_off = minutes;
        if let Some(s) = &mut self.settings {
            s.set_auto_off(minutes);
        }
    }

    pub fn auto_off(&self) -> u16 {
        self.settings.as_ref().map_or(self.values.auto_off, |s| s.auto_off())
    }

    /// The automatic sleep (seconds idle, 0 = never).
    pub fn set_idle_sleep(&mut self, seconds: u16) {
        self.values.idle_sleep = seconds;
        if let Some(s) = &mut self.settings {
            s.set_idle_sleep(seconds);
        }
    }

    pub fn idle_sleep(&self) -> u16 {
        self.settings.as_ref().map_or(self.values.idle_sleep, |s| s.idle_sleep())
    }

    /// The done screen's comparison with the bag's previous shot.
    pub fn set_compare(&mut self, on: bool) {
        self.values.compare = on;
        if let Some(s) = &mut self.settings {
            s.set_compare(on);
        }
    }

    pub fn compare(&self) -> bool {
        self.settings.as_ref().map_or(self.values.compare, |s| s.compare())
    }

    /// The done screen's weight and flow trendline.
    pub fn set_curve(&mut self, on: bool) {
        self.values.curve = on;
        if let Some(s) = &mut self.settings {
            s.set_curve(on);
        }
    }

    pub fn curve(&self) -> bool {
        self.settings.as_ref().map_or(self.values.curve, |s| s.curve())
    }

    pub fn muted(&self) -> bool {
        self.settings.as_ref().map_or(self.values.muted, |s| s.muted())
    }

    /// The appearance setting.
    pub fn set_theme_mode(&mut self, m: ThemeMode) {
        self.values.theme = m;
        if let Some(s) = &mut self.settings {
            s.set_theme_mode(m);
        }
    }

    pub fn theme_mode(&self) -> ThemeMode {
        self.settings.as_ref().map_or(self.values.theme, |s| s.theme_mode())
    }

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
        match self.page {
            Page::Menu if self.menu.settings.rect.contains(x, y) => {
                self.show_page(now, Page::Settings, false);
                if let Some(s) = &mut self.settings {
                    s.reset_scroll();
                }
                Some(UiEvent::TileTapped(Tile::Settings))
            }
            Page::Settings => match self.settings.as_mut()?.tap(x, y)? {
                SettingsTap::Theme(m) => Some(UiEvent::ThemeModeSet(m)),
                SettingsTap::Mute(m) => Some(UiEvent::MuteSet(m)),
                SettingsTap::Brightness(p) => Some(UiEvent::BrightnessSet(p)),
                SettingsTap::Volume(v) => Some(UiEvent::VolumeSet(v)),
                SettingsTap::AutoOff(m) => Some(UiEvent::AutoOffSet(m)),
                SettingsTap::IdleSleep(s) => Some(UiEvent::IdleSleepSet(s)),
                SettingsTap::Compare(on) => Some(UiEvent::CompareSet(on)),
                SettingsTap::Curve(on) => Some(UiEvent::ShowCurveSet(on)),
                SettingsTap::Setup => {
                    if self.hotspot.is_none() {
                        self.setup_starting(now);
                    }
                    self.show_page(now, Page::Setup, false);
                    Some(UiEvent::TileTapped(Tile::Setup))
                }
                SettingsTap::Back => {
                    self.show_page(now, Page::Menu, false);
                    None
                }
            },
            Page::Menu if self.menu.clean_shown == Some(Some(Tile::Clean)) && self.menu.clean.rect.contains(x, y) => {
                self.show_page(now, Page::Clean, false);
                Some(UiEvent::TileTapped(Tile::Clean))
            }
            Page::Menu if self.menu.clean_shown == Some(Some(Tile::Machine)) && self.menu.machine.rect.contains(x, y) => {
                self.show_page(now, Page::Machine, false);
                if let Some(m) = &mut self.machine {
                    m.reset_scroll();
                }
                Some(UiEvent::TileTapped(Tile::Machine))
            }
            Page::Machine => match self.machine.as_mut()?.tap(now, x, y)? {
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
            Page::Menu if self.menu.info.rect.contains(x, y) => {
                self.show_page(now, Page::Info, false);
                if let Some(i) = &mut self.info {
                    i.list.reset();
                }
                Some(UiEvent::TileTapped(Tile::Info))
            }
            Page::Menu if self.menu.update_rect.w > 0 && self.menu.update_rect.contains(x, y) => Some(UiEvent::InstallUpdateTapped),
            Page::Setup if self.setup.stop_rect.contains(x, y) => {
                self.show_page(now, Page::Settings, false);
                Some(UiEvent::StopHotspotTapped)
            }
            Page::Info if self.info.as_ref().is_some_and(|i| i.list.back_hit(x, y)) => {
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

    fn any_due(c: &CareView) -> bool {
        [c.backflush, c.detergent].iter().flatten().any(|l| l.due)
    }

    /// How far the backflushes are from due: the Clean page's lines (the
    /// program's own line when one is not tracked) and the Cleaning row.
    pub fn set_care(&mut self, c: CareView) {
        self.care = c;
        for (i, line) in [None, c.backflush, c.detergent].into_iter().enumerate() {
            let (text, col) = line.map_or_else(|| (CLEAN_ROWS[i].2.to_string(), color::MUTED), care_line);
            let t = &mut self.clean.lines[i];
            t.set_text(&text);
            t.set_color(col);
        }
        if let Some(m) = &mut self.machine {
            m.set_care_due(Self::any_due(&c));
        }
    }

    pub fn care(&self) -> CareView {
        self.care
    }

    /// The Micra's state for the Machine page.
    pub fn set_machine(&mut self, view: pull_core::ui::MachineView) {
        self.machine_view = view;
        if let Some(m) = &mut self.machine {
            m.set_view(view);
        }
    }

    pub fn set_info(&mut self, info: &SystemInfo) {
        // Always Machine (cleaning lives on its page): a tile that turned into
        // Clean while the Micra was not heard from yet invited a mistaken flush.
        let first = Some(Tile::Machine);
        self.layout_tiles(first);
        self.cleaning = info.clean;
        if let Some(m) = &mut self.machine {
            m.set_cleaning(info.clean);
        }
        let m = &mut self.menu;
        let lh = self.fonts.small.line_height;
        // Battery line: the battery's level (and a bolt while charging), then
        // the words; no line without a battery.
        let has_battery = info.battery_percent.is_some();
        let p = info.battery_percent.unwrap_or(0);
        let txt = match (info.power, info.battery_low) {
            (Power::Charging, _) => format!("Charging, {p}%"),
            (Power::Charged, _) => format!("Charged, {p}%"),
            (Power::Battery, true) => format!("Battery {p}%, charge soon"),
            (Power::Battery, false) => format!("Battery {p}%"),
        };
        m.battery.set_text(&txt);
        m.battery.node().set_hidden(!has_battery);
        m.battery_icon.draw_battery(p, info.power, info.battery_low);
        let (iw, gap) = if has_battery { (m.battery_icon.w, px(7.0)) } else { (0, 0) };
        let x = (W - iw - gap - m.battery.width()) / 2;
        m.battery_icon.node().set_hidden(!has_battery);
        let bh = m.battery_icon.h;
        m.battery_icon.place(x, m.lines_top + (lh - bh) / 2);
        m.battery.node().set_pos(x + iw + gap, m.lines_top);
        // The update: one pill, download icon + "Install update 0.3.2", at the
        // bottom above the handle, apart from the rest (actions sit at the
        // bottom on the other screens too).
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
                // Clear of the handle (its top at H - 17 prototype px).
                let (px0, py0) = ((W - pw) / 2, H - px(17.0) - px(12.0) - ph);
                m.install.set_pos(px0, py0);
                m.install.set_size(pw, ph);
                m.update_rect = Rect { x: px0, y: py0, w: pw, h: ph }.hit();
            }
            None => m.update_rect = Rect { x: 0, y: 0, w: 0, h: 0 },
        }
        self.last_info = Some(info.clone());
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
            for (i, t) in [lead, &mut m.settings, &mut m.info].into_iter().enumerate() {
                t.layout(x0 + i as i32 * (w + gap), y, w, h, 24);
            }
        } else {
            let gap = px(14.0);
            let x0 = (W - 2 * band - gap) / 2;
            m.settings.layout(x0, m.tiles_top, band, band, px(18.0));
            m.info.layout(x0 + band + gap, m.tiles_top, band, band, px(18.0));
        }
    }

    fn set_rows(&mut self, info: &SystemInfo) {
        let fonts = self.fonts;
        let Some(page) = &mut self.info else { return };
        let (lh_l, lh_v) = (fonts.small.line_height, fonts.body13.line_height);
        let row_h = lh_v.max(lh_l) + 22;
        let mut y = INFO_HEAD;
        let mut ci = 0;
        let mut i = 0;
        while i < info.rows.len() && ci < page.cards.len() {
            let kind = info.rows[i].card;
            let c = &mut page.cards[ci];
            c.node.set_hidden(false);
            for (k, ic) in InfoCard::ALL.iter().zip(c.icons.iter_mut()) {
                ic.node().set_hidden(*k != kind);
            }
            let iw = c.icons.iter().map(|i| i.w).max().unwrap_or(0);
            c.name.set_text(kind.title());
            c.name.node().set_pos(PAD + iw + 10, INFO_CARD_TOP);
            let mut ry = y + INFO_CARD_TOP + fonts.body13_medium.line_height + 8;
            let mut first = true;
            while i < info.rows.len() && info.rows[i].card == kind && i < page.rows.len() {
                let (r, rv) = (&info.rows[i], &mut page.rows[i]);
                let x0 = SIDE + PAD;
                let right = SIDE + CW - PAD;
                rv.label.set_text(&r.label);
                rv.label.node().set_hidden(false);
                rv.label.node().set_pos(x0, ry + (row_h - lh_l) / 2);
                rv.value.set_text(&r.value);
                let vw = rv.value.width();
                let vy = ry + (row_h - lh_v) / 2;
                rv.value.node().set_hidden(false);
                rv.value.node().set_pos(right - vw, vy);
                match r.ok {
                    Some(ok) => {
                        let d = px(6.0);
                        rv.dot.set_hidden(false);
                        rv.dot.set_bg(if ok { color::GREEN } else { color::AMBER }, 1.0);
                        rv.dot.set_pos(right - vw - px(6.0) - d, vy + (lh_v - d) / 2);
                    }
                    None => rv.dot.set_hidden(true),
                }
                rv.line.set_hidden(first);
                rv.line.set_pos(x0, ry);
                first = false;
                ry += row_h;
                i += 1;
            }
            let h = ry + 8 - y;
            c.node.set_pos(SIDE, y);
            c.node.set_size(CW, h);
            y += h + GAP;
            ci += 1;
        }
        for c in &mut page.cards[ci..] {
            c.node.set_hidden(true);
        }
        for rv in &mut page.rows[i..] {
            rv.label.node().set_hidden(true);
            rv.value.node().set_hidden(true);
            rv.dot.set_hidden(true);
            rv.line.set_hidden(true);
        }
        page.list.set_length(y - GAP);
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
        let pages = [
            Some(&mut self.menu.page),
            self.settings.as_mut().map(|s| &mut s.page),
            Some(&mut self.setup.page),
            self.info.as_mut().map(|i| &mut i.page),
            Some(&mut self.clean.page),
            Some(&mut self.prep.page),
            self.machine.as_mut().map(|m| &mut m.page),
        ];
        for (i, page) in pages.into_iter().enumerate() {
            let Some(page) = page else { continue };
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
        if let Some(s) = &mut self.settings {
            s.update(now);
        }
        if let Some(i) = &mut self.info {
            i.list.update(now);
        }
        // The coffee temperature goes out once the taps stop.
        match self.machine.as_mut().and_then(|m| m.update(now)) {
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
