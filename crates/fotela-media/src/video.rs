//! One frame of a video through an external ffmpeg.
//!
//! Like HEIC, video is decoded by a separate program, never by code linked
//! into this one: ffmpeg is only ever run as a child process and told to read
//! nothing but what it is given ([`Input`]): the opened original as its
//! standard input, or, where there is no such file, the parts of it that one
//! picture needs, or the video from its beginning. A whole video is never
//! copied. A release carries its own ffmpeg in a folder named `fotela-video` next to the
//! executable; what is on `PATH` is only a fallback.
//!
//! A decoder is used only after it has taken the right frame of a known clip
//! ([`video_decoder`]): upright, at the right moment, in the right colours.
//! A thumbnail is either right or absent, so HDR video (whose colours would
//! come out washed out) and anything doubtful is an error, never a picture.

use crate::ThumbError;
use crate::isobmff::{self, Needed};
use crate::source::Source;
use crate::thumb::Picture;
use image::{ImageFormat, Limits, Rgb};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{BufReader, ErrorKind, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Names a folder holding the decoder (for packagers and tests). When set
/// and not empty, it is the only place looked in.
pub const DIR_ENV: &str = "FOTELA_VIDEO_DIR";
/// The folder a release keeps its own decoder in, next to the executable.
pub const BUNDLE_DIR: &str = "fotela-video";
/// For a decoder that hangs, not for a slow file.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// The clip a decoder must get right before it is used. See assets/README.md.
pub const KNOWN_CLIP: &[u8] = include_bytes!("../assets/quarters-sideways.mov");
/// The same with its index in front, so that it can be read from its beginning.
pub const KNOWN_CLIP_FRONT: &[u8] = include_bytes!("../assets/quarters-sideways-front.mov");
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

/// What ffmpeg reads.
pub enum Input<'a> {
    /// An open file as its standard input, in which it can move about.
    Opened(&'a File),
    /// A file with the parts of the video that the picture needs and holes
    /// between them.
    Parts(&'a Path),
    /// The video from its beginning, through a pipe, until it has the picture.
    FromTheStart(&'a mut dyn Source),
}

/// Why there is no picture.
enum Missed {
    /// Another way of reading the video may give one.
    ThisWay(ThumbError),
    /// None will.
    Any(ThumbError),
}

impl From<Missed> for ThumbError {
    fn from(missed: Missed) -> Self {
        let (Missed::ThisWay(e) | Missed::Any(e)) = missed;
        e
    }
}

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
    /// `output`. Nothing but `input` is readable; rotation is applied by ffmpeg
    /// by default. `-ss` before `-i` makes it decode up to the exact moment
    /// rather than stop at the nearest keyframe. In a pipe it cannot move
    /// about: there `-ss` comes after, and it decodes from the start.
    pub fn arguments(&self, input: &Input, output: &Path, at_ms: u64) -> Vec<OsString> {
        let at = format!("{}.{:03}", at_ms / 1000, at_ms % 1000);
        let mut args: Vec<OsString> = Vec::new();
        let mut add = |more: &[&str]| args.extend(more.iter().map(OsString::from));
        add(&["-hide_banner", "-nostdin", "-nostats", "-loglevel", "info", "-y"]);
        match input {
            // `pipe:` cannot seek, even in a file. `fd:` can, but is not in the
            // ffmpeg that comes with fotela; on Windows none does, and there is
            // no `/dev/fd`.
            Input::Opened(_) if cfg!(windows) => add(&["-protocol_whitelist", "fd", "-ss", &at, "-i", "fd:"]),
            Input::Opened(_) => add(&["-protocol_whitelist", "file", "-ss", &at, "-i", "file:/dev/fd/0"]),
            Input::FromTheStart(_) => add(&["-protocol_whitelist", "pipe", "-i", "pipe:0", "-ss", &at]),
            Input::Parts(file) => {
                // Without the first three it makes a wrong picture of what is
                // missing, and says that all is well. With `-ss` in front it
                // would begin at the last key frame, where an iPhone's video
                // has pictures that need what came before: they would count as
                // missing. The parts begin where the video does.
                add(&["-xerror", "-err_detect", "explode", "-protocol_whitelist", "file", "-i"]);
                args.push(local(file));
                args.extend(["-ss", &at].map(OsString::from));
            }
        }
        let mut add = |more: &[&str]| args.extend(more.iter().map(OsString::from));
        add(&["-map", "0:v:0", "-an", "-sn", "-dn", "-frames:v", "1"]);
        add(&["-pix_fmt", "rgb24", "-c:v", "ppm", "-f", "image2pipe"]);
        args.push(local(output));
        args
    }

    fn failed(&self, what: &str, e: &dyn std::fmt::Display) -> ThumbError {
        ThumbError::Decode(format!("{}: {what}: {e}", self.name()))
    }

    /// Run the decoder once at `at_ms`, leaving what it wrote in `dir`.
    fn run(&self, input: &mut Input, dir: &Path, at_ms: u64) -> Result<(), Missed> {
        let any = |what: &str, e: &dyn std::fmt::Display| Missed::Any(self.failed(what, e));
        let args = self.arguments(input, &dir.join(PICTURE), at_ms);
        let stdin = match input {
            Input::Parts(_) => Stdio::null(),
            Input::FromTheStart(_) => Stdio::piped(),
            Input::Opened(file) => {
                // Where `/dev/fd/0` is this very file and not a new opening
                // of it (macOS), it goes on from where the last reader was.
                let from_the_start = || {
                    let mut file = file.try_clone()?;
                    file.rewind()?;
                    Ok::<_, std::io::Error>(file)
                };
                Stdio::from(from_the_start().map_err(|e| any("cannot read the video", &e))?)
            }
        };
        let complaints = dir.join("stderr.txt");
        // What the decoder has to say goes to a file: a pipe nobody reads
        // would stall it once full.
        let stderr = File::create(&complaints).map_err(|e| any("cannot write its log", &e))?;
        let mut child = Command::new(&self.program)
            .args(args)
            .stdin(stdin)
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()
            .map_err(|e| any("cannot be started", &e))?;
        let pipe = child.stdin.take();
        let (status, sent) = std::thread::scope(|threads| {
            let ended = threads.spawn(|| self.wait_for(child));
            // It ends when the decoder has what it wants or is killed.
            let sent = match (input, pipe) {
                (Input::FromTheStart(video), Some(pipe)) => send(*video, pipe),
                _ => Ok(()),
            };
            (ended.join().expect("waiting for the decoder does not panic"), sent)
        });
        let status = status.map_err(Missed::Any)?;
        // A video that breaks off gives a damaged picture, not none.
        sent.map_err(|e| any("cannot read the video", &e))?;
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
            return Err(Missed::Any(ThumbError::Decode(format!(
                "{}: HDR video (HLG or PQ) is not shown",
                self.name()
            ))));
        }
        if !status.success() {
            let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
            return Err(Missed::ThisWay(self.failed("failed", &format!("{status}: {last}"))));
        }
        Ok(())
    }

    /// Kills it when it has not ended after the timeout.
    fn wait_for(&self, mut child: Child) -> Result<ExitStatus, ThumbError> {
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) if started.elapsed() > self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(self.failed("gave up", &format!("no result after {} s", self.timeout.as_secs())));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                Err(e) => return Err(self.failed("cannot be waited for", &e)),
            }
        }
    }

    /// The frame of the video in `reader` chosen by [`frame_time_ms`],
    /// upright, as RGB with no colour profile.
    pub(crate) fn frame<S: Source>(&self, mut reader: S, duration_ms: Option<u64>) -> Result<Picture, ThumbError> {
        // Removed with everything in it when this function returns, however
        // it returns.
        let dir = crate::scratch::scratch("fotela-video-").map_err(|e| self.failed("no temporary directory", &e))?;
        let (dir, at) = (dir.path(), frame_time_ms(duration_ms));
        if let Some(file) = reader.opened() {
            return Ok(self.take(Input::Opened(file), dir, at)?);
        }
        match isobmff::needed(&mut reader, at) {
            Needed::FromTheStart => Ok(self.take(Input::FromTheStart(&mut reader), dir, at)?),
            Needed::Unknown => Err(self.failed("cannot read the video", &"its index is damaged or of an unknown kind")),
            Needed::Parts { parts, index_first } => match self.take_parts(&mut reader, &parts, dir, at) {
                Err(Missed::ThisWay(_)) if index_first => Ok(self.take(Input::FromTheStart(&mut reader), dir, at)?),
                other => Ok(other?),
            },
        }
    }

    fn take_parts<S: Source>(&self, reader: &mut S, parts: &[(u64, u64)], dir: &Path, at: u64) -> Result<Picture, Missed> {
        let file = dir.join("in.video");
        let taken = crate::scratch::copy_parts(reader, parts, &file)
            .map_err(|e| Missed::ThisWay(self.failed("cannot write the parts of the video", &e)))
            .and_then(|()| self.take(Input::Parts(&file), dir, at));
        // It may be in memory, where the next try needs the room.
        let _ = std::fs::remove_file(file);
        taken
    }

    fn take(&self, mut input: Input, dir: &Path, at: u64) -> Result<Picture, Missed> {
        let output = dir.join(PICTURE);
        let empty = || std::fs::metadata(&output).map(|m| m.len() == 0).unwrap_or(true);
        // Left by a try that failed.
        let _ = std::fs::remove_file(&output);
        self.run(&mut input, dir, at)?;
        if empty() && at != 0 {
            // A moment past the last frame gives nothing; the start always has one.
            let _ = std::fs::remove_file(&output);
            self.run(&mut input, dir, 0)?;
        }
        if empty() {
            let none = ThumbError::Decode(format!("{}: no picture came out", self.name()));
            return Err(Missed::ThisWay(none));
        }
        let read = || {
            let file = File::open(&output).map_err(|e| self.failed("wrote no picture", &e))?;
            let mut limits = Limits::default();
            limits.max_alloc = Some(crate::thumb::MAX_DECODE_BYTES);
            limits.max_image_width = Some(crate::thumb::MAX_DIMENSION);
            limits.max_image_height = Some(crate::thumb::MAX_DIMENSION);
            crate::thumb::decode_picture(BufReader::new(file), ImageFormat::Pnm, limits)
                .map_err(|e| self.failed("wrote something unreadable", &e))
        };
        let mut picture = read().map_err(Missed::Any)?;
        picture.profile = None;
        Ok(picture)
    }

    /// Whether this decoder takes the frame at 1 s of [`KNOWN_CLIP`] at the
    /// right size with every quarter the right colour, in each of the ways a
    /// video is read.
    pub fn works(&self) -> Result<(), String> {
        let dir = crate::scratch::scratch("fotela-video-").map_err(|e| format!("no temporary directory: {e}"))?;
        let clip = dir.path().join("clip");
        let opened = std::fs::write(&clip, KNOWN_CLIP)
            .and_then(|()| File::open(&clip))
            .map_err(|e| format!("cannot write the test clip: {e}"))?;
        let at = frame_time_ms(Some(KNOWN_CLIP_DURATION_MS));
        let mut front = std::io::Cursor::new(KNOWN_CLIP_FRONT);
        for (way, input) in [
            ("in place", Input::Opened(&opened)),
            ("in parts", Input::Parts(&clip)),
            ("from its start", Input::FromTheStart(&mut front)),
        ] {
            self.take(input, dir.path(), at)
                .map_err(|e| ThumbError::from(e).to_string())
                .and_then(|picture| self.is_right(picture))
                .map_err(|e| format!("reading a video {way}: {e}"))?;
        }
        Ok(())
    }

    fn is_right(&self, picture: Picture) -> Result<(), String> {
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

/// The picture's name in the temporary folder.
const PICTURE: &str = "frame.ppm";

fn local(file: &Path) -> OsString {
    let mut name = OsString::from("file:");
    name.push(file);
    name
}

/// Sends `video` from its beginning for as long as somebody reads. An error is
/// one of reading the video.
fn send(video: &mut dyn Source, mut pipe: impl Write) -> std::io::Result<()> {
    video.seek(SeekFrom::Start(0))?;
    let mut buffer = vec![0; 1 << 16];
    loop {
        match video.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) if pipe.write_all(&buffer[..n]).is_err() => return Ok(()),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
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
        CLIP_CODECS, CLIP_FRAGMENTS, CLIP_GREY, CLIP_HLG, CLIP_LEADING, CLIP_ONE_SECOND, CLIP_ORANGE, CLIP_QUARTERS,
        CLIP_QUARTERS_SIDEWAYS, CLIP_TOLERANCE, CLIP_TRIMMED,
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
    fn a_decoder_may_read_nothing_but_what_it_is_given() {
        let decoder = VideoDecoder::on_path();
        let file = tempfile::tempfile().unwrap();
        let mut video = Cursor::new(KNOWN_CLIP);
        let (whitelist, opened) = match cfg!(windows) {
            true => ("fd", "fd:"),
            false => ("file", "file:/dev/fd/0"),
        };
        for (input, protocol, name, before) in [
            (Input::Opened(&file), whitelist, opened, true),
            (Input::Parts(Path::new("/x/in.video")), "file", "file:/x/in.video", false),
            (Input::FromTheStart(&mut video), "pipe", "pipe:0", false),
        ] {
            let args = |ms| -> Vec<String> {
                let args = decoder.arguments(&input, Path::new("/x/frame.ppm"), ms);
                args.into_iter().map(|a| a.into_string().unwrap()).collect()
            };
            let given = args(1000);
            let at = |name: &str| given.iter().position(|a| a == name).unwrap();
            assert_eq!(given[at("-protocol_whitelist") + 1], protocol);
            assert!(at("-protocol_whitelist") < at("-i"));
            assert_eq!(given[at("-i") + 1], name);
            assert_eq!(given.last().unwrap(), "file:/x/frame.ppm");
            assert!(given.iter().any(|a| a == "-nostdin"));
            assert_eq!(at("-ss") < at("-i"), before, "{name}");
            for (ms, seconds) in [(1000, "1.000"), (500, "0.500"), (0, "0.000")] {
                assert_eq!(args(ms)[at("-ss") + 1], seconds);
            }
        }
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
    fn opened(bytes: &[u8]) -> crate::InPlace<Cursor<Vec<u8>>> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        crate::InPlace::new(Cursor::new(Vec::new()), None).with_opened(Some(file))
    }

    /// Bytes with a gap of zeros in them, which says how much of it was read.
    struct Counted<'a> {
        bytes: &'a [u8],
        gap: std::ops::Range<u64>,
        at: u64,
        read: std::rc::Rc<std::cell::Cell<u64>>,
    }

    impl Read for Counted<'_> {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let whole = self.bytes.len() as u64 + (self.gap.end - self.gap.start);
            let n = (into.len() as u64).min(whole.saturating_sub(self.at)) as usize;
            for (byte, at) in into[..n].iter_mut().zip(self.at..) {
                *byte = match at {
                    at if at < self.gap.start => self.bytes[at as usize],
                    at if at < self.gap.end => 0,
                    at => self.bytes[(at - (self.gap.end - self.gap.start)) as usize],
                };
            }
            self.at += n as u64;
            self.read.set(self.read.get() + n as u64);
            Ok(n)
        }
    }

    impl Seek for Counted<'_> {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            let whole = self.bytes.len() as u64 + (self.gap.end - self.gap.start);
            self.at = match to {
                SeekFrom::Start(at) => at,
                SeekFrom::End(by) => whole.checked_add_signed(by).unwrap(),
                SeekFrom::Current(by) => self.at.checked_add_signed(by).unwrap(),
            };
            Ok(self.at)
        }
    }

    #[test]
    fn a_video_gives_the_same_pixels_in_whichever_way_it_is_read() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        let all = [
            CLIP_QUARTERS_SIDEWAYS,
            CLIP_ONE_SECOND,
            CLIP_TRIMMED,
            CLIP_FRAGMENTS,
            CLIP_LEADING,
        ];
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            for clip in all.into_iter().chain(CLIP_CODECS) {
                // The last one is past the end, so the decoder runs twice.
                for duration_ms in [clip.duration_ms, Some(3000), Some(1200), None, Some(60_000)] {
                    let taken =
                        |r: Result<Picture, ThumbError>| r.unwrap_or_else(|e| panic!("{} {duration_ms:?}: {e}", clip.name)).image;
                    let in_place = taken(decoder.frame(opened(clip.bytes), duration_ms));
                    let elsewhere = taken(decoder.frame(Cursor::new(clip.bytes), duration_ms));
                    assert!(in_place == elsewhere, "{} {duration_ms:?}", clip.name);
                }
            }
        }
    }

    /// ffmpeg conceals what is missing with a picture that looks nearly right, and reports success.
    #[test]
    fn a_picture_whose_data_is_missing_from_the_parts_is_never_a_wrong_one() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            for clip in [CLIP_TRIMMED, CLIP_QUARTERS_SIDEWAYS, CLIP_CODECS[0]] {
                let right = decoder.frame(opened(clip.bytes), clip.duration_ms).unwrap().image;
                let kind = |k: &[u8]| clip.bytes.windows(4).position(|w| w == k).unwrap();
                let pictures = kind(b"mdat") + 4..kind(b"moov") - 4;
                let mut refused = 0;
                for from in pictures.clone().step_by(pictures.len() / 40) {
                    let mut bytes = clip.bytes.to_vec();
                    let to = (from + 150).min(pictures.end);
                    bytes[from..to].fill(0);
                    match decoder.frame(Cursor::new(bytes), clip.duration_ms) {
                        Ok(picture) => assert!(picture.image == right, "{} without {from}..{to}", clip.name),
                        Err(_) => refused += 1,
                    }
                }
                assert!(refused > 0, "{}: nothing that was needed was taken out", clip.name);
            }
        }
    }

    /// What the parts can lack is whole pictures. (Of a damaged one an HEVC decoder does not always
    /// notice it, whatever its arguments; an encrypted original that is damaged is not read at all.)
    #[test]
    fn a_whole_picture_missing_from_the_parts_never_gives_a_wrong_one() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        let clip = CLIP_LEADING;
        let place = |k: &[u8]| clip.bytes.windows(4).position(|w| w == k).unwrap();
        let (mut at, end) = (place(b"mdat") + 4, place(b"moov") - 4);
        let mut pictures = Vec::new();
        while at < end {
            let length = u32::from_be_bytes(clip.bytes[at..at + 4].try_into().unwrap()) as usize;
            pictures.push(at..at + 4 + length);
            at += 4 + length;
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let right = decoder.frame(opened(clip.bytes), clip.duration_ms).unwrap().image;
            let mut refused = 0;
            for (n, picture) in pictures.iter().enumerate() {
                let mut bytes = clip.bytes.to_vec();
                bytes[picture.clone()].fill(0);
                match decoder.frame(Cursor::new(bytes), clip.duration_ms) {
                    Ok(picture) => assert!(picture.image == right, "without the {n}th"),
                    Err(_) => refused += 1,
                }
            }
            assert!(refused > 0 && refused < pictures.len(), "{refused} of {}", pictures.len());
        }
    }

    #[test]
    fn a_video_of_more_than_four_gib_gives_a_picture_and_is_hardly_read() {
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        // A box nobody reads, of 5 GiB, before the index.
        let clip = CLIP_QUARTERS_SIDEWAYS;
        let room: u64 = 5 << 30;
        let index = clip.bytes.windows(4).position(|w| w == b"moov").unwrap() - 4;
        let mut bytes = clip.bytes[..index].to_vec();
        bytes.extend(1u32.to_be_bytes());
        bytes.extend(b"free");
        bytes.extend((room + 16).to_be_bytes());
        let gap = bytes.len() as u64..bytes.len() as u64 + room;
        bytes.extend(&clip.bytes[index..]);
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let read = std::rc::Rc::default();
            let video = Counted {
                bytes: &bytes,
                gap: gap.clone(),
                at: 0,
                read: std::rc::Rc::clone(&read),
            };
            let picture = decoder.frame(BufReader::new(video), clip.duration_ms).unwrap();
            assert!(close(quarters(&picture), CLIP_QUARTERS), "{}", decoder.describe());
            assert!(read.get() < 1 << 20, "{} bytes were read", read.get());
            // On Windows the hole would be written.
            if cfg!(unix) {
                let mut video = opened(&bytes[..gap.start as usize]);
                let mut file = video.opened().unwrap();
                file.seek(SeekFrom::Start(gap.end)).unwrap();
                file.write_all(&clip.bytes[index..]).unwrap();
                let picture = decoder.frame(&mut video, clip.duration_ms).unwrap();
                assert!(close(quarters(&picture), CLIP_QUARTERS), "{}", decoder.describe());
            }
        }
    }

    #[test]
    fn a_video_that_cannot_be_read_to_the_end_of_what_is_needed_gives_no_picture() {
        /// Fails after `left` bytes.
        struct Breaks<R>(R, usize);
        impl<R: Read> Read for Breaks<R> {
            fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
                if self.1 == 0 {
                    return Err(std::io::Error::other("damaged"));
                }
                let most = into.len().min(self.1);
                let n = self.0.read(&mut into[..most])?;
                self.1 -= n;
                Ok(n)
            }
        }
        impl<R: Seek> Seek for Breaks<R> {
            fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
                self.0.seek(to)
            }
        }
        let decoders = working();
        if decoders.is_empty() {
            eprintln!("no working video decoder: NOT TESTED");
        }
        for decoder in decoders {
            eprintln!("tested with {}", decoder.describe());
            let bytes = CLIP_FRAGMENTS.bytes;
            let video = |left| BufReader::with_capacity(16, Breaks(Cursor::new(bytes), left));
            // Longer than it is as often as it takes to tell the format.
            assert!(decoder.frame(video(3 * bytes.len()), Some(5000)).is_ok());
            for left in (100..bytes.len() / 4).step_by(300) {
                match decoder.frame(video(left), Some(5000)) {
                    Err(ThumbError::Decode(_)) => {}
                    other => panic!("{left}: {:?}", other.map(|_| ())),
                }
            }
        }
    }

    /// The stand-in writes down what is in the folder it was given.
    #[cfg(unix)]
    #[test]
    fn nothing_of_a_video_is_written_out_but_the_parts_it_needs() {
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
        let webm = CLIP_CODECS.iter().find(|c| c.name.ends_with("webm")).unwrap();
        assert_eq!(files(decoder.frame(opened(KNOWN_CLIP), Some(3000))), "stderr.txt\n");
        assert_eq!(files(decoder.frame(Cursor::new(webm.bytes), Some(3000))), "stderr.txt\n");
        assert_eq!(
            files(decoder.frame(Cursor::new(KNOWN_CLIP), Some(3000))),
            "in.video\nstderr.txt\n"
        );
    }

    /// Nothing is remembered of a video without a picture, so each look at one would cost the most.
    #[cfg(unix)]
    #[test]
    fn a_refused_video_is_not_tried_in_another_way() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("ffmpeg");
        let count = dir.path().join("count");
        let decoder = VideoDecoder::program(script.clone(), true);
        for (says, tries) in [("Stream #0:0: Video: h264, arib-std-b67", 1), ("no idea", 2)] {
            std::fs::write(
                &script,
                format!("#!/bin/sh\necho >> '{}'\necho '{says}' >&2\nexit 1\n", count.display()),
            )
            .unwrap();
            make_executable(&script);
            let _ = std::fs::remove_file(&count);
            assert!(decoder.frame(Cursor::new(KNOWN_CLIP_FRONT), Some(3000)).is_err());
            assert_eq!(std::fs::read(&count).unwrap().len(), tries, "{says}");
        }
    }
}
