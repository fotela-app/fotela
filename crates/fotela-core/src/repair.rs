//! `repair --adopt-orphans` (design doc §6.4).
//!
//! An orphan is a complete original with no sidecar: what an import leaves if
//! it dies between renaming files into place and writing sidecars. Running
//! that import again is the better fix, because it still knows the original
//! file names and which files belong together. Adoption is for when the
//! source is gone. It is never automatic: a file whose purge was interrupted
//! must not come back to life.

use crate::rebuild::read_sidecar;
use crate::{Error, Instance, Result};
use fotela_index as index;
use fotela_media::Sniff;
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{
    AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, Exif, LibraryId, Locator, Sidecar, SidecarFile, Source,
};
use fotela_store::{BlobStore, StoreError};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct AdoptReport {
    pub adopted: Vec<String>,
    /// Orphans left where they are, with the reason.
    pub left: Vec<(String, String)>,
}

impl Instance {
    pub fn adopt_orphans(&self, only: Option<&str>) -> Result<AdoptReport> {
        self.writable()?;
        let mut report = AdoptReport::default();
        let libraries = match only {
            Some(slug) => vec![self.library(slug)?.clone()],
            None => self.libraries.clone(),
        };
        for lib in &libraries {
            let id = &lib.library_id;
            // Nothing may write the blobs of such a library, and a file there
            // that no sidecar lists is not an orphan: it has not been scanned.
            if !self.blobs().capabilities(id).writable {
                if only.is_some() {
                    return Err(Error::Rejected(format!(
                        "library {slug} is an external library: it has no orphans; run `fotela scan --library {slug}`",
                        slug = lib.slug
                    )));
                }
                continue;
            }
            let conn = self.index().conn();
            let mut known: HashSet<String> = HashSet::new();
            {
                let mut stmt = conn.prepare("SELECT locator FROM blob WHERE library_id = ?1")?;
                for row in stmt.query_map([id.as_str()], |r| r.get::<_, String>(0))? {
                    known.insert(row?);
                }
            }
            let orphans: Vec<Locator> = self
                .blobs()
                .list(id)?
                .filter(|l| l.as_ref().map_or(true, |l| !known.contains(l.as_str())))
                .collect::<std::result::Result<_, _>>()?;

            for locator in orphans {
                let shown = format!("{}: {locator}", lib.slug);
                match self.adopt(id, examine(self.blobs(), id, locator)?)? {
                    Ok(_) => report.adopted.push(shown),
                    Err(why) => report.left.push((shown, why)),
                }
            }
        }
        Ok(report)
    }

    /// Give an original no sidecar names a sidecar of its own, under a new id.
    /// `Err`: why it is left where it is.
    pub(crate) fn adopt(&self, id: &LibraryId, orphan: Orphan) -> Result<std::result::Result<AssetId, String>> {
        let conn = self.index().conn();
        if index::is_purged(conn, id, &orphan.hash)? {
            return Ok(Err(
                "this content was purged; delete the file by hand if it should be gone".into()
            ));
        }
        if let Some(row) = index::find_blob(conn, id, &orphan.hash)? {
            return Ok(Err(format!("the library already has this content at {}", row.locator)));
        }
        let Some((mime, exif)) = orphan.media else {
            return Ok(Err("not a photo or video this version can import".into()));
        };
        let now = self.env.clock.now();
        let asset_id = AssetId::from_u128(self.env.new_id());
        let key = self.meta().sidecar_key(id, &orphan.locator, &asset_id)?;
        if read_sidecar(self.meta(), id, &key)?.is_some() {
            return Ok(Err("a sidecar already exists at its place; run `fotela rebuild`".into()));
        }
        let sidecar = Sidecar {
            v: SIDECAR_VERSION,
            asset_id: asset_id.clone(),
            imported_at: now,
            extractor: EXTRACTOR_VERSION,
            blobs: vec![BlobEntry {
                role: role::PRIMARY.to_owned(),
                content_hash: orphan.hash,
                size: orphan.size,
                mime,
                locator: orphan.locator,
                original_name: None,
            }],
            exif,
            sources: vec![Source {
                kind: "adopt".into(),
                at: now,
            }],
            extra: Default::default(),
        };
        self.meta().put_sidecar(id, &key, &sidecar.to_bytes())?;
        let file = SidecarFile::Asset(Box::new(sidecar));
        self.index().tx(|conn| index::put_sidecar(conn, id, &key, &file))?;
        Ok(Ok(asset_id))
    }
}

/// An original no sidecar names, read whole.
#[derive(Debug, Clone)]
pub(crate) struct Orphan {
    pub locator: Locator,
    pub hash: ContentHash,
    pub size: u64,
    /// Its type and what it says of itself; `None` when it is nothing this
    /// version can import.
    pub media: Option<(String, Exif)>,
}

/// Read an original and what it says of itself. Writes nothing; on any thread.
pub(crate) fn examine(blobs: &dyn BlobStore, id: &LibraryId, locator: Locator) -> Result<Orphan> {
    let damaged = |e: std::io::Error| match StoreError::away(&e) {
        Some(away) => away.into(),
        None => Error::Damaged(format!("{locator}: {e}")),
    };
    let mut reader = blobs.open(id, &locator)?;
    let mut hasher = blake3::Hasher::new();
    let mut size = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf).map_err(damaged)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    reader.seek(SeekFrom::Start(0)).map_err(damaged)?;
    let media = match fotela_media::sniff(&mut reader) {
        Ok(Sniff::Supported(kind)) => Some((kind.mime.to_owned(), fotela_media::extract(&mut reader, &kind))),
        _ => None,
    };
    Ok(Orphan {
        hash: ContentHash::from_bytes(hasher.finalize().as_bytes()),
        locator,
        size,
        media,
    })
}
