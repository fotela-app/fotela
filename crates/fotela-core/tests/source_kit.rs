//! The rules every source of `fotela_sources` keeps, each run through the real importer.
//!
//! A new source adds one [`Sample`] to [`samples`]: its `about()`, how to open it, a function that
//! writes a small made-up export (made-up photos from `common` only), how many different photos and
//! which albums that export holds, and one file of it that can be broken. Every test here then runs
//! on it, and a source in `OFFERED` without a sample fails.

use crate::common;

use common::*;
use fotela_core::bring::{BringReport, Files, Progress, bring};
use fotela_core::{Instance, VerifyOptions};
use fotela_sources::example::{ABOUT, Shoebox};
use fotela_sources::takeout::{self, Takeout};
use fotela_sources::{About, FileRef, Item, OFFERED, Overview, PLAIN_FOLDER, Source, Stop, Trouble};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

/// A small made-up export of one source, written into `folder`.
struct Sample {
    about: About,
    open: fn(&Path) -> Box<dyn Source>,
    /// Writes the export: at least five different photos, one of them in two places if the service
    /// can do that, a Live Photo, an album with two photos, a favourite, a description. At least
    /// six files, so that a run cut off after four of them ends early.
    write: fn(&Path),
    /// Different photos in it, its albums' titles, and the path of one photo to break: a photo of
    /// one file that is in the export once.
    photos: usize,
    albums: &'static [&'static str],
    breakable: &'static str,
}

/// The samples: the example, and one for each source of `fotela_sources::OFFERED`.
fn samples() -> Vec<Sample> {
    vec![
        Sample {
            about: ABOUT,
            open: |folder| Box::new(Shoebox::new(folder)),
            write: shoebox,
            photos: 5,
            albums: &["Summer"],
            breakable: "2019/b.png",
        },
        Sample {
            about: takeout::ABOUT,
            open: |folder| Box::new(Takeout::new(folder)),
            write: google,
            photos: 5,
            albums: &["Summer"],
            breakable: "Takeout/Google Photos/Photos from 2019/b.png",
        },
    ]
}

fn put(folder: &Path, rel: &str, bytes: &[u8]) {
    let path = folder.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn shoebox(folder: &Path) {
    put(folder, "2019/a.png", &screenshot(1));
    put(folder, "Summer/a.png", &screenshot(1));
    put(folder, "2019/b.png", &screenshot(2));
    put(folder, "2020/a.png", &screenshot(3));
    put(folder, "2020/live.jpg", &photo(4));
    put(folder, "2020/live.mov", &live_video(4));
    put(folder, "2021/c.png", &screenshot(5));
    let index = json!({
        "photos": [
            {"file": "2019/a.png", "local_time": "2019-07-04T12:00:00", "note": "the beach", "liked": true,
             "labels": ["sea"], "who": ["Anna"]},
            {"file": "Summer/a.png", "labels": ["sun"]},
            {"file": "2019/b.png", "unix_time": 1562241600, "guessed": true},
            {"file": "2020/a.png", "note": "another a"},
            {"file": "2020/live.jpg", "video": "2020/live.mov", "liked": true},
            {"file": "2021/c.png", "note": "the last one", "labels": ["snow"]},
        ],
        "albums": [{"id": "s", "name": "Summer", "files": ["Summer/a.png", "2020/live.jpg"]}],
    });
    put(folder, "shoebox.json", index.to_string().as_bytes());
}

/// A photo's JSON as Google writes it, with more fields.
fn google_json(title: &str, more: &str) -> Vec<u8> {
    format!(
        r#"{{"title":"{title}","photoTakenTime":{{"timestamp":"1562241600"}},"creationTime":{{"timestamp":"1600000000"}}{more}}}"#
    )
    .into_bytes()
}

fn google(folder: &Path) {
    let year = "Takeout/Google Photos/Photos from 2019";
    let album = "Takeout/Google Photos/Summer";
    let liked = r#","favorited":true,"description":"the beach""#;
    for dir in [year, album] {
        put(folder, &format!("{dir}/a.png"), &screenshot(1));
        put(folder, &format!("{dir}/a.png.json"), &google_json("a.png", liked));
    }
    put(folder, &format!("{year}/b.png"), &screenshot(2));
    put(
        folder,
        &format!("{year}/b.png.supplemental-metadata.json"),
        &google_json("b.png", ""),
    );
    put(folder, &format!("{year}/c.png"), &screenshot(3));
    put(folder, &format!("{year}/c.png.json"), &google_json("c.png", ""));
    put(folder, &format!("{album}/live.jpg"), &photo(4));
    put(folder, &format!("{album}/live.jpg.json"), &google_json("live.jpg", ""));
    put(folder, &format!("{album}/live.mov"), &live_video(4));
    put(folder, &format!("{album}/d.png"), &screenshot(5));
    put(
        folder,
        &format!("{album}/d.png.supplemental-metadata.json"),
        &google_json("d.png", ""),
    );
    let named = json!({"title": "Summer", "description": "", "access": "protected"});
    put(folder, &format!("{album}/metadata.json"), named.to_string().as_bytes());
}

/// A sandbox whose source folder holds the sample's export.
fn exported(sample: &Sample) -> Sandbox {
    let sb = Sandbox::new();
    (sample.write)(&sb.src());
    sb
}

fn always(_: Progress) -> bool {
    true
}

/// A check, or with `apply` an import, by a source opened anew.
fn brought(sample: &Sample, sb: &Sandbox, inst: &Instance, apply: bool) -> BringReport {
    let mut source = (sample.open)(&sb.src());
    bring(inst, source.as_mut(), "family", apply, &mut always).unwrap_or_else(|e| panic!("{}: {e}", sample.about.id))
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

/// An asset as two libraries can compare it: the content hashes of its files.
type Content = BTreeSet<String>;

/// What a library holds of an import, without the ids, which differ between two libraries.
#[derive(Debug, PartialEq)]
struct Holdings {
    assets: BTreeSet<Content>,
    /// Title and the photos.
    albums: BTreeMap<String, BTreeSet<Content>>,
    favorites: BTreeSet<Content>,
    descriptions: BTreeSet<(Content, String)>,
    /// Local time and offset, as the dump has them.
    captured: BTreeSet<(Content, String)>,
    tags: BTreeSet<(Content, String)>,
}

fn holdings(inst: &Instance) -> Holdings {
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let mut content: BTreeMap<String, Content> = BTreeMap::new();
    for blob in rows(inst, "blob") {
        content.entry(text(&blob[2])).or_default().insert(text(&blob[1]));
    }
    let of = |asset: &Value| content[asset.as_str().unwrap()].clone();
    let assets = rows(inst, "asset");
    let members = rows(inst, "album_asset");
    Holdings {
        assets: content.values().cloned().collect(),
        albums: rows(inst, "album")
            .iter()
            .map(|album| {
                let photos = members.iter().filter(|m| m[0] == album[0]).map(|m| of(&m[1])).collect();
                (text(&album[2]), photos)
            })
            .collect(),
        favorites: assets.iter().filter(|a| a[17] == 1).map(|a| of(&a[0])).collect(),
        descriptions: assets
            .iter()
            .filter(|a| !a[16].is_null())
            .map(|a| (of(&a[0]), text(&a[16])))
            .collect(),
        captured: assets.iter().map(|a| (of(&a[0]), format!("{} {}", a[4], a[5]))).collect(),
        tags: rows(inst, "asset_tag").iter().map(|t| (of(&t[0]), text(&t[2]))).collect(),
    }
}

/// A source that is gone after `after` files were handed over.
struct Leaves {
    inner: Box<dyn Source>,
    after: usize,
    opened: Cell<usize>,
}

impl Source for Leaves {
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
        if self.opened.get() > self.after {
            return Err(Trouble::Stop(Stop("the source is gone".into())));
        }
        self.inner.open(file)
    }
}

/// A source one of whose files is replaced once everything has been listed: a source that finds
/// its photos by listing folders would otherwise never have seen it.
struct Breaks {
    inner: Box<dyn Source>,
    file: PathBuf,
    done: bool,
}

impl Source for Breaks {
    fn about(&self) -> About {
        self.inner.about()
    }
    fn look(&mut self) -> Result<Overview, Stop> {
        self.inner.look()
    }
    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        let items = self.inner.next()?;
        if items.is_empty() && !std::mem::replace(&mut self.done, true) {
            // A folder where the file was: no system reads that as a file.
            std::fs::remove_file(&self.file)
                .and_then(|()| std::fs::create_dir(&self.file))
                .unwrap_or_else(|e| panic!("{}: {e}", self.file.display()));
        }
        Ok(items)
    }
    fn open(&self, file: &FileRef) -> Result<Box<dyn Read + Send + '_>, Trouble> {
        self.inner.open(file)
    }
}

/// The ids of `offered` that no sample is for.
fn without_a_sample<'a>(offered: &[&'a str], sampled: &[&str]) -> Vec<&'a str> {
    offered.iter().copied().filter(|id| !sampled.contains(id)).collect()
}

#[test]
fn every_source_offered_to_people_has_a_sample() {
    let offered: Vec<&str> = OFFERED.iter().map(|e| e.about.id).collect();
    let sampled: Vec<&str> = samples().iter().map(|s| s.about.id).collect();
    let missing = without_a_sample(&offered, &sampled);
    assert!(
        missing.is_empty(),
        "offered to people without a sample in source_kit.rs: {missing:?}"
    );
    // Nothing may be offered yet: show that a missing one would be named.
    assert_eq!(without_a_sample(&["example", "made-up"], &sampled), ["made-up"]);
}

#[test]
fn a_source_s_id_is_short_and_plain() {
    let samples = samples();
    let sampled: Vec<&str> = samples.iter().map(|s| s.about.id).collect();
    let offered: Vec<&str> = OFFERED.iter().map(|e| e.about.id).collect();
    for ids in [&sampled, &offered] {
        let mut seen = BTreeSet::new();
        for id in ids {
            assert!(seen.insert(id), "{id}: two sources have this id");
            assert!(
                (2..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "{id}: an id is 2 to 32 of a-z, 0-9 and -"
            );
        }
    }
    for sample in samples {
        let sb = exported(&sample);
        let about = (sample.open)(&sb.src()).about();
        assert_eq!(about, sample.about, "{}", sample.about.id);
    }
}

#[test]
fn a_folder_of_photos_is_refused_and_told_where_it_goes() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = Sandbox::new();
        put(&sb.src(), "holiday/a.png", &screenshot(1));
        let inst = sb.open();
        let report = brought(&sample, &sb, &inst, true);
        let why = report
            .stopped
            .unwrap_or_else(|| panic!("{id}: a folder of photos was taken for an export"));
        assert!(why.ends_with(PLAIN_FOLDER), "{id}: {why}");
        assert!(sb.asset_ids().is_empty(), "{id}");
    }
}

#[test]
fn every_photo_of_a_source_becomes_one_asset() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let inst = sb.open();
        let report = brought(&sample, &sb, &inst, true);
        assert_eq!(report.stopped, None, "{id}");
        assert_eq!(sb.asset_ids().len(), sample.photos, "{id}: {:?}", report.files);
        let titles: BTreeSet<String> = holdings(&inst).albums.into_keys().collect();
        let wanted: BTreeSet<String> = sample.albums.iter().map(|&a| a.to_owned()).collect();
        assert_eq!(titles, wanted, "{id}");
        let found = inst.verify(None, VerifyOptions { full: true }).unwrap();
        assert!(found.ok() && found.warnings.is_empty(), "{id}: {found:#?}");
    }
}

#[test]
fn a_second_run_adds_no_asset_and_no_record() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let inst = sb.open();
        // Names and bytes: a file written again with the same content adds nothing.
        let meta = || -> Vec<(String, Vec<u8>)> {
            folder_snapshot(&sb.data().join("meta"))
                .into_iter()
                .map(|(name, _, _, bytes)| (name, bytes))
                .collect()
        };
        brought(&sample, &sb, &inst, true);
        let (before, assets) = (meta(), sb.asset_ids());
        let again = brought(&sample, &sb, &inst, true);
        assert_eq!(again.stopped, None, "{id}");
        assert_eq!(again.files.new, 0, "{id}");
        assert_eq!(sb.asset_ids(), assets, "{id}");
        assert_eq!(meta(), before, "{id}: something under meta/ changed");
    }
}

#[test]
fn the_report_counts_every_file_once() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let inst = sb.open();
        for apply in [false, true] {
            let report = brought(&sample, &sb, &inst, apply);
            // A run that reached the end: `not_reached` is what no other part counted.
            assert_eq!(report.stopped, None, "{id}, apply {apply}");
            let files = report.files;
            assert_eq!(files.not_reached, 0, "{id}, apply {apply}: {files:?}");
            assert!(files.total > 0, "{id}, apply {apply}");
            assert_eq!(counted(&files), files.total, "{id}, apply {apply}: {files:?}");
        }
    }
}

#[test]
fn the_check_changes_nothing() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let inst = sb.open();
        let library = || ["originals", "meta"].map(|dir| folder_snapshot(&sb.data().join(dir)));
        let before = library();
        let report = brought(&sample, &sb, &inst, false);
        assert_eq!(report.stopped, None, "{id}");
        assert_eq!(library(), before, "{id}");
    }
}

#[test]
fn the_export_is_left_as_it_was() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let inst = sb.open();
        let before = folder_snapshot(&sb.src());
        for apply in [false, true] {
            let report = brought(&sample, &sb, &inst, apply);
            assert_eq!(report.stopped, None, "{id}, apply {apply}");
            assert_eq!(folder_snapshot(&sb.src()), before, "{id}, apply {apply}");
        }
    }
}

#[test]
fn one_unreadable_file_does_not_stop_the_others() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let broken = sb.src().join(sample.breakable);
        let inst = sb.open();
        let mut source = Breaks {
            inner: (sample.open)(&sb.src()),
            file: broken.clone(),
            done: false,
        };
        let report = bring(&inst, &mut source, "family", true, &mut always).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(broken.is_dir(), "{id}: nothing was broken");
        assert_eq!(report.stopped, None, "{id}");
        assert_eq!(sb.asset_ids().len(), sample.photos - 1, "{id}: {:?}", report.files);
        let name = broken.file_name().unwrap().to_str().unwrap();
        let unreadable = &report.files.unreadable;
        assert!(
            unreadable.iter().any(|s| s.path.contains(name)),
            "{id}: {name} is not named: {unreadable:?}"
        );
    }
}

#[test]
fn an_import_that_was_cut_off_ends_as_one_that_was_not() {
    for sample in samples() {
        let id = sample.about.id;
        let whole = exported(&sample);
        let uninterrupted = whole.open();
        brought(&sample, &whole, &uninterrupted, true);
        // There is something to compare: two libraries without any of it would be equal too.
        let wanted = holdings(&uninterrupted);
        assert_eq!(wanted.assets.len(), sample.photos, "{id}");
        assert!(
            !wanted.favorites.is_empty() && !wanted.descriptions.is_empty(),
            "{id}: {wanted:?}"
        );
        assert!(
            sample.albums.iter().all(|&a| wanted.albums.contains_key(a)),
            "{id}: {wanted:?}"
        );
        assert!(wanted.albums.values().any(|photos| photos.len() >= 2), "{id}: {wanted:?}");

        for after in [1, 2, 4] {
            let sb = exported(&sample);
            let inst = sb.open();
            let mut source = Leaves {
                inner: (sample.open)(&sb.src()),
                after,
                opened: Cell::new(0),
            };
            let report = bring(&inst, &mut source, "family", true, &mut always).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(report.stopped.is_some(), "{id}: after {after} files it did not end early");
            let report = brought(&sample, &sb, &inst, true);
            assert_eq!(report.stopped, None, "{id}");
            assert_eq!(holdings(&inst), wanted, "{id}, cut off after {after} files");
        }
    }
}

#[test]
fn the_index_built_again_equals_the_live_one() {
    for sample in samples() {
        let id = sample.about.id;
        let sb = exported(&sample);
        let mut inst = sb.open();
        brought(&sample, &sb, &inst, true);
        let live = inst.dump().unwrap();
        inst.rebuild_index().unwrap();
        assert_eq!(inst.dump().unwrap(), live, "{id}");
    }
}
