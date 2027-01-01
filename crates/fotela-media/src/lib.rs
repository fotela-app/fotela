//! Type sniffing and metadata extraction (design doc §5.2).
//!
//! Two questions are answered here, both from file *content* only, because
//! the answers decide a blob's permanent path:
//!
//! * what is it ([`sniff`]) — which fixes the canonical extension;
//! * when was it taken, and the other facts in the sidecar's `exif` section
//!   ([`extract`]).
//!
//! Neither of them decodes pixels. [`extract`] reads the pixel size of JPEG,
//! PNG, GIF and WebP from the file header, which the `image` crate parses
//! without decoding the picture; decoding happens only in [`thumbnail`],
//! whose output is a cache and never influences a path or a sidecar. No
//! external program is ever run for a sidecar, so the facts are the same on
//! every machine.

mod child;
pub mod faces;
mod heif;
pub mod helper;
mod icc;
mod isobmff;
pub mod photo;
pub mod raw;
pub mod remote;
mod scratch;
pub mod search;
pub mod similar;
mod sniff;
mod source;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
mod thumb;
pub mod video;
pub mod worker;

pub use faces::{Described, DetectedFace, FaceEngine, FaceHelper, FaceModel, FaceSession, Faces, face_engine};
pub use heif::{HeifDecoder, heif_decoder};
pub use raw::{RawHelper, raw_helper};
pub use scratch::decode_in;
pub use sniff::{Class, Kind, Sniff, sniff};
pub use source::{InPlace, Source};
pub use thumb::{
    PREVIEW_EDGE, Stored, THUMB_VERSION, TILE_EDGE, ThumbError, Thumbnail, can_copy, can_thumbnail, developed_at_size,
    shown_aspect, thumbnail, upright,
};
pub use video::{VideoDecoder, video_decoder};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDateTime, Timelike};
use fotela_protocol::{Exif, Exposure, Gps, LocalDateTime};
use nom_exif::{EntryValue, ExifDateTime, ExifTag, MediaParser, MediaSource, TrackInfoTag};
use std::io::{Read, Seek, SeekFrom};

/// Live Photo videos are about three seconds long. A same-named video longer
/// than this is not treated as the moving half of a still.
pub const LIVE_VIDEO_MAX_MS: u64 = 5_000;

fn local(dt: NaiveDateTime) -> Option<LocalDateTime> {
    LocalDateTime::new(dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute(), dt.second())
}

fn aware(dt: DateTime<FixedOffset>) -> Option<(LocalDateTime, Option<i32>)> {
    Some((local(dt.naive_local())?, Some(dt.offset().local_minus_utc() / 60)))
}

fn text(v: Option<&EntryValue>) -> Option<String> {
    let s = v?.as_str()?.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if s.is_empty() { None } else { Some(s.to_owned()) }
}

fn dimension(v: Option<&EntryValue>) -> Option<u32> {
    let n = v?.try_as_integer()?;
    if (1..=1_000_000).contains(&n) { Some(n as u32) } else { None }
}

/// Read the facts recorded inside a file. Never fails: a file whose metadata
/// cannot be read simply yields fewer facts (and ends up under `undated/`).
pub fn extract<R: Read + Seek>(reader: &mut R, kind: &Kind) -> Exif {
    // The parsers below are fuzz-tested, but a panic in a metadata parser
    // must never take an import down with it.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match kind.class {
        Class::Image => {
            let mut out = extract_image(reader);
            // The header describes the pixels actually stored; an EXIF size
            // can be left behind by an editor that resized the picture.
            if let Some((width, height)) = header_size(reader, kind) {
                out.width = Some(width);
                out.height = Some(height);
            }
            out
        }
        Class::Video => extract_video(reader),
    }));
    result.unwrap_or_default()
}

/// The stored (not turned) pixel size from the header of the formats the
/// `image` crate reads, without decoding pixels. `None` for other formats
/// (HEIC, AVIF, DNG keep the size their metadata records) and for a header
/// that cannot be read.
fn header_size<R: Read + Seek>(reader: &mut R, kind: &Kind) -> Option<(u32, u32)> {
    let format = match kind.mime {
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/png" => image::ImageFormat::Png,
        "image/gif" => image::ImageFormat::Gif,
        "image/webp" => image::ImageFormat::WebP,
        _ => return None,
    };
    reader.seek(SeekFrom::Start(0)).ok()?;
    let (width, height) = image::ImageReader::with_format(std::io::BufReader::new(&mut *reader), format)
        .into_dimensions()
        .ok()?;
    let bounded = |n: u32| (1..=1_000_000).contains(&n).then_some(n);
    Some((bounded(width)?, bounded(height)?))
}

/// The streaming parser wants at least this many bytes before it will look
/// at a file at all; anything shorter is handed over from memory instead.
const STREAMING_MIN: u64 = 4096;

/// Rewinds `reader`. Returns the whole content if the file is tiny.
fn tiny<R: Read + Seek>(reader: &mut R) -> Option<Vec<u8>> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    if len >= STREAMING_MIN {
        return None;
    }
    let mut bytes = Vec::with_capacity(len as usize);
    reader.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// When the streaming parser gives up, this much of the file is read into
/// memory and parsed from there.
const WHOLE_FILE_MAX: u64 = 96 << 20;

fn exif_from_memory(bytes: Vec<u8>) -> Option<nom_exif::Exif> {
    let iter = MediaSource::from_memory(bytes)
        .and_then(|s| MediaParser::new().parse_exif(s))
        .ok()?;
    Some(iter.into())
}

fn parse_exif<R: Read + Seek>(reader: &mut R) -> Option<nom_exif::Exif> {
    if let Some(bytes) = tiny(reader) {
        return exif_from_memory(bytes);
    }
    match MediaSource::seekable(&mut *reader).and_then(|s| MediaParser::new().parse_exif(s)) {
        Ok(iter) => return Some(iter.into()),
        Err(nom_exif::Error::ExifNotFound) => return None,
        Err(_) => {}
    }
    // The streaming parser fails on some well-formed files that the same
    // library reads fine from memory (seen on TIFF-based DNG from phones).
    // Parse the whole file from memory, never a prefix: a prefix could yield
    // only some of the tags, and the capture time decides a permanent path.
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    if len > WHOLE_FILE_MAX {
        return None;
    }
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = Vec::with_capacity(len as usize);
    reader.read_to_end(&mut bytes).ok()?;
    exif_from_memory(bytes)
}

fn extract_image<R: Read + Seek>(reader: &mut R) -> Exif {
    let mut out = Exif::default();
    let Some(exif) = parse_exif(reader) else { return out };

    // DateTimeOriginal, else DateTimeDigitized. The wall-clock reading is kept
    // as written; the offset is recorded next to it when the file has one.
    for tag in [ExifTag::DateTimeOriginal, ExifTag::CreateDate] {
        let parsed = match exif.get(tag).and_then(|v| v.as_datetime()) {
            Some(ExifDateTime::Aware(dt)) => aware(dt),
            Some(ExifDateTime::Naive(dt)) => local(dt).map(|l| (l, None)),
            None => None,
        };
        if let Some((captured, offset)) = parsed {
            out.captured_local = Some(captured);
            out.captured_offset_min = offset;
            break;
        }
    }
    out.width = dimension(exif.get(ExifTag::ExifImageWidth)).or_else(|| dimension(exif.get(ExifTag::ImageWidth)));
    out.height = dimension(exif.get(ExifTag::ExifImageHeight)).or_else(|| dimension(exif.get(ExifTag::ImageHeight)));
    if out.width.is_none() || out.height.is_none() {
        out.width = None;
        out.height = None;
    }
    out.orientation = exif
        .get(ExifTag::Orientation)
        .and_then(|v| v.try_as_integer())
        .filter(|n| (1..=8).contains(n))
        .map(|n| n as u16);
    out.camera_make = text(exif.get(ExifTag::Make));
    out.camera_model = text(exif.get(ExifTag::Model));
    out.gps = exif
        .gps_info()
        .and_then(|g| Gps::rounded(g.latitude_decimal()?, g.longitude_decimal()?, g.altitude_meters()));
    out.content_identifier = match exif.get(ExifTag::MakerNote) {
        Some(EntryValue::Undefined(note) | EntryValue::U8Array(note)) => apple_content_identifier(note),
        _ => None,
    };
    out.exposure = exposure(&exif);
    out
}

/// The lens and exposure, each only when the file has it. Zero means unknown (a manual lens
/// writes 0 for its focal length and f-number); only the exposure bias may be 0.
fn exposure(exif: &nom_exif::Exif) -> Exposure {
    let number = |tag| exif.get(tag)?.try_as_float().and_then(Exposure::rounded);
    let positive = |tag| number(tag).filter(|v| *v > 0.0);
    let whole = |tag| {
        match exif.get(tag)? {
            EntryValue::U16Array(values) => values.first().map(|v| u32::from(*v)),
            v => v.try_as_integer().and_then(|n| u32::try_from(n).ok()),
        }
        .filter(|n| *n > 0)
    };
    Exposure {
        lens_model: text(exif.get(ExifTag::LensModel)),
        focal_length_mm: positive(ExifTag::FocalLength),
        focal_length_35mm: whole(ExifTag::FocalLengthIn35mmFilm),
        f_number: positive(ExifTag::FNumber),
        exposure_time: exif.get(ExifTag::ExposureTime).and_then(fraction),
        iso: whole(ExifTag::ISOSpeedRatings),
        exposure_bias_ev: number(ExifTag::ExposureBiasValue),
    }
}

/// A positive EXIF rational as a fraction in lowest terms: `10/5000` is `"1/500"`, `20/10` is
/// `"2"`.
fn fraction(v: &EntryValue) -> Option<String> {
    let (n, d) = match v {
        EntryValue::URational(r) => (u64::from(r.numerator()), u64::from(r.denominator())),
        EntryValue::IRational(r) => (u64::try_from(r.numerator()).ok()?, u64::try_from(r.denominator()).ok()?),
        _ => return None,
    };
    if n == 0 || d == 0 {
        return None;
    }
    let gcd = {
        let (mut a, mut b) = (n, d);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let (n, d) = (n / gcd, d / gcd);
    Some(if d == 1 { n.to_string() } else { format!("{n}/{d}") })
}

/// A content identifier is kept only in the shape Apple writes it, a UUID
/// (`5A1B2C3D-0000-4000-8000-123456789ABC`), as written: two files are paired
/// on this value, so a misread must never look like one.
fn identifier(raw: &str) -> Option<String> {
    let s = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    let shaped = s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        });
    shaped.then(|| s.to_owned())
}

/// The content identifier in an Apple MakerNote (EXIF tag `0x927C`): the
/// same value is in the video half of a Live Photo.
///
/// The note is `Apple iOS\0\0\x01MM`, then a big-endian IFD: an entry count
/// and 12-byte entries (tag, type, count, value or offset), offsets counted
/// from the first byte of the note. The identifier is tag `0x0011`, ASCII.
/// (Checked on 2026-11-27 against a real iPhone picture and its video.)
fn apple_content_identifier(note: &[u8]) -> Option<String> {
    const HEADER: &[u8] = b"Apple iOS\0\0\x01MM";
    const TAG: u16 = 0x0011;
    const ASCII: u16 = 2;
    let u16_at = |at: usize| Some(u16::from_be_bytes(note.get(at..at.checked_add(2)?)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_be_bytes(note.get(at..at.checked_add(4)?)?.try_into().ok()?));
    if note.get(..HEADER.len())? != HEADER {
        return None;
    }
    let count = usize::from(u16_at(HEADER.len())?);
    for n in 0..count {
        let at = HEADER.len() + 2 + 12 * n;
        if u16_at(at)? != TAG {
            continue;
        }
        if u16_at(at + 2)? != ASCII {
            return None;
        }
        let len = u32_at(at + 4)? as usize;
        if len > 64 {
            return None;
        }
        let start = if len <= 4 { at + 8 } else { u32_at(at + 8)? as usize };
        let bytes = note.get(start..start.checked_add(len)?)?;
        return identifier(&String::from_utf8_lossy(bytes));
    }
    None
}

fn extract_video<R: Read + Seek>(reader: &mut R) -> Exif {
    let mut out = Exif::default();

    // 1. Apple's `com.apple.quicktime.creationdate`: the only time in a
    //    QuickTime file that carries the local wall clock and its offset.
    if let Some(value) = isobmff::quicktime_key(reader, "com.apple.quicktime.creationdate")
        && let Some((captured, offset)) = parse_iso8601(&value)
    {
        out.captured_local = Some(captured);
        out.captured_offset_min = offset;
    }
    out.content_identifier =
        isobmff::quicktime_key(reader, "com.apple.quicktime.content.identifier").and_then(|v| identifier(&v));
    out.rotation = isobmff::video_rotation(reader);

    let parsed = match tiny(reader) {
        Some(bytes) => MediaSource::from_memory(bytes).and_then(|s| MediaParser::new().parse_track(s)),
        None => MediaSource::seekable(&mut *reader).and_then(|s| MediaParser::new().parse_track(s)),
    };
    let Ok(info) = parsed else { return out };

    // 2. Otherwise the container's creation time, which is UTC: used as is,
    //    with offset 0. A zero value (1904-01-01, "not set") is ignored.
    if out.captured_local.is_none()
        && let Some(EntryValue::DateTime(dt)) = info.get(TrackInfoTag::CreateDate)
        && let Some(found) = container_time(*dt).and_then(aware)
    {
        out.captured_local = Some(found.0);
        out.captured_offset_min = found.1;
    }
    out.duration_ms = info.get(TrackInfoTag::DurationMs).and_then(|v| v.as_u64());
    out.width = dimension(info.get(TrackInfoTag::Width));
    out.height = dimension(info.get(TrackInfoTag::Height));
    if out.width.is_none() || out.height.is_none() {
        out.width = None;
        out.height = None;
    }
    out.camera_make = text(info.get(TrackInfoTag::Make));
    out.camera_model = text(info.get(TrackInfoTag::Model));
    out.gps = info
        .gps_info()
        .and_then(|g| Gps::rounded(g.latitude_decimal()?, g.longitude_decimal()?, g.altitude_meters()));
    out
}

/// Seconds between 1904-01-01, the epoch the container format specifies, and
/// 1970-01-01.
const QT_EPOCH_OFFSET: i64 = 2_082_844_800;

/// Make sense of a movie header's creation time.
///
/// The format counts seconds from 1904. Some writers (older Android phones
/// among them) store Unix time instead, which then reads as a date in the
/// 1940s. No video file was created before 1970, so such a value is taken as
/// Unix time; ffmpeg applies the same rule. Zero means "not set".
fn container_time(dt: DateTime<FixedOffset>) -> Option<DateTime<FixedOffset>> {
    let seconds = dt.timestamp();
    if seconds == -QT_EPOCH_OFFSET {
        return None;
    }
    if seconds < 0 {
        return dt.checked_add_signed(chrono::Duration::seconds(QT_EPOCH_OFFSET));
    }
    Some(dt)
}

/// `YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH[:]MM|±HH]`, as written by Apple devices
/// (`2019-06-12T08:31:00+0800`) and by tools that normalise it.
fn parse_iso8601(s: &str) -> Option<(LocalDateTime, Option<i32>)> {
    let s = s.trim();
    let wall = LocalDateTime::parse(s.get(..19)?)?;
    let mut rest = &s[19..];
    if let Some(frac) = rest.strip_prefix('.') {
        rest = frac.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" => None,
        "Z" | "z" => Some(0),
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = rest[1..].chars().filter(|c| *c != ':').collect();
            if !(digits.len() == 2 || digits.len() == 4) || !digits.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let hours: i32 = digits[..2].parse().ok()?;
            let minutes: i32 = if digits.len() == 4 { digits[2..].parse().ok()? } else { 0 };
            if hours > 14 || minutes > 59 {
                return None;
            }
            Some(sign * (hours * 60 + minutes))
        }
    };
    Some((wall, offset))
}

/// This program's own path, after symbolic links, which is where the bundled
/// helpers are looked for: a `fotela` linked into a folder on `PATH` must
/// find the ones beside the real file, and on macOS `current_exe` gives the
/// link itself. Windows keeps the path as given.
pub(crate) fn running_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(unix)]
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    Some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(count: u16, entries: &[(u16, u16, u32, u32)], tail: &[u8]) -> Vec<u8> {
        let mut out = b"Apple iOS\0\0\x01MM".to_vec();
        out.extend_from_slice(&count.to_be_bytes());
        for (tag, kind, len, value) in entries {
            out.extend_from_slice(&tag.to_be_bytes());
            out.extend_from_slice(&kind.to_be_bytes());
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&value.to_be_bytes());
        }
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(tail);
        out
    }

    #[test]
    fn a_maker_note_gives_its_identifier_whatever_else_it_holds() {
        let id = "5A1B2C3D-0000-4000-8000-123456789ABC";
        let tail = format!("{id}\0");
        // Two entries, so the string sits at 14 + 2 + 24 + 4.
        let good = note(2, &[(0x0001, 9, 1, 14), (0x0011, 2, 37, 44)], tail.as_bytes());
        assert_eq!(apple_content_identifier(&good).as_deref(), Some(id));
    }

    #[test]
    fn a_damaged_maker_note_does_not_panic_and_yields_nothing() {
        let id = b"5A1B2C3D-0000-4000-8000-123456789ABC\0";
        let good = note(1, &[(0x0011, 2, 37, 32)], id);
        assert!(apple_content_identifier(&good).is_some());
        for cut in 0..good.len() {
            assert_eq!(apple_content_identifier(&good[..cut]), None, "cut at {cut}");
        }
        let mut wrong_header = good.clone();
        wrong_header[0] = b'N';
        let mut little_endian = good.clone();
        little_endian[12..14].copy_from_slice(b"II");
        for bad in [
            Vec::new(),
            b"Apple iOS\0\0\x01MM".to_vec(),
            note(65535, &[], b""),
            note(1, &[(0x0011, 2, 37, 4000)], id),
            note(1, &[(0x0011, 2, 37, u32::MAX)], id),
            note(1, &[(0x0011, 2, 65, 32)], &[b'A'; 80]),
            note(1, &[(0x0011, 7, 37, 32)], id),
            note(1, &[(0x0012, 2, 37, 32)], id),
            note(1, &[(0x0011, 2, 4, 0x4142_4300)], b""),
            wrong_header,
            little_endian,
        ] {
            assert_eq!(apple_content_identifier(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_a_uuid_is_an_identifier() {
        let id = "5a1b2c3d-0000-4000-8000-123456789abc";
        assert_eq!(identifier(id).as_deref(), Some(id), "kept as written");
        assert_eq!(identifier(&format!(" {id}\0\0")).as_deref(), Some(id));
        for bad in [
            "",
            "not-a-uuid",
            "5A1B2C3D-0000-4000-8000-123456789ABG",
            "5A1B2C3D-0000-4000-8000-123456789AB",
            "5A1B2C3D-0000-4000-8000-123456789ABCD",
            "5A1B2C3D00000-4000-8000-123456789ABC",
            "5A1B2C3D-0000-4000-8000-12345678é9A",
        ] {
            assert_eq!(identifier(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn iso8601_variants() {
        let wall = LocalDateTime::parse("2019-06-12T08:31:00").unwrap();
        for (text, offset) in [
            ("2019-06-12T08:31:00+0800", Some(480)),
            ("2019-06-12T08:31:00+08:00", Some(480)),
            ("2019-06-12T08:31:00+08", Some(480)),
            ("2019-06-12T08:31:00-0330", Some(-210)),
            ("2019-06-12T08:31:00Z", Some(0)),
            ("2019-06-12T08:31:00.123Z", Some(0)),
            ("2019-06-12T08:31:00", None),
        ] {
            assert_eq!(parse_iso8601(text), Some((wall, offset)), "{text}");
        }
        for bad in [
            "",
            "2019-06-12",
            "2019-06-12T08:31:00+8",
            "2019-06-12T08:31:00 0800",
            "2019-13-12T08:31:00Z",
            "2019-06-12T08:31:00+9900",
        ] {
            assert_eq!(parse_iso8601(bad), None, "{bad}");
        }
    }
}
