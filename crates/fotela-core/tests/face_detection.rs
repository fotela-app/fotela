//! Finding faces on a library's photos (the face-clustering change, decisions
//! 2 and 3): what is found is kept under `derived/` once per photo and model
//! version, a purge takes it away, and a face small in the preview is
//! described again from the original.
//!
//! The tests that run the real helper follow `FOTELA_TEST_FACES` as
//! `fotela-media`'s do: without it, a missing helper prints NOT TESTED; with
//! `included=works` or `sface=works`, it fails them.

use crate::common;
use common::*;
use fotela_core::faces::{LibraryFaces, Looked, Params, PhotoFaces, face_jpeg, kind};
use fotela_core::photo::Opened;
use fotela_core::{IndexReader, Instance, ThumbSize, Viewer, trash};
use fotela_index::FaceCandidate;
use fotela_media::faces::{DIR_ENV, FaceEngine, FaceModel, KNOWN_FACES, helper_in};
use fotela_media::testkit::{JpegSpec, picture_jpeg};
use fotela_protocol::Op;
use fotela_store::{DerivedStore, PlainStore};
use image::imageops;
use image::{Rgb, RgbImage};
use serde_json::json;
use std::io::Cursor;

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

fn op(name: &str, args: serde_json::Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

/// The engine of this machine's helper, or `None` (NOT TESTED) when there
/// is none and the environment did not say there would be.
fn engine() -> Option<FaceEngine> {
    let said = std::env::var("FOTELA_TEST_FACES").unwrap_or_default();
    let promised = said.split(',').any(|pair| matches!(pair, "included=works" | "sface=works"));
    let found = helper_in(std::env::var_os(DIR_ENV).as_deref(), std::env::current_exe().ok().as_deref())
        .ok_or_else(|| "no folder to look in".to_owned())
        .and_then(|helper| helper.works());
    match found {
        Ok(engine) => Some(engine),
        Err(why) => {
            assert!(!promised, "FOTELA_TEST_FACES says SFace works: {why}");
            eprintln!("fotela-faces: NOT TESTED ({why})");
            None
        }
    }
}

/// Looks at every photo, and says how many were stored.
fn look_at_all(faces: &mut LibraryFaces, viewer: &Viewer, reader: &IndexReader, engine: &FaceEngine) -> usize {
    let mut stored = 0;
    loop {
        match faces.look(viewer, reader, engine).unwrap() {
            Looked::Stored(_) => stored += 1,
            Looked::Nothing => return stored,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_purge_removes_the_faces_found_on_a_photo() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let id = import_one(&sb, &inst, "a.jpg", &photo(1));
    let lib = inst.libraries()[0].library_id.clone();
    let candidate: FaceCandidate = {
        let viewer = Viewer::beside(&inst).unwrap();
        let reader = viewer.reader().unwrap();
        fotela_index::face_candidates(reader.conn(), &lib).unwrap().pop().unwrap()
    };
    assert_eq!(candidate.asset_id, id);
    let store = PlainStore::open(sb.data()).unwrap();
    let none = PhotoFaces {
        orientation: 0,
        faces: Vec::new(),
    };
    for version in ["sface-00000000", "edgeface-00000000"] {
        store
            .put_derived(&lib, &kind(version), &candidate.content_hash, &none.encode())
            .unwrap();
    }
    trash::trash(&inst, "family", std::slice::from_ref(&id), ACTOR).unwrap();
    let report = trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!(report.purged, 1);
    for version in ["sface-00000000", "edgeface-00000000"] {
        let left = store.get_derived(&lib, &kind(version), &candidate.content_hash).unwrap();
        assert_eq!(left, None, "{version}");
    }
}

#[test]
fn several_photos_can_be_out_for_their_faces_at_once_and_none_is_given_out_twice() {
    let sb = Sandbox::new();
    let inst = sb.open();
    for n in 1..=5 {
        import_one(&sb, &inst, &format!("{n}.jpg"), &photo(n));
    }
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let version = "sface-00000000";
    let mut faces = LibraryFaces::new(lib.clone(), FaceModel::SFace, version);
    faces.refresh(&viewer, &reader).unwrap();
    let out: Vec<FaceCandidate> = std::iter::from_fn(|| faces.begin()).collect();
    faces.refresh(&viewer, &reader).unwrap();
    assert!(!faces.has_next(), "not listed again while they are out");
    assert_eq!(faces.progress(), (0, 5), "none has been looked at");
    let [a, b, c, d, e] = <[_; 5]>::try_from(out).unwrap();

    // Answered in another order than given out.
    assert!(matches!(faces.open(&viewer, &reader, &c).unwrap(), Opened::Original(o) if o.mime == "image/jpeg"));
    assert_eq!(faces.store(&viewer, &reader, &c, Vec::new()).unwrap(), Looked::Stored(0));
    assert_eq!(faces.store(&viewer, &reader, &a, Vec::new()).unwrap(), Looked::Stored(0));
    assert_eq!(faces.progress(), (2, 5));
    // One lost with its worker is the next again; one that cannot be read is not.
    faces.give_back(b.clone());
    faces.pass_over(&d);
    assert_eq!(faces.progress(), (3, 5));
    faces.refresh(&viewer, &reader).unwrap();
    assert_eq!(faces.begin(), Some(b.clone()));
    assert_eq!(faces.begin(), None);
    // Its date is another since, which says nothing of its faces: it is still the one that is out.
    let time = json!({"asset": b.asset_id, "name": "captured", "value": {"local": "2001-02-03T04:05:06", "offset_min": 0}});
    inst.submit("family", op("field.set", time), None, ACTOR).unwrap();
    let edited = viewer.reader().unwrap();
    assert!(faces.refresh(&viewer, &edited).unwrap(), "the list has the new date");
    assert!(!faces.has_next());
    // Turned since, as the index has it: nothing is kept.
    let turned = FaceCandidate {
        orientation: Some(6),
        ..b.clone()
    };
    assert_eq!(faces.store(&viewer, &reader, &turned, Vec::new()).unwrap(), Looked::Gone);
    let store = PlainStore::open(sb.data()).unwrap();
    let kept = |c: &FaceCandidate| store.get_derived(&lib, &kind(version), &c.content_hash).unwrap();
    assert!(kept(&b).is_none() && kept(&a).is_some());
    drop(reader);

    // Purged while it was out: nothing is kept, and it does not come back.
    trash::trash(&inst, "family", std::slice::from_ref(&e.asset_id), ACTOR).unwrap();
    assert_eq!(trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap().purged, 1);
    let reader = viewer.reader().unwrap();
    assert!(matches!(faces.open(&viewer, &reader, &e).unwrap(), Opened::Gone));
    assert_eq!(faces.store(&viewer, &reader, &e, Vec::new()).unwrap(), Looked::Gone);
    assert!(kept(&e).is_none());
    faces.refresh(&viewer, &reader).unwrap();
    faces.give_back(e);
    assert!(!faces.has_next());
}

#[test]
fn the_known_photographs_are_looked_at_once_and_one_assignment_suggests_the_same_person() {
    let Some(engine) = engine() else { return };
    let version = engine.version(FaceModel::SFace).unwrap().to_owned();
    let sb = Sandbox::new();
    let inst = sb.open();
    let ids: Vec<String> = KNOWN_FACES.iter().map(|k| import_one(&sb, &inst, k.file, k.jpeg)).collect();
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();

    let mut faces = LibraryFaces::new(lib.clone(), FaceModel::SFace, &version);
    faces.refresh(&viewer, &reader).unwrap();
    assert_eq!(faces.progress(), (0, 4));
    assert_eq!(look_at_all(&mut faces, &viewer, &reader, &engine), 4);
    assert_eq!(faces.progress(), (4, 4));
    for (known, id) in KNOWN_FACES.iter().zip(&ids) {
        let found = faces.faces_of(id).unwrap();
        assert_eq!(found.faces.len(), known.faces.len(), "{}", known.file);
        let picture = image::load_from_memory(known.jpeg).unwrap();
        for (who, [x, y, w, h]) in known.faces {
            let unit = |v: f32, side: u32| (v / side as f32 * 10_000.0).round() as i32;
            let want = [
                unit(*x, picture.width()),
                unit(*y, picture.height()),
                unit(*w, picture.width()),
                unit(*h, picture.height()),
            ];
            let near = found.faces.iter().any(|f| {
                let got = <[u16; 4]>::from(f.face_box).map(i32::from);
                got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 60)
            });
            assert!(near, "{who} in {}: {want:?} among {:?}", known.file, found.faces);
        }
    }

    // Kept: another value reads every photo back without looking again.
    let mut again = LibraryFaces::new(lib.clone(), FaceModel::SFace, &version);
    again.refresh(&viewer, &reader).unwrap();
    assert_eq!(again.progress(), (4, 4));
    assert!(!again.has_next());

    // Each of their faces is clear enough to ask about, measured in the photograph itself.
    let p = Params::for_model("sface").unwrap();
    for d in faces.detected() {
        let (side, share) = (d.short_side_px, d.share.unwrap_or(f32::NAN));
        eprintln!("{version}: a face {side} pixels across, {share:.3} of its photograph's shorter side");
        assert_eq!(p.unclear(&d), None, "{side} pixels, {share}");
    }

    // No decision yet: nothing to suggest, and two faces of one person make no group of three.
    let proposal = faces.proposal(&reader.face_decisions(&lib).unwrap());
    assert!(proposal.suggestions.is_empty() && proposal.groups.is_empty(), "{proposal:?}");

    // Sunita Williams in 2004 is named; her 2018 photograph is suggested.
    let first = faces.faces_of(&ids[0]).unwrap().faces[0].face_box;
    let person = "01JSUNITA0000000000000000";
    inst.submit(
        "family",
        op("person.create", json!({"person_id": person, "name": "Sunita"})),
        None,
        ACTOR,
    )
    .unwrap();
    let assign = json!({"person_id": person, "faces": [{"asset": ids[0], "box": first}]});
    inst.submit("family", op("face.assign", assign), None, ACTOR).unwrap();
    let proposal = faces.proposal(&reader.face_decisions(&lib).unwrap());
    assert_eq!(proposal.suggestions.len(), 1, "{proposal:?}");
    let suggestion = &proposal.suggestions[0];
    assert_eq!(suggestion.person_id, person);
    let suggested: Vec<&str> = suggestion.faces.iter().map(|s| s.face.asset.as_str()).collect();
    assert_eq!(suggested, [ids[1].as_str()]);
    eprintln!("{version}: suggested at {:.3}", suggestion.best());
    assert!(proposal.unmatched.decisions.is_empty());
}

#[test]
fn a_face_small_in_the_preview_is_described_again_from_the_original() {
    let Some(engine) = engine() else { return };
    let version = engine.version(FaceModel::SFace).unwrap().to_owned();
    // Sunita Williams in 2004 on a wide grey canvas: her face, 85 pixels
    // across in the photograph, is about 51 in the 1440-pixel preview.
    let known = &KNOWN_FACES[0];
    let alone = image::load_from_memory(known.jpeg).unwrap().into_rgb8();
    let mut canvas = RgbImage::from_pixel(2400, 1800, Rgb([128, 128, 128]));
    image::imageops::replace(&mut canvas, &alone, 900, 500);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92)
        .encode_image(&canvas)
        .unwrap();

    let sb = Sandbox::new();
    let inst = sb.open();
    let id = import_one(&sb, &inst, "canvas.jpg", &jpeg);
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let mut faces = LibraryFaces::new(lib, FaceModel::SFace, &version);
    faces.refresh(&viewer, &reader).unwrap();
    assert_eq!(look_at_all(&mut faces, &viewer, &reader, &engine), 1);
    let found = faces.faces_of(&id).unwrap();
    assert_eq!(found.faces.len(), 1, "{found:?}");
    let face = &found.faces[0];

    // The preview alone, as the detector saw it.
    let preview = image::imageops::thumbnail(&canvas, 1440, 1080);
    let small = &engine.detect(&preview, FaceModel::SFace).unwrap().faces[0];
    let seen = small.bbox[2].min(small.bbox[3]);
    assert!(seen < 112.0, "{seen}");
    // At the original's scale, 2400 / 1440 of the preview's.
    assert!(
        face.short_side_px as f32 > seen * 1.5,
        "described at the original's scale: {} for {seen} in the preview",
        face.short_side_px
    );

    // The vector is close to that of the photograph on its own, closer than
    // the one the preview alone gives (0.986 against 0.925 with SFace on
    // 2026-12-05; at the preview's landmarks, scaled up, it was 0.937).
    let reference = &engine.detect(&alone, FaceModel::SFace).unwrap().faces[0].vector;
    let cosine = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    let again = cosine(&face.vector, reference);
    let from_preview = cosine(&small.vector, reference);
    eprintln!(
        "{version}: {seen:.0} pixels in the preview, {} described again; cosine to the photograph alone {again:.3} \
         described again, {from_preview:.3} from the preview",
        face.short_side_px
    );
    assert!(again > 0.95 && again > from_preview + 0.02, "{again} {from_preview}");
}

/// The pixels a camera stores for a picture that EXIF `orientation` turns
/// back upright.
fn stored_as(upright: &RgbImage, orientation: u16) -> RgbImage {
    match orientation {
        1 => upright.clone(),
        3 => imageops::rotate180(upright),
        6 => imageops::rotate270(upright),
        8 => imageops::rotate90(upright),
        _ => unreachable!("{orientation}"),
    }
}

/// The mean absolute difference of two pictures of one size, 0 to 255.
fn difference(a: &RgbImage, b: &RgbImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.as_raw().len() as f64
}

#[test]
fn a_photo_stored_turned_gives_the_faces_of_the_photo_as_shown() {
    let Some(engine) = engine() else { return };
    let version = engine.version(FaceModel::SFace).unwrap().to_owned();
    // The Apollo 11 crew, wider than tall with three faces off the middle;
    // and Sunita Williams near the bottom left corner of a large canvas,
    // small in the preview, so that she is looked at again in a cut of the
    // original that runs past its edges.
    let crew = image::load_from_memory(KNOWN_FACES[3].jpeg).unwrap().into_rgb8();
    let alone = image::load_from_memory(KNOWN_FACES[0].jpeg).unwrap().into_rgb8();
    let mut corner = RgbImage::from_pixel(2400, 1800, Rgb([128, 128, 128]));
    imageops::replace(&mut corner, &alone, -116, 1441);

    let sb = Sandbox::new();
    let inst = sb.open();
    let mut ids = Vec::new();
    for (name, shown) in [("crew", &crew), ("corner", &corner)] {
        for orientation in [1, 3, 6, 8] {
            let spec = JpegSpec {
                orientation: Some(orientation),
                ..Default::default()
            };
            // At quality 100 the pixels shown differ from the upright copy's
            // by rounding alone. At 95 the noise of the turned file did on its
            // own what a fault would: Aldrin's 51-pixel face came out at a
            // cosine of 0.963, the same with the detector run on the decoded
            // pixels directly (2026-12-05).
            let jpeg = picture_jpeg(&spec, &stored_as(shown, orientation), 100);
            // The file shows the picture upright, as a phone's does.
            let stored = fotela_media::Stored {
                orientation: Some(u32::from(orientation)),
                ..Default::default()
            };
            let seen = fotela_media::upright(Cursor::new(&jpeg), "image/jpeg", stored, u32::MAX).unwrap();
            assert!(difference(&seen, shown) < 3.0, "{name} turned by {orientation}");
            ids.push((
                name,
                orientation,
                import_one(&sb, &inst, &format!("{name}-{orientation}.jpg"), &jpeg),
            ));
        }
    }
    let lib = inst.libraries()[0].library_id.clone();
    let viewer = Viewer::beside(&inst).unwrap();
    let reader = viewer.reader().unwrap();
    let mut faces = LibraryFaces::new(lib, FaceModel::SFace, &version);
    faces.refresh(&viewer, &reader).unwrap();
    assert_eq!(look_at_all(&mut faces, &viewer, &reader, &engine), 8);

    // A face cut out as `/t/{asset}/face` cuts it, from the preview.
    let crop = |id: &str, face_box| {
        let preview = viewer.thumbnail(id, ThumbSize::Preview).unwrap().unwrap().bytes;
        let jpeg = face_jpeg(&preview, face_box, 160).unwrap();
        image::load_from_memory(&jpeg).unwrap().into_rgb8()
    };
    let cosine = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    for name in ["crew", "corner"] {
        let id_of = |orientation| &ids.iter().find(|(n, o, _)| *n == name && *o == orientation).unwrap().2;
        let upright = faces.faces_of(id_of(1)).unwrap();
        assert_eq!(upright.faces.len(), if name == "crew" { 3 } else { 1 }, "{name}: {upright:?}");
        for orientation in [3, 6, 8] {
            let turned = faces.faces_of(id_of(orientation)).unwrap();
            assert_eq!(turned.faces.len(), upright.faces.len(), "{name} turned by {orientation}");
            for want in &upright.faces {
                let at = <[u16; 4]>::from(want.face_box).map(i32::from);
                let distance = |f: &&fotela_core::faces::Found| {
                    let got = <[u16; 4]>::from(f.face_box).map(i32::from);
                    got.iter().zip(at).map(|(g, w)| (g - w).abs()).max().unwrap()
                };
                let got = turned.faces.iter().min_by_key(distance).unwrap();
                let off = distance(&got);
                let alike = cosine(&got.vector, &want.vector);
                let upright_crop = crop(id_of(1), want.face_box);
                let turned_crop = crop(id_of(orientation), got.face_box);
                // Compared at 16 x 16: boxes a tenth of a pixel apart can start
                // the cut a pixel lower, which the photograph's grain makes
                // look large at full size.
                let coarse = |p: &RgbImage| imageops::resize(p, 16, 16, imageops::FilterType::Triangle);
                let apart = difference(&coarse(&turned_crop), &coarse(&upright_crop));
                // What a face cut out of a picture turned the wrong way would be.
                let sideways = difference(&coarse(&imageops::rotate90(&upright_crop)), &coarse(&upright_crop));
                eprintln!(
                    "{name} turned by {orientation}: box off by {off}/10000, cosine {alike:.4}, crop {apart:.1} apart \
                     ({sideways:.1} turned), {} pixels described ({} upright)",
                    got.short_side_px, want.short_side_px
                );
                assert!(
                    off <= 20,
                    "{name} turned by {orientation}: {:?} for {:?}",
                    got.face_box,
                    want.face_box
                );
                assert!(alike >= 0.99, "{name} turned by {orientation}: cosine {alike}");
                assert!(
                    apart < 8.0 && apart * 4.0 < sideways,
                    "{name} turned by {orientation}: {apart} ({sideways})"
                );
                if name == "corner" {
                    // Described from the original: about 1.67 times what the
                    // 1440-pixel preview shows of it.
                    let [_, _, w, h] = <[u16; 4]>::from(got.face_box).map(f64::from);
                    let in_preview = (w * 1440.0).min(h * 1080.0) / 10_000.0;
                    assert!(
                        f64::from(got.short_side_px) > 1.5 * in_preview,
                        "{orientation}: {} for {in_preview:.0}",
                        got.short_side_px
                    );
                }
            }
        }
    }
}
