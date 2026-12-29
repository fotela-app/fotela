//! Search by description (the semantic-search change): each photo of a
//! library gets a vector from the search helper ([`LibraryVectors`]), kept
//! under `derived/` per model identity, never in the index; a search ranks
//! the photos its filters allow by how near their vectors are to the
//! query's ([`rank`]).

mod library;
mod rank;

pub use fotela_index::{Filters, SearchCandidate};
pub use fotela_media::remote::{Pairing, Trouble};
pub use fotela_media::search::{
    Cancel, DIR_ENV, HelperFailure, HelperInfo, KNOWN, PHOTO_EDGE, PIXELS, PackInfo, SearchEngine, SearchHelper, helper_in,
    this_helper,
};
pub use fotela_store::{SearchFolder, StoreError, VectorSpace};
pub use library::{Embedded, LibraryVectors};
pub use rank::{Cursor, LIKELY_DEVIATIONS, LIKELY_FEWEST, LIKELY_MOST, Page, Ranked, rank, search};

use crate::view::{TimelineItem, item_of};
use crate::{IndexReader, Result, Viewer};
use fotela_index::Collection;
use fotela_protocol::LibraryId;
use fotela_store::VectorStore;

/// One page of a search, as a timeline shows its photos.
#[derive(Debug, Clone)]
pub struct SearchPage {
    /// The best first.
    pub items: Vec<TimelineItem>,
    /// Where the next page starts ([`Cursor::encode`]); `None` on the last.
    pub next: Option<String>,
    /// The photos the filters allow that have a vector, and were ranked.
    pub searched: u64,
    /// The photos the filters allow that have no vector yet.
    pub waiting: u64,
    /// How many of the search's ranked photos, the best first, are likely
    /// matches: the same on every page.
    pub likely: u64,
}

/// How many photos of `lib` a search can find: its images not in the trash.
pub fn photos(reader: &IndexReader, lib: &LibraryId) -> Result<u64> {
    Ok(fotela_index::search_candidates(reader.conn(), lib, &Filters::default())?.len() as u64)
}

impl Viewer {
    /// Removes the vectors of `lib` under every identity but `keep`, and says
    /// how many identities' vectors were removed.
    pub fn keep_vectors(&self, lib: &LibraryId, keep: &[&str]) -> Result<u32> {
        let stores = self.stores();
        let mut removed = 0;
        for identity in stores.vector_spaces(lib)? {
            if !keep.contains(&identity.as_str()) && stores.remove_vector_space(lib, &identity)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// How many photos of `lib` have a vector under `space`: none when it has no table.
    pub fn vector_count(&self, lib: &LibraryId, space: &VectorSpace) -> Result<u64> {
        let stores = self.stores();
        if !stores.vector_spaces(lib)?.iter().any(|i| i == space.identity()) {
            return Ok(0);
        }
        Ok(stores.vectors(lib, space)?.len() as u64)
    }

    /// Removes the vectors of the photos of `slug` under every model (they
    /// are made again), and says how many models' vectors were removed.
    pub fn clear_search(&self, slug: &str) -> Result<u32> {
        let lib = self.library(slug)?;
        let stores = self.stores();
        let mut removed = 0;
        for identity in stores.vector_spaces(&lib)? {
            if stores.remove_vector_space(&lib, &identity)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// A page of the photos of `slug` that `filters` allow, ranked against
    /// `query` in `space`. `None` when the album or person a filter names is
    /// not the library's.
    pub fn search(
        &self,
        slug: &str,
        (space, query): (&VectorSpace, &[f32]),
        filters: &Filters,
        page: &Page,
    ) -> Result<Option<SearchPage>> {
        let lib = self.library(slug)?;
        let named = [
            filters.album.clone().map(Collection::Album),
            filters.person.clone().map(Collection::Person),
        ];
        for which in named.iter().flatten() {
            if !self.has_collection(&lib, which)? {
                return Ok(None);
            }
        }
        let candidates = fotela_index::search_candidates(self.index.lock().unwrap().conn(), &lib, filters)?;
        let table = self.stores().vectors(&lib, space)?;
        let ranked = rank(&table, &candidates, (space, query), page)?;
        let ids: Vec<String> = ranked.hits.into_iter().map(|(id, _)| id).collect();
        let rows = fotela_index::rows_of(self.index.lock().unwrap().conn(), &lib, &ids)?;
        Ok(Some(SearchPage {
            items: rows.into_iter().map(item_of).collect(),
            next: ranked.next.map(|c| c.encode()),
            searched: ranked.searched,
            waiting: ranked.waiting,
            likely: ranked.likely,
        }))
    }
}
