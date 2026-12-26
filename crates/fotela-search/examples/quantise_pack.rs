//! Makes the two model files of the pack `eg2q8` from those of `eg2`: the weights of the matrix
//! products in 8 bits (Q8_0), written in tract's own NNEF form, which carries them; ONNX does not
//! as tract reads it. `scripts/build-search-pack.sh` runs this.
//!
//! The same input gives the same bytes on every run. tract names some constants by the order its
//! hash maps give them, so each node is named here by its place in the graph, and its writer is
//! asked for an archive with sorted files and fixed times.
//!
//!     quantise_pack <folder of eg2> <output folder>

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use tract_nnef::prelude::*;
use tract_onnx::WithOnnx;
use tract_onnx::tract_core::ops::matmul::de_block_quant::{BlockQuantConfig, BlockQuantTransform};
use tract_onnx::tract_core::transform::ModelTransform;
use tract_onnx::tract_hir::prelude::*;
use tract_transformers::WithTractTransformers;

/// The photo encoder, for 630 patches of 16 by 16 pixels: the shapes `Eg2::open` gives it.
fn vision(eg2: &Path) -> TractResult<TypedModel> {
    tract_onnx::onnx()
        .with_ignore_output_shapes(true)
        .with_ignore_value_info(true)
        .model_for_path(eg2.join("vision_encoder.onnx"))?
        .with_input_fact(0, f32::fact([1, 630, 768]).into())?
        .with_input_fact(1, i64::fact([1, 630, 2]).into())?
        .into_typed()?
        .into_decluttered()
}

/// The backbone, for any length.
fn backbone(eg2: &Path) -> TractResult<TypedModel> {
    let model = tract_onnx::onnx().model_for_path(eg2.join("backbone.onnx"))?;
    let length = model.symbols.sym("S");
    model
        .with_input_fact(0, f32::fact([1.to_dim(), length.to_dim(), 512.to_dim()]).into())?
        .with_input_fact(1, i64::fact([1.to_dim(), length.to_dim()]).into())?
        .into_typed()?
        .into_decluttered()
}

fn write(mut model: TypedModel, path: &Path) -> TractResult<()> {
    BlockQuantTransform::from_config(BlockQuantConfig { format: "Q8_0".into() })?.transform(&mut model)?;
    for (place, node) in model.eval_order()?.into_iter().enumerate() {
        model.nodes[node].name = format!("n{place}");
    }
    let nnef = tract_nnef::nnef().with_onnx().with_tract_transformers();
    let file = BufWriter::new(File::create(path)?);
    let file = nnef.write_to_tar_with_config(&model, file, false, true)?;
    file.into_inner()?.sync_all()?;
    Ok(())
}

fn main() -> TractResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [eg2, out] = args.as_slice() else {
        eprintln!("usage: quantise_pack <folder of eg2> <output folder>");
        std::process::exit(2);
    };
    let (eg2, out) = (Path::new(eg2), Path::new(out));
    write(vision(eg2)?, &out.join("vision.q8.nnef.tar"))?;
    write(backbone(eg2)?, &out.join("backbone.q8.nnef.tar"))
}
