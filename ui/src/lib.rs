//! PULL hub view: LVGL 9.5 through lv_bevy_ecs (no ECS).
//!
//! The view only talks through [`UiCommand`] and [`UiEvent`] from
//! `pull_core::ui`. All motion is computed here in Rust ([`motion`]) from the
//! prototype's CSS values; LVGL retains the objects and renders them.
//! LVGL is used from one thread only: the one that owns [`Ui`].

pub mod fonts;
pub mod lvx;
pub mod motion;
pub mod path;
pub mod platform;
pub mod raster;
pub mod screens;
pub mod theme;

use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

use lv_bevy_ecs::functions::{lv_timer_handler, NextTimerPeriod};
pub use pull_core::ui::{UiCommand, UiEvent};

use fonts::Fonts;
use lvx::Node;
use motion::{Ease, Tween};
use screens::{done::DoneScreen, flush::FlushScreen, logo::Renderer, ready::ReadyScreen, shot::ShotScreen, wake::WakeScreen};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Black,
    Wake,
    Ready,
    Shot,
    Flush,
    Done,
}

const SCREENS: [Screen; 5] = [Screen::Wake, Screen::Ready, Screen::Shot, Screen::Flush, Screen::Done];
/// Screen cross-fade (spec: 500 ms).
const FADE_MS: u32 = 500;

pub struct Ui {
    _root: Node,
    wake: WakeScreen,
    ready: ReadyScreen,
    shot: ShotScreen,
    flush: FlushScreen,
    done: DoneScreen,
    current: Screen,
    fades: [Tween; 5],
    events: Vec<UiEvent>,
}

impl Ui {
    /// Build every screen. Call after `lv_init()` and display registration.
    pub fn new(renderer: Renderer) -> Ui {
        let fonts = Fonts::load();
        let mut root = Node::screen();
        let mut ui = Ui {
            wake: WakeScreen::new(&mut root, &fonts, renderer),
            ready: ReadyScreen::new(&mut root, &fonts),
            shot: ShotScreen::new(&mut root, &fonts),
            flush: FlushScreen::new(&mut root, &fonts),
            done: DoneScreen::new(&mut root, &fonts),
            _root: root,
            current: Screen::Black,
            fades: [Tween::hold(0.0); 5],
            events: Vec::new(),
        };
        for s in SCREENS {
            let n = ui.node(s);
            n.set_opa(0.0);
            n.set_hidden(true);
        }
        ui
    }

    fn node(&mut self, s: Screen) -> &mut Node {
        match s {
            Screen::Wake => &mut self.wake.root,
            Screen::Ready => &mut self.ready.root,
            Screen::Shot => &mut self.shot.root,
            Screen::Flush => &mut self.flush.root,
            Screen::Done => &mut self.done.root,
            Screen::Black => unreachable!("black has no node"),
        }
    }

    /// Cross-fade to `to`. `instant` skips the fade (first screen after boot).
    fn switch(&mut self, now: u32, to: Screen, instant: bool) {
        let dur = if instant { 0 } else { FADE_MS };
        for (i, s) in SCREENS.into_iter().enumerate() {
            let target = if s == to { 1.0 } else { 0.0 };
            self.fades[i] = self.fades[i].retarget(now, target, dur, Ease::Ease);
            if s == to {
                self.node(s).set_hidden(false);
            }
        }
        self.current = to;
    }

    pub fn current(&self) -> Screen {
        self.current
    }

    pub fn handle(&mut self, now: u32, cmd: UiCommand) {
        match cmd {
            UiCommand::Wake { line } => {
                self.wake.wake(now, line);
                self.switch(now, Screen::Wake, true);
            }
            UiCommand::Sleep { line } => {
                self.wake.sleep(now, line);
                self.switch(now, Screen::Wake, false);
            }
            UiCommand::Ready { bean, pos, problems } => {
                self.ready.show(now, bean, pos, problems);
                self.switch(now, Screen::Ready, self.current == Screen::Black);
            }
            UiCommand::ShowBean { bean, pos, dir } => match self.current {
                // After a shot the swipe corrects the bean of the saved shot.
                Screen::Done => self.done.go(now, &bean.name, dir),
                _ => self.ready.go(now, bean, pos, dir),
            },
            UiCommand::Problems(p) => self.ready.set_problems(p),
            UiCommand::ShotStart { mode, target_g } => {
                self.shot.start(now, mode, target_g);
                self.switch(now, Screen::Shot, false);
            }
            UiCommand::ShotClock { tenths } => self.shot.clock(tenths),
            UiCommand::ShotPhase(p) => self.shot.phase(now, p),
            UiCommand::Flush => {
                self.flush.show(now);
                self.switch(now, Screen::Flush, false);
            }
            UiCommand::ShotYield { yield_dg } => self.done.set_yield(yield_dg),
            UiCommand::Done { tenths, yield_dg, bean_name, saved } => {
                self.done.show(now, tenths, yield_dg, &bean_name, saved);
                self.switch(now, Screen::Done, false);
            }
        }
    }

    /// Advance all animations to `now` (ms). Call before `lv_timer_handler`.
    pub fn update(&mut self, now: u32) {
        for (i, s) in SCREENS.into_iter().enumerate() {
            let o = self.fades[i].at(now);
            let visible = o > 0.0 || s == self.current;
            if !visible {
                self.node(s).set_hidden(true);
                continue;
            }
            self.node(s).set_opa(o);
            match s {
                Screen::Wake => {
                    if self.wake.update(now) {
                        self.events.push(if self.current == Screen::Wake && self.fades[i].to > 0.0 { UiEvent::WakeFinished } else { UiEvent::SleepFinished });
                    }
                }
                Screen::Ready => self.ready.update(now),
                Screen::Shot => self.shot.update(now),
                Screen::Flush => self.flush.update(now),
                Screen::Done => {
                    if self.done.update(now) {
                        self.events.push(UiEvent::CountdownFinished);
                    }
                }
                Screen::Black => {}
            }
        }
    }

    pub fn take_events(&mut self) -> Vec<UiEvent> {
        core::mem::take(&mut self.events)
    }
}

/// The UI thread's loop on the device: commands in, events out, LVGL ticks.
/// `now` returns milliseconds (the same clock LVGL's tick callback uses).
pub fn run(mut ui: Ui, rx: Receiver<UiCommand>, tx: Sender<UiEvent>, now: impl Fn() -> u32) {
    loop {
        loop {
            match rx.try_recv() {
                Ok(cmd) => ui.handle(now(), cmd),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        ui.update(now());
        for e in ui.take_events() {
            if tx.send(e).is_err() {
                return;
            }
        }
        // Animations run continuously at the refresh period; LVGL may ask for less.
        let wait = match lv_timer_handler() {
            NextTimerPeriod::Ready => 0,
            NextTimerPeriod::AfterMs(ms) => ms.get().min(16),
            NextTimerPeriod::Never => 16,
        };
        std::thread::sleep(Duration::from_millis(wait.into()));
    }
}
