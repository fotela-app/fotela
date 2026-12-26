//! The encrypted store with its originals in S3-compatible storage: what a move leaves, and what a
//! storage that fails does to those who read.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::Duration;

use fotela_protocol::Locator;
use fotela_store::s3::pretend::{Pretend, Trouble};
use fotela_store::s3::{Access, Client, Patience};
use fotela_store::{BlobStore, Durability, Fence, Moved, SealedStore, StoreError, Stores};

use crate::sealed::{Disk, put, read};

const PATIENCE: Patience = Patience {
    connect: Duration::from_secs(5),
    stall: Duration::from_millis(500),
    answer: Duration::from_millis(500),
    pause: Duration::from_millis(5),
};

fn open(disk: &Disk, access: Access) -> Stores {
    let client = Client::new(access, PATIENCE).unwrap();
    SealedStore::open(disk.root(), disk.root(), Durability::Flush, Fence::new(), disk.keys.clone())
        .and_then(|store| store.with_storage(Some(Arc::new(client))))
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
        assert!(unreachable(stores.delete(&disk.lib, &loc)));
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
    stores.delete(&disk.lib, &loc).unwrap();
    assert_eq!(storage.names(), Vec::<String>::new());
    assert_eq!(stores.stat(&disk.lib, &loc).unwrap(), None);
    let gone = stores.open(&disk.lib, &loc).map(|_| ()).unwrap_err();
    assert!(matches!(gone, StoreError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound));
}
