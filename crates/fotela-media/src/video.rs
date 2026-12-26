//! One frame of a video through an external ffmpeg.
//!
//! Like HEIC, video is decoded by a separate program, never by code linked
//! into this one: ffmpeg is only ever run as a child process, given the opened
//! original as its standard input, or a temporary copy where there is no such
//! file, and told to read nothing but local files. A
//! release carries its own ffmpeg in a folder named `fotela-video` next to the
//! executable; what is on `PATH` is only a fallback.
//!
//! A decoder is used only after it has taken the right frame of a known clip
//! ([`video_decoder`]): upright, at the right moment, in the right colours.
//! A thumbnail is either right or absent, so HDR video (whose colours would
//! come out washed out) and anything doubtful is an error, never a picture.

use crate::ThumbError;
use crate::source::Source;
use crate::thumb::Picture;
use image::{ImageFormat, Limits, Rgb};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Names a folder holding the decoder (for packagers and tests). When set
/// and not empty, it is the only place looked in.
pub const DIR_ENV: &str = "FOTELA_VIDEO_DIR";
/// The folder a release keeps its own decoder in, next to the executable.
pub const BUNDLE_DIR: &str = "fotela-video";
/// For a decoder that hangs, not for a slow file.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// Larger videos are not copied, and get a thumbnail only when they can be
/// read in place (user decision, 2026-11-25).
pub const MAX_INPUT: u64 = 4 << 30;
/// How a program names its own standard input when it has to be a file it can
/// move about in. ffmpeg's `pipe:` cannot seek, even in a file.
const STANDARD_INPUT: &str = "/dev/fd/0";
/// The clip a decoder must get right before it is used. See assets/README.md.
pub const KNOWN_CLIP: &[u8] = include_bytes!("../assets/quarters-sideways.mov");
/// Its length, upright size, the moment asked for, and the colour in the
/// middle of each quarter at that moment (blue, red, yellow, green).
pub const KNOWN_CLIP_DURATION_MS: u64 = 3000;
pub const KNOWN_CLIP_SIZE: (u32, u32) = (64, 96);
pub const KNOWN_CLIP_QUARTERS: [((u32, u32), [u8; 3]); 4] = [
    ((16, 24), [16, 16, 224]),
    ((48, 24), [224, 16, 16]),
    ((16, 72), [224, 224, 16]),
    ((48, 72), [16, 192, 16]),
];
pub const KNOWN_CLIP_TOLERANCE: u8 = 32;

/// The temporary copy's name in its folder.
const COPY: &str = "in.video";

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoDecoder {
    program: PathBuf,
    /// Came with fotela, as opposed to found on `PATH`.
    bundled: bool,
    timeout: Duration,
}

impl VideoDecoder {
    /// `ffmpeg` (+ EXE_SUFFIX) in `dir`, counted as the one that came with fotela.
    pub fn in_folder(dir: &Path) -> VideoDecoder {
        VideoDecoder::program(dir.join(executable("ffmpeg")), true)
    }

    /// `ffmpeg` looked up on PATH by the operating system.
    pub fn on_path() -> VideoDecoder {
        VideoDecoder::program(PathBuf::from("ffmpeg"), false)
    }

    /// Any program, for tests that use stand-ins; `bundled` as given.
    pub fn program(program: PathBuf, bundled: bool) -> VideoDecoder {
        VideoDecoder {
            program,
            bundled,
            timeout: TIMEOUT,
        }
    }

    pub fn with_timeout(self, timeout: Duration) -> VideoDecoder {
        VideoDecoder { timeout, ..self }
    }

    pub fn is_bundled(&self) -> bool {
        self.bundled
    }

    /// `ffmpeg (included)` or `ffmpeg (found on this computer)`.
    pub fn describe(&self) -> String {
        format!(
            "{} ({})",
            self.name(),
            if self.bundled { "included" } else { "found on this computer" }
        )
    }

    /// The program's file name, without where it is.
    fn name(&self) -> String {
        self.program
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The exact arguments for taking the frame at `at_ms` of `input` into
    /// `output`. Only local files are readable; rotation is applied by ffmpeg
    /// by default. `-ss` before `-i` makes it decode up to the exact moment
    /// rather than stop at the nearest keyframe.
    pub fn arguments(&self, input: &Path, output: &Path, at_ms: u64) -> Vec<OsString> {
        let mut args: Vec<OsString> = [
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-loglevel",
            "info",
            "-y",
            "-protocol_whitelist",
            "file",
            "-ss",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        args.push(format!("{}.{:03}", at_ms / 1000, at_ms % 1000).into());
        args.push("-i".into());
        let mut input_arg = OsString::from("file:");
        input_arg.push(input);
        args.push(input_arg);
        args.extend(
            [
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-frames:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-c:v",
                "ppm",
                "-f",
                "image2pipe",
            ]
            .into_iter()
            .map(OsString::from),
        );
        let mut output_arg = OsString::from("file:");
        output_arg.push(output);
        args.push(output_arg);
        args
    }

    /// Run the decoder once at `at_ms`, on `original` or else on the copy in
    /// `dir`, leaving what it wrote in `dir`.
    fn run(&self, original: Option<&File>, dir: &Path, at_ms: u64) -> Result<(), ThumbError> {
        let fail = |what: &str, e: &dyn std::fmt::Display| ThumbError::Decode(format!("{}: {what}: {e}", self.name()));
        let (input, stdin) = match original {
            None => (dir.join(COPY), Stdio::null()),
            Some(file) => {
                // Where `/dev/fd/0` is this very file and not a new opening
                // of it (macOS), it goes on from where the last reader was.
                let from_the_start = || {
                    let mut file = file.try_clone()?;
                    file.rewind()?;
                    Ok::<_, std::io::Error>(file)
                };
                let file = from_the_start().map_err(|e| fail("cannot read the video", &e))?;
                (PathBuf::from(STANDARD_INPUT), Stdio::from(file))
            }
        };
        let output = dir.join("frame.ppm");
        let complaints = dir.join("stderr.txt");
        // What the decoder has to say goes to a file: a pipe nobody reads
        // would stall it once full.
        let stderr = std::fs::File::create(&complaints).map_err(|e| fail("cannot write its log", &e))?;
        let mut child = Command::new(&self.program)
            .args(self.arguments(&input, &output, at_ms))
            .stdin(stdin)
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()
            .map_err(|e| fail("cannot be started", &e))?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(fail("gave up", &format!("no result after {} s", self.timeout.as_secs())));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                Err(e) => return Err(fail("cannot be waited for", &e)),
            }
        };
        let said = std::fs::read(&complaints)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        // HDR (HLG or PQ) would be shown washed out, and a wrong picture is
        // worse than none.
        // Only the input's stream line counts: the output line repeats the
        // tags, so it must not be what decides.
        if said
            .lines()
            .take_while(|l| !l.starts_with("Stream mapping:") && !l.starts_with("Output #"))
            .any(|l| l.contains("Video:") && (l.contains("arib-std-b67") || l.contains("smpte2084")))
        {
            return Err(ThumbError::Decode(format!(
                "{}: HDR video (HLG or PQ) is not shown",
                self.name()
            )));
        }
        if !status.success() {
            let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
            return Err(fail("failed", &format!("{status}: {last}")));
        }
        Ok(())
    }

    /// The frame of the video in `reader` chosen by [`frame_time_ms`],
    /// upright, as RGB with no colour profile.
    pub(crate) fn frame<S: Source>(&self, mut reader: S, duration_ms: Option<u64>) -> Result<Picture, ThumbError> {
        let fail = |what: &str, e: &dyn std::fmt::Display| ThumbError::Decode(format!("{}: {what}: {e}", self.name()));
        let size = reader
            .seek(SeekFrom::End(0))
            .map_err(|e| fail("cannot measure the video", &e))?;
        let in_place = cfg!(unix) && reader.opened().is_some();
        if size > MAX_INPUT && !in_place {
            return Err(ThumbError::Decode(format!("{}: the video is larger than 4 GiB", self.name())));
        }
        // Removed with everything in it when this function returns, however
        // it returns.
        let dir = crate::scratch::scratch("fotela-video-").map_err(|e| fail("no temporary directory", &e))?;
        if !in_place {
            reader
                .seek(SeekFrom::Start(0))
                .and_then(|_| crate::scratch::hand_over(&mut reader, &dir.path().join(COPY)))
                .map_err(|e| fail("cannot write the temporary copy", &e))?;
        }
        let original = reader.opened().filter(|_| in_place);
        let output = dir.path().join("frame.ppm");
        let empty = || std::fs::metadata(&output).map(|m| m.len() == 0).unwrap_or(true);
        let at = frame_time_ms(duration_ms);
        self.run(original, dir.path(), at)?;
        if empty() && at != 0 {
            // A moment past the last frame gives nothing; the start always has one.
            let _ = std::fs::remove_file(&output);
            self.run(original, dir.path(), 0)?;
        }
        if empty() {
            return Err(ThumbError::Decode(format!("{}: no picture came out", self.name())));
        }
        let file = std::fs::File::open(&output).map_err(|e| fail("wrote no picture", &e))?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(crate::thumb::MAX_DECODE_BYTES);
        limits.max_image_width = Some(crate::thumb::MAX_DIMENSION);
        limits.max_image_height = Some(crate::thumb::MAX_DIMENSION);
        let mut picture = crate::thumb::decode_picture(BufReader::new(file), ImageFormat::Pnm, limits)
            .map_err(|e| fail("wrote something unreadable", &e))?;
        picture.profile = None;
        Ok(picture)
    }

    /// Whether this decoder takes the frame at 1 s of [`KNOWN_CLIP`] at the
    /// right size with every quarter the right colour, from a copy and, where
    /// originals are read in place, from an open file.
    pub fn works(&self) -> Result<(), String> {
        self.gets_right(std::io::Cursor::new(KNOWN_CLIP))?;
        if cfg!(unix) {
            let clip = known_clip_in_a_file().map_err(|e| format!("{}: cannot write the test clip: {e}", self.name()))?;
            let opened = clip.try_clone().map_err(|e| e.to_string())?;
            self.gets_right(crate::InPlace::new(clip, None).with_opened(Some(opened)))
                .map_err(|e| format!("reading an open file: {e}"))?;
        }
        Ok(())
    }

    fn gets_right<S: Source>(&self, known_clip: S) -> Result<(), String> {
        let picture = self
            .frame(known_clip, Some(KNOWN_CLIP_DURATION_MS))
            .map_err(|e| e.to_string())?;
        let picture = picture.image;
        let size = (picture.width(), picture.height());
        if size != KNOWN_CLIP_SIZE {
            return Err(format!(
                "{} takes a frame of {} x {} from a test clip that is {} x {} upright",
                self.name(),
                size.0,
                size.1,
                KNOWN_CLIP_SIZE.0,
                KNOWN_CLIP_SIZE.1
            ));
        }
        let rgb = picture.into_rgb8();
        for ((x, y), want) in KNOWN_CLIP_QUARTERS {
            let Rgb(got) = *rgb.get_pixel(x, y);
            let close = got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= KNOWN_CLIP_TOLERANCE);
            if !close {
                return Err(format!(
                    "{} puts the wrong colour at ({x}, {y}) of the test clip's frame: {got:?}, not {want:?}",
                    self.name()
                ));
            }
        }
        Ok(())
    }
}

/// Without a name: it is gone when it is closed.
fn known_clip_in_a_file() -> std::io::Result<File> {
    let dir = crate::scratch::scratch("fotela-video-")?;
    let path = dir.path().join("clip");
    std::fs::write(&path, KNOWN_CLIP)?;
    File::open(path)
}

/// Where to look, in order: when `set` (the value of FOTELA_VIDEO_DIR) is
/// non-empty, only `in_folder(set)`, whether or not the file exists, so a test
/// can arrange "no decoder" whatever is installed. Otherwise the folder
/// `fotela-video` next to the executable if it holds one, then `PATH`.
pub fn candidates(set: Option<&OsStr>, exe: Option<&Path>) -> Vec<VideoDecoder> {
    if let Some(dir) = set.filter(|d| !d.is_empty()) {
        return vec![VideoDecoder::in_folder(Path::new(dir))];
    }
    let mut out = Vec::new();
    if let Some(beside) = exe.and_then(|exe| Some(exe.parent()?.join(BUNDLE_DIR)))
        && beside.join(executable("ffmpeg")).is_file()
    {
        out.push(VideoDecoder::in_folder(&beside));
    }
    out.push(VideoDecoder::on_path());
    out
}

/// The moment to take: 1000 ms; for a video shorter than 2000 ms, half its
/// length; 0 when the length is unknown.
pub fn frame_time_ms(duration_ms: Option<u64>) -> u64 {
    match duration_ms {
        None => 0,
        Some(d) if d < 2000 => d / 2,
        Some(_) => 1000,
    }
}

/// The decoder this process uses: the first candidate that
/// [`works`](VideoDecoder::works). Found once, on first use.
pub fn video_decoder() -> Option<&'static VideoDecoder> {
    static CHOSEN: OnceLock<Option<VideoDecoder>> = OnceLock::new();
    CHOSEN
        .get_or_init(|| {
            candidates(std::env::var_os(DIR_ENV).as_deref(), crate::running_exe().as_deref())
                .into_iter()
                .find(|c| c.works().is_ok())
        })
        .as_ref()
}

/// Take a frame with the process's decoder.
pub(crate) fn frame<S: Source>(reader: S, duration_ms: Option<u64>) -> Result<Picture, ThumbError> {
    let decoder = video_decoder().ok_or_else(|| ThumbError::Unsupported("video (no working decoder found)".into()))?;
    decoder.frame(reader, duration_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{
        CLIP_CODECS, CLIP_GREY, CLIP_HLG, CLIP_ONE_SECOND, CLIP_ORANGE, CLIP_QUARTERS, CLIP_QUARTERS_SIDEWAYS, CLIP_TOLERANCE,
    };
    use std::io::{Cursor, Read, Seek};

    /// What the environment is expected to have, e.g.
    /// `FOTELA_TEST_VIDEO="included=works,ffmpeg=refused"` (`included` is the
    /// decoder that came with fotela, `ffmpeg` the one on `PATH`). Without it
    /// the tests only report what they found.
    fn label(d: &VideoDecoder) -> String {
        if d.is_bundled() { "included".to_owned() } else { d.name() }
    }

    fn expectation(program: &str) -> Option<bool> {
        let spec = std::env::var("FOTELA_TEST_VIDEO").ok()?;
        spec.split(',').find_map(|pair| {
            let (name, state) = pair.split_once('=')?;
            (name == program).then(|| match state {
                "works" => true,
                "refused" => false,
                other => panic!("FOTELA_TEST_VIDEO: {other:?} is neither works nor refused"),
            })
        })
    }

    fn all_candidates() -> Vec<VideoDecoder> {
        candidates(std::env::var_os(DIR_ENV).as_deref(), crate::running_exe().as_deref())
    }

    /// Every candidate that gets the known clip right. Panics when the
    /// environment was said to have a decoder and none works, so that no test
    /// of a real decoder passes vacuously then.
    fn working() -> Vec<VideoDecoder> {
        let mut found = Vec::new();
        for candidate in all_candidates() {
            let verdict = candidate.works();
            eprintln!(
                "{}: {}",
                candidate.describe(),
                match &verdict {
                    Ok(()) => "works".to_owned(),
                    Err(why) => format!("not used ({why})"),
                }
            );
            if verdict.is_ok() {
                found.push(candidate);
            }
        }
        if found.is_empty()
            && let Ok(spec) = std::env::var("FOTELA_TEST_VIDEO")
        {
            assert!(
                !spec.split(',').any(|pair| pair.ends_with("=works")),
                "FOTELA_TEST_VIDEO={spec} but no video decoder works"
            );
        }
        found
    }

    fn quarters(picture: &Picture) -> [[u8; 3]; 4] {
        let rgb = picture.image.to_rgb8();
        let (w, h) = (rgb.width(), rgb.height());
        let at = |x: u32, y: u32| rgb.get_pixel(x, y).0;
        [
            at(w / 4, h / 4),
            at(3 * w / 4, h / 4),
            at(w / 4, 3 * h / 4),
            at(3 * w / 4, 3 * h / 4),
        ]
    }

    fn close(got: [[u8; 3]; 4], want: [[u8; 3]; 4]) -> bool {
        got.iter()
            .zip(want)
            .all(|(g, w)| g.iter().zip(w).all(|(g, w)| g.abs_diff(w) <= CLIP_TOLERANCE))
    }

    #[cfg(unix)]
    fn ppm(width: u32, height: u32, colour_at: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_fn(width, height, |x, y| Rgb(colour_at(x, y)));
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut out, ImageFormat::Pnm)
            .unwrap();
        out.into_inner()
    }

    #[cfg(unix)]
    fn quarter_colours(width: u32, height: u32) -> impl Fn(u32, u32) -> [u8; 3] {
        move |x, y| CLIP_QUARTERS[(usize::from(y >= height / 2)) * 2 + usize::from(x >= width / 2)]
    }

    /// A program that ignores its input and writes `frame` as its output.
    /// Returns the folder to keep alive and the decoder.
    #[cfg(unix)]
    fn stand_in(frame: &[u8]) -> (tempfile::TempDir, VideoDecoder) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame.ppm"), frame).unwrap();
        let script = dir.path().join("ffmpeg");
        std::fs::write(
            &script,
            "#!/bin/sh\nfor last; do :; done\ncat \"$(dirname \"$0\")/frame.ppm\" > \"${last#file:}\"\n",
        )
        .unwrap();
        make_executable(&script);
        let decoder = VideoDecoder::program(script, true);
        (dir, decoder)
    }

    #[cfg(unix)]
    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_decoder_is_used_only_if_it_gets_the_known_clip_right() {
        let mut found = Vec::new();
        let mut seen = Vec::new();
        for candidate in all_candidates() {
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
        if let Ok(spec) = std::env::var("FOTELA_TEST_VIDEO") {
            for name in spec.split(',').filter_map(|pair| pair.split_once('=').map(|(n, _)| n)) {
                assert!(
                    seen.iter().any(|s| s == name),
                    "{name} was expected but is not a candidate: {seen:?}"
                );
            }
        }
        assert_eq!(video_decoder(), found.first());
        if let Some(at) = found.iter().position(|d| d.is_bundled()) {
            assert_eq!(at, 0, "the included decoder is preferred");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_decoder_that_returns_the_first_frame_is_not_used() {
        let (_dir, decoder) = stand_in(&ppm(64, 96, |_, _| CLIP_GREY));
        assert!(decoder.works().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_decoder_that_ignores_rotation_is_not_used() {
        let (_dir, sideways) = stand_in(&ppm(96, 64, quarter_colours(96, 64)));
        assert!(sideways.works().is_err());
        let (_dir, upright) = stand_in(&ppm(64, 96, quarter_colours(64, 96)));
        assert_eq!(upright.works(), Ok(()));
    }

    #[test]
    fn no_decoder_means_no_video_thumbnails() {
        let empty = tempfile::tempdir().unwrap();
        let found = candidates(Some(empty.path().as_os_str()), None);
        assert_eq!(found.len(), 1);
        assert!(found[0].works().is_err());
        let missing = VideoDecoder::program("/nonexistent/ffmpeg".into(), true);
        assert!(matches!(
            missing.frame(Cursor::new(KNOWN_CLIP), Some(KNOWN_CLIP_DURATION_MS)),
            Err(ThumbError::Decode(_))
        ));
    }

    #[test]
    fn a_set_folder_without_a_decoder_is_not_rescued_by_an_installed_one() {
        let empty = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            candidates(Some(empty.path().as_os_str()), Some(&exe)),
            [VideoDecoder::in_folder(empty.path())]
        );
        let elsewhere = empty.path().join("fotela");
        assert_eq!(candidates(None, Some(&elsewhere)), [VideoDecoder::on_path()]);
        assert_eq!(candidates(Some(OsStr::new("")), None), [VideoDecoder::on_path()]);
    }

    #[test]
    fn the_moment_is_one_second_or_half_a_short_clip_or_the_start() {
        for (duration, want) in [
            (None, 0),
            (Some(0), 0),
            (Some(1000), 500),
            (Some(1999), 999),
            (Some(2000), 1000),
            (Some(3_600_000), 1000),
        ] {
            assert_eq!(frame_time_ms(duration), want, "{duration:?}");
        }
    }

    #[test]
    fn a_moment_past_the_end_gives_the_first_frame() {
        // An index that records a wrong length makes ffmpeg seek past the
        // last frame: it exits with success and writes nothing, and the start
        // is taken instead. The one-second clip is grey at its start and
        // orange in its middle.
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let picture = decoder
                .frame(Cursor::new(CLIP_ONE_SECOND.bytes), Some(60_000))
                .unwrap_or_else(|e| panic!("{}: {e}", decoder.describe()));
            let got = quarters(&picture);
            assert!(close(got, [CLIP_GREY; 4]), "{}: {got:?}", decoder.describe());
        }
    }

    #[test]
    fn the_frame_is_the_one_shown_at_one_second() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let picture = decoder
                .frame(Cursor::new(CLIP_QUARTERS_SIDEWAYS.bytes), CLIP_QUARTERS_SIDEWAYS.duration_ms)
                .unwrap();
            let got = quarters(&picture);
            assert!(close(got, CLIP_QUARTERS), "{}: {got:?}", decoder.describe());
            assert!(!close(got, [CLIP_GREY; 4]));
        }
    }

    #[test]
    fn a_video_stored_sideways_gives_an_upright_frame() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let picture = decoder
                .frame(Cursor::new(CLIP_QUARTERS_SIDEWAYS.bytes), CLIP_QUARTERS_SIDEWAYS.duration_ms)
                .unwrap();
            assert_eq!(
                (picture.image.width(), picture.image.height()),
                (64, 96),
                "{}",
                decoder.describe()
            );
            assert_eq!(picture.profile, None);
        }
    }

    #[test]
    fn a_clip_shorter_than_two_seconds_gives_the_frame_at_half_its_length() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let picture = decoder.frame(Cursor::new(CLIP_ONE_SECOND.bytes), Some(1000)).unwrap();
            let got = quarters(&picture);
            assert!(close(got, [CLIP_ORANGE; 4]), "{}: {got:?}", decoder.describe());
        }
    }

    #[test]
    fn the_same_video_gives_the_same_pixels_twice() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let take = || {
                decoder
                    .frame(Cursor::new(CLIP_QUARTERS_SIDEWAYS.bytes), CLIP_QUARTERS_SIDEWAYS.duration_ms)
                    .unwrap()
            };
            assert_eq!(take().image.as_bytes(), take().image.as_bytes());
        }
    }

    #[test]
    fn a_decoder_is_never_given_anything_but_a_local_file() {
        let decoder = VideoDecoder::on_path();
        let args: Vec<String> = decoder
            .arguments(Path::new("/x/in.video"), Path::new("/x/frame.ppm"), 1000)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let at = |name: &str| args.iter().position(|a| a == name).unwrap();
        assert_eq!(args[at("-protocol_whitelist") + 1], "file");
        assert!(at("-protocol_whitelist") < at("-i"));
        assert_eq!(args[at("-i") + 1], "file:/x/in.video");
        assert_eq!(args.last().unwrap(), "file:/x/frame.ppm");
        assert!(args.iter().any(|a| a == "-nostdin"));
        assert_eq!(args[at("-ss") + 1], "1.000");
        assert!(at("-ss") < at("-i"));
        for arg in &args {
            for bad in ["http", "tcp", "udp", "rtmp", "://"] {
                assert!(!arg.contains(bad), "{arg}");
            }
        }
        let seconds = |ms| {
            let args = decoder.arguments(Path::new("/x/in.video"), Path::new("/x/frame.ppm"), ms);
            args[args.iter().position(|a| a == "-ss").unwrap() + 1].clone()
        };
        assert_eq!(seconds(500), "0.500");
        assert_eq!(seconds(0), "0.000");
    }

    #[cfg(unix)]
    #[test]
    fn a_decoder_that_does_not_finish_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("ffmpeg");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        make_executable(&script);
        let decoder = VideoDecoder::program(script, true).with_timeout(Duration::from_secs(1));
        let started = Instant::now();
        let result = decoder.frame(Cursor::new(KNOWN_CLIP), Some(KNOWN_CLIP_DURATION_MS));
        assert!(
            matches!(result, Err(ThumbError::Decode(_))),
            "{:?}",
            result.as_ref().map(|p| (p.image.width(), p.image.height()))
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn an_hlg_video_gets_no_thumbnail() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            // A picture here means ffmpeg's wording changed and HDR slips through.
            match decoder.frame(Cursor::new(CLIP_HLG.bytes), CLIP_HLG.duration_ms) {
                Err(ThumbError::Decode(msg)) => assert!(msg.contains("HDR"), "{}: {msg}", decoder.describe()),
                other => panic!(
                    "{}: HDR video was not refused: {:?}",
                    decoder.describe(),
                    other.map(|p| (p.image.width(), p.image.height()))
                ),
            }
        }
    }

    #[test]
    fn an_ordinary_video_is_not_mistaken_for_hdr() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            for clip in [CLIP_QUARTERS_SIDEWAYS].into_iter().chain(CLIP_CODECS) {
                if let Err(e) = decoder.frame(Cursor::new(clip.bytes), clip.duration_ms) {
                    assert!(!e.to_string().contains("HDR"), "{} {}: {e}", decoder.describe(), clip.name);
                }
            }
        }
    }

    #[test]
    fn a_truncated_video_is_a_decode_error() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        let bytes = CLIP_QUARTERS_SIDEWAYS.bytes;
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            for input in [bytes[..bytes.len() / 2].to_vec(), vec![0u8; 16]] {
                let result = decoder.frame(Cursor::new(input), CLIP_QUARTERS_SIDEWAYS.duration_ms);
                assert!(
                    matches!(result, Err(ThumbError::Decode(_))),
                    "{}: {:?}",
                    decoder.describe(),
                    result.map(|p| (p.image.width(), p.image.height()))
                );
            }
        }
    }

    #[test]
    fn each_codec_the_bundle_is_built_for_gives_a_frame() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        let all_expected = expectation("included") == Some(true);
        for decoder in decoders {
            for clip in [CLIP_QUARTERS_SIDEWAYS].into_iter().chain(CLIP_CODECS) {
                match decoder.frame(Cursor::new(clip.bytes), clip.duration_ms) {
                    Ok(picture) => {
                        eprintln!("{} {}: decoded", decoder.describe(), clip.codec);
                        assert_eq!(
                            (picture.image.width(), picture.image.height()),
                            clip.upright,
                            "{} {}",
                            decoder.describe(),
                            clip.codec
                        );
                        let want = if frame_time_ms(clip.duration_ms) >= 500 {
                            CLIP_QUARTERS
                        } else {
                            [CLIP_GREY; 4]
                        };
                        let got = quarters(&picture);
                        assert!(close(got, want), "{} {}: {got:?}", decoder.describe(), clip.codec);
                    }
                    Err(e) => {
                        eprintln!("{} {}: {e}", decoder.describe(), clip.codec);
                        assert!(
                            !(decoder.is_bundled() && all_expected),
                            "{} cannot decode {}: {e}",
                            decoder.describe(),
                            clip.codec
                        );
                    }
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
                .filter(|e| e.file_name().to_string_lossy().starts_with("fotela-video-"))
                .count()
        };
        for candidate in all_candidates() {
            let _ = candidate.frame(Cursor::new(KNOWN_CLIP), Some(KNOWN_CLIP_DURATION_MS));
            let _ = candidate.frame(Cursor::new(b"junk".to_vec()), None);
        }
        // Other tests of this process make such directories at the same time,
        // so wait for them rather than compare before and after.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut left = leftovers();
        while left > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            left = leftovers();
        }
        assert_eq!(left, 0);
    }

    /// `bytes` in a file, opened, beside a reader that has nothing: a picture
    /// can only have come from the open file.
    #[cfg(unix)]
    fn opened(bytes: &[u8]) -> crate::InPlace<Cursor<Vec<u8>>> {
        use std::io::Write;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        crate::InPlace::new(Cursor::new(Vec::new()), None).with_opened(Some(file))
    }

    #[cfg(unix)]
    #[test]
    fn a_video_read_in_place_gives_the_same_pixels_as_a_copy() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        // The last one is said to be longer than it is, so the decoder runs twice.
        let wrong_length = (CLIP_ONE_SECOND.name, CLIP_ONE_SECOND.bytes, Some(60_000));
        let clips = [CLIP_QUARTERS_SIDEWAYS, CLIP_ONE_SECOND].into_iter().chain(CLIP_CODECS);
        let clips: Vec<_> = clips
            .map(|c| (c.name, c.bytes, c.duration_ms))
            .chain([wrong_length])
            .collect();
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            for (name, bytes, duration_ms) in &clips {
                let copied = decoder.frame(Cursor::new(*bytes), *duration_ms).unwrap();
                let in_place = decoder
                    .frame(opened(bytes), *duration_ms)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(copied.image == in_place.image, "{name}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_video_of_more_than_four_gib_gives_a_picture_when_it_is_read_in_place() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        // A box nobody reads, of 5 GiB, which is a hole in the file.
        let room: u64 = 5 << 30;
        let mut bytes = CLIP_QUARTERS_SIDEWAYS.bytes.to_vec();
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"free");
        bytes.extend(room.to_be_bytes());
        let whole = CLIP_QUARTERS_SIDEWAYS.bytes.len() as u64 + room;
        assert!(whole > MAX_INPUT);
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let video = opened(&bytes);
            video.opened().unwrap().set_len(whole).unwrap();
            let picture = decoder.frame(video, CLIP_QUARTERS_SIDEWAYS.duration_ms).unwrap();
            assert!(close(quarters(&picture), CLIP_QUARTERS), "{}", decoder.describe());
        }
    }

    /// The stand-in writes down what is in the folder it was given.
    #[cfg(unix)]
    #[test]
    fn nothing_of_a_video_read_in_place_is_written_out() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("ffmpeg");
        let seen = dir.path().join("seen");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor last; do :; done\nls \"$(dirname \"${{last#file:}}\")\" > '{}'\n",
                seen.display()
            ),
        )
        .unwrap();
        make_executable(&script);
        let decoder = VideoDecoder::program(script, true);
        let files = |r: Result<Picture, ThumbError>| {
            assert!(r.is_err());
            std::fs::read_to_string(&seen).unwrap()
        };
        assert_eq!(files(decoder.frame(opened(KNOWN_CLIP), Some(3000))), "stderr.txt\n");
        assert_eq!(
            files(decoder.frame(Cursor::new(KNOWN_CLIP), Some(3000))),
            "in.video\nstderr.txt\n"
        );
    }

    #[test]
    fn a_video_larger_than_four_gib_is_not_copied() {
        struct Huge;
        impl Read for Huge {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Ok(0)
            }
        }
        impl Seek for Huge {
            fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
                Ok(if from == SeekFrom::End(0) { MAX_INPUT + 1 } else { 0 })
            }
        }
        let decoder = VideoDecoder::program("/nonexistent/ffmpeg".into(), true);
        let why = |opened: Option<File>| match decoder.frame(crate::InPlace::new(Huge, None).with_opened(opened), Some(1000)) {
            Err(ThumbError::Decode(msg)) => msg,
            other => panic!("{:?}", other.map(|_| ())),
        };
        assert!(why(None).contains("4 GiB"), "{}", why(None));
        // Read in place, no size is too large.
        if cfg!(unix) {
            let msg = why(Some(tempfile::tempfile().unwrap()));
            assert!(msg.contains("cannot be started"), "{msg}");
        }
    }
}
