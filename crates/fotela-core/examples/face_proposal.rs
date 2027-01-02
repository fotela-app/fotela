//! What a library's face proposal is made of, in numbers only (no id, name or
//! picture), for choosing its parameters on a real library:
//!
//!   cargo run -p fotela-core --example face_proposal -- <data-dir> <slug> <version> [--at <seq> | --answers]
//!
//! `<version>` is the model version whose faces are kept under `derived/`
//! (`edgeface-233ad9e1`, say). Nothing is looked at: only the faces already
//! kept are read, so no helper is started and no picture is decoded. With
//! `--at`, the decisions are those the library's journal had made by record
//! `<seq>`, to see what was asked at that point; else those of the index. With
//! `--answers`, only how what people answered agrees with what the faces named
//! before would have suggested, by similarity, also under the bar. The
//! data directory is opened for writing, as `fotela faces` opens it (the index
//! may need bringing up to date), so give it a copy. Prints one JSON object.

use fotela_core::faces::{Detected, FaceDecision, FaceDecisions, FaceModel, LibraryFaces, Params, Verdict, attach, propose};
use fotela_core::{Env, Instance, Viewer};
use fotela_protocol::journal::{FaceBox, FaceRef, Record};
use fotela_protocol::{LibraryId, Op};
use fotela_store::{Durability, MetaStore, Stores};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut only_answers = false;
    let (data, slug, version, at) = match args.as_slice() {
        [d, s, v] => (d, s, v, None),
        [d, s, v, flag, seq] if flag == "--at" => (d, s, v, Some(seq.parse::<u64>().expect("--at takes a number"))),
        [d, s, v, flag] if flag == "--answers" => {
            only_answers = true;
            (d, s, v, None)
        }
        _ => {
            eprintln!("usage: face_proposal <data-dir> <slug> <version> [--at <seq> | --answers]");
            std::process::exit(2);
        }
    };
    let inst = Instance::open(Path::new(data), Env::default()).expect("the data directory opens");
    let viewer = Viewer::beside(&inst).expect("a viewer beside it");
    let model = FaceModel::ALL
        .into_iter()
        .find(|m| version.strip_prefix(m.name()).is_some_and(|rest| rest.starts_with('-')))
        .expect("a version of a model this build knows");
    let p = Params::for_model(model.name()).expect("parameters");
    let lib = viewer.library_id(slug).expect("the library");
    let reader = viewer.reader().expect("a reader");
    let mut faces = LibraryFaces::new(lib.clone(), model, version);
    faces.refresh(&viewer, &reader).expect("the kept faces read");
    let (looked_at, total) = faces.progress();
    let detected = faces.detected();
    let decisions = match at {
        None => viewer.face_decisions(slug).expect("the decisions"),
        Some(seq) => replayed(Path::new(data), &lib, seq),
    };

    if only_answers {
        let (given, out) = std::thread::scope(|s| {
            let given = s.spawn(|| answers(Path::new(data), &lib, &detected, &p));
            let out = s.spawn(|| left_out(&detected, &decisions, &p));
            (given.join().expect("the answers"), out.join().expect("the faces left out"))
        });
        let found = bands(&faces.proposal(&decisions));
        let out = json!({ "version": version, "photos": { "looked_at": looked_at, "total": total },
            "suggested_by_band": found, "answers": given, "left_out": out });
        println!("{}", serde_json::to_string_pretty(&out).expect("JSON"));
        return;
    }

    let mut took: Vec<Duration> = Vec::new();
    let mut proposal = None;
    for _ in 0..5 {
        let started = Instant::now();
        proposal = Some(faces.proposal(&decisions));
        took.push(started.elapsed());
    }
    let proposal = proposal.expect("made");
    took.sort();

    let attached = attach(&detected, &decisions);
    let assigned: HashSet<&FaceRef> = attached
        .decisions
        .iter()
        .filter(|(_, d)| d.verdict == Verdict::Assign)
        .map(|(f, _)| f)
        .collect();
    let rejected = attached
        .decisions
        .iter()
        .filter(|(_, d)| d.verdict == Verdict::Reject)
        .count();
    let people: BTreeSet<&str> = decisions
        .decisions
        .iter()
        .filter(|d| d.verdict == Verdict::Assign)
        .map(|d| d.person_id.as_str())
        .collect();

    let mut per_person: Vec<usize> = proposal.suggestions.iter().map(|s| s.every_face().count()).collect();
    per_person.sort_unstable_by(|a, b| b.cmp(a));
    let questions: usize = proposal.suggestions.iter().map(|s| s.faces.len()).sum();
    let mut alike: BTreeMap<usize, usize> = BTreeMap::new();
    for a in proposal.suggestions.iter().flat_map(|s| &s.faces) {
        *alike.entry(a.alike.len()).or_default() += 1;
    }
    let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
    for g in &proposal.groups {
        *sizes.entry(g.faces.len()).or_default() += 1;
    }
    let mut aside: BTreeMap<String, usize> = BTreeMap::new();
    for s in &proposal.set_aside {
        *aside.entry(format!("{:?}", s.reason)).or_default() += 1;
    }
    let suggested: usize = per_person.iter().sum();
    let grouped: usize = proposal.groups.iter().map(|g| g.faces.len()).sum();

    let out = json!({
        "version": version,
        "at": at,
        "photos": { "looked_at": looked_at, "total": total },
        "faces": detected.len(),
        "decisions": {
            "assigned_faces": assigned.len(),
            "rejected": rejected,
            "ignored": attached.ignored.len(),
            "unmatched": proposal.unmatched.decisions.len(),
            "people": people.len(),
        },
        "proposal_ms": { "min": ms(took[0]), "median": ms(took[took.len() / 2]), "max": ms(took[took.len() - 1]) },
        "suggestions": {
            "faces": suggested,
            "questions": questions,
            "alike_per_question": alike,
            "people": per_person.len(),
            "per_person": per_person,
        },
        "groups": { "count": proposal.groups.len(), "faces": grouped, "sizes": sizes },
        "set_aside": aside,
        "offered": suggested + grouped,
        "size_px": sizes_of(&detected, &assigned, p.min_score),
        "bars": bars(&faces, &detected, &decisions, &assigned, &p),
        "orientation_check": orientation_check(&faces, &reader, &lib),
    });
    println!("{}", serde_json::to_string_pretty(&out).expect("JSON"));
}

/// The lower end of the band of 0.05 a similarity is in, as text.
fn band(similarity: f32) -> String {
    format!("{:.2}", (similarity * 20.0).floor() / 20.0)
}

/// How many faces are suggested, by how similar they are.
fn bands(proposal: &fotela_core::faces::Proposal) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for a in proposal.suggestions.iter().flat_map(|s| &s.faces) {
        for s in std::iter::once(a.similarity).chain(a.alike.iter().map(|x| x.similarity)) {
            *out.entry(band(s)).or_default() += 1;
        }
    }
    out
}

/// The similarity below which nothing is counted here: under the bar, to see what a lower one costs.
const LOWEST: f32 = 0.30;

/// Who the proposal made from `decisions` suggests for each of `asked`, and how similar: only the
/// faces of photos somebody decided about take part, which changes no suggestion (a suggestion
/// depends on the references and on the faces of the same photo).
fn suggested_for(detected: &[Detected], decisions: &FaceDecisions, p: &Params) -> HashMap<FaceRef, (String, f32)> {
    let proposal = propose(detected, &attach(detected, decisions), p);
    let mut out = HashMap::new();
    for s in proposal.suggestions {
        for a in s.faces {
            for x in std::iter::once((a.face, a.similarity)).chain(a.alike.into_iter().map(|x| (x.face, x.similarity))) {
                out.insert(x.0, (s.person_id.clone(), x.1));
            }
        }
    }
    out
}

/// The bar lowered to [`LOWEST`], nothing set aside for being near-identical.
fn lowered(p: &Params) -> Params {
    Params {
        suggest: LOWEST,
        collapse_cohesion: 1.1,
        ..p.clone()
    }
}

/// The faces of the photos that `decisions` are about.
fn of_decided_photos(detected: &[Detected], decisions: &FaceDecisions) -> Vec<Detected> {
    let photos: HashSet<&str> = decisions.decisions.iter().map(|d| d.face.asset.as_str()).collect();
    detected
        .iter()
        .filter(|d| photos.contains(d.face.asset.as_str()))
        .cloned()
        .collect()
}

/// What people answered, against what would have been suggested just before each answer: by band of
/// similarity, the faces they gave to the person suggested (`right`), to another (`wrong`), or
/// said are not that person (`wrong`).
fn answers(data: &Path, lib: &LibraryId, detected: &[Detected], p: &Params) -> Value {
    let p = lowered(p);
    let stores = Stores::open_in(data, data, Durability::Skip).expect("the stores");
    let mut by_band: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    let (mut none, mut skipped) = (0usize, BTreeMap::<String, usize>::new());
    for entry in stores.journal_read(lib, 1).expect("the journal") {
        let entry = entry.expect("a record");
        let record = Record::parse(&entry.bytes).expect("a record that reads");
        let (person, faces, said) = match record.parsed_op().expect("an operation that reads") {
            Some(Op::FaceAssign { person_id, faces }) => (Some(person_id), faces, Verdict::Assign),
            Some(Op::FaceReject { person_id, faces }) => (Some(person_id), faces, Verdict::Reject),
            Some(Op::FaceSkip { faces, value: true }) => (None, faces, Verdict::Reject),
            _ => continue,
        };
        let before = replayed(data, lib, entry.seq - 1);
        let mut photos = before.clone();
        photos.decisions.extend(faces.iter().map(|f| FaceDecision {
            face: f.clone(),
            person_id: String::new(),
            verdict: said,
        }));
        let here = of_decided_photos(detected, &photos);
        let suggested = suggested_for(&here, &before, &p);
        for f in &faces {
            let Some((who, similarity)) = suggested.get(f) else {
                none += 1;
                continue;
            };
            let Some(person) = &person else {
                *skipped.entry(band(*similarity)).or_default() += 1;
                continue;
            };
            let right = (who == person) == (said == Verdict::Assign);
            by_band.entry(band(*similarity)).or_default()[usize::from(!right)] += 1;
        }
    }
    let rows: BTreeMap<String, Value> = by_band
        .into_iter()
        .map(|(b, [right, wrong])| (b, json!({ "right": right, "wrong": wrong })))
        .collect();
    json!({ "by_band": rows, "nobody_suggested": none, "skipped": skipped })
}

/// Each named face taken out in turn with the faces of its photo and those near-identical to it
/// ([`Params::alike`]), and who is suggested for it then: by band, the right person or another.
fn left_out(detected: &[Detected], decisions: &FaceDecisions, p: &Params) -> Value {
    let here = of_decided_photos(detected, decisions);
    let attached = attach(&here, decisions);
    let named: Vec<(&FaceRef, &FaceDecision)> = attached
        .decisions
        .iter()
        .filter(|(_, d)| d.verdict == Verdict::Assign)
        .map(|(f, d)| (f, d))
        .collect();
    let vectors: HashMap<&FaceRef, &[f32]> = here.iter().map(|d| (&d.face, d.vector.as_slice())).collect();
    let references: HashSet<&FaceRef> = named.iter().map(|(f, _)| *f).collect();
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    let low = lowered(p);
    let mut by_band: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    let mut per_person: BTreeMap<&str, usize> = BTreeMap::new();
    let mut none = 0usize;
    for (face, decision) in &named {
        *per_person.entry(&decision.person_id).or_default() += 1;
        let mine = vectors[*face];
        let mut without = decisions.clone();
        let near: HashSet<&FaceRef> = named
            .iter()
            .filter(|(f, _)| f.asset == face.asset || dot(mine, vectors[*f]) >= p.alike)
            .map(|(_, d)| &d.face)
            .collect();
        without.decisions.retain(|d| !near.contains(&d.face));
        // The photo's other faces are not asked about: only this one.
        let asked: Vec<Detected> = here
            .iter()
            .filter(|d| references.contains(&d.face) && (d.face.asset != face.asset || d.face == **face))
            .cloned()
            .collect();
        match suggested_for(&asked, &without, &low).get(*face) {
            Some((who, s)) => by_band.entry(band(*s)).or_default()[usize::from(*who != decision.person_id)] += 1,
            None => none += 1,
        }
    }
    let mut sizes: Vec<usize> = per_person.into_values().collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let rows: BTreeMap<String, Value> = by_band
        .into_iter()
        .map(|(b, [right, wrong])| (b, json!({ "right": right, "wrong": wrong })))
        .collect();
    json!({ "named_per_person": sizes, "by_band": rows, "nobody_suggested": none })
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

/// The decisions the journal of `lib` had made by record `at`, as the index
/// would hold them then (`fotela_index::apply_record`'s rules for faces).
fn replayed(data: &Path, lib: &LibraryId, at: u64) -> FaceDecisions {
    let stores = Stores::open_in(data, data, Durability::Skip).expect("the stores");
    // By (asset, box, person), the index's order.
    let mut decided: BTreeMap<(String, FaceBox, String), Verdict> = BTreeMap::new();
    let mut ignored: BTreeSet<(String, FaceBox)> = BTreeSet::new();
    // An assignment, a rejection or ignoring a face ends its skip.
    let mut skipped: BTreeSet<(String, FaceBox)> = BTreeSet::new();
    for entry in stores.journal_read(lib, 1).expect("the journal") {
        let entry = entry.expect("a record");
        if entry.seq > at {
            break;
        }
        let record = Record::parse(&entry.bytes).expect("a record that reads");
        match record.parsed_op().expect("an operation that reads") {
            Some(Op::FaceAssign { person_id, faces }) => {
                for f in faces {
                    skipped.remove(&(f.asset.clone(), f.face_box));
                    decided
                        .retain(|(a, b, p), v| !(*a == f.asset && *b == f.face_box && *p != person_id && *v == Verdict::Assign));
                    decided.insert((f.asset, f.face_box, person_id.clone()), Verdict::Assign);
                }
            }
            Some(Op::FaceReject { person_id, faces }) => {
                for f in faces {
                    skipped.remove(&(f.asset.clone(), f.face_box));
                    decided.insert((f.asset, f.face_box, person_id.clone()), Verdict::Reject);
                }
            }
            Some(Op::FaceClear { person_id, faces }) => {
                for f in faces {
                    decided.remove(&(f.asset, f.face_box, person_id.clone()));
                }
            }
            Some(Op::FaceIgnore { faces, value }) => {
                for f in faces {
                    if value {
                        skipped.remove(&(f.asset.clone(), f.face_box));
                        ignored.insert((f.asset, f.face_box));
                    } else {
                        ignored.remove(&(f.asset, f.face_box));
                    }
                }
            }
            Some(Op::FaceSkip { faces, value }) => {
                for f in faces {
                    if value {
                        skipped.insert((f.asset, f.face_box));
                    } else {
                        skipped.remove(&(f.asset, f.face_box));
                    }
                }
            }
            Some(Op::PersonMerge { .. } | Op::PersonDelete { .. }) => {
                panic!("a merge or a removal of a person is not replayed here")
            }
            _ => {}
        }
    }
    FaceDecisions {
        decisions: decided
            .into_iter()
            .map(|((asset, face_box, person_id), verdict)| FaceDecision {
                face: FaceRef { asset, face_box },
                person_id,
                verdict,
            })
            .collect(),
        ignored: ignored
            .into_iter()
            .map(|(asset, face_box)| FaceRef { asset, face_box })
            .collect(),
        skipped: skipped
            .into_iter()
            .map(|(asset, face_box)| FaceRef { asset, face_box })
            .collect(),
    }
}

/// What a few size bars cost: the named faces each would set aside, and the
/// faces a proposal made with it offers (in suggestions and in groups).
/// `kept 40` is the bar before 2026-12-07: 40 pixels of the picture the vector
/// was computed from, which a far-away face cut again from the original passes.
fn bars(
    faces: &LibraryFaces,
    detected: &[Detected],
    decisions: &FaceDecisions,
    assigned: &HashSet<&FaceRef>,
    p: &Params,
) -> Value {
    let kept: HashMap<(&str, FaceBox), u32> = detected
        .iter()
        .flat_map(|d| {
            let entry = faces.faces_of(&d.face.asset).expect("looked at");
            entry
                .faces
                .iter()
                .map(|f| ((d.face.asset.as_str(), f.face_box), f.short_side_px))
        })
        .collect();
    let before: Vec<Detected> = detected
        .iter()
        .map(|d| Detected {
            short_side_px: kept[&(d.face.asset.as_str(), d.face.face_box)],
            share: None,
            ..d.clone()
        })
        .collect();
    let mut rows = Vec::new();
    for (name, faces, px, share) in [
        ("kept 40", before.as_slice(), 40, 0.0),
        ("40 px", detected, 40, 0.0),
        ("40 px or 3%", detected, 40, 0.03),
        ("44 px or 3%", detected, 44, 0.03),
        ("48 px or 3%", detected, 48, 0.03),
        ("64 px or 3%", detected, 64, 0.03),
        ("64 px or 4%", detected, 64, 0.04),
    ] {
        let bar = Params {
            min_face_px: px,
            min_face_share: share,
            ..p.clone()
        };
        let named_set_aside = faces
            .iter()
            .filter(|d| assigned.contains(&d.face) && bar.unclear(d) == Some(fotela_core::faces::Reason::Small))
            .count();
        let undecided_small = faces
            .iter()
            .filter(|d| !assigned.contains(&d.face) && bar.unclear(d) == Some(fotela_core::faces::Reason::Small))
            .count();
        let proposal = propose(faces, &attach(faces, decisions), &bar);
        let suggested: usize = proposal.suggestions.iter().map(|s| s.every_face().count()).sum();
        let grouped: usize = proposal.groups.iter().map(|g| g.faces.len()).sum();
        rows.push(json!({
            "bar": name,
            "named_set_aside": named_set_aside,
            "others_small": undecided_small,
            "suggested": suggested,
            "groups": proposal.groups.len(),
            "grouped": grouped,
            "offered": suggested + grouped,
        }));
    }
    rows.into()
}

/// Percentiles of the faces' shorter side as the proposal sees it: assigned
/// faces, and the faces nobody assigned that the detector is sure of.
fn sizes_of(detected: &[Detected], assigned: &HashSet<&FaceRef>, min_score: f32) -> Value {
    let (mut mine, mut open): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    for d in detected {
        if assigned.contains(&d.face) {
            mine.push(d.short_side_px);
        } else if d.score >= min_score {
            open.push(d.short_side_px);
        }
    }
    json!({ "assigned": percentiles(&mut mine), "undecided_sure": percentiles(&mut open) })
}

fn percentiles(values: &mut [u32]) -> Value {
    values.sort_unstable();
    if values.is_empty() {
        return json!({});
    }
    let at = |p: usize| values[(values.len() - 1) * p / 100];
    json!({ "n": values.len(), "p0": at(0), "p5": at(5), "p10": at(10), "p50": at(50), "p90": at(90) })
}

/// Whether the index's width and height, turned by EXIF orientations 5 to 8,
/// are the photo as shown: for a face the detector found large in the 1440
/// preview (described from the preview, not cut again), the box in units of
/// the picture times the preview's size must give back the shorter side the
/// entry kept. Counted by type, under both readings (turned, not turned).
fn orientation_check(faces: &LibraryFaces, reader: &fotela_core::IndexReader, lib: &LibraryId) -> Value {
    let mut stmt = reader
        .conn()
        .prepare(
            "SELECT a.asset_id, a.width, a.height, a.orientation, b.mime FROM asset a
             JOIN blob b ON b.asset_id = a.asset_id AND b.role = 'primary'
             WHERE a.library_id = ?1 AND a.trashed_at IS NULL AND b.mime LIKE 'image/%'",
        )
        .expect("a query");
    type Row = (String, Option<u32>, Option<u32>, Option<u32>, String);
    let rows: Vec<Row> = stmt
        .query_map([lib.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("rows read");
    // (mime, turned by 5..=8) -> [faces, within 2 px read turned, within 2 px read as stored]
    let mut counts: HashMap<(String, bool), [usize; 3]> = HashMap::new();
    // (mime, turned) -> the shorter side computed, read turned, over the one kept, in thousandths.
    let mut ratios: HashMap<(String, bool), Vec<u32>> = HashMap::new();
    for (asset, width, height, orientation, mime) in rows {
        let (Some(w), Some(h), Some(entry)) = (width, height, faces.faces_of(&asset)) else {
            continue;
        };
        let turned = matches!(orientation, Some(5..=8));
        let preview = |(w, h): (u32, u32)| {
            let long = w.max(h);
            if long <= 1440 {
                return (f64::from(w), f64::from(h));
            }
            let r = 1440.0 / f64::from(long);
            ((f64::from(w) * r).round().max(1.0), (f64::from(h) * r).round().max(1.0))
        };
        let shown = if turned { (h, w) } else { (w, h) };
        for f in &entry.faces {
            let [x, y, bw, bh] = <[u16; 4]>::from(f.face_box).map(f64::from);
            let full = f64::from(FaceBox::FULL);
            let touches = x == 0.0 || y == 0.0 || x + bw >= full || y + bh >= full;
            if f.short_side_px < 140 || touches {
                continue;
            }
            let side = |(pw, ph): (f64, f64)| (bw * pw / full).min(bh * ph / full);
            let near = |at: (f64, f64)| (side(at) - f64::from(f.short_side_px)).abs() <= 2.0;
            ratios
                .entry((mime.clone(), turned))
                .or_default()
                .push((1000.0 * side(preview(shown)) / f64::from(f.short_side_px)).round() as u32);
            let c = counts.entry((mime.clone(), turned)).or_default();
            c[0] += 1;
            c[1] += usize::from(near(preview(shown)));
            c[2] += usize::from(near(preview((w, h))));
        }
    }
    let mut keys: Vec<_> = counts.keys().cloned().collect();
    keys.sort();
    keys.into_iter()
        .map(|k| {
            let c = counts[&k];
            let mut r = ratios.remove(&k).unwrap_or_default();
            json!({
                "mime": k.0, "orientation_5_to_8": k.1, "faces": c[0], "match_turned": c[1], "match_stored": c[2],
                "permille_turned": percentiles(&mut r),
            })
        })
        .collect()
}
