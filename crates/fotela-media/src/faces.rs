//! Faces through the `fotela-faces` helper program.
//!
//! Finding faces and describing them takes neural networks. They run in
//! `fotela-faces`, a separate program that ships with fotela
//! (`crates/fotela-faces`), with its model files in the folder
//! [`MODELS_DIR`] beside it; a crash or a memory spike in a model ends that
//! process only. Like the RAW helper, it is looked for only next to the
//! executable (or in the folder `FOTELA_FACES_DIR` names), never on `PATH`.
//! The picture goes in on its standard input as a PPM, and the faces come back
//! on its standard output as JSON.
//!
//! A model is used only after it has passed [`FaceHelper::check`] on the
//! photographs in [`KNOWN_FACES`]: every face found where it should be, and
//! the two photographs of one person more alike than any two different
//! people by [`KNOWN_MARGIN`]. SFace, the default, must pass for faces to be
//! offered at all; EdgeFace is offered only when its file is there and it
//! passes too.

use crate::child::{self, Failure};
use image::{ImageFormat, RgbImage};
use serde::Deserialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Names the folder holding the helper and [`MODELS_DIR`] (for packagers and
/// tests). When set and not empty, it is the only place looked in.
pub const DIR_ENV: &str = "FOTELA_FACES_DIR";
/// The folder of model files beside the helper
/// (`scripts/fetch-face-models.sh`).
pub const MODELS_DIR: &str = "fotela-face-models";
/// For a helper that hangs, not for a slow picture: a picture takes well
/// under a second.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// Larger pictures are refused before the helper is started; the helper
/// refuses them too. Faces are found on the 1440-pixel preview.
pub const MAX_SIDE: u32 = 4096;
/// A longer answer is not read: 64 MiB is thousands of faces.
const MAX_ANSWER: u64 = 64 << 20;

/// A model that describes a face as a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaceModel {
    /// OpenCV's SFace, Apache-2.0: the default, with no condition on its use.
    SFace,
    /// Idiap's EdgeFace-base: more accurate, CC BY-NC-SA 4.0, for personal,
    /// non-commercial use only.
    EdgeFace,
}

impl FaceModel {
    pub const ALL: [FaceModel; 2] = [FaceModel::SFace, FaceModel::EdgeFace];

    /// As the helper and the journal name it: `sface` or `edgeface`.
    pub fn name(self) -> &'static str {
        match self {
            FaceModel::SFace => "sface",
            FaceModel::EdgeFace => "edgeface",
        }
    }

    /// The length of its vectors.
    pub fn dimensions(self) -> usize {
        match self {
            FaceModel::SFace => 128,
            FaceModel::EdgeFace => 512,
        }
    }

    /// Its file in [`MODELS_DIR`].
    pub fn file(self) -> &'static str {
        match self {
            FaceModel::SFace => "face_recognition_sface_2021dec.onnx",
            FaceModel::EdgeFace => "edgeface_base.onnx",
        }
    }
}

/// The detector's file in [`MODELS_DIR`], which every model needs.
pub const DETECTOR_FILE: &str = "face_detection_yunet_2026may.onnx";

/// One face, in the pixels of the picture it was found in.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedFace {
    /// Left, top, width, height.
    pub bbox: [f32; 4],
    /// The eye on the picture's left, the other eye, the tip of the nose, the
    /// mouth corner on the picture's left, the other corner.
    pub landmarks: [[f32; 2]; 5],
    /// The detector's confidence, 0 to 1.
    pub score: f32,
    /// Unit length, [`FaceModel::dimensions`] long. Compared by dot product,
    /// and only with vectors of the same version.
    pub vector: Vec<f32>,
}

/// What the helper found in one picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Faces {
    /// The model and the version of its files and of the helper's pipeline,
    /// for example `sface-d7911c85`. Another version means vectors that cannot
    /// be compared with these.
    pub version: String,
    /// Best score first.
    pub faces: Vec<DetectedFace>,
}

/// A photograph the helper must get right, and who is in it.
pub struct KnownPicture {
    pub file: &'static str,
    pub jpeg: &'static [u8],
    /// Each face: who it is, and its box (left, top, width, height) as the
    /// helper finds it.
    pub faces: &'static [(&'static str, [f32; 4])],
}

/// Public-domain NASA photographs (see `assets/faces/README.md`): Sunita
/// Williams in 2004 and in 2018, Peggy Whitson, and the Apollo 11 crew.
pub const KNOWN_FACES: [KnownPicture; 4] = [
    KnownPicture {
        file: "williams-2004.jpg",
        jpeg: include_bytes!("../assets/faces/williams-2004.jpg"),
        faces: &[("Sunita Williams", [194.0, 153.0, 85.0, 111.0])],
    },
    KnownPicture {
        file: "williams-2018.jpg",
        jpeg: include_bytes!("../assets/faces/williams-2018.jpg"),
        faces: &[("Sunita Williams", [188.0, 72.0, 106.0, 139.0])],
    },
    KnownPicture {
        file: "whitson-2001.jpg",
        jpeg: include_bytes!("../assets/faces/whitson-2001.jpg"),
        faces: &[("Peggy Whitson", [226.0, 134.0, 141.0, 180.0])],
    },
    KnownPicture {
        file: "apollo11.jpg",
        jpeg: include_bytes!("../assets/faces/apollo11.jpg"),
        faces: &[
            ("Neil Armstrong", [134.0, 173.0, 53.0, 71.0]),
            ("Michael Collins", [286.0, 85.0, 48.0, 65.0]),
            ("Edwin Aldrin", [439.0, 184.0, 51.0, 68.0]),
        ],
    },
];
/// How far a found box may be from the known one: they must overlap by at
/// least this (intersection over union). Floating point differs a little
/// between processors, never by this much.
pub const KNOWN_BOX_OVERLAP: f32 = 0.7;
/// How much more alike the two photographs of one person must be than any
/// two different people. Measured on 2026-12-05: 0.625 against at most 0.250
/// with SFace, 0.685 against at most 0.146 with EdgeFace.
pub const KNOWN_MARGIN: f32 = 0.2;

/// What [`FaceHelper::check`] measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub version: String,
    /// The least alike two faces of one person were.
    pub same: f32,
    /// The most alike two different people were.
    pub different: f32,
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceHelper {
    program: PathBuf,
    /// Arguments before the helper's own (stand-ins in tests only).
    prefix: Vec<OsString>,
    models: PathBuf,
    timeout: Duration,
}

impl FaceHelper {
    /// `dir/fotela-faces` (+ EXE_SUFFIX) with the models in
    /// `dir/fotela-face-models`, time limit [`TIMEOUT`]. Whether they exist
    /// is not checked here; [`works`](FaceHelper::works) says.
    pub fn in_folder(dir: &Path) -> FaceHelper {
        FaceHelper {
            program: dir.join(executable("fotela-faces")),
            prefix: Vec::new(),
            models: dir.join(MODELS_DIR),
            timeout: TIMEOUT,
        }
    }

    /// The same program with the models in `dir` instead.
    pub fn with_models(self, dir: &Path) -> FaceHelper {
        FaceHelper {
            models: dir.to_path_buf(),
            ..self
        }
    }

    pub fn with_timeout(self, timeout: Duration) -> FaceHelper {
        FaceHelper { timeout, ..self }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn models(&self) -> &Path {
        &self.models
    }

    /// For people: always `fotela-faces (included)`.
    pub fn describe(&self) -> String {
        "fotela-faces (included)".to_owned()
    }

    /// Whether the files `model` needs are in the models folder.
    pub fn has(&self, model: FaceModel) -> bool {
        [DETECTOR_FILE, model.file()].iter().all(|f| self.models.join(f).is_file())
    }

    /// The faces in `picture`, described by `model`. Not checked: use
    /// [`FaceEngine::detect`], which only runs a model that passed.
    pub fn detect(&self, picture: &RgbImage, model: FaceModel) -> Result<Faces, String> {
        let (width, height) = picture.dimensions();
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(format!(
                "fotela-faces: a {width} x {height} picture is refused; each side must be 1 to {MAX_SIDE}"
            ));
        }
        let mut input = format!("P6\n{width} {height}\n255\n").into_bytes();
        input.extend_from_slice(picture.as_raw());
        let mut args = self.prefix.clone();
        args.extend(["detect".into(), "--models".into(), self.models.clone().into_os_string()]);
        args.extend(["--model".into(), model.name().into()]);
        let exited = match child::run(&self.program, &args, input, self.timeout, MAX_ANSWER) {
            Ok(exited) => exited,
            Err(Failure::NotStarted(e)) => return Err(format!("fotela-faces cannot be started: {e}")),
            Err(Failure::Lost(e)) => return Err(format!("fotela-faces cannot be waited for: {e}")),
            Err(Failure::GaveUp) => {
                return Err(format!("fotela-faces: gave up: no answer after {} s", self.timeout.as_secs()));
            }
        };
        if !exited.status.success() {
            return Err(format!(
                "fotela-faces failed ({}): {}",
                exited.status,
                exited.last_complaint()
            ));
        }
        parse_answer(&exited.stdout, model)
    }

    /// Whether `model` finds every face of [`KNOWN_FACES`] where it is, and
    /// finds the two photographs of one person more alike than any two
    /// different people by [`KNOWN_MARGIN`]. Two faces in one photograph
    /// count as different people. Returns the version that passed.
    pub fn check(&self, model: FaceModel) -> Result<Checked, String> {
        if !self.has(model) {
            return Err(format!(
                "{} or {DETECTOR_FILE} is not in {}",
                model.file(),
                self.models.display()
            ));
        }
        let mut version: Option<String> = None;
        let mut seen: Vec<(&str, Vec<f32>)> = Vec::new();
        for known in &KNOWN_FACES {
            let picture = image::load_from_memory_with_format(known.jpeg, ImageFormat::Jpeg)
                .map_err(|e| format!("{}: {e}", known.file))?
                .into_rgb8();
            let found = self.detect(&picture, model)?;
            if version.as_ref().is_some_and(|v| *v != found.version) {
                return Err(format!("{}'s version changed while it was checked", model.name()));
            }
            version = Some(found.version);
            if found.faces.len() != known.faces.len() {
                return Err(format!(
                    "{} finds {} faces in {}, not {}",
                    model.name(),
                    found.faces.len(),
                    known.file,
                    known.faces.len()
                ));
            }
            for (who, want) in known.faces {
                let face = found
                    .faces
                    .iter()
                    .find(|f| overlap(f.bbox, *want) >= KNOWN_BOX_OVERLAP)
                    .ok_or_else(|| format!("{} does not find {who}'s face in {} at {want:?}", model.name(), known.file))?;
                seen.push((who, face.vector.clone()));
            }
        }
        let (mut same, mut different) = (f32::INFINITY, f32::NEG_INFINITY);
        for (i, (a, u)) in seen.iter().enumerate() {
            for (b, v) in &seen[i + 1..] {
                let cosine: f32 = u.iter().zip(v).map(|(x, y)| x * y).sum();
                if a == b {
                    same = same.min(cosine);
                } else {
                    different = different.max(cosine);
                }
            }
        }
        let gap = same - different;
        if gap.is_nan() || gap < KNOWN_MARGIN {
            return Err(format!(
                "{} finds one person's photographs {same:.3} alike and two different people {different:.3} alike: \
                 less than {KNOWN_MARGIN} apart",
                model.name()
            ));
        }
        Ok(Checked {
            version: version.unwrap_or_default(),
            same,
            different,
        })
    }

    /// Checks every model. Ok when SFace, the default, passes, with every
    /// model that passed; a model whose file is missing or that fails is
    /// left out.
    pub fn works(&self) -> Result<FaceEngine, String> {
        let mut models = vec![(FaceModel::SFace, self.check(FaceModel::SFace)?.version)];
        for model in FaceModel::ALL.into_iter().filter(|m| *m != FaceModel::SFace) {
            if let Ok(checked) = self.check(model) {
                models.push((model, checked.version));
            }
        }
        Ok(FaceEngine {
            helper: self.clone(),
            models,
        })
    }
}

/// Intersection over union of two boxes (left, top, width, height).
fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = ((a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0])).max(0.0);
    let h = ((a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1])).max(0.0);
    let inter = w * h;
    inter / (a[2] * a[3] + b[2] * b[3] - inter)
}

#[derive(Deserialize)]
struct Answer {
    model: String,
    faces: Vec<AnswerFace>,
}

#[derive(Deserialize)]
struct AnswerFace {
    #[serde(rename = "box")]
    bbox: [f32; 4],
    landmarks: [[f32; 2]; 5],
    score: f32,
    vector: Vec<f32>,
}

/// The helper's answer for `model`, refused unless it is exactly what was
/// asked for: the model's own version name, and finite numbers with vectors
/// of the model's length and of unit length.
fn parse_answer(bytes: &[u8], model: FaceModel) -> Result<Faces, String> {
    let answer: Answer = serde_json::from_slice(bytes).map_err(|e| format!("fotela-faces wrote something unreadable: {e}"))?;
    let hash = answer.model.strip_prefix(model.name()).and_then(|r| r.strip_prefix('-'));
    if !hash.is_some_and(|h| h.len() == 8 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
        return Err(format!(
            "fotela-faces answered for {:?}, not for {}",
            answer.model,
            model.name()
        ));
    }
    let mut faces = Vec::with_capacity(answer.faces.len());
    for face in answer.faces {
        let numbers = face.bbox.iter().chain(face.landmarks.as_flattened()).chain(&face.vector);
        let length = face.vector.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt();
        if face.vector.len() != model.dimensions()
            || !(0.0..=1.0).contains(&face.score)
            || !numbers.clone().all(|v| v.is_finite())
            || (length - 1.0).abs() > 1e-3
        {
            return Err(format!(
                "fotela-faces gave a face that is not one {} describes: {} numbers of length {length:.4}, score {}",
                model.name(),
                face.vector.len(),
                face.score
            ));
        }
        faces.push(DetectedFace {
            bbox: face.bbox,
            landmarks: face.landmarks,
            score: face.score,
            vector: face.vector,
        });
    }
    Ok(Faces {
        version: answer.model,
        faces,
    })
}

/// A helper that passed its check, with the models that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceEngine {
    helper: FaceHelper,
    models: Vec<(FaceModel, String)>,
}

impl FaceEngine {
    pub fn helper(&self) -> &FaceHelper {
        &self.helper
    }

    /// The models that passed and their versions; SFace is always first.
    pub fn models(&self) -> &[(FaceModel, String)] {
        &self.models
    }

    /// The version `model` passed its check with, or `None` when it is not
    /// offered.
    pub fn version(&self, model: FaceModel) -> Option<&str> {
        self.models.iter().find(|(m, _)| *m == model).map(|(_, v)| v.as_str())
    }

    /// The faces in `picture`, by a model that passed. An answer of another
    /// version than the one checked (its files were changed since) is refused.
    pub fn detect(&self, picture: &RgbImage, model: FaceModel) -> Result<Faces, String> {
        let checked = self
            .version(model)
            .ok_or_else(|| format!("{} is not offered: it is missing or did not pass its check", model.name()))?;
        let faces = self.helper.detect(picture, model)?;
        if faces.version != checked {
            return Err(format!(
                "{}'s files changed after they were checked: {checked} is now {}",
                model.name(),
                faces.version
            ));
        }
        Ok(faces)
    }
}

/// The helper in the folder `set` (the value of `FOTELA_FACES_DIR`) names, or
/// else beside `exe`, as for the RAW helper ([`crate::raw::helper_folder`]).
pub fn helper_in(set: Option<&OsStr>, exe: Option<&Path>) -> Option<FaceHelper> {
    crate::raw::helper_folder(set, exe).map(|dir| FaceHelper::in_folder(&dir))
}

/// The engine this process uses: the helper of [`helper_in`], if it
/// [`works`](FaceHelper::works). Found once, on first use, which runs it on
/// every known picture with every model (about a second).
pub fn face_engine() -> Option<&'static FaceEngine> {
    static CHOSEN: OnceLock<Option<FaceEngine>> = OnceLock::new();
    CHOSEN
        .get_or_init(|| {
            let helper = helper_in(std::env::var_os(DIR_ENV).as_deref(), crate::running_exe().as_deref())?;
            helper.works().ok()
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// What the environment is said to have, e.g.
    /// `FOTELA_TEST_FACES="included=works"`: the helper that came with fotela
    /// with both of its models. `sface=` and `edgeface=` speak of one model;
    /// `refused` says a model must not pass. Without it the tests only report
    /// what they found, and a model not found has shown nothing.
    fn expectation(model: FaceModel) -> Option<bool> {
        let spec = std::env::var("FOTELA_TEST_FACES").ok()?;
        let mut said = None;
        for pair in spec.split(',') {
            let (name, state) = pair
                .split_once('=')
                .unwrap_or_else(|| panic!("FOTELA_TEST_FACES: {pair:?} is not name=state"));
            let state = match state {
                "works" => true,
                "refused" => false,
                other => panic!("FOTELA_TEST_FACES: {other:?} is neither works nor refused"),
            };
            match name {
                "included" => said = said.or(Some(state)),
                n if n == model.name() => said = Some(state),
                n if FaceModel::ALL.iter().any(|m| m.name() == n) => {}
                other => panic!("FOTELA_TEST_FACES: {other:?} is not included, sface or edgeface"),
            }
        }
        said
    }

    fn this_helper() -> Option<FaceHelper> {
        helper_in(std::env::var_os(DIR_ENV).as_deref(), crate::running_exe().as_deref())
    }

    /// The models that pass on this machine. Panics when the environment was
    /// said to have one and it does not pass, so that no test of a real model
    /// passes vacuously then.
    fn passing() -> Vec<(FaceModel, FaceHelper)> {
        let Some(helper) = this_helper() else {
            assert!(
                FaceModel::ALL.iter().all(|m| expectation(*m) != Some(true)),
                "FOTELA_TEST_FACES says a model works, but there is no folder to look in"
            );
            return Vec::new();
        };
        let mut found = Vec::new();
        for model in FaceModel::ALL {
            if let Err(why) = helper.check(model) {
                eprintln!("{}: {}: NOT TESTED ({why})", helper.describe(), model.name());
                assert_ne!(
                    expectation(model),
                    Some(true),
                    "FOTELA_TEST_FACES says {} works",
                    model.name()
                );
            } else {
                found.push((model, helper.clone()));
            }
        }
        found
    }

    #[test]
    fn faces_are_offered_by_exactly_the_models_that_pass_on_the_known_photographs() {
        let mut passed = Vec::new();
        if let Some(helper) = this_helper() {
            eprintln!(
                "{}: {} with {}",
                helper.describe(),
                helper.program().display(),
                helper.models().display()
            );
            for model in FaceModel::ALL {
                let started = Instant::now();
                let verdict = helper.check(model);
                match &verdict {
                    Ok(c) => eprintln!(
                        "{}: works as {} in {:.2} s: one person {:.3} alike at least, different people {:.3} at most",
                        model.name(),
                        c.version,
                        started.elapsed().as_secs_f64(),
                        c.same,
                        c.different
                    ),
                    Err(why) => eprintln!("{}: not used, NOT TESTED ({why})", model.name()),
                }
                if let Some(expected) = expectation(model) {
                    assert_eq!(verdict.is_ok(), expected, "{}: {verdict:?}", model.name());
                }
                if let Ok(c) = verdict {
                    passed.push((model, c.version));
                }
            }
        } else {
            eprintln!("no folder to look for fotela-faces in: NOT TESTED");
            assert!(FaceModel::ALL.iter().all(|m| expectation(*m) != Some(true)));
        }
        let offered = face_engine().map(|e| e.models().to_vec()).unwrap_or_default();
        if passed.first().is_some_and(|(m, _)| *m == FaceModel::SFace) {
            assert_eq!(offered, passed);
        } else {
            assert!(offered.is_empty(), "without SFace no face model is offered: {offered:?}");
        }
    }

    #[test]
    fn each_known_photograph_gets_unit_vectors_and_landmarks_inside_its_faces() {
        for (model, helper) in passing() {
            for known in &KNOWN_FACES {
                let picture = image::load_from_memory(known.jpeg).unwrap().into_rgb8();
                let started = Instant::now();
                let found = helper.detect(&picture, model).unwrap();
                let took = started.elapsed();
                eprintln!(
                    "{} {} ({} x {}): {} faces in {} ms",
                    found.version,
                    known.file,
                    picture.width(),
                    picture.height(),
                    found.faces.len(),
                    took.as_millis()
                );
                for face in &found.faces {
                    eprintln!("    box {:?} score {:.3}", face.bbox.map(|v| v.round()), face.score);
                    assert_eq!(face.vector.len(), model.dimensions());
                    let [x, y, w, h] = face.bbox;
                    for [lx, ly] in face.landmarks {
                        assert!(
                            lx > x && lx < x + w && ly > y && ly < y + h,
                            "{:?} {:?}",
                            face.landmarks,
                            face.bbox
                        );
                    }
                }
                let scores: Vec<f32> = found.faces.iter().map(|f| f.score).collect();
                assert!(scores.is_sorted_by(|a, b| a >= b), "best first: {scores:?}");
            }
        }
    }

    #[test]
    fn a_missing_edgeface_file_leaves_sface_working() {
        let Some((_, helper)) = passing().into_iter().find(|(m, _)| *m == FaceModel::SFace) else {
            eprintln!("SFace does not pass here: NOT TESTED");
            return;
        };
        let only = tempfile::tempdir().unwrap();
        for file in [DETECTOR_FILE, FaceModel::SFace.file()] {
            let (from, to) = (helper.models().join(file), only.path().join(file));
            std::fs::hard_link(&from, &to)
                .or_else(|_| std::fs::copy(&from, &to).map(|_| ()))
                .unwrap();
        }
        let helper = helper.with_models(only.path());
        let engine = helper.works().unwrap();
        assert_eq!(engine.models().len(), 1);
        assert_eq!(engine.version(FaceModel::EdgeFace), None);
        let why = helper.check(FaceModel::EdgeFace).unwrap_err();
        assert!(why.contains("edgeface_base.onnx"), "{why}");
        let refused = engine.detect(&RgbImage::new(8, 8), FaceModel::EdgeFace).unwrap_err();
        assert!(refused.contains("not offered"), "{refused}");
        eprintln!("exercised with {}", engine.version(FaceModel::SFace).unwrap());
    }

    #[test]
    fn the_known_photographs_are_small_and_each_is_in_the_readme() {
        let readme = include_str!("../assets/faces/README.md");
        for known in &KNOWN_FACES {
            assert!(known.jpeg.len() <= 100_000, "{}: {} bytes", known.file, known.jpeg.len());
            let picture = image::load_from_memory_with_format(known.jpeg, ImageFormat::Jpeg).unwrap();
            assert!(picture.width().max(picture.height()) <= 640, "{}", known.file);
            assert!(readme.contains(&format!("`{}`", known.file)), "{}", known.file);
        }
    }

    #[test]
    fn a_missing_helper_means_no_faces() {
        let empty = tempfile::tempdir().unwrap();
        let helper = FaceHelper::in_folder(empty.path());
        assert!(helper.works().is_err());
        let why = helper.detect(&RgbImage::new(8, 8), FaceModel::SFace).unwrap_err();
        assert!(why.contains("cannot be started"), "{why}");
        assert_eq!(
            helper_in(Some(empty.path().as_os_str()), Some(&std::env::current_exe().unwrap())),
            Some(helper),
            "a set folder is the only one looked in"
        );
    }

    #[test]
    fn a_picture_larger_than_the_helper_takes_is_refused_without_running_it() {
        let helper = FaceHelper::in_folder(Path::new("/nonexistent"));
        let why = helper.detect(&RgbImage::new(MAX_SIDE + 1, 1), FaceModel::SFace).unwrap_err();
        assert!(why.contains("each side must be"), "{why}");
    }

    /// A version name, a face and its vector of `n` numbers, as the helper
    /// writes them.
    fn answer(model: &str, n: usize, scale: f32) -> String {
        let v = (1.0 / n as f32).sqrt() * scale;
        let vector = vec![v.to_string(); n].join(",");
        format!(
            r#"{{"model":"{model}","faces":[{{"box":[1,2,30,40],"landmarks":[[5,6],[7,8],[9,10],[11,12],[13,14]],"score":0.9,"vector":[{vector}]}}]}}"#
        )
    }

    #[test]
    fn an_answer_is_read_as_the_model_version_and_its_faces() {
        let faces = parse_answer(answer("sface-0123abcd", 128, 1.0).as_bytes(), FaceModel::SFace).unwrap();
        assert_eq!(faces.version, "sface-0123abcd");
        assert_eq!(faces.faces.len(), 1);
        let face = &faces.faces[0];
        assert_eq!(face.bbox, [1.0, 2.0, 30.0, 40.0]);
        assert_eq!(face.landmarks[4], [13.0, 14.0]);
        assert_eq!((face.score, face.vector.len()), (0.9, 128));
        let none = parse_answer(br#"{"model":"edgeface-ffffffff","faces":[]}"#, FaceModel::EdgeFace).unwrap();
        assert!(none.faces.is_empty());
    }

    #[test]
    fn an_answer_that_is_not_what_was_asked_for_is_refused() {
        let cases = [
            (answer("edgeface-0123abcd", 128, 1.0), "another model"),
            (answer("sface-0123ABCD", 128, 1.0), "a version that is not lowercase hex"),
            (answer("sface", 128, 1.0), "no version"),
            (answer("sface-0123abcd", 512, 1.0), "a vector of another length"),
            (answer("sface-0123abcd", 128, 1.1), "a vector that is not of unit length"),
            (answer("sface-0123abcd", 128, 1.0).replace("0.9", "1.5"), "a score above 1"),
            ("not json".to_owned(), "not JSON"),
        ];
        for (text, what) in cases {
            let why = parse_answer(text.as_bytes(), FaceModel::SFace).expect_err(what);
            eprintln!("{what}: {why}");
        }
    }

    #[cfg(unix)]
    fn stand_in(script: &str, timeout: Duration) -> FaceHelper {
        FaceHelper {
            program: "/bin/sh".into(),
            prefix: vec!["-c".into(), script.into(), "fotela-faces".into()],
            models: "/nonexistent".into(),
            timeout,
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_helper_is_asked_for_the_model_by_name_and_given_the_picture_as_a_ppm() {
        // Answers only when its arguments and the first bytes of its input are
        // as fotela-faces expects them.
        let script = r#"[ "$*" = "detect --models /nonexistent --model edgeface" ] || exit 3
            [ "$(head -c 11)" = "P6
3 2
255" ] || exit 4
            cat >/dev/null
            echo '{"model":"edgeface-00000000","faces":[]}'"#;
        let helper = stand_in(script, Duration::from_secs(30));
        let faces = helper.detect(&RgbImage::new(3, 2), FaceModel::EdgeFace).unwrap();
        assert_eq!(faces.version, "edgeface-00000000");
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_fails_or_hangs_gives_an_error_and_no_faces() {
        let failing = stand_in(
            "cat >/dev/null; echo 'fotela-faces: cannot read the model' >&2; exit 1",
            TIMEOUT,
        );
        let why = failing.detect(&RgbImage::new(4, 4), FaceModel::SFace).unwrap_err();
        assert!(why.contains("cannot read the model"), "{why}");
        let hanging = stand_in("exec sleep 30", Duration::from_secs(1));
        let started = Instant::now();
        let why = hanging.detect(&RgbImage::new(4, 4), FaceModel::SFace).unwrap_err();
        assert!(why.contains("gave up"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }

    #[cfg(unix)]
    #[test]
    fn an_engine_refuses_an_answer_of_another_version_than_it_checked() {
        let helper = stand_in(r#"cat >/dev/null; echo '{"model":"sface-11111111","faces":[]}'"#, TIMEOUT);
        let engine = FaceEngine {
            helper,
            models: vec![(FaceModel::SFace, "sface-00000000".into())],
        };
        let why = engine.detect(&RgbImage::new(4, 4), FaceModel::SFace).unwrap_err();
        assert!(why.contains("changed after they were checked"), "{why}");
    }

    #[test]
    fn boxes_overlap_by_their_shared_area_over_their_union() {
        assert_eq!(overlap([0.0, 0.0, 10.0, 10.0], [0.0, 0.0, 10.0, 10.0]), 1.0);
        assert_eq!(overlap([0.0, 0.0, 10.0, 10.0], [20.0, 0.0, 10.0, 10.0]), 0.0);
        assert!((overlap([0.0, 0.0, 10.0, 10.0], [5.0, 0.0, 10.0, 10.0]) - 50.0 / 150.0).abs() < 1e-6);
    }
}
