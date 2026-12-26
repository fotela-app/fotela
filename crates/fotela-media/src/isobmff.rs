//! Just enough ISO BMFF / QuickTime parsing to read one string value out of
//! `moov/meta` (the `mdta` key/value store Apple devices write), and the quarter
//! turn of the video track's display matrix. And which parts of the file one
//! picture of the video needs.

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

/// Where the bytes one picture of a video needs are.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Needed {
    /// In these parts of the file, `(offset, length)`, in order and apart from each other.
    Parts {
        parts: Vec<(u64, u64)>,
        /// The index comes before the pictures, so the file can be read from its start as well.
        index_first: bool,
    },
    /// Not told, but the file can be read from its start: another format, or an MP4 in fragments.
    FromTheStart,
    /// Not told, and what describes the pictures comes after them or not at all.
    Unknown,
}

/// More than this is not taken for one picture. A second of 4K video with 400 Mbit/s has 50 MB.
const MAX_PARTS: u64 = 1 << 30;
/// How many pictures after the wanted one are taken along: a decoder reads ahead, by the pictures
/// that come out of order (16 at most) and by one for each of its threads (16 at most), and does not
/// stop at once.
const READ_AHEAD: u64 = 60;
/// A box beside the index and the pictures that is larger than this is left out.
const MAX_OTHER: u64 = 1 << 20;

/// What the picture `at_ms` after the start of the first video track needs, and every one before it.
pub(crate) fn needed<R: Read + Seek>(reader: &mut R, at_ms: u64) -> Needed {
    let Some(outer) = outer_boxes(reader) else {
        return Needed::FromTheStart;
    };
    let place = |kind: &[u8; 4]| outer.iter().position(|b| &b.kind == kind);
    let index_first = match (place(b"moov"), place(b"mdat")) {
        (Some(index), Some(pictures)) => index < pictures,
        (Some(_), None) => true,
        (None, _) => return Needed::Unknown,
    };
    let told = place(b"moof").is_none().then(|| read_moov(reader)).flatten();
    match told.and_then(|moov| parts(&outer, &moov, at_ms)) {
        Some(parts) => Needed::Parts { parts, index_first },
        None if index_first => Needed::FromTheStart,
        None => Needed::Unknown,
    }
}

struct Outer {
    kind: [u8; 4],
    at: u64,
    header: u64,
    size: u64,
}

/// The outermost boxes of the file as far as they are whole, up to the first fragment. `None` when
/// this is no such file.
fn outer_boxes<R: Read + Seek>(reader: &mut R) -> Option<Vec<Outer>> {
    let end = reader.seek(SeekFrom::End(0)).ok()?;
    let mut found: Vec<Outer> = Vec::new();
    let mut at = 0;
    while at + 8 <= end && found.last().is_none_or(|b| &b.kind != b"moof") {
        reader.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 16];
        reader.read_exact(&mut head[..8]).ok()?;
        let (header, size) = match u32::from_be_bytes(head[..4].try_into().unwrap()) {
            0 => (8, end - at),
            1 => {
                if reader.read_exact(&mut head[8..]).is_err() {
                    break;
                }
                (16, u64::from_be_bytes(head[8..].try_into().unwrap()))
            }
            n => (8, u64::from(n)),
        };
        let kind: [u8; 4] = head[4..8].try_into().unwrap();
        let first = [b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot"];
        if found.is_empty() && !first.contains(&&kind) {
            return None;
        }
        if size < header || size > end - at {
            break;
        }
        found.push(Outer { kind, at, header, size });
        at += size;
    }
    Some(found)
}

fn parts(outer: &[Outer], moov: &[u8], at_ms: u64) -> Option<Vec<(u64, u64)>> {
    if find(moov, b"mvex").is_some() {
        return None;
    }
    let trak = boxes(moov).find(|b| &b.kind == b"trak" && handler(b.body) == Some(*b"vide"))?;
    let mdia = find(trak.body, b"mdia")?;
    let clock = clock(find(mdia, b"mdhd")?)?;
    let table = Pictures::read(find(find(mdia, b"minf")?, b"stbl")?)?;
    let edits = find(trak.body, b"edts").and_then(|e| find(e, b"elst"));
    let shown = shown(edits, clock, self::clock(find(moov, b"mvhd")?)?, at_ms)?;

    // The pictures themselves, then what is around them.
    let mut parts = Vec::new();
    for (from, to) in shown {
        table.places(table.key_before(from), table.last_for(to), &mut parts)?;
    }
    parts.extend(outer.iter().map(|b| {
        let whole = matches!(&b.kind, b"ftyp" | b"moov") || (&b.kind != b"mdat" && b.size <= MAX_OTHER);
        (b.at, if whole { b.size } else { b.header })
    }));
    parts.sort_unstable();
    let mut apart: Vec<(u64, u64)> = Vec::with_capacity(parts.len());
    for (at, len) in parts {
        match apart.last_mut() {
            Some(last) if at <= last.0 + last.1 => last.1 = last.1.max(at.checked_add(len)? - last.0),
            _ => apart.push((at, len)),
        }
    }
    let end = outer.last().map(|b| b.at + b.size)?;
    let whole = apart.iter().all(|(at, len)| at.checked_add(*len).is_some_and(|to| to <= end));
    let sum: u64 = apart.iter().map(|p| p.1).sum();
    (whole && sum <= MAX_PARTS).then_some(apart)
}

fn u32_at(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u64::from(u32::from_be_bytes(bytes.try_into().ok()?)))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(8)?)?;
    Some(u64::from_be_bytes(bytes.try_into().ok()?))
}

/// The ticks in a second of an `mvhd` or `mdhd`.
fn clock(header: &[u8]) -> Option<u64> {
    let ticks = u32_at(header, if *header.first()? == 0 { 12 } else { 20 })?;
    (ticks > 0).then_some(ticks)
}

/// The stretches of the track, in its own `clock`, that are shown from the start up to `at_ms`. A
/// track that was cut starts later than at 0, or is of several stretches (its edit list, whose
/// lengths are in the clock of the `movie`). The one after the last needed is given too, as far as its
/// start: a decoder reads ahead.
fn shown(edits: Option<&[u8]>, clock: u64, movie: u64, at_ms: u64) -> Option<Vec<(u64, u64)>> {
    let mut left = at_ms.checked_mul(clock)?.div_ceil(1000);
    let Some(edits) = edits else {
        return Some(vec![(0, left)]);
    };
    let long = *edits.first()? == 1;
    let mut stretches = Vec::new();
    let mut reached = false;
    for n in 0..u32_at(edits, 4)? as usize {
        let at = 8 + n * if long { 20 } else { 12 };
        let (length, start) = match long {
            true => (u64_at(edits, at)?, u64_at(edits, at + 8)? as i64),
            false => (u32_at(edits, at)?, i64::from(u32_at(edits, at + 4)? as u32 as i32)),
        };
        // Nothing is shown for a while. What comes later is then sought too early, which does no harm.
        let Ok(start) = u64::try_from(start) else { continue };
        if reached {
            stretches.push((start, start));
            break;
        }
        if stretches.len() == 64 {
            return None;
        }
        // No length: up to the end.
        let length = match length {
            0 => u64::MAX,
            n => (u128::from(n) * u128::from(clock))
                .div_ceil(u128::from(movie))
                .try_into()
                .ok()?,
        };
        stretches.push((start, start.checked_add(left.min(length))?));
        reached = left < length;
        left = left.saturating_sub(length);
    }
    (!stretches.is_empty()).then_some(stretches)
}

/// The sample table of a video track: when each picture is decoded and where it lies.
struct Pictures<'a> {
    /// (how many, how long each)
    times: &'a [[u8; 8]],
    /// How far a picture is shown after it is decoded, at the least and at the most.
    shift: (i64, i64),
    /// The numbers of the key frames, from 1. `None`: every picture is one.
    keys: Option<&'a [[u8; 4]]>,
    /// One length for all, or 0.
    length: u64,
    lengths: &'a [[u8; 4]],
    count: u64,
    /// (first chunk, pictures in each, _), chunks from 1
    runs: &'a [[u8; 12]],
    chunks: &'a [u8],
    chunk_width: usize,
}

/// The entries of a full box after its count.
fn entries<const N: usize>(table: &[u8], from: usize, count: u64) -> Option<&[[u8; N]]> {
    let end = usize::try_from(count).ok()?.checked_mul(N)?.checked_add(from)?;
    Some(table.get(from..end)?.as_chunks::<N>().0)
}

fn word<const N: usize>(entry: &[u8; N], n: usize) -> u64 {
    u64::from(u32::from_be_bytes(entry[4 * n..4 * n + 4].try_into().unwrap()))
}

impl<'a> Pictures<'a> {
    fn read(stbl: &'a [u8]) -> Option<Self> {
        let table = |kind| find(stbl, kind);
        let counted = |t: &[u8]| u32_at(t, 4);
        let times = table(b"stts")?;
        let runs = table(b"stsc")?;
        let sizes = table(b"stsz")?;
        let (length, count) = (u32_at(sizes, 4)?, u32_at(sizes, 8)?);
        let shift = match table(b"ctts") {
            None => (0, 0),
            Some(t) => entries::<8>(t, 8, counted(t)?)?.iter().fold((0, 0), |(least, most), e| {
                let by = i64::from(word(e, 1) as u32 as i32);
                (by.min(least), by.max(most))
            }),
        };
        let (chunks, chunk_width) = match table(b"stco") {
            Some(t) => (t, 4),
            None => (table(b"co64")?, 8),
        };
        let bytes = usize::try_from(counted(chunks)?).ok()?.checked_mul(chunk_width)?;
        (count > 0).then_some(())?;
        Some(Self {
            times: entries(times, 8, counted(times)?)?,
            shift,
            keys: match table(b"stss") {
                None => None,
                Some(t) => Some(entries(t, 8, counted(t)?)?),
            },
            length,
            lengths: entries(sizes, 12, if length == 0 { count } else { 0 })?,
            count,
            runs: entries(runs, 8, counted(runs)?)?,
            chunks: chunks.get(8..8 + bytes)?,
            chunk_width,
        })
    }

    /// The picture, from 0, that is being decoded at `time`.
    fn at(&self, time: i64) -> u64 {
        let mut left = u64::try_from(time).unwrap_or(0);
        let mut before = 0;
        for run in self.times {
            let (many, long) = (word(run, 0), word(run, 1));
            if left < many * long {
                return (before + left / long).min(self.count - 1);
            }
            left -= many * long;
            before += many;
        }
        self.count - 1
    }

    /// The key frame from which the picture shown at `time` can be decoded.
    fn key_before(&self, time: u64) -> u64 {
        let latest = self.at((time as i64).saturating_sub(self.shift.1));
        match self.keys {
            None => latest,
            Some(keys) => keys
                .iter()
                .map(|k| word(k, 0).saturating_sub(1))
                .take_while(|k| *k <= latest)
                .last()
                .unwrap_or(0),
        }
    }

    /// The last picture to take for the one shown at `time`.
    fn last_for(&self, time: u64) -> u64 {
        let own = self.at((time as i64).saturating_sub(self.shift.0));
        (own + READ_AHEAD).min(self.count - 1)
    }

    /// The bytes of the pictures from `from` up to and without `to`.
    fn bytes(&self, from: u64, to: u64) -> Option<u64> {
        match self.length {
            0 => {
                let lengths = self.lengths.get(from as usize..to as usize)?;
                Some(lengths.iter().map(|l| word(l, 0)).sum())
            }
            n => n.checked_mul(to - from),
        }
    }

    /// Where the pictures `first` to `last` lie, added to `parts`.
    fn places(&self, first: u64, last: u64, parts: &mut Vec<(u64, u64)>) -> Option<()> {
        let mut picture = 0;
        let mut run = 0;
        for n in 0..self.chunks.len() / self.chunk_width {
            while self.runs.get(run + 1).is_some_and(|r| word(r, 0) <= n as u64 + 1) {
                run += 1;
            }
            let many = word(self.runs.get(run)?, 1);
            if picture > last {
                break;
            }
            if picture + many > first {
                let place = match self.chunk_width {
                    4 => u32_at(self.chunks, 4 * n)?,
                    _ => u64_at(self.chunks, 8 * n)?,
                };
                let from = first.max(picture);
                let to = (last + 1).min(picture + many);
                parts.push((place.checked_add(self.bytes(picture, from)?)?, self.bytes(from, to)?));
            }
            picture += many;
        }
        (picture > last).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{CLIP_CODECS, CLIP_FRAGMENTS, CLIP_HLG, CLIP_ONE_SECOND, CLIP_QUARTERS_SIDEWAYS};
    use crate::video::KNOWN_CLIP_FRONT as CLIP_KNOWN_FRONT;
    use std::io::Cursor;

    fn a_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes(), &kind[..], body].concat()
    }

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    /// `pictures` pictures of 100 bytes, 10 a second, in chunks of 10 that lie 10 000 bytes apart
    /// from `first` on, a key frame every `keys`, and the edit list and the shifts as given.
    fn index(pictures: u32, first: u64, keys: u32, edits: &[u32], shifts: &[u32]) -> Vec<u8> {
        let mut places = words(&[0, pictures / 10]);
        for n in 0..u64::from(pictures / 10) {
            places.extend((first + n * 10_000).to_be_bytes());
        }
        let sync: Vec<u32> = (0..pictures).step_by(keys as usize).map(|n| n + 1).collect();
        let mut stbl = [
            a_box(b"stts", &words(&[0, 1, pictures, 10])),
            a_box(b"stsc", &words(&[0, 1, 1, 10, 1])),
            a_box(b"stsz", &words(&[0, 100, pictures])),
            a_box(b"co64", &places),
            a_box(b"stss", &[words(&[0, sync.len() as u32]), words(&sync)].concat()),
        ]
        .concat();
        if !shifts.is_empty() {
            stbl.extend(a_box(
                b"ctts",
                &[words(&[0, shifts.len() as u32 / 2]), words(shifts)].concat(),
            ));
        }
        let mdia = [
            a_box(b"mdhd", &words(&[0, 0, 0, 100, 0, 0])),
            a_box(b"hdlr", &[&[0; 8], &b"vide"[..], &[0; 12]].concat()),
            a_box(b"minf", &a_box(b"stbl", &stbl)),
        ]
        .concat();
        let mut trak = a_box(b"mdia", &mdia);
        if !edits.is_empty() {
            let list = [words(&[0, edits.len() as u32 / 3]), words(edits)].concat();
            trak.extend(a_box(b"edts", &a_box(b"elst", &list)));
        }
        [a_box(b"mvhd", &words(&[0, 0, 0, 1000, 0])), a_box(b"trak", &trak)].concat()
    }

    fn parts_of(moov: &[u8], end: u64, at_ms: u64) -> Option<Vec<(u64, u64)>> {
        let pictures = Outer {
            kind: *b"mdat",
            at: 0,
            header: 16,
            size: end,
        };
        let mut parts = parts(&[pictures], moov, at_ms)?;
        assert_eq!(parts.remove(0), (0, 16), "the head of the box with the pictures");
        Some(parts)
    }

    #[test]
    fn the_pictures_up_to_the_moment_and_some_after_it_are_taken_wherever_they_lie() {
        // Beyond 4 GiB, so the places are of 64 bits. 1 s is picture 10, and 60 more are read ahead.
        let first = 5 << 30;
        let moov = index(1000, first, 1000, &[], &[]);
        let chunk = |n: u64, len: u64| (first + n * 10_000, len);
        let mut want: Vec<_> = (0..7).map(|n| chunk(n, 1000)).collect();
        want.push(chunk(7, 100));
        assert_eq!(parts_of(&moov, 6 << 30, 1000), Some(want));
        // One that would reach past the end of the file is not told.
        assert_eq!(parts_of(&moov, first + 50_000, 1000), None);
    }

    #[test]
    fn a_video_that_was_cut_starts_at_the_key_frame_before_the_cut() {
        let from = |edits: &[u32], shifts: &[u32]| {
            let parts = parts_of(&index(1000, 100_000, 25, edits, shifts), 2 << 20, 1000).unwrap();
            let picture = |at: u64| (at - 100_000) / 10_000 * 10 + (at - 100_000) % 10_000 / 100;
            let last = parts.last().unwrap();
            (picture(parts[0].0), picture(last.0) + last.1 / 100 - 1)
        };
        assert_eq!(from(&[], &[]), (0, 70));
        // Shown from 33 s on, which is picture 330.
        assert_eq!(from(&[60_000, 3300, 1 << 16], &[]), (325, 400));
        // Nothing is shown for the first two seconds.
        assert_eq!(from(&[2000, u32::MAX, 1 << 16, 60_000, 3300, 1 << 16], &[]), (325, 400));
        // Pictures are shown up to 6 later than they are decoded: the key frame 325 may come too late.
        assert_eq!(from(&[60_000, 3300, 1 << 16], &[1000, 60]), (300, 400));
    }

    #[test]
    fn a_video_of_several_stretches_has_each_that_is_reached_and_the_one_after() {
        // 0.5 s from 33 s, then 10 s from 50 s, then 80 s.
        let edits = [500, 3300, 1 << 16, 10_000, 5000, 1 << 16, 9000, 8000, 1 << 16];
        let moov = index(1000, 100_000, 10, &edits, &[]);
        let parts = parts_of(&moov, 2 << 20, 1000).unwrap();
        let chunks: Vec<u64> = parts.iter().map(|p| (p.0 - 100_000) / 10_000).collect();
        let want: Vec<u64> = (33..=39).chain(50..=56).chain(80..=86).collect();
        assert_eq!(chunks, want);
    }

    #[test]
    fn a_damaged_index_never_panics() {
        let whole = index(100, 1000, 10, &[60_000, 100, 1 << 16], &[100, 10]);
        assert!(parts_of(&whole, 1 << 20, 1000).is_some());
        let outer = [Outer {
            kind: *b"mdat",
            at: 0,
            header: 16,
            size: 1 << 20,
        }];
        for n in 0..whole.len() {
            let _ = parts(&outer, &whole[..n], 1000);
            for value in [0, 1, 0x7f, 0xff] {
                let mut bytes = whole.clone();
                bytes[n] = value;
                let _ = parts(&outer, &bytes, 1000);
            }
        }
    }

    #[test]
    fn a_format_that_is_read_from_its_start_is_told_from_one_that_cannot_be() {
        let needed = |bytes: &[u8]| needed(&mut Cursor::new(bytes), 1000);
        let clip = CLIP_QUARTERS_SIDEWAYS.bytes;
        assert!(matches!(needed(clip), Needed::Parts { index_first: false, .. }));
        assert!(matches!(needed(CLIP_KNOWN_FRONT), Needed::Parts { index_first: true, .. }));
        for clip in CLIP_CODECS
            .iter()
            .filter(|c| c.name.ends_with("avi") || c.name.ends_with("webm"))
        {
            assert_eq!(needed(clip.bytes), Needed::FromTheStart, "{}", clip.name);
        }
        assert_eq!(needed(CLIP_FRAGMENTS.bytes), Needed::FromTheStart);
        assert_eq!(needed(&clip[..clip.len() / 2]), Needed::Unknown);
        assert_eq!(needed(b""), Needed::Unknown);
    }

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
