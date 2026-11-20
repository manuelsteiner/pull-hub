//! Flush (prototype `#s-flush`): "FLUSH" and "Not logged" rise in.

use super::common::Rise;
use crate::fonts::Fonts;
use crate::lvx::{Node, Text};
use crate::theme::{color, px, H, W};

pub struct FlushScreen {
    pub root: Node,
    title: Text,
    note: Text,
    started: u32,
}

impl FlushScreen {
    pub fn new(parent: &mut Node, fonts: &Fonts) -> FlushScreen {
        let mut root = Node::container(parent, 0, 0, W, H);
        let mut title = Text::new(&mut root, fonts.body13, color::MUTED);
        title.set_letter_space((0.08 * px(13.0) as f32).round() as i32);
        title.set_text("FLUSH");
        let mut note = Text::new(&mut root, fonts.small, color::DIM);
        note.set_text("Not logged");
        let col = title.font.line_height + px(4.0) + note.font.line_height;
        let top = (H - col) / 2;
        let tx = (W - title.width()) / 2;
        title.node().set_pos(tx, top);
        let nx = (W - note.width()) / 2;
        note.node().set_pos(nx, top + title.font.line_height + px(4.0));
        FlushScreen { root, title, note, started: 0 }
    }

    pub fn show(&mut self, now: u32) {
        self.started = now;
        self.update(now);
    }

    pub fn update(&mut self, now: u32) {
        Rise::new(self.started, 400).apply(self.title.node(), now);
        Rise::new(self.started + 100, 400).apply(self.note.node(), now);
    }
}
