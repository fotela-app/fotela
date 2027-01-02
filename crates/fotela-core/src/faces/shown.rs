//! What the face routes show: a library's people, its face settings, and the
//! faces of one asset with who each one is.

use super::{Detected, attach};
use crate::{Result, Viewer};
use fotela_index::{self as index, FaceDecisions, FaceSettings, Verdict};
use fotela_protocol::LibraryId;
use fotela_protocol::journal::{FaceBox, FaceRef};
use std::collections::{HashMap, HashSet};

/// A person of a library, as the people list shows them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Person {
    pub person_id: String,
    pub name: String,
    /// Their faces on assets not in the trash, named by someone or matched.
    pub faces: u64,
    /// The largest of those someone named; absent when they have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<FaceRef>,
    /// The family member they are (`person.link`); how it is shown is the server's.
    #[serde(skip)]
    pub member_id: Option<String>,
}

/// How a face of an asset stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FaceState {
    /// A person said who it is.
    Assigned,
    /// The latest proposal asks whether it is this person.
    Suggested,
    /// Nobody knows yet.
    Unknown,
}

/// One face of an asset, as its detail shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ShownFace {
    #[serde(rename = "box")]
    pub face_box: FaceBox,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: FaceState,
    /// Matched to the person, and theirs until someone says otherwise. Its state is
    /// [`FaceState::Suggested`], which apps from before know.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub matched: bool,
}

impl Viewer {
    /// The face switch and model of `slug`.
    pub fn face_settings(&self, slug: &str) -> Result<FaceSettings> {
        let lib = self.library(slug)?;
        Ok(index::face_settings(self.index.lock().unwrap().conn(), &lib)?)
    }

    /// The people of `slug`, the most faces first, then by name.
    pub fn people(&self, slug: &str) -> Result<Vec<Person>> {
        let lib = self.library(slug)?;
        let (persons, covers) = {
            let ix = self.index.lock().unwrap();
            (index::persons(ix.conn(), &lib)?, index::person_covers(ix.conn(), &lib)?)
        };
        let mut covers: HashMap<String, FaceRef> = covers.into_iter().collect();
        // Stable: people with as many faces stay in the index's order, by name.
        let mut people: Vec<Person> = persons
            .into_iter()
            .map(|p| Person {
                cover: covers.remove(&p.person_id),
                person_id: p.person_id,
                name: p.name,
                faces: p.faces,
                member_id: p.member_id,
            })
            .collect();
        people.sort_by_key(|p| std::cmp::Reverse(p.faces));
        Ok(people)
    }

    /// What the faces of an asset's detail are made of, when its library has
    /// faces on; `None` when it does not, or there is no such asset.
    pub fn asset_faces(&self, asset_id: &str) -> Result<Option<AssetFaces>> {
        let ix = self.index.lock().unwrap();
        let conn = ix.conn();
        let Some(library) = index::asset_library(conn, asset_id)? else {
            return Ok(None);
        };
        let settings = index::face_settings(conn, &library)?;
        if !settings.enabled {
            return Ok(None);
        }
        let recorded = index::face_decisions_on(conn, &library, &[asset_id.to_owned()])?;
        let names = index::persons(conn, &library)?
            .into_iter()
            .map(|p| (p.person_id, p.name))
            .collect();
        let matched = index::matched_on(conn, asset_id)?.into_iter().collect();
        Ok(Some(AssetFaces {
            library,
            recorded,
            matched,
            names,
        }))
    }

    /// The persons linked to a family member, in every library: `(library, person id)`.
    pub fn persons_of_member(&self, member_id: &str) -> Result<Vec<(LibraryId, String)>> {
        let found = index::persons_of_member(self.index.lock().unwrap().conn(), member_id)?;
        Ok(found
            .into_iter()
            .filter_map(|(lib, person)| LibraryId::parse(&lib).ok().map(|lib| (lib, person)))
            .collect())
    }

    /// The family members linked to a person of the library, each once.
    pub fn members_of_library(&self, library: &LibraryId) -> Result<Vec<String>> {
        Ok(index::members_of_library(self.index.lock().unwrap().conn(), library)?)
    }

    /// Every decision about the faces of `slug`'s assets, those in the trash too.
    pub fn face_decisions(&self, slug: &str) -> Result<FaceDecisions> {
        let lib = self.library(slug)?;
        Ok(index::face_decisions(self.index.lock().unwrap().conn(), &lib)?)
    }
}

/// What [`Viewer::asset_faces`] reads.
#[derive(Debug, Clone)]
pub struct AssetFaces {
    pub library: LibraryId,
    /// The decisions about this asset's faces.
    pub recorded: FaceDecisions,
    /// The person each of its faces is matched to, where no decision says otherwise.
    pub matched: HashMap<FaceBox, String>,
    /// The names of the library's people, by id.
    pub names: HashMap<String, String>,
}

/// The faces of `asset` to show: each face found on it (`found`, each with
/// whether it can be seen clearly enough to ask about, [`Params::unclear`];
/// `None` when it has not been looked at), with the person it was assigned
/// to, or else the one it is `matched` to, or else the person the latest
/// proposal suggests for it (`suggested`) unless that was said not to be them,
/// or else as unknown. An ignored face is left out, and so is a face nobody
/// decided about that is not clear (the proposal's own bar): someone far away
/// in the background is not offered to be named. A face somebody decided
/// about is always shown. An assignment that lands on no face found is shown
/// at its recorded box: it still says who is in the photo. So is a match, on a
/// photo not looked at under the model in use.
///
/// [`Params::unclear`]: super::Params::unclear
pub fn shown_faces(
    asset: &str,
    found: Option<&[(FaceBox, bool)]>,
    recorded: &FaceDecisions,
    matched: &HashMap<FaceBox, String>,
    suggested: impl Fn(&FaceBox) -> Option<String>,
    names: &HashMap<String, String>,
) -> Vec<ShownFace> {
    let detected: Vec<Detected> = found
        .unwrap_or_default()
        .iter()
        .map(|(face_box, _)| Detected {
            face: FaceRef {
                asset: asset.to_owned(),
                face_box: *face_box,
            },
            vector: Vec::new(),
            score: 0.0,
            short_side_px: 0,
            share: None,
            captured: None,
        })
        .collect();
    let clear: HashSet<FaceBox> = found
        .unwrap_or_default()
        .iter()
        .filter(|(_, clear)| *clear)
        .map(|(face_box, _)| *face_box)
        .collect();
    let attached = attach(&detected, recorded);
    let ignored: HashSet<FaceBox> = attached.ignored.iter().map(|(f, _)| f.face_box).collect();
    let assigned: HashMap<FaceBox, &str> = attached
        .decisions
        .iter()
        .filter(|(_, d)| d.verdict == Verdict::Assign)
        .map(|(f, d)| (f.face_box, d.person_id.as_str()))
        .collect();
    let rejected: HashSet<(FaceBox, &str)> = attached
        .decisions
        .iter()
        .filter(|(_, d)| d.verdict == Verdict::Reject)
        .map(|(f, d)| (f.face_box, d.person_id.as_str()))
        .collect();
    let decided: HashSet<FaceBox> = attached.decisions.iter().map(|(f, _)| f.face_box).collect();
    let named = |person: &str, face_box: FaceBox, state: FaceState| ShownFace {
        face_box,
        person_id: Some(person.to_owned()),
        name: names.get(person).cloned(),
        state,
        matched: false,
    };
    let is_matched = |person: &str, face_box: FaceBox| ShownFace {
        matched: true,
        ..named(person, face_box, FaceState::Suggested)
    };
    let mut out = Vec::new();
    for d in &detected {
        let b = d.face.face_box;
        if ignored.contains(&b) {
            continue;
        }
        if let Some(person) = assigned.get(&b) {
            out.push(named(person, b, FaceState::Assigned));
        } else if let Some(person) = matched.get(&b) {
            out.push(is_matched(person, b));
        } else if let Some(person) = suggested(&b).filter(|p| !rejected.contains(&(b, p.as_str()))) {
            out.push(named(&person, b, FaceState::Suggested));
        } else if clear.contains(&b) || decided.contains(&b) {
            out.push(ShownFace {
                face_box: b,
                person_id: None,
                name: None,
                state: FaceState::Unknown,
                matched: false,
            });
        }
    }
    if found.is_none() {
        out.extend(matched.iter().map(|(b, person)| is_matched(person, *b)));
    }
    for d in &attached.unmatched.decisions {
        if d.verdict == Verdict::Assign {
            out.push(named(&d.person_id, d.face.face_box, FaceState::Assigned));
        }
    }
    out.sort_by_key(|f| f.face_box);
    out
}

/// The face at `face_box` in the preview `jpeg`, in a square half as large
/// again as its longer side, moved inside the picture where it can be, as a
/// `size` x `size` JPEG; `None` when the preview does not decode.
pub fn face_jpeg(jpeg: &[u8], face_box: FaceBox, size: u32) -> Option<Vec<u8>> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgb8();
    let (pw, ph) = (f64::from(picture.width()), f64::from(picture.height()));
    let [x, y, w, h] = <[u16; 4]>::from(face_box).map(|v| f64::from(v) / f64::from(FaceBox::FULL));
    let (x, y, w, h) = (x * pw, y * ph, w * pw, h * ph);
    let side = (1.5 * w.max(h)).min(pw).min(ph).max(1.0);
    let left = (x + w / 2.0 - side / 2.0).clamp(0.0, pw - side);
    let top = (y + h / 2.0 - side / 2.0).clamp(0.0, ph - side);
    let cut = image::imageops::crop_imm(&picture, left as u32, top as u32, side as u32, side as u32).to_image();
    let square = image::imageops::resize(&cut, size, size, image::imageops::FilterType::CatmullRom);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&square)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_index::FaceDecision;

    fn bx(x: u16) -> FaceBox {
        FaceBox::new(x, 1000, 1000, 1000).unwrap()
    }

    fn decision(b: FaceBox, person: &str, verdict: Verdict) -> FaceDecision {
        FaceDecision {
            face: FaceRef {
                asset: "a".into(),
                face_box: b,
            },
            person_id: person.into(),
            verdict,
        }
    }

    #[test]
    fn each_face_shows_who_it_is_who_it_may_be_or_nobody_and_ignored_and_unclear_ones_are_left_out() {
        let found = [
            (bx(0), true),
            (bx(2000), true),
            (bx(4000), true),
            (bx(6000), true),
            (bx(8000), false),
        ];
        let recorded = FaceDecisions {
            decisions: vec![
                decision(bx(0), "mum", Verdict::Assign),
                decision(bx(2000), "dad", Verdict::Reject),
                // Recorded under another model, a little off: it still lands.
                decision(FaceBox::new(4050, 1000, 1000, 1000).unwrap(), "dad", Verdict::Assign),
            ],
            ignored: vec![FaceRef {
                asset: "a".into(),
                face_box: bx(6000),
            }],
            skipped: Vec::new(),
        };
        let names = HashMap::from([("mum".to_owned(), "Mum".to_owned()), ("dad".to_owned(), "Dad".to_owned())]);
        let suggested = |b: &FaceBox| (*b == bx(2000)).then(|| "mum".to_owned());
        let shown = shown_faces("a", Some(&found), &recorded, &HashMap::new(), suggested, &names);
        let states: Vec<(u16, Option<&str>, FaceState)> = shown
            .iter()
            .map(|f| (<[u16; 4]>::from(f.face_box)[0], f.name.as_deref(), f.state))
            .collect();
        assert_eq!(
            states,
            [
                (0, Some("Mum"), FaceState::Assigned),
                (2000, Some("Mum"), FaceState::Suggested),
                (4000, Some("Dad"), FaceState::Assigned),
            ]
        );
    }

    #[test]
    fn a_matched_face_says_so_in_a_state_apps_from_before_know_and_a_person_said_no_to_is_not_suggested() {
        let recorded = FaceDecisions {
            decisions: vec![decision(bx(2000), "dad", Verdict::Reject)],
            ..FaceDecisions::default()
        };
        let matched = HashMap::from([(bx(0), "mum".to_owned())]);
        let found = [(bx(0), true), (bx(2000), true)];
        let shown = shown_faces(
            "a",
            Some(&found),
            &recorded,
            &matched,
            |_| Some("dad".to_owned()),
            &HashMap::new(),
        );
        let said: Vec<_> = shown.iter().map(|f| (f.person_id.as_deref(), f.state, f.matched)).collect();
        assert_eq!(
            said,
            [(Some("mum"), FaceState::Suggested, true), (None, FaceState::Unknown, false)]
        );
        // Not looked at under the model in use: it is still her.
        let shown = shown_faces("a", None, &recorded, &matched, |_| None, &HashMap::new());
        assert_eq!((shown.len(), shown[0].matched), (1, true));
        let json = serde_json::to_value(&shown[0]).unwrap();
        assert_eq!(
            (json["state"].as_str(), json["matched"].as_bool()),
            (Some("suggested"), Some(true))
        );
    }

    #[test]
    fn a_face_is_cut_square_from_the_preview_at_the_size_asked_and_kept_inside_it() {
        // Red grows to the right: a cut moved inside keeps the right edge.
        let picture = image::RgbImage::from_fn(400, 300, |x, _| image::Rgb([(x * 255 / 399) as u8, 0, 0]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&picture)
            .unwrap();
        let face_box = FaceBox::new(9000, 4000, 1000, 2000).unwrap();
        let cut = face_jpeg(&jpeg, face_box, 128).unwrap();
        let square = image::load_from_memory(&cut).unwrap().into_rgb8();
        assert_eq!(square.dimensions(), (128, 128));
        assert!(square.get_pixel(127, 64)[0] > 240, "{:?}", square.get_pixel(127, 64));
        assert!(face_jpeg(b"not a jpeg", face_box, 128).is_none());
    }

    #[test]
    fn before_an_asset_is_looked_at_its_assignments_show_at_their_recorded_boxes() {
        let recorded = FaceDecisions {
            decisions: vec![
                decision(bx(0), "mum", Verdict::Assign),
                decision(bx(2000), "dad", Verdict::Reject),
            ],
            ignored: Vec::new(),
            skipped: Vec::new(),
        };
        let shown = shown_faces("a", None, &recorded, &HashMap::new(), |_| None, &HashMap::new());
        assert_eq!(shown.len(), 1);
        assert_eq!((shown[0].face_box, shown[0].state), (bx(0), FaceState::Assigned));
        assert_eq!(shown[0].person_id.as_deref(), Some("mum"));
    }
}
