use std::io::{Cursor, Read};
use std::time::{Duration, Instant};

use super::pretend::{Pretend, Trouble};
use super::*;

/// Short, so that a storage that says nothing does not hold the tests up.
const PATIENCE: Patience = Patience {
    connect: Duration::from_secs(5),
    stall: Duration::from_millis(500),
    answer: Duration::from_millis(500),
    piece: Duration::from_millis(500),
    pause: Duration::from_millis(5),
};

/// A client with parts of 1,000 bytes.
fn client(storage: &Pretend) -> Client {
    let mut client = Client::new(storage.access("home/photos"), PATIENCE).unwrap();
    client.part = 1000;
    client
}

fn bytes(len: usize) -> Vec<u8> {
    (0..len).map(|n| (n * 7 % 251) as u8).collect()
}

fn read(client: &Client, name: &str, from: u64) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    let mut reader = client.open(name, from).map_err(io::Error::other)?;
    reader.read_to_end(&mut text).map(|_| text)
}

#[test]
fn a_file_is_made_read_measured_and_deleted() {
    let (storage, file) = (Pretend::start(), bytes(900));
    let client = client(&storage);
    assert_eq!(client.len("ab/one").unwrap(), None);
    assert!(matches!(client.open("ab/one", 0), Err(Fault::Missing)));

    assert_eq!(client.put_new("ab/one", &mut Cursor::new(&file)).unwrap(), Put::Made);
    assert_eq!(storage.file("home/photos/ab/one").unwrap(), file);
    assert_eq!(client.len("ab/one").unwrap(), Some(900));
    assert_eq!(read(&client, "ab/one", 0).unwrap(), file);
    assert_eq!(read(&client, "ab/one", 250).unwrap(), file[250..]);

    client.delete("ab/one").unwrap();
    client.delete("ab/one").unwrap();
    assert_eq!(storage.names(), Vec::<String>::new());

    assert_eq!(client.put_new("empty", &mut Cursor::new(b"")).unwrap(), Put::Made);
    assert_eq!(client.len("empty").unwrap(), Some(0));
    assert_eq!(read(&client, "empty", 0).unwrap(), b"");
}

#[test]
fn what_is_there_is_never_replaced() {
    let storage = Pretend::start();
    let mut client = client(&storage);
    for (part, len) in [(4 << 20, 10), (4 << 20, 2 << 20), (1000, 3500)] {
        client.part = part;
        storage.set_file("home/photos/one", Some(b"the first"));
        let put = client.put_new("one", &mut Cursor::new(bytes(len))).unwrap();
        assert_eq!(put, Put::AlreadyThere, "{len} bytes");
        assert_eq!(storage.file("home/photos/one").unwrap(), b"the first");
        assert_eq!(storage.unfinished(), 0);
    }
}

#[test]
fn a_large_file_goes_in_parts_and_shows_only_when_it_is_whole() {
    let (storage, file) = (Pretend::start(), bytes(3500));
    let client = client(&storage);
    assert_eq!(client.put_new("long", &mut Cursor::new(&file)).unwrap(), Put::Made);
    assert_eq!(storage.file("home/photos/long").unwrap(), file);
    let puts = storage.asked().iter().filter(|a| a.starts_with("PUT")).count();
    assert_eq!((puts, storage.unfinished()), (4, 0));

    // Exactly one part, and one byte more.
    for (len, puts) in [(1000, 1), (1001, 2)] {
        let name = format!("of-{len}");
        client.put_new(&name, &mut Cursor::new(bytes(len))).unwrap();
        let asked = storage.asked();
        assert_eq!(asked.iter().filter(|a| a.starts_with("PUT")).count(), puts, "{asked:?}");
        assert_eq!(storage.file(&format!("home/photos/{name}")).unwrap(), bytes(len));
    }

    let id = client.start_parts("begun").unwrap();
    let sha256 = digest(&mut Cursor::new(b"a part"), 0, 6).unwrap();
    client.put_part("begun", &id, 1, &mut &b"a part"[..], 6, &sha256).unwrap();
    assert_eq!(client.len("begun").unwrap(), None);
    assert_eq!(client.unfinished().unwrap(), [("begun".to_owned(), id.clone())]);
    client.give_up_parts("begun", &id).unwrap();
    client.give_up_parts("begun", &id).unwrap();
    assert_eq!(client.unfinished().unwrap(), []);
}

#[test]
fn a_part_whose_answer_is_lost_is_sent_again_and_a_file_that_cannot_be_sent_leaves_no_parts() {
    let (storage, file) = (Pretend::start(), bytes(2500));
    let client = client(&storage);
    storage.trouble(Trouble {
        lost_parts: 2,
        ..Default::default()
    });
    client.put_new("whole", &mut Cursor::new(&file)).unwrap();
    assert_eq!(storage.file("home/photos/whole").unwrap(), file);
    let parts = storage.asked().iter().filter(|a| a.contains("partNumber=")).count();
    assert_eq!(parts, 3 + 2);

    storage.trouble(Trouble {
        room: Some(4000),
        ..Default::default()
    });
    let full = client.put_new("too-much", &mut Cursor::new(&file));
    assert!(matches!(full, Err(Fault::Unreachable(_))), "{full:?}");
    assert_eq!(client.len("too-much").unwrap(), None);
    assert_eq!(storage.unfinished(), 0);
    let asked = storage.asked();
    let second = asked.iter().filter(|a| a.contains("too-much?partNumber=2")).count();
    assert_eq!(second as u32, PART_TRIES, "{asked:?}");
}

#[test]
fn a_lost_answer_is_unreachable_and_what_was_done_can_be_asked() {
    let (storage, file) = (Pretend::start(), bytes(500));
    let client = client(&storage);
    storage.trouble(Trouble {
        lost_answers: 1,
        ..Default::default()
    });
    let put = client.put_new("one", &mut Cursor::new(&file));
    assert!(matches!(put, Err(Fault::Unreachable(_))), "{put:?}");
    assert_eq!(client.len("one").unwrap(), Some(500));
    assert_eq!(client.put_new("one", &mut Cursor::new(&file)).unwrap(), Put::AlreadyThere);
}

#[test]
fn a_storage_that_is_away_says_nothing_or_is_busy_is_unreachable_and_ends_in_time() {
    let storage = Pretend::start();
    let client = client(&storage);
    let troubles = [
        Trouble {
            away: true,
            ..Default::default()
        },
        Trouble {
            silent: true,
            ..Default::default()
        },
        Trouble {
            refuse: Some((9, 503)),
            ..Default::default()
        },
        Trouble {
            refuse: Some((9, 429)),
            ..Default::default()
        },
    ];
    for trouble in troubles {
        let what = format!("{trouble:?}");
        storage.trouble(trouble);
        let begun = Instant::now();
        let put = client.put_new("one", &mut Cursor::new(bytes(10)));
        assert!(matches!(put, Err(Fault::Unreachable(_))), "{what}: {put:?}");
        let len = client.len("one");
        assert!(matches!(len, Err(Fault::Unreachable(_))), "{what}: {len:?}");
        let listed = client.list(None).next().unwrap();
        assert!(matches!(listed, Err(Fault::Unreachable(_))), "{what}: {listed:?}");
        assert!(begun.elapsed() < Duration::from_secs(10), "{what}");
    }
    drop(storage);
    let gone = client.len("one");
    assert!(matches!(gone, Err(Fault::Unreachable(_))), "{gone:?}");
}

#[test]
fn a_storage_that_goes_quiet_half_way_is_given_up_after_the_time_for_a_stall() {
    let storage = Pretend::start();
    let patience = Patience {
        stall: Duration::from_millis(400),
        answer: Duration::from_secs(30),
        ..PATIENCE
    };
    let client = Client::new(storage.access("home/photos"), patience).unwrap();
    storage.set_file("home/photos/one", Some(&bytes(5000)));
    storage.trouble(Trouble {
        stalled_reads: Some(1200),
        ..Default::default()
    });
    let begun = Instant::now();
    assert!(read(&client, "one", 0).is_err());
    assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());

    storage.trouble(Trouble {
        stalled_writes: true,
        ..Default::default()
    });
    let begun = Instant::now();
    // More than the buffers of the connection take.
    let put = client.put_new("two", &mut Cursor::new(vec![1; 32 << 20]));
    assert!(matches!(put, Err(Fault::Unreachable(_))), "{put:?}");
    assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
}

#[test]
fn a_redirect_is_refused_and_not_followed() {
    let storage = Pretend::start();
    let client = client(&storage);
    for status in [301, 307] {
        storage.trouble(Trouble {
            refuse: Some((1, status)),
            ..Default::default()
        });
        let put = client.put_new("one", &mut Cursor::new(b"x"));
        assert!(matches!(put, Err(Fault::Refused { status: s, .. }) if s == status), "{put:?}");
        assert_eq!(storage.asked().len(), 1);
    }
}

#[test]
fn a_wrong_key_is_refused_and_the_secret_is_in_no_message() {
    let storage = Pretend::start();
    let mut access = storage.access("home");
    access.secret = Zeroizing::new("not-the-secret".into());
    let client = Client::new(access, PATIENCE).unwrap();
    let fault = client.put_new("one", &mut Cursor::new(b"x")).unwrap_err();
    assert!(matches!(&fault, Fault::Refused { status: 403, code, .. } if code == "SignatureDoesNotMatch"));
    assert_eq!(
        fault.to_string(),
        "the storage answers 403 (SignatureDoesNotMatch: as the test wants it)"
    );
    assert!(!format!("{client:?} {fault:?}").contains("not-the-secret"));
}

#[test]
fn a_wrong_bucket_is_refused_and_no_check_begins() {
    let storage = Pretend::start();
    let mut access = storage.access("home");
    access.bucket = "another".into();
    let client = Client::new(access, PATIENCE).unwrap();
    let put = client.put_new("one", &mut Cursor::new(b"x"));
    assert!(matches!(put, Err(Fault::Refused { status: 404, .. })), "{put:?}");
    let ended = check(&client, Duration::ZERO, &mut |found| panic!("{found:?}"));
    assert!(matches!(ended, Err(Fault::Refused { status: 404, .. })), "{ended:?}");
}

#[test]
fn damage_on_the_way_there_is_refused() {
    let storage = Pretend::start();
    let client = client(&storage);
    let sha256 = digest(&mut Cursor::new(b"photo"), 0, 5).unwrap();
    let id = client.start_parts("one").unwrap();
    let part = client.put_part("one", &id, 1, &mut &b"phot0"[..], 5, &sha256);
    assert!(matches!(part, Err(Fault::Refused { status: 400, .. })), "{part:?}");
}

#[test]
fn reading_a_file_that_breaks_off_is_an_error_and_not_a_short_file() {
    let storage = Pretend::start();
    let client = client(&storage);
    storage.set_file("home/photos/one", Some(&bytes(5000)));
    storage.trouble(Trouble {
        cut_reads: Some(1200),
        ..Default::default()
    });
    assert!(read(&client, "one", 0).is_err());
    assert!(read(&client, "one", 10).is_err());
}

#[test]
fn what_cannot_be_read_here_is_not_blamed_on_the_storage() {
    struct Broken(Cursor<Vec<u8>>, u32);
    impl Read for Broken {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            // The first reading, for the digest, is good.
            match self.1 {
                0 => Err(io::Error::other("the disk is broken")),
                _ => self.0.read(buf),
            }
        }
    }
    impl Seek for Broken {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            if to == SeekFrom::Start(0) {
                self.1 -= 1;
            }
            self.0.seek(to)
        }
    }
    let storage = Pretend::start();
    let client = client(&storage);
    let put = client.put_new("one", &mut Broken(Cursor::new(bytes(50)), 2));
    assert!(
        matches!(&put, Err(Fault::Local(e)) if e.to_string().contains("the disk is broken")),
        "{put:?}"
    );
    assert_eq!(storage.names(), Vec::<String>::new());
}

#[test]
fn a_listing_goes_over_every_page_and_shows_nothing_of_other_folders() {
    let storage = Pretend::start();
    let client = client(&storage);
    for n in 0..7 {
        storage.set_file(&format!("home/photos/{}/{n}", n % 2), Some(&bytes(n)));
    }
    storage.set_file("home/photos-of-others/1", Some(b"x"));
    storage.trouble(Trouble {
        page: Some(3),
        ..Default::default()
    });
    let all: Vec<_> = client.list(None).map(Result::unwrap).collect();
    let expected = ["0/0", "0/2", "0/4", "0/6", "1/1", "1/3", "1/5"];
    assert_eq!(all.iter().map(|e| &*e.0).collect::<Vec<_>>(), expected);
    assert_eq!(all[3].1, 6);
    assert_eq!(client.list(Some("1")).count(), 3);
    assert_eq!(client.list(Some("none")).count(), 0);

    let ids: Vec<_> = (0..7).map(|n| client.start_parts(&format!("p{n}")).unwrap()).collect();
    assert_eq!(client.unfinished().unwrap().len(), ids.len());

    storage.trouble(Trouble {
        page: Some(3),
        refuse: Some((1, 500)),
        ..Default::default()
    });
    let failed: Vec<_> = client.list(None).collect();
    assert!(
        matches!(&failed[..], [Err(Fault::Unreachable(_))]),
        "it stops at the first fault"
    );
}

#[test]
fn an_answer_of_200_that_holds_an_error_is_an_error() {
    let xml = |code: &str| format!("<?xml version=\"1.0\"?>\n<Error><Code>{code}</Code></Error>");
    let answer = |code: &str| {
        let body = Body::builder().data(xml(code));
        made(Response::builder().status(200).body(body).unwrap())
    };
    assert!(matches!(answer("InternalError"), Err(Fault::Unreachable(_))));
    assert_eq!(answer("PreconditionFailed").unwrap(), Put::AlreadyThere);
}

#[test]
fn an_address_is_https_or_this_computer() {
    let good = [
        ("https://s3.example", ("https", "s3.example")),
        ("https://S3.example:443/", ("https", "s3.example")),
        ("https://s3.example:9000", ("https", "s3.example:9000")),
        ("http://127.0.0.1:9000", ("http", "127.0.0.1:9000")),
        ("http://localhost:80", ("http", "localhost")),
        ("http://[::1]:9000", ("http", "[::1]:9000")),
    ];
    for (endpoint, (scheme, host)) in good {
        assert_eq!(parse_endpoint(endpoint), Ok((scheme, host.to_owned())), "{endpoint}");
    }
    let bad = [
        "s3.example",
        "http://s3.example",
        "http://127.0.0.1.example",
        "http://192.168.1.4:9000",
        "ftp://s3.example",
        "https://",
        "https://s3.example/bucket",
        "https://user@s3.example",
        "https://s3.example:no",
        "https://s3.example?x",
    ];
    for endpoint in bad {
        assert!(parse_endpoint(endpoint).is_err(), "{endpoint}");
    }
}

#[test]
fn a_name_cannot_leave_its_folder() {
    let storage = Pretend::start();
    let client = client(&storage);
    for name in ["", "../x", "a//b", "/a", "a/", "a b", "ü", "a/./b", "a?b"] {
        assert!(matches!(client.len(name), Err(Fault::Strange(_))), "{name:?}");
    }
    assert_eq!(storage.asked(), Vec::<String>::new());
    for folder in ["", "/", "a/../b", "a b"] {
        assert!(Client::new(storage.access(folder), PATIENCE).is_err(), "{folder:?}");
    }
}

#[test]
fn a_key_file_has_two_lines() {
    let (id, secret) = Access::parse_key("ID\r\n  se/cret+  \n\n").unwrap();
    assert_eq!((&*id, &**secret), ("ID", "se/cret+"));
    for bad in ["", "ID", "ID\n", "ID\nsecret\nmore"] {
        assert!(Access::parse_key(bad).is_none(), "{bad:?}");
    }
}

fn checked(trouble: Trouble) -> (Pretend, Vec<Finding>, Result<()>) {
    let storage = Pretend::start();
    storage.trouble(trouble);
    let mut found = Vec::new();
    let patience = Patience {
        stall: Duration::from_secs(5),
        answer: Duration::from_secs(5),
        ..PATIENCE
    };
    let client = Client::new(storage.access("home"), patience).unwrap();
    let ended = check(&client, Duration::from_millis(50), &mut |f| found.push(f));
    (storage, found, ended)
}

#[test]
fn a_storage_that_does_everything_passes_the_check_and_keeps_nothing_of_it() {
    let (storage, found, ended) = checked(Trouble::default());
    ended.unwrap();
    let grades: Vec<_> = found.iter().filter(|f| f.grade != Grade::Good).collect();
    assert!(grades.is_empty(), "{grades:?}");
    assert_eq!(found.len(), 13);
    assert_eq!((storage.names(), storage.unfinished()), (Vec::new(), 0));
}

#[test]
fn the_check_finds_what_a_storage_cannot_do() {
    let cases = [
        (
            Trouble {
                replaces: true,
                ..Default::default()
            },
            vec![("A file that is there is not replaced", Grade::Bad)],
        ),
        (
            Trouble {
                replaces_parts: true,
                ..Default::default()
            },
            vec![("A large file does not replace one that is there", Grade::Bad)],
        ),
        (
            Trouble {
                takes_damage: true,
                ..Default::default()
            },
            vec![("A file damaged on the way is refused", Grade::Bad)],
        ),
        (
            Trouble {
                old_listing: true,
                ..Default::default()
            },
            vec![("Files are listed", Grade::Weak)],
        ),
    ];
    for (trouble, expected) in cases {
        let what = format!("{trouble:?}");
        let (storage, found, ended) = checked(trouble);
        ended.unwrap();
        let odd: Vec<_> = found.iter().filter(|f| f.grade != Grade::Good).collect();
        assert_eq!(odd.iter().map(|f| (f.what, f.grade)).collect::<Vec<_>>(), expected, "{what}");
        assert!(odd.iter().all(|f| !f.detail.is_empty()));
        assert_eq!(storage.names(), Vec::<String>::new(), "{what}");
    }
}

#[test]
fn the_check_ends_when_the_storage_is_away() {
    let (_storage, found, ended) = checked(Trouble {
        away: true,
        ..Default::default()
    });
    assert!(matches!(ended, Err(Fault::Unreachable(_))));
    assert_eq!(found, []);
}

#[test]
fn the_short_check_asks_only_whether_files_are_replaced_and_leaves_nothing() {
    for (trouble, expected) in [
        (Trouble::default(), None),
        (
            Trouble {
                replaces: true,
                ..Default::default()
            },
            Some("A file that is there is not replaced"),
        ),
        (
            Trouble {
                replaces_parts: true,
                ..Default::default()
            },
            Some("A large file does not replace one that is there"),
        ),
    ] {
        let storage = Pretend::start();
        storage.trouble(trouble);
        let found = check_that_none_is_replaced(&client(&storage)).unwrap();
        assert_eq!(found.map(|f| f.what), expected);
        assert_eq!((storage.names(), storage.unfinished()), (Vec::new(), 0));
    }
}

#[test]
fn the_top_of_a_folder_is_listed_also_by_a_storage_that_knows_no_folders() {
    let storage = Pretend::start();
    for name in ["a/1", "a/2", "a/b/3", "b/1", "c", "d/1"] {
        storage.set_file(&format!("home/photos/{name}"), Some(b"x"));
    }
    storage.set_file("home/photos-of-others/e/1", Some(b"x"));
    for lists_no_folders in [false, true] {
        storage.trouble(Trouble {
            page: Some(2),
            lists_no_folders,
            ..Default::default()
        });
        let found = client(&storage).list_top().unwrap();
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["a/", "b/", "c", "d/"]);
        let asked = storage.asked().len();
        assert_eq!(asked, if lists_no_folders { 3 } else { 2 });
    }
}
