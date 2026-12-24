//! What the detector found on one photo, as kept under `derived/`: one entry
//! per photo, of kind `faces-<model version>`, keyed by the content hash of
//! its primary file (decision 2: faces are derived, decisions are truth).
//! A photo with no face has an entry too, so that it is not looked at again.

use fotela_media::faces::DetectedFace;
use fotela_protocol::journal::FaceBox;

/// The first bytes of an entry, and the version of its layout: another
/// layout is another tag, and an entry with any other is read as missing.
const TAG: &[u8; 4] = b"ffc1";

/// The derived kind of a model version (`sface-d7911c85` gives
/// `faces-sface-d7911c85`): vectors of two versions are never compared, so
/// each has its own entries.
pub fn kind(version: &str) -> String {
    format!("faces-{version}")
}

/// One face, in the units of the photo as shown upright.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// In 1/10000 of the displayed width and height, as in the journal.
    pub face_box: FaceBox,
    /// The five landmarks in the same units, as the helper gave them; they
    /// may lie a little outside the photo.
    pub landmarks: [[i16; 2]; 5],
    /// The detector's confidence, 0 to 1.
    pub score: f32,
    /// The box's shorter side in pixels of the picture the vector was
    /// computed from: the preview, or a larger copy for a small face.
    pub short_side_px: u32,
    /// Unit length.
    pub vector: Vec<f32>,
}

/// Every face found on one photo.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoFaces {
    /// The EXIF orientation the photo was turned by when its faces were
    /// found (0 for none). Boxes are of the photo as shown, so an entry made
    /// under another orientation is not used.
    pub orientation: u8,
    pub faces: Vec<Found>,
}

impl PhotoFaces {
    /// `ffc1`, orientation (u8), vector length (u16), face count (u16), then
    /// per face: box (4 x u16), landmarks (10 x i16), score (f32), shorter
    /// side (u32), vector (f32 each); little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let dimension = self.faces.first().map_or(0, |f| f.vector.len());
        let mut out = Vec::with_capacity(9 + self.faces.len() * (36 + 4 * dimension));
        out.extend_from_slice(TAG);
        out.push(self.orientation);
        out.extend_from_slice(&(dimension as u16).to_le_bytes());
        out.extend_from_slice(&(self.faces.len() as u16).to_le_bytes());
        for f in &self.faces {
            debug_assert_eq!(f.vector.len(), dimension, "one model per entry");
            for v in <[u16; 4]>::from(f.face_box) {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in f.landmarks.as_flattened() {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&f.score.to_le_bytes());
            out.extend_from_slice(&f.short_side_px.to_le_bytes());
            for v in &f.vector {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    /// `None` for anything [`PhotoFaces::encode`] would not have written: the
    /// entry is then made again.
    pub fn decode(bytes: &[u8]) -> Option<PhotoFaces> {
        let mut r = Reader(bytes);
        if r.take(4)? != TAG {
            return None;
        }
        let orientation = r.take(1)?[0];
        let dimension = usize::from(r.u16()?);
        let count = usize::from(r.u16()?);
        let mut faces = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let b = [r.u16()?, r.u16()?, r.u16()?, r.u16()?];
            let face_box = FaceBox::try_from(b).ok()?;
            let mut landmarks = [[0i16; 2]; 5];
            for v in landmarks.as_flattened_mut() {
                *v = i16::from_le_bytes(r.take(2)?.try_into().ok()?);
            }
            let score = r.f32()?;
            let short_side_px = u32::from_le_bytes(r.take(4)?.try_into().ok()?);
            let vector = (0..dimension).map(|_| r.f32()).collect::<Option<Vec<f32>>>()?;
            faces.push(Found {
                face_box,
                landmarks,
                score,
                short_side_px,
                vector,
            });
        }
        r.0.is_empty().then_some(PhotoFaces { orientation, faces })
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// A face the helper found in a `width` x `height` picture, in the units of
/// the picture as shown. The box is clipped to the picture; `None` when
/// nothing of it is left inside.
pub fn found_in(face: &DetectedFace, width: u32, height: u32) -> Option<Found> {
    let unit = |v: f32, side: u32| f64::from(v) / f64::from(side) * f64::from(FaceBox::FULL);
    let span = |at: f32, len: f32, side: u32| -> Option<(u16, u16)> {
        let full = f64::from(FaceBox::FULL);
        let from = unit(at, side).round().clamp(0.0, full);
        let to = unit(at + len, side).round().clamp(0.0, full);
        (to - from >= 1.0).then_some((from as u16, (to - from) as u16))
    };
    let [x, y, w, h] = face.bbox;
    let ((x, w), (y, h)) = (span(x, w, width)?, span(y, h, height)?);
    let landmarks = face.landmarks.map(|[lx, ly]| {
        [unit(lx, width), unit(ly, height)].map(|v| v.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16)
    });
    Some(Found {
        face_box: FaceBox::new(x, y, w, h)?,
        landmarks,
        score: face.score,
        short_side_px: face.bbox[2].min(face.bbox[3]).round().max(0.0) as u32,
        vector: face.vector.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(bbox: [f32; 4]) -> DetectedFace {
        DetectedFace {
            bbox,
            landmarks: [[10.0, 10.0], [30.0, 10.0], [20.0, 20.0], [12.0, 30.0], [28.0, 30.0]],
            score: 0.93,
            vector: vec![0.6, 0.8],
        }
    }

    #[test]
    fn an_entry_reads_back_as_it_was_written_and_anything_else_reads_as_missing() {
        let photo = PhotoFaces {
            orientation: 6,
            faces: vec![found_in(&face([5.0, 6.0, 40.0, 50.0]), 200, 100).unwrap(); 2],
        };
        let bytes = photo.encode();
        assert_eq!(PhotoFaces::decode(&bytes), Some(photo));
        let none = PhotoFaces {
            orientation: 0,
            faces: Vec::new(),
        };
        assert_eq!(PhotoFaces::decode(&none.encode()), Some(none));
        assert_eq!(PhotoFaces::decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(PhotoFaces::decode(&[bytes.as_slice(), &[0]].concat()), None);
        assert_eq!(PhotoFaces::decode(&[b"ffc2", &bytes[4..]].concat()), None);
    }

    /// Entries of this layout are on disk: written another way they would all be made again, and
    /// read another way they would be wrong.
    #[test]
    fn an_entry_written_before_is_read_the_same_and_written_the_same() {
        #[rustfmt::skip]
        let bytes: [u8; 53] = [
            b'f', b'f', b'c', b'1', 6, 2, 0, 1, 0, // tag, orientation, vector length, faces
            0xc4, 0x09, 0xc4, 0x09, 0xd0, 0x07, 0x88, 0x13, // the box: 2500, 2500, 2000, 5000
            1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8, 0, 0xff, 0xff, 0xfe, 0xff, // landmarks
            0x00, 0x00, 0x40, 0x3f, 40, 0, 0, 0, // score 0.75, shorter side 40
            0x00, 0x00, 0x00, 0x3f, 0x00, 0x00, 0x80, 0xbf, // the vector: 0.5, -1
        ];
        let photo = PhotoFaces {
            orientation: 6,
            faces: vec![Found {
                face_box: FaceBox::new(2500, 2500, 2000, 5000).unwrap(),
                landmarks: [[1, 2], [3, 4], [5, 6], [7, 8], [-1, -2]],
                score: 0.75,
                short_side_px: 40,
                vector: vec![0.5, -1.0],
            }],
        };
        assert_eq!(photo.encode(), bytes);
        assert_eq!(PhotoFaces::decode(&bytes), Some(photo));
    }

    #[test]
    fn a_box_in_pixels_becomes_ten_thousandths_of_the_picture_clipped_to_it() {
        let f = found_in(&face([50.0, 25.0, 40.0, 50.0]), 200, 100).unwrap();
        assert_eq!(<[u16; 4]>::from(f.face_box), [2500, 2500, 2000, 5000]);
        assert_eq!(f.landmarks[2], [1000, 2000]);
        assert_eq!(f.short_side_px, 40);
        // Half outside on the left and the bottom: what is inside is kept.
        let f = found_in(&face([-20.0, 80.0, 40.0, 40.0]), 200, 100).unwrap();
        assert_eq!(<[u16; 4]>::from(f.face_box), [0, 8000, 1000, 2000]);
        assert_eq!(f.short_side_px, 40, "the size the vector saw");
        assert!(found_in(&face([210.0, 10.0, 20.0, 20.0]), 200, 100).is_none());
    }

    #[test]
    fn each_model_version_has_its_own_kind() {
        assert_eq!(kind("sface-d7911c85"), "faces-sface-d7911c85");
        assert!(kind("edgeface-233ad9e1").len() <= 32);
    }
}
