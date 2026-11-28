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
///
/// The screens set these every frame. LVGL redraws an object's whole area on
/// every style change, even to the same value, so the per-frame properties
/// are cached here and only sent when they change (a full-screen node set to
/// the same opacity would otherwise redraw the screen at every frame).
/// (The cache is boxed: screens hold hundreds of nodes by value, and the UI
/// is built on the UI thread's stack.)
pub struct Node(Wdg, Box<Cache>);

/// The last values sent to LVGL (`None` = not set through this node yet).
#[derive(Default)]
struct Cache {
    pos: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
    opa: Option<u8>,
    hidden: Option<bool>,
    translate: Option<(i32, i32)>,
    scale: Option<i32>,
    radius: Option<i32>,
    bg: Option<(u32, u8)>,
    border: Option<(i32, u32)>,
}

impl Node {
    fn wrap(w: Wdg) -> Node {
        Node(w, Box::default())
    }

    fn wdg(&mut self) -> &mut Wdg {
        &mut self.0
    }

    /// A plain container (no styles, not scrollable, not clickable).
    pub fn container(parent: &mut Node, x: i32, y: i32, w: i32, h: i32) -> Node {
        let mut o = Widget::new();
        o.remove_style_all();
        let mut n = Node::wrap(Widget::leak(o));
        n.0.set_parent(parent.wdg());
        n.0.remove_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_SCROLLABLE | sys::lv_obj_flag_t_LV_OBJ_FLAG_CLICKABLE);
        n.set_pos(x, y);
        n.set_size(w, h);
        n
    }

    /// The active screen, black.
    pub fn screen() -> Node {
        let mut s = lv_bevy_ecs::functions::lv_screen_active().expect("no active screen");
        s.remove_style_all();
        s.set_style_bg_color(lv_color_hex(crate::theme::color::resolve(crate::theme::color::BG)), MAIN);
        s.set_style_bg_opa(255, MAIN);
        s.remove_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_SCROLLABLE);
        Node::wrap(s)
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
        if self.1.pos.replace((x, y)) != Some((x, y)) {
            self.0.set_pos(x, y);
        }
    }
    pub fn set_size(&mut self, w: i32, h: i32) {
        if self.1.size.replace((w, h)) != Some((w, h)) {
            self.0.set_size(w, h);
        }
    }
    pub fn set_radius(&mut self, r: i32) {
        if self.1.radius.replace(r) != Some(r) {
            self.0.set_style_radius(r, MAIN);
        }
    }
    pub fn set_bg(&mut self, color: u32, opa: f32) {
        let v = (crate::theme::color::resolve(color), opa8(opa));
        if self.1.bg.replace(v) != Some(v) {
            self.0.set_style_bg_color(lv_color_hex(v.0), MAIN);
            self.0.set_style_bg_opa(v.1, MAIN);
        }
    }
    pub fn set_border(&mut self, width: i32, color: u32) {
        let v = (width, crate::theme::color::resolve(color));
        if self.1.border.replace(v) != Some(v) {
            self.0.set_style_border_width(v.0, MAIN);
            self.0.set_style_border_color(lv_color_hex(v.1), MAIN);
            self.0.set_style_border_opa(255, MAIN);
        }
    }
    /// Opacity 0..=1 for the object and its children.
    pub fn set_opa(&mut self, opa: f32) {
        let v = opa8(opa);
        if self.1.opa.replace(v) != Some(v) {
            self.0.set_style_opa(v, MAIN);
        }
    }
    pub fn set_hidden(&mut self, hidden: bool) {
        if self.1.hidden.replace(hidden) == Some(hidden) {
            return;
        }
        if hidden {
            self.0.add_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
        } else {
            self.0.remove_flag(sys::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
        }
    }
    pub fn set_translate(&mut self, x: f32, y: f32) {
        let v = (x.round() as i32, y.round() as i32);
        if self.1.translate.replace(v) != Some(v) {
            self.0.set_style_translate_x(v.0, MAIN);
            self.0.set_style_translate_y(v.1, MAIN);
        }
    }
    /// Uniform scale around the pivot (1.0 = no scale). Rendered through a layer.
    pub fn set_scale(&mut self, s: f32) {
        let v = (s * 256.0).round() as i32;
        if self.1.scale.replace(v) != Some(v) {
            self.0.set_style_transform_scale_x(v, MAIN);
            self.0.set_style_transform_scale_y(v, MAIN);
        }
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
    /// Last colour set (resolved), to skip unchanged updates.
    color: Option<u32>,
    /// Pixel width of `text`, measured when the text or spacing changes.
    width: i32,
}

impl Text {
    pub fn new(parent: &mut Node, font: Font, color: u32) -> Text {
        let mut l = Label::new();
        l.remove_style_all();
        l.set_style_text_font(font, MAIN);
        l.set_style_text_color(lv_color_hex(crate::theme::color::resolve(color)), MAIN);
        // lv_label starts with the text "Text"; start empty to match `text`.
        l.set_text(c"");
        let mut node = Node::wrap(Label::leak(l));
        node.0.set_parent(parent.wdg());
        Text { node, font, letter_space: 0, text: String::new(), color: Some(crate::theme::color::resolve(color)), width: 0 }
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
        self.width = text_width(self.font, &self.text, self.letter_space);
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn set_color(&mut self, color: u32) {
        let c = crate::theme::color::resolve(color);
        if self.color.replace(c) != Some(c) {
            self.node.0.set_style_text_color(lv_color_hex(c), MAIN);
        }
    }
    pub fn set_letter_space(&mut self, px: i32) {
        if self.letter_space != px {
            self.letter_space = px;
            self.node.0.set_style_text_letter_space(px, MAIN);
            self.width = text_width(self.font, &self.text, px);
        }
    }
    pub fn width(&self) -> i32 {
        self.width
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
            let mut n = Node::wrap(Line::leak(l));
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
        let mut node = Node::wrap(Canvas::leak(c));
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
            use std::sync::atomic::Ordering;
            let log = &crate::platform::LOG_INVALIDATED;
            if log.load(Ordering::Relaxed) > 0 {
                log.fetch_sub(1, Ordering::Relaxed);
                log::info!("invalidated x {}..{} y {}..{}", a.x1, a.x2, a.y1, a.y2);
            }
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

/// LVGL's RGB565 pixels as plain `u16`s (no per-pixel conversion: going
/// through `embedded_graphics::Rgb565` unpacks and repacks every channel).
pub fn rgb565_words(px: &[lv_bevy_ecs::support::LvRgb565]) -> &[u16] {
    const _: () = assert!(
        std::mem::size_of::<lv_bevy_ecs::support::LvRgb565>() == 2 && std::mem::align_of::<lv_bevy_ecs::support::LvRgb565>() == 2
    );
    // SAFETY: LvRgb565 is a struct with a single u16 field (checked above: same
    // size and alignment as u16) and no invalid bit patterns, so the slice can
    // be viewed as u16s of the same length for the same lifetime.
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast::<u16>(), px.len()) }
}

/// `flush(area, pixels, last area of the frame)`.
type FlushFn = Box<dyn FnMut(crate::platform::Rect, &[u16], bool)>;

/// What the two-buffer flush callback needs (LVGL user data of the display).
struct DoubleFlush {
    swap: bool,
    flush: FlushFn,
}

struct StagedFlush {
    swap: bool,
    dma: [&'static mut [u16]; 2],
    next: usize,
    flush: FlushFn,
}

/// Let LVGL render large areas (up to `render.len()` pixels, e.g. the whole
/// screen in one pass) into `render` (may be in PSRAM, which the panel's DMA
/// cannot read), then copy them in pieces into the two small DMA buffers
/// (byte-swapped if `swap`) and hand each piece to `flush(area, pixels,
/// last)`. `flush` may return before a piece is sent but must not return
/// before the *previous* piece is sent, so the buffer copied into next is free.
/// Fewer, larger render passes: LVGL walks the screen once per area instead
/// of once per small strip. Call once per display.
pub fn register_staged(
    display: &mut lv_bevy_ecs::display::Display,
    render: &'static mut [u16],
    dma: (&'static mut [u16], &'static mut [u16]),
    swap: bool,
    flush: impl FnMut(crate::platform::Rect, &[u16], bool) + 'static,
) {
    unsafe extern "C" fn flush_cb(disp: *mut sys::lv_display_t, area: *const sys::lv_area_t, px: *mut u8) {
        // SAFETY: the user data was set below to a leaked StagedFlush and is
        // only used on the UI thread, from this callback.
        let st = unsafe { &mut *sys::lv_display_get_user_data(disp).cast::<StagedFlush>() };
        // SAFETY: LVGL passes the area being flushed; it is valid for this call.
        let a = unsafe { &*area };
        let (w, h) = ((a.x2 - a.x1 + 1) as usize, (a.y2 - a.y1 + 1) as usize);
        // SAFETY: `px` is the start of the render buffer (u16-aligned, at
        // least w*h pixels), which LVGL leaves alone until flush_ready below.
        let pixels = unsafe { std::slice::from_raw_parts(px.cast::<u16>(), w * h) };
        // SAFETY: valid display pointer for this call.
        let last = unsafe { sys::lv_display_flush_is_last(disp) };
        // An even number of rows per piece: the panel takes only areas that
        // start on an even row (the rounder keeps LVGL's areas even, the
        // pieces must stay so). Odd pieces drew lines across narrow areas
        // such as the bag image while beans slid (2026-11-28).
        let rows = ((st.dma[0].len().min(st.dma[1].len()) / w) & !1).max(2);
        let mut y = 0;
        while y < h {
            let n = rows.min(h - y);
            let buf = &mut st.dma[st.next];
            st.next ^= 1;
            let src = &pixels[y * w..(y + n) * w];
            let dst = &mut buf[..n * w];
            if st.swap {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = s.swap_bytes();
                }
            } else {
                dst.copy_from_slice(src);
            }
            let r = crate::platform::Rect { x: a.x1, y: a.y1 + y as i32, w: w as u32, h: n as u32 };
            (st.flush)(r, dst, last && y + n == h);
            y += n;
        }
        // The pieces are copies: LVGL may render the next area right away.
        // SAFETY: valid display pointer.
        unsafe { sys::lv_display_flush_ready(disp) };
    }
    let bytes = (render.len() * 2) as u32;
    let state = Box::into_raw(Box::new(StagedFlush { swap, dma: [dma.0, dma.1], next: 0, flush: Box::new(flush) }));
    // SAFETY: the render buffer is 'static and exclusively LVGL's from here
    // on; the leaked state lives as long as the display (never deleted).
    unsafe {
        let d = display.raw_mut();
        sys::lv_display_set_buffers(d, render.as_mut_ptr().cast(), std::ptr::null_mut(), bytes, sys::lv_display_render_mode_t_LV_DISPLAY_RENDER_MODE_PARTIAL);
        sys::lv_display_set_flush_cb(d, Some(flush_cb));
        sys::lv_display_set_user_data(d, state.cast());
    }
}

/// Let LVGL render straight into two caller-owned buffers (partial mode).
/// `flush(area, pixels, last)` gets the rendered pixels (byte-swapped in
/// place if `swap`) and may return before they are sent, as long as it does
/// not return before the *previous* flush's pixels are sent: LVGL renders the
/// next area into the other buffer meanwhile. Call once per display.
pub fn register_double_buffered(
    display: &mut lv_bevy_ecs::display::Display,
    a: &'static mut [u16],
    b: &'static mut [u16],
    swap: bool,
    flush: impl FnMut(crate::platform::Rect, &[u16], bool) + 'static,
) {
    unsafe extern "C" fn flush_cb(disp: *mut sys::lv_display_t, area: *const sys::lv_area_t, px: *mut u8) {
        // SAFETY: the user data was set below to a leaked DoubleFlush and is
        // only used on the UI thread, from this callback.
        let st = unsafe { &mut *sys::lv_display_get_user_data(disp).cast::<DoubleFlush>() };
        // SAFETY: LVGL passes the area being flushed; it is valid for this call.
        let a = unsafe { &*area };
        let (w, h) = ((a.x2 - a.x1 + 1) as usize, (a.y2 - a.y1 + 1) as usize);
        // SAFETY: `px` is the start of one of our two buffers (u16-aligned,
        // allocated for at least the tallest area), holding w*h rendered
        // pixels that nothing else touches until flush_ready below.
        let pixels = unsafe { std::slice::from_raw_parts_mut(px.cast::<u16>(), w * h) };
        if st.swap {
            for v in pixels.iter_mut() {
                *v = v.swap_bytes();
            }
        }
        // SAFETY: valid display pointer for this call.
        let last = unsafe { sys::lv_display_flush_is_last(disp) };
        (st.flush)(crate::platform::Rect { x: a.x1, y: a.y1, w: w as u32, h: h as u32 }, pixels, last);
        // SAFETY: valid display pointer; see the contract above.
        unsafe { sys::lv_display_flush_ready(disp) };
    }
    let bytes = (a.len().min(b.len()) * 2) as u32;
    let state = Box::into_raw(Box::new(DoubleFlush { swap, flush: Box::new(flush) }));
    // SAFETY: both buffers are 'static and exclusively LVGL's from here on;
    // the leaked state lives as long as the display (never deleted).
    unsafe {
        let d = display.raw_mut();
        sys::lv_display_set_buffers(d, a.as_mut_ptr().cast(), b.as_mut_ptr().cast(), bytes, sys::lv_display_render_mode_t_LV_DISPLAY_RENDER_MODE_PARTIAL);
        sys::lv_display_set_flush_cb(d, Some(flush_cb));
        sys::lv_display_set_user_data(d, state.cast());
    }
}
