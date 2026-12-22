//! Reading what Google Takeout knows about exported files.
//!
//! Takeout puts a JSON sidecar beside each media file, holding when it was
//! taken, a caption, a place and whether it is a favourite. This module parses
//! those sidecars and pairs them with their files. Nothing here writes, and
//! nothing here does IO: the caller passes in bytes and file names.
//!
//! [`run`] is the one place that reads a Takeout folder: it finds the assets
//! already in a library that the folder describes and records, through
//! ordinary journal operations, what they are missing. The folder is only read.

pub mod pair;
pub mod sidecar;

use crate::{Instance, Result, io_err};
use fotela_protocol::journal::field::{CAPTURED, DESCRIPTION, GPS};
use fotela_protocol::{ContentHash, Op};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The tag given to an asset whose capture time came from Takeout in UTC,
/// until a person chooses its time zone.
pub const TIME_ZONE_UNKNOWN: &str = "time zone unknown";

/// The second tag of an asset whose Takeout taken time lies within a day of
/// its upload time: on real exports these are often scanning or upload
/// sessions rather than capture times, so they are marked to be told apart.
pub const DATE_NEAR_UPLOAD: &str = "date near upload";

/// How close to the upload time a taken time is "near upload", in seconds.
pub const NEAR_UPLOAD_SECONDS: i64 = 24 * 60 * 60;

/// Counts for one field.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct FieldCounts {
    /// Recorded (with --apply) or would be recorded (dry run).
    pub recorded: u64,
    /// The asset already had a value; the sidecar's was not used.
    pub already_had: u64,
    /// The sidecar has no value for this field.
    pub sidecar_has_none: u64,
    /// Capture time only: the taken time equals the upload time and was not used.
    pub upload_time: u64,
    /// Capture time only: recorded (counted in `recorded` too), but within a
    /// day of the upload time, so also tagged `date near upload`.
    pub near_upload: u64,
}

/// One month's suggestion for choosing a time zone.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MonthHint {
    /// `YYYY-MM` of the UTC times recorded for the tagged assets.
    pub month: String,
    /// Assets of this month that this run tags `time zone unknown`.
    pub tagged: u64,
    /// The suggested offset in minutes (EXIF local minus Google UTC), if any month has data.
    pub offset_min: Option<i32>,
    /// How many photos the suggestion is based on.
    pub based_on: u64,
    /// The month the suggestion was taken from, when it is not `month` itself.
    pub from_month: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct TakeoutReport {
    /// False for a dry run.
    pub applied: bool,
    pub media_files: u64,
    pub matched: u64,
    pub not_in_library: u64,
    pub different_content: u64,
    pub already_decided: u64,
    pub no_sidecar: u64,
    pub unreadable_sidecar: u64,
    pub captured: FieldCounts,
    pub description: FieldCounts,
    pub place: FieldCounts,
    pub favorite: FieldCounts,
    /// Ordered by month.
    pub months: Vec<MonthHint>,
}

const WALL_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

/// Read the Takeout folder `dir` into library `slug`. With `apply` false
/// nothing is written anywhere.
pub fn run(instance: &Instance, slug: &str, dir: &Path, apply: bool) -> Result<TakeoutReport> {
    let lib = instance.library(slug)?.library_id.clone();
    let conn = instance.index().conn();

    // Every non-hidden file below `dir`, grouped by directory.
    let mut by_dir: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    let walker = walkdir::WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
    for entry in walker {
        let entry = entry.map_err(|e| {
            let path = e.path().unwrap_or(dir).to_owned();
            let source = e.into_io_error().unwrap_or_else(|| std::io::Error::other("directory loop"));
            crate::Error::Io { path, source }
        })?;
        if entry.file_type().is_file() {
            let parent = entry.path().parent().unwrap_or(dir).to_owned();
            by_dir
                .entry(parent)
                .or_default()
                .push(entry.file_name().to_string_lossy().into_owned());
        }
    }

    // Media files with their sidecar names.
    let mut media: Vec<(PathBuf, PathBuf, String, Option<String>)> = Vec::new();
    for (parent, names) in &by_dir {
        let paired = pair::pair(names, |sidecar_name| {
            let bytes = std::fs::read(parent.join(sidecar_name)).ok()?;
            sidecar::parse(&bytes)?.title
        });
        for name in names {
            if name.to_lowercase().ends_with(".json") {
                continue;
            }
            let path = parent.join(name);
            let rel = path.strip_prefix(dir).unwrap_or(&path).to_owned();
            media.push((rel, path, name.clone(), paired.get(name).cloned()));
        }
    }
    media.sort_by(|a, b| a.0.as_os_str().as_encoded_bytes().cmp(b.0.as_os_str().as_encoded_bytes()));

    let mut report = TakeoutReport {
        applied: apply,
        media_files: media.len() as u64,
        ..Default::default()
    };
    let mut decided: BTreeSet<String> = BTreeSet::new();
    // (diff in minutes, month index) of every usable sample.
    let mut samples: Vec<(i32, i64)> = Vec::new();
    let mut tagged: BTreeMap<i64, u64> = BTreeMap::new();

    for (_, path, name, sidecar_name) in &media {
        let size = std::fs::metadata(path).map_err(io_err(path))?.len();
        let candidates = fotela_index::primary_blobs_named(conn, &lib, name, size)?;
        if candidates.is_empty() {
            report.not_in_library += 1;
            continue;
        }
        let hash = hash_file(path)?;
        let Some(asset) = candidates.iter().find(|c| c.content_hash == hash) else {
            report.different_content += 1;
            continue;
        };
        report.matched += 1;
        if decided.contains(&asset.asset_id) {
            report.already_decided += 1;
            continue;
        }
        let Some(sidecar_name) = sidecar_name else {
            report.no_sidecar += 1;
            continue;
        };
        let sidecar_path = path.with_file_name(sidecar_name);
        let Some(sc) = std::fs::read(&sidecar_path).ok().and_then(|b| sidecar::parse(&b)) else {
            report.unreadable_sidecar += 1;
            continue;
        };
        decided.insert(asset.asset_id.clone());
        let id = asset.asset_id.clone();
        let Some(values) = fotela_index::asset_values(conn, &id)? else {
            continue;
        };
        let mut ops: Vec<Op> = Vec::new();

        // Capture time.
        let taken = sc.taken.filter(|t| *t > 0);
        let usable = taken.filter(|t| sc.created != Some(*t));
        if values.captured_local.is_some() {
            report.captured.already_had += 1;
        } else if taken.is_none() {
            report.captured.sidecar_has_none += 1;
        } else if usable.is_none() {
            report.captured.upload_time += 1;
        } else if let Some((t, wall, month)) = usable.and_then(|t| Some((t, utc_wall(t)?, utc_month(t)?))) {
            report.captured.recorded += 1;
            *tagged.entry(month).or_default() += 1;
            ops.push(Op::TagAdd {
                assets: vec![id.clone()],
                tag: TIME_ZONE_UNKNOWN.to_owned(),
            });
            // Tags first, then the time (an interrupted run must not leave
            // a time without its flags).
            if sc.created.is_some_and(|c| (c - t).abs() < NEAR_UPLOAD_SECONDS) {
                report.captured.near_upload += 1;
                ops.push(Op::TagAdd {
                    assets: vec![id.clone()],
                    tag: DATE_NEAR_UPLOAD.to_owned(),
                });
            }
            ops.push(Op::FieldSet {
                asset: id.clone(),
                name: CAPTURED.to_owned(),
                value: serde_json::json!({ "local": wall, "offset_min": 0 }),
            });
        } else {
            report.captured.sidecar_has_none += 1;
        }

        // Month samples.
        if let (Some(exif), Some(t)) = (&values.exif_captured_local, usable)
            && let (Some(local), Some(month)) = (parse_wall(exif), utc_month(t))
        {
            let diff = local - t;
            if diff % 900 == 0 && (diff / 60).abs() <= 14 * 60 {
                samples.push(((diff / 60) as i32, month));
            }
        }

        // Description.
        if values.description.is_some() {
            report.description.already_had += 1;
        } else if let Some(text) = &sc.description {
            report.description.recorded += 1;
            ops.push(Op::FieldSet {
                asset: id.clone(),
                name: DESCRIPTION.to_owned(),
                value: serde_json::Value::String(text.clone()),
            });
        } else {
            report.description.sidecar_has_none += 1;
        }

        // Place.
        if values.has_place {
            report.place.already_had += 1;
        } else if let Some((lat, lon)) = sc.place {
            report.place.recorded += 1;
            ops.push(Op::FieldSet {
                asset: id.clone(),
                name: GPS.to_owned(),
                value: serde_json::json!({ "lat": lat, "lon": lon }),
            });
        } else {
            report.place.sidecar_has_none += 1;
        }

        // Favourite.
        if values.favorite {
            report.favorite.already_had += 1;
        } else if sc.favorited {
            report.favorite.recorded += 1;
            ops.push(Op::FavoriteSet {
                assets: vec![id.clone()],
                value: true,
            });
        } else {
            report.favorite.sidecar_has_none += 1;
        }

        if apply {
            for op in ops {
                instance.submit(slug, op, None, "takeout")?;
            }
        }
    }

    report.months = month_hints(&tagged, &samples);
    Ok(report)
}

/// For each tagged month, the most common offset among that month's samples,
/// or else the nearest month's that has any.
pub(crate) fn month_hints(tagged: &BTreeMap<i64, u64>, samples: &[(i32, i64)]) -> Vec<MonthHint> {
    // month -> diff -> count; diffs ascending, so a tie keeps the smaller.
    let mut per_month: BTreeMap<i64, BTreeMap<i32, u64>> = BTreeMap::new();
    for (diff, month) in samples {
        *per_month.entry(*month).or_default().entry(*diff).or_default() += 1;
    }
    let best = |diffs: &BTreeMap<i32, u64>| {
        let mut best: Option<(i32, u64)> = None;
        for (d, n) in diffs {
            if best.is_none_or(|(_, bn)| *n > bn) {
                best = Some((*d, *n));
            }
        }
        best
    };
    tagged
        .iter()
        .map(|(month, count)| {
            let own = per_month.get(month).and_then(best);
            let (found, from) = match own {
                Some(found) => (Some(found), None),
                None => {
                    let nearest = per_month.keys().min_by_key(|m| ((**m - month).abs(), **m)).copied();
                    match nearest {
                        Some(m) => (per_month.get(&m).and_then(best), Some(month_name(m))),
                        None => (None, None),
                    }
                }
            };
            MonthHint {
                month: month_name(*month),
                tagged: *count,
                offset_min: found.map(|(d, _)| d),
                based_on: found.map_or(0, |(_, n)| n),
                from_month: from,
            }
        })
        .collect()
}

fn month_name(index: i64) -> String {
    format!("{:04}-{:02}", index.div_euclid(12), index.rem_euclid(12) + 1)
}

fn utc_datetime(seconds: i64) -> Option<jiff::civil::DateTime> {
    let ts = jiff::Timestamp::from_second(seconds).ok()?;
    Some(jiff::tz::Offset::UTC.to_datetime(ts))
}

/// `YYYY-MM-DDTHH:MM:SS` of a Unix time in UTC.
pub(crate) fn utc_wall(seconds: i64) -> Option<String> {
    Some(utc_datetime(seconds)?.strftime(WALL_FORMAT).to_string())
}

/// Month number (`year * 12 + month - 1`) of a Unix time in UTC.
pub(crate) fn utc_month(seconds: i64) -> Option<i64> {
    let dt = utc_datetime(seconds)?;
    Some(i64::from(dt.year()) * 12 + i64::from(dt.month()) - 1)
}

/// A wall time as written in the index, read as if it were UTC, in Unix seconds.
pub(crate) fn parse_wall(text: &str) -> Option<i64> {
    let dt = jiff::civil::DateTime::strptime(WALL_FORMAT, text).ok()?;
    Some(jiff::tz::Offset::UTC.to_timestamp(dt).ok()?.as_second())
}

fn hash_file(path: &Path) -> Result<ContentHash> {
    let mut f = std::fs::File::open(path).map_err(io_err(path))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(io_err(path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(ContentHash::from_bytes(hasher.finalize().as_bytes()))
}
