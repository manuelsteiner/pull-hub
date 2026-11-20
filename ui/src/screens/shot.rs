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
}

pub struct ShotScreen {
    pub root: Node,
    paddle: Paddle,
    clock: NumberUnit,
    label: BottomLine,
    fonts: Fonts,
    mode: ShotMode,
    target_g: u16,
    started: u32,
    latched: Option<u32>,
    shown_label: Option<(Label, u32)>,
    label_color: Tween,
    label_color_from: u32,
    label_color_to: u32,
}

/// Spec timings (ms).
const SWING_MS: u32 = 700;
const RELEASE_AFTER_MS: u32 = 1600;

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
            fonts: Fonts { ..*fonts },
            mode: ShotMode::TimingOnly,
            target_g: 0,
            started: 0,
            latched: None,
            shown_label: None,
            label_color: Tween::hold(1.0),
            label_color_from: color::MUTED,
            label_color_to: color::MUTED,
        }
    }

    pub fn start(&mut self, now: u32, mode: ShotMode, target_g: u16) {
        self.mode = mode;
        self.target_g = target_g;
        self.started = now;
        self.latched = None;
        self.shown_label = None;
        self.clock.set("0.0");
        self.set_label_color(now, color::MUTED, color::MUTED);
        self.update(now);
    }

    pub fn clock(&mut self, tenths: u32) {
        self.clock.set(&format!("{}.{}", tenths / 10, tenths % 10));
    }

    pub fn phase(&mut self, now: u32, phase: ShotPhase) {
        if phase == ShotPhase::Latched && self.latched.is_none() {
            self.latched = Some(now);
        }
    }

    fn set_label_color(&mut self, now: u32, from: u32, to: u32) {
        self.label_color_from = from;
        self.label_color_to = to;
        // CSS `transition: color .4s` (timing `ease`).
        self.label_color = Tween::new(now, 400, 0.0, 1.0, Ease::Ease);
    }

    fn show_label(&mut self, now: u32, l: Label) {
        if self.shown_label.map(|(x, _)| x) == Some(l) {
            return;
        }
        let stopping = format!("Stopping at {} g", self.target_g);
        let (icon, text) = match l {
            Label::Keep => (None, "Keep the paddle left"),
            Label::Back => (None, "Move the paddle back"),
            Label::Stopping => (Some(IconKind::Drop), stopping.as_str()),
            Label::Timing => (Some(IconKind::Drop), "Timing"),
        };
        self.label.set(&mut self.root, icon, text);
        self.shown_label = Some((l, now));
    }

    pub fn update(&mut self, now: u32) {
        let guard = self.mode == ShotMode::Warm;
        let k = crate::theme::SCALE;

        if !guard {
            // Plain clock, "Timing" with the breathing drop.
            self.paddle.node().set_hidden(true);
            self.clock.transform(0.0, 1.0);
            let fade_in = if self.mode == ShotMode::Cold { Tween::new(self.started + 380, 300, 0.0, 1.0, Ease::Ease) } else { Tween::hold(1.0) };
            self.clock.node().set_opa(fade_in.at(now));
            self.show_label(now, Label::Timing);
        } else {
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
                        if self.shown_label.map(|(x, _)| x) != Some(Label::Back) {
                            self.show_label(now, Label::Back);
                            self.set_label_color(l, color::MUTED, color::GREEN);
                        }
                    } else if self.shown_label.map(|(x, _)| x) != Some(Label::Stopping) {
                        self.show_label(now, Label::Stopping);
                        self.set_label_color(release, color::GREEN, color::MUTED);
                    }
                }
            }
        }

        let c = color::mix(self.label_color_from, self.label_color_to, self.label_color.at(now));
        self.label.text.set_color(c);
        if let Some((_, since)) = self.shown_label {
            self.label.icon_opa(breathe(1600, since, now));
        }
    }

    pub fn fonts(&self) -> &Fonts {
        &self.fonts
    }
}
