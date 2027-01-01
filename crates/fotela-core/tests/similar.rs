//! Finding copies and similar shots in a library. The pictures are drawn here, and the search
//! vectors are put in by hand.

use crate::common;
use common::*;
use fotela_core::search::{LibraryVectors, VectorSpace};
use fotela_core::similar::{Did, Group, How, Kind, LibrarySimilar, Reason, Uncertain, near_limit};
use fotela_core::upload::{GuestMark, UploadId, UploadOutcome, UploadState};
use fotela_core::{IndexReader, Instance, Viewer, trash};
use fotela_media::testkit::{JpegSpec, photo_jpeg, picture_jpeg, raw_dng};
use fotela_protocol::{LibraryId, Op};
use image::imageops::{FilterType, crop_imm, flip_horizontal, resize};
use image::{Rgb, RgbImage};
use serde_json::json;
use std::io::Write;

const ACTOR: &str = "user:test";

/// Numbers that a seed alone decides.
fn random(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |below| {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % below
    }
}

/// Some 60 rectangles and discs of varied grey over a gradient, 1200 by 900.
fn scene(seed: u64) -> RgbImage {
    let (width, height) = (1200u32, 900u32);
    let mut random = random(seed);
    let mut picture = RgbImage::from_fn(width, height, |x, y| {
        let grey = (60 + 70 * x / width + 60 * y / height) as u8;
        Rgb([grey, grey, grey])
    });
    for shape in 0..60 {
        let grey = random(256) as u8;
        let w = 40 + random(u64::from(width) / 6) as u32;
        let h = 40 + random(u64::from(height) / 5) as u32;
        let left = random(u64::from(width - w)) as u32;
        let top = random(u64::from(height - h)) as u32;
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (f64::from(2 * x) / f64::from(w) - 1.0, f64::from(2 * y) / f64::from(h) - 1.0);
                if shape % 3 != 0 || dx * dx + dy * dy <= 1.0 {
                    picture.put_pixel(left + x, top + y, Rgb([grey, grey, grey]));
                }
            }
        }
    }
    picture
}

fn jpeg(picture: &RgbImage) -> Vec<u8> {
    picture_jpeg(&JpegSpec::default(), picture, 90)
}

/// Taken this many seconds after eight o'clock.
fn taken(seconds: u32, picture: &RgbImage) -> Vec<u8> {
    let date = format!("2019:06:14 08:00:{seconds:02}");
    let spec = JpegSpec {
        date_time_original: Some(&date),
        ..Default::default()
    };
    picture_jpeg(&spec, picture, 90)
}

fn smaller(picture: &RgbImage) -> RgbImage {
    resize(picture, 600, 450, FilterType::Triangle)
}

fn cropped(picture: &RgbImage) -> RgbImage {
    crop_imm(picture, 120, 90, 960, 720).to_image()
}

fn op(name: &str, args: serde_json::Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn space(identity: &str) -> VectorSpace {
    VectorSpace::new(identity, 2).unwrap()
}

/// A library, and what looks at it.
struct Looking {
    sb: Sandbox,
    inst: Instance,
    lib: LibraryId,
    viewer: Viewer,
    similar: LibrarySimilar,
    /// The vectors in use.
    space: VectorSpace,
}

impl Looking {
    fn new() -> Self {
        Self::of(Sandbox::new())
    }

    fn of(sb: Sandbox) -> Self {
        let inst = sb.open();
        let lib = inst.libraries()[0].library_id.clone();
        let viewer = Viewer::beside(&inst).unwrap();
        let similar = LibrarySimilar::new(lib.clone());
        Looking {
            sb,
            inst,
            lib,
            viewer,
            similar,
            space: space("stand-00000000"),
        }
    }

    /// Imports `name` alone and returns its new asset id.
    fn import(&self, name: &str, bytes: &[u8]) -> String {
        let reader = self.viewer.reader().unwrap();
        let ids = || {
            let listed = fotela_index::similar_photos(reader.conn(), &self.lib).unwrap();
            listed.into_iter().map(|p| p.asset_id).collect::<Vec<_>>()
        };
        let before = ids();
        for entry in std::fs::read_dir(self.sb.src()).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        self.sb.write(name, bytes);
        self.inst.import("family", &self.sb.src()).unwrap();
        let mut new: Vec<String> = ids().into_iter().filter(|id| !before.contains(id)).collect();
        assert_eq!(new.len(), 1, "{name}");
        new.pop().unwrap()
    }

    fn reader(&self) -> IndexReader {
        self.viewer.reader().unwrap()
    }

    /// Puts the vector of an asset's photo, as turned now, into the space `space`.
    fn vector_in(&self, space: &VectorSpace, asset_id: &str, vector: [f32; 2]) {
        let blob = fotela_index::primary_blob(self.reader().conn(), asset_id).unwrap().unwrap();
        let orientation = blob.orientation.map_or(0, |o| o as u8);
        let vectors = LibraryVectors::open(&self.viewer, self.lib.clone(), space).unwrap();
        vectors.table().append(&blob.content_hash, orientation, 1, &vector).unwrap();
    }

    fn vector(&self, asset_id: &str) {
        self.vector_in(&self.space, asset_id, [1.0, 0.0]);
    }

    fn refresh(&mut self) -> bool {
        let vectors = LibraryVectors::open(&self.viewer, self.lib.clone(), &self.space).unwrap();
        let reader = self.reader();
        self.similar.refresh(&self.viewer, &reader, Some(vectors.table())).unwrap()
    }

    fn fingerprint_all(&mut self) {
        let reader = self.reader();
        while self.similar.fingerprint(&self.viewer, &reader, true).unwrap() != Did::Nothing {}
        assert!(!self.similar.has_fingerprints_left());
    }

    fn compare_all(&mut self) {
        let reader = self.reader();
        while self.similar.compare(&self.viewer, &reader, 2).unwrap() != Did::Nothing {}
    }

    fn measure_all(&mut self) {
        let reader = self.reader();
        while self.similar.measure(&self.viewer, &reader).unwrap() != Did::Nothing {}
    }

    /// Everything that is left to do.
    fn look(&mut self) {
        self.refresh();
        self.fingerprint_all();
        self.compare_all();
        self.measure_all();
        assert!(!self.similar.has_comparing_left());
    }

    fn groups_with(&mut self, limit: Option<f32>) -> Vec<Group> {
        let reader = self.reader();
        self.similar.groups(&reader, limit).unwrap()
    }

    fn groups(&mut self) -> Vec<Group> {
        self.groups_with(None)
    }

    /// The asset ids of each group, sorted.
    fn members(&self, groups: &[Group]) -> Vec<Vec<String>> {
        let photos = self.similar.photos();
        groups
            .iter()
            .map(|g| {
                let mut ids: Vec<String> = g.cluster.photos.iter().map(|&i| photos[i].asset_id.clone()).collect();
                ids.sort();
                ids
            })
            .collect()
    }

    fn asset_at(&self, place: usize) -> &str {
        &self.similar.photos()[place].asset_id
    }

    /// The files of the entries kept.
    fn entries(&self) -> usize {
        let folder = self.sb.data().join("derived").join(self.sb.family_folder());
        list(&folder.join("similar-v1")).len()
    }
}

fn sorted(ids: &[&String]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    ids.sort();
    ids
}

fn hows(group: &Group) -> Vec<How> {
    group.cluster.matches.iter().map(|m| m.how).collect()
}

#[test]
fn a_smaller_recompressed_copy_is_a_copy() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &picture_jpeg(&JpegSpec::default(), &smaller(&scene(1)), 60));
    at.import("c.jpg", &jpeg(&scene(2)));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
    assert_eq!(groups[0].cluster.kind, Kind::Copies);
    assert_eq!(hows(&groups[0]), [How::Fingerprint]);
    assert_eq!(groups[0].id, a.min(b.clone()));
    assert!(groups[0].uncertain.is_empty());
    let counts = at.similar.counts();
    assert_eq!(counts.fingerprints, (3, 3));
    assert_eq!((counts.compared, counts.without_vector, counts.passed_over), ((3, 3), 3, 0));
}

#[test]
fn a_mirrored_copy_is_a_copy() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&flip_horizontal(&scene(1))));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
}

#[test]
fn a_cropped_copy_needs_its_vector() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&cropped(&scene(1))));
    at.look();
    assert!(at.groups().is_empty());
    at.vector(&a);
    at.vector(&b);
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
    assert_eq!(hows(&groups[0]), [How::LinedUp]);
    assert_eq!(groups[0].uncertain, [Uncertain::LinedUp]);
    assert_eq!(at.asset_at(groups[0].choices.recommended), a);
    assert_eq!(groups[0].choices.reason, Reason::WholePicture);
}

#[test]
fn two_shots_of_a_scene_are_no_copies() {
    let mut at = Looking::new();
    let mut moved = scene(1);
    moved.put_pixel(0, 0, Rgb([0, 0, 0]));
    let a = at.import("a.jpg", &taken(0, &scene(1)));
    let b = at.import("b.jpg", &taken(3, &moved));
    at.vector(&a);
    at.vector(&b);
    at.look();
    assert!(at.groups().is_empty());
    let limit = near_limit("eg2q8-00000000");
    assert!(at.groups_with(limit).is_empty(), "not listed before they are measured");
    assert!(at.similar.has_comparing_left());
    at.measure_all();
    let shots = at.groups_with(limit);
    assert_eq!(at.members(&shots), [sorted(&[&a, &b])]);
    assert_eq!(shots[0].cluster.kind, Kind::Shots);
    assert_eq!(near_limit("stand-00000000"), None);
}

#[test]
fn a_resized_copy_with_the_same_time_is_a_copy_without_a_vector() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &taken(0, &scene(1)));
    let b = at.import("b.jpg", &taken(0, &smaller(&scene(1))));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
    assert_eq!(hows(&groups[0]), [How::Fingerprint]);
}

#[test]
fn a_corrected_time_does_not_count() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &taken(0, &scene(1)));
    let b = at.import("b.jpg", &taken(0, &smaller(&scene(1))));
    let c = at.import("c.jpg", &taken(20, &scene(2)));
    let d = at.import("d.jpg", &taken(23, &smaller(&scene(2))));
    for (asset, local) in [(&b, "2019-06-14T08:00:40"), (&d, "2019-06-14T08:00:20")] {
        let time = json!({"asset": asset, "name": "captured", "value": {"local": local}});
        at.inst.submit("family", op("field.set", time), None, ACTOR).unwrap();
    }
    let corrected = at.viewer.asset(&b).unwrap().unwrap().captured;
    assert_eq!(corrected.as_deref(), Some("2019-06-14T08:00:40"));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
    assert!(!at.members(&groups)[0].contains(&c));
}

#[test]
fn a_flat_picture_matches_nothing_by_its_fingerprint() {
    let mut at = Looking::new();
    for (name, grey) in [("a.jpg", 100), ("b.jpg", 101), ("c.jpg", 200)] {
        at.import(name, &jpeg(&RgbImage::from_pixel(600, 450, Rgb([grey, grey, grey]))));
    }
    at.look();
    assert!(at.groups().is_empty());
    assert_eq!(at.similar.counts().fingerprints, (3, 3));
    assert_eq!(at.entries(), 3);
}

#[test]
fn a_raw_and_its_jpeg_are_a_group_with_its_own_label() {
    let mut at = Looking::new();
    let spec = JpegSpec {
        date_time_original: Some("2019:06:14 08:00:00"),
        make: Some("Acme"),
        model: Some("One"),
        ..Default::default()
    };
    let raw = at.import("IMG_1.dng", &raw_dng(&spec));
    let picture = at.import("IMG_1.jpg", &picture_jpeg(&spec, &scene(1), 90));
    at.look();
    // Without the RAW helper no picture is made of the DNG, and the group is there all the same.
    eprintln!("a RAW without a picture: {} passed over", at.similar.counts().passed_over);
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&raw, &picture])]);
    assert_eq!(groups[0].uncertain, [Uncertain::RawPair]);
    assert_eq!(hows(&groups[0]), [How::Raw]);
    assert_eq!(at.asset_at(groups[0].choices.recommended), raw);
    assert_eq!(groups[0].choices.reason, Reason::Raw);
}

#[test]
fn a_photo_is_compared_once_it_has_its_vector() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&cropped(&scene(1))));
    at.vector(&a);
    at.look();
    let counts = at.similar.counts();
    assert_eq!((counts.compared, counts.without_vector), ((2, 2), 1));
    assert!(at.groups().is_empty());

    at.vector(&b);
    at.refresh();
    assert_eq!(at.similar.counts().compared, (1, 2));
    assert!(at.similar.has_comparing_left());
    at.compare_all();
    at.measure_all();
    assert_eq!(at.similar.counts().compared, (2, 2));
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
}

#[test]
fn a_photo_turned_since_is_looked_at_again() {
    let mut at = Looking::new();
    let spec = JpegSpec {
        orientation: Some(1),
        ..Default::default()
    };
    let a = at.import("a.jpg", &picture_jpeg(&spec, &scene(1), 90));
    let b = at.import("b.jpg", &jpeg(&smaller(&scene(1))));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);

    let sidecar = at.sb.sidecars().into_iter().find(|name| at.sb.sidecar(name).contains(&a));
    let sidecar = sidecar.unwrap();
    let text = at.sb.sidecar(&sidecar);
    let turned = text.replace("\"orientation\": 1", "\"orientation\": 3");
    assert_ne!(turned, text);
    at.sb.put_sidecar(&sidecar, turned.as_bytes());
    at.inst.refresh_index().unwrap();

    assert!(at.refresh());
    assert!(at.similar.has_fingerprints_left());
    assert_eq!(at.similar.counts().fingerprints, (1, 2));
    at.fingerprint_all();
    at.measure_all();
    assert!(at.groups().is_empty(), "upside down it is another picture");
}

#[test]
fn another_search_model_compares_again_without_new_fingerprints() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&cropped(&scene(1))));
    at.vector(&a);
    at.vector(&b);
    at.look();
    assert_eq!(at.groups().len(), 1);

    at.space = space("other-00000000");
    assert!(at.refresh());
    let counts = at.similar.counts();
    assert_eq!((counts.fingerprints, counts.without_vector), ((2, 2), 2));
    assert!(at.groups().is_empty(), "what was lined up under the old model is lost");
    at.vector_in(&at.space, &a, [0.0, 1.0]);
    at.vector_in(&at.space, &b, [0.0, 1.0]);
    at.refresh();
    assert!(!at.similar.has_fingerprints_left());
    assert_eq!(at.similar.counts().compared, (0, 2));
    at.compare_all();
    at.measure_all();
    assert_eq!(at.similar.counts().compared, (2, 2));
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
}

#[test]
fn a_purge_takes_what_was_found_with_it() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    at.import("b.jpg", &jpeg(&smaller(&scene(1))));
    at.look();
    assert_eq!((at.groups().len(), at.entries()), (1, 2));
    trash::trash(&at.inst, "family", std::slice::from_ref(&a), ACTOR).unwrap();
    let report = trash::empty(&at.inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!(report.purged, 1);
    assert_eq!(at.entries(), 1);
    at.look();
    assert!(at.groups().is_empty());
    assert_eq!(at.entries(), 1, "nothing of the purged one is written again");
}

const LINK: &str = "01JK0000000000000000000001";

/// A guest's upload through a link that has every file reviewed.
fn waiting(inst: &Instance, name: &str, bytes: &[u8]) {
    let album = "01JA0000000000000000000001";
    let create = Op::AlbumCreate {
        album_id: album.into(),
        title: "Trip".into(),
    };
    inst.submit("family", create, None, ACTOR).unwrap();
    let collect = Op::AlbumCollect {
        album_id: album.into(),
        link_id: LINK.into(),
        ends: None,
        on: true,
        review: true,
        guests_see: false,
    };
    inst.submit("family", collect, None, ACTOR).unwrap();
    let desk = inst.upload_desk();
    let lib = desk.library("family").unwrap().unwrap().library_id;
    let guest = "0123456789abcdef0123456789abcdef";
    let id = UploadId::from_bytes(&[1; 16]);
    let created_ms = 1_795_593_000_000;
    let mut state = UploadState {
        owner: Some(format!("link:{LINK}:{guest}")),
        name: name.to_owned(),
        length: Some(bytes.len() as u64),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms,
        updated_ms: created_ms,
        offset: 0,
        complete: false,
        hash: None,
        guest: Some(GuestMark {
            link_id: LINK.into(),
            guest_id: guest.into(),
            name: "Aunt May".into(),
        }),
    };
    desk.create(&lib, &id, &state).unwrap();
    let mut file = desk.open_append(&lib, &id, 0).unwrap();
    file.write_all(bytes).unwrap();
    state.offset = file.sync().unwrap();
    state.complete = true;
    desk.put_state(&lib, &id, &state).unwrap();
    let outcome = inst.complete_upload(&lib, &id).unwrap();
    assert!(matches!(outcome, UploadOutcome::Imported { .. }), "{outcome:?}");
}

#[test]
fn a_photo_in_the_trash_or_waiting_is_in_no_group() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&smaller(&scene(1))));
    waiting(&at.inst, "c.jpg", &picture_jpeg(&JpegSpec::default(), &scene(1), 70));
    at.look();
    assert_eq!(at.similar.photos().len(), 2);
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
    trash::trash(&at.inst, "family", std::slice::from_ref(&b), ACTOR).unwrap();
    assert!(at.refresh());
    assert!(at.groups().is_empty());
}

#[test]
fn a_photo_that_comes_back_from_the_trash_is_matched_with_what_came_meanwhile() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let other = at.import("other.jpg", &jpeg(&scene(2)));
    at.vector(&a);
    at.vector(&other);
    at.look();
    trash::trash(&at.inst, "family", std::slice::from_ref(&a), ACTOR).unwrap();
    at.refresh();
    let small = at.import("small.jpg", &jpeg(&smaller(&scene(1))));
    let crop = at.import("crop.jpg", &jpeg(&cropped(&scene(1))));
    at.vector(&small);
    at.vector(&crop);
    at.look();
    trash::restore(&at.inst, "family", std::slice::from_ref(&a), ACTOR).unwrap();
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &small, &crop])]);
    let matches = &groups[0].cluster.matches;
    let of_a = matches.iter().filter(|m| at.asset_at(m.a) == a).count();
    assert_eq!(of_a, 2, "{matches:?}");
}

#[test]
fn a_photo_undone_from_the_trash_is_not_compared_again() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&cropped(&scene(1))));
    at.vector(&a);
    at.vector(&b);
    at.look();
    trash::trash(&at.inst, "family", std::slice::from_ref(&b), ACTOR).unwrap();
    at.refresh();
    trash::restore(&at.inst, "family", std::slice::from_ref(&b), ACTOR).unwrap();
    at.refresh();
    assert_eq!(at.similar.counts().compared, (2, 2));
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
}

#[test]
fn a_copy_is_found_though_only_one_of_the_two_has_the_other_among_its_nearest() {
    let mut at = Looking::new();
    let b = at.import("b.jpg", &jpeg(&cropped(&scene(1))));
    let degrees = |d: f32| [d.to_radians().cos(), d.to_radians().sin()];
    // More photos than are lined up with one, all nearer to the crop than the whole picture is.
    for second in 0..51 {
        let date = format!("2019:06:14 08:00:{second:02}");
        let spec = JpegSpec {
            date_time_original: Some(&date),
            ..Default::default()
        };
        let id = at.import(&format!("{second}.jpg"), &photo_jpeg(&spec, 64, 48));
        at.vector_in(&at.space, &id, degrees(-1.0));
    }
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    at.vector_in(&at.space, &b, degrees(0.0));
    at.vector_in(&at.space, &a, degrees(10.0));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b])]);
}

#[test]
fn photos_kept_together_are_not_asked_about_again() {
    let mut at = Looking::new();
    let a = at.import("a.jpg", &jpeg(&scene(1)));
    let b = at.import("b.jpg", &jpeg(&smaller(&scene(1))));
    at.look();
    assert_eq!(at.groups()[0].decided, 0);
    let keep = json!({"distinct_id": "01JD0000000000000000000001", "assets": [a, b], "value": true});
    at.inst.submit("family", op("asset.distinct", keep), None, ACTOR).unwrap();
    assert!(at.refresh(), "a decision changes the groups");
    assert!(at.groups().is_empty());

    let c = at.import("c.jpg", &picture_jpeg(&JpegSpec::default(), &scene(1), 70));
    at.look();
    let groups = at.groups();
    assert_eq!(at.members(&groups), [sorted(&[&a, &b, &c])]);
    assert_eq!(groups[0].uncertain, [Uncertain::KeptBefore]);
    let [(x, y)] = groups[0].kept_with[..] else {
        panic!("{:?}", groups[0].kept_with);
    };
    assert_eq!(
        sorted(&[&at.asset_at(x).to_owned(), &at.asset_at(y).to_owned()]),
        sorted(&[&a, &b])
    );
    assert!(groups[0].decided > 0);
}

#[test]
fn a_new_value_goes_on_from_what_was_kept() {
    let mut at = Looking::new();
    let ids: Vec<String> = [
        jpeg(&scene(1)),
        jpeg(&smaller(&scene(1))),
        jpeg(&scene(2)),
        jpeg(&cropped(&scene(2))),
    ]
    .iter()
    .enumerate()
    .map(|(n, bytes)| at.import(&format!("{n}.jpg"), bytes))
    .collect();
    for id in &ids {
        at.vector(id);
    }
    at.refresh();
    let reader = at.reader();
    let mut done = 0;
    while done < 2 {
        done += u32::from(at.similar.fingerprint(&at.viewer, &reader, true).unwrap() == Did::One);
    }

    at.similar = LibrarySimilar::new(at.lib.clone());
    at.refresh();
    assert_eq!(at.similar.counts().fingerprints, (2, 4));
    at.fingerprint_all();
    while at.similar.compare(&at.viewer, &reader, 1).unwrap() != Did::One {}

    at.similar = LibrarySimilar::new(at.lib.clone());
    at.refresh();
    assert_eq!(at.similar.counts().compared, (1, 4));
    at.look();
    let groups = at.groups();
    let found = at.members(&groups);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.contains(&sorted(&[&ids[0], &ids[1]])));
    assert!(found.contains(&sorted(&[&ids[2], &ids[3]])));
}

#[test]
fn five_alike_shots_are_one_group_and_the_sharpest_is_recommended() {
    let mut at = Looking::new();
    let blurred = resize(
        &resize(&scene(1), 300, 225, FilterType::Triangle),
        1200,
        900,
        FilterType::Triangle,
    );
    let mut noise = random(7);
    let mut sharp = scene(1);
    for pixel in sharp.pixels_mut() {
        let value = (u64::from(pixel[0]) + noise(81)).saturating_sub(40).min(255) as u8;
        *pixel = Rgb([value, value, value]);
    }
    let ids: Vec<String> = (0..5)
        .map(|n| {
            let picture = if n == 2 { &sharp } else { &blurred };
            at.import(&format!("{n}.jpg"), &taken(2 * n, picture))
        })
        .collect();
    for id in &ids {
        at.vector(id);
    }
    at.look();
    // Measuring follows the groups that are asked for, and shots are only asked for with a limit.
    at.groups_with(Some(0.92));
    at.measure_all();
    let groups = at.groups_with(Some(0.92));
    assert_eq!(at.members(&groups), [sorted(&ids.iter().collect::<Vec<_>>())]);
    assert_eq!(groups[0].cluster.kind, Kind::Shots);
    assert_eq!(at.asset_at(groups[0].choices.recommended), ids[2]);
    assert_eq!(groups[0].choices.reason, Reason::Sharpest);
    assert!(groups[0].uncertain.is_empty());
}

#[test]
fn of_raw_shots_it_is_said_that_the_sharpest_is_not_known() {
    let mut at = Looking::new();
    let ids: Vec<String> = ["2024:06:02 12:00:00", "2024:06:02 12:00:03"]
        .iter()
        .enumerate()
        .map(|(n, date)| {
            let spec = JpegSpec {
                date_time_original: Some(date),
                ..JpegSpec::default()
            };
            at.import(&format!("{n}.dng"), &raw_dng(&spec))
        })
        .collect();
    for id in &ids {
        at.vector(id);
    }
    at.look();
    let groups = at.groups_with(Some(0.92));
    assert_eq!(at.members(&groups), [sorted(&ids.iter().collect::<Vec<_>>())]);
    assert_eq!(groups[0].cluster.kind, Kind::Shots);
    assert_eq!(groups[0].uncertain, [Uncertain::NotMeasured]);
}

#[cfg(not(windows))]
#[test]
fn no_plain_fingerprint_is_on_the_disk_of_an_encrypted_data_directory() {
    use fotela_core::ThumbSize;
    use fotela_media::similar::fingerprint::fingerprints;

    // The files below the data directory with the fingerprint in them, as text or as bytes.
    let found = |encrypted: bool| {
        let mut at = Looking::of(Sandbox::with(encrypted));
        let a = at.import("a.jpg", &jpeg(&scene(1)));
        at.import("b.jpg", &jpeg(&smaller(&scene(1))));
        at.look();
        assert_eq!(at.entries(), 2);
        let tile = at.viewer.kept_thumbnail(&a, ThumbSize::Tile, false).unwrap().unwrap();
        let prints = fingerprints(&image::load_from_memory(&tile.bytes).unwrap().into_rgb8()).unwrap();
        let bytes = prints.plain.as_bytes();
        let text: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let files = folder_snapshot(&at.sb.data()).into_iter();
        files
            .filter(|(_, _, _, held)| {
                let has = |word: &[u8]| held.windows(word.len()).any(|w| w == word);
                has(text.as_bytes()) || has(bytes)
            })
            .map(|(name, ..)| name)
            .collect::<Vec<_>>()
    };
    assert!(!found(false).is_empty(), "a plain one has it, so the search finds it");
    assert_eq!(found(true), Vec::<String>::new());
}
