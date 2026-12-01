//! NimBLE client for the ShotStopper (milestone 5), on top of the
//! transport-free `pull_core::stopper::StopperClient`: scan (active, the name
//! is in the scan response), connect, subscribe FF12-FF15, read the current
//! values after every (re)connect, write the goal weight when it changes,
//! and send remote commands (FF17) when the hub asks.
//! Runs in its own thread; hub inputs go to the main loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use esp32_nimble::utilities::BleUuid;
use esp32_nimble::{BLEAdvertisedDevice, BLEDevice, BLEScan};
use esp_idf_svc::hal::task::block_on;
use log::{info, warn};
use pull_core::hub::Input;
use pull_core::stopper::{self, BleOp, Char, RemoteCmd, StopperClient};

/// From the main loop to the BLE thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleCmd {
    SetGoal(u8),
    /// FF16: the next shot manual or not.
    SetManual(bool),
    /// FF17: start or stop a remote run.
    Remote(RemoteCmd),
}

const SCAN_MS: i32 = 8_000;

/// One scan at a time: the ShotStopper's and the Micra's (`micra.rs`).
pub static SCAN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
const RETRY: Duration = Duration::from_secs(2);

/// The 16-bit id of a UUID in either form (ArduinoBLE's 128-bit or Bluetooth base).
fn short(u: &BleUuid) -> Option<u16> {
    match u {
        BleUuid::Uuid16(v) => Some(*v),
        BleUuid::Uuid32(v) => u16::try_from(*v).ok(),
        BleUuid::Uuid128(le) => {
            let mut be = *le; // NimBLE stores 128-bit UUIDs little-endian
            be.reverse();
            stopper::short_id(&be)
        }
    }
}

/// Returns once the BLE stack is up, so Wi-Fi (`net::start`, next) does not
/// initialise the shared radio at the same time: doing both at once crashed
/// the net thread now and then right after a wake (null read in Wi-Fi init).
pub fn start(inputs: Sender<Input>) -> Sender<BleCmd> {
    let (cmd_tx, cmd_rx) = channel();
    let (ready_tx, ready_rx) = channel();
    std::thread::Builder::new()
        .name("ble".into())
        .stack_size(12 * 1024)
        .spawn(move || {
            let _task = crate::diag::register_task("ble");
            run(inputs, cmd_rx, ready_tx)
        })
        .expect("spawn ble thread");
    if ready_rx.recv_timeout(Duration::from_secs(5)).is_err() {
        warn!("BLE: not up after 5 s, starting Wi-Fi anyway");
    }
    cmd_tx
}

fn run(inputs: Sender<Input>, cmds: Receiver<BleCmd>, ready: Sender<()>) {
    let device = BLEDevice::take();
    let _ = ready.send(());
    crate::ota::BLE_OK.store(true, Ordering::SeqCst);
    let mut client_state = StopperClient::new();
    let mut pending_goal: Option<u8> = None;
    loop {
        // Commands that arrive while disconnected: remember the last goal and
        // the manual wish (the client writes them after the next connect).
        while let Ok(c) = cmds.try_recv() {
            match c {
                BleCmd::SetGoal(g) => {
                    pending_goal = Some(g);
                    let _ = client_state.set_goal(g);
                }
                BleCmd::SetManual(on) => {
                    let _ = client_state.set_manual(on);
                }
                // Never queued for later: a start must not happen minutes after the hold.
                BleCmd::Remote(cmd) => forward(client_state.remote(cmd).inputs, &inputs),
            }
        }
        let found = block_on(scan(device));
        let Some(dev) = found else {
            std::thread::sleep(RETRY);
            continue;
        };
        info!("BLE: ShotStopper at {}", dev.addr());
        match block_on(session(device, &dev, &mut client_state, &inputs, &cmds, &mut pending_goal)) {
            Ok(()) => info!("BLE: disconnected"),
            Err(e) => warn!("BLE: session ended: {e}"),
        }
        for i in client_state.disconnected().inputs {
            let _ = inputs.send(i);
        }
        std::thread::sleep(RETRY);
    }
}

async fn scan(device: &BLEDevice) -> Option<BLEAdvertisedDevice> {
    let _scan = SCAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut scan = BLEScan::new();
    scan.active_scan(true)
        .interval(100)
        .window(99)
        .start(device, SCAN_MS, |dev, data| {
            // A battery run on the bench scans like a hub out of range but
            // never connects: it would set the real ShotStopper's target.
            if crate::soak::battery() {
                return None;
            }
            let named = data.name().is_some_and(|n| n == stopper::NAME.as_bytes());
            let service = data.service_uuids().any(|u| short(&u) == Some(stopper::SERVICE));
            (named || service).then_some(*dev)
        })
        .await
        .ok()
        .flatten()
}

async fn session(
    device: &BLEDevice,
    dev: &BLEAdvertisedDevice,
    state: &mut StopperClient,
    inputs: &Sender<Input>,
    cmds: &Receiver<BleCmd>,
    pending_goal: &mut Option<u8>,
) -> Result<(), esp32_nimble::BLEError> {
    let mut client = device.new_client();
    let alive = Arc::new(AtomicBool::new(true));
    let a = alive.clone();
    client.on_disconnect(move |_| a.store(false, Ordering::SeqCst));
    client.connect(&dev.addr()).await?;

    // Find the service and the characteristics by their 16-bit ids.
    let services: Vec<BleUuid> = client.get_services().await?.map(|s| s.uuid()).collect();
    let Some(svc) = services.into_iter().find(|u| short(u) == Some(stopper::SERVICE)) else {
        warn!("BLE: no 0x0FFE service");
        client.disconnect()?;
        return Ok(());
    };
    let chars: Vec<(Char, BleUuid)> = client
        .get_service(svc)
        .await?
        .get_characteristics()
        .await?
        .filter_map(|c| short(&c.uuid()).and_then(Char::from_id).map(|k| (k, c.uuid())))
        .collect();
    let uuid_of = |c: Char| chars.iter().find(|(k, _)| *k == c).map(|(_, u)| *u);

    // Notifications arrive on the NimBLE host task: copy them into a channel.
    let (note_tx, note_rx) = channel::<([u8; 16], Vec<u8>)>();
    let mut ops: Vec<BleOp> = Vec::new();
    let outcome = state.connected();
    forward(outcome.inputs, inputs);
    ops.extend(outcome.ops);
    if let Some(g) = pending_goal.take() {
        ops.extend(state.set_goal(g).ops);
    }

    while alive.load(Ordering::SeqCst) {
        for op in std::mem::take(&mut ops) {
            let (c, kind) = match &op {
                BleOp::Read(c) => (*c, "read"),
                BleOp::Subscribe(c) => (*c, "subscribe"),
                BleOp::Write(c, _) => (*c, "write"),
            };
            let Some(u) = uuid_of(c) else {
                if c.optional() {
                    info!("BLE: no {:04X} on this ShotStopper ({kind} skipped)", c.id());
                } else {
                    warn!("BLE: characteristic {:04X} missing ({kind})", c.id());
                }
                continue;
            };
            let ch = client.get_service(svc).await?.get_characteristic(u).await?;
            let be = stopper::uuid128(c.id());
            match op {
                BleOp::Subscribe(_) => {
                    let tx = note_tx.clone();
                    ch.on_notify(move |data| {
                        let _ = tx.send((be, data.to_vec()));
                    })
                    .subscribe_notify(false)
                    .await?;
                }
                BleOp::Read(_) => {
                    let v = ch.read_value().await?;
                    let _ = note_tx.send((be, v));
                }
                BleOp::Write(_, bytes) => {
                    ch.write_value(&bytes, true).await?;
                    info!("BLE: wrote {:04X} {bytes:?}", c.id());
                }
            }
        }
        // Values (notifications and read results) through the protocol logic.
        while let Ok((uuid, data)) = note_rx.try_recv() {
            match state.value(&uuid, &data) {
                Ok(o) => {
                    forward(o.inputs, inputs);
                    ops.extend(o.ops);
                }
                Err(e) => warn!("BLE: bad value {data:?}: {e:?}"),
            }
        }
        loop {
            match cmds.try_recv() {
                Ok(BleCmd::SetGoal(g)) => ops.extend(state.set_goal(g).ops),
                Ok(BleCmd::SetManual(on)) => {
                    let o = state.set_manual(on);
                    forward(o.inputs, inputs);
                    ops.extend(o.ops);
                }
                Ok(BleCmd::Remote(cmd)) => {
                    let o = state.remote(cmd);
                    forward(o.inputs, inputs);
                    ops.extend(o.ops);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if ops.is_empty() {
            esp_idf_svc::hal::delay::FreeRtos::delay_ms(20);
        }
    }
    Ok(())
}

fn forward(inputs: Vec<Input>, tx: &Sender<Input>) {
    for i in inputs {
        // The ShotStopper's own update (sent on change only): in the hub's
        // log, so pull-web's log page shows it without USB.
        if let Input::StopperUpdate(Some(u)) = &i {
            let v = |b: Option<u32>| b.map_or_else(|| "none".into(), pull_core::update::version_of);
            info!(
                "ShotStopper update: {}, state {:?}; running {}, staged {}, blocked {}",
                u.text(),
                u.state,
                pull_core::update::version_of(u.running),
                v(u.staged),
                v(u.blocked)
            );
        }
        let _ = tx.send(i);
    }
}
