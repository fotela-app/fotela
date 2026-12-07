//! Landing recorded decisions on the faces found now (decision 8): a decision
//! names its face by asset and box, never by a model's identifier, so after a
//! model change it goes to the face whose box overlaps its box most.

use super::Detected;
use fotela_index::{FaceDecision, FaceDecisions};
use fotela_protocol::journal::{FaceBox, FaceRef};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// The recorded decisions, each on the face found now that it names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attached {
    /// (the face found, the decision as recorded), in (face, person) order.
    /// A face takes at most one decision per person.
    pub decisions: Vec<(FaceRef, FaceDecision)>,
    /// (the face found, the ignored box as recorded), in face order. A face
    /// takes at most one ignored box.
    pub ignored: Vec<(FaceRef, FaceRef)>,
    /// (the face found, the skipped box as recorded), in face order, landed
    /// as ignored boxes are.
    pub skipped: Vec<(FaceRef, FaceRef)>,
    /// What landed on no face, as recorded.
    pub unmatched: FaceDecisions,
}

/// Lands each recorded decision, each ignored box and each skipped box, on the face of
/// `detected` on the same asset whose box overlaps it most, if their
/// intersection over union is at least one half. A face takes one box per
/// person (and one ignored box, and one skipped box) at most: of the boxes that land on it, the one
/// overlapping it most keeps it. The others land nowhere, never on a face
/// they overlap less, and are returned in [`Attached::unmatched`].
pub fn attach(detected: &[Detected], recorded: &FaceDecisions) -> Attached {
    let mut found: BTreeMap<&str, Vec<FaceBox>> = BTreeMap::new();
    for d in detected {
        found.entry(d.face.asset.as_str()).or_default().push(d.face.face_box);
    }
    for boxes in found.values_mut() {
        boxes.sort_unstable();
        boxes.dedup();
    }
    let on = |asset: &str| found.get(asset).map_or(&[][..], Vec::as_slice);
    let mut out = Attached::default();

    let mut decisions: Vec<&FaceDecision> = recorded.decisions.iter().collect();
    decisions.sort_by(|a, b| (&a.face.asset, &a.person_id, a.face.face_box).cmp(&(&b.face.asset, &b.person_id, b.face.face_box)));
    for same in decisions.chunk_by(|a, b| a.face.asset == b.face.asset && a.person_id == b.person_id) {
        let boxes: Vec<FaceBox> = same.iter().map(|d| d.face.face_box).collect();
        let faces = on(&same[0].face.asset);
        for (d, landed) in same.iter().zip(pair(&boxes, faces)) {
            match landed {
                Some(f) => out.decisions.push((at(&d.face.asset, faces[f]), (*d).clone())),
                None => out.unmatched.decisions.push((*d).clone()),
            }
        }
    }

    let lands = |recorded: &[FaceRef], landed_on: &mut Vec<(FaceRef, FaceRef)>, nowhere: &mut Vec<FaceRef>| {
        let mut boxes: Vec<&FaceRef> = recorded.iter().collect();
        boxes.sort_by(|a, b| (&a.asset, a.face_box).cmp(&(&b.asset, b.face_box)));
        for same in boxes.chunk_by(|a, b| a.asset == b.asset) {
            let these: Vec<FaceBox> = same.iter().map(|r| r.face_box).collect();
            let faces = on(&same[0].asset);
            for (r, landed) in same.iter().zip(pair(&these, faces)) {
                match landed {
                    Some(f) => landed_on.push((at(&r.asset, faces[f]), (*r).clone())),
                    None => nowhere.push((*r).clone()),
                }
            }
        }
        landed_on.sort_by(|(a, _), (b, _)| (&a.asset, a.face_box).cmp(&(&b.asset, b.face_box)));
    };
    lands(&recorded.ignored, &mut out.ignored, &mut out.unmatched.ignored);
    lands(&recorded.skipped, &mut out.skipped, &mut out.unmatched.skipped);

    out.decisions
        .sort_by(|(fa, a), (fb, b)| (&fa.asset, fa.face_box, &a.person_id).cmp(&(&fb.asset, fb.face_box, &b.person_id)));
    out.unmatched
        .decisions
        .sort_by(|a, b| (&a.face.asset, a.face.face_box, &a.person_id).cmp(&(&b.face.asset, b.face.face_box, &b.person_id)));
    out
}

fn at(asset: &str, face_box: FaceBox) -> FaceRef {
    FaceRef {
        asset: asset.to_owned(),
        face_box,
    }
}

/// Which of `found` each of `recorded` lands on: the one it overlaps most, by
/// at least one half, unless another recorded box overlaps that one more.
/// Both lists are sorted, and the earlier box wins a tie.
fn pair(recorded: &[FaceBox], found: &[FaceBox]) -> Vec<Option<usize>> {
    let mut holder: Vec<Option<(Overlap, usize)>> = vec![None; found.len()];
    for (r, &a) in recorded.iter().enumerate() {
        let best = found
            .iter()
            .enumerate()
            .map(|(f, &b)| (Overlap::of(a, b), f))
            .filter(|(o, _)| o.at_least_half())
            .max_by(|(x, fx), (y, fy)| x.compare(*y).then(fy.cmp(fx)));
        if let Some((o, f)) = best
            && holder[f].is_none_or(|(held, _)| o.compare(held) == Ordering::Greater)
        {
            holder[f] = Some((o, r));
        }
    }
    let mut landed = vec![None; recorded.len()];
    for (f, held) in holder.into_iter().enumerate() {
        if let Some((_, r)) = held {
            landed[r] = Some(f);
        }
    }
    landed
}

/// Intersection over union as an exact fraction of areas in square units.
#[derive(Clone, Copy)]
struct Overlap {
    intersection: u64,
    union: u64,
}

impl Overlap {
    fn of(a: FaceBox, b: FaceBox) -> Self {
        let [ax, ay, aw, ah] = <[u16; 4]>::from(a).map(u64::from);
        let [bx, by, bw, bh] = <[u16; 4]>::from(b).map(u64::from);
        let side = |a0: u64, alen: u64, b0: u64, blen: u64| (a0 + alen).min(b0 + blen).saturating_sub(a0.max(b0));
        let intersection = side(ax, aw, bx, bw) * side(ay, ah, by, bh);
        Overlap {
            intersection,
            union: aw * ah + bw * bh - intersection,
        }
    }

    fn at_least_half(self) -> bool {
        2 * self.intersection >= self.union
    }

    fn compare(self, other: Overlap) -> Ordering {
        (self.intersection * other.union).cmp(&(other.intersection * self.union))
    }
}
