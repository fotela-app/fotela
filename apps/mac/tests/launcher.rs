//! The launcher against the real `fotela`: the root workspace's debug build
//! (`cargo build -p fotela` at the top of the repository), or the program
//! named by FOTELA_MAC_TEST_FOTELA. Without it these tests fail.
//!
//! Every server here listens on a port fotela picks (`--port 0`), and every
//! folder is under the system's temporary folder: nothing of the person's
//! own settings, photos, login items or port 8470 is touched.

use fotela_mac::places::{Places, free_bytes, size_text};
use fotela_mac::update::{Phase, ThisCopy, Updates};
use fotela_mac::{Launcher, Settings, State};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn fotela() -> PathBuf {
    let path = std::env::var_os("FOTELA_MAC_TEST_FOTELA")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/fotela"));
    assert!(
        path.is_file(),
        "{} is missing: run `cargo build -p fotela` at the top of the repository, or set FOTELA_MAC_TEST_FOTELA",
        path.display()
    );
    path
}

/// A folder of its own for one test, emptied first and removed after.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir()
            .join("fotela-mac-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }

    fn places(&self, port: u16) -> Places {
        Places {
            settings_dir: self.0.join("settings"),
            default_data_dir: self.0.join("Fotela"),
            port: Some(port),
            log_dir: self.0.join("logs"),
            fotela: fotela(),
            overridden: true,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn launcher(places: Places) -> Launcher {
    Launcher::new(places, |_| {})
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The status line of `GET /` at `url`.
fn status_line(url: &str) -> String {
    let authority = url.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(authority).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(stream, "GET / HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer.lines().next().unwrap_or_default().to_owned()
}

fn port_of(url: &str) -> u16 {
    url.rsplit(':').next().unwrap().parse().unwrap()
}

fn is_running(pid: u32) -> bool {
    // No signal: only asks whether the process exists.
    kill(Pid::from_raw(pid as i32), None).is_ok()
}

fn gone_within(pid: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while is_running(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    !is_running(pid)
}

#[test]
fn the_first_start_makes_the_chosen_folder_a_data_directory_remembers_it_and_serves_it() {
    let scratch = Scratch::new("first-start");
    let places = scratch.places(0);
    let chosen = scratch.0.join("Photos");
    let launcher = launcher(places.clone());
    assert_eq!(launcher.state(), State::FirstRun);

    let url = launcher.first_start(&chosen).expect("serves");

    assert!(chosen.join("instance.json").is_file());
    assert_eq!(
        Settings::load(&places.settings_dir).unwrap(),
        Some(Settings {
            data_dir: chosen.clone()
        })
    );
    assert_eq!(launcher.state(), State::Running { url: url.clone() });
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    assert_eq!(status_line(&url), "HTTP/1.1 200 OK");
    let log = std::fs::read_to_string(places.log_dir.join("serve.log")).unwrap();
    assert!(log.contains("serving at "), "{log}");

    let pid = launcher.pid().expect("a server runs");
    launcher.stop();
    assert_eq!(launcher.state(), State::Stopped);
    assert!(!is_running(pid), "fotela serve ({pid}) still runs after stop");
    assert_eq!(launcher.pid(), None);
}

#[test]
fn a_later_start_with_the_folder_gone_waits_and_creates_nothing() {
    let scratch = Scratch::new("folder-gone");
    let places = scratch.places(0);
    let gone = scratch.0.join("Drive").join("Photos");
    Settings { data_dir: gone.clone() }.save(&places.settings_dir).unwrap();
    let before = names(&scratch.0);

    let launcher = launcher(places);
    assert_eq!(launcher.state(), State::Stopped);
    let state = launcher.start();

    assert_eq!(state, State::Waiting { data_dir: gone.clone() });
    assert_eq!(launcher.state(), state);
    assert!(state.may_try_again());
    assert_eq!(launcher.pid(), None, "nothing was started");
    assert_eq!(names(&scratch.0), before, "nothing was created");
}

#[test]
fn a_later_start_on_a_folder_with_no_data_directory_waits_and_leaves_the_folder_as_it_was() {
    let scratch = Scratch::new("no-data-directory");
    let places = scratch.places(0);
    // What an unplugged drive can leave: its mount point, empty.
    let empty = scratch.0.join("Photos");
    std::fs::create_dir(&empty).unwrap();
    Settings { data_dir: empty.clone() }.save(&places.settings_dir).unwrap();

    let launcher = launcher(places);
    let state = launcher.start();

    assert_eq!(state, State::Waiting { data_dir: empty.clone() });
    assert!(names(&empty).is_empty(), "{:?}", names(&empty));
    assert_eq!(launcher.pid(), None);
}

#[test]
fn a_waiting_launcher_serves_once_the_folder_is_back() {
    let scratch = Scratch::new("folder-back");
    let places = scratch.places(0);
    let data = scratch.0.join("Photos");
    Settings { data_dir: data.clone() }.save(&places.settings_dir).unwrap();
    let launcher = launcher(places);
    assert_eq!(launcher.start(), State::Waiting { data_dir: data.clone() });

    // The drive is plugged in again: there is the data directory.
    let made = std::process::Command::new(fotela()).arg("init").arg(&data).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    let state = launcher.start();

    let url = state.url().expect("serves").to_owned();
    assert_eq!(status_line(&url), "HTTP/1.1 200 OK");
}

#[test]
fn a_second_server_on_the_same_port_is_refused_with_fotelas_own_sentence() {
    let scratch = Scratch::new("same-port");
    let first = launcher(Places {
        settings_dir: scratch.0.join("first"),
        ..scratch.places(0)
    });
    let url = first.first_start(&scratch.0.join("First")).expect("serves");
    let port = port_of(&url);
    let second = launcher(Places {
        settings_dir: scratch.0.join("second"),
        ..scratch.places(port)
    });

    let sentence = second.first_start(&scratch.0.join("Second")).unwrap_err();

    assert!(
        sentence.starts_with(&format!("cannot serve on 127.0.0.1:{port}")),
        "{sentence}"
    );
    assert_eq!(second.state(), State::Refused { sentence });
    assert!(second.state().may_try_again());
    assert_eq!(second.pid(), None);
    // The first was not disturbed, and it is the one that answers.
    assert_eq!(first.state(), State::Running { url: url.clone() });
    assert_eq!(status_line(&url), "HTTP/1.1 200 OK");
}

#[test]
fn a_data_directory_held_by_another_fotela_is_refused_with_fotelas_own_sentence() {
    let scratch = Scratch::new("held");
    let data = scratch.0.join("Photos");
    let first = launcher(Places {
        settings_dir: scratch.0.join("first"),
        ..scratch.places(0)
    });
    first.first_start(&data).expect("serves");
    Settings { data_dir: data.clone() }.save(&scratch.0.join("second")).unwrap();
    let second = launcher(Places {
        settings_dir: scratch.0.join("second"),
        ..scratch.places(0)
    });

    let state = second.start();

    let State::Refused { sentence } = state else {
        panic!("{state:?}")
    };
    assert!(sentence.contains("is in use by another fotela process"), "{sentence}");
}

#[test]
fn a_folder_that_is_neither_empty_nor_a_data_directory_is_refused_by_fotela_and_nothing_is_saved() {
    let scratch = Scratch::new("not-empty");
    let places = scratch.places(0);
    let chosen = scratch.0.join("Documents");
    std::fs::create_dir(&chosen).unwrap();
    std::fs::write(chosen.join("letter.txt"), "keep me").unwrap();
    let launcher = launcher(places.clone());

    let sentence = launcher.first_start(&chosen).unwrap_err();

    assert_eq!(sentence, format!("{} is not empty", chosen.display()));
    assert_eq!(names(&chosen), ["letter.txt"]);
    assert_eq!(Settings::load(&places.settings_dir).unwrap(), None);
    assert_eq!(launcher.state(), State::FirstRun, "the first window stays");
}

#[test]
fn a_chosen_folder_on_a_drive_that_went_away_is_not_made_on_this_disk() {
    let scratch = Scratch::new("drive-went-away");
    let places = scratch.places(0);
    let chosen = scratch.0.join("Volumes").join("Drive").join("Photos");
    let before = names(&scratch.0);
    let launcher = launcher(places.clone());

    let sentence = launcher.first_start(&chosen).unwrap_err();

    assert!(sentence.contains("is not there"), "{sentence}");
    assert_eq!(names(&scratch.0), before);
    assert_eq!(Settings::load(&places.settings_dir).unwrap(), None);
}

#[test]
fn a_chosen_folder_that_is_already_a_data_directory_is_served_as_it_is() {
    let scratch = Scratch::new("already");
    let chosen = scratch.0.join("Photos");
    let made = std::process::Command::new(fotela())
        .arg("init")
        .arg(&chosen)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let instance = std::fs::read(chosen.join("instance.json")).unwrap();
    let launcher = launcher(scratch.places(0));

    let url = launcher.first_start(&chosen).expect("serves");

    assert_eq!(std::fs::read(chosen.join("instance.json")).unwrap(), instance);
    assert_eq!(status_line(&url), "HTTP/1.1 200 OK");
}

#[test]
fn without_a_port_override_serve_listens_where_its_data_directory_says_so_the_page_can_change_it() {
    let scratch = Scratch::new("saved-listening");
    let data = scratch.0.join("Photos");
    let made = std::process::Command::new(fotela()).arg("init").arg(&data).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    // What an administrator's change on the page saves: here, a port free now.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let saved = std::process::Command::new(fotela())
        .args(["listen", "set", "--port", &port.to_string(), "--data"])
        .arg(&data)
        .output()
        .unwrap();
    assert!(saved.status.success(), "{saved:?}");
    let launcher = launcher(Places {
        port: None,
        ..scratch.places(0)
    });

    let url = launcher.first_start(&data).expect("serves");

    assert_eq!(url, format!("http://127.0.0.1:{port}"));
    let log = std::fs::read_to_string(scratch.0.join("logs/serve.log")).unwrap();
    assert!(!log.contains("--port"), "{log}");
}

#[test]
fn a_server_that_ends_by_itself_is_reported_and_can_be_started_again() {
    let scratch = Scratch::new("ends-by-itself");
    let launcher = launcher(scratch.places(0));
    launcher.first_start(&scratch.0.join("Photos")).expect("serves");
    let pid = launcher.pid().unwrap();

    kill(Pid::from_raw(pid as i32), Signal::SIGKILL).unwrap();
    assert!(gone_within(pid, Duration::from_secs(5)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !launcher.state().may_try_again() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }

    let State::Refused { sentence } = launcher.state() else {
        panic!("{:?}", launcher.state())
    };
    assert!(sentence.starts_with("fotela stopped on signal 9"), "{sentence}");
    let url = launcher.start().url().expect("serves again").to_owned();
    assert_eq!(status_line(&url), "HTTP/1.1 200 OK");
}

#[test]
fn a_launcher_that_goes_away_stops_its_server() {
    let scratch = Scratch::new("dropped");
    let launcher = launcher(scratch.places(0));
    launcher.first_start(&scratch.0.join("Photos")).expect("serves");
    let pid = launcher.pid().unwrap();

    drop(launcher);

    assert!(!is_running(pid), "fotela serve ({pid}) outlived its launcher");
}

#[test]
fn the_server_is_stopped_before_the_app_is_replaced_and_none_starts_after() {
    let scratch = Scratch::new("replaced");
    let launcher = launcher(scratch.places(0));
    launcher.first_start(&scratch.0.join("Photos")).expect("serves");
    let pid = launcher.pid().unwrap();
    let mut ran = false;

    let replaced = launcher.replace_app(|| {
        ran = true;
        assert!(!is_running(pid), "fotela serve ({pid}) runs while its program is replaced");
        assert_eq!(launcher.state(), State::Stopped);
        Ok(())
    });

    assert_eq!(replaced, Ok(()));
    assert!(ran);
    // The program at the old one's place is another version now.
    assert_eq!(launcher.start(), State::Stopped);
    assert_eq!(launcher.pid(), None);
}

#[test]
fn when_replacing_the_app_fails_the_server_runs_again_and_the_reason_is_returned() {
    let scratch = Scratch::new("replace-fails");
    let launcher = launcher(scratch.places(0));
    launcher.first_start(&scratch.0.join("Photos")).expect("serves");
    let pid = launcher.pid().unwrap();

    let replaced = launcher.replace_app(|| {
        assert!(!is_running(pid), "fotela serve ({pid}) runs while its program is replaced");
        Err("no space left".into())
    });

    assert_eq!(replaced, Err("no space left".into()));
    let url = launcher.state().url().expect("serves again").to_owned();
    assert_eq!(status_line(&url), "HTTP/1.1 200 OK");
    assert_ne!(launcher.pid(), Some(pid));
}

#[test]
fn a_server_that_has_not_answered_yet_is_stopped_too_before_the_app_is_replaced() {
    let scratch = Scratch::new("replace-starting");
    let places = scratch.places(0);
    let data = scratch.0.join("Photos");
    let made = std::process::Command::new(fotela()).arg("init").arg(&data).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    Settings { data_dir: data }.save(&places.settings_dir).unwrap();
    let launcher = launcher(places);

    std::thread::scope(|threads| {
        threads.spawn(|| launcher.start());
        let pid = loop {
            if let Some(pid) = launcher.pid() {
                break pid;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let replaced = launcher.replace_app(|| {
            assert!(!is_running(pid), "fotela serve ({pid}) runs while its program is replaced");
            Ok(())
        });
        assert_eq!(replaced, Ok(()));
    });

    assert_eq!(launcher.state(), State::Stopped);
    assert_eq!(launcher.pid(), None);
}

#[test]
fn replacing_the_app_before_the_first_start_starts_nothing_and_the_first_window_stays() {
    let scratch = Scratch::new("replace-first-run");
    let launcher = launcher(scratch.places(0));
    let chosen = scratch.0.join("Photos");

    for result in [Err("no space left".to_owned()), Ok(())] {
        let replaced = launcher.replace_app(|| {
            assert!(launcher.first_start(&chosen).is_err(), "Start waits for the update");
            assert!(!chosen.exists());
            result.clone()
        });

        assert_eq!(replaced, result);
        assert_eq!(launcher.state(), State::FirstRun);
        assert_eq!(launcher.pid(), None);
    }
}

#[test]
fn try_again_starts_nothing_while_the_app_is_being_replaced() {
    let scratch = Scratch::new("replace-try-again");
    let places = scratch.places(0);
    let data = scratch.0.join("Photos");
    Settings { data_dir: data.clone() }.save(&places.settings_dir).unwrap();
    let launcher = launcher(places);
    assert_eq!(launcher.start(), State::Waiting { data_dir: data.clone() });

    let replaced = launcher.replace_app(|| {
        // The drive is plugged in again just now.
        let made = std::process::Command::new(fotela()).arg("init").arg(&data).output().unwrap();
        assert!(made.status.success(), "{made:?}");
        launcher.start();
        assert_eq!(launcher.pid(), None);
        Err("no space left".into())
    });

    assert_eq!(replaced, Err("no space left".into()));
    assert_eq!(launcher.pid(), None, "none ran, so none is started");
    assert!(launcher.start().url().is_some(), "and now it may");
}

#[test]
fn a_second_update_is_refused_until_the_first_has_ended() {
    let updates = Updates::new(|_| {});

    let first = updates.begin().expect("none is under way");
    assert!(updates.begin().is_none());
    first.now(Phase::Installing { version: "0.2.0".into() });
    assert!(updates.begin().is_none());
    drop(first);

    assert_eq!(updates.phase(), Phase::Idle);
    assert!(updates.begin().is_some());
}

#[test]
fn the_menu_says_how_far_an_update_is_and_can_be_clicked_only_when_there_is_none() {
    let said: Vec<(String, bool)> = [
        Phase::Idle,
        Phase::Checking,
        Phase::downloading("0.2.0", 0, None),
        Phase::downloading("0.2.0", 0, Some(0)),
        Phase::downloading("0.2.0", 0, Some(120_000_000)),
        Phase::downloading("0.2.0", 48_900_000, Some(120_000_000)),
        Phase::downloading("0.2.0", 120_000_000, Some(120_000_000)),
        Phase::downloading("0.2.0", 120_000_001, Some(120_000_000)),
        Phase::Installing { version: "0.2.0".into() },
    ]
    .iter()
    .map(|p| (p.item(), p.may_check()))
    .collect();

    let expected: Vec<(String, bool)> = [
        ("Check for updates…", true),
        ("Checking for updates…", false),
        ("Downloading fotela 0.2.0…", false),
        ("Downloading fotela 0.2.0…", false),
        ("Downloading fotela 0.2.0… 0%", false),
        ("Downloading fotela 0.2.0… 40%", false),
        ("Downloading fotela 0.2.0… 100%", false),
        ("Downloading fotela 0.2.0… 100%", false),
        ("Installing fotela 0.2.0…", false),
    ]
    .iter()
    .map(|(text, may)| (text.to_string(), *may))
    .collect();
    assert_eq!(said, expected);
}

#[test]
fn a_download_is_told_once_per_whole_percent() {
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let updates = Updates::new({
        let heard = heard.clone();
        move |phase| heard.lock().unwrap().push(phase.item())
    });

    let under_way = updates.begin().unwrap();
    for got in 0..=20 {
        under_way.now(Phase::downloading("0.2.0", got, Some(1000)));
    }
    drop(under_way);

    assert_eq!(
        *heard.lock().unwrap(),
        [
            "Checking for updates…",
            "Downloading fotela 0.2.0… 0%",
            "Downloading fotela 0.2.0… 1%",
            "Downloading fotela 0.2.0… 2%",
            "Check for updates…",
        ]
    );
}

#[test]
fn only_an_app_on_a_disk_that_can_be_written_can_be_replaced() {
    let scratch = Scratch::new("this-copy");
    let installed = scratch.0.join("Fotela.app/Contents/MacOS/fotela-mac");
    std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
    std::fs::write(&installed, "").unwrap();
    assert_eq!(ThisCopy::of(&installed), ThisCopy::Replaceable);

    // An app on a read-only volume, as a disk image is: macOS's own.
    let calculator = Path::new("/System/Applications/Calculator.app/Contents/MacOS/Calculator");
    assert!(calculator.is_file());
    assert_eq!(ThisCopy::of(calculator), ThisCopy::ReadOnly);

    let development = scratch.0.join("target/debug/fotela-mac");
    std::fs::create_dir_all(development.parent().unwrap()).unwrap();
    std::fs::write(&development, "").unwrap();
    assert_eq!(ThisCopy::of(&development), ThisCopy::NotAnApp);
}

#[test]
fn every_change_of_state_is_told() {
    let scratch = Scratch::new("told");
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let launcher = Launcher::new(scratch.places(0), {
        let heard = heard.clone();
        move |state| heard.lock().unwrap().push(state.clone())
    });

    let url = launcher.first_start(&scratch.0.join("Photos")).unwrap();
    launcher.stop();

    assert_eq!(
        *heard.lock().unwrap(),
        [State::Starting, State::Running { url }, State::Stopped]
    );
}

#[test]
fn try_again_is_offered_only_while_waiting_or_refused() {
    let home = Path::new("/Users/anna");
    let offered: Vec<(String, bool)> = [
        State::FirstRun,
        State::Starting,
        State::Running {
            url: "http://127.0.0.1:8470".into(),
        },
        State::Waiting {
            data_dir: home.join("Fotela"),
        },
        State::Waiting {
            data_dir: "/Volumes/Photos/Fotela".into(),
        },
        State::Refused {
            sentence: "cannot serve on 127.0.0.1:8470: Address already in use (os error 48)".into(),
        },
        State::Stopped,
    ]
    .iter()
    .map(|s| (s.headline(home), s.may_try_again()))
    .collect();

    let expected: Vec<(String, bool)> = [
        ("fotela is not set up yet", false),
        ("fotela is starting…", false),
        ("fotela is running", false),
        ("Waiting for ~/Fotela", true),
        ("Waiting for /Volumes/Photos/Fotela", true),
        ("cannot serve on 127.0.0.1:8470: Address already in use (os error 48)", true),
        ("fotela is stopped", false),
    ]
    .iter()
    .map(|(h, t)| (h.to_string(), *t))
    .collect();
    assert_eq!(offered, expected);
}

#[test]
fn each_place_has_an_override_and_any_override_keeps_the_login_items_alone() {
    let home = Path::new("/Users/anna");
    let resources = Path::new("/Applications/Fotela.app/Contents/Resources");

    let plain = Places::new(home, Some(resources), |_| None).unwrap();
    assert_eq!(
        plain,
        Places {
            settings_dir: home.join("Library/Application Support/app.fotela.mac"),
            default_data_dir: home.join("Fotela"),
            port: None,
            log_dir: home.join("Library/Logs/Fotela"),
            fotela: resources.join("fotela/fotela"),
            overridden: false,
        }
    );
    let given = Places::new(home, Some(resources), |name| {
        Some(match name {
            "FOTELA_MAC_PORT" => "18470".into(),
            other => format!("/tmp/{other}"),
        })
    })
    .unwrap();
    assert_eq!(
        given,
        Places {
            settings_dir: "/tmp/FOTELA_MAC_SETTINGS".into(),
            default_data_dir: "/tmp/FOTELA_MAC_DATA".into(),
            port: Some(18470),
            log_dir: "/tmp/FOTELA_MAC_LOGS".into(),
            fotela: "/tmp/FOTELA_MAC_FOTELA".into(),
            overridden: true,
        }
    );
    let one = Places::new(home, Some(resources), |name| {
        (name == "FOTELA_MAC_PORT").then(|| "18470".into())
    })
    .unwrap();
    assert!(one.overridden);
    assert_eq!(
        Places::new(home, Some(resources), |_| Some("eighty".into())).unwrap_err(),
        "FOTELA_MAC_PORT is not a port: eighty"
    );
    assert!(
        Places::new(home, None, |_| None).is_err(),
        "a development run names its fotela"
    );
}

#[test]
fn the_login_item_is_added_only_by_a_release_build_in_applications() {
    let home = Path::new("/Users/anna");
    let places = Places::new(home, Some(Path::new("/x")), |_| None).unwrap();
    let installed = Path::new("/Applications/Fotela.app/Contents/MacOS/Fotela");
    let from_dmg = Path::new("/Volumes/Fotela/Fotela.app/Contents/MacOS/Fotela");
    let translocated = Path::new("/private/var/folders/x/AppTranslocation/y/d/Fotela.app/Contents/MacOS/Fotela");

    assert!(places.may_start_at_login(installed, false));
    assert!(!places.may_start_at_login(installed, true), "a debug build");
    assert!(!places.may_start_at_login(from_dmg, false));
    assert!(!places.may_start_at_login(translocated, false));
    let overridden = Places {
        overridden: true,
        ..places
    };
    assert!(!overridden.may_start_at_login(installed, false));
}

#[test]
fn free_space_is_said_as_finder_says_it_and_measured_where_the_folder_would_be() {
    assert_eq!(size_text(412_345_678_901), "412 GB");
    assert_eq!(size_text(3_450_000_000), "3.5 GB");
    assert_eq!(size_text(1_520_000_000_000), "1.5 TB");
    assert_eq!(size_text(12_000_000_000_000), "12 TB");
    assert_eq!(size_text(850_000_000), "850 MB");

    let scratch = Scratch::new("free");
    let not_made = scratch.0.join("Photos").join("Fotela");
    // Other programs write meanwhile: the same disk is within a few megabytes.
    let (there, here) = (free_bytes(&not_made).unwrap(), free_bytes(&scratch.0).unwrap());
    assert!(there > 0 && there.abs_diff(here) < 100_000_000, "{there} {here}");
    assert!(!not_made.exists());
}
