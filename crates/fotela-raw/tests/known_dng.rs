//! The synthetic DNG the self-check and the tests rely on is one `rawler`
//! accepts and develops to the picture it is meant to be.

use fotela_media::raw::{KNOWN_DNG, KNOWN_DNG_QUARTERS, KNOWN_DNG_SIZE};
use rawler::decoders::RawDecodeParams;
use rawler::imgop::develop::RawDevelop;
use rawler::rawsource::RawSource;

#[test]
fn the_test_kit_dng_is_accepted_by_the_developer() {
    let source = RawSource::new_from_slice(KNOWN_DNG);
    let raw = rawler::decode(&source, &RawDecodeParams::default()).expect("rawler decodes the synthetic DNG");
    let developed = RawDevelop::default().develop_intermediate(&raw).expect("and develops it");
    let rgb = developed.to_dynamic_image().expect("into a picture").to_rgb8();
    assert_eq!(
        (rgb.width(), rgb.height()),
        KNOWN_DNG_SIZE,
        "the default crop, not the sensor"
    );
    // The exact colours are `fotela-raw`'s own tone, tested in `develop.rs`;
    // here only that each quarter's dominant channels come out highest.
    let top = |channels: [u8; 3]| channels.iter().copied().max().unwrap();
    let at = |index: usize| rgb.get_pixel(KNOWN_DNG_QUARTERS[index].0.0, KNOWN_DNG_QUARTERS[index].0.1).0;
    let blue = at(0);
    assert_eq!(blue[2], top(blue), "top left is blue: {blue:?}");
    let red = at(1);
    assert_eq!(red[0], top(red), "top right is red: {red:?}");
    let yellow = at(2);
    assert!(yellow[0].min(yellow[1]) > yellow[2], "bottom left is yellow: {yellow:?}");
    let green = at(3);
    assert_eq!(green[1], top(green), "bottom right is green: {green:?}");
}
