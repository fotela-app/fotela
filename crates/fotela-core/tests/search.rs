//! Search by description (the semantic-search change): every photo gets its
//! vector, a purge takes it away, and a search ranks only the photos its
//! filters allow, page after page.
//!
//! The ranking tests put vectors in by hand. The test that runs the real
//! helper follows `FOTELA_TEST_SEARCH` as `fotela-media`'s does: without
//! it, a missing helper or pack prints NOT TESTED; with `works`, it fails.

use crate::common;
use common::*;
use fotela_core::search::{Cursor, DIR_ENV, Embedded, Filters, KNOWN, LibraryVectors, Page, VectorSpace, helper_in, search};
use fotela_core::{Instance, Viewer};
#[cfg(unix)]
use fotela_core::{
    photo::Opened,
    search::{SearchEngine, SearchHelper},
    trash,
};
#[cfg(unix)]
use fotela_index::SearchCandidate;
#[cfg(unix)]
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::{ContentHash, LibraryId};
use std::path::Path;

const ACTOR: &str = "user:test";

/// Imports `name` with `bytes` alone and returns its new asset id.
fn import_one(sb: &Sandbox, inst: &Instance, name: &str, bytes: &[u8]) -> String {
    let before = sb.asset_ids();
    for entry in std::fs::read_dir(sb.src()).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    sb.write(name, bytes);
    inst.import("family", &sb.src()).unwrap();
    let mut new: Vec<String> = sb.asset_ids().into_iter().filter(|id| !before.contains(id)).collect();
    assert_eq!(new.len(), 1, "{name}");
    new.pop().unwrap()
}

fn record(inst: &Instance, name: &str, json: serde_json::Value) {
    let op = fotela_protocol::Op::parse(name, &json).unwrap().unwrap();
    inst.submit("family", op, None, ACTOR).unwrap();
}

/// A JPEG that decodes, distinct for every `n`.
#[cfg(unix)]
fn picture(n: u32) -> Vec<u8> {
    let date = format!("2019:06:{:02} 08:00:00", 1 + n % 28);
    let payload = format!("picture {n}");
    let spec = JpegSpec {
        date_time_original: Some(&date),
        payload: payload.as_bytes(),
        ..Default::default()
    };
    photo_jpeg(&spec, 64 + n, 48)
}

fn space() -> VectorSpace {
    VectorSpace::new("stand-00000000", 2).unwrap()
}

/// The unit vector at `degrees` from the query `[1, 0]`.
fn at(degrees: f32) -> [f32; 2] {
    let r = degrees.to_radians();
    [r.cos(), r.sin()]
}

struct Library {
    lib: LibraryId,
    viewer: Viewer,
}

impl Library {
    fn of(inst: &Instance) -> Library {
        Library {
            lib: inst.libraries()[0].library_id.clone(),
            viewer: Viewer::beside(inst).unwrap(),
        }
    }

    fn hash(&self, asset_id: &str) -> ContentHash {
        let reader = self.viewer.reader().unwrap();
        fotela_index::primary_blob(reader.conn(), asset_id)
            .unwrap()
            .unwrap()
            .content_hash
    }

    fn put_in(&self, space: &VectorSpace, asset_id: &str, orientation: u8, vector: [f32; 2]) {
        let vectors = LibraryVectors::open(&self.viewer, self.lib.clone(), space).unwrap();
        vectors.table().append(&self.hash(asset_id), orientation, 1, &vector).unwrap();
    }

    fn put(&self, asset_id: &str, orientation: u8, vector: [f32; 2]) {
        self.put_in(&space(), asset_id, orientation, vector);
    }

    fn count_in(&self, space: &VectorSpace) -> usize {
        LibraryVectors::open(&self.viewer, self.lib.clone(), space)
            .unwrap()
            .table()
            .len()
    }

    /// The asset ids of every page, `page` at a time, the best `limit`.
    fn pages(&self, filters: &Filters, page: usize, limit: usize) -> Vec<Vec<String>> {
        let reader = self.viewer.reader().unwrap();
        let mut pages = Vec::new();
        let mut after: Option<Cursor> = None;
        loop {
            let ranked = search(
                &self.viewer,
                &reader,
                &self.lib,
                (&space(), &[1.0, 0.0]),
                filters,
                &Page {
                    after: after.clone(),
                    size: page,
                    limit,
                },
            )
            .unwrap();
            pages.push(ranked.hits.into_iter().map(|(id, _)| id).collect());
            match ranked.next {
                // Through its text, as a page sends it back.
                Some(next) => after = Some(Cursor::decode(&next.encode()).unwrap()),
                None => return pages,
            }
        }
    }
}

#[test]
fn a_filter_takes_away_the_best_match_and_keeps_the_order_of_the_rest() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let best = import_one(&sb, &inst, "a.jpg", &photo(1));
    let second = import_one(&sb, &inst, "b.jpg", &photo(2));
    let third = import_one(&sb, &inst, "c.jpg", &photo(3));
    let library = Library::of(&inst);
    library.put(&best, 0, at(0.0));
    library.put(&second, 0, at(30.0));
    library.put(&third, 0, at(60.0));
    record(
        &inst,
        "album.create",
        serde_json::json!({ "album_id": "trip", "title": "Trip" }),
    );
    record(
        &inst,
        "album.add",
        serde_json::json!({ "album_id": "trip", "assets": [&second, &third] }),
    );
    let library = Library::of(&inst);

    let all = library.pages(&Filters::default(), 10, 100);
    assert_eq!(all, vec![vec![best.clone(), second.clone(), third.clone()]]);
    let trip = Filters {
        album: Some("trip".into()),
        ..Filters::default()
    };
    assert_eq!(library.pages(&trip, 10, 100), vec![vec![second, third]]);
}

#[test]
fn pages_follow_one_another_with_every_photo_once_up_to_the_limit() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let mut ids = Vec::new();
    for n in 0..5 {
        ids.push(import_one(&sb, &inst, &format!("{n}.jpg"), &photo(n)));
    }
    let library = Library::of(&inst);
    // Two share a score: the asset id orders them.
    for (id, degrees) in ids.iter().zip([10.0, 40.0, 40.0, 20.0, 80.0]) {
        library.put(id, 0, at(degrees));
    }
    let mut tied = [ids[1].clone(), ids[2].clone()];
    tied.sort();
    let order = vec![
        ids[0].clone(),
        ids[3].clone(),
        tied[0].clone(),
        tied[1].clone(),
        ids[4].clone(),
    ];

    let pages = library.pages(&Filters::default(), 2, 100);
    assert_eq!(pages.len(), 3);
    assert_eq!(pages.concat(), order);
    let limited = library.pages(&Filters::default(), 2, 3);
    assert_eq!(limited.concat(), order[..3]);
}

#[test]
fn a_photo_without_a_vector_or_turned_since_its_vector_was_made_waits() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let with = import_one(&sb, &inst, "a.jpg", &photo(1));
    let turned = import_one(&sb, &inst, "b.jpg", &photo(2));
    let _without = import_one(&sb, &inst, "c.jpg", &photo(3));
    let library = Library::of(&inst);
    library.put(&with, 0, at(0.0));
    // Made as if the photo were turned by orientation 6; it is not.
    library.put(&turned, 6, at(0.0));
    let reader = library.viewer.reader().unwrap();
    let ranked = search(
        &library.viewer,
        &reader,
        &library.lib,
        (&space(), &[1.0, 0.0]),
        &Filters::default(),
        &Page {
            after: None,
            size: 10,
            limit: 100,
        },
    )
    .unwrap();
    assert_eq!(ranked.hits.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(), vec![with]);
    assert_eq!((ranked.searched, ranked.waiting), (1, 2));
}

/// A stand-in helper that gives every photo the vector `[0.6, 0.8]`.
#[cfg(unix)]
fn stand_in() -> SearchEngine {
    let script = r#"while IFS= read -r request; do
        case "$request" in
          *'"load"'*) echo '{"identity":"stand-00000000","dim":2}' ;;
          *'"photo"'*)
            n=$(printf '%s' "$request" | sed 's/.*"bytes":\([0-9]*\).*/\1/')
            head -c "$n" >/dev/null
            echo '{"identity":"stand-00000000","vector":[0.6,0.8]}' ;;
          *) echo '{"error":"not this"}' ;;
        esac
      done"#;
    SearchHelper::stand_in(Path::new("/bin/sh"), &["-c", script, "fotela-search"], Path::new("/m"))
        .unchecked("stand")
        .unwrap()
}

#[cfg(unix)]
#[test]
fn every_photo_gets_its_vector_once_and_a_purge_takes_it_away() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let kept = import_one(&sb, &inst, "a.jpg", &picture(1));
    let purged = import_one(&sb, &inst, "b.jpg", &picture(2));
    let unreadable = import_one(&sb, &inst, "c.jpg", &photo(3));
    let library = Library::of(&inst);
    let engine = stand_in();
    let reader = library.viewer.reader().unwrap();
    let mut vectors = LibraryVectors::open(&library.viewer, library.lib.clone(), &space()).unwrap();
    vectors.refresh(&reader).unwrap();
    assert_eq!(vectors.progress(), (0, 3));
    let mut seen = Vec::new();
    loop {
        match vectors.embed(&library.viewer, &reader, &engine).unwrap() {
            Embedded::Nothing => break,
            other => seen.push(other),
        }
    }
    assert_eq!(seen.iter().filter(|e| **e == Embedded::Stored).count(), 2, "{seen:?}");
    assert!(seen.iter().any(|e| matches!(e, Embedded::Unreadable(_))), "{seen:?}");
    assert_eq!(vectors.progress(), (2, 3));
    // Once made, not made again; the photo no picture can be made of is
    // tried again by a new value.
    vectors.refresh(&reader).unwrap();
    assert!(!vectors.has_next());
    let mut again = LibraryVectors::open(&library.viewer, library.lib.clone(), &space()).unwrap();
    again.refresh(&reader).unwrap();
    assert_eq!(again.progress(), (2, 3));
    assert!(again.has_next());
    let table = vectors.table();
    assert_eq!(table.get(&library.hash(&kept)).map(|s| s.pixels), Some(1));
    drop(reader);

    let purged_hash = library.hash(&purged);
    trash::trash(&inst, "family", std::slice::from_ref(&purged), ACTOR).unwrap();
    let report = trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!(report.purged, 1);
    assert!(table.get(&purged_hash).is_none());
    assert!(table.get(&library.hash(&kept)).is_some());
    let _ = unreadable;
}

#[cfg(unix)]
#[test]
fn several_photos_can_be_out_for_their_vectors_at_once_and_none_is_given_out_twice() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids: Vec<String> = (1..=5)
        .map(|n| import_one(&sb, &inst, &format!("{n}.jpg"), &picture(n)))
        .collect();
    let library = Library::of(&inst);
    let reader = library.viewer.reader().unwrap();
    let mut vectors = LibraryVectors::open(&library.viewer, library.lib.clone(), &space()).unwrap();
    vectors.refresh(&reader).unwrap();
    let out: Vec<_> = std::iter::from_fn(|| vectors.begin()).collect();
    assert_eq!(
        out.iter().map(|c| &c.asset_id).collect::<Vec<_>>(),
        ids.iter().rev().collect::<Vec<_>>()
    );
    vectors.refresh(&reader).unwrap();
    assert!(!vectors.has_next(), "not listed again while they are out");
    assert_eq!(vectors.progress(), (0, 5), "none has its vector");
    let [a, b, c, d, e] = <[_; 5]>::try_from(out).unwrap();

    // Answered in another order than given out.
    assert!(matches!(
        vectors.open_original(&library.viewer, &reader, &c).unwrap(),
        Opened::Original(o) if o.mime == "image/jpeg"
    ));
    assert_eq!(vectors.store(&reader, &c, &[0.6, 0.8]).unwrap(), Embedded::Stored);
    assert_eq!(vectors.store(&reader, &a, &[0.6, 0.8]).unwrap(), Embedded::Stored);
    assert_eq!(vectors.progress(), (2, 5));
    // One lost with its worker is the next again; one that cannot be read is not.
    vectors.give_back(b.clone());
    vectors.pass_over(&d);
    vectors.refresh(&reader).unwrap();
    assert_eq!(vectors.begin(), Some(b.clone()));
    assert_eq!(vectors.begin(), None);
    // Turned since, as the index has it: nothing is kept.
    let turned = SearchCandidate {
        orientation: Some(6),
        ..b.clone()
    };
    assert_eq!(vectors.store(&reader, &turned, &[0.6, 0.8]).unwrap(), Embedded::Gone);
    assert!(vectors.table().get(&b.content_hash).is_none());
    drop(reader);

    // Purged while it was out: nothing is kept, and it does not come back.
    trash::trash(&inst, "family", std::slice::from_ref(&e.asset_id), ACTOR).unwrap();
    assert_eq!(trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap().purged, 1);
    let reader = library.viewer.reader().unwrap();
    assert!(matches!(
        vectors.open_original(&library.viewer, &reader, &e).unwrap(),
        Opened::Gone
    ));
    assert_eq!(vectors.store(&reader, &e, &[0.6, 0.8]).unwrap(), Embedded::Gone);
    assert!(vectors.table().get(&e.content_hash).is_none());
    vectors.give_back(e);
    assert!(!vectors.has_next());
}

#[test]
fn clearing_a_librarys_search_removes_its_vectors_under_every_model() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = import_one(&sb, &inst, "a.jpg", &photo(1));
    let library = Library::of(&inst);
    library.put(&id, 0, at(0.0));
    let other = VectorSpace::new("other-00000000", 2).unwrap();
    library.put_in(&other, &id, 0, at(0.0));
    assert_eq!((library.count_in(&space()), library.count_in(&other)), (1, 1));
    assert_eq!(library.viewer.clear_search("family").unwrap(), 2);
    assert_eq!((library.count_in(&space()), library.count_in(&other)), (0, 0));
}

/// The known photos in a library, found by their descriptions with the real
/// helper and each pack installed in `FOTELA_SEARCH_MODELS`.
#[test]
fn the_real_helper_finds_each_known_photo_by_its_description() {
    let promised = std::env::var("FOTELA_TEST_SEARCH").is_ok_and(|v| v == "works");
    let found = std::env::var_os("FOTELA_SEARCH_MODELS")
        .ok_or_else(|| "FOTELA_SEARCH_MODELS is not set".to_owned())
        .and_then(|models| {
            helper_in(
                std::env::var_os(DIR_ENV).as_deref(),
                std::env::current_exe().ok().as_deref(),
                Path::new(&models),
            )
            .ok_or_else(|| "no folder to look in".to_owned())
        })
        .and_then(|helper| {
            let packs = helper.packs().map_err(String::from)?.into_iter().filter(|p| p.installed);
            let engines: Vec<_> = packs.map(|p| helper.works(&p.id).unwrap()).collect();
            if engines.is_empty() {
                Err("no pack is installed".to_owned())
            } else {
                Ok(engines)
            }
        });
    let engines = match found {
        Ok(engines) => engines,
        Err(why) => {
            assert!(!promised, "FOTELA_TEST_SEARCH says the helper works: {why}");
            eprintln!("fotela-search: NOT TESTED ({why})");
            return;
        }
    };
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids: Vec<String> = KNOWN.iter().map(|k| import_one(&sb, &inst, k.file, k.jpeg)).collect();
    let library = Library::of(&inst);
    for engine in engines {
        let space = VectorSpace::new(engine.identity(), engine.dim() as u16).unwrap();
        let reader = library.viewer.reader().unwrap();
        let mut vectors = LibraryVectors::open(&library.viewer, library.lib.clone(), &space).unwrap();
        vectors.refresh(&reader).unwrap();
        while vectors.has_next() {
            assert_eq!(vectors.embed(&library.viewer, &reader, &engine).unwrap(), Embedded::Stored);
        }
        for (known, id) in KNOWN.iter().zip(&ids) {
            let query = engine.text(known.text).unwrap();
            let ranked = search(
                &library.viewer,
                &reader,
                &library.lib,
                (&space, &query),
                &Filters::default(),
                &Page {
                    after: None,
                    size: 10,
                    limit: 100,
                },
            )
            .unwrap();
            assert_eq!(&ranked.hits[0].0, id, "{}", known.text);
        }
    }
}
