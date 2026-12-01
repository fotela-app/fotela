//! Camera RAW (DNG) through the `fotela-raw` helper program.
//!
//! DNG is developed by `fotela-raw`, a separate program that ships with
//! fotela. The RAW library it uses is LGPL, and LGPL code is never linked
//! into fotela (plan D16); a helper that crashes on a hostile file also
//! takes down only its own process.
//!
//! The helper is looked for only next to the executable (or in the folder
//! `FOTELA_RAW_DIR` names), never on `PATH`: users install nothing, and a
//! program that merely happens to carry the name is not trusted. It is used
//! only after it has developed [`KNOWN_DNG`] correctly ([`raw_helper`]). The
//! original goes in on its standard input and the picture comes back on its
//! standard output, so no copy of the original is written to disk.

use crate::ThumbError;
use crate::thumb::Picture;
use image::{ImageFormat, Limits, Rgb};
use std::ffi::{OsStr, OsString};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::Duration;

/// Names the folder to look for the helper in (for packagers and tests).
pub const HELPER_DIR_ENV: &str = "FOTELA_RAW_DIR";
/// A 16-megapixel phone DNG takes about a third of a second; the limit is
/// for a helper that hangs, not for a slow file.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// Larger files are refused before the helper is started.
pub const MAX_INPUT: u64 = 512 << 20;
/// How many helpers may run at once in this process. Developing a 16-megapixel
/// phone DNG peaks at about 750 MB (`rawler` works in 32-bit floats), so the
/// eight decodes `serve` allows would be about 6 GB; two are about 1.5 GB.
/// Callers beyond the limit wait.
pub const MAX_DEVELOPING: usize = 2;

/// Counts the helpers running in this process; see [`MAX_DEVELOPING`].
struct Gate {
    running: Mutex<usize>,
    freed: Condvar,
}

/// A place among the [`MAX_DEVELOPING`]; given back on drop, also on a panic
/// or an early return.
struct Place(&'static Gate);

impl Gate {
    fn enter(&'static self) -> Place {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        while *running >= MAX_DEVELOPING {
            running = self.freed.wait(running).unwrap_or_else(|e| e.into_inner());
        }
        *running += 1;
        Place(self)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut running = self.0.running.lock().unwrap_or_else(|e| e.into_inner());
        *running -= 1;
        self.0.freed.notify_one();
    }
}

static DEVELOPING: Gate = Gate {
    running: Mutex::new(0),
    freed: Condvar::new(),
};

/// The picture the helper has to develop correctly before it is used: what
/// [`crate::testkit::raw_dng`] builds from a default spec (see
/// `assets/README.md`). Synthetic, uncompressed, 136 x 96 sensor with a
/// default crop of 120 x 80, not turned.
pub const KNOWN_DNG: &[u8] = include_bytes!("../assets/quarters.dng");
/// The size of the developed picture: the default crop, not the sensor.
pub const KNOWN_DNG_SIZE: (u32, u32) = (120, 80);
/// A point in the middle of each quarter of the developed picture and the
/// colour expected there, as measured from `fotela-raw` (rawler 0.8.0 with fotela's tone, sRGB, 8 bits).
pub const KNOWN_DNG_QUARTERS: [((u32, u32), [u8; 3]); 4] = [
    ((30, 20), [62, 62, 242]),  // top left: blue
    ((90, 20), [242, 62, 62]),  // top right: red
    ((30, 60), [238, 238, 62]), // bottom left: yellow
    ((90, 60), [62, 229, 62]),  // bottom right: green
];
/// How far each channel may be from [`KNOWN_DNG_QUARTERS`]: developing is
/// not exact, and another version of the developer may round differently.
pub const KNOWN_DNG_TOLERANCE: u8 = 48;

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawHelper {
    program: PathBuf,
    args: Vec<OsString>,
    timeout: Duration,
}

impl RawHelper {
    /// The helper in `dir`: `dir/fotela-raw` (+ EXE_SUFFIX), run with the
    /// single argument `develop`, time limit [`TIMEOUT`]. Whether the file
    /// exists is not checked here; [`works`](RawHelper::works) says.
    pub fn in_folder(dir: &Path) -> RawHelper {
        RawHelper {
            program: dir.join(executable("fotela-raw")),
            args: vec!["develop".into()],
            timeout: TIMEOUT,
        }
    }

    pub fn with_timeout(self, timeout: Duration) -> RawHelper {
        RawHelper { timeout, ..self }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// For people: always `fotela-raw (included)`.
    pub fn describe(&self) -> String {
        "fotela-raw (included)".to_owned()
    }

    /// Run the helper on one file. It reads the file on standard input and
    /// writes a binary PPM, already cropped and not turned, on standard
    /// output.
    pub(crate) fn develop<R: Read + Seek>(&self, mut reader: R) -> Result<Picture, ThumbError> {
        let fail = |what: String| ThumbError::Decode(what);
        let len = reader
            .seek(SeekFrom::End(0))
            .map_err(|e| fail(format!("fotela-raw: cannot measure the file: {e}")))?;
        if len > MAX_INPUT {
            return Err(fail(format!("fotela-raw: the file is larger than {} MiB", MAX_INPUT >> 20)));
        }
        // Held until the helper has exited and its output is decoded: the
        // file read into memory below counts too.
        let _place = DEVELOPING.enter();
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|e| fail(format!("fotela-raw: cannot rewind the file: {e}")))?;
        let mut input = Vec::with_capacity(len as usize);
        reader
            .read_to_end(&mut input)
            .map_err(|e| fail(format!("fotela-raw: cannot read the file: {e}")))?;

        let mut child = Command::new(&self.program)
            .args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| fail(format!("fotela-raw cannot be started: {e}")))?;
        let stdin = child.stdin.take();
        let stderr = child.stderr.take();
        let stdout = child.stdout.take();
        let child = Arc::new(Mutex::new(child));
        let killed = Arc::new(AtomicBool::new(false));

        // A write error (the helper exited early) is not what decides the
        // outcome: the exit status and the output are.
        let writer = std::thread::spawn(move || {
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(&input);
            }
        });
        // Read as it comes, so that a chatty helper cannot block on a full pipe.
        let complaints = std::thread::spawn(move || {
            let mut said = Vec::new();
            if let Some(mut stderr) = stderr {
                let _ = stderr.read_to_end(&mut said);
            }
            said
        });
        let (stop, stopped) = mpsc::channel::<()>();
        let watchdog = {
            let child = Arc::clone(&child);
            let killed = Arc::clone(&killed);
            let timeout = self.timeout;
            std::thread::spawn(move || {
                if let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(timeout)
                    && let Ok(mut child) = child.lock()
                    // One that has already finished is not "given up on",
                    // however close to the limit it came.
                    && matches!(child.try_wait(), Ok(None))
                {
                    killed.store(true, Ordering::SeqCst);
                    let _ = child.kill();
                }
            })
        };

        let limit = crate::thumb::MAX_DECODE_BYTES + 64;
        let mut output = Vec::new();
        if let Some(stdout) = stdout {
            let _ = stdout.take(limit).read_to_end(&mut output);
        }
        if output.len() as u64 >= limit {
            // Nobody reads the rest, so a helper that is still writing would
            // never exit.
            if let Ok(mut child) = child.lock() {
                let _ = child.kill();
            }
        }

        // Wait for the exit with the watchdog still running: a helper that
        // closed its output but neither exits nor reads its input would
        // otherwise block the writer thread for ever. Polling (not `wait()`
        // under the lock) leaves the lock free for the watchdog's kill; the
        // pipes are all being drained, so the helper cannot be stuck on them.
        let status = loop {
            let polled = child
                .lock()
                .map_err(|_| fail("fotela-raw: internal error".into()))?
                .try_wait()
                .map_err(|e| fail(format!("fotela-raw cannot be waited for: {e}")))?;
            match polled {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        };
        drop(stop);
        let _ = watchdog.join();
        let _ = writer.join();
        let said = complaints.join().unwrap_or_default();

        if killed.load(Ordering::SeqCst) {
            return Err(fail(format!(
                "fotela-raw: gave up: no result after {} s",
                self.timeout.as_secs()
            )));
        }
        if !status.success() {
            let said = String::from_utf8_lossy(&said);
            let line = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
            return Err(fail(format!("fotela-raw failed ({status}): {line}")));
        }
        let mut limits = Limits::default();
        limits.max_alloc = Some(crate::thumb::MAX_DECODE_BYTES);
        limits.max_image_width = Some(crate::thumb::MAX_DIMENSION);
        limits.max_image_height = Some(crate::thumb::MAX_DIMENSION);
        let mut picture = crate::thumb::decode_picture(Cursor::new(output), ImageFormat::Pnm, limits)
            .map_err(|e| fail(format!("fotela-raw wrote something unreadable: {e}")))?;
        // A developed DNG is sRGB and untagged.
        picture.profile = None;
        Ok(picture)
    }

    /// Whether the helper is there and develops the known picture correctly:
    /// the right size, every quarter the right colour.
    pub fn works(&self) -> Result<(), String> {
        let picture = self.develop(Cursor::new(KNOWN_DNG)).map_err(|e| e.to_string())?.image;
        let size = (picture.width(), picture.height());
        if size != KNOWN_DNG_SIZE {
            return Err(format!(
                "fotela-raw develops a {} x {} test picture as {} x {}",
                KNOWN_DNG_SIZE.0, KNOWN_DNG_SIZE.1, size.0, size.1
            ));
        }
        let rgb = picture.into_rgb8();
        for ((x, y), want) in KNOWN_DNG_QUARTERS {
            let Rgb(got) = *rgb.get_pixel(x, y);
            if !got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= KNOWN_DNG_TOLERANCE) {
                return Err(format!(
                    "fotela-raw puts the wrong colour at ({x}, {y}) of the test picture: {got:?}, not {want:?}"
                ));
            }
        }
        Ok(())
    }
}

/// The folder the helper is looked for in. `set` is the value of
/// `FOTELA_RAW_DIR`, `exe` the current executable. A set, non-empty value is
/// the only folder (no fallback: pointing it at an empty folder is how "no
/// helper" is arranged). Otherwise the executable's folder.
pub fn helper_folder(set: Option<&OsStr>, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = set.filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let folder = exe?.parent()?;
    // Cargo's test programs live in `<profile>/deps/` or in
    // `<profile>/build/<package>/<hash>/out/`, while the helper is built in
    // the profile folder itself.
    let named = |p: &Path, name: &str| p.file_name().is_some_and(|n| n == name);
    if named(folder, "deps") {
        return folder.parent().map(Path::to_path_buf);
    }
    if named(folder, "out")
        && let Some(build) = folder.parent().and_then(Path::parent).and_then(Path::parent)
        && named(build, "build")
    {
        return build.parent().map(Path::to_path_buf);
    }
    Some(folder.to_path_buf())
}

/// The helper this process uses: the one in [`helper_folder`], if it
/// [`works`](RawHelper::works). Found once, on first use, which runs it.
pub fn raw_helper() -> Option<&'static RawHelper> {
    static CHOSEN: OnceLock<Option<RawHelper>> = OnceLock::new();
    CHOSEN
        .get_or_init(|| {
            let set = std::env::var_os(HELPER_DIR_ENV);
            let exe = std::env::current_exe().ok();
            let folder = helper_folder(set.as_deref(), exe.as_deref())?;
            Some(RawHelper::in_folder(&folder)).filter(|h| h.works().is_ok())
        })
        .as_ref()
}

/// Develop with the process's helper.
pub(crate) fn develop<R: Read + Seek>(reader: R) -> Result<Picture, ThumbError> {
    let helper = raw_helper().ok_or_else(|| ThumbError::Unsupported("image/x-adobe-dng (no working RAW helper)".into()))?;
    helper.develop(reader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{JpegSpec, raw_dng};
    use crate::{Stored, ThumbError, can_thumbnail, thumbnail};
    use image::ImageDecoder;
    #[cfg(unix)]
    use std::time::Instant;

    const DNG: &str = "image/x-adobe-dng";

    /// `FOTELA_TEST_RAW=works` says this environment has a working helper, so
    /// finding none is a failure and not a skip.
    fn expect_works() -> bool {
        match std::env::var("FOTELA_TEST_RAW") {
            Err(_) => false,
            Ok(v) if v == "works" => true,
            Ok(v) => panic!("FOTELA_TEST_RAW: {v:?} must be `works`"),
        }
    }

    /// The process's helper, or a note that nothing was tested (a failure
    /// when the environment promised one).
    fn helper_or_skip(what: &str) -> Option<&'static RawHelper> {
        let helper = raw_helper();
        if helper.is_none() {
            eprintln!("{what}: no RAW helper found: NOT TESTED");
            assert!(!expect_works(), "FOTELA_TEST_RAW=works but no working RAW helper was found");
        }
        helper
    }

    #[test]
    fn the_helper_this_process_uses_is_the_one_from_the_build_and_it_works() {
        let found = raw_helper();
        match found {
            Some(h) => eprintln!("{}: {}", h.describe(), h.program().display()),
            None => {
                let set = std::env::var_os(HELPER_DIR_ENV);
                let exe = std::env::current_exe().ok();
                let why = match helper_folder(set.as_deref(), exe.as_deref()) {
                    Some(folder) => RawHelper::in_folder(&folder)
                        .works()
                        .err()
                        .unwrap_or_else(|| "it works now".into()),
                    None => "no folder to look in".into(),
                };
                eprintln!("no RAW helper found: NOT TESTED ({why})");
                assert!(!expect_works(), "FOTELA_TEST_RAW=works but no working RAW helper: {why}");
            }
        }
        assert_eq!(can_thumbnail(DNG), found.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn cargo_test_programs_look_in_the_profile_folder_and_programs_beside_themselves() {
        let folder = |set: Option<&str>, exe: &str| helper_folder(set.map(OsStr::new), Some(Path::new(exe)));
        let debug = Some(PathBuf::from("/x/target/debug"));
        assert_eq!(
            folder(None, "/x/target/debug/build/fotela-media/abc123/out/fotela_media-abc123"),
            debug
        );
        assert_eq!(folder(None, "/x/target/debug/deps/fotela_media-abc123"), debug);
        assert_eq!(folder(None, "/opt/fotela/fotela"), Some(PathBuf::from("/opt/fotela")));
        assert_eq!(
            folder(Some("/elsewhere"), "/opt/fotela/fotela"),
            Some(PathBuf::from("/elsewhere"))
        );
        assert_eq!(
            folder(Some("/elsewhere"), "/x/target/debug/deps/t"),
            Some(PathBuf::from("/elsewhere"))
        );
        assert_eq!(folder(Some(""), "/opt/fotela/fotela"), Some(PathBuf::from("/opt/fotela")));
    }

    #[test]
    fn a_set_folder_without_a_helper_is_not_rescued_by_the_one_beside_the_executable() {
        let empty = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            helper_folder(Some(empty.path().as_os_str()), Some(&exe)),
            Some(empty.path().to_path_buf())
        );
        assert!(RawHelper::in_folder(empty.path()).works().is_err());
        eprintln!(
            "exercised with raw_helper() = {}",
            if raw_helper().is_some() { "Some" } else { "None" }
        );
    }

    #[test]
    fn a_missing_helper_means_no_raw_support() {
        let empty = tempfile::tempdir().unwrap();
        let helper = RawHelper::in_folder(empty.path());
        assert!(matches!(helper.develop(Cursor::new(KNOWN_DNG)), Err(ThumbError::Decode(_))));
        let why = helper.works().unwrap_err();
        assert!(why.contains("cannot be started"), "{why}");
    }

    #[cfg(unix)]
    fn stand_in(script: &str, timeout: Duration) -> RawHelper {
        RawHelper {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            timeout,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_returns_the_wrong_picture_is_not_used() {
        let scripts = [
            "cat >/dev/null; printf 'P6\n2 2\n255\n'; head -c 12 /dev/zero",
            "cat >/dev/null; printf 'P6\n120 80\n255\n'; head -c 28800 /dev/zero",
            "cat >/dev/null; printf 'not a picture'",
            "cat >/dev/null; echo 'cannot develop this' >&2; exit 1",
        ];
        for script in scripts {
            let helper = stand_in(script, Duration::from_secs(30));
            let why = helper.works().expect_err(script);
            eprintln!("{script}: {why}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_does_not_finish_is_killed() {
        let helper = stand_in("exec sleep 30", Duration::from_secs(1));
        let started = Instant::now();
        let Err(ThumbError::Decode(why)) = helper.develop(Cursor::new(KNOWN_DNG)) else {
            panic!("a helper that sleeps must give an error");
        };
        assert!(why.contains("gave up"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }

    /// Six callers at once: each stand-in marks itself running in a folder,
    /// notes how many are running, and holds its place for 0.3 s. Other
    /// tests in this process may hold places too, which only lowers what is
    /// seen and lengthens the run, so both checks hold regardless.
    #[cfg(unix)]
    #[test]
    fn no_more_than_max_developing_helpers_run_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("seen");
        let running = dir.path().join("running");
        std::fs::create_dir(&running).unwrap();
        let script = format!(
            "cat >/dev/null; touch {r}/$$; ls {r} | wc -l >>{s}; sleep 0.3; rm {r}/$$; exit 1",
            r = running.display(),
            s = seen.display()
        );
        let callers = 6;
        let started = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..callers {
                let helper = stand_in(&script, Duration::from_secs(30));
                s.spawn(move || {
                    let _ = helper.develop(Cursor::new(KNOWN_DNG));
                });
            }
        });
        let elapsed = started.elapsed();
        let counts: Vec<usize> = std::fs::read_to_string(&seen)
            .unwrap()
            .lines()
            .map(|l| l.trim().parse().unwrap())
            .collect();
        eprintln!("running when each started: {counts:?}, all done after {elapsed:?}");
        assert_eq!(counts.len(), callers, "every caller ran its helper");
        assert!(counts.iter().all(|&n| n <= MAX_DEVELOPING), "{counts:?}");
        let rounds = callers.div_ceil(MAX_DEVELOPING) as u32;
        assert!(elapsed >= Duration::from_millis(300) * rounds, "{elapsed:?}");
    }

    /// Reports a length of `MAX_INPUT + 1` and has no content.
    #[cfg(unix)]
    struct Huge;

    #[cfg(unix)]
    impl Read for Huge {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("a file over the limit must not be read");
        }
    }

    #[cfg(unix)]
    impl Seek for Huge {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            match to {
                SeekFrom::End(0) => Ok(MAX_INPUT + 1),
                other => panic!("unexpected seek {other:?}"),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_larger_than_the_limit_is_refused_without_running_the_helper() {
        let helper = stand_in("cat >/dev/null; exit 0", Duration::from_secs(30));
        let Err(ThumbError::Decode(why)) = helper.develop(Huge) else {
            panic!("a file over the limit must be refused");
        };
        assert!(why.contains("larger than 512 MiB"), "{why}");
    }

    const BLUE: [u8; 3] = [63, 63, 225];
    const RED: [u8; 3] = [225, 63, 63];
    const YELLOW: [u8; 3] = [218, 218, 63];
    const GREEN: [u8; 3] = [63, 203, 63];

    fn dng_with(orientation: u32) -> Vec<u8> {
        raw_dng(&JpegSpec {
            orientation: Some(orientation as u16),
            ..Default::default()
        })
    }

    fn stored(orientation: u32) -> Stored {
        Stored {
            orientation: Some(orientation),
            size: Some((136, 96)),
            ..Default::default()
        }
    }

    #[test]
    fn a_dng_thumbnail_is_turned_once_by_the_recorded_orientation() {
        let Some(helper) = helper_or_skip("orientation") else {
            assert!(matches!(
                thumbnail(Cursor::new(dng_with(1)), DNG, stored(1), 256),
                Err(ThumbError::Unsupported(_))
            ));
            return;
        };
        eprintln!("exercised with {}", helper.describe());
        // (orientation, upright size at 256 and 1440, at 60, colours TL TR BL BR)
        let cases = [
            (1, (120, 80), (60, 40), [BLUE, RED, YELLOW, GREEN]),
            (3, (120, 80), (60, 40), [GREEN, YELLOW, RED, BLUE]),
            (6, (80, 120), (40, 60), [YELLOW, BLUE, GREEN, RED]),
            (8, (80, 120), (40, 60), [RED, GREEN, BLUE, YELLOW]),
        ];
        for (o, big, small, colours) in cases {
            for (edge, size) in [(256, big), (1440, big), (60, small)] {
                let made = thumbnail(Cursor::new(dng_with(o)), DNG, stored(o), edge).unwrap();
                let img = image::load_from_memory_with_format(&made.jpeg, ImageFormat::Jpeg)
                    .unwrap()
                    .into_rgb8();
                let (w, h) = (img.width(), img.height());
                assert_eq!((w, h), size, "orientation {o} edge {edge}");
                let points = [(w / 4, h / 4), (3 * w / 4, h / 4), (w / 4, 3 * h / 4), (3 * w / 4, 3 * h / 4)];
                for ((x, y), want) in points.into_iter().zip(colours) {
                    let Rgb(got) = *img.get_pixel(x, y);
                    assert!(
                        got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 48),
                        "orientation {o} edge {edge} at ({x}, {y}): {got:?}, not {want:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_dng_thumbnail_has_no_profile_and_is_not_provisional() {
        if helper_or_skip("profile").is_none() {
            return;
        }
        for edge in [256, 1440] {
            let made = thumbnail(Cursor::new(dng_with(1)), DNG, stored(1), edge).unwrap();
            assert!(!made.provisional, "edge {edge}");
            let profile = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&made.jpeg))
                .unwrap()
                .icc_profile()
                .unwrap();
            assert_eq!(profile, None, "edge {edge}");
        }
    }

    #[test]
    fn a_dng_larger_than_its_default_crop_is_not_refused_for_its_size() {
        if helper_or_skip("size").is_none() {
            return;
        }
        let made = thumbnail(Cursor::new(dng_with(1)), DNG, stored(1), 256).unwrap();
        let img = image::load_from_memory_with_format(&made.jpeg, ImageFormat::Jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (120, 80));
    }

    #[test]
    fn a_dng_that_does_not_develop_is_a_decode_error() {
        if helper_or_skip("bad input").is_none() {
            return;
        }
        let mut cut = KNOWN_DNG.to_vec();
        cut.truncate(cut.len() / 2);
        for bytes in [cut, b"not a raw file".to_vec()] {
            assert!(matches!(
                thumbnail(Cursor::new(bytes), DNG, Stored::default(), 256),
                Err(ThumbError::Decode(_))
            ));
        }
    }
}
