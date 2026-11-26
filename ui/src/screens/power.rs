//! "Slide to power off" (PWR held 1.5 s on the ready screen), like a phone:
//! a track with a round knob carrying the power symbol, slid to the right
//! end to confirm, and "Cancel" at the bottom. Drawn over everything.

use super::icons::{Icon, IconKind};
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::motion::{Ease, Tween};
use crate::theme::{color, px, H, W};

const FADE_MS: u32 = 250;
const SPRING_MS: u32 = 300;
/// The knob counts as at the end from here (share of the travel).
const CONFIRM_AT: f32 = 0.92;

pub struct PowerConfirm {
    root: Node,
    _track: Node,
    label: Text,
    knob: Node,
    _icon: Icon,
    _cancel: Node,
    _cancel_text: Text,
    /// Track and knob geometry (display px).
    track: (i32, i32, i32, i32),
    knob_d: i32,
    travel: i32,
    cancel_rect: (i32, i32, i32, i32),
    fade: Tween,
    up: bool,
    /// Knob offset: follows the finger, springs back when let go short.
    offset: f32,
    spring: Option<Tween>,
}

impl PowerConfirm {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> PowerConfirm {
        let mut root = Node::container(parent, 0, 0, W, H);
        root.set_bg(color::BG, 0.96);

        let (tx, tw, th) = (px(18.0), W - 2 * px(18.0), px(44.0));
        let ty = px(64.0);
        let mut track = Node::rect(&mut root, tx, ty, tw, th, th / 2, color::TILE_FILL);
        track.set_border(1, color::TILE_BORDER);

        let pad = px(4.0);
        let knob_d = th - 2 * pad;
        let travel = tw - 2 * pad - knob_d;
        let mut label = Text::new(&mut root, fonts.body13, color::MUTED);
        label.set_text("Slide to power off");
        // Centred in the part of the track right of the knob.
        let lx = tx + pad + knob_d + (tw - pad - knob_d - pad - label.width()) / 2;
        let ly = ty + (th - label.font.line_height) / 2;
        label.node().set_pos(lx, ly);

        let mut knob = Node::rect(&mut root, tx + pad, ty + pad, knob_d, knob_d, knob_d / 2, color::TEXT);
        let mut icon = Icon::new(&mut knob, IconKind::Power);
        icon.place((knob_d - icon.w) / 2, (knob_d - icon.h) / 2);

        let mut cancel = Node::container(&mut root, 0, 0, 1, 1);
        cancel.set_radius(px(20.0));
        cancel.set_border(1, color::HAIRLINE);
        let mut cancel_text = Text::new(&mut cancel, fonts.body, color::MUTED);
        cancel_text.set_text("Cancel");
        let (padx, pady) = (px(10.0), px(4.0));
        let (cw, ch) = (cancel_text.width() + 2 * padx + 2, cancel_text.font.line_height + 2 * pady + 2);
        cancel.set_size(cw, ch);
        cancel_text.node().set_pos(padx, pady);
        let (cx, cy) = ((W - cw) / 2, H - px(16.0) - ch);
        cancel.set_pos(cx, cy);

        root.set_opa(0.0);
        root.set_hidden(true);
        PowerConfirm {
            root,
            _track: track,
            label,
            knob,
            _icon: icon,
            _cancel: cancel,
            _cancel_text: cancel_text,
            track: (tx, ty, tw, th),
            knob_d,
            travel,
            // Like the other small buttons: a touch area larger than the pill.
            cancel_rect: (cx - px(10.0), cy - px(16.0), cw + 2 * px(10.0), ch + 2 * px(16.0)),
            fade: Tween::hold(0.0),
            up: false,
            offset: 0.0,
            spring: None,
        }
    }

    pub fn show(&mut self, now: u32, on: bool) {
        if on == self.up {
            return;
        }
        self.up = on;
        if on {
            self.offset = 0.0;
            self.spring = None;
            self.root.set_hidden(false);
        }
        self.fade = self.fade.retarget(now, if on { 1.0 } else { 0.0 }, FADE_MS, Ease::Ease);
    }

    /// Still drawn (up, or fading out).
    pub fn covers(&self, now: u32) -> bool {
        self.fade.at(now) > 0.0
    }

    /// Up and taking touches.
    pub fn is_up(&self) -> bool {
        self.up
    }

    /// A touch on the knob (generous: the whole height of the track around it).
    pub fn knob_hit(&self, x: i32, y: i32) -> bool {
        let (tx, ty, _, th) = self.track;
        let kx = tx + self.offset as i32;
        let m = px(10.0);
        x >= kx - m && x < kx + self.knob_d + 2 * m && y >= ty - m && y < ty + th + m
    }

    pub fn cancel_hit(&self, x: i32, y: i32) -> bool {
        let (cx, cy, cw, ch) = self.cancel_rect;
        x >= cx && x < cx + cw && y >= cy && y < cy + ch
    }

    /// The finger moved `dx` from where it pressed the knob.
    pub fn slide(&mut self, dx: i32) {
        self.spring = None;
        self.offset = (dx as f32).clamp(0.0, self.travel as f32);
    }

    /// Let go: true when the knob reached the end (power off), else it springs back.
    pub fn release(&mut self, now: u32) -> bool {
        if self.offset >= CONFIRM_AT * self.travel as f32 {
            self.offset = self.travel as f32;
            return true;
        }
        self.spring = Some(Tween::new(now, SPRING_MS, self.offset, 0.0, Ease::Ease));
        false
    }

    pub fn update(&mut self, now: u32) {
        let o = self.fade.at(now);
        self.root.set_hidden(o <= 0.0);
        if o <= 0.0 {
            return;
        }
        self.root.set_opa(o);
        if let Some(s) = self.spring {
            self.offset = s.at(now);
            if now >= s.end_ms() {
                self.spring = None;
            }
        }
        self.knob.set_translate(self.offset, 0.0);
        // The label fades as the knob covers it.
        let p = self.offset / self.travel.max(1) as f32;
        self.label.node().set_opa((1.0 - 1.6 * p).clamp(0.0, 1.0));
    }
}
