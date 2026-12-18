//! The built `fotela-raw` program, run as fotela runs it.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use fotela_media::raw::{KNOWN_DNG, KNOWN_DNG_QUARTERS, KNOWN_DNG_SIZE, KNOWN_DNG_TOLERANCE};
use fotela_media::testkit::{JpegSpec, RawDngOptions, display_p3_heic, raw_dng, raw_dng_with};

fn run(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fotela-raw"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the helper starts");
    // Inputs are small, so writing before reading cannot fill the pipes.
    let _ = child.stdin.take().expect("stdin is piped").write_all(stdin);
    child.wait_with_output().expect("the helper finishes")
}

fn develop(input: &[u8]) -> Output {
    run(&["develop"], input)
}

fn assert_known_quarters(stdout: &[u8]) {
    let picture = image::load_from_memory_with_format(stdout, image::ImageFormat::Pnm)
        .expect("stdout is a PPM")
        .to_rgb8();
    assert_eq!((picture.width(), picture.height()), KNOWN_DNG_SIZE);
    for ((x, y), want) in KNOWN_DNG_QUARTERS {
        let got = picture.get_pixel(x, y).0;
        assert!(
            got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= KNOWN_DNG_TOLERANCE),
            "({x}, {y}): {got:?}, not {want:?}"
        );
    }
}

#[test]
fn the_known_dng_develops_to_its_cropped_size_with_each_quarter_its_colour() {
    let out = develop(KNOWN_DNG);
    eprintln!(
        "developed the known DNG: status {:?}, {} bytes out",
        out.status.code(),
        out.stdout.len()
    );
    assert!(out.status.success());
    assert!(out.stderr.is_empty(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let header = b"P6\n120 80\n255\n";
    assert!(out.stdout.starts_with(header));
    assert_eq!(out.stdout.len(), header.len() + 120 * 80 * 3);
    assert_known_quarters(&out.stdout);
}

#[test]
fn the_picture_is_handed_back_as_stored_whatever_the_orientation_tag_says() {
    for orientation in [1, 3, 6, 8] {
        let dng = raw_dng(&JpegSpec {
            orientation: Some(orientation),
            ..Default::default()
        });
        let out = develop(&dng);
        eprintln!("orientation {orientation}: status {:?}", out.status.code());
        assert!(out.status.success(), "orientation {orientation}");
        assert_known_quarters(&out.stdout);
    }
}

#[test]
fn a_truncated_dng_exits_with_an_error_and_writes_no_picture() {
    for len in [KNOWN_DNG.len() / 2, KNOWN_DNG.len() - 100] {
        let out = develop(&KNOWN_DNG[..len]);
        eprintln!("DNG cut to {len} bytes: status {:?}", out.status.code());
        assert!(!out.status.success(), "cut to {len}");
        assert!(out.stdout.is_empty(), "cut to {len}");
        assert!(!out.stderr.is_empty(), "cut to {len}");
    }
}

#[test]
fn input_that_is_not_raw_exits_with_an_error() {
    let inputs: [(&str, &[u8]); 3] = [
        ("text", b"not a raw file at all"),
        ("empty", b""),
        ("HEIC", display_p3_heic()),
    ];
    for (what, input) in inputs {
        let out = develop(input);
        eprintln!("{what}: status {:?}", out.status.code());
        assert!(!out.status.success(), "{what}");
        assert!(out.stdout.is_empty(), "{what}");
    }
}

#[test]
fn the_command_line_takes_develop_or_version_and_nothing_else() {
    let out = run(&["--version"], b"");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("fotela-raw "));
    for args in [
        &[][..],
        &["bogus"],
        &["develop", "extra"],
        &["develop", "--max-edge"],
        &["develop", "--max-edge", "0"],
        &["develop", "--max-edge", "big"],
        &["develop", "--max-edge", "40", "extra"],
    ] {
        let out = run(args, b"");
        eprintln!("arguments {args:?}: status {:?}", out.status.code());
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

fn picture(stdout: &[u8]) -> image::RgbImage {
    image::load_from_memory_with_format(stdout, image::ImageFormat::Pnm)
        .expect("stdout is a PPM")
        .to_rgb8()
}

const MID_QUARTERS: [[f32; 3]; 4] = [[0.05, 0.05, 0.2], [0.2, 0.05, 0.05], [0.15, 0.15, 0.05], [0.05, 0.15, 0.05]];

fn develop_mid(baseline_exposure: Option<f64>) -> Output {
    let dng = raw_dng_with(
        &JpegSpec::default(),
        &RawDngOptions {
            baseline_exposure,
            quarters: Some(MID_QUARTERS),
        },
    );
    let out = develop(&dng);
    assert!(out.status.success());
    out
}

#[test]
fn black_stays_black_and_white_stays_white() {
    let dng = raw_dng_with(
        &JpegSpec::default(),
        &RawDngOptions {
            quarters: Some([[0.0; 3], [1.0; 3], [0.0; 3], [1.0; 3]]),
            ..Default::default()
        },
    );
    let out = develop(&dng);
    assert!(out.status.success());
    let picture = picture(&out.stdout);
    for (i, ((x, y), _)) in KNOWN_DNG_QUARTERS.into_iter().enumerate() {
        let got = picture.get_pixel(x, y).0;
        eprintln!("({x}, {y}): {got:?}");
        let want = if i % 2 == 0 { 0u8 } else { 255 };
        assert!(got.iter().all(|g| g.abs_diff(want) <= 2), "({x}, {y}): {got:?}, not {want}");
    }
}

#[test]
fn a_file_that_asks_for_more_exposure_comes_out_brighter() {
    let plain = picture(&develop_mid(None).stdout);
    let lifted = picture(&develop_mid(Some(1.0)).stdout);
    for ((x, y), _) in KNOWN_DNG_QUARTERS {
        let (a, b) = (plain.get_pixel(x, y).0, lifted.get_pixel(x, y).0);
        assert!(a.iter().zip(b).all(|(a, b)| b >= *a), "({x}, {y}): {a:?} then {b:?}");
        assert!(a.iter().zip(b).any(|(a, b)| b > *a), "({x}, {y}): {a:?} then {b:?}");
    }
}

#[test]
fn nonsense_baseline_exposure_is_ignored() {
    assert_eq!(develop_mid(Some(40.0)).stdout, develop_mid(None).stdout);
}

/// fotela scales a developed picture with `DynamicImage::thumbnail` (`thumb::shown`); the helper
/// scaling it with `--max-edge` gives the same bytes, so thumbnails and search vectors made either
/// way are the same.
#[test]
fn a_picture_developed_at_a_max_edge_is_the_full_picture_scaled_as_fotela_scales_it() {
    let made = raw_dng(&JpegSpec::default());
    for input in [KNOWN_DNG, &made[..]] {
        let full = develop(input);
        assert!(full.status.success());
        let full = image::load_from_memory_with_format(&full.stdout, image::ImageFormat::Pnm).unwrap();
        let long = full.width().max(full.height());
        for edge in [1, 7, 40, long - 1, long, long + 100] {
            let small = run(&["develop", "--max-edge", &edge.to_string()], input);
            assert!(small.status.success(), "{edge}");
            let want = if long > edge {
                full.thumbnail(edge, edge).into_rgb8()
            } else {
                full.to_rgb8()
            };
            let got = picture(&small.stdout);
            assert_eq!((got.width(), got.height()), (want.width(), want.height()), "{edge}");
            assert!(
                got.as_raw() == want.as_raw(),
                "edge {edge}: other pixels than fotela's scaling"
            );
        }
    }
}
