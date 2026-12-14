//! The read-only viewer: what a server shows, and that showing it leaves
//! the truth files and the index exactly as they were.

use crate::common;
use common::*;
use fotela_core::{Collection, Error, Instance, ThumbSize, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg, picture_png};
use std::fs;
use std::path::Path;

/// A photo that decodes: 400 x 200 as stored, red on the left.
fn real_photo(n: u32, orientation: Option<u16>) -> Vec<u8> {
    let date = format!("2021:03:{:02} 10:00:00", 1 + n);
    photo_jpeg(
        &JpegSpec {
            date_time_original: Some(&date),
            orientation,
            payload: format!("real {n}").as_bytes(),
            ..Default::default()
        },
        400,
        200,
    )
}

/// Three photos that decode (one of them turned), four metadata-only ones
/// from 2019, a Live Photo, a long video and two pictures without a date.
fn library() -> Sandbox {
    let sb = Sandbox::new();
    sb.write("real/a.jpg", &real_photo(0, None));
    sb.write("real/b.jpg", &real_photo(1, Some(6)));
    sb.write("real/c.jpg", &real_photo(2, Some(3)));
    for n in 0..4 {
        sb.write(&format!("hollow/{n}.jpg"), &photo(n));
    }
    sb.write("IMG_7.HEIC", &photo(100));
    sb.write("IMG_7.MOV", &live_video(100));
    sb.write("clip.mov", &long_video(1));
    sb.write("shots/one.png", &picture_png(b"one", 300, 100));
    sb.write("shots/two.png", &picture_png(b"two", 300, 100));
    let report = sb.open().import("family", &sb.src()).unwrap();
    assert_eq!((report.assets, report.blobs), (11, 12), "{report:?}");
    sb
}

fn viewer(sb: &Sandbox) -> Viewer {
    Viewer::open(&sb.data(), env(500)).unwrap()
}

/// Name and content of every file below `dir`, apart from the thumbnail
/// cache and the two bookkeeping files SQLite keeps beside a database that
/// is open in WAL mode (reading through them does not change the database).
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    list(dir)
        .into_iter()
        .filter(|rel| rel != "LOCK" && !rel.starts_with("derived/") && !rel.ends_with("-wal") && !rel.ends_with("-shm"))
        .map(|rel| {
            let bytes = fs::read(dir.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

fn dimensions(jpeg: &[u8]) -> (u32, u32) {
    let thumb = fotela_media::thumbnail(
        std::io::Cursor::new(jpeg),
        "image/jpeg",
        fotela_media::Stored::default(),
        u32::MAX,
    )
    .unwrap()
    .jpeg;
    // Re-encoding at full size keeps the dimensions; read them off the
    // frame header.
    let at = thumb
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .expect("a baseline frame header");
    let be = |i: usize| u32::from(u16::from_be_bytes([thumb[at + i], thumb[at + i + 1]]));
    (be(7), be(5))
}

#[test]
fn the_timeline_lists_every_asset_once_newest_first() {
    let sb = library();
    let v = viewer(&sb);

    let libs = v.libraries().unwrap();
    assert_eq!(libs.len(), 1);
    assert_eq!((libs[0].slug.as_str(), libs[0].name.as_str()), ("family", "Family"));
    assert_eq!((libs[0].dated, libs[0].undated), (9, 2));

    for page_size in [1, 2, 3, 4, 100] {
        let mut dated = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let page = v.timeline("family", false, after.as_deref(), page_size).unwrap();
            assert!(page.items.len() <= page_size as usize);
            dated.extend(page.items);
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        let times: Vec<&str> = dated.iter().map(|i| i.captured.as_deref().unwrap()).collect();
        assert_eq!(times.len(), 9, "page size {page_size}");
        assert!(times.windows(2).all(|w| w[0] >= w[1]), "newest first: {times:?}");
        let mut ids: Vec<&str> = dated.iter().map(|i| i.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 9, "no asset twice, page size {page_size}");
    }

    let first = &v.timeline("family", false, None, 1).unwrap().items[0];
    assert_eq!(first.captured.as_deref(), Some("2021-03-03T10:00:00"));
    assert_eq!(
        (first.mime.as_str(), first.thumb, first.name.as_deref()),
        ("image/jpeg", true, Some("c.jpg"))
    );

    // The two halves of a Live Photo are one tile; a video has a duration.
    let all = v.timeline("family", false, None, 100).unwrap().items;
    assert_eq!(all.iter().filter(|i| i.name.as_deref() == Some("IMG_7.HEIC")).count(), 1);
    assert!(all.iter().all(|i| i.name.as_deref() != Some("IMG_7.MOV")));
    let clip = all.iter().find(|i| i.name.as_deref() == Some("clip.mov")).unwrap();
    assert_eq!(
        (clip.duration_ms, clip.thumb),
        (Some(60_000), fotela_core::video_decoder().is_some())
    );

    let undated = v.timeline("family", true, None, 100).unwrap();
    assert_eq!(undated.items.len(), 2);
    assert!(undated.next.is_none());
    assert!(undated.items.iter().all(|i| i.captured.is_none() && i.mime == "image/png"));
}

#[test]
fn bad_requests_are_rejected_not_answered_with_something_else() {
    let sb = library();
    let v = viewer(&sb);
    assert!(matches!(v.timeline("nope", false, None, 10), Err(Error::Rejected(_))));
    for cursor in ["", "x", "12", "12.", "abc.DEF", "12.a/b", "12.a b"] {
        assert!(
            matches!(v.timeline("family", false, Some(cursor), 10), Err(Error::Rejected(_))),
            "{cursor:?}"
        );
    }
    // A cursor past the end is simply an empty page.
    assert!(v.timeline("family", false, Some("-5.A"), 10).unwrap().items.is_empty());
    // A limit of zero still makes progress; a huge one is capped.
    assert_eq!(v.timeline("family", false, None, 0).unwrap().items.len(), 1);
    assert_eq!(v.timeline("family", false, None, u32::MAX).unwrap().items.len(), 9);
    assert_eq!(v.thumbnail("no-such-asset", ThumbSize::Tile).unwrap(), None);
    assert_eq!(v.thumbnail("../../etc/passwd", ThumbSize::Tile).unwrap(), None);
}

#[test]
fn thumbnails_come_out_upright_and_are_cached_under_derived() {
    let sb = library();
    let v = viewer(&sb);
    let items = v.timeline("family", false, None, 100).unwrap().items;
    let by_name = |name: &str| items.iter().find(|i| i.name.as_deref() == Some(name)).unwrap();

    assert!(list(&sb.data().join("derived")).is_empty());
    let plain = v.thumbnail(&by_name("a.jpg").id, ThumbSize::Tile).unwrap().unwrap();
    assert_eq!(dimensions(&plain.bytes), (256, 128));
    assert_eq!(plain.version, by_name("a.jpg").version);
    // Orientation 6 was read from the file at import and is applied here.
    let turned = v.thumbnail(&by_name("b.jpg").id, ThumbSize::Tile).unwrap().unwrap();
    assert_eq!(dimensions(&turned.bytes), (128, 256));
    let flipped = v.thumbnail(&by_name("c.jpg").id, ThumbSize::Tile).unwrap().unwrap();
    assert_eq!(dimensions(&flipped.bytes), (256, 128));
    // The preview size never enlarges.
    let preview = v.thumbnail(&by_name("a.jpg").id, ThumbSize::Preview).unwrap().unwrap();
    assert_eq!(dimensions(&preview.bytes), (400, 200));

    let cached = list(&sb.data().join("derived"));
    assert_eq!(cached.len(), 4, "{cached:?}");
    assert_eq!(cached.iter().filter(|p| p.starts_with("family/thumb256-v3-")).count(), 3);
    assert_eq!(cached.iter().filter(|p| p.starts_with("family/thumb1440-v3-o0/")).count(), 1);
    // Which way up is part of what a cached thumbnail is: if a later
    // extractor reads the orientation differently, the old one is not reused.
    assert_eq!(cached.iter().filter(|p| p.starts_with("family/thumb256-v3-o6/")).count(), 1);
    assert_ne!(
        by_name("a.jpg").version.rsplit('-').next(),
        by_name("b.jpg").version.rsplit('-').next()
    );

    // The second answer is the cached file, byte for byte ...
    assert_eq!(v.thumbnail(&by_name("b.jpg").id, ThumbSize::Tile).unwrap().unwrap(), turned);
    // ... which is proven by planting something else there.
    let planted = sb
        .data()
        .join("derived")
        .join(cached.iter().find(|p| p.contains("thumb1440")).unwrap());
    fs::write(&planted, b"from the cache").unwrap();
    assert_eq!(
        v.thumbnail(&by_name("a.jpg").id, ThumbSize::Preview).unwrap().unwrap().bytes,
        b"from the cache"
    );

    // derived/ is a cache: delete it and everything comes back the same.
    fs::remove_dir_all(sb.data().join("derived")).unwrap();
    assert_eq!(v.thumbnail(&by_name("b.jpg").id, ThumbSize::Tile).unwrap().unwrap(), turned);
    assert_eq!(
        v.thumbnail(&by_name("a.jpg").id, ThumbSize::Preview).unwrap().unwrap(),
        preview
    );
}

#[test]
fn a_thumbnail_cached_under_an_older_version_is_not_served() {
    let sb = library();
    let v = viewer(&sb);
    let items = v.timeline("family", false, None, 100).unwrap().items;
    let a = items.iter().find(|i| i.name.as_deref() == Some("a.jpg")).unwrap();
    // The version in the address is the current one ...
    let current = format!("-{}-", fotela_media::THUMB_VERSION);
    assert!(a.version.contains(&current), "{}", a.version);

    // ... and what an earlier version left in the cache is passed over.
    let fresh = v.thumbnail(&a.id, ThumbSize::Tile).unwrap().unwrap();
    let derived = sb.data().join("derived");
    let cached = list(&derived);
    assert_eq!(cached.len(), 1, "{cached:?}");
    let now = format!("-v{}-", fotela_media::THUMB_VERSION);
    assert!(cached[0].contains(&now), "{cached:?}");
    let old = derived.join(cached[0].replace(&now, "-v1-"));
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, b"made before profiles were carried").unwrap();
    fs::remove_file(derived.join(&cached[0])).unwrap();
    assert_eq!(v.thumbnail(&a.id, ThumbSize::Tile).unwrap().unwrap(), fresh);
}

#[test]
fn what_cannot_be_shown_yields_nothing_and_caches_nothing() {
    let sb = library();
    let v = viewer(&sb);
    let items = v.timeline("family", false, None, 100).unwrap().items;
    let by_name = |name: &str| items.iter().find(|i| i.name.as_deref() == Some(name)).unwrap();

    // A video with no track to decode: the type may be supported, this file
    // is not, and nothing is cached either way.
    assert_eq!(by_name("clip.mov").thumb, fotela_core::video_decoder().is_some());
    assert_eq!(v.thumbnail(&by_name("clip.mov").id, ThumbSize::Tile).unwrap(), None);
    // A JPEG that does not decode: the type is supported, this file is not.
    assert!(by_name("0.jpg").thumb);
    assert_eq!(v.thumbnail(&by_name("0.jpg").id, ThumbSize::Tile).unwrap(), None);
    assert!(list(&sb.data().join("derived")).is_empty());
}

#[test]
fn a_trashed_asset_is_not_shown() {
    let sb = library();
    let id = {
        let v = viewer(&sb);
        v.timeline("family", false, None, 1).unwrap().items[0].id.clone()
    };
    let op = fotela_protocol::Op::parse("asset.trash", &serde_json::json!({ "assets": [id] }))
        .unwrap()
        .unwrap();
    sb.open().submit("family", op, None, "user:test").unwrap();

    let v = viewer(&sb);
    assert_eq!(v.libraries().unwrap()[0].dated, 8);
    assert!(
        v.timeline("family", false, None, 100)
            .unwrap()
            .items
            .iter()
            .all(|i| i.id != id)
    );
    assert_eq!(v.thumbnail(&id, ThumbSize::Tile).unwrap(), None);
}

#[test]
fn the_trash_is_listed_in_pages_and_its_thumbnails_are_made_only_for_trashed_assets() {
    let sb = library();
    let (ids, hash) = {
        let v = viewer(&sb);
        let items = v.timeline("family", false, None, 3).unwrap().items;
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let hash = v.asset(&ids[0]).unwrap().unwrap().files[0].content_hash.clone();
        (ids, hash)
    };
    let hash = fotela_protocol::ContentHash::parse(&hash).unwrap();
    for (n, id) in ids.iter().enumerate() {
        let op = fotela_protocol::Op::parse("asset.trash", &serde_json::json!({ "assets": [id] }))
            .unwrap()
            .unwrap();
        sb.open().submit("family", op, None, &format!("user:{n}")).unwrap();
    }

    let v = viewer(&sb);
    assert_eq!(v.libraries().unwrap()[0].trashed, 3);
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = v.trash("family", after.as_deref(), 2, true).unwrap();
        for item in &page.items {
            let seconds = |t: &str| fotela_protocol::Timestamp::parse(t).unwrap().unix_seconds();
            assert_eq!(seconds(&item.kept_until) - seconds(&item.trashed_at), 30 * 86_400);
            seen.push(item.item.id.clone());
        }
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    seen.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(seen, expected);
    assert!(matches!(
        v.trash("family", Some("nonsense"), 2, true),
        Err(Error::Rejected(_))
    ));
    assert!(matches!(v.trash("nowhere", None, 2, true), Err(Error::Rejected(_))));

    let report = v.hashes("family", std::slice::from_ref(&hash)).unwrap();
    assert_eq!((report.trashed.len(), report.missing.len(), report.purged.len()), (1, 0, 0));
    assert!(
        report.found.is_empty(),
        "content in the trash is not found: {:?}",
        report.found
    );

    // Photos with a real picture are the first three only when they are the newest.
    let thumb = v.trashed_thumbnail(&ids[0], ThumbSize::Tile).unwrap();
    assert!(thumb.is_some(), "a trashed asset has a thumbnail");
    assert_eq!(v.thumbnail(&ids[0], ThumbSize::Tile).unwrap(), None);
    let kept = v.timeline("family", false, None, 100).unwrap().items[0].id.clone();
    assert_eq!(v.trashed_thumbnail(&kept, ThumbSize::Tile).unwrap(), None);
}

#[test]
fn a_viewer_beside_a_writer_sees_what_the_writer_has_just_recorded() {
    let sb = library();
    let inst = sb.open();
    let v = Viewer::beside(&inst).unwrap();
    let before = v.timeline("family", false, None, 100).unwrap();
    let id = before.items[0].id.clone();
    inst.submit(
        "family",
        fotela_protocol::Op::AssetTrash {
            assets: vec![id.clone()],
        },
        None,
        "user:test",
    )
    .unwrap();
    let after = v.timeline("family", false, None, 100).unwrap();
    assert!(after.items.iter().all(|i| i.id != id));
    assert_eq!(after.items.len(), before.items.len() - 1);
}

/// Every byte of the original of `id`.
fn original_bytes(v: &Viewer, id: &str) -> Vec<u8> {
    use std::io::Read;
    let mut got = Vec::new();
    v.original(id)
        .unwrap()
        .expect("an original")
        .reader
        .read_to_end(&mut got)
        .unwrap();
    got
}

#[test]
fn a_library_created_by_the_writer_is_read_once_the_viewer_beside_it_adds_it() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let v = Viewer::beside(&inst).unwrap();
    let writer = fotela_core::Writer::start(inst);

    // An internal library with a photo imported, and an external one scanned.
    let trips_src = sb.dir.path().join("trips-src");
    fs::create_dir_all(&trips_src).unwrap();
    fs::write(trips_src.join("beach.jpg"), real_photo(5, None)).unwrap();
    let shoebox = sb.dir.path().join("shoebox");
    fs::create_dir_all(&shoebox).unwrap();
    fs::write(shoebox.join("attic.jpg"), real_photo(6, None)).unwrap();
    let (trips, shoebox_doc) = {
        let (src, dir) = (trips_src.clone(), shoebox.clone());
        writer
            .run_mut(move |inst| {
                let trips = inst.create_library("trips", Some("Trips"))?;
                let external = inst.create_external_library(
                    "shoebox",
                    None,
                    &fotela_core::ExternalFolder::check(&dir)?,
                    &fotela_core::Resolved::default(),
                )?;
                inst.import("trips", &src)?;
                inst.scan("shoebox", fotela_core::ScanOptions::default())?;
                Ok((trips, external))
            })
            .unwrap()
    };
    // The one asset of `slug`, from its sidecar.
    let asset_in = |slug: &str| {
        let assets = sb.data().join("meta").join(slug).join("assets");
        let sidecars = common::list(&assets);
        assert_eq!(sidecars.len(), 1, "{slug}: {sidecars:?}");
        let text = fs::read_to_string(assets.join(&sidecars[0])).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["asset_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    // Not yet added: the slugs are unknown, and the bytes of what is in them cannot be read.
    for slug in ["trips", "shoebox"] {
        let refused = v.timeline(slug, false, None, 10);
        assert!(
            matches!(&refused, Err(Error::Rejected(m)) if m.contains("no library")),
            "{refused:?}"
        );
        assert!(
            v.original(&asset_in(slug)).is_err(),
            "{slug}: read through a store that does not know it"
        );
    }
    assert_eq!(v.libraries().unwrap().len(), 1);

    v.add_library(&trips);
    v.add_library(&shoebox_doc);
    v.add_library(&trips);
    let slugs: Vec<String> = v.libraries().unwrap().into_iter().map(|l| l.slug).collect();
    assert_eq!(slugs, ["family", "shoebox", "trips"], "each once, in slug order");
    for (slug, file) in [("trips", trips_src.join("beach.jpg")), ("shoebox", shoebox.join("attic.jpg"))] {
        let items = v.timeline(slug, false, None, 10).unwrap().items;
        assert_eq!(items.len(), 1, "{slug}");
        assert_eq!(items[0].id, asset_in(slug));
        assert_eq!(original_bytes(&v, &items[0].id), fs::read(&file).unwrap(), "{slug}");
        let thumb = v.thumbnail(&items[0].id, ThumbSize::Tile).unwrap().expect("a thumbnail");
        assert_eq!(dimensions(&thumb.bytes), (256, 128), "{slug}");
    }
}

#[test]
fn a_viewer_beside_a_writer_takes_no_lock_of_its_own() {
    let sb = library();
    let inst = sb.open();
    let v = Viewer::beside(&inst).unwrap();
    let err = Viewer::open(&sb.data(), env(500)).err().expect("the writer holds the lock");
    assert!(err.to_string().contains("in use"), "{err}");
    drop(inst);
    Viewer::open(&sb.data(), env(500)).unwrap();
    drop(v);
}

#[test]
fn viewing_changes_nothing_but_derived() {
    let sb = library();
    let before = snapshot(&sb.data());
    {
        let v = viewer(&sb);
        v.libraries().unwrap();
        for undated in [false, true] {
            for item in v.timeline("family", undated, None, 100).unwrap().items {
                for size in [ThumbSize::Tile, ThumbSize::Preview] {
                    v.thumbnail(&item.id, size).unwrap();
                }
            }
        }
    }
    let after = snapshot(&sb.data());
    let names = |s: &[(String, Vec<u8>)]| s.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&after), names(&before));
    for ((name, was), (_, is)) in before.iter().zip(&after) {
        assert!(was == is, "{name} changed");
    }
    // Five pictures decode, at two sizes each.
    assert_eq!(list(&sb.data().join("derived")).len(), 10);
    let report = sb
        .open_read_only()
        .verify(None, fotela_core::VerifyOptions { full: true })
        .unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
}

#[test]
fn viewers_share_the_directory_and_keep_writers_out() {
    let sb = library();
    let first = viewer(&sb);
    let second = viewer(&sb);
    assert_eq!(first.libraries().unwrap(), second.libraries().unwrap());
    match Instance::open(&sb.data(), env(600)) {
        Err(Error::Environment(message)) => assert!(message.contains("in use"), "{message}"),
        other => panic!("a writer started beside a viewer: {:?}", other.err()),
    }
    drop((first, second));
    Instance::open(&sb.data(), env(601)).unwrap();
}

#[test]
fn a_viewer_refuses_an_index_that_is_behind_the_truth() {
    let refused = |sb: &Sandbox, context: &str| match Viewer::open(&sb.data(), env(700)) {
        Err(Error::Environment(message)) => {
            assert!(message.contains("fotela repair"), "{context}: {message}");
        }
        Ok(_) => panic!("{context}: opened"),
        Err(e) => panic!("{context}: {e}"),
    };

    // No index at all.
    let sb = library();
    fs::remove_dir_all(sb.data().join("db")).unwrap();
    refused(&sb, "missing index");
    // Opening for writing is what repairs it.
    drop(sb.open());
    assert_eq!(viewer(&sb).libraries().unwrap()[0].dated, 9);

    // An index from before the last journal record.
    let sb = library();
    let old = sb.dir.path().join("old.db");
    fs::copy(sb.data().join("db/index.db"), &old).unwrap();
    let id = viewer(&sb).timeline("family", false, None, 1).unwrap().items[0].id.clone();
    let op = fotela_protocol::Op::parse("asset.trash", &serde_json::json!({ "assets": [id] }))
        .unwrap()
        .unwrap();
    sb.open().submit("family", op, None, "user:test").unwrap();
    for leftover in ["index.db-wal", "index.db-shm"] {
        let _ = fs::remove_file(sb.data().join("db").join(leftover));
    }
    fs::copy(&old, sb.data().join("db/index.db")).unwrap();
    refused(&sb, "index behind the journal");

    // An import that did not finish.
    let sb = library();
    fs::write(sb.data().join("meta/family/.importing"), b"").unwrap();
    refused(&sb, "interrupted import");
}

#[test]
fn a_heic_thumbnail_is_cached_only_if_its_decoder_can_carry_a_colour_profile() {
    let sb = Sandbox::new();
    sb.write("p3.heic", fotela_media::testkit::display_p3_heic());
    sb.write("real.jpg", &real_photo(0, None));
    sb.open().import("family", &sb.src()).unwrap();
    let v = viewer(&sb);
    let derived = sb.data().join("derived");
    let heic = v.timeline("family", true, None, 100).unwrap().items;
    assert_eq!(heic.len(), 1);
    let heic = &heic[0].id;

    // A JPEG is cached as before, whatever decoder there is.
    let jpeg = v.timeline("family", false, None, 100).unwrap().items;
    assert_eq!(jpeg.len(), 1);
    let photo = v.thumbnail(&jpeg[0].id, ThumbSize::Tile).unwrap().unwrap();
    assert!(!photo.provisional);
    assert_eq!(list(&derived).len(), 1);
    let before = list(&derived);

    match fotela_media::heif_decoder() {
        None => {
            println!("no working HEIC decoder installed: NOT TESTED");
            for size in [ThumbSize::Tile, ThumbSize::Preview] {
                assert_eq!(v.thumbnail(heic, size).unwrap(), None);
            }
            assert_eq!(list(&derived), before);
        }
        Some(d) if !d.carries_profiles() => {
            println!("tested with {}: provisional, not cached", d.describe());
            for size in [ThumbSize::Tile, ThumbSize::Preview] {
                let first = v.thumbnail(heic, size).unwrap().unwrap();
                assert!(first.provisional);
                assert_eq!(list(&derived), before, "nothing cached");
                let again = v.thumbnail(heic, size).unwrap().unwrap();
                assert!(again.provisional && again.bytes == first.bytes);
                assert_eq!(list(&derived), before, "still nothing cached");
            }
        }
        Some(d) => {
            println!("tested with {}: cached", d.describe());
            let mut made = Vec::new();
            for size in [ThumbSize::Tile, ThumbSize::Preview] {
                let first = v.thumbnail(heic, size).unwrap().unwrap();
                assert!(!first.provisional);
                made.push((size, first));
            }
            assert_eq!(list(&derived).len(), before.len() + 2, "{:?}", list(&derived));
            for (size, first) in made {
                assert_eq!(v.thumbnail(heic, size).unwrap().unwrap(), first);
            }
        }
    }
}

/// Whether the RAW helper is there; with FOTELA_TEST_RAW=works its absence is a failure.
fn raw_helper_or_not_tested() -> bool {
    let found = fotela_media::raw_helper().is_some();
    if !found {
        println!("no RAW helper found: NOT TESTED");
        assert_ne!(
            std::env::var("FOTELA_TEST_RAW").as_deref(),
            Ok("works"),
            "the RAW helper was expected to work"
        );
    }
    found
}

#[test]
fn a_dng_thumbnail_is_made_once_and_then_read_from_the_cache() {
    let sb = Sandbox::new();
    sb.write(
        "raw/turned.dng",
        &fotela_media::testkit::raw_dng(&JpegSpec {
            date_time_original: Some("2022:05:01 10:00:00"),
            orientation: Some(6),
            payload: b"turned dng",
            ..Default::default()
        }),
    );
    sb.write("real.jpg", &real_photo(0, None));
    sb.open().import("family", &sb.src()).unwrap();
    let v = viewer(&sb);
    let derived = sb.data().join("derived");
    let items = v.timeline("family", false, None, 100).unwrap().items;
    let dng = items.iter().find(|i| i.mime == "image/x-adobe-dng").unwrap();
    assert_eq!(dng.thumb, fotela_media::raw_helper().is_some());

    if !raw_helper_or_not_tested() {
        for size in [ThumbSize::Tile, ThumbSize::Preview] {
            assert_eq!(v.thumbnail(&dng.id, size).unwrap(), None);
        }
        assert!(list(&derived).is_empty());
        return;
    }

    for size in [ThumbSize::Tile, ThumbSize::Preview] {
        let first = v.thumbnail(&dng.id, size).unwrap().unwrap();
        assert!(!first.provisional);
        assert_eq!(dimensions(&first.bytes), (80, 120));
        // The second answer is the cached file, which is equal to the first.
        assert_eq!(v.thumbnail(&dng.id, size).unwrap().unwrap(), first);
    }
    assert_eq!(list(&derived).len(), 2);

    // The helper is not run again: a planted file is what is served.
    let cached = list(&derived);
    let tile = cached.iter().find(|p| p.contains("thumb256-")).unwrap();
    fs::write(derived.join(tile), b"from the cache").unwrap();
    assert_eq!(
        v.thumbnail(&dng.id, ThumbSize::Tile).unwrap().unwrap().bytes,
        b"from the cache"
    );
    println!("tested with {}", fotela_core::raw_helper().unwrap());
}

#[test]
fn making_a_dng_thumbnail_leaves_the_truth_files_byte_for_byte_alone() {
    let sb = Sandbox::new();
    sb.write(
        "raw/turned.dng",
        &fotela_media::testkit::raw_dng(&JpegSpec {
            date_time_original: Some("2022:05:01 10:00:00"),
            orientation: Some(6),
            payload: b"turned dng",
            ..Default::default()
        }),
    );
    sb.write("real.jpg", &real_photo(0, None));
    sb.open().import("family", &sb.src()).unwrap();
    let before = snapshot(&sb.data());
    {
        let v = viewer(&sb);
        for undated in [false, true] {
            for item in v.timeline("family", undated, None, 100).unwrap().items {
                for size in [ThumbSize::Tile, ThumbSize::Preview] {
                    v.thumbnail(&item.id, size).unwrap();
                }
            }
        }
    }
    let after = snapshot(&sb.data());
    let names = |s: &[(String, Vec<u8>)]| s.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&after), names(&before));
    for ((name, was), (_, is)) in before.iter().zip(&after) {
        assert!(was == is, "{name} changed");
    }
    // The DNG and the JPEG, at two sizes each; the DNG only with a helper.
    let expected = if raw_helper_or_not_tested() { 4 } else { 2 };
    assert_eq!(list(&sb.data().join("derived")).len(), expected);
    let report = sb
        .open_read_only()
        .verify(None, fotela_core::VerifyOptions { full: true })
        .unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
}

/// Whether a video decoder is there; with FOTELA_TEST_VIDEO=...=works its absence is a failure.
fn video_decoder_or_not_tested() -> bool {
    let found = fotela_core::video_decoder().is_some();
    if !found {
        println!("no working video decoder: NOT TESTED");
        assert!(
            !std::env::var("FOTELA_TEST_VIDEO").unwrap_or_default().contains("=works"),
            "a video decoder was expected to work"
        );
    }
    found
}

fn video_sandbox() -> Sandbox {
    let sb = Sandbox::new();
    sb.write("clip.mov", fotela_media::testkit::CLIP_QUARTERS_SIDEWAYS.bytes);
    sb.write("short.mp4", fotela_media::testkit::CLIP_ONE_SECOND.bytes);
    sb.write("hdr.mp4", fotela_media::testkit::CLIP_HLG.bytes);
    sb.write("real.jpg", &real_photo(0, None));
    sb.open().import("family", &sb.src()).unwrap();
    sb
}

#[test]
fn a_video_thumbnail_is_made_once_and_then_read_from_the_cache() {
    let sb = video_sandbox();
    let v = viewer(&sb);
    let derived = sb.data().join("derived");
    let items = v.timeline("family", true, None, 100).unwrap().items;
    let by_name = |name: &str| items.iter().find(|i| i.name.as_deref() == Some(name)).unwrap();
    let (clip, short, hdr) = (by_name("clip.mov"), by_name("short.mp4"), by_name("hdr.mp4"));
    for item in [clip, short, hdr] {
        assert_eq!(item.thumb, fotela_media::video_decoder().is_some(), "{:?}", item.name);
    }

    if !video_decoder_or_not_tested() {
        for item in [clip, short, hdr] {
            for size in [ThumbSize::Tile, ThumbSize::Preview] {
                assert_eq!(v.thumbnail(&item.id, size).unwrap(), None);
            }
        }
        assert!(list(&derived).is_empty());
        return;
    }

    for size in [ThumbSize::Tile, ThumbSize::Preview] {
        let first = v.thumbnail(&clip.id, size).unwrap().unwrap();
        assert!(!first.provisional);
        assert_eq!(dimensions(&first.bytes), (64, 96));
        // The second answer is the cached file, which is equal to the first.
        assert_eq!(v.thumbnail(&clip.id, size).unwrap().unwrap(), first);
    }
    for size in [ThumbSize::Tile, ThumbSize::Preview] {
        let made = v.thumbnail(&short.id, size).unwrap().unwrap();
        assert!(!made.provisional);
        assert_eq!(v.thumbnail(&hdr.id, size).unwrap(), None);
    }
    assert_eq!(list(&derived).len(), 4, "{:?}", list(&derived));

    // The decoder is not run again: planted files are what is served.
    let tiles: Vec<String> = list(&derived).into_iter().filter(|p| p.contains("thumb256-")).collect();
    assert_eq!(tiles.len(), 2, "{tiles:?}");
    for tile in &tiles {
        fs::write(derived.join(tile), b"from the cache").unwrap();
    }
    for item in [clip, short] {
        assert_eq!(
            v.thumbnail(&item.id, ThumbSize::Tile).unwrap().unwrap().bytes,
            b"from the cache"
        );
    }
    println!("tested with {}", fotela_core::video_decoder().unwrap());
}

#[test]
fn making_a_video_thumbnail_leaves_the_truth_files_byte_for_byte_alone() {
    let sb = video_sandbox();
    let before = snapshot(&sb.data());
    {
        let v = viewer(&sb);
        for undated in [false, true] {
            for item in v.timeline("family", undated, None, 100).unwrap().items {
                for size in [ThumbSize::Tile, ThumbSize::Preview] {
                    v.thumbnail(&item.id, size).unwrap();
                }
            }
        }
    }
    let after = snapshot(&sb.data());
    let names = |s: &[(String, Vec<u8>)]| s.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&after), names(&before));
    for ((name, was), (_, is)) in before.iter().zip(&after) {
        assert!(was == is, "{name} changed");
    }
    // The JPEG and the two clips that decode, at two sizes each; the HLG clip
    // is refused, and without a decoder the videos are too.
    let expected = if video_decoder_or_not_tested() { 6 } else { 2 };
    assert_eq!(list(&sb.data().join("derived")).len(), expected);
    let report = sb
        .open_read_only()
        .verify(None, fotela_core::VerifyOptions { full: true })
        .unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:#?}");
}

#[test]
fn the_original_is_read_back_byte_for_byte() {
    use std::io::Read;
    let sb = library();
    let v = viewer(&sb);
    let items = v.timeline("family", false, None, 100).unwrap().items;
    for (name, src) in [("a.jpg", "real/a.jpg"), ("clip.mov", "clip.mov")] {
        let item = items.iter().find(|i| i.name.as_deref() == Some(name)).unwrap();
        let mut o = v.original(&item.id).unwrap().unwrap();
        let mut got = Vec::new();
        o.reader.read_to_end(&mut got).unwrap();
        assert_eq!(got, fs::read(sb.src().join(src)).unwrap(), "{name}");
        assert_eq!(o.length, got.len() as u64);
        assert_eq!(o.mime, item.mime);
        assert_eq!(o.name, item.name);
        assert!(!o.content_hash.is_empty());
    }
}

#[test]
fn an_asset_in_the_trash_has_no_original() {
    let sb = library();
    let id = {
        let v = viewer(&sb);
        v.timeline("family", false, None, 1).unwrap().items[0].id.clone()
    };
    let op = fotela_protocol::Op::parse("asset.trash", &serde_json::json!({ "assets": [id] }))
        .unwrap()
        .unwrap();
    sb.open().submit("family", op, None, "user:test").unwrap();

    let v = viewer(&sb);
    assert!(v.original(&id).unwrap().is_none());
}

#[test]
fn an_unknown_asset_has_no_original() {
    let sb = library();
    let v = viewer(&sb);
    for id in ["01JNOTANASSET000000000000", "", "../meta"] {
        assert!(v.original(id).unwrap().is_none(), "{id:?}");
    }
}

#[test]
fn the_viewer_names_the_library_of_an_asset() {
    let sb = library();
    let family = sb
        .open()
        .libraries()
        .iter()
        .find(|l| l.slug.as_str() == "family")
        .unwrap()
        .library_id
        .clone();
    let v = viewer(&sb);
    let id = v.timeline("family", false, None, 1).unwrap().items[0].id.clone();
    assert_eq!(v.library_of(&id).unwrap(), Some(family));
}

#[test]
fn the_viewer_has_no_library_for_an_id_it_does_not_know() {
    let sb = library();
    let v = viewer(&sb);
    for id in ["01JNOTANASSET000000000000", "", "../meta"] {
        assert_eq!(v.library_of(id).unwrap(), None, "{id:?}");
    }
}

fn record(sb: &Sandbox, name: &str, json: serde_json::Value) {
    let op = fotela_protocol::Op::parse(name, &json).unwrap().unwrap();
    sb.open().submit("family", op, None, "user:test").unwrap();
}

/// Ids of 3 dated and the 2 undated assets, undated last.
fn some_ids(sb: &Sandbox) -> (Vec<String>, Vec<String>) {
    let v = viewer(sb);
    let dated = v.timeline("family", false, None, 100).unwrap().items;
    let undated = v.timeline("family", true, None, 100).unwrap().items;
    assert_eq!(undated.len(), 2);
    (
        dated.iter().take(3).map(|i| i.id.clone()).collect(),
        undated.iter().map(|i| i.id.clone()).collect(),
    )
}

fn all_pages(v: &Viewer, which: &Collection) -> Vec<String> {
    let mut ids = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = v.collection("family", which, after.as_deref(), 2).unwrap().unwrap();
        ids.extend(page.items.iter().map(|i| i.id.clone()));
        match page.next {
            Some(n) => after = Some(n),
            None => return ids,
        }
    }
}

#[test]
fn an_album_is_read_in_pages_with_its_undated_last_and_its_ids_agree() {
    let sb = library();
    let (dated, undated) = some_ids(&sb);
    record(
        &sb,
        "album.create",
        serde_json::json!({ "album_id": "trip", "title": "Trip" }),
    );
    let mut all = dated.clone();
    all.extend(undated.clone());
    record(&sb, "album.add", serde_json::json!({ "album_id": "trip", "assets": all }));

    let v = viewer(&sb);
    let which = Collection::Album("trip".into());
    let ids = all_pages(&v, &which);
    assert_eq!(ids.len(), 5);
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 5);
    assert_eq!(
        ids[3..].iter().collect::<std::collections::BTreeSet<_>>(),
        undated.iter().collect()
    );
    assert_eq!(v.collection_ids("family", &which).unwrap().unwrap(), ids);
}

#[test]
fn a_trashed_asset_leaves_its_album_and_comes_back_when_restored() {
    let sb = library();
    let (dated, _) = some_ids(&sb);
    record(
        &sb,
        "album.create",
        serde_json::json!({ "album_id": "trip", "title": "Trip" }),
    );
    record(&sb, "album.add", serde_json::json!({ "album_id": "trip", "assets": dated }));
    let which = Collection::Album("trip".into());

    record(&sb, "asset.trash", serde_json::json!({ "assets": [dated[0]] }));
    let v = viewer(&sb);
    let ids = v.collection_ids("family", &which).unwrap().unwrap();
    assert_eq!(ids.len(), 2);
    assert!(!ids.contains(&dated[0]));
    drop(v);

    record(&sb, "asset.restore", serde_json::json!({ "assets": [dated[0]] }));
    let v = viewer(&sb);
    let ids = v.collection_ids("family", &which).unwrap().unwrap();
    assert_eq!(ids.len(), 3);
    assert!(ids.contains(&dated[0]));
}

#[test]
fn an_album_the_library_does_not_have_is_none() {
    let sb = library();
    let v = viewer(&sb);
    for id in ["nope", "../x"] {
        let which = Collection::Album(id.into());
        assert_eq!(v.collection("family", &which, None, 10).unwrap(), None);
        assert_eq!(v.collection_ids("family", &which).unwrap(), None);
    }
}

#[test]
fn favourites_are_read_and_marked() {
    let sb = library();
    let (dated, _) = some_ids(&sb);
    let favs = vec![dated[0].clone(), dated[1].clone()];
    record(&sb, "favorite.set", serde_json::json!({ "assets": favs, "value": true }));

    let v = viewer(&sb);
    let page = v.collection("family", &Collection::Favorite, None, 100).unwrap().unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(page.items.iter().all(|i| i.favorite && favs.contains(&i.id)));
    let timeline = v.timeline("family", false, None, 100).unwrap().items;
    for i in &timeline {
        assert_eq!(i.favorite, favs.contains(&i.id));
        let json = serde_json::to_value(i).unwrap();
        assert_eq!(json.get("favorite").is_some(), i.favorite);
    }
}

#[test]
fn albums_are_listed_with_count_and_cover_and_tags_with_counts() {
    let sb = library();
    let (dated, _) = some_ids(&sb);
    record(
        &sb,
        "album.create",
        serde_json::json!({ "album_id": "full", "title": "Full" }),
    );
    record(
        &sb,
        "album.create",
        serde_json::json!({ "album_id": "empty", "title": "Empty" }),
    );
    record(
        &sb,
        "album.add",
        serde_json::json!({ "album_id": "full", "assets": [dated[0]] }),
    );
    record(
        &sb,
        "tag.add",
        serde_json::json!({ "assets": [dated[0], dated[1]], "tag": "Beach" }),
    );

    let v = viewer(&sb);
    let albums = v.albums("family").unwrap();
    assert_eq!(albums.len(), 2);
    assert_eq!(albums[0].album_id, "empty");
    assert_eq!(albums[0].count, 0);
    assert!(albums[0].cover.is_none());
    assert_eq!(albums[1].album_id, "full");
    assert_eq!(albums[1].count, 1);
    assert_eq!(albums[1].cover.as_ref().unwrap().id, dated[0]);

    let tags = v.tags("family").unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!((tags[0].name.as_str(), tags[0].count), ("Beach", 2));
    let page = v
        .collection("family", &Collection::Tag("beach".into()), None, 10)
        .unwrap()
        .unwrap();
    assert_eq!(page.items.len(), 2);
}

#[test]
fn a_bad_collection_cursor_is_rejected() {
    let sb = library();
    let v = viewer(&sb);
    for bad in ["x", "d.2020.A", "u.notanumber.A"] {
        let err = v.collection("family", &Collection::Favorite, Some(bad), 10).unwrap_err();
        assert!(matches!(err, Error::Rejected(_)), "{bad}: {err:?}");
    }
}

const ANNA: &str = "01J00000000000000000000001";
const BEN: &str = "01J00000000000000000000002";

/// An album "trip" of the three dated assets and the two undated, shown to `ANNA` (switch on).
fn shown_trip(sb: &Sandbox, on: bool) -> Vec<String> {
    let (dated, undated) = some_ids(sb);
    let mut all = dated;
    all.extend(undated);
    record(sb, "album.create", serde_json::json!({ "album_id": "trip", "title": "Trip" }));
    record(sb, "album.add", serde_json::json!({ "album_id": "trip", "assets": all }));
    record(
        sb,
        "album.grant",
        serde_json::json!({ "album_id": "trip", "account_id": ANNA, "level": "reader" }),
    );
    if on {
        record(sb, "album.share", serde_json::json!({ "album_id": "trip", "shared": true }));
    }
    all
}

#[test]
fn an_album_is_shown_only_while_its_switch_is_on() {
    let sb = library();
    shown_trip(&sb, false);
    {
        let v = viewer(&sb);
        assert!(!v.is_shown(ANNA, fotela_core::Shown::Album("trip")).unwrap());
        assert!(v.shown_albums(ANNA).unwrap().is_empty());
    }
    record(&sb, "album.share", serde_json::json!({ "album_id": "trip", "shared": true }));
    let v = viewer(&sb);
    assert!(v.is_shown(ANNA, fotela_core::Shown::Album("trip")).unwrap());
    let shown = v.shown_albums(ANNA).unwrap();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].shared);
    assert_eq!(shown[0].people, vec![ANNA.to_string()]);
}

#[test]
fn an_album_is_not_shown_to_an_account_that_is_not_named() {
    let sb = library();
    shown_trip(&sb, true);
    let v = viewer(&sb);
    assert!(!v.is_shown(BEN, fotela_core::Shown::Album("trip")).unwrap());
    assert!(v.shown_albums(BEN).unwrap().is_empty());
    assert!(!v.is_shown(BEN, fotela_core::Shown::Asset("nothing")).unwrap());
}

#[test]
fn an_asset_in_the_trash_is_not_shown_to_the_account() {
    let sb = library();
    let all = shown_trip(&sb, true);
    {
        let v = viewer(&sb);
        assert!(v.is_shown(ANNA, fotela_core::Shown::Asset(&all[0])).unwrap());
        assert!(!v.is_shown(BEN, fotela_core::Shown::Asset(&all[0])).unwrap());
    }
    record(&sb, "asset.trash", serde_json::json!({ "assets": [all[0]] }));
    let v = viewer(&sb);
    assert!(!v.is_shown(ANNA, fotela_core::Shown::Asset(&all[0])).unwrap());
    assert!(v.asset_as_shown(&all[0], ANNA).unwrap().is_none());
}

#[test]
fn an_asset_as_shown_lists_only_shown_albums_and_no_tags_favourite_or_rating() {
    let sb = library();
    let all = shown_trip(&sb, true);
    record(
        &sb,
        "album.create",
        serde_json::json!({ "album_id": "private", "title": "Private" }),
    );
    record(
        &sb,
        "album.add",
        serde_json::json!({ "album_id": "private", "assets": [all[0]] }),
    );
    record(&sb, "favorite.set", serde_json::json!({ "assets": [all[0]], "value": true }));
    record(&sb, "tag.add", serde_json::json!({ "assets": [all[0]], "tag": "secret" }));
    record(
        &sb,
        "field.set",
        serde_json::json!({ "asset": all[0], "name": "rating", "value": 5 }),
    );
    let v = viewer(&sb);
    let full = v.asset(&all[0]).unwrap().unwrap();
    assert_eq!(full.albums.len(), 2);
    assert_eq!(full.rating, Some(5));
    let seen = v.asset_as_shown(&all[0], ANNA).unwrap().unwrap();
    assert_eq!(seen.albums, vec!["trip".to_string()]);
    assert!(seen.tags.is_empty());
    assert!(!seen.favorite);
    assert_eq!(seen.rating, None, "a rating is the library's, as a favourite is");
    assert!(v.asset_as_shown(&all[0], BEN).unwrap().is_none());
}

#[test]
fn an_album_page_equals_the_collection_page_over_two_pages() {
    let sb = library();
    shown_trip(&sb, true);
    let v = viewer(&sb);
    let which = Collection::Album("trip".into());
    let mut after: Option<String> = None;
    let mut pages = 0;
    loop {
        let a = v.album_page("trip", after.as_deref(), 2).unwrap().unwrap();
        let c = v.collection("family", &which, after.as_deref(), 2).unwrap().unwrap();
        assert_eq!(a, c);
        pages += 1;
        match a.next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    assert!(pages >= 2);
    assert_eq!(
        v.album_library("trip").unwrap().unwrap().to_string(),
        v.library_of(&v.album_page("trip", None, 1).unwrap().unwrap().items[0].id)
            .unwrap()
            .unwrap()
            .to_string()
    );
}

#[test]
fn an_unknown_album_is_none_everywhere() {
    let sb = library();
    let v = viewer(&sb);
    assert!(v.album_by_id("nope").unwrap().is_none());
    assert!(v.album_library("nope").unwrap().is_none());
    assert!(v.album_page("nope", None, 5).unwrap().is_none());
    assert!(v.shown_albums(ANNA).unwrap().is_empty());
}

#[test]
fn a_dng_copy_is_a_full_size_upright_jpeg_and_nothing_is_stored() {
    let sb = Sandbox::new();
    sb.write(
        "raw/turned.dng",
        &fotela_media::testkit::raw_dng(&JpegSpec {
            date_time_original: Some("2022:05:01 10:00:00"),
            orientation: Some(6),
            payload: b"turned dng",
            ..Default::default()
        }),
    );
    sb.write("real.jpg", &real_photo(0, None));
    sb.open().import("family", &sb.src()).unwrap();
    let v = viewer(&sb);
    let derived = sb.data().join("derived");
    let items = v.timeline("family", false, None, 100).unwrap().items;
    let dng = items.iter().find(|i| i.mime == "image/x-adobe-dng").unwrap();
    assert_eq!(v.asset(&dng.id).unwrap().unwrap().copy, fotela_media::raw_helper().is_some());

    if !raw_helper_or_not_tested() {
        assert_eq!(v.jpeg_copy(&dng.id).unwrap(), None);
        assert!(list(&derived).is_empty());
        return;
    }
    let (bytes, name) = v.jpeg_copy(&dng.id).unwrap().unwrap();
    assert_eq!(name, "turned.jpg");
    // The developed picture is 120 by 80 as stored; orientation 6 turns it.
    assert_eq!(dimensions(&bytes), (80, 120));
    assert!(list(&derived).is_empty(), "{:?}", list(&derived));
}

#[test]
fn a_jpeg_or_a_video_has_no_copy() {
    let sb = library();
    sb.open().import("family", &sb.src()).unwrap();
    let v = viewer(&sb);
    let items = v.timeline("family", false, None, 100).unwrap().items;
    for item in items
        .iter()
        .filter(|i| i.mime == "image/jpeg" || i.mime.starts_with("video/"))
    {
        assert!(!v.asset(&item.id).unwrap().unwrap().copy, "{}", item.mime);
        assert_eq!(v.jpeg_copy(&item.id).unwrap(), None, "{}", item.mime);
    }
    assert_eq!(v.jpeg_copy("no-such-asset").unwrap(), None);
    assert!(sb.data().join("derived").read_dir().map_or(true, |mut d| d.next().is_none()));
}

#[test]
fn cache_bytes_are_the_files_of_the_index_and_of_derived_as_they_are_on_disk() {
    let sb = library();
    let v = viewer(&sb);
    let size = |rel: &str| fs::metadata(sb.data().join(rel)).map_or(0, |m| m.len());
    let on_disk = |folder: &str| -> u64 {
        list(&sb.data().join(folder))
            .iter()
            .map(|rel| size(&format!("{folder}/{rel}")))
            .sum()
    };
    let index = ["db/index.db", "db/index.db-wal", "db/index.db-shm"]
        .map(size)
        .iter()
        .sum::<u64>();
    assert!(size("db/index.db") > 0);
    assert_eq!(
        v.cache_bytes(),
        fotela_core::CacheBytes { index, derived: 0 },
        "nothing made yet"
    );

    let items = v.timeline("family", false, None, 100).unwrap().items;
    for item in &items[..3] {
        v.thumbnail(&item.id, ThumbSize::Tile).unwrap();
    }
    let made = v.cache_bytes();
    assert!(made.derived > 0);
    assert_eq!(made.derived, on_disk("derived"));
}
