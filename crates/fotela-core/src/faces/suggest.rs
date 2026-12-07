//! "Is this Mum?": a face against each person's references, the faces people
//! assigned to them (decision 6, approach 1). A person is compared through
//! their nearest few references, not one average, and a dated face through
//! the references nearest to it in time when there are many, because a
//! child's face changes year by year. The faces said not to be a person count
//! against them the same way: a face more like those than like the person's
//! references is not suggested for them, so "no" to one frame of a burst
//! answers the others.

use super::Params;
use super::vectors::{Matrix, dot};
use std::ops::Range;

/// A face's similarity to a person is the mean of its similarities to this
/// many of the person's references, the nearest ones.
const NEAREST: usize = 3;
/// From this many dated references on, a dated face is compared with the
/// half of them nearest to it in time (and every undated one).
const DATED_HALF_FROM: usize = 16;

/// One person's references, and the faces said not to be them, as rows of
/// the matrix.
pub(super) struct Person<'a> {
    pub(super) id: &'a str,
    /// By (time, row).
    dated: Vec<(i64, u32)>,
    undated: Vec<u32>,
    /// Faces rejected for the person that take part, in row order.
    rejected: Vec<u32>,
}

impl<'a> Person<'a> {
    pub(super) fn new(id: &'a str, references: impl Iterator<Item = (u32, Option<i64>)>, mut rejected: Vec<u32>) -> Self {
        let (mut dated, mut undated) = (Vec::new(), Vec::new());
        for (row, captured) in references {
            match captured {
                Some(t) => dated.push((t, row)),
                None => undated.push(row),
            }
        }
        dated.sort_unstable();
        undated.sort_unstable();
        rejected.sort_unstable();
        Person {
            id,
            dated,
            undated,
            rejected,
        }
    }

    /// How closely the face in `row`, taken at `captured`, matches this person.
    fn similarity(&self, m: &Matrix, row: u32, captured: Option<i64>) -> f32 {
        let dated = match captured {
            Some(t) if self.dated.len() >= DATED_HALF_FROM => nearest_half(&self.dated, t),
            _ => 0..self.dated.len(),
        };
        let references = self.dated[dated].iter().map(|&(_, r)| r).chain(self.undated.iter().copied());
        nearest_mean(m, row, references)
    }

    /// Whether the face in `row`, which matches this person at `similarity`,
    /// matches the faces said not to be them at least as closely, compared
    /// the same way (the nearest few).
    fn unlike(&self, m: &Matrix, row: u32, similarity: f32) -> bool {
        !self.rejected.is_empty() && nearest_mean(m, row, self.rejected.iter().copied()) >= similarity
    }
}

/// The mean similarity of the face in `row` to the [`NEAREST`] of `others`
/// most like it (to all of them when there are fewer).
fn nearest_mean(m: &Matrix, row: u32, others: impl Iterator<Item = u32>) -> f32 {
    let a = m.row(row);
    let mut top = [f32::NEG_INFINITY; NEAREST];
    for r in others {
        let s = dot(a, m.row(r));
        if s > top[NEAREST - 1] {
            top[NEAREST - 1] = s;
            top.sort_unstable_by(|x, y| y.total_cmp(x));
        }
    }
    let kept: Vec<f32> = top.into_iter().filter(|s| s.is_finite()).collect();
    kept.iter().sum::<f32>() / kept.len().max(1) as f32
}

/// The half of `dated` (sorted by time) nearest in time to `t`, an earlier
/// reference before a later one at the same distance.
fn nearest_half(dated: &[(i64, u32)], t: i64) -> Range<usize> {
    let want = dated.len().div_ceil(2);
    let mut lo = dated.partition_point(|&(time, _)| time < t);
    let mut hi = lo;
    while hi - lo < want {
        let before = lo.checked_sub(1).map(|i| t.abs_diff(dated[i].0));
        let after = dated.get(hi).map(|&(time, _)| time.abs_diff(t));
        match (before, after) {
            (Some(b), Some(a)) if b <= a => lo -= 1,
            (Some(_), None) => lo -= 1,
            _ => hi += 1,
        }
    }
    lo..hi
}

/// The person the face in `row` is suggested for and its similarity to
/// them: the most similar of the people not `ruled_out`, if it reaches
/// [`Params::suggest`] and beats every other such person by
/// [`Params::suggest_margin`]. A person ruled out for the face (rejected, or
/// assigned another face of its asset) is no rival either: they are known
/// not to be this face. Nor is a person the face is more like the faces said
/// not to be them than like ([`Person::unlike`]); that is asked only of a
/// person similar enough to be suggested or to be a rival, which gives the
/// same answer as asking it of all.
pub(super) fn suggest(
    m: &Matrix,
    persons: &[Person],
    row: u32,
    captured: Option<i64>,
    ruled_out: impl Fn(&str) -> bool,
    p: &Params,
) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    let mut second = f32::NEG_INFINITY;
    for (i, person) in persons.iter().enumerate() {
        if ruled_out(person.id) {
            continue;
        }
        let s = person.similarity(m, row, captured);
        if s >= p.suggest - p.suggest_margin && person.unlike(m, row, s) {
            continue;
        }
        match best {
            Some((_, b)) if s <= b => second = second.max(s),
            _ => {
                if let Some((_, b)) = best {
                    second = second.max(b);
                }
                best = Some((i, s));
            }
        }
    }
    let (i, s) = best?;
    (s >= p.suggest && s - second >= p.suggest_margin).then_some((i, s))
}
