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
