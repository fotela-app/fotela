//! HEIC through an external decoder.
//!
//! There is no permissively licensed HEVC decoder to build in, so HEIC is
//! decoded by a separate program: libheif's `heif-dec`, or `ffmpeg`.
//! Nothing of theirs is linked into this program, and a decoder that
//! crashes on a hostile file takes down only its own process.
//!
//! Users are not asked to install anything. A release carries its own
//! decoder in a folder named `fotela-heif` next to the executable (built by
//! `scripts/build-heif-bundle.sh`); what is on `PATH` is only a fallback
//! for builds that come without one.
//!
//! Having a decoder is not enough. ffmpeg 7.1 decodes an iPhone photo
//! without complaint and hands back a single 512 x 512 tile of it; only
//! later versions assemble the grid. So a decoder is used only after it has
//! decoded a known picture correctly ([`heif_decoder`]), and what is not
//! decoded correctly is refused, never shown.

use crate::ThumbError;
use crate::thumb::Picture;
use image::{ImageFormat, Limits, Rgb};
use std::io::{BufRead, BufReader, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// A tiled picture stored on its side: 1100 x 700 in twelve tiles, to be
/// shown turned a quarter clockwise. See `assets/README.md`.
const KNOWN_PICTURE: &[u8] = include_bytes!("../assets/tiled-rotated.heic");
/// Its size once upright, and the colour at the middle of each quarter.
const KNOWN_SIZE: (u32, u32) = (700, 1100);
const KNOWN_QUARTERS: [((u32, u32), [u8; 3]); 4] = [
    ((175, 275), [0x10, 0x10, 0xE0]), // top left: blue
    ((525, 275), [0xE0, 0x10, 0x10]), // top right: red
    ((175, 825), [0xE0, 0xE0, 0x10]), // bottom left: yellow
    ((525, 825), [0x10, 0xC0, 0x10]), // bottom right: green
];

/// One photo takes about a tenth of a second; a panorama under a second.
const TIMEOUT: Duration = Duration::from_secs(60);

/// The folder a release keeps its own decoder in, next to the executable.
pub const BUNDLE_DIR: &str = "fotela-heif";
/// Names another folder to look in first (for packagers and tests).
pub const BUNDLE_DIR_ENV: &str = "FOTELA_HEIF_DIR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `heif-dec` of libheif (`heif-convert` before 1.18).
    Libheif,
    Ffmpeg,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeifDecoder {
    kind: Kind,
    program: PathBuf,
    /// Came with fotela, as opposed to found on `PATH`.
    bundled: bool,
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

impl HeifDecoder {
    /// Every decoder worth trying, in order of preference: the one that
    /// came with fotela, then libheif's from `PATH` (it is the reference
    /// implementation), then ffmpeg.
    pub fn candidates() -> Vec<HeifDecoder> {
        let mut folders = Vec::new();
        if let Some(dir) = std::env::var_os(BUNDLE_DIR_ENV).filter(|d| !d.is_empty()) {
            folders.push(PathBuf::from(dir));
        }
        if let Some(beside) = crate::running_exe().and_then(|exe| Some(exe.parent()?.join(BUNDLE_DIR))) {
            folders.push(beside);
        }
        let mut out: Vec<HeifDecoder> = folders
            .into_iter()
            .map(|dir| dir.join(executable("heif-dec")))
            .filter(|program| program.is_file())
            .map(|program| HeifDecoder {
                kind: Kind::Libheif,
                program,
                bundled: true,
            })
            .collect();
        for (kind, name) in [
            (Kind::Libheif, "heif-dec"),
            (Kind::Libheif, "heif-convert"),
            (Kind::Ffmpeg, "ffmpeg"),
        ] {
            out.push(HeifDecoder {
                kind,
                program: PathBuf::from(name),
                bundled: false,
            });
        }
        out
    }

    /// For people: `heif-dec (included)`, `ffmpeg (found on this computer)`.
    pub fn describe(&self) -> String {
        format!(
            "{} ({})",
            self.name(),
            if self.bundled { "included" } else { "found on this computer" }
        )
    }

    /// The program's file name, without where it is.
    pub fn name(&self) -> String {
        self.program
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn is_bundled(&self) -> bool {
        self.bundled
    }

    /// Whether the format this decoder is asked to write can carry a colour
    /// profile.
    pub fn carries_profiles(&self) -> bool {
        self.kind == Kind::Libheif
    }

    /// The command that turns `input` into `output`, and the format it
    /// writes. Both decoders apply the rotation and mirroring stored in the
    /// file themselves.
    fn command(&self, input: &Path, output: &Path) -> (Command, ImageFormat) {
        let mut cmd = Command::new(&self.program);
        match self.kind {
            Kind::Libheif => {
                cmd.args(["-q", "95"]).arg(input).arg(output.with_extension("jpg"));
                (cmd, ImageFormat::Jpeg)
            }
            Kind::Ffmpeg => {
                cmd.args(["-nostdin", "-v", "error", "-y", "-i"])
                    .arg(input)
                    .args(["-frames:v", "1", "-c:v", "ppm", "-f", "image2pipe"])
                    .arg(output.with_extension("ppm"));
                (cmd, ImageFormat::Pnm)
            }
        }
    }

    /// Decode a HEIC file to an upright image, or say why not.
    pub(crate) fn decode<R: BufRead + Seek>(&self, mut reader: R) -> Result<Picture, ThumbError> {
        let fail = |what: &str, e: &dyn std::fmt::Display| ThumbError::Decode(format!("{}: {what}: {e}", self.name()));
        // What is not the picture's fault.
        let ours = |what: &str, e: &dyn std::fmt::Display| ThumbError::Decoder(format!("{}: {what}: {e}", self.name()));
        // Removed with everything in it when this function returns, however
        // it returns.
        let dir = tempfile::Builder::new()
            .prefix("fotela-heif-")
            .tempdir()
            .map_err(|e| ours("no temporary directory", &e))?;
        let input = dir.path().join("in.heic");
        {
            let mut file = std::fs::File::create(&input).map_err(|e| ours("cannot write the temporary copy", &e))?;
            std::io::copy(&mut reader, &mut file).map_err(|e| ours("cannot write the temporary copy", &e))?;
        }
        let (mut cmd, format) = self.command(&input, &dir.path().join("out"));
        let output = dir
            .path()
            .join("out")
            .with_extension(if format == ImageFormat::Jpeg { "jpg" } else { "ppm" });

        // What the decoder has to say goes to a file: a pipe nobody reads
        // would stall it once full.
        let complaints = dir.path().join("stderr");
        let stderr = std::fs::File::create(&complaints).map_err(|e| ours("cannot write its log", &e))?;
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()
            .map_err(|e| ours("cannot be started", &e))?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ours("gave up", &format!("no result after {} s", TIMEOUT.as_secs())));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                Err(e) => return Err(ours("cannot be waited for", &e)),
            }
        };
        // A decoder that finds no room says so in its own words, or not at all.
        let judge = |what: &str, e: &dyn std::fmt::Display| if is_full(dir.path()) { ours(what, e) } else { fail(what, e) };
        if !status.success() {
            // Ended from outside, as for want of memory.
            let ended = status.code().is_none();
            return Err(if ended {
                ours("was ended", &status)
            } else {
                judge("failed", &status)
            });
        }
        // libheif reports a file with missing data as a warning, exits with
        // success and writes a full-size picture with holes in it.
        let said = std::fs::read_to_string(&complaints).unwrap_or_default();
        if let Some(line) = said.lines().find(|l| l.contains("Invalid input")) {
            return Err(fail("the file is damaged", &line.trim()));
        }

        let file = std::fs::File::open(&output).map_err(|e| judge("wrote no picture", &e))?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(crate::thumb::MAX_DECODE_BYTES);
        crate::thumb::decode_picture(BufReader::new(file), format, limits).map_err(|e| judge("wrote something unreadable", &e))
    }

    /// Whether this decoder is installed and decodes the known picture
    /// correctly: the right size, the right way up, every tile in place.
    pub fn works(&self) -> Result<(), String> {
        let picture = self.decode(std::io::Cursor::new(KNOWN_PICTURE)).map_err(|e| e.to_string())?;
        let picture = picture.image;
        let size = (picture.width(), picture.height());
        if size != KNOWN_SIZE {
            return Err(format!(
                "{} decodes a {} x {} test picture as {} x {}",
                self.name(),
                KNOWN_SIZE.0,
                KNOWN_SIZE.1,
                size.0,
                size.1
            ));
        }
        let rgb = picture.into_rgb8();
        for ((x, y), want) in KNOWN_QUARTERS {
            let Rgb(got) = *rgb.get_pixel(x, y);
            let close = got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 48);
            if !close {
                return Err(format!(
                    "{} puts the wrong colour at ({x}, {y}) of the test picture: {got:?}, not {want:?}",
                    self.name()
                ));
            }
        }
        Ok(())
    }
}

/// Whether no more can be written in `dir`.
fn is_full(dir: &Path) -> bool {
    std::fs::write(dir.join("room"), vec![0u8; 1 << 20]).is_err()
}

/// The decoder this process uses for HEIC: the first candidate that
/// [`works`](HeifDecoder::works). Found once, on first use, which runs each
/// candidate that exists.
pub fn heif_decoder() -> Option<&'static HeifDecoder> {
    static CHOSEN: OnceLock<Option<HeifDecoder>> = OnceLock::new();
    CHOSEN
        .get_or_init(|| HeifDecoder::candidates().into_iter().find(|c| c.works().is_ok()))
        .as_ref()
}

/// Decode with the chosen decoder. `stored` is the pixel size the file's own
/// metadata gives, when known; a result of any other size (in either
/// orientation) is refused. The flag says the result is provisional: the
/// decoder cannot hand over a colour profile, whatever the picture has.
pub(crate) fn decode<R: BufRead + Seek>(reader: R, stored: Option<(u32, u32)>) -> Result<(Picture, bool), ThumbError> {
    let decoder = heif_decoder().ok_or_else(|| ThumbError::Unsupported("image/heic (no working decoder found)".into()))?;
    let picture = decoder.decode(reader)?;
    let size = (picture.image.width(), picture.image.height());
    if let Some((w, h)) = stored
        && size != (w, h)
        && size != (h, w)
    {
        return Err(ThumbError::Decode(format!(
            "{} returned {} x {} for a {w} x {h} picture",
            decoder.name(),
            size.0,
            size.1
        )));
    }
    Ok((picture, !decoder.carries_profiles()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Stored, thumbnail};
    use std::io::Cursor;

    const PROFILED: &[u8] = include_bytes!("../assets/display-p3.heic");

    fn profile_of(jpeg: &[u8]) -> Option<Vec<u8>> {
        use image::ImageDecoder;
        image::codecs::jpeg::JpegDecoder::new(Cursor::new(jpeg))
            .unwrap()
            .icc_profile()
            .unwrap()
    }

    /// What the environment is expected to have, e.g.
    /// `FOTELA_TEST_HEIF="included=works,heif-dec=works,ffmpeg=refused"`
    /// (`included` is the decoder that came with fotela, the other names
    /// are programs on `PATH`). Without it the tests only report what they
    /// found, and a run that found nothing has shown nothing.
    fn label(d: &HeifDecoder) -> String {
        if d.is_bundled() { "included".to_owned() } else { d.name() }
    }

    fn expectation(program: &str) -> Option<bool> {
        let spec = std::env::var("FOTELA_TEST_HEIF").ok()?;
        spec.split(',').find_map(|pair| {
            let (name, state) = pair.split_once('=')?;
            (name == program).then(|| match state {
                "works" => true,
                "refused" => false,
                other => panic!("FOTELA_TEST_HEIF: {other:?} is neither works nor refused"),
            })
        })
    }

    fn quarters(jpeg: &[u8]) -> ((u32, u32), [[u8; 3]; 4]) {
        let rgb = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)
            .unwrap()
            .into_rgb8();
        let (w, h) = (rgb.width(), rgb.height());
        let at = |x: u32, y: u32| rgb.get_pixel(x, y).0;
        (
            (w, h),
            [
                at(w / 4, h / 4),
                at(3 * w / 4, h / 4),
                at(w / 4, 3 * h / 4),
                at(3 * w / 4, 3 * h / 4),
            ],
        )
    }

    #[test]
    fn a_decoder_is_used_only_if_it_gets_the_known_picture_right() {
        let mut found = Vec::new();
        let mut seen = Vec::new();
        for candidate in HeifDecoder::candidates() {
            let verdict = candidate.works();
            eprintln!(
                "{}: {}",
                candidate.describe(),
                match &verdict {
                    Ok(()) => "works".to_owned(),
                    Err(why) => format!("not used ({why})"),
                }
            );
            if let Some(expected) = expectation(&label(&candidate)) {
                assert_eq!(verdict.is_ok(), expected, "{}: {verdict:?}", candidate.describe());
            }
            seen.push(label(&candidate));
            if verdict.is_ok() {
                found.push(candidate);
            }
        }
        // An expectation about something that was never tried is a failure,
        // not a pass: the included decoder is only a candidate if it exists.
        if let Ok(spec) = std::env::var("FOTELA_TEST_HEIF") {
            for name in spec.split(',').filter_map(|pair| pair.split_once('=').map(|(n, _)| n)) {
                assert!(
                    seen.iter().any(|s| s == name),
                    "{name} was expected but is not a candidate: {seen:?}"
                );
            }
        }
        // The first one that works is the one chosen, and the one that came
        // with fotela is tried before anything on PATH.
        assert_eq!(heif_decoder(), found.first());
        if let Some(at) = found.iter().position(|d| d.is_bundled()) {
            assert_eq!(at, 0, "the included decoder is preferred");
        }
        assert_eq!(crate::can_thumbnail("image/heic"), !found.is_empty());
    }

    /// A photo that could not be tried is tried again somewhere; one that cannot be decoded is not.
    #[cfg(unix)]
    #[test]
    fn a_decoder_that_is_missing_or_ended_is_told_from_a_bad_picture() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let run = |script: &str| {
            let program = dir.path().join("heif-dec");
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let decoder = HeifDecoder {
                kind: Kind::Libheif,
                program,
                bundled: true,
            };
            decoder.decode(Cursor::new(KNOWN_PICTURE)).err().unwrap()
        };
        for script in ["exit 1", "exit 0", "echo no picture > \"$4\""] {
            assert!(matches!(run(script), ThumbError::Decode(_)), "{script}");
        }
        assert!(matches!(run("kill -9 $$"), ThumbError::Decoder(_)));
        let missing = HeifDecoder {
            kind: Kind::Libheif,
            program: dir.path().join("none"),
            bundled: true,
        };
        assert!(matches!(
            missing.decode(Cursor::new(KNOWN_PICTURE)),
            Err(ThumbError::Decoder(_))
        ));
        assert!(!is_full(dir.path()) && is_full(&dir.path().join("none")));
    }

    #[test]
    fn a_heic_thumbnail_is_upright_whatever_the_sidecar_says() {
        let Some(decoder) = heif_decoder() else {
            eprintln!("no working HEIC decoder installed: NOT TESTED");
            assert!(matches!(
                thumbnail(Cursor::new(KNOWN_PICTURE), "image/heic", Stored::default(), 256),
                Err(ThumbError::Unsupported(_))
            ));
            return;
        };
        eprintln!("tested with {}", decoder.describe());
        let blue = [0x10, 0x10, 0xE0];
        let red = [0xE0, 0x10, 0x10];
        let yellow = [0xE0, 0xE0, 0x10];
        let green = [0x10, 0xC0, 0x10];
        // An iPhone records the turn twice: in the file's structure, which
        // the decoder obeys, and as EXIF orientation 6, which must then be
        // ignored. Stored size is given the way the sidecar has it.
        for stored in [
            Stored::default(),
            Stored {
                orientation: Some(6),
                size: Some((1100, 700)),
                ..Default::default()
            },
            Stored {
                orientation: Some(3),
                size: Some((700, 1100)),
                ..Default::default()
            },
        ] {
            let (size, colours) = quarters(&thumbnail(Cursor::new(KNOWN_PICTURE), "image/heic", stored, 256).unwrap().jpeg);
            assert_eq!(size, (163, 256), "{stored:?}");
            for (got, want) in colours.iter().zip([blue, red, yellow, green]) {
                assert!(
                    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 48),
                    "{stored:?}: {colours:?}"
                );
            }
        }
        // A result of another size than the file claims is not shown.
        let wrong = Stored {
            orientation: None,
            size: Some((4032, 3024)),
            ..Default::default()
        };
        assert!(matches!(
            thumbnail(Cursor::new(KNOWN_PICTURE), "image/heic", wrong, 256),
            Err(ThumbError::Decode(_))
        ));
    }

    #[test]
    fn a_heic_thumbnail_embeds_the_profile_the_decoder_wrote() {
        let Some(decoder) = heif_decoder() else {
            eprintln!("no working HEIC decoder installed: NOT TESTED");
            assert!(
                expectation("included") != Some(true) && expectation("heif-dec") != Some(true),
                "a decoder that can carry profiles was expected but none works"
            );
            return;
        };
        if !decoder.carries_profiles() {
            eprintln!("NOT TESTED: {} cannot carry a profile", decoder.describe());
            assert!(
                expectation("included") != Some(true) && expectation("heif-dec") != Some(true),
                "a decoder that can carry profiles was expected, but {} was chosen",
                decoder.describe()
            );
            return;
        }
        eprintln!("tested with {}", decoder.describe());
        let picture = decoder.decode(Cursor::new(PROFILED)).unwrap();
        let profile = picture.profile.expect("the decoder wrote a profile");
        assert!(crate::icc::is_rgb_profile(&profile));
        eprintln!("the profile is {} bytes", profile.len());
        for edge in [256, 1440] {
            let made = thumbnail(Cursor::new(PROFILED), "image/heic", Stored::default(), edge).unwrap();
            assert_eq!(profile_of(&made.jpeg), Some(profile.clone()), "edge {edge}");
            assert!(!made.provisional, "edge {edge}");
        }
        let made = thumbnail(Cursor::new(KNOWN_PICTURE), "image/heic", Stored::default(), 256).unwrap();
        assert_eq!(profile_of(&made.jpeg), None);
        assert!(!made.provisional);
    }

    #[test]
    fn a_heic_thumbnail_from_a_decoder_that_cannot_carry_a_profile_has_none_and_is_provisional() {
        let mut exercised = 0;
        for candidate in HeifDecoder::candidates() {
            if candidate.carries_profiles() || candidate.works().is_err() {
                continue;
            }
            eprintln!("tested with {}", candidate.describe());
            exercised += 1;
            let picture = candidate.decode(Cursor::new(PROFILED)).unwrap();
            assert_eq!(picture.profile, None, "{}", candidate.describe());
            let jpeg = crate::thumb::finish(picture, None, 256).unwrap();
            assert_eq!(profile_of(&jpeg), None, "{}", candidate.describe());
            let size = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg).unwrap();
            assert_eq!((size.width(), size.height()), (128, 48), "{}", candidate.describe());
        }
        if exercised == 0 {
            eprintln!("no working decoder without profile support: NOT TESTED");
            assert_ne!(
                expectation("ffmpeg"),
                Some(true),
                "ffmpeg was expected to work but was not exercised"
            );
        }
        if let Some(chosen) = heif_decoder() {
            let made = thumbnail(Cursor::new(PROFILED), "image/heic", Stored::default(), 256).unwrap();
            eprintln!(
                "the chosen decoder, {}, {} carry a profile",
                chosen.describe(),
                if chosen.carries_profiles() { "can" } else { "cannot" }
            );
            assert_eq!(made.provisional, !chosen.carries_profiles());
        }
    }

    #[test]
    fn what_is_not_a_whole_heic_is_refused() {
        for candidate in HeifDecoder::candidates() {
            assert!(candidate.decode(Cursor::new(b"not a picture".to_vec())).is_err());
            // Half a file must not come back as a picture with holes in it.
            // Only decoders that are used at all are held to that.
            if candidate.works().is_ok() {
                for keep in [2, 4] {
                    let mut cut = KNOWN_PICTURE.to_vec();
                    cut.truncate(cut.len() - cut.len() / keep);
                    assert!(
                        candidate.decode(Cursor::new(cut)).is_err(),
                        "{} 1/{keep} cut off",
                        candidate.describe()
                    );
                }
            }
        }
    }

    #[test]
    fn nothing_is_left_in_the_temporary_directory() {
        let leftovers = || {
            std::fs::read_dir(std::env::temp_dir())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("fotela-heif-"))
                .count()
        };
        // Other tests of this process decode at the same time, so wait for
        // them rather than compare before and after.
        for candidate in HeifDecoder::candidates() {
            let _ = candidate.decode(Cursor::new(KNOWN_PICTURE));
            let _ = candidate.decode(Cursor::new(b"junk".to_vec()));
        }
        // Judge by what the last look saw: looking again after the loop
        // could catch a directory another test has just made.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut left = leftovers();
        while left > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            left = leftovers();
        }
        assert_eq!(left, 0);
    }
}
