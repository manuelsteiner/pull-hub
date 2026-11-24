//! Wi-Fi setup hotspot: the captive-portal form, its parser, and a minimal
//! DNS answer that points every name at the hub (so phones open the form).
//! Pure functions; the firmware runs the access point, HTTP and UDP.

/// What the phone may change. Empty fields keep the current value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SetupForm {
    pub ssid: Option<String>,
    pub password: Option<String>,
    pub server: Option<String>,
    pub token: Option<String>,
    /// Update host for firmware updates.
    pub updates: Option<String>,
    /// Degrees north and east, for the Auto appearance.
    pub location: Option<(f64, f64)>,
}

/// "48.2082, 16.3738" (comma and/or spaces between) to (lat, lon) in range.
pub fn parse_location(s: &str) -> Option<(f64, f64)> {
    let mut it = s.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty());
    let lat: f64 = it.next()?.parse().ok()?;
    let lon: f64 = it.next()?.parse().ok()?;
    let ok = it.next().is_none() && (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon);
    ok.then_some((lat, lon))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Inter 4.1 (OFL-1.1), Latin subset as WOFF2, served at `/f/inter-400.woff2`
/// and `/f/inter-500.woff2` so the page looks the same offline.
pub const FONT_400: &[u8] = include_bytes!("inter-400.woff2");
pub const FONT_500: &[u8] = include_bytes!("inter-500.woff2");

const TEMPLATE: &str = include_str!("page.html");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStatus {
    Form,
    Saved,
    /// The posted form could not be read.
    Invalid,
}

/// What the setup page shows. `ssid`, `server` and `updates` are prefilled; secrets
/// never are, only whether one is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageState<'a> {
    pub ssid: &'a str,
    pub server: &'a str,
    pub updates: &'a str,
    pub has_password: bool,
    pub has_token: bool,
    /// Current location as "lat,lon" (empty: not set, Vienna is used).
    pub location: &'a str,
    pub status: PageStatus,
}

/// The "keep" option of the location picker: the matching city, or the coordinates.
fn location_label(current: &str) -> String {
    let Some((lat, lon)) = parse_location(current) else { return "Vienna (default)".into() };
    let near = |(a, b): (f64, f64)| (a - lat).abs() < 0.01 && (b - lon).abs() < 0.01;
    if near(crate::sun::VIENNA) {
        return "Vienna".into();
    }
    format!("{lat:.2}, {lon:.2}")
}

pub fn page(st: &PageState) -> String {
    let state = match st.status {
        PageStatus::Form => "",
        PageStatus::Saved => "saved",
        PageStatus::Invalid => "error",
    };
    let hint = |stored: bool| if stored { "Unchanged" } else { "" };
    TEMPLATE
        .replace("{{STATE}}", state)
        .replace("{{PASSWORD_HINT}}", hint(st.has_password))
        .replace("{{TOKEN_HINT}}", hint(st.has_token))
        .replace("{{LOCATION}}", &location_label(st.location))
        .replace("{{SSID}}", &escape(st.ssid))
        .replace("{{SERVER}}", &escape(st.server))
        .replace("{{UPDATES}}", &escape(st.updates))
}

/// A Wi-Fi network seen by the hub's scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub ssid: String,
    /// Signal in dBm.
    pub rssi: i8,
    /// Needs a password.
    pub secure: bool,
}

/// Most networks the page lists.
pub const MAX_NETWORKS: usize = 20;

/// Scan results as the page lists them: hidden networks dropped, one entry
/// per name (the strongest access point), strongest first.
pub fn tidy_networks(raw: Vec<Network>) -> Vec<Network> {
    let mut out: Vec<Network> = Vec::new();
    for n in raw.into_iter().filter(|n| !n.ssid.trim().is_empty()) {
        match out.iter_mut().find(|o| o.ssid == n.ssid) {
            Some(o) if n.rssi > o.rssi => *o = n,
            Some(_) => {}
            None => out.push(n),
        }
    }
    out.sort_by(|a, b| b.rssi.cmp(&a.rssi).then_with(|| a.ssid.cmp(&b.ssid)));
    out.truncate(MAX_NETWORKS);
    out
}

/// Signal bars (1..=3) for the list.
pub fn bars(rssi: i8) -> u8 {
    match rssi {
        r if r >= -60 => 3,
        r if r >= -72 => 2,
        _ => 1,
    }
}

/// `GET /networks`: `{"scanning":false,"networks":[{"ssid":"Home","bars":3,"secure":true}]}`.
pub fn networks_json(list: &[Network], scanning: bool) -> String {
    let networks: Vec<serde_json::Value> =
        list.iter().map(|n| serde_json::json!({ "ssid": n.ssid, "bars": bars(n.rssi), "secure": n.secure })).collect();
    serde_json::json!({ "scanning": scanning, "networks": networks }).to_string()
}

fn url_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let h = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Parse an `application/x-www-form-urlencoded` body. `None` if malformed.
pub fn parse_form(body: &str) -> Option<SetupForm> {
    let mut f = SetupForm::default();
    let (mut picked, mut custom): (Option<String>, Option<String>) = (None, None);
    for pair in body.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = url_decode(v)?;
        let v = v.trim().to_owned();
        let v = (!v.is_empty()).then_some(v);
        match url_decode(k)?.as_str() {
            "ssid" => f.ssid = v,
            "password" => f.password = v,
            "server" => f.server = v.map(|s| s.trim_end_matches('/').to_owned()),
            "token" => f.token = v,
            "updates" => f.updates = v.map(|s| s.trim_end_matches('/').to_owned()),
            // The city picker's value, or "other" with the typed coordinates.
            "location" => picked = v,
            "location_custom" => custom = v,
            _ => {}
        }
    }
    let location = if picked.as_deref() == Some("other") { custom } else { picked };
    if let Some(l) = location {
        f.location = Some(parse_location(&l)?);
    }
    Some(f)
}

/// Answer a DNS query: every A record points at `ip`; other types get an
/// empty answer. `None` if the packet is not a query we understand.
pub fn dns_answer(query: &[u8], ip: [u8; 4]) -> Option<Vec<u8>> {
    if query.len() < 12 || query[2] & 0x80 != 0 || u16::from_be_bytes([query[4], query[5]]) == 0 {
        return None;
    }
    // Walk the first question's name (labels, no compression in queries).
    let mut i = 12;
    loop {
        let len = *query.get(i)? as usize;
        if len == 0 {
            i += 1;
            break;
        }
        if len & 0xC0 != 0 {
            return None;
        }
        i += 1 + len;
    }
    let qtype = u16::from_be_bytes([*query.get(i)?, *query.get(i + 1)?]);
    let end = i + 4;
    if query.len() < end {
        return None;
    }
    let a = qtype == 1;
    let mut out = Vec::with_capacity(end + 16);
    out.extend_from_slice(&query[0..2]); // id
    out.extend_from_slice(&[0x81, 0x80]); // response, recursion desired + available, no error
    out.extend_from_slice(&[0, 1, 0, a as u8, 0, 0, 0, 0]); // 1 question, 0/1 answer
    out.extend_from_slice(&query[12..end]);
    if a {
        out.extend_from_slice(&[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        out.extend_from_slice(&ip);
    }
    Some(out)
}

/// The hotspot password shown in the QR code: 8 characters, no look-alikes.
pub fn hotspot_password(random: [u8; 8]) -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    random.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_parsing() {
        let f = parse_form("ssid=Home+Net&password=p%40ss%26w0rd&server=http%3A%2F%2Fpull.local%3A8090%2F&token=").unwrap();
        assert_eq!(f.ssid.as_deref(), Some("Home Net"));
        assert_eq!(f.password.as_deref(), Some("p@ss&w0rd"));
        assert_eq!(f.server.as_deref(), Some("http://pull.local:8090"));
        assert_eq!(f.token, None);
        let f = parse_form("updates=https%3A%2F%2Fupdates.example.com%2F").unwrap();
        assert_eq!(f.updates.as_deref(), Some("https://updates.example.com"));
        assert_eq!(f.location, None);
        assert_eq!(parse_form("ssid=%zz"), None);
        assert_eq!(parse_form("location=48.2082%2C+16.3738").unwrap().location, Some((48.2082, 16.3738)));
        assert_eq!(parse_form("location=somewhere"), None, "bad coordinates are an error, not ignored");
        assert_eq!(parse_form("location=other&location_custom=-33.87+151.21").unwrap().location, Some((-33.87, 151.21)));
        assert_eq!(parse_form("location=other&location_custom=").unwrap().location, None);
        assert_eq!(parse_location("-33.87 151.21"), Some((-33.87, 151.21)));
        assert_eq!(parse_location("91,0"), None);
        assert_eq!(location_label(""), "Vienna (default)");
        assert_eq!(location_label("48.21,16.37"), "Vienna");
        assert_eq!(location_label("52.52,13.405"), "52.52, 13.40");
    }

    #[test]
    fn page_escapes_values_and_fills_every_placeholder() {
        let st = PageState { ssid: "<b>x", server: "http://x\"", updates: "https://u.example", has_password: true, has_token: false, location: "", status: PageStatus::Saved };
        let p = page(&st);
        assert!(p.contains("&lt;b&gt;x") && p.contains("http://x&quot;") && p.contains("<body class=\"saved\">"));
        assert!(!p.contains("<b>x") && !p.contains("{{"));
        assert!(p.contains("placeholder=\"Unchanged\"") && p.contains("id=\"token\" name=\"token\" type=\"password\" placeholder=\"\""));
    }

    #[test]
    fn networks_are_deduplicated_and_sorted() {
        let n = |ssid: &str, rssi: i8| Network { ssid: ssid.into(), rssi, secure: true };
        let list = tidy_networks(vec![n("Home", -70), n("", -40), n("Neighbour", -80), n("Home", -55), n("Cafe", -55)]);
        let names: Vec<(&str, i8)> = list.iter().map(|x| (x.ssid.as_str(), x.rssi)).collect();
        assert_eq!(names, vec![("Cafe", -55), ("Home", -55), ("Neighbour", -80)]);
        assert_eq!((bars(-55), bars(-70), bars(-90)), (3, 2, 1));
        let j = networks_json(&list[..1], true);
        assert_eq!(j, r#"{"networks":[{"bars":3,"secure":true,"ssid":"Cafe"}],"scanning":true}"#);
        let many: Vec<Network> = (0..30).map(|i| n(&format!("n{i}"), -50 - i as i8)).collect();
        assert_eq!(tidy_networks(many).len(), MAX_NETWORKS);
    }

    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut q = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in name.split('.') {
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        q.extend_from_slice(&qtype.to_be_bytes());
        q.extend_from_slice(&[0, 1]);
        q
    }

    #[test]
    fn dns_points_everything_at_the_hub() {
        let q = query("connectivitycheck.gstatic.com", 1);
        let a = dns_answer(&q, [192, 168, 4, 1]).unwrap();
        assert_eq!(&a[0..2], &[0x12, 0x34]);
        assert_eq!(&a[6..8], &[0, 1]); // one answer
        assert_eq!(&a[a.len() - 4..], &[192, 168, 4, 1]);
        let aaaa = dns_answer(&query("apple.com", 28), [192, 168, 4, 1]).unwrap();
        assert_eq!(&aaaa[6..8], &[0, 0]);
        assert_eq!(dns_answer(&[0; 5], [0; 4]), None);
    }

    #[test]
    fn hotspot_passwords_are_readable() {
        let p = hotspot_password([0, 1, 2, 30, 31, 200, 255, 9]);
        assert_eq!(p.len(), 8);
        assert!(p.chars().all(|c| !"01lio".contains(c)));
    }
}
