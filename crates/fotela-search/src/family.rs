//! What every family of model does. Nothing outside the helper knows which
//! family runs: `fotela` sends pixels and text and gets vectors back.

use crate::pack::Pack;

pub trait Family {
    /// The unit vector of a photo, `rgb` being `width` × `height` pixels of 3
    /// bytes, upright, rows top to bottom.
    fn embed_photo(&mut self, rgb: &[u8], width: usize, height: usize) -> Result<Vec<f32>, String>;
    /// The unit vector of a search text.
    fn embed_text(&mut self, text: &str) -> Result<Vec<f32>, String>;
}

/// The code of the pack's family, with its files loaded, under the pack's pipeline. A pipeline
/// kept from before (`pack::PREVIOUS`) is matched here with the code that runs it. `texts_only`
/// leaves out what only photos need: a photo is then refused.
pub fn open(pack: &Pack, texts_only: bool) -> Result<Box<dyn Family>, String> {
    match (pack.known.family, pack.pipeline) {
        ("eg2", crate::pack::PIPELINE) => Ok(Box::new(crate::eg2::Eg2::open(pack, texts_only)?)),
        ("eg2", other) => Err(format!("this helper has no code for {other} in the family eg2")),
        (other, _) => Err(format!("this helper does not run models of the family {other:?}")),
    }
}
