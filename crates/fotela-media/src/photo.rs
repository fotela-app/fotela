//! Everything fotela makes from one photo, from one decoding of it.
//!
//! Each result is, byte for byte, what the separate functions give
//! ([`thumbnail`](crate::thumbnail), [`faces::look`](crate::faces::look), and
//! [`SearchEngine::photo`] on [`upright`](crate::upright)). So only the
//! decoded picture is shared, never a smaller one made from it for something
//! else: a small thumbnail is not scaled from the preview, and the detector's
//! picture is scaled its own way. A DNG is developed at the size asked for, so
//! it is developed once for each size.

use crate::faces::{FaceEngine, FaceModel, Found, NotLooked, find};
use crate::search::{HelperFailure, PHOTO_EDGE, SearchEngine};
use crate::source::Source;
use crate::thumb::{decode_any, encode, shown};
use crate::{PREVIEW_EDGE, Stored, ThumbError, Thumbnail, developed_at_size};
use image::RgbImage;
use std::borrow::Cow;

/// What to make from a photo.
#[derive(Debug, Clone, Copy, Default)]
pub struct Wanted<'a> {
    /// The longer edges of the thumbnails.
    pub thumbnails: &'a [u32],
    /// The search vector, by this engine.
    pub vector: Option<&'a SearchEngine>,
    pub faces: Option<(&'a FaceEngine, FaceModel)>,
}

/// One result. Each fails on its own: a photo whose faces cannot be looked
/// for still has its vector.
#[derive(Debug)]
pub enum Made {
    Thumbnail {
        edge: u32,
        thumbnail: Result<Thumbnail, ThumbError>,
    },
    Vector(Result<Vec<f32>, NotDescribed>),
    Faces(Result<Vec<Found>, NotLooked>),
}

/// Why a photo has no search vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotDescribed {
    /// No picture can be made of it.
    Picture(ThumbError),
    Helper(HelperFailure),
}

/// Makes what is `wanted` from a photo of type `mime`, and hands over each
/// result as soon as it is there: the thumbnails first, in the order they are
/// asked for, then the vector, then the faces.
pub fn make<R: Source>(mut original: R, mime: &str, stored: Stored, wanted: &Wanted, done: &mut dyn FnMut(Made)) {
    if developed_at_size(mime) {
        develop_each(original, mime, stored, wanted, done);
        return;
    }
    if wanted.thumbnails.is_empty() && wanted.vector.is_none() && wanted.faces.is_none() {
        return;
    }
    let (picture, orientation, provisional) = match decode_any(&mut original, mime, stored, u32::MAX) {
        Ok(decoded) => decoded,
        Err(e) => return none_of(wanted, &e, done),
    };
    // The preview's pixels are the vector's too.
    let mut preview: Option<RgbImage> = None;
    for &edge in wanted.thumbnails {
        let pixels = shown(Cow::Borrowed(&picture.image), orientation, edge);
        let thumbnail = encode(&pixels, picture.profile.clone(), edge).map(|jpeg| Thumbnail { jpeg, provisional });
        done(Made::Thumbnail { edge, thumbnail });
        if edge == PHOTO_EDGE && wanted.vector.is_some() {
            preview = Some(pixels);
        }
    }
    if let Some(engine) = wanted.vector {
        let pixels = preview.unwrap_or_else(|| shown(Cow::Borrowed(&picture.image), orientation, PHOTO_EDGE));
        done(Made::Vector(engine.photo(&pixels).map_err(NotDescribed::Helper)));
    }
    // Last: it takes the full picture itself, not a copy.
    if let Some((engine, model)) = wanted.faces {
        let full = shown(Cow::Owned(picture.image), orientation, u32::MAX);
        done(Made::Faces(
            find::in_picture(&full, mime, engine, model).map_err(NotLooked::Helper),
        ));
    }
}

/// [`make`] for a type developed at the size asked for.
fn develop_each<R: Source>(mut original: R, mime: &str, stored: Stored, wanted: &Wanted, done: &mut dyn FnMut(Made)) {
    let mut at = |edge: u32| -> Result<_, ThumbError> {
        original.rewind().map_err(|e| ThumbError::Decoder(e.to_string()))?;
        let (picture, orientation, provisional) = decode_any(&mut original, mime, stored, edge)?;
        Ok((
            shown(Cow::Owned(picture.image), orientation, edge),
            picture.profile,
            provisional,
        ))
    };
    let mut preview: Option<Result<RgbImage, ThumbError>> = None;
    for &edge in wanted.thumbnails {
        let developed = at(edge);
        let thumbnail = match &developed {
            Ok((pixels, profile, provisional)) => encode(pixels, profile.clone(), edge).map(|jpeg| Thumbnail {
                jpeg,
                provisional: *provisional,
            }),
            Err(e) => Err(e.clone()),
        };
        done(Made::Thumbnail { edge, thumbnail });
        if edge == PREVIEW_EDGE {
            preview = Some(developed.map(|(pixels, _, _)| pixels));
        }
    }
    if wanted.vector.is_none() && wanted.faces.is_none() {
        return;
    }
    let pixels = match preview.unwrap_or_else(|| at(PREVIEW_EDGE).map(|(pixels, _, _)| pixels)) {
        Ok(pixels) => pixels,
        Err(e) => {
            let left = Wanted {
                thumbnails: &[],
                ..*wanted
            };
            return none_of(&left, &e, done);
        }
    };
    if let Some(engine) = wanted.vector {
        done(Made::Vector(engine.photo(&pixels).map_err(NotDescribed::Helper)));
    }
    if let Some((engine, model)) = wanted.faces {
        done(Made::Faces(
            find::in_picture(&pixels, mime, engine, model).map_err(NotLooked::Helper),
        ));
    }
}

/// No picture can be made of the photo: so with everything wanted.
fn none_of(wanted: &Wanted, why: &ThumbError, done: &mut dyn FnMut(Made)) {
    for &edge in wanted.thumbnails {
        let thumbnail = Err(why.clone());
        done(Made::Thumbnail { edge, thumbnail });
    }
    if wanted.vector.is_some() {
        done(Made::Vector(Err(NotDescribed::Picture(why.clone()))));
    }
    if wanted.faces.is_some() {
        done(Made::Faces(Err(NotLooked::Picture(why.clone()))));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::faces::{FaceHelper, look};
    use crate::raw::KNOWN_DNG;
    use crate::search::SearchHelper;
    use crate::testkit::{JpegSpec, display_p3_heic, photo_jpeg, picture_png};
    use crate::{can_thumbnail, thumbnail, upright};
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
    use std::path::Path;

    /// Reads the picture a request announces, and writes the request and the picture's checksum
    /// to `$0`: what a helper was given is compared, not only what it answered.
    const TAKE: &str = r#"take() {
            n=$(printf '%s' "$request" | sed 's/.*"bytes":\([0-9]*\).*/\1/')
            echo "$request $(head -c "$n" | cksum)" >> "$0"
        }"#;

    fn searching(log: &Path) -> SearchEngine {
        let script = format!(
            r#"{TAKE}
            while IFS= read -r request; do
              case "$request" in
                *'"load"'*) echo '{{"identity":"stand-00000000","dim":2}}' ;;
                *'"photo"'*) take; echo '{{"identity":"stand-00000000","vector":[0.6,0.8]}}' ;;
                *) echo '{{"error":"not this"}}' ;;
              esac
            done"#
        );
        SearchHelper::stand_in(Path::new("/bin/sh"), &["-c", &script, log.to_str().unwrap()], Path::new("/m"))
            .unchecked("stand")
            .unwrap()
    }

    /// Finds one face of 60 pixels in every picture: in a photo larger than its preview it is
    /// looked at again in the full picture.
    fn face_finding(log: &Path) -> FaceEngine {
        let vector = vec![(1.0f32 / 128.0).sqrt().to_string(); 128].join(",");
        let script = format!(
            r#"{TAKE}
            while IFS= read -r request; do
              take
              case "$request" in
                *'"detect"'*) echo '{{"model":"sface-00000000","faces":[{{"box":[10,10,60,60],"landmarks":[[20,20],[50,20],[35,35],[25,50],[45,50]],"score":0.9,"vector":[{vector}]}}]}}' ;;
                *) echo '{{"model":"sface-00000000","vectors":[[{vector}]]}}' ;;
              esac
            done"#
        );
        FaceHelper::stand_in(Path::new("/bin/sh"), &["-c", &script, log.to_str().unwrap()]).unchecked("sface-00000000")
    }

    /// Counts the bytes read.
    struct Counted<'a>(Cursor<&'a [u8]>, &'a std::cell::Cell<usize>);

    impl Read for Counted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            self.1.set(self.1.get() + n);
            Ok(n)
        }
    }

    impl Seek for Counted<'_> {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }

    fn encoded(image: RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let image = DynamicImage::ImageRgba8(image);
        let image = if format == ImageFormat::WebP {
            image
        } else {
            image.into_rgb8().into()
        };
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn one_decode_gives_the_bytes_the_separate_functions_give() {
        let dir = tempfile::tempdir().unwrap();
        let (vectors, faces) = (dir.path().join("vectors"), dir.path().join("faces"));
        let (search, face) = (searching(&vectors), face_finding(&faces));
        let given = || {
            let both = [&vectors, &faces].map(|log| std::fs::read_to_string(log).unwrap_or_default());
            for log in [&vectors, &faces] {
                std::fs::remove_file(log).unwrap();
            }
            both
        };
        // Partly transparent, and no two parts alike. Longer than 1440, so that every size is
        // scaled, and low, since encoding is what takes the time.
        let picture = RgbaImage::from_fn(1500, 80, |x, y| {
            Rgba([(x / 8) as u8, (y * 3) as u8, ((x * y) / 500) as u8, 255 - (x % 90) as u8])
        });
        let turned = JpegSpec {
            orientation: Some(6),
            ..Default::default()
        };
        let photos: [(&str, Option<u32>, Vec<u8>); 8] = [
            ("image/jpeg", Some(6), photo_jpeg(&turned, 1500, 100)),
            ("image/jpeg", None, photo_jpeg(&JpegSpec::default(), 400, 300)),
            ("image/png", Some(3), picture_png(b"", 1500, 80)),
            ("image/webp", Some(8), encoded(picture.clone(), ImageFormat::WebP)),
            ("image/gif", None, encoded(picture, ImageFormat::Gif)),
            ("image/heic", None, display_p3_heic().to_vec()),
            ("image/x-adobe-dng", Some(6), KNOWN_DNG.to_vec()),
            ("image/jpeg", None, b"no picture".to_vec()),
        ];
        for (mime, orientation, bytes) in &photos {
            if !can_thumbnail(mime) {
                let said = std::env::var(if mime.contains("dng") {
                    "FOTELA_TEST_RAW"
                } else {
                    "FOTELA_TEST_HEIF"
                });
                assert!(
                    !said.unwrap_or_default().contains("works"),
                    "{mime}: no decoder, though one was promised"
                );
                eprintln!("{mime}: NOT TESTED (no decoder)");
                continue;
            }
            eprintln!("{mime}: tested");
            let stored = Stored {
                orientation: *orientation,
                ..Default::default()
            };
            let original = || Cursor::new(bytes.as_slice());
            let read = std::cell::Cell::new(0);
            let counted = || BufReader::new(Counted(original(), &read));
            let small = thumbnail(counted(), mime, stored, 256);
            let once = read.take();
            let large = thumbnail(original(), mime, stored, 1440);
            let vector = upright(original(), mime, stored, PHOTO_EDGE)
                .map_err(NotDescribed::Picture)
                .and_then(|p| search.photo(&p).map_err(NotDescribed::Helper));
            let found = look(original(), mime, stored, &face, FaceModel::SFace);
            let readable = small.is_ok();
            assert_eq!(readable, bytes != b"no picture", "{mime}: {small:?}");
            let apart = readable.then(given);

            let mut made = Vec::new();
            make(
                counted(),
                mime,
                stored,
                &Wanted {
                    thumbnails: &[256, 1440],
                    vector: Some(&search),
                    faces: Some((&face, FaceModel::SFace)),
                },
                &mut |m| made.push(m),
            );
            // In the order the caller sends them on.
            let [
                Made::Thumbnail { edge: 256, thumbnail: a },
                Made::Thumbnail {
                    edge: 1440,
                    thumbnail: b,
                },
                Made::Vector(c),
                Made::Faces(d),
            ] = made.as_slice()
            else {
                panic!("{mime}: {made:?}")
            };
            assert!((a, b, c, d) == (&small, &large, &vector, &found), "{mime}: {made:?}");
            assert_eq!(readable.then(given), apart, "{mime}: the helpers were given other pictures");
            if !developed_at_size(mime) {
                assert_eq!(read.get(), once, "{mime}: read as for one thumbnail");
            }
        }
    }

    #[test]
    fn only_what_is_asked_for_is_made_and_a_helper_that_fails_takes_nothing_else_with_it() {
        let bytes = photo_jpeg(&JpegSpec::default(), 400, 300);
        let broken = FaceHelper::stand_in(Path::new("/bin/sh"), &["-c", "exit 1", "fotela-faces"]).unchecked("sface-00000000");
        let with = |wanted: Wanted| {
            let mut made = Vec::new();
            make(Cursor::new(&bytes), "image/jpeg", Stored::default(), &wanted, &mut |m| {
                made.push(m)
            });
            made
        };
        assert!(with(Wanted::default()).is_empty());
        let made = with(Wanted {
            thumbnails: &[256],
            faces: Some((&broken, FaceModel::SFace)),
            vector: None,
        });
        assert!(
            matches!(
                made.as_slice(),
                [
                    Made::Thumbnail {
                        edge: 256,
                        thumbnail: Ok(_)
                    },
                    Made::Faces(Err(NotLooked::Helper(_)))
                ]
            ),
            "{made:?}"
        );
    }
}
