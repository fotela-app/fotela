//! Writes a folder of made-up photos and videos with one of everything the page must show, so
//! that a browser can be walked over it. No real photo is used.
//!
//! `cargo run -q -p fotela --example sample_photos -- <folder>` creates `<folder>`; an existing
//! non-empty one is refused.

use fotela_media::testkit::{CLIP_CODECS, CLIP_ONE_SECOND, CLIP_QUARTERS_SIDEWAYS, JpegSpec, jpeg, photo_jpeg, picture_png};
use std::path::Path;
use std::process::ExitCode;

/// What [`write_all`] wrote: the files under `family/` and under `flagged/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub family: usize,
    pub flagged: usize,
}

/// Dated photos in `family/many`: three timeline pages of 240 and several years.
const MANY: u32 = 600;

/// Writes the samples into `folder` (created if missing). The bytes are always the same.
pub fn write_all(folder: &Path) -> std::io::Result<Counts> {
    // Dates go back from 2024-12-28, two days at a time.
    let newest = days_from_civil(2024, 12, 28);
    for i in 0..MANY {
        let (y, m, d) = civil_from_days(newest - 2 * i64::from(i));
        let date = format!("{y:04}:{m:02}:{d:02} 10:00:00");
        let bytes = photo_jpeg(
            &JpegSpec {
                date_time_original: Some(&date),
                payload: format!("sample {i}").as_bytes(),
                ..Default::default()
            },
            64,
            48,
        );
        put(folder, &format!("family/many/p{i:03}.jpg"), &bytes)?;
    }

    // A lens named, and only the physical focal length, as most Canon, Fujifilm and DNG files have it.
    let wide = JpegSpec {
        lens_model: Some("Synthetic 50mm F2"),
        focal_length: Some((50, 1)),
        ..dated("2025:03:01 12:00:00", b"wide")
    };
    put(folder, "family/big/wide.jpg", &photo_jpeg(&wide, 1600, 1000))?;
    put(
        folder,
        "family/big/tall.jpg",
        &photo_jpeg(&dated("2025:03:02 12:00:00", b"tall"), 1000, 1600),
    )?;
    let turned = JpegSpec {
        date_time_original: Some("2025:05:01 09:30:00"),
        offset_time_original: Some("+02:00"),
        make: Some("Fotela"),
        model: Some("Synthetic Cam"),
        orientation: Some(6),
        gps: Some((52.52, 13.405)),
        // The whole exposure, as a phone writes it: a 35 mm equivalent, the shutter in nanoseconds, a third of a stop under.
        focal_length: Some((425, 100)),
        focal_length_35mm: Some(26),
        f_number: Some((178, 100)),
        exposure_time: Some((8_333_333, 1_000_000_000)),
        iso: Some(64),
        exposure_bias: Some((-1, 3)),
        payload: b"turned",
        ..Default::default()
    };
    put(folder, "family/big/turned.jpg", &photo_jpeg(&turned, 1200, 800))?;

    put(
        folder,
        "family/live/IMG_1.JPG",
        &photo_jpeg(&dated("2025:06:01 18:00:00", b"live still"), 800, 600),
    )?;
    put(folder, "family/live/IMG_1.MOV", CLIP_QUARTERS_SIDEWAYS.bytes)?;

    put(folder, "family/video/one-second.mp4", CLIP_ONE_SECOND.bytes)?;
    put(folder, "family/video/vp9.webm", clip("vp9.webm"))?;
    put(folder, "family/video/h263.3gp", clip("h263.3gp"))?;

    put(
        folder,
        "family/none/broken.jpg",
        &jpeg(&dated("2025:02:14 12:00:00", b"broken")),
    )?;
    put(folder, "family/none/undated-a.png", &picture_png(b"undated a", 64, 48))?;
    put(folder, "family/none/undated-b.png", &picture_png(b"undated b", 64, 48))?;

    // Quotes are not allowed in Windows file names.
    let name = if cfg!(windows) {
        "Ünïcode — été & fun.jpg"
    } else {
        "Ünïcode — été & \"fun\".jpg"
    };
    put(
        folder,
        &format!("family/names/{name}"),
        &photo_jpeg(&dated("2025:07:04 15:00:00", b"names"), 64, 48),
    )?;

    let undated_one = photo_jpeg(&undated_spec(b"undated one"), 320, 240);
    let undated_two = photo_jpeg(&undated_spec(b"undated two"), 320, 240);
    put(folder, "flagged/t1.jpg", &undated_one)?;
    put(folder, "flagged/t2.jpg", &undated_two)?;

    put(folder, "takeout/t1.jpg", &undated_one)?;
    put(folder, "takeout/t2.jpg", &undated_two)?;
    put(folder, "takeout/t1.jpg.json", SIDECAR.as_bytes())?;
    put(folder, "takeout/t2.jpg.json", SECOND_SIDECAR.as_bytes())?;

    Ok(Counts {
        family: count_files(&folder.join("family"))?,
        flagged: count_files(&folder.join("flagged"))?,
    })
}

/// Taken 2015-07-04 19:00:00 UTC.
const SIDECAR: &str = r#"{"title":"t1.jpg","description":"","creationTime":{"timestamp":"1500000000"},"photoTakenTime":{"timestamp":"1436036400"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;

/// Taken 2015-08-04 UTC.
const SECOND_SIDECAR: &str = r#"{"title":"t2.jpg","description":"","creationTime":{"timestamp":"1500000000"},"photoTakenTime":{"timestamp":"1438700000"},"geoData":{"latitude":0.0,"longitude":0.0}}"#;

fn dated<'a>(date: &'a str, payload: &'a [u8]) -> JpegSpec<'a> {
    JpegSpec {
        date_time_original: Some(date),
        payload,
        ..Default::default()
    }
}

/// A photo with no date, for Takeout to date.
fn undated_spec(payload: &[u8]) -> JpegSpec<'_> {
    JpegSpec {
        date_time_original: None,
        payload,
        ..Default::default()
    }
}

/// The bytes of a clip from `testkit`, by file name.
fn clip(name: &str) -> &'static [u8] {
    CLIP_CODECS
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no clip named {name}"))
        .bytes
}

fn put(folder: &Path, rel: &str, bytes: &[u8]) -> std::io::Result<()> {
    let path = folder.join(rel);
    std::fs::create_dir_all(path.parent().expect("a file below the folder"))?;
    std::fs::write(path, bytes)
}

/// The number of regular files below `root`, or 0 when it does not exist.
fn count_files(root: &Path) -> std::io::Result<usize> {
    let mut count = 0;
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        count += if path.is_dir() { count_files(&path)? } else { 1 };
    }
    Ok(count)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn main() -> ExitCode {
    let Some(folder) = std::env::args_os().nth(1) else {
        eprintln!("usage: sample_photos <folder>");
        return ExitCode::from(2);
    };
    let folder = Path::new(&folder);
    let refused = match std::fs::read_dir(folder) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => false,
    };
    if refused {
        eprintln!("{} is not empty; choose a folder that does not exist yet", folder.display());
        return ExitCode::from(2);
    }
    match write_all(folder) {
        Ok(counts) => {
            println!(
                "{}",
                serde_json::json!({ "family": counts.family, "flagged": counts.flagged })
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("cannot write the samples to {}: {e}", folder.display());
            ExitCode::from(2)
        }
    }
}
