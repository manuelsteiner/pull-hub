//! Plays tools/shotstopper-sim/scenarios.txt (the same file the BLE simulator
//! plays over the air) through the hub's ShotStopper protocol logic and the
//! hub itself: notifications as raw bytes, the valve as 100 Hz reed pulses.

use std::collections::BTreeMap;

use pull_core::hub::{Action, Hub, HubConfig, Input, StopperStatus, WakeCause};
use pull_core::queue::{ShotSource, StoppedBy};
use pull_core::reed::{Ms, ReedConfig, ReedDetector};
use pull_core::stopper::{uuid128, BleOp, Char, StopperClient};
use pull_core::ui::{ShotMode, ShotPhase, UiCommand, UiEvent};

struct Scenario {
    valve: (Ms, Ms),
    /// (time, characteristic, raw bytes as the ShotStopper notifies them)
    updates: Vec<(Ms, Char, Vec<u8>)>,
}

fn load() -> BTreeMap<String, Scenario> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tools/shotstopper-sim/scenarios.txt");
    let text = std::fs::read_to_string(path).expect("scenarios.txt");
    let mut out = BTreeMap::new();
    let mut cur: Option<(String, Scenario)> = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let w: Vec<&str> = line.split_whitespace().collect();
        let num = |s: &str| -> u64 {
            match s.strip_prefix("0x") {
                Some(h) => u64::from_str_radix(h, 16).unwrap(),
                None => s.parse().unwrap(),
            }
        };
        match w[..] {
            ["scenario", name] => cur = Some((name.to_owned(), Scenario { valve: (0, 0), updates: vec![] })),
            ["end"] => {
                let (n, s) = cur.take().expect("end without scenario");
                out.insert(n, s);
            }
            ["valve", a, b] => cur.as_mut().unwrap().1.valve = (num(a), num(b)),
            [t, ch, v] => {
                let (c, bytes) = match ch {
                    "status" => (Char::Status, vec![num(v) as u8]),
                    "link" => (Char::Link, vec![num(v) as u8]),
                    "goal" => (Char::Goal, vec![num(v) as u8]),
                    "time" => (Char::Time, (num(v) as u16).to_le_bytes().to_vec()),
                    "yield" => (Char::Yield, (num(v) as u16).to_le_bytes().to_vec()),
                    "manual" => (Char::Manual, vec![num(v) as u8]),
                    other => panic!("unknown characteristic {other}"),
                };
                cur.as_mut().unwrap().1.updates.push((num(t), c, bytes));
            }
            _ => panic!("bad line: {line}"),
        }
    }
    out
}

/// Everything the hub did, with the time.
struct Run {
    actions: Vec<(Ms, Action)>,
    ops: Vec<BleOp>,
}

impl Run {
    fn ui(&self) -> Vec<(Ms, UiCommand)> {
        self.actions.iter().filter_map(|(t, a)| if let Action::Ui(c) = a { Some((*t, c.clone())) } else { None }).collect()
    }
    fn find<T>(&self, f: impl Fn(&Action) -> Option<T>) -> Option<(Ms, T)> {
        self.actions.iter().find_map(|(t, a)| f(a).map(|v| (*t, v)))
    }
}

/// Hub awake on the ready screen, ShotStopper connected (goal 36 on the
/// device, FF16 0), server up; with `arm` the target weight is tapped (manual
/// next shot); then the scenario starts at t = 1000.
fn play(s: &Scenario, until: Ms) -> Run {
    play_with(s, until, false)
}

fn play_with(s: &Scenario, until: Ms, arm: bool) -> Run {
    let mut hub = Hub::new(HubConfig::default(), [3; 8]);
    let mut client = StopperClient::new();
    let mut reed = ReedDetector::new(ReedConfig::default());
    let mut run = Run { actions: vec![], ops: vec![] };
    // Hub actions for the ShotStopper go through the protocol client, like the firmware's BLE thread.
    let feed = |hub: &mut Hub, t: Ms, input: Input, run: &mut Run, client: &mut StopperClient| {
        for a in hub.handle(t, input) {
            if let Action::SetStopperManual(on) = a {
                run.ops.extend(client.set_manual(on).ops);
            }
            run.actions.push((t, a));
        }
    };

    feed(&mut hub, 0, Input::Server(true), &mut run, &mut client);
    feed(&mut hub, 0, Input::Boot { cause: WakeCause::Touch, battery_percent: Some(70), updated_to: None }, &mut run, &mut client);
    let o = client.connected();
    run.ops.extend(o.ops);
    for i in o.inputs {
        feed(&mut hub, 0, i, &mut run, &mut client);
    }
    // Initial reads: goal 36, link 3, manual 0, idle.
    for (c, b) in [(Char::Goal, vec![36]), (Char::Link, vec![3]), (Char::Manual, vec![0]), (Char::Status, vec![0])] {
        let o = client.value(&uuid128(c.id()), &b).unwrap();
        run.ops.extend(o.ops);
        for i in o.inputs {
            feed(&mut hub, 0, i, &mut run, &mut client);
        }
    }
    feed(&mut hub, 10, Input::Ui(UiEvent::WakeFinished), &mut run, &mut client);
    if arm {
        feed(&mut hub, 500, Input::Ui(UiEvent::TargetTapped), &mut run, &mut client);
    }

    let start: Ms = 1000;
    let mut updates = s.updates.iter().peekable();
    let mut t = start;
    while t <= start + until {
        let rel = t - start;
        let ev = if rel >= s.valve.0 && rel <= s.valve.1 && (rel - s.valve.0).is_multiple_of(10) { reed.pulse(t) } else { reed.poll(t) };
        if let Some(e) = ev {
            feed(&mut hub, t, Input::Valve(e), &mut run, &mut client);
        }
        while let Some((_, c, bytes)) = updates.next_if(|(at, _, _)| *at <= rel) {
            let o = client.value(&uuid128(c.id()), bytes).expect("decodes");
            run.ops.extend(o.ops);
            for i in o.inputs {
                feed(&mut hub, t, i, &mut run, &mut client);
            }
        }
        feed(&mut hub, t, Input::Tick, &mut run, &mut client);
        t += 10;
    }
    run
}

#[test]
fn scenario_file_parses() {
    let s = load();
    assert_eq!(s.keys().collect::<Vec<_>>(), ["dropout", "flush", "manual", "normal"]);
}

#[test]
fn normal_shot_latches_saves_and_gets_the_late_yield() {
    let run = play(&load()["normal"], 35_000);
    let ui = run.ui();
    assert!(ui.iter().any(|(_, c)| *c == UiCommand::ShotStart { mode: ShotMode::Warm, target_g: 36 }));
    // Status 2 at 3.0 s becomes the latch; the measured latch time is stored.
    let (t, _) = ui.iter().find(|(_, c)| *c == UiCommand::ShotPhase(ShotPhase::Latched)).unwrap();
    assert_eq!(*t, 1000 + 3000);
    let (_, latch) = run.find(|a| if let Action::StoreLatchMs(ms) = a { Some(*ms) } else { None }).unwrap();
    assert!((2_990..=3_010).contains(&latch), "{latch}");
    // Saved at valve close without yield, stopped by the ShotStopper.
    let (saved_at, rec) = run.find(|a| if let Action::SaveShot(r) = a { Some(r.clone()) } else { None }).unwrap();
    assert_eq!(rec.yield_dg, None);
    assert_eq!(rec.stopped_by, StoppedBy::Stopper);
    assert_eq!((rec.source, rec.stopped_by.ended()), (Some(ShotSource::Paddle), "auto"));
    assert_eq!(rec.duration_ds, 286);
    // The yield arrives 3 s later and is attached to the same shot.
    let (yield_at, (id, y)) = run.find(|a| if let Action::SetShotYield { id, yield_dg } = a { Some((id.clone(), *yield_dg)) } else { None }).unwrap();
    assert_eq!((id, y), (rec.id.clone(), 362));
    assert!(yield_at > saved_at + 2_900);
    assert!(ui.iter().any(|(_, c)| *c == UiCommand::ShotYield { yield_dg: 362 }));
    // The goal already matched the device: no write.
    assert!(!run.ops.iter().any(|o| matches!(o, BleOp::Write(..))));
}

#[test]
fn manual_shot_arms_ff16_runs_without_latch_and_ends_disarmed() {
    let run = play_with(&load()["manual"], 36_000, true);
    // The tap writes FF16 = 1; nothing else is written afterwards (the device resets it).
    let writes: Vec<&BleOp> = run.ops.iter().filter(|o| matches!(o, BleOp::Write(..))).collect();
    assert_eq!(writes, vec![&BleOp::Write(Char::Manual, vec![1])]);
    let ui = run.ui();
    assert!(ui.iter().any(|(_, c)| *c == UiCommand::Manual(true)));
    assert!(ui.iter().any(|(_, c)| *c == UiCommand::ShotStart { mode: ShotMode::TimingOnly, target_g: 36 }));
    assert!(!ui.iter().any(|(_, c)| *c == UiCommand::ShotPhase(ShotPhase::Latched)));
    let (_, rec) = run.find(|a| if let Action::SaveShot(r) = a { Some(r.clone()) } else { None }).unwrap();
    assert_eq!((rec.duration_ds, rec.stopped_by, rec.target_g), (310, StoppedBy::Paddle, Some(36)));
    assert_eq!((rec.source, rec.stopped_by.ended()), (Some(ShotSource::Paddle), "manual"), "manual although the ShotStopper stopped");
    let (_, (_, y)) = run.find(|a| if let Action::SetShotYield { id, yield_dg } = a { Some((id.clone(), *yield_dg)) } else { None }).unwrap();
    assert_eq!(y, 388);
}

#[test]
fn flush_is_not_saved_and_its_yield_is_ignored() {
    let run = play(&load()["flush"], 8_000);
    assert!(run.ui().iter().any(|(_, c)| *c == UiCommand::Flush));
    assert!(run.find(|a| matches!(a, Action::SaveShot(_)).then_some(())).is_none());
    assert!(run.find(|a| matches!(a, Action::SetShotYield { .. }).then_some(())).is_none());
    assert!(!run.ui().iter().any(|(_, c)| *c == UiCommand::ShotPhase(ShotPhase::Latched)));
}

#[test]
fn scale_dropout_warns_saves_without_yield_and_recovers() {
    let run = play(&load()["dropout"], 20_000);
    let ui = run.ui();
    // Problem changes after the scenario starts (boot-time link updates come first).
    let problems: Vec<(Ms, bool)> = ui.iter().filter(|(t, _)| *t >= 1000).filter_map(|(t, c)| if let UiCommand::Problems(p) = c { Some((*t, p.scale_missing)) } else { None }).collect();
    assert_eq!(problems, vec![(1000 + 12_000, true), (1000 + 16_000, false)]);
    let (_, rec) = run.find(|a| if let Action::SaveShot(r) = a { Some(r.clone()) } else { None }).unwrap();
    assert_eq!(rec.yield_dg, None);
    assert_eq!(rec.duration_ds, 121); // valve 0..12_100 ms; the ShotStopper itself says 12.0 s
    assert!(run.find(|a| matches!(a, Action::SetShotYield { .. }).then_some(())).is_none());
}

#[test]
fn reconnect_reads_again_and_writes_a_stale_goal() {
    let mut c = StopperClient::new();
    c.connected();
    c.set_goal(40);
    c.value(&uuid128(0xFF11), &[36]).unwrap();
    c.disconnected();
    let o = c.connected();
    assert!(o.ops.contains(&BleOp::Read(Char::Status)));
    assert_eq!(o.inputs, vec![Input::StopperLink { connected: true, scale: false }]);
    // The device restarted with 36 stored: the hub writes 40 again.
    let o = c.value(&uuid128(0xFF11), &[36]).unwrap();
    assert_eq!(o.ops, vec![BleOp::Write(Char::Goal, vec![40])]);
    // A shot in progress shows up through the status read.
    let o = c.value(&uuid128(0xFF12), &[2]).unwrap();
    assert_eq!(o.inputs, vec![Input::Stopper(StopperStatus::Latched)]);
}
