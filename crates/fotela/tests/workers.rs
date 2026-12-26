//! Photo workers with the real `fotela serve` (OpenSpec `derived-workers`): what it sends to a
//! worker, what it keeps of what comes back, and what it does while no worker can be used. The
//! worker is `fotela_media`'s stand-in, honest unless a test tells it otherwise; the search helper
//! is `search_serve.rs`'s.

use crate::common::*;
use crate::search_serve::{IDENTITY, stand_in};
use crate::upload::hash_of;
use fotela_job::{Can, Code, FromWorker, Job, Made, Pack, What};
use fotela_media::testkit::worker::{self, FACES, Said, StandIn, TOKEN, honest};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TUNING: &str = "batch_files=4,durable=0,password_memory_kib=64,password_passes=1,watch_settle_ms=150,\
                      watch_scan_every_ms=300,worker_again_ms=200,worker_idle_ms=500";

/// Everything the stand-in offers, and vectors under the model the search helper has.
fn can() -> Can {
    let mut can = worker::can();
    can.search.push(Pack {
        id: "eg2q8".into(),
        dim: 512,
        identity: IDENTITY.into(),
        previous: Vec::new(),
    });
    can
}

const NEW_FACES: &str = "sface-0000000b";

/// The same of an upgraded worker: another version of the face model, and a new pipeline of the
/// search model, with the one before kept.
fn upgraded() -> Can {
    let mut can = can();
    can.faces = vec![NEW_FACES.into()];
    let eg2 = can.search.last_mut().unwrap();
    eg2.previous = vec![std::mem::replace(&mut eg2.identity, "eg2q8-0000000b".into())];
    can
}

struct World {
    cli: Cli,
    worker: StandIn,
    helper: tempfile::TempDir,
}

/// A photo that decodes, unlike any with another `name`, taken in `year`.
fn photo(name: &str, year: u32) -> Vec<u8> {
    let taken = format!("{year}:05:06 07:08:09");
    let spec = JpegSpec {
        date_time_original: Some(&taken),
        payload: name.as_bytes(),
        ..Default::default()
    };
    photo_jpeg(&spec, 400, 300)
}

/// Adds `worker` to a data directory's `config.toml`, its token in a file beside the directory.
pub fn pair(data: &Path, worker: &StandIn, connections: usize) {
    let token = data.with_extension("token");
    std::fs::write(&token, TOKEN).unwrap();
    let config = data.join("config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap_or_default();
    text.push_str(&format!(
        "\n[[workers]]\naddress = {:?}\nfingerprint = {:?}\ntoken_file = {:?}\nconnections = {connections}\n",
        worker.address, worker.fingerprint, token
    ));
    std::fs::write(config, text).unwrap();
}

impl World {
    /// `family` with these photos, not set up with the worker yet.
    fn without_a_worker(photos: &[&str]) -> World {
        let cli = Cli::new();
        let worker = StandIn::start();
        worker.offers(can());
        let world = World {
            cli,
            worker,
            helper: stand_in(),
        };
        world.import(photos);
        world
    }

    fn new(photos: &[&str]) -> World {
        let world = World::without_a_worker(photos);
        pair(&world.cli.data(), &world.worker, 1);
        world
    }

    fn import(&self, photos: &[&str]) {
        for name in photos {
            let folder = self.cli.dir.path().join(format!("from-{name}"));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{name}.jpg")), photo(name, 2020)).unwrap();
            self.cli
                .run(&["import", folder.to_str().unwrap(), "--library", "family"])
                .ok();
        }
    }

    /// Faces on, as a record of the journal: the page's route asks what the worker offers.
    fn with_faces(self) -> World {
        let args = json!({ "value": true }).to_string();
        self.cli
            .run(&["debug", "op", "--library", "family", "faces.enable", &args])
            .ok();
        self
    }

    fn serve(&self) -> Server {
        self.serve_with(&[], "").0
    }

    fn serve_with(&self, args: &[&str], tuning: &str) -> (Server, Captured) {
        let tuning = format!("{TUNING}{tuning}");
        let env: [(&str, &OsStr); 3] = [
            ("FOTELA_DEBUG_TUNING", OsStr::new(&tuning)),
            ("FOTELA_SEARCH_DIR", self.helper.path().as_os_str()),
            // No face helper: with a worker none is needed.
            ("FOTELA_FACES_DIR", self.helper.path().as_os_str()),
        ];
        Server::start_captured(&self.cli, args, &env)
    }

    /// Without its search helper: search is off.
    fn without_search(self) -> World {
        std::fs::remove_file(self.helper.path().join("fotela-search")).unwrap();
        self
    }

    /// What the search helper was started with and asked.
    fn helper_did(&self) -> String {
        std::fs::read_to_string(self.helper.path().join("started.log")).unwrap_or_default()
    }

    /// The files of `derived/` whose kind begins with `kind`.
    fn derived(&self, kind: &str) -> Vec<String> {
        let mut files = self.cli.files("derived");
        files.retain(|f| f.split('/').nth(1).is_some_and(|k| k.starts_with(kind)));
        files
    }

    fn thumbnails(&self) -> usize {
        self.derived("thumb").len()
    }

    /// The jobs for the photo `name`.
    fn jobs_of(&self, name: &str) -> Vec<Job> {
        let hash = hash_of(&photo(name, 2020));
        self.worker.jobs().into_iter().filter(|j| j.hash.contains(&hash)).collect()
    }
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(60), "gave up waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Long enough for `serve` to have looked for more to do, and found none.
fn a_while() {
    std::thread::sleep(Duration::from_millis(5000));
}

fn search_state(server: &Server) -> Value {
    server.get("/api/v1/libraries/family/search/state").json()
}

fn faces_state(server: &Server) -> Value {
    server.get("/api/v1/libraries/family/faces").json()
}

#[track_caller]
fn searched(server: &Server, photos: u64) {
    until("the vectors", || {
        let state = search_state(server);
        state["ready"] == true && state["progress"]["done"] == photos && state["progress"]["running"] == false
    });
}

fn asset_named(server: &Server, name: &str) -> String {
    let timeline = server.get("/api/v1/libraries/family/timeline?limit=500").json();
    let items = timeline["items"].as_array().unwrap();
    let item = items
        .iter()
        .find(|i| i["name"] == name)
        .unwrap_or_else(|| panic!("no {name}: {timeline}"));
    item["id"].as_str().unwrap().to_owned()
}

#[test]
fn each_photo_goes_to_the_worker_once_for_all_that_it_lacks_the_last_to_arrive_first() {
    let world = World::new(&["one", "two", "three"]).with_faces();
    let server = world.serve();
    searched(&server, 3);
    until("the faces", || faces_state(&server)["progress"]["done"] == 3);
    until("the thumbnails", || world.thumbnails() == 6);
    a_while();
    let jobs = world.worker.jobs();
    assert_eq!(jobs.len(), 3, "{jobs:#?}");
    for job in &jobs {
        assert_eq!(job.want.thumbnails.as_ref().unwrap().edges.len(), 2);
        assert_eq!(job.want.faces.as_deref(), Some(FACES));
        assert_eq!(job.want.vector.as_ref().unwrap().identity, IDENTITY);
    }
    let bytes = photo("three", 2020);
    assert!(jobs[0].hash.contains(&hash_of(&bytes)));
    let did = world.helper_did();
    assert!(did.contains("texts only") && !did.contains("photo"), "{did}");
    assert_eq!(faces_state(&server)["models"][0]["available"], true);
}

#[test]
fn a_photo_that_has_its_faces_already_is_sent_once_for_the_rest() {
    let world = World::new(&["one", "two"]).with_faces().without_search();
    {
        let server = world.serve();
        until("the faces", || faces_state(&server)["progress"]["done"] == 2);
        until("the thumbnails", || world.thumbnails() == 4);
    }
    // Search is set up now, and one more photo came.
    let world = World {
        helper: stand_in(),
        ..world
    };
    world.import(&["three"]);
    let before = world.worker.jobs().len();
    let server = world.serve();
    searched(&server, 3);
    a_while();
    let jobs = world.worker.jobs().split_off(before);
    let wants: Vec<(bool, bool)> = (jobs.iter())
        .map(|j| (j.want.thumbnails.is_some(), j.want.faces.is_some()))
        .collect();
    assert_eq!(wants, [(true, true), (false, false), (false, false)], "{jobs:#?}");
}

#[test]
fn a_new_photo_gets_its_thumbnails_from_a_worker_before_anyone_looks() {
    let world = World::without_a_worker(&["imported"]).without_search();
    let folder = world.cli.dir.path().join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    world
        .cli
        .run(&["watch", "add", folder.to_str().unwrap(), "--library", "family"])
        .ok();
    pair(&world.cli.data(), &world.worker, 1);
    // Faces and search are off.
    let server = world.serve();
    until("the imported photo's thumbnails", || world.thumbnails() == 2);

    let name = [("Fotela-Name", "uploaded.jpg")];
    let reply = server.post_bytes("/api/v1/libraries/family/uploads", &photo("uploaded", 2020), &name);
    assert!((200..300).contains(&reply.status), "{}", String::from_utf8_lossy(&reply.body));
    until("the uploaded photo's thumbnails", || world.thumbnails() == 4);

    std::fs::write(folder.join("watched.jpg"), photo("watched", 2020)).unwrap();
    until("the watched folder's thumbnails", || world.thumbnails() == 6);
    let jobs = world.worker.jobs();
    assert_eq!(jobs.len(), 3);
    assert!(jobs.iter().all(|j| j.want.faces.is_none() && j.want.vector.is_none()));
    assert_eq!(faces_state(&server)["enabled"], false);
    assert_eq!(search_state(&server)["ready"], false);
}

#[test]
fn a_new_photo_goes_before_the_ones_that_already_wait_however_long_ago_it_was_taken() {
    let old: Vec<String> = (0..8).map(|n| format!("old{n}")).collect();
    let world = World::new(&old.iter().map(String::as_str).collect::<Vec<_>>()).without_search();
    // Held after the first, until the new one is there.
    let held = Arc::new(AtomicBool::new(true));
    let holds = Arc::clone(&held);
    world.worker.answers(move |job, original| {
        while holds.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));
        honest(job, original)
    });
    let server = world.serve();
    until("the first job", || world.worker.jobs().len() == 1);
    let taken_long_ago = photo("new", 1998);
    let reply = server.post_bytes(
        "/api/v1/libraries/family/uploads",
        &taken_long_ago,
        &[("Fotela-Name", "new.jpg")],
    );
    assert!((200..300).contains(&reply.status));
    // `serve` lists the photos every two seconds; a few times that, beside many other tests.
    std::thread::sleep(Duration::from_millis(8000));
    held.store(false, Ordering::SeqCst);
    until("every thumbnail", || world.thumbnails() == 18);
    let hash = hash_of(&taken_long_ago);
    let at = world.worker.jobs().iter().position(|j| j.hash.contains(&hash)).unwrap();
    assert_eq!(at, 1, "after the one that was away already: {:#?}", world.worker.jobs());
}

#[test]
fn with_no_worker_set_up_nothing_changes() {
    let world = World::without_a_worker(&["one", "two"]);
    let server = world.serve();
    searched(&server, 2);
    let state = search_state(&server);
    assert!(state.get("waiting").is_none(), "{state}");
    let did = world.helper_did();
    assert!(!did.contains("texts only"), "{did}");
    // The two of the check, and the library's.
    assert_eq!(did.matches("photo").count(), 4, "{did}");
    assert_eq!(world.thumbnails(), 0, "made when somebody looks");
    assert_eq!(world.worker.connections(), 0);
    let faces = faces_state(&server);
    assert!(faces.get("waiting").is_none());
    assert_eq!(
        faces["models"][0]["available"], false,
        "there is no face helper here: {faces}"
    );
}

#[test]
fn a_search_is_answered_while_no_worker_can_be_reached() {
    let world = World::new(&["one", "two"]).with_faces();
    {
        let server = world.serve();
        searched(&server, 2);
        until("the faces", || faces_state(&server)["progress"]["done"] == 2);
    }
    world.worker.set_down(true);
    world.import(&["three"]);
    let server = world.serve();
    until("the reason", || {
        search_state(&server).get("waiting").is_some() && faces_state(&server).get("waiting").is_some()
    });
    for state in [search_state(&server), faces_state(&server)] {
        assert_eq!(state["waiting"]["reason"], "The photo worker cannot be reached.", "{state}");
        assert!(state["waiting"]["since"].as_str().unwrap().starts_with("20"), "{state}");
        assert_eq!(state["progress"]["done"], 2, "what was found before is kept: {state}");
        assert_eq!(state["progress"]["running"], true);
        let text = state.to_string();
        assert!(!text.contains(&world.worker.address) && !text.contains(TOKEN), "{text}");
    }
    let found = server.get("/api/v1/libraries/family/search?q=three%20men");
    assert_eq!(found.status, 200);
    assert_eq!(found.json()["items"].as_array().unwrap().len(), 2, "{}", found.json());
    // Browsing makes the thumbnail here, as without a worker.
    let id = asset_named(&server, "three.jpg");
    assert_eq!(server.get(&format!("/t/{id}/256")).status, 200);

    world.worker.set_down(false);
    searched(&server, 3);
    let state = search_state(&server);
    assert!(state.get("waiting").is_none(), "{state}");
    let did = world.helper_did();
    assert!(!did.contains("photo"), "nothing was looked at here meanwhile: {did}");
}

#[test]
fn a_photo_a_connection_breaks_on_is_sent_again_and_after_two_in_a_row_it_is_passed_over() {
    let world = World::new(&["good", "bad", "unlucky"]);
    let bad = hash_of(&photo("bad", 2020));
    let unlucky = hash_of(&photo("unlucky", 2020));
    let broke = AtomicBool::new(false);
    world.worker.answers(move |job, original| {
        if job.hash.contains(&bad) || (job.hash.contains(&unlucky) && !broke.swap(true, Ordering::SeqCst)) {
            return vec![Said::HangUp];
        }
        honest(job, original)
    });
    let server = world.serve();
    searched(&server, 2);
    a_while();
    let state = search_state(&server);
    assert_eq!(state["progress"]["passed_over"], 1, "{state}");
    assert_eq!(world.thumbnails(), 4);
    let times = ["good", "bad", "unlucky"].map(|name| world.jobs_of(name).len());
    assert_eq!(times, [1, 2, 2]);

    // It is tried again once the server starts again.
    drop(server);
    world.worker.answers(honest);
    let server = world.serve();
    searched(&server, 3);
    assert_eq!(world.thumbnails(), 6);
}

#[test]
fn a_photo_that_cannot_be_decoded_is_passed_over_at_once_and_one_that_failed_after_a_second_try() {
    let world = World::new(&["good", "broken", "failing"]);
    let broken = hash_of(&photo("broken", 2020));
    let failing = hash_of(&photo("failing", 2020));
    world.worker.answers(move |job, original| {
        let code = if job.hash.contains(&broken) {
            Code::Undecodable
        } else if job.hash.contains(&failing) {
            Code::Failed
        } else {
            return honest(job, original);
        };
        let edges = job.want.thumbnails.iter().flat_map(|t| t.edges.clone());
        let mut whats: Vec<What> = edges.map(|edge| What::Thumbnail { edge }).collect();
        whats.extend(job.want.vector.is_some().then_some(What::Vector));
        let not_made = |what| Said::Message(FromWorker::NotMade { what, code });
        whats.into_iter().map(not_made).collect()
    });
    let server = world.serve();
    searched(&server, 1);
    a_while();
    assert_eq!(search_state(&server)["progress"]["passed_over"], 2);
    let times = ["good", "broken", "failing"].map(|name| world.jobs_of(name).len());
    assert_eq!(times, [1, 1, 2]);
    assert_eq!(world.thumbnails(), 2);
}

#[test]
fn a_result_that_is_not_what_it_says_is_not_kept() {
    let world = World::new(&["one"]).with_faces();
    world.worker.answers(|job, original| {
        let said = honest(job, original);
        let spoil = |said| match said {
            Said::Made(made @ Made::Vector { .. }, _) => Said::Made(made, vec![0; 512 * 4]),
            Said::Made(made, _) => Said::Made(made, b"nothing of the kind".to_vec()),
            other => other,
        };
        said.into_iter().map(spoil).collect()
    });
    let server = world.serve();
    until("it to be passed over", || {
        search_state(&server)["progress"]["passed_over"] == 1
    });
    a_while();
    assert_eq!(world.worker.jobs().len(), 1, "this worker is not asked for it again");
    assert_eq!(world.thumbnails(), 0);
    assert_eq!(world.derived("faces"), Vec::<String>::new());
    assert_eq!(search_state(&server)["progress"]["done"], 0);
    // A person who looks gets one made here.
    let id = asset_named(&server, "one.jpg");
    assert_eq!(server.get(&format!("/t/{id}/256")).status, 200);
}

#[test]
fn nothing_is_kept_of_a_photo_that_was_purged_while_it_was_away() {
    let world = World::new(&["kept", "purged"]).with_faces();
    let purged = hash_of(&photo("purged", 2020));
    let gone = Arc::new(AtomicBool::new(false));
    let is_gone = Arc::clone(&gone);
    let hash = purged.clone();
    world.worker.answers(move |job, original| {
        while job.hash.contains(&hash) && !is_gone.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        honest(job, original)
    });
    let (server, _said) = world.serve_with(
        &["--empty-trash"],
        ",trash_empty_first_ms=300,trash_empty_every_ms=300,trash_retention_s=0",
    );
    until("the photo to be away", || world.jobs_of("purged").len() == 1);
    let id = asset_named(&server, "purged.jpg");
    let op = json!({ "op_id": "01JWRKERS00000000000000001", "op": "asset.trash", "args": { "assets": [id] } });
    let reply = server.post("/api/v1/libraries/family/ops", &op.to_string(), &[]);
    assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
    until("the purge", || {
        world.cli.files("originals").iter().filter(|f| f.contains("purged")).count() == 0
    });
    gone.store(true, Ordering::SeqCst);
    searched(&server, 1);
    until("the other's thumbnails", || world.thumbnails() == 2);
    a_while();
    let left: Vec<String> = (world.cli.files("derived").into_iter())
        .filter(|f| f.contains(&purged))
        .collect();
    assert_eq!(left, Vec::<String>::new());
    assert_eq!(world.jobs_of("purged").len(), 1);
    assert_eq!(faces_state(&server)["progress"]["total"], 1);
}

#[test]
fn a_worker_with_another_certificate_or_token_is_not_used_and_the_state_says_so() {
    let world = World::without_a_worker(&["one"]);
    let mut other = StandIn::start();
    other.offers(can());
    // The certificate of another one.
    other.fingerprint.clone_from(&world.worker.fingerprint);
    pair(&world.cli.data(), &other, 1);
    let server = world.serve();
    let reason = "The photo worker does not take this server's token, or is not the one config.toml names.";
    until("the reason", || search_state(&server)["waiting"]["reason"] == reason);
    assert_eq!(other.jobs().len(), 0);
    drop(server);

    let token = world.cli.data().with_extension("token");
    let config = std::fs::read_to_string(world.cli.data().join("config.toml")).unwrap();
    std::fs::write(
        world.cli.data().join("config.toml"),
        config.replace(&other.address, &world.worker.address),
    )
    .unwrap();
    std::fs::write(&token, "f".repeat(32)).unwrap();
    let server = world.serve();
    until("the reason", || search_state(&server)["waiting"]["reason"] == reason);
    drop(server);
    std::fs::remove_file(&token).unwrap();
    let (server, said) = world.serve_with(&[], "");
    until("the reason", || {
        search_state(&server)["waiting"]["reason"] == "The photo worker's token cannot be read; the server's log says why."
    });
    drop(server);
    let said = String::from_utf8_lossy(&said.finish()).into_owned();
    assert!(said.contains("token file"), "{said}");
    assert_eq!(world.worker.jobs().len(), 0);
}

#[test]
fn a_busy_worker_is_asked_again_and_another_one_takes_the_photos_meanwhile() {
    let world = World::new(&["one", "two"]);
    let busy = FromWorker::Error {
        code: Code::Busy,
        seconds: Some(1),
    };
    world.worker.turns_away(Some(busy.clone()));
    let server = world.serve();
    until("the reason", || {
        search_state(&server)["waiting"]["reason"] == "The photo worker is busy with another household's photos."
    });
    world.worker.turns_away(None);
    searched(&server, 2);
    drop(server);

    let second = StandIn::start();
    second.offers(can());
    pair(&world.cli.data(), &second, 1);
    world.worker.turns_away(Some(busy));
    world.import(&["three"]);
    let server = world.serve();
    searched(&server, 3);
    assert_eq!(second.jobs().len(), 1);
    let state = search_state(&server);
    assert!(state.get("waiting").is_none(), "{state}");
}

#[test]
fn a_connection_with_no_place_left_does_not_hold_up_the_one_that_has_it() {
    let names: Vec<String> = (0..6).map(|n| format!("p{n}")).collect();
    let world = World::without_a_worker(&names.iter().map(String::as_str).collect::<Vec<_>>());
    world.worker.has_places(1);
    pair(&world.cli.data(), &world.worker, 3);
    world.worker.answers(|job, original| {
        std::thread::sleep(Duration::from_millis(500));
        honest(job, original)
    });
    let server = world.serve();
    until("a photo to be away", || !world.worker.jobs().is_empty());
    let began = Instant::now();
    while world.thumbnails() < 12 {
        let state = search_state(&server);
        assert!(state.get("waiting").is_none(), "no other household has the place: {state}");
        assert!(
            began.elapsed() < Duration::from_secs(40),
            "the others were told to come in a minute"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_worker_that_does_not_read_a_type_leaves_it_to_one_that_does() {
    let world = World::new(&["one"]).without_search();
    world.worker.offers(Can {
        types: vec!["image/png".into()],
        ..can()
    });
    let second = StandIn::start();
    second.answers(|job, _| {
        let edges = job.want.thumbnails.iter().flat_map(|t| t.edges.clone());
        let unsupported = |edge| {
            Said::Message(FromWorker::NotMade {
                what: What::Thumbnail { edge },
                code: Code::Unsupported,
            })
        };
        edges.map(unsupported).collect()
    });
    let third = StandIn::start();
    pair(&world.cli.data(), &second, 1);
    pair(&world.cli.data(), &third, 1);
    let _server = world.serve();
    until("the thumbnails", || world.thumbnails() == 2);
    assert_eq!(world.worker.jobs().len(), 0);
    assert!(second.jobs().len() <= 1, "it is not asked again");
    assert_eq!(third.jobs().len(), 1);
}

#[test]
fn a_worker_that_fails_on_photo_after_photo_is_left_alone_and_another_one_does_the_work() {
    let names: Vec<String> = (0..8).map(|n| format!("p{n}")).collect();
    let world = World::new(&names.iter().map(String::as_str).collect::<Vec<_>>()).without_search();
    world.worker.answers(|job, _| {
        let edges = job.want.thumbnails.iter().flat_map(|t| t.edges.clone());
        let nonsense = |edge| {
            let made = Made::Thumbnail {
                edge,
                version: fotela_media::THUMB_VERSION,
                provisional: false,
            };
            Said::Made(made, b"no picture".to_vec())
        };
        edges.map(nonsense).collect()
    });
    // Left alone for a minute the first time, so the other one is asked meanwhile.
    let (server, said) = world.serve_with(&[], ",worker_again_ms=60000");
    until("five photos", || world.worker.jobs().len() == 5);
    a_while();
    assert_eq!(world.worker.jobs().len(), 5, "not asked any more");
    drop(server);
    let said = String::from_utf8_lossy(&said.finish()).into_owned();
    assert!(said.contains("gives results that are not what they say"), "{said}");
    assert!(!said.contains(TOKEN), "{said}");

    let second = StandIn::start();
    pair(&world.cli.data(), &second, 1);
    let _server = world.serve_with(&[], ",worker_again_ms=60000");
    until("the thumbnails", || world.thumbnails() == 16);
}

#[test]
fn a_worker_of_another_protocol_is_not_used_and_the_state_says_what_to_do() {
    let world = World::new(&["one"]);
    world.worker.turns_away(Some(FromWorker::Error {
        code: Code::Protocol,
        seconds: None,
    }));
    let server = world.serve();
    until("the reason", || {
        let reason = &search_state(&server)["waiting"]["reason"];
        reason.as_str().is_some_and(|r| r.contains("upgrade the older of the two"))
    });
    assert_eq!(world.worker.jobs().len(), 0);
}

#[test]
fn an_entry_of_workers_that_cannot_be_read_stops_serve_at_its_start() {
    let world = World::without_a_worker(&[]);
    std::fs::write(world.cli.data().join("config.toml"), "[[workers]]\naddress = \"nowhere\"\n").unwrap();
    let run = world.cli.run(&["serve", "--port", "0"]);
    assert_ne!(run.code, 0);
    assert!(
        run.stderr.contains("config.toml cannot be read") && run.stderr.contains("[[workers]]"),
        "{}",
        run.stderr
    );
}

/// What the photos were looked at for, as (version, photo), as often as they were: the faces and the
/// search vectors asked of these workers.
fn looked_for(workers: [&StandIn; 2]) -> Vec<(String, String)> {
    let versions = |job: &Job| {
        let vector = job.want.vector.as_ref().map(|v| v.identity.clone());
        job.want.faces.clone().into_iter().chain(vector).collect::<Vec<_>>()
    };
    let mut looked: Vec<(String, String)> = (workers.into_iter().flat_map(StandIn::jobs))
        .flat_map(|job| versions(&job).into_iter().map(move |version| (version, job.hash.clone())))
        .collect();
    looked.sort();
    looked
}

#[test]
fn upgrading_one_of_two_workers_describes_no_photo_again() {
    let world = World::new(&["one", "two", "three"]).with_faces();
    let second = StandIn::start();
    second.offers(can());
    pair(&world.cli.data(), &second, 1);
    let upload = |server: &Server, name: &str| {
        let named = format!("{name}.jpg");
        let reply = server.post_bytes(
            "/api/v1/libraries/family/uploads",
            &photo(name, 2020),
            &[("Fotela-Name", &named)],
        );
        assert!((200..300).contains(&reply.status), "{}", String::from_utf8_lossy(&reply.body));
    };
    let looked_at = |server: &Server, photos: u64| {
        searched(server, photos);
        until("the faces", || {
            let progress = &faces_state(server)["progress"];
            progress["done"] == photos && progress["running"] == false
        });
    };
    #[track_caller]
    fn once_each(looked: &[(String, String)], version: &str, photos: usize) {
        let mut of: Vec<&str> = (looked.iter().filter(|(v, _)| v == version))
            .map(|(_, photo)| photo.as_str())
            .collect();
        assert_eq!(of.len(), photos, "{version}: {looked:#?}");
        of.dedup();
        assert_eq!(of.len(), photos, "one was looked at twice for {version}");
    }

    // One of the two is upgraded while the server runs.
    let server = world.serve();
    looked_at(&server, 3);
    world.worker.offers(upgraded());
    upload(&server, "four");
    looked_at(&server, 4);
    drop(server);

    // And it is the first to answer when the server starts again. It makes the vectors of the model
    // in use, and the faces wait for the other one.
    second.set_down(true);
    let server = world.serve();
    upload(&server, "five");
    searched(&server, 5);
    a_while();
    let faces = faces_state(&server);
    assert_eq!(faces["progress"]["done"], 4, "{faces}");
    assert_eq!(faces["waiting"]["reason"], "The photo worker cannot be reached.", "{faces}");
    second.set_down(false);
    looked_at(&server, 5);
    let looked = looked_for([&world.worker, &second]);
    once_each(&looked, IDENTITY, 5);
    once_each(&looked, FACES, 5);
    assert_eq!(looked.len(), 10, "nothing under another version: {looked:#?}");
    assert_eq!(server.get("/api/v1/libraries/family/search?q=three%20men").status, 200);

    // Once the other is upgraded too, faces are looked for again, once; search follows the helper here,
    // which is as it was. A new photo has the server connect, and learn of it: the connections it had
    // are closed by now.
    a_while();
    second.offers(upgraded());
    upload(&server, "six");
    until("the faces of the new version", || {
        let looked = looked_for([&world.worker, &second]);
        looked.iter().filter(|(version, _)| version == NEW_FACES).count() == 6
    });
    looked_at(&server, 6);
    a_while();
    let looked = looked_for([&world.worker, &second]);
    once_each(&looked, NEW_FACES, 6);
    once_each(&looked, FACES, 5);
    once_each(&looked, IDENTITY, 6);
}

#[test]
fn a_photo_no_worker_reads_is_passed_over_and_not_waited_for_for_ever() {
    let world = World::new(&["one"]).with_faces();
    world.worker.offers(Can {
        types: vec!["image/png".into()],
        ..can()
    });
    let server = world.serve();
    until("search to give up on it", || {
        search_state(&server)["progress"]["passed_over"] == 1
    });
    until("faces to be done", || faces_state(&server)["progress"]["running"] == false);
    assert_eq!(search_state(&server)["progress"]["running"], false);
    assert_eq!(world.worker.jobs().len(), 0);
    // Shown as without workers: made here when somebody looks.
    let id = asset_named(&server, "one.jpg");
    assert_eq!(server.get(&format!("/t/{id}/256")).status, 200);
}

#[test]
fn a_photo_only_a_worker_that_is_away_may_read_waits_and_the_state_says_why() {
    let world = World::new(&["one"]).with_faces();
    world.worker.offers(Can {
        types: vec!["image/png".into()],
        ..can()
    });
    let away = StandIn::start();
    away.offers(can());
    away.set_down(true);
    pair(&world.cli.data(), &away, 1);
    let server = world.serve();
    for state in [search_state, faces_state] {
        until("the reason", || {
            state(&server)["waiting"]["reason"] == "The photo worker cannot be reached."
        });
    }
    assert_eq!(search_state(&server)["progress"]["passed_over"], 0);
    away.set_down(false);
    searched(&server, 1);
    assert_eq!((world.worker.jobs().len(), away.jobs().len()), (0, 1));
}

#[test]
fn several_connections_have_several_photos_at_once_and_none_twice() {
    let names: Vec<String> = (0..12).map(|n| format!("p{n}")).collect();
    let world = World::without_a_worker(&names.iter().map(String::as_str).collect::<Vec<_>>());
    pair(&world.cli.data(), &world.worker, 3);
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(0)));
    let (at_once, highest) = (Arc::clone(&now), Arc::clone(&most));
    world.worker.answers(move |job, original| {
        let n = at_once.fetch_add(1, Ordering::SeqCst) + 1;
        let mut most = highest.lock().unwrap();
        *most = n.max(*most);
        drop(most);
        std::thread::sleep(Duration::from_millis(200));
        at_once.fetch_sub(1, Ordering::SeqCst);
        honest(job, original)
    });
    let server = world.serve();
    searched(&server, 12);
    assert_eq!(*most.lock().unwrap(), 3);
    let mut hashes: Vec<String> = world.worker.jobs().into_iter().map(|j| j.hash).collect();
    hashes.sort();
    hashes.dedup();
    assert_eq!((hashes.len(), world.worker.jobs().len()), (12, 12));
}

/// The real `fotela-worker`: in `FOTELA_WORKER_DIR`, or else beside the `fotela` that is tested.
struct Real {
    child: std::process::Child,
    address: String,
}

impl Drop for Real {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn worker_program() -> Option<std::path::PathBuf> {
    let beside = Path::new(env!("CARGO_BIN_EXE_fotela")).parent().unwrap().to_owned();
    let dir = std::env::var_os("FOTELA_WORKER_DIR").map_or(beside, Into::into);
    let program = dir.join("fotela-worker");
    if program.is_file() {
        return Some(program);
    }
    let promised = std::env::var("FOTELA_TEST_WORKER").is_ok_and(|v| v == "works");
    assert!(!promised, "FOTELA_TEST_WORKER promises {}", program.display());
    eprintln!("fotela-worker: NOT TESTED ({} is not there)", program.display());
    None
}

impl Real {
    /// Starts it, and names it in the `config.toml` of `data`, as its pairing code says.
    fn start(program: &Path, folder: &Path, data: &Path) -> Real {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let added = Command::new(program)
            .args(["household", "add", "home", "--data"])
            .arg(folder)
            .output()
            .unwrap();
        let said = String::from_utf8(added.stdout).unwrap();
        let code = said.trim().strip_prefix("pairing code: fw1.").expect("a pairing code");
        let (token, fingerprint) = code.split_once('.').unwrap();
        let mut command = Command::new(program);
        command.args(["serve", "--listen", "127.0.0.1:0", "--data"]).arg(folder);
        if let Some(models) = std::env::var_os("FOTELA_SEARCH_MODELS") {
            command.arg("--models").arg(models);
        }
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let address = line.trim().strip_prefix("fotela-worker: listening on ").unwrap().to_owned();
        std::fs::write(data.with_extension("token"), token).unwrap();
        let text = format!(
            "\n[[workers]]\naddress = {address:?}\nfingerprint = {fingerprint:?}\ntoken_file = {:?}\n",
            data.with_extension("token")
        );
        let config = data.join("config.toml");
        let before = std::fs::read_to_string(&config).unwrap_or_default();
        std::fs::write(config, before + &text).unwrap();
        Real { child, address }
    }
}

/// Every file below `root` with its bytes.
fn contents(root: &Path, keep: impl Fn(&str) -> bool) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<String> = list(root).into_iter().filter(|f| keep(f)).collect();
    files.sort();
    files
        .into_iter()
        .map(|f| (f.clone(), std::fs::read(root.join(&f)).unwrap()))
        .collect()
}

/// The vectors of `family` under `identity`, by the photo's hash: a table keeps them in the order
/// they came in.
fn vectors(data: &Path, identity: &str, dim: usize) -> std::collections::BTreeMap<Vec<u8>, Vec<u8>> {
    let folder = data.join(format!("derived/family/vectors-{identity}"));
    let (rows, table) = (
        std::fs::read(folder.join("rows")).unwrap(),
        std::fs::read(folder.join("vectors")).unwrap(),
    );
    let (rows, _) = rows[64..].as_chunks::<36>();
    (rows.iter().zip(table[64..].chunks_exact(dim * 4)))
        .filter(|(row, _)| row[32] == 1)
        .map(|(row, vector)| (row.to_vec(), vector.to_vec()))
        .collect()
}

#[test]
fn a_library_indexed_by_a_worker_equals_one_indexed_here() {
    let Some(program) = worker_program() else { return };
    let works = |name: &str| std::env::var(name).is_ok_and(|v| v.split(',').any(|p| p == "works" || p.ends_with("=works")));
    // Said to work: the same two helpers for the library indexed here and for the worker.
    let (faces, search) = (works("FOTELA_TEST_FACES"), works("FOTELA_TEST_SEARCH"));
    if !faces || !search {
        eprintln!("faces and vectors of a real worker: NOT TESTED without FOTELA_TEST_FACES and FOTELA_TEST_SEARCH");
    }

    let cli = Cli::new();
    for known in &fotela_media::faces::KNOWN_FACES {
        cli.write(&format!("faces/{}", known.file), known.jpeg);
    }
    let turned = JpegSpec {
        orientation: Some(6),
        ..Default::default()
    };
    cli.write("turned.jpg", &photo_jpeg(&turned, 1600, 400));
    cli.write("wide.png", &fotela_media::testkit::picture_png(b"", 1500, 200));
    cli.write("photo.dng", fotela_media::raw::KNOWN_DNG);
    cli.import().ok();
    if faces {
        cli.run(&["debug", "op", "--library", "family", "faces.enable", r#"{"value":true}"#])
            .ok();
    }
    if search {
        // The pack as `fotela-search install` leaves it.
        let models = cli.data().join("db/models");
        std::fs::create_dir_all(&models).unwrap();
        let from = Path::new(&std::env::var_os("FOTELA_SEARCH_MODELS").unwrap()).join("eg2q8");
        std::os::unix::fs::symlink(from, models.join("eg2q8")).unwrap();
    }
    // The same library again, for the worker.
    let there = cli.dir.path().join("there");
    let copied = std::process::Command::new("cp")
        .args(["-R", "-p"])
        .args([cli.data(), there.clone()])
        .status();
    assert!(copied.unwrap().success());
    let truth = |data: &Path| {
        (
            contents(&data.join("originals"), |_| true),
            contents(&data.join("meta"), |_| true),
        )
    };
    let before = truth(&there);

    let tuning = format!("{TUNING},worker_idle_ms=10000");
    let env = |data: &Path| {
        vec![
            ("FOTELA_DEBUG_TUNING".to_owned(), tuning.clone().into()),
            ("FOTELA_DATA".to_owned(), data.as_os_str().to_owned()),
        ]
    };
    let serve = |data: &Path| {
        let env = env(data);
        let env: Vec<(&str, &OsStr)> = env
            .iter()
            .map(|(k, v): &(String, std::ffi::OsString)| (k.as_str(), v.as_os_str()))
            .collect();
        Server::start_plain(&cli, &env).0
    };
    let finished = |server: &Server| {
        let began = Instant::now();
        loop {
            let (f, s) = (faces_state(server), search_state(server));
            let left = |p: &Value| p["running"] == true || p["done"] == 0;
            if (!faces || !left(&f["progress"])) && (!search || (s["ready"] == true && !left(&s["progress"]))) {
                return;
            }
            assert!(began.elapsed() < Duration::from_secs(300), "not finished: {f} {s}");
            std::thread::sleep(Duration::from_millis(200));
        }
    };

    // Here: the thumbnails made as somebody looks, the rest in the background.
    let here = serve(&cli.data());
    let mut shown = 0;
    for (id, _) in cli.assets() {
        for edge in [256, 1440] {
            let reply = here.get(&format!("/t/{id}/{edge}"));
            shown += usize::from(reply.status == 200);
        }
    }
    finished(&here);
    drop(here);

    let folder = cli.dir.path().join("worker");
    let worker = Real::start(&program, &folder, &there);
    let server = serve(&there);
    let thumbnail = |f: &str| f.split('/').nth(1).is_some_and(|k| k.starts_with("thumb"));
    let of_photos = |data: &Path| contents(&data.join("derived"), thumbnail);
    let ours = of_photos(&cli.data());
    let names = |of: &[(String, Vec<u8>)]| of.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert!(ours.len() >= 12 && shown >= ours.len(), "{shown} shown: {:?}", names(&ours));
    // By their names alone: a file still being written is renamed before it can be read.
    until("the worker's thumbnails", || {
        let mut made = list(&there.join("derived"));
        made.retain(|f| thumbnail(f));
        made.sort();
        made == names(&ours)
    });
    finished(&server);
    drop(server);
    assert!(!worker.address.is_empty());
    let theirs = of_photos(&there);
    assert_eq!(names(&theirs), names(&ours));
    assert!(theirs == ours, "a thumbnail differs in its bytes");
    if faces {
        let kept = |data: &Path| {
            contents(&data.join("derived"), |f| {
                f.split('/').nth(1).is_some_and(|k| k.starts_with("faces"))
            })
        };
        let (theirs, ours) = (kept(&there), kept(&cli.data()));
        assert!(ours.len() >= 4);
        assert_eq!(names(&theirs), names(&ours));
        assert!(theirs == ours, "the faces of a photo differ");
    }
    if search {
        let (theirs, ours) = (vectors(&there, IDENTITY, 512), vectors(&cli.data(), IDENTITY, 512));
        assert!(ours.len() >= 6);
        assert!(theirs == ours, "a vector differs");
    }
    assert!(truth(&there) == before, "the originals or the records changed");
}
