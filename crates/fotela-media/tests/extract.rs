use fotela_media::testkit::{JpegSpec, MovSpec, dng, jpeg, mov, photo_jpeg, png};
use fotela_media::{Class, Sniff, extract, sniff};
use fotela_protocol::{Exif, Exposure, LocalDateTime};
use std::io::Cursor;
use std::path::PathBuf;

fn probe(bytes: &[u8]) -> (Sniff, Exif) {
    let mut cur = Cursor::new(bytes);
    let found = sniff(&mut cur).unwrap();
    let exif = match found {
        Sniff::Supported(kind) => extract(&mut cur, &kind),
        _ => Exif::default(),
    };
    (found, exif)
}

fn ext(s: Sniff) -> &'static str {
    match s {
        Sniff::Supported(k) => k.ext,
        other => panic!("not supported: {other:?}"),
    }
}

fn wall(s: &str) -> Option<LocalDateTime> {
    Some(LocalDateTime::parse(s).unwrap())
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).unwrap()
}

#[test]
fn synthetic_jpeg_with_everything() {
    let bytes = jpeg(&JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        offset_time_original: Some("+08:00"),
        make: Some("Apple"),
        model: Some("iPhone 8"),
        orientation: Some(6),
        dimensions: Some((4032, 3024)),
        gps: Some((22.2783, 114.1747)),
        payload: b"x",
        ..Default::default()
    });
    let (kind, exif) = probe(&bytes);
    assert_eq!(ext(kind), "jpg");
    assert_eq!(exif.captured_local, wall("2019-06-12T08:31:00"));
    assert_eq!(exif.captured_offset_min, Some(480));
    assert_eq!((exif.width, exif.height, exif.orientation), (Some(4032), Some(3024), Some(6)));
    assert_eq!(exif.camera_make.as_deref(), Some("Apple"));
    assert_eq!(exif.camera_model.as_deref(), Some("iPhone 8"));
    let gps = exif.gps.unwrap();
    assert!(
        (gps.lat - 22.2783).abs() < 1e-6 && (gps.lon - 114.1747).abs() < 1e-6,
        "{gps:?}"
    );
    assert_eq!(gps.alt, None);
}

#[test]
fn wall_clock_time_is_kept_as_written() {
    // No offset tag: the reading is used as is and no offset is invented.
    let (_, exif) = probe(&jpeg(&JpegSpec {
        date_time_original: Some("2019:06:12 23:59:59"),
        ..Default::default()
    }));
    assert_eq!(exif.captured_local, wall("2019-06-12T23:59:59"));
    assert_eq!(exif.captured_offset_min, None);

    // A negative offset must not shift the wall clock across midnight.
    let (_, exif) = probe(&jpeg(&JpegSpec {
        date_time_original: Some("2019:06:12 23:59:59"),
        offset_time_original: Some("-10:00"),
        ..Default::default()
    }));
    assert_eq!(exif.captured_local, wall("2019-06-12T23:59:59"));
    assert_eq!(exif.captured_offset_min, Some(-600));
}

#[test]
fn digitized_time_is_the_fallback() {
    let (_, exif) = probe(&jpeg(&JpegSpec {
        date_time_digitized: Some("2001:02:03 04:05:06"),
        ..Default::default()
    }));
    assert_eq!(exif.captured_local, wall("2001-02-03T04:05:06"));
    let (_, exif) = probe(&jpeg(&JpegSpec {
        date_time_original: Some("2010:10:10 10:10:10"),
        date_time_digitized: Some("2001:02:03 04:05:06"),
        ..Default::default()
    }));
    assert_eq!(exif.captured_local, wall("2010-10-10T10:10:10"));
}

#[test]
fn unusable_dates_mean_undated() {
    for bad in ["0000:00:00 00:00:00", "2019:02:30 00:00:00", "    :  :     :  :  ", "garbage"] {
        let (kind, exif) = probe(&jpeg(&JpegSpec {
            date_time_original: Some(bad),
            make: Some("X"),
            ..Default::default()
        }));
        assert_eq!(ext(kind), "jpg");
        assert_eq!(exif.captured_local, None, "{bad:?}");
        assert_eq!(exif.camera_make.as_deref(), Some("X"));
    }
    let (kind, exif) = probe(&jpeg(&JpegSpec {
        payload: b"no exif at all",
        ..Default::default()
    }));
    assert_eq!(ext(kind), "jpg");
    assert_eq!(exif, Exif::default());
    let (kind, exif) = probe(&png(b"screenshot"));
    assert_eq!(ext(kind), "png");
    assert_eq!(exif, Exif::default());
}

#[test]
fn quicktime_prefers_the_local_creation_date() {
    let utc = 1_560_299_460; // 2019-06-12T00:31:00Z
    let (kind, exif) = probe(&mov(&MovSpec {
        created_utc: Some(utc),
        creationdate: Some("2019-06-12T08:31:00+0800"),
        ..Default::default()
    }));
    assert_eq!(ext(kind), "mov");
    assert_eq!(exif.captured_local, wall("2019-06-12T08:31:00"));
    assert_eq!(exif.captured_offset_min, Some(480));
    assert_eq!(exif.duration_ms, Some(3000));

    // Only the container time: UTC, used as is.
    let (_, exif) = probe(&mov(&MovSpec {
        created_utc: Some(utc),
        ..Default::default()
    }));
    assert_eq!(exif.captured_local, wall("2019-06-12T00:31:00"));
    assert_eq!(exif.captured_offset_min, Some(0));

    // Some Android phones store Unix time where the format wants seconds
    // since 1904. Read literally that is 1953; ffmpeg and we read 2019.
    let (_, exif) = probe(&mov(&MovSpec {
        created_utc: Some(utc - 2_082_844_800),
        ..Default::default()
    }));
    assert_eq!(exif.captured_local, wall("2019-06-12T00:31:00"));
    assert_eq!(exif.captured_offset_min, Some(0));

    // Neither: undated, and the 1904 "zero" is not mistaken for a date.
    let (_, exif) = probe(&mov(&MovSpec::default()));
    assert_eq!(exif.captured_local, None);
    assert_eq!(exif.duration_ms, Some(3000));

    let (kind, exif) = probe(&mov(&MovSpec {
        brand: b"isom",
        created_utc: Some(utc),
        ..Default::default()
    }));
    assert_eq!(ext(kind), "mp4");
    assert_eq!(exif.captured_local, wall("2019-06-12T00:31:00"));
}

#[test]
fn same_content_same_answer_whatever_surrounds_it() {
    let bytes = jpeg(&JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        payload: b"p",
        ..Default::default()
    });
    assert_eq!(probe(&bytes), probe(&bytes.clone()));
}

#[test]
fn sniffing_ignores_names_and_rejects_non_media() {
    for junk in [
        &b""[..],
        b"hello world",
        b"%PDF-1.7 ...",
        b"PK\x03\x04zipzipzip",
        b"\0\0\0\x18ftypM4A \0\0\0\0M4A mp42",
    ] {
        assert_eq!(probe(junk).0, Sniff::Unknown, "{junk:?}");
    }
    // TIFF signature without DNGVersion: could be a scan or a camera RAW.
    let mut tiff = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x01\0\0\0\0\0\0\0\0\0\0\0".to_vec();
    assert!(matches!(probe(&tiff).0, Sniff::Deferred(_)));
    // Same, with tag 0xC612 (DNGVersion) in IFD0.
    tiff[10] = 0x12;
    tiff[11] = 0xC6;
    assert_eq!(ext(probe(&tiff).0), "dng");
    assert!(matches!(probe(b"\0\0\0\x18ftypcrx \0\0\0\x01crx isom").0, Sniff::Deferred(_)));
    assert_eq!(ext(probe(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").0), "heic");
    assert_eq!(ext(probe(b"\0\0\0\x18ftypmif1\0\0\0\0mif1heic").0), "heic");
    assert_eq!(ext(probe(b"\0\0\0\x18ftypmif1\0\0\0\0mif1avif").0), "avif");
    assert_eq!(ext(probe(b"\0\0\0\x14ftypmif1\0\0\0\0mif1").0), "heif");
    // A camera's own major brand, MP4-compatible (Sony XAVC).
    assert_eq!(
        ext(probe(b"\0\0\0\x18ftypXAVC\x01\x0b\x1f\xffXAVCiso6\0\0\0\x08moov").0),
        "mp4"
    );
    // An unknown brand that claims no MP4 compatibility stays unknown.
    assert_eq!(probe(b"\0\0\0\x18ftypzzzz\0\0\0\0zzzzyyyy\0\0\0\x08moov").0, Sniff::Unknown);
}

#[test]
fn damaged_files_do_not_panic() {
    let good = jpeg(&JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        gps: Some((1.0, 2.0)),
        dimensions: Some((1, 1)),
        payload: &[7; 500],
        ..Default::default()
    });
    let movie = mov(&MovSpec {
        created_utc: Some(1),
        creationdate: Some("2019-06-12T08:31:00+0800"),
        ..Default::default()
    });
    for file in [good, movie, fixture("exif.heic"), fixture("clip.mov")] {
        for cut in (0..file.len().min(4000)).step_by(7) {
            let _ = probe(&file[..cut]);
        }
        let mut flipped = file.clone();
        for i in (0..flipped.len().min(4000)).step_by(13) {
            flipped[i] ^= 0xFF;
            let _ = probe(&flipped);
        }
    }
}

#[test]
fn real_encoder_output() {
    let (kind, exif) = probe(&fixture("exif.jpg"));
    assert_eq!(ext(kind), "jpg");
    assert_eq!(exif.captured_local, wall("2019-06-12T08:31:00"));
    assert_eq!(exif.captured_offset_min, Some(480));

    let (kind, exif) = probe(&fixture("exif.heic"));
    assert_eq!(ext(kind), "heic");
    assert!(matches!(kind, Sniff::Supported(k) if k.class == Class::Image && k.mime == "image/heic"));
    assert_eq!(exif.captured_local, wall("2019-06-12T08:31:00"));
    assert_eq!(exif.captured_offset_min, Some(480));
    assert_eq!(exif.camera_model.as_deref(), Some("iPhone 8"));
    assert_eq!(exif.orientation, Some(6));
    let gps = exif.gps.unwrap();
    assert!(
        (gps.lat - 22.2783).abs() < 1e-4 && (gps.lon - 114.1747).abs() < 1e-4,
        "{gps:?}"
    );

    // ffmpeg writes the Apple key the way an iPhone does: `+0800`, no colon.
    let (kind, exif) = probe(&fixture("clip.mov"));
    assert_eq!(ext(kind), "mov");
    assert_eq!(exif.captured_local, wall("2019-06-12T08:31:00"));
    assert_eq!(exif.captured_offset_min, Some(480));
    assert_eq!(exif.duration_ms, Some(1000));
    assert_eq!((exif.width, exif.height), (Some(320), Some(240)));

    let (kind, exif) = probe(&fixture("clip.mp4"));
    assert_eq!(ext(kind), "mp4");
    assert_eq!(exif.captured_local, wall("2019-06-12T00:31:00"));
    assert_eq!(exif.captured_offset_min, Some(0));
}

/// Cross-check against an independent implementation when one is installed.
#[test]
fn agrees_with_ffprobe() {
    let ffprobe = |name: &str, tag: &str| -> Option<String> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
        let out = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                &format!("format_tags={tag}"),
                "-of",
                "default=nw=1:nk=1",
            ])
            .arg(path)
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        let line = text.lines().next()?.trim().to_owned();
        if line.is_empty() { None } else { Some(line) }
    };
    let Some(apple) = ffprobe("clip.mov", "com.apple.quicktime.creationdate") else {
        eprintln!("ffprobe not available; skipping");
        return;
    };
    assert_eq!(apple, "2019-06-12T08:31:00+0800");
    let (_, exif) = probe(&fixture("clip.mov"));
    assert_eq!(exif.captured_local.unwrap().to_string(), apple[..19]);

    let utc = ffprobe("clip.mp4", "creation_time").unwrap();
    let (_, exif) = probe(&fixture("clip.mp4"));
    assert_eq!(exif.captured_local.unwrap().to_string(), utc[..19]);
}

/// Every container type the importer accepts, as written by a real encoder.
/// Needs ffmpeg; formats its build cannot write are reported and skipped.
#[test]
fn containers_written_by_ffmpeg_get_their_canonical_extension() {
    let dir = tempfile::tempdir().unwrap();
    let cases: [(&str, &[&str], &str); 9] = [
        ("a.gif", &["-t", "1"], "gif"),
        ("a.webp", &["-frames:v", "1"], "webp"),
        ("a.png", &["-frames:v", "1"], "png"),
        ("a.mkv", &["-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], "mkv"),
        ("a.webm", &["-t", "1", "-c:v", "libvpx"], "webm"),
        ("a.avi", &["-t", "1", "-c:v", "mpeg4"], "avi"),
        ("a.m4v", &["-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], "m4v"),
        ("a.3gp", &["-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], "3gp"),
        ("a.mov", &["-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], "mov"),
    ];
    let mut checked = Vec::new();
    for (name, args, expected) in cases {
        let path = dir.path().join(name);
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=176x144:rate=10"])
            .args(args)
            .arg(&path)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("ffmpeg could not write {name}; skipping");
            continue;
        }
        // Give it a misleading name: only the content may decide.
        let bytes = std::fs::read(&path).unwrap();
        let (kind, exif) = probe(&bytes);
        assert_eq!(ext(kind), expected, "{name}");
        if matches!(kind, Sniff::Supported(k) if k.class == Class::Video) && expected != "avi" {
            assert_eq!(exif.duration_ms, Some(1000), "{name}");
            assert_eq!((exif.width, exif.height), (Some(176), Some(144)), "{name}");
        }
        checked.push(expected);
    }
    eprintln!("checked against ffmpeg output: {checked:?}");
}

/// Found on real phone DNGs: the metadata library's streaming reader gives up
/// on a first IFD with many out-of-line values, although the same bytes parse
/// from memory. Without the fallback every such file would land in `undated/`.
#[test]
fn dng_with_a_large_first_ifd() {
    let spec = JpegSpec {
        date_time_original: Some("2017:12:15 18:10:40"),
        make: Some("OnePlus"),
        model: Some("ONEPLUS A5010"),
        gps: Some((-13.4876, -71.9642)),
        payload: &[0x5a; 300_000],
        ..Default::default()
    };
    for filler in [0, 5, 50, 200] {
        let (kind, exif) = probe(&dng(&spec, filler));
        assert_eq!(ext(kind), "dng", "{filler} filler tags");
        assert_eq!(exif.captured_local, wall("2017-12-15T18:10:40"), "{filler} filler tags");
        assert_eq!(exif.camera_make.as_deref(), Some("OnePlus"), "{filler} filler tags");
        assert!(exif.gps.is_some(), "{filler} filler tags");
    }
}

fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let picture = image::DynamicImage::ImageRgba8(image::RgbaImage::new(width, height));
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

#[test]
fn the_size_of_a_jpeg_png_gif_or_webp_is_read_from_its_header() {
    let jpeg = photo_jpeg(&JpegSpec::default(), 64, 48);
    let (_, exif) = probe(&jpeg);
    assert_eq!((exif.width, exif.height), (Some(64), Some(48)), "jpeg");
    for (format, ext_name) in [
        (image::ImageFormat::Png, "png"),
        (image::ImageFormat::Gif, "gif"),
        (image::ImageFormat::WebP, "webp"),
    ] {
        let bytes = encoded(format, 37, 21);
        let (kind, exif) = probe(&bytes);
        assert_eq!(ext(kind), ext_name);
        assert_eq!((exif.width, exif.height), (Some(37), Some(21)), "{ext_name}");
    }
}

#[test]
fn a_header_size_wins_over_a_different_exif_size() {
    let spec = JpegSpec {
        dimensions: Some((4032, 3024)),
        orientation: Some(6),
        ..Default::default()
    };
    let (_, exif) = probe(&photo_jpeg(&spec, 64, 48));
    // Stored, not turned: orientation 6 does not swap the recorded size.
    assert_eq!((exif.width, exif.height, exif.orientation), (Some(64), Some(48), Some(6)));
}

#[test]
fn an_unreadable_header_leaves_the_exif_size() {
    // Metadata only, no picture: the EXIF size is all there is.
    let bytes = jpeg(&JpegSpec {
        dimensions: Some((4032, 3024)),
        payload: b"x",
        ..Default::default()
    });
    let (_, exif) = probe(&bytes);
    assert_eq!((exif.width, exif.height), (Some(4032), Some(3024)));
}

const IDENTIFIER: &str = "5A1B2C3D-0000-4000-8000-123456789ABC";

#[test]
fn a_picture_carries_its_content_identifier() {
    let (_, exif) = probe(&jpeg(&JpegSpec {
        content_identifier: Some(IDENTIFIER),
        date_time_original: Some("2019:06:12 08:31:00"),
        make: Some("Apple"),
        orientation: Some(6),
        payload: b"live",
        ..Default::default()
    }));
    assert_eq!(exif.content_identifier.as_deref(), Some(IDENTIFIER));
    assert_eq!(exif.captured_local, wall("2019-06-12T08:31:00"));
    assert_eq!(exif.camera_make.as_deref(), Some("Apple"));
    assert_eq!(exif.orientation, Some(6));

    // Nothing but the identifier in the file's EXIF.
    let (_, alone) = probe(&jpeg(&JpegSpec {
        content_identifier: Some(IDENTIFIER),
        ..Default::default()
    }));
    assert_eq!(alone.content_identifier.as_deref(), Some(IDENTIFIER));
}

#[test]
fn a_video_carries_its_content_identifier() {
    // With the creation date the identifier is the second key, without it the first.
    for creationdate in [Some("2019-06-12T08:31:00+0800"), None] {
        let (_, exif) = probe(&mov(&MovSpec {
            content_identifier: Some(IDENTIFIER),
            creationdate,
            duration_ms: 2_800,
            ..Default::default()
        }));
        assert_eq!(exif.content_identifier.as_deref(), Some(IDENTIFIER), "{creationdate:?}");
        assert_eq!(exif.duration_ms, Some(2_800));
        assert_eq!(
            exif.captured_local,
            creationdate.and(wall("2019-06-12T08:31:00")),
            "{creationdate:?}"
        );
    }
}

#[test]
fn a_file_without_an_identifier_has_none() {
    let plain = [
        jpeg(&JpegSpec {
            date_time_original: Some("2019:06:12 08:31:00"),
            ..Default::default()
        }),
        mov(&MovSpec {
            creationdate: Some("2019-06-12T08:31:00+0800"),
            ..Default::default()
        }),
        fixture("exif.jpg"),
        fixture("exif.heic"),
        fixture("clip.mov"),
    ];
    for bytes in plain {
        assert_eq!(probe(&bytes).1.content_identifier, None);
    }
}

#[test]
fn an_identifier_that_is_not_a_uuid_is_ignored() {
    for bad in ["not-a-uuid", "5A1B2C3D-0000-4000-8000-123456789ABG", ""] {
        let (_, picture) = probe(&jpeg(&JpegSpec {
            content_identifier: Some(bad),
            date_time_original: Some("2019:06:12 08:31:00"),
            ..Default::default()
        }));
        assert_eq!(picture.content_identifier, None, "{bad:?}");
        assert_eq!(picture.captured_local, wall("2019-06-12T08:31:00"), "{bad:?}");
        let (_, video) = probe(&mov(&MovSpec {
            content_identifier: Some(bad),
            ..Default::default()
        }));
        assert_eq!(video.content_identifier, None, "{bad:?}");
    }
}

/// A camera's JPEG: 35 mm (a full-frame sensor, so 35 mm equivalent too), f/4, 1/500 s, ISO 100,
/// no bias.
fn camera_spec() -> JpegSpec<'static> {
    JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        make: Some("Canon"),
        model: Some("Canon EOS R6"),
        lens_model: Some("RF35mm F1.8 MACRO IS STM"),
        focal_length: Some((35, 1)),
        focal_length_35mm: Some(35),
        f_number: Some((40, 10)),
        exposure_time: Some((1, 500)),
        iso: Some(100),
        exposure_bias: Some((0, 1)),
        ..Default::default()
    }
}

fn camera_exposure() -> Exposure {
    Exposure {
        lens_model: Some("RF35mm F1.8 MACRO IS STM".into()),
        focal_length_mm: Some(35.0),
        focal_length_35mm: Some(35),
        f_number: Some(4.0),
        exposure_time: Some("1/500".into()),
        iso: Some(100),
        exposure_bias_ev: Some(0.0),
    }
}

#[test]
fn a_jpeg_carries_its_lens_and_exposure() {
    let (_, exif) = probe(&jpeg(&camera_spec()));
    assert_eq!(exif.exposure, camera_exposure());
    let (_, exif) = probe(&photo_jpeg(&camera_spec(), 64, 48));
    assert_eq!(exif.exposure, camera_exposure());
}

#[test]
fn a_dng_carries_its_lens_and_exposure() {
    let spec = JpegSpec {
        payload: &[0x5a; 300_000],
        ..camera_spec()
    };
    for filler in [0, 200] {
        let (kind, exif) = probe(&dng(&spec, filler));
        assert_eq!(ext(kind), "dng");
        assert_eq!(exif.exposure, camera_exposure(), "{filler} filler tags");
    }
}

#[test]
fn a_heic_carries_its_lens_and_exposure() {
    // `exposure.heic` is `camera_spec` as a decodable JPEG, converted by `sips` (README.md).
    let (kind, exif) = probe(&fixture("exposure.heic"));
    assert_eq!(ext(kind), "heic");
    assert_eq!(exif.camera_model.as_deref(), Some("Canon EOS R6"));
    assert_eq!(exif.exposure, camera_exposure());
}

#[test]
fn a_file_without_lens_or_exposure_has_none() {
    let plain = [
        jpeg(&JpegSpec {
            date_time_original: Some("2019:06:12 08:31:00"),
            make: Some("Apple"),
            model: Some("iPhone 8"),
            ..Default::default()
        }),
        fixture("exif.jpg"),
        fixture("exif.heic"),
        fixture("clip.mov"),
        png(b"p"),
    ];
    for bytes in plain {
        assert_eq!(probe(&bytes).1.exposure, Exposure::default());
    }
}

#[test]
fn exposure_numbers_are_kept_as_a_phone_writes_them() {
    // An iPhone's main camera: 6.86 mm (24 mm in 35 mm terms) at f/1.78, written as these
    // rationals.
    let (_, exif) = probe(&jpeg(&JpegSpec {
        focal_length: Some((343, 50)),
        focal_length_35mm: Some(24),
        f_number: Some((1_244_236, 699_009)),
        exposure_time: Some((1, 121)),
        iso: Some(32),
        exposure_bias: Some((-1, 3)),
        ..Default::default()
    }));
    assert_eq!(
        exif.exposure,
        Exposure {
            focal_length_mm: Some(6.86),
            focal_length_35mm: Some(24),
            f_number: Some(1.78),
            exposure_time: Some("1/121".into()),
            iso: Some(32),
            exposure_bias_ev: Some(-0.33),
            ..Exposure::default()
        }
    );
}

#[test]
fn an_exposure_time_is_the_written_fraction_in_lowest_terms() {
    for ((n, d), expected) in [
        ((1, 500), Some("1/500")),
        ((10, 5000), Some("1/500")),
        ((2, 1), Some("2")),
        ((20, 10), Some("2")),
        ((25, 10), Some("5/2")),
        ((13, 10), Some("13/10")),
        ((0, 1), None),
        ((1, 0), None),
    ] {
        let (_, exif) = probe(&jpeg(&JpegSpec {
            exposure_time: Some((n, d)),
            ..Default::default()
        }));
        assert_eq!(exif.exposure.exposure_time.as_deref(), expected, "{n}/{d}");
    }
}

#[test]
fn zero_means_unknown_except_for_the_exposure_bias() {
    // A manual lens writes 0 for what it cannot know.
    let (_, exif) = probe(&jpeg(&JpegSpec {
        lens_model: Some("  "),
        focal_length: Some((0, 1)),
        focal_length_35mm: Some(0),
        f_number: Some((0, 1)),
        exposure_time: Some((0, 1)),
        iso: Some(0),
        exposure_bias: Some((0, 1)),
        ..Default::default()
    }));
    assert_eq!(
        exif.exposure,
        Exposure {
            exposure_bias_ev: Some(0.0),
            ..Exposure::default()
        }
    );
    // A zero denominator is no number at all; a bias that rounds to zero is a positive zero.
    let (_, exif) = probe(&jpeg(&JpegSpec {
        focal_length: Some((35, 0)),
        f_number: Some((4, 0)),
        exposure_bias: Some((-1, 300)),
        ..Default::default()
    }));
    let bias = exif.exposure.exposure_bias_ev.unwrap();
    assert!(bias == 0.0 && bias.is_sign_positive(), "{bias}");
    assert_eq!((exif.exposure.focal_length_mm, exif.exposure.f_number), (None, None));
}
