//! `fotela reextract`: older sidecars get the current extractor's facts,
//! and nothing else about them or the library changes.

use crate::common;
use common::*;
use fotela_core::VerifyOptions;
use fotela_media::testkit::{CLIP_ONE_SECOND, CLIP_QUARTERS_SIDEWAYS, JpegSpec, MovSpec, mov, photo_jpeg, picture_png};
use fotela_protocol::{EXTRACTOR_VERSION, Exposure, LocalDateTime, Op, SidecarFile};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

const ACTOR: &str = "user:test";

fn assets_dir(sb: &Sandbox) -> std::path::PathBuf {
    sb.data().join("meta/family/assets")
}

fn read_all(sb: &Sandbox) -> BTreeMap<String, Vec<u8>> {
    sb.sidecars()
        .into_iter()
        .map(|rel| {
            let bytes = fs::read(assets_dir(sb).join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

/// Turn every sidecar into what extractor 1 wrote: no picture size where the
/// size came from the header, and `extractor: 1`. `change` may alter each
/// one further. The index is then rebuilt from them, as it would have been.
fn as_if_extractor_1(sb: &Sandbox, mut change: impl FnMut(&mut fotela_protocol::Sidecar)) {
    for rel in sb.sidecars() {
        let path = assets_dir(sb).join(&rel);
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&fs::read(&path).unwrap()).unwrap() else {
            continue;
        };
        s.extractor = 1;
        s.exif.width = None;
        s.exif.height = None;
        change(&mut s);
        fs::write(&path, s.to_bytes()).unwrap();
    }
    sb.open().rebuild_index().unwrap();
}

/// Two dated photos of different sizes and an undated PNG.
fn small_library(sb: &Sandbox) {
    let dated = |date| JpegSpec {
        date_time_original: Some(date),
        offset_time_original: Some("+08:00"),
        orientation: Some(6),
        ..Default::default()
    };
    sb.write("a.jpg", &photo_jpeg(&dated("2019:06:12 08:31:00"), 64, 48));
    sb.write("b.jpg", &photo_jpeg(&dated("2019:06:13 08:31:00"), 40, 30));
    sb.write("c.png", &picture_png(b"c", 20, 10));
    sb.open().import("family", &sb.src()).unwrap();
}

fn sizes(sb: &Sandbox) -> Vec<(Option<u32>, Option<u32>, u32)> {
    let mut out: Vec<_> = read_all(sb)
        .values()
        .map(|b| match SidecarFile::parse(b).unwrap() {
            SidecarFile::Asset(s) => (s.exif.width, s.exif.height, s.extractor),
            SidecarFile::Stub(_) => panic!("no stubs here"),
        })
        .collect();
    out.sort();
    out
}

#[test]
fn a_new_import_records_the_header_size_and_the_current_extractor() {
    let sb = Sandbox::new();
    small_library(&sb);
    assert_eq!(EXTRACTOR_VERSION, 5);
    assert_eq!(
        sizes(&sb),
        vec![(Some(20), Some(10), 5), (Some(40), Some(30), 5), (Some(64), Some(48), 5)]
    );
}

#[test]
fn a_dry_run_reports_what_would_change_and_writes_nothing() {
    let sb = Sandbox::new();
    small_library(&sb);
    as_if_extractor_1(&sb, |_| {});
    let before = read_all(&sb);
    let dump = sb.open().dump().unwrap();

    let report = sb.open().reextract("family", false).unwrap();
    assert!(!report.applied);
    assert_eq!((report.sidecars, report.rewritten, report.size_filled), (3, 3, 3));
    assert!(report.held.is_empty() && report.unreadable.is_empty(), "{report:?}");
    assert_eq!(read_all(&sb), before);
    assert_eq!(sb.open().dump().unwrap(), dump);
}

#[test]
fn reextract_fills_in_sizes_and_changes_nothing_else_about_a_sidecar() {
    let sb = Sandbox::new();
    small_library(&sb);
    let originals = sb.originals();
    // A key this build does not know, written by some newer version.
    as_if_extractor_1(&sb, |s| {
        s.extra.insert("future_field".into(), json!({"x": 1}));
    });
    let before = read_all(&sb);

    let report = sb.open().reextract("family", true).unwrap();
    assert!(report.applied);
    assert_eq!((report.rewritten, report.size_filled, report.size_corrected), (3, 3, 0));
    assert_eq!(
        sizes(&sb),
        vec![(Some(20), Some(10), 5), (Some(40), Some(30), 5), (Some(64), Some(48), 5)]
    );

    // Taking width, height and extractor out again gives the old bytes back.
    for (rel, bytes) in read_all(&sb) {
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&bytes).unwrap() else {
            unreachable!()
        };
        assert_eq!(s.extra.get("future_field"), Some(&json!({"x": 1})), "{rel}");
        s.extractor = 1;
        s.exif.width = None;
        s.exif.height = None;
        assert_eq!(s.to_bytes(), before[&rel], "{rel}");
    }
    assert_eq!(sb.originals(), originals, "no original moved");
    assert!(
        !sb.data().join("meta/family/.importing").exists(),
        "the marker is gone after a finished run"
    );
}

#[test]
fn a_second_run_finds_nothing_to_do() {
    let sb = Sandbox::new();
    small_library(&sb);
    as_if_extractor_1(&sb, |_| {});
    sb.open().reextract("family", true).unwrap();
    let after = read_all(&sb);

    let again = sb.open().reextract("family", true).unwrap();
    assert_eq!((again.sidecars, again.current, again.rewritten), (3, 3, 0));
    assert_eq!(read_all(&sb), after);
}

#[test]
fn the_live_index_equals_a_rebuilt_one_after_reextract_and_keeps_journal_edits() {
    let sb = Sandbox::new();
    small_library(&sb);
    as_if_extractor_1(&sb, |_| {});
    let ids = sb.asset_ids();
    {
        let inst = sb.open();
        let set = Op::parse(
            "field.set",
            &json!({"asset": ids[0], "name": "captured", "value": {"local": "2001-01-01T00:00:00", "offset_min": -300}}),
        )
        .unwrap()
        .unwrap();
        inst.submit("family", set, None, ACTOR).unwrap();
        inst.reextract("family", true).unwrap();
    }
    let live = sb.open().dump().unwrap();
    assert!(
        live.contains("\"2001-01-01T00:00:00\",-300"),
        "the person's time stays:\n{live}"
    );

    {
        let mut inst = sb.open();
        inst.rebuild_index().unwrap();
        assert_eq!(inst.dump().unwrap(), live);
    }
    let report = sb.open_read_only().verify(None, VerifyOptions { full: true }).unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:?}");
}

#[test]
fn an_asset_whose_other_facts_would_change_is_held_and_left_as_it_was() {
    let sb = Sandbox::new();
    small_library(&sb);
    // As if extractor 1 had read another capture time and orientation from one photo.
    let mut first = true;
    as_if_extractor_1(&sb, |s| {
        if first && s.exif.captured_local.is_some() {
            s.exif.captured_local = LocalDateTime::parse("2018-01-01T00:00:00");
            s.exif.orientation = Some(1);
            first = false;
        }
    });
    let before = read_all(&sb);

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!((report.rewritten, report.held.len()), (2, 1), "{report:?}");
    let held = &report.held[0];
    assert!(
        held.reason.contains("captured_local") && held.reason.contains("orientation"),
        "{held:?}"
    );
    assert_eq!(read_all(&sb)[&held.sidecar], before[&held.sidecar], "left byte for byte");
}

#[test]
fn a_damaged_original_is_not_read_for_facts() {
    let sb = Sandbox::new();
    small_library(&sb);
    as_if_extractor_1(&sb, |_| {});
    let before = read_all(&sb);
    let png = sb.originals().into_iter().find(|o| o.ends_with(".png")).unwrap();
    fs::write(sb.data().join("originals/family").join(&png), picture_png(b"other", 30, 30)).unwrap();

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!((report.rewritten, report.unreadable.len()), (2, 1), "{report:?}");
    let failed = &report.unreadable[0];
    assert!(failed.reason.contains("no longer matches"), "{failed:?}");
    assert_eq!(read_all(&sb)[&failed.sidecar], before[&failed.sidecar]);
}

const IDENTIFIER: &str = "5A1B2C3D-0000-4000-8000-123456789ABC";

/// A picture and a video that carry Apple's content identifier, and a
/// picture that does not.
fn library_with_identifiers(sb: &Sandbox) {
    let spec = JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        content_identifier: Some(IDENTIFIER),
        ..Default::default()
    };
    sb.write("a/picture.jpg", &photo_jpeg(&spec, 64, 48));
    sb.write(
        "b/clip.mov",
        &mov(&MovSpec {
            creationdate: Some("2019-06-12T08:31:00+0800"),
            content_identifier: Some(IDENTIFIER),
            duration_ms: 2_800,
            ..Default::default()
        }),
    );
    sb.write("c.png", &picture_png(b"c", 20, 10));
    sb.open().import("family", &sb.src()).unwrap();
}

fn identifiers(sb: &Sandbox) -> Vec<(Option<String>, u32)> {
    let mut out: Vec<_> = read_all(sb)
        .values()
        .map(|b| match SidecarFile::parse(b).unwrap() {
            SidecarFile::Asset(s) => (s.exif.content_identifier.clone(), s.extractor),
            SidecarFile::Stub(_) => panic!("no stubs here"),
        })
        .collect();
    out.sort();
    out
}

/// Turn every sidecar into what extractor 2 wrote: no content identifier.
fn as_if_extractor_2(sb: &Sandbox, mut change: impl FnMut(&mut fotela_protocol::Sidecar)) {
    for rel in sb.sidecars() {
        let path = assets_dir(sb).join(&rel);
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&fs::read(&path).unwrap()).unwrap() else {
            continue;
        };
        s.extractor = 2;
        s.exif.content_identifier = None;
        change(&mut s);
        fs::write(&path, s.to_bytes()).unwrap();
    }
    sb.open().rebuild_index().unwrap();
}

#[test]
fn a_new_import_records_the_content_identifier_of_a_picture_and_of_a_video() {
    let sb = Sandbox::new();
    library_with_identifiers(&sb);
    let id = Some(IDENTIFIER.to_owned());
    assert_eq!(identifiers(&sb), vec![(None, 5), (id.clone(), 5), (id, 5)]);
    // Different names, so the import did not pair them: two assets carry it.
    assert_eq!(sb.asset_ids().len(), 3);
    assert_eq!(sb.open().dump().unwrap().matches(IDENTIFIER).count(), 2);
}

#[test]
fn reextract_from_version_2_adds_the_identifier_and_changes_nothing_else() {
    let sb = Sandbox::new();
    library_with_identifiers(&sb);
    as_if_extractor_2(&sb, |s| {
        s.extra.insert("future_field".into(), json!({"x": 1}));
    });
    let before = read_all(&sb);
    assert!(!sb.open().dump().unwrap().contains(IDENTIFIER));

    let dry = sb.open().reextract("family", false).unwrap();
    assert_eq!((dry.applied, dry.rewritten, dry.identifier_filled), (false, 3, 2), "{dry:?}");
    assert_eq!(read_all(&sb), before);

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!(
        (
            report.rewritten,
            report.identifier_filled,
            report.size_filled,
            report.size_corrected
        ),
        (3, 2, 0, 0),
        "{report:?}"
    );
    assert!(report.held.is_empty() && report.unreadable.is_empty(), "{report:?}");
    let id = Some(IDENTIFIER.to_owned());
    assert_eq!(identifiers(&sb), vec![(None, 5), (id.clone(), 5), (id, 5)]);

    // Taking the identifier and the version out again gives the old bytes back.
    for (rel, bytes) in read_all(&sb) {
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&bytes).unwrap() else {
            unreachable!()
        };
        s.extractor = 2;
        s.exif.content_identifier = None;
        assert_eq!(s.to_bytes(), before[&rel], "{rel}");
    }

    let live = sb.open().dump().unwrap();
    assert_eq!(live.matches(IDENTIFIER).count(), 2, "{live}");
    let mut inst = sb.open();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), live, "the live index equals the rebuilt one");
    drop(inst);
    let report = sb.open_read_only().verify(None, VerifyOptions { full: true }).unwrap();
    assert!(report.ok() && report.warnings.is_empty(), "{report:?}");

    let again = sb.open().reextract("family", true).unwrap();
    assert_eq!((again.current, again.rewritten), (3, 0), "at version 3 nothing is rewritten");
}

#[test]
fn a_version_1_sidecar_gets_its_size_and_its_identifier_in_one_run() {
    let sb = Sandbox::new();
    library_with_identifiers(&sb);
    as_if_extractor_1(&sb, |s| s.exif.content_identifier = None);

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!(
        (report.rewritten, report.size_filled, report.identifier_filled),
        (3, 2, 2),
        "{report:?}"
    );
    assert!(report.held.is_empty(), "{report:?}");
    let id = Some(IDENTIFIER.to_owned());
    assert_eq!(identifiers(&sb), vec![(None, 5), (id.clone(), 5), (id, 5)]);
    let sized = sizes(&sb).into_iter().filter(|(w, _, _)| w.is_some()).count();
    assert_eq!(sized, 2, "the two pictures have their size again");
}

#[test]
fn an_identifier_that_would_change_is_held_and_so_is_a_size_at_version_2() {
    let sb = Sandbox::new();
    library_with_identifiers(&sb);
    // As if extractor 2 had recorded another identifier for the video, and
    // another size for the PNG: version 3 is not meant to change either.
    as_if_extractor_2(&sb, |s| {
        let mime = s.blobs[0].mime.clone();
        if mime.starts_with("video/") {
            s.exif.content_identifier = Some("00000000-0000-4000-8000-000000000000".into());
        } else if mime == "image/png" {
            s.exif.width = Some(21);
        }
    });
    let before = read_all(&sb);

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!(
        (report.rewritten, report.identifier_filled, report.held.len()),
        (1, 1, 2),
        "{report:?}"
    );
    let mut reasons: Vec<&str> = report.held.iter().map(|h| h.reason.as_str()).collect();
    reasons.sort();
    assert_eq!(reasons, ["would change content_identifier", "would change width/height"]);
    for held in &report.held {
        assert_eq!(read_all(&sb)[&held.sidecar], before[&held.sidecar], "left byte for byte");
    }
}

/// The rotation of each asset that has one, by original name, and every extractor version.
fn rotations(sb: &Sandbox) -> (BTreeMap<String, u16>, Vec<u32>) {
    let mut turned = BTreeMap::new();
    let mut versions = Vec::new();
    for (_, bytes) in read_all(sb) {
        let SidecarFile::Asset(s) = SidecarFile::parse(&bytes).unwrap() else {
            continue;
        };
        versions.push(s.extractor);
        if let Some(r) = s.exif.rotation {
            turned.insert(s.blobs[0].original_name.clone().unwrap_or_default(), r);
        }
    }
    (turned, versions)
}

#[test]
fn a_new_import_records_the_rotation_of_a_video_filmed_upright_and_of_no_other() {
    let sb = Sandbox::new();
    sb.write("sideways.mov", CLIP_QUARTERS_SIDEWAYS.bytes);
    sb.write("flat.mp4", CLIP_ONE_SECOND.bytes);
    sb.write(
        "a.jpg",
        &photo_jpeg(
            &JpegSpec {
                orientation: Some(6),
                ..Default::default()
            },
            64,
            48,
        ),
    );
    sb.open().import("family", &sb.src()).unwrap();
    let (turned, versions) = rotations(&sb);
    assert_eq!(turned, BTreeMap::from([("sideways.mov".to_owned(), 270)]));
    assert_eq!(versions, vec![5, 5, 5]);
}

#[test]
fn reextract_from_version_3_adds_a_videos_rotation_and_changes_nothing_else() {
    let sb = Sandbox::new();
    sb.write("sideways.mov", CLIP_QUARTERS_SIDEWAYS.bytes);
    sb.write("flat.mp4", CLIP_ONE_SECOND.bytes);
    sb.write(
        "a.jpg",
        &photo_jpeg(
            &JpegSpec {
                orientation: Some(6),
                ..Default::default()
            },
            64,
            48,
        ),
    );
    sb.open().import("family", &sb.src()).unwrap();
    for rel in sb.sidecars() {
        let path = assets_dir(&sb).join(&rel);
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&fs::read(&path).unwrap()).unwrap() else {
            continue;
        };
        s.extractor = 3;
        s.exif.rotation = None;
        fs::write(&path, s.to_bytes()).unwrap();
    }
    sb.open().rebuild_index().unwrap();
    let before = read_all(&sb);

    let dry = sb.open().reextract("family", false).unwrap();
    assert_eq!((dry.rewritten, dry.rotation_filled), (3, 1), "{dry:?}");
    assert_eq!(read_all(&sb), before);

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!(
        (
            report.rewritten,
            report.rotation_filled,
            report.size_filled,
            report.size_corrected,
            report.identifier_filled
        ),
        (3, 1, 0, 0, 0),
        "{report:?}"
    );
    assert!(report.held.is_empty() && report.unreadable.is_empty(), "{report:?}");
    let (turned, versions) = rotations(&sb);
    assert_eq!(turned, BTreeMap::from([("sideways.mov".to_owned(), 270)]));
    assert_eq!(versions, vec![5, 5, 5]);

    // Taking the rotation and the version out again gives the old bytes back.
    for (rel, bytes) in read_all(&sb) {
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&bytes).unwrap() else {
            unreachable!()
        };
        s.extractor = 3;
        s.exif.rotation = None;
        assert_eq!(s.to_bytes(), before[&rel], "{rel}");
    }
}

/// A camera's photo with its lens and exposure, a photo without them, and a screenshot.
fn shot_library(sb: &Sandbox) {
    let camera = JpegSpec {
        date_time_original: Some("2019:06:12 08:31:00"),
        lens_model: Some("RF35mm F1.8 MACRO IS STM"),
        focal_length: Some((35, 1)),
        focal_length_35mm: Some(35),
        f_number: Some((40, 10)),
        exposure_time: Some((10, 5000)),
        iso: Some(100),
        exposure_bias: Some((0, 1)),
        ..Default::default()
    };
    let plain = JpegSpec {
        date_time_original: Some("2019:06:13 08:31:00"),
        ..Default::default()
    };
    sb.write("camera.jpg", &photo_jpeg(&camera, 64, 48));
    sb.write("plain.jpg", &photo_jpeg(&plain, 40, 30));
    sb.write("c.png", &picture_png(b"c", 20, 10));
    sb.open().import("family", &sb.src()).unwrap();
}

/// The lens and exposure of each asset that has them, by original name, and every extractor
/// version.
fn exposures(sb: &Sandbox) -> (BTreeMap<String, Exposure>, Vec<u32>) {
    let mut shots = BTreeMap::new();
    let mut versions = Vec::new();
    for (_, bytes) in read_all(sb) {
        let SidecarFile::Asset(s) = SidecarFile::parse(&bytes).unwrap() else {
            continue;
        };
        versions.push(s.extractor);
        if s.exif.exposure != Exposure::default() {
            shots.insert(s.blobs[0].original_name.clone().unwrap_or_default(), s.exif.exposure);
        }
    }
    (shots, versions)
}

fn camera_shot() -> BTreeMap<String, Exposure> {
    BTreeMap::from([(
        "camera.jpg".to_owned(),
        Exposure {
            lens_model: Some("RF35mm F1.8 MACRO IS STM".into()),
            focal_length_mm: Some(35.0),
            focal_length_35mm: Some(35),
            f_number: Some(4.0),
            exposure_time: Some("1/500".into()),
            iso: Some(100),
            exposure_bias_ev: Some(0.0),
        },
    )])
}

#[test]
fn a_new_import_records_the_lens_and_exposure_of_a_picture_that_has_them() {
    let sb = Sandbox::new();
    shot_library(&sb);
    let (shots, versions) = exposures(&sb);
    assert_eq!(shots, camera_shot());
    assert_eq!(versions, vec![5, 5, 5]);
}

#[test]
fn reextract_from_version_4_adds_lens_and_exposure_and_changes_nothing_else() {
    let sb = Sandbox::new();
    shot_library(&sb);
    for rel in sb.sidecars() {
        let path = assets_dir(&sb).join(&rel);
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&fs::read(&path).unwrap()).unwrap() else {
            continue;
        };
        s.extractor = 4;
        s.exif.exposure = Exposure::default();
        fs::write(&path, s.to_bytes()).unwrap();
    }
    sb.open().rebuild_index().unwrap();
    let before = read_all(&sb);
    // The columns after these are not the reextract's.
    let row = "\"RF35mm F1.8 MACRO IS STM\",35.0,35,4.0,\"1/500\",100,0.0,";
    assert!(!sb.open().dump().unwrap().contains(row));

    let dry = sb.open().reextract("family", false).unwrap();
    assert_eq!((dry.rewritten, dry.exposure_filled), (3, 1), "{dry:?}");
    assert_eq!(read_all(&sb), before);

    let report = sb.open().reextract("family", true).unwrap();
    assert_eq!(
        (
            report.rewritten,
            report.exposure_filled,
            report.size_filled,
            report.size_corrected,
            report.identifier_filled,
            report.rotation_filled
        ),
        (3, 1, 0, 0, 0, 0),
        "{report:?}"
    );
    assert!(report.held.is_empty() && report.unreadable.is_empty(), "{report:?}");
    let (shots, versions) = exposures(&sb);
    assert_eq!(shots, camera_shot());
    assert_eq!(versions, vec![5, 5, 5]);

    // The live index holds them, as a rebuilt one does.
    let live = sb.open().dump().unwrap();
    assert!(live.contains(row), "{live}");
    let mut inst = sb.open();
    inst.rebuild_index().unwrap();
    assert_eq!(inst.dump().unwrap(), live);
    drop(inst);

    // Taking them and the version out again gives the old bytes back.
    for (rel, bytes) in read_all(&sb) {
        let SidecarFile::Asset(mut s) = SidecarFile::parse(&bytes).unwrap() else {
            unreachable!()
        };
        s.extractor = 4;
        s.exif.exposure = Exposure::default();
        assert_eq!(s.to_bytes(), before[&rel], "{rel}");
    }
}
