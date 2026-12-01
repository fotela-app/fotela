//! The time-zone run: capture times recorded as UTC by the Takeout command
//! become the local time of an IANA zone, and the `time zone unknown` tag goes.

use crate::takeout::TIME_ZONE_UNKNOWN;
use crate::{Error, GroupItem, Instance, Result, Viewer};
use fotela_protocol::Op;
use fotela_protocol::journal::field::CAPTURED;
use jiff::civil::{Date, DateTime};
use jiff::tz::{TimeZone, TimeZoneDatabase};
use serde_json::json;

const ACTOR: &str = "time-zone";
/// Records handed to the journal in one group.
const GROUP: usize = 500;
const FORMAT: &str = "%Y-%m-%dT%H:%M:%S";
const ZONE_DATA: &str = "the IANA time-zone database compiled into fotela (jiff-tzdb)";

/// What a time-zone run did, or would do.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TimeZoneReport {
    /// False for a dry run.
    pub applied: bool,
    /// The zone as the database spells it, e.g. "America/New_York".
    pub zone: String,
    /// Always "the IANA time-zone database compiled into fotela (jiff-tzdb)".
    pub zone_data: String,
    /// Converted (or, in a dry run, to be converted).
    pub converted: u64,
    /// Flagged, but its UTC date is outside --from/--to.
    pub outside_range: u64,
    /// Flagged, but its capture time is missing or no longer UTC (a person changed it).
    pub changed_since: u64,
}

fn parse_date(name: &str, value: Option<&str>) -> Result<Option<Date>> {
    value
        .map(|v| Date::strptime("%Y-%m-%d", v).map_err(|_| Error::Rejected(format!("{name} {v:?} is not a date YYYY-MM-DD"))))
        .transpose()
}

/// The local time in `tz` and its offset in minutes for a UTC time, or
/// `None` when the time does not parse or the offset is not whole minutes.
fn from_utc(tz: &TimeZone, utc_local: &str) -> Option<(String, i64)> {
    let dt = DateTime::strptime(FORMAT, utc_local).ok()?;
    let ts = TimeZone::UTC.to_timestamp(dt).ok()?;
    let off = tz.to_offset(ts);
    if off.seconds() % 60 != 0 {
        return None;
    }
    Some((
        off.to_datetime(ts).strftime(FORMAT).to_string(),
        i64::from(off.seconds() / 60),
    ))
}

/// Whether `local` with `offset_min` is exactly what `tz` gives for that time.
fn is_already_in(tz: &TimeZone, local: &str, offset_min: i32) -> bool {
    let Ok(dt) = DateTime::strptime(FORMAT, local) else {
        return false;
    };
    let Ok(naive) = TimeZone::UTC.to_timestamp(dt) else {
        return false;
    };
    let Ok(ts) = jiff::Timestamp::from_second(naive.as_second() - i64::from(offset_min) * 60) else {
        return false;
    };
    let off = tz.to_offset(ts);
    off.seconds() % 60 == 0 && off.seconds() / 60 == offset_min && off.to_datetime(ts).strftime(FORMAT).to_string() == local
}

/// The UTC date of a recorded local time and its offset in minutes.
fn utc_date(local: &str, offset_min: i32) -> Option<Date> {
    if offset_min == 0 {
        local.get(..10).and_then(|d| Date::strptime("%Y-%m-%d", d).ok())
    } else {
        DateTime::strptime(FORMAT, local)
            .ok()
            .and_then(|dt| TimeZone::UTC.to_timestamp(dt).ok())
            .and_then(|ts| jiff::Timestamp::from_second(ts.as_second() - i64::from(offset_min) * 60).ok())
            .map(|ts| TimeZone::UTC.to_datetime(ts).date())
    }
}

/// The UTC date of a recorded time lies in the range.
fn in_range(local: &str, offset_min: i32, from: Option<Date>, to: Option<Date>) -> bool {
    match utc_date(local, offset_min) {
        Some(d) => from.is_none_or(|f| d >= f) && to.is_none_or(|t| d <= t),
        None => false,
    }
}

/// Convert the capture times of assets of `slug` tagged `time zone unknown`
/// from UTC to `zone`. `from` and `to` are dates `YYYY-MM-DD`, inclusive,
/// compared with the UTC date of the recorded time.
pub fn run(
    instance: &Instance,
    slug: &str,
    zone: &str,
    from: Option<&str>,
    to: Option<&str>,
    apply: bool,
) -> Result<TimeZoneReport> {
    let tz = TimeZoneDatabase::bundled()
        .get(zone)
        .map_err(|_| Error::Rejected(format!("unknown time zone {zone:?} (an IANA name such as America/New_York)")))?;
    let from = parse_date("--from", from)?;
    let to = parse_date("--to", to)?;
    if let (Some(f), Some(t)) = (from, to)
        && f > t
    {
        return Err(Error::Rejected(format!("--from {f} is after --to {t}")));
    }
    let lib = instance.library(slug)?.library_id.clone();

    let tagged = fotela_index::assets_tagged(instance.index().conn(), &lib, TIME_ZONE_UNKNOWN)?;
    let mut report = TimeZoneReport {
        applied: apply,
        zone: tz.iana_name().unwrap_or(zone).to_owned(),
        zone_data: ZONE_DATA.to_owned(),
        converted: 0,
        outside_range: 0,
        changed_since: 0,
    };
    let mut items: Vec<GroupItem> = Vec::new();
    let mut item = |op: Op| {
        items.push(GroupItem {
            op,
            op_id: None,
            actor: ACTOR.to_owned(),
        })
    };
    for asset in tagged {
        let (Some(local), Some(offset)) = (asset.captured_local.as_deref(), asset.captured_offset) else {
            report.changed_since += 1;
            continue;
        };
        let remove_tag = Op::TagRemove {
            assets: vec![asset.asset_id.clone()],
            tag: TIME_ZONE_UNKNOWN.to_owned(),
        };
        if offset == 0 {
            if !in_range(local, 0, from, to) {
                report.outside_range += 1;
                continue;
            }
            let Some((new_local, offset_min)) = from_utc(&tz, local) else {
                report.changed_since += 1;
                continue;
            };
            report.converted += 1;
            if apply {
                let set = Op::FieldSet {
                    asset: asset.asset_id.clone(),
                    name: CAPTURED.to_owned(),
                    value: json!({"local": new_local, "offset_min": offset_min}),
                };
                item(set);
                item(remove_tag);
            }
        } else if is_already_in(&tz, local, offset) {
            if in_range(local, offset, from, to) {
                report.converted += 1;
                if apply {
                    item(remove_tag);
                }
            } else {
                report.outside_range += 1;
            }
        } else {
            report.changed_since += 1;
        }
    }
    if apply {
        for chunk in items.chunks(GROUP) {
            for result in instance.submit_group(slug, chunk.to_vec())? {
                result.map_err(Error::Rejected)?;
            }
        }
    }
    Ok(report)
}

/// How many flagged assets were recorded in one month.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MonthCount {
    /// "YYYY-MM".
    pub month: String,
    pub count: u64,
}

/// Where the flagged assets of a library are in time.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Flagged {
    /// Months, by the UTC date of the recorded capture time, oldest first.
    pub months: Vec<MonthCount>,
    /// Flagged assets with no capture time, or one that does not parse.
    pub other: u64,
}

/// Where the assets of `slug` tagged `time zone unknown` are.
pub fn flagged(viewer: &Viewer, slug: &str) -> Result<Flagged> {
    let mut months: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    let mut other = 0;
    for asset in viewer.assets_tagged(slug, TIME_ZONE_UNKNOWN)? {
        let date = match (asset.captured_local.as_deref(), asset.captured_offset) {
            (Some(local), Some(offset)) => utc_date(local, offset),
            _ => None,
        };
        match date {
            Some(d) => *months.entry(d.strftime("%Y-%m").to_string()).or_default() += 1,
            None => other += 1,
        }
    }
    Ok(Flagged {
        months: months.into_iter().map(|(month, count)| MonthCount { month, count }).collect(),
        other,
    })
}

/// Every zone name of the database compiled into fotela, sorted.
pub fn zones() -> Vec<String> {
    let mut names: Vec<String> = TimeZoneDatabase::bundled()
        .available()
        .map(|n| n.as_str().to_owned())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_utc_time_becomes_the_local_time_of_the_zone() {
        let db = TimeZoneDatabase::bundled();
        let conv = |zone: &str, utc: &str| from_utc(&db.get(zone).unwrap(), utc).unwrap();
        assert_eq!(
            conv("America/New_York", "2015-07-04T19:00:00"),
            ("2015-07-04T15:00:00".into(), -240)
        );
        assert_eq!(
            conv("America/New_York", "2015-01-10T19:00:00"),
            ("2015-01-10T14:00:00".into(), -300)
        );
        assert_eq!(
            conv("Asia/Shanghai", "2015-07-04T19:00:00"),
            ("2015-07-05T03:00:00".into(), 480)
        );
        assert_eq!(
            conv("Europe/London", "2016-03-27T00:30:00"),
            ("2016-03-27T00:30:00".into(), 0)
        );
        assert_eq!(
            conv("Europe/London", "2016-03-27T01:30:00"),
            ("2016-03-27T02:30:00".into(), 60)
        );
    }
}
