//! What an import, or the check before one, came to.

use super::decisions::Decided;
use crate::Skipped;
use crate::takeout::MonthHint;

/// The files of the source, each counted in one place: `total` is the sum of the rest, `new_bytes`
/// aside. A check goes by names, sizes and times taken, so its numbers are an estimate; an
/// import's are exact.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Files {
    pub total: u64,
    /// Imported, or would be.
    pub new: u64,
    pub new_bytes: u64,
    /// In the library before.
    pub already_there: u64,
    /// The same content as another file of the source.
    pub another_copy: u64,
    /// In the library's trash, where they stay.
    pub in_trash: u64,
    /// Purged in fotela: not imported again.
    pub purged: u64,
    /// Left out by the source, by its reasons.
    pub left_out: Vec<LeftOut>,
    /// No photo or video, or of a kind not supported yet.
    pub not_a_photo: Vec<Skipped>,
    pub unreadable: Vec<Skipped>,
    /// The import ended before it came to them.
    pub not_reached: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LeftOut {
    pub reason: String,
    pub files: u64,
}

impl Files {
    pub(super) fn leave_out(&mut self, reason: &str, files: u64) {
        match self.left_out.iter_mut().find(|l| l.reason == reason) {
            Some(l) => l.files += files,
            None => self.left_out.push(LeftOut {
                reason: reason.to_owned(),
                files,
            }),
        }
    }

    /// Every file counted so far, wherever it was counted.
    pub(super) fn counted(&self) -> u64 {
        self.new
            + self.already_there
            + self.another_copy
            + self.in_trash
            + self.purged
            + self.left_out.iter().map(|l| l.files).sum::<u64>()
            + self.not_a_photo.len() as u64
            + self.unreadable.len() as u64
    }
}

/// The albums of the source, as far as they have photos in the library.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Albums {
    /// The titles of the albums made, or that would be.
    pub new: Vec<String>,
    /// Made by an earlier run and deleted in fotela since: not made again.
    pub stay_deleted: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct BringReport {
    /// False for a check.
    pub applied: bool,
    /// What the source itself says cannot come along.
    pub notes: Vec<String>,
    pub files: Files,
    /// Values recorded on photos that are not in the trash, or that would be.
    pub decided: Decided,
    pub albums: Albums,
    /// For choosing the time zone of times that came in UTC. A check knows the times inside the
    /// files only of photos that are in the library already.
    pub months: Vec<MonthHint>,
    /// Why the import ended before it was through. What was brought stays, and running it again
    /// brings the rest.
    pub stopped: Option<String>,
}
