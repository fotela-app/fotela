//! `repair --pair-live-photos` (design doc §5.3): the halves of a Live Photo
//! that were imported apart carry the same Apple content identifier. A group
//! of assets sharing one is a pair only when it is exactly one picture and
//! one video; every other group is listed and left alone. The merging itself
//! is `Instance::merge`.

use crate::{Instance, MergePair, Merged, Result};
use fotela_index as index;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct PairReport {
    /// False for a dry run.
    pub applied: bool,
    /// Merged (or, in a dry run, to be merged).
    pub paired: Vec<Merged>,
    /// Groups sharing an identifier that are not exactly one picture and one video.
    pub skipped: Vec<PairSkipped>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PairSkipped {
    pub content_identifier: String,
    pub assets: Vec<String>,
    pub reason: String,
}

/// Why `group` (two or more candidates with one identifier) is not a pair,
/// or the pair as `(kept, absorbed)`.
fn judge(group: &[index::Candidate]) -> std::result::Result<MergePair, &'static str> {
    if group.len() > 2 {
        return Err("more than two assets carry this identifier");
    }
    let is = |c: &index::Candidate, prefix: &str| c.primary_mime.starts_with(prefix);
    let pictures = group.iter().filter(|c| is(c, "image/")).count();
    let videos = group.iter().filter(|c| is(c, "video/")).count();
    if pictures == 2 {
        return Err("both are pictures");
    }
    if videos == 2 {
        return Err("both are videos");
    }
    let (Some(picture), Some(video)) = (group.iter().find(|c| is(c, "image/")), group.iter().find(|c| is(c, "video/"))) else {
        return Err("not exactly one picture and one video");
    };
    if picture.has_live_video {
        return Err("the picture already has a video");
    }
    if picture.blobs != 1 || video.blobs != 1 {
        return Err("one of them has more than one file");
    }
    Ok(MergePair {
        kept: picture.asset_id.clone(),
        absorbed: video.asset_id.clone(),
    })
}

impl Instance {
    /// Find the halves of Live Photos imported apart and merge them, all of a
    /// library in one `merge` call. `only` names one library, `None` means
    /// all. With `apply` false nothing is written.
    pub fn pair_live_photos(&mut self, only: Option<&str>, apply: bool) -> Result<PairReport> {
        self.writable()?;
        let mut report = PairReport {
            applied: apply,
            ..Default::default()
        };
        let libraries = match only {
            Some(slug) => vec![self.library(slug)?.clone()],
            None => self.libraries.clone(),
        };
        for lib in &libraries {
            let candidates = index::live_photo_candidates(self.index().conn(), &lib.library_id)?;
            let mut pairs = Vec::new();
            let mut rest = candidates.as_slice();
            while let Some(first) = rest.first() {
                let len = rest
                    .iter()
                    .take_while(|c| c.content_identifier.eq_ignore_ascii_case(&first.content_identifier))
                    .count();
                let (group, tail) = rest.split_at(len);
                rest = tail;
                match judge(group) {
                    Ok(pair) => pairs.push(pair),
                    Err(reason) => report.skipped.push(PairSkipped {
                        content_identifier: first.content_identifier.clone(),
                        assets: group.iter().map(|c| c.asset_id.clone()).collect(),
                        reason: reason.to_owned(),
                    }),
                }
            }
            if !pairs.is_empty() {
                report.paired.extend(self.merge(lib.slug.as_str(), &pairs, apply)?.merged);
            }
        }
        Ok(report)
    }
}
