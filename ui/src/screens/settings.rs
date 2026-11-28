//! The Settings page of the system center: appearance and sound as tiles
//! that switch on a tap, brightness, volume and the automatic power-off as
//! − value + rows, and the way to Wi-Fi setup, in the Machine page's list (it scrolls with its
//! title; Back floats over it).

use pull_core::ui::{auto_off_step, ThemeMode, AUTO_OFF_DEFAULT, BRIGHTNESS_MIN};

use super::clean::{caps, set_caps};
use super::icons::IconKind;
use super::tiles::{labelled, nav_card, step_mid, Labelled, NavCard, ScrollList, StepRow, Toggle, CW, GAP, NAV_H, SIDE, TOGGLE_H};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::theme::{color, H, W};

/// The tiles start under the title.
const HEAD: i32 = 72;
/// Brightness and volume move in tens.
const STEP: u8 = 10;

/// What a tap asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    Theme(ThemeMode),
    Mute(bool),
    Brightness(u8),
    Volume(u8),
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
    brightness: Labelled,
    brightness_row: StepRow,
    volume: Labelled,
    volume_row: StepRow,
    auto_off: Labelled,
    auto_off_row: StepRow,
    setup: NavCard,
    /// Tile tops in the list (content coordinates).
    y_toggles: i32,
    y_brightness: i32,
    y_volume: i32,
    y_auto_off: i32,
    y_setup: i32,
    theme: ThemeMode,
    muted: bool,
    level: u8,
    percent: u8,
    off_after: u16,
    _title: Text,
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
        let mid = step_mid(fonts);
        let mut brightness = labelled(content, fonts, "Brightness", 0);
        let brightness_row = StepRow::new(&mut brightness.node, fonts, mid);
        let mut volume = labelled(content, fonts, "Volume", 0);
        let volume_row = StepRow::new(&mut volume.node, fonts, mid);
        let mut auto_off = labelled(content, fonts, "Automatic power off", 0);
        let auto_off_row = StepRow::new(&mut auto_off.node, fonts, mid);
        let setup = nav_card(content, fonts, IconKind::CardWifi, "Setup", "Wi-Fi, server and updates");
        let mut p = SettingsPage {
            page,
            list,
            appearance,
            sound,
            brightness,
            brightness_row,
            volume,
            volume_row,
            auto_off,
            auto_off_row,
            setup,
            y_toggles: 0,
            y_brightness: 0,
            y_volume: 0,
            y_auto_off: 0,
            y_setup: 0,
            theme: ThemeMode::Dark,
            muted: false,
            level: 50,
            percent: pull_core::ui::BRIGHTNESS_DEFAULT,
            off_after: AUTO_OFF_DEFAULT,
            _title: title,
        };
        p.layout();
        p.draw();
        p
    }

    fn layout(&mut self) {
        let step_h = self.brightness_row.tile_h();
        let mut y = HEAD;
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
        y += step_h + GAP;
        self.y_auto_off = y;
        self.auto_off.node.set_pos(SIDE, y);
        self.auto_off.node.set_size(CW, step_h);
        y += step_h + GAP;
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
        self.brightness_row.set(&format!("{} %", self.percent), "", true);
        self.volume_row.set(&format!("{} %", self.level), "", !self.muted);
        self.volume.set_note(if self.muted { "Muted" } else { "" }, color::MUTED);
        if self.off_after == 0 {
            self.auto_off_row.set("Never", "", true);
        } else {
            self.auto_off_row.set(&format!("{} min", self.off_after), "asleep, then off", true);
        }
    }

    pub fn set_auto_off(&mut self, minutes: u16) {
        self.off_after = minutes;
        self.draw();
    }
    pub fn auto_off(&self) -> u16 {
        self.off_after
    }

    pub fn set_theme_mode(&mut self, m: ThemeMode) {
        self.theme = m;
        self.draw();
    }
    pub fn theme_mode(&self) -> ThemeMode {
        self.theme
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
        if let Some(cy) = within(self.y_auto_off, step_h) {
            let d = self.auto_off_row.hit(tx, cy);
            if d == 0 {
                return None;
            }
            let m = auto_off_step(self.off_after, d > 0);
            if m == self.off_after {
                return None;
            }
            self.off_after = m;
            self.draw();
            return Some(Tap::AutoOff(m));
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

#[cfg(test)]
mod tests {
    use super::step;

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
