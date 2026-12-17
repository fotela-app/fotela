//! Search by description (the semantic-search change): each photo of a
//! library gets a vector from the search helper ([`LibraryVectors`]), kept
//! under `derived/` per model identity, never in the index; a search ranks
//! the photos its filters allow by how near their vectors are to the
//! query's ([`rank`]).

mod library;
mod rank;

pub use fotela_index::{Filters, SearchCandidate};
pub use fotela_media::search::{DIR_ENV, KNOWN, PHOTO_EDGE, PackInfo, SearchEngine, SearchHelper, helper_in, this_helper};
pub use fotela_store::VectorSpace;
pub use library::{Embedded, LibraryVectors, PIXELS};
pub use rank::{Cursor, Page, Ranked, rank, search};

use crate::{IndexReader, Result, Viewer};
use fotela_protocol::LibraryId;
use fotela_store::VectorStore;

/// How many photos of `lib` a search can find: its images not in the trash.
pub fn photos(reader: &IndexReader, lib: &LibraryId) -> Result<u64> {
    Ok(fotela_index::search_candidates(reader.conn(), lib, &Filters::default())?.len() as u64)
}

impl Viewer {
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
}
