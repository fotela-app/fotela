//! `fotela-search serve --listen --shared` as fotela reaches it: the real program, asked through
//! fotela's own client. What needs the model itself needs the real pack (`FOTELA_SEARCH_MODELS`);
//! without it those tests say NOT TESTED. The queue, the refusals and the mix-ups are tested with a
//! stand-in in `src/shared/tests.rs`.

use fotela_media::remote::{Pairing, Trouble};
use fotela_media::search::{KNOWN, SearchHelper};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_fotela-search");

/// A shared helper listening, ended when dropped.
struct Front {
    child: Child,
    address: String,
    models: tempfile::TempDir,
    /// Everything it and its model process printed.
    said: Arc<Mutex<String>>,
}

impl Drop for Front {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Front {
    fn with(models: tempfile::TempDir) -> Front {
        let mut child = Command::new(PROGRAM)
            .args(["serve", "--listen", "127.0.0.1:0", "--shared", "--models"])
            .arg(models.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let said = Arc::new(Mutex::new(String::new()));
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut first = String::new();
        out.read_line(&mut first).unwrap();
        let pipes: [Box<dyn BufRead + Send>; 2] = [Box::new(out), Box::new(BufReader::new(child.stderr.take().unwrap()))];
        for pipe in pipes {
            let said = said.clone();
            std::thread::spawn(move || {
                for line in pipe.lines().map_while(Result::ok) {
                    said.lock().unwrap().push_str(&(line + "\n"));
                }
            });
        }
        let address = first.trim().strip_prefix("fotela-search: listening on ").unwrap().to_owned();
        Front {
            child,
            address,
            models,
            said,
        }
    }

    fn said(&self) -> String {
        self.said.lock().unwrap().clone()
    }

    fn command(&self, args: &[&str]) -> (bool, String) {
        let ran = Command::new(PROGRAM)
            .args(args)
            .arg("--models")
            .arg(self.models.path())
            .output()
            .unwrap();
        (ran.status.success(), String::from_utf8(ran.stdout).unwrap())
    }

    /// The household `label`, added as an operator does, as fotela pairs with it.
    fn household(&self, label: &str) -> SearchHelper {
        let (added, said) = self.command(&["household", "add", label]);
        assert!(added);
        let code = said.trim().strip_prefix("pairing code: ").unwrap();
        SearchHelper::remote(Pairing::new(&self.address, code).unwrap(), Path::new("/unused"))
    }

    /// Every file it keeps but the pack, read whole.
    fn files(&self) -> String {
        let mut all = String::new();
        let mut folders = vec![self.models.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_symlink() {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else {
                    all.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
                }
            }
        }
        all
    }
}

#[test]
fn each_household_has_a_code_of_its_own_and_the_helpers_own_token_opens_nothing() {
    let front = Front::with(tempfile::tempdir().unwrap());
    let (one, two) = (front.household("one"), front.household("two"));
    let hello = one.hello().unwrap();
    assert_eq!((hello.shared, hello.max_characters), (true, Some(100)));
    assert!(!hello.packs[0].installed);
    let failure = one.works("eg2").unwrap_err();
    assert_eq!(failure.trouble, None, "{failure}");
    assert!(failure.message.contains("not installed"), "{failure}");
    assert_eq!(front.command(&["household", "list"]).1, "one\ntwo\n");
    assert!(!front.command(&["household", "add", "one"]).0, "a name is used once");

    let (paired, own) = front.command(&["pair"]);
    assert!(paired);
    let own = own.trim().strip_prefix("pairing code: ").unwrap().to_owned();
    let own = SearchHelper::remote(Pairing::new(&front.address, &own).unwrap(), Path::new("/unused"));
    assert_eq!(own.hello().unwrap_err().trouble, Some(Trouble::NotPaired));

    assert!(front.command(&["household", "remove", "one"]).0);
    assert_eq!(one.hello().unwrap_err().trouble, Some(Trouble::NotPaired));
    assert!(two.hello().is_ok());
    // What would change the model for everybody is refused, not done.
    assert!(two.remove("eg2").unwrap_err().message.contains("search texts only"));
}

/// The folders of the packs installed in `FOTELA_SEARCH_MODELS`; none, said, when there are none
/// and they were not promised.
fn packs() -> Vec<PathBuf> {
    let promised = std::env::var("FOTELA_TEST_SEARCH").is_ok_and(|v| v == "works");
    let models = std::env::var_os("FOTELA_SEARCH_MODELS").map(PathBuf::from);
    let found: Vec<PathBuf> = (models.iter().flat_map(|m| ["eg2q8", "eg2"].map(|id| m.join(id))))
        .filter(|p| p.is_dir())
        .collect();
    if found.is_empty() {
        assert!(
            !promised,
            "FOTELA_TEST_SEARCH says the helper works, but there is no pack in FOTELA_SEARCH_MODELS"
        );
        eprintln!("fotela-search --shared: NOT TESTED (no pack in FOTELA_SEARCH_MODELS)");
    }
    found
}

fn id_of(pack: &Path) -> &str {
    pack.file_name().unwrap().to_str().unwrap()
}

fn front_with(pack: &Path) -> Front {
    let models = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(pack, models.path().join(id_of(pack))).unwrap();
    Front::with(models)
}

#[test]
fn a_text_gets_the_same_vector_without_the_photo_encoder() {
    for pack in packs() {
        let local = SearchHelper::stand_in(Path::new(PROGRAM), &[], pack.parent().unwrap())
            .works(id_of(&pack))
            .unwrap();
        let front = front_with(&pack);
        let shared = front.household("one").works(id_of(&pack)).unwrap();
        assert!(shared.texts_only());
        assert_eq!(shared.identity(), local.identity());
        let long = "狗在雪地里奔跑".repeat(20).chars().take(100).collect::<String>();
        for text in KNOWN.iter().map(|k| k.text).chain(["一只猫", "a dog 🐕 in the snow", &long]) {
            assert_eq!(shared.text(text).unwrap(), local.text(text).unwrap(), "{text}");
        }
        let picture = image::load_from_memory(KNOWN[0].jpeg).unwrap().into_rgb8();
        assert!(shared.photo(&picture).unwrap_err().message.contains("takes no photos"));
        assert!(shared.text("three men").is_ok(), "the connection goes on");
    }
}

#[test]
fn many_households_each_get_the_vectors_of_their_own_texts_from_one_model() {
    let Some(pack) = packs().into_iter().next() else {
        return;
    };
    let id = id_of(&pack);
    let local = SearchHelper::stand_in(Path::new(PROGRAM), &[], pack.parent().unwrap())
        .works(id)
        .unwrap();
    let texts: Vec<Vec<String>> = (0..5)
        .map(|h| (0..6).map(|i| format!("household {h} looks for picture {i}")).collect())
        .collect();
    let right: Vec<Vec<Vec<f32>>> = (texts.iter())
        .map(|of| of.iter().map(|t| local.text(t).unwrap()).collect())
        .collect();
    let front = front_with(&pack);
    let helpers: Vec<SearchHelper> = (0..5).map(|h| front.household(&format!("h{h}"))).collect();
    std::thread::scope(|s| {
        for (h, helper) in helpers.iter().enumerate() {
            let (texts, right) = (&texts[h], &right[h]);
            s.spawn(move || {
                let engine = helper.works(id).unwrap();
                for _ in 0..2 {
                    for (text, right) in texts.iter().zip(right) {
                        assert_eq!(&engine.text(text).unwrap(), right, "{text}");
                    }
                }
            });
        }
    });

    // One removed while its connection is open: fotela is told that it is not paired any more.
    let engines = [&helpers[0], &helpers[1]].map(|h| h.works(id).unwrap());
    assert!(front.command(&["household", "remove", "h0"]).0);
    assert_eq!(engines[0].text("a dog").unwrap_err().trouble, Some(Trouble::NotPaired));
    assert!(engines[1].text("a dog").is_ok());
}

/// The model process of `front`, the program's one child, when it runs now.
fn model_process_now(front: &Front) -> Option<String> {
    let found = Command::new("pgrep")
        .args(["-P", &front.child.id().to_string()])
        .output()
        .unwrap();
    let found = String::from_utf8(found.stdout).unwrap();
    found.lines().next().map(str::to_owned)
}

/// The same, waited for.
fn model_process(front: &Front) -> String {
    let began = Instant::now();
    loop {
        if let Some(pid) = model_process_now(front) {
            return pid;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "no model process");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_marked_text_is_in_no_output_and_no_file() {
    const MARK: &str = "zebrafinch";
    let pack = packs().into_iter().next();
    let id = pack.as_deref().map_or("eg2q8", id_of);
    let front = match &pack {
        Some(pack) => front_with(pack),
        // Refusals only.
        None => Front::with(tempfile::tempdir().unwrap()),
    };
    let helper = front.household("one");
    let mut said = String::new();
    match helper.works(id) {
        Ok(engine) => {
            // One that succeeds, one while the model process is ended again and again, one refused.
            engine.text(&format!("{MARK} on a branch")).unwrap();
            let signal = |what: &str, pid: &str| {
                let _ = Command::new("kill").args([what, pid]).status();
            };
            // Held first, so that the text is waiting when its process ends, however fast it is.
            let held = model_process(&front);
            signal("-STOP", &held);
            let ended = std::thread::scope(|s| {
                let asked = s.spawn(|| engine.text(&format!("{MARK} once more")));
                std::thread::sleep(Duration::from_millis(300));
                signal("-9", &held);
                for _ in 0..2 {
                    std::thread::sleep(Duration::from_millis(100));
                    // None when it ended while it was started with nobody waiting: the next search
                    // starts it.
                    if let Some(pid) = model_process_now(&front) {
                        signal("-9", &pid);
                    }
                }
                asked.join().unwrap()
            });
            said.extend(ended.err().map(|f| f.message));
            assert!(front.said().contains("the model process ended"), "{}", front.said());
            said.push_str(&engine.text(&MARK.repeat(20)).unwrap_err().message);
            // The next search is answered as ever.
            engine.text("three men").unwrap();
        }
        Err(failure) => assert!(failure.message.contains("not installed"), "{failure}"),
    }
    let all = format!("{said}{}{}", front.said(), front.files());
    assert!(!all.contains(MARK), "{all}");
}

/// A helper that says it is shared and answers a search with an earlier one's answer: fotela takes
/// neither it nor what follows it on that connection.
#[test]
fn an_answer_that_comes_late_is_not_given_to_the_next_search() {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = rcgen::CertificateParams::new(vec!["fotela-search".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let token = "ab".repeat(16);
    let code = fotela_media::remote::code(&token, certificate.der());
    let config = rustls::ServerConfig::builder_with_provider(fotela_media::remote::provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let connections = Arc::new(Mutex::new(0));
    let counted = connections.clone();
    std::thread::spawn(move || {
        for tcp in listener.incoming().map_while(Result::ok) {
            *counted.lock().unwrap() += 1;
            let first = *counted.lock().unwrap() == 1;
            let tls = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut stream = BufReader::new(rustls::StreamOwned::new(tls, tcp));
            let mut line = String::new();
            while stream.read_line(&mut line).is_ok_and(|n| n > 0) {
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                let answer = if request.get("token").is_some() {
                    serde_json::json!({ "paired": "stand-in" })
                } else if request.get("hello").is_some() {
                    serde_json::json!({ "helper": "0", "shared": true, "max_characters": 100, "packs": [{
                        "id": "eg2", "name": "eg2", "family": "eg2", "dim": 2, "licence": "", "size": 1,
                        "identity": "eg2-1", "installed": true }] })
                } else if request.get("load").is_some() {
                    serde_json::json!({ "identity": "eg2-1", "dim": 2 })
                } else {
                    // On the first connection each text gets the answer of the one before.
                    let n = request["n"].as_u64().unwrap() - u64::from(first);
                    let of_a_dog = request["text"] == "a dog" && !first;
                    serde_json::json!({ "n": n, "identity": "eg2-1", "vector": if of_a_dog { [0, 1] } else { [1, 0] } })
                };
                let tls = stream.get_mut();
                let _ = tls.write_all(format!("{answer}\n").as_bytes()).and_then(|()| tls.flush());
                line.clear();
            }
        }
    });
    let helper = SearchHelper::remote(Pairing::new(&address, &code).unwrap(), Path::new("/unused"));
    let engine = helper.unchecked("eg2").unwrap();
    let failure = engine.text("a cat").unwrap_err();
    assert!(failure.message.contains("another search"), "{failure}");
    assert!(!engine.awake(), "the connection is given up");
    assert_eq!(engine.text("a dog").unwrap(), [0.0, 1.0]);
    assert_eq!(*connections.lock().unwrap(), 2);
}

/// Its requests come over a pipe: once that closes, the process has nothing to wait for.
#[test]
fn a_front_ended_ends_its_model_process() {
    let Some(pack) = packs().into_iter().next() else {
        return;
    };
    let mut front = front_with(&pack);
    let pid = model_process(&front);
    front.child.kill().unwrap();
    front.child.wait().unwrap();
    let began = Instant::now();
    while Command::new("kill")
        .args(["-0", &pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        // It sees that the front is gone once the model is loaded: ten seconds in a debug build, and
        // more beside other tests.
        assert!(began.elapsed() < Duration::from_secs(90), "the model process still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}
