//! Time zone rules in the POSIX `TZ` format, so the hub follows summer time
//! on its own: `CET-1CEST,M3.5.0,M10.5.0/3` (Central Europe),
//! `EST5EDT,M3.2.0,M11.1.0`, `<+03>-3`, `UTC0`.
//!
//! `STD offset [DST [offset] ,start[/time] ,end[/time]]`: POSIX offsets are
//! hours *west* of UTC (`CET-1` is UTC+1); a missing DST offset is one hour
//! ahead of standard time. Only the `Mm.w.d` date form is supported (month,
//! week 1-5 where 5 is the last, weekday 0 = Sunday), with the default
//! transition time 02:00 local.

use crate::beans::Unix;

/// A parsed rule. Offsets are seconds *east* of UTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TzRule {
    std: i64,
    dst: Option<Dst>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Dst {
    offset: i64,
    start: Date,
    end: Date,
}

/// `Mm.w.d/time`: the transition's local time in seconds after midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Date {
    month: u32,
    week: u32,
    weekday: u32,
    time: i64,
}

impl TzRule {
    pub fn parse(s: &str) -> Option<TzRule> {
        let mut p = Parser { s: s.trim().as_bytes(), i: 0 };
        p.name()?;
        let std = -p.offset()?;
        if p.done() {
            return Some(TzRule { std, dst: None });
        }
        p.name()?;
        let offset = if p.peek() == Some(b',') { std + 3600 } else { -p.offset()? };
        p.expect(b',')?;
        let start = p.date()?;
        p.expect(b',')?;
        let end = p.date()?;
        p.done().then_some(TzRule { std, dst: Some(Dst { offset, start, end }) })
    }

    /// Seconds east of UTC at `unix`.
    pub fn offset_at(&self, unix: Unix) -> i64 {
        let Some(d) = &self.dst else { return self.std };
        let year = civil_from_days((unix + self.std).div_euclid(86_400)).0;
        // Start: given in standard time; end: given in summer time.
        let start = d.start.local(year) - self.std;
        let end = d.end.local(year) - d.offset;
        let summer = if start < end { start <= unix && unix < end } else { !(end <= unix && unix < start) };
        if summer {
            d.offset
        } else {
            self.std
        }
    }
}

impl Date {
    /// Local seconds since the epoch of this transition in `year`.
    fn local(&self, year: i64) -> i64 {
        let first = days_from_civil(year, self.month, 1);
        let first_wd = (first + 4).rem_euclid(7) as u32; // 1970-01-01 was a Thursday
        let mut day = 1 + (self.weekday + 7 - first_wd) % 7 + (self.week - 1) * 7;
        let len = days_in_month(year, self.month);
        while day > len {
            day -= 7;
        }
        days_from_civil(year, self.month, day) * 86_400 + self.time
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn done(&self) -> bool {
        self.i == self.s.len()
    }
    fn expect(&mut self, c: u8) -> Option<()> {
        (self.peek()? == c).then(|| self.i += 1)
    }
    /// `CET` (3+ letters) or `<+03>`.
    fn name(&mut self) -> Option<()> {
        if self.peek()? == b'<' {
            let close = self.s[self.i..].iter().position(|&c| c == b'>')?;
            self.i += close + 1;
            return Some(());
        }
        let n = self.s[self.i..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
        (n >= 3).then(|| self.i += n)
    }
    fn number(&mut self) -> Option<i64> {
        let n = self.s[self.i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 || n > 3 {
            return None;
        }
        let v = std::str::from_utf8(&self.s[self.i..self.i + n]).ok()?.parse().ok()?;
        self.i += n;
        Some(v)
    }
    /// `[+-]h[:mm[:ss]]` in seconds (as written, west positive).
    fn offset(&mut self) -> Option<i64> {
        let sign = match self.peek()? {
            b'-' => {
                self.i += 1;
                -1
            }
            b'+' => {
                self.i += 1;
                1
            }
            _ => 1,
        };
        let mut secs = self.number()? * 3600;
        for unit in [60, 1] {
            if self.peek() != Some(b':') {
                break;
            }
            self.i += 1;
            secs += self.number()? * unit;
        }
        Some(sign * secs)
    }
    /// `Mm.w.d[/time]`.
    fn date(&mut self) -> Option<Date> {
        self.expect(b'M')?;
        let month = self.number()? as u32;
        self.expect(b'.')?;
        let week = self.number()? as u32;
        self.expect(b'.')?;
        let weekday = self.number()? as u32;
        if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
            return None;
        }
        let time = if self.peek() == Some(b'/') {
            self.i += 1;
            self.offset()?
        } else {
            2 * 3600
        };
        Some(Date { month, week, weekday, time })
    }
}

/// Days since 1970-01-01 (proleptic Gregorian; H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) of a day since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (days_from_civil(ny, nm, 1) - days_from_civil(y, m, 1)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (rule, transition in UTC, offset just before, offset from then on);
    /// the expected values come from Python's zoneinfo for the named zones.
    #[test]
    fn transitions_match_the_tz_database() {
        let cases = [
            ("CET-1CEST,M3.5.0,M10.5.0/3", 1_774_746_000, 3600, 7200), // Europe/Vienna 2026-03-29
            ("CET-1CEST,M3.5.0,M10.5.0/3", 1_792_890_000, 7200, 3600), // 2026-10-25
            ("CET-1CEST,M3.5.0,M10.5.0/3", 1_806_195_600, 3600, 7200), // 2027-03-28
            ("EST5EDT,M3.2.0,M11.1.0", 1_772_953_200, -18_000, -14_400), // America/New_York 2026-03-08
            ("EST5EDT,M3.2.0,M11.1.0", 1_793_512_800, -14_400, -18_000), // 2026-11-01
            ("AEST-10AEDT,M10.1.0,M4.1.0/3", 1_775_318_400, 39_600, 36_000), // Australia/Sydney 2026-04-05
            ("AEST-10AEDT,M10.1.0,M4.1.0/3", 1_791_043_200, 36_000, 39_600), // 2026-10-04
        ];
        for (rule, t, before, after) in cases {
            let r = TzRule::parse(rule).unwrap();
            assert_eq!((r.offset_at(t - 1), r.offset_at(t)), (before, after), "{rule} at {t}");
        }
    }

    #[test]
    fn fixed_offsets_and_bad_rules() {
        assert_eq!(TzRule::parse("UTC0").unwrap().offset_at(1_800_000_000), 0);
        assert_eq!(TzRule::parse("<+03>-3").unwrap().offset_at(1_800_000_000), 10_800);
        assert_eq!(TzRule::parse("IST-5:30").unwrap().offset_at(1_800_000_000), 19_800);
        for bad in ["", "CET", "C-1", "CET-1CEST", "CET-1CEST,M3.5.0", "CET-1CEST,M13.5.0,M10.5.0", "CET-1CEST,J60,M10.5.0", "CET-1 x"] {
            assert_eq!(TzRule::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn civil_dates_round_trip() {
        for days in [-1, 0, 59, 365, 10_000, 20_536, 30_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
    }
}
