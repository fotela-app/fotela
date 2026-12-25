//! The property of the changes feed (design doc §31): whatever happens to a
//! library, a client that follows its changes ends with the same view as one
//! that reads everything. What "everything" is comes from the asset and album
//! tables and `Viewer::asset`, not from the feed.

use crate::common;
use common::*;
use fotela_core::{Changes, Error, Instance, MergePair, Viewer};
use fotela_index::Index;
use fotela_protocol::Op;
use serde_json::{Value, json};
use std::collections::BTreeMap;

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
    fn some(&mut self, items: &[String], max: usize) -> Vec<String> {
        (0..1 + self.below(max))
            .map(|_| items[self.below(items.len())].clone())
            .collect()
    }
}

fn op(name: &str, args: Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn random_op(rng: &mut Rng, assets: &[String]) -> Op {
    let some = rng.some(assets, 3);
    let one = some[0].clone();
    let album = ["A1", "A2", "A3"][rng.below(3)];
    let tag = ["Beach", "BEACH", "家"][rng.below(3)];
    match rng.below(14) {
        0 | 1 => op("tag.add", json!({"assets": some, "tag": tag})),
        2 => op("tag.remove", json!({"assets": some, "tag": tag})),
        3 => op("favorite.set", json!({"assets": some, "value": rng.below(2) == 0})),
        4 => op(
            "album.create",
            json!({"album_id": album, "title": format!("T{}", rng.below(99))}),
        ),
        5 => op(
            "album.rename",
            json!({"album_id": album, "title": format!("R{}", rng.below(99))}),
        ),
        6 => op("album.delete", json!({"album_id": album})),
        7 | 8 => op("album.add", json!({"album_id": album, "assets": some})),
        9 => op("album.remove", json!({"album_id": album, "assets": some})),
        10 => op(
            "field.set",
            json!({"asset": one, "name": "title", "value": format!("t{}", rng.below(99))}),
        ),
        11 => op("field.clear", json!({"asset": one, "name": "title"})),
        12 => match rng.below(2) {
            0 => op("asset.trash", json!({"assets": some})),
            _ => op("asset.restore", json!({"assets": some})),
        },
        _ => op("asset.purge", json!({"asset": one})),
    }
}

type State = BTreeMap<(String, String), Value>;

/// A client: what it holds, and where it continues from.
#[derive(Default)]
struct Client {
    state: State,
    position: Option<String>,
    started_over: u32,
}

impl Client {
    /// Ask once. Whether there is more to ask for.
    fn step(&mut self, viewer: &Viewer, limit: u32) -> bool {
        match viewer.changes("family", self.position.as_deref(), limit, "v").unwrap() {
            Changes::StartOver => {
                self.state.clear();
                self.position = None;
                self.started_over += 1;
                true
            }
            Changes::Page(page) => {
                assert!(page.changes.len() <= limit as usize);
                for change in page.changes {
                    let key = (change.kind.to_owned(), change.id.clone());
                    let entry = serde_json::to_value(&change).unwrap();
                    if change.gone {
                        self.state.remove(&key);
                    } else {
                        self.state.insert(key, entry[change.kind].clone());
                    }
                }
                self.position = Some(page.position);
                page.more
            }
        }
    }

    fn catch_up(&mut self, viewer: &Viewer, rng: &mut Rng) {
        for _ in 0..2000 {
            if !self.step(viewer, 1 + rng.below(7) as u32) {
                return;
            }
        }
        panic!("the feed does not end");
    }
}

/// The whole library, without the feed.
fn everything(sb: &Sandbox, viewer: &Viewer) -> State {
    let ix = Index::open_read_only(&fotela_index::IndexFile::plain(sb.data().join("db/index.db")))
        .unwrap()
        .unwrap();
    let rows = |sql: &str| -> Vec<(String, String)> {
        ix.conn()
            .prepare(sql)
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let mut out = State::new();
    for (id, _) in rows("SELECT asset_id, library_id FROM asset") {
        let detail = viewer.asset(&id).unwrap().expect("every asset here has a primary file");
        out.insert(("asset".into(), id), serde_json::to_value(detail).unwrap());
    }
    for (id, title) in rows("SELECT album_id, title FROM album") {
        out.insert(("album".into(), id.clone()), json!({"id": id, "title": title}));
    }
    out
}

/// How often the runs of this process did what they are there for.
#[derive(Default, Debug)]
struct Seen {
    restarts_continued: u32,
    rebuilds: u32,
    merges: u32,
    purges: u32,
}

fn run(seed: u64, steps: usize, seen: &mut Seen) {
    let sb = Sandbox::new();
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut inst = Some(sb.open());
    let mut next_file = 0u32;
    let mut client = Client::default();
    // Whether the index was replaced since the client last asked.
    let mut replaced = false;

    for step in 0..steps {
        let context = format!("seed {seed}, step {step}");
        let mut restarted = false;
        let live: Vec<String> = sb.asset_ids();
        match rng.below(20) {
            0..=3 => {
                for _ in 0..1 + rng.below(4) {
                    next_file += 1;
                    let n = next_file;
                    match rng.below(5) {
                        0 => drop(sb.write(&format!("s{n}.png"), &screenshot(n))),
                        1 => drop(sb.write(&format!("VID_{n}.MOV"), &live_video(n))),
                        2 => {
                            sb.write(&format!("IMG_{n}.HEIC"), &photo(n));
                            sb.write(&format!("IMG_{n}.MOV"), &live_video(n));
                        }
                        _ => drop(sb.write(&format!("p{n}.jpg"), &photo(n))),
                    }
                }
                inst.as_ref().unwrap().import("family", &sb.src()).unwrap();
            }
            4 | 5 => {
                drop(inst.take());
                inst = Some(sb.open());
                restarted = true;
            }
            6 => {
                drop(inst.take());
                std::fs::remove_file(sb.data().join("db/index.db")).unwrap();
                inst = Some(sb.open());
                replaced = true;
                seen.rebuilds += 1;
            }
            7 => {
                let (pictures, videos) = sb.merge_candidates();
                if !pictures.is_empty() && !videos.is_empty() {
                    let pair = MergePair {
                        kept: pictures[rng.below(pictures.len())].clone(),
                        absorbed: videos[rng.below(videos.len())].clone(),
                    };
                    match inst.as_mut().unwrap().merge("family", &[pair], true) {
                        Ok(_) => {
                            replaced = true;
                            seen.merges += 1;
                        }
                        Err(Error::Rejected(_)) => {}
                        Err(e) => panic!("{context}: {e}"),
                    }
                }
            }
            _ if !live.is_empty() => {
                let op = random_op(&mut rng, &live);
                let purge = matches!(op, Op::AssetPurge { .. });
                match inst.as_ref().unwrap().submit("family", op, None, "user:test") {
                    Ok(_) => seen.purges += u32::from(purge),
                    Err(Error::Rejected(_)) => {}
                    Err(e) => panic!("{context}: {e}"),
                }
            }
            _ => {}
        }

        let viewer = Viewer::beside(inst.as_ref().unwrap()).unwrap();
        let before = client.started_over;
        match rng.below(4) {
            // Away: ask for nothing.
            0 => continue,
            // One page, so that things change between pages.
            1 => drop(client.step(&viewer, 1 + rng.below(3) as u32)),
            _ => {
                client.catch_up(&viewer, &mut rng);
                assert_eq!(client.state, everything(&sb, &viewer), "{context}");
            }
        }
        if client.started_over > before {
            assert!(replaced, "{context}: told to start over for no reason");
        } else if restarted && !replaced {
            seen.restarts_continued += 1;
        }
        replaced = false;
    }
    let viewer = Viewer::beside(inst.as_ref().unwrap()).unwrap();
    client.catch_up(&viewer, &mut rng);
    assert_eq!(client.state, everything(&sb, &viewer), "seed {seed}, end");
}

#[test]
fn a_client_that_follows_the_feed_has_the_view_of_one_that_reads_everything() {
    let mut seen = Seen::default();
    for seed in 1..=24 {
        run(seed, 80, &mut seen);
    }
    eprintln!("{seen:?}");
    assert!(
        seen.restarts_continued >= 20 && seen.rebuilds >= 20 && seen.merges >= 10 && seen.purges >= 20,
        "the runs no longer exercise what they are for: {seen:?}"
    );
}

/// More seeds, longer runs: `cargo test -- --ignored`.
#[test]
#[ignore]
fn a_client_that_follows_the_feed_for_long_has_the_view_of_one_that_reads_everything() {
    let mut seen = Seen::default();
    for seed in 100..=300 {
        run(seed, 250, &mut seen);
    }
    eprintln!("{seen:?}");
}

#[test]
fn a_client_following_beside_a_busy_writer_misses_nothing() {
    let sb = Sandbox::new();
    for n in 1..=12 {
        sb.write(&format!("p{n}.jpg"), &photo(n));
    }
    let inst: Instance = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    let viewer = Viewer::beside(&inst).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    let mut client = Client::default();
    let mut asked = 0u32;
    std::thread::scope(|scope| {
        let (done, ids) = (&done, &ids);
        let writer = scope.spawn(move || {
            let mut rng = Rng(7);
            for n in 0..1500 {
                let asset = &ids[rng.below(ids.len())];
                let title = op("field.set", json!({"asset": asset, "name": "title", "value": format!("{n}")}));
                inst.submit("family", title, None, "user:test").unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            inst
        });
        let mut rng = Rng(9);
        while !done.load(std::sync::atomic::Ordering::SeqCst) {
            client.step(&viewer, 1 + rng.below(20) as u32);
            asked += 1;
        }
        // The writer stays open until the last answer is in.
        let _inst = writer.join().unwrap();
        client.catch_up(&viewer, &mut rng);
        assert_eq!(client.state, everything(&sb, &viewer));
    });
    assert_eq!(client.started_over, 0);
    assert!(asked > 50, "only {asked} answers while the writer was busy");
}
