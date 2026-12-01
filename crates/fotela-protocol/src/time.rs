//! Two time types, deliberately dependency-free.
//!
//! * [`Timestamp`]: an instant, UTC, second precision. Text form
//!   `YYYY-MM-DDTHH:MM:SSZ`.
//! * [`LocalDateTime`]: a wall-clock reading with no zone attached, exactly as
//!   a camera recorded it. Text form `YYYY-MM-DDTHH:MM:SS`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// A wall-clock date and time with no time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalDateTime {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
}

impl LocalDateTime {
    /// Years are limited to 1000..=9999 so that the text form (and the file
    /// names derived from it) always has a four-digit year.
    pub fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Option<Self> {
        if !(1000..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        if day == 0 || day > days_in_month(year as i64, month) || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        Some(Self {
            year: year as u16,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
            second: second as u8,
        })
    }

    pub fn parse(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        if b.len() != 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
            return None;
        }
        let n = |r: std::ops::Range<usize>| -> Option<u32> {
            let part = &s[r];
            if part.bytes().all(|c| c.is_ascii_digit()) {
                part.parse().ok()
            } else {
                None
            }
        };
        Self::new(n(0..4)? as i32, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?)
    }

    pub fn year(&self) -> u16 {
        self.year
    }
    pub fn month(&self) -> u8 {
        self.month
    }
    pub fn day(&self) -> u8 {
        self.day
    }
    pub fn hour(&self) -> u8 {
        self.hour
    }
    pub fn minute(&self) -> u8 {
        self.minute
    }
    pub fn second(&self) -> u8 {
        self.second
    }

    /// Seconds since the Unix epoch if this reading were UTC.
    pub fn as_utc_seconds(&self) -> i64 {
        days_from_civil(self.year as i64, self.month as u32, self.day as u32) * 86_400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
    }

    /// Milliseconds since the epoch of the instant this reading denotes, given
    /// its offset from UTC in minutes. With no offset the reading is taken as
    /// UTC (design doc §7.2, `sort_ts`).
    pub fn sort_millis(&self, offset_min: Option<i32>) -> i64 {
        (self.as_utc_seconds() - offset_min.unwrap_or(0) as i64 * 60) * 1000
    }
}

impl fmt::Display for LocalDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

impl Serialize for LocalDateTime {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for LocalDateTime {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid local date-time {s:?}")))
    }
}

/// An instant in UTC with second precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn from_unix_seconds(secs: i64) -> Self {
        Self(secs)
    }
    pub fn unix_seconds(&self) -> i64 {
        self.0
    }
    pub fn unix_millis(&self) -> i64 {
        self.0 * 1000
    }
    pub fn parse(s: &str) -> Option<Self> {
        let body = s.strip_suffix('Z')?;
        Some(Self(LocalDateTime::parse(body)?.as_utc_seconds()))
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0.div_euclid(86_400);
        let rem = self.0.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            y,
            m,
            d,
            rem / 3600,
            rem % 3600 / 60,
            rem % 60
        )
    }
}

impl Serialize for Timestamp {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid timestamp {s:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_text() {
        assert_eq!(Timestamp::from_unix_seconds(0).to_string(), "1970-01-01T00:00:00Z");
        let t = Timestamp::parse("2026-11-25T08:12:44Z").unwrap();
        assert_eq!(t.unix_seconds(), 1_795_594_364);
        assert_eq!(t.to_string(), "2026-11-25T08:12:44Z");
        assert!(Timestamp::parse("2026-11-25T08:12:44").is_none());
        assert!(Timestamp::parse("2026-11-25 08:12:44Z").is_none());
    }

    #[test]
    fn roundtrip_many_days() {
        for secs in (-2_000_000_000i64..4_000_000_000).step_by(86_399 * 37) {
            let t = Timestamp::from_unix_seconds(secs);
            assert_eq!(Timestamp::parse(&t.to_string()), Some(t));
        }
    }

    #[test]
    fn local_validation() {
        assert!(LocalDateTime::new(2019, 2, 29, 0, 0, 0).is_none());
        assert!(LocalDateTime::new(2020, 2, 29, 0, 0, 0).is_some());
        assert!(LocalDateTime::new(999, 1, 1, 0, 0, 0).is_none());
        assert!(LocalDateTime::parse("0000-00-00T00:00:00").is_none());
        assert!(LocalDateTime::parse("2019-06-12T08:31:+0").is_none());
        let l = LocalDateTime::parse("2019-06-12T08:31:00").unwrap();
        assert_eq!(l.to_string(), "2019-06-12T08:31:00");
    }

    #[test]
    fn sort_millis_uses_offset() {
        let l = LocalDateTime::parse("2019-06-12T08:31:00").unwrap();
        let utc = Timestamp::parse("2019-06-12T00:31:00Z").unwrap().unix_millis();
        assert_eq!(l.sort_millis(Some(480)), utc);
        assert_eq!(
            l.sort_millis(None),
            Timestamp::parse("2019-06-12T08:31:00Z").unwrap().unix_millis()
        );
    }
}
