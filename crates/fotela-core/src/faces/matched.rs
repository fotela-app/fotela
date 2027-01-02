//! What of a proposal is stored as matched, and what of that changed.

use super::{FaceDecisions, Proposal};
use fotela_index::FaceMatch;
use fotela_protocol::journal::FaceRef;
use std::collections::{HashMap, HashSet};

/// A stored similarity that moved by less than this (in millionths) is left: every face named
/// moves those of many others a little, and only the order of a page comes from it.
const MOVED: u32 = 10_000;

/// The faces that count as a named person's without anyone having said so: those suggested for
/// them, less those somebody skipped, who asked to be asked again.
pub fn matches(proposal: &Proposal, recorded: &FaceDecisions) -> Vec<FaceMatch> {
    let skipped: HashSet<&FaceRef> = (recorded.skipped.iter())
        .chain(proposal.skipped.iter().map(|(found, _)| found))
        .collect();
    let mut out = Vec::new();
    for s in &proposal.suggestions {
        for a in &s.faces {
            let alike = a.alike.iter().map(|x| (&x.face, x.similarity));
            for (face, similarity) in std::iter::once((&a.face, a.similarity)).chain(alike) {
                if !skipped.contains(face) {
                    out.push(FaceMatch {
                        face: face.clone(),
                        person_id: s.person_id.clone(),
                        similarity: (similarity.clamp(0.0, 1.0) * 1_000_000.0).round() as u32,
                    });
                }
            }
        }
    }
    out
}

/// What to write so that what is stored is what matches now.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Difference {
    pub gone: Vec<FaceRef>,
    pub found: Vec<FaceMatch>,
}

/// From what is `stored` to `now`. A face with a decision of its own (`recorded`) keeps its match,
/// which counts for nothing meanwhile: taken back, the face is theirs again at once. A photo `not_looked_at` yet keeps what is stored for it: another
/// face model takes hours to look at a library, and nobody leaves a person's page meanwhile.
pub fn difference(
    stored: &[FaceMatch],
    now: Vec<FaceMatch>,
    recorded: &FaceDecisions,
    not_looked_at: &HashSet<&str>,
) -> Difference {
    let decided: HashSet<&FaceRef> = (recorded.decisions.iter().map(|d| &d.face))
        .chain(&recorded.ignored)
        .chain(&recorded.skipped)
        .collect();
    let kept: HashMap<&FaceRef, &FaceMatch> = stored.iter().map(|m| (&m.face, m)).collect();
    let wanted: HashSet<FaceRef> = now.iter().map(|m| m.face.clone()).collect();
    Difference {
        gone: stored
            .iter()
            .filter(|m| !wanted.contains(&m.face) && !decided.contains(&m.face))
            .filter(|m| !not_looked_at.contains(m.face.asset.as_str()))
            .map(|m| m.face.clone())
            .collect(),
        found: now
            .into_iter()
            .filter(|m| {
                kept.get(&m.face)
                    .is_none_or(|k| k.person_id != m.person_id || k.similarity.abs_diff(m.similarity) >= MOVED)
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faces::{Asked, FaceDecision, Scored, Suggestion, Verdict};
    use fotela_protocol::journal::FaceBox;

    fn face(asset: &str) -> FaceRef {
        FaceRef {
            asset: asset.into(),
            face_box: FaceBox::new(0, 0, 1000, 1000).unwrap(),
        }
    }

    fn matched(asset: &str, person: &str, similarity: u32) -> FaceMatch {
        FaceMatch {
            face: face(asset),
            person_id: person.into(),
            similarity,
        }
    }

    #[test]
    fn every_face_suggested_is_matched_but_those_skipped() {
        let scored = |asset: &str| Scored {
            face: face(asset),
            similarity: 0.75,
        };
        let asked = |asset: &str, alike: Vec<Scored>| Asked {
            face: face(asset),
            similarity: 0.8,
            alike,
        };
        let proposal = Proposal {
            suggestions: vec![Suggestion {
                person_id: "mum".into(),
                faces: vec![
                    asked("a", vec![scored("b"), scored("later")]),
                    asked("landed", vec![scored("c")]),
                ],
            }],
            // Skipped under another model, and landed on a face found now.
            skipped: vec![(face("landed"), face("before"))],
            ..Proposal::default()
        };
        let recorded = FaceDecisions {
            skipped: vec![face("later")],
            ..FaceDecisions::default()
        };
        assert_eq!(
            matches(&proposal, &recorded),
            [
                matched("a", "mum", 800_000),
                matched("b", "mum", 750_000),
                matched("c", "mum", 750_000)
            ]
        );
    }

    #[test]
    fn only_what_changed_is_written_and_a_match_waits_for_its_photo_to_be_looked_at_or_its_decision_taken_back() {
        let stored = [
            matched("same", "mum", 600_000),
            matched("other person", "mum", 600_000),
            matched("more alike", "mum", 600_000),
            matched("no longer", "mum", 600_000),
            matched("waits", "mum", 600_000),
            matched("said not to be her", "mum", 600_000),
        ];
        let recorded = FaceDecisions {
            decisions: vec![FaceDecision {
                face: face("said not to be her"),
                person_id: "mum".into(),
                verdict: Verdict::Reject,
            }],
            ..FaceDecisions::default()
        };
        let now = vec![
            matched("same", "mum", 604_000),
            matched("other person", "dad", 600_000),
            matched("more alike", "mum", 700_000),
            matched("new", "mum", 600_000),
        ];
        let d = difference(&stored, now, &recorded, &HashSet::from(["waits"]));
        assert_eq!(d.gone, [face("no longer")]);
        let written: Vec<&str> = d.found.iter().map(|m| m.face.asset.as_str()).collect();
        assert_eq!(written, ["other person", "more alike", "new"]);
    }
}
