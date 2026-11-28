//! The text a hub sends with `POST /hub/logs` (`docs/hub-api.md`): a short
//! header, what the last boot left before a crash restart, then the log,
//! oldest first. At most [`MAX`] bytes: the oldest log lines go first. The
//! hub's own secrets (Wi-Fi password, hub token, the Micra's token) are
//! removed wherever they appear, although nothing logs them.

/// The server takes at most this many bytes.
pub const MAX: usize = 65_536;

const REMOVED: &str = "<removed>";

/// Header, then the crash section (if any), then the log.
pub fn assemble(header: &str, crash: Option<&str>, log: &[u8], secrets: &[&str]) -> Vec<u8> {
    let mut head = String::from(header);
    if !head.ends_with('\n') {
        head.push('\n');
    }
    if let Some(c) = crash {
        head.push_str("\n--- before the restart ---\n");
        head.push_str(c);
        if !c.ends_with('\n') {
            head.push('\n');
        }
    }
    head.push_str("\n--- log ---\n");
    let mut log = String::from_utf8_lossy(log).into_owned();
    scrub(&mut head, secrets);
    scrub(&mut log, secrets);
    let room = MAX.saturating_sub(head.len());
    if log.len() > room {
        // Keep the newest lines: cut at a line start, on a char boundary.
        let mut cut = log.len() - room;
        while !log.is_char_boundary(cut) {
            cut += 1;
        }
        let start = log[cut..].find('\n').map_or(log.len(), |i| cut + i + 1);
        log.drain(..start);
    }
    head.push_str(&log);
    head.truncate(floor_boundary(&head, MAX));
    head.into_bytes()
}

fn floor_boundary(s: &str, at: usize) -> usize {
    let mut i = at.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Replace every secret (6 characters or more; shorter ones would hit
/// ordinary words) with a marker.
pub fn scrub(text: &mut String, secrets: &[&str]) {
    for s in secrets.iter().filter(|s| s.len() >= 6) {
        if text.contains(s) {
            *text = text.replace(s, REMOVED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_crash_and_log_in_order() {
        let out = assemble("PULL hub 0.1.34", Some("I (5) x: before"), b"I (1) y: now\n", &[]);
        let t = String::from_utf8(out).unwrap();
        assert_eq!(t, "PULL hub 0.1.34\n\n--- before the restart ---\nI (5) x: before\n\n--- log ---\nI (1) y: now\n");
    }

    #[test]
    fn secrets_are_removed_short_ones_are_not() {
        let out = assemble("h", None, b"token abcdef123 and pw hunter22, id ab\n", &["abcdef123", "hunter22", "ab", ""]);
        let t = String::from_utf8(out).unwrap();
        assert!(t.contains("token <removed> and pw <removed>, id ab"));
    }

    #[test]
    fn too_long_keeps_the_newest_whole_lines() {
        let mut log = Vec::new();
        for i in 0..20_000 {
            log.extend_from_slice(format!("line {i}\n").as_bytes());
        }
        let out = assemble("header", None, &log, &[]);
        assert!(out.len() <= MAX);
        let t = String::from_utf8(out).unwrap();
        assert!(t.starts_with("header\n\n--- log ---\nline "));
        assert!(t.ends_with("line 19999\n"));
        let first = t.lines().nth(3).unwrap();
        assert!(first.starts_with("line "), "cut mid-line: {first}");
    }

    #[test]
    fn invalid_utf8_is_kept_lossy() {
        let out = assemble("h", None, b"ok \xff\xfe end\n", &[]);
        assert!(String::from_utf8(out).unwrap().contains("ok \u{fffd}\u{fffd} end"));
    }
}
