//! The front against a stand-in for the process that decodes: a shell script that answers with the
//! photo it was given, its own number and what else is in its folder.

use super::*;
use fotela_job::{Made, TURN, Want};
use std::path::Path;

#[path = "../../tests/client.rs"]
mod client;
use client::{Client, job};

/// `$0` is a file of what is started and what is done.
const STAND_IN: &str = r#"echo "start $$" >> "$0"
    while IFS= read -r line; do
      photo=$(cat original)
      others=$(ls -A | grep -vc '^original$')
      echo "job $photo" >> "$0"
      case "$photo" in
        hang*) sleep 300 ;;
        slow*) sleep 1.5 ;;
        crash*) exit 1 ;;
        other*) echo '{"message":"made","result":{"kind":"faces","version":"another"},"bytes":1}'; printf x ;;
        words*) echo 'marked words' ;;
        early*) echo '{"message":"done"}' ;;
        big*)
          echo '{"message":"made","result":{"kind":"faces","version":"stand-1"},"bytes":16000000}'
          head -c 16000000 /dev/zero
          echo '{"message":"done"}'
          continue ;;
        last*)
          echo '{"message":"not_made","what":{"kind":"faces"},"code":"failed"}'
          echo '{"message":"done","leave":true}'
          continue ;;
      esac
      echo left > "left-$photo"
      said="$photo $$ $others"
      echo "{\"message\":\"made\",\"result\":{\"kind\":\"faces\",\"version\":\"stand-1\"},\"bytes\":${#said}}"
      printf %s "$said"
      echo '{"message":"done"}'
    done"#;

struct World {
    dir: tempfile::TempDir,
    address: String,
    front: Arc<Front>,
}

impl World {
    fn new(places: Places) -> World {
        World::with(places, PATIENCE)
    }

    fn with(places: Places, patience: Patience) -> World {
        crate::session::adopt().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        let program = Program {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), STAND_IN.into(), dir.path().join("log").into()],
            scratch,
        };
        let can = Can {
            types: vec!["image/jpeg".into()],
            max_bytes: 1000,
            faces: vec!["stand-1".into()],
            ..Default::default()
        };
        let identity = Identity::load_or_make(dir.path()).unwrap();
        let front = Front::new(&identity, dir.path().to_path_buf(), program, can, places, patience).unwrap();
        let front = Arc::new(front);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let on = front.clone();
        std::thread::spawn(move || serve(&listener, &on));
        World { dir, address, front }
    }

    fn household(&self, name: &str) -> String {
        households::add(self.dir.path(), name).unwrap()
    }

    fn client(&self, token: &str) -> Client {
        Client::welcome(&self.address, token).0
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }

    fn until(&self, what: &str, is: impl Fn() -> bool) {
        let began = Instant::now();
        while !is() {
            assert!(began.elapsed() < Duration::from_secs(20), "not {what}: {}", self.log());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn scratch(&self) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(self.dir.path().join("scratch")).unwrap();
        entries.map(|e| e.unwrap().path()).collect()
    }
}

fn faces() -> Want {
    Want {
        faces: Some("stand-1".into()),
        ..Default::default()
    }
}

/// What the stand-in says of `photo`: the photo itself, its process and how many other files there were.
fn ask(client: &mut Client, photo: &str) -> (String, String, String) {
    let said = client.ask(&job("image/jpeg", photo.as_bytes(), faces()), photo.as_bytes());
    let made = client::made(&said);
    assert_eq!(made.len(), 1, "{said:?}");
    let text = String::from_utf8(made[0].1.to_vec()).unwrap();
    let mut words = text.split(' ').map(str::to_owned);
    (words.next().unwrap(), words.next().unwrap(), words.next().unwrap())
}

fn error(said: Option<(FromWorker, Vec<u8>)>) -> (Code, Option<u32>) {
    match said {
        Some((FromWorker::Error { code, seconds }, _)) => (code, seconds),
        other => panic!("{other:?}"),
    }
}

#[test]
fn two_households_get_only_their_own_results() {
    let w = World::new(Places::new(2, 1, TURN));
    let tokens = [w.household("one"), w.household("two")];
    std::thread::scope(|s| {
        for (i, token) in tokens.iter().enumerate() {
            let w = &w;
            s.spawn(move || {
                let mut client = w.client(token);
                let mut processes = std::collections::BTreeSet::new();
                for n in 0..40 {
                    let photo = format!("photo-{i}-{n}");
                    let (got, process, others) = ask(&mut client, &photo);
                    assert_eq!((got, others.as_str()), (photo, "0"), "nothing of the photo before is left");
                    processes.insert(process);
                }
                assert_eq!(processes.len(), 1, "one process for one household's photos");
            });
        }
    });
    assert_eq!(w.log().matches("start").count(), 2, "each its own");
}

#[test]
fn a_place_is_another_process_with_an_empty_folder_for_the_next_household() {
    let w = World::new(Places::new(1, 1, TURN));
    let (one, two) = (w.household("one"), w.household("two"));
    let mut first = w.client(&one);
    let (_, process, _) = ask(&mut first, "first");
    let folder = w.scratch();
    assert_eq!(folder.len(), 1);
    // Two is told when to ask again, and is not told who is there.
    let (_, busy) = Client::hello(&w.address, &two);
    assert_eq!(
        busy,
        FromWorker::Error {
            code: Code::Busy,
            seconds: Some(10)
        }
    );
    drop(first);
    w.until("a free place", || w.scratch().is_empty());
    w.until("a place given back", || {
        matches!(Client::hello(&w.address, &two).1, FromWorker::Welcome(_))
    });
    w.until("a free place", || w.scratch().is_empty());
    let mut second = loop {
        if let (client, FromWorker::Welcome(_)) = Client::hello(&w.address, &two) {
            break client;
        }
    };
    let (_, other, others) = ask(&mut second, "second");
    assert_ne!(process, other);
    assert_eq!(others, "0");
    assert_ne!(w.scratch(), folder);
}

#[test]
fn ten_photos_are_not_kept_waiting_by_thousands() {
    let w = World::new(Places::new(1, 1, Duration::from_millis(300)));
    let (many, few) = (w.household("many"), w.household("few"));
    let stop = std::sync::atomic::AtomicBool::new(false);
    let done = std::sync::atomic::AtomicUsize::new(0);
    use std::sync::atomic::Ordering::SeqCst;
    std::thread::scope(|s| {
        let (w, stop, done) = (&w, &stop, &done);
        s.spawn(move || {
            while !stop.load(SeqCst) {
                let (mut client, FromWorker::Welcome(_)) = Client::hello(&w.address, &many) else {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                while !stop.load(SeqCst) {
                    let said = client.ask(&job("image/jpeg", b"many", faces()), b"many");
                    match said.last() {
                        Some((FromWorker::Done { leave }, _)) => {
                            done.fetch_add(1, SeqCst);
                            if *leave {
                                // Said, and then so.
                                assert!(client.hear().is_none());
                                break;
                            }
                        }
                        // The turn ran out between two jobs.
                        Some((FromWorker::Error { code: Code::Busy, .. }, _)) => break,
                        other => panic!("{other:?}"),
                    }
                }
            }
        });
        w.until("busy with the many", || done.load(SeqCst) > 5);
        let (mut left, began) = (10, Instant::now());
        while left > 0 {
            assert!(began.elapsed() < Duration::from_secs(20), "{left} left");
            let (mut client, FromWorker::Welcome(_)) = Client::hello(&w.address, &few) else {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            };
            ask(&mut client, "few");
            left -= 1;
        }
        let before = done.load(SeqCst);
        w.until("the many going on", || done.load(SeqCst) > before);
        stop.store(true, SeqCst);
    });
}

#[test]
fn a_household_that_asks_for_nothing_gives_its_place_to_one_that_waits() {
    let w = World::new(Places::new(1, 1, Duration::from_millis(200)));
    let (one, two) = (w.household("one"), w.household("two"));
    let mut idle = w.client(&one);
    assert!(matches!(Client::hello(&w.address, &two).1, FromWorker::Error { .. }));
    assert_eq!(error(idle.hear()), (Code::Busy, Some(1)));
    assert!(idle.hear().is_none());
    w.until("two's turn", || {
        matches!(Client::hello(&w.address, &two).1, FromWorker::Welcome(_))
    });
}

#[test]
fn an_unknown_token_starts_no_process() {
    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    let photo = job("image/jpeg", b"photo", faces());
    for wrong in ["", "00112233445566778899aabbccddeeff", "one", &token.to_uppercase()] {
        let (mut client, answer) = Client::hello(&w.address, wrong);
        assert_eq!(error(Some((answer, vec![]))), (Code::Refused, None), "{wrong}");
        assert!(client.ask(&photo, b"photo").is_empty());
    }
    // Something else than who asks.
    for line in ["{}\n", "marked words\n", "{\"message\":\"done\"}\n"] {
        let mut client = Client::open(&w.address);
        client.send(line.as_bytes());
        assert_eq!(error(client.hear()), (Code::Refused, None), "{line}");
    }
    let mut client = Client::open(&w.address);
    assert_eq!(error(client.ask(&photo, b"photo").pop()), (Code::Refused, None));
    assert_eq!(w.log(), "", "no process");
    // And none before the first photo.
    let _known = w.client(&token);
    assert_eq!(w.log(), "");
}

#[test]
fn a_removed_household_is_cut_off_at_once() {
    let w = World::new(Places::new(3, 1, TURN));
    let (idle, busy, stays) = (w.household("idle"), w.household("busy"), w.household("stays"));
    let mut idle_one = w.client(&idle);
    ask(&mut idle_one, "photo");
    let mut stays_on = w.client(&stays);
    let mut busy_one = w.client(&busy);
    let photo = job("image/jpeg", b"hang", faces());
    busy_one.say(&ToWorker::Job(photo));
    busy_one.send(b"hang");
    w.until("working", || w.log().contains("job hang"));
    let began = Instant::now();
    for name in ["idle", "busy"] {
        households::remove(w.dir.path(), name).unwrap();
    }
    for client in [&mut idle_one, &mut busy_one] {
        assert_eq!(error(client.hear()), (Code::Refused, None));
        assert!(client.hear().is_none());
    }
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    w.until("cleared", || w.scratch().is_empty());
    for token in [&idle, &busy] {
        assert_eq!(error(Some((Client::hello(&w.address, token).1, vec![]))).0, Code::Refused);
    }
    ask(&mut stays_on, "photo");
}

#[test]
fn a_client_that_leaves_in_the_middle_of_a_photo_ends_the_work_and_frees_the_place() {
    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    for (n, goodbye) in [false, true].into_iter().enumerate() {
        let mut client = w.client(&token);
        client.say(&ToWorker::Job(job("image/jpeg", b"hang", faces())));
        client.send(b"hang");
        w.until("working", || w.log().matches("job hang").count() == n + 1);
        let began = Instant::now();
        // Closed, or the encrypted goodbye alone, with the connection under it still open.
        let kept = goodbye.then(|| {
            client.0.get_mut().conn.send_close_notify();
            client.send(b"");
            client
        });
        w.until("cleared", || w.scratch().is_empty() && lock(&w.front.open).all == 0);
        assert!(began.elapsed() < Duration::from_secs(5), "{goodbye}: {:?}", began.elapsed());
        drop(kept);
    }
    // The next job already there is no goodbye, and is done after this one.
    let mut client = w.client(&token);
    let photo = job("image/jpeg", b"slow", faces());
    for _ in 0..2 {
        client.say(&ToWorker::Job(photo.clone()));
        client.send(b"slow");
    }
    let done = (0..4)
        .filter(|_| matches!(client.hear(), Some((FromWorker::Done { .. }, _))))
        .count();
    assert_eq!(done, 2);
}

#[test]
fn a_photo_that_is_not_the_one_announced_or_is_too_large_is_not_worked_on() {
    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    let mut announced = job("image/jpeg", b"photo", faces());
    let next = || {
        w.until("a free place", || lock(&w.front.open).all == 0);
        w.client(&token)
    };
    assert_eq!(error(next().ask(&announced, b"PHOTO").pop()), (Code::WrongHash, None));
    announced.bytes = 1001;
    assert_eq!(error(next().ask(&announced, b"photo").pop()), (Code::TooLarge, None));
    announced.bytes = 5;
    announced.want = Want::default();
    assert_eq!(error(next().ask(&announced, b"photo").pop()), (Code::Refused, None));
    assert!(!w.log().contains("job"), "{}", w.log());
}

#[test]
fn a_process_that_ends_or_says_what_was_not_asked_ends_the_session_and_its_words_go_no_further() {
    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    for photo in ["crash", "other", "words", "early"] {
        w.until("a free place", || lock(&w.front.open).all == 0);
        let mut client = w.client(&token);
        ask(&mut client, "good");
        let said = client.ask(&job("image/jpeg", photo.as_bytes(), faces()), photo.as_bytes());
        assert_eq!(said.len(), 1, "{photo}: {said:?}");
        assert_eq!(error(said.into_iter().next()), (Code::Failed, None), "{photo}");
        assert!(client.hear().is_none());
    }
}

#[test]
fn a_photo_that_stops_coming_a_job_that_takes_too_long_and_a_long_silence_end_the_connection() {
    let w = World::with(
        Places::new(1, 1, TURN),
        Patience {
            idle: Duration::from_millis(900),
            silent: Duration::from_millis(400),
            job: Duration::from_millis(1500),
        },
    );
    let token = w.household("one");
    let next = || {
        w.until("a free place", || lock(&w.front.open).all == 0);
        w.client(&token)
    };
    let mut stops = next();
    stops.say(&ToWorker::Job(job("image/jpeg", b"photo", faces())));
    stops.send(b"pho");
    assert_eq!(error(stops.hear()), (Code::Failed, None));
    let mut stops = next();
    stops.send(b"{\"message\"");
    assert_eq!(error(stops.hear()), (Code::Failed, None));
    assert_eq!(
        error(next().ask(&job("image/jpeg", b"hang", faces()), b"hang").pop()),
        (Code::Failed, None)
    );
    assert!(next().hear().is_none(), "nothing asked");
    // A byte now and then does not keep it for ever.
    let mut drips = next();
    let began = Instant::now();
    drips.say(&ToWorker::Job(job("image/jpeg", &[7; 500], faces())));
    while lock(&w.front.open).all > 0 {
        assert!(began.elapsed() < Duration::from_secs(20));
        drips.send(&[7]);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Reads a little of what comes now and then, as over a very slow line, until `w` has cleared the
/// place: how long that took, and what was read.
fn drip(w: &World, client: &mut Client) -> (Duration, Vec<u8>) {
    client.say(&ToWorker::Job(job("image/jpeg", b"big", faces())));
    client.send(b"big");
    w.until("working", || w.log().contains("job big"));
    let (began, mut read) = (Instant::now(), Vec::new());
    while !w.scratch().is_empty() {
        assert!(began.elapsed() < Duration::from_secs(20), "still there");
        let mut some = [0; 2000];
        let n = client.0.get_mut().read(&mut some).unwrap_or(0);
        read.extend_from_slice(&some[..n]);
        std::thread::sleep(Duration::from_millis(50));
    }
    (began.elapsed(), read)
}

#[test]
fn a_client_that_takes_its_results_very_slowly_keeps_no_place_and_is_cut_off_when_removed() {
    let patience = Patience {
        job: Duration::from_secs(2),
        ..PATIENCE
    };
    let w = World::with(Places::new(1, 1, TURN), patience);
    let token = w.household("one");
    let (took, _) = drip(&w, &mut w.client(&token));
    assert!(took < Duration::from_secs(5), "{took:?}");

    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    let mut client = w.client(&token);
    households::remove(w.dir.path(), "one").unwrap();
    // Before the household is looked up again.
    let (took, mut read) = drip(&w, &mut client);
    assert!(took < Duration::from_secs(5), "{took:?}");
    // What was cut short is not made whole by words that come after it.
    let _ = client.0.read_to_end(&mut read);
    let line = read.iter().position(|b| *b == b'\n').unwrap();
    let rest = &read[line + 1..];
    assert!(rest.len() < 16_000_000 && rest.iter().all(|b| *b == 0), "{}", rest.len());

    // One that takes them at once gets them whole.
    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    let mut client = w.client(&token);
    for _ in 0..2 {
        let said = client.ask(&job("image/jpeg", b"big", faces()), b"big");
        assert_eq!(client::made(&said)[0].1.len(), 16_000_000);
    }
}

#[test]
fn a_household_whose_connection_was_lost_gets_its_place_back_soon() {
    // Unused for a quarter of a turn: 200 ms.
    let w = World::new(Places::new(1, 1, Duration::from_millis(800)));
    let token = w.household("one");
    let mut lost = w.client(&token);
    ask(&mut lost, "photo");
    let began = Instant::now();
    w.until("a place again", || {
        matches!(Client::hello(&w.address, &token).1, FromWorker::Welcome(_))
    });
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

#[test]
fn a_type_that_is_not_offered_is_refused_before_it_is_received() {
    let w = World::new(Places::new(1, 1, TURN));
    let token = w.household("one");
    let mut client = w.client(&token);
    client.say(&ToWorker::Job(job("video/mp4", b"photo", faces())));
    assert_eq!(error(client.hear()), (Code::Unsupported, None));
    assert_eq!(w.log(), "", "no process");
}

#[test]
fn a_process_that_has_to_be_started_again_ends_the_connection_after_its_photo() {
    let w = World::new(Places::new(1, 1, TURN));
    let mut client = w.client(&w.household("one"));
    let said = client.ask(&job("image/jpeg", b"last", faces()), b"last");
    assert_eq!(said.last().unwrap().0, FromWorker::Done { leave: true });
    assert!(client.hear().is_none());
}

#[test]
fn connections_that_say_no_token_leave_a_place_for_a_household() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let mut open = Open::default();
    let mut ends = Vec::new();
    let mut admit = |open: &mut Open, peer: u32| {
        ends.push(TcpStream::connect(address).unwrap());
        open.admit(IpAddr::from(peer.to_be_bytes()), listener.accept().unwrap().0)
    };
    for peer in 0..4 {
        for _ in 0..UNKNOWN {
            assert!(admit(&mut open, peer).is_some());
        }
        assert!(admit(&mut open, peer).is_none(), "one address has its own limit");
    }
    let household = admit(&mut open, 1000).expect("a place when all are taken");
    assert_eq!(open.unknown.len(), UNKNOWN_IN_ALL);
    let ended = |tcp: &TcpStream| {
        tcp.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        matches!((&mut &*tcp).read(&mut [0]), Ok(0))
    };
    assert!(ended(&ends[0]) && !ended(&ends[1]) && !ended(ends.last().unwrap()));
    open.known(household);
    assert_eq!(open.unknown.len(), UNKNOWN_IN_ALL - 1);
}

#[test]
fn what_is_written_of_a_job_names_the_household_and_nothing_of_the_photo() {
    let mut photo = job("image/jpeg", b"marked", faces());
    photo.hash = "ab".repeat(32);
    let log = Log::new("smith", &photo).text;
    assert!(log.contains("of smith: faces, 6 bytes"), "{log}");
    assert!(!log.contains("abab"), "{log}");
    let made = Made::Faces { version: "v".into() };
    assert_eq!(made.what(), What::Faces);
    assert!(Path::new(&log).extension().is_none());
}
