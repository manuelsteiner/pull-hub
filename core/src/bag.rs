//! Bag images for the ready screen: a cutout of the bean's bag (transparent
//! background) that shows in the target weight's slot and then turns into the
//! grams (design spec, "the bag while choosing").
//!
//! The server sends a PNG already fitted to [`MAX_W`] x [`MAX_H`]
//! (`GET /hub/beans/{id}/image`); larger images are scaled down here anyway,
//! so a misconfigured server cannot exhaust memory. Pixels are kept in LVGL's
//! ARGB8888 layout (B, G, R, A, straight alpha), like `ui::raster`.

use std::fmt;
use std::io::Cursor;

/// The slot between the origin line and the page dots (display px).
pub const MAX_W: u32 = 132;
pub const MAX_H: u32 = 112;
/// Larger PNGs are refused before decoding (the server sends ~10-30 KB).
pub const MAX_PNG_BYTES: usize = 256 * 1024;
/// Decoded size limit before fitting (a 1024 x 1024 RGBA photo).
const MAX_DECODED_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct BagImage {
    pub w: u16,
    pub h: u16,
    /// B, G, R, A per pixel, straight alpha.
    pub bgra: Vec<u8>,
}

impl fmt::Debug for BagImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BagImage({}x{})", self.w, self.h)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BagError {
    TooBig(usize),
    Png(String),
    Empty,
}

impl fmt::Display for BagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BagError::TooBig(n) => write!(f, "image too big ({n} bytes)"),
            BagError::Png(e) => write!(f, "PNG: {e}"),
            BagError::Empty => write!(f, "image has no pixels"),
        }
    }
}

/// Decode a PNG and fit it into [`MAX_W`] x [`MAX_H`].
pub fn decode_png(data: &[u8]) -> Result<BagImage, BagError> {
    if data.len() > MAX_PNG_BYTES {
        return Err(BagError::TooBig(data.len()));
    }
    let png_err = |e: png::DecodingError| BagError::Png(e.to_string());
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: MAX_DECODED_BYTES });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(png_err)?;
    let size = reader.output_buffer_size().ok_or(BagError::TooBig(usize::MAX))?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(png_err)?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 {
        return Err(BagError::Empty);
    }
    let channels = info.color_type.samples();
    let mut bgra = Vec::with_capacity(w * h * 4);
    for p in buf[..info.buffer_size()].chunks_exact(channels) {
        let (r, g, b, a) = match *p {
            [v] => (v, v, v, 255),
            [v, a] => (v, v, v, a),
            [r, g, b] => (r, g, b, 255),
            [r, g, b, a] => (r, g, b, a),
            _ => return Err(BagError::Png("unexpected channel count".into())),
        };
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    Ok(fit(w, h, &bgra))
}

/// Scale down (never up) to fit the slot, averaging with alpha weights so
/// transparent pixels do not darken the edges.
fn fit(w: usize, h: usize, bgra: &[u8]) -> BagImage {
    let s = (MAX_W as f32 / w as f32).min(MAX_H as f32 / h as f32).min(1.0);
    let (nw, nh) = (((w as f32 * s).round() as usize).max(1), ((h as f32 * s).round() as usize).max(1));
    if (nw, nh) == (w, h) {
        return BagImage { w: w as u16, h: h as u16, bgra: bgra.to_vec() };
    }
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let (mut c, mut a, mut n) = ([0u32; 3], 0u32, 0u32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let p = &bgra[(sy * w + sx) * 4..][..4];
                    let pa = p[3] as u32;
                    for k in 0..3 {
                        c[k] += p[k] as u32 * pa;
                    }
                    a += pa;
                    n += 1;
                }
            }
            let ch = |v: u32| v.checked_div(a).unwrap_or(0) as u8;
            out.extend_from_slice(&[ch(c[0]), ch(c[1]), ch(c[2]), (a / n) as u8]);
        }
    }
    BagImage { w: nw as u16, h: nh as u16, bgra: out }
}

/// File name for a cached bag PNG: the bean id and a hash of the server's
/// image reference (which changes with every upload). `None` for ids that
/// are not plain `[a-z0-9]` (PocketBase ids always are).
pub fn cache_name(bean_id: &str, image_ref: &str) -> Option<String> {
    let ok = !bean_id.is_empty() && bean_id.len() <= 32 && bean_id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    // FNV-1a: stable across builds, unlike std's hasher.
    let hash = image_ref.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    ok.then(|| format!("{bean_id}-{hash:08x}.png"))
}

/// The bean id of a cache file name from [`cache_name`].
pub fn cache_bean(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".png")?;
    let (id, hash) = stem.rsplit_once('-')?;
    (hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, color: png::ColorType, px: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(color);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(px).unwrap();
        out
    }

    #[test]
    fn rgba_becomes_bgra() {
        let img = decode_png(&png(2, 1, png::ColorType::Rgba, &[10, 20, 30, 255, 1, 2, 3, 0])).unwrap();
        assert_eq!((img.w, img.h), (2, 1));
        assert_eq!(img.bgra, vec![30, 20, 10, 255, 3, 2, 1, 0]);
    }

    #[test]
    fn rgb_and_gray_are_opaque() {
        let img = decode_png(&png(1, 1, png::ColorType::Rgb, &[10, 20, 30])).unwrap();
        assert_eq!(img.bgra, vec![30, 20, 10, 255]);
        let img = decode_png(&png(1, 1, png::ColorType::Grayscale, &[77])).unwrap();
        assert_eq!(img.bgra, vec![77, 77, 77, 255]);
    }

    #[test]
    fn large_images_are_fitted_into_the_slot() {
        // 400 x 200: limited by width -> 132 x 66.
        let px: Vec<u8> = (0..400 * 200).flat_map(|_| [200, 100, 50, 255]).collect();
        let img = decode_png(&png(400, 200, png::ColorType::Rgba, &px)).unwrap();
        assert_eq!((img.w, img.h), (132, 66));
        assert_eq!(&img.bgra[..4], &[50, 100, 200, 255]);
        // 100 x 300: limited by height -> 37 x 112.
        let px: Vec<u8> = (0..100 * 300).flat_map(|_| [0, 0, 0, 255]).collect();
        let img = decode_png(&png(100, 300, png::ColorType::Rgba, &px)).unwrap();
        assert_eq!((img.w, img.h), (37, 112));
    }

    #[test]
    fn transparent_pixels_do_not_darken_edges() {
        // Half white opaque, half black transparent, squeezed into one pixel column.
        let mut px = Vec::new();
        for y in 0..224 {
            for x in 0..2 {
                let _ = y;
                px.extend_from_slice(if x == 0 { &[255, 255, 255, 255] } else { &[0, 0, 0, 0] });
            }
        }
        let img = decode_png(&png(2, 224, png::ColorType::Rgba, &px)).unwrap();
        assert_eq!((img.w, img.h), (1, 112));
        assert_eq!(&img.bgra[..4], &[255, 255, 255, 127]);
    }

    #[test]
    fn garbage_and_oversized_input_are_errors() {
        assert!(matches!(decode_png(b"not a png"), Err(BagError::Png(_))));
        assert_eq!(decode_png(&vec![0; MAX_PNG_BYTES + 1]), Err(BagError::TooBig(MAX_PNG_BYTES + 1)));
    }

    #[test]
    fn cache_names() {
        let n = cache_name("6hs7e8k0natkal8", "forever_cut_x1.png").unwrap();
        assert!(n.starts_with("6hs7e8k0natkal8-") && n.ends_with(".png") && n.len() == 15 + 1 + 8 + 4);
        assert_ne!(Some(n.clone()), cache_name("6hs7e8k0natkal8", "forever_cut_x2.png"));
        assert_eq!(cache_bean(&n), Some("6hs7e8k0natkal8"));
        assert_eq!(cache_name("../etc", "x"), None);
        assert_eq!(cache_bean("queue.bin"), None);
    }
}
