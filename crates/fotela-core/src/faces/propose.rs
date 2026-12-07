//! A library's proposal: what the decisions say about each face, the quality
//! filter, suggestions, groups and the collapse guard (decision 5).

use super::cluster::cluster;
use super::suggest::{Person, suggest};
use super::vectors::{Matrix, by_similarity, in_blocks, nearest};
use super::{ALIKE_AT_MOST, Asked, Attached, Detected, Group, Params, Proposal, Reason, Scored, SetAside, Suggestion};
use fotela_index::Verdict;
use fotela_protocol::journal::{FaceBox, FaceRef};
use std::collections::{BTreeMap, BTreeSet};

/// What people decided about one face found.
#[derive(Default)]
struct Decided<'a> {
    assigned: Vec<&'a str>,
    rejected: Vec<&'a str>,
    ignored: bool,
}

/// A face that takes part, one row of the matrix.
struct Row<'a> {
    face: &'a FaceRef,
    asset: u32,
    captured: Option<i64>,
}

/// What to ask about the faces of one library, given what [`attach`]
/// made of its decisions; see [`Proposal`].
///
/// - A face somebody ignored takes no part, and an assigned face is never
///   asked about again. A face assigned to one person is one of their
///   references if it passes the quality filter; a face assigned to several
///   is nobody's. The filter sets aside the faces nobody decided about that
///   fail it.
/// - A face is suggested for at most one person, never one it was rejected
///   for or who has another face of its asset, nor one whose rejected faces
///   it is more like than their references; and a person is suggested at
///   most one face per asset, the most similar. A face rejected for a person
///   counts against them only if it takes part (passes the filter, is not
///   ignored).
/// - A person's suggested faces near-identical to a more similar one
///   ([`Params::alike`]) are asked about with it, in one question.
/// - The faces left are grouped; a group never holds two faces of one asset.
/// - A person's suggestions, or a group, whose vectors barely differ, and a
///   group holding too large a share of the faces taking part, are set aside
///   instead of offered (Immich issues #12450 and #25546).
///
/// [`attach`]: super::attach
pub fn propose(detected: &[Detected], attached: &Attached, p: &Params) -> Proposal {
    let mut decided: BTreeMap<(&str, FaceBox), Decided> = BTreeMap::new();
    let mut assigned_on: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (face, d) in &attached.decisions {
        let entry = decided.entry(key(face)).or_default();
        match d.verdict {
            Verdict::Assign => {
                entry.assigned.push(&d.person_id);
                assigned_on.insert((&face.asset, &d.person_id));
            }
            Verdict::Reject => entry.rejected.push(&d.person_id),
        }
    }
    for (face, _) in &attached.ignored {
        decided.entry(key(face)).or_default().ignored = true;
    }

    let mut order: Vec<&Detected> = detected.iter().collect();
    order.sort_by(|a, b| key(&a.face).cmp(&key(&b.face)));
    let mut m = Matrix::new(p.dimension);
    let mut rows: Vec<Row> = Vec::new();
    let mut references: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    let mut rejected: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    let mut candidates: Vec<(u32, &[&str])> = Vec::new();
    let mut set_aside: Vec<SetAside> = Vec::new();
    let (mut asset, mut last) = (0u32, None);
    let none = Decided::default();
    for same in order.chunk_by(|a, b| a.face == b.face) {
        let d = same[0];
        if last != Some(d.face.asset.as_str()) {
            asset += 1;
            last = Some(&d.face.asset);
        }
        let decision = decided.get(&key(&d.face)).unwrap_or(&none);
        if decision.ignored {
            continue;
        }
        let quality = if same.len() > 1 {
            Some(Reason::SameBox)
        } else if !m.usable(&d.vector) {
            Some(Reason::Vector)
        } else {
            p.unclear(d)
        };
        match (quality, decision.assigned.as_slice()) {
            (None, assigned) => {
                let row = rows.len() as u32;
                m.push(&d.vector);
                rows.push(Row {
                    face: &d.face,
                    asset,
                    captured: d.captured,
                });
                for &person in &decision.rejected {
                    rejected.entry(person).or_default().push(row);
                }
                match assigned {
                    [] => candidates.push((row, &decision.rejected)),
                    [one] => references.entry(one).or_default().push(row),
                    _ => {}
                }
            }
            (Some(reason), []) => set_aside.push(SetAside {
                face: d.face.clone(),
                reason,
            }),
            (Some(_), _) => {}
        }
    }

    let persons: Vec<Person> = references
        .iter()
        .map(|(id, refs)| {
            let against = rejected.get(id).cloned().unwrap_or_default();
            Person::new(id, refs.iter().map(|&r| (r, rows[r as usize].captured)), against)
        })
        .collect();
    let picks: Vec<Option<(usize, f32)>> = in_blocks(candidates.len(), 64, |range| {
        range
            .map(|c| {
                let (row, rejected) = candidates[c];
                let r = &rows[row as usize];
                let ruled_out =
                    |person: &str| rejected.contains(&person) || assigned_on.contains(&(r.face.asset.as_str(), person));
                suggest(&m, &persons, row, r.captured, ruled_out, p)
            })
            .collect()
    });
    // (person, asset, similarity, row), the most similar face of each asset kept.
    let mut picked: Vec<(usize, u32, f32, u32)> = candidates
        .iter()
        .zip(&picks)
        .filter_map(|(&(row, _), pick)| pick.map(|(person, s)| (person, rows[row as usize].asset, s, row)))
        .collect();
    picked.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(by_similarity((a.2, a.3), (b.2, b.3))));
    picked.dedup_by_key(|&mut (person, asset, _, _)| (person, asset));

    let mut asked: BTreeSet<u32> = BTreeSet::new();
    let mut suggestions = Vec::new();
    for same in picked.chunk_by(|a, b| a.0 == b.0) {
        let mut faces: Vec<(f32, u32)> = same.iter().map(|&(_, _, s, row)| (s, row)).collect();
        let mut members: Vec<u32> = faces.iter().map(|&(_, row)| row).collect();
        members.sort_unstable();
        asked.extend(&members);
        if near_identical(&m, &members, p) {
            set_aside.extend(members.iter().map(|&r| aside(&rows, r, Reason::NearIdentical)));
            continue;
        }
        faces.sort_by(|&a, &b| by_similarity(a, b));
        suggestions.push(Suggestion {
            person_id: persons[same[0].0].id.to_owned(),
            faces: bundled(&m, &rows, &faces, p),
        });
    }

    let pool: Vec<u32> = candidates
        .iter()
        .map(|&(row, _)| row)
        .filter(|row| !asked.contains(row))
        .collect();
    let pool_assets: Vec<u32> = pool.iter().map(|&row| rows[row as usize].asset).collect();
    let mut found = cluster(&m, &pool, &pool_assets, p);
    found.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    let mut groups = Vec::new();
    for members in found {
        let cohesion = m.cohesion(&members);
        let share = members.len() as f64 > f64::from(p.collapse_share) * m.len() as f64;
        let reason = if near_identical(&m, &members, p) {
            Some(Reason::NearIdentical)
        } else if m.len() >= p.collapse_share_from && share {
            Some(Reason::TooLarge)
        } else {
            None
        };
        match reason {
            Some(reason) => set_aside.extend(members.iter().map(|&r| aside(&rows, r, reason))),
            None => groups.push(Group {
                faces: members.iter().map(|&r| rows[r as usize].face.clone()).collect(),
                cohesion,
            }),
        }
    }
    set_aside.sort_by(|a, b| key(&a.face).cmp(&key(&b.face)));

    Proposal {
        suggestions,
        groups,
        set_aside,
        unmatched: attached.unmatched.clone(),
        skipped: attached.skipped.clone(),
    }
}

/// One person's suggested faces (similarity, row), the most similar first,
/// as questions: each face not yet in one asks about itself and the faces
/// after it alike at [`Params::alike`] or more, the most alike first, at most
/// [`ALIKE_AT_MOST`].
fn bundled(m: &Matrix, rows: &[Row], faces: &[(f32, u32)], p: &Params) -> Vec<Asked> {
    let order: Vec<u32> = faces.iter().map(|&(_, row)| row).collect();
    // Twice as many as kept: the nearest may be in an earlier question.
    let near = nearest(m, &order, 2 * ALIKE_AT_MOST, p.alike);
    let mut taken = vec![false; faces.len()];
    let mut out = Vec::new();
    for (i, &(similarity, row)) in faces.iter().enumerate() {
        if taken[i] {
            continue;
        }
        taken[i] = true;
        let mut alike = Vec::new();
        for &(_, j) in &near[i] {
            let j = j as usize;
            if alike.len() == ALIKE_AT_MOST {
                break;
            }
            if !taken[j] {
                taken[j] = true;
                alike.push(Scored {
                    face: rows[faces[j].1 as usize].face.clone(),
                    similarity: faces[j].0,
                });
            }
        }
        out.push(Asked {
            face: rows[row as usize].face.clone(),
            similarity,
            alike,
        });
    }
    out
}

fn key(face: &FaceRef) -> (&str, FaceBox) {
    (&face.asset, face.face_box)
}

fn aside(rows: &[Row], row: u32, reason: Reason) -> SetAside {
    SetAside {
        face: rows[row as usize].face.clone(),
        reason,
    }
}

/// Whether the faces in `rows` barely differ: as many as
/// [`Params::collapse_cohesion_from`] with a mean pairwise similarity above
/// [`Params::collapse_cohesion`].
fn near_identical(m: &Matrix, rows: &[u32], p: &Params) -> bool {
    rows.len() >= p.collapse_cohesion_from && m.cohesion(rows) > p.collapse_cohesion
}
