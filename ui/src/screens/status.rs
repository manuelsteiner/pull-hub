//! Status row (spec "Problems"): amber icons for a missing Stopper, scale or
//! server and the Micra's empty tank, each announced with its word, plus the
//! "N shots synced" toast. After them the Micra's line (`docs/micra.md`):
//! "Heating 47 → 93 °C" in crema (stays open while it heats), a moment of
//! green "Ready", or muted "Micra in standby".
//! When the words do not all fit on the screen, the icons stand alone and one
//! shared word follows them ("Connection issues").

use pull_core::ui::{MachineLine, Problems};

use super::icons::{Icon, IconKind};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, pxf, W};

/// The word stays this long before it folds away (spec: 3 s).
const WORD_MS: u32 = 3000;
const FADE_MS: u32 = 500;
/// Blink: opacity 1 -> .35 -> 1, 1.5 s, twice.
const BLINK_MS: u32 = 1500;
/// The shared word when the single words would not fit.
const SUMMARY: &str = "Connection issues";
/// Keep the row this far from the screen edges (spec: 20 px real).
const EDGE: i32 = 20;

struct Chip {
    kind: IconKind,
    node: Node,
    icon: Icon,
    /// Clips the word while it unfolds and folds.
    word_box: Node,
    word: Text,
    present: bool,
    /// The word stays open while present (heating), instead of folding after 3 s.
    sticky: bool,
    opa: Tween,
    unfold: Tween,
    word_opa: Tween,
    announced: u32,
}

impl Chip {
    fn new(parent: &mut Node, fonts: &Fonts, kind: IconKind, word: &str) -> Chip {
        Self::colored(parent, fonts, kind, word, color::AMBER)
    }

    fn colored(parent: &mut Node, fonts: &Fonts, kind: IconKind, word: &str, c: u32) -> Chip {
        let h = px(16.0);
        let mut node = Node::container(parent, 0, 0, 1, h);
        let icon = Icon::new(&mut node, kind);
        let mut word_box = Node::container(&mut node, 0, 0, 0, h);
        let mut text = Text::new(&mut word_box, fonts.small, c);
        text.set_text(word);
        let lh = text.font.line_height;
        text.node().set_pos(0, (h - lh) / 2);
        node.set_hidden(true);
        Chip {
            kind,
            node,
            icon,
            word_box,
            word: text,
            present: false,
            sticky: false,
            opa: Tween::hold(0.0),
            unfold: Tween::hold(0.0),
            word_opa: Tween::hold(0.0),
            announced: 0,
        }
    }

    /// Amber problems (they share "Connection issues" when crowded).
    fn problem(&self) -> bool {
        matches!(self.kind, IconKind::ProblemStopper | IconKind::ProblemScale | IconKind::ProblemServer | IconKind::ProblemWater)
    }

    fn announce(&mut self, now: u32) {
        self.announced = now;
        // `.chip.lab .w`: max-width .5s ease-out, opacity .3s; removed after 3 s.
        self.unfold = Tween::new(now, FADE_MS, self.unfold.at(now), 1.0, Ease::Out);
        self.word_opa = Tween::new(now, 300, self.word_opa.at(now), 1.0, Ease::Ease);
    }

    fn set_present(&mut self, now: u32, present: bool) {
        if present == self.present {
            return;
        }
        self.present = present;
        self.opa = self.opa.retarget(now, if present { 1.0 } else { 0.0 }, FADE_MS, Ease::Ease);
        if present {
            self.node.set_hidden(false);
            self.announce(now);
        }
    }

    /// Width at `now` (0 when gone). `quiet`: the icon only (the shared word speaks).
    fn width(&self, now: u32, quiet: bool) -> f32 {
        if !self.present && self.opa.at(now) <= 0.0 {
            return 0.0;
        }
        let f = if quiet { 0.0 } else { self.fold(now) };
        self.icon.w as f32 + f * (pxf(6.0) + self.word.width() as f32)
    }

    /// Width with the word fully open (for deciding whether the words fit).
    fn full_width(&self) -> i32 {
        self.icon.w + px(6.0) + self.word.width()
    }

    /// The word's opacity at `now`: in while announced, out after 3 s.
    fn word_opa_at(&self, now: u32) -> f32 {
        if now >= self.announced + WORD_MS && !self.sticky {
            Tween::new(self.announced + WORD_MS, 300, 1.0, 0.0, Ease::Ease).at(now)
        } else {
            self.word_opa.at(now)
        }
    }

    fn fold(&self, now: u32) -> f32 {
        if now >= self.announced + WORD_MS && !self.sticky {
            // Fold away after 3 s.
            Tween::new(self.announced + WORD_MS, FADE_MS, 1.0, 0.0, Ease::Out).at(now).min(self.unfold.at(now))
        } else {
            self.unfold.at(now)
        }
    }

    fn update(&mut self, now: u32, x: f32, quiet: bool) {
        let w = self.width(now, quiet);
        if w <= 0.0 {
            self.node.set_hidden(true);
            return;
        }
        self.node.set_hidden(false);
        let h = px(16.0);
        self.node.set_pos(x.round() as i32, 0);
        self.node.set_size(w.ceil() as i32, h);
        self.node.set_opa(self.opa.at(now));
        let ih = self.icon.h;
        self.icon.place(0, (h - ih) / 2);
        // Blink twice (ease-in-out halves) while the word is shown.
        let t = now.saturating_sub(self.announced);
        let blink = if t < 2 * BLINK_MS {
            let p = (t % BLINK_MS) as f32 / BLINK_MS as f32;
            let half = if p < 0.5 { p * 2.0 } else { (1.0 - p) * 2.0 };
            1.0 - 0.65 * Ease::EaseInOut.apply(half)
        } else {
            1.0
        };
        self.icon.node().set_opa(blink);
        let f = if quiet { 0.0 } else { self.fold(now) };
        let word_x = self.icon.w + px(6.0);
        self.word_box.set_pos(word_x, 0);
        self.word_box.set_size((f * self.word.width() as f32).round() as i32, h);
        let word_opa = if quiet { 0.0 } else { self.word_opa_at(now) };
        self.word.node().set_opa(word_opa);
    }
}

/// The green "3 shots synced" pill.
struct Toast {
    pill: Node,
    text: Text,
    shown_at: Option<u32>,
}

const TOAST_MS: u32 = 2600;

pub struct StatusRow {
    row: Node,
    chips: Vec<Chip>,
    /// The shared word after the icons, clipped while it unfolds.
    summary_box: Node,
    summary: Text,
    toast: Toast,
}

impl StatusRow {
    /// Row at prototype top 18, height 16, centred; toast at top 16.
    pub fn new(parent: &mut Node, fonts: &Fonts) -> StatusRow {
        let mut row = Node::container(parent, 0, px(18.0), W, px(16.0));
        let chips = vec![
            Chip::new(&mut row, fonts, IconKind::ProblemStopper, "Stopper not found"),
            Chip::new(&mut row, fonts, IconKind::ProblemScale, "Scale not found"),
            Chip::new(&mut row, fonts, IconKind::ProblemServer, "Server offline"),
            Chip::new(&mut row, fonts, IconKind::ProblemWater, "No water"),
            Chip::colored(&mut row, fonts, IconKind::MachineHeating, "Heating", color::CREMA),
            Chip::colored(&mut row, fonts, IconKind::MachineReady, "Ready", color::GREEN),
            Chip::colored(&mut row, fonts, IconKind::MachineStandby, "Micra in standby", color::MUTED),
        ];
        let h = px(16.0);
        let mut summary_box = Node::container(&mut row, 0, 0, 0, h);
        let mut summary = Text::new(&mut summary_box, fonts.small, color::AMBER);
        summary.set_text(SUMMARY);
        let lh = summary.font.line_height;
        summary.node().set_pos(0, (h - lh) / 2);
        let mut pill = Node::container(parent, 0, px(16.0), 1, 1);
        pill.set_radius(px(20.0));
        pill.set_border(1, color::TOAST_LINE);
        let text = Text::new(&mut pill, fonts.small, color::GREEN);
        pill.set_opa(0.0);
        StatusRow { row, chips, summary_box, summary, toast: Toast { pill, text, shown_at: None } }
    }

    pub fn set(&mut self, now: u32, p: Problems) {
        for c in &mut self.chips {
            let missing = match c.kind {
                IconKind::ProblemStopper => p.stopper_missing,
                IconKind::ProblemScale => p.scale_missing,
                IconKind::ProblemServer => p.server_offline,
                IconKind::ProblemWater => p.no_water,
                _ => continue,
            };
            c.set_present(now, missing);
        }
    }

    /// The Micra's line after the problems.
    pub fn set_machine(&mut self, now: u32, line: Option<MachineLine>) {
        for c in &mut self.chips {
            let on = match (c.kind, line) {
                (IconKind::MachineHeating, Some(MachineLine::Heating { current, target })) => {
                    c.word.set_text(&format!("Heating {current} \u{2192} {target} \u{b0}C"));
                    c.sticky = true;
                    true
                }
                (IconKind::MachineReady, Some(MachineLine::Ready)) => true,
                (IconKind::MachineStandby, Some(MachineLine::Standby)) => true,
                (IconKind::MachineHeating | IconKind::MachineReady | IconKind::MachineStandby, _) => false,
                _ => continue,
            };
            if !on && c.kind == IconKind::MachineHeating {
                c.sticky = false;
            }
            c.set_present(now, on);
        }
    }

    /// On every wake, existing problems show their words once more.
    pub fn announce_all(&mut self, now: u32) {
        for c in self.chips.iter_mut().filter(|c| c.present) {
            c.announce(now);
        }
    }

    pub fn toast(&mut self, now: u32, count: u32) {
        let s = if count == 1 { "1 shot synced".to_owned() } else { format!("{count} shots synced") };
        self.toast.text.set_text(&s);
        let (w, lh) = (self.toast.text.width(), self.toast.text.font.line_height);
        let (padx, pady) = (px(10.0), px(4.0));
        let (pw, ph) = (w + 2 * padx + 2, lh + 2 * pady + 2);
        self.toast.pill.set_size(pw, ph);
        self.toast.pill.set_pos((W - pw) / 2, px(16.0));
        self.toast.text.node().set_pos(padx, pady);
        self.toast.shown_at = Some(now);
    }

    /// The single words do not all fit (all of them open at once, as on a wake).
    /// Only the problems share a word; the Micra's line always speaks for itself.
    fn crowded(&self) -> bool {
        let present: Vec<&Chip> = self.chips.iter().filter(|c| c.present && c.problem()).collect();
        let words: i32 = present.iter().map(|c| c.full_width()).sum();
        let gaps = px(12.0) * present.len().saturating_sub(1) as i32;
        words + gaps > W - 2 * EDGE
    }

    pub fn update(&mut self, now: u32) {
        let quiet = self.crowded();
        let gap = pxf(12.0);
        // The shared word opens and folds with the latest announcement.
        let lead = self.chips.iter().filter(|c| c.present && c.problem()).max_by_key(|c| c.announced);
        let (sf, so) = match (quiet, lead) {
            (true, Some(c)) => (c.fold(now), c.word_opa_at(now)),
            _ => (0.0, 0.0),
        };
        let summary_w = if sf > 0.0 { sf * (pxf(6.0) + self.summary.width() as f32) } else { 0.0 };
        let widths: Vec<f32> = self.chips.iter().map(|c| c.width(now, quiet && c.problem())).collect();
        let n = widths.iter().filter(|w| **w > 0.0).count();
        let total_w: f32 = widths.iter().sum::<f32>() + summary_w;
        let mut x = (W as f32 - total_w - gap * n.saturating_sub(1) as f32) / 2.0;
        let h = px(16.0);
        // The problems, their shared word after the last of them (x has one
        // gap too many there), then the Micra's line.
        let mut summary_placed = false;
        for (c, w) in self.chips.iter_mut().zip(widths) {
            if !c.problem() && !summary_placed {
                summary_placed = true;
                self.summary_box.set_pos((x - gap + pxf(6.0)).round() as i32, 0);
                if summary_w > 0.0 {
                    x += summary_w;
                }
            }
            let q = quiet && c.problem();
            c.update(now, x, q);
            if w > 0.0 {
                x += w + gap;
            }
        }
        self.summary_box.set_hidden(summary_w <= 0.0);
        self.summary_box.set_size((sf * self.summary.width() as f32).round() as i32, h);
        self.summary.node().set_opa(so);
        // Toast: the row fades out (.4s), the pill drops in (.4s opacity, .5s move), and back after 2.6 s.
        let (row_opa, pill_opa, pill_dy) = match self.toast.shown_at {
            Some(t) if now < t + TOAST_MS + 500 => {
                let back = t + TOAST_MS;
                let o_in = Tween::new(t, 400, 0.0, 1.0, Ease::Ease).at(now);
                let o_out = Tween::new(back, 400, 1.0, 0.0, Ease::Ease).at(now);
                let dy_in = Tween::new(t, 500, -6.0, 0.0, Ease::Out).at(now);
                let dy_out = Tween::new(back, 500, 0.0, -6.0, Ease::Out).at(now);
                let o = o_in.min(o_out);
                (1.0 - o, o, if now < back { dy_in } else { dy_out })
            }
            _ => (1.0, 0.0, -6.0),
        };
        self.row.set_opa(row_opa);
        self.toast.pill.set_opa(pill_opa);
        self.toast.pill.set_translate(0.0, pxf(pill_dy));
    }
}
