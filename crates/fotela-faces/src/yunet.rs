//! YuNet's input and the decoding of its twelve outputs into faces.
//!
//! What OpenCV's `FaceDetectorYN` does (`modules/objdetect/src/face_detect.cpp`,
//! `postProcess`), checked against it on real photos on 2026-12-04: same
//! faces, same boxes and landmarks up to float rounding.

use crate::ppm::Picture;

/// The strides of YuNet's three heads. The input is padded to a multiple of
/// the largest.
pub const STRIDES: [usize; 3] = [8, 16, 32];
/// Detections overlapping a better one by more than this are dropped.
pub const NMS_IOU: f32 = 0.3;
/// At most this many of the best detections go into the overlap test.
pub const TOP_K: usize = 5000;
/// The output names, in the order [`decode`] takes them.
pub const OUTPUTS: [&str; 12] = [
    "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16", "bbox_32", "kps_8", "kps_16", "kps_32",
];

/// One face, in the picture's pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    /// Left, top, width, height.
    pub bbox: [f32; 4],
    /// The eye on the picture's left, the other eye, the tip of the nose, the
    /// mouth corner on the picture's left, the other corner: the order of the
    /// alignment template (`align::TEMPLATE`).
    pub landmarks: [[f32; 2]; 5],
    pub score: f32,
}

/// The side padded up to a multiple of 32.
pub fn padded(side: usize) -> usize {
    side.div_ceil(32) * 32
}

/// The network's input: `[1, 3, padded height, padded width]`, BGR, the raw
/// 0..255 values, zero in the padding at the right and bottom.
pub fn input(picture: &Picture) -> (Vec<f32>, [usize; 4]) {
    let (w, h) = (padded(picture.width), padded(picture.height));
    let mut out = vec![0f32; 3 * w * h];
    for y in 0..picture.height {
        for x in 0..picture.width {
            let i = (y * picture.width + x) * 3;
            for (plane, channel) in [2, 1, 0].into_iter().enumerate() {
                out[plane * w * h + y * w + x] = f32::from(picture.rgb[i + channel]);
            }
        }
    }
    (out, [1, 3, h, w])
}

/// Faces from the outputs named in [`OUTPUTS`], in that order, for an input
/// padded to `padded_width` x `padded_height`: those scoring at least
/// `min_score`, best first, without overlaps.
pub fn decode(outputs: &[Vec<f32>; 12], padded_width: usize, padded_height: usize, min_score: f32) -> Vec<Detection> {
    let mut found = Vec::new();
    for (head, &stride) in STRIDES.iter().enumerate() {
        let (cols, rows) = (padded_width / stride, padded_height / stride);
        let [cls, obj, bbox, kps] = [0, 3, 6, 9].map(|k| &outputs[k + head]);
        for i in 0..(rows * cols).min(cls.len()).min(obj.len()) {
            let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
            if score.is_nan() || score < min_score {
                continue;
            }
            let (Some(b), Some(k)) = (bbox.get(i * 4..i * 4 + 4), kps.get(i * 10..i * 10 + 10)) else {
                continue;
            };
            let (c, r, s) = ((i % cols) as f32, (i / cols) as f32, stride as f32);
            let (cx, cy) = ((c + b[0]) * s, (r + b[1]) * s);
            let (w, h) = (b[2].exp() * s, b[3].exp() * s);
            let landmarks = std::array::from_fn(|n| [(k[2 * n] + c) * s, (k[2 * n + 1] + r) * s]);
            found.push(Detection {
                bbox: [cx - w / 2.0, cy - h / 2.0, w, h],
                landmarks,
                score,
            });
        }
    }
    let keep = nms(&found, NMS_IOU, TOP_K);
    keep.into_iter().map(|i| found[i].clone()).collect()
}

/// Greedy non-maximum suppression, as OpenCV's `NMSBoxes`: best score first
/// (ties in input order), each box kept unless it overlaps a kept one by more
/// than `iou`. The overlap is measured on boxes cut to whole pixels (toward
/// zero), as OpenCV does. Returns indices into `found`.
pub fn nms(found: &[Detection], iou: f32, top_k: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by(|&a, &b| found[b].score.total_cmp(&found[a].score));
    order.truncate(top_k);
    let whole = |d: &Detection| d.bbox.map(|v| v as i64);
    let mut kept: Vec<usize> = Vec::new();
    for i in order {
        let [x, y, w, h] = whole(&found[i]);
        let overlaps = kept.iter().any(|&j| {
            let [xx, yy, ww, hh] = whole(&found[j]);
            let iw = ((x + w).min(xx + ww) - x.max(xx)).max(0);
            let ih = ((y + h).min(yy + hh) - y.max(yy)).max(0);
            let inter = iw * ih;
            inter > 0 && inter as f64 / (w * h + ww * hh - inter) as f64 > f64::from(iou)
        });
        if !overlaps {
            kept.push(i);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Outputs for a `w` x `h` padded input with nothing in them.
    fn empty(w: usize, h: usize) -> [Vec<f32>; 12] {
        std::array::from_fn(|k| {
            let s = STRIDES[k % 3];
            let cells = (w / s) * (h / s);
            vec![0.0; cells * [1, 1, 4, 10][k / 3]]
        })
    }

    fn det(bbox: [f32; 4], score: f32) -> Detection {
        Detection {
            bbox,
            landmarks: [[0.0; 2]; 5],
            score,
        }
    }

    #[test]
    fn the_input_is_bgr_and_padded_with_zeros_to_a_multiple_of_32() {
        let picture = Picture {
            width: 33,
            height: 2,
            rgb: (0..33 * 2).flat_map(|i| [i as u8, 100, 200]).collect(),
        };
        let (data, shape) = input(&picture);
        assert_eq!(shape, [1, 3, 32, 64]);
        let plane = 32 * 64;
        // (x, y) = (5, 1) is pixel 38: red 38, green 100, blue 200.
        let at = 64 + 5;
        assert_eq!([data[at], data[plane + at], data[2 * plane + at]], [200.0, 100.0, 38.0]);
        assert_eq!(data[33], 0.0, "right of the picture");
        assert_eq!(data[2 * 64], 0.0, "below the picture");
        assert_eq!(padded(32), 32);
        assert_eq!(padded(1), 32);
    }

    #[test]
    fn a_cell_is_decoded_from_its_offsets_in_units_of_its_stride() {
        let (w, h) = (64, 32);
        let mut out = empty(w, h);
        // Stride 16: 4 columns, 2 rows. Cell 6 is column 2, row 1.
        let cell = 6;
        out[1][cell] = 0.81; // cls_16
        out[4][cell] = 1.0; // obj_16
        out[7][cell * 4..cell * 4 + 4].copy_from_slice(&[0.5, 0.25, 0.0, 1f32.ln()]);
        let kps: Vec<f32> = (0..10).map(|n| n as f32 / 10.0).collect();
        out[10][cell * 10..cell * 10 + 10].copy_from_slice(&kps);
        let found = decode(&out, w, h, 0.6);
        assert_eq!(found.len(), 1);
        let face = &found[0];
        assert!((face.score - 0.9).abs() < 1e-6, "sqrt(0.81 x 1)");
        // Centre ((2 + 0.5) * 16, (1 + 0.25) * 16) = (40, 20); size 16 x 16.
        let want = [32.0, 12.0, 16.0, 16.0];
        assert!(
            face.bbox.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4),
            "{:?}",
            face.bbox
        );
        // Landmark 1 is ((0.2 + 2) * 16, (0.3 + 1) * 16).
        assert!((face.landmarks[1][0] - 35.2).abs() < 1e-4 && (face.landmarks[1][1] - 20.8).abs() < 1e-4);
    }

    #[test]
    fn scores_are_clamped_before_they_are_combined_and_low_ones_dropped() {
        let (w, h) = (32, 32);
        let mut out = empty(w, h);
        out[0][0] = 1.7; // cls_8, cell 0: clamped to 1
        out[3][0] = 0.49; // obj_8: score sqrt(0.49) = 0.7
        out[0][1] = 0.5;
        out[3][1] = 0.5; // score 0.5, below 0.6
        out[0][2] = -3.0;
        out[3][2] = 1.0; // clamped to 0
        let found = decode(&out, w, h, 0.6);
        assert_eq!(found.len(), 1);
        assert!((found[0].score - 0.7).abs() < 1e-6);
        assert_eq!(decode(&out, w, h, 0.4).len(), 2);
    }

    #[test]
    fn overlapping_boxes_keep_only_the_best_and_separate_ones_all_stay() {
        let found = [
            det([0.0, 0.0, 10.0, 10.0], 0.9),
            det([1.0, 1.0, 10.0, 10.0], 0.8), // overlaps the first by 81 / 119 = 0.68
            det([50.0, 50.0, 10.0, 10.0], 0.7),
            det([8.0, 0.0, 10.0, 10.0], 0.95), // overlaps the first by 0.11, the second by 0.16
        ];
        assert_eq!(nms(&found, 0.3, 5000), vec![3, 0, 2]);
        assert_eq!(nms(&found, 0.3, 2), vec![3, 0]);
        assert_eq!(nms(&found, 0.9, 5000), vec![3, 0, 1, 2]);
    }

    #[test]
    fn overlap_is_measured_on_boxes_cut_to_whole_pixels() {
        // As floats these overlap by 1.8 x 10 / 18.2 x 10 = 0.099; cut to
        // whole pixels, [0, 10) and [9, 19), by 10 / 190 = 0.053.
        let a = det([0.9, 0.0, 10.0, 10.0], 0.9);
        let b = det([9.1, 0.0, 10.0, 10.0], 0.8);
        assert_eq!(nms(&[a.clone(), b.clone()], 0.06, 5000), vec![0, 1]);
        // Negative positions are cut toward zero: -0.9 becomes 0, so [0, 10)
        // and [9, 19) overlap by 0.053. Rounded down, [-1, 9) would not overlap.
        let c = det([-0.9, 0.0, 10.0, 10.0], 0.9);
        let d = det([9.5, 0.0, 10.0, 10.0], 0.8);
        assert_eq!(nms(&[c, d], 0.04, 5000), vec![0]);
    }

    #[test]
    fn equal_scores_keep_their_order() {
        let found = [det([0.0, 0.0, 10.0, 10.0], 0.8), det([0.0, 0.0, 10.0, 10.0], 0.8)];
        assert_eq!(nms(&found, 0.3, 5000), vec![0]);
    }
}
