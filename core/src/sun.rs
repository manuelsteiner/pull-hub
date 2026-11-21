//! Sunrise and sunset from latitude, longitude and the date: the sunrise
//! equation as NOAA and most "auto dark mode" implementations use it
//! (https://en.wikipedia.org/wiki/Sunrise_equation, "Complete calculation on
//! Earth"). Accurate to a minute or two, which is plenty for switching the
//! theme. Pure; times are Unix seconds (UTC).

use crate::beans::Unix;

/// Vienna, the default location until another one is set.
pub const VIENNA: (f64, f64) = (48.2082, 16.3738);

/// Unix day 0 (1970-01-01) at noon UTC as a Julian date is 2440588.0.
const UNIX_EPOCH_JD: f64 = 2_440_587.5;
const J2000: f64 = 2_451_545.0;

/// What the sun does on the local day containing `day` (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SunDay {
    /// Sunrise and sunset (Unix seconds).
    RiseSet { rise: Unix, set: Unix },
    /// Polar day: the sun never sets.
    AlwaysUp,
    /// Polar night: the sun never rises.
    AlwaysDown,
}

/// Sunrise and sunset for the solar day around `at` at `lat`, `lon`
/// (degrees, north and east positive).
pub fn sun_day(at: Unix, lat: f64, lon: f64) -> SunDay {
    let rad = f64::to_radians;
    let jd = at as f64 / 86_400.0 + UNIX_EPOCH_JD;
    // Days since J2000 at the local solar noon closest to `at`.
    let n = (jd - J2000 - 0.0009 + lon / 360.0).round();
    let j_star = n + 0.0009 - lon / 360.0;
    let m = (357.5291_f64 + 0.985_600_28 * j_star).rem_euclid(360.0);
    let c = 1.9148 * rad(m).sin() + 0.02 * rad(2.0 * m).sin() + 0.0003 * rad(3.0 * m).sin();
    let lambda: f64 = (m + c + 180.0 + 102.9372).rem_euclid(360.0);
    let transit = J2000 + j_star + 0.0053 * rad(m).sin() - 0.0069 * rad(2.0 * lambda).sin();
    let sin_d = rad(lambda).sin() * rad(23.4397).sin();
    let cos_d = sin_d.asin().cos();
    // -0.833 degrees: refraction and the sun's radius (upper limb on the horizon).
    let cos_w = (rad(-0.833).sin() - rad(lat).sin() * sin_d) / (rad(lat).cos() * cos_d);
    if cos_w < -1.0 {
        return SunDay::AlwaysUp;
    }
    if cos_w > 1.0 {
        return SunDay::AlwaysDown;
    }
    let w = cos_w.acos().to_degrees() / 360.0;
    let unix = |j: f64| ((j - UNIX_EPOCH_JD) * 86_400.0).round() as Unix;
    SunDay::RiseSet { rise: unix(transit - w), set: unix(transit + w) }
}

/// Is the sun up at `at`?
pub fn is_day(at: Unix, lat: f64, lon: f64) -> bool {
    match sun_day(at, lat, lon) {
        SunDay::RiseSet { rise, set } => at >= rise && at < set,
        SunDay::AlwaysUp => true,
        SunDay::AlwaysDown => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unix seconds for a UTC date and time.
    fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> Unix {
        // Days from civil (H. Hinnant), enough for test dates.
        let y2 = if mo <= 2 { y - 1 } else { y };
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        (era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + mi * 60
    }

    /// Within 3 minutes (the table rounds to the minute; the equation is good to 1-2).
    fn near(got: Unix, want: Unix) -> bool {
        (got - want).abs() <= 3 * 60
    }

    #[test]
    fn vienna_solstices_and_equinox() {
        let (lat, lon) = VIENNA;
        // timeanddate.com's table for Vienna (looked up 2026-11-21), in UTC:
        // 2026-06-21 rise 04:53 CEST, set 20:58 CEST.
        let SunDay::RiseSet { rise, set } = sun_day(utc(2026, 6, 21, 10, 0), lat, lon) else { panic!() };
        assert!(near(rise, utc(2026, 6, 21, 2, 53)), "{}", (rise - utc(2026, 6, 21, 0, 0)) / 60);
        assert!(near(set, utc(2026, 6, 21, 18, 58)), "{}", (set - utc(2026, 6, 21, 0, 0)) / 60);
        // 2026-12-21 rise 07:42 CET, set 16:02 CET.
        let SunDay::RiseSet { rise, set } = sun_day(utc(2026, 12, 21, 10, 0), lat, lon) else { panic!() };
        assert!(near(rise, utc(2026, 12, 21, 6, 42)), "{}", (rise - utc(2026, 12, 21, 0, 0)) / 60);
        assert!(near(set, utc(2026, 12, 21, 15, 2)), "{}", (set - utc(2026, 12, 21, 0, 0)) / 60);
        // 2026-03-20 rise 05:57 CET, set 18:07 CET.
        let SunDay::RiseSet { rise, set } = sun_day(utc(2026, 3, 20, 10, 0), lat, lon) else { panic!() };
        assert!(near(rise, utc(2026, 3, 20, 4, 57)), "{}", (rise - utc(2026, 3, 20, 0, 0)) / 60);
        assert!(near(set, utc(2026, 3, 20, 17, 7)), "{}", (set - utc(2026, 3, 20, 0, 0)) / 60);
    }

    #[test]
    fn the_same_day_whatever_the_hour() {
        let (lat, lon) = VIENNA;
        let a = sun_day(utc(2026, 3, 20, 0, 30), lat, lon);
        let b = sun_day(utc(2026, 3, 20, 22, 30), lat, lon);
        assert_eq!(a, b);
    }

    #[test]
    fn day_and_night() {
        let (lat, lon) = VIENNA;
        assert!(is_day(utc(2026, 11, 21, 12, 0), lat, lon));
        assert!(!is_day(utc(2026, 11, 21, 20, 0), lat, lon));
        assert!(!is_day(utc(2026, 11, 21, 5, 0), lat, lon));
    }

    #[test]
    fn polar_day_and_night() {
        // Tromsø.
        assert_eq!(sun_day(utc(2026, 6, 21, 12, 0), 69.65, 18.96), SunDay::AlwaysUp);
        assert_eq!(sun_day(utc(2026, 12, 21, 12, 0), 69.65, 18.96), SunDay::AlwaysDown);
    }
}
