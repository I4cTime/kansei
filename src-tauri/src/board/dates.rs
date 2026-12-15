//! Dates (days since 1970-01-01; no chrono).

use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `YYYY-MM-DD` -> days, None when malformed or not a real date.
pub fn parse_date(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = &s[r];
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)? as u32, num(8..10)? as u32);
    if !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let days = days_from_civil(y, m, d);
    (civil_from_days(days) == (y, m, d)).then_some(days)
}

pub fn format_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 0 = Monday .. 6 = Sunday.
pub fn weekday(days: i64) -> usize {
    (days + 3).rem_euclid(7) as usize
}

/// "2026-11-01 Sunday".
pub(super) fn date_label(days: i64) -> String {
    format!("{} {}", format_date(days), WEEKDAYS[weekday(days)])
}

pub(super) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `YYYY-MM-DDTHH:MM:SSZ` for epoch seconds.
pub fn iso_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        format_date(days),
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Epoch seconds of an ISO UTC stamp (`YYYY-MM-DDTHH:MM:SS...`, offset ignored).
pub fn parse_iso_utc(s: &str) -> Option<i64> {
    let days = parse_date(s.get(0..10)?)?;
    if s.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    let part = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    Some(days * 86_400 + part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19)?)
}

/// The local calendar day of an epoch-milliseconds instant.
pub fn local_day_of_ms(ms: i64) -> i64 {
    let secs = ms.div_euclid(1000);
    #[cfg(unix)]
    {
        let t = secs as libc::time_t;
        // SAFETY: localtime_r only writes into the tm we own.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
        if ok {
            return days_from_civil(
                tm.tm_year as i64 + 1900,
                (tm.tm_mon + 1) as u32,
                tm.tm_mday as u32,
            );
        }
    }
    secs.div_euclid(86_400)
}

pub fn local_today() -> i64 {
    local_day_of_ms(now_secs() * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::test_support::*;

    #[test]
    fn date_maths() {
        assert_eq!(d("1970-01-01"), 0);
        assert_eq!(d("2026-11-01"), 20758);
        assert_eq!(weekday(d("2026-11-01")), 6, "Sunday");
        assert_eq!(weekday(d("2026-10-26")), 0, "Monday");
        assert_eq!(weekday(d("2024-02-29")), 3, "Thursday");
        assert_eq!(format_date(d("2026-12-28") + 6), "2027-01-03");
        assert_eq!(parse_date("2026-02-29"), None);
        assert_eq!(parse_date("2026-13-01"), None);
        assert_eq!(parse_date("2026-1-01"), None);
        for days in [-1000, 0, 19782, 20758, 40000] {
            assert_eq!(parse_date(&format_date(days)), Some(days));
        }
        assert_eq!(iso_utc(1_793_503_800), "2026-11-01T03:30:00Z");
        assert_eq!(parse_iso_utc("2026-11-01T03:30:00Z"), Some(1_793_503_800));
        assert_eq!(parse_iso_utc(""), None);
    }
}
