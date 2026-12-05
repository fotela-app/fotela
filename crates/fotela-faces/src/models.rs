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

/// The two model files of one run, read whole.
pub struct Files {
    detector: Vec<u8>,
    recogniser: Vec<u8>,
    which: Recogniser,
}

impl Files {
    /// Reads the detector and `which` from `dir`. A missing file is an error
    /// that names it; the other recogniser's file is never looked at.
    pub fn read(dir: &Path, which: Recogniser) -> Result<Files, String> {
        let read = |name: &str| {
            std::fs::read(dir.join(name)).map_err(|e| format!("cannot read the model {}: {e}", dir.join(name).display()))
        };
        Ok(Files {
            detector: read(DETECTOR_FILE)?,
            recogniser: read(which.file())?,
            which,
        })
    }

    /// `<name>-<8 hex digits>`: the start of a BLAKE3 hash over [`PIPELINE`]
    /// and the hashes of both files. Another file or another pipeline is
    /// another version, and vectors of two versions are never compared.
    pub fn version(&self) -> String {
        let mut all = blake3::Hasher::new();
        all.update(PIPELINE.as_bytes());
        all.update(blake3::hash(&self.detector).as_bytes());
        all.update(blake3::hash(&self.recogniser).as_bytes());
        format!("{}-{}", self.which.name(), &all.finalize().to_hex()[..8])
    }

    /// The faces in `picture` scoring at least `min_score`, best first.
    pub fn detect(&self, picture: &Picture, min_score: f32) -> TractResult<Vec<Detection>> {
        let (data, shape) = yunet::input(picture);
        let model = onnx()
            .model_for_read(&mut self.detector.as_slice())?
            .with_input_fact(0, f32::fact(shape).into())?;
        // Taken by name: the order of the outputs is the file's, not a promise.
        let names: Vec<String> = model
            .output_outlets()?
            .iter()
            .map(|o| model.outlet_label(*o).unwrap_or(&model.node(o.node).name).to_owned())
            .collect();
        let at = yunet::OUTPUTS.map(|want| names.iter().position(|n| n == want));
        // One plan for this picture's padded size: a plan with a symbolic
        // size runs about three times slower, and the helper sees one picture.
        let plan: Plan = model.into_optimized()?.into_runnable()?;
        let outputs = plan.run(tvec![Tensor::from_shape(&shape, &data)?.into_tvalue()])?;
        let mut taken: [Vec<f32>; 12] = Default::default();
        for (slot, at) in taken.iter_mut().zip(at) {
            let at = at.ok_or_else(|| format_err!("the detector lacks one of its outputs: {names:?}"))?;
            *slot = outputs[at].to_plain_array_view::<f32>()?.iter().copied().collect();
        }
        Ok(yunet::decode(&taken, shape[3], shape[2], min_score))
    }

    /// A plan for the recogniser, one face at a time: with a fixed batch
    /// tract uses its fast kernels.
    pub fn recogniser(&self) -> TractResult<Recognise> {
        let plan = onnx()
            .model_for_read(&mut self.recogniser.as_slice())?
            .with_input_fact(0, f32::fact([1, 3, SIZE, SIZE]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Recognise { plan, which: self.which })
    }
}

pub struct Recognise {
    plan: Plan,
    which: Recogniser,
}

impl Recognise {
    /// The unit-length vector of one aligned crop (`SIZE` x `SIZE`, RGB).
    pub fn vector(&self, crop: &[u8]) -> TractResult<Vec<f32>> {
        let mut planes = vec![0f32; 3 * SIZE * SIZE];
        for (i, rgb) in crop.as_chunks::<3>().0.iter().enumerate() {
            for (c, &byte) in rgb.iter().enumerate() {
                planes[c * SIZE * SIZE + i] = self.which.input(byte);
            }
        }
        let input = Tensor::from_shape(&[1, 3, SIZE, SIZE], &planes)?.into_tvalue();
        let output = self.plan.run(tvec![input])?;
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
