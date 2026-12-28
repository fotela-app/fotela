//! The encrypted store with its originals in S3-compatible storage: what a move leaves, and what a
//! storage that fails does to those who read.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

use fotela_protocol::Locator;
use fotela_store::s3::pretend::{Pretend, Trouble};
use fotela_store::s3::{Access, Client, Patience};
use fotela_store::{BlobStore, Durability, Fence, InFolder, Known, Moved, Owner, SealedStore, Storage, StoreError, Stores};

use crate::sealed::{Disk, put, read};

const PATIENCE: Patience = Patience {
    connect: Duration::from_secs(5),
    stall: Duration::from_millis(500),
    answer: Duration::from_millis(500),
    piece: Duration::from_millis(500),
    pause: Duration::from_millis(5),
};

fn open(disk: &Disk, access: Access) -> Stores {
    open_with(disk, access, PATIENCE)
}

fn open_with(disk: &Disk, access: Access, patience: Patience) -> Stores {
    let client = Client::new(access, patience).unwrap();
    SealedStore::open(disk.root(), disk.root(), Durability::Flush, Fence::new(), disk.keys.clone())
        .and_then(|store| store.with_storage(Some(Storage::new(client))))
        .and_then(Stores::sealed)
        .unwrap()
}

fn begin() -> (Pretend, Disk, Stores) {
    let (storage, disk) = (Pretend::start(), Disk::new().0);
    let stores = open(&disk, storage.access("photos"));
    (storage, disk, stores)
}

/// The name of an original in the storage.
fn there(disk: &Disk, loc: &Locator) -> String {
    let id = loc.as_str().strip_prefix("e:").unwrap();
    format!("photos/{}/{}/{id}", disk.lib.as_str(), &id[..2])
}

fn photo(len: usize) -> Vec<u8> {
    (0..len).map(|n| (n * 31 % 253) as u8).collect()
}

fn unreachable<T: std::fmt::Debug>(result: fotela_store::Result<T>) -> bool {
    matches!(result, Err(StoreError::Unreachable(_)))
}

#[test]
fn a_store_with_a_storage_passes_the_suites_of_one_without() {
    let (_storage, disk, stores) = begin();
    fotela_store::conformance::run_all(&stores, &disk.lib);
    fotela_store::conformance::uploads(&stores, &disk.lib);
}

#[test]
fn a_moved_original_is_the_same_to_everybody_who_reads() {
    let (storage, disk, stores) = begin();
    for len in [0, 10, 70_000, 5 << 19] {
        let bytes = photo(len);
        let loc = put(&stores, &disk.lib, &bytes, 0).locator;
        let sealed = fs::read(disk.original(&loc)).unwrap();
        assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::Done);

        assert!(!disk.original(&loc).exists());
        assert_eq!(storage.file(&there(&disk, &loc)).unwrap(), sealed, "the file goes as it lay");
        for stores in [&stores, &open(&disk, storage.access("photos"))] {
            assert_eq!(read(stores, &disk.lib, &loc).unwrap(), bytes);
            assert_eq!(stores.stat(&disk.lib, &loc).unwrap().unwrap().len, len as u64);
        }
        assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::NothingHere);
    }
    let here = put(&stores, &disk.lib, b"not moved", 0).locator;
    let all = stores
        .list(&disk.lib)
        .unwrap()
        .collect::<fotela_store::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(all.iter().filter(|l| **l == here).count(), 1);
    assert_eq!(all.len(), 5);
}

#[test]
fn a_reader_that_jumps_about_gets_the_right_bytes_over_few_connections() {
    let (storage, disk, stores) = begin();
    let bytes = photo(6 << 20);
    let loc = put(&stores, &disk.lib, &bytes, 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    let before = storage.connections();
    storage.asked();

    let mut file = stores.open(&disk.lib, &loc).unwrap();
    let opening = storage.asked().len();
    for at in [0, 5 << 20, 3_000_000, (6 << 20) - 5, 1] {
        file.seek(SeekFrom::Start(at as u64)).unwrap();
        let mut piece = vec![0; 1000.min(bytes.len() - at)];
        file.read_exact(&mut piece).unwrap();
        assert!(piece == bytes[at..at + piece.len()], "at {at}");
    }
    storage.asked();
    file.rewind().unwrap();
    let mut all = Vec::new();
    file.read_to_end(&mut all).unwrap();
    assert!(all == bytes);
    let through = storage.asked().len();
    let connections = storage.connections() - before;
    assert_eq!(opening, 2, "the head and the last piece");
    assert!(through <= 1, "{through} requests to read it through");
    assert!(connections <= 5, "{connections} connections");
}

#[test]
fn a_connection_that_breaks_while_a_file_is_read_is_made_anew() {
    let (storage, disk, stores) = begin();
    let bytes = photo(3 << 20);
    let loc = put(&stores, &disk.lib, &bytes, 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    storage.trouble(Trouble {
        cut_reads: Some(700_000),
        ..Default::default()
    });
    assert!(read(&stores, &disk.lib, &loc).unwrap() == bytes);
}

#[test]
fn the_original_here_goes_only_once_the_storage_has_it() {
    let (storage, disk, stores) = begin();
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    for trouble in [
        Trouble {
            away: true,
            ..Default::default()
        },
        Trouble {
            room: Some(10),
            ..Default::default()
        },
        Trouble {
            refuse: Some((9, 403)),
            ..Default::default()
        },
    ] {
        let what = format!("{trouble:?}");
        storage.trouble(trouble);
        assert!(unreachable(stores.move_original(&disk.lib, &loc)), "{what}");
        assert_eq!(read(&stores, &disk.lib, &loc).unwrap(), b"a photo", "{what}");
    }
    // It was sent, and only the answer is lost.
    storage.trouble(Trouble {
        lost_answers: 1,
        ..Default::default()
    });
    assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::Done);
    assert_eq!(read(&stores, &disk.lib, &loc).unwrap(), b"a photo");
}

#[test]
fn an_original_that_an_earlier_try_sent_is_used_and_another_file_there_is_not() {
    let (storage, disk, stores) = begin();
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    let (path, name) = (disk.original(&loc), there(&disk, &loc));
    let sealed = fs::read(&path).unwrap();

    let mut damaged = sealed.clone();
    *damaged.last_mut().unwrap() ^= 1;
    for other in [&damaged[..], &sealed[..sealed.len() - 1], b"", b"another file"] {
        storage.set_file(&name, Some(other));
        assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::Differs);
        assert_eq!(storage.file(&name).unwrap(), other, "it is not replaced");
        assert_eq!(read(&stores, &disk.lib, &loc).unwrap(), b"a photo");
    }
    storage.set_file(&name, Some(&sealed));
    assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::Done);
    assert_eq!(read(&stores, &disk.lib, &loc).unwrap(), b"a photo");
}

#[test]
fn a_storage_that_does_not_answer_is_neither_a_missing_original_nor_a_damaged_one() {
    let (storage, disk, stores) = begin();
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    let mut elsewhere = storage.access("photos");
    elsewhere.bucket = "another".into();
    let wrong_bucket = open(&disk, elsewhere);
    storage.trouble(Trouble::default());
    assert!(unreachable(wrong_bucket.stat(&disk.lib, &loc)));

    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    for stores in [&stores, &wrong_bucket] {
        let opened = stores.open(&disk.lib, &loc).map(|_| ()).unwrap_err();
        assert!(matches!(opened, StoreError::Unreachable(_)), "{opened:?}");
        assert!(!opened.is_damage());
        assert!(unreachable(stores.stat(&disk.lib, &loc)));
        assert!(unreachable(
            stores.list(&disk.lib).unwrap().collect::<fotela_store::Result<Vec<_>>>()
        ));
    }
}

#[test]
fn a_missing_original_and_a_damaged_one_are_told_as_on_a_disk() {
    let (storage, disk, stores) = begin();
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    storage.trouble(Trouble {
        damaged_reads: true,
        ..Default::default()
    });
    assert!(stores.open(&disk.lib, &loc).map(|_| ()).unwrap_err().is_damage());

    storage.trouble(Trouble::default());
    storage.set_file(&there(&disk, &loc), None);
    assert_eq!(stores.stat(&disk.lib, &loc).unwrap(), None);
    let gone = stores.open(&disk.lib, &loc).map(|_| ()).unwrap_err();
    assert!(matches!(gone, StoreError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound));
}

fn restore(stores: &Stores, disk: &Disk, loc: &Locator, bytes: &[u8]) {
    let staged = stores.stage(&disk.lib, &mut &bytes[..]).unwrap();
    stores.restore(&disk.lib, staged, loc).unwrap();
    stores.sync_dirs(&disk.lib).unwrap();
}

#[test]
fn a_deleted_original_is_gone_at_once_and_leaves_the_storage_later_also_after_a_restart() {
    let (storage, disk, stores) = begin();
    let moved = put(&stores, &disk.lib, b"moved", 0).locator;
    stores.move_original(&disk.lib, &moved).unwrap();
    let here = put(&stores, &disk.lib, b"still here", 0).locator;
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    storage.asked();
    for loc in [&moved, &here] {
        stores.delete(&disk.lib, loc).unwrap();
    }
    stores.sync_dirs(&disk.lib).unwrap();
    assert_eq!(storage.asked(), Vec::<String>::new());
    assert!(storage.file(&there(&disk, &moved)).is_some());

    let again = open(&disk, storage.access("photos"));
    let noted = again.leaving(&disk.lib).unwrap();
    assert_eq!(noted.len(), 2);
    for loc in &noted {
        assert_eq!(again.stat(&disk.lib, loc).unwrap(), None);
        assert!(again.open(&disk.lib, loc).is_err());
        assert!(unreachable(again.let_go(&disk.lib, loc)));
    }
    assert_eq!(again.leaving(&disk.lib).unwrap(), noted, "the notes stay until it is done");

    storage.trouble(Trouble::default());
    assert_eq!(again.list(&disk.lib).unwrap().count(), 0);
    for loc in &noted {
        again.let_go(&disk.lib, loc).unwrap();
    }
    assert_eq!(again.leaving(&disk.lib).unwrap(), []);
    assert_eq!(storage.names(), Vec::<String>::new());
}

/// Runs `meanwhile` after the storage has the original, before its answer arrives.
fn while_it_moves(storage: &Pretend, stores: &Stores, disk: &Disk, loc: &Locator, meanwhile: impl FnOnce()) -> Moved {
    storage.trouble(Trouble {
        slow_answers: Some(Duration::from_millis(400)),
        ..Default::default()
    });
    let moved = std::thread::scope(|threads| {
        let moving = threads.spawn(|| stores.move_original(&disk.lib, loc).unwrap());
        while storage.file(&there(disk, loc)).is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        meanwhile();
        moving.join().unwrap()
    });
    storage.trouble(Trouble::default());
    moved
}

#[test]
fn an_original_purged_while_it_is_sent_leaves_the_storage_too() {
    let (storage, disk, stores) = begin();
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    let moved = while_it_moves(&storage, &stores, &disk, &loc, || {
        stores.delete(&disk.lib, &loc).unwrap();
    });
    assert_eq!(moved, Moved::Overtaken);
    assert_eq!(stores.leaving(&disk.lib).unwrap(), std::slice::from_ref(&loc));
    stores.let_go(&disk.lib, &loc).unwrap();
    assert_eq!(storage.names(), Vec::<String>::new());
}

#[test]
fn an_original_put_back_while_a_damaged_one_is_sent_is_the_one_that_stays() {
    let (storage, disk, stores) = begin();
    let bytes = photo(3 << 20);
    let loc = put(&stores, &disk.lib, &bytes, 0).locator;
    let mut damaged = fs::read(disk.original(&loc)).unwrap();
    damaged[1_500_000] ^= 1;
    fs::write(disk.original(&loc), &damaged).unwrap();

    let moved = while_it_moves(&storage, &stores, &disk, &loc, || restore(&stores, &disk, &loc, &bytes));
    assert_eq!(moved, Moved::Overtaken);
    assert!(read(&stores, &disk.lib, &loc).unwrap() == bytes);
    assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::Done);
    assert!(!disk.original(&loc).exists());
    assert!(read(&stores, &disk.lib, &loc).unwrap() == bytes);
}

#[test]
fn an_original_damaged_in_the_middle_is_doubted_once_it_was_read_and_can_be_put_back() {
    let (storage, disk, stores) = begin();
    let bytes = photo(3 << 20);
    let loc = put(&stores, &disk.lib, &bytes, 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    assert_eq!(stores.known(&disk.lib, &loc).unwrap(), Known::There);
    let mut damaged = storage.file(&there(&disk, &loc)).unwrap();
    damaged[1_500_000] ^= 1;
    storage.set_file(&there(&disk, &loc), Some(&damaged));

    assert!(read(&stores, &disk.lib, &loc).is_err());
    storage.asked();
    assert_eq!(stores.known(&disk.lib, &loc).unwrap(), Known::Lost);
    let beside = stores.beside(disk.root(), disk.root(), Durability::Skip).unwrap();
    assert_eq!(beside.known(&disk.lib, &loc).unwrap(), Known::Lost, "every store knows");
    restore(&stores, &disk, &loc, &bytes);
    assert_eq!(stores.known(&disk.lib, &loc).unwrap(), Known::Here(bytes.len() as u64));
    assert_eq!(storage.asked(), Vec::<String>::new());

    assert_eq!(stores.move_original(&disk.lib, &loc).unwrap(), Moved::Done);
    assert!(read(&stores, &disk.lib, &loc).unwrap() == bytes);
    assert_eq!(stores.known(&disk.lib, &loc).unwrap(), Known::There);
    assert_eq!(stores.leaving(&disk.lib).unwrap(), []);
}

#[test]
#[cfg(debug_assertions)]
fn a_thread_that_may_not_wait_for_a_storage_panics_when_it_asks() {
    let (storage, disk, stores) = begin();
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    storage.asked();
    let asked = std::thread::scope(|threads| {
        let asking = threads.spawn(|| {
            fotela_store::s3::forbid_on_this_thread();
            stores.known(&disk.lib, &loc).unwrap();
            stores.stat(&disk.lib, &loc)
        });
        asking.join().is_ok()
    });
    assert!(!asked);
    assert_eq!(storage.asked(), Vec::<String>::new());
}

#[test]
fn a_silent_storage_holds_up_one_reader_at_a_time_and_is_used_again_once_it_answers() {
    let (storage, disk, _) = begin();
    // Long enough that all those below come before it is tried again.
    let piece = Duration::from_secs(3);
    let patience = Patience { piece, ..PATIENCE };
    let stores = open_with(&disk, storage.access("photos"), patience);
    let loc = put(&stores, &disk.lib, b"a photo", 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    storage.trouble(Trouble {
        silent: true,
        ..Default::default()
    });
    let before = stores.failed_reads();
    let open = || stores.open(&disk.lib, &loc).map(|_| ());
    assert!(unreachable(open()));
    assert!(stores.failed_reads() > before);
    let asked = storage.connections();
    for _ in 0..20 {
        assert!(unreachable(open()));
    }
    assert_eq!(storage.connections(), asked, "they were told at once");
    storage.trouble(Trouble::default());
    std::thread::sleep(piece / 3);
    assert_eq!(read(&stores, &disk.lib, &loc).unwrap(), b"a photo");
}

#[test]
fn an_original_that_an_earlier_run_sent_counts_as_waiting_only_until_the_storage_was_asked() {
    let (storage, disk, stores) = begin();
    let sent = put(&stores, &disk.lib, b"sent", 0).locator;
    put(&stores, &disk.lib, b"not sent", 1);
    stores.send_original(&disk.lib, &sent).unwrap();
    let again = open(&disk, storage.access("photos"));
    assert_eq!(again.waits().unwrap().originals, 2);
    again.find_sent().unwrap();
    assert_eq!(again.waits().unwrap().originals, 1);
    assert_eq!(storage.names().len(), 1);
}

/// A copy of the data directory as a backup gives it back: without what says whose it is.
fn copy_of(disk: &Disk) -> tempfile::TempDir {
    let copy = tempfile::tempdir().unwrap();
    for folder in ["originals", "meta", "keys"] {
        copy_folder(&disk.root().join(folder), &copy.path().join(folder));
    }
    copy
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).into_iter().flatten() {
        let entry = entry.unwrap();
        let there = to.join(entry.file_name());
        match entry.file_type().unwrap().is_dir() {
            true => copy_folder(&entry.path(), &there),
            false => drop(fs::copy(entry.path(), there).unwrap()),
        }
    }
}

fn open_at(root: &std::path::Path, keys: &fotela_store::Keys, access: Access) -> Stores {
    let client = Client::new(access, PATIENCE).unwrap();
    SealedStore::open(root, root, Durability::Flush, Fence::new(), keys.clone())
        .and_then(|store| store.with_storage(Some(Storage::new(client))))
        .and_then(Stores::sealed)
        .unwrap()
}

#[test]
fn the_folder_is_the_first_ones_until_another_takes_it_over_and_no_record_is_replaced() {
    let (storage, disk, stores) = begin();
    assert_eq!(stores.owner().unwrap(), Owner::This);
    assert_eq!(storage.names(), ["photos/owner/1"]);
    let again = open(&disk, storage.access("photos"));
    assert_eq!(again.owner().unwrap(), Owner::This, "also after a restart");

    let copy = copy_of(&disk);
    let second = open_at(copy.path(), &disk.keys, storage.access("photos"));
    assert_eq!(second.owner().unwrap(), Owner::Another);
    assert_eq!(storage.names(), ["photos/owner/1"], "asking takes nothing");
    assert!(second.take_over().unwrap());
    assert_eq!(second.owner().unwrap(), Owner::This);
    assert_eq!(stores.owner().unwrap(), Owner::Another);
    assert!(!second.take_over().unwrap(), "it has it already");
    assert_eq!(storage.names(), ["photos/owner/1", "photos/owner/2"]);
    assert!(stores.take_over().unwrap(), "and back");
    assert_eq!(second.owner().unwrap(), Owner::Another);
}

#[test]
fn an_owner_whose_answer_was_lost_or_who_cannot_ask_does_not_lose_the_folder() {
    let (storage, _disk, stores) = begin();
    storage.trouble(Trouble {
        lost_answers: 1,
        ..Default::default()
    });
    assert!(unreachable(stores.owner()));
    assert_eq!(stores.owner().unwrap(), Owner::This);
    assert_eq!(storage.names(), ["photos/owner/1"]);
    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    assert!(unreachable(stores.owner()));
    assert!(unreachable(stores.take_over().map(|_| ())));
}

#[test]
fn of_two_that_take_the_folder_at_once_one_has_it() {
    let (storage, disk, _) = begin();
    let copies: Vec<_> = (0..4).map(|_| copy_of(&disk)).collect();
    let stores: Vec<_> = (copies.iter())
        .map(|copy| open_at(copy.path(), &disk.keys, storage.access("photos")))
        .collect();
    std::thread::scope(|scope| {
        for store in &stores {
            scope.spawn(|| store.take_over().unwrap());
        }
    });
    let owners = stores.iter().filter(|store| store.owner().unwrap() == Owner::This).count();
    assert_eq!(owners, 1);
}

#[test]
fn looking_at_a_folder_says_whose_it_may_be_and_changes_nothing() {
    let look = |storage: &Pretend| {
        let before = storage.names();
        let client = Client::new(storage.access("photos"), PATIENCE).unwrap();
        let found = Storage::new(client).look().unwrap();
        assert_eq!(storage.names(), before);
        found
    };
    let nothing = InFolder::default();
    let storage = Pretend::start();
    assert_eq!(look(&storage), nothing);

    // What a killed check leaves, and what makes a folder in some programs.
    storage.set_file("photos/fotela-check-0123456789ab/kept", Some(b"the first"));
    storage.set_file("photos/", Some(b""));
    storage.set_file("photographs/somebody.txt", Some(b"next to it"));
    assert_eq!(look(&storage), nothing);

    let (_, disk, _) = begin();
    let stores = open(&disk, storage.access("photos"));
    stores.owner().unwrap();
    let owned = InFolder {
        has_owner: true,
        ..Default::default()
    };
    assert_eq!(look(&storage), owned);
    let loc = put(&stores, &disk.lib, &photo(10), 0).locator;
    stores.move_original(&disk.lib, &loc).unwrap();
    let used = InFolder {
        libraries: vec![disk.lib.clone()],
        ..owned.clone()
    };
    assert_eq!(look(&storage), used);

    storage.set_file("photos/holiday.txt", Some(b"mine"));
    storage.set_file("photos/zebra/1", Some(b"mine"));
    let strange = Some("holiday.txt".to_owned());
    assert_eq!(look(&storage), InFolder { strange, ..used });
}

#[test]
fn a_listing_that_is_late_hides_no_owner() {
    let (storage, _disk, stores) = begin();
    storage.trouble(Trouble {
        old_listing: true,
        ..Default::default()
    });
    stores.owner().unwrap();
    let client = Client::new(storage.access("photos"), PATIENCE).unwrap();
    assert!(Storage::new(client).look().unwrap().has_owner);
}
