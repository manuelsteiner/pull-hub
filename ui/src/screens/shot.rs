//! Shot clock screen (prototype `#s-shot`, spec "Shot, warm/cold").

use pull_core::ui::{ShotMode, ShotPhase};

use super::common::{breathe, centre, BottomLine, IconKind, NumberUnit};
use crate::fonts::Fonts;
use crate::lvx::{Node, VCanvas};
use crate::motion::{Ease, Tween};
use crate::path::{Affine, Path, Pt};
use crate::theme::{color, paths, px, pxf, H, W};

/// The Linea Micra paddle drawing (90 x 80 viewBox), rendered with the rasterizer.
pub struct Paddle {
    canvas: VCanvas,
    arc: Path,
    cap: Path,
    ribs: Vec<Path>,
    wedge: Path,
    chamfer: Path,
    margin: f32,
}

impl Paddle {
    /// At prototype position (75, 62).
    pub fn new(parent: &mut Node) -> Paddle {
        let margin = 8.0;
        let (w, h) = ((pxf(90.0) + 2.0 * margin).ceil() as u32, (pxf(80.0) + 2.0 * margin).ceil() as u32);
        let canvas = VCanvas::new(parent, (pxf(75.0) - margin).round() as i32, (pxf(62.0) - margin).round() as i32, w, h);
        Paddle {
            canvas,
            arc: Path::parse(paths::PADDLE_ARC),
            cap: Path::parse(paths::PADDLE_CAP),
            ribs: paths::PADDLE_RIBS.iter().map(|d| Path::parse(d)).collect(),
            wedge: Path::parse(paths::PADDLE_WEDGE),
            chamfer: Path::parse(paths::PADDLE_CHAMFER),
            margin,
        }
    }

    pub fn node(&mut self) -> &mut Node {
        self.canvas.node()
    }

    /// `lever_deg`: rotation of the lever (35 = brew, -35 = released).
    /// `dy`, `scale`: CSS `translateY(dy) scale(s)` of the whole drawing,
    /// origin at the centre of the 90 x 80 box (prototype units).
    pub fn draw(&mut self, lever_deg: f32, dy: f32, scale: f32) {
        let k = crate::theme::SCALE;
        let to_px = Affine::translate(self.margin, self.margin).then(&Affine::scale(k));
        let c = Pt::new(45.0, 40.0);
        let group = Affine::translate(c.x, c.y + dy).then(&Affine::scale(scale)).then(&Affine::translate(-c.x, -c.y));
        let m = to_px.then(&group);
        let (px_, py) = paths::PADDLE_PIVOT;
        let lever = m.then(&Affine::rotate_about(lever_deg, Pt::new(px_, py)));
        let w = 1.5 * k * scale;

        let cv = &mut self.canvas;
        cv.clear();
        // Dotted travel arc: stroke-dasharray 2 4, round caps.
        let arc = self.arc.transformed(&m);
        let dots: Vec<_> = arc.subpaths[0].dashed(&[2.0 * k * scale, 4.0 * k * scale], 0.0);
        cv.stroke(&dots, w, color::HAIRLINE, 1.0);
        // Ribbed cap.
        cv.stroke(&[self.cap.transformed(&m).subpaths[0].pts.clone()], w, color::HAIRLINE, 1.0);
        let ribs: Vec<_> = self.ribs.iter().map(|r| r.transformed(&m).subpaths[0].pts.clone()).collect();
        cv.stroke(&ribs, w, color::HAIRLINE, 1.0);
        // Lever: black fill hides what is under it, text-coloured outline.
        let wedge = self.wedge.transformed(&lever).subpaths[0].pts.clone();
        cv.fill(&wedge, color::BG, 1.0);
        cv.stroke(&[wedge], w, color::TEXT, 1.0);
        cv.stroke(&[self.chamfer.transformed(&lever).subpaths[0].pts.clone()], w, color::CHAMFER, 1.0);
        // Pivot screw on top.
        cv.circle(m.apply(Pt::new(px_, py)), paths::PADDLE_SCREW_R * k * scale, color::BG, color::MUTED, w);
        cv.commit();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Label {
    Keep,
    Back,
    Stopping,
    Timing,
    /// Cold path: mini paddle + "Keep the paddle left".
    MiniKeep,
    /// Cold path: green mini paddle + "Move the paddle back".
    MiniBack,
}

pub struct ShotScreen {
    pub root: Node,
    paddle: Paddle,
    clock: NumberUnit,
    label: BottomLine,
    mode: ShotMode,
    target_g: u16,
    started: u32,
    brewing: Option<u32>,
    latched: Option<u32>,
    shown_label: Option<(Label, u32)>,
    /// Label change with a fade (prototype `swap()`): target and start.
    swap: Option<(Label, u32)>,
    label_color: Tween,
    label_color_from: u32,
    label_color_to: u32,
    /// Remote shot: the finger is on the clock since this time, and the hold
    /// progress (0..1) the clock shows by dimming.
    hold: Option<u32>,
    hold_p: f32,
    /// Let go early: when, and the progress then (it runs back).
    let_go: Option<(u32, f32)>,
    stop_sent: bool,
}

/// Spec timings (ms).
const SWING_MS: u32 = 700;
const RELEASE_AFTER_MS: u32 = 1600;
/// Cold path: the mini paddle hint stays this long after the latch.
const MINI_BACK_MS: u32 = 1500;
/// Label swap: fade out, change, fade in (`transition: opacity .3s`).
const SWAP_MS: u32 = 300;
/// Remote shot: holding the clock this long stops it (like the hold pill).
const HOLD_STOP_MS: f32 = 700.0;

impl ShotScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> ShotScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        let paddle = Paddle::new(&mut root);
        let c = centre();
        let fs = px(56.0);
        let clock = NumberUnit::new(&mut root, fonts.big, fs, fonts.unit, "s", c.x.round() as i32, (c.y - fs as f32 / 2.0).round() as i32);
        let label = BottomLine::new(&mut root, fonts.body);
        ShotScreen {
            root,
            paddle,
            clock,
            label,
            mode: ShotMode::TimingOnly,
            target_g: 0,
            started: 0,
            brewing: None,
            latched: None,
            shown_label: None,
            swap: None,
            label_color: Tween::hold(1.0),
            label_color_from: color::MUTED,
            label_color_to: color::MUTED,
            hold: None,
            hold_p: 0.0,
            let_go: None,
            stop_sent: false,
        }
    }

    /// Whether a touch at (x, y) is on the clock of a remote shot.
    pub fn clock_hit(&self, _x: i32, y: i32) -> bool {
        // The whole middle band: the clock is big, the screen has nothing else to tap.
        self.mode == ShotMode::Remote && !self.stop_sent && (px(60.0)..px(232.0)).contains(&y)
    }

    pub fn press(&mut self, now: u32) {
        if self.mode == ShotMode::Remote && !self.stop_sent {
            self.hold = Some(now);
        }
    }

    pub fn release(&mut self, now: u32) {
        if self.hold.take().is_some() {
            self.let_go = Some((now, self.hold_p));
        }
    }

    /// Advance the hold; true once when the clock was held long enough.
    pub fn hold_done(&mut self, now: u32) -> bool {
        self.hold_p = match (self.hold, self.let_go) {
            (Some(t), _) => (now.saturating_sub(t) as f32 / HOLD_STOP_MS).min(1.0),
            // Back quickly when let go (like the pill, ~0.2 s from full).
            (None, Some((t, p))) => (p - now.saturating_sub(t) as f32 / 220.0).max(0.0),
            (None, None) => 0.0,
        };
        if self.hold.is_some() && self.hold_p >= 1.0 {
            self.hold = None;
            self.stop_sent = true;
            return true;
        }
        false
    }

    pub fn start(&mut self, now: u32, mode: ShotMode, target_g: u16) {
        self.mode = mode;
        self.target_g = target_g;
        self.started = now;
        self.brewing = None;
        self.latched = None;
        self.shown_label = None;
        self.swap = None;
        self.hold = None;
        self.hold_p = 0.0;
        self.let_go = None;
        self.stop_sent = false;
        self.clock.set_num_color(color::TEXT);
        self.clock.set("0.0");
        self.set_label_color(now, color::MUTED, color::MUTED);
        self.update(now);
    }

    pub fn clock(&mut self, tenths: u32) {
        self.clock.set(&format!("{}.{}", tenths / 10, tenths % 10));
    }

    pub fn phase(&mut self, now: u32, phase: ShotPhase) {
        match phase {
            ShotPhase::Brewing if self.brewing.is_none() && self.latched.is_none() => self.brewing = Some(now),
            ShotPhase::Latched if self.latched.is_none() => self.latched = Some(now),
            _ => {}
        }
    }

    fn set_label_color(&mut self, now: u32, from: u32, to: u32) {
        self.label_color_from = from;
        self.label_color_to = to;
        // CSS `transition: color .4s` (timing `ease`).
        self.label_color = Tween::new(now, 400, 0.0, 1.0, Ease::Ease);
    }

    fn label_color_now(&self, now: u32) -> u32 {
        color::mix(self.label_color_from, self.label_color_to, self.label_color.at(now))
    }

    fn shown(&self) -> Option<Label> {
        self.shown_label.map(|(l, _)| l)
    }

    /// Change the label at once.
    fn show_label(&mut self, now: u32, l: Label) {
        if self.shown() == Some(l) {
            return;
        }
        let stopping = format!("Stopping at {} g", self.target_g);
        let (icon, text) = match l {
            Label::Keep => (None, "Keep the paddle left"),
            Label::Back => (None, "Move the paddle back"),
            Label::Stopping => (Some(IconKind::Drop), stopping.as_str()),
            Label::Timing => (Some(IconKind::Drop), "Timing"),
            Label::MiniKeep => (Some(IconKind::MiniPaddle), "Keep the paddle left"),
            Label::MiniBack => (Some(IconKind::MiniPaddle), "Move the paddle back"),
        };
        self.label.set(&mut self.root, icon, text);
        self.shown_label = Some((l, now));
    }

    /// Change the label with the fade.
    fn swap_to(&mut self, now: u32, l: Label) {
        if self.shown() != Some(l) && self.swap.map(|(x, _)| x) != Some(l) {
            self.swap = Some((l, now));
        }
    }

    /// Label opacity, applying a pending swap at its midpoint.
    fn run_swap(&mut self, now: u32) -> f32 {
        let Some((l, start)) = self.swap else { return 1.0 };
        let t = now.saturating_sub(start);
        if t < SWAP_MS {
            return 1.0 - Ease::Ease.apply(t as f32 / SWAP_MS as f32);
        }
        if self.shown() != Some(l) {
            self.show_label(start + SWAP_MS, l);
            let c = self.label_color_now(now);
            self.set_label_color(start + SWAP_MS, c, color::MUTED);
        }
        let p = (t - SWAP_MS) as f32 / SWAP_MS as f32;
        if p >= 1.0 {
            self.swap = None;
        }
        Ease::Ease.apply(p.min(1.0))
    }

    pub fn update(&mut self, now: u32) {
        let k = crate::theme::SCALE;
        match self.mode {
            ShotMode::Warm => self.update_warm(now, k),
            ShotMode::Remote => {
                // The ShotStopper holds the machine from second 0: no paddle,
                // the clock full size, the target at once.
                self.paddle.node().set_hidden(true);
                self.clock.transform(0.0, 1.0);
                self.clock.node().set_opa(1.0);
                let e = 1.0 - (1.0 - self.hold_p).powi(3);
                self.clock.set_num_color(color::mix(color::TEXT, color::MUTED, if self.stop_sent { 1.0 } else { e }));
                self.show_label(now, Label::Stopping);
            }
            ShotMode::Cold | ShotMode::TimingOnly => {
                // Plain clock, full size; after a wake-up it appears after ~0.4 s.
                self.paddle.node().set_hidden(true);
                self.clock.transform(0.0, 1.0);
                let fade_in = if self.mode == ShotMode::Cold { Tween::new(self.started + 380, 300, 0.0, 1.0, Ease::Ease) } else { Tween::hold(1.0) };
                self.clock.node().set_opa(fade_in.at(now));
                if self.mode == ShotMode::Cold {
                    self.update_cold_label(now);
                } else {
                    self.show_label(now, Label::Timing);
                }
            }
        }

        let opa = self.run_swap(now);
        let c = self.label_color_now(now);
        self.label.text.set_color(c);
        self.label.set_opa(opa);
        if let Some((l, since)) = self.shown_label {
            if matches!(l, Label::Stopping | Label::Timing) {
                self.label.drop_opa(opa * breathe(1600, since, now));
            }
            if matches!(l, Label::MiniKeep | Label::MiniBack) {
                let (deg, ic) = match (l, self.latched) {
                    (Label::MiniBack, Some(t)) => (Tween::new(t, SWING_MS, 35.0, -35.0, Ease::Overshoot).at(now), color::GREEN),
                    _ => (35.0, color::TEXT),
                };
                if let Some(icon) = self.label.icon(IconKind::MiniPaddle) {
                    icon.draw_mini(deg, ic);
                }
            }
        }
    }

    /// Cold path labels (spec "Shot, cold").
    fn update_cold_label(&mut self, now: u32) {
        match (self.brewing, self.latched) {
            (_, Some(l)) => {
                let saw_hint = matches!(self.shown(), Some(Label::MiniKeep | Label::MiniBack)) || self.swap.map(|(x, _)| x) == Some(Label::MiniKeep);
                if saw_hint && now < l + MINI_BACK_MS {
                    if self.shown() != Some(Label::MiniBack) {
                        // At the latch the hint changes in place (no fade), turning green.
                        self.swap = None;
                        let c = self.label_color_now(now);
                        self.show_label(l, Label::MiniBack);
                        self.set_label_color(l, c, color::GREEN);
                    }
                } else {
                    // The Stopper reported only after the latch: straight to the target.
                    self.swap_to(if saw_hint { l + MINI_BACK_MS } else { now }, Label::Stopping);
                }
            }
            (Some(b), None) => self.swap_to(b, Label::MiniKeep),
            (None, None) => self.show_label(now, Label::Timing),
        }
    }

    fn update_warm(&mut self, now: u32, k: f32) {
        self.paddle.node().set_hidden(false);
        self.clock.node().set_opa(1.0);
        match self.latched {
            None => {
                self.paddle.node().set_opa(1.0);
                self.paddle.draw(35.0, 0.0, 1.0);
                self.clock.transform(54.0 * k, 0.45);
                self.show_label(now, Label::Keep);
            }
            Some(l) => {
                let release = l + RELEASE_AFTER_MS;
                // Swing to -35 deg with overshoot.
                let rot = Tween::new(l, SWING_MS, 35.0, -35.0, Ease::Overshoot).at(now);
                // After 1.6 s: paddle fades (.6s ease) and lifts/shrinks (.8s ease-out).
                let opa = Tween::new(release, 600, 1.0, 0.0, Ease::Ease).at(now);
                let dy = Tween::new(release, 800, 0.0, -10.0, Ease::Out).at(now);
                let s = Tween::new(release, 800, 1.0, 0.85, Ease::Out).at(now);
                self.paddle.node().set_opa(opa);
                if opa > 0.0 {
                    self.paddle.draw(rot, dy, s);
                }
                // Clock grows to full size (.9s ease-out).
                let g = Tween::new(release, 900, 0.0, 1.0, Ease::Out).at(now);
                self.clock.transform(54.0 * k * (1.0 - g), 0.45 + 0.55 * g);
                if now < release {
                    if self.shown() != Some(Label::Back) {
                        self.show_label(now, Label::Back);
                        self.set_label_color(l, color::MUTED, color::GREEN);
                    }
                } else if self.shown() != Some(Label::Stopping) {
                    self.show_label(now, Label::Stopping);
                    self.set_label_color(release, color::GREEN, color::MUTED);
                }
            }
        }
    }
}
