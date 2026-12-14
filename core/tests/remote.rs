//! Remote runs (ShotStopper FF17/FF18): hold to start, hold to stop, the
//! cleaning programs, refusals and timeouts. Driven like the firmware drives
//! the hub: the real protocol client between hub and ShotStopper, FF18 as raw
//! bytes, the valve as 100 Hz reed pulses, ticks every 10 ms.

use pull_core::hub::{Action, Hub, HubConfig, Input, Links, WakeCause};
use pull_core::queue::{ShotSource, StoppedBy};
use pull_core::reed::{Ms, ReedConfig, ReedDetector};
use pull_core::stopper::{uuid128, BleOp, Char, StopperClient};
use pull_core::ui::{CleanProgram, Notice, ShotMode, UiCommand, UiEvent};

struct Sim {
    hub: Hub,
    client: StopperClient,
    reed: ReedDetector,
    t: Ms,
    log: Vec<(Ms, Action)>,
    /// What the BLE layer wrote to the ShotStopper.
    writes: Vec<(Ms, Vec<u8>)>,
    seq: u8,
}

impl Sim {
    /// Awake on the ready screen, everything connected; `ff18`: the
    /// ShotStopper has the remote-start firmware.
    fn new(ff18: bool) -> Sim {
        let mut s = Sim {
            hub: Hub::new(HubConfig::default(), [5; 8]),
            client: StopperClient::new(),
            reed: ReedDetector::new(ReedConfig::default()),
            t: 0,
            log: vec![],
            writes: vec![],
            seq: 0,
        };
        s.send(Input::Links(Links { stopper: true, scale: true, server: true }));
        s.send(Input::Boot { cause: WakeCause::Touch, battery_percent: Some(80), updated_to: None });
        let o = s.client.connected();
        s.apply(o);
        let mut reads = vec![(Char::Goal, vec![36]), (Char::Link, vec![3]), (Char::Manual, vec![0]), (Char::Status, vec![0])];
        if ff18 {
            reads.push((Char::Run, vec![0, 0, 0, 0, 0, 0, 0]));
        }
        for (c, b) in reads {
            let o = s.client.value(&uuid128(c.id()), &b).unwrap();
            s.apply(o);
        }
        s.send(Input::Ui(UiEvent::WakeFinished));
        s.run(1_000, false);
        s
    }

    fn apply(&mut self, o: pull_core::stopper::Outcome) {
        for op in o.ops {
            if let BleOp::Write(Char::Command, b) = op {
                self.writes.push((self.t, b));
            }
        }
        for i in o.inputs {
            self.send(i);
        }
    }

    fn send(&mut self, input: Input) {
        for a in self.hub.handle(self.t, input) {
            match &a {
                Action::Remote(cmd) => {
                    let o = self.client.remote(*cmd);
                    self.apply(o);
                }
                Action::SetStopperManual(on) => {
                    let o = self.client.set_manual(*on);
                    self.apply(o);
                }
                _ => {}
            }
            self.log.push((self.t, a));
        }
    }

    fn ui(&mut self, e: UiEvent) {
        self.send(Input::Ui(e));
    }

    /// FF18 as the ShotStopper notifies it; `cmd` = this answers a command
    /// (the counter moves).
    /// `v`: source, kind, phase, cycle, cycles, refusal.
    fn run_state(&mut self, v: [u8; 6], cmd: bool) {
        if cmd {
            self.seq = self.seq.wrapping_add(1);
        }
        let mut b = v.to_vec();
        b.push(self.seq);
        let o = self.client.value(&uuid128(0xFF18), &b).unwrap();
        self.apply(o);
    }

    fn status(&mut self, v: u8) {
        let o = self.client.value(&uuid128(0xFF12), &[v]).unwrap();
        self.apply(o);
    }

    fn run(&mut self, until: Ms, pulses: bool) {
        while self.t < until {
            self.t += 10;
            let ev = if pulses { self.reed.pulse(self.t) } else { self.reed.poll(self.t) };
            if let Some(e) = ev {
                self.send(Input::Valve(e));
            }
            self.send(Input::Tick);
        }
    }

    fn uis(&self) -> Vec<UiCommand> {
        self.log.iter().filter_map(|(_, a)| if let Action::Ui(c) = a { Some(c.clone()) } else { None }).collect()
    }

    fn has_ui(&self, c: &UiCommand) -> bool {
        self.uis().contains(c)
    }

    fn saved(&self) -> Vec<pull_core::queue::ShotRecord> {
        self.log.iter().filter_map(|(_, a)| if let Action::SaveShot(r) = a { Some(r.clone()) } else { None }).collect()
    }

    fn clear(&mut self) {
        self.log.clear();
        self.writes.clear();
    }
}

#[test]
fn hold_to_start_needs_ff18_auto_stop_and_no_manual_arm() {
    let s = Sim::new(false);
    assert!(s.has_ui(&UiCommand::HoldToStart(false)));
    assert!(!s.has_ui(&UiCommand::HoldToStart(true)));

    let mut s = Sim::new(true);
    assert!(s.has_ui(&UiCommand::HoldToStart(true)));
    // The Clean tile shows with the same firmware.
    assert!(s.hub.system_info().clean);
    s.clear();
    s.ui(UiEvent::TargetTapped); // manual next shot
    assert!(s.has_ui(&UiCommand::HoldToStart(false)));
    s.ui(UiEvent::HoldStart);
    assert!(s.writes.is_empty(), "no remote shot while manual is armed");
    s.ui(UiEvent::TargetTapped);
    assert!(s.has_ui(&UiCommand::HoldToStart(true)));
    // Without the scale there is no auto-stop: no hold to start.
    s.clear();
    s.send(Input::StopperLink { connected: true, scale: false });
    assert!(s.has_ui(&UiCommand::HoldToStart(false)));
}

#[test]
fn another_devices_shot_is_observed_in_either_event_order_and_never_saved() {
    for ff18_first in [true, false] {
        let mut s = Sim::new(true);
        s.clear();
        if ff18_first {
            s.run_state([2, 1, 1, 0, 0, 0], true);
            s.ui(UiEvent::HoldStart);
        }
        s.run(3_000, true);
        if !ff18_first {
            s.run_state([2, 1, 1, 0, 0, 0], true);
        }
        assert!(s.has_ui(&UiCommand::ShotStart { mode: ShotMode::Observed, target_g: 36 }));
        s.ui(UiEvent::HoldStop);
        assert!(s.writes.is_empty());
        s.send(Input::StopperSample { seq: 0, t: 0, w: 0 });
        s.run(27_000, true);
        s.run_state([0, 0, 0, 0, 0, 0], false);
        s.run(28_000, false);
        s.send(Input::StopperYield(Some(363)));
        assert!(s.saved().is_empty());
        assert!(!s.log.iter().any(|(_, a)| matches!(a, Action::SetShotCurve { .. } | Action::SetShotYield { .. })));
        assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::Done { .. })));
        assert!(s.has_ui(&UiCommand::HoldToStart(true)));
        s.run(52_000, true);
        s.run(53_000, false);
        assert_eq!(s.saved().len(), 1, "the next paddle shot still belongs to the hub");
    }
}

#[test]
fn a_remote_shot_runs_to_the_weight_and_is_saved() {
    let mut s = Sim::new(true);
    s.clear();
    s.ui(UiEvent::HoldStart);
    assert_eq!(s.writes, vec![(1_000, vec![1, 0, 0, 0])]);
    // The shot screen waits for the answer (no flash of it on a refusal).
    assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::ShotStart { .. } | UiCommand::ShotClock { .. })));
    // Accepted: FF18 hub/shot, FF12 1; the valve opens 80 ms later.
    s.run_state([2, 1, 1, 0, 0, 0], true);
    assert!(s.has_ui(&UiCommand::ShotStart { mode: ShotMode::Remote, target_g: 36 }));
    s.status(1);
    s.run(1_080, false);
    s.run(1_080 + 27_000, true);
    s.status(3);
    s.run_state([0, 0, 0, 0, 0, 0], false);
    s.run(29_000, false);
    let saved = s.saved();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].stopped_by, StoppedBy::Stopper);
    assert_eq!((saved[0].source, saved[0].stopped_by.ended()), (Some(ShotSource::Hub), "auto"));
    assert!((269..=271).contains(&saved[0].duration_ds), "{}", saved[0].duration_ds);
    assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::Notice(_))));
    // No latch phase for a remote shot.
    assert!(!s.log.iter().any(|(_, a)| matches!(a, Action::StoreLatchMs(_))));
}

#[test]
fn hold_to_stop_ends_a_remote_shot_and_logs_it_as_stopped_on_the_hub() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::HoldStart);
    s.run_state([2, 1, 1, 0, 0, 0], true);
    s.run(1_050, false);
    s.run(10_000, true);
    s.clear();
    s.ui(UiEvent::HoldStop);
    assert_eq!(s.writes, vec![(10_000, vec![2, 0, 0, 0])]);
    s.run_state([0, 0, 0, 0, 0, 0], true);
    s.run(10_500, false);
    let saved = s.saved();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].stopped_by, StoppedBy::Hub);
    assert_eq!((saved[0].source, saved[0].stopped_by.ended()), (Some(ShotSource::Hub), "manual"));
}

#[test]
fn a_refused_start_goes_back_to_ready_and_says_why() {
    for (refusal, notice) in [(1, Notice::Busy), (2, Notice::PaddleOn), (3, Notice::NoScale), (4, Notice::ManualArmed), (5, Notice::Refused)] {
        let mut s = Sim::new(true);
        s.ui(UiEvent::HoldStart);
        s.clear();
        s.run_state([0, 0, 0, 0, 0, refusal], true);
        assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::ShotStart { .. })));
        assert!(s.uis().iter().any(|c| matches!(c, UiCommand::Ready { .. })));
        assert!(s.has_ui(&UiCommand::Notice(notice)));
        assert_eq!(s.hub.state_name(), "ready");
    }
}

#[test]
fn no_answer_or_no_water_stops_and_says_so() {
    // No answer: after 3 s, stop (in case it did start) and back to ready.
    let mut s = Sim::new(true);
    s.ui(UiEvent::HoldStart);
    s.run(3_990, false);
    assert_eq!(s.hub.state_name(), "shot");
    s.clear();
    s.run(4_010, false);
    assert_eq!(s.writes, vec![(4_000, vec![2, 0, 0, 0])]);
    assert!(s.has_ui(&UiCommand::Notice(Notice::NoAnswer)));
    assert_eq!(s.hub.state_name(), "ready");

    // Accepted, but the valve never opens (machine in standby): stop after 4 s.
    let mut s = Sim::new(true);
    s.ui(UiEvent::HoldStart);
    s.run_state([2, 1, 1, 0, 0, 0], true);
    s.clear();
    s.run(5_010, false);
    assert_eq!(s.writes, vec![(5_000, vec![2, 0, 0, 0])]);
    assert!(s.has_ui(&UiCommand::Notice(Notice::NoWater)));
    assert!(s.saved().is_empty());
}

/// Play a backflush as the fork runs it: on phases open the valve, FF18
/// reports each phase. Returns at the end of the last "on" phase.
fn play_backflush(s: &mut Sim, kind: u8, cycles: u8, stop_after: Option<u8>) {
    s.run_state([2, kind, 1, 1, cycles, 0], true);
    for c in 1..=cycles {
        if c > 1 {
            s.run_state([2, kind, 1, c, cycles, 0], false);
        }
        let t = s.t;
        s.run(t + 10_000, true);
        if stop_after == Some(c) {
            s.ui(UiEvent::HoldStop);
            s.run_state([0, 0, 0, 0, 0, 0], true);
            return;
        }
        if c < cycles {
            s.run_state([2, kind, 2, c, cycles, 0], false);
            let t = s.t;
            s.run(t + 10_000, false);
        }
    }
    s.run_state([0, 0, 0, 0, 0, 0], false);
}

#[test]
fn a_water_backflush_runs_shows_its_phases_and_is_never_logged() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::SystemCenterOpened);
    s.clear();
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    assert_eq!(s.writes, vec![(1_000, vec![5, 10, 10, 5])]);
    assert!(s.has_ui(&UiCommand::CleanRun { program: CleanProgram::Backflush, observed: false }));
    play_backflush(&mut s, 5, 5, None);
    let ui = s.uis();
    let phases: Vec<(u8, bool)> = ui.iter().filter_map(|c| if let UiCommand::CleanPhase { cycle, on, .. } = c { Some((*cycle, *on)) } else { None }).collect();
    // Cycle 1 on is shown at the start and again when the ShotStopper confirms it.
    let mut want = vec![(1, true), (1, true)];
    for c in 1..=5u8 {
        if c > 1 {
            want.push((c, true));
        }
        if c < 5 {
            want.push((c, false));
        }
    }
    assert_eq!(phases, want);
    assert!(s.has_ui(&UiCommand::CleanDone { program: CleanProgram::Backflush, stopped: false, observed: false }));
    // Ten-second valve openings: no shot screen, no flush screen, nothing saved.
    assert!(!ui.iter().any(|c| matches!(c, UiCommand::ShotStart { .. } | UiCommand::Flush | UiCommand::Done { .. })));
    assert!(s.saved().is_empty());
    s.ui(UiEvent::CountdownFinished);
    assert_eq!(s.hub.state_name(), "ready");
}

#[test]
fn after_the_detergent_backflush_the_water_one_starts_from_the_done_screen() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::CleanStart(CleanProgram::DetergentBackflush));
    assert_eq!(s.writes[0].1, vec![4, 10, 10, 8]);
    play_backflush(&mut s, 4, 8, None);
    assert!(s.has_ui(&UiCommand::CleanDone { program: CleanProgram::DetergentBackflush, stopped: false, observed: false }));
    s.clear();
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    assert_eq!(s.writes.len(), 1);
    assert_eq!(s.writes[0].1, vec![5, 10, 10, 5]);
    assert_eq!(s.hub.state_name(), "clean");
}

#[test]
fn a_completed_backflush_goes_into_the_care_log_and_is_no_longer_due() {
    use pull_core::queue::CareKind;
    use pull_core::ui::{CareLine, CareView};
    let cares = |s: &Sim| s.log.iter().filter_map(|(_, a)| if let Action::SaveCare(c) = a { Some(c.clone()) } else { None }).collect::<Vec<_>>();
    let mut s = Sim::new(true);
    let due = CareLine { due: true, shots: true, since: 22, left: 0, every: 20 };
    let later = CareLine { due: false, shots: true, since: 22, left: 38, every: 60 };
    s.send(Input::Care(CareView { backflush: Some(due), detergent: Some(later) }));
    assert!(s.has_ui(&UiCommand::Care(CareView { backflush: Some(due), detergent: Some(later) })));
    // Stopped early: not logged, still due.
    s.clear();
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    play_backflush(&mut s, 5, 5, Some(2));
    assert!(cares(&s).is_empty());
    assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::Care(_))));
    s.ui(UiEvent::CountdownFinished);
    // To the end: logged, and water is not due any more (detergent unchanged).
    s.clear();
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    play_backflush(&mut s, 5, 5, None);
    let c = cares(&s);
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].kind, c[0].cycles), (CareKind::Backflush, 5));
    assert!((80..=100).contains(&c[0].duration_s), "{}", c[0].duration_s);
    let fresh = CareLine { due: false, since: 0, left: 20, ..due };
    assert!(s.has_ui(&UiCommand::Care(CareView { backflush: Some(fresh), detergent: Some(later) })));
    s.ui(UiEvent::CountdownFinished);
    // Detergent resets both.
    s.clear();
    s.ui(UiEvent::CleanStart(CleanProgram::DetergentBackflush));
    play_backflush(&mut s, 4, 8, None);
    assert_eq!(cares(&s)[0].kind, CareKind::Detergent);
    assert!(s.has_ui(&UiCommand::Care(CareView { backflush: Some(fresh), detergent: Some(CareLine { since: 0, left: 60, ..later }) })));
}

#[test]
fn a_backflush_started_elsewhere_is_shown_but_not_logged_here() {
    let mut s = Sim::new(true);
    s.clear();
    // FF18: a hub-sourced water backflush the hub never sent, to the end.
    play_backflush(&mut s, 5, 5, None);
    assert!(s.has_ui(&UiCommand::CleanRun { program: CleanProgram::Backflush, observed: true }));
    assert!(s.has_ui(&UiCommand::CleanDone { program: CleanProgram::Backflush, stopped: false, observed: true }));
    assert!(!s.log.iter().any(|(_, a)| matches!(a, Action::SaveCare(_))));
    assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::Care(_))));
}

#[test]
fn a_detergent_backflush_started_elsewhere_has_no_stop_and_no_rinse_here() {
    let mut s = Sim::new(true);
    s.clear();
    s.run_state([2, 4, 1, 1, 8, 0], true);
    assert!(s.has_ui(&UiCommand::CleanRun { program: CleanProgram::DetergentBackflush, observed: true }));
    s.ui(UiEvent::HoldStop);
    assert!(s.writes.is_empty(), "holding does not stop another device's run");
    for c in 1..=8u8 {
        if c > 1 {
            s.run_state([2, 4, 1, c, 8, 0], false);
        }
        let t = s.t;
        s.run(t + 10_000, true);
        if c < 8 {
            s.run_state([2, 4, 2, c, 8, 0], false);
            let t = s.t;
            s.run(t + 10_000, false);
        }
    }
    s.run_state([0, 0, 0, 0, 0, 0], false);
    assert!(s.has_ui(&UiCommand::CleanDone { program: CleanProgram::DetergentBackflush, stopped: false, observed: true }));
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    assert!(s.writes.is_empty(), "the rinse is offered on the device that started it");
    assert!(!s.log.iter().any(|(_, a)| matches!(a, Action::SaveCare(_))));
}

#[test]
fn a_flush_started_elsewhere_goes_back_to_ready() {
    let mut s = Sim::new(true);
    s.clear();
    s.run_state([2, 3, 1, 1, 1, 0], true);
    assert!(s.has_ui(&UiCommand::CleanRun { program: CleanProgram::Flush, observed: true }));
    let t = s.t;
    s.run(t + 2_000, true);
    s.run_state([0, 0, 0, 0, 0, 0], false);
    assert_eq!(s.hub.state_name(), "ready");
    assert!(!s.has_ui(&UiCommand::ShowClean));
    assert!(!s.log.iter().any(|(_, a)| matches!(a, Action::SaveCare(_))));
}

#[test]
fn holding_stop_ends_a_backflush_early() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::CleanStart(CleanProgram::DetergentBackflush));
    play_backflush(&mut s, 4, 8, Some(2));
    assert_eq!(s.writes.last().unwrap().1, vec![2, 0, 0, 0]);
    assert!(s.has_ui(&UiCommand::CleanDone { program: CleanProgram::DetergentBackflush, stopped: true, observed: false }));
    // No water backflush offered after a stopped one.
    s.clear();
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    assert!(s.writes.is_empty());
}

#[test]
fn a_flush_goes_back_to_the_clean_page() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::SystemCenterOpened);
    s.ui(UiEvent::CleanStart(CleanProgram::Flush));
    assert_eq!(s.writes[0].1, vec![3, 2, 0, 0]);
    s.run_state([2, 3, 1, 1, 1, 0], true);
    let t = s.t;
    s.run(t + 2_000, true);
    s.clear();
    s.run_state([0, 0, 0, 0, 0, 0], false);
    let ui = s.uis();
    let ready = ui.iter().position(|c| matches!(c, UiCommand::Ready { .. })).unwrap();
    let clean = ui.iter().position(|c| *c == UiCommand::ShowClean).unwrap();
    assert!(ready < clean);
    assert!(s.saved().is_empty());
    assert!(!ui.iter().any(|c| matches!(c, UiCommand::Flush)));
}

#[test]
fn a_backflush_out_of_reach_follows_the_hub_clock() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    s.run_state([2, 5, 1, 1, 5, 0], true);
    s.run(5_000, true);
    // The ShotStopper drops out; it finishes the program on its own.
    let o = s.client.disconnected();
    s.apply(o);
    s.send(Input::StopperLink { connected: false, scale: false });
    s.clear();
    // 90 s program, started at 1.0 s.
    s.run(90_990, false);
    assert!(!s.uis().iter().any(|c| matches!(c, UiCommand::CleanDone { .. })));
    s.run(91_010, false);
    assert!(s.has_ui(&UiCommand::CleanDone { program: CleanProgram::Backflush, stopped: false, observed: false }));
    let phases = s.uis().iter().filter(|c| matches!(c, UiCommand::CleanPhase { .. })).count();
    assert_eq!(phases, 8); // 1 off, then 2 on, 2 off, ... 5 on
}

#[test]
fn cleaning_needs_the_remote_firmware() {
    let mut s = Sim::new(false);
    assert!(!s.hub.system_info().clean);
    s.ui(UiEvent::CleanStart(CleanProgram::Flush));
    assert!(s.writes.is_empty());
    assert_eq!(s.hub.state_name(), "ready");
}

#[test]
fn a_refused_backflush_says_why() {
    let mut s = Sim::new(true);
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    s.clear();
    s.run_state([0, 0, 0, 0, 0, 2], true);
    assert!(s.has_ui(&UiCommand::Notice(Notice::PaddleOn)));
    assert_eq!(s.hub.state_name(), "ready");
}

#[test]
fn a_paddle_pull_still_starts_a_shot_after_cleaning() {
    // The reed switch beats everything: after a backflush the paddle works as always.
    let mut s = Sim::new(true);
    s.ui(UiEvent::CleanStart(CleanProgram::Backflush));
    play_backflush(&mut s, 5, 5, None);
    let t = s.t;
    s.run(t + 5_000, false);
    s.ui(UiEvent::CountdownFinished);
    s.clear();
    let t = s.t;
    s.run(t + 30_000, true);
    s.run(t + 30_100, false);
    assert!(s.has_ui(&UiCommand::ShotStart { mode: ShotMode::Warm, target_g: 36 }));
    assert_eq!(s.saved().len(), 1);
}
