//! Builders for tiny synthetic media files.
//!
//! They carry real, standard-conforming metadata (EXIF in a JPEG APP1
//! segment, `mvhd` and Apple `mdta` keys in a QuickTime file) but no decodable
//! pixels, which is all that importing needs. The exceptions are
//! [`photo_jpeg`], [`picture_png`] and [`display_p3_heic`], for tests that look at thumbnails.
//! Each takes a `payload` so tests can make as many distinct files as they
//! like.

pub mod worker;

#[derive(Debug, Clone, Default)]
pub struct JpegSpec<'a> {
    /// `YYYY:MM:DD HH:MM:SS`, as EXIF writes it.
    pub date_time_original: Option<&'a str>,
    pub date_time_digitized: Option<&'a str>,
    /// `+08:00`
    pub offset_time_original: Option<&'a str>,
    pub make: Option<&'a str>,
    pub model: Option<&'a str>,
    pub orientation: Option<u16>,
    pub dimensions: Option<(u32, u32)>,
    /// Decimal degrees.
    pub gps: Option<(f64, f64)>,
    /// Apple's content identifier, in an Apple MakerNote as an iPhone writes it.
    pub content_identifier: Option<&'a str>,
    pub lens_model: Option<&'a str>,
    /// The rationals as written, numerator and denominator.
    pub focal_length: Option<(u32, u32)>,
    pub focal_length_35mm: Option<u16>,
    pub f_number: Option<(u32, u32)>,
    pub exposure_time: Option<(u32, u32)>,
    pub iso: Option<u16>,
    pub exposure_bias: Option<(i32, i32)>,
    pub payload: &'a [u8],
}

const ASCII: u16 = 2;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const UNDEFINED: u16 = 7;
const SRATIONAL: u16 = 10;

struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    data: Vec<u8>,
}

fn ascii(tag: u16, s: &str) -> Entry {
    let mut data = s.as_bytes().to_vec();
    data.push(0);
    Entry {
        tag,
        kind: ASCII,
        count: data.len() as u32,
        data,
    }
}
fn short(tag: u16, v: u16) -> Entry {
    Entry {
        tag,
        kind: SHORT,
        count: 1,
        data: v.to_le_bytes().to_vec(),
    }
}
fn long(tag: u16, v: u32) -> Entry {
    Entry {
        tag,
        kind: LONG,
        count: 1,
        data: v.to_le_bytes().to_vec(),
    }
}
fn rational(tag: u16, kind: u16, num: [u8; 4], den: [u8; 4]) -> Entry {
    Entry {
        tag,
        kind,
        count: 1,
        data: [num, den].concat(),
    }
}
fn dms(tag: u16, degrees: f64) -> Entry {
    let d = degrees.abs();
    let whole = d.floor();
    let minutes = ((d - whole) * 60.0).floor();
    let seconds = ((d - whole) * 60.0 - minutes) * 60.0;
    let mut data = Vec::new();
    for (num, den) in [
        (whole as u32, 1u32),
        (minutes as u32, 1),
        ((seconds * 10_000.0).round() as u32, 10_000),
    ] {
        data.extend_from_slice(&num.to_le_bytes());
        data.extend_from_slice(&den.to_le_bytes());
    }
    Entry {
        tag,
        kind: RATIONAL,
        count: 3,
        data,
    }
}

/// An Apple MakerNote (EXIF tag `0x927C`) holding one entry, the content
/// identifier. The TIFF around it is little-endian; the note is big-endian
/// with offsets counted from its own first byte. That is how the real files
/// are.
fn apple_maker_note(identifier: &str) -> Entry {
    let mut data = b"Apple iOS\0\0\x01MM".to_vec();
    data.extend_from_slice(&1u16.to_be_bytes());
    data.extend_from_slice(&0x0011u16.to_be_bytes());
    data.extend_from_slice(&ASCII.to_be_bytes());
    data.extend_from_slice(&(identifier.len() as u32 + 1).to_be_bytes());
    data.extend_from_slice(&(14u32 + 2 + 12 + 4).to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes()); // no next IFD
    data.extend_from_slice(identifier.as_bytes());
    data.push(0);
    Entry {
        tag: 0x927C,
        kind: UNDEFINED,
        count: data.len() as u32,
        data,
    }
}

fn ifd_len(entries: &[Entry]) -> u32 {
    let out_of_line: usize = entries
        .iter()
        .filter(|e| e.data.len() > 4)
        .map(|e| e.data.len() + e.data.len() % 2)
        .sum();
    (2 + 12 * entries.len() + 4 + out_of_line) as u32
}

/// Serialise one little-endian IFD that will sit at `base` in the TIFF.
fn ifd(mut entries: Vec<Entry>, base: u32) -> Vec<u8> {
    entries.sort_by_key(|e| e.tag);
    let mut out = (entries.len() as u16).to_le_bytes().to_vec();
    let mut extra: Vec<u8> = Vec::new();
    let extra_base = base + 2 + 12 * entries.len() as u32 + 4;
    for e in &entries {
        out.extend_from_slice(&e.tag.to_le_bytes());
        out.extend_from_slice(&e.kind.to_le_bytes());
        out.extend_from_slice(&e.count.to_le_bytes());
        if e.data.len() <= 4 {
            let mut inline = e.data.clone();
            inline.resize(4, 0);
            out.extend_from_slice(&inline);
        } else {
            out.extend_from_slice(&(extra_base + extra.len() as u32).to_le_bytes());
            extra.extend_from_slice(&e.data);
            if e.data.len() % 2 == 1 {
                extra.push(0);
            }
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    out.extend_from_slice(&extra);
    out
}

fn exif_tiff(spec: &JpegSpec) -> Option<Vec<u8>> {
    exif_tiff_with(spec, Vec::new())
}

/// A DNG-shaped TIFF: the EXIF of `spec`, a `DNGVersion` tag, and `filler`
/// further tags with out-of-line values in the first IFD, the way a real
/// camera RAW has dozens of them. The payload follows the metadata.
pub fn dng(spec: &JpegSpec, filler: u16) -> Vec<u8> {
    let mut extra = vec![Entry {
        tag: 0xC612,
        kind: 1,
        count: 4,
        data: vec![1, 4, 0, 0],
    }];
    for i in 0..filler {
        extra.push(ascii(0xC700 + i, &"x".repeat(150 + i as usize)));
    }
    let mut out = exif_tiff_with(spec, extra).expect("the DNGVersion tag makes it non-empty");
    out.extend_from_slice(spec.payload);
    out
}

/// Full sensor size of [`raw_dng`], and the default crop inside it.
pub const RAW_DNG_FULL: (u32, u32) = (136, 96);
pub const RAW_DNG_CROP_ORIGIN: (u32, u32) = (8, 8);
pub const RAW_DNG_CROP: (u32, u32) = (120, 80);
const RAW_DNG_WHITE: u16 = 4095;

/// Linear camera values of the four quarters, as fractions of white:
/// top left blue, top right red, bottom left yellow, bottom right green
/// (the layout of `assets/tiled-rotated.heic`).
const RAW_DNG_QUARTERS: [[f32; 3]; 4] = [[0.05, 0.05, 0.75], [0.75, 0.05, 0.05], [0.70, 0.70, 0.05], [0.05, 0.60, 0.05]];

/// XYZ (D65) to linear sRGB, as a DNG `ColorMatrix1`: it makes the camera's
/// own colour space linear sRGB, so the developed picture has the colours
/// written into the sensor data.
const XYZ_TO_SRGB: [f64; 9] = [
    3.2406, -1.5372, -0.4986, //
    -0.9689, 1.8758, 0.0415, //
    0.0557, -0.2040, 1.0570,
];

fn entry(tag: u16, kind: u16, count: u32, data: Vec<u8>) -> Entry {
    Entry { tag, kind, count, data }
}

fn longs(tag: u16, values: &[u32]) -> Entry {
    entry(
        tag,
        LONG,
        values.len() as u32,
        values.iter().flat_map(|v| v.to_le_bytes()).collect(),
    )
}

/// A real camera RAW in miniature, shaped like the phone DNGs it stands in
/// for: uncompressed 16-bit Bayer data (RGGB, white level 4095) in a single
/// TIFF directory, no preview, a default crop smaller than the sensor. A RAW
/// developer turns it into a [`RAW_DNG_CROP`] picture in four flat colours,
/// blue, red, yellow and green from top left, not turned whatever
/// `spec.orientation` says. Takes the EXIF of `spec` like [`dng`]; the
/// payload follows the sensor data.
pub fn raw_dng(spec: &JpegSpec) -> Vec<u8> {
    raw_dng_with(spec, &RawDngOptions::default())
}

/// What [`raw_dng_with`] can vary.
#[derive(Debug, Clone, Default)]
pub struct RawDngOptions {
    /// Written as the DNG `BaselineExposure` tag (50730, SRATIONAL) when set.
    pub baseline_exposure: Option<f64>,
    /// Linear camera values of the four quarters, as fractions of white
    /// (top left, top right, bottom left, bottom right); `None` keeps the
    /// usual blue, red, yellow, green.
    pub quarters: Option<[[f32; 3]; 4]>,
}

/// [`raw_dng`] with the variations of `options`.
pub fn raw_dng_with(spec: &JpegSpec, options: &RawDngOptions) -> Vec<u8> {
    let quarters = options.quarters.unwrap_or(RAW_DNG_QUARTERS);
    let (w, h) = RAW_DNG_FULL;
    let mut pixels = Vec::with_capacity((w * h * 2) as usize);
    for y in 0..h {
        for x in 0..w {
            let quarter = (usize::from(y >= h / 2) << 1) | usize::from(x >= w / 2);
            // RGGB: red at even/even, blue at odd/odd, green elsewhere.
            let channel = match (x % 2, y % 2) {
                (0, 0) => 0,
                (1, 1) => 2,
                _ => 1,
            };
            let value = (quarters[quarter][channel] * f32::from(RAW_DNG_WHITE)).round() as u16;
            pixels.extend_from_slice(&value.to_le_bytes());
        }
    }
    let matrix: Vec<u8> = XYZ_TO_SRGB
        .iter()
        .flat_map(|v| {
            let mut b = ((v * 10_000.0).round() as i32).to_le_bytes().to_vec();
            b.extend_from_slice(&10_000i32.to_le_bytes());
            b
        })
        .collect();
    let neutral: Vec<u8> = [1u32, 1, 1, 1, 1, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let tags = |strip_at: u32| {
        let mut tags = vec![
            longs(0x00FE, &[0]),                                            // NewSubFileType: the main image
            longs(0x0100, &[w]),                                            // ImageWidth
            longs(0x0101, &[h]),                                            // ImageLength
            short(0x0102, 16),                                              // BitsPerSample
            short(0x0103, 1),                                               // Compression: none
            short(0x0106, 32803),                                           // PhotometricInterpretation: CFA
            longs(0x0111, &[strip_at]),                                     // StripOffsets
            short(0x0115, 1),                                               // SamplesPerPixel
            longs(0x0116, &[h]),                                            // RowsPerStrip
            longs(0x0117, &[w * h * 2]),                                    // StripByteCounts
            short(0x011C, 1),                                               // PlanarConfiguration
            entry(0x828D, SHORT, 2, vec![2, 0, 2, 0]),                      // CFARepeatPatternDim
            entry(0x828E, 1, 4, vec![0, 1, 1, 2]),                          // CFAPattern: RGGB
            entry(0xC612, 1, 4, vec![1, 4, 0, 0]),                          // DNGVersion
            entry(0xC613, 1, 4, vec![1, 1, 0, 0]),                          // DNGBackwardVersion
            ascii(0xC614, "fotela synthetic"),                              // UniqueCameraModel
            short(0xC61A, 0),                                               // BlackLevel
            short(0xC61D, RAW_DNG_WHITE),                                   // WhiteLevel
            longs(0xC61F, &[RAW_DNG_CROP_ORIGIN.0, RAW_DNG_CROP_ORIGIN.1]), // DefaultCropOrigin
            longs(0xC620, &[RAW_DNG_CROP.0, RAW_DNG_CROP.1]),               // DefaultCropSize
            entry(0xC621, 10, 9, matrix.clone()),                           // ColorMatrix1 (SRATIONAL)
            entry(0xC628, RATIONAL, 3, neutral.clone()),                    // AsShotNeutral
            short(0xC65A, 21),                                              // CalibrationIlluminant1: D65
        ];
        if let Some(ev) = options.baseline_exposure {
            let mut b = ((ev * 10_000.0).round() as i32).to_le_bytes().to_vec();
            b.extend_from_slice(&10_000i32.to_le_bytes());
            tags.push(entry(0xC62A, 10, 1, b)); // BaselineExposure (SRATIONAL)
        }
        tags
    };
    // The strip offset is an inline value, so the metadata is as long with
    // the real offset as with a placeholder.
    let at = exif_tiff_with(spec, tags(0)).expect("non-empty").len() as u32;
    let mut out = exif_tiff_with(spec, tags(at)).expect("non-empty");
    assert_eq!(out.len() as u32, at);
    out.extend_from_slice(&pixels);
    out.extend_from_slice(spec.payload);
    out
}

fn exif_tiff_with(spec: &JpegSpec, extra: Vec<Entry>) -> Option<Vec<u8>> {
    let mut ifd0 = extra;
    let mut exif = Vec::new();
    let mut gps = Vec::new();
    if let Some(v) = spec.make {
        ifd0.push(ascii(0x010F, v));
    }
    if let Some(v) = spec.model {
        ifd0.push(ascii(0x0110, v));
    }
    if let Some(v) = spec.orientation {
        ifd0.push(short(0x0112, v));
    }
    if let Some(v) = spec.date_time_original {
        exif.push(ascii(0x9003, v));
    }
    if let Some(v) = spec.date_time_digitized {
        exif.push(ascii(0x9004, v));
    }
    if let Some(v) = spec.offset_time_original {
        exif.push(ascii(0x9011, v));
    }
    if let Some(v) = spec.content_identifier {
        exif.push(apple_maker_note(v));
    }
    if let Some(v) = spec.lens_model {
        exif.push(ascii(0xA434, v));
    }
    for (tag, value) in [
        (0x920A, spec.focal_length),
        (0x829D, spec.f_number),
        (0x829A, spec.exposure_time),
    ] {
        if let Some((n, d)) = value {
            exif.push(rational(tag, RATIONAL, n.to_le_bytes(), d.to_le_bytes()));
        }
    }
    if let Some(v) = spec.focal_length_35mm {
        exif.push(short(0xA405, v));
    }
    if let Some(v) = spec.iso {
        exif.push(short(0x8827, v));
    }
    if let Some((n, d)) = spec.exposure_bias {
        exif.push(rational(0x9204, SRATIONAL, n.to_le_bytes(), d.to_le_bytes()));
    }
    if let Some((w, h)) = spec.dimensions {
        exif.push(long(0xA002, w));
        exif.push(long(0xA003, h));
    }
    if let Some((lat, lon)) = spec.gps {
        gps.push(ascii(0x0001, if lat >= 0.0 { "N" } else { "S" }));
        gps.push(dms(0x0002, lat));
        gps.push(ascii(0x0003, if lon >= 0.0 { "E" } else { "W" }));
        gps.push(dms(0x0004, lon));
    }
    if ifd0.is_empty() && exif.is_empty() && gps.is_empty() {
        return None;
    }
    // Pointer entries are inline LONGs, so adding them does not change sizes
    // computed afterwards.
    if !exif.is_empty() {
        ifd0.push(long(0x8769, 0));
    }
    if !gps.is_empty() {
        ifd0.push(long(0x8825, 0));
    }
    let exif_at = 8 + ifd_len(&ifd0);
    let gps_at = exif_at + if exif.is_empty() { 0 } else { ifd_len(&exif) };
    for e in &mut ifd0 {
        match e.tag {
            0x8769 => e.data = exif_at.to_le_bytes().to_vec(),
            0x8825 => e.data = gps_at.to_le_bytes().to_vec(),
            _ => {}
        }
    }
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend(ifd(ifd0, 8));
    if !exif.is_empty() {
        tiff.extend(ifd(exif, exif_at));
    }
    if !gps.is_empty() {
        tiff.extend(ifd(gps, gps_at));
    }
    Some(tiff)
}

fn jpeg_segment(marker: u8, body: &[u8]) -> Vec<u8> {
    assert!(body.len() <= 65_533, "JPEG segment too long");
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// A JPEG that consists of metadata segments only.
pub fn jpeg(spec: &JpegSpec) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    if let Some(tiff) = exif_tiff(spec) {
        let mut body = b"Exif\0\0".to_vec();
        body.extend(tiff);
        out.extend(jpeg_segment(0xE1, &body));
    }
    for chunk in spec.payload.chunks(60_000) {
        out.extend(jpeg_segment(0xFE, chunk)); // COM
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// Left half red, right half blue: enough to tell which way up a thumbnail
/// came out.
fn two_halves(width: u32, height: u32) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, _| {
        if x < width / 2 {
            image::Rgb([230, 20, 20])
        } else {
            image::Rgb([20, 20, 230])
        }
    })
}

/// A JPEG that decodes: the metadata of `spec`, then a `width` x `height`
/// picture whose left half is red and whose right half is blue.
pub fn photo_jpeg(spec: &JpegSpec, width: u32, height: u32) -> Vec<u8> {
    picture_jpeg(spec, &two_halves(width, height), 75)
}

/// A JPEG that decodes: the metadata of `spec`, then `picture` at `quality`
/// (1 to 100).
pub fn picture_jpeg(spec: &JpegSpec, picture: &image::RgbImage, quality: u8) -> Vec<u8> {
    let mut encoded = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, quality)
        .encode_image(picture)
        .expect("encoding to memory");
    // Everything but the closing marker of the metadata-only file, then
    // everything but the opening marker of the encoded one.
    let mut out = jpeg(spec);
    out.truncate(out.len() - 2);
    out.extend_from_slice(&encoded[2..]);
    out
}

/// A PNG that decodes, with the same picture as [`photo_jpeg`] and no date.
pub fn picture_png(payload: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(two_halves(width, height))
        .write_to(&mut encoded, image::ImageFormat::Png)
        .expect("encoding to memory");
    let mut out = encoded.into_inner();
    // A text chunk in front of the closing IEND chunk (12 bytes).
    let end = out.split_off(out.len() - 12);
    let mut text = b"Comment\0".to_vec();
    text.extend_from_slice(payload);
    out.extend(png_chunk(b"tEXt", &text));
    out.extend(end);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in data {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    let mut checked = kind.to_vec();
    checked.extend_from_slice(body);
    out.extend_from_slice(&checked);
    out.extend_from_slice(&crc32(&checked).to_be_bytes());
    out
}

/// A PNG with a header and no EXIF: the classic "screenshot with no date".
pub fn png(payload: &[u8]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(png_chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]));
    let mut text = b"Comment\0".to_vec();
    text.extend_from_slice(payload);
    out.extend(png_chunk(b"tEXt", &text));
    out.extend(png_chunk(b"IEND", &[]));
    out
}

#[derive(Debug, Clone)]
pub struct MovSpec<'a> {
    /// `qt  ` gives a QuickTime file, anything else (e.g. `isom`) an MP4.
    pub brand: &'a [u8; 4],
    /// Container creation time, seconds since the Unix epoch (UTC).
    /// `None` leaves it unset, as some tools do.
    pub created_utc: Option<i64>,
    /// Apple's `com.apple.quicktime.creationdate`, e.g. `2019-06-12T08:31:00+0800`.
    pub creationdate: Option<&'a str>,
    /// Apple's `com.apple.quicktime.content.identifier`.
    pub content_identifier: Option<&'a str>,
    pub duration_ms: u32,
    pub payload: &'a [u8],
}

impl Default for MovSpec<'_> {
    fn default() -> Self {
        Self {
            brand: b"qt  ",
            created_utc: None,
            creationdate: None,
            content_identifier: None,
            duration_ms: 3_000,
            payload: b"",
        }
    }
}

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// Seconds between 1904-01-01 (the QuickTime epoch) and 1970-01-01.
const QT_EPOCH: i64 = 2_082_844_800;

/// A QuickTime / MP4 file with a movie header, optional Apple metadata keys
/// and an `mdat` holding the payload. No tracks.
pub fn mov(spec: &MovSpec) -> Vec<u8> {
    let mut ftyp = spec.brand.to_vec();
    ftyp.extend_from_slice(&0x200u32.to_be_bytes());
    ftyp.extend_from_slice(spec.brand);

    let created = spec.created_utc.map(|t| (t + QT_EPOCH) as u32).unwrap_or(0);
    let mut mvhd = vec![0u8; 4]; // version 0, flags
    mvhd.extend_from_slice(&created.to_be_bytes());
    mvhd.extend_from_slice(&created.to_be_bytes());
    mvhd.extend_from_slice(&1000u32.to_be_bytes()); // timescale: milliseconds
    mvhd.extend_from_slice(&spec.duration_ms.to_be_bytes());
    mvhd.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
    mvhd.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    mvhd.extend_from_slice(&[0u8; 10]);
    for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        mvhd.extend_from_slice(&v.to_be_bytes());
    }
    mvhd.extend_from_slice(&[0u8; 24]);
    mvhd.extend_from_slice(&1u32.to_be_bytes()); // next track id

    let mut moov = atom(b"mvhd", &mvhd);
    let values: Vec<(&[u8], &str)> = [
        (&b"com.apple.quicktime.creationdate"[..], spec.creationdate),
        (&b"com.apple.quicktime.content.identifier"[..], spec.content_identifier),
    ]
    .into_iter()
    .filter_map(|(key, value)| Some((key, value?)))
    .collect();
    if !values.is_empty() {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"mdta");
        hdlr.extend_from_slice(&[0u8; 13]);

        let mut keys = vec![0u8; 4];
        keys.extend_from_slice(&(values.len() as u32).to_be_bytes());
        let mut items = Vec::new();
        for (n, (key, value)) in values.iter().enumerate() {
            keys.extend(atom(b"mdta", key));
            let mut data = 1u32.to_be_bytes().to_vec(); // UTF-8
            data.extend_from_slice(&[0u8; 4]); // locale
            data.extend_from_slice(value.as_bytes());
            // An item's type is the 1-based index of its key.
            items.extend(atom(&(n as u32 + 1).to_be_bytes(), &atom(b"data", &data)));
        }

        let mut meta = atom(b"hdlr", &hdlr);
        meta.extend(atom(b"keys", &keys));
        meta.extend(atom(b"ilst", &items));
        moov.extend(atom(b"meta", &meta));
    }

    let mut out = atom(b"ftyp", &ftyp);
    out.extend(atom(b"moov", &moov));
    out.extend(atom(b"mdat", spec.payload));
    out
}

/// A small real HEIC with a Display P3 colour profile: 128 x 48, orange on
/// the left, blue on the right. See `assets/README.md`.
pub fn display_p3_heic() -> &'static [u8] {
    include_bytes!("../assets/display-p3.heic")
}

/// A small real video clip from `assets/` (see `assets/README.md` and
/// `assets/make-clips.sh`), with what a test needs to know about it.
#[derive(Debug, Clone, Copy)]
pub struct Clip {
    /// The file name under `assets/`.
    pub name: &'static str,
    pub bytes: &'static [u8],
    /// The type fotela records for it at import.
    pub mime: &'static str,
    /// The codec, as ffmpeg names it.
    pub codec: &'static str,
    /// Width and height of a correctly turned frame.
    pub upright: (u32, u32),
    /// The length in milliseconds that import records for it. `None` for the
    /// AVIs: the importer reads no duration from AVI, so the frame rule takes
    /// their first frame (which is grey).
    pub duration_ms: Option<u64>,
}

/// The four colours of the quarters clips once their first half second is
/// over: top left, top right, bottom left, bottom right (blue, red, yellow,
/// green). Before 0.5 s every quarter is [`CLIP_GREY`].
pub const CLIP_QUARTERS: [[u8; 3]; 4] = [[16, 16, 224], [224, 16, 16], [224, 224, 16], [16, 192, 16]];
/// The colour of a quarters clip's first half second.
pub const CLIP_GREY: [u8; 3] = [128, 128, 128];
/// The colour of [`CLIP_ONE_SECOND`] from 0.25 s to 0.75 s (grey otherwise).
pub const CLIP_ORANGE: [u8; 3] = [224, 128, 16];
/// How far a decoded channel may be from the colour it was made with: the
/// codecs are lossy and convert to and from YUV.
pub const CLIP_TOLERANCE: u8 = 24;

/// H.264 in MOV, three seconds of quarters, stored 96 x 64 turned a quarter
/// clockwise, with a display matrix that turns it back to 64 x 96. Only one
/// keyframe, at the start. This is the clip a video decoder must get right
/// before it is used.
pub const CLIP_QUARTERS_SIDEWAYS: Clip = Clip {
    name: "quarters-sideways.mov",
    bytes: include_bytes!("../assets/quarters-sideways.mov"),
    mime: "video/quicktime",
    codec: "h264",
    upright: (64, 96),
    duration_ms: Some(3000),
};
/// H.264 in MP4, one second, 64 x 48: grey, then orange from 0.25 s to
/// 0.75 s, then grey.
pub const CLIP_ONE_SECOND: Clip = Clip {
    name: "one-second.mp4",
    bytes: include_bytes!("../assets/one-second.mp4"),
    mime: "video/mp4",
    codec: "h264",
    upright: (64, 48),
    duration_ms: Some(1000),
};
/// H.264 in MP4 with AAC beside it, 64 x 48: the first 1.3 s were cut off
/// without encoding it again, so it has an edit list. Pictures out of order,
/// key frames 24 apart, and every picture is another one.
pub const CLIP_TRIMMED: Clip = Clip {
    name: "trimmed.mp4",
    bytes: include_bytes!("../assets/trimmed.mp4"),
    mime: "video/mp4",
    codec: "h264",
    upright: (64, 48),
    duration_ms: Some(3700),
};
/// The same before it was cut and without sound, five seconds in fragments.
/// Import reads a duration of 0 from it: the index in front is empty.
pub const CLIP_FRAGMENTS: Clip = Clip {
    name: "fragments.mp4",
    bytes: include_bytes!("../assets/fragments.mp4"),
    mime: "video/mp4",
    codec: "h264",
    upright: (64, 48),
    duration_ms: Some(0),
};
/// HEVC as an iPhone writes it: a decoder that begins at a later key frame
/// finds pictures that need what came before it, though the file is whole.
/// Three seconds, key frames 24 apart, and every picture is another one.
pub const CLIP_LEADING: Clip = Clip {
    name: "leading.mov",
    bytes: include_bytes!("../assets/leading.mov"),
    mime: "video/quicktime",
    codec: "hevc",
    upright: (64, 48),
    duration_ms: Some(3000),
};
/// H.264 in MP4, two seconds of quarters, 64 x 48, tagged as HLG (BT.2020
/// primaries, ARIB STD-B67 transfer) like an HDR phone video.
pub const CLIP_HLG: Clip = Clip {
    name: "hlg.mp4",
    bytes: include_bytes!("../assets/hlg.mp4"),
    mime: "video/mp4",
    codec: "h264",
    upright: (64, 48),
    duration_ms: Some(2000),
};
/// One clip per codec the bundled decoder is built for besides H.264: three
/// seconds of quarters, not turned.
pub const CLIP_CODECS: [Clip; 5] = [
    Clip {
        name: "hevc.mp4",
        bytes: include_bytes!("../assets/hevc.mp4"),
        mime: "video/mp4",
        codec: "hevc",
        upright: (64, 48),
        duration_ms: Some(3000),
    },
    Clip {
        name: "mjpeg.avi",
        bytes: include_bytes!("../assets/mjpeg.avi"),
        mime: "video/x-msvideo",
        codec: "mjpeg",
        upright: (64, 48),
        duration_ms: None,
    },
    Clip {
        name: "mpeg4.avi",
        bytes: include_bytes!("../assets/mpeg4.avi"),
        mime: "video/x-msvideo",
        codec: "mpeg4",
        upright: (64, 48),
        duration_ms: None,
    },
    Clip {
        name: "h263.3gp",
        bytes: include_bytes!("../assets/h263.3gp"),
        mime: "video/3gpp",
        codec: "h263",
        upright: (128, 96),
        duration_ms: Some(3000),
    },
    Clip {
        name: "vp9.webm",
        bytes: include_bytes!("../assets/vp9.webm"),
        mime: "video/webm",
        codec: "vp9",
        upright: (64, 48),
        duration_ms: Some(3000),
    },
];

#[cfg(test)]
mod clip_tests {
    use super::*;
    use crate::{Class, Sniff, extract, sniff};
    use std::io::Cursor;

    #[test]
    fn every_clip_is_imported_as_the_video_it_is() {
        let all = [
            CLIP_QUARTERS_SIDEWAYS,
            CLIP_ONE_SECOND,
            CLIP_HLG,
            CLIP_TRIMMED,
            CLIP_FRAGMENTS,
            CLIP_LEADING,
        ]
        .into_iter()
        .chain(CLIP_CODECS);
        for clip in all {
            let mut reader = Cursor::new(clip.bytes);
            let Sniff::Supported(kind) = sniff(&mut reader).unwrap() else {
                panic!("{} is not recognised", clip.name);
            };
            assert_eq!((kind.class, kind.mime), (Class::Video, clip.mime), "{}", clip.name);
            let exif = extract(&mut reader, &kind);
            assert_eq!(exif.duration_ms, clip.duration_ms, "{}", clip.name);
            assert!(clip.bytes.len() < 32 << 10, "{} is too large to check in", clip.name);
        }
    }
}
