//! Thin layer over lv_bevy_ecs. Every `unsafe` block of the UI lives in this
//! file, each with a SAFETY note. Screens use these types only.
//!
//! Ownership model: widgets are created when the UI is built and handles are
//! non-owning `Wdg`s (LVGL owns the tree). Buffers that LVGL keeps raw
//! pointers to (line points, canvas pixels) are owned here and outlive their
//! widget: widgets are only deleted all at once by [`clear_screen`] (theme
//! switch), before the structs owning those buffers are dropped.

use std::ffi::CString;

use lv_bevy_ecs::{
    functions::lv_color_hex,
    support::ToVoidMut,
    sys,
    widgets::{Canvas, Label, Line, Wdg, Widget},
};

use crate::path::Pt;
use crate::raster::Raster;

/// `LV_PART_MAIN | LV_STATE_DEFAULT`
const MAIN: sys::lv_style_selector_t = 0;

pub type Font = &'static sys::lv_font_t;

/// Load a TTF (from flash, `'static`) at a pixel size with LVGL's tiny_ttf.
pub fn ttf(data: &'static [u8], size_px: i32) -> Font {
    // SAFETY: `data` is 'static and LVGL only reads it. The returned font is
    // never destroyed, so handing out a 'static reference is sound.
    let f = unsafe { sys::lv_tiny_ttf_create_data(data.as_ptr().cast(), data.len(), size_px) };
    // SAFETY: non-null pointers from tiny_ttf point to a live lv_font_t.
    unsafe { f.as_ref() }.expect("tiny_ttf could not load the font")
}

/// Pixel width of `text` in `font` with `letter_space`.
pub fn text_width(font: Font, text: &str, letter_space: i32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let attr = sys::lv_text_attributes_t { letter_space, line_space: 0, max_width: i32::MAX, text_flags: 0 };
    // LVGL reads C strings: pass a NUL-terminated copy (an empty Rust string's
    // pointer is dangling, which LVGL dereferences).
    let c = CString::new(text).expect("no NUL in UI text");
    // SAFETY: `c` is a valid NUL-terminated buffer of `text.len()` bytes; font and attr are valid.
    unsafe { sys::lv_text_get_width(c.as_ptr(), text.len() as u32, font, &attr) }
}

/// Distance from the top of a label box to its baseline.
pub fn ascent(font: Font) -> i32 {
    font.line_height - font.base_line
}

/// Any object: position, size, opacity, transforms, visibility.
pub struct Node(Wdg);

impl Node {
    fn wdg(&mut self) -> &mut Wdg {
        &mut self.0
    }

    /// A plain container (no styles, not scrollable, not clickable).
    pub fn container(parent: &mut Node, x: i32, y: i32, w: i32, h: i32) -> Node {
        let mut o = Widget::new();
        o.remove_style_all();
        let mut n = Node(Widget::leak(o));
        n.0.set_parent(parent.wdg());
        n.0.remove_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_SCROLLABLE | sys::lv_obj_flag_t_LV_OBJ_FLAG_CLICKABLE);
        n.0.set_pos(x, y);
        n.0.set_size(w, h);
        n
    }

    /// The active screen, black.
    pub fn screen() -> Node {
        let mut s = lv_bevy_ecs::functions::lv_screen_active().expect("no active screen");
        s.remove_style_all();
        s.set_style_bg_color(lv_color_hex(crate::theme::color::resolve(crate::theme::color::BG)), MAIN);
        s.set_style_bg_opa(255, MAIN);
        s.remove_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_SCROLLABLE);
        Node(s)
    }

    /// A filled rounded rectangle (page dots, grab bar).
    pub fn rect(parent: &mut Node, x: i32, y: i32, w: i32, h: i32, radius: i32, color: u32) -> Node {
        let mut n = Node::container(parent, x, y, w, h);
        n.0.set_style_radius(radius, MAIN);
        n.0.set_style_bg_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
        n.0.set_style_bg_opa(255, MAIN);
        n
    }

    pub fn set_pos(&mut self, x: i32, y: i32) {
        self.0.set_pos(x, y);
    }
    pub fn set_size(&mut self, w: i32, h: i32) {
        self.0.set_size(w, h);
    }
    pub fn set_radius(&mut self, r: i32) {
        self.0.set_style_radius(r, MAIN);
    }
    pub fn set_bg(&mut self, color: u32, opa: f32) {
        self.0.set_style_bg_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
        self.0.set_style_bg_opa(opa8(opa), MAIN);
    }
    pub fn set_border(&mut self, width: i32, color: u32) {
        self.0.set_style_border_width(width, MAIN);
        self.0.set_style_border_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
        self.0.set_style_border_opa(255, MAIN);
    }
    /// Opacity 0..=1 for the object and its children.
    pub fn set_opa(&mut self, opa: f32) {
        self.0.set_style_opa(opa8(opa), MAIN);
    }
    pub fn set_hidden(&mut self, hidden: bool) {
        if hidden {
            self.0.add_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
        } else {
            self.0.remove_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
        }
    }
    pub fn set_translate(&mut self, x: f32, y: f32) {
        self.0.set_style_translate_x(x.round() as i32, MAIN);
        self.0.set_style_translate_y(y.round() as i32, MAIN);
    }
    /// Uniform scale around the pivot (1.0 = no scale). Rendered through a layer.
    pub fn set_scale(&mut self, s: f32) {
        let v = (s * 256.0).round() as i32;
        self.0.set_style_transform_scale_x(v, MAIN);
        self.0.set_style_transform_scale_y(v, MAIN);
    }
    pub fn set_pivot(&mut self, x: i32, y: i32) {
        self.0.set_style_transform_pivot_x(x, MAIN);
        self.0.set_style_transform_pivot_y(y, MAIN);
    }
}

fn opa8(o: f32) -> u8 {
    (o.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A single-line label that knows its font, for measuring and baseline placement.
pub struct Text {
    node: Node,
    pub font: Font,
    letter_space: i32,
    text: String,
}

impl Text {
    pub fn new(parent: &mut Node, font: Font, color: u32) -> Text {
        let mut l = Label::new();
        l.remove_style_all();
        l.set_style_text_font(font, MAIN);
        l.set_style_text_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
        // lv_label starts with the text "Text"; start empty to match `text`.
        l.set_text(c"");
        let mut node = Node(Label::leak(l));
        node.0.set_parent(parent.wdg());
        Text { node, font, letter_space: 0, text: String::new() }
    }

    fn label(&mut self) -> &mut Label<Wdg> {
        self.node.0.downcast_mut::<Label<Wdg>>().expect("Text is a label")
    }

    pub fn set_text(&mut self, text: &str) {
        if self.text == text {
            return;
        }
        let c = CString::new(text).expect("no NUL in UI text");
        self.label().set_text(c.as_c_str());
        self.text = text.to_owned();
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn set_color(&mut self, color: u32) {
        self.node.0.set_style_text_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
    }
    pub fn set_letter_space(&mut self, px: i32) {
        self.letter_space = px;
        self.node.0.set_style_text_letter_space(px, MAIN);
    }
    pub fn width(&self) -> i32 {
        text_width(self.font, &self.text, self.letter_space)
    }
    /// Place the label so its baseline is at `baseline_y` and its left edge at `x`.
    pub fn place_baseline(&mut self, x: i32, baseline_y: i32) {
        let a = ascent(self.font);
        self.node.set_pos(x, baseline_y - a);
    }
    pub fn node(&mut self) -> &mut Node {
        &mut self.node
    }
}

/// Stroked polylines drawn with LVGL `lv_line` widgets (integer coordinates,
/// integer width). Pieces are reused between frames; extra lines are hidden.
pub struct Stroke {
    parent: Node,
    lines: Vec<(Node, Box<[sys::lv_point_precise_t]>)>,
    width: i32,
    color: u32,
}

impl Stroke {
    pub fn new(parent: &mut Node, width: i32, color: u32) -> Stroke {
        let (w, h) = (crate::theme::W, crate::theme::H);
        Stroke { parent: Node::container(parent, 0, 0, w, h), lines: Vec::new(), width, color }
    }

    pub fn node(&mut self) -> &mut Node {
        &mut self.parent
    }

    pub fn set_color(&mut self, color: u32) {
        self.color = color;
        for (n, _) in &mut self.lines {
            n.0.set_style_line_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
        }
    }

    /// Show these pieces (points in the container's coordinates).
    pub fn set(&mut self, pieces: &[Vec<Pt>]) {
        while self.lines.len() < pieces.len() {
            let mut l = Line::new();
            l.remove_style_all();
            l.set_style_line_width(self.width, MAIN);
            l.set_style_line_color(lv_color_hex(crate::theme::color::resolve(self.color)), MAIN);
            l.set_style_line_rounded(true, MAIN);
            let mut n = Node(Line::leak(l));
            n.0.set_parent(self.parent.wdg());
            self.lines.push((n, Box::new([])));
        }
        for (i, (node, buf)) in self.lines.iter_mut().enumerate() {
            match pieces.get(i) {
                Some(piece) if piece.len() >= 2 => {
                    let new: Box<[sys::lv_point_precise_t]> = piece
                        .iter()
                        .map(|p| sys::lv_point_precise_t { x: p.x.round() as _, y: p.y.round() as _ })
                        .collect();
                    let line = node.0.downcast_mut::<Line<Wdg>>().expect("Stroke holds lines");
                    // LVGL keeps the pointer: set the new buffer first, then
                    // drop the old one (it is no longer referenced).
                    line.set_points(&new[0], new.len() as u32);
                    *buf = new;
                    node.set_hidden(false);
                }
                _ => node.set_hidden(true),
            }
        }
    }
}

/// Anti-aliased vector drawing ([`crate::raster`]) shown in an LVGL canvas.
/// The raster's pixel buffer *is* the canvas buffer (ARGB8888), so drawing
/// needs no copy; it is never resized, so the pointer LVGL holds stays valid.
pub struct VCanvas {
    node: Node,
    raster: Raster,
}

impl VCanvas {
    pub fn new(parent: &mut Node, x: i32, y: i32, w: u32, h: u32) -> VCanvas {
        let mut raster = Raster::new(w as usize, h as usize);
        let mut c = Canvas::new();
        c.remove_style_all();
        c.set_buffer(raster.px.to_void_mut(), w as i32, h as i32, sys::lv_color_format_t_LV_COLOR_FORMAT_ARGB8888);
        let mut node = Node(Canvas::leak(c));
        node.0.set_parent(parent.wdg());
        node.set_pos(x, y);
        VCanvas { node, raster }
    }

    pub fn node(&mut self) -> &mut Node {
        &mut self.node
    }
    pub fn width(&self) -> u32 {
        self.raster.w as u32
    }
    pub fn clear(&mut self) {
        self.raster.clear();
    }
    pub fn stroke(&mut self, pieces: &[Vec<Pt>], width: f32, color: u32, opa: f32) {
        self.raster.stroke(pieces, width, crate::theme::color::resolve(color), opa);
    }
    pub fn fill(&mut self, poly: &[Pt], color: u32, opa: f32) {
        self.raster.fill(poly, crate::theme::color::resolve(color), opa);
    }
    pub fn circle(&mut self, c: Pt, r: f32, fill: u32, stroke: u32, width: f32) {
        use crate::theme::color::resolve;
        self.raster.circle(c, r, resolve(fill), resolve(stroke), width);
    }
    /// Replace the contents with an image (B, G, R, A, straight alpha),
    /// centred and scaled by `s`. Images are not theme-resolved.
    pub fn image(&mut self, w: usize, h: usize, bgra: &[u8], s: f32, opa: f32) {
        self.raster.image(w, h, bgra, s, opa);
    }
    /// Mark the canvas dirty after drawing.
    pub fn commit(&mut self) {
        self.node.0.invalidate();
    }
}

/// Delete every widget on the active screen, so the UI can be built again
/// (theme switch). The caller drops all of its handles right after and never
/// uses them again.
pub fn clear_screen() {
    // SAFETY: LVGL thread; the active screen exists after lv_init. Deleting
    // its children leaves our Wdg handles dangling, which the caller drops
    // unused; the pixel buffers they pointed to are freed only after this.
    unsafe { sys::lv_obj_clean(sys::lv_screen_active()) }
}

/// Render all invalidated areas now (used by the headless renderer).
pub fn refresh_now() {
    // SAFETY: NULL means "all displays"; called from the LVGL thread.
    unsafe { sys::lv_refr_now(core::ptr::null_mut()) }
}

/// Round every invalidated area to start on an even and end on an odd
/// coordinate (CO5300/SH8601 need 2-pixel aligned windows; Waveshare BSP
/// `rounder_event_cb`).
pub fn add_even_rounder(display: &mut lv_bevy_ecs::display::Display) {
    unsafe extern "C" fn rounder(e: *mut sys::lv_event_t) {
        // SAFETY: LVGL passes the area being invalidated as the event parameter.
        let area = unsafe { sys::lv_event_get_param(e) }.cast::<sys::lv_area_t>();
        // SAFETY: non-null for LV_EVENT_INVALIDATE_AREA; we only adjust its fields.
        if let Some(a) = unsafe { area.as_mut() } {
            a.x1 &= !1;
            a.y1 &= !1;
            a.x2 |= 1;
            a.y2 |= 1;
        }
    }
    // SAFETY: valid display; the callback is a plain function with no user data.
    unsafe {
        sys::lv_display_add_event_cb(display.raw_mut(), Some(rounder), sys::lv_event_code_t_LV_EVENT_INVALIDATE_AREA, core::ptr::null_mut());
    }
}
