//! The DNG built into the program for the RAW helper's self-check is the
//! one the test kit builds, so tests and self-check speak of one picture.

#[test]
fn the_checked_in_dng_is_what_the_test_kit_builds() {
    let built = fotela_media::testkit::raw_dng(&fotela_media::testkit::JpegSpec::default());
    assert!(
        built == fotela_media::raw::KNOWN_DNG,
        "assets/quarters.dng is out of date; regenerate it as assets/README.md says"
    );
}

#[test]
fn the_test_kit_dng_is_recognised_as_a_dng_with_its_orientation_and_date() {
    use fotela_media::testkit::{JpegSpec, raw_dng};
    use std::io::Cursor;
    for orientation in [1u16, 3, 6, 8] {
        let file = raw_dng(&JpegSpec {
            orientation: Some(orientation),
            date_time_original: Some("2019:06:12 08:31:00"),
            payload: b"distinct",
            ..Default::default()
        });
        let fotela_media::Sniff::Supported(kind) = fotela_media::sniff(&mut Cursor::new(&file)).unwrap() else {
            panic!("not recognised");
        };
        assert_eq!(kind.mime, "image/x-adobe-dng");
        let facts = fotela_media::extract(&mut Cursor::new(&file), &kind);
        assert_eq!(facts.orientation, Some(orientation as _));
        assert_eq!(facts.captured_local.unwrap().to_string(), "2019-06-12T08:31:00");
        eprintln!("orientation {orientation}: {:?} x {:?}", facts.width, facts.height);
    }
}
