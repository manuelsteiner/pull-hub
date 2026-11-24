//! Design tokens from `design/pull-design-spec.md`.

/// Real display size.
pub const W: i32 = 368;
pub const H: i32 = 448;

/// Prototype px -> display px (spec: "Scale factor: 1.53").
pub const SCALE: f32 = 1.53;

/// Scale a prototype length and round, as the spec says.
pub fn px(v: f32) -> i32 {
    (v * SCALE).round() as i32
}

/// Scale without rounding (for geometry that stays in f32).
pub fn pxf(v: f32) -> f32 {
    v * SCALE
}

pub mod color {
    pub const BG: u32 = 0x000000;
    pub const TEXT: u32 = 0xF2EEE7;
    pub const MUTED: u32 = 0x8C877F;
    pub const DIM: u32 = 0x5F5C57;
    pub const TRACK: u32 = 0x1F1E1D;
    pub const HAIRLINE: u32 = 0x2E2D2B;
    pub const CREMA: u32 = 0xC9A97A;
    pub const GREEN: u32 = 0xA9C9A4;
    pub const AMBER: u32 = 0xE3A65B;
    /// Paddle chamfer line (paddle drawing spec).
    pub const CHAMFER: u32 = 0x5A5752;
    /// Inactive page dot (prototype `.dt`).
    pub const DOT: u32 = 0x3A3936;
    /// System center tiles and list lines (spec "System center").
    pub const TILE_FILL: u32 = 0x141413;
    pub const TILE_BORDER: u32 = 0x2A2927;
    pub const ROW_LINE: u32 = 0x1A1918;
    /// Border of the green "shots synced" pill.
    pub const TOAST_LINE: u32 = 0x2E3A2C;

    /// The screens name colours by these (dark) values; `resolve` turns them
    /// into the current theme's. Light: the same roles on warm paper (spec
    /// "Light palette"), accents darkened to read on it.
    const LIGHT: [(u32, u32); 15] = [
        (BG, 0xF4F1EA),
        (TEXT, 0x1C1A17),
        (MUTED, 0x6B665E),
        (DIM, 0x8F897F),
        (TRACK, 0xE6E1D7),
        (HAIRLINE, 0xD9D3C8),
        (CREMA, 0x9C7440),
        (GREEN, 0x4C7547),
        (AMBER, 0xA85F16),
        (CHAMFER, 0xA39D93),
        (DOT, 0xD2CCC1),
        (TILE_FILL, 0xFFFDF8),
        (TILE_BORDER, 0xE3DDD2),
        (ROW_LINE, 0xECE7DE),
        (TOAST_LINE, 0xC9D8C5),
    ];

    static LIGHT_ON: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

    pub fn set_theme(t: pull_core::ui::Theme) {
        LIGHT_ON.store(t == pull_core::ui::Theme::Light, core::sync::atomic::Ordering::Relaxed);
    }

    pub fn theme() -> pull_core::ui::Theme {
        if LIGHT_ON.load(core::sync::atomic::Ordering::Relaxed) {
            pull_core::ui::Theme::Light
        } else {
            pull_core::ui::Theme::Dark
        }
    }

    /// A palette colour in the current theme (other colours pass through).
    pub fn resolve(c: u32) -> u32 {
        if !LIGHT_ON.load(core::sync::atomic::Ordering::Relaxed) {
            return c;
        }
        LIGHT.iter().find(|(d, _)| *d == c).map_or(c, |(_, l)| *l)
    }

    /// Linear mix of two palette colors in the current theme, `t` = 0 -> `a`,
    /// 1 -> `b` (CSS color transition).
    pub fn mix(a: u32, b: u32, t: f32) -> u32 {
        let (a, b) = (resolve(a), resolve(b));
        let t = t.clamp(0.0, 1.0);
        let ch = |s: u32| {
            let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
            ((x + (y - x) * t).round() as u32) << s
        };
        ch(16) | ch(8) | ch(0)
    }
}

/// Font sizes in prototype px (spec "Typography"); scaled when loaded.
pub mod font {
    pub const BIG: f32 = 56.0;
    pub const UNIT: f32 = 18.0;
    pub const NAME: f32 = 20.0;
    pub const BODY: f32 = 12.0;
    pub const BODY13: f32 = 13.0;
    pub const SMALL_CAPS: f32 = 11.0;
    pub const LOGO: f32 = 14.0;
    pub const TITLE: f32 = 17.0;
}

/// The SVG paths from the spec and the prototype, in their own viewBox units.
pub mod paths {
    /// Drop outline, 64 x 72 viewBox.
    pub const DROP: &str = "M32 6 C32 6 14 30 14 44 a18 18 0 0 0 36 0 C50 30 32 6 32 6 Z";
    /// Inner crema curve of the drop.
    pub const CREMA: &str = "M24 46 a8 8 0 0 0 8 8";
    /// Check mark, 16 x 16 viewBox.
    pub const CHECK: &str = "M3 8.5 L6.5 12 L13 4.5";

    /// Paddle drawing, 90 x 80 viewBox, pivot (45, 16).
    pub const PADDLE_ARC: &str = "M23.2 49.1 A38 38 0 0 0 66.8 49.1";
    /// `<rect x=33 y=5 width=24 height=15 rx=3>` as a path.
    pub const PADDLE_CAP: &str =
        "M36 5 H54 A3 3 0 0 1 57 8 V17 A3 3 0 0 1 54 20 H36 A3 3 0 0 1 33 17 V8 A3 3 0 0 1 36 5 Z";
    pub const PADDLE_RIBS: [&str; 4] = ["M38.5 8 V17", "M42.5 8 V17", "M47.5 8 V17", "M51.5 8 V17"];
    pub const PADDLE_WEDGE: &str = "M41 11 L49 11 L54.4 43.6 Q55 47 52 47 L38 47 Q35 47 35.6 43.6 Z";
    pub const PADDLE_CHAMFER: &str = "M37 40 L53 40";
    pub const PADDLE_PIVOT: (f32, f32) = (45.0, 16.0);
    pub const PADDLE_SCREW_R: f32 = 2.2;
}
