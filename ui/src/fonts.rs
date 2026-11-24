//! Inter (OFL-1.1) with tabular digits frozen in (`tools/prepare-fonts.sh`),
//! rendered at runtime by LVGL's tiny_ttf at the spec sizes x 1.53.

use crate::lvx::{ttf, Font};
use crate::theme::{font, px};

static REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular-tnum.ttf");
static MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-Medium-tnum.ttf");

#[derive(Clone, Copy)]
pub struct Fonts {
    /// 56 -> 86 px, big numbers (clock, target weight).
    pub big: Font,
    /// 18 -> 28 px, units next to big numbers.
    pub unit: Font,
    /// 20 -> 31 px medium, bean name.
    pub name: Font,
    /// 12 -> 18 px, body and hints.
    pub body: Font,
    /// 13 -> 20 px, done-screen details.
    pub body13: Font,
    /// 13 -> 20 px medium ("Join PULL-setup").
    pub body13_medium: Font,
    /// 11 -> 17 px, small caps labels.
    pub small: Font,
    /// 14 -> 21 px, logo word "PULL".
    pub logo: Font,
    /// 17 -> 26 px medium, cleaning done ("Backflush done").
    pub title: Font,
}

impl Fonts {
    /// Loaded once per thread (LVGL's thread) and reused when the UI is
    /// built again for a theme switch.
    pub fn load() -> Fonts {
        thread_local!(static FONTS: std::cell::OnceCell<Fonts> = const { std::cell::OnceCell::new() });
        FONTS.with(|f| *f.get_or_init(Fonts::create))
    }

    fn create() -> Fonts {
        Fonts {
            big: ttf(REGULAR, px(font::BIG)),
            unit: ttf(REGULAR, px(font::UNIT)),
            name: ttf(MEDIUM, px(font::NAME)),
            body: ttf(REGULAR, px(font::BODY)),
            body13: ttf(REGULAR, px(font::BODY13)),
            body13_medium: ttf(MEDIUM, px(font::BODY13)),
            small: ttf(REGULAR, px(font::SMALL_CAPS)),
            logo: ttf(REGULAR, px(font::LOGO)),
            title: ttf(MEDIUM, px(font::TITLE)),
        }
    }
}
