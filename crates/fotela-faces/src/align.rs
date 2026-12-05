//! Cutting a face out upright: the five landmarks are moved onto a fixed
//! template by a rotation, a uniform scale and a shift, and the picture is
//! resampled into a 112 x 112 square.

use crate::ppm::Picture;

/// The side of the square a face is cut into.
pub const SIZE: usize = 112;
/// Where the five landmarks go in the square: InsightFace's `arcface_dst`,
/// which OpenCV's `FaceRecognizerSF::alignCrop` and EdgeFace's alignment use.
pub const TEMPLATE: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

/// `(x, y)` to `(a x - b y + tx, b x + a y + ty)`: a rotation and uniform
/// scale (never a mirror image), then a shift.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    pub a: f64,
    pub b: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Similarity {
    #[cfg(test)]
    fn apply(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [self.a * x - self.b * y + self.tx, self.b * x + self.a * y + self.ty]
    }

    /// The point that lands on `[x, y]`.
    fn source_of(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let det = self.a * self.a + self.b * self.b;
        let (x, y) = (x - self.tx, y - self.ty);
        [(self.a * x + self.b * y) / det, (self.a * y - self.b * x) / det]
    }
}

/// The similarity that moves `from` closest to `to` in the least-squares
/// sense. This is Umeyama's estimate without reflection, in the closed form
/// that two dimensions allow. `None` when the `from` points all coincide.
pub fn fit(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> Option<Similarity> {
    let n = from.len() as f64;
    let mean = |p: &[[f32; 2]; 5], k: usize| p.iter().map(|q| f64::from(q[k])).sum::<f64>() / n;
    let (fx, fy, tx, ty) = (mean(from, 0), mean(from, 1), mean(to, 0), mean(to, 1));
    let (mut spread, mut along, mut across) = (0.0, 0.0, 0.0);
    for (p, q) in from.iter().zip(to) {
        let (x, y) = (f64::from(p[0]) - fx, f64::from(p[1]) - fy);
        let (u, v) = (f64::from(q[0]) - tx, f64::from(q[1]) - ty);
        spread += x * x + y * y;
        along += x * u + y * v;
        across += x * v - y * u;
    }
    if spread.is_nan() || spread <= 1e-12 {
        return None;
    }
    let (a, b) = (along / spread, across / spread);
    Some(Similarity {
        a,
        b,
        tx: tx - (a * fx - b * fy),
        ty: ty - (b * fx + a * fy),
    })
}

/// The `SIZE` x `SIZE` square that `to_square` maps the picture onto, RGB,
/// row by row. Each pixel is sampled bilinearly at the point that lands on
/// it, pixel centres at whole coordinates; outside the picture is black.
/// Rounded to whole values, as the 8-bit crops the models were checked on.
pub fn warp(picture: &Picture, to_square: &Similarity) -> Vec<u8> {
    let mut out = Vec::with_capacity(SIZE * SIZE * 3);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let [sx, sy] = to_square.source_of([x as f64, y as f64]);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as isize, y0 as isize);
            let corners = [
                (picture.at(x0, y0), (1.0 - fx) * (1.0 - fy)),
                (picture.at(x0 + 1, y0), fx * (1.0 - fy)),
                (picture.at(x0, y0 + 1), (1.0 - fx) * fy),
                (picture.at(x0 + 1, y0 + 1), fx * fy),
            ];
            for c in 0..3 {
                let v: f64 = corners.iter().map(|(p, w)| f64::from(p[c]) * w).sum();
                out.push((v + 0.5).floor().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn a_known_similarity_is_recovered_exactly() {
        let known = Similarity {
            a: 0.8 * 0.3f64.cos(),
            b: 0.8 * 0.3f64.sin(),
            tx: -12.5,
            ty: 40.0,
        };
        let from: [[f32; 2]; 5] = [[100.0, 120.0], [160.0, 118.0], [131.0, 150.0], [108.0, 182.0], [155.0, 181.0]];
        let to = from.map(|p| known.apply([f64::from(p[0]), f64::from(p[1])]).map(|v| v as f32));
        let got = fit(&from, &to).unwrap();
        for (g, w) in [(got.a, known.a), (got.b, known.b), (got.tx, known.tx), (got.ty, known.ty)] {
            assert!(close(g, w, 1e-4), "{got:?} vs {known:?}");
        }
    }

    /// Five landmarks that no similarity fits exactly, and the matrix
    /// numpy's Umeyama (SVD, reflection excluded) gives for them, as in the
    /// reference pipeline the models were checked with.
    #[test]
    fn an_inexact_fit_matches_umeyama() {
        let from: [[f32; 2]; 5] = [[210.3, 180.7], [262.9, 176.2], [240.1, 210.4], [218.8, 236.0], [259.5, 232.6]];
        let got = fit(&from, &TEMPLATE).unwrap();
        let want = UMEYAMA;
        for (g, w) in [
            (got.a, want[0][0]),
            (-got.b, want[0][1]),
            (got.tx, want[0][2]),
            (got.b, want[1][0]),
            (got.a, want[1][1]),
            (got.ty, want[1][2]),
        ] {
            assert!(close(g, w, 1e-6), "{got:?} vs {want:?}");
        }
    }

    /// From `umeyama_similarity` in the reference script (numpy 2.5.5).
    const UMEYAMA: [[f64; 3]; 2] = [
        [0.706401628379266, -0.03933274368141826, -104.17451948178197],
        [0.03933274368141826, 0.7064016283792658, -83.82528677747882],
    ];

    #[test]
    fn a_mirror_image_is_never_fitted() {
        // Mirrored left to right: the best fit keeps the turn and the scale
        // proper, so it cannot be exact.
        let from = TEMPLATE.map(|[x, y]| [112.0 - x, y]);
        let got = fit(&from, &TEMPLATE).unwrap();
        let worst = from
            .iter()
            .zip(TEMPLATE)
            .map(|(p, q)| {
                let [x, y] = got.apply([f64::from(p[0]), f64::from(p[1])]);
                (x - f64::from(q[0])).hypot(y - f64::from(q[1]))
            })
            .fold(0.0, f64::max);
        assert!(worst > 5.0, "{worst}");
    }

    #[test]
    fn points_that_coincide_have_no_fit() {
        assert_eq!(fit(&[[3.0, 4.0]; 5], &TEMPLATE), None);
    }

    /// A picture whose pixel at (x, y) is (x, y, 7).
    fn ramp(width: usize, height: usize) -> Picture {
        Picture {
            width,
            height,
            rgb: (0..height)
                .flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, 7]))
                .collect(),
        }
    }

    #[test]
    fn the_identity_copies_the_top_left_square() {
        let picture = ramp(150, 130);
        let identity = Similarity {
            a: 1.0,
            b: 0.0,
            tx: 0.0,
            ty: 0.0,
        };
        let square = warp(&picture, &identity);
        assert_eq!(square.len(), SIZE * SIZE * 3);
        for (x, y) in [(0, 0), (111, 0), (5, 99), (111, 111)] {
            let i = (y * SIZE + x) * 3;
            assert_eq!(&square[i..i + 3], &[x as u8, y as u8, 7]);
        }
    }

    #[test]
    fn a_half_pixel_shift_averages_neighbours_and_outside_is_black() {
        let picture = ramp(200, 200);
        let pixel = |square: &[u8], x: usize, y: usize| square[(y * SIZE + x) * 3..(y * SIZE + x) * 3 + 3].to_vec();
        // Each square pixel comes from half a pixel to its right.
        let shift = Similarity {
            a: 1.0,
            b: 0.0,
            tx: -0.5,
            ty: 0.0,
        };
        let square = warp(&picture, &shift);
        assert_eq!(pixel(&square, 10, 3), [11, 3, 7], "10.5 rounds up");
        // Moved 50.5 to the right: the left of the square is left of the
        // picture, and the first column blends black with column 0.
        let shift = Similarity {
            a: 1.0,
            b: 0.0,
            tx: 50.5,
            ty: 0.0,
        };
        let square = warp(&picture, &shift);
        assert_eq!(pixel(&square, 10, 3), [0, 0, 0]);
        assert_eq!(pixel(&square, 50, 3), [0, 2, 4], "half of (0, 3, 7)");
        assert_eq!(pixel(&square, 61, 3), [11, 3, 7]);
    }

    #[test]
    fn a_quarter_turn_samples_where_the_inverse_points() {
        let picture = ramp(200, 200);
        // (x, y) -> (-y + 150, x): a quarter turn, then a shift.
        let turn = Similarity {
            a: 0.0,
            b: 1.0,
            tx: 150.0,
            ty: 0.0,
        };
        let square = warp(&picture, &turn);
        // Square (100, 20) comes from picture (20, 50).
        let i = (20 * SIZE + 100) * 3;
        assert_eq!(&square[i..i + 3], &[20, 50, 7]);
    }
}
