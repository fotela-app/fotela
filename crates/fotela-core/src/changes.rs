//! What changed in a library after a position ([`Viewer::changes`], design doc §31).

use crate::view::MAX_PAGE;
use crate::{AssetDetail, Error, Result, Viewer};
use fotela_index::{self as index, ChangeKind};
use fotela_media::THUMB_VERSION;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AlbumEntry {
    pub id: String,
    pub title: String,
}

/// One thing that changed, as it is now. `gone` says it no longer exists.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChangeEntry {
    pub kind: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<AssetDetail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumEntry>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChangesPage {
    pub changes: Vec<ChangeEntry>,
    /// Opaque; pass back as `after`.
    #[serde(rename = "next")]
    pub position: String,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Changes {
    Page(ChangesPage),
    /// The position cannot be continued: list the library again.
    StartOver,
}

/// What an asset's `thumb` and `version` depend on besides the asset.
pub fn feed_view() -> String {
    format!(
        "t{THUMB_VERSION}h{}r{}v{}",
        u8::from(fotela_media::heif_decoder().is_some()),
        u8::from(fotela_media::raw_helper().is_some()),
        u8::from(fotela_media::video_decoder().is_some()),
    )
}

fn alnum(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `(open_id, rev, view)`.
fn parse_position(s: &str) -> Result<(&str, u64, &str)> {
    let bad = || Error::Rejected(format!("{s:?} is not a position"));
    let mut parts = s.split('.');
    let (Some(open), Some(rev), Some(view), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(bad());
    };
    if !alnum(open) || !alnum(view) || rev.is_empty() || !rev.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    Ok((open, rev.parse().map_err(|_| bad())?, view))
}

impl Viewer {
    /// What changed in `slug` after the position `after`, each thing as it is now, or
    /// [`Changes::StartOver`] when that position cannot be continued. Without a position, the
    /// whole library, leaving out what is gone. `view` is [`feed_view`]'s answer.
    pub fn changes(&self, slug: &str, after: Option<&str>, limit: u32, view: &str) -> Result<Changes> {
        let lib = &self.library(slug)?;
        let after = after.map(parse_position).transpose()?;
        let limit = limit.clamp(1, MAX_PAGE);
        let (borders, landmarks) = (self.places(), self.landmarks());
        // One transaction: the writer commits on another connection meanwhile.
        let ix = self.index.lock().unwrap();
        ix.tx(|conn| {
            let Some(open) = index::newest_open(conn, lib)? else {
                return Ok(Changes::StartOver);
            };
            let from = match after {
                Some((open_id, rev, v)) => {
                    if v != view || !index::can_continue(conn, lib, open_id, rev)? {
                        return Ok(Changes::StartOver);
                    }
                    rev
                }
                None => 0,
            };
            let mut rows = index::changes_after(conn, lib, from, limit + 1)?;
            let more = rows.len() > limit as usize;
            rows.truncate(limit as usize);
            let rev = match rows.last() {
                Some(last) if more => last.rev,
                _ => index::feed_head(conn, lib)?,
            };
            let mut changes = Vec::with_capacity(rows.len());
            for row in rows {
                let (kind, asset, album) = match row.kind {
                    ChangeKind::Asset => (
                        "asset",
                        // A guest's file that waits is gone until it is let in.
                        index::asset_detail(conn, lib, &row.id)?
                            .filter(|d| !d.waiting)
                            .map(|d| crate::detail::detail_of(d, borders.as_deref(), landmarks.as_deref())),
                        None,
                    ),
                    ChangeKind::Album => (
                        "album",
                        None,
                        index::album(conn, lib, &row.id)?.map(|title| AlbumEntry {
                            id: row.id.clone(),
                            title,
                        }),
                    ),
                };
                let gone = asset.is_none() && album.is_none();
                if gone && after.is_none() {
                    continue;
                }
                changes.push(ChangeEntry {
                    kind,
                    id: row.id,
                    asset,
                    album,
                    gone,
                });
            }
            Ok(Changes::Page(ChangesPage {
                changes,
                position: format!("{open}.{rev}.{view}"),
                more,
            }))
        })
    }
}
