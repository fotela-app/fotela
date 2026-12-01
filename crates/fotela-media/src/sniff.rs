//! Decide what a file is from its bytes. The source file's own extension is
//! never consulted: the same content must always get the same name.

use std::io::{Read, Seek, SeekFrom};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Image,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub class: Class,
    pub mime: &'static str,
    /// Canonical lower-case extension.
    pub ext: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniff {
    /// Imported by this version.
    Supported(Kind),
    /// Recognised as a photo or video format, but naming it correctly needs
    /// work that is not done yet (camera RAW, TIFF). Skipped rather than
    /// stored under a name that could never be corrected.
    Deferred(&'static str),
    /// Not a photo or video as far as this version can tell.
    Unknown,
}

const fn image(mime: &'static str, ext: &'static str) -> Sniff {
    Sniff::Supported(Kind {
        class: Class::Image,
        mime,
        ext,
    })
}
const fn video(mime: &'static str, ext: &'static str) -> Sniff {
    Sniff::Supported(Kind {
        class: Class::Video,
        mime,
        ext,
    })
}

const HEIC_BRANDS: [&[u8; 4]; 6] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx"];

fn sniff_ftyp(head: &[u8]) -> Option<Sniff> {
    if head.len() < 16 || &head[4..8] != b"ftyp" {
        return None;
    }
    let size = (u32::from_be_bytes(head[0..4].try_into().unwrap()) as usize).clamp(16, head.len());
    let major: &[u8; 4] = head[8..12].try_into().unwrap();
    let compatible: &[[u8; 4]] = head.get(16..size).unwrap_or(&[]).as_chunks::<4>().0;
    let has = |brands: &[&[u8; 4]]| brands.iter().any(|b| compatible.contains(*b));

    Some(match major {
        m if HEIC_BRANDS.contains(&m) => image("image/heic", "heic"),
        b"avif" | b"avis" => image("image/avif", "avif"),
        b"mif1" | b"msf1" => {
            if has(&HEIC_BRANDS) {
                image("image/heic", "heic")
            } else if has(&[b"avif", b"avis"]) {
                image("image/avif", "avif")
            } else {
                image("image/heif", "heif")
            }
        }
        b"crx " => Sniff::Deferred("camera RAW (Canon CR3)"),
        b"qt  " => video("video/quicktime", "mov"),
        b"M4V " | b"M4VH" | b"M4VP" => video("video/x-m4v", "m4v"),
        b"M4A " | b"M4B " | b"M4P " => Sniff::Unknown,
        m if m.starts_with(b"3gp") || m.starts_with(b"3g2") => video("video/3gpp", "3gp"),
        _ => return None,
    })
}

/// An ISO base media file whose major brand nothing above recognised, but
/// which declares itself compatible with plain MP4. Cameras do this: Sony
/// writes `XAVC` with `iso6` among the compatible brands.
fn generic_mp4(head: &[u8]) -> Option<Sniff> {
    if head.len() < 16 || &head[4..8] != b"ftyp" {
        return None;
    }
    let size = (u32::from_be_bytes(head[0..4].try_into().unwrap()) as usize).clamp(16, head.len());
    let mut brands = std::iter::once(&head[8..12]).chain(head[16..size].chunks(4));
    let mp4_like = |b: &[u8]| b.starts_with(b"iso") || b.starts_with(b"mp4") || b == b"avc1";
    brands.any(mp4_like).then(|| video("video/mp4", "mp4"))
}

/// `Some(true)` if the TIFF's first IFD carries a `DNGVersion` tag.
fn tiff_is_dng<R: Read + Seek>(reader: &mut R, head: &[u8]) -> Option<bool> {
    let little = match head.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_at = |b: &[u8]| {
        if little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let offset = {
        let b: [u8; 4] = head.get(4..8)?.try_into().ok()?;
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    reader.seek(SeekFrom::Start(offset as u64)).ok()?;
    let mut count = [0u8; 2];
    reader.read_exact(&mut count).ok()?;
    let count = u16_at(&count).min(4096) as usize;
    let mut entries = vec![0u8; count * 12];
    reader.read_exact(&mut entries).ok()?;
    Some(entries.as_chunks::<12>().0.iter().any(|e| u16_at(e) == 0xC612))
}

/// Look at the content of `reader` and classify it.
pub fn sniff<R: Read + Seek>(reader: &mut R) -> std::io::Result<Sniff> {
    reader.seek(SeekFrom::Start(0))?;
    let mut head = Vec::with_capacity(8192);
    reader.by_ref().take(8192).read_to_end(&mut head)?;

    if let Some(found) = sniff_ftyp(&head) {
        return Ok(found);
    }
    let Some(t) = infer::get(&head) else {
        return Ok(generic_mp4(&head).unwrap_or(Sniff::Unknown));
    };
    Ok(match t.mime_type() {
        "image/jpeg" => image("image/jpeg", "jpg"),
        "image/png" => image("image/png", "png"),
        "image/gif" => image("image/gif", "gif"),
        "image/webp" => image("image/webp", "webp"),
        "image/heif" => image("image/heif", "heif"),
        "image/avif" => image("image/avif", "avif"),
        "image/tiff" => match tiff_is_dng(reader, &head) {
            Some(true) => image("image/x-adobe-dng", "dng"),
            // Plain TIFF and most camera RAW formats share this signature and
            // cannot be told apart without format-specific knowledge.
            _ => Sniff::Deferred("TIFF or TIFF-based camera RAW"),
        },
        m if m.starts_with("image/x-") && m != "image/x-icon" => Sniff::Deferred("camera RAW"),
        "video/mp4" => video("video/mp4", "mp4"),
        "video/quicktime" => video("video/quicktime", "mov"),
        "video/x-m4v" => video("video/x-m4v", "m4v"),
        "video/x-matroska" => video("video/x-matroska", "mkv"),
        "video/webm" => video("video/webm", "webm"),
        "video/x-msvideo" => video("video/x-msvideo", "avi"),
        _ => Sniff::Unknown,
    })
}
