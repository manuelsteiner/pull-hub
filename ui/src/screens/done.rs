//! Done screen (prototype `#s-done`, `countdown()`).

use pull_core::ui::SaveState;

use super::common::{centre, NumberUnit, Rise};
use super::logo::{Logo, Renderer, CREMA_DASH, OUTLINE_DASH};
use crate::fonts::Fonts;
use crate::lvx::{Node, VCanvas, Text};
use crate::motion::{Ease, Tween};
use crate::path::{Affine, Path};
use crate::theme::{color, paths, px, pxf, H, W};

/// Check mark (16 x 16 viewBox) drawn in with `stroke-dasharray: 18`.
struct Check {
    canvas: VCanvas,
    path: Path,
    color: u32,
}

impl Check {
    fn new(parent: &mut Node) -> Check {
        let size = px(16.0) as u32 + 2;
        let s = pxf(1.0);
        let path = Path::parse(paths::CHECK).transformed(&Affine::translate(1.0, 1.0).then(&Affine::scale(s)));
        Check { canvas: VCanvas::new(parent, 0, 0, size, size), path, color: color::GREEN }
    }
    fn draw(&mut self, offset: f32) {
        let k = crate::theme::SCALE;
        let pieces = self.path.subpaths[0].dashed(&[18.0 * k], offset * k);
        self.canvas.clear();
        self.canvas.stroke(&pieces, 1.5 * k, self.color, 1.0);
        self.canvas.commit();
    }
}

pub struct DoneScreen {
    pub root: Node,
    wrap: Node,
    time: NumberUnit,
    details: Text,
    saved_row: Node,
    check: Check,
    saved: Text,
    sub: Text,
    drop: Logo,
    started: u32,
    finished: bool,
    bean: String,
}

/// Countdown timings (ms after the countdown starts).
const CREMA_START: u32 = 1200;
const CREMA_MS: u32 = 1200;
const OUTLINE_START: u32 = 2400;
const OUTLINE_MS: u32 = 4600;
const FADE_AT: u32 = 7100;
const SLEEP_AT: u32 = 8100;

impl DoneScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> DoneScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        let mut wrap = Node::container(&mut root, 0, 0, W, H);
        let c = centre();
        let fs = px(56.0);
        let time = NumberUnit::new(&mut wrap, fonts.big, fs, fonts.unit, "s", c.x.round() as i32, (c.y - fs as f32 / 2.0).round() as i32);
        // Details column starts 14 px below the centre.
        let details = Text::new(&mut wrap, fonts.body13, color::MUTED);
        let mut saved_row = Node::container(&mut wrap, 0, 0, W, px(16.0));
        let check = Check::new(&mut saved_row);
        let saved = Text::new(&mut saved_row, fonts.body, color::GREEN);
        let sub = Text::new(&mut wrap, fonts.small, color::DIM);
        // Countdown drop: 16 x 18 at the bottom (bottom 14), stroke 6 in viewBox units.
        let dw = pxf(16.0);
        let drop = Logo::new(&mut wrap, Renderer::Vector, (W as f32 - dw) / 2.0, pxf(292.0 - 14.0 - 18.0), dw, 6.0);
        DoneScreen { root, wrap, time, details, saved_row, check, saved, sub, drop, started: 0, finished: false, bean: String::new() }
    }

    pub fn show(&mut self, now: u32, tenths: u32, yield_dg: Option<u16>, bean: &str, saved: SaveState) {
        self.time.set(&format!("{}.{}", tenths / 10, tenths % 10));
        self.bean = bean.to_owned();
        self.set_details(yield_dg);
        let (col, txt, sub) = match saved {
            SaveState::Server => (color::GREEN, "Saved", ""),
            SaveState::HubOnly => (color::MUTED, "Saved on hub", "Syncs when the server is back"),
        };
        self.check.color = col;
        self.saved.set_color(col);
        self.saved.set_text(txt);
        self.sub.set_text(sub);
        self.layout();
        self.drop.outline_color = color::MUTED;
        self.drop.crema_color = color::CREMA;
        self.drop.track_color = Some(color::TRACK);
        self.started = now;
        self.finished = false;
        self.update(now);
    }

    fn set_details(&mut self, yield_dg: Option<u16>) {
        let line = match yield_dg {
            Some(y) => format!("{}.{} g, {}", y / 10, y % 10, self.bean),
            None => self.bean.clone(),
        };
        self.details.set_text(&line);
    }

    /// The final yield arrived (about 3 s after the shot ended).
    pub fn set_yield(&mut self, yield_dg: u16) {
        self.set_details(Some(yield_dg));
        self.layout();
    }

    fn layout(&mut self) {
        let c = centre();
        let top = (c.y + pxf(14.0)).round() as i32;
        let x = (W - self.details.width()) / 2;
        self.details.node().set_pos(x, top);
        // Saved row: margin-top 10, check 16 x 16 + 6 gap + text, centred.
        let row_top = top + self.details.font.line_height + px(10.0);
        let row_h = px(16.0).max(self.saved.font.line_height);
        self.saved_row.set_pos(0, row_top);
        self.saved_row.set_size(W, row_h);
        let total = px(16.0) + px(6.0) + self.saved.width();
        let x0 = (W - total) / 2;
        self.check.canvas.node().set_pos(x0 - 1, (row_h - px(16.0)) / 2 - 1);
        let saved_lh = self.saved.font.line_height;
        self.saved.node().set_pos(x0 + px(16.0) + px(6.0), (row_h - saved_lh) / 2);
        let sub_top = row_top + row_h + px(4.0);
        let sub_x = (W - self.sub.width()) / 2;
        self.sub.node().set_pos(sub_x, sub_top);
    }

    /// Restart the countdown (a bean swipe on the done screen).
    pub fn restart_countdown(&mut self, now: u32) {
        self.started = now;
    }

    /// Returns true once, when the countdown has run out.
    pub fn update(&mut self, now: u32) -> bool {
        let t0 = self.started;
        // Final time lifts 30 px (.8s ease-out, delay .15s).
        let lift = Tween::new(t0 + 150, 800, 0.0, -30.0, Ease::Out).at(now);
        self.time.transform(pxf(lift), 1.0);
        Rise::new(t0 + 500, 600).apply(self.details.node(), now);
        Rise::new(t0 + 750, 600).apply(&mut self.saved_row, now);
        Rise::new(t0 + 900, 600).apply(self.sub.node(), now);
        self.check.draw(Tween::new(t0 + 950, 500, 18.0, 0.0, Ease::Ease).at(now));
        // Countdown: crema drains (ease-in), then the outline unwinds (linear).
        let crema = Tween::new(t0 + CREMA_START, CREMA_MS, 0.0, CREMA_DASH, Ease::EaseIn).at(now);
        let outline = Tween::new(t0 + OUTLINE_START, OUTLINE_MS, 0.0, OUTLINE_DASH, Ease::Linear).at(now);
        self.drop.draw(outline, crema);
        Rise::new(t0 + 1100, 600).apply(self.drop_node(), now);
        // Fade to black, then tell the logic.
        self.wrap.set_opa(Tween::new(t0 + FADE_AT, 900, 1.0, 0.0, Ease::Ease).at(now));
        if !self.finished && now >= t0 + SLEEP_AT {
            self.finished = true;
            return true;
        }
        false
    }

    fn drop_node(&mut self) -> &mut Node {
        self.drop.node()
    }
}
