//! The search vector tables (`src/vectors.rs`): what survives a new process,
//! a crash and a purge, and what is never mixed.

use fotela_protocol::{ContentHash, LibraryDoc, LibraryId, Slug, Timestamp};
use fotela_store::{DerivedStore, PlainStore, VectorSpace, VectorStore};
use std::fs;
use std::path::{Path, PathBuf};

const DIM: u16 = 8;

fn store_in(root: &Path) -> (PlainStore, LibraryId) {
    let store = PlainStore::open(root).unwrap();
    let id = LibraryId::from_u128(42);
    if store.libraries().unwrap().is_empty() {
        let doc = LibraryDoc {
            v: 1,
            library_id: id.clone(),
            slug: Slug::parse("family").unwrap(),
            name: "Family".into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: None,
        };
        store.create_library(&doc).unwrap();
    }
    (store, id)
}

fn space(identity: &str) -> VectorSpace {
    VectorSpace::new(identity, DIM).unwrap()
}

fn hash(n: u32) -> ContentHash {
    ContentHash::from_bytes(blake3::hash(&n.to_le_bytes()).as_bytes())
}

/// A unit vector pointing along axis `n % DIM`, a little towards the next.
fn unit(n: u32) -> Vec<f32> {
    let mut v = vec![0f32; usize::from(DIM)];
    v[n as usize % usize::from(DIM)] = 0.8;
    v[(n as usize + 1) % usize::from(DIM)] = 0.6;
    v
}

fn folder(root: &Path, identity: &str) -> PathBuf {
    root.join("derived/family").join(format!("vectors-{identity}"))
}

/// Every live vector of `hashes` the table gives back, by hash.
fn read_back(store: &PlainStore, lib: &LibraryId, sp: &VectorSpace, hashes: &[ContentHash]) -> Vec<(ContentHash, Vec<f32>)> {
    let table = store.vectors(lib, sp).unwrap();
    let slots: Vec<(ContentHash, u32)> = hashes
        .iter()
        .filter_map(|h| table.get(h).map(|s| (h.clone(), s.index)))
        .collect();
    let mut out = Vec::new();
    table
        .scan(&slots.iter().map(|(_, s)| *s).collect::<Vec<_>>(), |slot, v| {
            let h = slots.iter().find(|(_, s)| *s == slot).unwrap().0.clone();
            out.push((h, v.to_vec()));
        })
        .unwrap();
    out
}

#[test]
fn appended_vectors_are_read_back_by_a_new_process() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    let hashes: Vec<ContentHash> = (0..5).map(hash).collect();
    {
        let (store, lib) = store_in(dir.path());
        let table = store.vectors(&lib, &sp).unwrap();
        for (i, h) in hashes.iter().enumerate() {
            table.append(h, 6, 1, &unit(i as u32)).unwrap();
        }
    }
    let (store, lib) = store_in(dir.path());
    let table = store.vectors(&lib, &sp).unwrap();
    assert_eq!(table.len(), 5);
    assert_eq!(table.get(&hashes[2]).map(|s| (s.orientation, s.pixels)), Some((6, 1)));
    let back = read_back(&store, &lib, &sp, &hashes);
    assert_eq!(back.len(), 5);
    for (h, v) in back {
        let i = hashes.iter().position(|x| *x == h).unwrap();
        assert_eq!(v, unit(i as u32));
    }
    assert_eq!(store.vector_spaces(&lib).unwrap(), vec!["eg2-00000001".to_owned()]);
}

#[test]
fn a_torn_tail_is_cut_off_when_the_table_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    {
        let (store, lib) = store_in(dir.path());
        let table = store.vectors(&lib, &sp).unwrap();
        for i in 0..3 {
            table.append(&hash(i), 1, 1, &unit(i)).unwrap();
        }
    }
    let rows = folder(dir.path(), "eg2-00000001").join("rows");
    let vectors = folder(dir.path(), "eg2-00000001").join("vectors");
    // The third vector half written; a fourth row with no vector at all.
    let len = fs::metadata(&vectors).unwrap().len();
    fs::File::options()
        .write(true)
        .open(&vectors)
        .unwrap()
        .set_len(len - 10)
        .unwrap();
    let mut row_bytes = fs::read(&rows).unwrap();
    let extra = row_bytes[64..100].to_vec();
    row_bytes.extend_from_slice(&extra);
    fs::write(&rows, &row_bytes).unwrap();

    let (store, lib) = store_in(dir.path());
    let table = store.vectors(&lib, &sp).unwrap();
    assert_eq!(table.len(), 2);
    assert!(table.get(&hash(2)).is_none());
    assert_eq!(fs::metadata(&rows).unwrap().len(), 64 + 2 * 36);
    assert_eq!(fs::metadata(&vectors).unwrap().len(), 64 + 2 * 4 * u64::from(DIM));
    // Appending goes on from there.
    table.append(&hash(2), 1, 1, &unit(2)).unwrap();
    assert_eq!(read_back(&store, &lib, &sp, &(0..3).map(hash).collect::<Vec<_>>()).len(), 3);
}

#[test]
fn a_killed_vector_is_not_scanned_and_stays_killed_in_a_new_process() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    let hashes: Vec<ContentHash> = (0..8).map(hash).collect();
    {
        let (store, lib) = store_in(dir.path());
        let table = store.vectors(&lib, &sp).unwrap();
        for (i, h) in hashes.iter().enumerate() {
            table.append(h, 1, 1, &unit(i as u32)).unwrap();
        }
        let slot = table.get(&hashes[3]).unwrap().index;
        assert!(table.kill(&hashes[3]).unwrap());
        assert!(!table.kill(&hashes[3]).unwrap(), "a second kill finds nothing");
        let mut seen = Vec::new();
        table.scan(&[slot], |s, _| seen.push(s)).unwrap();
        assert!(seen.is_empty());
    }
    let (store, lib) = store_in(dir.path());
    let back = read_back(&store, &lib, &sp, &hashes);
    assert_eq!(back.len(), 7);
    assert!(back.iter().all(|(h, _)| *h != hashes[3]));
}

#[test]
fn purging_a_photo_kills_its_vector_in_every_space_also_one_not_opened_yet() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two) = (space("eg2-00000001"), space("dual-00000002"));
    {
        let (store, lib) = store_in(dir.path());
        for sp in [&one, &two] {
            let table = store.vectors(&lib, sp).unwrap();
            table.append(&hash(1), 1, 1, &unit(1)).unwrap();
            table.append(&hash(2), 1, 1, &unit(2)).unwrap();
        }
        store.put_derived(&lib, "thumb256-v1", &hash(1), b"jpeg").unwrap();
    }
    let (store, lib) = store_in(dir.path());
    assert_eq!(
        store.remove_derived(&lib, &hash(1)).unwrap(),
        3,
        "a thumbnail and two vectors"
    );
    for sp in [&one, &two] {
        let table = store.vectors(&lib, sp).unwrap();
        assert!(table.get(&hash(1)).is_none());
        assert!(table.get(&hash(2)).is_some());
    }
    // A vector appended after the purge removed it is killed by the purge's
    // check after writing, as a thumbnail is.
    let table = store.vectors(&lib, &one).unwrap();
    table.append(&hash(1), 1, 1, &unit(1)).unwrap();
    assert_eq!(store.remove_derived(&lib, &hash(1)).unwrap(), 1);
    assert!(table.get(&hash(1)).is_none());
}

#[test]
fn dead_rows_are_compacted_away_at_open_once_more_than_a_quarter_are_dead() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    let hashes: Vec<ContentHash> = (0..12).map(hash).collect();
    {
        let (store, lib) = store_in(dir.path());
        let table = store.vectors(&lib, &sp).unwrap();
        for (i, h) in hashes.iter().enumerate() {
            table.append(h, 1, 1, &unit(i as u32)).unwrap();
        }
        // Three of twelve dead: a quarter, not more.
        for h in &hashes[..3] {
            table.kill(h).unwrap();
        }
    }
    let rows = folder(dir.path(), "eg2-00000001").join("rows");
    {
        let (store, lib) = store_in(dir.path());
        store.vectors(&lib, &sp).unwrap();
        assert_eq!(fs::metadata(&rows).unwrap().len(), 64 + 12 * 36, "not compacted yet");
        store.vectors(&lib, &sp).unwrap().kill(&hashes[3]).unwrap();
    }
    let (store, lib) = store_in(dir.path());
    let table = store.vectors(&lib, &sp).unwrap();
    assert_eq!(fs::metadata(&rows).unwrap().len(), 64 + 8 * 36, "compacted");
    assert_eq!(table.len(), 8);
    let back = read_back(&store, &lib, &sp, &hashes);
    assert_eq!(back.len(), 8);
    for (h, v) in back {
        let i = hashes.iter().position(|x| *x == h).unwrap();
        assert!(i >= 4);
        assert_eq!(v, unit(i as u32), "each vector stays with its photo");
    }
}

#[test]
fn a_compaction_cut_short_leaves_an_empty_table_never_a_mixed_one() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    {
        let (store, lib) = store_in(dir.path());
        let table = store.vectors(&lib, &sp).unwrap();
        for i in 0..4 {
            table.append(&hash(i), 1, 1, &unit(i)).unwrap();
        }
    }
    // As if the new vectors file were renamed into place and the rows not:
    // the generation in its header moved on.
    let vectors = folder(dir.path(), "eg2-00000001").join("vectors");
    let mut bytes = fs::read(&vectors).unwrap();
    bytes[8] += 1;
    fs::write(&vectors, &bytes).unwrap();
    let (store, lib) = store_in(dir.path());
    assert!(store.vectors(&lib, &sp).unwrap().is_empty());
}

#[test]
fn a_table_of_another_length_under_the_same_identity_is_started_afresh_not_mixed() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (store, lib) = store_in(dir.path());
        store
            .vectors(&lib, &space("eg2-00000001"))
            .unwrap()
            .append(&hash(1), 1, 1, &unit(1))
            .unwrap();
    }
    let (store, lib) = store_in(dir.path());
    let other = VectorSpace::new("eg2-00000001", 4).unwrap();
    let table = store.vectors(&lib, &other).unwrap();
    assert!(table.is_empty());
    assert!(
        store.vectors(&lib, &space("eg2-00000001")).is_err(),
        "one length per identity in a process"
    );
}

#[test]
fn a_vector_of_zeros_left_by_a_power_cut_is_not_scanned_and_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    {
        let (store, lib) = store_in(dir.path());
        let table = store.vectors(&lib, &sp).unwrap();
        for i in 0..3 {
            table.append(&hash(i), 1, 1, &unit(i)).unwrap();
        }
    }
    let vectors = folder(dir.path(), "eg2-00000001").join("vectors");
    let mut bytes = fs::read(&vectors).unwrap();
    let at = 64 + 4 * usize::from(DIM);
    bytes[at..at + 4 * usize::from(DIM)].fill(0);
    fs::write(&vectors, &bytes).unwrap();

    let (store, lib) = store_in(dir.path());
    let hashes: Vec<ContentHash> = (0..3).map(hash).collect();
    let back = read_back(&store, &lib, &sp, &hashes);
    assert_eq!(back.len(), 2);
    let table = store.vectors(&lib, &sp).unwrap();
    assert!(table.get(&hash(1)).is_none(), "killed, so that it is embedded again");
}

#[test]
fn appending_a_photo_again_replaces_its_vector() {
    let dir = tempfile::tempdir().unwrap();
    let sp = space("eg2-00000001");
    let (store, lib) = store_in(dir.path());
    let table = store.vectors(&lib, &sp).unwrap();
    table.append(&hash(1), 1, 1, &unit(1)).unwrap();
    table.append(&hash(1), 3, 2, &unit(4)).unwrap();
    assert_eq!(table.len(), 1);
    drop((table, store));
    let (store, lib) = store_in(dir.path());
    let back = read_back(&store, &lib, &sp, &[hash(1)]);
    assert_eq!(back, vec![(hash(1), unit(4))]);
    assert_eq!(store.vectors(&lib, &sp).unwrap().get(&hash(1)).unwrap().orientation, 3);
}

#[test]
fn a_vector_of_another_length_or_not_of_unit_length_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lib) = store_in(dir.path());
    let table = store.vectors(&lib, &space("eg2-00000001")).unwrap();
    assert!(table.append(&hash(1), 1, 1, &[1.0; 4]).is_err());
    assert!(table.append(&hash(1), 1, 1, &[0.5; DIM as usize]).is_err());
    let mut nan = unit(1);
    nan[0] = f32::NAN;
    assert!(table.append(&hash(1), 1, 1, &nan).is_err());
    assert!(table.is_empty());
    assert!(VectorSpace::new("Eg2", DIM).is_err());
    assert!(VectorSpace::new("eg2-00000001", 0).is_err());
}

#[test]
fn removing_a_space_removes_its_files_and_stops_its_table_and_leaves_the_other_space() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two) = (space("eg2-00000001"), space("eg2-00000002"));
    let (store, lib) = store_in(dir.path());
    let kept = store.vectors(&lib, &one).unwrap();
    kept.append(&hash(1), 1, 1, &unit(1)).unwrap();
    let old = store.vectors(&lib, &two).unwrap();
    old.append(&hash(1), 1, 1, &unit(1)).unwrap();
    assert!(store.remove_vector_space(&lib, "eg2-00000002").unwrap());
    assert!(!folder(dir.path(), "eg2-00000002").exists());
    assert!(old.append(&hash(2), 1, 1, &unit(2)).is_err(), "a removed table takes nothing");
    assert!(!folder(dir.path(), "eg2-00000002").exists());
    assert!(!store.remove_vector_space(&lib, "eg2-00000002").unwrap());
    assert_eq!(store.vector_spaces(&lib).unwrap(), vec!["eg2-00000001".to_owned()]);
    assert_eq!(kept.len(), 1);
}

#[test]
fn a_scan_reads_slots_far_apart_and_in_any_order() {
    let dir = tempfile::tempdir().unwrap();
    // Long vectors, so that the slots asked for fall in several chunks.
    let sp = VectorSpace::new("eg2-00000001", 4096).unwrap();
    let (store, lib) = store_in(dir.path());
    let table = store.vectors(&lib, &sp).unwrap();
    let vector = |n: u32| {
        let mut v = vec![0f32; 4096];
        v[n as usize] = 1.0;
        v
    };
    for i in 0..600 {
        table.append(&hash(i), 1, 1, &vector(i)).unwrap();
    }
    let asked = [599u32, 0, 300, 301, 2, 599];
    let mut seen = Vec::new();
    table
        .scan(&asked, |slot, v| {
            assert_eq!(v[slot as usize], 1.0);
            seen.push(slot);
        })
        .unwrap();
    assert_eq!(seen, vec![0, 2, 300, 301, 599]);
}
