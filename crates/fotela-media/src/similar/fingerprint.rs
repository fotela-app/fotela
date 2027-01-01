//! A picture in 256 bits: whether each point of it is brighter than its left neighbour. Resized,
//! recompressed, brighter and darker copies have nearly the same bits.

use image::RgbImage;

/// The bits are kept on disk: how they are made must not change under one [`super::VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn from_bytes(bytes: [u8; 32]) -> Fingerprint {
        Fingerprint(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// How many of the 256 bits differ.
    pub fn distance(&self, _other: &Fingerprint) -> u32 {
        unimplemented!("similar-photos 03")
    }
}

/// The fingerprint of a picture, and that of the picture mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprints {
    pub plain: Fingerprint,
    pub mirrored: Fingerprint,
}

impl Fingerprints {
    /// Whether the two pictures are the same one, or the one mirrored.
    pub fn same_picture(&self, _other: &Fingerprints) -> bool {
        unimplemented!("similar-photos 03")
    }
}

/// The fingerprints of a thumbnail; none of a flat picture, whose bits say nothing.
pub fn fingerprints(_tile: &RgbImage) -> Option<Fingerprints> {
    unimplemented!("similar-photos 03")
}
