//! Wi-Fi setup hotspot: the captive-portal form, its parser, and a minimal
//! DNS answer that points every name at the hub (so phones open the form).
//! Pure functions; the firmware runs the access point, HTTP and UDP.

/// What the phone may change. Empty fields keep the current value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetupForm {
    pub ssid: Option<String>,
    pub password: Option<String>,
    pub server: Option<String>,
    pub token: Option<String>,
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

/// What the setup page shows. `ssid` and `server` are prefilled; secrets
/// never are, only whether one is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageState<'a> {
    pub ssid: &'a str,
    pub server: &'a str,
    pub has_password: bool,
    pub has_token: bool,
    pub status: PageStatus,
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
        .replace("{{SSID}}", &escape(st.ssid))
        .replace("{{SERVER}}", &escape(st.server))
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
            _ => {}
        }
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
        assert_eq!(parse_form("ssid=%zz"), None);
    }

    #[test]
    fn page_escapes_values_and_fills_every_placeholder() {
        let st = PageState { ssid: "<b>x", server: "http://x\"", has_password: true, has_token: false, status: PageStatus::Saved };
        let p = page(&st);
        assert!(p.contains("&lt;b&gt;x") && p.contains("http://x&quot;") && p.contains("<body class=\"saved\">"));
        assert!(!p.contains("<b>x") && !p.contains("{{"));
        assert!(p.contains("placeholder=\"Unchanged\"") && p.contains("id=\"token\" name=\"token\" type=\"password\" placeholder=\"\""));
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
