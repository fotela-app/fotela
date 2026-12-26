//! The shared front against a stand-in for the model process, asked over TLS by a client of its own
//! that can also send what fotela never does.

use super::*;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{BufRead, Read};

/// Accepts any certificate: who the helper is, is tested in `tests/listen.rs`.
#[derive(Debug)]
struct Any;

impl ServerCertVerifier for Any {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        fotela_media::remote::provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

struct Client(BufReader<StreamOwned<ClientConnection, TcpStream>>);

impl Client {
    /// Connected, its token sent; the first answer.
    fn connect(address: &str, token: &str) -> (Client, Value) {
        let config = ClientConfig::builder_with_provider(fotela_media::remote::provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Any))
            .with_no_client_auth();
        let name = ServerName::try_from("fotela-search").unwrap();
        let tcp = TcpStream::connect(address).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let tls = ClientConnection::new(Arc::new(config), name).unwrap();
        let mut client = Client(BufReader::new(StreamOwned::new(tls, tcp)));
        client.send(&json!({ "token": token, "low_priority": false }).to_string());
        let first = client.next().unwrap_or(Value::Null);
        (client, first)
    }

    fn send(&mut self, line: &str) {
        let tls = self.0.get_mut();
        let _ = tls
            .write_all(line.as_bytes())
            .and_then(|()| tls.write_all(b"\n"))
            .and_then(|()| tls.flush());
    }

    /// The next answer; none once the connection is closed.
    fn next(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.0.read_line(&mut line) {
            Ok(n) if n > 0 => Some(serde_json::from_str(&line).unwrap()),
            _ => None,
        }
    }

    fn ask(&mut self, request: Value) -> Value {
        self.send(&request.to_string());
        self.next().expect("an answer")
    }

    fn close(self) {
        let _ = self.0.get_ref().sock.shutdown(std::net::Shutdown::Both);
    }
}

/// The stand-in: a text's vector is its number (`photo 17` gives `[17]`). `slow` in a text takes a
/// second; `die` ends the process, `once` only the first time; `wrong` answers under another
/// number; while the file `hold` is there no text is answered. It writes the texts it was given to
/// `texts.log`, each start to `starts.log` and each load and drop to `models.log`.
fn stand_in(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = r#"#!/usr/bin/perl
use strict; use warnings; use File::Basename;
my $dir = dirname($0);
$| = 1;
sub note { my ($to, $what) = @_; open(my $f, '>>', "$dir/$to") or die; print $f "$what\n"; close $f; }
exit 3 unless "@ARGV" =~ /^serve --texts --models /;
note('starts.log', $$);
while (my $line = <STDIN>) {
  my ($n) = $line =~ /"n":(\d+)/;
  if ($line =~ /"load":/) {
    my ($i) = $line =~ /"identity":"([^"]+)"/;
    note('models.log', "load $i");
    print qq({"n":$n,"identity":"$i","dim":1}\n);
  } elsif ($line =~ /"drop":"([^"]+)"/) {
    note('models.log', "drop $1");
    print qq({"n":$n,"dropped":true}\n);
  } elsif ($line =~ /"text":"([^"]*)"/) {
    my $text = $1;
    note('texts.log', $text);
    select(undef, undef, undef, 0.02) while -e "$dir/hold";
    select(undef, undef, undef, 1) if $text =~ /slow/;
    if ($text =~ /die/ && !($text =~ /once/ && -e "$dir/died")) { note('died', 'x'); exit 1; }
    my ($i) = $line =~ /"identity":"([^"]+)"/;
    my ($number) = $text =~ /(\d+)/; $number //= 0;
    $n += 1 if $text =~ /wrong/;
    print qq({"n":$n,"identity":"$i","vector":[$number]}\n);
  }
}
"#;
    let program = dir.join("model");
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

const QUICK: Patience = Patience {
    text: Duration::from_secs(20),
    load: Duration::from_secs(20),
    idle: Duration::from_secs(600),
};

struct World {
    dir: tempfile::TempDir,
    address: String,
    front: Arc<Front>,
}

impl World {
    fn new() -> World {
        World::with(QUICK)
    }

    fn with(patience: Patience) -> World {
        let dir = tempfile::tempdir().unwrap();
        let helper = stand_in(dir.path());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let front = front(dir.path()).unwrap();
        let on = front.clone();
        std::thread::spawn(move || serve(listener, on, &helper, patience));
        World { dir, address, front }
    }

    fn household(&self, label: &str) -> String {
        households::add(self.dir.path(), label).unwrap()
    }

    /// Connected, with the model loaded.
    #[track_caller]
    fn client(&self, token: &str) -> Client {
        let (mut client, first) = Client::connect(&self.address, token);
        assert!(first["paired"].is_string(), "{first}");
        let loaded = client.ask(json!({ "load": "eg2q8" }));
        assert_eq!(loaded["dim"], 512, "{loaded}");
        client
    }

    fn log(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    #[track_caller]
    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(20), "never: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn waiting(&self) -> usize {
        lock(&self.front.queue.waiting).jobs.len()
    }

    fn hold(&self, held: bool) {
        let hold = self.dir.path().join("hold");
        if held {
            std::fs::write(hold, "").unwrap();
        } else {
            std::fs::remove_file(hold).unwrap();
        }
    }
}

#[test]
fn no_household_gets_an_answer_to_anothers_text() {
    let w = World::new();
    let tokens: Vec<String> = (0..6).map(|h| w.household(&format!("h{h}"))).collect();
    std::thread::scope(|s| {
        for (h, token) in tokens.iter().enumerate() {
            for c in 0..2 {
                let w = &w;
                s.spawn(move || {
                    let mut client = w.client(token);
                    for i in 0..30 {
                        let number = h * 10_000 + c * 1_000 + i;
                        // Now and then one leaves without its answer, or the model process ends.
                        if i % 10 == 3 {
                            client.send(&json!({ "text": format!("photo {number}") }).to_string());
                            client.close();
                            client = w.client(token);
                            continue;
                        }
                        if h == 0 && i % 10 == 7 {
                            let refused = client.ask(json!({ "n": number, "text": format!("die {number}") }));
                            assert_eq!((&refused["error"], &refused["n"]), (&FAILED.into(), &number.into()));
                            continue;
                        }
                        let answer = client.ask(json!({ "n": number, "text": format!("photo {number}") }));
                        assert_eq!(answer["vector"], json!([number]), "household {h}: {answer}");
                        assert_eq!(answer["n"], number, "{answer}");
                    }
                });
            }
        }
    });
    assert!(w.log("starts.log").len() > 1, "the process was ended in between");
}

#[test]
fn an_answer_that_comes_late_or_under_another_number_reaches_nobody() {
    let w = World::with(Patience {
        text: Duration::from_millis(300),
        ..QUICK
    });
    let (mut one, mut two) = (w.client(&w.household("one")), w.client(&w.household("two")));
    assert_eq!(one.ask(json!({ "text": "slow 1" }))["error"], FAILED);
    assert_eq!(two.ask(json!({ "text": "photo 2" }))["vector"], json!([2]));
    let starts = w.log("starts.log").len();
    assert_eq!(starts, 2, "the late process was ended");
    // A process whose answers are out of step is not asked again either.
    assert_eq!(one.ask(json!({ "text": "wrong 3" }))["error"], FAILED);
    assert_eq!(two.ask(json!({ "text": "photo 4" }))["vector"], json!([4]));
    assert_eq!(one.ask(json!({ "text": "photo 5" }))["vector"], json!([5]));
    // Longer than the late answer took: it does not turn up.
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(two.ask(json!({ "text": "photo 6" }))["vector"], json!([6]));
}

#[test]
fn a_household_that_sends_without_pause_does_not_hold_up_another() {
    let w = World::new();
    let (busy, quiet) = (w.household("busy"), w.household("quiet"));
    let mut many: Vec<Client> = (0..6).map(|_| w.client(&busy)).collect();
    let mut one = w.client(&quiet);
    w.hold(true);
    for (i, client) in many.iter_mut().enumerate() {
        client.send(&json!({ "text": format!("busy {i}") }).to_string());
        // One in the model, the others waiting, in this order.
        w.until("asked", || w.log("texts.log").len() + w.waiting() == i + 1);
    }
    one.send(&json!({ "text": "quiet 9" }).to_string());
    w.until("waiting", || w.waiting() == 6);
    w.hold(false);
    assert_eq!(one.next().unwrap()["vector"], json!([9]));
    for (i, client) in many.iter_mut().enumerate() {
        assert_eq!(client.next().unwrap()["vector"], json!([i]));
    }
    let order = w.log("texts.log");
    assert_eq!(
        order[..2],
        ["busy 0", "quiet 9"],
        "next after the one in the model: {order:?}"
    );
}

#[test]
fn the_model_kept_in_memory_is_the_first_that_is_installed() {
    let dir = tempfile::tempdir().unwrap();
    let install = |id: &str| {
        let folder = dir.path().join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let mark = json!({ "files": crate::pack::Known::find(id).unwrap().files_hash() });
        std::fs::write(folder.join(crate::pack::MARK), mark.to_string()).unwrap();
    };
    let main = || super::main_pack(dir.path()).unwrap().id;
    assert_eq!(main(), "eg2q8", "none is installed");
    // Upgraded, with the model from before alone: it is not let go.
    install("eg2");
    assert_eq!(main(), "eg2");
    install("eg2q8");
    assert_eq!(main(), "eg2q8");
}

#[test]
fn one_household_cannot_remove_download_or_replace_the_model_of_another() {
    let w = World::new();
    let (mut one, mut two) = (w.client(&w.household("one")), w.client(&w.household("two")));
    for request in [
        json!({ "remove": "eg2q8" }),
        json!({ "download": "eg2q8" }),
        json!({ "threads": 8 }),
    ] {
        let answer = one.ask(request);
        assert!(answer["error"].as_str().unwrap().contains("search texts only"), "{answer}");
    }
    let answer = one.ask(json!({ "load": "eg2q8", "identity": "eg2q8-00000000" }));
    assert!(answer["error"].is_string(), "{answer}");
    let answer = one.ask(json!({ "load": "other" }));
    assert!(answer["error"].is_string(), "{answer}");
    // It keeps the model it had, and so does everybody.
    assert_eq!(one.ask(json!({ "text": "photo 1" }))["vector"], json!([1]));
    // A photo is refused, and the connection ends: its pixels are not read.
    let answer = one.ask(json!({ "photo": [1, 1], "bytes": 3 }));
    assert!(answer["error"].as_str().unwrap().contains("search texts only"), "{answer}");
    assert_eq!(one.next(), None);
    assert_eq!(two.ask(json!({ "text": "photo 2" }))["vector"], json!([2]));
    assert_eq!(w.log("models.log").len(), 1, "loaded once, never let go");
}

#[test]
fn a_text_that_ends_the_model_is_asked_once_more_and_refused_the_second_time() {
    let w = World::new();
    let (mut one, mut two) = (w.client(&w.household("one")), w.client(&w.household("two")));
    assert_eq!(one.ask(json!({ "text": "die once 1" }))["vector"], json!([1]));
    assert_eq!(w.log("starts.log").len(), 2);
    assert_eq!(one.ask(json!({ "text": "die 2" }))["error"], FAILED);
    w.until("loaded again before anyone asks", || w.log("models.log").len() == 4);
    assert_eq!(two.ask(json!({ "text": "photo 3" }))["vector"], json!([3]));
    assert_eq!(
        one.ask(json!({ "text": "photo 4" }))["vector"],
        json!([4]),
        "the connection goes on"
    );
}

#[test]
fn a_household_removed_while_it_waits_gets_no_answer_and_does_not_come_back() {
    let w = World::new();
    let (gone, stays) = (w.household("gone"), w.household("stays"));
    let (mut one, mut idle, mut two) = (w.client(&gone), w.client(&gone), w.client(&stays));
    w.hold(true);
    two.send(&json!({ "text": "photo 1" }).to_string());
    w.until("asked", || w.log("texts.log").len() == 1);
    one.send(&json!({ "text": "photo 2" }).to_string());
    w.until("waiting", || w.waiting() == 1);
    households::remove(w.dir.path(), "gone").unwrap();
    w.hold(false);
    assert_eq!(two.next().unwrap()["vector"], json!([1]));
    assert_eq!(one.next().unwrap()["error"], REFUSED);
    assert_eq!(one.next(), None);
    assert_eq!(idle.ask(json!({ "hello": 1 }))["error"], REFUSED);
    assert_eq!(w.log("texts.log"), ["photo 1"], "its text never reached the model");
    let (_, first) = Client::connect(&w.address, &gone);
    assert_eq!(first["error"], REFUSED);
}

#[test]
fn a_text_of_101_characters_is_refused_and_100_of_any_alphabet_are_taken() {
    let w = World::new();
    let mut one = w.client(&w.household("one"));
    let hello = one.ask(json!({ "hello": 1 }));
    assert_eq!(
        (&hello["shared"], &hello["max_characters"]),
        (&true.into(), &100.into()),
        "{hello}"
    );
    // Characters, not bytes: 100 of these are 300 and 400 bytes.
    for c in ["a", "狗", "🐕"] {
        let answer = one.ask(json!({ "text": c.repeat(100) }));
        assert_eq!(answer["vector"], json!([0]), "{c}: {answer}");
        let answer = one.ask(json!({ "text": c.repeat(101) }));
        assert!(answer["error"].as_str().unwrap().contains("1 to 100 characters"), "{answer}");
        assert!(!answer.to_string().contains(c.repeat(3).as_str()), "not said back");
    }
    assert!(one.ask(json!({ "text": "  " }))["error"].is_string());
    assert_eq!(w.log("texts.log").len(), 3, "the model was not asked the refused ones");
}

#[test]
fn a_household_has_eight_connections_and_leaves_the_others_theirs() {
    let w = World::new();
    let (greedy, other) = (w.household("greedy"), w.household("other"));
    let mut held: Vec<Client> = (0..OF_A_HOUSEHOLD).map(|_| w.client(&greedy)).collect();
    let (_, ninth) = Client::connect(&w.address, &greedy);
    assert!(ninth["error"].as_str().unwrap().starts_with("busy"), "{ninth}");
    w.client(&other);
    held.pop().unwrap().close();
    w.until("a place is free again", || {
        lock(&w.front.open).households.values().sum::<usize>() < OF_A_HOUSEHOLD
    });
    w.client(&greedy);
    // Nobody without a token keeps a place.
    w.until("the unknown left", || lock(&w.front.open).unknown.is_empty());
}

#[test]
fn a_line_that_cannot_be_read_ends_its_connection_and_is_not_said_back() {
    let w = World::new();
    let token = w.household("one");
    for line in [
        "{\"text\": \"marked words",
        "[\"marked words\"]",
        "{\"text\": \"marked words\", \"more\": 1}",
    ] {
        let mut one = w.client(&token);
        one.send(line);
        let answer = one.next().unwrap().to_string();
        assert!(answer.contains("error") && !answer.contains("marked"), "{answer}");
        assert_eq!(one.next(), None);
    }
    assert_eq!(w.client(&token).ask(json!({ "text": "photo 1" }))["vector"], json!([1]));
}

/// The models one process holds: asked of the desk itself, as this helper's pack may have no
/// identity from before.
#[test]
fn a_model_from_before_is_held_beside_the_one_now_until_nobody_uses_it_and_never_a_third() {
    let dir = tempfile::tempdir().unwrap();
    let named = |identity: &str| ("eg2".to_owned(), identity.to_owned());
    let mut desk = Desk {
        models: dir.path().to_path_buf(),
        helper: stand_in(dir.path()),
        queue: Arc::default(),
        patience: Patience {
            idle: Duration::from_millis(200),
            ..QUICK
        },
        main: named("now"),
        model: None,
    };
    let ready = |desk: &mut Desk, identity: &str| match desk.ready(&named(identity)) {
        Ok(_) => Ok(()),
        Err(Stopped::Refused(why)) => Err(why),
        Err(Stopped::Broken(broken)) => panic!("{broken:?}"),
    };
    ready(&mut desk, "before").unwrap();
    assert!(ready(&mut desk, "older").unwrap_err().starts_with("busy"));
    desk.let_go();
    let log = || std::fs::read_to_string(dir.path().join("models.log")).unwrap();
    assert_eq!(log(), "load now\nload before\n", "used just now: kept");
    std::thread::sleep(Duration::from_millis(250));
    desk.let_go();
    ready(&mut desk, "older").unwrap();
    ready(&mut desk, "now").unwrap();
    assert_eq!(
        log(),
        "load now\nload before\ndrop before\nload older\n",
        "the one now is never let go"
    );
}

#[test]
fn fotela_knows_the_refusal_of_a_household_removed() {
    assert_eq!(super::REFUSED, fotela_media::search::NOT_A_HOUSEHOLD);
}

#[test]
fn many_that_say_no_token_leave_a_place_for_a_household() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let mut open = super::Open::default();
    let mut ends = Vec::new();
    // Taken one after the other from ever other addresses, more than there are places.
    let mut admit = |peer: u32| {
        ends.push(TcpStream::connect(address).unwrap());
        open.admit(IpAddr::from(peer.to_be_bytes()), listener.accept().unwrap().0)
    };
    for peer in 0..4 {
        for _ in 0..super::UNKNOWN {
            assert!(admit(peer).is_some());
        }
        assert!(admit(peer).is_none(), "one address has its own limit");
    }
    let household = admit(1000).expect("a place when all are taken");
    assert_eq!(open.unknown.len(), super::UNKNOWN_IN_ALL);
    // The longest waiting is closed, and the household's is not.
    let ended = |tcp: &TcpStream| {
        tcp.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        matches!((&*tcp).read(&mut [0]), Ok(0))
    };
    assert!(ended(&ends[0]) && !ended(&ends[1]) && !ended(ends.last().unwrap()));
    open.admitted(household);
    assert_eq!(open.unknown.len(), super::UNKNOWN_IN_ALL - 1);
}
