//! The central property of P0 (design doc §8.2): after any sequence of
//! imports, operations, purges, restarts and index losses, the index that was
//! kept up to date equals the index rebuilt from the truth files.
//!
//! Merges are among the steps. A merge rebuilds the index, which would hide
//! any difference that had built up before it, so the live index is compared
//! with a rebuilt one right before each merge. The ids of absorbed assets
//! stay in the pool operations draw from: they must resolve to the kept
//! asset live exactly as they do in a rebuild.

mod common;
use common::*;
use fotela_core::{Error, GroupItem, Instance, MergePair, VerifyOptions};
use fotela_protocol::Op;
use serde_json::json;

/// How many merges the runs of this process made.
static MERGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How many people and faces operations they recorded, and how many of those
/// merged two people.
static FACE_OPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PERSON_MERGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How many ratings they recorded, and how many of those were cleared again.
static RATINGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static RATINGS_CLEARED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How many operations an importer from another service recorded: the index keeps what those were.
static BROUGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How many decisions to keep photos together they recorded, how many they took back, and how many
/// the rebuilt indexes held.
static DISTINCT_KEPT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DISTINCT_CLEARED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DISTINCT_ROWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How many rows the rebuilt indexes held of what importers brought: to assets, and albums.
static BROUGHT_ASSET_ROWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static BROUGHT_ALBUM_ROWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The number of rows a dump says a table has.
fn rows(dump: &str, table: &str) -> usize {
    let head = format!("# {table} (");
    let line = dump
        .lines()
        .find_map(|l| l.strip_prefix(&head))
        .expect("the table is in the dump");
    line.trim_end_matches(')').parse().unwrap()
}

/// Count an operation the journal took; `rated` holds the assets whose last
/// rating record set one.
fn recorded(op: &Op, actor: &str, rated: &mut Vec<String>) {
    use std::sync::atomic::Ordering::Relaxed;
    if actor != ACTORS[0] {
        BROUGHT.fetch_add(1, Relaxed);
    }
    let name = op.name();
    if name.starts_with("person.") || name.starts_with("face") {
        FACE_OPS.fetch_add(1, Relaxed);
    }
    if name == "person.merge" {
        PERSON_MERGES.fetch_add(1, Relaxed);
    }
    match op {
        Op::AssetDistinct { .. } => drop(DISTINCT_KEPT.fetch_add(1, Relaxed)),
        Op::AssetDistinctClear { .. } => drop(DISTINCT_CLEARED.fetch_add(1, Relaxed)),
        Op::FieldSet { asset, name, .. } if name == "rating" => {
            RATINGS.fetch_add(1, Relaxed);
            if !rated.contains(asset) {
                rated.push(asset.clone());
            }
        }
        Op::FieldClear { asset, name } if name == "rating" => {
            if let Some(i) = rated.iter().position(|r| r == asset) {
                rated.remove(i);
                RATINGS_CLEARED.fetch_add(1, Relaxed);
            }
        }
        _ => {}
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            Some(&items[self.below(items.len())])
        }
    }
    fn some<T: Clone>(&mut self, items: &[T], max: usize) -> Vec<T> {
        (0..1 + self.below(max)).filter_map(|_| self.pick(items).cloned()).collect()
    }
}

const TAGS: [&str; 6] = ["Beach", "beach", "BEACH", "家", "trip ", "Zürich"];
const ALBUMS: [&str; 3] = ["A1", "A2", "A3"];
/// A person, and the importers whose records the index remembers apart.
const ACTORS: [&str; 3] = ["user:test", "takeout", "migrate:example"];
/// Account ids albums are shown to.
const PEOPLE: [&str; 2] = ["01JDXP00000000000000000005", "01JDXP00000000000000000007"];
const GROUPS: [&str; 2] = ["01JDXQ00000000000000000003", "01JDXQ00000000000000000004"];
/// Few person ids and few boxes, so that decisions about one face by one or
/// several people meet, and merges find both verdicts on a face.
const PERSONS: [&str; 4] = ["anna", "bob", "cleo", "dan"];
const MEMBERS: [&str; 2] = ["01JDXS00000000000000000001", "01JDXS00000000000000000002"];
const LINKS: [&str; 3] = [
    "01JDXT00000000000000000001",
    "01JDXT00000000000000000002",
    "01JDXT00000000000000000003",
];
const DISTINCT: [&str; 4] = [
    "01JDXV00000000000000000001",
    "01JDXV00000000000000000002",
    "01JDXV00000000000000000003",
    "01JDXV00000000000000000004",
];
const BOXES: [[u16; 4]; 3] = [[0, 0, 5000, 5000], [5000, 5000, 5000, 5000], [1200, 800, 950, 1300]];
/// The two models this build knows and one it does not, which is kept all the same.
const FACE_MODELS: [&str; 3] = ["sface", "edgeface", "arcface-r100"];

fn random_op(rng: &mut Rng, assets: &[String], gone: &[String], rated: &[String]) -> Option<Op> {
    // Mostly live assets, sometimes one that was purged: the live path must
    // refuse those, and that refusal must not disturb anything.
    let pool: Vec<String> = if rng.below(10) == 0 && !gone.is_empty() {
        gone.to_vec()
    } else {
        assets.to_vec()
    };
    let some = rng.some(&pool, 3);
    let one = rng.pick(&pool).cloned()?;
    let album = ALBUMS[rng.below(3)];
    let tag = TAGS[rng.below(TAGS.len())];
    let person = PERSONS[rng.below(PERSONS.len())];
    let faces: Vec<_> = some
        .iter()
        .map(|asset| json!({"asset": asset, "box": BOXES[rng.below(BOXES.len())]}))
        .collect();
    let (name, args) = match rng.below(49) {
        0 | 1 => ("tag.add", json!({"assets": some, "tag": tag})),
        2 => ("tag.remove", json!({"assets": some, "tag": tag})),
        3 => ("favorite.set", json!({"assets": some, "value": rng.below(2) == 0})),
        4 => (
            "album.create",
            json!({"album_id": album, "title": format!("Album {}", rng.below(100))}),
        ),
        5 => (
            "album.rename",
            json!({"album_id": album, "title": format!("Renamed {}", rng.below(100))}),
        ),
        6 => ("album.delete", json!({"album_id": album})),
        7 | 8 => ("album.add", json!({"album_id": album, "assets": some})),
        9 => ("album.remove", json!({"album_id": album, "assets": some})),
        10 => {
            let (name, value) = match rng.below(4) {
                0 => ("title", json!(format!("Title {}", rng.below(50)))),
                1 => ("description", json!("words")),
                2 => (
                    "captured",
                    json!({"local": format!("20{:02}-03-04T05:06:07", rng.below(30)), "offset_min": 60 * (rng.below(25) as i64 - 12)}),
                ),
                _ => (
                    "gps",
                    json!({"lat": rng.below(180) as f64 - 90.0, "lon": rng.below(360) as f64 / 2.0 - 90.0}),
                ),
            };
            ("field.set", json!({"asset": one, "name": name, "value": value}))
        }
        11 => {
            let name = ["title", "description", "captured", "gps"][rng.below(4)];
            ("field.clear", json!({"asset": one, "name": name}))
        }
        12 => ("asset.trash", json!({"assets": some})),
        13 => ("asset.restore", json!({"assets": some})),
        14 => ("album.share", json!({"album_id": album, "shared": rng.below(2) == 0})),
        15 => (
            "album.grant",
            json!({"album_id": album, "account_id": PEOPLE[rng.below(PEOPLE.len())], "level": "reader"}),
        ),
        16 => (
            "album.revoke",
            json!({"album_id": album, "account_id": PEOPLE[rng.below(PEOPLE.len())]}),
        ),
        17..=19 => (
            "person.create",
            json!({"person_id": person, "name": format!(" Person {} ", rng.below(100))}),
        ),
        20 => (
            "person.rename",
            json!({"person_id": person, "name": format!("Renamed {}", rng.below(100))}),
        ),
        21 | 22 => (
            "person.merge",
            json!({"person_id": person, "into": PERSONS[rng.below(PERSONS.len())]}),
        ),
        23 => ("person.delete", json!({"person_id": person})),
        24 | 25 => ("face.assign", json!({"person_id": person, "faces": faces})),
        26 => ("face.reject", json!({"person_id": person, "faces": faces})),
        27 => ("face.clear", json!({"person_id": person, "faces": faces})),
        28 => ("face.ignore", json!({"faces": faces, "value": rng.below(3) != 0})),
        29 => ("faces.enable", json!({"value": rng.below(2) == 0})),
        30 => ("faces.model", json!({"model": FACE_MODELS[rng.below(FACE_MODELS.len())]})),
        31 => ("face.skip", json!({"faces": faces, "value": rng.below(3) != 0})),
        // 0 is refused live.
        32 => ("field.set", json!({"asset": one, "name": "rating", "value": rng.below(6)})),
        // Cleared where one was set: drawn from all assets, a clear would seldom meet a rating.
        33 => (
            "field.clear",
            json!({"asset": rng.pick(rated).cloned().unwrap_or(one), "name": "rating"}),
        ),
        34 => (
            "album.grant_group",
            json!({"album_id": album, "group_id": GROUPS[rng.below(GROUPS.len())], "level": "reader"}),
        ),
        35 => (
            "album.revoke_group",
            json!({"album_id": album, "group_id": GROUPS[rng.below(GROUPS.len())]}),
        ),
        36 => (
            "album.leave",
            json!({"album_id": album, "account_id": PEOPLE[rng.below(PEOPLE.len())]}),
        ),
        37 => (
            "person.link",
            json!({"person_id": person, "member_id": MEMBERS[rng.below(MEMBERS.len())]}),
        ),
        38 => ("person.unlink", json!({"person_id": person})),
        39 => (
            "album.collect",
            json!({"album_id": album, "link_id": LINKS[rng.below(LINKS.len())],
                   "ends": ([None, Some("2027-01-13T10:00:00Z")][rng.below(2)]),
                   "on": rng.below(3) != 0, "review": rng.below(2) == 0, "guests_see": rng.below(2) == 0}),
        ),
        40 => (
            "album.collect_remove",
            json!({"album_id": album, "link_id": LINKS[rng.below(LINKS.len())]}),
        ),
        41 => (
            "asset.guest",
            json!({"asset_id": one, "album_id": album, "link_id": LINKS[rng.below(LINKS.len())],
                   "guest_id": (["0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210"][rng.below(2)]),
                   "name": "Rose", "waiting": rng.below(3) != 0}),
        ),
        42 => ("asset.release", json!({"asset_id": one})),
        // Few ids, so that a decision is cleared, and an id used again once a purge took its
        // decision; few of the assets, so that decisions share photos and lose them to purges.
        43..=45 => {
            let few = &pool[..pool.len().min(6)];
            let mut assets = rng.some(few, 4);
            assets.extend(rng.pick(few).cloned());
            assets.sort();
            assets.dedup();
            if assets.len() < 2 {
                return None;
            }
            (
                "asset.distinct",
                json!({"distinct_id": DISTINCT[rng.below(DISTINCT.len())], "assets": assets, "value": true}),
            )
        }
        46 => (
            "asset.distinct",
            json!({"distinct_id": DISTINCT[rng.below(DISTINCT.len())], "value": false}),
        ),
        _ => ("asset.purge", json!({"asset": one})),
    };
    Some(Op::parse(name, &args).unwrap().unwrap())
}

fn check(inst: &Instance, context: &str) {
    let report = inst.verify(None, VerifyOptions { full: true }).unwrap();
    assert!(report.ok(), "{context}: {:#?}", report.errors);
}

fn run(seed: u64, steps: usize) {
    let sb = Sandbox::new();
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut inst = Some(sb.open());
    let mut next_file = 0u32;
    let mut gone: Vec<String> = Vec::new();
    let mut rated: Vec<String> = Vec::new();

    for step in 0..steps {
        let context = format!("seed {seed}, step {step}");
        let live = sb.asset_ids();
        match rng.below(20) {
            // Import a few new files: dated, undated, and a Live Photo pair.
            0..=3 => {
                for _ in 0..1 + rng.below(6) {
                    next_file += 1;
                    let n = next_file;
                    match rng.below(6) {
                        0 => drop(sb.write(&format!("d{}/s{n}.png", n % 3), &screenshot(n))),
                        // A short video with no picture of its name: what a merge absorbs.
                        2 => drop(sb.write(&format!("d{}/VID_{n}.MOV", n % 3), &live_video(n))),
                        1 => {
                            sb.write(&format!("IMG_{n}.HEIC"), &photo(n));
                            sb.write(&format!("IMG_{n}.MOV"), &live_video(n));
                        }
                        _ => drop(sb.write(&format!("d{}/p{n}.jpg", n % 3), &photo(n))),
                    }
                }
                inst.as_ref().unwrap().import("family", &sb.src()).unwrap();
            }
            // A new process.
            4 => {
                drop(inst.take());
                inst = Some(sb.open());
            }
            // Lose the index.
            5 => {
                drop(inst.take());
                std::fs::remove_file(sb.data().join("db/index.db")).unwrap();
                inst = Some(sb.open());
            }
            // An explicit rebuild must not change anything observable.
            6 => {
                let i = inst.as_mut().unwrap();
                let before = i.dump().unwrap();
                i.rebuild_index().unwrap();
                assert_eq!(i.dump().unwrap(), before, "{context}");
            }
            // Merge a video into a picture. Refused when one is in the trash.
            10 => {
                let (pictures, videos) = sb.merge_candidates();
                let (Some(kept), Some(absorbed)) = (rng.pick(&pictures).cloned(), rng.pick(&videos).cloned()) else {
                    continue;
                };
                let i = inst.as_mut().unwrap();
                check(i, &format!("{context}, before a merge"));
                match i.merge("family", &[MergePair { kept, absorbed }], true) {
                    Ok(report) => {
                        assert_eq!(report.merged.len(), 1, "{context}");
                        MERGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        check(i, &format!("{context}, after a merge"));
                    }
                    Err(Error::Rejected(_)) => {}
                    Err(e) => panic!("{context}: {e}"),
                }
            }
            // Several operations in one flush; each sees the ones before it.
            7..=9 => {
                let mut items = Vec::new();
                let mut purging = Vec::new();
                let mut ops = Vec::new();
                for _ in 0..1 + rng.below(12) {
                    let Some(op) = random_op(&mut rng, &live, &gone, &rated) else {
                        continue;
                    };
                    let actor = ACTORS[rng.below(ACTORS.len())];
                    ops.push((op.clone(), actor));
                    purging.push(match &op {
                        Op::AssetPurge { asset, .. } => Some(asset.clone()),
                        _ => None,
                    });
                    items.push(GroupItem {
                        op,
                        op_id: None,
                        actor: actor.into(),
                    });
                }
                let results = match inst.as_ref().unwrap().submit_group("family", items) {
                    Ok(results) => results,
                    Err(e) => panic!("{context}: {e}"),
                };
                for ((result, purged), (op, actor)) in results.into_iter().zip(purging).zip(ops) {
                    if result.is_ok() {
                        gone.extend(purged);
                        recorded(&op, actor, &mut rated);
                    }
                }
            }
            _ => {
                let Some(op) = random_op(&mut rng, &live, &gone, &rated) else {
                    continue;
                };
                let purged = match &op {
                    Op::AssetPurge { asset, .. } => Some(asset.clone()),
                    _ => None,
                };
                let actor = ACTORS[rng.below(ACTORS.len())];
                match inst.as_ref().unwrap().submit("family", op.clone(), None, actor) {
                    Ok(_) => {
                        gone.extend(purged);
                        recorded(&op, actor, &mut rated);
                    }
                    Err(Error::Rejected(_)) => {}
                    Err(e) => panic!("{context}: {e}"),
                }
            }
        }
        if step % 7 == 6 {
            check(inst.as_ref().unwrap(), &context);
        }
    }

    let i = inst.as_mut().unwrap();
    check(i, &format!("seed {seed}, end"));
    let live = i.dump().unwrap();
    i.rebuild_index().unwrap();
    let first = i.dump().unwrap();
    i.rebuild_index().unwrap();
    assert_eq!(first, i.dump().unwrap(), "seed {seed}: rebuilding twice gives the same index");
    assert_eq!(live, first, "seed {seed}: the live index equals the rebuilt one");
    for (table, count) in [
        ("brought_asset", &BROUGHT_ASSET_ROWS),
        ("brought_album", &BROUGHT_ALBUM_ROWS),
        ("distinct_set", &DISTINCT_ROWS),
    ] {
        count.fetch_add(rows(&first, table), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Floors well below what the 24 seeds recorded when this was written.
const FACE_OPS_AT_LEAST: usize = 200;
const PERSON_MERGES_AT_LEAST: usize = 10;
const RATINGS_AT_LEAST: usize = 20;
const RATINGS_CLEARED_AT_LEAST: usize = 8;
const BROUGHT_AT_LEAST: usize = 200;
const DISTINCT_KEPT_AT_LEAST: usize = 40;
const DISTINCT_CLEARED_AT_LEAST: usize = 8;
const DISTINCT_ROWS_AT_LEAST: usize = 10;
const BROUGHT_ASSET_ROWS_AT_LEAST: usize = 100;
const BROUGHT_ALBUM_ROWS_AT_LEAST: usize = 10;

#[test]
fn live_index_equals_rebuilt_index() {
    for seed in 1..=24 {
        run(seed, 90);
    }
    let merges = MERGES.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!("the 24 seeds made {merges} merges");
    assert!(merges >= 10, "only {merges} merges: the runs no longer exercise merging");
    let (faces, people) = (
        FACE_OPS.load(std::sync::atomic::Ordering::Relaxed),
        PERSON_MERGES.load(std::sync::atomic::Ordering::Relaxed),
    );
    eprintln!("they recorded {faces} people and faces operations, {people} of them merges of two people");
    let (ratings, cleared) = (
        RATINGS.load(std::sync::atomic::Ordering::Relaxed),
        RATINGS_CLEARED.load(std::sync::atomic::Ordering::Relaxed),
    );
    eprintln!("they recorded {ratings} ratings, {cleared} of them cleared again");
    assert!(
        faces >= FACE_OPS_AT_LEAST,
        "only {faces}: the runs no longer exercise people and faces"
    );
    assert!(
        people >= PERSON_MERGES_AT_LEAST,
        "only {people}: the runs no longer merge people"
    );
    assert!(ratings >= RATINGS_AT_LEAST, "only {ratings}: the runs no longer rate");
    assert!(
        cleared >= RATINGS_CLEARED_AT_LEAST,
        "only {cleared}: the runs no longer clear a rating"
    );
    let (kept, cleared, held) = (
        DISTINCT_KEPT.load(std::sync::atomic::Ordering::Relaxed),
        DISTINCT_CLEARED.load(std::sync::atomic::Ordering::Relaxed),
        DISTINCT_ROWS.load(std::sync::atomic::Ordering::Relaxed),
    );
    eprintln!("they kept photos together {kept} times and took {cleared} back; the rebuilt indexes hold {held}");
    assert!(
        kept >= DISTINCT_KEPT_AT_LEAST && cleared >= DISTINCT_CLEARED_AT_LEAST && held >= DISTINCT_ROWS_AT_LEAST,
        "only {kept}, {cleared} and {held}: the runs no longer exercise keeping photos together"
    );
    let brought = BROUGHT.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!("an importer recorded {brought} of the operations");
    assert!(
        brought >= BROUGHT_AT_LEAST,
        "only {brought}: the runs no longer record as an importer"
    );
    let (assets, albums) = (
        BROUGHT_ASSET_ROWS.load(std::sync::atomic::Ordering::Relaxed),
        BROUGHT_ALBUM_ROWS.load(std::sync::atomic::Ordering::Relaxed),
    );
    eprintln!("the rebuilt indexes remember {assets} things brought to assets and {albums} albums");
    assert!(
        assets >= BROUGHT_ASSET_ROWS_AT_LEAST && albums >= BROUGHT_ALBUM_ROWS_AT_LEAST,
        "only {assets} and {albums}: the runs no longer compare what an importer brought"
    );
}

/// More seeds, longer runs: `cargo test -- --ignored`.
#[test]
#[ignore]
fn live_index_equals_rebuilt_index_long() {
    // Each run has a data directory of its own, so they can go side by side.
    std::thread::scope(|s| {
        for first in 100..104 {
            s.spawn(move || (first..=400).step_by(4).for_each(|seed| run(seed, 250)));
        }
    });
    eprintln!(
        "the long run made {} merges, and recorded {} people and faces operations, {} of them merges of two people",
        MERGES.load(std::sync::atomic::Ordering::Relaxed),
        FACE_OPS.load(std::sync::atomic::Ordering::Relaxed),
        PERSON_MERGES.load(std::sync::atomic::Ordering::Relaxed),
    );
}
