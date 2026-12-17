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

/// The code of the pack's family, with its files loaded.
pub fn open(pack: &Pack) -> Result<Box<dyn Family>, String> {
    match pack.manifest.family.as_str() {
        "eg2" => Ok(Box::new(crate::eg2::Eg2::open(pack)?)),
        other => Err(format!("this helper does not run models of the family {other:?}")),
    }
}
