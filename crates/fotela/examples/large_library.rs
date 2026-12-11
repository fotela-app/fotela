//! Writes a folder of made-up photos whose sizes, orientations, dates and zones look like a real
//! camera roll, so that the virtualised timeline can be tried at a large count. No real photo is
//! used, and the same count always gives the same bytes.
//!
//! `cargo run -p fotela --example large_library -- <folder> <count>` creates `<folder>` (a debug build
//! writes the same bytes as a release one, 5200 photos in about 3 s);
//! an existing non-empty one is refused. It prints one JSON line with what it wrote.

use fotela_media::testkit::{CLIP_CODECS, CLIP_ONE_SECOND, CLIP_QUARTERS_SIDEWAYS, JpegSpec, photo_jpeg};
use std::path::Path;
use std::process::ExitCode;

/// A small linear congruential generator, so that the output needs no `rand` crate.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// The index of the entry picked by its weight; the weights add up to 100.
    fn weighted(&mut self, weights: &[u64]) -> usize {
        let mut r = self.below(100);
        for (i, w) in weights.iter().enumerate() {
            if r < *w {
                return i;
            }
            r -= w;
        }
        weights.len() - 1
    }
}

/// Picture sizes; the panorama is the 3 % at 96 x 32.
const SIZES: [(u32, u32); 8] = [(64, 48), (48, 64), (64, 64), (72, 48), (48, 72), (96, 32), (32, 96), (64, 36)];
const SIZE_WEIGHTS: [u64; 8] = [40, 20, 8, 10, 6, 3, 2, 11];

const ORIENTATIONS: [Option<u16>; 5] = [None, Some(1), Some(6), Some(8), Some(3)];
const ORIENTATION_WEIGHTS: [u64; 5] = [55, 25, 12, 6, 2];

/// `offset_time_original` of a dated photo.
const ZONES: [&str; 5] = ["+09:00", "+01:00", "-05:00", "+05:30", "+00:00"];
const ZONE_WEIGHTS: [u64; 5] = [25, 25, 20, 10, 20];

/// Bursts of photos on one day: the band, by weight, and the length is uniform within it.
const BURST_BANDS: [(u64, u64); 4] = [(1, 1), (2, 5), (6, 30), (31, 120)];
const BURST_WEIGHTS: [u64; 4] = [40, 35, 20, 5];

/// The first photo of a burst, in minutes after midnight: 08:00.
const BURST_START: u64 = 8 * 60;

/// What [`write_all`] wrote.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub photos: u32,
    pub undated: u32,
    pub month_end_pairs: u32,
    pub clips: u32,
}

/// Writes `count` photos and the clips into `folder` (created if missing).
pub fn write_all(folder: &Path, count: u32) -> std::io::Result<Counts> {
    let mut rng = Lcg(20261201);
    let first_day = days_from_civil(2005, 1, 1);
    let last_day = days_from_civil(2026, 11, 30);
    let mut counts = Counts::default();

    // The burst in progress: its day (days since 1970-01-01), the minute of its next photo, and
    // how many photos are left in it.
    let mut day = 0;
    let mut minute = BURST_START;
    let mut left = 0;

    let mut n = 0;
    while n < count {
        // Every 400th photo is the first of a month-end pair, when both halves fit in `count`.
        if n % 400 == 399 && n + 1 < count {
            let pick = first_day + rng.below((last_day - first_day + 1) as u64) as i64;
            let (y, m, _) = civil_from_days(pick);
            let (next_y, next_m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let first_of_next = days_from_civil(next_y, next_m, 1);
            let last_of_month = first_of_next - 1;
            let (ly, lm, ld) = civil_from_days(last_of_month);
            let (ny, nm, nd) = civil_from_days(first_of_next);

            let late = format!("{ly:04}:{lm:02}:{ld:02} 23:30:00");
            let early = format!("{ny:04}:{nm:02}:{nd:02} 00:10:00");
            let (size, orientation) = (
                SIZES[rng.weighted(&SIZE_WEIGHTS)],
                ORIENTATIONS[rng.weighted(&ORIENTATION_WEIGHTS)],
            );
            write_photo(folder, n, Some(&late), Some("-04:00"), size, orientation)?;
            write_photo(folder, n + 1, Some(&early), Some("+09:00"), size, orientation)?;
            counts.photos += 2;
            counts.month_end_pairs += 1;
            n += 2;
            continue;
        }

        if left == 0 {
            day = first_day + rng.below((last_day - first_day + 1) as u64) as i64;
            let (lo, hi) = BURST_BANDS[rng.weighted(&BURST_WEIGHTS)];
            left = lo + rng.below(hi - lo + 1);
            minute = BURST_START;
        }

        let size = SIZES[rng.weighted(&SIZE_WEIGHTS)];
        let orientation = ORIENTATIONS[rng.weighted(&ORIENTATION_WEIGHTS)];
        let zone = ZONES[rng.weighted(&ZONE_WEIGHTS)];
        let undated = rng.below(100) < 3;

        let (y, m, d) = civil_from_days(day);
        let local = format!("{y:04}:{m:02}:{d:02} {:02}:{:02}:00", minute / 60, minute % 60);
        // Each photo of a burst is one to five minutes after the one before; the time wraps past
        // midnight and stays on the day.
        minute = (minute + 1 + rng.below(5)) % (24 * 60);
        left -= 1;

        if undated {
            write_photo(folder, n, None, None, size, orientation)?;
            counts.undated += 1;
        } else {
            write_photo(folder, n, Some(&local), Some(zone), size, orientation)?;
        }
        counts.photos += 1;
        n += 1;
    }

    let mut clips: Vec<(&str, &[u8])> = vec![
        (CLIP_QUARTERS_SIDEWAYS.name, CLIP_QUARTERS_SIDEWAYS.bytes),
        (CLIP_ONE_SECOND.name, CLIP_ONE_SECOND.bytes),
    ];
    clips.extend(CLIP_CODECS.iter().map(|clip| (clip.name, clip.bytes)));
    for (name, bytes) in clips {
        put(&folder.join("clips").join(name), bytes)?;
        counts.clips += 1;
    }

    Ok(counts)
}

/// Writes photo `n` as `<folder>/<n / 1000>/IMG_<n>.JPG`. A photo with no `date` has no make or
/// model either.
fn write_photo(
    folder: &Path,
    n: u32,
    date: Option<&str>,
    offset: Option<&str>,
    (width, height): (u32, u32),
    orientation: Option<u16>,
) -> std::io::Result<()> {
    let payload = format!("large {n}");
    let spec = JpegSpec {
        date_time_original: date,
        offset_time_original: offset,
        make: date.map(|_| "Apple"),
        model: date.map(|_| "iPhone 8"),
        orientation,
        payload: payload.as_bytes(),
        ..Default::default()
    };
    let bytes = photo_jpeg(&spec, width, height);
    put(
        &folder.join(format!("{:03}", n / 1000)).join(format!("IMG_{n:06}.JPG")),
        &bytes,
    )
}

/// Writes `bytes` to `path`, creating the folders above it.
fn put(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().expect("a file below the folder"))?;
    std::fs::write(path, bytes)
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
    let args: Vec<_> = std::env::args_os().collect();
    let (Some(folder), Some(count)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: large_library <folder> <count>");
        return ExitCode::from(2);
    };
    let Some(count) = count.to_str().and_then(|c| c.parse::<u32>().ok()) else {
        eprintln!("<count> must be a whole number of photos, not {}", count.to_string_lossy());
        return ExitCode::from(2);
    };
    let folder = Path::new(folder);
    let refused = match std::fs::read_dir(folder) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => false,
    };
    if refused {
        eprintln!("{} is not empty; choose a folder that does not exist yet", folder.display());
        return ExitCode::from(2);
    }
    match write_all(folder, count) {
        Ok(counts) => {
            println!(
                "{{\"photos\":{},\"undated\":{},\"month_end_pairs\":{},\"clips\":{}}}",
                counts.photos, counts.undated, counts.month_end_pairs, counts.clips
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("cannot write the library to {}: {e}", folder.display());
            ExitCode::from(2)
        }
    }
}
