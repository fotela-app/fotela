//! Face proposals (the face-clustering change, decisions 1, 5, 6 and 8): a
//! proposal never contradicts a decision, is the same for the same input in
//! any order, and finds synthetic identities that are well apart.
//!
//! A synthetic identity is a random unit centre, and its faces are the
//! centre plus noise, so that two faces of one identity have a similarity of
//! about 0.7 at any dimension, and two of different identities about 0 with a
//! spread of 1/sqrt(dimension).

use fotela_core::faces::{ALIKE_AT_MOST, Asked, Detected, FaceState, Params, Proposal, Reason, attach, propose, shown_faces};
use fotela_index::{FaceDecision, FaceDecisions, Verdict};
use fotela_protocol::journal::{FaceBox, FaceRef};
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn uniform(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        let (u, v) = (self.uniform().max(f64::MIN_POSITIVE), self.uniform());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

fn unit(v: Vec<f64>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.into_iter().map(|x| (x / n) as f32).collect()
}

fn centre(rng: &mut Rng, dim: usize) -> Vec<f32> {
    unit((0..dim).map(|_| rng.gauss()).collect())
}

/// `centre` plus noise of length about `noise`: two such vectors of one centre
/// have a similarity of about 1 / (1 + noise^2).
fn around(rng: &mut Rng, centre: &[f32], noise: f64) -> Vec<f32> {
    let per = noise / (centre.len() as f64).sqrt();
    unit(centre.iter().map(|&c| f64::from(c) + per * rng.gauss()).collect())
}

/// The noise that gives two faces of one identity a similarity of about 0.7.
const NOISE: f64 = 0.65;

fn bx(x: u16, y: u16, w: u16, h: u16) -> FaceBox {
    FaceBox::new(x, y, w, h).unwrap()
}

fn face(asset: &str, b: FaceBox) -> FaceRef {
    FaceRef {
        asset: asset.into(),
        face_box: b,
    }
}

/// Where the `slot`th face of an asset is: side by side, far enough apart
/// that a box moved a little overlaps no other face.
fn slot(slot: usize) -> FaceBox {
    bx(100 + 2400 * slot as u16, 1000, 2000, 2400)
}

fn detected(asset: &str, b: FaceBox, vector: Vec<f32>) -> Detected {
    Detected {
        face: face(asset, b),
        vector,
        score: 0.97,
        short_side_px: 160,
        share: Some(0.1),
        captured: None,
    }
}

type Key = (String, FaceBox);

fn key(f: &FaceRef) -> Key {
    (f.asset.clone(), f.face_box)
}

fn decision(f: FaceRef, person: &str, verdict: Verdict) -> FaceDecision {
    FaceDecision {
        face: f,
        person_id: person.into(),
        verdict,
    }
}

fn sface() -> Params {
    Params::for_model("sface").unwrap()
}

/// A library: assets of one to four faces, each face knowing its identity.
struct Library {
    detected: Vec<Detected>,
    who: BTreeMap<Key, usize>,
}

impl Library {
    /// `faces` faces of `identities` identities (some far more often than
    /// others), on assets of one to four faces each, of different identities
    /// unless `mirrors`.
    fn random(rng: &mut Rng, dim: usize, identities: usize, faces: usize, mirrors: bool) -> Self {
        let centres: Vec<Vec<f32>> = (0..identities).map(|_| centre(rng, dim)).collect();
        let mut lib = Library {
            detected: Vec::new(),
            who: BTreeMap::new(),
        };
        let mut asset = 0;
        while lib.detected.len() < faces {
            asset += 1;
            let name = format!("A{asset:06}");
            let mut on: Vec<usize> = Vec::new();
            for _ in 0..1 + rng.below(4) {
                let up_to = rng.below(identities) + 1;
                let id = rng.below(up_to);
                // Now and then one person twice, as in a mirror: the
                // vectors say "same", the asset says "two people".
                if !on.contains(&id) || mirrors && rng.chance(15) {
                    on.push(id);
                }
            }
            for (s, &id) in on.iter().enumerate() {
                let mut d = detected(&name, slot(s), around(rng, &centres[id], NOISE));
                d.captured = Some(asset as i64 * 3600);
                lib.who.insert(key(&d.face), id);
                lib.detected.push(d);
            }
        }
        lib
    }

    fn of(&self, f: &FaceRef) -> usize {
        self.who[&key(f)]
    }
}

/// What a test's decisions say about each face, kept by the test itself, so
/// that a proposal is checked against the decisions and not against what
/// `attach` made of them.
#[derive(Default)]
struct Oracle {
    assigned: BTreeMap<Key, BTreeSet<String>>,
    rejected: BTreeMap<Key, BTreeSet<String>>,
    ignored: BTreeSet<Key>,
    /// Decisions on boxes no face is near.
    unmatched: FaceDecisions,
}

/// A box moved and resized by up to 100 units, which still overlaps `b` by
/// more than 0.8 and no other face of the asset.
fn jitter(rng: &mut Rng, b: FaceBox) -> FaceBox {
    let [x, y, w, h] = <[u16; 4]>::from(b);
    let d = |rng: &mut Rng| rng.below(201) as i32 - 100;
    let at = |v: u16, by: i32| (i32::from(v) + by) as u16;
    bx(at(x, d(rng)), at(y, d(rng)), at(w, d(rng)), at(h, d(rng)))
}

/// Random decisions on `lib`, some of them on moved boxes, and some on boxes
/// near no face. People are `p0`, `p1`, ... after the identities, and only
/// the first half of the identities are named, so that the rest are grouped;
/// a decision may be wrong, and a person's decision is kept all the same.
fn random_decisions(rng: &mut Rng, lib: &Library, identities: usize) -> (FaceDecisions, Oracle) {
    let mut out = FaceDecisions::default();
    let mut oracle = Oracle::default();
    let person = |id: usize| format!("p{id}");
    let mut done: BTreeSet<Key> = BTreeSet::new();
    for d in &lib.detected {
        let k = key(&d.face);
        // Two detections with one box are one face to a decision.
        if !done.insert(k.clone()) {
            continue;
        }
        let truth = lib.who[&k];
        let mut decided: BTreeSet<String> = BTreeSet::new();
        let mut record = |rng: &mut Rng, p: String, verdict: Verdict, out: &mut FaceDecisions, oracle: &mut Oracle| {
            if !decided.insert(p.clone()) {
                return;
            }
            let b = if rng.chance(50) {
                d.face.face_box
            } else {
                jitter(rng, d.face.face_box)
            };
            let into = match verdict {
                Verdict::Assign => &mut oracle.assigned,
                Verdict::Reject => &mut oracle.rejected,
            };
            into.entry(k.clone()).or_default().insert(p.clone());
            out.decisions.push(decision(face(&d.face.asset, b), &p, verdict));
        };
        if truth < identities / 2 && rng.chance(20) {
            let p = if rng.chance(90) { truth } else { rng.below(identities) };
            record(rng, person(p), Verdict::Assign, &mut out, &mut oracle);
            if rng.chance(5) {
                let other = person(rng.below(identities));
                record(rng, other, Verdict::Assign, &mut out, &mut oracle);
            }
        }
        if rng.chance(10) {
            let other = person(rng.below(identities));
            record(rng, other, Verdict::Reject, &mut out, &mut oracle);
        }
        if rng.chance(4) {
            oracle.ignored.insert(k.clone());
            let b = if rng.chance(50) {
                d.face.face_box
            } else {
                jitter(rng, d.face.face_box)
            };
            out.ignored.push(face(&d.face.asset, b));
        }
        if rng.chance(2) {
            let nowhere = decision(face(&d.face.asset, bx(0, 6500, 3000, 3000)), &person(truth), Verdict::Assign);
            oracle.unmatched.decisions.push(nowhere.clone());
            out.decisions.push(nowhere);
        }
    }
    oracle.unmatched.ignored.push(face("gone", bx(10, 10, 500, 500)));
    out.ignored.push(face("gone", bx(10, 10, 500, 500)));
    oracle
        .unmatched
        .decisions
        .sort_by(|a, b| (&a.face.asset, a.face.face_box, &a.person_id).cmp(&(&b.face.asset, b.face.face_box, &b.person_id)));
    (out, oracle)
}

/// Spoils a few faces the way a detector and a cache can: low scores, small
/// faces, broken vectors and two detections with one box.
fn spoil(rng: &mut Rng, lib: &mut Library) {
    let n = lib.detected.len();
    for i in 0..n {
        let d = &mut lib.detected[i];
        match rng.below(60) {
            0 => d.score = 0.3,
            1 => d.short_side_px = 12,
            2 => d.vector.truncate(5),
            5 => d.share = Some(0.01),
            3 => d.vector[0] = f32::NAN,
            4 => {
                let mut twin = d.clone();
                twin.vector.reverse();
                lib.detected.push(twin);
            }
            _ => {}
        }
    }
}

/// Every way `proposal` contradicts the decisions in `oracle`, or breaks its
/// own rules.
fn violations(proposal: &Proposal, oracle: &Oracle, p: &Params) -> Vec<String> {
    let mut out = Vec::new();
    let assigned = |k: &Key| oracle.assigned.get(k).is_some_and(|s| !s.is_empty());
    let mut seen: BTreeSet<Key> = BTreeSet::new();
    let mut once = |k: &Key, out: &mut Vec<String>| {
        if !seen.insert(k.clone()) {
            out.push(format!("{k:?} is asked about twice"));
        }
    };
    for s in &proposal.suggestions {
        let mut assets = BTreeSet::new();
        for f in s.every_face() {
            let k = key(f);
            once(&k, &mut out);
            if assigned(&k) || oracle.ignored.contains(&k) {
                out.push(format!("{k:?} was decided but is suggested for {}", s.person_id));
            }
            if oracle.rejected.get(&k).is_some_and(|r| r.contains(&s.person_id)) {
                out.push(format!("{k:?} was rejected for {} but is suggested for them", s.person_id));
            }
            let elsewhere = oracle
                .assigned
                .iter()
                .any(|(other, who)| other.0 == k.0 && *other != k && who.contains(&s.person_id));
            if elsewhere {
                out.push(format!(
                    "{k:?} is suggested for {}, who has another face of its asset",
                    s.person_id
                ));
            }
            if !assets.insert(k.0.clone()) {
                out.push(format!("{} is suggested two faces of {}", s.person_id, k.0));
            }
        }
    }
    for g in &proposal.groups {
        if g.faces.len() < p.min_group {
            out.push(format!("a group of {} is offered", g.faces.len()));
        }
        let mut assets = BTreeSet::new();
        for f in &g.faces {
            let k = key(f);
            once(&k, &mut out);
            if assigned(&k) || oracle.ignored.contains(&k) {
                out.push(format!("{k:?} was decided but is in a group"));
            }
            if !assets.insert(k.0.clone()) {
                out.push(format!("a group holds two faces of {}", k.0));
            }
        }
    }
    for s in &proposal.set_aside {
        let k = key(&s.face);
        once(&k, &mut out);
        if assigned(&k) || oracle.ignored.contains(&k) {
            out.push(format!("{k:?} was decided but is set aside"));
        }
    }
    if proposal.unmatched != oracle.unmatched {
        out.push(format!(
            "unmatched decisions differ: {:?} against {:?}",
            proposal.unmatched, oracle.unmatched
        ));
    }
    out
}

fn proposal(lib: &Library, decisions: &FaceDecisions, p: &Params) -> Proposal {
    propose(&lib.detected, &attach(&lib.detected, decisions), p)
}

#[test]
fn no_proposal_contradicts_a_decision_and_any_order_gives_the_same_proposal() {
    let (mut suggested, mut grouped, mut aside, mut decided) = (0, 0, 0, 0);
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (dim, p) = if seed % 4 == 0 {
            (512, Params::for_model("edgeface").unwrap())
        } else {
            (128, sface())
        };
        let identities = 4 + rng.below(16);
        let faces = 120 + rng.below(240);
        let mut lib = Library::random(&mut rng, dim, identities, faces, true);
        spoil(&mut rng, &mut lib);
        let (decisions, oracle) = random_decisions(&mut rng, &lib, identities);
        let first = proposal(&lib, &decisions, &p);
        let bad = violations(&first, &oracle, &p);
        assert!(bad.is_empty(), "seed {seed}: {bad:#?}");
        assert_eq!(proposal(&lib, &decisions, &p), first, "seed {seed}: a second run differs");

        let mut shuffled = Library {
            detected: lib.detected.clone(),
            who: BTreeMap::new(),
        };
        rng.shuffle(&mut shuffled.detected);
        let mut decisions = decisions.clone();
        rng.shuffle(&mut decisions.decisions);
        rng.shuffle(&mut decisions.ignored);
        assert_eq!(
            proposal(&shuffled, &decisions, &p),
            first,
            "seed {seed}: shuffled input gives another proposal"
        );

        suggested += first.suggestions.iter().map(|s| s.every_face().count()).sum::<usize>();
        grouped += first.groups.iter().map(|g| g.faces.len()).sum::<usize>();
        aside += first.set_aside.len();
        decided += oracle.assigned.len() + oracle.rejected.len();
    }
    // The property means something only if the runs made each kind of answer.
    println!("suggested {suggested}, grouped {grouped}, set aside {aside}, faces decided {decided}");
    assert!(suggested > 1000 && grouped > 1000 && aside > 300 && decided > 1000);
}

/// Pairwise precision and recall of `groups` against the identities.
fn pairs(lib: &Library, groups: &[Vec<FaceRef>]) -> (f64, f64) {
    let mut same_in_groups = 0usize;
    let mut in_groups = 0usize;
    for g in groups {
        let mut count: BTreeMap<usize, usize> = BTreeMap::new();
        for f in g {
            *count.entry(lib.of(f)).or_default() += 1;
        }
        same_in_groups += count.values().map(|c| c * (c - 1) / 2).sum::<usize>();
        in_groups += g.len() * (g.len() - 1) / 2;
    }
    let mut per_identity: BTreeMap<usize, usize> = BTreeMap::new();
    for &id in lib.who.values() {
        *per_identity.entry(id).or_default() += 1;
    }
    let same: usize = per_identity.values().map(|c| c * (c - 1) / 2).sum();
    (
        same_in_groups as f64 / in_groups.max(1) as f64,
        same_in_groups as f64 / same.max(1) as f64,
    )
}

#[test]
fn identities_well_apart_are_grouped_with_high_pairwise_precision() {
    for (dim, model) in [(128, "sface"), (512, "edgeface")] {
        let mut rng = Rng(77);
        let lib = Library::random(&mut rng, dim, 20, 600, false);
        let p = Params::for_model(model).unwrap();
        let out = proposal(&lib, &FaceDecisions::default(), &p);
        assert!(out.suggestions.is_empty() && out.set_aside.is_empty(), "{model}: {out:?}");
        let groups: Vec<Vec<FaceRef>> = out.groups.iter().map(|g| g.faces.clone()).collect();
        let (precision, recall) = pairs(&lib, &groups);
        println!(
            "{model}: {} groups, pairwise precision {precision:.4}, recall {recall:.4}",
            groups.len()
        );
        assert!(precision >= 0.99, "{model}: precision {precision}");
        assert!(recall >= 0.9, "{model}: recall {recall}");
    }
}

#[test]
fn faces_of_named_people_are_suggested_for_them_and_the_others_are_grouped() {
    let mut rng = Rng(5);
    let lib = Library::random(&mut rng, 128, 16, 600, false);
    // People p0 to p7 have three faces each; p8 to p15 nobody named.
    let mut decisions = FaceDecisions::default();
    let mut named: BTreeMap<usize, usize> = BTreeMap::new();
    for d in &lib.detected {
        let id = lib.of(&d.face);
        let n = named.entry(id).or_default();
        if id < 8 && *n < 3 {
            *n += 1;
            decisions
                .decisions
                .push(decision(d.face.clone(), &format!("p{id}"), Verdict::Assign));
        }
    }
    let out = proposal(&lib, &decisions, &sface());
    let (mut right, mut wrong) = (0, 0);
    for s in &out.suggestions {
        for f in s.every_face() {
            if format!("p{}", lib.of(f)) == s.person_id {
                right += 1;
            } else {
                wrong += 1;
            }
        }
    }
    println!("suggested {right} right, {wrong} wrong");
    assert_eq!(wrong, 0);
    assert!(right > 200, "only {right} suggested");
    for g in &out.groups {
        assert!(
            g.faces.iter().all(|f| lib.of(f) >= 8),
            "a group holds a named person's face: {g:?}"
        );
    }
}

/// A centre `similarity` like `of`: the identity of someone who looks like them.
fn lookalike(rng: &mut Rng, of: &[f32], similarity: f64) -> Vec<f32> {
    let other = centre(rng, of.len());
    let off = (1.0 - similarity * similarity).sqrt();
    unit(
        of.iter()
            .zip(&other)
            .map(|(&a, &b)| similarity * f64::from(a) + off * f64::from(b))
            .collect(),
    )
}

/// Mum's sister looks like her: absent any "no", her faces would be
/// suggested for mum.
#[test]
fn a_face_rejected_for_a_person_is_not_suggested_for_them_and_is_grouped_instead() {
    let mut rng = Rng(9);
    let mum = centre(&mut rng, 128);
    let aunt = lookalike(&mut rng, &mum, 0.85);
    let mut faces: Vec<Detected> = (0..4)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &mum, NOISE)))
        .collect();
    faces.extend((4..8).map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &aunt, NOISE))));
    faces.extend((8..12).map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &mum, NOISE))));
    let lib = Library {
        detected: faces,
        who: BTreeMap::new(),
    };
    let mut decisions = FaceDecisions::default();
    for d in &lib.detected[..4] {
        decisions.decisions.push(decision(d.face.clone(), "mum", Verdict::Assign));
    }
    let suggested = |out: &Proposal| -> Vec<FaceRef> {
        let mut faces: Vec<FaceRef> = out.suggestions.iter().flat_map(|s| s.every_face()).cloned().collect();
        faces.sort_by_key(key);
        faces
    };
    let faces_of =
        |range: std::ops::Range<usize>| -> Vec<FaceRef> { lib.detected[range].iter().map(|d| d.face.clone()).collect() };
    assert_eq!(
        suggested(&proposal(&lib, &decisions, &sface())),
        faces_of(4..12),
        "the aunt is suggested for mum"
    );

    for d in &lib.detected[4..8] {
        decisions.decisions.push(decision(d.face.clone(), "mum", Verdict::Reject));
    }
    let out = proposal(&lib, &decisions, &sface());
    assert_eq!(suggested(&out), faces_of(8..12));
    let grouped: Vec<FaceRef> = out.groups.iter().flat_map(|g| g.faces.clone()).collect();
    assert_eq!(grouped, faces_of(4..8));
}

/// "No" to one frame of a burst answers the others: they are more like the
/// face rejected than like mum's references.
#[test]
fn a_face_near_identical_to_one_rejected_for_a_person_is_not_suggested_for_them() {
    let mut rng = Rng(23);
    let mum = centre(&mut rng, 128);
    let aunt = lookalike(&mut rng, &mum, 0.85);
    let mut faces: Vec<Detected> = (0..4)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &mum, NOISE)))
        .collect();
    let frame = around(&mut rng, &aunt, NOISE);
    faces.extend((0..3).map(|i| detected(&format!("burst{i}"), slot(0), around(&mut rng, &frame, 0.1))));
    let more_of_mum = detected("B00", slot(0), around(&mut rng, &mum, NOISE));
    faces.push(more_of_mum.clone());
    let mut decisions = FaceDecisions {
        decisions: faces[..4]
            .iter()
            .map(|d| decision(d.face.clone(), "mum", Verdict::Assign))
            .collect(),
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let suggested = |decisions: &FaceDecisions| -> BTreeSet<String> {
        let out = propose(&faces, &attach(&faces, decisions), &sface());
        out.suggestions
            .iter()
            .flat_map(|s| s.every_face())
            .map(|f| f.asset.clone())
            .collect()
    };
    let all: BTreeSet<String> = ["B00", "burst0", "burst1", "burst2"].map(String::from).into();
    assert_eq!(suggested(&decisions), all);

    decisions
        .decisions
        .push(decision(faces[4].face.clone(), "mum", Verdict::Reject));
    assert_eq!(suggested(&decisions), BTreeSet::from(["B00".to_owned()]));

    // A "no" counts only for a face that takes part: one too small does not.
    let mut small = faces.clone();
    small[4].short_side_px = 12;
    let out = propose(&small, &attach(&small, &decisions), &sface());
    let asked: BTreeSet<&str> = out
        .suggestions
        .iter()
        .flat_map(|s| s.every_face())
        .map(|f| f.asset.as_str())
        .collect();
    assert_eq!(asked, BTreeSet::from(["B00", "burst1", "burst2"]));
}

/// The frames of a burst are one question; the faces of other moments, each
/// its own.
#[test]
fn near_identical_faces_suggested_for_a_person_are_asked_about_in_one_question() {
    let mut rng = Rng(29);
    let mum = centre(&mut rng, 128);
    let mut faces: Vec<Detected> = (0..4)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &mum, NOISE)))
        .collect();
    let frame = around(&mut rng, &mum, NOISE);
    faces.extend((0..12).map(|i| detected(&format!("burst{i:02}"), slot(0), around(&mut rng, &frame, 0.1))));
    faces.extend((0..3).map(|i| detected(&format!("B{i:02}"), slot(0), around(&mut rng, &mum, NOISE))));
    let decisions = FaceDecisions {
        decisions: faces[..4]
            .iter()
            .map(|d| decision(d.face.clone(), "mum", Verdict::Assign))
            .collect(),
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = propose(&faces, &attach(&faces, &decisions), &sface());
    assert_eq!(out.suggestions.len(), 1, "{out:?}");
    let asked = &out.suggestions[0].faces;
    let bursts: Vec<&Asked> = asked.iter().filter(|a| a.face.asset.starts_with("burst")).collect();
    // Twelve frames: one question of a frame and eight alike, and one of the other three.
    let mut sizes: Vec<usize> = bursts.iter().map(|a| a.alike.len()).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [2, ALIKE_AT_MOST], "{asked:?}");
    for a in &bursts {
        assert!(a.alike.iter().all(|x| x.face.asset.starts_with("burst")), "{a:?}");
        assert!(a.alike.iter().all(|x| x.similarity <= a.similarity), "{a:?}");
    }
    let others: Vec<&Asked> = asked.iter().filter(|a| a.face.asset.starts_with('B')).collect();
    assert_eq!(others.len(), 3);
    assert!(others.iter().all(|a| a.alike.is_empty()));
    assert_eq!(out.suggestions[0].every_face().count(), 15);
    // The questions, the most similar first.
    assert!(asked.windows(2).all(|w| w[0].similarity >= w[1].similarity));
}

#[test]
fn two_faces_of_one_asset_are_never_one_group_however_alike() {
    let mut rng = Rng(11);
    let c = centre(&mut rng, 128);
    let mut detected_faces: Vec<Detected> = (0..8)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &c, NOISE)))
        .collect();
    // A mirror: one face twice in one picture, with the same vector.
    let v = around(&mut rng, &c, NOISE);
    detected_faces.push(detected("mirror", slot(0), v.clone()));
    detected_faces.push(detected("mirror", slot(1), v));
    let out = propose(&detected_faces, &attach(&detected_faces, &FaceDecisions::default()), &sface());
    assert_eq!(out.groups.len(), 1, "{out:?}");
    let mirror: Vec<&FaceRef> = out.groups[0].faces.iter().filter(|f| f.asset == "mirror").collect();
    assert_eq!(mirror.len(), 1);
    assert_eq!(out.groups[0].faces.len(), 9);
}

#[test]
fn a_person_is_suggested_one_face_per_asset_and_none_on_an_asset_where_they_are_named() {
    let mut rng = Rng(13);
    let c = centre(&mut rng, 128);
    let mut faces: Vec<Detected> = (0..6)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &c, 0.3)))
        .collect();
    // Two faces of one asset that are both very like mum, and a third face
    // beside one of mum's own.
    faces.push(detected("pair", slot(0), around(&mut rng, &c, 0.3)));
    faces.push(detected("pair", slot(1), around(&mut rng, &c, 0.3)));
    faces.push(detected("A00", slot(1), around(&mut rng, &c, 0.3)));
    let decisions = FaceDecisions {
        decisions: faces[..3]
            .iter()
            .map(|d| decision(d.face.clone(), "mum", Verdict::Assign))
            .collect(),
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = propose(&faces, &attach(&faces, &decisions), &sface());
    assert_eq!(out.suggestions.len(), 1);
    let assets: Vec<&str> = out.suggestions[0].every_face().map(|f| f.asset.as_str()).collect();
    let mut sorted = assets.clone();
    sorted.sort();
    assert_eq!(sorted, ["A03", "A04", "A05", "pair"]);
}

#[test]
fn near_identical_faces_are_set_aside_rather_than_offered() {
    let mut rng = Rng(21);
    let collapsed = centre(&mut rng, 128);
    let mut lib = Library::random(&mut rng, 128, 10, 200, false);
    for i in 0..300 {
        let d = detected(&format!("C{i:04}"), slot(0), around(&mut rng, &collapsed, 0.02));
        lib.who.insert(key(&d.face), usize::MAX);
        lib.detected.push(d);
    }
    let out = proposal(&lib, &FaceDecisions::default(), &sface());
    let aside: BTreeSet<&str> = out
        .set_aside
        .iter()
        .filter(|s| s.reason == Reason::NearIdentical)
        .map(|s| s.face.asset.as_str())
        .collect();
    assert_eq!(aside.len(), 300, "{:?}", out.set_aside);
    assert!(aside.iter().all(|a| a.starts_with('C')));
    assert!(out.groups.iter().all(|g| g.faces.iter().all(|f| !f.asset.starts_with('C'))));
    assert!(
        out.groups.len() >= 5,
        "the other identities are still grouped: {}",
        out.groups.len()
    );

    // With one person named among them, every other face would be "Is this
    // them?": those are set aside too.
    let named = FaceDecisions {
        decisions: (0..5)
            .map(|i| decision(face(&format!("C{i:04}"), slot(0)), "mum", Verdict::Assign))
            .collect(),
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = proposal(&lib, &named, &sface());
    assert!(out.suggestions.iter().all(|s| s.person_id != "mum"), "{:?}", out.suggestions);
    let aside = out.set_aside.iter().filter(|s| s.reason == Reason::NearIdentical).count();
    assert_eq!(aside, 295);
}

#[test]
fn a_group_holding_most_of_the_library_is_set_aside() {
    let mut rng = Rng(23);
    let big = centre(&mut rng, 128);
    let mut lib = Library::random(&mut rng, 128, 10, 150, false);
    for i in 0..250 {
        lib.detected
            .push(detected(&format!("B{i:04}"), slot(0), around(&mut rng, &big, NOISE)));
    }
    let out = proposal(&lib, &FaceDecisions::default(), &sface());
    let too_large: Vec<&str> = out
        .set_aside
        .iter()
        .filter(|s| s.reason == Reason::TooLarge)
        .map(|s| s.face.asset.as_str())
        .collect();
    assert_eq!(too_large.len(), 250, "{:?}", out.set_aside.len());
    assert!(too_large.iter().all(|a| a.starts_with('B')));
}

#[test]
fn a_burst_of_one_face_joins_the_rest_of_its_person() {
    let mut rng = Rng(31);
    let person = centre(&mut rng, 128);
    let mut lib = Library::random(&mut rng, 128, 12, 300, false);
    // A face of them unlike most of their others (about 0.6 to each), shot
    // 40 times: no face but its copies is among its nearest, so only the
    // second pass, which compares groups, can join it to the rest.
    let burst = around(&mut rng, &person, 1.0);
    for i in 0..40 {
        lib.detected
            .push(detected(&format!("S{i:04}"), slot(0), around(&mut rng, &burst, 0.02)));
    }
    for i in 0..200 {
        lib.detected
            .push(detected(&format!("T{i:04}"), slot(0), around(&mut rng, &person, NOISE)));
    }
    let out = proposal(&lib, &FaceDecisions::default(), &sface());
    assert!(out.set_aside.is_empty(), "{:?}", out.set_aside);
    let theirs: Vec<_> = out
        .groups
        .iter()
        .filter(|g| g.faces.iter().any(|f| f.asset.starts_with('S') || f.asset.starts_with('T')))
        .collect();
    assert_eq!(theirs.len(), 1, "{theirs:?}");
    assert_eq!(theirs[0].faces.len(), 240);
}

#[test]
fn a_face_as_like_one_person_as_another_is_suggested_for_neither() {
    let mut rng = Rng(61);
    let c = centre(&mut rng, 128);
    let other = centre(&mut rng, 128);
    let faces: Vec<Detected> = (0..16)
        .map(|i| {
            detected(
                &format!("A{i:02}"),
                slot(0),
                around(&mut rng, if i < 12 { &c } else { &other }, NOISE),
            )
        })
        .collect();
    // Somebody named one person's faces "mum" and "aunt" alike, and two
    // faces of someone else "dad".
    let mut decisions = FaceDecisions::default();
    for (i, d) in faces[..6].iter().enumerate() {
        let who = if i % 2 == 0 { "mum" } else { "aunt" };
        decisions.decisions.push(decision(d.face.clone(), who, Verdict::Assign));
    }
    for d in &faces[12..14] {
        decisions.decisions.push(decision(d.face.clone(), "dad", Verdict::Assign));
    }
    let out = propose(&faces, &attach(&faces, &decisions), &sface());
    let mut suggested: Vec<(&str, &str)> = out
        .suggestions
        .iter()
        .flat_map(|s| s.every_face().map(move |f| (s.person_id.as_str(), f.asset.as_str())))
        .collect();
    suggested.sort();
    assert_eq!(suggested, [("dad", "A14"), ("dad", "A15")]);
    let grouped: Vec<&str> = out
        .groups
        .iter()
        .flat_map(|g| g.faces.iter().map(|f| f.asset.as_str()))
        .collect();
    assert_eq!(grouped, ["A06", "A07", "A08", "A09", "A10", "A11"]);
}

#[test]
fn a_dated_face_is_compared_with_the_references_nearest_to_it_in_time() {
    let mut rng = Rng(71);
    let young = centre(&mut rng, 128);
    let grown = centre(&mut rng, 128);
    let (then, now) = (500_000_000, 1_600_000_000);
    // Dad's references: ten from his childhood, ten from now.
    let mut faces: Vec<Detected> = (0..20)
        .map(|i| {
            let mut d = detected(
                &format!("D{i:02}"),
                slot(0),
                around(&mut rng, if i < 10 { &young } else { &grown }, NOISE),
            );
            d.captured = Some(if i < 10 { then + i } else { now + i });
            d
        })
        .collect();
    // A face like young dad, taken then, and one taken now: his son.
    let mut back_then = detected("then", slot(0), around(&mut rng, &young, NOISE));
    back_then.captured = Some(then + 100);
    let mut son = detected("son", slot(0), around(&mut rng, &young, NOISE));
    son.captured = Some(now + 100);
    faces.extend([back_then, son]);
    let decisions = FaceDecisions {
        decisions: faces[..20]
            .iter()
            .map(|d| decision(d.face.clone(), "dad", Verdict::Assign))
            .collect(),
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = propose(&faces, &attach(&faces, &decisions), &sface());
    let suggested: Vec<&str> = out
        .suggestions
        .iter()
        .flat_map(|s| s.every_face().map(|f| f.asset.as_str()))
        .collect();
    assert_eq!(suggested, ["then"]);
}

#[test]
fn the_second_pass_merges_two_looks_of_one_person_the_first_pass_keeps_apart() {
    let mut rng = Rng(81);
    // Two looks of one person (say, with and without glasses): faces of one
    // look have a similarity of about 0.86, faces of the other look about 0.55,
    // between the merge threshold and the first pass's.
    let person = centre(&mut rng, 128);
    let looks = [around(&mut rng, &person, 0.75), around(&mut rng, &person, 0.75)];
    let faces: Vec<Detected> = (0..60)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &looks[i % 2], 0.4)))
        .collect();
    let out = propose(&faces, &attach(&faces, &FaceDecisions::default()), &sface());
    assert_eq!(
        out.groups.len(),
        1,
        "{:?}",
        out.groups.iter().map(|g| g.faces.len()).collect::<Vec<_>>()
    );
    assert_eq!(out.groups[0].faces.len(), 60);
}

#[test]
fn quality_filter_sets_aside_faces_nobody_decided_and_says_why() {
    let mut rng = Rng(41);
    let c = centre(&mut rng, 128);
    let mut faces: Vec<Detected> = (0..5)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &c, NOISE)))
        .collect();
    faces[0].score = 0.5;
    faces[1].short_side_px = 20;
    faces[2].vector.pop();
    faces.push(faces[3].clone());
    // Large enough in pixels, but a sliver of a large photo: someone far away.
    let mut far = detected("A05", slot(0), around(&mut rng, &c, NOISE));
    (far.short_side_px, far.share) = (120, Some(0.02));
    faces.push(far);
    // Its photo's size unknown: only its pixels count.
    let mut unmeasured = detected("A06", slot(0), around(&mut rng, &c, NOISE));
    unmeasured.share = None;
    faces.push(unmeasured);
    // Assigned, the low-score face is not set aside, only kept from the references.
    let mut low_assigned = detected("A09", slot(0), around(&mut rng, &c, NOISE));
    low_assigned.score = 0.1;
    faces.push(low_assigned.clone());
    let decisions = FaceDecisions {
        decisions: vec![decision(low_assigned.face, "mum", Verdict::Assign)],
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = propose(&faces, &attach(&faces, &decisions), &sface());
    let reasons: Vec<(&str, Reason)> = out.set_aside.iter().map(|s| (s.face.asset.as_str(), s.reason)).collect();
    assert_eq!(
        reasons,
        [
            ("A00", Reason::LowScore),
            ("A01", Reason::Small),
            ("A02", Reason::Vector),
            ("A03", Reason::SameBox),
            ("A05", Reason::Small),
        ]
    );
    assert!(out.suggestions.is_empty());
}

/// Someone far away in a large photo: 150 pixels across, but 2.5% of the
/// photo's shorter side.
#[test]
fn a_far_away_face_is_neither_asked_about_nor_boxed_in_the_viewer_until_somebody_decides_about_it() {
    let mut rng = Rng(43);
    let c = centre(&mut rng, 128);
    let mut faces: Vec<Detected> = (0..6)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &c, NOISE)))
        .collect();
    let mut far = detected("A00", slot(1), around(&mut rng, &c, NOISE));
    (far.short_side_px, far.share) = (150, Some(0.025));
    faces.push(far.clone());
    let p = sface();
    assert_eq!(p.unclear(&far), Some(Reason::Small));

    // Asked about in no list, whoever it looks like.
    let named = FaceDecisions {
        decisions: faces[..3]
            .iter()
            .map(|d| decision(d.face.clone(), "mum", Verdict::Assign))
            .collect(),
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = propose(&faces, &attach(&faces, &named), &p);
    let asked: Vec<&FaceRef> = out
        .suggestions
        .iter()
        .flat_map(|s| s.every_face())
        .chain(out.groups.iter().flat_map(|g| &g.faces))
        .collect();
    assert!(!asked.contains(&&far.face), "{out:?}");
    assert!(out.set_aside.iter().any(|s| s.face == far.face && s.reason == Reason::Small));

    // The detail of its photo has no box for it, but has one for the face beside it.
    let found: Vec<(FaceBox, bool)> = faces
        .iter()
        .filter(|d| d.face.asset == "A00")
        .map(|d| (d.face.face_box, p.unclear(d).is_none()))
        .collect();
    let names: HashMap<String, String> = [("mum".to_owned(), "Mum".to_owned())].into();
    // As the detail reads them: the decisions about this photo only.
    let boxes = |decided: &FaceDecisions| -> Vec<(FaceBox, FaceState)> {
        let mine = FaceDecisions {
            decisions: decided.decisions.iter().filter(|d| d.face.asset == "A00").cloned().collect(),
            ignored: Vec::new(),
            skipped: Vec::new(),
        };
        shown_faces("A00", Some(&found), &mine, |_| None, &names)
            .into_iter()
            .map(|f| (f.face_box, f.state))
            .collect()
    };
    assert_eq!(boxes(&named), [(slot(0), FaceState::Assigned)]);

    // Once somebody decides about it (named in a photo's detail before, or
    // said not to be someone), it is shown.
    let mut decided = named.clone();
    decided.decisions.push(decision(far.face.clone(), "mum", Verdict::Reject));
    assert_eq!(
        boxes(&decided),
        [(slot(0), FaceState::Assigned), (slot(1), FaceState::Unknown)]
    );
    let mut decided = named;
    decided.decisions.push(decision(far.face.clone(), "dad", Verdict::Assign));
    assert_eq!(
        boxes(&decided),
        [(slot(0), FaceState::Assigned), (slot(1), FaceState::Assigned)]
    );
}

#[test]
fn a_decision_lands_on_the_face_its_box_overlaps_most_and_a_skipped_box_likewise() {
    let a = bx(0, 0, 4000, 4000);
    let b = bx(3000, 0, 4000, 4000);
    let faces = [detected("X", a, vec![1.0]), detected("X", b, vec![1.0])];
    // Overlaps a by 0.21 and b by 0.82.
    let near_b = face("X", bx(2600, 0, 4000, 4000));
    let decisions = FaceDecisions {
        decisions: vec![decision(near_b.clone(), "mum", Verdict::Assign)],
        ignored: vec![near_b.clone()],
        skipped: vec![near_b.clone(), face("Y", a)],
    };
    let out = attach(&faces, &decisions);
    assert_eq!(
        out.decisions,
        [(face("X", b), decision(near_b.clone(), "mum", Verdict::Assign))]
    );
    assert_eq!(out.ignored, [(face("X", b), near_b.clone())]);
    // A skipped box lands as an ignored one does, and one on no face found is kept as it was.
    assert_eq!(out.skipped, [(face("X", b), near_b)]);
    assert_eq!(
        out.unmatched,
        FaceDecisions {
            skipped: vec![face("Y", a)],
            ..FaceDecisions::default()
        }
    );
    // A skipped face takes part as any other: the proposal only carries where its skip landed.
    let plain = FaceDecisions {
        skipped: Vec::new(),
        ..decisions.clone()
    };
    let (with, without) = (
        propose(&faces, &out, &sface()),
        propose(&faces, &attach(&faces, &plain), &sface()),
    );
    assert_eq!(with.skipped, out.skipped);
    assert_eq!(
        (&with.suggestions, &with.groups, &with.set_aside),
        (&without.suggestions, &without.groups, &without.set_aside)
    );
}

#[test]
fn a_box_overlapping_its_face_by_less_than_half_lands_nowhere() {
    let faces = [detected("X", bx(0, 0, 1000, 1000), vec![1.0])];
    let half = decision(face("X", bx(0, 0, 1000, 500)), "mum", Verdict::Assign);
    let less = decision(face("X", bx(0, 0, 1000, 499)), "dad", Verdict::Reject);
    let elsewhere = decision(face("Y", bx(0, 0, 1000, 1000)), "mum", Verdict::Assign);
    let decisions = FaceDecisions {
        decisions: vec![elsewhere.clone(), less.clone(), half.clone()],
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = attach(&faces, &decisions);
    assert_eq!(out.decisions, [(face("X", bx(0, 0, 1000, 1000)), half)]);
    assert_eq!(out.unmatched.decisions, [less, elsewhere]);
}

#[test]
fn a_face_takes_one_box_per_person_the_closest_and_the_other_lands_nowhere() {
    let a = bx(0, 0, 1000, 1000);
    let b = bx(300, 0, 1000, 1000);
    let faces = [detected("X", a, vec![1.0]), detected("X", b, vec![1.0])];
    // `near_a` overlaps a by 0.90 and b by 0.6; `on_a` is a's own box.
    let near_a = face("X", bx(50, 0, 1000, 1000));
    let on_a = face("X", a);
    let decisions = FaceDecisions {
        decisions: vec![
            decision(near_a.clone(), "mum", Verdict::Assign),
            decision(on_a.clone(), "mum", Verdict::Reject),
            decision(near_a.clone(), "dad", Verdict::Reject),
        ],
        ignored: Vec::new(),
        skipped: Vec::new(),
    };
    let out = attach(&faces, &decisions);
    assert_eq!(
        out.decisions,
        [
            (face("X", a), decision(near_a.clone(), "dad", Verdict::Reject)),
            (face("X", a), decision(on_a, "mum", Verdict::Reject)),
        ]
    );
    // Not moved to b, which it overlaps less: a person looks at it instead.
    assert_eq!(out.unmatched.decisions, [decision(near_a, "mum", Verdict::Assign)]);
}

#[test]
fn decisions_that_land_on_no_face_are_in_the_proposal() {
    let mut rng = Rng(51);
    let c = centre(&mut rng, 128);
    let faces: Vec<Detected> = (0..4)
        .map(|i| detected(&format!("A{i:02}"), slot(0), around(&mut rng, &c, NOISE)))
        .collect();
    let lost = decision(face("A00", bx(0, 7000, 2000, 2000)), "mum", Verdict::Assign);
    let gone = face("purged", slot(0));
    let decisions = FaceDecisions {
        decisions: vec![lost.clone()],
        ignored: vec![gone.clone()],
        skipped: Vec::new(),
    };
    let out = propose(&faces, &attach(&faces, &decisions), &sface());
    assert_eq!(
        out.unmatched,
        FaceDecisions {
            decisions: vec![lost],
            ignored: vec![gone],
            skipped: Vec::new(),
        }
    );
}

#[test]
fn params_are_known_for_sface_and_edgeface_only() {
    assert_eq!(Params::for_model("sface").unwrap().dimension, 128);
    assert_eq!(Params::for_model("edgeface").unwrap().dimension, 512);
    assert_eq!(Params::for_model("arcface-r100"), None);
}

/// Libraries of 20,000 and 60,000 faces at both models' dimensions, timed
/// (printed, not asserted):
/// with no decisions, when every face goes to the two passes; with a tenth of
/// the faces named, when most are suggested; and with no decisions where faces
/// of one person are only about 0.4 alike, so that the first pass links few
/// and the second pass compares many groups. Run in release, on a quiet
/// machine:
///
///   cargo test --release -p fotela-core --test integration faces:: -- --ignored --nocapture
#[test]
#[ignore]
fn large_libraries_are_grouped_by_identity_and_suggested_rightly() {
    for (dim, model) in [(128, "sface"), (512, "edgeface")] {
        let p = Params::for_model(model).unwrap();
        for faces in [20_000, 60_000] {
            for (noise, named, label) in [
                (NOISE, false, "no decisions"),
                (NOISE, true, "a tenth named"),
                (1.2, false, "no decisions, one person's faces about 0.4 alike"),
            ] {
                let mut rng = Rng(faces as u64 + dim as u64);
                let lib = zipf_library(&mut rng, dim, faces / 50, faces, noise);
                let mut decisions = FaceDecisions::default();
                for d in lib.detected.iter().step_by(10).filter(|_| named) {
                    let person = format!("p{}", lib.of(&d.face));
                    decisions.decisions.push(decision(d.face.clone(), &person, Verdict::Assign));
                }
                let start = std::time::Instant::now();
                let out = propose(&lib.detected, &attach(&lib.detected, &decisions), &p);
                let took = start.elapsed().as_secs_f64();
                let groups: Vec<Vec<FaceRef>> = out.groups.iter().map(|g| g.faces.clone()).collect();
                let (precision, recall) = pairs(&lib, &groups);
                let suggested: usize = out.suggestions.iter().map(|s| s.every_face().count()).sum();
                let mut wrong = 0;
                for s in &out.suggestions {
                    wrong += s.every_face().filter(|f| format!("p{}", lib.of(f)) != s.person_id).count();
                }
                println!(
                    "{model} {dim}-d, {faces} faces, {label}: {took:.2} s; {} groups holding {}, pairwise precision \
                     {precision:.4}, recall {recall:.4}; {suggested} suggested, {wrong} wrong; {} set aside",
                    groups.len(),
                    groups.iter().map(Vec::len).sum::<usize>(),
                    out.set_aside.len(),
                );
                assert!(precision >= 0.99, "precision {precision}");
                assert!(wrong * 100 <= suggested, "{wrong} of {suggested} suggestions wrong");
            }
        }
    }
}

/// Like [`Library::random`] with faces of one identity about
/// 1 / (1 + noise^2) alike, and identity sizes falling as 1/rank: the most
/// photographed person holds about a seventh of the faces.
fn zipf_library(rng: &mut Rng, dim: usize, identities: usize, faces: usize, noise: f64) -> Library {
    let centres: Vec<Vec<f32>> = (0..identities).map(|_| centre(rng, dim)).collect();
    let weights: Vec<f64> = (1..=identities).map(|r| 1.0 / r as f64).collect();
    let total: f64 = weights.iter().sum();
    let mut cumulative = Vec::with_capacity(identities);
    let mut sum = 0.0;
    for w in &weights {
        sum += w / total;
        cumulative.push(sum);
    }
    let mut lib = Library {
        detected: Vec::new(),
        who: BTreeMap::new(),
    };
    let mut asset = 0;
    while lib.detected.len() < faces {
        asset += 1;
        let name = format!("A{asset:07}");
        let mut on: Vec<usize> = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let u = rng.uniform();
            let id = cumulative.partition_point(|&c| c < u).min(identities - 1);
            if !on.contains(&id) {
                on.push(id);
            }
        }
        for (s, &id) in on.iter().enumerate() {
            let mut d = detected(&name, slot(s), around(rng, &centres[id], noise));
            d.captured = Some(asset as i64 * 600);
            lib.who.insert(key(&d.face), id);
            lib.detected.push(d);
        }
    }
    lib
}
