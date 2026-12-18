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
/// candidate's (this many deviations above their mean)...
pub const LIKELY_DEVIATIONS: f64 = 3.25;
/// ...or is this near the best score (measured on Crossmodal-3600 on
/// 2026-12-18: each rule alone cut either rare or common subjects short).
pub const LIKELY_NEAR_BEST: f32 = 0.04;
/// Below this many candidates the spread says little: every ranked photo is
/// a likely match.
pub const LIKELY_FEWEST: usize = 50;

/// How many of `ranked` (the best first) are likely matches, against the
/// scores of every candidate in `all`. The rule passes the higher scores
/// first, so the likely ones are always the first of the ranked.
pub fn likely(ranked: &[(String, f32)], all: &[(String, f32)]) -> u64 {
    if all.len() < LIKELY_FEWEST {
        return ranked.len() as u64;
    }
    let Some(best) = ranked.first().map(|(_, s)| *s) else {
        return 0;
    };
    let n = all.len() as f64;
    let mean = all.iter().map(|(_, s)| f64::from(*s)).sum::<f64>() / n;
    let deviation = (all.iter().map(|(_, s)| (f64::from(*s) - mean).powi(2)).sum::<f64>() / n).sqrt();
    ranked
        .iter()
        .take_while(|(_, s)| {
            *s >= best - LIKELY_NEAR_BEST || (deviation > 0.0 && (f64::from(*s) - mean) / deviation >= LIKELY_DEVIATIONS)
        })
        .count() as u64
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

/// Ranks `candidates` by their vectors in `table` against `query`, and
/// gives `page` of them.
pub fn rank(table: &VectorTable, candidates: &[SearchCandidate], query: &[f32], page: &Page) -> Result<Ranked> {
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
    let likely = likely(&scored[..page.limit.min(scored.len())], &scored);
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
    rank(&table, &candidates, query, page)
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
        assert_eq!(likely(&all[..20], &all), 3);
    }

    #[test]
    fn photos_near_the_best_are_likely_even_when_many_score_alike() {
        // A common subject: 40 photos at 0.75–0.72 among 60 at 0.60–0.70.
        let mut all: Vec<f32> = (0..40).map(|i| 0.75 - i as f32 * 0.00075).collect();
        all.extend((0..60).map(|i| 0.70 - i as f32 * 0.0015));
        let all = scores(&all);
        // 0.75 - 0.04 = 0.71: every one of the forty passes.
        assert!(likely(&all, &all) >= 40);
        assert!(likely(&all, &all) < 100);
    }

    #[test]
    fn a_photo_under_three_and_a_quarter_deviations_and_not_near_the_best_is_not_likely() {
        // 98 photos spread over 0.40–0.60, the best at 0.80, one at 0.70 (2.87 deviations) and
        // one at 0.74 (3.39) in the next search.
        let base = (0..98).map(|i| 0.40 + 0.2 * i as f32 / 97.0);
        let all = scores(&[0.80, 0.70].into_iter().chain(base.clone()).collect::<Vec<_>>());
        assert_eq!(likely(&all[..10], &all), 1);
        let all = scores(&[0.80, 0.74].into_iter().chain(base).collect::<Vec<_>>());
        assert_eq!(likely(&all[..10], &all), 2);
    }

    #[test]
    fn under_fifty_photos_searched_every_ranked_one_is_likely() {
        let all = scores(&(0..49).map(|i| 0.8 - i as f32 * 0.01).collect::<Vec<_>>());
        assert_eq!(likely(&all[..30], &all), 30);
        assert_eq!(likely(&[], &[]), 0);
    }

    #[test]
    fn scores_all_alike_are_all_near_the_best() {
        let all = scores(&[0.6; 80]);
        assert_eq!(likely(&all[..50], &all), 50);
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
