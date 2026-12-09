//! Wi-Fi, the hub API and the setup hotspot (milestone 7), in one thread.
//!
//! - Station mode with credentials from NVS (copied from `secrets.rs` on the
//!   first boot), reconnecting every 10 s; SNTP for the wall clock.
//! - `GET /hub/state` on connect, on every SSE `state` event (own thread on
//!   `GET /hub/events`) and every 5 minutes: beans, phone pick, time zone.
//! - The offline queue is uploaded in order; responses map to ack, reject,
//!   retry or "token wrong" as in docs/hub-api.md.
//! - The state and the beans' bag images are kept on LittleFS for the next
//!   boot (see `bags`).
//! - OTA: when idle, the signed manifest from the update host (a setting,
//!   `<host>/hub/manifest.json`, HTTPS then HTTP); a higher build is
//!   downloaded and verified in the background (see `ota`, `pull_core::update`).
//! - Setup: access point "PULL-setup" (WPA2, random password shown as QR),
//!   captive DNS and the form; saving stores the new settings in NVS.

use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use embedded_svc::http::client::Client;
use embedded_svc::http::{Headers, Method};
use embedded_svc::io::Write;
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::http::client::{Configuration as HttpCfg, EspHttpConnection};
use esp_idf_svc::http::server::{Configuration as ServerCfg, EspHttpServer};
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sntp::{EspSntp, SyncStatus};
use esp_idf_svc::sys;
use esp_idf_svc::ipv4;
use esp_idf_svc::netif::{EspNetif, NetifConfiguration, NetifStack};
use esp_idf_svc::wifi::{AccessPointConfiguration, AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi, WifiDriver, WifiEvent};
use log::{info, warn};
use pull_core::api::{self, HubState, Outcome};
use pull_core::hub::{HotspotEvent, Input};
use pull_core::setup;
use pull_core::update::{self, Manifest};

use crate::bags;
use crate::ota;
use crate::reed::now_ms;
use crate::settings::Settings;
use crate::store::{self, SharedQueue};

pub const KEY_SSID: &str = "wifi_ssid";
pub const KEY_PASS: &str = "wifi_pass";
pub const KEY_SERVER: &str = "server";
pub const KEY_TOKEN: &str = "token";
pub const KEY_UPDATES: &str = "updates";
/// The last `logs_wanted` the hub answered (unix seconds, as text).
const KEY_LOGS_AT: &str = "logs_at";
/// Uploads per "Get logs" in one boot before the hub gives up on it (the
/// server allows 30 an hour; a new boot or a new request tries again).
const LOGS_TRIES: u8 = 3;

const HOTSPOT_SSID: &str = "PULL-setup";
/// The latest PMU reading (`api::pack_battery`), set by main's PMU poll and sent
/// with every request as `X-Battery` / `X-Power`: no I2C read per request.
static BATTERY: AtomicU16 = AtomicU16::new(api::UNKNOWN_BATTERY);

/// Main's PMU poll: the reading the next requests report.
pub fn set_battery(percent: Option<u8>, power: Option<pull_core::ui::Power>) {
    BATTERY.store(api::pack_battery(percent, power), Ordering::Relaxed);
}
const STATE_EVERY_MS: u64 = 5 * 60_000;
const FIRMWARE_EVERY_MS: u64 = 6 * 3_600_000;
const RECONNECT_MS: u64 = 10_000;

/// From the main loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetCmd {
    StartHotspot,
    StopHotspot,
    /// Download the available update into the other slot (the hub is going
    /// to sleep); answered with `NetEvent::UpdateDownloaded`.
    DownloadUpdate,
    /// Change pre-brewing / pre-infusion (`PUT /hub/machine/pre-extraction`);
    /// answered with `Input::PreExtractionSet` or `Input::PreExtractionFailed`.
    PreExtraction(pull_core::preext::PreChange),
    /// Send the log to the server now (`POST /hub/logs`, the reason given).
    SendLogs(String),
}

/// To the main loop: hub inputs and facts for the Info page.
#[derive(Debug, Clone, PartialEq)]
pub enum NetEvent {
    Input(Input),
    Wifi { ssid: Option<String>, rssi: i8, ip: Option<String> },
    Server { host: String, error: Option<String> },
    /// A newer signed build is on the update host (not downloaded yet).
    UpdateAvailable(String),
    /// The download asked for with `NetCmd::DownloadUpdate` ended.
    UpdateDownloaded(bool),
    /// The hub's time zone rule from the server (POSIX TZ, "" = none).
    TimeZone(String),
    /// SNTP set the system clock (the server may still be unreachable).
    SntpSynced,
    /// The Micra's Bluetooth token from the server (`None`: none set up).
    MicraToken(Option<String>),
}

#[derive(Debug, Clone, Default)]
struct Creds {
    ssid: String,
    pass: String,
    server: String,
    token: String,
    /// Update host ("https://updates.example.com"); empty: no update checks.
    updates: String,
}

impl Creds {
    fn load(s: &Settings) -> Creds {
        Creds {
            ssid: s.get_str(KEY_SSID).unwrap_or_default(),
            pass: s.get_str(KEY_PASS).unwrap_or_default(),
            server: s.get_str(KEY_SERVER).unwrap_or_default(),
            token: s.get_str(KEY_TOKEN).unwrap_or_default(),
            updates: s.get_str(KEY_UPDATES).unwrap_or_default(),
        }
    }
}

/// On the first boot, copy `secrets.rs` into NVS. The update host is copied
/// on its own when none is stored (hubs set up before it existed).
pub fn seed_from_secrets(s: &mut Settings) {
    mod secrets {
        include!(concat!(env!("OUT_DIR"), "/secrets.rs"));
    }
    if s.get_str(KEY_UPDATES).is_none() && !secrets::UPDATES_URL.is_empty() {
        s.set_str(KEY_UPDATES, secrets::UPDATES_URL);
    }
    // Same for the server: a hub set up without one gets it from a later
    // cable flash (images on the update host carry no secrets).
    // PULL_FORCE_SERVER=1 at build time (a bench board moved to another
    // server): the secrets' server replaces a different stored one.
    let stored = s.get_str(KEY_SERVER).unwrap_or_default();
    let force = env!("PULL_FORCE_SERVER") == "1" && stored != secrets::SERVER_URL;
    if (stored.is_empty() || force) && s.get_str(KEY_SSID).is_some() && !secrets::SERVER_URL.is_empty() {
        info!("server settings from secrets.rs");
        s.set_str(KEY_SERVER, secrets::SERVER_URL);
        s.set_str(KEY_TOKEN, secrets::HUB_TOKEN);
    }
    if s.get_str(KEY_SSID).is_some() || secrets::WIFI_SSID.is_empty() {
        return;
    }
    info!("first boot: Wi-Fi and server settings from secrets.rs");
    s.set_str(KEY_SSID, secrets::WIFI_SSID);
    s.set_str(KEY_PASS, secrets::WIFI_PASSWORD);
    s.set_str(KEY_SERVER, secrets::SERVER_URL);
    s.set_str(KEY_TOKEN, secrets::HUB_TOKEN);
}

pub struct Shared {
    pub queue: SharedQueue,
    /// Completed cleaning runs for the care log (their own file, `store`).
    pub care: SharedQueue,
    /// A shot is running: no OTA download, no hotspot changes.
    pub busy: AtomicBool,
    /// The hub is in use again: stop a running update download.
    pub cancel: AtomicBool,
}

pub fn start(modem: Modem<'static>, sysloop: EspSystemEventLoop, nvs: EspDefaultNvsPartition, shared: Arc<Shared>, events: Sender<NetEvent>) -> Sender<NetCmd> {
    let (tx, rx) = channel();
    thread::Builder::new()
        .name("net".into())
        .stack_size(16 * 1024)
        .spawn(move || {
            let _task = crate::diag::register_task("net");
            if let Err(e) = run(modem, sysloop, nvs, shared, events, rx) {
                warn!("net thread ended: {e}");
            }
        })
        .expect("spawn net thread");
    tx
}

fn http_cfg(timeout: Duration) -> HttpCfg<'static> {
    HttpCfg {
        timeout: Some(timeout),
        buffer_size: Some(2048),
        crt_bundle_attach: Some(sys::esp_crt_bundle_attach),
        ..Default::default()
    }
}

/// One request; returns the status and the (small) body.
fn call(creds: &Creds, method: Method, path: &str, body: Option<&str>) -> Result<(u16, Vec<u8>), String> {
    call_limit(creds, method, path, body, 64 * 1024)
}

/// GET a bag image (`/hub/beans/{id}/image?v=…`): the body of a 200, else an error.
fn fetch_image(creds: &Creds, path: &str) -> Result<Vec<u8>, String> {
    match call_limit(creds, Method::Get, path, None, pull_core::bag::MAX_PNG_BYTES)? {
        (200, b) if b.len() <= pull_core::bag::MAX_PNG_BYTES => Ok(b),
        (200, _) => Err("image too big".into()),
        (s, _) => Err(format!("HTTP {s}")),
    }
}

/// One request; reads at most a little over `max` bytes of the response.
fn call_limit(creds: &Creds, method: Method, path: &str, body: Option<&str>, max: usize) -> Result<(u16, Vec<u8>), String> {
    let conn = EspHttpConnection::new(&http_cfg(Duration::from_secs(15))).map_err(|e| e.to_string())?;
    let mut client = Client::wrap(conn);
    let url = format!("{}{}", creds.server, path);
    let auth = format!("Bearer {}", creds.token);
    let len = body.map(|b| b.len().to_string());
    let mut headers = vec![("Authorization", auth.as_str()), ("X-Firmware-Version", ota::version())];
    let (battery, power) = api::battery_headers(BATTERY.load(Ordering::Relaxed));
    if let Some(b) = &battery {
        headers.push(("X-Battery", b.as_str()));
    }
    if let Some(p) = power {
        headers.push(("X-Power", p));
    }
    if let Some(l) = &len {
        headers.push(("Content-Type", "application/json"));
        headers.push(("Content-Length", l.as_str()));
    }
    let mut req = client.request(method, &url, &headers).map_err(|e| e.to_string())?;
    if let Some(b) = body {
        req.write_all(b.as_bytes()).map_err(|e| format!("{e:?}"))?;
        req.flush().map_err(|e| format!("{e:?}"))?;
    }
    let mut resp = req.submit().map_err(|e| e.to_string())?;
    let status = resp.status();
    let mut out = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("{e:?}"))?;
        if n == 0 || out.len() > max {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok((status, out))
}

/// Plain text to the server (the hub's log): status code only.
fn post_text(creds: &Creds, path: &str, body: &[u8], reason: &str) -> Result<u16, String> {
    let conn = EspHttpConnection::new(&http_cfg(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    let mut client = Client::wrap(conn);
    let url = format!("{}{}", creds.server, path);
    let auth = format!("Bearer {}", creds.token);
    let len = body.len().to_string();
    let build = ota::build().to_string();
    // SAFETY: plain ESP-IDF call.
    let up = (unsafe { sys::esp_timer_get_time() } / 1000).to_string();
    let headers = [
        ("Authorization", auth.as_str()),
        ("X-Firmware-Version", ota::version()),
        ("Content-Type", "text/plain; charset=utf-8"),
        ("Content-Length", len.as_str()),
        ("X-Pull-Reason", reason),
        ("X-Pull-Build", build.as_str()),
        ("X-Pull-Uptime-Ms", up.as_str()),
    ];
    let mut req = client.request(Method::Post, &url, &headers).map_err(|e| e.to_string())?;
    req.write_all(body).map_err(|e| format!("{e:?}"))?;
    req.flush().map_err(|e| format!("{e:?}"))?;
    let resp = req.submit().map_err(|e| e.to_string())?;
    Ok(resp.status())
}

struct Net {
    wifi: BlockingWifi<EspWifi<'static>>,
    settings: Settings,
    creds: Creds,
    shared: Arc<Shared>,
    events: Sender<NetEvent>,
    sntp: Option<EspSntp<'static>>,
    clock_sent: bool,
    refresh: Arc<AtomicBool>,
    sse_started: bool,
    next_state: u64,
    /// The care target from live state for the current server and token.
    care_machine: Option<String>,
    /// Version of the state saved for the next boot.
    saved_version: Option<String>,
    next_firmware: u64,
    synced_run: u32,
    unauthorized: bool,
    /// A wanted build on the update host (verified manifest, the scheme that worked).
    available: Option<(Manifest, &'static str)>,
    /// The version already written to the other slot (from an earlier
    /// download): installs without downloading again.
    downloaded: Option<String>,
    hotspot: Option<Hotspot>,
    /// The last "Get logs" answered (the server's `logs_wanted`, stored).
    logs_answered: Option<i64>,
    /// The request being tried and how often (this boot).
    logs_tries: (i64, u8),
    /// After a crash restart: send the log once the server answers.
    crash_log: bool,
}

/// Nearby networks for the setup page, shared with its HTTP handlers.
#[derive(Default)]
struct Scan {
    networks: Vec<setup::Network>,
    scanning: bool,
    /// The page asked for a (new) scan; the net thread runs it.
    wanted: bool,
}

type SharedScan = Arc<Mutex<Scan>>;

struct Hotspot {
    _server: EspHttpServer<'static>,
    scan: SharedScan,
    dns_running: Arc<AtomicBool>,
    _sub: esp_idf_svc::eventloop::EspSubscription<'static, esp_idf_svc::eventloop::System>,
    saved: Receiver<setup::SetupForm>,
}

fn run(modem: Modem<'static>, sysloop: EspSystemEventLoop, nvs: EspDefaultNvsPartition, shared: Arc<Shared>, events: Sender<NetEvent>, cmds: Receiver<NetCmd>) -> Result<(), sys::EspError> {
    let mut settings = Settings::open(nvs.clone())?;
    seed_from_secrets(&mut settings);
    let creds = Creds::load(&settings);
    // The setup hotspot hands out the hub itself as DNS server (the default is
    // 8.8.8.8, unreachable there): phones' connectivity checks then reach the
    // captive DNS and the setup page opens by itself.
    let router = ipv4::RouterConfiguration::default();
    let ap_netif = EspNetif::new_with_conf(&NetifConfiguration {
        ip_configuration: Some(ipv4::Configuration::Router(ipv4::RouterConfiguration {
            dns: Some(router.subnet.gateway),
            secondary_dns: None,
            ..router
        })),
        ..NetifConfiguration::wifi_default_router()
    })?;
    let driver = WifiDriver::new(modem, sysloop.clone(), Some(nvs))?;
    let wifi = EspWifi::wrap_all(driver, EspNetif::new(NetifStack::Sta)?, ap_netif)?;
    let wifi = BlockingWifi::wrap(wifi, sysloop.clone())?;
    let downloaded = settings.get_str(ota::READY_VERSION);
    if let Some(v) = &downloaded {
        let _ = events.send(NetEvent::UpdateAvailable(v.clone()));
    }
    let mut net = Net {
        wifi,
        settings,
        creds,
        shared,
        events,
        sntp: None,
        clock_sent: false,
        refresh: Arc::new(AtomicBool::new(true)),
        sse_started: false,
        next_state: 0,
        care_machine: None,
        saved_version: None,
        next_firmware: 0,
        synced_run: 0,
        unauthorized: false,
        available: None,
        downloaded,
        hotspot: None,
        logs_answered: None,
        logs_tries: (0, 0),
        crash_log: crate::logs::after_crash(),
    };
    net.logs_answered = net.settings.get_str(KEY_LOGS_AT).and_then(|v| v.parse().ok());
    net.configure_station()?;
    let mut next_connect = 0;
    loop {
        while let Ok(c) = cmds.try_recv() {
            match c {
                NetCmd::StartHotspot => net.start_hotspot(&sysloop),
                NetCmd::StopHotspot => net.stop_hotspot(),
                NetCmd::DownloadUpdate => net.download_update(),
                NetCmd::PreExtraction(c) => net.put_pre_extraction(c),
                NetCmd::SendLogs(reason) => {
                    net.send_logs(&reason);
                }
            }
        }
        // Wi-Fi is being stopped for deep sleep (another thread): no more
        // connects or requests, they would only fail ("Wi-Fi not started").
        if crate::power::GOING_TO_SLEEP.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(200));
            continue;
        }
        net.poll_hotspot();
        net.poll_scan();
        let connected = net.wifi.is_connected().unwrap_or(false);
        ota::WIFI_OK.store(connected, Ordering::SeqCst);
        // Not while the setup hotspot is up: a connect attempt scans all
        // channels and takes the hotspot's radio with it.
        if !connected && net.hotspot.is_none() && now_ms() >= next_connect && !net.creds.ssid.is_empty() {
            next_connect = now_ms() + RECONNECT_MS;
            net.connect();
        }
        if connected && !net.creds.server.is_empty() {
            net.sync();
        }
        if connected {
            net.poll_updates();
        }
        thread::sleep(Duration::from_millis(200));
    }
}

impl Net {
    fn send(&self, e: NetEvent) {
        let _ = self.events.send(e);
    }

    fn client_cfg(&self) -> ClientConfiguration {
        ClientConfiguration {
            ssid: self.creds.ssid.as_str().try_into().unwrap_or_default(),
            password: self.creds.pass.as_str().try_into().unwrap_or_default(),
            auth_method: if self.creds.pass.is_empty() { AuthMethod::None } else { AuthMethod::WPA2Personal },
            ..Default::default()
        }
    }

    fn configure_station(&mut self) -> Result<(), sys::EspError> {
        self.wifi.set_configuration(&Configuration::Client(self.client_cfg()))?;
        self.wifi.start()
    }

    fn connect(&mut self) {
        info!("Wi-Fi: connecting to '{}'", self.creds.ssid);
        let r = self.wifi.connect().and_then(|_| self.wifi.wait_netif_up());
        match r {
            Ok(()) => {
                let ip = self.wifi.wifi().sta_netif().get_ip_info().ok().map(|i| i.ip.to_string());
                let mut ap: sys::wifi_ap_record_t = Default::default();
                // SAFETY: plain ESP-IDF query into a local record.
                let rssi = if unsafe { sys::esp_wifi_sta_get_ap_info(&mut ap) } == sys::ESP_OK { ap.rssi } else { 0 };
                info!("Wi-Fi: connected, {ip:?}, {rssi} dBm");
                self.send(NetEvent::Wifi { ssid: Some(self.creds.ssid.clone()), rssi, ip });
                if self.sntp.is_none() {
                    self.sntp = EspSntp::new_default().ok();
                }
                self.refresh.store(true, Ordering::SeqCst);
                self.start_sse();
            }
            Err(e) => {
                warn!("Wi-Fi: connect failed: {e}");
                self.send(NetEvent::Wifi { ssid: None, rssi: 0, ip: None });
            }
        }
    }

    /// SSE listener in its own thread: sets `refresh` on every `state` event.
    fn start_sse(&mut self) {
        if self.sse_started || self.creds.server.is_empty() {
            return;
        }
        self.sse_started = true;
        let (creds, refresh) = (self.creds.clone(), self.refresh.clone());
        let _ = thread::Builder::new().name("sse".into()).stack_size(8 * 1024).spawn(move || {
            let _task = crate::diag::register_task("sse");
            loop {
                if let Err(e) = listen(&creds, &refresh) {
                    if crate::power::GOING_TO_SLEEP.load(Ordering::SeqCst) {
                        info!("SSE: closed for sleep ({e})");
                    } else {
                        warn!("SSE: {e}");
                    }
                }
                thread::sleep(Duration::from_secs(5));
            }
        });
    }

    fn sync(&mut self) {
        let t = now_ms();
        // Wall clock: SNTP once it has synced (the state also carries server_time).
        if !self.clock_sent && self.sntp.as_ref().is_some_and(|s| s.get_sync_status() == SyncStatus::Completed) {
            self.clock_sent = true;
            info!("SNTP: time set");
            self.send(NetEvent::SntpSynced);
        }
        if self.refresh.swap(false, Ordering::SeqCst) || t >= self.next_state {
            self.next_state = t + STATE_EVERY_MS;
            self.fetch_state();
        }
        if !self.unauthorized {
            self.upload();
        }
    }

    /// Every 6 h while idle, until an update is downloaded.
    fn poll_updates(&mut self) {
        let t = now_ms();
        let known = self.available.is_some() || self.downloaded.is_some();
        if t >= self.next_firmware && !self.shared.busy.load(Ordering::SeqCst) && !known && !self.creds.updates.is_empty() {
            self.next_firmware = t + FIRMWARE_EVERY_MS;
            self.check_firmware();
        }
    }

    fn server_status(&self, error: Option<String>) {
        self.send(NetEvent::Server { host: api::host_of(&self.creds.server), error: error.clone() });
        self.send(NetEvent::Input(Input::Server(error.is_none())));
    }

    fn fetch_state(&mut self) {
        self.care_machine = None;
        match call(&self.creds, Method::Get, "/hub/state", None) {
            Ok((200, body)) => match HubState::parse(&body) {
                Ok(st) => {
                    self.unauthorized = false;
                    self.care_machine = st.machine_id().map(str::to_owned);
                    self.server_status(None);
                    // The rule first: main works the offset out from it.
                    self.send(NetEvent::TimeZone(st.tz.clone()));
                    self.send(NetEvent::Input(Input::WallClock { unix: st.server_time, tz_offset_s: st.tz_offset_s }));
                    self.send(NetEvent::Input(Input::Beans { beans: st.beans(), pick: st.pick() }));
                    self.send(NetEvent::MicraToken(st.micra_token()));
                    self.send(NetEvent::Input(Input::PreExtraction(st.pre_extraction())));
                    self.send(NetEvent::Input(Input::Care(st.care())));
                    if self.saved_version.as_deref() != Some(st.version.as_str()) {
                        bags::save_state(&body);
                        self.saved_version = Some(st.version.clone());
                    }
                    bags::sync(&st.images(), |path| fetch_image(&self.creds, path), |i| self.send(NetEvent::Input(i)));
                    // Answered (stored) only once the server took the log: it
                    // keeps asking until then, so a cut-off upload (the hub
                    // went to sleep mid-send, 2026-11-30) is tried again at
                    // the next state fetch, up to LOGS_TRIES times per request.
                    if let Some(t) = st.logs_wanted.filter(|t| self.logs_answered.is_none_or(|a| *t > a)) {
                        let tries = if self.logs_tries.0 == t { self.logs_tries.1 } else { 0 };
                        if tries < LOGS_TRIES {
                            self.logs_tries = (t, tries + 1);
                            if self.send_logs("request") {
                                self.logs_answered = Some(t);
                                self.settings.set_str(KEY_LOGS_AT, &t.to_string());
                            }
                        }
                    }
                    if std::mem::take(&mut self.crash_log) && self.send_logs("crash") {
                        crate::logs::core_dump_sent();
                    }
                }
                Err(e) => self.server_status(Some(format!("bad state: {e}"))),
            },
            Ok((401 | 403, _)) => {
                self.unauthorized = true;
                self.server_status(Some("token rejected".into()));
            }
            Ok((s, _)) => self.server_status(Some(format!("HTTP {s}"))),
            Err(e) => self.server_status(Some(short_error(&e))),
        }
    }

    /// `POST /hub/logs` (`docs/hub-api.md`); true when the server took it.
    /// A request is retried at the next state fetch (see `fetch_state`).
    fn send_logs(&mut self, reason: &str) -> bool {
        let micra = self.settings.get_str(crate::settings::MICRA_TOKEN).unwrap_or_default();
        let body = crate::logs::collect(reason, &[&self.creds.pass, &self.creds.token, &micra]);
        let res = post_text(&self.creds, "/hub/logs", &body, reason);
        match &res {
            Ok(201) => info!("logs sent ({reason}, {} bytes)", body.len()),
            Ok(s) => warn!("logs ({reason}): HTTP {s}"),
            Err(e) => warn!("logs ({reason}): {e}"),
        }
        matches!(res, Ok(201))
    }

    /// Not queued: a setting change is only worth sending now (the server
    /// answers once La Marzocco shows it, up to 10 s).
    fn put_pre_extraction(&mut self, c: pull_core::preext::PreChange) {
        let body = c.json();
        let res = call(&self.creds, Method::Put, "/hub/machine/pre-extraction", Some(&body));
        let (status, bytes) = match &res {
            Ok((s, b)) => (Some(*s), b.as_slice()),
            Err(_) => (None, &[][..]),
        };
        match pull_core::preext::put_outcome(status, bytes) {
            Ok(p) => {
                info!("pre-extraction: {c:?} done");
                self.send(NetEvent::Input(Input::PreExtractionSet(p)));
            }
            Err(e) => {
                warn!("pre-extraction: {c:?} failed: {e:?} ({:?})", res.as_ref().map(|(s, _)| *s));
                self.send(NetEvent::Input(Input::PreExtractionFailed(e)));
            }
        }
    }

    fn upload(&mut self) {
        // Shots first; the cleaning runs once those are through.
        if self.upload_from(false) {
            self.upload_from(true);
        }
        // Report the shots uploaded in this run ("N shots synced").
        let empty = self.shared.queue.lock().map(|q| q.is_empty()).unwrap_or(false);
        if empty && self.synced_run > 0 {
            let n = std::mem::take(&mut self.synced_run);
            self.send(NetEvent::Input(Input::Synced(n)));
        }
    }

    /// Send what is due from the shot queue or (`care`) the cleaning runs.
    /// False when it stopped on an error (retry later).
    fn upload_from(&mut self, care: bool) -> bool {
        let now = now_ms();
        let queue = if care { self.shared.care.clone() } else { self.shared.queue.clone() };
        let save = |f: &dyn Fn(&mut pull_core::queue::Queue)| if care { store::with_care(&queue, |q| f(q)) } else { store::with(&queue, |q| f(q)) };
        loop {
            let Some(op) = queue.lock().unwrap_or_else(|e| e.into_inner()).next(now).cloned() else { break };
            let req = if care {
                let Some(machine_id) = self.care_machine.as_deref() else { return false };
                api::care_request(&op, machine_id)
            } else {
                api::request(&op)
            };
            let method = match req.method {
                api::Method::Post => Method::Post,
                api::Method::Patch => Method::Patch,
            };
            let res = call(&self.creds, method, &req.path, Some(&req.body));
            let status = res.as_ref().ok().map(|(s, _)| *s);
            if care && api::care_needs_state(status) {
                warn!("care upload paused: {res:?}");
                save(&|q| q.failed(now));
                self.care_machine = None;
                self.next_state = 0;
                return false;
            }
            let outcome = api::outcome(status);
            match outcome {
                Outcome::Ack => {
                    let was_create = matches!(op, pull_core::queue::Op::Create(_));
                    save(&|q| q.ack());
                    if was_create {
                        self.synced_run += 1;
                    }
                }
                Outcome::Reject => {
                    warn!("server rejected {}: {res:?}", req.path);
                    save(&|q| q.reject());
                }
                Outcome::Unauthorized => {
                    self.unauthorized = true;
                    self.server_status(Some("token rejected".into()));
                    return false;
                }
                Outcome::Retry => {
                    save(&|q| q.failed(now));
                    let err = match &res {
                        Ok((s, _)) => format!("HTTP {s}"),
                        Err(e) => short_error(e),
                    };
                    self.server_status(Some(err));
                    return false;
                }
            }
        }
        true
    }

    fn check_firmware(&mut self) {
        let (m, scheme) = match self.fetch_manifest() {
            Ok(x) => x,
            Err(e) => return warn!("update check: {e}"),
        };
        let blocked = ota::blocked(&self.settings);
        let blocked_text = blocked.map_or(String::new(), |b| format!(", {} blocked", update::version_of(b)));
        info!("OTA: host has {}, running {}{blocked_text}", m.version, ota::version());
        if !update::wanted(&m, ota::build(), blocked) {
            return;
        }
        // Only the manifest now: the image downloads when the hub goes to
        // sleep (flash writes stall the UI; then nobody is looking).
        info!("OTA: {} available, downloads at the next sleep", m.version);
        self.send(NetEvent::UpdateAvailable(m.version.clone()));
        self.available = Some((m, scheme));
    }

    /// `NetCmd::DownloadUpdate`: write the available build into the other
    /// slot and verify it. A shot or a touch cancels it (`Shared`).
    fn download_update(&mut self) {
        self.shared.cancel.store(false, Ordering::SeqCst);
        if self.downloaded.is_some() {
            return self.send(NetEvent::UpdateDownloaded(true));
        }
        let Some((m, scheme)) = self.available.clone() else {
            warn!("OTA: nothing to download");
            return self.send(NetEvent::UpdateDownloaded(false));
        };
        info!("OTA: downloading {} ({} bytes)", m.version, m.size);
        let ok = match self.download(&m, scheme) {
            Ok(()) => {
                self.settings.set_str(ota::READY_VERSION, &m.version);
                self.settings.set_u32(ota::READY_BUILD, m.build);
                self.downloaded = Some(m.version);
                true
            }
            Err(e) => {
                warn!("OTA download: {e}");
                false
            }
        };
        self.send(NetEvent::UpdateDownloaded(ok));
    }

    /// The verified manifest and the scheme that worked ("https" or "http").
    /// Falls back to HTTP when HTTPS fails to connect: the signature, not
    /// the connection, makes an image trusted.
    fn fetch_manifest(&self) -> Result<(Manifest, &'static str), String> {
        let mut last = "no update host".to_string();
        for url in update::urls(&self.creds.updates, "manifest.json") {
            let scheme = if url.starts_with("https:") { "https" } else { "http" };
            match get(&url, Duration::from_secs(15), |resp| {
                let mut body = Vec::new();
                let mut buf = [0u8; 512];
                loop {
                    let n = resp.read(&mut buf).map_err(|e| format!("{e:?}"))?;
                    if n == 0 {
                        return Ok(body);
                    }
                    if body.len() + n > 4096 {
                        return Err("manifest too big".into());
                    }
                    body.extend_from_slice(&buf[..n]);
                }
            }) {
                Ok(body) => return Manifest::verified(&body, ota::PUBLIC_KEY).map(|m| (m, scheme)).map_err(|e| e.to_string()),
                Err(Fetch::Status(s)) => return Err(format!("{url}: HTTP {s}")),
                Err(Fetch::Failed(e)) => last = format!("{url}: {e}"),
            }
        }
        Err(last)
    }

    fn download(&self, m: &Manifest, scheme: &str) -> Result<(), String> {
        let url = update::urls(&self.creds.updates, &m.file)
            .into_iter()
            .find(|u| u.starts_with(&format!("{scheme}://")))
            .ok_or("no image URL")?;
        let r = get(&url, Duration::from_secs(30), |resp| {
            match resp.content_len() {
                Some(len) if len != m.size => return Err(format!("size {len}, expected {}", m.size)),
                None => return Err("no Content-Length".into()),
                _ => {}
            }
            ota::download(|buf| resp.read(buf).map_err(|e| format!("{e:?}")), m.size, &m.sha256, &self.shared.busy, &self.shared.cancel)
        });
        r.map_err(|e| match e {
            Fetch::Status(s) => format!("{url}: HTTP {s}"),
            Fetch::Failed(e) => format!("{url}: {e}"),
        })
    }

    // ---- setup hotspot ----

    fn start_hotspot(&mut self, sysloop: &EspSystemEventLoop) {
        if self.hotspot.is_some() {
            return;
        }
        let mut random = [0u8; 8];
        // SAFETY: fills the buffer from the hardware RNG.
        unsafe { sys::esp_fill_random(random.as_mut_ptr().cast(), random.len()) };
        let password = setup::hotspot_password(random);
        // A station still trying to connect refuses a new configuration
        // (ESP_ERR_WIFI_STATE): stop trying first (an error just means it
        // was not connecting).
        let connected = self.wifi.is_connected().unwrap_or(false);
        if !connected {
            // SAFETY: plain ESP-IDF call; Wi-Fi is started.
            let _ = unsafe { sys::esp_wifi_disconnect() };
        }
        let ap = AccessPointConfiguration {
            ssid: HOTSPOT_SSID.try_into().unwrap_or_default(),
            password: password.as_str().try_into().unwrap_or_default(),
            auth_method: AuthMethod::WPA2Personal,
            max_connections: 2,
            channel: self.current_channel(),
            ..Default::default()
        };
        let mut tries = 0;
        while let Err(e) = self.wifi.set_configuration(&Configuration::Mixed(self.client_cfg(), ap.clone())) {
            tries += 1;
            warn!("hotspot: {e} (try {tries})");
            if tries == 3 {
                return self.hotspot_failed();
            }
            thread::sleep(Duration::from_millis(500));
        }
        // A phone that leaves without signing off (iPhones go quiet) is only
        // dropped after this; the default is 300 s, the whole session.
        // SAFETY: plain ESP-IDF call; Wi-Fi is started in Mixed mode above.
        let rc = unsafe { sys::esp_wifi_set_inactive_time(sys::wifi_interface_t_WIFI_IF_AP, 20) };
        if rc != sys::ESP_OK {
            warn!("hotspot inactive time: {rc}");
        }
        let ap_ip = self.wifi.wifi().ap_netif().get_ip_info().map(|i| i.ip.octets()).unwrap_or([192, 168, 71, 1]);
        let (saved_tx, saved_rx) = channel();
        // First scan right away, before a phone has joined.
        let scan: SharedScan = Arc::new(Mutex::new(Scan { wanted: true, ..Default::default() }));
        let location = self.settings.get_str(crate::settings::LOCATION).unwrap_or_default();
        crate::log_ram("hotspot");
        let server = match portal(self.creds.clone(), location, saved_tx, scan.clone()) {
            Ok(s) => s,
            Err(e) => {
                warn!("hotspot server: {e}");
                return self.hotspot_failed();
            }
        };
        let dns_running = Arc::new(AtomicBool::new(true));
        let running = dns_running.clone();
        let _ = thread::Builder::new().name("dns".into()).stack_size(4096).spawn(move || dns(ap_ip, &running));
        let events = self.events.clone();
        let sub = sysloop.subscribe::<WifiEvent, _>(move |e| {
            let phone = match e {
                WifiEvent::ApStaConnected(_) => Some(true),
                WifiEvent::ApStaDisconnected(_) => Some(false),
                _ => None,
            };
            if let Some(p) = phone {
                let _ = events.send(NetEvent::Input(Input::Hotspot(HotspotEvent::Phone(p))));
            }
        });
        let Ok(sub) = sub else {
            warn!("hotspot: event subscription failed");
            dns_running.store(false, Ordering::SeqCst);
            return self.hotspot_failed();
        };
        info!("hotspot '{HOTSPOT_SSID}' up at {ap_ip:?}");
        self.send(NetEvent::Input(Input::Hotspot(HotspotEvent::Up { ssid: HOTSPOT_SSID.into(), password })));
        self.hotspot = Some(Hotspot { _server: server, scan, dns_running, _sub: sub, saved: saved_rx });
    }

    /// The hotspot did not start: back to station only, and tell the hub.
    fn hotspot_failed(&mut self) {
        if let Err(e) = self.wifi.set_configuration(&Configuration::Client(self.client_cfg())) {
            warn!("hotspot: back to station: {e}");
        }
        self.send(NetEvent::Input(Input::Hotspot(HotspotEvent::Failed)));
    }

    fn current_channel(&self) -> u8 {
        let mut ap: sys::wifi_ap_record_t = Default::default();
        // SAFETY: plain ESP-IDF query into a local record.
        if unsafe { sys::esp_wifi_sta_get_ap_info(&mut ap) } == sys::ESP_OK {
            ap.primary
        } else {
            6
        }
    }

    fn poll_hotspot(&mut self) {
        let form = match &self.hotspot {
            Some(h) => h.saved.try_recv().ok(),
            None => None,
        };
        let Some(f) = form else { return };
        for (key, val) in [(KEY_SSID, &f.ssid), (KEY_PASS, &f.password), (KEY_SERVER, &f.server), (KEY_TOKEN, &f.token), (KEY_UPDATES, &f.updates)] {
            if let Some(v) = val {
                self.settings.set_str(key, v);
            }
        }
        if let Some((lat, lon)) = f.location {
            self.settings.set_str(crate::settings::LOCATION, &format!("{lat},{lon}"));
            info!("location set: {lat},{lon}");
            self.send(NetEvent::Input(Input::Location { lat, lon }));
        }
        self.creds = Creds::load(&self.settings);
        self.unauthorized = false;
        self.care_machine = None;
        self.next_state = 0;
        self.next_firmware = 0; // check the (maybe new) update host
        self.sse_started = false; // restart with the new settings
        info!("setup saved: Wi-Fi '{}', server '{}'", self.creds.ssid, self.creds.server);
        self.send(NetEvent::Input(Input::Hotspot(HotspotEvent::Saved)));
        // The hub answers with StopHotspot; give the phone time to show "Saved".
        thread::sleep(Duration::from_secs(2));
    }

    /// Run a scan the setup page asked for (blocks this thread for 2-4 s;
    /// the access point leaves its channel briefly while scanning).
    fn poll_scan(&mut self) {
        let Some(scan) = self.hotspot.as_ref().map(|h| h.scan.clone()) else { return };
        {
            let mut g = scan.lock().unwrap_or_else(|e| e.into_inner());
            if !g.wanted {
                return;
            }
            g.wanted = false;
            g.scanning = true;
        }
        let found = self.wifi.scan();
        let mut g = scan.lock().unwrap_or_else(|e| e.into_inner());
        g.scanning = false;
        match found {
            Ok(aps) => {
                let raw = aps
                    .into_iter()
                    .map(|a| setup::Network {
                        ssid: a.ssid.as_str().to_owned(),
                        rssi: a.signal_strength,
                        secure: !matches!(a.auth_method, None | Some(AuthMethod::None)),
                    })
                    .collect();
                g.networks = setup::tidy_networks(raw);
                info!("scan: {} network(s)", g.networks.len());
            }
            Err(e) => warn!("scan failed: {e}"),
        }
    }

    fn stop_hotspot(&mut self) {
        let Some(h) = self.hotspot.take() else { return };
        h.dns_running.store(false, Ordering::SeqCst);
        drop(h);
        let _ = self.wifi.disconnect();
        if let Err(e) = self.wifi.set_configuration(&Configuration::Client(self.client_cfg())) {
            warn!("back to station mode: {e}");
        }
        // The station must be running for the next connect (a mode change can
        // leave the driver stopped: "Wi-Fi: connect failed: ESP_ERR_WIFI_NOT_STARTED").
        if !self.wifi.is_started().unwrap_or(true) {
            if let Err(e) = self.wifi.start() {
                warn!("back to station mode: start: {e}");
            }
        }
        info!("hotspot stopped");
    }
}

enum Fetch {
    /// The server answered, but not with 200.
    Status(u16),
    /// No answer (connect, TLS, timeout), or `read` failed.
    Failed(String),
}

/// GET `url` without credentials (the update host); `read` gets a 200 response.
fn get<T>(url: &str, timeout: Duration, read: impl FnOnce(&mut embedded_svc::http::client::Response<&mut EspHttpConnection>) -> Result<T, String>) -> Result<T, Fetch> {
    let conn = EspHttpConnection::new(&http_cfg(timeout)).map_err(|e| Fetch::Failed(e.to_string()))?;
    let mut client = Client::wrap(conn);
    let req = client.request(Method::Get, url, &[]).map_err(|e| Fetch::Failed(e.to_string()))?;
    let mut resp = req.submit().map_err(|e| Fetch::Failed(e.to_string()))?;
    match resp.status() {
        200 => read(&mut resp).map_err(Fetch::Failed),
        s => Err(Fetch::Status(s)),
    }
}

fn short_error(e: &str) -> String {
    if e.contains("TIMEOUT") || e.contains("timeout") {
        "timeout".into()
    } else if e.contains("CONNECT") {
        "no connection".into()
    } else {
        e.chars().take(40).collect()
    }
}

/// Read `GET /hub/events` line by line until it ends.
fn listen(creds: &Creds, refresh: &AtomicBool) -> Result<(), String> {
    let conn = EspHttpConnection::new(&http_cfg(Duration::from_secs(40))).map_err(|e| e.to_string())?;
    let mut client = Client::wrap(conn);
    let url = format!("{}/hub/events", creds.server);
    let auth = format!("Bearer {}", creds.token);
    let headers = [("Authorization", auth.as_str()), ("Accept", "text/event-stream")];
    let req = client.request(Method::Get, &url, &headers).map_err(|e| e.to_string())?;
    let mut resp = req.submit().map_err(|e| e.to_string())?;
    if resp.status() != 200 {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut sse = api::Sse::default();
    let mut line = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("{e:?}"))?;
        if n == 0 {
            return Ok(());
        }
        for &b in &buf[..n] {
            if b == b'\n' {
                if let Some((ev, _)) = sse.line(&String::from_utf8_lossy(&line)) {
                    if ev == "state" {
                        refresh.store(true, Ordering::SeqCst);
                    }
                }
                line.clear();
            } else {
                line.push(b);
            }
        }
    }
}

/// Captive DNS: every A query answers with the hub's address.
fn dns(ip: [u8; 4], running: &AtomicBool) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:53") else { return warn!("dns: bind failed") };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 512];
    while running.load(Ordering::SeqCst) {
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some(answer) = setup::dns_answer(&buf[..n], ip) {
                let _ = sock.send_to(&answer, from);
            }
        }
    }
}

/// What the setup page prefills: SSID, server, and whether a password and a token are stored.
#[derive(Clone, Default)]
struct Shown {
    ssid: String,
    server: String,
    updates: String,
    has_password: bool,
    has_token: bool,
    location: String,
}

impl Shown {
    fn page(&self, status: setup::PageStatus) -> String {
        setup::page(&setup::PageState {
            ssid: &self.ssid,
            server: &self.server,
            updates: &self.updates,
            has_password: self.has_password,
            has_token: self.has_token,
            location: &self.location,
            status,
        })
    }
}

/// The setup form on every URL (captive portal), plus its two font files.
fn portal(creds: Creds, location: String, saved: Sender<setup::SetupForm>, scan: SharedScan) -> Result<EspHttpServer<'static>, sys::EspError> {
    let mut server = EspHttpServer::new(&ServerCfg { uri_match_wildcard: true, stack_size: 8 * 1024, ..Default::default() }).map_err(|e| e.0)?;
    let shown = Arc::new(Mutex::new(Shown {
        ssid: creds.ssid.clone(),
        server: creds.server.clone(),
        updates: creds.updates.clone(),
        has_password: !creds.pass.is_empty(),
        has_token: !creds.token.is_empty(),
        location,
    }));
    // Registered before the wildcard page so they match first.
    for (uri, font) in [("/f/inter-400.woff2", setup::FONT_400), ("/f/inter-500.woff2", setup::FONT_500)] {
        server.fn_handler(uri, Method::Get, move |req| -> Result<(), String> {
            let headers = [("Content-Type", "font/woff2"), ("Cache-Control", "max-age=86400")];
            req.into_response(200, None, &headers).map_err(|e| format!("{e:?}"))?.write_all(font).map_err(|e| format!("{e:?}"))
        })?;
    }
    // Nearby networks (JSON); POST /scan asks for a fresh scan.
    let sc = scan.clone();
    server.fn_handler("/networks", Method::Get, move |req| -> Result<(), String> {
        let body = sc.lock().map(|g| setup::networks_json(&g.networks, g.scanning || g.wanted)).unwrap_or_default();
        let headers = [("Content-Type", "application/json"), ("Cache-Control", "no-store")];
        req.into_response(200, None, &headers).map_err(|e| format!("{e:?}"))?.write_all(body.as_bytes()).map_err(|e| format!("{e:?}"))
    })?;
    server.fn_handler("/scan", Method::Post, move |req| -> Result<(), String> {
        let body = {
            let mut g = scan.lock().unwrap_or_else(|e| e.into_inner());
            g.wanted = true;
            setup::networks_json(&g.networks, true)
        };
        let headers = [("Content-Type", "application/json"), ("Cache-Control", "no-store")];
        req.into_response(200, None, &headers).map_err(|e| format!("{e:?}"))?.write_all(body.as_bytes()).map_err(|e| format!("{e:?}"))
    })?;
    let s = shown.clone();
    server.fn_handler("/save", Method::Post, move |mut req| -> Result<(), String> {
        let mut body = vec![0u8; (req.content_len().unwrap_or(0) as usize).min(2048)];
        let mut got = 0;
        while got < body.len() {
            let n = req.read(&mut body[got..]).map_err(|e| format!("{e:?}"))?;
            if n == 0 {
                break;
            }
            got += n;
        }
        let form = setup::parse_form(&String::from_utf8_lossy(&body[..got]));
        let status = if form.is_some() { setup::PageStatus::Saved } else { setup::PageStatus::Invalid };
        if let Some(f) = form {
            let mut g = s.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(v) = &f.ssid {
                g.ssid = v.clone();
            }
            if let Some(v) = &f.server {
                g.server = v.clone();
            }
            if let Some(v) = &f.updates {
                g.updates = v.clone();
            }
            if let Some((lat, lon)) = f.location {
                g.location = format!("{lat},{lon}");
            }
            g.has_password |= f.password.is_some();
            g.has_token |= f.token.is_some();
            let _ = saved.send(f);
        }
        let page = s.lock().map(|g| g.page(status)).unwrap_or_default();
        req.into_ok_response().map_err(|e| format!("{e:?}"))?.write_all(page.as_bytes()).map_err(|e| format!("{e:?}"))
    })?;
    server.fn_handler("/*", Method::Get, move |req| -> Result<(), String> {
        let page = shown.lock().map(|g| g.page(setup::PageStatus::Form)).unwrap_or_default();
        req.into_ok_response().map_err(|e| format!("{e:?}"))?.write_all(page.as_bytes()).map_err(|e| format!("{e:?}"))
    })?;
    Ok(server)
}
