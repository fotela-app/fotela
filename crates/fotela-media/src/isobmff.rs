//! Just enough ISO BMFF / QuickTime parsing to read one string value out of
//! `moov/meta` (the `mdta` key/value store Apple devices write).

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
