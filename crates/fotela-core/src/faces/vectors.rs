//! Unit vectors and the brute-force comparisons between them, on every core.
//!
//! Each similarity is computed by one kernel in one order whichever thread
//! runs it, and results are put back in index order, so the outcome does not
//! depend on the number of threads or on their timing.

use std::cmp::Ordering;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Vectors of one dimension, one per row, each scaled to unit length.
pub(super) struct Matrix {
    dimension: usize,
    data: Vec<f32>,
}

impl Matrix {
    pub(super) fn new(dimension: usize) -> Self {
        Matrix {
            dimension,
            data: Vec::new(),
        }
    }

    /// Whether `v` is a usable vector of this dimension: finite and non-zero.
    pub(super) fn usable(&self, v: &[f32]) -> bool {
        v.len() == self.dimension && v.iter().all(|x| x.is_finite()) && norm(v) > 0.0
    }

    /// Adds `v`, of this dimension, scaled to unit length.
    pub(super) fn push(&mut self, v: &[f32]) {
        let n = norm(v).max(f64::MIN_POSITIVE);
        self.data.extend(v.iter().map(|&x| (f64::from(x) / n) as f32));
    }

    pub(super) fn len(&self) -> usize {
        self.data.len() / self.dimension.max(1)
    }

    pub(super) fn row(&self, i: u32) -> &[f32] {
        let at = i as usize * self.dimension;
        &self.data[at..at + self.dimension]
    }

    /// The sum of `rows`, the direction a group points in.
    pub(super) fn direction(&self, rows: &[u32]) -> Vec<f32> {
        self.sum(rows).into_iter().map(|x| x as f32).collect()
    }

    /// The mean similarity of the pairs of `rows`: for unit vectors,
    /// `(|sum|^2 - sum of |v|^2) / (n (n - 1))`, summed in the order given.
    pub(super) fn cohesion(&self, rows: &[u32]) -> f32 {
        let n = rows.len() as f64;
        if rows.len() < 2 {
            return 1.0;
        }
        let sum = self.sum(rows);
        let squares: f64 = rows
            .iter()
            .map(|&r| self.row(r).iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>())
            .sum();
        ((sum.iter().map(|x| x * x).sum::<f64>() - squares) / (n * (n - 1.0))) as f32
    }

    fn sum(&self, rows: &[u32]) -> Vec<f64> {
        let mut sum = vec![0.0f64; self.dimension];
        for &r in rows {
            for (s, &x) in sum.iter_mut().zip(self.row(r)) {
                *s += f64::from(x);
            }
        }
        sum
    }
}

fn norm(v: &[f32]) -> f64 {
    v.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>().sqrt()
}

/// The similarity of two unit vectors. Sixteen running sums let the compiler
/// use vector instructions without reordering a sum itself.
pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 16;
    let mut acc = [0.0f32; LANES];
    let ((a16, a_tail), (b16, b_tail)) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    for (x, y) in a16.iter().zip(b16) {
        for l in 0..LANES {
            acc[l] += x[l] * y[l];
        }
    }
    acc.iter().sum::<f32>() + a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum::<f32>()
}

/// Similarities in a total order: higher first, then the lower index.
pub(super) fn by_similarity(a: (f32, u32), b: (f32, u32)) -> Ordering {
    b.0.total_cmp(&a.0).then(a.1.cmp(&b.1))
}

/// For each of `rows` (rows of `m`), the others among `rows` at or above
/// `at_least`: at most `k`, by [`by_similarity`], as positions in `rows`.
/// Every pair is compared, in tiles that stay in the processor's cache.
pub(super) fn nearest(m: &Matrix, rows: &[u32], k: usize, at_least: f32) -> Vec<Vec<(f32, u32)>> {
    const TILE_ROWS: usize = 32;
    const TILE_COLUMNS: usize = 256;
    in_blocks(rows.len(), TILE_ROWS, |block| {
        let mut found = vec![Vec::with_capacity(k + 1); block.len()];
        for from in (0..rows.len()).step_by(TILE_COLUMNS) {
            let columns = from..(from + TILE_COLUMNS).min(rows.len());
            for (slot, i) in block.clone().enumerate() {
                let a = m.row(rows[i]);
                for j in columns.clone() {
                    if j == i {
                        continue;
                    }
                    let s = dot(a, m.row(rows[j]));
                    if s >= at_least {
                        keep(&mut found[slot], k, (s, j as u32));
                    }
                }
            }
        }
        found
    })
}

/// Adds `item` to `best`, which holds at most `k` items by [`by_similarity`].
pub(super) fn keep(best: &mut Vec<(f32, u32)>, k: usize, item: (f32, u32)) {
    if best.len() == k && by_similarity(item, best[k - 1]) != Ordering::Less {
        return;
    }
    let at = best.partition_point(|&b| by_similarity(b, item) == Ordering::Less);
    best.insert(at, item);
    best.truncate(k);
}

/// `work` over `0..n` in blocks of `block`, on as many threads as there are
/// cores, its results concatenated in index order.
pub(super) fn in_blocks<T: Send>(n: usize, block: usize, work: impl Fn(Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    let blocks = n.div_ceil(block.max(1));
    let range = |b: usize| b * block..((b + 1) * block).min(n);
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get()).min(blocks);
    if threads <= 1 {
        return (0..blocks).flat_map(|b| work(range(b))).collect();
    }
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, Vec<T>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let b = next.fetch_add(1, Relaxed);
                        if b >= blocks {
                            break mine;
                        }
                        mine.push((b, work(range(b))));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    });
    done.sort_unstable_by_key(|(b, _)| *b);
    done.into_iter().flat_map(|(_, out)| out).collect()
}
