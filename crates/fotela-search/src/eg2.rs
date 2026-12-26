//! The `eg2` family: EmbeddingGemma 2 on tract.
//!
//! A photo: the resize transformers does ([`crate::resize`]), patches of
//! `patch` pixels with their positions, Google's published photo encoder
//! (its soft tokens), then the backbone over `[bos, image_start, soft tokens…,
//! image_end, eos]`. A query: the tokenizer over the prompt and the text, then
//! the backbone over the tokens. A token's embedding is its row of the token
//! table, read from its file: the table is not held in memory. The backbone
//! takes any length, so nothing is padded.

use crate::family::Family;
use crate::pack::{Eg2Params, Pack};
use crate::resize::resize_rgb8;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use tract_onnx::prelude::*;
use tract_transformers::WithTractTransformers;

type Plan = Arc<TypedSimplePlan>;

pub struct Eg2 {
    params: Eg2Params,
    dim: usize,
    /// The photo encoder; none when loaded for texts only.
    vision: Option<Plan>,
    backbone: Plan,
    words: File,
    tokenizer: tokenizers::Tokenizer,
}

fn tract(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The model of a file ending in `.nnef.tar`, tract's own form, which carries 8-bit weights and its
/// inputs' shapes (`examples/quantise_pack.rs` made it); nothing of any other file, an ONNX one.
/// The ending tells, not a field of [`Eg2Params`]: a field would change `eg2`'s identity.
fn nnef(path: &std::path::Path) -> Option<TractResult<Plan>> {
    path.to_str().is_some_and(|p| p.ends_with(".nnef.tar")).then(|| {
        let reader = tract_nnef::nnef().with_onnx().with_tract_transformers();
        reader.model_for_path(path)?.into_optimized()?.into_runnable()
    })
}

impl Eg2 {
    /// `texts_only` leaves the photo encoder out: about 0.7 GB less memory.
    pub fn open(pack: &Pack, texts_only: bool) -> Result<Eg2, String> {
        let params = pack.known.eg2.ok_or("the pack has no eg2 parameters")?;
        let p = &params;
        if p.patch == 0 || p.pool == 0 || p.soft_tokens == 0 || p.width == 0 || pack.known.dim > p.output {
            return Err("the pack's eg2 parameters are not usable".into());
        }
        let patches = p.soft_tokens * p.pool * p.pool;
        let patch_len = p.patch * p.patch * 3;
        let vision = if texts_only {
            None
        } else {
            let path = pack.file(p.vision_encoder)?;
            let onnx = || {
                tract_onnx::onnx()
                    .with_ignore_output_shapes(true)
                    .with_ignore_value_info(true)
                    .model_for_path(&path)?
                    .with_input_fact(0, f32::fact([1, patches, patch_len]).into())?
                    .with_input_fact(1, i64::fact([1, patches, 2]).into())?
                    .into_optimized()?
                    .into_runnable()
            };
            let plan = nnef(&path)
                .unwrap_or_else(onnx)
                .map_err(|e| format!("the photo encoder cannot be run: {}", tract(e)))?;
            Some(plan)
        };
        // The backbone's own shape information is needed to analyse its
        // symbolic length: it is not ignored, as the photo encoder's is. The
        // length is a symbol of the model's own scope.
        let path = pack.file(p.backbone)?;
        let onnx = || {
            let model = tract_onnx::onnx().model_for_path(&path)?;
            let length = model.symbols.sym("S");
            model
                .with_input_fact(0, f32::fact([1.to_dim(), length.to_dim(), p.width.to_dim()]).into())?
                .with_input_fact(1, i64::fact([1.to_dim(), length.to_dim()]).into())?
                .into_optimized()?
                .into_runnable()
        };
        let backbone = nnef(&path)
            .unwrap_or_else(onnx)
            .map_err(|e| format!("the backbone cannot be run: {}", tract(e)))?;
        let words_path = pack.file(p.words)?;
        let words = File::open(&words_path).map_err(|e| format!("cannot open {}: {e}", words_path.display()))?;
        let want = u64::from(p.vocabulary) * p.width as u64 * 4;
        let size = words.metadata().map_err(|e| e.to_string())?.len();
        if size != want {
            return Err(format!("{} is {size} bytes, not {want}", words_path.display()));
        }
        let tokenizer = tokenizers::Tokenizer::from_file(pack.file(p.tokenizer)?)
            .map_err(|e| format!("the tokenizer cannot be read: {e}"))?;
        Ok(Eg2 {
            params,
            dim: pack.known.dim,
            vision,
            backbone,
            words,
            tokenizer,
        })
    }

    /// The embedding of each token of `ids`, `width` numbers each, read from
    /// the token table.
    fn rows(&mut self, ids: &[u32], into: &mut Vec<f32>) -> Result<(), String> {
        let width = self.params.width;
        let mut row = vec![0u8; width * 4];
        for &id in ids {
            if id >= self.params.vocabulary {
                return Err(format!("token {id} is outside the table"));
            }
            self.words
                .seek(SeekFrom::Start(u64::from(id) * row.len() as u64))
                .and_then(|_| self.words.read_exact(&mut row))
                .map_err(|e| format!("cannot read the token table: {e}"))?;
            into.extend(row.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
        }
        Ok(())
    }

    /// The backbone over `embeds` (`width` numbers a token), cut to `dim`
    /// and made unit.
    fn backbone(&self, embeds: Vec<f32>) -> Result<Vec<f32>, String> {
        let width = self.params.width;
        let n = embeds.len() / width;
        let out = self
            .backbone
            .run(tvec![
                Tensor::from_shape(&[1, n, width], &embeds).map_err(tract)?.into_tvalue(),
                Tensor::from_shape(&[1, n], &vec![1i64; n]).map_err(tract)?.into_tvalue(),
            ])
            .map_err(|e| format!("the backbone failed: {}", tract(e)))?;
        let full = out[0].to_plain_array_view::<f32>().map_err(tract)?;
        if full.len() != self.params.output {
            return Err(format!(
                "the backbone gave {} numbers, not {}",
                full.len(),
                self.params.output
            ));
        }
        unit(full.iter().take(self.dim).copied().collect())
    }
}

/// `v` scaled to unit length; refused when it has none.
pub fn unit(mut v: Vec<f32>) -> Result<Vec<f32>, String> {
    let length = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    if !length.is_finite() || length < 1e-6 {
        return Err("the model gave a vector of no length".into());
    }
    for x in &mut v {
        *x = (f64::from(*x) / length) as f32;
    }
    Ok(v)
}

/// The largest height and width that keep the photo's aspect, give at most
/// `patches` patches, and are multiples of `pool × patch`
/// (transformers' `get_aspect_ratio_preserving_size`).
pub fn target_size(height: usize, width: usize, patch: usize, pool: usize, patches: usize) -> (usize, usize) {
    let factor = ((patches * patch * patch) as f64 / (height * width) as f64).sqrt();
    let side = pool * patch;
    let mut th = ((factor * height as f64) / side as f64).floor() as usize * side;
    let mut tw = ((factor * width as f64) / side as f64).floor() as usize * side;
    let max_side = (patches / (pool * pool)) * side;
    if th == 0 {
        th = side;
        tw = ((width / height) * side).min(max_side);
    } else if tw == 0 {
        tw = side;
        th = ((height / width) * side).min(max_side);
    }
    (th, tw)
}

impl Family for Eg2 {
    fn embed_photo(&mut self, rgb: &[u8], width: usize, height: usize) -> Result<Vec<f32>, String> {
        if self.vision.is_none() {
            return Err("the model is loaded for texts only".into());
        }
        let (patch, pool) = (self.params.patch, self.params.pool);
        let patches = self.params.soft_tokens * pool * pool;
        let (th, tw) = target_size(height, width, patch, pool, patches);
        let resized = resize_rgb8(rgb, width, height, tw, th);
        let (ph, pw) = (th / patch, tw / patch);
        let patch_len = patch * patch * 3;
        let mut pixels = vec![0f32; patches * patch_len];
        let mut positions = vec![-1i64; patches * 2];
        for py in 0..ph {
            for px in 0..pw {
                let p = py * pw + px;
                positions[p * 2] = px as i64;
                positions[p * 2 + 1] = py as i64;
                for dy in 0..patch {
                    for dx in 0..patch {
                        let from = ((py * patch + dy) * tw + px * patch + dx) * 3;
                        let to = p * patch_len + (dy * patch + dx) * 3;
                        for c in 0..3 {
                            pixels[to + c] = f32::from(resized[from + c]) / 255.0;
                        }
                    }
                }
            }
        }
        let out = self
            .vision
            .as_ref()
            .ok_or("the model is loaded for texts only")?
            .run(tvec![
                Tensor::from_shape(&[1, patches, patch_len], &pixels)
                    .map_err(tract)?
                    .into_tvalue(),
                Tensor::from_shape(&[1, patches, 2], &positions).map_err(tract)?.into_tvalue(),
            ])
            .map_err(|e| format!("the photo encoder failed: {}", tract(e)))?;
        let soft = out[0].to_plain_array_view::<f32>().map_err(tract)?;
        let width_ = self.params.width;
        let count = ph * pw / (pool * pool);
        if soft.len() < count * width_ {
            return Err(format!(
                "the photo encoder gave {} numbers for {count} soft tokens",
                soft.len()
            ));
        }
        let mut embeds = Vec::with_capacity((count + 4) * width_);
        let (bos, start, end, eos) = (
            self.params.bos,
            self.params.image_start,
            self.params.image_end,
            self.params.eos,
        );
        self.rows(&[bos, start], &mut embeds)?;
        embeds.extend(soft.iter().take(count * width_).copied());
        self.rows(&[end, eos], &mut embeds)?;
        self.backbone(embeds)
    }

    fn embed_text(&mut self, text: &str) -> Result<Vec<f32>, String> {
        let prompted = format!("{}{text}", self.params.query_prompt);
        let encoding = self
            .tokenizer
            .encode(prompted.as_str(), true)
            .map_err(|e| format!("the text cannot be cut into tokens: {e}"))?;
        let mut ids = encoding.get_ids().to_vec();
        let most = self.params.max_text_tokens.max(2);
        if ids.len() > most {
            // Cut, keeping the end-of-text token the model expects last.
            ids.truncate(most - 1);
            ids.push(self.params.eos);
        }
        let mut embeds = Vec::with_capacity(ids.len() * self.params.width);
        self.rows(&ids, &mut embeds)?;
        self.backbone(embeds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_is_resized_to_at_most_630_patches_keeping_its_aspect_in_multiples_of_48() {
        for (h, w) in [(1440, 1080), (1080, 1440), (1440, 1440), (1440, 200), (48, 4000), (3000, 47)] {
            let (th, tw) = target_size(h, w, 16, 3, 630);
            assert_eq!((th % 48, tw % 48), (0, 0), "{h}x{w}: {th}x{tw}");
            assert!((th / 16) * (tw / 16) <= 630, "{h}x{w}: {th}x{tw}");
        }
        // As transformers gives them.
        assert_eq!(target_size(1440, 1080, 16, 3, 630), (432, 336));
        assert_eq!(target_size(1080, 1440, 16, 3, 630), (336, 432));
    }

    #[test]
    fn a_vector_is_made_unit_and_one_of_no_length_is_refused() {
        let v = unit(vec![3.0, 4.0]).unwrap();
        assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
        assert!(unit(vec![0.0; 4]).is_err());
        assert!(unit(vec![f32::NAN, 1.0]).is_err());
    }
}
