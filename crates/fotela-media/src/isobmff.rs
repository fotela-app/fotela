//! Just enough ISO BMFF / QuickTime parsing to read one string value out of
//! `moov/meta` (the `mdta` key/value store Apple devices write), and the quarter
//! turn of the video track's display matrix.

use std::io::{Read, Seek, SeekFrom};

/// A `moov` larger than this is not read (hours of video have a few MiB).
const MAX_MOOV: u64 = 256 << 20;

struct BoxRef<'a> {
    kind: [u8; 4],
    body: &'a [u8],
}

/// Iterate the boxes laid out back to back in `data`.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = BoxRef<'_>> {
    std::iter::from_fn(move || {
        if data.len() < 8 {
            return None;
        }
        let size32 = u32::from_be_bytes(data[0..4].try_into().unwrap()) as u64;
        let kind: [u8; 4] = data[4..8].try_into().unwrap();
        let (header, size) = match size32 {
            0 => (8usize, data.len() as u64),
            1 => (16usize, u64::from_be_bytes(data.get(8..16)?.try_into().unwrap())),
            n => (8usize, n),
        };
        if size < header as u64 || size > data.len() as u64 {
            return None;
        }
        let (this, rest) = data.split_at(size as usize);
        data = rest;
        Some(BoxRef {
            kind,
            body: &this[header..],
        })
    })
}

fn find<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|b| &b.kind == kind).map(|b| b.body)
}

/// Read the body of the top-level `moov` box.
fn read_moov<R: Read + Seek>(reader: &mut R) -> Option<Vec<u8>> {
    let end = reader.seek(SeekFrom::End(0)).ok()?;
    let mut pos = 0u64;
    while pos + 8 <= end {
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let mut header = [0u8; 16];
        reader.read_exact(&mut header[..8]).ok()?;
        let size32 = u32::from_be_bytes(header[0..4].try_into().unwrap()) as u64;
        let (header_len, size) = match size32 {
            0 => (8, end - pos),
            1 => {
                reader.read_exact(&mut header[8..16]).ok()?;
                (16, u64::from_be_bytes(header[8..16].try_into().unwrap()))
            }
            n => (8, n),
        };
        if size < header_len || pos + size > end {
            return None;
        }
        if &header[4..8] == b"moov" {
            let body_len = size - header_len;
            if body_len > MAX_MOOV {
                return None;
            }
            let mut body = vec![0u8; body_len as usize];
            reader.read_exact(&mut body).ok()?;
            return Some(body);
        }
        pos += size;
    }
    None
}

/// The children of a `meta` box. QuickTime writes `meta` as a plain
/// container; ISO files write it as a full box with four bytes of
/// version/flags first.
fn meta_children(meta: &[u8]) -> &[u8] {
    let plausible = |d: &[u8]| {
        boxes(d)
            .next()
            .is_some_and(|b| matches!(&b.kind, b"hdlr" | b"keys" | b"ilst"))
    };
    if plausible(meta) {
        meta
    } else if meta.len() >= 4 && plausible(&meta[4..]) {
        &meta[4..]
    } else {
        &[]
    }
}

fn lookup(meta: &[u8], wanted: &str) -> Option<String> {
    let children = meta_children(meta);
    let keys = find(children, b"keys")?;
    let ilst = find(children, b"ilst")?;
    // keys: version/flags, entry count, then (size, namespace, name) entries.
    let count = u32::from_be_bytes(keys.get(4..8)?.try_into().unwrap()) as usize;
    let index = boxes(keys.get(8..)?).take(count).position(|k| k.body == wanted.as_bytes())?;
    // ilst: one child per value, its type being the 1-based key index.
    let item = boxes(ilst).find(|b| u32::from_be_bytes(b.kind) as usize == index + 1)?;
    let data = find(item.body, b"data")?;
    // data: type indicator (1 = UTF-8), locale, then the value.
    if u32::from_be_bytes(data.get(0..4)?.try_into().unwrap()) != 1 {
        return None;
    }
    String::from_utf8(data.get(8..)?.to_vec()).ok()
}

/// The UTF-8 value stored under `key` in the movie's `mdta` metadata.
pub(crate) fn quicktime_key<R: Read + Seek>(reader: &mut R, key: &str) -> Option<String> {
    let moov = read_moov(reader)?;
    let direct = find(&moov, b"meta").and_then(|m| lookup(m, key));
    direct.or_else(|| {
        find(&moov, b"udta")
            .and_then(|u| find(u, b"meta"))
            .and_then(|m| lookup(m, key))
    })
}

/// The handler type of a `trak` (`vide`, `soun`, …), from `mdia/hdlr`: a full
/// box, then four bytes of pre-defined zero, then the type.
fn handler(trak: &[u8]) -> Option<[u8; 4]> {
    let hdlr = find(find(trak, b"mdia")?, b"hdlr")?;
    hdlr.get(8..12)?.try_into().ok()
}

/// How far the frames of the first video track are turned clockwise when shown,
/// from its `tkhd` matrix: 90, 180 or 270. `None` for no turn, for a matrix that
/// is not a plain quarter turn (a mirror, a scale, a shear), or when there is no
/// video track.
///
/// `tkhd` is a full box: version 0 has 4-byte times and duration (the matrix at
/// byte 40), version 1 has 8-byte ones (at 52). The matrix is nine big-endian
/// `i32`, `a b u c d v x y w`, with `a b c d` in 16.16 fixed point; a point
/// `(x, y)` is shown at `(a x + c y, b x + d y)`, with y pointing down.
fn turn_of(tkhd: &[u8]) -> Option<u16> {
    let at = match *tkhd.first()? {
        0 => 40,
        1 => 52,
        _ => return None,
    };
    let word = |n: usize| -> Option<i32> { Some(i32::from_be_bytes(tkhd.get(at + 4 * n..at + 4 * n + 4)?.try_into().ok()?)) };
    const ONE: i32 = 1 << 16;
    match (word(0)?, word(1)?, word(3)?, word(4)?) {
        (0, ONE, n, 0) if n == -ONE => Some(90),
        (a, 0, 0, d) if a == -ONE && d == -ONE => Some(180),
        (0, n, ONE, 0) if n == -ONE => Some(270),
        _ => None,
    }
}

/// See [`turn_of`].
pub(crate) fn video_rotation<R: Read + Seek>(reader: &mut R) -> Option<u16> {
    let moov = read_moov(reader)?;
    let trak = boxes(&moov).find(|b| &b.kind == b"trak" && handler(b.body) == Some(*b"vide"))?;
    turn_of(find(trak.body, b"tkhd")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{CLIP_CODECS, CLIP_HLG, CLIP_ONE_SECOND, CLIP_QUARTERS_SIDEWAYS};
    use std::io::Cursor;

    fn tkhd(version: u8, matrix: [i32; 4]) -> Vec<u8> {
        let mut body = vec![version, 0, 0, 0];
        body.resize(if version == 0 { 40 } else { 52 }, 0);
        let [a, b, c, d] = matrix;
        for word in [a, b, 0, c, d, 0, 0, 0, 1 << 30] {
            body.extend_from_slice(&word.to_be_bytes());
        }
        body.extend_from_slice(&[0; 8]);
        body
    }

    #[test]
    fn each_quarter_turn_of_the_display_matrix_is_read_in_either_version_of_the_track_header() {
        const ONE: i32 = 1 << 16;
        for version in [0, 1] {
            assert_eq!(turn_of(&tkhd(version, [ONE, 0, 0, ONE])), None);
            assert_eq!(turn_of(&tkhd(version, [0, ONE, -ONE, 0])), Some(90));
            assert_eq!(turn_of(&tkhd(version, [-ONE, 0, 0, -ONE])), Some(180));
            assert_eq!(turn_of(&tkhd(version, [0, -ONE, ONE, 0])), Some(270));
        }
    }

    #[test]
    fn a_mirror_or_a_scale_is_not_a_turn() {
        const ONE: i32 = 1 << 16;
        assert_eq!(turn_of(&tkhd(0, [-ONE, 0, 0, ONE])), None);
        assert_eq!(turn_of(&tkhd(0, [0, ONE, ONE, 0])), None);
        assert_eq!(turn_of(&tkhd(0, [2 * ONE, 0, 0, 2 * ONE])), None);
        assert_eq!(turn_of(&[2, 0, 0, 0]), None);
        assert_eq!(turn_of(&[0, 0, 0]), None);
    }

    #[test]
    fn the_sideways_clip_is_turned_three_quarters_and_the_others_not_at_all() {
        // Stored turned a quarter clockwise (ffmpeg's `transpose=1`), so shown turned
        // back: a quarter anticlockwise, three quarters clockwise.
        let rotation = |bytes: &[u8]| video_rotation(&mut Cursor::new(bytes));
        assert_eq!(rotation(CLIP_QUARTERS_SIDEWAYS.bytes), Some(270));
        for clip in [CLIP_ONE_SECOND, CLIP_HLG].iter().chain(CLIP_CODECS.iter()) {
            assert_eq!(rotation(clip.bytes), None, "{}", clip.name);
        }
    }
}
