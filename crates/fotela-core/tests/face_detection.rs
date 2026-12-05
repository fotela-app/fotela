//! Finding faces on a library's photos (the face-clustering change, decisions
//! 2 and 3): what is found is kept under `derived/` once per photo and model
//! version, a purge takes it away, and a face small in the preview is
//! described again from the original.
//!
//! The tests that run the real helper follow `FOTELA_TEST_FACES` as
//! `fotela-media`'s do: without it, a missing helper prints NOT TESTED; with
//! `included=works` or `sface=works`, it fails them.

mod common;
use common::*;
use fotela_core::faces::{LibraryFaces, Looked, PhotoFaces, kind};
use fotela_core::{Instance, Viewer, trash};
use fotela_index::FaceCandidate;
use fotela_media::faces::{DIR_ENV, FaceEngine, FaceModel, KNOWN_FACES, helper_in};
use fotela_protocol::Op;
use fotela_store::{DerivedStore, PlainStore};
use image::{Rgb, RgbImage};
use serde_json::json;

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
fn look_at_all(faces: &mut LibraryFaces, viewer: &Viewer, conn: &rusqlite::Connection, engine: &FaceEngine) -> usize {
    let mut stored = 0;
    loop {
        match faces.look(viewer, conn, engine).unwrap() {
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
    faces.refresh(&viewer, reader.conn()).unwrap();
    assert_eq!(faces.progress(), (0, 4));
    assert_eq!(look_at_all(&mut faces, &viewer, reader.conn(), &engine), 4);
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
    again.refresh(&viewer, reader.conn()).unwrap();
    assert_eq!(again.progress(), (4, 4));
    assert!(!again.has_next());

    // No decision yet: nothing to suggest, and two faces of one person make no group of three.
    let proposal = faces.proposal(reader.conn()).unwrap();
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
    let proposal = faces.proposal(reader.conn()).unwrap();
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
    faces.refresh(&viewer, reader.conn()).unwrap();
    assert_eq!(look_at_all(&mut faces, &viewer, reader.conn(), &engine), 1);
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
