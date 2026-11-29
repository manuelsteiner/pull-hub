//! The drop logo: outline + crema curve, drawn along their paths with
//! SVG dash-offset semantics (draw-in on wake, unwind on sleep and countdown).

use crate::lvx::{Node, VCanvas, Stroke};
use crate::path::{Affine, Path, Pt};
use crate::theme::{color, paths};

/// Which renderer draws the strokes (the trial compares both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    /// LVGL `lv_line` widgets (integer coordinates and width).
    Lines,
    /// Our anti-aliased rasterizer in an LVGL canvas (sub-pixel).
    Vector,
}

/// Dash lengths from the prototype (`stroke-dasharray`).
pub const OUTLINE_DASH: f32 = 150.0;
pub const CREMA_DASH: f32 = 14.0;

enum Surface {
    Lines { outline: Stroke, crema: Stroke },
    Vector(VCanvas),
}

pub struct Logo {
    outline: Path,
    crema: Path,
    surface: Surface,
    /// Stroke width in display px.
    width: f32,
    pub outline_color: u32,
    pub crema_color: u32,
    /// Optional track (the countdown's empty drop), drawn under the outline.
    pub track_color: Option<u32>,
    origin: Pt,
    /// viewBox -> display px.
    scale: f32,
    /// What the last `draw` drew (offsets, colours): the same again is skipped.
    drawn: Option<(f32, f32, u32, u32, Option<u32>)>,
}

impl Logo {
    /// A logo whose 64 x 72 viewBox is drawn at `size_w` px wide at (x, y).
    /// `stroke` is the stroke width in viewBox units (1.5 for the logo, 6 for the countdown).
    pub fn new(parent: &mut Node, renderer: Renderer, x: f32, y: f32, size_w: f32, stroke: f32) -> Logo {
        let s = size_w / 64.0;
        let pad = (stroke * s).ceil() + 2.0;
        let (cw, ch) = ((64.0 * s + 2.0 * pad).ceil() as u32, (72.0 * s + 2.0 * pad).ceil() as u32);
        // Geometry in canvas coordinates (Vector) or screen coordinates (Lines).
        let origin = Pt::new(x - pad, y - pad);
        let local = Affine::translate(pad, pad).then(&Affine::scale(s));
        let m = match renderer {
            Renderer::Vector => local,
            Renderer::Lines => Affine::translate(origin.x, origin.y).then(&local),
        };
        let width = stroke * s;
        let surface = match renderer {
            Renderer::Lines => Surface::Lines {
                outline: Stroke::new(parent, width.round().max(1.0) as i32, color::TEXT),
                crema: Stroke::new(parent, width.round().max(1.0) as i32, color::CREMA),
            },
            Renderer::Vector => Surface::Vector(VCanvas::new(parent, origin.x.round() as i32, origin.y.round() as i32, cw, ch)),
        };
        Logo {
            // Points at least half a display pixel apart: the countdown drop
            // (25 px) had ~300 segments of 0.2 px, 20-35 ms a frame on the board.
            outline: Path::parse(paths::DROP).transformed(&m).thinned(0.5),
            crema: Path::parse(paths::CREMA).transformed(&m).thinned(0.5),
            surface,
            width,
            outline_color: color::TEXT,
            crema_color: color::CREMA,
            track_color: None,
            origin,
            scale: s,
            drawn: None,
        }
    }

    /// Draw with the given dash offsets (viewBox units, like the CSS
    /// `stroke-dashoffset`): 0 = fully drawn, dash length = nothing drawn.
    pub fn draw(&mut self, outline_offset: f32, crema_offset: f32) {
        let key = (outline_offset, crema_offset, self.outline_color, self.crema_color, self.track_color);
        if self.drawn == Some(key) {
            return;
        }
        self.drawn = Some(key);
        // Dash lengths are in viewBox units; scale them with the geometry.
        let k = self.scale;
        let outline = self.outline.subpaths[0].dashed(&[OUTLINE_DASH * k], outline_offset * k);
        let crema = self.crema.subpaths[0].dashed(&[CREMA_DASH * k], crema_offset * k);
        match &mut self.surface {
            Surface::Lines { outline: o, crema: c } => {
                o.set_color(self.outline_color);
                o.set(&outline);
                c.set_color(self.crema_color);
                c.set(&crema);
            }
            Surface::Vector(cv) => {
                cv.clear();
                if let Some(track) = self.track_color {
                    cv.stroke(&[self.outline.subpaths[0].pts.clone()], self.width, track, 1.0);
                }
                cv.stroke(&outline, self.width, self.outline_color, 1.0);
                cv.stroke(&crema, self.width, self.crema_color, 1.0);
                cv.commit();
            }
        }
    }

    /// The object to fade or move the whole logo with.
    pub fn node(&mut self) -> &mut Node {
        match &mut self.surface {
            Surface::Lines { outline, .. } => outline.node(),
            Surface::Vector(cv) => cv.node(),
        }
    }

    pub fn origin(&self) -> Pt {
        self.origin
    }
}
