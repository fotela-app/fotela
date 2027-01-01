//! Which photo of a group is the largest, the smallest, the best and the recommended one.

use super::types::{Choices, Cluster, Kind, Reason};
use fotela_index::SimilarPhoto;
use fotela_media::similar::lineup::Whole;
use fotela_media::similar::quality::Quality;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// The steps that narrow copies to the recommended one, in turn.
const COPIES: &[Reason] = &[
    Reason::Raw,
    Reason::WholePicture,
    Reason::HasVideo,
    Reason::MostDetail,
    Reason::HasDetails,
    Reason::OnlyDifferenceIsSize,
    Reason::ImportedFirst,
];

/// Different pictures have no whole and no copy of their details, so fewer steps hold for shots.
const SHOTS: &[Reason] = &[Reason::Sharpest, Reason::OnlyDifferenceIsSize, Reason::ImportedFirst];

/// Places are in `photos`. A photo without a size has no pixels.
pub fn choose(photos: &[SimilarPhoto], cluster: &Cluster, quality: &dyn Fn(usize) -> Option<Quality>) -> Choices {
    let size = |i: usize| {
        let pixels = photos[i].size.map_or(0, |(w, h)| u64::from(w) * u64::from(h));
        (pixels, photos[i].bytes)
    };
    // The less of it, the earlier the photo was imported.
    let import = |i: usize| (&photos[i].imported_at, &photos[i].asset_id);
    // Nothing when one photo has no quality: a number cannot be held against none.
    let measured: Option<BTreeMap<usize, Quality>> = cluster.photos.iter().map(|&i| quality(i).map(|q| (i, q))).collect();
    let by_quality = |a: usize, b: usize| measured.as_ref().map_or(Ordering::Equal, |m| m[&a].compare(&m[&b]));
    let raws: Vec<usize> = cluster.raw_pairs.iter().map(|&(raw, _)| raw).collect();

    // Of equals, the first imported is both the greatest and the smallest.
    let by_size = |a: &usize, b: &usize| size(*a).cmp(&size(*b)).then_with(|| import(*b).cmp(&import(*a)));
    let among = || cluster.photos.iter().copied();
    let largest = among().max_by(by_size).expect("a group has photos");
    let smallest = among()
        .min_by(|&a, &b| size(a).cmp(&size(b)).then_with(|| import(a).cmp(&import(b))))
        .expect("a group has photos");
    let best = raws
        .iter()
        .copied()
        .max_by(by_size)
        .or_else(|| among().max_by(|a, b| by_quality(*a, *b).then_with(|| by_size(a, b))))
        .expect("a group has photos");

    let mut left = cluster.photos.clone();
    let mut reason = Reason::ImportedFirst;
    // The step that passed over the largest.
    let mut smaller_for = None;
    for &step in if cluster.kind == Kind::Shots { SHOTS } else { COPIES } {
        let keep = |wanted: &dyn Fn(usize) -> bool| left.iter().copied().filter(|&i| wanted(i)).collect::<Vec<_>>();
        let kept = match step {
            Reason::Raw => keep(&|i| raws.contains(&i)),
            Reason::WholePicture => keep(&|i| {
                !cluster.matches.iter().any(|m| match m.whole {
                    Whole::First => m.b == i && left.contains(&m.a),
                    Whole::Second => m.a == i && left.contains(&m.b),
                    Whole::Neither => false,
                })
            }),
            Reason::HasVideo => keep(&|i| photos[i].has_video),
            Reason::MostDetail | Reason::Sharpest => {
                keep(&|i| measured.is_some() && left.iter().all(|&other| by_quality(other, i) != Ordering::Greater))
            }
            Reason::HasDetails => {
                let details = |i: usize| {
                    let p = &photos[i];
                    u8::from(p.taken.is_some()) + u8::from(p.camera.is_some()) + u8::from(p.has_position)
                };
                let most = left.iter().map(|&i| details(i)).max();
                keep(&|i| Some(details(i)) == most)
            }
            Reason::OnlyDifferenceIsSize => {
                let most = left.iter().map(|&i| size(i)).max();
                keep(&|i| Some(size(i)) == most)
            }
            Reason::ImportedFirst => {
                let first = left.iter().map(|&i| import(i)).min();
                keep(&|i| Some(import(i)) == first)
            }
        };
        // A step that would leave nobody is passed over.
        if !kept.is_empty() {
            left = kept;
            if smaller_for.is_none() && !left.contains(&largest) {
                smaller_for = Some(step);
            }
        }
        if left.len() == 1 {
            reason = step;
            break;
        }
    }

    // Neither "alike, but larger" nor "the same" is right beside a larger one: what spoke against
    // that one is said.
    if let (Reason::OnlyDifferenceIsSize | Reason::ImportedFirst, Some(step)) = (reason, smaller_for) {
        reason = step;
    }

    Choices {
        recommended: left[0],
        largest,
        smallest,
        best,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::similar::types::{How, Match};
    use fotela_index::Taken;
    use fotela_protocol::{ContentHash, LocalDateTime};
    use serde_json::json;

    /// A photo of 4000 by 3000 without any details; the later its number, the later it was imported.
    fn photo(n: u8) -> SimilarPhoto {
        SimilarPhoto {
            asset_id: format!("asset-{n}"),
            content_hash: ContentHash::from_bytes(&[n; 32]),
            orientation: None,
            mime: "image/jpeg".into(),
            bytes: 1000,
            size: Some((4000, 3000)),
            taken: None,
            camera: None,
            name: None,
            has_position: false,
            has_video: false,
            imported_at: format!("2026-01-01T00:00:{n:02}Z"),
        }
    }

    fn sized(n: u8, width: u32, height: u32, bytes: u64) -> SimilarPhoto {
        SimilarPhoto {
            size: Some((width, height)),
            bytes,
            ..photo(n)
        }
    }

    fn detailed(mut photo: SimilarPhoto) -> SimilarPhoto {
        photo.taken = Some(Taken {
            local: LocalDateTime::parse("2020-05-01T10:00:00").unwrap(),
            offset_min: None,
        });
        photo.camera = Some(("make".into(), "model".into()));
        photo.has_position = true;
        photo
    }

    fn quality(real_edge: u8, enlarged: bool) -> Option<Quality> {
        Some(serde_json::from_value(json!({"e": real_edge, "x": enlarged, "c": 0, "l": 0})).unwrap())
    }

    /// Every photo of the list, as copies.
    fn copies(photos: &[SimilarPhoto]) -> Cluster {
        Cluster {
            kind: Kind::Copies,
            photos: (0..photos.len()).collect(),
            matches: Vec::new(),
            raw_pairs: Vec::new(),
        }
    }

    fn whole(a: usize, b: usize, whole: Whole) -> Match {
        Match {
            a,
            b,
            how: How::LinedUp,
            whole,
        }
    }

    fn chosen(photos: &[SimilarPhoto], cluster: &Cluster, qualities: &[Option<Quality>]) -> Choices {
        choose(photos, cluster, &|i| qualities[i].clone())
    }

    /// With the same quality for every photo.
    fn alike(photos: &[SimilarPhoto], cluster: &Cluster) -> Choices {
        choose(photos, cluster, &|_| quality(24, false))
    }

    fn recommends(choices: Choices, place: usize, reason: Reason) {
        assert_eq!((choices.recommended, choices.reason), (place, reason), "{choices:?}");
    }

    #[test]
    fn like_quality_goes_by_pixels_and_then_bytes() {
        let photos = [
            sized(1, 2000, 1500, 900),
            sized(2, 4000, 3000, 500),
            sized(3, 4000, 3000, 800),
            sized(4, 2000, 1500, 100),
            sized(5, 4000, 3000, 800),
            sized(6, 2000, 1500, 100),
        ];
        let choices = alike(&photos, &copies(&photos));
        assert_eq!((choices.best, choices.largest, choices.smallest), (2, 2, 3));
        recommends(choices, 2, Reason::ImportedFirst);
    }

    #[test]
    fn a_smaller_photo_is_not_said_to_be_larger() {
        let photos = [sized(1, 2400, 1600, 900), sized(2, 1200, 800, 500), sized(3, 900, 600, 100)];
        let qualities = [quality(20, true), quality(20, false), quality(20, false)];
        recommends(chosen(&photos, &copies(&photos), &qualities), 1, Reason::MostDetail);

        let photos = [sized(1, 2400, 1600, 900), sized(2, 1200, 800, 500), sized(3, 1200, 800, 500)];
        recommends(chosen(&photos, &copies(&photos), &qualities), 1, Reason::MostDetail);
    }

    #[test]
    fn an_original_that_cannot_be_decoded_goes_by_pixels() {
        let photos = [sized(1, 2000, 1500, 900), sized(2, 4000, 3000, 500), photo(3)];
        let qualities = [quality(30, false), quality(10, true), None];
        let choices = chosen(&photos, &copies(&photos), &qualities);
        assert_eq!(choices.best, 2);
        recommends(choices, 2, Reason::OnlyDifferenceIsSize);

        let mut unsized_photo = photo(4);
        unsized_photo.size = None;
        let photos = [unsized_photo, sized(5, 10, 10, 1)];
        let choices = chosen(&photos, &copies(&photos), &[None, None]);
        assert_eq!((choices.largest, choices.smallest, choices.best), (1, 0, 1));
    }

    #[test]
    fn a_live_photo_is_recommended_over_its_still() {
        let live = SimilarPhoto {
            has_video: true,
            ..sized(2, 2000, 1500, 100)
        };
        let photos = [detailed(photo(1)), live];
        let choices = chosen(&photos, &copies(&photos), &[quality(24, false), quality(20, false)]);
        recommends(choices, 1, Reason::HasVideo);
    }

    #[test]
    fn a_large_copy_imported_first_is_not_recommended() {
        let photos = [sized(1, 8000, 6000, 9000), photo(2)];
        let choices = chosen(&photos, &copies(&photos), &[quality(22, true), quality(24, false)]);
        recommends(choices, 1, Reason::MostDetail);
    }

    #[test]
    fn a_screenshot_with_borders_is_not_recommended_over_the_photo() {
        let photos = [detailed(sized(1, 5000, 4000, 9000)), photo(2)];
        let qualities = [quality(26, false), quality(24, false)];
        let mut cluster = copies(&photos);
        cluster.matches = vec![whole(0, 1, Whole::Second)];
        recommends(chosen(&photos, &cluster, &qualities), 1, Reason::WholePicture);

        let photos = [photo(1), detailed(sized(2, 5000, 4000, 9000))];
        cluster.matches = vec![whole(0, 1, Whole::First)];
        recommends(alike(&photos, &cluster), 0, Reason::WholePicture);
    }

    #[test]
    fn an_enlarged_photo_is_the_largest_but_not_the_best() {
        let photos = [sized(1, 8000, 6000, 9000), photo(2)];
        let choices = chosen(&photos, &copies(&photos), &[quality(24, true), quality(24, false)]);
        assert_eq!((choices.largest, choices.smallest, choices.best), (0, 1, 1));
    }

    #[test]
    fn the_photo_with_a_date_is_recommended_among_equals() {
        let mut dated = sized(2, 2000, 1500, 100);
        dated.taken = detailed(photo(2)).taken;
        let photos = [photo(1), dated];
        recommends(alike(&photos, &copies(&photos)), 1, Reason::HasDetails);
    }

    #[test]
    fn the_raw_is_recommended_over_its_jpeg() {
        let live = SimilarPhoto {
            has_video: true,
            ..detailed(sized(1, 8000, 6000, 9000))
        };
        let photos = [live, photo(2), sized(3, 2000, 1500, 100)];
        let mut cluster = copies(&photos);
        cluster.raw_pairs = vec![(2, 0)];
        let choices = chosen(&photos, &cluster, &[quality(26, false), quality(24, false), None]);
        assert_eq!((choices.best, choices.largest), (2, 0));
        recommends(choices, 2, Reason::Raw);

        // Of two RAWs the larger is the best, and the later steps choose between them: that it is a
        // RAW is what speaks for it beside a larger JPEG.
        cluster.raw_pairs = vec![(1, 0), (2, 0)];
        let choices = alike(&photos, &cluster);
        assert_eq!(choices.best, 1);
        recommends(choices, 1, Reason::Raw);
    }

    #[test]
    fn photos_that_cannot_be_told_apart_recommend_the_first_imported() {
        let photos = [photo(3), photo(1), photo(2)];
        let choices = alike(&photos, &copies(&photos));
        assert_eq!((choices.largest, choices.smallest, choices.best), (1, 1, 1));
        recommends(choices, 1, Reason::ImportedFirst);
    }

    #[test]
    fn among_similar_shots_the_sharpest_is_recommended_and_details_do_not_count() {
        let first = SimilarPhoto {
            has_video: true,
            ..detailed(sized(1, 8000, 6000, 9000))
        };
        let photos = [first, photo(2)];
        let mut cluster = copies(&photos);
        cluster.kind = Kind::Shots;
        let choices = chosen(&photos, &cluster, &[quality(22, false), quality(24, false)]);
        assert_eq!(choices.best, 1);
        recommends(choices, 1, Reason::Sharpest);
        recommends(alike(&photos, &cluster), 0, Reason::OnlyDifferenceIsSize);

        let photos = [photo(1), detailed(photo(2))];
        recommends(alike(&photos, &cluster), 0, Reason::ImportedFirst);
    }

    #[test]
    fn each_reason_is_given_by_the_step_that_leaves_one() {
        let video = |n| SimilarPhoto {
            has_video: true,
            ..photo(n)
        };

        // The RAWs narrow three to two, and the video then leaves one.
        let photos = [photo(1), photo(2), video(3)];
        let mut cluster = copies(&photos);
        cluster.raw_pairs = vec![(1, 0), (2, 0)];
        recommends(alike(&photos, &cluster), 2, Reason::HasVideo);
        cluster.raw_pairs = vec![(1, 0)];
        recommends(alike(&photos, &cluster), 1, Reason::Raw);

        // Each shows the whole of the next, so that step would leave nobody and is passed over.
        let photos = [photo(1), photo(2), video(3)];
        let mut cluster = copies(&photos);
        cluster.matches = vec![
            whole(0, 1, Whole::First),
            whole(1, 2, Whole::First),
            whole(0, 2, Whole::Second),
        ];
        recommends(alike(&photos, &cluster), 2, Reason::HasVideo);
        // A side is dropped although the photo that is whole to it is dropped in the same step.
        cluster.matches.pop();
        recommends(alike(&photos, &cluster), 0, Reason::WholePicture);

        // The side of a photo that an earlier step dropped stays.
        let photos = [photo(1), video(2), photo(3)];
        let mut cluster = copies(&photos);
        cluster.raw_pairs = vec![(1, 0), (2, 0)];
        cluster.matches = vec![whole(0, 1, Whole::First)];
        recommends(alike(&photos, &cluster), 1, Reason::HasVideo);

        let photos = [photo(1), photo(2)];
        let cluster = copies(&photos);
        let qualities = [quality(22, false), quality(24, false)];
        recommends(chosen(&photos, &cluster, &qualities), 1, Reason::MostDetail);
        recommends(alike(&photos, &cluster), 0, Reason::ImportedFirst);
        let photos = [photo(1), detailed(photo(2))];
        recommends(alike(&photos, &cluster), 1, Reason::HasDetails);
        let photos = [photo(1), sized(2, 4000, 3000, 1001)];
        recommends(alike(&photos, &cluster), 1, Reason::OnlyDifferenceIsSize);

        let photos = [photo(1), photo(2)];
        let mut cluster = copies(&photos);
        cluster.kind = Kind::Shots;
        recommends(chosen(&photos, &cluster, &qualities), 1, Reason::Sharpest);
    }
}
