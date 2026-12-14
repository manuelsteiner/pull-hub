//! The hub API (docs/hub-api.md) as pure functions: JSON in and out, the
//! status-code mapping for the offline queue and the SSE line parser. The
//! firmware only moves bytes over HTTP. Updates: `update`.

use serde::{Deserialize, Serialize};

use crate::beans::{Bean, PhonePick, Unix};
use crate::queue::{Op, StoppedBy};
use crate::ui::Power;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StateBean {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub origin: String,
    pub target_g: u16,
    #[serde(default)]
    pub added_at: Option<Unix>,
    #[serde(default)]
    pub last_pulled_at: Option<Unix>,
    /// The bag's most recent shot time (tenths of a second).
    #[serde(default)]
    pub last_shot_ds: Option<u32>,
    /// Path of the bag image (`/hub/beans/{id}/image?v=…`); changes with every
    /// upload, `None` without one.
    #[serde(default)]
    pub image: Option<String>,
    /// Roast date, "YYYY-MM-DD".
    #[serde(default)]
    pub roast_date: Option<String>,
    /// Rest window [from, to] in days after roasting, already moved on by
    /// the bag's freezer days.
    #[serde(default)]
    pub rest_days: Option<[i64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StatePick {
    pub bean_id: String,
    #[serde(default)]
    pub at: Option<Unix>,
}

/// `GET /hub/state`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HubState {
    pub version: String,
    pub server_time: Unix,
    #[serde(default)]
    pub tz_offset_s: i64,
    /// POSIX TZ rule (`crate::tz`), e.g. "CET-1CEST,M3.5.0,M10.5.0/3"; empty:
    /// use `tz_offset_s` (fixed, no summer time).
    #[serde(default)]
    pub tz: String,
    pub beans: Vec<StateBean>,
    #[serde(default)]
    pub pick: Option<StatePick>,
    /// The espresso machine this hub is assigned to (`docs/hub-api.md`).
    #[serde(default)]
    pub machine: Option<StateMachine>,
    /// "Get logs" on the server (unix seconds), or null: the hub sends its
    /// log once per new value (`POST /hub/logs`, `docs/hub-api.md`).
    #[serde(default)]
    pub logs_wanted: Option<Unix>,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct StateMachine {
    /// Assigned (or sole) machine, resolved by the server.
    #[serde(default)]
    pub id: Option<String>,
    /// The Micra's Bluetooth token (`docs/micra.md`); never logged.
    #[serde(default)]
    pub ble_token: Option<String>,
    /// Pre-brewing / pre-infusion through the server (`crate::preext`), kept
    /// raw here (`HubState` is `Eq`; the numbers are floats).
    #[serde(default)]
    pub pre_extraction: serde_json::Value,
    /// How far the backflushes are from due (the server's care log).
    #[serde(default)]
    pub care: Option<StateCare>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct StateCare {
    #[serde(default)]
    pub backflush: Option<StateCareLine>,
    #[serde(default)]
    pub detergent: Option<StateCareLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StateCareLine {
    pub due: bool,
    /// "shots" or "days".
    pub unit: String,
    pub since: u32,
    pub left: u32,
    pub every: u32,
}

impl StateCareLine {
    fn view(&self) -> crate::ui::CareLine {
        crate::ui::CareLine { due: self.due, shots: self.unit != "days", since: self.since, left: self.left, every: self.every }
    }
}

/// Never prints the token.
impl std::fmt::Debug for StateMachine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.ble_token.is_some() { "StateMachine { ble_token: <set> }" } else { "StateMachine { ble_token: None }" })
    }
}

impl HubState {
    pub fn machine_id(&self) -> Option<&str> {
        self.machine.as_ref()?.id.as_deref().filter(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
    }

    pub fn parse(json: &[u8]) -> Result<HubState, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// The Micra's token, if the server has one: printable ASCII, not empty.
    pub fn micra_token(&self) -> Option<String> {
        let t = self.machine.as_ref()?.ble_token.as_deref()?.trim();
        (!t.is_empty() && t.len() <= 128 && t.bytes().all(|b| (0x21..0x7f).contains(&b))).then(|| t.to_owned())
    }

    /// Pre-brewing / pre-infusion, if the server has a La Marzocco login.
    /// The backflushes' due state; empty without a machine or a care log.
    pub fn care(&self) -> crate::ui::CareView {
        let c = self.machine.as_ref().and_then(|m| m.care.as_ref());
        crate::ui::CareView {
            backflush: c.and_then(|c| c.backflush.as_ref()).map(StateCareLine::view),
            detergent: c.and_then(|c| c.detergent.as_ref()).map(StateCareLine::view),
        }
    }

    pub fn pre_extraction(&self) -> Option<crate::preext::PreExtraction> {
        crate::preext::PreExtraction::from_json(&self.machine.as_ref()?.pre_extraction)
    }

    pub fn beans(&self) -> Vec<Bean> {
        self.beans
            .iter()
            .map(|b| Bean {
                id: b.id.clone(),
                name: b.name.clone(),
                origin: b.origin.clone(),
                target_g: b.target_g,
                added_at: b.added_at.unwrap_or(0),
                last_pulled_at: b.last_pulled_at,
                last_shot_ds: b.last_shot_ds,
                roast_date: b.roast_date.clone(),
                rest_days: b.rest_days,
            })
            .collect()
    }

    /// (bean id, image path) for every bean with a bag image.
    pub fn images(&self) -> Vec<(String, String)> {
        self.beans.iter().filter_map(|b| Some((b.id.clone(), b.image.clone()?))).collect()
    }

    pub fn pick(&self) -> Option<PhonePick> {
        self.pick.as_ref().map(|p| PhonePick { bean_id: p.bean_id.clone(), at: p.at.unwrap_or(0) })
    }
}

#[derive(Serialize)]
struct ShotBody<'a> {
    id: &'a str,
    started_at: Option<i64>,
    duration_ds: u32,
    yield_dg: Option<u16>,
    target_g: Option<u16>,
    bean_id: Option<&'a str>,
    /// Accepted for older servers; `source` + `ended` win where both arrive.
    stopped_by: &'static str,
    /// "hub" | "paddle"; left out for records queued before 0.1.64.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'static str>,
    /// "auto" | "manual"; left out with `source`.
    #[serde(skip_serializing_if = "Option::is_none")]
    ended: Option<&'static str>,
    /// Seconds: `{"in": 1.5, "out": 3.0}`; left out when off or not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pre_brew: Option<serde_json::Value>,
    /// °C: `{"current": 92.5, "target": 93.0}`; left out when not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    boiler: Option<serde_json::Value>,
}

/// An HTTP request for a queued operation: method, path, JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Post,
    Patch,
}

pub fn request(op: &Op) -> Request {
    match op {
        Op::Create(r) => {
            let body = ShotBody {
                id: r.id.as_str(),
                started_at: r.started_at,
                duration_ds: r.duration_ds,
                yield_dg: r.yield_dg,
                target_g: r.target_g,
                bean_id: r.bean_id.as_deref(),
                stopped_by: match r.stopped_by {
                    StoppedBy::Stopper => "stopper",
                    StoppedBy::Paddle => "paddle",
                    StoppedBy::Hub => "hub",
                },
                source: r.source.map(|s| s.name()),
                ended: r.source.map(|_| r.stopped_by.ended()),
                pre_brew: r.pre_brew.map(|p| serde_json::json!({ "in": f64::from(p.in_ds) / 10.0, "out": f64::from(p.out_ds) / 10.0 })),
                boiler: r.boiler.map(|b| serde_json::json!({ "current": f64::from(b.current_dc) / 10.0, "target": f64::from(b.target_dc) / 10.0 })),
            };
            Request { method: Method::Post, path: "/hub/shots".into(), body: serde_json::to_string(&body).unwrap_or_default() }
        }
        Op::SetBean { id, bean_id } => Request {
            method: Method::Patch,
            path: format!("/hub/shots/{id}"),
            body: serde_json::json!({ "bean_id": bean_id }).to_string(),
        },
        Op::SetYield { id, yield_dg } => Request {
            method: Method::Patch,
            path: format!("/hub/shots/{id}"),
            body: serde_json::json!({ "yield_dg": yield_dg }).to_string(),
        },
        // `samples_total`: how many the ShotStopper sent, so the server can
        // show "x of y" (lost over Bluetooth otherwise).
        Op::SetCurve { id, curve } => Request {
            method: Method::Patch,
            path: format!("/hub/shots/{id}"),
            body: serde_json::json!({ "samples": curve.samples, "samples_total": curve.total }).to_string(),
        },
        Op::Care(c) => Request {
            method: Method::Post,
            path: "/hub/care".into(),
            body: serde_json::json!({ "id": c.id.as_str(), "kind": c.kind.name(), "at": c.at, "cycles": c.cycles, "duration_s": c.duration_s }).to_string(),
        },
    }
}

/// Send a care operation to the machine resolved by a live /hub/state response.
/// Older queues can contain values accepted only by the legacy route, such as a
/// zero-second run. Keep their original payload and retry ID too.
pub fn care_request(op: &Op, machine_id: &str) -> Request {
    let mut req = request(op);
    if let Op::Care(c) = op {
        if (1..=10).contains(&c.cycles) && (1..=3600).contains(&c.duration_s) {
            req.path = format!("/api/v1/machines/{machine_id}/care/runs");
        }
    }
    req
}

/// A care target can change between state fetch and upload. Keep the operation
/// on routing failures so the next live state can resolve the current machine.
pub fn care_needs_state(status: Option<u16>) -> bool {
    matches!(status, Some(403 | 404 | 409))
}

/// What the queue does with a response (docs/hub-api.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 2xx: done.
    Ack,
    /// 400, 404, 409: the server will never accept it; drop it.
    Reject,
    /// 401/403: the token is wrong; keep the shot, stop syncing.
    Unauthorized,
    /// Network error, 5xx, anything else: retry with back-off.
    Retry,
}

pub fn outcome(status: Option<u16>) -> Outcome {
    match status {
        Some(200..=299) => Outcome::Ack,
        Some(400 | 404 | 409 | 422) => Outcome::Reject,
        Some(401 | 403) => Outcome::Unauthorized,
        _ => Outcome::Retry,
    }
}

/// Server-sent events: feed lines, get the `data` of each `state` event.
#[derive(Debug, Default)]
pub struct Sse {
    event: Option<String>,
    data: String,
}

impl Sse {
    /// One line (without the newline). Returns `Some(data)` when an event ends.
    pub fn line(&mut self, line: &str) -> Option<(String, String)> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            let ev = self.event.take().unwrap_or_else(|| "message".into());
            let data = core::mem::take(&mut self.data);
            return (!data.is_empty()).then_some((ev, data));
        }
        if line.starts_with(':') {
            return None; // comment / ping
        }
        let (field, value) = line.split_once(':').map_or((line, ""), |(f, v)| (f, v.strip_prefix(' ').unwrap_or(v)));
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value);
            }
            _ => {}
        }
        None
    }
}

/// The battery reading the hub sends with its requests (`X-Battery`, `X-Power`,
/// docs/hub-api.md), packed in a `u16` so the PMU poll and the network thread
/// share one atomic: percent in the low byte (255: none), power in the high byte
/// (0: none). `UNKNOWN_BATTERY` is the value before the first reading.
pub const UNKNOWN_BATTERY: u16 = 0x00ff;

pub fn pack_battery(percent: Option<u8>, power: Option<Power>) -> u16 {
    let p = percent.map_or(0xff, |p| p.min(100));
    let w = match power {
        None => 0,
        Some(Power::Battery) => 1,
        Some(Power::Charging) => 2,
        Some(Power::Charged) => 3,
    };
    (w << 8) | u16::from(p)
}

/// The header values of a packed reading: `X-Battery` (0-100, no unit) and
/// `X-Power` (`battery`, `charging`, `charged`); `None` leaves a header out.
pub fn battery_headers(packed: u16) -> (Option<String>, Option<&'static str>) {
    let percent = match (packed & 0xff) as u8 {
        p @ 0..=100 => Some(p.to_string()),
        _ => None,
    };
    let power = match packed >> 8 {
        1 => Some("battery"),
        2 => Some("charging"),
        3 => Some("charged"),
        _ => None,
    };
    (percent, power)
}

/// Host part of a server URL ("http://pull.local:8090" -> "pull.local").
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', ':']).next().unwrap_or("").to_owned()
}

#[cfg(test)]
mod tests {

    #[test]
    fn battery_headers_carry_percent_and_power() {
        use super::{battery_headers, pack_battery, UNKNOWN_BATTERY};
        use crate::ui::Power;
        assert_eq!(battery_headers(UNKNOWN_BATTERY), (None, None));
        assert_eq!(battery_headers(pack_battery(Some(87), Some(Power::Battery))), (Some("87".into()), Some("battery")));
        assert_eq!(battery_headers(pack_battery(Some(0), Some(Power::Charging))), (Some("0".into()), Some("charging")));
        assert_eq!(battery_headers(pack_battery(Some(100), Some(Power::Charged))), (Some("100".into()), Some("charged")));
        // No reading: the header is left out; the power state alone still goes.
        assert_eq!(battery_headers(pack_battery(None, Some(Power::Charging))), (None, Some("charging")));
        assert_eq!(battery_headers(pack_battery(Some(42), None)), (Some("42".into()), None));
        // Never more than 100.
        assert_eq!(battery_headers(pack_battery(Some(130), None)).0.as_deref(), Some("100"));
    }

    #[test]
    fn logs_wanted_is_read_and_optional() {
        let with = br#"{"version":"v","server_time":1,"beans":[],"logs_wanted":1795873125}"#;
        assert_eq!(HubState::parse(with).unwrap().logs_wanted, Some(1795873125));
        let without = br#"{"version":"v","server_time":1,"beans":[],"logs_wanted":null}"#;
        assert_eq!(HubState::parse(without).unwrap().logs_wanted, None);
        let old = br#"{"version":"v","server_time":1,"beans":[]}"#;
        assert_eq!(HubState::parse(old).unwrap().logs_wanted, None);
    }

    use super::*;
    use crate::queue::{ShotId, ShotRecord};

    #[test]
    fn parses_the_documented_state() {
        let json = br#"{"version":"9f11","server_time":1795192232,"tz_offset_s":3600,"tz":"CET-1CEST,M3.5.0,M10.5.0/3",
            "beans":[{"id":"b1","name":"Gatomboya","origin":"Kenya, washed","target_g":36,"added_at":1795100000,"last_pulled_at":null,
                      "image":"/hub/beans/b1/image?v=gatomboya_cut_x1.png","roast_date":"2026-11-20","rest_days":[10,21]},
                     {"id":"b2","name":"Kigeyo","origin":"","target_g":38,"added_at":1795100000,"last_pulled_at":null,"image":null}],
            "pick":{"bean_id":"b1","at":1795158000},"firmware":"0.2.0"}"#;
        let s = HubState::parse(json).unwrap();
        assert_eq!(s.tz_offset_s, 3600);
        assert_eq!(s.tz, "CET-1CEST,M3.5.0,M10.5.0/3");
        let b = s.beans();
        assert_eq!((b[0].name.as_str(), b[0].target_g, b[0].last_pulled_at), ("Gatomboya", 36, None));
        assert_eq!((b[0].roast_date.as_deref(), b[0].rest_days), (Some("2026-11-20"), Some([10, 21])));
        assert_eq!((b[1].roast_date.as_deref(), b[1].rest_days), (None, None));
        assert_eq!(s.pick(), Some(PhonePick { bean_id: "b1".into(), at: 1795158000 }));
        assert_eq!(s.micra_token(), None);
        // "firmware" (an older backend's update hint) is ignored.
        assert_eq!(s.images(), vec![("b1".to_owned(), "/hub/beans/b1/image?v=gatomboya_cut_x1.png".to_owned())]);
    }

    #[test]
    fn tolerates_missing_optional_fields() {
        let s = HubState::parse(br#"{"version":"x","server_time":1,"beans":[],"pick":null}"#).unwrap();
        assert!(s.beans.is_empty() && s.pick.is_none());
    }

    #[test]
    fn requests_for_queue_ops() {
        let id = ShotId::parse("abcdefghij12345").unwrap();
        let r = request(&Op::Create(ShotRecord {
            id: id.clone(),
            started_at: Some(1790000000),
            duration_ds: 286,
            yield_dg: None,
            target_g: Some(36),
            bean_id: Some("b1".into()),
            stopped_by: StoppedBy::Stopper,
            source: None,
            pre_brew: None,
            boiler: None,
        }));
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/hub/shots");
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(v["id"], "abcdefghij12345");
        assert_eq!(v["yield_dg"], serde_json::Value::Null);
        assert_eq!(v["stopped_by"], "stopper");
        assert!(v.get("pre_brew").is_none());
        assert!(v.get("boiler").is_none());
        assert!(v.get("source").is_none() && v.get("ended").is_none(), "an old queue record");
        let pb = request(&Op::Create(ShotRecord {
            id: id.clone(),
            started_at: None,
            duration_ds: 320,
            yield_dg: None,
            target_g: Some(36),
            bean_id: None,
            stopped_by: StoppedBy::Stopper,
            source: Some(crate::queue::ShotSource::Paddle),
            pre_brew: Some(crate::queue::PreBrew { in_ds: 15, out_ds: 30 }),
            boiler: Some(crate::queue::BoilerTemp { current_dc: 925, target_dc: 930 }),
        }));
        let v: serde_json::Value = serde_json::from_str(&pb.body).unwrap();
        assert_eq!(v["pre_brew"], serde_json::json!({"in": 1.5, "out": 3.0}));
        assert_eq!(v["boiler"], serde_json::json!({"current": 92.5, "target": 93.0}));
        assert_eq!((&v["source"], &v["ended"], &v["stopped_by"]), (&"paddle".into(), &"auto".into(), &"stopper".into()));
        let hub = |stopped_by| {
            let r = request(&Op::Create(ShotRecord {
                id: id.clone(),
                started_at: None,
                duration_ds: 300,
                yield_dg: None,
                target_g: None,
                bean_id: None,
                stopped_by,
                source: Some(crate::queue::ShotSource::Hub),
                pre_brew: None,
                boiler: None,
            }));
            let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
            (v["source"].as_str().unwrap().to_owned(), v["ended"].as_str().unwrap().to_owned())
        };
        assert_eq!(hub(StoppedBy::Hub), ("hub".into(), "manual".into()));
        assert_eq!(hub(StoppedBy::Stopper), ("hub".into(), "auto".into()));
        let p = request(&Op::SetYield { id: id.clone(), yield_dg: 362 });
        assert_eq!((p.method, p.path.as_str(), p.body.as_str()), (Method::Patch, "/hub/shots/abcdefghij12345", r#"{"yield_dg":362}"#));
        let p = request(&Op::SetCurve { id: id.clone(), curve: crate::curve::CurveData { samples: vec![(1, 0), (2, -3)], total: 3 } });
        assert_eq!(p.body, r#"{"samples":[[1,0],[2,-3]],"samples_total":3}"#);
        let p = request(&Op::SetBean { id, bean_id: None });
        assert_eq!(p.body, r#"{"bean_id":null}"#);
    }

    #[test]
    fn status_mapping() {
        assert_eq!(outcome(Some(201)), Outcome::Ack);
        assert_eq!(outcome(Some(200)), Outcome::Ack);
        assert_eq!(outcome(Some(409)), Outcome::Reject);
        assert_eq!(outcome(Some(401)), Outcome::Unauthorized);
        assert_eq!(outcome(Some(503)), Outcome::Retry);
        assert_eq!(outcome(None), Outcome::Retry);
    }

    #[test]
    fn care_routes_an_existing_queue_record_with_its_original_payload() {
        let mut queue = crate::queue::Queue::new();
        let mut record = crate::queue::CareRecord {
            id: ShotId::parse("abcdefghij12345").unwrap(),
            kind: crate::queue::CareKind::Flush,
            at: None,
            cycles: 1,
            duration_s: 2,
        };
        queue.push_care(record.clone());
        let mut queue = crate::queue::Queue::decode(&queue.encode()).unwrap();
        let req = care_request(queue.next(0).unwrap(), "machine1");
        assert_eq!(req.path, "/api/v1/machines/machine1/care/runs");
        assert_eq!(req.method, Method::Post);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&req.body).unwrap(),
            serde_json::json!({"id": "abcdefghij12345", "kind": "flush", "at": null, "cycles": 1, "duration_s": 2}));
        for status in [403, 404, 409] {
            assert!(care_needs_state(Some(status)));
        }
        queue.failed(0);
        assert!(queue.next(4_999).is_none());
        assert_eq!(care_request(queue.next(5_000).unwrap(), "machine1"), req);

        record.duration_s = 0;
        let op = Op::Care(record);
        assert_eq!(care_request(&op, "machine1"), request(&op));
    }

    #[test]
    fn machine_id_is_optional_and_safe_to_use_as_a_path_segment() {
        for (machine, id) in [
            ("null", None),
            (r#"{"ble_token":null}"#, None),
            (r#"{"id":"../other"}"#, None),
            (r#"{"id":"machine1"}"#, Some("machine1")),
        ] {
            let body = format!(r#"{{"version":"1","server_time":1,"beans":[],"machine":{machine}}}"#);
            assert_eq!(HubState::parse(body.as_bytes()).unwrap().machine_id(), id);
        }
    }

    #[test]
    fn sse_events_and_pings() {
        let mut s = Sse::default();
        let mut got = Vec::new();
        for l in ["retry: 3000", "", "event: state", "data: {\"version\":\"a\"}", "", ": ping", "", "event: state", "data: {\"version\":\"b\"}\r", "\r"] {
            got.extend(s.line(l));
        }
        assert_eq!(got, vec![("state".into(), r#"{"version":"a"}"#.into()), ("state".into(), r#"{"version":"b"}"#.into())]);
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("http://pull.local:8090/x"), "pull.local");
        assert_eq!(host_of("https://10.0.0.2"), "10.0.0.2");
    }

    #[test]
    fn the_micra_token_is_read_and_never_printed() {
        let json = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1","name":"Micra","ble_token":"AbC123xyz"}}"#;
        let s = HubState::parse(json).unwrap();
        assert_eq!(s.micra_token().as_deref(), Some("AbC123xyz"));
        assert!(!format!("{s:?}").contains("AbC123xyz"));
        let none = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1","ble_token":null}}"#;
        assert_eq!(HubState::parse(none).unwrap().micra_token(), None);
        let bad = br#"{"version":"1","server_time":1,"beans":[],"machine":{"ble_token":"has space"}}"#;
        assert_eq!(HubState::parse(bad).unwrap().micra_token(), None);
    }

    #[test]
    fn the_care_state_and_a_care_run() {
        use crate::ui::{CareLine, CareView};
        // As pull-web sends it (`machine.care`, 2026-11-29).
        let json = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1","ble_token":null,"care":{
            "backflush":{"due":true,"unit":"shots","since":52,"left":0,"every":20,"last_at":1795900000},
            "detergent":{"due":false,"unit":"shots","since":40,"left":140,"every":180,"last_at":null}}}}"#;
        let s = HubState::parse(json).unwrap();
        assert_eq!(
            s.care(),
            CareView {
                backflush: Some(CareLine { due: true, shots: true, since: 52, left: 0, every: 20 }),
                detergent: Some(CareLine { due: false, shots: true, since: 40, left: 140, every: 180 }),
            }
        );
        // Days, and no detergent interval: left out.
        let days = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1","care":{"backflush":{"due":false,"unit":"days","since":3,"left":4,"every":7,"last_at":null}}}}"#;
        assert_eq!(HubState::parse(days).unwrap().care(), CareView { backflush: Some(CareLine { due: false, shots: false, since: 3, left: 4, every: 7 }), detergent: None });
        // No care log (an older server): nothing tracked.
        let old = br#"{"version":"1","server_time":1,"beans":[],"machine":{"id":"m1"}}"#;
        assert_eq!(HubState::parse(old).unwrap().care(), CareView::default());

        let id = crate::queue::ShotId::parse("abcdefghij12345").unwrap();
        let r = request(&Op::Care(crate::queue::CareRecord { id, kind: crate::queue::CareKind::Detergent, at: Some(1_795_990_000), cycles: 8, duration_s: 150 }));
        assert_eq!((r.method, r.path.as_str()), (Method::Post, "/hub/care"));
        let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(body, serde_json::json!({"id": "abcdefghij12345", "kind": "detergent", "at": 1_795_990_000, "cycles": 8, "duration_s": 150}));
    }
}
