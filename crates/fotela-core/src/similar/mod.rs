//! Photos of one library that are copies of each other, or shots of one moment.
//!
//! What was found of each photo is kept under `derived/`; the groups are worked out from it in
//! memory, and nothing of them is in the index. Only what a person decides is recorded.

mod choose;
mod keep;
mod library;
mod rules;
mod types;

pub use fotela_index::{Distinct, SimilarPhoto, Taken};
pub use keep::{KeepGroup, Kept};
pub use library::{Counts, Did, LibrarySimilar, near_limit};
pub use types::{By, Choices, Cluster, Group, How, Kind, Match, Pair, Reason, Uncertain};

impl crate::Instance {
    /// As [`crate::IndexReader::kept_groups`], for whoever holds the writer.
    pub fn kept_groups(&self, lib: &fotela_protocol::LibraryId) -> crate::Result<Vec<Vec<Distinct>>> {
        Ok(fotela_index::kept_groups(self.index().conn(), lib)?)
    }
}
