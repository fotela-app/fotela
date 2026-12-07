//! The model files, and running them with tract.

use crate::align::SIZE;
use crate::ppm::Picture;
use crate::yunet::{self, Detection};
use std::path::Path;
use tract_onnx::prelude::*;
use tract_onnx::tract_core::internal::{ensure, format_err};

/// Finds faces and their five landmarks. MIT, from OpenCV's model zoo.
pub const DETECTOR_FILE: &str = "face_detection_yunet_2026may.onnx";

/// Names what turns the models' outputs into the answer: change it when
/// the decoding, the alignment or the input scaling changes, so that every
/// vector made before is known to be stale.
const PIPELINE: &str = "fotela-faces pipeline 1";

/// A model that describes an aligned face as a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recogniser {
    /// OpenCV's model zoo, Apache-2.0. The default.
    SFace,
    /// Idiap's EdgeFace-base, converted to ONNX; CC BY-NC-SA 4.0, for
    /// personal, non-commercial use.
    EdgeFace,
}

impl Recogniser {
    pub const ALL: [Recogniser; 2] = [Recogniser::SFace, Recogniser::EdgeFace];

    pub fn name(self) -> &'static str {
        match self {
            Recogniser::SFace => "sface",
            Recogniser::EdgeFace => "edgeface",
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            Recogniser::SFace => "face_recognition_sface_2021dec.onnx",
            Recogniser::EdgeFace => "edgeface_base.onnx",
        }
    }

    pub fn dimensions(self) -> usize {
        match self {
            Recogniser::SFace => 128,
            Recogniser::EdgeFace => 512,
        }
    }

    /// What the network takes for one byte of the RGB crop. SFace scales
    /// inside its graph; EdgeFace wants -1..1.
    fn input(self, byte: u8) -> f32 {
        match self {
            Recogniser::SFace => f32::from(byte),
            Recogniser::EdgeFace => (f32::from(byte) / 255.0 - 0.5) / 0.5,
        }
    }
}

type Plan = Arc<TypedRunnableModel>;

/// The detector plans kept, one per padded picture size, the most recently
/// used first. fotela's previews come in a handful of shapes, so a few cover
/// a library; each costs about as much memory as one run.
const PLANS: usize = 8;

/// YuNet, read once; parsed the first time it runs, with a plan for each
/// picture size it has run on lately.
pub struct Detector {
    file: Vec<u8>,
    hash: blake3::Hash,
    /// The model, and where each output named in [`yunet::OUTPUTS`] is among its outputs.
    parsed: Option<(InferenceModel, [usize; 12])>,
    plans: Vec<([usize; 4], Plan)>,
}

impl Detector {
    pub fn read(dir: &Path) -> Result<Detector, String> {
        let file = read(dir, DETECTOR_FILE)?;
        Ok(Detector {
            hash: blake3::hash(&file),
            file,
            parsed: None,
            plans: Vec::new(),
        })
    }

    /// The faces in `picture` scoring at least `min_score`, best first.
    pub fn detect(&mut self, picture: &Picture, min_score: f32) -> TractResult<Vec<Detection>> {
        let (data, shape) = yunet::input(picture);
        let (plan, outlets) = self.plan(shape)?;
        let outputs = plan.run(tvec![Tensor::from_shape(&shape, &data)?.into_tvalue()])?;
        let mut taken: [Vec<f32>; 12] = Default::default();
        for (slot, at) in taken.iter_mut().zip(outlets) {
            *slot = outputs[at].to_plain_array_view::<f32>()?.iter().copied().collect();
        }
        Ok(yunet::decode(&taken, shape[3], shape[2], min_score))
    }

    /// The plan for one padded size, and where the outputs are: a plan with
    /// a symbolic size runs about three times slower, so each size gets its
    /// own, built once.
    fn plan(&mut self, shape: [usize; 4]) -> TractResult<(Plan, [usize; 12])> {
        if self.parsed.is_none() {
            let model = onnx().model_for_read(&mut self.file.as_slice())?;
            // Taken by name: the order of the outputs is the file's, not a promise.
            let names: Vec<String> = model
                .output_outlets()?
                .iter()
                .map(|o| model.outlet_label(*o).unwrap_or(&model.node(o.node).name).to_owned())
                .collect();
            let mut at = [0; 12];
            for (slot, want) in at.iter_mut().zip(yunet::OUTPUTS) {
                *slot = names
                    .iter()
                    .position(|n| n == want)
                    .ok_or_else(|| format_err!("the detector lacks one of its outputs: {names:?}"))?;
            }
            self.parsed = Some((model, at));
        }
        let (model, at) = self.parsed.as_ref().expect("parsed above");
        if let Some(i) = self.plans.iter().position(|(s, _)| *s == shape) {
            let kept = self.plans.remove(i);
            self.plans.insert(0, kept);
        } else {
            let plan: Plan = model
                .clone()
                .with_input_fact(0, f32::fact(shape).into())?
                .into_optimized()?
                .into_runnable()?;
            self.plans.insert(0, (shape, plan));
            self.plans.truncate(PLANS);
        }
        Ok((self.plans[0].1.clone(), *at))
    }
}

fn read(dir: &Path, name: &str) -> Result<Vec<u8>, String> {
    std::fs::read(dir.join(name)).map_err(|e| format!("cannot read the model {}: {e}", dir.join(name).display()))
}

/// A recognition model, read once; its plan is built the first time a face
/// is described.
pub struct Recognition {
    which: Recogniser,
    file: Vec<u8>,
    hash: blake3::Hash,
    plan: Option<Plan>,
}

impl Recognition {
    /// Reads `which` from `dir`. A missing file is an error that names it;
    /// the other recogniser's file is never looked at.
    pub fn read(dir: &Path, which: Recogniser) -> Result<Recognition, String> {
        let file = read(dir, which.file())?;
        Ok(Recognition {
            which,
            hash: blake3::hash(&file),
            file,
            plan: None,
        })
    }

    pub fn which(&self) -> Recogniser {
        self.which
    }

    /// `<name>-<8 hex digits>`: the start of a BLAKE3 hash over [`PIPELINE`]
    /// and the hashes of both files. Another file or another pipeline is
    /// another version, and vectors of two versions are never compared.
    pub fn version(&self, detector: &Detector) -> String {
        let mut all = blake3::Hasher::new();
        all.update(PIPELINE.as_bytes());
        all.update(detector.hash.as_bytes());
        all.update(self.hash.as_bytes());
        format!("{}-{}", self.which.name(), &all.finalize().to_hex()[..8])
    }

    /// The unit-length vector of one aligned crop (`SIZE` x `SIZE`, RGB).
    pub fn vector(&mut self, crop: &[u8]) -> TractResult<Vec<f32>> {
        if self.plan.is_none() {
            // One face at a time: with a fixed batch tract uses its fast kernels.
            let plan = onnx()
                .model_for_read(&mut self.file.as_slice())?
                .with_input_fact(0, f32::fact([1, 3, SIZE, SIZE]).into())?
                .into_optimized()?
                .into_runnable()?;
            self.plan = Some(plan);
        }
        let plan = self.plan.as_ref().expect("built above");
        let mut planes = vec![0f32; 3 * SIZE * SIZE];
        for (i, rgb) in crop.as_chunks::<3>().0.iter().enumerate() {
            for (c, &byte) in rgb.iter().enumerate() {
                planes[c * SIZE * SIZE + i] = self.which.input(byte);
            }
        }
        let input = Tensor::from_shape(&[1, 3, SIZE, SIZE], &planes)?.into_tvalue();
        let output = plan.run(tvec![input])?;
        let vector: Vec<f32> = output[0].to_plain_array_view::<f32>()?.iter().copied().collect();
        ensure!(
            vector.len() == self.which.dimensions(),
            "{} gave {} numbers, not {}",
            self.which.name(),
            vector.len(),
            self.which.dimensions()
        );
        let norm = vector.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt();
        ensure!(
            norm.is_finite() && norm > 0.0,
            "{} gave a vector of length {norm}",
            self.which.name()
        );
        Ok(vector.into_iter().map(|v| (f64::from(v) / norm) as f32).collect())
    }
}
