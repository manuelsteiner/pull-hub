//! Small line icons from the prototype's inline SVGs, drawn with the
//! rasterizer into a canvas. Each is created once and kept (LVGL holds a
//! pointer to its pixels).

use crate::lvx::{Node, VCanvas};
use crate::path::{Affine, Path, Pt};
use crate::theme::{color, paths, pxf};
use pull_core::ui::Power;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconKind {
    /// Breathing crema drop, 10 x 12.
    Drop,
    /// Mini paddle, 16 x 16, rotates (see [`Icon::draw_mini`]).
    MiniPaddle,
    /// Low battery (amber level), 18 x 10.
    Battery,
    /// The system center's battery line, 22 x 12: a grey outline with the
    /// level as a grey bar (amber when low), a green bolt instead while
    /// charging (see [`Icon::draw_battery`]).
    BatteryLevel,
    /// Green check, 14 x 14 ("Updated to x.y.z").
    Check,
    /// Setup tile, 24 x 24.
    Wifi,
    /// Info tile, 24 x 24.
    Info,
    /// Clean tile (group head with water), 24 x 24.
    Clean,
    /// List row chevron, dim, 8 x 12.
    Chevron,
    /// Brightness slider: small sun, muted.
    SunLow,
    /// Appearance button, 16 x 16: moon (Dark), sun (Light), half circle (Auto).
    ThemeDark,
    ThemeLight,
    ThemeAuto,
    /// Update ready (green arrow into a tray), 12 x 12.
    Download,
    /// Status row problem icons (amber).
    ProblemStopper,
    ProblemScale,
    ProblemServer,
    /// Volume slider: small speaker with one wave, muted.
    SpeakerLow,
    /// Mute button, 16 x 16: speaker with two waves (sound on) or crossed out (muted).
    Speaker,
    SpeakerMuted,
    /// Power symbol on the power-off slider's knob, 20 x 20, dark on the light knob.
    Power,
    /// Machine tile: the Micra from the front (rounded body, group with handle, a cup and its stream), 24 x 24.
    Machine,
    /// Status row: the Micra's tank is empty (amber), 12 x 14.
    ProblemWater,
    /// Status row: the Micra heating up (crema thermometer), 8 x 14.
    MachineHeating,
    /// Status row: the Micra just got to temperature (green check), 12 x 12.
    MachineReady,
    /// Status row: the Micra in standby (muted power symbol), 12 x 12.
    MachineStandby,
    /// Machine page and Clean page cards, 18 x 18 (tinted crema when on).
    CardPower,
    CardSteam,
    /// Cleaning: the Clean tile's group head with water.
    CardClean,
    CardFlush,
    CardBackflush,
    CardDetergent,
    CardPre,
    /// Settings tile: a cog, 24 x 24.
    Settings,
    /// Settings page cards, 18 x 18: appearance, sound, and Wi-Fi setup.
    CardThemeDark,
    CardThemeLight,
    CardThemeAuto,
    CardSpeaker,
    CardSpeakerMuted,
    CardWifi,
    /// Info page cards, 18 x 18: the hub (its display), the Bluetooth devices.
    CardHub,
    /// A stopwatch: the Settings page's Compare tile.
    CardTimer,
    /// The Settings page's Pull curve tile: a flow hump and the weight rising.
    CardCurve,
    CardBluetooth,
}

struct Shape {
    d: &'static str,
    stroke: Option<(u32, f32)>,
    fill: Option<u32>,
}

const fn stroke(d: &'static str, c: u32, w: f32) -> Shape {
    Shape { d, stroke: Some((c, w)), fill: None }
}
const fn fill(d: &'static str, c: u32) -> Shape {
    Shape { d, stroke: None, fill: Some(c) }
}

/// The battery line's icon (18 x 10 viewBox): body, nub and bolt.
const BATTERY_BODY: &str = "M2.75 .75 H13.25 A2 2 0 0 1 15.25 2.75 V7.25 A2 2 0 0 1 13.25 9.25 H2.75 A2 2 0 0 1 .75 7.25 V2.75 A2 2 0 0 1 2.75 .75 Z";
const BATTERY_NUB: &str = "M16.8 3.2 H17.2 A.6 .6 0 0 1 17.8 3.8 V6.2 A.6 .6 0 0 1 17.2 6.8 H16.8 A.6 .6 0 0 1 16.2 6.2 V3.8 A.6 .6 0 0 1 16.8 3.2 Z";
const BATTERY_BOLT: &str = "M8.9 2.2 L6.3 5.3 H8 L7.3 7.8 L10 4.7 H8.3 Z";

/// Mini paddle wedge (prototype `MINI`), 24 x 24 viewBox, pivot (12, 5).
const MINI_WEDGE: &str = "M10.6 3.5 L13.4 3.5 L15.6 17.2 Q15.8 18.5 14.6 18.5 L9.4 18.5 Q8.2 18.5 8.4 17.2 Z";

/// Speaker body (box and cone), 24 x 24 viewBox.
const SPEAKER: &str = "M3.5 9.5 H7 L12 5.2 V18.8 L7 14.5 H3.5 Z";

fn sun() -> Vec<Shape> {
    use color::MUTED;
    vec![
        stroke("M12 7.5 A4.5 4.5 0 1 1 12 16.5 A4.5 4.5 0 1 1 12 7.5 Z", MUTED, 2.0),
        stroke("M12 1.5 V4 M12 20 V22.5 M1.5 12 H4 M20 12 H22.5 M4.6 4.6 L6.3 6.3 M17.7 17.7 L19.4 19.4 M4.6 19.4 L6.3 17.7 M17.7 6.3 L19.4 4.6", MUTED, 2.0),
    ]
}

/// An eight-tooth cog with a hole (Settings tile).
const COG: &str = "M18.85 10.58 L21.14 10.92 L21.14 13.08 L18.85 13.42 L17.85 15.84 L19.22 17.70 L17.70 19.22 L15.84 17.85 L13.42 18.85 L13.08 21.14 L10.92 21.14 L10.58 18.85 L8.16 17.85 L6.30 19.22 L4.78 17.70 L6.15 15.84 L5.15 13.42 L2.86 13.08 L2.86 10.92 L5.15 10.58 L6.15 8.16 L4.78 6.30 L6.30 4.78 L8.16 6.15 L10.58 5.15 L10.92 2.86 L13.08 2.86 L13.42 5.15 L15.84 6.15 L17.70 4.78 L19.22 6.30 L17.85 8.16 Z";

fn theme_dark(w: f32) -> Vec<Shape> {
    vec![stroke("M19.5 14.6 A8 8 0 1 1 9.4 4.5 A6.4 6.4 0 0 0 19.5 14.6 Z", color::TEXT, w)]
}
fn theme_light(w: f32) -> Vec<Shape> {
    use color::TEXT;
    vec![
        stroke("M12 8 A4 4 0 1 1 12 16 A4 4 0 1 1 12 8 Z", TEXT, w),
        stroke("M12 2 V4.2 M12 19.8 V22 M2 12 H4.2 M19.8 12 H22 M4.9 4.9 L6.5 6.5 M17.5 17.5 L19.1 19.1 M4.9 19.1 L6.5 17.5 M17.5 6.5 L19.1 4.9", TEXT, w),
    ]
}
fn theme_auto(w: f32) -> Vec<Shape> {
    use color::TEXT;
    vec![stroke("M12 3.5 A8.5 8.5 0 1 1 12 20.5 A8.5 8.5 0 1 1 12 3.5 Z", TEXT, w), fill("M12 3.5 A8.5 8.5 0 0 1 12 20.5 Z", TEXT)]
}
fn speaker(w: f32) -> Vec<Shape> {
    use color::TEXT;
    vec![stroke(SPEAKER, TEXT, w), stroke("M15.5 9.2 A4 4 0 0 1 15.5 14.8 M18.3 6.6 A7.6 7.6 0 0 1 18.3 17.4", TEXT, w)]
}
fn speaker_muted(w: f32) -> Vec<Shape> {
    use color::TEXT;
    vec![stroke(SPEAKER, TEXT, w), stroke("M15.5 9.5 L20.5 14.5 M20.5 9.5 L15.5 14.5", TEXT, w)]
}
fn wifi() -> Vec<Shape> {
    use color::TEXT;
    vec![
        stroke("M4 9.5 A11.5 11.5 0 0 1 20 9.5", TEXT, 1.6),
        stroke("M7 12.8 A7.2 7.2 0 0 1 17 12.8", TEXT, 1.6),
        stroke("M10 16 A3 3 0 0 1 14 16", TEXT, 1.6),
        fill("M12 18.2 A.8 .8 0 1 1 12 19.8 A.8 .8 0 1 1 12 18.2 Z", TEXT),
    ]
}

/// The group head with water (Clean tile, Cleaning card).
fn clean() -> Vec<Shape> {
    use color::TEXT;
    vec![
        stroke("M5 6.5 H19 M7.5 4 H16.5", TEXT, 1.5),
        stroke("M8 10 V13 M12 10 V15 M16 10 V13 M10 16 V18 M14 16 V18", TEXT, 1.5),
    ]
}

/// (viewBox w, h), (size w, h in prototype px), shapes.
fn spec(kind: IconKind) -> ((f32, f32), (f32, f32), Vec<Shape>) {
    use color::*;
    match kind {
        IconKind::Drop => ((64.0, 72.0), (10.0, 12.0), vec![stroke(paths::DROP, CREMA, 7.0)]),
        IconKind::MiniPaddle => ((24.0, 24.0), (16.0, 16.0), vec![]),
        IconKind::BatteryLevel => ((18.0, 10.0), (22.0, 12.0), vec![]),
        IconKind::Battery => ((18.0, 10.0), (18.0, 10.0), vec![
            stroke("M2.75 .75 H13.25 A2 2 0 0 1 15.25 2.75 V7.25 A2 2 0 0 1 13.25 9.25 H2.75 A2 2 0 0 1 .75 7.25 V2.75 A2 2 0 0 1 2.75 .75 Z", MUTED, 1.5),
            fill("M16.8 3.2 H17.2 A.6 .6 0 0 1 17.8 3.8 V6.2 A.6 .6 0 0 1 17.2 6.8 H16.8 A.6 .6 0 0 1 16.2 6.2 V3.8 A.6 .6 0 0 1 16.8 3.2 Z", MUTED),
            fill("M3.3 2.5 H3.9 A.8 .8 0 0 1 4.7 3.3 V6.7 A.8 .8 0 0 1 3.9 7.5 H3.3 A.8 .8 0 0 1 2.5 6.7 V3.3 A.8 .8 0 0 1 3.3 2.5 Z", AMBER),
        ]),
        IconKind::Check => ((16.0, 16.0), (14.0, 14.0), vec![stroke(paths::CHECK, GREEN, 1.5)]),
        IconKind::Wifi => ((24.0, 24.0), (24.0, 24.0), vec![
            stroke("M4 9.5 A11.5 11.5 0 0 1 20 9.5", TEXT, 1.5),
            stroke("M7 12.8 A7.2 7.2 0 0 1 17 12.8", TEXT, 1.5),
            stroke("M10 16 A3 3 0 0 1 14 16", TEXT, 1.5),
            fill("M12 18.2 A.8 .8 0 1 1 12 19.8 A.8 .8 0 1 1 12 18.2 Z", TEXT),
        ]),
        IconKind::Info => ((24.0, 24.0), (24.0, 24.0), vec![
            stroke("M12 3.5 A8.5 8.5 0 1 1 12 20.5 A8.5 8.5 0 1 1 12 3.5 Z", TEXT, 1.5),
            stroke("M12 11 V16.5", TEXT, 1.5),
            fill("M12 7 A.8 .8 0 1 1 12 8.6 A.8 .8 0 1 1 12 7 Z", TEXT),
        ]),
        IconKind::Clean => ((24.0, 24.0), (24.0, 24.0), clean()),
        IconKind::CardClean => ((24.0, 24.0), (18.0, 18.0), clean()),
        IconKind::CardPower => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M7.2 6.2 A7.5 7.5 0 1 0 16.8 6.2", TEXT, 1.6),
            stroke("M12 3.5 V11", TEXT, 1.6),
        ]),
        IconKind::CardSteam => ((24.0, 24.0), (18.0, 18.0), vec![stroke(
            "M8 20 Q6.5 18 8 16.5 Q9.5 15 8 13 M12 20 Q10.5 18 12 16.5 Q13.5 15 12 13 Q10.5 11 12 9.5 Q13.5 8 12 6 M16 20 Q14.5 18 16 16.5 Q17.5 15 16 13",
            TEXT,
            1.6,
        )]),
        IconKind::CardFlush => ((24.0, 24.0), (18.0, 18.0), vec![stroke("M12 3.5 Q17 9.5 17 13 A5 5 0 0 1 7 13 Q7 9.5 12 3.5 Z", TEXT, 1.6)]),
        IconKind::CardBackflush => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M19 12 A7 7 0 1 1 17 7.1", TEXT, 1.6),
            stroke("M17.5 3.5 V7.3 H13.7", TEXT, 1.6),
        ]),
        IconKind::CardDetergent => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M19 12 A7 7 0 1 1 17 7.1", TEXT, 1.6),
            stroke("M17.5 3.5 V7.3 H13.7", TEXT, 1.6),
            stroke("M12 9.8 A2.2 2.2 0 1 1 12 14.2 A2.2 2.2 0 1 1 12 9.8 Z", TEXT, 1.6),
        ]),
        IconKind::CardPre => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M12 3.5 Q15.5 7.5 15.5 10 A3.5 3.5 0 0 1 8.5 10 Q8.5 7.5 12 3.5 Z", TEXT, 1.6),
            stroke("M6 17 H18 M8 20.5 H16", TEXT, 1.6),
        ]),
        IconKind::Settings => ((24.0, 24.0), (24.0, 24.0), vec![
            stroke(COG, TEXT, 1.5),
            stroke("M12 9.2 A2.8 2.8 0 1 1 12 14.8 A2.8 2.8 0 1 1 12 9.2 Z", TEXT, 1.5),
        ]),
        IconKind::CardThemeDark => ((24.0, 24.0), (18.0, 18.0), theme_dark(1.6)),
        IconKind::CardThemeLight => ((24.0, 24.0), (18.0, 18.0), theme_light(1.6)),
        IconKind::CardThemeAuto => ((24.0, 24.0), (18.0, 18.0), theme_auto(1.6)),
        IconKind::CardSpeaker => ((24.0, 24.0), (18.0, 18.0), speaker(1.6)),
        IconKind::CardSpeakerMuted => ((24.0, 24.0), (18.0, 18.0), speaker_muted(1.6)),
        IconKind::CardWifi => ((24.0, 24.0), (18.0, 18.0), wifi()),
        IconKind::CardHub => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M8.5 3.5 H15.5 A2.5 2.5 0 0 1 18 6 V18 A2.5 2.5 0 0 1 15.5 20.5 H8.5 A2.5 2.5 0 0 1 6 18 V6 A2.5 2.5 0 0 1 8.5 3.5 Z", TEXT, 1.6),
            stroke("M10.5 17 H13.5", TEXT, 1.6),
        ]),
        IconKind::CardBluetooth => ((24.0, 24.0), (18.0, 18.0), vec![stroke("M7 7.5 L16.5 15.8 L12 20 V4 L16.5 8.2 L7 16.5", TEXT, 1.6)]),
        IconKind::CardTimer => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M19.5 13.5 A7.5 7.5 0 1 1 4.5 13.5 A7.5 7.5 0 1 1 19.5 13.5 Z", TEXT, 1.6),
            stroke("M10 2.5 H14 M12 2.5 V6 M12 13.5 L15 10.5", TEXT, 1.6),
        ]),
        IconKind::CardCurve => ((24.0, 24.0), (18.0, 18.0), vec![
            stroke("M3 18.5 H7 C9 18.5 9 8.5 11.5 8.5 C15 8.5 16.5 10 18 11 C19.5 12 19.8 16 21 18.5", TEXT, 1.6),
            stroke("M3 19.5 H7.5 L21 6", TEXT, 1.1),
        ]),
        IconKind::Chevron => ((8.0, 12.0), (5.0, 8.0), vec![stroke("M2 1.5 L6.5 6 L2 10.5", DIM, 1.6)]),
        IconKind::Download => ((24.0, 24.0), (12.0, 12.0), vec![
            stroke("M12 3.5 V14.5 M7 10 L12 15 L17 10", GREEN, 2.2),
            stroke("M4.5 16.5 V19 A1.5 1.5 0 0 0 6 20.5 H18 A1.5 1.5 0 0 0 19.5 19 V16.5", GREEN, 2.2),
        ]),
        IconKind::ThemeDark => ((24.0, 24.0), (16.0, 16.0), vec![
            stroke("M19.5 14.6 A8 8 0 1 1 9.4 4.5 A6.4 6.4 0 0 0 19.5 14.6 Z", TEXT, 1.7),
        ]),
        IconKind::ThemeLight => ((24.0, 24.0), (16.0, 16.0), vec![
            stroke("M12 8 A4 4 0 1 1 12 16 A4 4 0 1 1 12 8 Z", TEXT, 1.7),
            stroke("M12 2 V4.2 M12 19.8 V22 M2 12 H4.2 M19.8 12 H22 M4.9 4.9 L6.5 6.5 M17.5 17.5 L19.1 19.1 M4.9 19.1 L6.5 17.5 M17.5 6.5 L19.1 4.9", TEXT, 1.7),
        ]),
        IconKind::ThemeAuto => ((24.0, 24.0), (16.0, 16.0), vec![
            stroke("M12 3.5 A8.5 8.5 0 1 1 12 20.5 A8.5 8.5 0 1 1 12 3.5 Z", TEXT, 1.6),
            fill("M12 3.5 A8.5 8.5 0 0 1 12 20.5 Z", TEXT),
        ]),
        IconKind::SunLow => ((24.0, 24.0), (11.0, 11.0), sun()),
        IconKind::SpeakerLow => ((24.0, 24.0), (11.0, 11.0), vec![
            stroke(SPEAKER, MUTED, 2.0),
            stroke("M16 9 A4.2 4.2 0 0 1 16 15", MUTED, 2.0),
        ]),
        IconKind::Speaker => ((24.0, 24.0), (16.0, 16.0), vec![
            stroke(SPEAKER, TEXT, 1.7),
            stroke("M15.5 9.2 A4 4 0 0 1 15.5 14.8 M18.3 6.6 A7.6 7.6 0 0 1 18.3 17.4", TEXT, 1.7),
        ]),
        IconKind::SpeakerMuted => ((24.0, 24.0), (16.0, 16.0), vec![
            stroke(SPEAKER, TEXT, 1.7),
            stroke("M15.5 9.5 L20.5 14.5 M20.5 9.5 L15.5 14.5", TEXT, 1.7),
        ]),
        IconKind::Power => ((24.0, 24.0), (20.0, 20.0), vec![
            stroke("M7.4 6.6 A7.5 7.5 0 1 0 16.6 6.6", BG, 2.2),
            stroke("M12 3 V11.5", BG, 2.2),
        ]),
        IconKind::Machine => ((24.0, 24.0), (24.0, 24.0), vec![
            stroke("M7 4 H17 A2 2 0 0 1 19 6 V18 A2 2 0 0 1 17 20 H7 A2 2 0 0 1 5 18 V6 A2 2 0 0 1 7 4 Z", TEXT, 1.5),
            stroke("M9.5 7.5 H14.5 V9 H9.5 Z M14.5 8.25 H20.5", TEXT, 1.5),
            stroke("M12 10.3 V12.4", TEXT, 1.5),
            stroke("M10 13.8 H14 V16.3 A1.5 1.5 0 0 1 12.5 17.8 H11.5 A1.5 1.5 0 0 1 10 16.3 Z", TEXT, 1.5),
        ]),
        IconKind::ProblemWater => ((24.0, 28.0), (12.0, 14.0), vec![
            stroke("M5 4 H19 A1.5 1.5 0 0 1 20.5 5.5 V23.5 A1.5 1.5 0 0 1 19 25 H5 A1.5 1.5 0 0 1 3.5 23.5 V5.5 A1.5 1.5 0 0 1 5 4 Z", AMBER, 2.2),
            stroke("M7 20.5 Q9.5 18.8 12 20.5 Q14.5 22.2 17 20.5", AMBER, 2.0),
        ]),
        IconKind::MachineHeating => ((16.0, 28.0), (8.0, 14.0), vec![
            stroke("M5.5 17.3 V5 A2.5 2.5 0 0 1 10.5 5 V17.3 A5 5 0 1 1 5.5 17.3 Z", CREMA, 2.0),
            fill("M8 18.2 A3 3 0 1 1 8 24.2 A3 3 0 1 1 8 18.2 Z", CREMA),
            stroke("M8 10 V19", CREMA, 2.0),
        ]),
        IconKind::MachineReady => ((16.0, 16.0), (12.0, 12.0), vec![stroke(paths::CHECK, GREEN, 1.8)]),
        IconKind::MachineStandby => ((24.0, 24.0), (12.0, 12.0), vec![
            stroke("M7.4 6.6 A7.5 7.5 0 1 0 16.6 6.6", MUTED, 2.4),
            stroke("M12 3 V11.5", MUTED, 2.4),
        ]),
        IconKind::ProblemStopper => ((24.0, 28.0), (12.0, 14.0), vec![
            stroke("M10 3 L14 3 L18.5 22 Q19 25 16 25 L8 25 Q5 25 5.5 22 Z", AMBER, 2.2),
        ]),
        IconKind::ProblemScale => ((32.0, 24.0), (16.0, 12.0), vec![
            stroke("M6.5 5 H25.5 A4.5 4.5 0 0 1 30 9.5 V15.5 A4.5 4.5 0 0 1 25.5 20 H6.5 A4.5 4.5 0 0 1 2 15.5 V9.5 A4.5 4.5 0 0 1 6.5 5 Z", AMBER, 2.4),
            stroke("M10 12.5 L22 12.5", AMBER, 2.4),
        ]),
        IconKind::ProblemServer => ((32.0, 24.0), (16.0, 12.0), vec![
            stroke("M9 20 h15 a6 6 0 0 0 0-12 a8 8 0 0 0-15.3 2.2 A5 5 0 0 0 9 20 Z", AMBER, 2.3),
            stroke("M6 3 L27 22", AMBER, 2.3),
        ]),
    }
}

pub struct Icon {
    canvas: VCanvas,
    pub kind: IconKind,
    /// Size in display px (without the margin).
    pub w: i32,
    pub h: i32,
    /// Canvas border around the icon (strokes and the swinging paddle).
    pub margin: i32,
    scale: f32,
    /// Drawn in this colour instead of the shapes' own.
    tint: Option<u32>,
    /// What [`Icon::draw_battery`] drew last (percent, power, low).
    battery: Option<(u8, Power, bool)>,
}

impl Icon {
    pub fn new(parent: &mut Node, kind: IconKind) -> Icon {
        let ((vw, _vh), (sw, sh), _) = spec(kind);
        let (w, h) = (pxf(sw).round() as i32, pxf(sh).round() as i32);
        let margin = if kind == IconKind::MiniPaddle { pxf(4.0).round() as i32 } else { 2 };
        let canvas = VCanvas::new(parent, 0, 0, (w + 2 * margin) as u32, (h + 2 * margin) as u32);
        let mut icon = Icon { canvas, kind, w, h, margin, scale: w as f32 / vw, tint: None, battery: None };
        if kind == IconKind::MiniPaddle {
            icon.draw_mini(35.0, color::TEXT);
        } else if kind == IconKind::BatteryLevel {
            icon.draw_battery(100, Power::Battery, false);
        } else {
            icon.draw();
        }
        icon
    }

    fn to_px(&self) -> Affine {
        Affine::translate(self.margin as f32, self.margin as f32).then(&Affine::scale(self.scale))
    }

    fn draw(&mut self) {
        let m = self.to_px();
        self.canvas.clear();
        for sh in spec(self.kind).2 {
            let p = Path::parse(sh.d).transformed(&m);
            let (fill, stroke) = match self.tint {
                Some(t) => (sh.fill.map(|_| t), sh.stroke.map(|(_, w)| (t, w))),
                None => (sh.fill, sh.stroke),
            };
            if let Some(c) = fill {
                for sp in &p.subpaths {
                    self.canvas.fill(&sp.pts, c, 1.0);
                }
            }
            if let Some((c, w)) = stroke {
                let pieces: Vec<Vec<Pt>> = p.subpaths.iter().map(|s| s.pts.clone()).collect();
                self.canvas.stroke(&pieces, w * self.scale, c, 1.0);
            }
        }
        self.canvas.commit();
    }

    /// Draw in `c` instead of the icon's own colours (`None`: its own).
    pub fn tint(&mut self, c: Option<u32>) {
        if c != self.tint {
            self.tint = c;
            self.draw();
        }
    }

    /// The battery at `percent`: the outline and a bar as long as the charge
    /// (amber when `low`), or a green bolt while charging.
    pub fn draw_battery(&mut self, percent: u8, power: Power, low: bool) {
        if self.battery == Some((percent, power, low)) {
            return;
        }
        self.battery = Some((percent, power, low));
        let m = self.to_px();
        let s = self.scale;
        let shape = |d: &str| Path::parse(d).transformed(&m).subpaths.into_iter().map(|p| p.pts).collect::<Vec<_>>();
        self.canvas.clear();
        self.canvas.stroke(&shape(BATTERY_BODY), 1.5 * s, color::MUTED, 1.0);
        for p in shape(BATTERY_NUB) {
            self.canvas.fill(&p, color::MUTED, 1.0);
        }
        // A line icon like the status row's: grey, colour only when it means
        // something (amber: low; green: the charging bolt, then no bar).
        if power == Power::Charging {
            for p in shape(BATTERY_BOLT) {
                self.canvas.fill(&p, color::GREEN, 1.0);
            }
        } else {
            let level = if low && power == Power::Battery { color::AMBER } else { color::MUTED };
            let w = (10.0 * f32::from(percent.min(100)) / 100.0).max(1.2);
            for p in shape(&format!("M3 3 H{x} V7 H3 Z", x = 3.0 + w)) {
                self.canvas.fill(&p, level, 1.0);
            }
        }
        self.canvas.commit();
    }

    /// Mini paddle at `deg` (35 = brew, -35 = released) in colour `c`.
    pub fn draw_mini(&mut self, deg: f32, c: u32) {
        let m = self.to_px();
        let s = self.scale;
        let lever = m.then(&Affine::rotate_about(deg, Pt::new(12.0, 5.0)));
        let wedge = Path::parse(MINI_WEDGE).transformed(&lever).subpaths[0].pts.clone();
        self.canvas.clear();
        self.canvas.stroke(&[wedge], 1.5 * s, c, 1.0);
        self.canvas.circle(m.apply(Pt::new(12.0, 5.0)), 1.4 * s, color::BG, c, 1.2 * s);
        self.canvas.commit();
    }

    pub fn node(&mut self) -> &mut Node {
        self.canvas.node()
    }

    /// Place the icon's box (not the canvas) at (x, y).
    pub fn place(&mut self, x: i32, y: i32) {
        let m = self.margin;
        self.canvas.node().set_pos(x - m, y - m);
    }
}
