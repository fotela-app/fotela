//! `fotela_core::bring`: a library from another service, here the made-up Shoebox.

use crate::common;

use common::*;
use fotela_core::bring::{BringReport, Files, Progress, Step, bring};
use fotela_core::watch::config::Named;
#[cfg(unix)]
use fotela_core::{Env, Tuning};
use fotela_core::{Error, Instance, Resolved, Writer};
use fotela_protocol::Op;
use fotela_sources::example::Shoebox;
use fotela_sources::{About, AlbumRef, FileRef, Found, Given, Item, Overview, Source, Stop, Taken, Trouble, When};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Writes an export into the sandbox's source folder.
fn export(sb: &Sandbox, index: Value) {
    sb.write("shoebox.json", index.to_string().as_bytes());
}

/// Three photos, the first in two places and in an album, and a Live Photo.
fn summer(sb: &Sandbox) {
    sb.write("2019/a.png", &screenshot(1));
    sb.write("Summer/a.png", &screenshot(1));
    sb.write("2019/b.png", &screenshot(2));
    sb.write("2020/a.png", &screenshot(3));
    sb.write("2020/live.jpg", &photo(4));
    sb.write("2020/live.mov", &live_video(4));
    export(
        sb,
        json!({
            "photos": [
                {"file": "2019/a.png", "local_time": "2019-07-04T12:00:00", "note": "the beach", "liked": true,
                 "stars": 4, "labels": ["sea"], "who": ["Anna"], "lat": 40.5, "lon": -74.5},
                {"file": "Summer/a.png", "labels": ["sun"]},
                {"file": "2019/b.png", "unix_time": 1562241600, "guessed": true},
                {"file": "2020/a.png", "note": "another a"},
                {"file": "2020/live.jpg", "video": "2020/live.mov", "liked": true},
            ],
            "albums": [
                {"id": "s", "name": "Summer", "files": ["Summer/a.png", "2020/live.jpg"]},
                {"id": "e", "name": "Empty", "files": ["gone.jpg"]},
            ],
            "comments": 2,
        }),
    );
}

fn always(_: Progress) -> bool {
    true
}

fn run(sb: &Sandbox, inst: &Instance) -> BringReport {
    bring(inst, &mut Shoebox::new(&sb.src()), "family", true, &mut always).unwrap()
}

fn check(sb: &Sandbox, inst: &Instance) -> BringReport {
    bring(inst, &mut Shoebox::new(&sb.src()), "family", false, &mut always).unwrap()
}

fn person(inst: &Instance, op: &str, args: Value) {
    inst.submit("family", Op::parse(op, &args).unwrap().unwrap(), None, "user:test")
        .unwrap();
}

/// The rows of one table in the canonical dump.
fn rows(inst: &Instance, table: &str) -> Vec<Value> {
    let dump = inst.dump().unwrap();
    let head = format!("# {table} (");
    dump.lines()
        .skip_while(|l| !l.starts_with(&head))
        .skip(1)
        .take_while(|l| !l.starts_with("# "))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The asset that holds the file with this name and these bytes.
fn asset_of(inst: &Instance, bytes: &[u8]) -> String {
    let hash = blake3::hash(bytes).to_hex().to_string();
    let row = rows(inst, "blob").into_iter().find(|r| r[1] == hash.as_str());
    row.expect("in the library")[2].as_str().unwrap().to_owned()
}

fn counted(f: &Files) -> u64 {
    f.new
        + f.already_there
        + f.another_copy
        + f.in_trash
        + f.purged
        + f.left_out.iter().map(|l| l.files).sum::<u64>()
        + (f.not_a_photo.len() + f.unreadable.len()) as u64
        + f.not_reached
}

#[test]
fn a_library_comes_with_what_the_service_knew() {
    let sb = Sandbox::new();
    summer(&sb);
    let before = folder_snapshot(&sb.src());
    let mut inst = sb.open();
    let report = run(&sb, &inst);

    assert_eq!(report.stopped, None);
    assert_eq!(report.notes, ["comments that have no place in fotela: 2"]);
    let f = &report.files;
    assert_eq!((f.total, f.new, f.another_copy), (6, 5, 1), "{f:?}");
    assert_eq!(counted(f), f.total);
    assert_eq!(report.albums.new, ["Summer"], "an album without photos is none");
    assert_eq!(report.months.len(), 1);
    assert_eq!((report.months[0].month.as_str(), report.months[0].tagged), ("2019-07", 1));

    // One asset for the two places, with what was said in both, and two photos of one name apart.
    assert_eq!(sb.asset_ids().len(), 4);
    let a = asset_of(&inst, &screenshot(1));
    let live = asset_of(&inst, &photo(4));
    assert_eq!(live, asset_of(&inst, &live_video(4)));
    let asset = |id: &str| rows(&inst, "asset").into_iter().find(|r| r[0] == id).unwrap();
    let row = asset(&a);
    assert_eq!(row[4], "2019-07-04T12:00:00");
    assert_eq!(row[5], Value::Null, "no zone is made up");
    assert_eq!((&row[11], &row[12]), (&json!(40.5), &json!(-74.5)));
    assert_eq!((&row[16], &row[17], &row[21]), (&json!("the beach"), &json!(1), &json!(4)));
    assert_eq!(asset(&asset_of(&inst, &screenshot(3)))[16], "another a");
    let b = asset_of(&inst, &screenshot(2));
    assert_eq!((&asset(&b)[4], &asset(&b)[5]), (&json!("2019-07-04T12:00:00"), &json!(0)));
    let tags = |id: &str| -> Vec<String> {
        let all = rows(&inst, "asset_tag");
        all.iter()
            .filter(|r| r[0] == id)
            .map(|r| r[2].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(tags(&a), ["people/Anna", "sea", "sun"]);
    assert_eq!(tags(&b), ["date guessed by Shoebox", "time zone unknown"]);
    let members: BTreeSet<String> = rows(&inst, "album_asset")
        .iter()
        .map(|r| r[1].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(members, BTreeSet::from([a, live]));

    // Nothing says where the photo came from but the journal's actor.
    for name in sb.sidecars() {
        let text = sb.sidecar(name);
        let sidecar: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(sidecar["sources"][0]["kind"], "dir");
        assert!(!text.to_lowercase().contains("shoebox") && !text.contains("example"));
    }
    assert_eq!(folder_snapshot(&sb.src()), before, "the export is only read");
    let live_dump = inst.dump().unwrap();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), live_dump);
}

#[test]
fn a_second_run_records_nothing_and_what_a_person_undid_stays_undone() {
    let sb = Sandbox::new();
    summer(&sb);
    let mut inst = sb.open();
    run(&sb, &inst);
    let dump = inst.dump().unwrap();
    let again = run(&sb, &inst);
    assert_eq!(inst.dump().unwrap(), dump, "no asset and no record");
    assert_eq!((again.files.already_there, again.files.new), (6, 0));
    assert!(again.albums.new.is_empty());

    let a = asset_of(&inst, &screenshot(1));
    let album = rows(&inst, "album")[0][0].clone();
    person(&inst, "favorite.set", json!({"assets": [a], "value": false}));
    person(&inst, "tag.remove", json!({"assets": [a], "tag": "sea"}));
    person(&inst, "field.clear", json!({"asset": a, "name": "description"}));
    person(&inst, "album.delete", json!({"album_id": album}));
    for rebuilt in [false, true] {
        if rebuilt {
            inst.rebuild_index().unwrap();
        }
        let dump = inst.dump().unwrap();
        let report = run(&sb, &inst);
        assert_eq!(inst.dump().unwrap(), dump, "rebuilt: {rebuilt}");
        assert_eq!(report.albums.stay_deleted, 1);
        let d = &report.decided;
        assert_eq!((d.favorite.before, d.tags.before, d.description.before), (1, 1, 1), "{d:?}");
        // A check says the same.
        assert_eq!(
            BringReport {
                applied: true,
                ..check(&sb, &inst)
            },
            report
        );
    }
}

#[test]
fn the_check_says_what_the_import_then_does_and_changes_nothing() {
    let sb = Sandbox::new();
    summer(&sb);
    sb.write("words.txt", b"words");
    let inst = sb.open();
    let before = folder_snapshot(&sb.data().join("originals"));
    let dump = inst.dump().unwrap();
    let foreseen = check(&sb, &inst);
    assert!(!foreseen.applied);
    assert_eq!(inst.dump().unwrap(), dump);
    assert_eq!(folder_snapshot(&sb.data().join("originals")), before);

    let done = run(&sb, &inst);
    assert_eq!(foreseen.files, done.files);
    assert_eq!(foreseen.decided, done.decided);
    assert_eq!(foreseen.albums, done.albums);
}

#[test]
fn the_check_knows_which_albums_are_there_and_which_stay_deleted() {
    let sb = Sandbox::new();
    many(&sb, 1);
    let album = |files: &[&str]| json!([{"id": "s", "name": "Summer", "files": files}]);
    let photos = |n: u32| -> Vec<Value> { (0..n).map(|i| json!({"file": format!("p{i:02}.jpg")})).collect() };
    export(&sb, json!({"photos": photos(1), "albums": album(&["p00.jpg"])}));
    let inst = sb.open();
    run(&sb, &inst);
    // A photo that is new, in an album that is not.
    sb.write("p01.jpg", &photo(1));
    export(&sb, json!({"photos": photos(2), "albums": album(&["p00.jpg", "p01.jpg"])}));
    let foreseen = check(&sb, &inst);
    assert!(foreseen.albums.new.is_empty());
    assert_eq!((foreseen.files.new, foreseen.decided.in_albums.recorded), (1, 1));

    let id = rows(&inst, "album")[0][0].clone();
    person(&inst, "album.delete", json!({"album_id": id}));
    let foreseen = check(&sb, &inst);
    let done = run(&sb, &inst);
    assert_eq!(foreseen.albums, done.albums);
    assert_eq!((done.albums.new.len(), done.albums.stay_deleted), (0, 1));
    assert_eq!(foreseen.decided, done.decided);
    assert_eq!(done.decided.in_albums.before, 2);
    assert!(rows(&inst, "album").is_empty());
}

#[test]
fn photos_that_were_there_before_get_their_values_and_no_twin() {
    let sb = Sandbox::new();
    summer(&sb);
    let inst = sb.open();
    // As if the folder had been watched first.
    inst.import("family", &sb.src()).unwrap();
    let assets = sb.asset_ids();
    let report = run(&sb, &inst);
    assert_eq!(sb.asset_ids(), assets);
    assert_eq!((report.files.new, report.files.already_there), (0, 6));
    assert_eq!(report.albums.new, ["Summer"]);
    assert_eq!(report.decided.description.recorded, 2);
}

#[test]
fn trash_stays_trash_and_what_was_purged_stays_gone() {
    let sb = Sandbox::new();
    summer(&sb);
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let (a, b) = (asset_of(&inst, &screenshot(1)), asset_of(&inst, &screenshot(2)));
    person(&inst, "asset.trash", json!({"assets": [a]}));
    person(&inst, "asset.purge", json!({"asset": b}));
    // Under another name it is found only once it is staged.
    sb.write("renamed.png", &screenshot(1));
    let mut index: Value = serde_json::from_slice(&std::fs::read(sb.src().join("shoebox.json")).unwrap()).unwrap();
    index["photos"]
        .as_array_mut()
        .unwrap()
        .push(json!({"file": "renamed.png", "note": "x"}));
    export(&sb, index);

    let report = run(&sb, &inst);
    let f = &report.files;
    assert_eq!((f.in_trash, f.purged, f.already_there, f.not_reached), (3, 1, 3, 0), "{f:?}");
    assert_eq!(counted(&report.files), 7);
    let row = rows(&inst, "asset").into_iter().find(|r| r[0] == a.as_str()).unwrap();
    assert_ne!(row[18], Value::Null, "still in the trash");
    assert_eq!(
        (&row[16], &row[17]),
        (&Value::Null, &json!(0)),
        "and nothing is recorded on it"
    );
    assert!(!sb.asset_ids().contains(&b));
}

#[test]
fn each_file_is_counted_once_and_what_cannot_be_read_is_named() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.write("notes.txt", b"words");
    sb.write("hidden.jpg", &photo(2));
    std::fs::create_dir_all(sb.src().join("folder.jpg")).unwrap();
    export(
        &sb,
        json!({"photos": [{"file": "a.jpg"}, {"file": "notes.txt"}, {"file": "hidden.jpg", "hidden": true},
                          {"file": "folder.jpg"}, {"file": "gone.jpg"}, {"file": "../out.jpg"}]}),
    );
    let inst = sb.open();
    let report = run(&sb, &inst);
    let f = &report.files;
    assert_eq!((f.total, f.new, f.not_reached), (6, 1, 0));
    assert_eq!(counted(f), 6);
    assert_eq!((f.left_out[0].reason.as_str(), f.left_out[0].files), ("hidden in Shoebox", 1));
    assert_eq!(f.not_a_photo[0].path, "notes.txt");
    let unreadable: BTreeSet<&str> = f.unreadable.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(unreadable, BTreeSet::from(["../out.jpg", "folder.jpg", "gone.jpg"]));
    assert_eq!(sb.asset_ids().len(), 1);
}

/// A Shoebox whose files change as they are handed over.
struct Troubled {
    inner: Shoebox,
    opened: Cell<usize>,
    /// From this call of `open` on the source is gone.
    gone_from: usize,
    /// Every file is this many bytes short.
    short: usize,
}

impl Source for Troubled {
    fn about(&self) -> About {
        self.inner.about()
    }
    fn look(&mut self) -> Result<Overview, Stop> {
        self.inner.look()
    }
    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        self.inner.next()
    }
    fn open(&self, file: &FileRef) -> Result<Box<dyn Read + Send + '_>, Trouble> {
        self.opened.set(self.opened.get() + 1);
        if self.opened.get() > self.gone_from {
            return Err(Trouble::Stop(Stop("the source is gone".into())));
        }
        let left = file.size.saturating_sub(self.short as u64);
        Ok(Box::new(self.inner.open(file)?.take(left)))
    }
}

fn troubled(sb: &Sandbox, gone_from: usize, short: usize) -> Troubled {
    Troubled {
        inner: Shoebox::new(&sb.src()),
        opened: Cell::new(0),
        gone_from,
        short,
    }
}

fn many(sb: &Sandbox, n: u32) {
    let mut photos = Vec::new();
    for i in 0..n {
        sb.write(&format!("p{i:02}.jpg"), &photo(i));
        photos.push(json!({"file": format!("p{i:02}.jpg"), "note": format!("photo {i}")}));
    }
    export(sb, json!({ "photos": photos }));
}

#[test]
fn a_source_that_goes_away_leaves_what_was_brought_and_the_next_run_brings_the_rest() {
    let sb = Sandbox::new();
    many(&sb, 11);
    let inst = sb.open();
    // The test batches are of four files: it goes in the middle of the second.
    let report = bring(&inst, &mut troubled(&sb, 6, 0), "family", true, &mut always).unwrap();
    assert_eq!(report.stopped.as_deref(), Some("the source is gone"));
    assert_eq!((report.files.new, report.files.not_reached), (6, 5));
    assert!(report.files.unreadable.is_empty());
    assert_eq!(report.decided.description.recorded, 6, "what was brought has its values");
    assert!(staging(&sb).is_empty());

    let report = run(&sb, &inst);
    assert_eq!((report.files.new, report.files.already_there), (5, 6));
    assert_eq!(report.decided.description.recorded, 5);
    assert_eq!(sb.asset_ids().len(), 11);
}

#[test]
fn a_file_that_comes_short_is_unreadable_and_not_a_photo() {
    let sb = Sandbox::new();
    many(&sb, 2);
    let inst = sb.open();
    let report = bring(&inst, &mut troubled(&sb, usize::MAX, 1), "family", true, &mut always).unwrap();
    assert_eq!(report.files.unreadable.len(), 2);
    assert!(sb.asset_ids().is_empty() && staging(&sb).is_empty());
}

fn staging(sb: &Sandbox) -> Vec<std::path::PathBuf> {
    let dir = sb.data().join("originals/family/.staging");
    std::fs::read_dir(dir).map_or(Vec::new(), |d| d.map(|e| e.unwrap().path()).collect())
}

#[test]
fn a_person_may_stop_it_and_go_on_later() {
    let sb = Sandbox::new();
    many(&sb, 9);
    let inst = sb.open();
    let mut asked = 0;
    // False once, before the third batch, and true ever after: once is enough.
    let mut twice = |p: Progress| {
        asked += u32::from(p.step == Step::Files);
        !(p.step == Step::Files && asked == 3)
    };
    let report = bring(&inst, &mut Shoebox::new(&sb.src()), "family", true, &mut twice).unwrap();
    assert!(report.stopped.is_some());
    assert_eq!((report.files.new, report.files.not_reached), (8, 1));
    assert_eq!(report.decided.description.recorded, 0, "enough: nothing more is written");
    let report = run(&sb, &inst);
    assert_eq!(report.stopped, None);
    assert_eq!(report.decided.description.recorded, 9);
}

/// An instance that keeps more room free than any disk has.
#[cfg(unix)]
fn full(sb: &Sandbox) -> Instance {
    let mut env: Env = env(77);
    env.tuning = Tuning {
        bring_room: u64::MAX,
        ..env.tuning
    };
    Instance::open(&sb.data(), env).unwrap()
}

#[cfg(unix)]
#[test]
fn without_room_the_import_stops_and_the_writer_goes_on() {
    let sb = Sandbox::new();
    many(&sb, 3);
    let writer = Writer::start(full(&sb));
    let report = bring(&writer, &mut Shoebox::new(&sb.src()), "family", true, &mut always).unwrap();
    assert!(report.stopped.unwrap().contains("not enough room"));
    assert_eq!((report.files.new, report.files.not_reached), (0, 3));
    assert!(!writer.stopped());
    let op = Op::parse("album.create", &json!({"album_id": "A", "title": "A"}))
        .unwrap()
        .unwrap();
    writer.submit("family", op, None, "user:test").unwrap();
}

#[test]
fn other_writes_get_in_between_and_a_lost_source_does_not_stop_the_writer() {
    let sb = Sandbox::new();
    many(&sb, 11);
    let writer = Writer::start(sb.open());
    let mut asked = 0;
    // Before the second batch, a favourite on a photo of the first.
    let mut between = |p: Progress| {
        asked += u32::from(p.step == Step::Files);
        if p.step == Step::Files && asked == 2 {
            let id = writer.run(|inst| Ok(asset_of(inst, &photo(0)))).unwrap();
            let op = Op::parse("favorite.set", &json!({"assets": [id], "value": true}));
            writer.submit("family", op.unwrap().unwrap(), None, "user:test").unwrap();
        }
        true
    };
    let report = bring(&writer, &mut troubled(&sb, 6, 0), "family", true, &mut between).unwrap();
    assert!(report.stopped.is_some());
    assert_eq!(asked, 2, "asked before every batch");
    assert!(!writer.stopped());
    let report = bring(&writer, &mut Shoebox::new(&sb.src()), "family", true, &mut always).unwrap();
    assert_eq!(report.files.new, 5);
}

#[test]
fn a_folder_that_is_no_export_and_an_external_library_are_refused() {
    let sb = Sandbox::with_external();
    sb.write("a.jpg", &photo(1));
    let inst = sb.open();
    let report = run(&sb, &inst);
    assert!(report.stopped.unwrap().contains("not a Shoebox export"));
    assert!(sb.asset_ids().is_empty());
    export(&sb, json!({"photos": [{"file": "a.jpg"}]}));
    for apply in [false, true] {
        let refused = bring(&inst, &mut Shoebox::new(&sb.src()), "shared", apply, &mut always);
        assert!(matches!(refused, Err(Error::Rejected(why)) if why.contains("external library")));
    }
}

/// What opening a file of [`Listed`] does instead of handing over its bytes.
#[derive(Clone)]
enum Wrong {
    /// The source is gone, at this opening of the file (counted from 1) and no other.
    StopsAt(usize),
    /// These come, whatever was announced.
    Gives(Vec<u8>),
    /// Reading fails after the first bytes.
    Breaks,
    /// Breaks while it is read, and is gone when it is asked for again.
    BreaksForGood,
    /// Bytes without end; how many were taken is added up.
    Endless(Arc<AtomicUsize>),
}

/// A source that is a list in memory, for what no export folder can be made to do.
#[derive(Default)]
struct Listed {
    /// What `look` says.
    notes: Vec<String>,
    items: Vec<Item>,
    bytes: HashMap<String, Vec<u8>>,
    wrong: HashMap<String, Wrong>,
    opened: std::sync::Mutex<HashMap<String, usize>>,
}

impl Listed {
    /// A photo with these files, each with the id `<key>/<name>`.
    fn photo(&mut self, key: &str, files: &[(&str, Vec<u8>)], given: Given) -> &mut Found {
        let files = files
            .iter()
            .map(|(name, bytes)| {
                let id = format!("{key}/{name}");
                self.bytes.insert(id.clone(), bytes.clone());
                FileRef {
                    id,
                    name: (*name).to_owned(),
                    size: bytes.len() as u64,
                }
            })
            .collect();
        self.items.push(Item::Photo(Found {
            key: key.to_owned(),
            files,
            given,
            left_out: None,
        }));
        match self.items.last_mut() {
            Some(Item::Photo(found)) => found,
            _ => unreachable!("just pushed"),
        }
    }
}

struct Broken(bool);

impl Read for Broken {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if std::mem::replace(&mut self.0, true) {
            return Err(std::io::Error::other("bad sector"));
        }
        buf[0] = 1;
        Ok(1)
    }
}

struct Endless(Arc<AtomicUsize>);

impl Read for Endless {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // An end all the same, so that a wrong importer fails the test and not the disk.
        if self.0.load(Ordering::Relaxed) > 1 << 22 {
            return Ok(0);
        }
        self.0.fetch_add(buf.len(), Ordering::Relaxed);
        buf.fill(7);
        Ok(buf.len())
    }
}

impl Source for Listed {
    fn about(&self) -> About {
        fotela_sources::example::ABOUT
    }
    fn look(&mut self) -> Result<Overview, Stop> {
        Ok(Overview {
            notes: self.notes.clone(),
        })
    }
    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        Ok(std::mem::take(&mut self.items))
    }
    fn open(&self, file: &FileRef) -> Result<Box<dyn Read + Send + '_>, Trouble> {
        let nth = {
            let mut opened = self.opened.lock().unwrap();
            let n = opened.entry(file.id.clone()).or_default();
            *n += 1;
            *n
        };
        Ok(match self.wrong.get(&file.id) {
            Some(Wrong::BreaksForGood) if nth > 1 => return Err(Trouble::Stop(Stop("gone".into()))),
            Some(Wrong::StopsAt(at)) if *at == nth => return Err(Trouble::Stop(Stop("gone".into()))),
            Some(Wrong::Gives(bytes)) => Box::new(&bytes[..]),
            Some(Wrong::Breaks | Wrong::BreaksForGood) => Box::new(Broken(false)),
            Some(Wrong::Endless(taken)) => Box::new(Endless(taken.clone())),
            _ => Box::new(&self.bytes[&file.id][..]),
        })
    }
}

fn listed(inst: &Instance, source: &mut Listed, apply: bool) -> BringReport {
    let items = source.items.clone();
    let report = bring(inst, source, "family", apply, &mut always).unwrap();
    // To be listed again by the next run.
    source.items = items;
    source.opened.lock().unwrap().clear();
    report
}

fn in_album(title: &str) -> Given {
    Given {
        albums: vec![AlbumRef {
            key: title.to_owned(),
            title: title.to_owned(),
        }],
        ..Given::default()
    }
}

fn noted(words: &str) -> Given {
    Given {
        description: Some(words.to_owned()),
        ..Given::default()
    }
}

/// How many assets each album holds.
fn album_sizes(inst: &Instance) -> Vec<usize> {
    let members = rows(inst, "album_asset");
    let mut ids: Vec<&str> = members.iter().map(|r| r[0].as_str().unwrap()).collect();
    ids.sort();
    ids.chunk_by(|a, b| a == b).map(<[_]>::len).collect()
}

/// The same new name twice, in an album each.
fn twice(bytes: &[u8]) -> Listed {
    let mut source = Listed::default();
    source.photo("one", &[("y.png", bytes.to_vec())], in_album("One"));
    source.photo("two", &[("y.png", bytes.to_vec())], in_album("Two"));
    source
}

#[test]
fn the_same_content_twice_in_one_batch_is_one_asset_in_both_albums() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = twice(&screenshot(1));
    let foreseen = listed(&inst, &mut source, false);
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.new, report.files.another_copy), (1, 1), "{:?}", report.files);
    assert_eq!(foreseen.files, report.files);
    assert_eq!(foreseen.decided, report.decided);
    assert_eq!(sb.asset_ids().len(), 1);
    assert_eq!(report.albums.new, ["One", "Two"]);
    assert_eq!(album_sizes(&inst), [1, 1]);
}

#[test]
fn two_copies_of_what_the_library_has_under_another_name_both_say_something() {
    let sb = Sandbox::new();
    sb.write("x.png", &screenshot(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let report = listed(&inst, &mut twice(&screenshot(1)), true);
    assert_eq!(
        (report.files.already_there, report.files.another_copy),
        (2, 0),
        "{:?}",
        report.files
    );
    assert_eq!(report.albums.new, ["One", "Two"]);
    assert_eq!(album_sizes(&inst), [1, 1]);
}

#[test]
fn two_copies_of_what_is_in_the_trash_are_both_counted_as_that() {
    let sb = Sandbox::new();
    sb.write("x.png", &screenshot(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    person(&inst, "asset.trash", json!({"assets": [asset_of(&inst, &screenshot(1))]}));
    let dump = inst.dump().unwrap();
    let report = listed(&inst, &mut twice(&screenshot(1)), true);
    assert_eq!(
        (report.files.in_trash, report.files.already_there),
        (2, 0),
        "{:?}",
        report.files
    );
    assert_eq!(inst.dump().unwrap(), dump);
}

/// Two pictures with one name and size and not the same content.
fn lookalikes() -> [Vec<u8>; 2] {
    [0u8, 1].map(|last| {
        let mut bytes = screenshot(1);
        bytes.push(last);
        bytes
    })
}

fn taken(at: i64) -> Given {
    Given {
        taken: Some(Taken {
            when: When::Moment(at),
            doubt: None,
        }),
        ..Given::default()
    }
}

#[test]
fn a_check_opens_no_file_for_a_copy_in_the_source_or_what_the_library_has_once() {
    let sb = Sandbox::new();
    sb.write("x.png", &screenshot(1));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let mut source = twice(&screenshot(2));
    source.photo("known", &[("x.png", screenshot(1))], in_album("Three"));
    let report = bring(&inst, &mut source, "family", false, &mut always).unwrap();
    let f = &report.files;
    assert_eq!((f.new, f.another_copy, f.already_there), (1, 1, 1), "{f:?}");
    assert_eq!(f.new_bytes, screenshot(2).len() as u64);
    assert_eq!(report.albums.new, ["One", "Three", "Two"]);
    assert!(source.opened.lock().unwrap().is_empty());
}

#[test]
fn a_check_opens_a_file_only_where_the_library_has_several_of_its_name_and_size() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let [one, two] = lookalikes();
    let mut both = Listed::default();
    both.photo("a", &[("y.png", one)], in_album("One"));
    both.photo("b", &[("y.png", two.clone())], in_album("Two"));
    both.photo("c", &[("z.png", screenshot(2))], Given::default());
    listed(&inst, &mut both, true);
    let mut source = Listed::default();
    source.photo("b", &[("y.png", two)], noted("the second"));
    source.photo("c", &[("z.png", screenshot(2))], Given::default());
    let foreseen = bring(&inst, &mut source, "family", false, &mut always).unwrap();
    assert_eq!(foreseen.files.already_there, 2);
    let opened: Vec<String> = source.opened.lock().unwrap().keys().cloned().collect();
    assert_eq!(opened, ["b/y.png"]);
}

#[test]
fn a_check_takes_one_name_and_size_with_two_times_for_two_photos() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let [one, two] = lookalikes();
    let mut source = Listed::default();
    source.photo("a", &[("y.png", one)], taken(1_500_000_000));
    source.photo("b", &[("y.png", two)], taken(1_500_000_060));
    let foreseen = listed(&inst, &mut source, false);
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.new, report.files.another_copy), (2, 0), "{:?}", report.files);
    assert_eq!(foreseen.files, report.files);
}

#[test]
fn an_import_brings_a_photo_the_check_took_for_another_with_its_name_and_size() {
    let [one, two] = lookalikes();
    assert_eq!(one.len(), two.len());
    // Beside it in the source.
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    source.photo("a", &[("y.png", one.clone())], in_album("One"));
    source.photo("b", &[("y.png", two.clone())], in_album("Two"));
    assert_eq!(listed(&inst, &mut source, false).files.new, 1);
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.new, report.files.another_copy), (2, 0), "{:?}", report.files);
    assert_eq!(sb.asset_ids().len(), 2);
    assert_eq!(album_sizes(&inst), [1, 1]);

    // In the library.
    let sb = Sandbox::new();
    sb.write("y.png", &one);
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let mut source = Listed::default();
    source.photo("b", &[("y.png", two)], Given::default());
    assert_eq!(listed(&inst, &mut source, false).files.already_there, 1);
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.new, report.files.already_there), (1, 0), "{:?}", report.files);
    assert_eq!(sb.asset_ids().len(), 2);
}

fn live(source: &mut Listed, key: &str, given: Given) {
    source.photo(key, &[("live.jpg", photo(4)), ("live.mov", live_video(4))], given);
}

#[test]
fn the_check_counts_a_live_photo_that_is_twice_in_the_source_once() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    live(&mut source, "year", noted("waves"));
    live(&mut source, "album", in_album("Summer"));
    let foreseen = listed(&inst, &mut source, false);
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.new, report.files.another_copy), (2, 2), "{:?}", report.files);
    assert_eq!(foreseen.files, report.files);
    assert_eq!(foreseen.decided, report.decided);
    assert_eq!(report.decided.description.recorded, 1);
    assert_eq!(sb.asset_ids().len(), 1);
}

#[test]
fn a_video_new_beside_a_picture_that_was_there_gets_the_values_too_and_the_check_says_so() {
    let sb = Sandbox::new();
    sb.write("live.jpg", &photo(4));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let mut source = Listed::default();
    live(&mut source, "l", noted("waves"));
    let foreseen = listed(&inst, &mut source, false);
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.already_there, report.files.new), (1, 1), "{:?}", report.files);
    assert_eq!(report.decided.description.recorded, 2);
    assert_eq!(foreseen.decided, report.decided);
}

#[test]
fn a_source_that_stops_between_a_picture_and_its_video_brings_neither() {
    for known_video in [false, true] {
        let sb = Sandbox::new();
        let inst = sb.open();
        if known_video {
            // Then the video is hashed before anything is staged.
            sb.write("live.mov", &live_video(4));
            inst.import("family", &sb.src()).unwrap();
        }
        let before = sb.asset_ids().len();
        let mut source = Listed::default();
        source.photo("first", &[("a.png", screenshot(1))], Given::default());
        live(&mut source, "l", Given::default());
        source.wrong.insert("l/live.mov".into(), Wrong::StopsAt(1));
        let report = listed(&inst, &mut source, true);
        assert_eq!(report.stopped.as_deref(), Some("gone"));
        let f = &report.files;
        assert_eq!(
            (f.total, f.new, f.not_reached),
            (3, 1, 2),
            "known video: {known_video}, {f:?}"
        );
        assert_eq!(sb.asset_ids().len(), before + 1);
        assert!(staging(&sb).is_empty());
    }
}

#[test]
fn a_source_that_goes_away_while_a_file_is_read_leaves_it_not_reached_and_not_unreadable() {
    for known in [false, true] {
        let sb = Sandbox::new();
        let inst = sb.open();
        if known {
            // Then the file is hashed before anything is staged.
            sb.write("b.png", &screenshot(2));
            inst.import("family", &sb.src()).unwrap();
        }
        let mut source = Listed::default();
        for (key, n) in [("a", 1), ("b", 2), ("c", 3)] {
            source.photo(key, &[(&format!("{key}.png"), screenshot(n))], Given::default());
        }
        source.wrong.insert("b/b.png".into(), Wrong::BreaksForGood);
        let report = listed(&inst, &mut source, true);
        let f = &report.files;
        assert_eq!(report.stopped.as_deref(), Some("gone"), "known: {known}");
        assert_eq!((f.new, f.unreadable.len(), f.not_reached), (1, 0, 2), "known: {known}, {f:?}");
        assert!(staging(&sb).is_empty());
    }
}

#[test]
fn an_export_is_read_from_no_folder_fotela_writes_in_or_empties() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let folder = |name: &str| {
        let dir = sb.dir.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let (kept, emptied, inside) = (folder("kept"), folder("emptied"), folder("emptied/Takeout"));
    for (dir, delete) in [(&kept, false), (&emptied, true)] {
        inst.watch_add(&Named::look(dir), "family", delete, &Resolved::default())
            .unwrap();
    }
    let rules = inst.export_rules().unwrap();
    let refused = |dir: &std::path::Path| rules.check(dir).unwrap_err().to_string();

    assert_eq!(rules.check(&kept).unwrap(), std::fs::canonicalize(&kept).unwrap());
    assert_eq!(rules.check(&sb.src()).unwrap(), std::fs::canonicalize(sb.src()).unwrap());
    for dir in [&emptied, &inside] {
        assert!(refused(dir).contains("deleted after import"), "{}", refused(dir));
    }
    for dir in [sb.data(), sb.data().join("originals"), sb.dir.path().to_owned()] {
        assert!(refused(&dir).contains("the data directory"), "{}", refused(&dir));
    }
    let file = sb.src().join("a.png");
    std::fs::write(&file, b"x").unwrap();
    for dir in [file, sb.src().join("missing")] {
        assert!(refused(&dir).contains("is not a folder"), "{}", refused(&dir));
    }
}

#[test]
fn a_video_that_cannot_be_read_does_not_hold_back_its_picture() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    live(&mut source, "l", noted("waves"));
    source.photo("z", &[("a.png", screenshot(1))], noted("after"));
    source.wrong.insert("l/live.mov".into(), Wrong::Breaks);
    let report = listed(&inst, &mut source, true);
    let f = &report.files;
    assert_eq!((f.new, f.unreadable.len(), f.not_reached), (2, 1, 0), "{f:?}");
    assert_eq!(report.stopped, None, "a file that cannot be read is not the disk's trouble");
    assert_eq!(f.unreadable[0].path, "l/live.mov");
    assert!(f.unreadable[0].reason.contains("bad sector"));
    assert_eq!(report.decided.description.recorded, 2);
    assert!(staging(&sb).is_empty());
}

#[test]
fn more_or_fewer_bytes_than_announced_are_unreadable_also_where_the_library_knows_the_name() {
    for known in [false, true] {
        let sb = Sandbox::new();
        sb.write("a.png", &screenshot(1));
        sb.write("b.png", &screenshot(2));
        let inst = sb.open();
        if known {
            inst.import("family", &sb.src()).unwrap();
        }
        let before = sb.asset_ids().len();
        let mut source = Listed::default();
        source.photo("s", &[("a.png", screenshot(1))], Given::default());
        source.photo("l", &[("b.png", screenshot(2))], Given::default());
        let mut short = screenshot(1);
        short.pop();
        let mut long = screenshot(2);
        long.push(0);
        source.wrong.insert("s/a.png".into(), Wrong::Gives(short));
        source.wrong.insert("l/b.png".into(), Wrong::Gives(long));
        let report = listed(&inst, &mut source, true);
        let f = &report.files;
        assert_eq!(
            (f.unreadable.len(), f.new, f.already_there),
            (2, 0, 0),
            "known: {known}, {f:?}"
        );
        assert_eq!(sb.asset_ids().len(), before);
        assert!(staging(&sb).is_empty());
    }
}

#[test]
fn a_file_without_end_is_not_read_past_what_was_announced() {
    let sb = Sandbox::new();
    sb.write("b.png", &screenshot(2));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    // One is staged, the other only hashed.
    for name in ["a.png", "b.png"] {
        let taken = Arc::new(AtomicUsize::new(0));
        let mut source = Listed::default();
        source.photo("e", &[(name, screenshot(2))], Given::default());
        source.wrong.insert(format!("e/{name}"), Wrong::Endless(taken.clone()));
        let report = listed(&inst, &mut source, true);
        assert_eq!(report.files.unreadable.len(), 1);
        assert!(taken.load(Ordering::Relaxed) < 1 << 20, "{name}: {taken:?}");
    }
}

#[test]
fn a_staging_folder_that_cannot_be_written_stops_the_run_and_the_writer_goes_on() {
    let sb = Sandbox::new();
    many(&sb, 3);
    let writer = Writer::start(sb.open());
    let dir = sb.data().join("originals/family/.staging");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::write(&dir, b"in the way").unwrap();
    let report = bring(&writer, &mut Shoebox::new(&sb.src()), "family", true, &mut always).unwrap();
    assert!(report.stopped.unwrap().contains("cannot be written to"));
    assert!(report.files.unreadable.is_empty());
    assert_eq!((report.files.new, report.files.not_reached), (0, 3));
    assert!(!writer.stopped());
}

#[test]
fn a_photo_trashed_or_purged_between_the_files_and_the_values_gets_none() {
    for op in ["asset.trash", "asset.purge"] {
        let sb = Sandbox::new();
        many(&sb, 2);
        let writer = Writer::start(sb.open());
        let hash = blake3::hash(&photo(0)).to_hex().to_string();
        let mut between = |p: Progress| {
            if p.step == Step::Decisions {
                let hash = hash.clone();
                writer
                    .run(move |inst| {
                        let id = asset_of(inst, &photo(0));
                        assert!(inst.dump().unwrap().contains(&hash));
                        let args = if op == "asset.purge" {
                            json!({"asset": id})
                        } else {
                            json!({"assets": [id]})
                        };
                        person(inst, op, args);
                        Ok(())
                    })
                    .unwrap();
            }
            true
        };
        let report = bring(&writer, &mut Shoebox::new(&sb.src()), "family", true, &mut between).unwrap();
        assert_eq!(report.decided.description.recorded, 1, "{op}");
        assert!(report.notes.is_empty(), "{op}: {:?}", report.notes);
    }
}

#[cfg(unix)]
#[test]
fn without_room_nothing_is_recorded_on_photos_that_are_there() {
    let sb = Sandbox::new();
    many(&sb, 2);
    sb.open().import("family", &sb.src()).unwrap();
    let inst = full(&sb);
    let dump = inst.dump().unwrap();
    let report = run(&sb, &inst);
    assert!(report.stopped.unwrap().contains("not enough room"));
    assert_eq!(report.files.already_there, 2);
    assert_eq!(inst.dump().unwrap(), dump);
    // A check needs no room.
    assert_eq!(check(&sb, &inst).stopped, None);
}

#[test]
fn what_is_said_later_of_a_photo_left_out_or_never_given_is_dropped() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    source.photo("in", &[("a.png", screenshot(1))], noted("first"));
    source.photo("out", &[("b.png", screenshot(2))], Given::default()).left_out = Some("hidden".into());
    for key in ["out", "never", "in"] {
        let mut given = in_album(key);
        given.description = Some("later".into());
        source.items.push(Item::More { key: key.into(), given });
    }
    let report = listed(&inst, &mut source, true);
    assert_eq!(report.albums.new, ["in"]);
    assert_eq!(sb.asset_ids().len(), 1);
    let id = asset_of(&inst, &screenshot(1));
    let row = rows(&inst, "asset").into_iter().find(|r| r[0] == id.as_str()).unwrap();
    assert_eq!(row[16], "first", "what was said first counts");
}

#[test]
fn a_disk_that_cannot_be_written_is_said_also_when_the_source_has_stopped_too() {
    let sb = Sandbox::new();
    sb.write("b.png", &screenshot(2));
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let dir = sb.data().join("originals/family/.staging");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::write(&dir, b"in the way").unwrap();
    let mut source = Listed::default();
    source.photo("1", &[("a.png", screenshot(1))], Given::default());
    source.photo("2", &[("b.png", screenshot(2))], Given::default());
    source.wrong.insert("2/b.png".into(), Wrong::StopsAt(1));
    let report = listed(&inst, &mut source, true);
    assert!(report.stopped.unwrap().contains("cannot be written to"));
}

#[test]
fn a_disk_that_fails_between_two_batches_ends_the_run_without_values() {
    let sb = Sandbox::new();
    many(&sb, 6);
    let inst = sb.open();
    let dir = sb.data().join("originals/family/.staging");
    let mut asked = 0;
    let mut breaks = |p: Progress| {
        asked += u32::from(p.step == Step::Files);
        if asked == 2 && p.step == Step::Files {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::write(&dir, b"in the way").unwrap();
        }
        true
    };
    let report = bring(&inst, &mut Shoebox::new(&sb.src()), "family", true, &mut breaks).unwrap();
    assert!(report.stopped.unwrap().contains("cannot be written to"));
    assert_eq!((report.files.new, report.files.not_reached), (4, 2));
    assert_eq!(report.decided.description.recorded, 0);
}

#[test]
fn a_copy_of_a_picture_does_not_make_the_video_beside_it_part_of_the_first_photo() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    source.photo("p", &[("live.jpg", photo(4))], noted("alone"));
    live(&mut source, "q", noted("with video"));
    let foreseen = listed(&inst, &mut source, false);
    let report = listed(&inst, &mut source, true);
    assert_eq!(sb.asset_ids().len(), 2);
    assert_eq!(report.decided.description.recorded, 2);
    assert_eq!(foreseen.decided, report.decided);
    assert_eq!(foreseen.files, report.files);
}

/// A check does not look inside the files, so it takes a unit for one photo: the run knows better.
#[test]
fn a_picture_and_a_video_that_do_not_pair_both_get_what_is_said() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    let mut given = in_album("Summer");
    given.description = Some("both".into());
    source.photo("l", &[("v.jpg", photo(4)), ("v.mov", long_video(4))], given);
    let foreseen = listed(&inst, &mut source, false);
    let report = listed(&inst, &mut source, true);
    assert_eq!(sb.asset_ids().len(), 2);
    assert_eq!(album_sizes(&inst), [2]);
    assert_eq!(report.decided.description.recorded, 2);
    assert_eq!(foreseen.decided.description.recorded, 1);
}

#[test]
fn of_two_photos_with_one_key_both_arrive_and_the_later_gets_what_is_said_later() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut source = Listed::default();
    source.photo("k", &[("a.png", screenshot(1))], Given::default());
    source.photo("k", &[("b.png", screenshot(2))], Given::default());
    source.items.push(Item::More {
        key: "k".into(),
        given: in_album("Summer"),
    });
    let report = listed(&inst, &mut source, true);
    assert_eq!((report.files.total, report.files.new), (2, 2));
    let members = rows(&inst, "album_asset");
    assert_eq!(members.len(), 1);
    assert_eq!(members[0][1], asset_of(&inst, &screenshot(2)).as_str());
}

#[test]
fn a_note_said_while_listing_follows_those_said_first_and_is_no_photo() {
    let sb = Sandbox::new();
    let inst = sb.open();
    for apply in [false, true] {
        let mut source = Listed {
            notes: vec!["said first".into()],
            ..Default::default()
        };
        source.items.push(Item::Note("said among the photos".into()));
        source.photo("1", &[("a.png", screenshot(1))], Given::default());
        source.items.push(Item::Note("said last".into()));
        let report = listed(&inst, &mut source, apply);
        assert_eq!(report.notes, ["said first", "said among the photos", "said last"]);
        assert_eq!((report.files.total, report.files.new), (1, 1));
    }
}

#[test]
fn whatever_a_source_says_the_writer_goes_on() {
    let sb = Sandbox::new();
    let writer = Writer::start(sb.open());
    let long = "x".repeat(9 << 20);
    let mut given = in_album(&long);
    given.description = Some(long.clone());
    let mut source = Listed::default();
    source.photo("k", &[("../x/a.png", screenshot(1))], given);
    let report = bring(&writer, &mut source, "family", true, &mut always).unwrap();
    assert_eq!(report.files.new, 1);
    assert!(!writer.stopped());
    assert!(report.notes.is_empty(), "nothing was refused");
    assert_eq!(report.decided.description.recorded, 1);
    // And what was written is read again.
    writer.shutdown();
    let mut inst = sb.open();
    let dump = inst.dump().unwrap();
    assert!(dump.contains(&long));
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), dump);
}

#[test]
fn a_person_may_stop_it_while_the_source_is_still_being_listed() {
    let sb = Sandbox::new();
    many(&sb, 2);
    let inst = sb.open();
    let dump = inst.dump().unwrap();
    let report = bring(&inst, &mut Shoebox::new(&sb.src()), "family", true, &mut |p| {
        p.step != Step::Listing
    })
    .unwrap();
    assert!(report.stopped.is_some());
    assert_eq!(report.files, Files::default());
    assert_eq!(inst.dump().unwrap(), dump);
}
