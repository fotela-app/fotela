//! Which photos belong together, from pairs of pictures that came out the same.

use super::{By, Cluster, How, Kind, Match, Pair, Uncertain};
use fotela_index::{Distinct, SimilarPhoto, Taken};
use fotela_media::developed_at_size;
use fotela_media::similar::lineup::Whole;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The limits stand here together, so that one can be changed after it is in use.
const SHOTS_WITHIN_SECONDS: u64 = 60;
const ZONE_STEP_SECONDS: u64 = 15 * 60;

/// What the capture times of two photos say of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Times {
    /// Never copies.
    TwoShots,
    /// Copies or a fast burst, which the times cannot tell apart.
    SameSecond,
    /// The pictures decide.
    Open,
}

/// Between the two instants when both have an offset, else between the two local times.
fn seconds_apart(a: &Taken, b: &Taken) -> u64 {
    let (mut first, mut second) = (a.local.as_utc_seconds(), b.local.as_utc_seconds());
    if let (Some(x), Some(y)) = (a.offset_min, b.offset_min) {
        first -= i64::from(x) * 60;
        second -= i64::from(y) * 60;
    }
    first.abs_diff(second)
}

fn pixels(photo: &SimilarPhoto) -> Option<u64> {
    photo.size.map(|(w, h)| u64::from(w) * u64::from(h))
}

pub fn times(a: &SimilarPhoto, b: &SimilarPhoto) -> Times {
    let (Some(x), Some(y)) = (&a.taken, &b.taken) else {
        return Times::Open;
    };
    match seconds_apart(x, y) {
        0 if pixels(a).is_some() && pixels(a) == pixels(b) => Times::SameSecond,
        0 => Times::Open,
        apart if apart <= SHOTS_WITHIN_SECONDS => Times::TwoShots,
        apart if a.camera.is_some() && a.camera == b.camera && !apart.is_multiple_of(ZONE_STEP_SECONDS) => Times::TwoShots,
        _ => Times::Open,
    }
}

fn is_raw(photo: &SimilarPhoto) -> bool {
    developed_at_size(&photo.mime)
}

/// The name up to its first dot, whatever its case.
fn stem(name: &str) -> String {
    name.split('.').next().unwrap_or_default().to_lowercase()
}

/// The RAWs and the other files of one camera (make and model) and one name.
type Alike<'a> = BTreeMap<(&'a (String, String), String), (Vec<usize>, Vec<usize>)>;

/// Each RAW with its picture, as (RAW, picture).
pub fn raw_pairs(photos: &[SimilarPhoto]) -> Vec<(usize, usize)> {
    let best_first = |i: &usize| (Reverse(pixels(&photos[*i])), &photos[*i].asset_id);
    // By camera and name, so that a RAW is held only against the files that could be its picture.
    let mut alike = Alike::new();
    for (i, photo) in photos.iter().enumerate() {
        let (Some(camera), Some(name), Some(_)) = (&photo.camera, &photo.name, &photo.taken) else {
            continue;
        };
        let (raws, pictures) = alike.entry((camera, stem(name))).or_default();
        if is_raw(photo) { raws } else { pictures }.push(i);
    }
    let mut out = Vec::new();
    for (mut raws, mut pictures) in alike.into_values() {
        raws.sort_by_key(best_first);
        pictures.sort_by_key(best_first);
        for raw in raws {
            let fits =
                |&p: &usize| matches!((&photos[raw].taken, &photos[p].taken), (Some(x), Some(y)) if seconds_apart(x, y) == 0);
            if let Some(at) = pictures.iter().position(fits) {
                out.push((raw, pictures.remove(at)));
            }
        }
    }
    out.sort_unstable();
    out
}

fn ordered(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// The first photo of those that hang together with `i`.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// The photos that hang together by `links`, two or more in each, all ascending.
fn hanging_together(count: usize, links: impl IntoIterator<Item = (usize, usize)>) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..count).collect();
    let mut linked = BTreeSet::new();
    for (a, b) in links {
        let (x, y) = (root(&mut parent, a), root(&mut parent, b));
        parent[x.max(y)] = x.min(y);
        linked.extend([a, b]);
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in linked {
        groups.entry(root(&mut parent, i)).or_default().push(i);
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

/// The groups of copies.
pub fn copies(photos: &[SimilarPhoto], pairs: &[Pair], raws: &[(usize, usize)]) -> Vec<Cluster> {
    // Of two entries for the same photos the fingerprint wins.
    let mut seen: BTreeMap<(usize, usize), (How, Whole)> = BTreeMap::new();
    for pair in pairs {
        if is_raw(&photos[pair.a]) != is_raw(&photos[pair.b]) {
            continue;
        }
        let found = match pair.by {
            By::Fingerprint => (How::Fingerprint, Whole::Neither),
            By::LinedUp(whole) => (How::LinedUp, whole),
        };
        let kept = seen.entry(ordered(pair.a, pair.b)).or_insert(found);
        *kept = (*kept).min(found);
    }
    let mut matches: BTreeMap<(usize, usize), (How, Whole)> = BTreeMap::new();
    for ((a, b), (how, whole)) in seen {
        match times(&photos[a], &photos[b]) {
            Times::TwoShots => {}
            Times::SameSecond => _ = matches.insert((a, b), (How::SameSecond, whole)),
            Times::Open => _ = matches.insert((a, b), (how, whole)),
        }
    }
    // What each photo matches by its picture, so that no RAW goes through every match.
    let mut by_picture: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (&(a, b), &(how, _)) in &matches {
        if how != How::SameSecond {
            by_picture.entry(a).or_default().push(b);
            by_picture.entry(b).or_default().push(a);
        }
    }
    for &(raw, picture) in raws {
        let also = by_picture.get(&picture).into_iter().flatten();
        for &other in std::iter::once(&picture).chain(also) {
            matches.insert(ordered(raw, other), (How::Raw, Whole::Neither));
        }
    }

    let mut clusters: Vec<Cluster> = hanging_together(photos.len(), matches.keys().copied())
        .into_iter()
        .map(|photos| Cluster {
            kind: Kind::Copies,
            photos,
            matches: Vec::new(),
            raw_pairs: Vec::new(),
        })
        .collect();
    let cluster_of: BTreeMap<usize, usize> = clusters
        .iter()
        .enumerate()
        .flat_map(|(n, c)| c.photos.iter().map(move |&i| (i, n)))
        .collect();
    for ((a, b), (how, whole)) in matches {
        clusters[cluster_of[&a]].matches.push(Match { a, b, how, whole });
    }
    for &(raw, picture) in raws {
        clusters[cluster_of[&raw]].raw_pairs.push((raw, picture));
    }
    for cluster in &mut clusters {
        cluster.raw_pairs.sort_unstable();
    }
    clusters
}

/// The groups of similar shots: each later shot is held against the first alone, so that a long
/// burst is not one endless group.
pub fn shots(photos: &[SimilarPhoto], near: &HashSet<(usize, usize)>, copies: &[Cluster]) -> Vec<Cluster> {
    let time_order = |i: &usize| {
        let photo = &photos[*i];
        (photo.taken.map(|t| t.local), &photo.asset_id)
    };
    let mut used: Vec<bool> = photos.iter().map(|p| p.taken.is_none()).collect();
    for cluster in copies {
        let timed = cluster.photos.iter().copied().filter(|&i| photos[i].taken.is_some());
        let earliest = timed.clone().min_by_key(time_order);
        for i in timed.filter(|&i| Some(i) != earliest) {
            used[i] = true;
        }
    }
    // Only a photo that is near another can be in a group, so no others are gone through.
    let mut alike: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in near {
        alike.entry(a).or_default().push(b);
        alike.entry(b).or_default().push(a);
    }
    let mut firsts: Vec<usize> = alike.keys().copied().collect();
    firsts.sort_by_key(time_order);

    let mut out = Vec::new();
    for first in firsts {
        if used[first] {
            continue;
        }
        // Those before it in time have had their turn, and are used or can no longer be joined.
        used[first] = true;
        let mut group = vec![first];
        for &other in &alike[&first] {
            let within = matches!((&photos[first].taken, &photos[other].taken), (Some(x), Some(y)) if seconds_apart(x, y) <= SHOTS_WITHIN_SECONDS);
            if !used[other] && within && time_order(&other) > time_order(&first) {
                used[other] = true;
                group.push(other);
            }
        }
        if group.len() > 1 {
            group.sort_unstable();
            out.push(Cluster {
                kind: Kind::Shots,
                photos: group,
                matches: Vec::new(),
                raw_pairs: Vec::new(),
            });
        }
    }
    out.sort_by(|a, b| a.photos.cmp(&b.photos));
    out
}

/// Whether every two of the photos are held by a decision, so that nothing is left to ask.
pub fn is_settled(ids: &[&str], sets: &[Distinct]) -> bool {
    kept_with(ids, sets).len() == ids.len() * ids.len().saturating_sub(1) / 2
}

/// The pairs of the photos that a decision holds together, as places in `ids`.
pub fn kept_with(ids: &[&str], sets: &[Distinct]) -> Vec<(usize, usize)> {
    let mut held = BTreeSet::new();
    for set in sets {
        let among: Vec<usize> = (0..ids.len()).filter(|&i| set.assets.iter().any(|a| a == ids[i])).collect();
        for (n, &a) in among.iter().enumerate() {
            held.extend(among[n + 1..].iter().map(|&b| (a, b)));
        }
    }
    held.into_iter().collect()
}

/// Why the group is not to be settled with many others unless a person includes it. `measured`:
/// whether every photo of it has a quality. Of copies the size says enough without.
pub fn uncertain(cluster: &Cluster, kept_with: &[(usize, usize)], measured: bool) -> Vec<Uncertain> {
    let mut out = Vec::new();
    if cluster.kind == Kind::Shots && !measured {
        out.push(Uncertain::NotMeasured);
    }
    if !kept_with.is_empty() {
        out.push(Uncertain::KeptBefore);
    }
    if cluster.kind == Kind::Copies {
        if !cluster.raw_pairs.is_empty() {
            out.push(Uncertain::RawPair);
        }
        if cluster.matches.iter().any(|m| m.how == How::SameSecond) {
            out.push(Uncertain::SameSecond);
        }
        let place = |i: usize| cluster.photos.binary_search(&i).ok();
        // A RAW matches the copies of its picture only as surely as the picture does, so only the
        // pair itself counts.
        let sure = |m: &&Match| match m.how {
            How::Fingerprint | How::SameSecond => true,
            How::LinedUp => false,
            How::Raw => cluster
                .raw_pairs
                .iter()
                .any(|&(raw, picture)| ordered(raw, picture) == (m.a, m.b)),
        };
        let surer = cluster.matches.iter().filter(sure).filter_map(|m| place(m.a).zip(place(m.b)));
        let whole = hanging_together(cluster.photos.len(), surer);
        if whole.first().map(Vec::len) != Some(cluster.photos.len()) {
            out.push(Uncertain::LinedUp);
        }
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_protocol::{ContentHash, LocalDateTime};

    const JPEG: &str = "image/jpeg";
    const DNG: &str = "image/x-adobe-dng";

    /// A JPEG of 4000 by 3000 pixels that records nothing.
    fn photo(id: &str) -> SimilarPhoto {
        SimilarPhoto {
            asset_id: id.into(),
            content_hash: ContentHash::from_bytes(&[0; 32]),
            orientation: None,
            mime: JPEG.into(),
            bytes: 1000,
            size: Some((4000, 3000)),
            taken: None,
            camera: None,
            name: None,
            has_position: false,
            has_video: false,
            imported_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    /// `photo` taken this many seconds after ten o'clock.
    fn at(id: &str, seconds: u32) -> SimilarPhoto {
        let local = LocalDateTime::new(2020, 5, 1, 10 + seconds / 3600, seconds / 60 % 60, seconds % 60).unwrap();
        SimilarPhoto {
            taken: Some(Taken { local, offset_min: None }),
            ..photo(id)
        }
    }

    fn by_camera(photo: SimilarPhoto, model: &str) -> SimilarPhoto {
        SimilarPhoto {
            camera: Some(("Acme".into(), model.into())),
            ..photo
        }
    }

    fn smaller(photo: SimilarPhoto) -> SimilarPhoto {
        SimilarPhoto {
            size: Some((2000, 1500)),
            ..photo
        }
    }

    /// A file of a camera, as a RAW or a JPEG by the ending of its name.
    fn file(id: &str, seconds: u32, name: &str) -> SimilarPhoto {
        SimilarPhoto {
            mime: if name.ends_with(".dng") { DNG } else { JPEG }.into(),
            name: Some(name.into()),
            ..by_camera(at(id, seconds), "One")
        }
    }

    fn fingerprint(a: usize, b: usize) -> Pair {
        Pair {
            a,
            b,
            by: By::Fingerprint,
        }
    }

    fn lined_up(a: usize, b: usize) -> Pair {
        Pair {
            a,
            b,
            by: By::LinedUp(Whole::First),
        }
    }

    fn hows(cluster: &Cluster) -> Vec<(usize, usize, How)> {
        cluster.matches.iter().map(|m| (m.a, m.b, m.how)).collect()
    }

    fn members(clusters: &[Cluster]) -> Vec<Vec<usize>> {
        clusters.iter().map(|c| c.photos.clone()).collect()
    }

    fn all_near(count: usize) -> HashSet<(usize, usize)> {
        (0..count).flat_map(|a| (a + 1..count).map(move |b| (a, b))).collect()
    }

    fn set(assets: &[&str]) -> Distinct {
        Distinct {
            distinct_id: assets.concat(),
            seq: 1,
            at: "2026-01-01T00:00:00Z".into(),
            actor: "user:a".into(),
            assets: assets.iter().map(|a| a.to_string()).collect(),
        }
    }

    #[test]
    fn two_alike_shots_seconds_apart_are_no_copies() {
        for apart in [1, 60] {
            let photos = [at("A", 0), at("B", apart)];
            assert_eq!(times(&photos[0], &photos[1]), Times::TwoShots);
            assert!(copies(&photos, &[fingerprint(0, 1), lined_up(0, 1)], &[]).is_empty());
        }
    }

    #[test]
    fn two_alike_of_one_second_and_size_are_less_certain() {
        let photos = [at("A", 0), at("B", 0)];
        assert_eq!(times(&photos[0], &photos[1]), Times::SameSecond);
        let found = copies(&photos, &[fingerprint(0, 1)], &[]);
        assert_eq!(hows(&found[0]), [(0, 1, How::SameSecond)]);
        assert_eq!(uncertain(&found[0], &[], true), [Uncertain::SameSecond]);
    }

    #[test]
    fn a_resized_copy_with_the_same_time_is_a_copy() {
        let photos = [at("A", 0), smaller(at("B", 0))];
        assert_eq!(times(&photos[0], &photos[1]), Times::Open);
        let found = copies(&photos, &[fingerprint(0, 1)], &[]);
        assert_eq!(hows(&found[0]), [(0, 1, How::Fingerprint)]);
        assert!(uncertain(&found[0], &[], true).is_empty());
    }

    #[test]
    fn times_whole_quarter_hours_apart_can_be_copies() {
        let one = |seconds| by_camera(at("A", seconds), "One");
        for apart in [900, 3600, 5400] {
            assert_eq!(times(&one(0), &one(apart)), Times::Open, "{apart}");
        }
        for apart in [61, 899, 901, 3601] {
            assert_eq!(times(&one(0), &one(apart)), Times::TwoShots, "{apart}");
        }
    }

    #[test]
    fn two_cameras_an_hour_apart_go_by_the_picture() {
        let one = by_camera(at("A", 0), "One");
        for other in [by_camera(at("B", 3601), "Two"), at("B", 3601)] {
            assert_eq!(times(&one, &other), Times::Open);
        }
        assert_eq!(times(&one, &photo("B")), Times::Open, "one has no time");
    }

    #[test]
    fn a_time_with_an_offset_is_compared_with_one_without() {
        let offset = |seconds, offset_min| {
            let mut photo = at("A", seconds);
            photo.taken.as_mut().unwrap().offset_min = offset_min;
            photo
        };
        // Two instants: the same second, read on clocks an hour apart.
        assert_eq!(times(&offset(0, Some(0)), &offset(3600, Some(60))), Times::SameSecond);
        // One offset alone says nothing of the other reading, so the readings are compared.
        assert_eq!(times(&offset(0, Some(60)), &offset(30, None)), Times::TwoShots);
        assert_eq!(times(&offset(0, None), &offset(0, Some(-300))), Times::SameSecond);
    }

    #[test]
    fn a_burst_of_raw_and_jpeg_is_one_pair_for_each_shot() {
        let photos = [
            file("A", 0, "IMG_1.JPG"),
            file("B", 0, "IMG_2.JPG"),
            file("C", 0, "IMG_3.JPG"),
            file("D", 0, "img_3.dng"),
            file("E", 0, "img_1.dng"),
            file("F", 0, "img_2.dng"),
            smaller(file("0", 0, "IMG_1.jpeg")),
        ];
        let raws = raw_pairs(&photos);
        assert_eq!(raws, [(3, 2), (4, 0), (5, 1)]);
        let found = copies(&photos, &[], &raws);
        assert_eq!(members(&found), [[0, 4], [1, 5], [2, 3]]);
        assert_eq!(found[0].raw_pairs, [(4, 0)]);
        assert_eq!(uncertain(&found[0], &[], true), [Uncertain::RawPair]);
    }

    #[test]
    fn a_raw_without_a_name_or_a_time_is_in_no_pair() {
        let picture = file("A", 0, "IMG_1.JPG");
        let raw = file("B", 0, "IMG_1.dng");
        assert_eq!(raw_pairs(&[picture.clone(), raw.clone()]), [(1, 0)]);
        let lacking = [
            SimilarPhoto {
                name: None,
                ..raw.clone()
            },
            SimilarPhoto {
                taken: None,
                ..raw.clone()
            },
            SimilarPhoto {
                camera: None,
                ..raw.clone()
            },
            by_camera(raw.clone(), "Two"),
            file("B", 1, "IMG_1.dng"),
        ];
        for other in lacking {
            assert!(raw_pairs(&[picture.clone(), other]).is_empty());
        }
    }

    #[test]
    fn a_raw_does_not_match_the_jpeg_of_another_shot() {
        let photos = [file("A", 0, "IMG_1.dng"), file("B", 0, "IMG_2.JPG")];
        assert!(raw_pairs(&photos).is_empty());
        assert!(copies(&photos, &[fingerprint(0, 1), lined_up(0, 1)], &[]).is_empty());
    }

    #[test]
    fn a_raw_matches_the_copies_of_its_jpeg() {
        let photos = [
            file("A", 0, "IMG_1.dng"),
            file("B", 0, "IMG_1.JPG"),
            smaller(photo("C")),
            // The next shot of the same second.
            file("D", 0, "IMG_2.JPG"),
        ];
        let found = copies(&photos, &[fingerprint(1, 2), fingerprint(1, 3)], &raw_pairs(&photos));
        assert_eq!(
            hows(&found[0]),
            [
                (0, 1, How::Raw),
                (0, 2, How::Raw),
                (1, 2, How::Fingerprint),
                (1, 3, How::SameSecond),
            ]
        );
    }

    #[test]
    fn a_crop_of_the_picture_of_a_raw_is_less_certain() {
        let photos = [file("A", 0, "IMG_1.dng"), file("B", 0, "IMG_1.JPG"), photo("C")];
        let raws = raw_pairs(&photos);
        let crop = copies(&photos, &[lined_up(1, 2)], &raws);
        assert_eq!(hows(&crop[0]), [(0, 1, How::Raw), (0, 2, How::Raw), (1, 2, How::LinedUp)]);
        assert_eq!(uncertain(&crop[0], &[], true), [Uncertain::LinedUp, Uncertain::RawPair]);
        let copy = copies(&photos, &[fingerprint(1, 2)], &raws);
        assert_eq!(uncertain(&copy[0], &[], true), [Uncertain::RawPair]);
    }

    #[test]
    fn names_of_a_pixel_phone_are_a_pair() {
        let photos = [
            file("A", 0, "PXL_1.RAW-02.ORIGINAL.dng"),
            file("B", 0, "PXL_1.RAW-01.COVER.jpg"),
        ];
        assert_eq!(raw_pairs(&photos), [(0, 1)]);
    }

    #[test]
    fn a_group_says_which_of_its_photos_match() {
        let photos = [photo("A"), photo("B"), photo("C"), photo("D"), photo("E")];
        let found = copies(&photos, &[lined_up(1, 2), fingerprint(0, 1), lined_up(0, 1)], &[]);
        assert_eq!(members(&found), [[0, 1, 2]]);
        assert_eq!(hows(&found[0]), [(0, 1, How::Fingerprint), (1, 2, How::LinedUp)]);
        assert_eq!(found[0].matches[1].whole, Whole::First);
        // The third hangs on by lining up alone.
        assert_eq!(uncertain(&found[0], &[], true), [Uncertain::LinedUp]);
        let surer = copies(&photos, &[fingerprint(0, 1), fingerprint(1, 2), lined_up(0, 2)], &[]);
        assert!(uncertain(&surer[0], &[], true).is_empty());
    }

    #[test]
    fn the_groups_are_the_same_each_time() {
        let photos: Vec<SimilarPhoto> = ["A", "B", "C", "D", "E", "F", "G"].map(photo).into();
        let mut pairs = vec![
            fingerprint(4, 6),
            lined_up(2, 5),
            fingerprint(0, 3),
            lined_up(3, 5),
            lined_up(0, 3),
            fingerprint(1, 4),
        ];
        let first = copies(&photos, &pairs, &[]);
        assert_eq!(members(&first), [vec![0, 2, 3, 5], vec![1, 4, 6]]);
        for _ in 0..pairs.len() {
            pairs.rotate_left(1);
            assert_eq!(copies(&photos, &pairs, &[]), first);
            pairs.reverse();
            assert_eq!(copies(&photos, &pairs, &[]), first);
        }
    }

    #[test]
    fn a_long_burst_is_not_one_endless_group() {
        // The places are not in the order of the times.
        let photos = [at("A", 100), at("B", 0), at("C", 150), at("D", 40), at("E", 80)];
        let found = shots(&photos, &all_near(5), &[]);
        assert_eq!(members(&found), [[0, 4], [1, 3]]);
        assert!(found.iter().all(|c| c.kind == Kind::Shots && c.matches.is_empty()));
        // One that is not like the first does not join, however like the others it is.
        let photos = [at("A", 0), at("B", 10), at("C", 20)];
        let near = HashSet::from([(0, 2), (1, 2)]);
        assert_eq!(members(&shots(&photos, &near, &[])), [[0, 2]]);
    }

    #[test]
    fn a_photo_without_a_time_is_in_no_similar_shots() {
        let photos = [photo("A"), at("B", 0), at("C", 5)];
        assert_eq!(members(&shots(&photos, &all_near(3), &[])), [[1, 2]]);
        assert!(shots(&photos[..2], &all_near(2), &[]).is_empty());
    }

    #[test]
    fn copies_count_once_among_similar_shots() {
        // The second and third are copies, of which the third is the earlier by its id.
        let photos = [at("A", 0), at("C", 10), smaller(at("B", 10)), photo("D")];
        let copied = copies(&photos, &[fingerprint(1, 2), fingerprint(2, 3)], &[]);
        assert_eq!(members(&copied), [[1, 2, 3]]);
        assert_eq!(members(&shots(&photos, &all_near(4), &copied)), [[0, 2]]);
    }

    #[test]
    fn a_third_copy_is_asked_about() {
        let sets = [set(&["A", "B"])];
        assert!(is_settled(&["A", "B"], &sets));
        assert!(!is_settled(&["A", "B", "C"], &sets));
        assert_eq!(kept_with(&["C", "B", "A"], &sets), [(1, 2)]);
        let photos = [photo("A"), photo("B"), photo("C")];
        let found = copies(&photos, &[fingerprint(0, 1), fingerprint(1, 2)], &[]);
        let kept = kept_with(&["A", "B", "C"], &sets);
        assert_eq!(uncertain(&found[0], &kept, true), [Uncertain::KeptBefore]);
    }

    #[test]
    fn two_decisions_can_settle_a_group_only_when_every_two_are_held() {
        let ids = ["A", "B", "C"];
        let two = [set(&["A", "B"]), set(&["B", "C"])];
        assert!(!is_settled(&ids, &two));
        assert_eq!(kept_with(&ids, &two), [(0, 1), (1, 2)]);
        let three = [set(&["A", "B"]), set(&["B", "C"]), set(&["A", "C", "X"])];
        assert!(is_settled(&ids, &three));
    }
}
