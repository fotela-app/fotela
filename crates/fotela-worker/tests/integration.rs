//! `fotela-worker` as it is run, with real photos.
//!
//! What it can do depends on what is on the computer. A decoder or model that is missing prints NOT
//! TESTED, and fails the test when the environment promises it (`docs/guides/testing.md`).

mod client;

use client::{Client, job, made};
use fotela_job::{Can, Code, FromWorker, Job, Made, Thumbnails, ToWorker, Vector, Want, What};
use fotela_media::faces::{FaceModel, PhotoFaces, face_engine, look};
use fotela_media::search::{PHOTO_EDGE, this_helper};
use fotela_media::testkit::{JpegSpec, display_p3_heic, photo_jpeg, picture_png};
use fotela_media::{Stored, THUMB_VERSION, raw::KNOWN_DNG, thumbnail, upright};
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_fotela-worker");

struct Worker {
    child: Child,
    address: String,
    /// Everything it wrote.
    said: Arc<Mutex<Vec<u8>>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    /// With its temporary files in `temporary`, were it to write any outside its own folder.
    fn start(data: &Path, temporary: &Path) -> Worker {
        Worker::start_with(data, temporary, &[])
    }

    fn start_with(data: &Path, temporary: &Path, env: &[(&str, &Path)]) -> Worker {
        Worker::start_in(&std::env::current_dir().unwrap(), data, temporary, env)
    }

    fn start_in(folder: &Path, data: &Path, temporary: &Path, env: &[(&str, &Path)]) -> Worker {
        let mut command = Command::new(PROGRAM);
        command.args(["serve", "--listen", "127.0.0.1:0", "--data"]).arg(data);
        if let Some(models) = models() {
            command.arg("--models").arg(models);
        }
        let mut child = command
            .envs(["TMPDIR", "TMP", "TEMP"].map(|name| (name, temporary)))
            .envs(env.iter().copied())
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let said = Arc::new(Mutex::new(Vec::new()));
        let mut stderr = child.stderr.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let keep = |said: &Arc<Mutex<Vec<u8>>>, bytes: &[u8]| said.lock().unwrap().extend_from_slice(bytes);
        let mut line = String::new();
        let heard = stdout.read_line(&mut line).unwrap();
        if heard == 0 {
            let _ = stderr.read_to_string(&mut line);
            panic!("it did not start: {line}");
        }
        for mut from in [Box::new(stderr) as Box<dyn Read + Send>, Box::new(stdout)] {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut some = [0; 4096];
                while let Ok(n) = from.read(&mut some)
                    && n > 0
                {
                    keep(&said, &some[..n]);
                }
            });
        }
        let address = line.trim().strip_prefix("fotela-worker: listening on ").unwrap().to_owned();
        Worker { child, address, said }
    }

    fn said(&self) -> String {
        String::from_utf8_lossy(&self.said.lock().unwrap()).into_owned()
    }
}

fn models() -> Option<PathBuf> {
    std::env::var_os("FOTELA_SEARCH_MODELS").map(PathBuf::from)
}

fn run(args: &[&str], data: &Path) -> (bool, String) {
    let run = Command::new(PROGRAM).args(args).arg("--data").arg(data).output().unwrap();
    let said = [run.stdout, run.stderr].concat();
    (run.status.success(), String::from_utf8(said).unwrap())
}

/// The token of a new household.
fn household(data: &Path, name: &str) -> String {
    let (ok, said) = run(&["household", "add", name], data);
    assert!(ok, "{said}");
    let code = said.trim().strip_prefix("pairing code: fw1.").unwrap();
    code.split('.').next().unwrap().to_owned()
}

fn promised(variable: &str, what: &str) {
    let said = std::env::var(variable).unwrap_or_default();
    assert!(!said.contains("works"), "{variable} promises {what}, and it is not there");
    eprintln!("{what}: NOT TESTED");
}

/// The variable that promises a decoder for `mime`.
fn promise_of(mime: &str) -> &'static str {
    if mime.contains("dng") {
        "FOTELA_TEST_RAW"
    } else {
        "FOTELA_TEST_HEIF"
    }
}

fn everything(can: &Can) -> Want {
    Want {
        thumbnails: Some(Thumbnails {
            version: THUMB_VERSION,
            edges: vec![256, 1440],
        }),
        faces: can.faces.first().cloned(),
        vector: can.search.first().map(|p| Vector {
            identity: p.identity.clone(),
            pixels: can.pixels,
        }),
    }
}

#[test]
fn a_worker_gives_byte_for_byte_what_fotela_makes_itself() {
    let (data, temporary) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let token = household(data.path(), "one");
    let worker = Worker::start(data.path(), temporary.path());
    let (mut client, welcome) = Client::welcome(&worker.address, &token);
    let can = welcome.can;
    if can.faces.is_empty() {
        promised("FOTELA_TEST_FACES", "faces");
    }
    if can.search.is_empty() {
        promised("FOTELA_TEST_SEARCH", "search vectors");
    }
    let here = can
        .search
        .first()
        .map(|p| this_helper(&models().unwrap()).unwrap().works(&p.id).unwrap());
    let turned = JpegSpec {
        orientation: Some(6),
        ..Default::default()
    };
    let known = fotela_media::faces::KNOWN_FACES[0].jpeg.to_vec();
    let photos: [(&str, Option<u32>, Vec<u8>); 5] = [
        ("image/jpeg", Some(6), photo_jpeg(&turned, 1600, 400)),
        ("image/jpeg", None, known),
        ("image/png", None, picture_png(b"", 1500, 200)),
        ("image/heic", None, display_p3_heic().to_vec()),
        ("image/x-adobe-dng", Some(6), KNOWN_DNG.to_vec()),
    ];
    for (mime, orientation, bytes) in photos {
        if !can.types.iter().any(|t| t == mime) {
            promised(promise_of(mime), mime);
            continue;
        }
        let want = everything(&can);
        let job = Job {
            orientation,
            ..job(mime, &bytes, want.clone())
        };
        let said = client.ask(&job, &bytes);
        assert_eq!(said.last().unwrap().0, FromWorker::Done { leave: false }, "{mime}: {said:?}");
        let made = made(&said);
        let kinds: Vec<What> = made.iter().map(|(m, _)| m.what()).collect();
        assert_eq!(kinds, want.each(), "{mime}: everything, in this order");
        let stored = Stored {
            orientation,
            ..Default::default()
        };
        let original = || Cursor::new(bytes.as_slice());
        for (result, got) in made {
            assert!(want.includes(result));
            match result {
                Made::Thumbnail { edge, provisional, .. } => {
                    let own = thumbnail(original(), mime, stored, *edge).unwrap();
                    assert_eq!(
                        (got, *provisional),
                        (own.jpeg.as_slice(), own.provisional),
                        "{mime} at {edge}"
                    );
                }
                Made::Vector { .. } => {
                    let picture = upright(original(), mime, stored, PHOTO_EDGE).unwrap();
                    let own = here.as_ref().unwrap().photo(&picture).unwrap();
                    let own: Vec<u8> = own.iter().flat_map(|n| n.to_le_bytes()).collect();
                    assert_eq!(got, own, "{mime}");
                }
                Made::Faces { .. } => {
                    let faces = look(original(), mime, stored, face_engine().unwrap(), FaceModel::SFace).unwrap();
                    let orientation = orientation.unwrap_or(0) as u8;
                    assert_eq!(got, PhotoFaces { orientation, faces }.encode(), "{mime}");
                }
            }
        }
        eprintln!("{mime}: tested, {} results", kinds.len());
    }
}

#[test]
fn what_a_worker_cannot_do_is_said_for_each_result_and_the_rest_is_made() {
    let (data, temporary) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let token = household(data.path(), "one");
    let worker = Worker::start(data.path(), temporary.path());
    let (mut client, _) = Client::welcome(&worker.address, &token);
    let photo = photo_jpeg(&JpegSpec::default(), 300, 200);
    let thumbnails = |version| {
        Some(Thumbnails {
            version,
            edges: vec![256],
        })
    };
    let want = Want {
        thumbnails: thumbnails(THUMB_VERSION),
        faces: Some("sface-00000000".into()),
        vector: Some(Vector {
            identity: "eg2-00000000".into(),
            pixels: 1,
        }),
    };
    let not = |what, code| (FromWorker::NotMade { what, code }, vec![]);
    let mut said = client.ask(&job("image/jpeg", &photo, want.clone()), &photo);
    assert_eq!(made(&said).len(), 1);
    said.retain(|(m, _)| matches!(m, FromWorker::NotMade { .. }));
    assert_eq!(
        said,
        [not(What::Vector, Code::Unsupported), not(What::Faces, Code::Unsupported)]
    );
    let want = Want {
        thumbnails: thumbnails(THUMB_VERSION + 1),
        ..Default::default()
    };
    let small = What::Thumbnail { edge: 256 };
    let said = client.ask(&job("image/jpeg", &photo, want), &photo);
    assert_eq!(said[0], not(small, Code::Unsupported));
    let want = Want {
        thumbnails: thumbnails(THUMB_VERSION),
        ..Default::default()
    };
    let said = client.ask(&job("image/jpeg", b"no picture", want.clone()), b"no picture");
    assert_eq!(said[0], not(small, Code::Undecodable));
    assert_eq!(said[1].0, FromWorker::Done { leave: false });
    // Whatever else is on this computer, such as an ffmpeg.
    let said = client.ask(&job("video/mp4", b"no picture", want), b"no picture");
    let refused = FromWorker::Error {
        code: Code::Unsupported,
        seconds: None,
    };
    assert_eq!(said, [(refused, vec![])]);
}

fn holds(bytes: &[u8], mark: &[u8]) -> bool {
    bytes.windows(mark.len()).any(|w| w == mark)
}

/// Every file under `folder` that holds `mark`.
fn holding(folder: &Path, mark: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if holds(path.to_string_lossy().as_bytes(), mark) {
            found.push(path.clone());
        }
        if path.is_dir() {
            found.extend(holding(&path, mark));
        } else if std::fs::read(&path).is_ok_and(|b| holds(&b, mark)) {
            found.push(path);
        }
    }
    found
}

#[test]
fn marked_metadata_is_in_no_output_and_no_file() {
    const MARK: &str = "MARKED-by-a-test-7391";
    let (data, temporary) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let token = household(data.path(), "one");
    let mut worker = Worker::start(data.path(), temporary.path());
    let marked = JpegSpec {
        payload: MARK.as_bytes(),
        ..Default::default()
    };
    let good = photo_jpeg(&marked, 900, 600);
    assert!(holds(&good, MARK.as_bytes()));
    let broken = [&good[..good.len() / 3], MARK.as_bytes()].concat();
    let (mut client, welcome) = Client::welcome(&worker.address, &token);
    let want = everything(&welcome.can);
    let photos = [
        ("image/jpeg", &good),
        ("image/jpeg", &broken),
        ("image/heic", &broken),
        ("image/x-adobe-dng", &broken),
    ];
    for (mime, bytes) in photos {
        // One it does not offer is refused before it is received.
        if !welcome.can.types.iter().any(|t| t == mime) {
            promised(promise_of(mime), mime);
            continue;
        }
        let results = client.ask(&job(mime, bytes, want.clone()), bytes);
        assert_eq!(results.last().unwrap().0, FromWorker::Done { leave: false }, "{mime}");
        let said = format!("{:?}", results.iter().map(|(m, _)| m).collect::<Vec<_>>());
        assert!(!said.contains(MARK), "{said}");
        assert!(!results.iter().any(|(_, body)| holds(body, MARK.as_bytes())), "{mime}");
        // Between two photos of one household too.
        assert_eq!(holding(data.path(), MARK.as_bytes()), Vec::<PathBuf>::new(), "{mime}");
    }
    // The worker is killed while it has a photo.
    let half = job("image/jpeg", &good, want);
    client.say(&ToWorker::Job(half));
    client.send(&good[..good.len() - 100]);
    let began = Instant::now();
    while holding(data.path(), MARK.as_bytes()).is_empty() {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "it was not written where it was looked for"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    assert!(!worker.said().contains(MARK), "{}", worker.said());
    assert!(worker.said().contains("job "), "{}", worker.said());
    // The next one clears what it left before it takes a connection.
    let next = Worker::start(data.path(), temporary.path());
    assert_eq!(holding(data.path(), MARK.as_bytes()), Vec::<PathBuf>::new());
    assert!(!next.said().contains(MARK));
    assert_eq!(
        std::fs::read_dir(temporary.path()).unwrap().count(),
        0,
        "nothing outside its folder"
    );
}

#[test]
fn a_household_is_added_listed_and_removed_from_the_command_line() {
    let data = tempfile::tempdir().unwrap();
    let one = household(data.path(), "one");
    let two = household(data.path(), "two");
    assert_ne!(one, two);
    assert_eq!(run(&["household", "list"], data.path()), (true, "one\ntwo\n".into()));
    assert!(!run(&["household", "add", "one"], data.path()).0, "a name is used once");
    assert!(run(&["household", "remove", "one"], data.path()).0);
    assert_eq!(run(&["household", "list"], data.path()), (true, "two\n".into()));
    assert!(!run(&["household", "remove", "one"], data.path()).0);
    for wrong in [&["serve"][..], &["household"], &["--places", "0", "serve"], &["--unknown"]] {
        assert!(!run(wrong, data.path()).0, "{wrong:?}");
    }
}

/// It can open no library: nothing that knows one is in it, however far down.
#[test]
fn a_worker_is_built_without_what_knows_a_library() {
    // A checkout on Windows may end its lines with `\r\n`.
    let lock = include_str!("../../../Cargo.lock").replace("\r\n", "\n");
    let needs = |name: &str| -> Vec<&str> {
        let package = lock
            .split("[[package]]")
            .find(|p| p.contains(&format!("\nname = \"{name}\"\n")));
        let list = package.unwrap().split_once("dependencies = [").map_or("", |(_, list)| list);
        list.lines()
            .filter_map(|l| l.trim().strip_prefix('"')?.split(['"', ' ']).next())
            .collect()
    };
    let mut own = vec!["fotela-worker"];
    let mut at = 0;
    while let Some(name) = own.get(at).copied() {
        let more: Vec<&str> = needs(name)
            .into_iter()
            .filter(|n| n.starts_with("fotela-") && !own.contains(n))
            .collect();
        own.extend(more);
        at += 1;
    }
    own.sort_unstable();
    assert_eq!(own, ["fotela-job", "fotela-media", "fotela-protocol", "fotela-worker"]);
}

/// A folder with a `fotela-raw` that is the real one until the file `instead` is there: then it runs
/// that. None when there is no real one here.
#[cfg(unix)]
fn raw_helper_that_changes() -> Option<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    // As fotela finds it: in the folder that is set, or beside the program.
    let real = match std::env::var_os("FOTELA_RAW_DIR").filter(|d| !d.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(PROGRAM).parent().unwrap().to_path_buf(),
    }
    .join("fotela-raw");
    if !real.is_file() {
        promised("FOTELA_TEST_RAW", "a decoder that fails");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        "#!/bin/sh\n[ -e '{0}/instead' ] && . '{0}/instead'\nexec '{1}' \"$@\"\n",
        dir.path().display(),
        real.display()
    );
    let stand_in = dir.path().join("fotela-raw");
    std::fs::write(&stand_in, script).unwrap();
    std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    Some(dir)
}

#[cfg(unix)]
fn small() -> Want {
    Want {
        thumbnails: Some(Thumbnails {
            version: THUMB_VERSION,
            edges: vec![256],
        }),
        ..Default::default()
    }
}

/// `undecodable` is never asked again, so a decoder that was ended must not give it.
#[cfg(unix)]
#[test]
fn a_decoder_that_was_ended_is_a_failure_and_one_that_refuses_a_photo_is_the_photos() {
    let Some(raw) = raw_helper_that_changes() else { return };
    let (data, temporary) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let token = household(data.path(), "one");
    let worker = Worker::start_with(data.path(), temporary.path(), &[("FOTELA_RAW_DIR", raw.path())]);
    let mut client = Client::welcome(&worker.address, &token).0;
    let mut ask = |instead: &str| {
        std::fs::write(raw.path().join("instead"), instead).unwrap();
        let said = client.ask(&job("image/x-adobe-dng", KNOWN_DNG, small()), KNOWN_DNG);
        assert_eq!(said.last().unwrap().0, FromWorker::Done { leave: false });
        said[0].0.clone()
    };
    assert!(matches!(ask(""), FromWorker::Made { .. }));
    let what = What::Thumbnail { edge: 256 };
    let not = |code| FromWorker::NotMade { what, code };
    assert_eq!(ask("kill -9 $$\n"), not(Code::Failed));
    assert_eq!(ask("exit 1\n"), not(Code::Undecodable));
    assert!(matches!(ask(""), FromWorker::Made { .. }), "and the next one is made");
}

/// A session runs in another folder than the worker was started in.
#[cfg(unix)]
#[test]
fn decoders_are_found_in_a_folder_given_from_where_the_worker_was_started() {
    let Some(raw) = raw_helper_that_changes() else { return };
    let (data, temporary) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let token = household(data.path(), "one");
    let name = Path::new(raw.path().file_name().unwrap());
    let env = [("FOTELA_RAW_DIR", name)];
    let worker = Worker::start_in(raw.path().parent().unwrap(), data.path(), temporary.path(), &env);
    let (mut client, welcome) = Client::welcome(&worker.address, &token);
    assert!(welcome.can.types.iter().any(|t| t == "image/x-adobe-dng"));
    let said = client.ask(&job("image/x-adobe-dng", KNOWN_DNG, small()), KNOWN_DNG);
    assert_eq!(made(&said).len(), 1, "{said:?}");
}

/// A decoder that hangs, and a worker killed while it does.
#[cfg(unix)]
#[test]
fn a_killed_worker_leaves_no_decoder_running() {
    let Some(raw) = raw_helper_that_changes() else { return };
    let (data, temporary) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let token = household(data.path(), "one");
    let mut worker = Worker::start_with(data.path(), temporary.path(), &[("FOTELA_RAW_DIR", raw.path())]);
    let mut client = Client::welcome(&worker.address, &token).0;
    let pids = raw.path().join("pids");
    let hang = format!("echo $PPID $$ > '{0}.new'; mv '{0}.new' '{0}'\nsleep 300\n", pids.display());
    std::fs::write(raw.path().join("instead"), hang).unwrap();
    client.say(&ToWorker::Job(job("image/x-adobe-dng", KNOWN_DNG, small())));
    client.send(KNOWN_DNG);
    let began = Instant::now();
    let running = loop {
        if let Ok(text) = std::fs::read_to_string(&pids) {
            break text;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "it did not begin");
        std::thread::sleep(Duration::from_millis(5));
    };
    // One that ended and that nobody has waited for yet (`Z`: a container may have no init) is not.
    let alive = |pid: &str| {
        let ps = Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
        let state = String::from_utf8(ps.stdout).unwrap();
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    };
    let pids: Vec<&str> = running.split_whitespace().collect();
    assert!(pids.len() == 2 && pids.iter().all(|p| alive(p)), "{running}");
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    // By the time the next one takes a connection.
    let _next = Worker::start(data.path(), temporary.path());
    assert!(!pids.iter().any(|p| alive(p)), "{running}");
}
