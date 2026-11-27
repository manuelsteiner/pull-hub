//! Sound (EXPERIMENT, design spec "Idea for later: sound"): the
//! "taptic+drop" set from `tools/sound-sketch/haptic.py` (exported with
//! `tools/sound-sketch/export.py` into `sounds/`, 16 kHz mono 16-bit),
//! played through the ES8311 codec on its own thread so the UI never waits.
//! Touches are taptic thumps, events are water-drop plips.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use esp_idf_svc::sys;
use log::{info, warn};
use pull_core::ui::{Problems, ShotPhase, UiCommand, UiEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Tap,
    Detent,
    Bump,
    On,
    Off,
    Success,
    Latch,
    Problem,
    Resolved,
    Synced,
}

impl Sound {
    pub const ALL: [Sound; 10] =
        [Sound::Tap, Sound::Detent, Sound::Bump, Sound::On, Sound::Off, Sound::Success, Sound::Latch, Sound::Problem, Sound::Resolved, Sound::Synced];

    pub fn name(self) -> &'static str {
        match self {
            Sound::Tap => "tap",
            Sound::Detent => "detent",
            Sound::Bump => "bump",
            Sound::On => "on",
            Sound::Off => "off",
            Sound::Success => "success",
            Sound::Latch => "latch",
            Sound::Problem => "problem",
            Sound::Resolved => "resolved",
            Sound::Synced => "synced",
        }
    }

    pub fn from_name(n: &str) -> Option<Sound> {
        Sound::ALL.into_iter().find(|s| s.name() == n)
    }

    fn pcm(self) -> &'static [u8] {
        match self {
            Sound::Tap => include_bytes!("../sounds/tap.pcm"),
            Sound::Detent => include_bytes!("../sounds/detent.pcm"),
            Sound::Bump => include_bytes!("../sounds/bump.pcm"),
            Sound::On => include_bytes!("../sounds/on.pcm"),
            Sound::Off => include_bytes!("../sounds/off.pcm"),
            Sound::Success => include_bytes!("../sounds/success.pcm"),
            Sound::Latch => include_bytes!("../sounds/latch.pcm"),
            Sound::Problem => include_bytes!("../sounds/problem.pcm"),
            Sound::Resolved => include_bytes!("../sounds/resolved.pcm"),
            Sound::Synced => include_bytes!("../sounds/synced.pcm"),
        }
    }
}

/// The sound a UI command stands for, if any. `problems`: the last problems
/// shown, to tell a new problem from one that cleared. (Not at a wake: the
/// hub's grace period keeps unknown links from showing as problems.)
pub fn for_command(c: &UiCommand, problems: &mut Problems) -> Option<Sound> {
    match c {
        UiCommand::Done { .. } => Some(Sound::Success),
        UiCommand::ShotPhase(ShotPhase::Latched) => Some(Sound::Latch),
        UiCommand::SyncToast { .. } => Some(Sound::Synced),
        UiCommand::ShowBean { .. } => Some(Sound::Tap),
        UiCommand::Manual(on) => Some(if *on { Sound::On } else { Sound::Off }),
        UiCommand::Problems(p) => {
            let count = |p: &Problems| [p.stopper_missing, p.scale_missing, p.server_offline].iter().filter(|b| **b).count();
            let (before, now) = (count(problems), count(p));
            *problems = *p;
            if now > before {
                Some(Sound::Problem)
            } else if now < before {
                // A connection came back (others may still be missing).
                Some(Sound::Resolved)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The sound a touch on the screen stands for, if any. Like a watch: buttons
/// are silent; only list movement (a bean settling is `ShowBean`, the end of
/// the list here) and events sound.
pub fn for_event(e: &UiEvent) -> Option<Sound> {
    match e {
        UiEvent::ListEnd => Some(Sound::Bump),
        _ => None,
    }
}

/// The codec and amplifier draw 18 mA while open (PPK2, 2026-11-27): they
/// close this long after the last sound.
const IDLE_AFTER: Duration = Duration::from_secs(2);

pub struct Audio {
    tx: Option<Sender<Sound>>,
    /// How the start-up went (console `audio`).
    pub status: String,
}

impl Audio {
    /// Codec, amplifier and the playback thread. Without sound (init failed)
    /// `play` does nothing.
    pub fn start(bus: sys::i2c_master_bus_handle_t, volume: u8) -> Audio {
        // SAFETY: plain C call into our board component with the live bus handle.
        let rc = unsafe { sys::board::pull_audio_init(bus.cast(), i32::from(volume)) };
        if rc != sys::ESP_OK {
            warn!("audio init failed: {rc}; no sound");
            return Audio { tx: None, status: format!("init failed: {rc}") };
        }
        let (tx, rx) = channel::<Sound>();
        let spawned = std::thread::Builder::new().name("audio".into()).stack_size(4096).spawn(move || {
            let mut buf: Vec<i16> = Vec::new();
            let mut playing = false;
            loop {
                // The codec and amplifier stay on IDLE_AFTER past the last
                // sound (a run of clicks opens them once), then go off.
                let s = match rx.recv_timeout(IDLE_AFTER) {
                    Ok(s) => s,
                    Err(RecvTimeoutError::Timeout) => {
                        if playing {
                            playing = false;
                            // SAFETY: plain C call into our board component.
                            let _ = unsafe { sys::board::pull_audio_idle() };
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                playing = true;
                buf.clear();
                buf.extend(s.pcm().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
                // SAFETY: `buf` holds `len` samples and outlives the blocking call.
                let rc = unsafe { sys::board::pull_audio_play(buf.as_ptr(), buf.len()) };
                if rc != sys::ESP_OK {
                    warn!("audio play {}: {rc}", s.name());
                }
            }
        });
        if let Err(e) = spawned {
            warn!("audio thread: {e}");
            return Audio { tx: None, status: format!("thread: {e}") };
        }
        info!("audio: taptic+drop, volume {volume}");
        Audio { tx: Some(tx), status: format!("ready, volume {volume}") }
    }

    pub fn play(&self, s: Sound) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(s);
        }
    }

    pub fn set_volume(&self, volume: u8) {
        // SAFETY: plain C call; harmless before init.
        let _ = unsafe { sys::board::pull_audio_volume(i32::from(volume)) };
    }
}
