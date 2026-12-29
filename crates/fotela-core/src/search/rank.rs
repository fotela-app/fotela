//! Ranking the photos a search may find by how near their vectors are to
//! the query's: exact cosine over every candidate, the highest first, ties
//! by asset id. Each page computes the candidates again, so a photo that is
//! no longer visible or no longer matches the filters drops out.

use super::library::orientation;
use crate::{IndexReader, Result, Viewer};
use fotela_index::{self as index, Filters, SearchCandidate};
use fotela_protocol::LibraryId;
use fotela_store::{VectorSpace, VectorStore, VectorTable};
use std::cmp::Ordering;
use std::collections::HashMap;

/// Where a page ended: its last photo's score, exactly, and its asset id.
#[derive(Debug, Clone, PartialEq)]
pub struct Cursor {
    pub score: f32,
    pub asset_id: String,
}

impl Cursor {
    /// `<score bits as 8 hex digits>.<asset id>`.
    pub fn encode(&self) -> String {
        format!("{:08x}.{}", self.score.to_bits(), self.asset_id)
    }

    pub fn decode(text: &str) -> Option<Cursor> {
        let (bits, asset_id) = text.split_once('.')?;
        if bits.len() != 8 || asset_id.is_empty() {
            return None;
        }
        let score = f32::from_bits(u32::from_str_radix(bits, 16).ok()?);
        score.is_finite().then(|| Cursor {
            score,
            asset_id: asset_id.to_owned(),
        })
    }

    /// Whether `(score, asset_id)` comes after this cursor in the order.
    fn before(&self, score: f32, asset_id: &str) -> bool {
        match score.total_cmp(&self.score) {
            Ordering::Less => true,
            Ordering::Equal => asset_id > self.asset_id.as_str(),
            Ordering::Greater => false,
        }
    }
}

/// A ranked photo is a likely match when its score stands out from every
/// candidate's: this many deviations above their mean (measured on
/// Crossmodal-3600 on 2026-12-18, the user's choice).
pub const LIKELY_DEVIATIONS: f64 = 3.0;
/// The score from which a photo is a likely match whatever the rest score, for
/// each pack it was measured for (2026-12-28, the user's choice). In a library
/// where more than about a tenth of the photos match, they raise the mean and
/// the deviation, and none of them stands out. A pack not named here has the
/// deviations alone: scores of two models cannot be compared.
const LIKELY_SCORES: &[(&str, f32)] = &[("eg2q8", 0.66), ("eg2", 0.66)];
/// At most this many are likely matches: the share that stands out is about
/// the same in any library, so a large one would otherwise list hundreds.
pub const LIKELY_MOST: usize = 60;
/// Below this many candidates the spread says little: every ranked photo is
/// a likely match.
pub const LIKELY_FEWEST: usize = 50;

/// The score from which a photo is a likely match in `space`, whose identity is
/// `<pack>-<hash>`; `None` for a pack it was not measured for.
fn likely_score(space: &VectorSpace) -> Option<f32> {
    let (pack, _) = space.identity().rsplit_once('-')?;
    LIKELY_SCORES.iter().find(|(id, _)| *id == pack).map(|(_, score)| *score)
}

/// How many of `ranked` (the best first) are likely matches: those that reach
/// `enough`, the model's own score for it, or stand out from the scores of
/// every candidate in `all`. A higher score passes first, so the likely ones
/// are always the first of the ranked.
fn likely(ranked: &[(String, f32)], all: &[(String, f32)], enough: Option<f32>) -> u64 {
    if all.len() < LIKELY_FEWEST {
        return ranked.len() as u64;
    }
    let n = all.len() as f64;
    let mean = all.iter().map(|(_, s)| f64::from(*s)).sum::<f64>() / n;
    let deviation = (all.iter().map(|(_, s)| (f64::from(*s) - mean).powi(2)).sum::<f64>() / n).sqrt();
    let passing = if deviation > 0.0 {
        ranked
            .iter()
            .take_while(|(_, s)| {
                enough.is_some_and(|enough| *s >= enough) || (f64::from(*s) - mean) / deviation >= LIKELY_DEVIATIONS
            })
            .count()
    } else {
        // Every score alike: none stands out from the others, none is less likely.
        ranked.len()
    };
    passing.min(LIKELY_MOST) as u64
}

/// Which page of a search: the `size` after `after`, of the best `limit`
/// in all.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub after: Option<Cursor>,
    pub size: usize,
    pub limit: usize,
}

/// One page of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    /// The photos of this page, the best first, with their scores (which a
    /// route does not answer).
    pub hits: Vec<(String, f32)>,
    /// Where the next page starts; `None` when this is the last.
    pub next: Option<Cursor>,
    /// The candidates that have a vector, and were ranked.
    pub searched: u64,
    /// The candidates that have no vector yet.
    pub waiting: u64,
    /// How many of the best `limit` are likely matches ([`likely`]): the
    /// same on every page of a search.
    pub likely: u64,
}

/// Ranks `candidates` by their vectors in `table`, which is of `space`,
/// against `query`, and gives `page` of them.
pub fn rank(
    table: &VectorTable,
    candidates: &[SearchCandidate],
    (space, query): (&VectorSpace, &[f32]),
    page: &Page,
) -> Result<Ranked> {
    let mut at: HashMap<u32, Vec<&str>> = HashMap::new();
    let mut waiting = 0u64;
    for c in candidates {
        match table.get(&c.content_hash) {
            Some(slot) if slot.orientation == orientation(c) => at.entry(slot.index).or_default().push(&c.asset_id),
            _ => waiting += 1,
        }
    }
    let slots: Vec<u32> = at.keys().copied().collect();
    let mut scored: Vec<(String, f32)> = Vec::with_capacity(candidates.len());
    table.scan(&slots, |index, vector| {
        let score: f32 = vector.iter().zip(query).map(|(a, b)| a * b).sum();
        for asset_id in at.get(&index).into_iter().flatten() {
            scored.push(((*asset_id).to_owned(), score));
        }
    })?;
    // A slot whose vector was found bad is killed by the scan: its photos wait.
    let searched = scored.len() as u64;
    waiting += at.values().map(|ids| ids.len() as u64).sum::<u64>() - searched;
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let likely = likely(&scored[..page.limit.min(scored.len())], &scored, likely_score(space));
    scored.truncate(page.limit);
    let start = page
        .after
        .as_ref()
        .map_or(0, |cursor| scored.partition_point(|(id, score)| !cursor.before(*score, id)));
    let end = (start + page.size).min(scored.len());
    let next = (end < scored.len() && end > start).then(|| Cursor {
        score: scored[end - 1].1,
        asset_id: scored[end - 1].0.clone(),
    });
    Ok(Ranked {
        hits: scored.drain(start..end).collect(),
        next,
        searched,
        waiting,
        likely,
    })
}

/// A page of the photos of `lib` that `filters` allow, ranked against
/// `query` in `space`.
pub fn search(
    viewer: &Viewer,
    reader: &IndexReader,
    lib: &LibraryId,
    (space, query): (&VectorSpace, &[f32]),
    filters: &Filters,
    page: &Page,
) -> Result<Ranked> {
    let candidates = index::search_candidates(reader.conn(), lib, filters)?;
    let table = viewer.stores().vectors(lib, space)?;
    rank(&table, &candidates, (space, query), page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_keeps_the_scores_exact_bits() {
        let cursor = Cursor {
            score: 0.1 + 0.2,
            asset_id: "01HXY".into(),
        };
        let back = Cursor::decode(&cursor.encode()).unwrap();
        assert_eq!(back.score.to_bits(), cursor.score.to_bits());
        assert_eq!(back.asset_id, "01HXY");
        assert_eq!(Cursor::decode("zz.a"), None);
        assert_eq!(Cursor::decode("7fc00000.a"), None, "NaN");
        assert_eq!(Cursor::decode("3f800000."), None);
    }

    fn scores(s: &[f32]) -> Vec<(String, f32)> {
        s.iter().enumerate().map(|(i, s)| (format!("{i:03}"), *s)).collect()
    }

    #[test]
    fn photos_that_stand_out_from_the_rest_are_likely_and_the_rest_are_not() {
        // Three photos far above 97 that score alike.
        let mut all = vec![0.80, 0.78, 0.70];
        all.extend((0..97).map(|i| 0.55 + (i % 5) as f32 * 0.01));
        let all = scores(&all);
        assert_eq!(likely(&all[..20], &all, None), 3);
    }

    #[test]
    fn a_photo_under_three_deviations_is_not_likely() {
        // 98 photos spread over 0.40–0.60, the best at 0.80, one at 0.70 (2.87 deviations) and
        // one at 0.72 (3.14) in the next search.
        let base = (0..98).map(|i| 0.40 + 0.2 * i as f32 / 97.0);
        let all = scores(&[0.80, 0.70].into_iter().chain(base.clone()).collect::<Vec<_>>());
        assert_eq!(likely(&all[..10], &all, None), 1);
        let all = scores(&[0.80, 0.72].into_iter().chain(base).collect::<Vec<_>>());
        assert_eq!(likely(&all[..10], &all, None), 2);
    }

    #[test]
    fn photos_that_reach_the_models_own_score_are_likely_however_many_match() {
        // 30 of 100 photos match: they raise the mean and the deviation, so none stands out.
        let mut all: Vec<f32> = (0..30).map(|i| 0.76 - i as f32 * 0.003).collect();
        all.extend((0..70).map(|i| 0.52 + (i % 10) as f32 * 0.01));
        let all = scores(&all);
        assert_eq!(likely(&all[..60], &all, None), 0);
        assert_eq!(likely(&all[..60], &all, Some(0.66)), 30);
        assert_eq!(likely(&all[..60], &all, Some(0.70)), 21);
    }

    #[test]
    fn a_photo_that_stands_out_is_likely_below_the_models_own_score() {
        let all = scores(
            &std::iter::once(0.65)
                .chain((0..99).map(|i| 0.50 + (i % 5) as f32 * 0.01))
                .collect::<Vec<_>>(),
        );
        assert_eq!(likely(&all[..60], &all, Some(0.66)), 1);
    }

    #[test]
    fn the_score_that_is_enough_belongs_to_the_pack_whatever_its_pipeline() {
        let of = |identity| likely_score(&VectorSpace::new(identity, 512).unwrap());
        assert_eq!(of("eg2q8-86e5e51a"), Some(0.66));
        assert_eq!(of("eg2-6fdcc303"), Some(0.66));
        assert_eq!(of("stand-00000000"), None);
        assert_eq!(of("eg2"), None);
    }

    #[test]
    fn at_most_sixty_are_likely_however_many_stand_out() {
        // 100 photos far above 1,900.
        let mut all: Vec<f32> = (0..100).map(|i| 0.80 - i as f32 * 0.0001).collect();
        all.extend((0..1900).map(|i| 0.40 + (i % 10) as f32 * 0.01));
        let all = scores(&all);
        assert_eq!(likely(&all[..200], &all, None), 60);
        assert_eq!(likely(&all[..200], &all, Some(0.40)), 60);
    }

    #[test]
    fn under_fifty_photos_searched_every_ranked_one_is_likely() {
        let all = scores(&(0..49).map(|i| 0.8 - i as f32 * 0.01).collect::<Vec<_>>());
        assert_eq!(likely(&all[..30], &all, None), 30);
        assert_eq!(likely(&[], &[], None), 0);
    }

    #[test]
    fn scores_all_alike_are_all_likely() {
        let all = scores(&[0.6; 80]);
        assert_eq!(likely(&all[..50], &all, None), 50);
    }

    #[test]
    fn after_a_cursor_come_the_lower_scores_and_the_later_ids_of_the_same_score() {
        let cursor = Cursor {
            score: 0.5,
            asset_id: "b".into(),
        };
        assert!(cursor.before(0.4, "a"));
        assert!(cursor.before(0.5, "c"));
        assert!(!cursor.before(0.5, "b"));
        assert!(!cursor.before(0.5, "a"));
        assert!(!cursor.before(0.6, "z"));
    }
}
