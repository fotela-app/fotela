use crate::common;
use common::*;
use fotela_core::{Error, Instance, Writer};
use fotela_protocol::Op;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const ACTOR: &str = "user:test";

// The server shares one writer between all its request threads.
const _: fn() = || {
    fn shareable<T: Clone + Send + Sync>() {}
    shareable::<Writer>();
};

/// A sandbox with one imported photo, and its asset id.
fn library() -> (Sandbox, String) {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    assert_eq!(ids.len(), 1);
    (sb, ids[0].clone())
}

/// A writer on an instance whose journal segment has room for every
/// operation of a test, so that one group is one flush.
fn roomy_writer(sb: &Sandbox) -> Writer {
    let mut e = env(77);
    e.tuning.segment_max_records = 100_000;
    Writer::start(Instance::open(&sb.data(), e).unwrap())
}

fn tag(id: &str, tag: &str) -> Op {
    Op::TagAdd {
        assets: vec![id.to_owned()],
        tag: tag.to_owned(),
    }
}

/// Hold the writer with a `run` closure until `release` is sent, then end it
/// with `outcome`. Returns the journal appends seen while holding.
fn hold(writer: &Writer, outcome: Result<(), Error>) -> (u64, mpsc::Sender<()>, JoinHandle<Result<(), Error>>) {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let writer = writer.clone();
    let holder = std::thread::spawn(move || {
        writer.run(move |inst| {
            started_tx.send(inst.journal_appends()).unwrap();
            release_rx.recv().unwrap();
            outcome
        })
    });
    (started.recv().unwrap(), release, holder)
}

/// Submit on a thread of its own, and return once it is about to be queued
/// (plus a pause, so that it is queued before whatever comes next).
fn queue(writer: &Writer, slug: &str, op: Op) -> JoinHandle<fotela_core::Result<fotela_core::Submitted>> {
    let (ready_tx, ready) = mpsc::channel();
    let (writer, slug) = (writer.clone(), slug.to_owned());
    let handle = std::thread::spawn(move || {
        ready_tx.send(()).unwrap();
        writer.submit(&slug, op, None, ACTOR)
    });
    ready.recv().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    handle
}

/// Join, but fail instead of hanging when a caller is never answered.
fn answer<T>(handle: JoinHandle<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "a caller was not answered within 10 s");
        std::thread::sleep(Duration::from_millis(5));
    }
    handle.join().unwrap()
}

fn assert_stopped<T: std::fmt::Debug>(result: fotela_core::Result<T>, cause: &str) {
    match result {
        Err(Error::Environment(m)) => {
            assert!(m.contains("the writer has stopped"), "{m}");
            assert!(m.contains(cause), "{m} does not say {cause:?}");
        }
        other => panic!("expected the writer to refuse, got {other:?}"),
    }
}

/// `Instance::open` succeeds within 5 s: nothing holds the directory lock.
fn assert_directory_free(sb: &Sandbox) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match Instance::open(&sb.data(), env(78)) {
            Ok(_) => return,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("the directory is still held after 5 s: {e}"),
        }
    }
}

#[test]
fn a_hundred_requests_queued_behind_a_busy_writer_are_one_flush() {
    let (sb, id) = library();
    let writer = roomy_writer(&sb);

    // Hold the writer until every request is queued behind it.
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let holder = {
        let writer = writer.clone();
        std::thread::spawn(move || {
            writer
                .run(move |inst| {
                    started_tx.send(inst.journal_appends()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
                .unwrap()
        })
    };
    let before = started.recv().unwrap();

    let (ready_tx, ready) = mpsc::channel();
    let requests: Vec<_> = (0..100)
        .map(|i| {
            let writer = writer.clone();
            let id = id.clone();
            let ready_tx = ready_tx.clone();
            std::thread::spawn(move || {
                ready_tx.send(()).unwrap();
                writer.submit("family", tag(&id, &format!("t{i}")), None, ACTOR).unwrap().seq
            })
        })
        .collect();
    for _ in 0..100 {
        ready.recv().unwrap();
    }
    // Each thread is about to submit; give the last ones time to get queued.
    std::thread::sleep(Duration::from_millis(200));
    release.send(()).unwrap();
    holder.join().unwrap();

    let mut seqs: Vec<u64> = requests.into_iter().map(|t| t.join().unwrap()).collect();
    seqs.sort();
    let after = writer.run(|inst| Ok(inst.journal_appends())).unwrap();
    assert_eq!(after, before + 1, "the hundred requests took {} flushes", after - before);
    let expected: Vec<u64> = (seqs[0]..seqs[0] + 100).collect();
    assert_eq!(seqs, expected);
}

#[test]
fn a_lone_request_is_recorded_without_waiting_for_others() {
    let (sb, id) = library();
    let writer = roomy_writer(&sb);
    let before = writer.run(|inst| Ok(inst.journal_appends())).unwrap();

    let start = Instant::now();
    writer.submit("family", tag(&id, "alone"), None, ACTOR).unwrap();
    let took = start.elapsed();

    assert!(took < Duration::from_secs(1), "took {took:?}");
    let after = writer.run(|inst| Ok(inst.journal_appends())).unwrap();
    assert_eq!(after, before + 1);
}

#[test]
fn a_refused_operation_does_not_stop_the_writer() {
    let (sb, id) = library();
    let writer = Writer::start(sb.open());

    let refused = writer.submit("family", tag("01JZZZZZZZZZZZZZZZZZZZZZZZ", "x"), None, ACTOR);
    assert!(
        matches!(&refused, Err(Error::Rejected(m)) if m.contains("no asset")),
        "{refused:?}"
    );
    writer.submit("family", tag(&id, "fine"), None, ACTOR).unwrap();
    assert!(!writer.stopped());
}

#[test]
fn after_a_failure_the_writer_refuses_everything() {
    let (sb, id) = library();
    let writer = Writer::start(sb.open());

    let failed = writer.run(|_| Err::<(), _>(Error::Damaged("simulated".into())));
    assert!(matches!(&failed, Err(Error::Damaged(m)) if m == "simulated"), "{failed:?}");
    assert!(writer.stopped());

    assert_stopped(writer.submit("family", tag(&id, "late"), None, ACTOR), "simulated");
    assert_stopped(writer.run(|_| Ok(())), "simulated");
    // The handle is still alive, but the instance is gone.
    assert_directory_free(&sb);
}

#[test]
fn requests_queued_behind_a_failing_closure_are_refused_and_not_recorded() {
    let (sb, id) = library();
    let writer = roomy_writer(&sb);
    let last = writer.submit("family", tag(&id, "before"), None, ACTOR).unwrap().seq;

    let (_, release, holder) = hold(&writer, Err(Error::Damaged("simulated".into())));
    let first = queue(&writer, "family", tag(&id, "queued-1"));
    let check = {
        let writer = writer.clone();
        std::thread::spawn(move || writer.run(|_| Ok(())))
    };
    std::thread::sleep(Duration::from_millis(100));
    let second = queue(&writer, "family", tag(&id, "queued-2"));
    release.send(()).unwrap();

    assert!(matches!(answer(holder), Err(Error::Damaged(m)) if m == "simulated"));
    assert_stopped(answer(first), "simulated");
    assert_stopped(answer(check), "simulated");
    assert_stopped(answer(second), "simulated");
    assert!(writer.stopped());

    assert_directory_free(&sb);
    let next = sb.open().submit("family", tag(&id, "after"), None, ACTOR).unwrap().seq;
    assert_eq!(next, last + 1, "nothing queued behind the failure was recorded");
}

#[test]
fn a_failure_of_the_journal_or_index_stops_the_writer() {
    let (sb, id) = library();
    // A read-only instance fails every write with an error that is not a
    // refusal, as a failing journal would.
    let writer = Writer::start(sb.open_read_only());

    let failed = writer.submit("family", tag(&id, "x"), None, ACTOR);
    assert_stopped(failed, "read-only");
    assert!(writer.stopped());
    assert_stopped(writer.submit("family", tag(&id, "y"), None, ACTOR), "read-only");
    assert_stopped(writer.run(|_| Ok(())), "read-only");
    assert_directory_free(&sb);
}

#[test]
fn an_unknown_library_refuses_its_requests_without_stopping_the_writer() {
    let (sb, id) = library();
    let writer = roomy_writer(&sb);

    let refused = writer.submit("nope", tag(&id, "x"), None, ACTOR);
    assert!(
        matches!(&refused, Err(Error::Rejected(m)) if m.contains("no library")),
        "{refused:?}"
    );
    assert!(!writer.stopped());
    writer.submit("family", tag(&id, "fine"), None, ACTOR).unwrap();
}

#[test]
fn one_group_of_several_libraries_answers_each_request_for_its_own_library() {
    let (sb, id) = library();
    sb.open().create_library("work", Some("Work")).unwrap();
    let writer = roomy_writer(&sb);

    let (before, release, holder) = hold(&writer, Ok(()));
    let album = |album_id: &str| Op::AlbumCreate {
        album_id: album_id.to_owned(),
        title: "Trip".to_owned(),
    };
    let family_1 = queue(&writer, "family", tag(&id, "a"));
    let unknown_1 = queue(&writer, "nope", tag(&id, "b"));
    let work_1 = queue(&writer, "work", album("01JW0000000000000000000001"));
    let family_2 = queue(&writer, "family", tag("01JZZZZZZZZZZZZZZZZZZZZZZZ", "c"));
    let unknown_2 = queue(&writer, "nope", tag(&id, "d"));
    let work_2 = queue(&writer, "work", album("01JW0000000000000000000002"));
    let family_3 = queue(&writer, "family", tag(&id, "e"));
    release.send(()).unwrap();
    answer(holder).unwrap();

    let f1 = answer(family_1).unwrap();
    let f3 = answer(family_3).unwrap();
    assert_eq!(f3.seq, f1.seq + 1, "the refused one in between takes no seq");
    assert!(matches!(answer(family_2), Err(Error::Rejected(m)) if m.contains("no asset")));
    for unknown in [unknown_1, unknown_2] {
        assert!(matches!(answer(unknown), Err(Error::Rejected(m)) if m.contains("no library")));
    }
    let w1 = answer(work_1).unwrap();
    let w2 = answer(work_2).unwrap();
    assert_eq!(w2.seq, w1.seq + 1);

    assert!(!writer.stopped());
    let after = writer.run(|inst| Ok(inst.journal_appends())).unwrap();
    assert_eq!(after, before + 2, "one flush for each library that recorded something");
}

#[test]
fn a_closure_queued_between_submissions_runs_after_the_first_and_before_the_second() {
    let (sb, id) = library();
    let writer = roomy_writer(&sb);

    let (before, release, holder) = hold(&writer, Ok(()));
    let first = queue(&writer, "family", tag(&id, "first"));
    let between = {
        let writer = writer.clone();
        let (ready_tx, ready) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            writer.run(|inst| Ok(inst.journal_appends()))
        });
        ready.recv().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        handle
    };
    let second = queue(&writer, "family", tag(&id, "second"));
    release.send(()).unwrap();
    answer(holder).unwrap();

    assert_eq!(
        answer(between).unwrap(),
        before + 1,
        "the closure saw the first and not the second"
    );
    let (a, b) = (answer(first).unwrap(), answer(second).unwrap());
    assert_eq!(b.seq, a.seq + 1);
    let after = writer.run(|inst| Ok(inst.journal_appends())).unwrap();
    assert_eq!(after, before + 2);
}

#[test]
fn a_library_created_through_run_mut_takes_operations_queued_after_it_and_none_before() {
    let (sb, _) = library();
    let writer = roomy_writer(&sb);
    let album = |album_id: &str| Op::AlbumCreate {
        album_id: album_id.to_owned(),
        title: "Trip".to_owned(),
    };

    let (_, release, holder) = hold(&writer, Ok(()));
    let early = queue(&writer, "work", album("01JW0000000000000000000001"));
    let created = {
        let writer = writer.clone();
        let (ready_tx, ready) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            writer.run_mut(|inst| inst.create_library("work", Some("Work")))
        });
        ready.recv().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        handle
    };
    let late = queue(&writer, "work", album("01JW0000000000000000000002"));
    release.send(()).unwrap();
    answer(holder).unwrap();

    assert!(matches!(answer(early), Err(Error::Rejected(m)) if m.contains("no library")));
    assert_eq!(answer(created).unwrap().slug.as_str(), "work");
    assert_eq!(answer(late).unwrap().seq, 1, "the first record of the new library");

    // Creating it again is refused, and refusing it stops nothing.
    let again = writer.run_mut(|inst| inst.create_library("work", None));
    assert!(
        matches!(&again, Err(Error::Rejected(m)) if m.contains("already exists")),
        "{again:?}"
    );
    assert!(!writer.stopped());
    drop(writer);
    assert_directory_free(&sb);
    let reopened = sb.open();
    assert!(reopened.library("work").is_ok(), "the library is on disk");
}

#[test]
fn a_failure_inside_run_mut_stops_the_writer_as_one_inside_run_does() {
    let (sb, id) = library();
    let writer = Writer::start(sb.open());
    let failed = writer.run_mut(|_| Err::<(), _>(Error::Damaged("simulated".into())));
    assert!(matches!(&failed, Err(Error::Damaged(m)) if m == "simulated"), "{failed:?}");
    assert_stopped(writer.submit("family", tag(&id, "late"), None, ACTOR), "simulated");
    assert_stopped(writer.run_mut(|_| Ok(())), "simulated");
    assert_directory_free(&sb);
}

#[test]
fn a_panic_on_the_writer_thread_stops_the_writer() {
    let (sb, id) = library();
    let writer = Writer::start(sb.open());

    let panicked = writer.run(|_| -> fotela_core::Result<()> { panic!("simulated panic") });
    // Which of the two reasons the text gives depends on who sees the end of
    // the thread first; either way it says the writer has stopped.
    assert_stopped(panicked, "");
    assert!(writer.stopped());
    assert_stopped(writer.submit("family", tag(&id, "late"), None, ACTOR), "");
    assert_stopped(writer.run(|_| Ok(())), "");
    assert_directory_free(&sb);
}

#[test]
fn the_directory_is_free_again_once_the_writer_is_dropped() {
    let (sb, id) = library();
    let writer = Writer::start(sb.open());
    let other = writer.clone();
    writer.submit("family", tag(&id, "kept"), None, ACTOR).unwrap();
    drop(writer);
    drop(other);

    assert_directory_free(&sb);
}
