//! The Settings page of the system center: appearance and sound as tiles
//! that switch on a tap, brightness, volume, the automatic sleep and the
//! automatic power-off as − value + rows, and the way to Wi-Fi setup, in the Machine page's list (it scrolls with its
//! title; Back floats over it).

use pull_core::ui::{
    step_choice, ThemeMode, AUTO_OFF_CHOICES, AUTO_OFF_DEFAULT, BRIGHTNESS_MIN, IDLE_SLEEP_CHOICES, IDLE_SLEEP_DEFAULT,
};

use super::clean::{caps, set_caps};
use super::icons::IconKind;
use super::tiles::{labelled, nav_card, step_mid, Labelled, NavCard, ScrollList, StepRow, Toggle, CW, GAP, NAV_H, SIDE, TOGGLE_H};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::theme::{color, H, W};

/// The tiles start under the title.
const HEAD: i32 = 72;
/// Above a section header (between tiles: `GAP`).
const SECTION_GAP: i32 = 22;
/// Brightness and volume move in tens.
const STEP: u8 = 10;

/// What a tap asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    Theme(ThemeMode),
    Mute(bool),
    Brightness(u8),
    Volume(u8),
    /// Seconds idle before the ready screen sleeps (0 = never).
    IdleSleep(u16),
    Compare(bool),
    Curve(bool),
    /// Minutes asleep before the hub switches off (0 = never).
    AutoOff(u16),
    Setup,
    Back,
}

pub struct SettingsPage {
    pub page: Node,
    list: ScrollList,
    appearance: Toggle,
    sound: Toggle,
    compare: Toggle,
    curve: Toggle,
    brightness: Labelled,
    brightness_row: StepRow,
    volume: Labelled,
    volume_row: StepRow,
    idle_sleep: ChoiceRow,
    auto_off: ChoiceRow,
    setup: NavCard,
    /// Tile tops in the list (content coordinates).
    y_toggles: i32,
    y_compare: i32,
    y_curve: i32,
    y_brightness: i32,
    y_volume: i32,
    y_setup: i32,
    theme: ThemeMode,
    muted: bool,
    compare_on: bool,
    curve_on: bool,
    level: u8,
    percent: u8,
    _title: Text,
    /// Section headers: display and sound, shots, the hub.
    sections: [Text; 3],
}

/// The next ten up or down, within `min..=100`.
fn step(v: u8, up: bool, min: u8) -> u8 {
    let next = if up { (v / STEP + 1) * STEP } else { v.saturating_sub(1) / STEP * STEP };
    next.clamp(min, 100)
}

impl SettingsPage {
    pub fn new(sheet: &mut Node, fonts: &Fonts) -> SettingsPage {
        let mut page = Node::container(sheet, 0, 0, W, H);
        let mut list = ScrollList::new(&mut page, fonts, HEAD);
        let content = &mut list.content;
        let mut title = caps(content, fonts, 36);
        set_caps(&mut title, "SETTINGS", 36);
        let half = (CW - GAP) / 2;
        let appearance =
            Toggle::new(content, fonts, SIDE, half, &[IconKind::CardThemeDark, IconKind::CardThemeLight, IconKind::CardThemeAuto], "Theme");
        let sound = Toggle::new(content, fonts, SIDE + half + GAP, half, &[IconKind::CardSpeaker, IconKind::CardSpeakerMuted], "Sound");
        let compare = Toggle::new(content, fonts, SIDE, CW, &[IconKind::CardTimer], "Compare pull times");
        let curve = Toggle::new(content, fonts, SIDE, CW, &[IconKind::CardCurve], "Pull curve");
        let sections = ["DISPLAY AND SOUND", "SHOTS", "HUB"].map(|t| {
            let mut h = caps(content, fonts, 0);
            h.set_text(t);
            h
        });
        let mid = step_mid(fonts);
        let mut brightness = labelled(content, fonts, "Brightness", 0);
        let brightness_row = StepRow::new(&mut brightness.node, fonts, mid);
        let mut volume = labelled(content, fonts, "Volume", 0);
        let volume_row = StepRow::new(&mut volume.node, fonts, mid);
        let idle_sleep = ChoiceRow::new(content, fonts, mid, "Automatic sleep", &IDLE_SLEEP_CHOICES, IDLE_SLEEP_DEFAULT);
        let auto_off = ChoiceRow::new(content, fonts, mid, "Automatic power off", &AUTO_OFF_CHOICES, AUTO_OFF_DEFAULT);
        let setup = nav_card(content, fonts, IconKind::CardWifi, "Setup", "Wi-Fi, server and updates");
        let mut p = SettingsPage {
            page,
            list,
            appearance,
            sound,
            compare,
            curve,
            brightness,
            brightness_row,
            volume,
            volume_row,
            idle_sleep,
            auto_off,
            setup,
            y_toggles: 0,
            y_compare: 0,
            y_curve: 0,
            y_brightness: 0,
            y_volume: 0,
            y_setup: 0,
            theme: ThemeMode::Dark,
            muted: false,
            compare_on: true,
            curve_on: true,
            level: 50,
            percent: pull_core::ui::BRIGHTNESS_DEFAULT,
            _title: title,
            sections,
        };
        p.layout();
        p.draw();
        p
    }

    fn layout(&mut self) {
        let step_h = self.brightness_row.tile_h();
        // A section: its caps header at the tiles' inner edge, then its tiles;
        // more room above a header than between tiles.
        let header = |t: &mut Text, y: &mut i32, first: bool| {
            if !first {
                *y += SECTION_GAP;
            }
            t.node().set_pos(SIDE + 4, *y);
            *y += t.font.line_height + 6;
        };
        let mut y = HEAD;
        let [display, shots, hub] = &mut self.sections;
        header(display, &mut y, true);
        self.y_toggles = y;
        self.appearance.node.set_pos(self.appearance.x, y);
        self.sound.node.set_pos(self.sound.x, y);
        y += TOGGLE_H + GAP;
        self.y_brightness = y;
        self.brightness.node.set_pos(SIDE, y);
        self.brightness.node.set_size(CW, step_h);
        y += step_h + GAP;
        self.y_volume = y;
        self.volume.node.set_pos(SIDE, y);
        self.volume.node.set_size(CW, step_h);
        y += step_h;
        header(shots, &mut y, false);
        self.y_compare = y;
        self.compare.node.set_pos(SIDE, y);
        y += TOGGLE_H + GAP;
        self.y_curve = y;
        self.curve.node.set_pos(SIDE, y);
        y += TOGGLE_H;
        header(hub, &mut y, false);
        for row in [&mut self.idle_sleep, &mut self.auto_off] {
            row.y = y;
            row.label.node.set_pos(SIDE, y);
            row.label.node.set_size(CW, step_h);
            y += step_h + GAP;
        }
        self.y_setup = y;
        self.setup.node.set_pos(SIDE, y);
        y += NAV_H;
        self.list.set_length(y);
    }

    fn draw(&mut self) {
        let shown = match self.theme {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
            ThemeMode::Auto => 2,
        };
        self.appearance.show_icon(shown);
        self.appearance.set(Some(false), self.theme.label(), true);
        self.sound.show_icon(usize::from(self.muted));
        self.sound.set(Some(!self.muted), if self.muted { "Muted" } else { "On" }, true);
        self.compare.set(Some(self.compare_on), if self.compare_on { "With the bag's last shot" } else { "Off" }, true);
        self.curve.set(Some(self.curve_on), if self.curve_on { "Weight and flow" } else { "Off" }, true);
        self.brightness_row.set(&format!("{} %", self.percent), "", true);
        self.volume_row.set(&format!("{} %", self.level), "", !self.muted);
        self.volume.set_note(if self.muted { "Muted" } else { "" }, color::MUTED);
        let idle = self.idle_sleep.value;
        self.idle_sleep.row.set(&seconds_label(u32::from(idle)), if idle == 0 { "stays awake" } else { "idle, then asleep" }, true);
        let off = self.auto_off.value;
        self.auto_off.row.set(&seconds_label(u32::from(off) * 60), if off == 0 { "stays asleep" } else { "asleep, then off" }, true);
    }

    pub fn set_idle_sleep(&mut self, seconds: u16) {
        self.idle_sleep.value = seconds;
        self.draw();
    }
    pub fn idle_sleep(&self) -> u16 {
        self.idle_sleep.value
    }
    pub fn set_auto_off(&mut self, minutes: u16) {
        self.auto_off.value = minutes;
        self.draw();
    }
    pub fn auto_off(&self) -> u16 {
        self.auto_off.value
    }

    pub fn set_theme_mode(&mut self, m: ThemeMode) {
        self.theme = m;
        self.draw();
    }
    pub fn theme_mode(&self) -> ThemeMode {
        self.theme
    }
    pub fn set_compare(&mut self, on: bool) {
        self.compare_on = on;
        self.draw();
    }
    pub fn compare(&self) -> bool {
        self.compare_on
    }
    pub fn set_curve(&mut self, on: bool) {
        self.curve_on = on;
        self.draw();
    }
    pub fn curve(&self) -> bool {
        self.curve_on
    }
    pub fn set_volume(&mut self, level: u8, muted: bool) {
        self.level = level;
        self.muted = muted;
        self.draw();
    }
    pub fn volume(&self) -> u8 {
        self.level
    }
    pub fn muted(&self) -> bool {
        self.muted
    }
    pub fn set_brightness(&mut self, percent: u8) {
        self.percent = percent.max(BRIGHTNESS_MIN);
        self.draw();
    }
    pub fn brightness(&self) -> u8 {
        self.percent
    }

    /// Whether a touch at screen (x, y) is on the list (it scrolls).
    pub fn in_list(&self, x: i32, y: i32) -> bool {
        self.list.in_list(x, y)
    }

    /// A drag on the list (see [`ScrollList::drag`]).
    pub fn scroll_drag(&mut self, now: u32, dy: i32, end: bool) -> bool {
        self.list.drag(now, dy, end)
    }

    /// A tap at screen (x, y) on this page. The value shows at once.
    pub fn tap(&mut self, x: i32, y: i32) -> Option<Tap> {
        if self.list.back_hit(x, y) {
            return Some(Tap::Back);
        }
        if !self.list.in_list(x, y) {
            return None;
        }
        let ly = self.list.list_y(y);
        let tx = x - SIDE;
        let within = |top: i32, h: i32| (top..top + h).contains(&ly).then_some(ly - top);
        let step_h = self.brightness_row.tile_h();
        if within(self.y_toggles, TOGGLE_H).is_some() {
            let half = (CW - GAP) / 2;
            if tx < half {
                self.theme = self.theme.next();
                self.draw();
                return Some(Tap::Theme(self.theme));
            }
            if tx >= half + GAP {
                self.muted = !self.muted;
                self.draw();
                return Some(Tap::Mute(self.muted));
            }
            return None;
        }
        if within(self.y_compare, TOGGLE_H).is_some() {
            self.compare_on = !self.compare_on;
            self.draw();
            return Some(Tap::Compare(self.compare_on));
        }
        if within(self.y_curve, TOGGLE_H).is_some() {
            self.curve_on = !self.curve_on;
            self.draw();
            return Some(Tap::Curve(self.curve_on));
        }
        if let Some(cy) = within(self.y_brightness, step_h) {
            let d = self.brightness_row.hit(tx, cy);
            if d == 0 {
                return None;
            }
            let p = step(self.percent, d > 0, BRIGHTNESS_MIN);
            if p == self.percent {
                return None;
            }
            self.percent = p;
            self.draw();
            return Some(Tap::Brightness(p));
        }
        if let Some(cy) = within(self.y_volume, step_h) {
            let d = self.volume_row.hit(tx, cy);
            if d == 0 || self.muted {
                return None;
            }
            let v = step(self.level, d > 0, 0);
            if v == self.level {
                return None;
            }
            self.level = v;
            self.draw();
            return Some(Tap::Volume(v));
        }
        if let Some(cy) = within(self.idle_sleep.y, step_h) {
            let v = self.idle_sleep.tap(tx, cy)?;
            self.draw();
            return Some(Tap::IdleSleep(v));
        }
        if let Some(cy) = within(self.auto_off.y, step_h) {
            let v = self.auto_off.tap(tx, cy)?;
            self.draw();
            return Some(Tap::AutoOff(v));
        }
        within(self.y_setup, NAV_H).map(|_| Tap::Setup)
    }

    /// Back's slide and the list's fling move on.
    pub fn update(&mut self, now: u32) {
        self.list.update(now);
    }

    /// Back to the top (the page opens there), Back showing.
    pub fn reset_scroll(&mut self) {
        self.list.reset();
    }
}

/// A − value + row over a fixed list of choices (0 = "Never", last).
struct ChoiceRow {
    label: Labelled,
    row: StepRow,
    choices: &'static [u16],
    default: u16,
    value: u16,
    /// Top in the list (content coordinates).
    y: i32,
}

impl ChoiceRow {
    fn new(content: &mut Node, fonts: &Fonts, mid: i32, name: &str, choices: &'static [u16], default: u16) -> ChoiceRow {
        let mut label = labelled(content, fonts, name, 0);
        let row = StepRow::new(&mut label.node, fonts, mid);
        ChoiceRow { label, row, choices, default, value: default, y: 0 }
    }

    /// − or + at (x, y) in tile coordinates: the new value, if it changed.
    fn tap(&mut self, x: i32, y: i32) -> Option<u16> {
        let d = self.row.hit(x, y);
        if d == 0 {
            return None;
        }
        let v = step_choice(self.choices, self.value, d > 0, self.default);
        (v != self.value).then(|| {
            self.value = v;
            v
        })
    }
}

/// "Never", "30 s", "1 min", "60 min".
fn seconds_label(s: u32) -> String {
    match s {
        0 => "Never".into(),
        1..=59 => format!("{s} s"),
        _ => format!("{} min", s / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::{seconds_label, step};

    #[test]
    fn durations_read_as_seconds_minutes_or_never() {
        assert_eq!(seconds_label(0), "Never");
        assert_eq!(seconds_label(30), "30 s");
        assert_eq!(seconds_label(120), "2 min");
        assert_eq!(seconds_label(3600), "60 min");
    }

    #[test]
    fn steps_go_to_the_next_ten_within_the_range() {
        assert_eq!(step(55, true, 10), 60);
        assert_eq!(step(55, false, 10), 50);
        assert_eq!(step(60, false, 10), 50);
        assert_eq!(step(100, true, 10), 100);
        assert_eq!(step(10, false, 10), 10);
        assert_eq!(step(0, false, 0), 0);
        assert_eq!(step(5, true, 0), 10);
    }
}
