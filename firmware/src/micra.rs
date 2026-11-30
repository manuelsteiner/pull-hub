//! The Micra over Bluetooth (`docs/micra.md`): short visits from its own
//! thread. The Micra takes one client at a time, so nobody holds it: a visit
//! looks for its advertisement (2 s), connects, signs in with the token,
//! sends any commands, reads its state, and disconnects (1-2 s). Every 10 s
//! while the hub is awake, at once after a command; none during a shot.
//! Protocol and parsing in `pull_core::micra`.
//!
//! The token comes from the server (`GET /hub/state`), is kept in NVS and is
//! never logged.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use esp32_nimble::utilities::BleUuid;
use esp32_nimble::{BLEAddress, BLEAddressType, BLEClient, BLEDevice, BLEScan};
use esp_idf_svc::hal::task::block_on;
use log::{info, warn};
use pull_core::hub::Input;
use pull_core::micra::{self, LinkState, MicraCmd, MicraStatus};

/// From the main loop to the Micra thread.
#[derive(Debug, Clone)]
pub enum MicraMsg {
    /// The token from the server (`None`: no machine or no token).
    Token(Option<String>),
    Cmd(MicraCmd),
}

/// True while a shot runs (set by the main loop): no visits then.
pub static SHOT_RUNNING: AtomicBool = AtomicBool::new(false);

const VISIT: Duration = Duration::from_secs(10);
/// After the Micra refused the token: try again this rarely (until a new token).
const VISIT_REJECTED: Duration = Duration::from_secs(60);
const SCAN_MS: i32 = 2_000;
/// The Micra needs a moment after a disconnect: connecting again within a
/// few ms failed ("0xFFFF", 2026-11-28, a command right after a visit).
const SETTLE: Duration = Duration::from_millis(1_500);
/// A visit with commands waiting failed: try again this soon.
const RETRY: Duration = Duration::from_secs(2);
const AUTH_TRIES: u32 = 10;
const AUTH_WAIT_MS: u32 = 50;

/// The Micra's address, kept through deep sleep (a power cycle scans again):
/// 6 bytes little-endian in two words, the type in the top byte of the second.
#[link_section = ".rtc_noinit"]
static ADDR_LO: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static ADDR_HI: AtomicU32 = AtomicU32::new(0);
#[link_section = ".rtc_noinit"]
static ADDR_MAGIC: AtomicU32 = AtomicU32::new(0);
const MAGIC: u32 = 0x4d43_5241;

fn saved_addr() -> Option<BLEAddress> {
    if ADDR_MAGIC.load(Ordering::Relaxed) != MAGIC {
        return None;
    }
    let (lo, hi) = (ADDR_LO.load(Ordering::Relaxed), ADDR_HI.load(Ordering::Relaxed));
    let b = [lo as u8, (lo >> 8) as u8, (lo >> 16) as u8, (lo >> 24) as u8, hi as u8, (hi >> 8) as u8];
    let t = match (hi >> 24) as u8 {
        0 => BLEAddressType::Public,
        1 => BLEAddressType::Random,
        2 => BLEAddressType::PublicID,
        _ => BLEAddressType::RandomID,
    };
    Some(BLEAddress::from_le_bytes(b, t))
}

fn save_addr(a: &BLEAddress) {
    let b = a.as_le_bytes();
    let t: u32 = match a.addr_type() {
        BLEAddressType::Public => 0,
        BLEAddressType::Random => 1,
        BLEAddressType::PublicID => 2,
        BLEAddressType::RandomID => 3,
    };
    ADDR_LO.store(u32::from_le_bytes([b[0], b[1], b[2], b[3]]), Ordering::Relaxed);
    ADDR_HI.store(u32::from(b[4]) | u32::from(b[5]) << 8 | t << 24, Ordering::Relaxed);
    ADDR_MAGIC.store(MAGIC, Ordering::Relaxed);
}

pub fn start(token: Option<String>, inputs: Sender<Input>) -> Sender<MicraMsg> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("micra".into())
        .stack_size(10 * 1024)
        .spawn(move || {
            let _task = crate::diag::register_task("micra");
            run(token, rx, inputs)
        })
        .expect("spawn micra thread");
    tx
}

/// What a visit came to.
enum Visit {
    Read(MicraStatus),
    Link(LinkState),
}

fn run(mut token: Option<String>, rx: Receiver<MicraMsg>, inputs: Sender<Input>) {
    let device = BLEDevice::take();
    let mut pending: Vec<MicraCmd> = Vec::new();
    let mut link = LinkState::NoToken;
    let mut next = Instant::now() + Duration::from_secs(3); // let the ShotStopper go first
    let mut last_end = Instant::now();
    // The last mode and coffee boiler logged (whole °C): one line per change,
    // so the logs show how the boiler cools in standby.
    let mut logged: Option<(Option<bool>, Option<u16>)> = None;
    let report = |l: LinkState, link: &mut LinkState| {
        if l != *link {
            *link = l;
            info!("Micra: {l:?}");
            let _ = inputs.send(Input::MicraLink(l));
        }
    };
    loop {
        let wait = next.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(MicraMsg::Token(t)) => {
                if t != token {
                    info!("Micra: token {}", if t.is_some() { "from the server" } else { "removed" });
                    token = t;
                    pending.clear();
                    next = Instant::now();
                    if token.is_none() {
                        report(LinkState::NoToken, &mut link);
                    }
                }
                continue;
            }
            Ok(MicraMsg::Cmd(c)) => {
                pending.push(c);
                next = Instant::now();
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(tok) = token.clone() else {
            next = Instant::now() + VISIT;
            continue;
        };
        // A battery run on the bench: the Micra belongs to the kitchen hub.
        if crate::soak::battery() {
            pending.clear();
            next = Instant::now() + VISIT;
            continue;
        }
        if SHOT_RUNNING.load(Ordering::Relaxed) && pending.is_empty() {
            next = Instant::now() + VISIT;
            continue;
        }
        let cmds = std::mem::take(&mut pending);
        let since = last_end.elapsed();
        if since < SETTLE {
            std::thread::sleep(SETTLE - since);
        }
        let outcome = block_on(visit(device, &tok, &cmds));
        last_end = Instant::now();
        next = Instant::now() + VISIT;
        match outcome {
            Ok(Visit::Read(s)) => {
                link = LinkState::Ok;
                let now = (s.on, s.coffee.map(|c| (c.current.max(0.0) + 0.5) as u16));
                if logged != Some(now) {
                    logged = Some(now);
                    let mode = match s.on {
                        Some(true) => "on",
                        Some(false) => "standby",
                        None => "mode unknown",
                    };
                    match s.coffee {
                        Some(c) => info!("Micra: {mode}, coffee boiler {:.1} / {:.1} °C", c.current, c.target),
                        None => info!("Micra: {mode}, no coffee boiler reading"),
                    }
                }
                let _ = inputs.send(Input::Micra(s));
            }
            Ok(Visit::Link(l)) => {
                if l == LinkState::TokenRejected {
                    next = Instant::now() + VISIT_REJECTED;
                }
                // Commands that could not go out wait for the next visit (soon).
                if l == LinkState::NotFound && !cmds.is_empty() {
                    next = Instant::now() + RETRY;
                    pending.extend(cmds);
                }
                report(l, &mut link);
            }
            Err(e) => {
                warn!("Micra: visit failed: {e}");
                if !cmds.is_empty() {
                    next = Instant::now() + RETRY;
                }
                pending.extend(cmds);
                report(LinkState::NotFound, &mut link);
            }
        }
    }
}

/// Look for the Micra's advertisement (it stops advertising while a client
/// holds it). Returns its address.
async fn find(device: &BLEDevice) -> Option<BLEAddress> {
    let _scan = crate::ble::SCAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let want = saved_addr();
    let mut scan = BLEScan::new();
    scan.active_scan(true)
        .interval(100)
        .window(99)
        .start(device, SCAN_MS, |dev, data| {
            let named = data.name().is_some_and(|n| n.starts_with(micra::NAME_PREFIX.as_bytes()));
            let known = want.is_some_and(|a| a == dev.addr());
            (named || known).then_some(dev.addr())
        })
        .await
        .ok()
        .flatten()
}

fn uuid(s: &str) -> BleUuid {
    BleUuid::from_uuid128_string(s).expect("valid UUID")
}

async fn visit(device: &BLEDevice, token: &str, cmds: &[MicraCmd]) -> Result<Visit, esp32_nimble::BLEError> {
    let Some(addr) = find(device).await else {
        return Ok(Visit::Link(LinkState::NotFound));
    };
    save_addr(&addr);
    let mut client = device.new_client();
    client.connect(&addr).await?;
    let result = session(&mut client, token, cmds).await;
    let _ = client.disconnect();
    result
}

async fn session(client: &mut BLEClient, token: &str, cmds: &[MicraCmd]) -> Result<Visit, esp32_nimble::BLEError> {
    let (read, command, auth, seed) = (uuid(micra::READ), uuid(micra::COMMAND), uuid(micra::AUTH), uuid(micra::CONFIG_SEED));
    // The service that holds the characteristics (found by them, not by its id).
    let services: Vec<BleUuid> = client.get_services().await?.map(|s| s.uuid()).collect();
    let mut home = None;
    let mut pairing = false;
    for svc in services {
        for c in client.get_service(svc).await?.get_characteristics().await? {
            if c.uuid() == auth {
                home = Some(svc);
            }
            if c.uuid() == seed {
                pairing = true;
            }
        }
    }
    let Some(svc) = home else {
        return Ok(Visit::Link(if pairing { LinkState::PairingMode } else { LinkState::NotFound }));
    };

    // Sign in: the token, then the auth characteristic reads 0x01.
    let s = client.get_service(svc).await?;
    let a = s.get_characteristic(auth).await?;
    a.write_value(token.as_bytes(), true).await?;
    let mut accepted = false;
    for i in 0..AUTH_TRIES {
        if i > 0 {
            esp_idf_svc::hal::delay::FreeRtos::delay_ms(AUTH_WAIT_MS);
        }
        if a.read_value().await?.first() == Some(&micra::AUTH_OK) {
            accepted = true;
            break;
        }
    }
    if !accepted {
        return Ok(Visit::Link(LinkState::TokenRejected));
    }

    for c in cmds {
        let mut msg = c.json().into_bytes();
        msg.push(0);
        let ch = client.get_service(svc).await?.get_characteristic(command).await?;
        ch.write_value(&msg, true).await?;
        let reply = ch.read_value().await?;
        if micra::reply_ok(&reply) {
            info!("Micra: {c:?} done");
        } else {
            warn!("Micra: {c:?} not taken: {:?}", String::from_utf8_lossy(micra::answer(&reply)));
        }
    }

    let mut status = MicraStatus::default();
    for name in micra::READS {
        let ch = client.get_service(svc).await?.get_characteristic(read).await?;
        let mut q = name.as_bytes().to_vec();
        q.push(0);
        ch.write_value(&q, true).await?;
        esp_idf_svc::hal::delay::FreeRtos::delay_ms(micra::READ_SETTLE_MS as u32);
        let v = ch.read_value().await?;
        status.take(name, &v);
    }
    Ok(Visit::Read(status))
}
